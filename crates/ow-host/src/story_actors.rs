//! Owner: lane STORY-C2 (extended by Wave 2 lane S2-5 and Wave A lane WA-8). GPU-skinned 3D world
//! character renderer (`StoryActorLayer`) for Borderlands 2's opening-campaign story NPCs, full
//! Sanctuary town cast (10 named NPCs, Firing Range Target Dummy, ambient citizens, Crimson Raider
//! Resistance patrols), early-game enemies, and early-game bosses.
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
//! Phaselock lighting boost, instance/pool caps, map archetype lists, clip fallback rules,
//! Sanctuary crowd roster/patrol spacing heuristics, 0.18 s pose cross-fading, Claptrap procedural
//! wheel rotation, and height-attenuated Matinee ground contact shadows are clean-room host
//! heuristics not verified in the running game.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};

use ow_assets::animation::BoundClip;
use ow_assets::skeletal::{Influence, SkinSection, SkinVertex, SkeletalMesh};
use ow_assets::story_cast::{
    LoadedStoryActorAsset, StoryActorArchetype, StoryAnimNotifyAkEvent, StoryAnimRole,
    StoryCreatureMaterialColors, StoryHeldPropAsset, StoryHeldPropKind,
    align_root_track_to_bind_convention, load_story_cast_for_map,
};
use ow_assets::texture::{GpuTexture, read_texture};
use ow_core::DetMap;
use ow_core::num::{acos_f64, atan2_f64, cos_f64, exp_f64, sin_f64, sqrt_f64};
use ow_core::units::Rotator;
use ow_package::package::Package;
use ow_package::props::NoArrayTypes;

use crate::anim::gpu::{
    MAX_BONES, MasterGunGpuParams, OUT_VERTEX_BYTES, SkinnedMaterialInput, SkinnedMaterialSpec,
    SkinnedMesh, SkinnedSharedPipelines, WORKGROUP, bind_normals, bind_tangents,
};
use crate::sm3_runtime::{
    Sm3FallbackViews, Sm3FrameUniforms, Sm3PassKind, Sm3ShaderLibrary, Sm3SkinnedRuntime,
    Sm3SkinnedSectionInput,
};
use crate::anim::math::{
    Quat, affine as anim_affine, dot as quat_dot, mul as quat_mul, nlerp,
    normalize as quat_normalize,
};
use crate::anim::pose::{Local, Pose, Skeleton, Wrap};
use crate::anim::skin::skin_matrices;
use crate::anim::tree::data::{LookAtAxis, SkelControlLookAtSpec};
use crate::anim::tree::eval::apply_skel_control_look_at;
use crate::early_campaign::{
    CookedAnchorPose, CookedSanctuaryAnchors, SANCTUARY_AMBIENT_PATROL_SPEED_UU_PER_SEC,
};
use crate::frame::{Affine, Mat4, Placement, ToEngine};
use crate::render::Lighting;
pub use crate::vfx::{ElementalDeathKind, EyeSpotlightConeVisual};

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

/// HDR linear emerald-green emissive glow for Claptrap's antenna tip beacon (well above
/// `Bloom_Threshold = 1.0`, matching live `ORACLE-LIVE-2` `FX_ENV_Lights.Particles.Part_CheckpointLightGreen`
/// on `Bone_AntennaC` in `ref_claptrap_shovel.png` and `ref_southernshelf_blind_claptrap.png`;
/// **UNVERIFIED** host visual calibration).
pub const CLAPTRAP_ANTENNA_EMISSIVE: [f32; 3] = [0.22, 6.20, 1.15];

/// Alias for [`CLAPTRAP_ANTENNA_EMISSIVE`] naming the boosted HDR antenna beacon core explicitly
/// (**UNVERIFIED** host presentation).
pub const CLAPTRAP_ANTENNA_BEACON_EMISSIVE: [f32; 3] = CLAPTRAP_ANTENNA_EMISSIVE;

/// Octahedron radius (uu) for Claptrap's synthesized antenna-tip beacon core so it sits cleanly
/// inside the pinpoint un-inked additive emerald-cyan optical flare without casting a blocky black
/// diamond outline at spawn framing distance (`~200-350 uu`; **UNVERIFIED** host presentation).
pub const CLAPTRAP_ANTENNA_BEACON_RADIUS_UU: f32 = 1.1;

/// Camera-facing additive HDR billboard flare radius (uu) for Claptrap's antenna tip beacon
/// (compact pinpoint emerald-cyan glow matching `Part_CheckpointLightGreen` in real BL2
/// `ref_claptrap_shovel.png`, `ref_hud_pre_echo.png`, and `ref_hud_bootup_start.png`;
/// **UNVERIFIED** host calibration).
pub const CLAPTRAP_ANTENNA_FLARE_RADIUS_UU: f32 = 5.5;

/// Crisp HDR emerald-cyan linear RGB color (`G > 1.0`, `G >> R, B`) for Claptrap's camera-facing
/// antenna tip pinpoint beacon flare (**UNVERIFIED** host calibration).
pub const CLAPTRAP_ANTENNA_FLARE_COLOR_RGB: [f32; 3] = [0.10, 3.20, 0.75];

/// Additive opacity for Claptrap's antenna tip pinpoint beacon flare (**UNVERIFIED** host
/// calibration).
pub const CLAPTRAP_ANTENNA_FLARE_ALPHA: f32 = 0.86;

/// Jewel-sized optical flare radius (uu) for Claptrap's eye lens so his cyan iris stays crisp and
/// unmistakably bright inside his dark recessed bezel at every intro bend/turn angle
/// (**UNVERIFIED** host calibration).
pub const CLAPTRAP_EYE_FLARE_RADIUS_UU: f32 = 4.2;

/// Crisp saturated linear cyan RGB tint for Claptrap's central eye iris optical flare
/// (**UNVERIFIED** host calibration).
pub const CLAPTRAP_EYE_FLARE_COLOR_RGB: [f32; 3] = [0.0, 2.35, 3.15];

/// Additive opacity for Claptrap's central eye iris optical flare (**UNVERIFIED** host
/// calibration).
pub const CLAPTRAP_EYE_FLARE_ALPHA: f32 = 0.82;

/// Forward volumetric spotlight cone length (uu) projected from Claptrap's live `Bone_Lens`
/// (**UNVERIFIED** host visual presentation).
pub const CLAPTRAP_EYE_SPOTLIGHT_LENGTH_UU: f32 = 165.0;

/// Volumetric spotlight cone flare half-angle (radians, ~13.75 deg) projected from Claptrap's eye
/// (**UNVERIFIED** host visual presentation).
pub const CLAPTRAP_EYE_SPOTLIGHT_HALF_ANGLE_RAD: f32 = 0.24;

/// Subtle additive cyan-white linear HDR RGBA tint for Claptrap's forward optic spotlight cone
/// (**UNVERIFIED** host visual presentation).
pub const CLAPTRAP_EYE_SPOTLIGHT_COLOR_RGBA: [f32; 4] = [0.18, 0.88, 1.25, 0.24];

/// Synthetic material name appended when Claptrap's cooked mesh has an antenna bone without a
/// dedicated antenna-beacon material slot (**UNVERIFIED** host presentation).
const CLAPTRAP_ANTENNA_BEACON_MAT: &str = "Claptrap_AntennaBeacon_Emissive";

/// Resolves Claptrap's deepest antenna tip bone and bind-space tip position `(bone_index, bind_xyz)`
/// (e.g. `Bone_AntennaC` / `Bone_Antenna_Tip` on `Skel_ClapTrap`) for both the skinned HDR beacon
/// core and the camera-facing additive emerald-green flare (**UNVERIFIED** host presentation).
pub fn locate_claptrap_antenna_tip_bone(mesh: &SkeletalMesh) -> Option<(usize, [f32; 3])> {
    locate_claptrap_beacon_anchor(mesh)
}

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
    StoryActorArchetype::BanditBruiser,
    StoryActorArchetype::BanditMidget,
    StoryActorArchetype::BigBertha,
    StoryActorArchetype::BossBoom,
    StoryActorArchetype::BossBewm,
    StoryActorArchetype::BossCaptainFlynt,
];

const ICE_ARCHETYPES: &[StoryActorArchetype] = &[
    StoryActorArchetype::CorporalReiss,
    StoryActorArchetype::SkagPup,
    StoryActorArchetype::BullymongMonglet,
    StoryActorArchetype::BullymongAdult,
    StoryActorArchetype::BanditPsycho,
    StoryActorArchetype::BanditMarauder,
    StoryActorArchetype::BanditBruiser,
    StoryActorArchetype::BanditMidget,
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

/// Default maximum ambient crowd actors (Crimson Raider guards + Sanctuary citizens) synthesized
/// from discovered patrol loops (**UNVERIFIED** host crowd budget; leaves generous headroom under
/// [`MAX_STORY_ACTOR_INSTANCES`] after all 10 named NPCs + Target Dummy).
pub const SANCTUARY_DEFAULT_MAX_AMBIENT_CROWD: usize = 24;

/// Default maximum ambient crowd walkers assigned to a single Sanctuary patrol loop
/// (**UNVERIFIED** host spacing policy).
pub const SANCTUARY_MAX_WALKERS_PER_LOOP: usize = 3;

/// Minimum loop perimeter per additional ambient walker in Unreal Units (**UNVERIFIED** host
/// spacing heuristic so patrolling guards and citizens never bunch together).
pub const SANCTUARY_PATROL_MIN_SPACING_UU: f32 = 350.0;

/// Minimum horizontal separation (uu) enforced when placing newly synthesized ambient walkers so
/// no two actors spawn on top of one another (**UNVERIFIED** host heuristic).
const SANCTUARY_SPAWN_DEDUP_RADIUS_UU: f64 = 24.0;

/// Descriptor for one canonical named Sanctuary hub NPC matched against dynamically discovered
/// [`CookedSanctuaryAnchors`] (**UNVERIFIED** host roster; zero hardcoded world coordinates).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SanctuaryNamedNpcSpec {
    /// Stable logical actor ID (e.g. `"marcus"`, `"claptrap"`, `"dr_zed"`, `"crazy_earl"`).
    pub id: &'static str,
    /// Skeletal archetype loaded by [`SANCTUARY_ARCHETYPES`].
    pub archetype: StoryActorArchetype,
    /// Default stationary animation role when not patrolling (`select_story_clip` falls back
    /// cleanly to `Talk` / `Idle` when an archetype lacks a `Work` clip).
    pub default_anim_role: StoryAnimRole,
    /// Whether this NPC claims its nearest discovered Sanctuary patrol loop when available
    /// (`true` for Claptrap; **UNVERIFIED** host patrol policy).
    pub prefers_patrol_loop: bool,
}

/// Full 10-NPC named Sanctuary hub roster in deterministic canonical order, matching all 10 named
/// anchor slots discovered by [`crate::early_campaign::discover_cooked_sanctuary_anchors_in_packages`]
/// (**UNVERIFIED** host roster; zero hardcoded world coordinates).
pub const SANCTUARY_NAMED_NPCS: &[SanctuaryNamedNpcSpec] = &[
    SanctuaryNamedNpcSpec {
        id: "marcus",
        archetype: StoryActorArchetype::Marcus,
        default_anim_role: StoryAnimRole::Idle,
        prefers_patrol_loop: false,
    },
    SanctuaryNamedNpcSpec {
        id: "claptrap",
        archetype: StoryActorArchetype::Claptrap,
        default_anim_role: StoryAnimRole::Idle,
        prefers_patrol_loop: true,
    },
    SanctuaryNamedNpcSpec {
        id: "scooter",
        archetype: StoryActorArchetype::Scooter,
        default_anim_role: StoryAnimRole::Work,
        prefers_patrol_loop: false,
    },
    SanctuaryNamedNpcSpec {
        id: "dr_zed",
        archetype: StoryActorArchetype::DrZed,
        default_anim_role: StoryAnimRole::Idle,
        prefers_patrol_loop: false,
    },
    SanctuaryNamedNpcSpec {
        id: "moxxi",
        archetype: StoryActorArchetype::Moxxi,
        default_anim_role: StoryAnimRole::Idle,
        prefers_patrol_loop: false,
    },
    SanctuaryNamedNpcSpec {
        id: "roland",
        archetype: StoryActorArchetype::Roland,
        default_anim_role: StoryAnimRole::Idle,
        prefers_patrol_loop: false,
    },
    SanctuaryNamedNpcSpec {
        id: "lilith",
        archetype: StoryActorArchetype::Lilith,
        default_anim_role: StoryAnimRole::Idle,
        prefers_patrol_loop: false,
    },
    SanctuaryNamedNpcSpec {
        id: "tannis",
        archetype: StoryActorArchetype::Tannis,
        default_anim_role: StoryAnimRole::Work,
        prefers_patrol_loop: false,
    },
    SanctuaryNamedNpcSpec {
        id: "crazy_earl",
        archetype: StoryActorArchetype::CrazyEarl,
        default_anim_role: StoryAnimRole::Idle,
        prefers_patrol_loop: false,
    },
    SanctuaryNamedNpcSpec {
        id: "sir_hammerlock",
        archetype: StoryActorArchetype::SirHammerlock,
        default_anim_role: StoryAnimRole::Idle,
        prefers_patrol_loop: false,
    },
];

/// Configuration tuning Sanctuary crowd synthesis from discovered [`CookedSanctuaryAnchors`]
/// (**UNVERIFIED** host heuristics).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SanctuaryCrowdConfig {
    /// Maximum ambient walkers (`ResistanceFighter`, `CitizenMale`, `CitizenFemale`) generated
    /// across discovered patrol loops.
    pub max_ambient_crowd: usize,
    /// Maximum ambient walkers placed onto any single patrol loop.
    pub max_walkers_per_loop: usize,
    /// Minimum loop perimeter (uu) required per additional walker on the same loop.
    pub min_walker_spacing_uu: f32,
    /// Patrol locomotion speed in uu/s (defaults to [`SANCTUARY_AMBIENT_PATROL_SPEED_UU_PER_SEC`]).
    pub patrol_speed_uu_per_sec: f64,
    /// Whether to include the Firing Range [`StoryActorArchetype::TargetDummy`] when
    /// `anchors.firing_range_anchor` is present.
    pub include_target_dummy: bool,
}

impl Default for SanctuaryCrowdConfig {
    fn default() -> Self {
        Self {
            max_ambient_crowd: SANCTUARY_DEFAULT_MAX_AMBIENT_CROWD,
            max_walkers_per_loop: SANCTUARY_MAX_WALKERS_PER_LOOP,
            min_walker_spacing_uu: SANCTUARY_PATROL_MIN_SPACING_UU,
            patrol_speed_uu_per_sec: SANCTUARY_AMBIENT_PATROL_SPEED_UU_PER_SEC,
            include_target_dummy: true,
        }
    }
}

/// Ready-to-spawn story actor entry synthesized exclusively from dynamically discovered cooked
/// anchors and patrol loops (zero hardcoded world coordinates; **UNVERIFIED** host roster).
#[derive(Debug, Clone, PartialEq)]
pub struct StoryActorSpawn {
    /// Stable unique logical actor ID (e.g. `"marcus"`, `"sanctuary_guard_0"`, `"sanctuary_citizen_m_0"`).
    pub id: String,
    /// Skeletal archetype rendered via [`StoryActorLayer`].
    pub archetype: StoryActorArchetype,
    /// Initial world-space foot contact point `[x, y, z]` in UE3 uu.
    pub feet_pos_uu: [f32; 3],
    /// Initial world-space facing yaw in radians (UE3 `+X` forward, CCW around `+Z`).
    pub yaw_rad: f32,
    /// Initial animation role (`Idle`/`Work` for stationary NPCs, `Move` for patrolling actors).
    pub anim_role: StoryAnimRole,
    /// Deterministic initial animation phase offset (seconds) so crowds do not animate in lockstep
    /// (**UNVERIFIED** host polish).
    pub anim_phase_offset_sec: f32,
    /// Ordered closed patrol waypoint loop in UE3 uu (empty for stationary NPCs; `>= 2` finite
    /// waypoints for patrolling Claptrap, Crimson Raider guards, and Sanctuary citizens).
    pub patrol_waypoints_uu: Vec<[f32; 3]>,
    /// Patrol locomotion speed in uu/s (`0.0` for stationary NPCs; **UNVERIFIED**).
    pub patrol_speed_uu_per_sec: f64,
}

impl StoryActorSpawn {
    /// Returns `true` when this spawn carries a valid patrolling loop (`>= 2` waypoints and
    /// positive finite speed).
    pub fn is_patrolling(&self) -> bool {
        self.patrol_waypoints_uu.len() >= 2
            && self.patrol_speed_uu_per_sec.is_finite()
            && self.patrol_speed_uu_per_sec > 0.0
    }

    /// Evaluates `(feet_pos_uu, yaw_rad, anim_role)` at `elapsed_sec` along `patrol_waypoints_uu`
    /// when patrolling, or returns the stationary anchor pose otherwise (**UNVERIFIED** host
    /// locomotion).
    pub fn evaluate_at(&self, elapsed_sec: f32) -> ([f32; 3], f32, StoryAnimRole) {
        let t = if elapsed_sec.is_finite() && elapsed_sec > 0.0 { f64::from(elapsed_sec) } else { 0.0 };
        if !self.is_patrolling() || t == 0.0 {
            return (self.feet_pos_uu, self.yaw_rad, self.anim_role);
        }
        let Some((pos, yaw)) =
            sample_patrol_loop_at(&self.patrol_waypoints_uu, self.patrol_speed_uu_per_sec, t, self.yaw_rad)
        else {
            return (self.feet_pos_uu, self.yaw_rad, self.anim_role);
        };
        (pos, yaw, StoryAnimRole::Move)
    }

    /// Converts this spawn descriptor into a ready-to-render [`StoryActorDrawInstance`] at
    /// `elapsed_sec` (applying `anim_phase_offset_sec` cleanly; **UNVERIFIED** host presentation).
    pub fn to_draw_instance(&self, elapsed_sec: f32) -> StoryActorDrawInstance {
        let (feet_pos_uu, yaw_rad, anim_role) = self.evaluate_at(elapsed_sec);
        let safe_t = sanitize_nonneg_sec(elapsed_sec);
        let phase = sanitize_nonneg_sec(self.anim_phase_offset_sec);
        let mut inst = StoryActorDrawInstance::new(self.id.clone(), self.archetype, feet_pos_uu, yaw_rad);
        inst.anim_role = anim_role;
        inst.anim_time_sec = safe_t + phase;
        inst
    }
}

/// Returns the sanitized cooked anchor pose for `archetype` inside `anchors`, if discovered.
pub fn sanctuary_anchor_for_archetype(
    anchors: &CookedSanctuaryAnchors,
    archetype: StoryActorArchetype,
) -> Option<CookedAnchorPose> {
    let raw = match archetype {
        StoryActorArchetype::Marcus => anchors.marcus,
        StoryActorArchetype::Claptrap => anchors.claptrap,
        StoryActorArchetype::Scooter => anchors.scooter,
        StoryActorArchetype::DrZed => anchors.zed,
        StoryActorArchetype::Moxxi => anchors.moxxi,
        StoryActorArchetype::Roland => anchors.roland,
        StoryActorArchetype::Lilith => anchors.lilith,
        StoryActorArchetype::Tannis => anchors.tannis,
        StoryActorArchetype::CrazyEarl => anchors.crazy_earl,
        StoryActorArchetype::SirHammerlock => anchors.hammerlock,
        StoryActorArchetype::TargetDummy => anchors.firing_range_anchor,
        _ => None,
    };
    raw.and_then(CookedAnchorPose::sanitized)
}

fn dist_3d_f64(a: [f32; 3], b: [f32; 3]) -> f64 {
    let dx = f64::from(b[0]) - f64::from(a[0]);
    let dy = f64::from(b[1]) - f64::from(a[1]);
    let dz = f64::from(b[2]) - f64::from(a[2]);
    sqrt_f64(dx * dx + dy * dy + dz * dz)
}

fn dist_xy_f64(a: [f32; 2], b: [f32; 2]) -> f64 {
    let dx = f64::from(b[0]) - f64::from(a[0]);
    let dy = f64::from(b[1]) - f64::from(a[1]);
    sqrt_f64(dx * dx + dy * dy)
}

fn heading_yaw_rad(from: [f32; 3], to: [f32; 3], fallback_yaw: f32) -> f32 {
    let dx = f64::from(to[0]) - f64::from(from[0]);
    let dy = f64::from(to[1]) - f64::from(from[1]);
    if dx.is_finite() && dy.is_finite() && (dx * dx + dy * dy) > 1e-6 {
        atan2_f64(dy, dx) as f32
    } else if fallback_yaw.is_finite() { fallback_yaw } else { 0.0 }
}

fn sanitize_patrol_loop(raw: &[[f32; 3]]) -> Option<(Vec<[f32; 3]>, f64)> {
    let mut pts: Vec<[f32; 3]> = Vec::with_capacity(raw.len());
    for &p in raw {
        if !p.iter().all(|c| c.is_finite()) {
            continue;
        }
        if let Some(&prev) = pts.last()
            && dist_3d_f64(prev, p) < 1.0
        {
            continue;
        }
        pts.push(p);
    }
    while pts.len() >= 2 {
        let Some(&last) = pts.last() else {
            break;
        };
        if dist_3d_f64(pts[0], last) < 1.0 {
            pts.pop();
        } else {
            break;
        }
    }
    if pts.len() < 2 {
        return None;
    }
    let mut perimeter = 0.0f64;
    let n = pts.len();
    for i in 0..n {
        let d = dist_3d_f64(pts[i], pts[(i + 1) % n]);
        if !d.is_finite() {
            return None;
        }
        perimeter += d;
    }
    (perimeter.is_finite() && perimeter > 1.0).then_some((pts, perimeter))
}

fn sample_patrol_loop_at(
    pts: &[[f32; 3]],
    speed_uu_per_sec: f64,
    elapsed_sec: f64,
    fallback_yaw: f32,
) -> Option<([f32; 3], f32)> {
    let n = pts.len();
    if n < 2 || !(speed_uu_per_sec.is_finite() && speed_uu_per_sec > 0.0) {
        return None;
    }
    let mut total_len = 0.0f64;
    for i in 0..n {
        let d = dist_3d_f64(pts[i], pts[(i + 1) % n]);
        if !d.is_finite() {
            return None;
        }
        total_len += d;
    }
    if total_len <= 1e-4 {
        return None;
    }
    let mut rem = (elapsed_sec * speed_uu_per_sec).rem_euclid(total_len);
    for i in 0..n {
        let a = pts[i];
        let b = pts[(i + 1) % n];
        let seg = dist_3d_f64(a, b);
        if seg <= 1e-6 {
            continue;
        }
        if rem <= seg || i + 1 == n {
            let u = (rem / seg).clamp(0.0, 1.0);
            let pos = [
                (f64::from(a[0]) + (f64::from(b[0]) - f64::from(a[0])) * u) as f32,
                (f64::from(a[1]) + (f64::from(b[1]) - f64::from(a[1])) * u) as f32,
                (f64::from(a[2]) + (f64::from(b[2]) - f64::from(a[2])) * u) as f32,
            ];
            let yaw = heading_yaw_rad(a, b, fallback_yaw);
            return Some((pos, yaw));
        }
        rem -= seg;
    }
    Some((pts[0], heading_yaw_rad(pts[0], pts[1], fallback_yaw)))
}

fn rotate_patrol_loop_to_fraction(pts: &[[f32; 3]], perimeter: f64, fraction: f64) -> Vec<[f32; 3]> {
    let n = pts.len();
    if n < 2 || !perimeter.is_finite() || perimeter <= 1e-4 {
        return pts.to_vec();
    }
    let frac = fraction.rem_euclid(1.0);
    if frac <= 1e-6 {
        return pts.to_vec();
    }
    let mut rem = frac * perimeter;
    for i in 0..n {
        let next = (i + 1) % n;
        let a = pts[i];
        let b = pts[next];
        let seg = dist_3d_f64(a, b);
        if seg <= 1e-6 {
            continue;
        }
        if rem <= seg || i + 1 == n {
            let u = (rem / seg).clamp(0.0, 1.0);
            if u < 1e-3 {
                let mut out = Vec::with_capacity(n);
                for k in 0..n {
                    out.push(pts[(i + k) % n]);
                }
                return out;
            }
            if u > 1.0 - 1e-3 {
                let mut out = Vec::with_capacity(n);
                for k in 0..n {
                    out.push(pts[(next + k) % n]);
                }
                return out;
            }
            let start = [
                (f64::from(a[0]) + (f64::from(b[0]) - f64::from(a[0])) * u) as f32,
                (f64::from(a[1]) + (f64::from(b[1]) - f64::from(a[1])) * u) as f32,
                (f64::from(a[2]) + (f64::from(b[2]) - f64::from(a[2])) * u) as f32,
            ];
            let mut out = Vec::with_capacity(n + 1);
            out.push(start);
            for k in 0..n {
                out.push(pts[(next + k) % n]);
            }
            return out;
        }
        rem -= seg;
    }
    pts.to_vec()
}

/// Converts dynamically discovered [`CookedSanctuaryAnchors`] (all 10 named Sanctuary NPCs,
/// optional Firing Range Target Dummy, and `WillowAIMoveNode` patrol loops) into deterministic,
/// deduplicated [`StoryActorSpawn`] entries using default [`SanctuaryCrowdConfig`] (**UNVERIFIED**
/// host roster; zero hardcoded world coordinates).
///
/// If `anchors` is empty, returns an empty `Vec` without inventing coordinates.
pub fn build_sanctuary_crowd_spawns(anchors: &CookedSanctuaryAnchors) -> Vec<StoryActorSpawn> {
    build_sanctuary_crowd_spawns_with_config(anchors, SanctuaryCrowdConfig::default())
}

/// Configurable variant of [`build_sanctuary_crowd_spawns`] controlling ambient crowd caps,
/// per-loop spacing, patrol speed, and whether to include the Firing Range Target Dummy
/// (**UNVERIFIED** host roster; zero hardcoded world coordinates).
pub fn build_sanctuary_crowd_spawns_with_config(
    anchors: &CookedSanctuaryAnchors,
    config: SanctuaryCrowdConfig,
) -> Vec<StoryActorSpawn> {
    let sanitized = anchors.clone().sanitized();
    let patrol_speed = if config.patrol_speed_uu_per_sec.is_finite()
        && config.patrol_speed_uu_per_sec > 0.0
    {
        config.patrol_speed_uu_per_sec
    } else {
        SANCTUARY_AMBIENT_PATROL_SPEED_UU_PER_SEC
    };
    let min_spacing = if config.min_walker_spacing_uu.is_finite() && config.min_walker_spacing_uu > 0.0
    {
        f64::from(config.min_walker_spacing_uu)
    } else {
        f64::from(SANCTUARY_PATROL_MIN_SPACING_UU)
    };

    let clean_loops: Vec<(Vec<[f32; 3]>, f64)> = sanitized
        .patrol_loops
        .iter()
        .filter_map(|pts| sanitize_patrol_loop(pts))
        .collect();

    let mut spawns: Vec<StoryActorSpawn> = Vec::new();
    let mut seen_ids: BTreeSet<String> = BTreeSet::new();
    let mut occupied_xy: Vec<[f32; 2]> = Vec::new();
    let mut claptrap_claimed_loop: Option<usize> = None;

    // 1. Named Sanctuary NPCs (up to all 10 anchored NPCs in canonical deterministic order).
    for (spec_idx, spec) in SANCTUARY_NAMED_NPCS.iter().enumerate() {
        let Some(pose) = sanctuary_anchor_for_archetype(&sanitized, spec.archetype) else {
            continue;
        };
        if !seen_ids.insert(spec.id.to_owned()) {
            continue;
        }
        let mut patrol_waypoints_uu = Vec::new();
        let mut actor_patrol_speed = 0.0;
        let mut anim_role = spec.default_anim_role;
        let mut yaw_rad = pose.yaw_rad;

        if spec.prefers_patrol_loop && !clean_loops.is_empty() {
            // Deterministically claim the patrol loop with the waypoint nearest this NPC's anchor.
            let mut best: Option<(f64, usize, usize)> = None;
            for (loop_idx, (pts, _)) in clean_loops.iter().enumerate() {
                for (wp_idx, &wp) in pts.iter().enumerate() {
                    let d = dist_xy_f64([pose.location_uu[0], pose.location_uu[1]], [wp[0], wp[1]]);
                    if d.is_finite()
                        && best.is_none_or(|(best_d, best_l, best_w)| {
                            d < best_d - 1e-6
                                || ((d - best_d).abs() <= 1e-6 && (loop_idx, wp_idx) < (best_l, best_w))
                        })
                    {
                        best = Some((d, loop_idx, wp_idx));
                    }
                }
            }
            if let Some((_, loop_idx, wp_idx)) = best {
                let (pts, _) = &clean_loops[loop_idx];
                let n = pts.len();
                let mut rotated = Vec::with_capacity(n);
                for k in 0..n {
                    rotated.push(pts[(wp_idx + k) % n]);
                }
                yaw_rad = if dist_xy_f64(
                    [pose.location_uu[0], pose.location_uu[1]],
                    [rotated[0][0], rotated[0][1]],
                ) > 1.0
                {
                    heading_yaw_rad(pose.location_uu, rotated[0], pose.yaw_rad)
                } else {
                    heading_yaw_rad(rotated[0], rotated[1], pose.yaw_rad)
                };
                patrol_waypoints_uu = rotated;
                actor_patrol_speed = patrol_speed;
                anim_role = StoryAnimRole::Move;
                claptrap_claimed_loop = Some(loop_idx);
            }
        }

        occupied_xy.push([pose.location_uu[0], pose.location_uu[1]]);
        spawns.push(StoryActorSpawn {
            id: spec.id.to_owned(),
            archetype: spec.archetype,
            feet_pos_uu: pose.location_uu,
            yaw_rad,
            anim_role,
            anim_phase_offset_sec: (spec_idx as f32) * 0.37,
            patrol_waypoints_uu,
            patrol_speed_uu_per_sec: actor_patrol_speed,
        });
    }

    // 2. Optional Firing Range Target Dummy (`WillowWaypoint_9`).
    if config.include_target_dummy
        && let Some(pose) = sanctuary_anchor_for_archetype(&sanitized, StoryActorArchetype::TargetDummy)
        && seen_ids.insert("target_dummy".to_owned())
    {
        occupied_xy.push([pose.location_uu[0], pose.location_uu[1]]);
        spawns.push(StoryActorSpawn {
            id: "target_dummy".to_owned(),
            archetype: StoryActorArchetype::TargetDummy,
            feet_pos_uu: pose.location_uu,
            yaw_rad: pose.yaw_rad,
            anim_role: StoryAnimRole::Idle,
            anim_phase_offset_sec: 0.0,
            patrol_waypoints_uu: Vec::new(),
            patrol_speed_uu_per_sec: 0.0,
        });
    }

    // 3. Ambient Sanctuary Crowd (Crimson Raider guards + male/female citizens) distributed
    //    deterministically across discovered `WillowAIMoveNode` patrol loops.
    const AMBIENT_CYCLE: [StoryActorArchetype; 3] = [
        StoryActorArchetype::ResistanceFighter,
        StoryActorArchetype::CitizenMale,
        StoryActorArchetype::CitizenFemale,
    ];
    let max_ambient = config
        .max_ambient_crowd
        .min(MAX_STORY_ACTOR_INSTANCES.saturating_sub(spawns.len()));
    let max_per_loop = config.max_walkers_per_loop;

    if max_ambient > 0 && max_per_loop > 0 && !clean_loops.is_empty() {
        let mut loop_ambient_caps: Vec<usize> = Vec::with_capacity(clean_loops.len());
        for (loop_idx, (_, perim)) in clean_loops.iter().enumerate() {
            let reserved = usize::from(claptrap_claimed_loop == Some(loop_idx));
            let mut total_slots = 1usize;
            while total_slots < max_per_loop.saturating_add(reserved)
                && ((total_slots + 1) as f64) * min_spacing <= *perim
            {
                total_slots += 1;
            }
            let ambient_cap = total_slots
                .saturating_sub(reserved)
                .max(1)
                .min(max_per_loop);
            loop_ambient_caps.push(ambient_cap);
        }

        let mut ambient_spawned = 0usize;
        let mut guard_count = 0usize;
        let mut citizen_m_count = 0usize;
        let mut citizen_f_count = 0usize;

        'waves: for wave in 0..max_per_loop {
            for (loop_idx, (pts, perim)) in clean_loops.iter().enumerate() {
                if ambient_spawned >= max_ambient || spawns.len() >= MAX_STORY_ACTOR_INSTANCES {
                    break 'waves;
                }
                let ambient_cap = loop_ambient_caps[loop_idx];
                if wave >= ambient_cap {
                    continue;
                }
                let reserved = usize::from(claptrap_claimed_loop == Some(loop_idx));
                let total_slots = ambient_cap + reserved;
                let slot_idx = wave + reserved;
                let frac = (slot_idx as f64) / (total_slots as f64);
                let rotated = rotate_patrol_loop_to_fraction(pts, *perim, frac);
                if rotated.len() < 2 {
                    continue;
                }
                let start_pos = rotated[0];
                let start_xy = [start_pos[0], start_pos[1]];
                if occupied_xy
                    .iter()
                    .any(|&other| dist_xy_f64(other, start_xy) < SANCTUARY_SPAWN_DEDUP_RADIUS_UU)
                {
                    continue;
                }

                let archetype = AMBIENT_CYCLE[ambient_spawned % AMBIENT_CYCLE.len()];
                let id = match archetype {
                    StoryActorArchetype::ResistanceFighter => {
                        let id = format!("sanctuary_guard_{guard_count}");
                        guard_count += 1;
                        id
                    }
                    StoryActorArchetype::CitizenMale => {
                        let id = format!("sanctuary_citizen_m_{citizen_m_count}");
                        citizen_m_count += 1;
                        id
                    }
                    _ => {
                        let id = format!("sanctuary_citizen_f_{citizen_f_count}");
                        citizen_f_count += 1;
                        id
                    }
                };
                if !seen_ids.insert(id.clone()) {
                    continue;
                }

                let yaw_rad = heading_yaw_rad(rotated[0], rotated[1], 0.0);
                occupied_xy.push(start_xy);
                spawns.push(StoryActorSpawn {
                    id,
                    archetype,
                    feet_pos_uu: start_pos,
                    yaw_rad,
                    anim_role: StoryAnimRole::Move,
                    anim_phase_offset_sec: (spawns.len() as f32) * 0.43,
                    patrol_waypoints_uu: rotated,
                    patrol_speed_uu_per_sec: patrol_speed,
                });
                ambient_spawned += 1;
            }
        }
    }

    spawns
}

/// Evaluates the full Sanctuary hub roster (all anchored named NPCs, optional Firing Range Target
/// Dummy, and patrolling Crimson Raider guards & citizens) directly into ready-to-render
/// [`StoryActorDrawInstance`]s at `elapsed_sec` (**UNVERIFIED** host roster; zero hardcoded world
/// coordinates).
pub fn spawn_sanctuary_hub_actors(
    anchors: &CookedSanctuaryAnchors,
    elapsed_sec: f32,
) -> Vec<StoryActorDrawInstance> {
    build_sanctuary_crowd_spawns(anchors)
        .iter()
        .map(|spawn| spawn.to_draw_instance(elapsed_sec))
        .collect()
}

/// Per-frame draw descriptor for one world-space story NPC, early-game enemy, or boss instance.
/// BL2 elemental status-effect coating presets for skinned story actors and enemies
/// (**UNVERIFIED** clean-room host palette; not measured from live game shader constants).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum StatusEffectKind {
    /// No elemental coating (bit-identical neutral output).
    #[default]
    Neutral,
    /// Slag purple body glaze (BL2's signature purple debuff sheen).
    Slag,
    /// Incendiary / Burn fiery orange-red sheen.
    Burn,
    /// Shock electric-cyan arc sheen.
    Shock,
    /// Corrosive acid-green caustic glaze.
    Corrosive,
}

/// Linear RGB glaze colour for Slag status coating (**UNVERIFIED** host palette).
pub const STATUS_TINT_SLAG_RGB: [f32; 3] = [0.62, 0.10, 0.96];
/// Linear RGB glaze colour for Incendiary / Burn status coating (**UNVERIFIED** host palette).
pub const STATUS_TINT_BURN_RGB: [f32; 3] = [1.05, 0.30, 0.04];
/// Linear RGB glaze colour for Shock status coating (**UNVERIFIED** host palette).
pub const STATUS_TINT_SHOCK_RGB: [f32; 3] = [0.12, 0.72, 1.10];
/// Linear RGB glaze colour for Corrosive status coating (**UNVERIFIED** host palette).
pub const STATUS_TINT_CORROSIVE_RGB: [f32; 3] = [0.34, 0.98, 0.08];
/// Default linear RGB colour for cyan Fresnel shield-hit shell pulse (**UNVERIFIED** host palette).
pub const SHIELD_HIT_FRESNEL_CYAN_RGB: [f32; 3] = [0.10, 0.85, 1.20];
/// Default linear decay rate (per second) for Fresnel shield-hit shell flashes (`~0.29 s` pulse; **UNVERIFIED**).
pub const DEFAULT_SHIELD_HIT_DECAY_PER_SEC: f32 = 3.5;
/// Hard upper bound on tracked per-actor status visuals so callers that never invoke `prepare`
/// cannot grow `StoryActorLayer::status_visuals` without bound.
pub const MAX_STATUS_VISUAL_ENTRIES: usize = 256;

/// Per-actor elemental status coating + shield-hit Fresnel pulse state applied to a skinned actor
/// during [`StoryActorLayer::prepare`] / [`StoryActorLayer::prepare_with_shadow`] (**UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StatusEffectVisual {
    /// Active elemental status preset (`Neutral` clears the status glaze).
    pub kind: StatusEffectKind,
    /// Elemental body glaze strength in `0.0..=1.0` (`0.0` = neutral / bit-identical).
    pub coat_strength: f32,
    /// Fresnel shield-hit shell pulse strength in `0.0..=1.0` (`0.0` = off / bit-identical).
    pub shield_hit_pulse: f32,
    /// Linear RGB colour of the Fresnel shield-hit shell (defaults to [`SHIELD_HIT_FRESNEL_CYAN_RGB`]).
    pub shield_hit_rgb: [f32; 3],
    /// Optional automatic linear decay rate per second for `coat_strength` (`0.0` = sticky until cleared).
    pub coat_decay_per_sec: f32,
    /// Automatic linear decay rate per second for `shield_hit_pulse`.
    pub shield_decay_per_sec: f32,
}

impl Default for StatusEffectVisual {
    fn default() -> Self {
        Self::neutral()
    }
}

impl StatusEffectVisual {
    /// Strictly neutral visual (`[0.0; 4]` GPU uniforms; bit-identical to uncoated baseline).
    pub const fn neutral() -> Self {
        Self {
            kind: StatusEffectKind::Neutral,
            coat_strength: 0.0,
            shield_hit_pulse: 0.0,
            shield_hit_rgb: SHIELD_HIT_FRESNEL_CYAN_RGB,
            coat_decay_per_sec: 0.0,
            shield_decay_per_sec: DEFAULT_SHIELD_HIT_DECAY_PER_SEC,
        }
    }

    /// Purple Slag body glaze at `strength` (`0.0..=1.0`).
    pub fn slag(strength: f32) -> Self {
        Self {
            kind: StatusEffectKind::Slag,
            coat_strength: strength,
            ..Self::neutral()
        }
        .sanitized()
    }

    /// Fiery orange-red Burn body glaze at `strength` (`0.0..=1.0`).
    pub fn burn(strength: f32) -> Self {
        Self {
            kind: StatusEffectKind::Burn,
            coat_strength: strength,
            ..Self::neutral()
        }
        .sanitized()
    }

    /// Electric-cyan Shock body glaze at `strength` (`0.0..=1.0`).
    pub fn shock(strength: f32) -> Self {
        Self {
            kind: StatusEffectKind::Shock,
            coat_strength: strength,
            ..Self::neutral()
        }
        .sanitized()
    }

    /// Acid-green Corrosive body glaze at `strength` (`0.0..=1.0`).
    pub fn corrosive(strength: f32) -> Self {
        Self {
            kind: StatusEffectKind::Corrosive,
            coat_strength: strength,
            ..Self::neutral()
        }
        .sanitized()
    }

    /// Cyan Fresnel shield-hit shell pulse at `pulse` (`0.0..=1.0`) with automatic linear decay.
    pub fn shield_hit(pulse: f32) -> Self {
        Self {
            shield_hit_pulse: pulse,
            ..Self::neutral()
        }
        .sanitized()
    }

    /// Combines an active elemental status coating with a Fresnel shield-hit pulse (`0.0..=1.0`).
    pub fn with_shield_hit(mut self, pulse: f32) -> Self {
        self.shield_hit_pulse = pulse;
        self.sanitized()
    }

    /// Overrides the Fresnel shield-hit shell linear RGB colour.
    pub fn with_shield_hit_rgb(mut self, rgb: [f32; 3]) -> Self {
        self.shield_hit_rgb = rgb;
        self.sanitized()
    }

    /// Sets automatic linear decay rate (per second) for `coat_strength`.
    pub fn with_coat_decay_per_sec(mut self, rate: f32) -> Self {
        self.coat_decay_per_sec = rate;
        self.sanitized()
    }

    /// Sets automatic linear decay rate (per second) for `shield_hit_pulse`.
    pub fn with_shield_decay_per_sec(mut self, rate: f32) -> Self {
        self.shield_decay_per_sec = rate;
        self.sanitized()
    }

    /// Sanitizes all fields: clamps strengths to finite `0.0..=1.0`, RGB to finite `0.0..=16.0`,
    /// and decay rates to finite non-negative values.
    pub fn sanitized(self) -> Self {
        let clamp01 = |v: f32| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
        let clamp_rgb = |c: f32| if c.is_finite() { c.clamp(0.0, 16.0) } else { 0.0 };
        let clamp_rate = |r: f32| if r.is_finite() && r > 0.0 { r.min(64.0) } else { 0.0 };
        let coat_strength = if self.kind == StatusEffectKind::Neutral {
            0.0
        } else {
            clamp01(self.coat_strength)
        };
        let kind = if coat_strength <= 0.0 {
            StatusEffectKind::Neutral
        } else {
            self.kind
        };
        Self {
            kind,
            coat_strength,
            shield_hit_pulse: clamp01(self.shield_hit_pulse),
            shield_hit_rgb: [
                clamp_rgb(self.shield_hit_rgb[0]),
                clamp_rgb(self.shield_hit_rgb[1]),
                clamp_rgb(self.shield_hit_rgb[2]),
            ],
            coat_decay_per_sec: clamp_rate(self.coat_decay_per_sec),
            shield_decay_per_sec: clamp_rate(self.shield_decay_per_sec),
        }
    }

    /// Returns `true` when neither status glaze nor shield-hit Fresnel pulse is active.
    pub fn is_neutral(&self) -> bool {
        (self.kind == StatusEffectKind::Neutral || !(self.coat_strength > 0.0))
            && !(self.shield_hit_pulse > 0.0)
    }

    /// Advances automatic linear decay by `dt_sec` seconds (ignoring non-finite or non-positive dt).
    pub fn advance(&mut self, dt_sec: f32) {
        if !(dt_sec.is_finite() && dt_sec > 0.0) {
            return;
        }
        let dt = dt_sec.min(10.0);
        if self.coat_decay_per_sec > 0.0 && self.coat_strength > 0.0 {
            self.coat_strength = (self.coat_strength - self.coat_decay_per_sec * dt).max(0.0);
            if self.coat_strength <= 0.0 {
                self.kind = StatusEffectKind::Neutral;
            }
        }
        if self.shield_decay_per_sec > 0.0 && self.shield_hit_pulse > 0.0 {
            self.shield_hit_pulse =
                (self.shield_hit_pulse - self.shield_decay_per_sec * dt).max(0.0);
        }
    }

    /// Converts this status visual into `(status_tint, fresnel_rim)` GPU uniform `vec4<f32>` pairs.
    /// Neutral visuals always return `([0.0; 4], [0.0; 4])`.
    pub fn to_gpu_uniforms(&self) -> ([f32; 4], [f32; 4]) {
        let s = self.sanitized();
        let status_tint = match s.kind {
            StatusEffectKind::Neutral => [0.0; 4],
            StatusEffectKind::Slag => [
                STATUS_TINT_SLAG_RGB[0],
                STATUS_TINT_SLAG_RGB[1],
                STATUS_TINT_SLAG_RGB[2],
                s.coat_strength,
            ],
            StatusEffectKind::Burn => [
                STATUS_TINT_BURN_RGB[0],
                STATUS_TINT_BURN_RGB[1],
                STATUS_TINT_BURN_RGB[2],
                s.coat_strength,
            ],
            StatusEffectKind::Shock => [
                STATUS_TINT_SHOCK_RGB[0],
                STATUS_TINT_SHOCK_RGB[1],
                STATUS_TINT_SHOCK_RGB[2],
                s.coat_strength,
            ],
            StatusEffectKind::Corrosive => [
                STATUS_TINT_CORROSIVE_RGB[0],
                STATUS_TINT_CORROSIVE_RGB[1],
                STATUS_TINT_CORROSIVE_RGB[2],
                s.coat_strength,
            ],
        };
        let fresnel_rim = if s.shield_hit_pulse > 0.0 {
            [
                s.shield_hit_rgb[0],
                s.shield_hit_rgb[1],
                s.shield_hit_rgb[2],
                s.shield_hit_pulse,
            ]
        } else {
            [0.0; 4]
        };
        (status_tint, fresnel_rim)
    }
}

const DISSOLVE_MIN_SEC: f32 = 0.25;
const DISSOLVE_MAX_SEC: f32 = 6.0;
const DISSOLVE_RIM_PEAK_P: f32 = 0.35;
const DISSOLVE_FADE_START_P: f32 = 0.45;
const DISSOLVE_MAX_DT_SEC: f32 = 10.0;
const DISSOLVE_MAX_RGB: f32 = 16.0;
const HIT_REACTION_MAX_DECAY: f32 = 64.0;
const HIT_REACTION_NORMAL_FLINCH: f32 = 0.60;

#[inline]
fn clamp_finite_01(v: f32) -> f32 {
    if v.is_finite() { v.clamp(f32::from(0.0), f32::from(1.0)) } else { f32::from(0.0) }
}

#[inline]
fn clamp_finite_rgb(c: f32) -> f32 {
    if c.is_finite() { c.clamp(f32::from(0.0), DISSOLVE_MAX_RGB) } else { f32::from(0.0) }
}

/// Bounded, `Send` elemental death dissolve visual track ready for Wave 14C live-glue so killed
/// enemies char, melt, crack, or shatter smoothly over `~1.1–1.6 s` instead of popping out
/// instantly (**UNVERIFIED** clean-room host timings and rim palette).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ElementalDeathDissolveState {
    /// Active elemental death style controlling default duration and emissive rim tint.
    pub kind: ElementalDeathKind,
    /// Normalized dissolve progress in `0.0..=1.0` (`0.0` = fresh death, `1.0` = fully dissolved).
    pub progress: f32,
    /// Total dissolve duration in seconds (defaults to `1.1..=1.6 s` per element).
    pub duration_sec: f32,
    /// Elapsed dissolve time in seconds (`0.0..=duration_sec`).
    pub elapsed_sec: f32,
    /// Per-element linear HDR emissive rim tint `[r, g, b]`.
    pub emissive_rim_rgb: [f32; 3],
    /// Current rim glow intensity in `0.0..=1.0` (flares early and tapers toward completion).
    pub rim_intensity: f32,
    /// Final fade-out alpha in `0.0..=1.0` (`1.0` initially, reaching `0.0` at `progress == 1.0`).
    pub fade_alpha: f32,
}

impl ElementalDeathDissolveState {
    /// Starts a new dissolve track for `kind` using its default `~1.1–1.6 s` duration and rim tint.
    pub fn new(kind: ElementalDeathKind) -> Self {
        Self::with_duration(kind, kind.dissolve_duration_sec())
    }

    /// Starts a new dissolve track for `kind` with an explicit finite duration (clamped to `0.25..=6.0 s`).
    pub fn with_duration(kind: ElementalDeathKind, duration_sec: f32) -> Self {
        let dur = if duration_sec.is_finite() {
            duration_sec.clamp(DISSOLVE_MIN_SEC, DISSOLVE_MAX_SEC)
        } else {
            kind.dissolve_duration_sec()
        };
        let zero = f32::from(0.0);
        let one = f32::from(1.0);
        Self {
            kind,
            progress: zero,
            duration_sec: dur,
            elapsed_sec: zero,
            emissive_rim_rgb: kind.rim_color_rgb(),
            rim_intensity: zero,
            fade_alpha: one,
        }
    }

    /// Advances dissolve progress by `dt_sec` seconds (ignoring non-finite or non-positive dt;
    /// clamping hitch steps to `10.0 s`). Returns `true` when dissolve has completed.
    pub fn advance(&mut self, dt_sec: f32) -> bool {
        let zero = f32::from(0.0);
        let one = f32::from(1.0);
        if !(dt_sec.is_finite() && dt_sec > zero) {
            return self.is_complete();
        }
        let dur = if self.duration_sec.is_finite() && self.duration_sec >= DISSOLVE_MIN_SEC {
            self.duration_sec.min(DISSOLVE_MAX_SEC)
        } else {
            self.kind.dissolve_duration_sec()
        };
        self.duration_sec = dur;
        let prev = if self.elapsed_sec.is_finite() && self.elapsed_sec > zero { self.elapsed_sec } else { zero };
        self.elapsed_sec = (prev + dt_sec.min(DISSOLVE_MAX_DT_SEC)).min(dur);
        let p = (self.elapsed_sec / dur).clamp(zero, one);
        self.progress = p;
        // Rim flares quickly up to ~35% progress, then tapers smoothly as the mesh fades out.
        self.rim_intensity = if p < DISSOLVE_RIM_PEAK_P {
            (p / DISSOLVE_RIM_PEAK_P).clamp(zero, one)
        } else {
            (one - (p - DISSOLVE_RIM_PEAK_P) / (one - DISSOLVE_RIM_PEAK_P)).clamp(zero, one)
        };
        // Hold mostly solid during the first half of the elemental char/melt/crack, then fade smoothly.
        self.fade_alpha = if p <= DISSOLVE_FADE_START_P {
            one
        } else {
            let t = ((p - DISSOLVE_FADE_START_P) / (one - DISSOLVE_FADE_START_P)).clamp(zero, one);
            one - t * t * (f32::from(3.0) - f32::from(2.0) * t)
        };
        self.is_complete()
    }

    /// Returns `true` once dissolve progress has reached `1.0`.
    pub fn is_complete(&self) -> bool {
        self.progress >= f32::from(1.0)
    }

    /// Sanitizes all fields into finite bounded ranges.
    pub fn sanitized(self) -> Self {
        let dur = if self.duration_sec.is_finite() {
            self.duration_sec.clamp(DISSOLVE_MIN_SEC, DISSOLVE_MAX_SEC)
        } else {
            self.kind.dissolve_duration_sec()
        };
        let elapsed_sec = if self.elapsed_sec.is_finite() {
            self.elapsed_sec.clamp(f32::from(0.0), dur)
        } else {
            f32::from(0.0)
        };
        Self {
            kind: self.kind,
            progress: clamp_finite_01(self.progress),
            duration_sec: dur,
            elapsed_sec,
            emissive_rim_rgb: self.emissive_rim_rgb.map(clamp_finite_rgb),
            rim_intensity: clamp_finite_01(self.rim_intensity),
            fade_alpha: clamp_finite_01(self.fade_alpha),
        }
    }

    /// Returns `(emissive_rim_rgba, fade_alpha)` suitable for GPU uniform upload.
    pub fn to_dissolve_uniforms(&self) -> ([f32; 4], f32) {
        let s = self.sanitized();
        ([s.emissive_rim_rgb[0], s.emissive_rim_rgb[1], s.emissive_rim_rgb[2], s.rim_intensity], s.fade_alpha)
    }
}

/// Default decay rate (per second) for normal enemy hit-reaction flash & flinch (`~0.20 s`; **UNVERIFIED**).
pub const DEFAULT_HIT_REACTION_DECAY_PER_SEC: f32 = 5.0;
/// Default decay rate (per second) for critical-hit stagger flash & flinch (`~0.30 s`; **UNVERIFIED**).
pub const DEFAULT_CRIT_STAGGER_DECAY_PER_SEC: f32 = 3.35;
/// Default warm-white linear HDR flash colour for non-critical hits (**UNVERIFIED** host palette).
pub const HIT_REACTION_FLASH_RGB: [f32; 3] = [2.40, 2.25, 2.05];
/// Default golden-white linear HDR flash colour for critical-hit staggers (**UNVERIFIED** host palette).
pub const HIT_REACTION_CRIT_FLASH_RGB: [f32; 3] = [3.60, 2.65, 0.70];

/// Bounded, `Send` per-enemy directional hit-flinch, crit-stagger impulse, and emissive flash
/// descriptor ready for Wave 14C live-glue (**UNVERIFIED** clean-room host tuning).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EnemyHitReactionFlash {
    /// Linear HDR RGB flash tint applied while `flash_intensity > 0.0`.
    pub flash_rgb: [f32; 3],
    /// Current emissive flash intensity in `0.0..=1.0`.
    pub flash_intensity: f32,
    /// Unit actor-local directional flinch impulse vector (`[0.0; 3]` when idle).
    pub flinch_dir_local: [f32; 3],
    /// Current directional flinch / stagger impulse magnitude in `0.0..=1.0`.
    pub flinch_magnitude: f32,
    /// True when triggered by a critical hit (stronger flinch, golden tint, slower decay).
    pub crit_stagger: bool,
    /// Automatic linear decay rate per second.
    pub decay_per_sec: f32,
}

impl Default for EnemyHitReactionFlash {
    fn default() -> Self {
        Self::idle()
    }
}

impl EnemyHitReactionFlash {
    /// Strictly inactive idle state (zero flash, zero flinch).
    pub const fn idle() -> Self {
        Self {
            flash_rgb: HIT_REACTION_FLASH_RGB,
            flash_intensity: 0.0,
            flinch_dir_local: [0.0; 3],
            flinch_magnitude: 0.0,
            crit_stagger: false,
            decay_per_sec: DEFAULT_HIT_REACTION_DECAY_PER_SEC,
        }
    }

    /// Triggers a hit-reaction flash and directional flinch impulse. Non-finite or zero
    /// `hit_dir_local` safely falls back to `[0.0, 0.0, 0.0]`.
    pub fn trigger(hit_dir_local: [f32; 3], is_crit: bool, element_tint: Option<[f32; 3]>) -> Self {
        let len_sq = if hit_dir_local.iter().all(|c| c.is_finite()) {
            hit_dir_local.iter().map(|&c| f64::from(c) * f64::from(c)).sum::<f64>()
        } else {
            f64::from(0.0)
        };
        let dir = if len_sq > 1e-8 && len_sq.is_finite() {
            let inv = f64::from(1.0) / sqrt_f64(len_sq);
            hit_dir_local.map(|c| (f64::from(c) * inv) as f32)
        } else {
            [f32::from(0.0); 3]
        };
        let flash_rgb = match element_tint {
            Some(rgb) => rgb.map(clamp_finite_rgb),
            None if is_crit => HIT_REACTION_CRIT_FLASH_RGB,
            None => HIT_REACTION_FLASH_RGB,
        };
        Self {
            flash_rgb,
            flash_intensity: f32::from(1.0),
            flinch_dir_local: dir,
            flinch_magnitude: if is_crit { f32::from(1.0) } else { HIT_REACTION_NORMAL_FLINCH },
            crit_stagger: is_crit,
            decay_per_sec: if is_crit {
                DEFAULT_CRIT_STAGGER_DECAY_PER_SEC
            } else {
                DEFAULT_HIT_REACTION_DECAY_PER_SEC
            },
        }
    }

    /// Advances linear decay by `dt_sec` seconds (ignoring non-finite or non-positive dt).
    pub fn advance(&mut self, dt_sec: f32) {
        let zero = f32::from(0.0);
        if !(dt_sec.is_finite() && dt_sec > zero) {
            return;
        }
        let rate = if self.decay_per_sec.is_finite() && self.decay_per_sec > zero {
            self.decay_per_sec.min(HIT_REACTION_MAX_DECAY)
        } else {
            DEFAULT_HIT_REACTION_DECAY_PER_SEC
        };
        let step = rate * dt_sec.min(DISSOLVE_MAX_DT_SEC);
        self.flash_intensity = (self.flash_intensity - step).max(zero);
        self.flinch_magnitude = (self.flinch_magnitude - step).max(zero);
        if self.flash_intensity <= zero && self.flinch_magnitude <= zero {
            self.crit_stagger = false;
            self.flinch_dir_local = [zero; 3];
        }
    }

    /// Returns `true` while either emissive flash or flinch impulse remains active.
    pub fn is_active(&self) -> bool {
        let zero = f32::from(0.0);
        self.flash_intensity > zero || self.flinch_magnitude > zero
    }

    /// Returns the current actor-local directional flinch offset vector.
    pub fn flinch_offset(&self) -> [f32; 3] {
        let s = self.sanitized();
        s.flinch_dir_local.map(|d| d * s.flinch_magnitude)
    }

    /// Returns the current emissive RGB boost scaled by `flash_intensity`.
    pub fn emissive_boost_rgb(&self) -> [f32; 3] {
        let s = self.sanitized();
        s.flash_rgb.map(|c| c * s.flash_intensity)
    }

    /// Sanitizes all fields into finite bounded ranges.
    pub fn sanitized(self) -> Self {
        let clamp_dir = |d: f32| if d.is_finite() { d.clamp(-f32::from(1.0), f32::from(1.0)) } else { f32::from(0.0) };
        let decay_per_sec = if self.decay_per_sec.is_finite() && self.decay_per_sec > f32::from(0.0) {
            self.decay_per_sec.min(HIT_REACTION_MAX_DECAY)
        } else {
            DEFAULT_HIT_REACTION_DECAY_PER_SEC
        };
        Self {
            flash_rgb: self.flash_rgb.map(clamp_finite_rgb),
            flash_intensity: clamp_finite_01(self.flash_intensity),
            flinch_dir_local: self.flinch_dir_local.map(clamp_dir),
            flinch_magnitude: clamp_finite_01(self.flinch_magnitude),
            crit_stagger: self.crit_stagger,
            decay_per_sec,
        }
    }
}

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

/// Combat-specific animation roles beyond `ow_assets::story_cast::StoryAnimRole` for Bullymong /
/// Knuckle Dragger ranged rock throws, leap attacks, and Maya Phaselock suspension (**UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StoryCombatAnimRole {
    /// Bullymong / Knuckle Dragger rock-throw windup & release (`ThrowRock`, `Throw_Rock`, etc.).
    ThrowRock,
    /// Bullymong / Knuckle Dragger leap/pounce attack (`Leap`, `Pounce`, `Jump_Attack`, etc.).
    Leap,
    /// Suspended/floating enemy caught in Maya's Phaselock orb (`PhaseLock_Loop`, `Phaselock`, etc.).
    PhaselockLifted,
}

impl StoryCombatAnimRole {
    /// Canonical gameplay [`StoryAnimRole`] fallback when no dedicated combat clip is bound.
    pub const fn fallback_story_role(self) -> StoryAnimRole {
        match self {
            Self::ThrowRock | Self::Leap => StoryAnimRole::Attack,
            Self::PhaselockLifted => StoryAnimRole::HitReact,
        }
    }

    /// Returns `true` when this combat role clamps at its final keyframe (`Wrap::Clamp`) instead
    /// of looping (`Wrap::Loop`).
    pub const fn clamps_at_end(self) -> bool {
        matches!(self, Self::ThrowRock | Self::Leap)
    }

    /// Returns `true` if `clip_name` matches this combat animation role (ASCII case-insensitive).
    pub fn matches_clip_name(self, clip_name: &str) -> bool {
        let lower = clip_name.to_ascii_lowercase();
        match self {
            Self::ThrowRock => {
                lower.contains("throwrock")
                    || lower.contains("throw_rock")
                    || lower.contains("rock_throw")
                    || lower.contains("boulder")
            }
            Self::Leap => {
                lower.contains("leap")
                    || lower.contains("pounce")
                    || lower.contains("jump_attack")
                    || lower.contains("jumpattack")
            }
            Self::PhaselockLifted => {
                lower.contains("phaselock") || lower.contains("phase_lock")
            }
        }
    }
}

/// Maximum pending edge-triggered `AnimNotify_AkEvent` foley/audio events retained between drains
/// (host guard, **UNVERIFIED**).
pub const MAX_PENDING_ANIM_NOTIFY_AUDIO_EVENTS: usize = 256;

/// Maximum upward/downward pitch tilt (degrees) for Claptrap's `Bone_Body` / `Bone_Lens` look-at
/// when looking up at the player's eyes from his `60 uu` eye height (**UNVERIFIED** host polish).
pub const CLAPTRAP_LOOK_AT_MAX_PITCH_DEG: f32 = 18.0;

/// Claptrap's cooked eye lens height above feet (`Skel_ClapTrap` `Bone_Lens` bind Z ≈ `88.87 uu`)
/// used as the vertical origin for Claptrap's fallback upward/downward look-at pitch (**UNVERIFIED**
/// host calibration).
const CLAPTRAP_EYE_HEIGHT_UU: f64 = 89.0;

/// Exponential damping time constant (seconds) for Claptrap's smooth frame-rate-invariant look-at
/// pitch tilt (`alpha = 1 - exp(-dt / tau)`; **UNVERIFIED** host polish).
const CLAPTRAP_LOOK_AT_PITCH_TAU_SEC: f64 = 0.12;

/// Exponential blend-in time constant (seconds) for per-actor `SkelControlLookAt` activation
/// (**UNVERIFIED** host smoothing approximating UE3 `BlendInTime`).
const LOOK_AT_BLEND_IN_TAU_SEC: f64 = 0.14;

/// Exponential blend-out time constant (seconds) when a look-at target leaves the front cone or
/// is cleared, preventing snaps across the 180-degree behind-the-back seam (**UNVERIFIED** host
/// smoothing approximating UE3 `OutOfRangeBlendTime` / `BlendOutTime`).
const LOOK_AT_BLEND_OUT_TAU_SEC: f64 = 0.18;

/// Fallback target location smoothing speed (1/s) when controls do not override
/// `TargetLocationInterpSpeed` (**UNVERIFIED** host smoothing).
const LOOK_AT_DEFAULT_INTERP_SPEED: f64 = 10.0;

/// Edge-triggered cooked `AnimNotify_AkEvent` foley/audio trigger emitted by [`StoryActorLayer`]
/// when an actor's clip playback crosses a notify timestamp (**UNVERIFIED** in the running game).
#[derive(Debug, Clone, PartialEq)]
pub struct AnimNotifyAudioEvent {
    pub actor_id: String,
    pub event_name: String,
    pub position_uu: [f32; 3],
    pub bone_name: Option<String>,
    pub notify_time_sec: f32,
}

/// Optional per-actor pose/clock/prop overrides applied inside [`StoryActorLayer`] without breaking
/// [`StoryActorDrawInstance`] struct literals in sibling modules (**UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct StoryActorPoseOverride {
    /// Optional monotonic animation clock override (seconds) so Wave G2 can drive real `Death`
    /// collapse, `HitReact` stagger, `Run`, or `Idle` progress instead of freezing at `0.0`.
    pub anim_time_override: Option<f32>,
    /// Optional world-space pitch angle (degrees, UE3 convention).
    pub pitch_deg: f32,
    /// Optional world-space roll angle (degrees, UE3 convention).
    pub roll_deg: f32,
    /// Optional extended combat animation role (`ThrowRock`, `Leap`, `PhaselockLifted`).
    pub combat_role: Option<StoryCombatAnimRole>,
    /// Optional explicit 3D held prop (`ClaptrapEye`, `Shovel`, `EchoDevice`, etc.).
    pub held_prop: Option<StoryHeldPropKind>,
}

/// High-level story actor pose descriptor carrying pitch/roll, extended combat roles, monotonic
/// animation clock overrides, and held prop selection cleanly for Wave G2 integration.
#[derive(Debug, Clone, PartialEq)]
pub struct StoryActorPose {
    pub id: String,
    pub archetype: StoryActorArchetype,
    pub feet_pos_uu: [f32; 3],
    pub yaw_rad: f32,
    pub pitch_deg: f32,
    pub roll_deg: f32,
    pub scale_mul: f32,
    pub anim_role: StoryAnimRole,
    pub combat_role: Option<StoryCombatAnimRole>,
    pub anim_time_sec: f32,
    pub anim_time_override: Option<f32>,
    pub visible: bool,
    pub emissive_tint: [f32; 3],
    pub matinee_driven: bool,
    pub held_prop: Option<StoryHeldPropKind>,
}

impl StoryActorPose {
    pub fn to_draw_instance(&self) -> StoryActorDrawInstance {
        StoryActorDrawInstance {
            id: self.id.clone(),
            archetype: self.archetype,
            feet_pos_uu: self.feet_pos_uu,
            yaw_rad: self.yaw_rad,
            scale_mul: self.scale_mul,
            anim_role: self.anim_role,
            anim_time_sec: self.anim_time_override.unwrap_or(self.anim_time_sec),
            visible: self.visible,
            emissive_tint: self.emissive_tint,
            matinee_driven: self.matinee_driven,
        }
    }

    pub fn apply_overrides_to_layer(&self, layer: &mut StoryActorLayer) {
        layer.set_actor_pose_override(
            self.id.clone(),
            StoryActorPoseOverride {
                anim_time_override: self.anim_time_override,
                pitch_deg: self.pitch_deg,
                roll_deg: self.roll_deg,
                combat_role: self.combat_role,
                held_prop: self.held_prop,
            },
        );
    }

    /// Applies this pose's overrides AND an optional world-space `look_at_target_uu` onto `layer`
    /// (additive companion to [`Self::apply_overrides_to_layer`] preserving struct-literal
    /// backwards compatibility).
    pub fn apply_overrides_to_layer_with_look_at(
        &self,
        layer: &mut StoryActorLayer,
        look_at_target_uu: Option<[f32; 3]>,
    ) {
        self.apply_overrides_to_layer(layer);
        layer.set_actor_look_at_target(self.id.clone(), look_at_target_uu);
    }
}

/// Computes a 3D world matrix for a standalone pickup prop (e.g. dropped `ClaptrapEye`) with
/// gentle idle hover bob and yaw spin (**UNVERIFIED**).
pub fn compute_world_pickup_prop_matrix(
    world_pos_uu: [f32; 3],
    yaw_rad: f32,
    elapsed_sec: f32,
    scale: f32,
) -> Option<Mat4> {
    if !world_pos_uu.iter().all(|c| c.is_finite())
        || !yaw_rad.is_finite()
        || !(scale.is_finite() && scale > 0.0)
    {
        return None;
    }
    let t = if elapsed_sec.is_finite() && elapsed_sec >= 0.0 {
        f64::from(elapsed_sec)
    } else {
        0.0
    };
    let bob_z = 4.5 * sin_f64(t * 2.6);
    let spin_yaw = f64::from(yaw_rad) + t * 1.4;
    let pos = [
        world_pos_uu[0],
        world_pos_uu[1],
        (f64::from(world_pos_uu[2]) + bob_z) as f32,
    ];
    story_actor_world_matrix(pos, spin_yaw as f32, scale, 0.0)
}

/// Variant of [`story_actor_world_matrix`] supporting non-zero `pitch_deg` and `roll_deg`
/// (UE3 intrinsic yaw -> pitch -> roll convention). Reduces identically to
/// [`story_actor_world_matrix`] when `pitch_deg == 0.0 && roll_deg == 0.0`.
pub fn story_actor_world_matrix_with_pitch_roll(
    feet_pos_uu: [f32; 3],
    yaw_rad: f32,
    pitch_deg: f32,
    roll_deg: f32,
    scale: f32,
    ground_offset_z_uu: f32,
) -> Option<Mat4> {
    if !pitch_deg.is_finite() || !roll_deg.is_finite() {
        return None;
    }
    if pitch_deg.abs() < 1e-6 && roll_deg.abs() < 1e-6 {
        return story_actor_world_matrix(feet_pos_uu, yaw_rad, scale, ground_offset_z_uu);
    }
    if !feet_pos_uu.iter().all(|c| c.is_finite())
        || !yaw_rad.is_finite()
        || !(scale.is_finite() && scale > 0.0)
        || !ground_offset_z_uu.is_finite()
    {
        return None;
    }
    let y = f64::from(yaw_rad);
    let p = f64::from(pitch_deg).to_radians();
    let r = f64::from(roll_deg).to_radians();
    let s = f64::from(scale);
    let (sy, cy) = (sin_f64(y), cos_f64(y));
    let (sp, cp) = (sin_f64(p), cos_f64(p));
    let (sr, cr) = (sin_f64(r), cos_f64(r));

    // UE3 row-vector basis (R_roll * R_pitch * R_yaw):
    // Row 0 (+X forward): [cp*cy, cp*sy, sp]
    // Row 1 (+Y right):   [sr*sp*cy - cr*sy, sr*sp*sy + cr*cy, -sr*cp]
    // Row 2 (+Z up):      [-cr*sp*cy - sr*sy, -cr*sp*sy + sr*cy, cr*cp]
    let origin_z = f64::from(feet_pos_uu[2]) - f64::from(ground_offset_z_uu) * s;
    let affine = Affine {
        rows: [
            [cp * cy * s, cp * sy * s, sp * s],
            [
                (sr * sp * cy - cr * sy) * s,
                (sr * sp * sy + cr * cy) * s,
                (-sr * cp) * s,
            ],
            [
                (-cr * sp * cy - sr * sy) * s,
                (-cr * sp * sy + sr * cy) * s,
                (cr * cp) * s,
            ],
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
        StoryActorArchetype::CorporalReiss => [0.34, 0.20, 0.16],
        StoryActorArchetype::BanditBruiser => [0.48, 0.22, 0.18],
        StoryActorArchetype::BanditMidget => [0.56, 0.28, 0.20],
        StoryActorArchetype::BigBertha => [0.32, 0.30, 0.26],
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
    allow_instance: impl Fn(&StoryActorDrawInstance) -> bool,
) -> Vec<usize> {
    if instances.is_empty() || max_total == 0 || max_per_archetype == 0 {
        return Vec::new();
    }
    let valid_eye = camera_eye_uu.filter(|e| e.iter().all(|c| c.is_finite()));
    let mut candidates: Vec<(u8, f64, usize)> = Vec::with_capacity(instances.len());
    for (idx, inst) in instances.iter().enumerate() {
        if !inst.visible
            || !allow_instance(inst)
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
fn select_story_clip_with_role<'a>(
    clips: &'a DetMap<StoryAnimRole, BoundClip>,
    requested: StoryAnimRole,
) -> Option<(StoryAnimRole, &'a BoundClip)> {
    let allow_clip = |clip: &BoundClip| -> bool {
        if requested == StoryAnimRole::BlindIdle {
            let lower = clip.name.to_ascii_lowercase();
            !(lower.contains("dance") || lower.contains("donut") || lower.contains("flip_bird"))
        } else {
            true
        }
    };
    if let Some(clip) = clips.get(&requested)
        && allow_clip(clip)
    {
        return Some((requested, clip));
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
        if let Some(clip) = clips.get(&sec)
            && allow_clip(clip)
        {
            return Some((sec, clip));
        }
    }
    if requested != StoryAnimRole::Idle
        && let Some(idle) = clips.get(&StoryAnimRole::Idle)
        && allow_clip(idle)
    {
        return Some((StoryAnimRole::Idle, idle));
    }
    for &role in StoryAnimRole::ALL {
        if let Some(clip) = clips.get(&role)
            && allow_clip(clip)
        {
            return Some((role, clip));
        }
    }
    clips
        .iter()
        .find(|(_, c)| allow_clip(c))
        .map(|(&r, c)| (r, c))
}

pub fn select_story_clip<'a>(
    clips: &'a DetMap<StoryAnimRole, BoundClip>,
    requested: StoryAnimRole,
) -> Option<&'a BoundClip> {
    select_story_clip_with_role(clips, requested).map(|(_, clip)| clip)
}

/// Returns `(sanitized_time_sec, wrap_mode)` for `role` and `anim_time_sec`:
/// [`StoryAnimRole::Death`], [`StoryAnimRole::HitReact`], and one-shot cinematics / scripted beats
/// ([`StoryAnimRole::TitleCard`], [`StoryAnimRole::EyeRip`], [`StoryAnimRole::EyeRipVictim`],
/// [`StoryAnimRole::IntroDig`], [`StoryAnimRole::IntroSpeech`], [`StoryAnimRole::DoorEnter`])
/// clamp at their final frame (`Wrap::Clamp`), all looping gameplay roles loop (`Wrap::Loop`),
/// and non-finite or negative times sanitize to `0.0` (**UNVERIFIED** host rule).
pub fn story_anim_playback(role: StoryAnimRole, anim_time_sec: f32) -> (f64, Wrap) {
    let wrap = if role.clamps_at_end()
        || matches!(
            role,
            StoryAnimRole::TitleCard
                | StoryAnimRole::EyeRip
                | StoryAnimRole::EyeRipVictim
                | StoryAnimRole::IntroDig
                | StoryAnimRole::IntroSpeech
                | StoryAnimRole::DoorEnter
        )
    {
        Wrap::Clamp
    } else {
        Wrap::Loop
    };
    let t = if anim_time_sec.is_finite() && anim_time_sec >= 0.0 {
        f64::from(anim_time_sec)
    } else {
        0.0
    };
    (t, wrap)
}

/// Orders requested story archetypes so `Claptrap` always decodes and streams FIRST for Frame-0
/// opening visibility, deduplicating while preserving relative order of all other archetypes.
pub fn prioritize_story_cast_archetypes(
    archetypes: &[StoryActorArchetype],
) -> Vec<StoryActorArchetype> {
    let mut out = Vec::with_capacity(archetypes.len());
    if archetypes.contains(&StoryActorArchetype::Claptrap) {
        out.push(StoryActorArchetype::Claptrap);
    }
    for &arch in archetypes {
        if !out.contains(&arch) {
            out.push(arch);
        }
    }
    out
}

enum StoryCastStreamMsg {
    Loaded(StoryActorArchetype, LoadedStoryActorAsset),
    Done,
}

/// Non-blocking streaming handle receiving decoded opening-campaign story actor assets
/// incrementally from a background `"ow-story-cast"` worker thread (Claptrap FIRST for Frame-0
/// opening visibility!).
pub struct StoryCastLoadHandle {
    rx: mpsc::Receiver<StoryCastStreamMsg>,
    buffered: DetMap<StoryActorArchetype, LoadedStoryActorAsset>,
    done: bool,
    taken: bool,
}

impl StoryCastLoadHandle {
    /// Drains all newly decoded `(StoryActorArchetype, LoadedStoryActorAsset)` entries currently
    /// ready without blocking. Callers may ingest each archetype immediately (e.g. Claptrap on
    /// Frame 0) while remaining archetypes continue decoding in the background.
    pub fn try_recv_ready(&mut self) -> Vec<(StoryActorArchetype, LoadedStoryActorAsset)> {
        let mut ready = Vec::new();
        if !self.buffered.is_empty() {
            ready.extend(std::mem::take(&mut self.buffered));
        }
        if self.done {
            return ready;
        }
        loop {
            match self.rx.try_recv() {
                Ok(StoryCastStreamMsg::Loaded(arch, asset)) => ready.push((arch, asset)),
                Ok(StoryCastStreamMsg::Done) | Err(mpsc::TryRecvError::Disconnected) => {
                    self.done = true;
                    break;
                }
                Err(mpsc::TryRecvError::Empty) => break,
            }
        }
        ready
    }

    /// Backwards-compatible non-blocking poll returning `Some(cast)` once all requested archetypes
    /// have finished streaming, or `None` while still loading or already taken.
    pub fn try_take(&mut self) -> Option<DetMap<StoryActorArchetype, LoadedStoryActorAsset>> {
        if self.taken {
            return None;
        }
        while !self.done {
            match self.rx.try_recv() {
                Ok(StoryCastStreamMsg::Loaded(arch, asset)) => {
                    self.buffered.insert(arch, asset);
                }
                Ok(StoryCastStreamMsg::Done) | Err(mpsc::TryRecvError::Disconnected) => {
                    self.done = true;
                }
                Err(mpsc::TryRecvError::Empty) => return None,
            }
        }
        self.taken = true;
        Some(std::mem::take(&mut self.buffered))
    }

    /// Returns `true` while the background worker has not yet finished streaming or disconnected.
    pub fn is_pending(&self) -> bool {
        !self.done
    }
}

/// Spawns a background `"ow-story-cast"` thread streaming decoded archetypes incrementally (always
/// decoding and sending `StoryActorArchetype::Claptrap` FIRST before the rest of the map cast!).
pub fn spawn_story_cast_loader(
    cooked_dir: PathBuf,
    map_stem: String,
    archetypes: Vec<StoryActorArchetype>,
) -> StoryCastLoadHandle {
    let (tx, rx) = mpsc::channel();
    let ordered = prioritize_story_cast_archetypes(&archetypes);
    if ordered.is_empty() {
        let _ = tx.send(StoryCastStreamMsg::Done);
        return StoryCastLoadHandle {
            rx,
            buffered: DetMap::new(),
            done: false,
            taken: false,
        };
    }
    let spawned = std::thread::Builder::new()
        .name("ow-story-cast".into())
        .spawn(move || {
            // Stream each archetype individually in priority order (Claptrap FIRST!) so each
            // decoded character becomes drawable immediately without blocking behind the rest.
            for arch in ordered {
                let single = load_story_cast_for_map(&cooked_dir, &map_stem, &[arch]);
                for (loaded_arch, asset) in single {
                    if tx
                        .send(StoryCastStreamMsg::Loaded(loaded_arch, asset))
                        .is_err()
                    {
                        return;
                    }
                }
            }
            let _ = tx.send(StoryCastStreamMsg::Done);
        });
    let err = spawned.is_err();
    StoryCastLoadHandle {
        rx,
        buffered: DetMap::new(),
        done: err,
        taken: err,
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

/// Duration (seconds) of smooth bone-space animation cross-fading between gameplay clip roles
/// (e.g. `Idle` -> `Move`, `Move` -> `Talk`, `Idle` -> `Attack`, `IntroDig` -> `Idle`;
/// **UNVERIFIED** host polish).
pub const CROSSFADE_DURATION_SEC: f32 = 0.18;

/// Single-frame 3D displacement threshold (uu) above which an actor is treated as having
/// teleported, skipping animation cross-fading and wheel-spin accumulation (**UNVERIFIED** host
/// heuristic).
pub const CROSSFADE_TELEPORT_DIST_UU: f32 = 250.0;

/// Nominal wheel radius (uu) used to convert Claptrap's horizontal ground travel into procedural
/// wheel roll angle (`d_angle = dist_uu / (CLAPTRAP_WHEEL_RADIUS_UU * scale)`; **UNVERIFIED**
/// host calibration).
pub const CLAPTRAP_WHEEL_RADIUS_UU: f32 = 14.0;

/// Minimum horizontal speed (uu/s) before Claptrap's procedural wheel rotation accumulates
/// (**UNVERIFIED** host calibration).
pub const CLAPTRAP_WHEEL_MIN_SPEED_UU_PER_SEC: f32 = 5.0;

/// Returns `true` for explicit cinematic/title-card roles that must cut directly to their target
/// pose without blending from the preceding gameplay clip (**UNVERIFIED** host rule).
pub const fn is_cinematic_cut_role(role: StoryAnimRole) -> bool {
    matches!(
        role,
        StoryAnimRole::EyeRip | StoryAnimRole::EyeRipVictim | StoryAnimRole::TitleCard
    )
}

/// Shortest-hemisphere spherical linear interpolation (falling back to normalized lerp when two
/// quaternions are nearly collinear) in `f64`, routing all roots and trigonometry through
/// [`ow_core::num`] (**UNVERIFIED** host cross-fade helper).
pub fn slerp_quat_shortest(a: Quat, b: Quat, alpha: f64) -> Option<Quat> {
    if !alpha.is_finite() {
        return None;
    }
    let qa = quat_normalize(a)?;
    let mut qb = quat_normalize(b)?;
    let mut d = quat_dot(qa, qb);
    if !d.is_finite() {
        return None;
    }
    if d < 0.0 {
        qb = qb.map(|c| -c);
        d = -d;
    }
    let t = alpha.clamp(0.0, 1.0);
    if t <= 0.0 {
        return Some(qa);
    }
    if t >= 1.0 {
        return Some(qb);
    }
    if d > 0.9995 {
        return nlerp(qa, qb, t);
    }
    let theta = acos_f64(d.clamp(0.0, 1.0));
    let sin_theta = sin_f64(theta);
    if !sin_theta.is_finite() || sin_theta.abs() <= 1e-8 {
        return nlerp(qa, qb, t);
    }
    let w0 = sin_f64((1.0 - t) * theta) / sin_theta;
    let w1 = sin_f64(t * theta) / sin_theta;
    quat_normalize([
        qa[0] * w0 + qb[0] * w1,
        qa[1] * w0 + qb[1] * w1,
        qa[2] * w0 + qb[2] * w1,
        qa[3] * w0 + qb[3] * w1,
    ])
}

/// Blends two same-length bone-local poses (`from` -> `to`) by `alpha in 0.0..=1.0` using linear
/// translation interpolation and shortest-hemisphere quaternion SLERP ([`slerp_quat_shortest`];
/// **UNVERIFIED** host cross-fade helper).
pub fn blend_pose_locals(from: &[Local], to: &[Local], alpha: f64) -> Vec<Local> {
    if from.len() != to.len() || !alpha.is_finite() || alpha >= 1.0 {
        return to.to_vec();
    }
    if alpha <= 0.0 {
        return from.to_vec();
    }
    let t = alpha.clamp(0.0, 1.0);
    let one_minus_t = 1.0 - t;
    from.iter()
        .zip(to.iter())
        .map(|(a, b)| {
            let rotation = slerp_quat_shortest(a.rotation, b.rotation, t).unwrap_or(b.rotation);
            let translation = [
                a.translation[0] * one_minus_t + b.translation[0] * t,
                a.translation[1] * one_minus_t + b.translation[1] * t,
                a.translation[2] * one_minus_t + b.translation[2] * t,
            ];
            Local {
                rotation,
                translation,
            }
        })
        .collect()
}

/// Locates Claptrap's spinning wheel/tire bone inside `skeleton` by ASCII case-insensitive name
/// (`*wheel*` / `*tire*` / `*tyre*`), explicitly excluding structural chassis pivots such as
/// `Bone_WheelFulcrum` / `*mount*` / `*fork*` / `*strut*` so spinning the wheel never flips his
/// body (**UNVERIFIED** host heuristic).
pub fn locate_claptrap_wheel_bone(skeleton: &Skeleton) -> Option<usize> {
    let n = skeleton.bone_count();
    if n == 0 {
        return None;
    }
    let mut has_child = vec![false; n];
    for parent in &skeleton.parents {
        if let Some(p) = *parent
            && p < n
        {
            has_child[p] = true;
        }
    }
    let mut best: Option<(u8, bool, usize, usize)> = None;
    for (idx, name) in skeleton.names.iter().enumerate() {
        let lower = name.to_ascii_lowercase();
        let is_wheel_name =
            lower.contains("wheel") || lower.contains("tire") || lower.contains("tyre");
        if !is_wheel_name {
            continue;
        }
        // Never spin structural suspension/fulcrum/steering pivots that carry the chassis or axle.
        if lower.contains("fulcrum")
            || lower.contains("yaw")
            || lower.contains("steer")
            || lower.contains("mount")
            || lower.contains("fork")
            || lower.contains("strut")
            || lower.contains("suspension")
            || lower.contains("fender")
        {
            continue;
        }
        let is_leaf = !has_child[idx];
        let exact = matches!(
            lower.as_str(),
            "bone_wheel" | "wheel" | "tire" | "bone_tire" | "wheel_bone" | "tire_bone"
        );
        let tier: u8 = if exact { 0 } else if is_leaf { 1 } else { 2 };
        let mut depth = 0usize;
        let mut cur = skeleton.parents[idx];
        let mut guard = 0usize;
        while let Some(p) = cur {
            depth += 1;
            guard += 1;
            if guard > n {
                break;
            }
            cur = skeleton.parents.get(p).copied().flatten();
        }
        let better = match best {
            None => true,
            Some((best_tier, best_leaf, best_depth, best_idx)) => {
                (tier, !is_leaf, std::cmp::Reverse(depth), idx)
                    < (best_tier, !best_leaf, std::cmp::Reverse(best_depth), best_idx)
            }
        };
        if better {
            best = Some((tier, is_leaf, depth, idx));
        }
    }
    best.map(|(_, _, _, idx)| idx)
}

/// Computes the signed procedural wheel roll increment (radians) for a horizontal displacement
/// from `prev_xy_uu` to `curr_xy_uu` over `dt_sec`, returning `0.0` when stationary
/// (`horizontal_speed <= CLAPTRAP_WHEEL_MIN_SPEED_UU_PER_SEC`), teleported, or given non-finite /
/// non-positive inputs (**UNVERIFIED** host calibration).
pub fn claptrap_wheel_delta_angle_rad(
    prev_xy_uu: [f32; 2],
    curr_xy_uu: [f32; 2],
    yaw_rad: f32,
    scale: f32,
    dt_sec: f32,
) -> f64 {
    if !prev_xy_uu.iter().all(|c| c.is_finite())
        || !curr_xy_uu.iter().all(|c| c.is_finite())
        || !yaw_rad.is_finite()
        || !(scale.is_finite() && scale > 0.0)
        || !(dt_sec.is_finite() && dt_sec > 0.0)
    {
        return 0.0;
    }
    let dx = f64::from(curr_xy_uu[0]) - f64::from(prev_xy_uu[0]);
    let dy = f64::from(curr_xy_uu[1]) - f64::from(prev_xy_uu[1]);
    let dist_xy = sqrt_f64(dx * dx + dy * dy);
    if !dist_xy.is_finite() || dist_xy <= 1e-6 || dist_xy > f64::from(CROSSFADE_TELEPORT_DIST_UU) {
        return 0.0;
    }
    let speed = dist_xy / f64::from(dt_sec);
    if !speed.is_finite() || speed <= f64::from(CLAPTRAP_WHEEL_MIN_SPEED_UU_PER_SEC) {
        return 0.0;
    }
    let radius = f64::from(CLAPTRAP_WHEEL_RADIUS_UU) * f64::from(scale);
    if !radius.is_finite() || radius <= 1e-3 {
        return 0.0;
    }
    let yaw = f64::from(yaw_rad);
    let fwd_dot = dx * cos_f64(yaw) + dy * sin_f64(yaw);
    let sign = if fwd_dot < -1e-4 { -1.0 } else { 1.0 };
    let delta = sign * (dist_xy / radius);
    if delta.is_finite() { delta } else { 0.0 }
}

/// Applies a procedural roll rotation `angle_rad` around model-space `+Y` (actor right / wheel
/// axle, rolling forward along `+X`) onto `locals[wheel_bone_idx]`, accounting for arbitrary
/// parent bone axis conversions such as Claptrap's `Bone_ROOT` / `Bone_WheelFulcrum`
/// (**UNVERIFIED** host polish).
pub fn apply_wheel_spin_to_pose(
    skeleton: &Skeleton,
    wheel_bone_idx: usize,
    locals: &mut [Local],
    angle_rad: f64,
) -> bool {
    let n = skeleton.bone_count();
    if wheel_bone_idx >= n
        || locals.len() != n
        || !angle_rad.is_finite()
        || angle_rad.abs() <= 1e-9
    {
        return false;
    }
    // Compose only the ancestor chain of `wheel_bone_idx` to recover its parent's model-space basis.
    let mut ancestors: Vec<usize> = Vec::new();
    let mut cur = skeleton.parents[wheel_bone_idx];
    while let Some(p) = cur {
        if p >= n || ancestors.len() >= n {
            return false;
        }
        ancestors.push(p);
        cur = skeleton.parents[p];
    }
    ancestors.reverse();

    let mut parent_model = Affine::IDENTITY;
    for a in ancestors {
        let Some(local_aff) = anim_affine(locals[a].rotation, locals[a].translation) else {
            return false;
        };
        parent_model = local_aff.then(&parent_model);
    }
    // Express model-space `+Y = [0, 1, 0]` inside the parent's local frame (`[0, 1, 0] * R_parent^T`).
    let axis_raw = [
        parent_model.rows[0][1],
        parent_model.rows[1][1],
        parent_model.rows[2][1],
    ];
    let axis_len = sqrt_f64(
        axis_raw[0] * axis_raw[0] + axis_raw[1] * axis_raw[1] + axis_raw[2] * axis_raw[2],
    );
    if !axis_len.is_finite() || axis_len <= 1e-8 {
        return false;
    }
    let inv = 1.0 / axis_len;
    let axis = [axis_raw[0] * inv, axis_raw[1] * inv, axis_raw[2] * inv];
    let half = angle_rad * 0.5;
    let s = sin_f64(half);
    let c = cos_f64(half);
    let q_spin = [axis[0] * s, axis[1] * s, axis[2] * s, c];
    let Some(rotated) = quat_normalize(quat_mul(q_spin, locals[wheel_bone_idx].rotation)) else {
        return false;
    };
    locals[wheel_bone_idx].rotation = rotated;
    true
}

/// Applies a clamped upward/downward look-at pitch `pitch_rad` (positive = tilt forward `+X` axis
/// UPWARD toward `+Z`) onto `bone_idx` around model-space `+Y` (actor right axis), verifying sign
/// directly against model `+X` so positive pitch always tilts upward (**UNVERIFIED** host polish).
pub fn apply_claptrap_look_pitch_to_bone(
    skeleton: &Skeleton,
    bone_idx: usize,
    locals: &mut [Local],
    pitch_rad: f64,
) -> bool {
    let n = skeleton.bone_count();
    let max_rad = f64::from(CLAPTRAP_LOOK_AT_MAX_PITCH_DEG).to_radians();
    if bone_idx >= n
        || locals.len() != n
        || !pitch_rad.is_finite()
        || pitch_rad.abs() <= 1e-6
    {
        return false;
    }
    let clamped_pitch = pitch_rad.clamp(-max_rad, max_rad);
    let mut ancestors: Vec<usize> = Vec::new();
    let mut cur = skeleton.parents[bone_idx];
    while let Some(p) = cur {
        if p >= n || ancestors.len() >= n {
            return false;
        }
        ancestors.push(p);
        cur = skeleton.parents[p];
    }
    ancestors.reverse();

    let mut parent_model = Affine::IDENTITY;
    for a in ancestors {
        let Some(local_aff) = anim_affine(locals[a].rotation, locals[a].translation) else {
            return false;
        };
        parent_model = local_aff.then(&parent_model);
    }
    let Some(base_local_aff) = anim_affine(locals[bone_idx].rotation, locals[bone_idx].translation)
    else {
        return false;
    };
    let base_bone_model = base_local_aff.then(&parent_model);
    // Express model-space `+Y = [0, 1, 0]` inside the parent's local frame (`[0, 1, 0] * R_parent^T`).
    let axis_raw = [
        parent_model.rows[0][1],
        parent_model.rows[1][1],
        parent_model.rows[2][1],
    ];
    let axis_len = sqrt_f64(
        axis_raw[0] * axis_raw[0] + axis_raw[1] * axis_raw[1] + axis_raw[2] * axis_raw[2],
    );
    if !axis_len.is_finite() || axis_len <= 1e-8 {
        return false;
    }
    let inv = 1.0 / axis_len;
    let axis = [axis_raw[0] * inv, axis_raw[1] * inv, axis_raw[2] * inv];
    let half = clamped_pitch.abs() * 0.5;
    let s = sin_f64(half);
    let c = cos_f64(half);
    let q_pos = [axis[0] * s, axis[1] * s, axis[2] * s, c];
    let q_neg = [-axis[0] * s, -axis[1] * s, -axis[2] * s, c];
    let cand_pos = quat_normalize(quat_mul(q_pos, locals[bone_idx].rotation));
    let cand_neg = quat_normalize(quat_mul(q_neg, locals[bone_idx].rotation));

    // Measure which candidate tilts the bone's forward model direction (`+X` in model space mapped
    // into bone local space) UPWARD (`+Z`) for `clamped_pitch > 0`, or DOWNWARD (`-Z`) for `< 0`.
    let base_fwd_local = [
        base_bone_model.rows[0][0],
        base_bone_model.rows[1][0],
        base_bone_model.rows[2][0],
    ];
    let z_after = |q_opt: Option<Quat>| -> f64 {
        let Some(q) = q_opt else {
            return 0.0;
        };
        let Some(la) = anim_affine(q, locals[bone_idx].translation) else {
            return 0.0;
        };
        let bm = la.then(&parent_model);
        base_fwd_local[0] * bm.rows[0][2]
            + base_fwd_local[1] * bm.rows[1][2]
            + base_fwd_local[2] * bm.rows[2][2]
    };
    let z_pos = z_after(cand_pos);
    let z_neg = z_after(cand_neg);
    let chosen = if clamped_pitch > 0.0 {
        if z_pos >= z_neg { cand_pos } else { cand_neg }
    } else if z_pos <= z_neg {
        cand_pos
    } else {
        cand_neg
    };
    let Some(rotated) = chosen else {
        return false;
    };
    if !rotated.iter().all(|v| v.is_finite()) {
        return false;
    }
    locals[bone_idx].rotation = rotated;
    true
}

/// Computes Claptrap's desired clamped upward/downward pitch angle (radians, `[-18°, +18°]`) to
/// look toward world-space `target_uu` from his eye height (`60 uu * scale` above `feet_pos_uu`),
/// returning `0.0` when `target_uu` is non-finite, directly behind him, or too close (**UNVERIFIED**).
pub fn compute_claptrap_look_pitch_rad(
    feet_pos_uu: [f32; 3],
    yaw_rad: f32,
    effective_scale: f32,
    target_uu: [f32; 3],
) -> f64 {
    if !feet_pos_uu.iter().all(|c| c.is_finite())
        || !target_uu.iter().all(|c| c.is_finite())
        || !yaw_rad.is_finite()
        || !(effective_scale.is_finite() && effective_scale > 0.0)
    {
        return 0.0;
    }
    let dx = f64::from(target_uu[0]) - f64::from(feet_pos_uu[0]);
    let dy = f64::from(target_uu[1]) - f64::from(feet_pos_uu[1]);
    let horiz = sqrt_f64(dx * dx + dy * dy);
    if !horiz.is_finite() || horiz < 8.0 {
        return 0.0;
    }
    // Only tilt when target is in Claptrap's front hemisphere (`dot(fwd_xy, dir_xy) > 0`).
    let fwd_x = cos_f64(f64::from(yaw_rad));
    let fwd_y = sin_f64(f64::from(yaw_rad));
    if (dx * fwd_x + dy * fwd_y) <= 0.0 {
        return 0.0;
    }
    let eye_z = f64::from(feet_pos_uu[2]) + CLAPTRAP_EYE_HEIGHT_UU * f64::from(effective_scale);
    let dz = f64::from(target_uu[2]) - eye_z;
    let raw = atan2_f64(dz, horiz);
    if !raw.is_finite() {
        return 0.0;
    }
    let max_rad = f64::from(CLAPTRAP_LOOK_AT_MAX_PITCH_DEG).to_radians();
    raw.clamp(-max_rad, max_rad)
}

/// Transforms a world-space point `world_target_uu` (UE3 uu) into an actor's model space
/// (inverting [`story_actor_world_matrix_with_pitch_roll`] with full yaw, pitch, roll, scale, and
/// `ground_offset_z_uu`). Returns `None` if any input is non-finite or scale is non-positive.
#[allow(clippy::too_many_arguments)]
pub fn world_point_to_actor_model_uu_with_pitch_roll(
    feet_pos_uu: [f32; 3],
    yaw_rad: f32,
    pitch_deg: f32,
    roll_deg: f32,
    effective_scale: f32,
    ground_offset_z_uu: f32,
    world_target_uu: [f32; 3],
) -> Option<[f32; 3]> {
    if !feet_pos_uu.iter().all(|c| c.is_finite())
        || !world_target_uu.iter().all(|c| c.is_finite())
        || !yaw_rad.is_finite()
        || !pitch_deg.is_finite()
        || !roll_deg.is_finite()
        || !(effective_scale.is_finite() && effective_scale > 1e-4)
        || !ground_offset_z_uu.is_finite()
    {
        return None;
    }
    let origin_x = f64::from(feet_pos_uu[0]);
    let origin_y = f64::from(feet_pos_uu[1]);
    let origin_z =
        f64::from(feet_pos_uu[2]) - f64::from(ground_offset_z_uu) * f64::from(effective_scale);
    let inv_scale = 1.0 / f64::from(effective_scale);
    let dx = (f64::from(world_target_uu[0]) - origin_x) * inv_scale;
    let dy = (f64::from(world_target_uu[1]) - origin_y) * inv_scale;
    let dz = (f64::from(world_target_uu[2]) - origin_z) * inv_scale;

    let y = f64::from(yaw_rad);
    let (sy, cy) = (sin_f64(y), cos_f64(y));
    let (mx, my, mz) = if pitch_deg.abs() < 1e-6 && roll_deg.abs() < 1e-6 {
        (dx * cy + dy * sy, -dx * sy + dy * cy, dz)
    } else {
        let p = f64::from(pitch_deg).to_radians();
        let r = f64::from(roll_deg).to_radians();
        let (sp, cp) = (sin_f64(p), cos_f64(p));
        let (sr, cr) = (sin_f64(r), cos_f64(r));
        // Inverse of the orthonormal UE3 basis rows in `story_actor_world_matrix_with_pitch_roll`:
        // `p_model = d * R^T` = `[dot(d, row0), dot(d, row1), dot(d, row2)]`.
        let r0 = [cp * cy, cp * sy, sp];
        let r1 = [sr * sp * cy - cr * sy, sr * sp * sy + cr * cy, -sr * cp];
        let r2 = [-cr * sp * cy - sr * sy, -cr * sp * sy + sr * cy, cr * cp];
        (
            dx * r0[0] + dy * r0[1] + dz * r0[2],
            dx * r1[0] + dy * r1[1] + dz * r1[2],
            dx * r2[0] + dy * r2[1] + dz * r2[2],
        )
    };
    if mx.is_finite() && my.is_finite() && mz.is_finite() {
        Some([mx as f32, my as f32, mz as f32])
    } else {
        None
    }
}

/// Yaw-only convenience wrapper around [`world_point_to_actor_model_uu_with_pitch_roll`].
pub fn world_point_to_actor_model_uu(
    feet_pos_uu: [f32; 3],
    yaw_rad: f32,
    effective_scale: f32,
    ground_offset_z_uu: f32,
    world_target_uu: [f32; 3],
) -> Option<[f32; 3]> {
    world_point_to_actor_model_uu_with_pitch_roll(
        feet_pos_uu,
        yaw_rad,
        0.0,
        0.0,
        effective_scale,
        ground_offset_z_uu,
        world_target_uu,
    )
}

/// Infers a bone's local forward (`+X` model) and distinct local up (`+Z` model) signed axes
/// directly from its bind-pose model matrix (`skeleton.bind_model[bone_idx]`).
///
/// Matches every real cooked BL2 rig (`Head`/`Neck` `-Y` forward & `+X` up on humanoids,
/// `Bone_Body` `+Z` forward & `-Y` up + `Bone_Lens` `+X` forward & `-Y` up on Claptrap,
/// `Head` `-Z` forward & `-Y` up on PrimalBeasts, `lEye`/`rEye` `+X` forward) as well as
/// identity-bind synthetic skeletons (**UNVERIFIED** fallback when cooked `AnimTree` controls are
/// not injected).
pub fn infer_bone_forward_and_up_axes(
    skeleton: &Skeleton,
    bone_idx: usize,
) -> (LookAtAxis, bool, LookAtAxis, bool) {
    let Some(bm) = skeleton.bind_model.get(bone_idx) else {
        return (LookAtAxis::X, false, LookAtAxis::Z, false);
    };
    let axes = [LookAtAxis::X, LookAtAxis::Y, LookAtAxis::Z];
    let mut best_fwd = (LookAtAxis::X, false, -1.0f64);
    for (row_idx, ax) in axes.iter().copied().enumerate() {
        let vx = bm.rows[row_idx][0];
        let abs_vx = vx.abs();
        if abs_vx.is_finite() && abs_vx > best_fwd.2 {
            best_fwd = (ax, vx < 0.0, abs_vx);
        }
    }
    let mut best_up = (LookAtAxis::Z, false, -1.0f64);
    for (row_idx, ax) in axes.iter().copied().enumerate() {
        if ax == best_fwd.0 {
            continue;
        }
        let vz = bm.rows[row_idx][2];
        let abs_vz = vz.abs();
        if abs_vz.is_finite() && abs_vz > best_up.2 {
            best_up = (ax, vz < 0.0, abs_vz);
        }
    }
    (best_fwd.0, best_fwd.1, best_up.0, best_up.1)
}

/// Builds clean default [`SkelControlLookAtSpec`] entries for `archetype` and `skeleton` in
/// parent-first skeleton order, matching observed cooked `WillowSkelControl_LookAtActor` axes
/// (`Neck` + `Head` `-Y` fwd / `+X` up + `lEye`/`rEye` `+X` fwd on humanoids; `Bone_Body` `+Z`
/// fwd / `-Y` up + `Bone_Lens` `+X` fwd / `-Y` up on Claptrap; `Head` `-Z` fwd / `-Y` up on
/// Bullymongs; `Head` `+X` fwd / `-Y` up on Skags; **UNVERIFIED** in running game).
pub fn default_look_at_controls_for_skeleton(
    archetype: StoryActorArchetype,
    skeleton: &Skeleton,
) -> Vec<SkelControlLookAtSpec> {
    if matches!(
        archetype,
        StoryActorArchetype::BigBertha
            | StoryActorArchetype::TargetDummy
            | StoryActorArchetype::CrazyEarl
    ) {
        return Vec::new();
    }
    let mut controls = Vec::new();

    if archetype == StoryActorArchetype::Claptrap {
        if let Some(body_idx) = skeleton
            .names
            .iter()
            .position(|n| n.eq_ignore_ascii_case("Bone_Body"))
        {
            let (fwd_ax, inv_fwd, up_ax, inv_up) = infer_bone_forward_and_up_axes(skeleton, body_idx);
            let mut spec = SkelControlLookAtSpec::new(
                skeleton.names[body_idx].clone(),
                "WillowGame.WillowSkelControl_LookAtActor",
                format!("DefaultLookAt.{}", skeleton.names[body_idx]),
            );
            spec.look_at_axis = fwd_ax;
            spec.invert_look_at_axis = inv_fwd;
            spec.up_axis = up_ax;
            spec.invert_up_axis = inv_up;
            // Keep `Bone_Body` as subtle torso follow-through without roll-locking `define_up_axis`
            // so Claptrap's animated tilt, lean, and expressive arm gestures stay natural instead
            // of getting flattened upright or locked rigidly (**UNVERIFIED** host calibration).
            spec.define_up_axis = false;
            spec.limit_based_on_ref_pose = true;
            spec.dead_zone_angle_deg = 0.0;
            spec.max_angle_deg = 22.0;
            spec.outer_max_angle_deg = 95.0;
            spec.control_strength = 0.25;
            spec.target_interp_speed = 6.0;
            spec.out_of_range_blend_time_sec = 0.45;
            controls.push(spec.sanitized());
        }
        if let Some(lens_idx) = skeleton
            .names
            .iter()
            .position(|n| n.eq_ignore_ascii_case("Bone_Lens"))
        {
            let (fwd_ax, inv_fwd, up_ax, inv_up) = infer_bone_forward_and_up_axes(skeleton, lens_idx);
            let mut spec = SkelControlLookAtSpec::new(
                skeleton.names[lens_idx].clone(),
                "WillowGame.WillowSkelControl_LookAtActor",
                format!("DefaultLookAt.{}", skeleton.names[lens_idx]),
            );
            spec.look_at_axis = fwd_ax;
            spec.invert_look_at_axis = inv_fwd;
            spec.up_axis = up_ax;
            spec.invert_up_axis = inv_up;
            // Primary smooth optic tracker: `define_up_axis = true` keeps Claptrap's iris upright
            // so `Bone_Lens` never twists upside-down while tracking the player (**UNVERIFIED**).
            spec.define_up_axis = true;
            spec.limit_based_on_ref_pose = true;
            spec.dead_zone_angle_deg = 0.0;
            spec.max_angle_deg = 45.0;
            spec.outer_max_angle_deg = 120.0;
            spec.control_strength = 0.90;
            spec.target_interp_speed = 8.5;
            spec.out_of_range_blend_time_sec = 0.40;
            controls.push(spec.sanitized());
        }
        return controls;
    }

    let is_bullymong = matches!(
        archetype,
        StoryActorArchetype::BullymongMonglet
            | StoryActorArchetype::BullymongAdult
            | StoryActorArchetype::BossKnuckleDragger
    );
    let is_skag = matches!(archetype, StoryActorArchetype::SkagPup);

    if !is_bullymong
        && !is_skag
        && let Some(neck_idx) = ["Neck", "Bip01_Neck", "Bone_Neck"].into_iter().find_map(|cand| {
            skeleton
                .names
                .iter()
                .position(|n| n.eq_ignore_ascii_case(cand))
        })
    {
        let (fwd_ax, inv_fwd, up_ax, inv_up) = infer_bone_forward_and_up_axes(skeleton, neck_idx);
        let mut spec = SkelControlLookAtSpec::new(
            skeleton.names[neck_idx].clone(),
            "WillowGame.WillowSkelControl_LookAtActor",
            format!("DefaultLookAt.{}", skeleton.names[neck_idx]),
        );
        spec.look_at_axis = fwd_ax;
        spec.invert_look_at_axis = inv_fwd;
        spec.up_axis = up_ax;
        spec.invert_up_axis = inv_up;
        spec.define_up_axis = true;
        spec.limit_based_on_ref_pose = true;
        spec.dead_zone_angle_deg = 0.0;
        spec.max_angle_deg = 30.0;
        spec.outer_max_angle_deg = 95.0;
        spec.control_strength = 0.40;
        controls.push(spec.sanitized());
    }

    if let Some(head_idx) = ["Head", "Bip01_Head", "Bone_Head"].into_iter().find_map(|cand| {
        skeleton
            .names
            .iter()
            .position(|n| n.eq_ignore_ascii_case(cand))
    }) {
        let head_name = skeleton.names[head_idx].clone();
        let mut spec = SkelControlLookAtSpec::new(
            head_name.clone(),
            "WillowGame.WillowSkelControl_LookAtActor",
            format!("DefaultLookAt.{head_name}"),
        );
        if is_bullymong {
            // Matches cooked `AnimTree_PrimalBeastShared.WillowSkelControl_LookAtActor_4`
            // (`LookAtAxis = AXIS_Z`, `bInvertLookAtAxis = true`, inherited `UpAxis = AXIS_Y`,
            // `bDefineUpAxis = true`, `bInvertUpAxis = true`).
            spec.look_at_axis = LookAtAxis::Z;
            spec.invert_look_at_axis = true;
            spec.up_axis = LookAtAxis::Y;
            spec.invert_up_axis = true;
            spec.define_up_axis = true;
            spec.max_angle_deg = 70.0;
            spec.outer_max_angle_deg = 95.0;
        } else if is_skag {
            // Matches cooked `AnimTree_SkagPup.WillowSkelControl_LookAtActor_0` (`AXIS_X`,
            // inherited `UpAxis = AXIS_Y`, `bDefineUpAxis = true`, `bInvertUpAxis = true`,
            // `MaxAngle = 90.0` — Skag bind head pitches ~48 deg down so 90 deg reaches upward).
            spec.look_at_axis = LookAtAxis::X;
            spec.invert_look_at_axis = false;
            spec.up_axis = LookAtAxis::Y;
            spec.invert_up_axis = true;
            spec.define_up_axis = true;
            spec.max_angle_deg = 90.0;
            spec.outer_max_angle_deg = 95.0;
        } else {
            let (fwd_ax, inv_fwd, up_ax, inv_up) = infer_bone_forward_and_up_axes(skeleton, head_idx);
            spec.look_at_axis = fwd_ax;
            spec.invert_look_at_axis = inv_fwd;
            spec.up_axis = up_ax;
            spec.invert_up_axis = inv_up;
            spec.define_up_axis = true;
            spec.max_angle_deg = 60.0;
            spec.outer_max_angle_deg = 100.0;
        }
        spec.limit_based_on_ref_pose = true;
        spec.dead_zone_angle_deg = 0.0;
        controls.push(spec.sanitized());
    }
    for eye in ["lEye", "rEye"] {
        if let Some(eye_idx) = skeleton.names.iter().position(|n| n.eq_ignore_ascii_case(eye)) {
            let (fwd_ax, inv_fwd, _, _) = infer_bone_forward_and_up_axes(skeleton, eye_idx);
            let mut spec = SkelControlLookAtSpec::new(
                skeleton.names[eye_idx].clone(),
                "WillowGame.WillowSkelControl_LookAtActor",
                format!("DefaultLookAt.{}", skeleton.names[eye_idx]),
            );
            spec.look_at_axis = fwd_ax;
            spec.invert_look_at_axis = inv_fwd;
            spec.define_up_axis = false;
            spec.limit_based_on_ref_pose = false;
            spec.dead_zone_angle_deg = 15.0;
            spec.max_angle_deg = 35.0;
            spec.outer_max_angle_deg = 65.0;
            spec.target_interp_speed = 40.0;
            controls.push(spec.sanitized());
        }
    }
    controls
}

/// Base peak opacity of a grounded actor contact shadow (`height_above_ground_uu == 0.0`;
/// **UNVERIFIED** host calibration matching existing `0.55` shadow umbra).
pub const SHADOW_BASE_OPACITY: f32 = 0.55;

/// Maximum height above ground (uu) before an airborne actor's contact shadow fades out completely
/// (**UNVERIFIED** host calibration).
pub const SHADOW_MAX_HEIGHT_UU: f32 = 320.0;

/// Maximum fractional penumbra radius expansion (`+35%`) as an actor rises from ground contact to
/// [`SHADOW_MAX_HEIGHT_UU`] (**UNVERIFIED** host calibration).
pub const SHADOW_HEIGHT_SPREAD_FACTOR: f32 = 0.35;

/// Horizontal search radius (uu) used when a newly spawned `matinee_driven` actor without an
/// explicit floor override inherits the nearest grounded actor's floor Z on the same frame (e.g.
/// Knuckle Dragger leaping above Claptrap on the shelter floor during `InterpData_11`;
/// **UNVERIFIED** host heuristic).
const MATINEE_GROUND_REF_SEARCH_RADIUS_UU: f64 = 1200.0;

/// Maximum frame age before idle per-actor cross-fade / wheel-spin state entries are pruned when
/// `StoryActorLayer` holds more than `2 * MAX_STORY_ACTOR_INSTANCES` cached actors (**UNVERIFIED**).
const ACTOR_STATE_PRUNE_AGE_FRAMES: u64 = 120;

/// Projects an actor's directional ground contact shadow onto `ground_z_uu` beneath `actor_xy_uu`,
/// scaling penumbra radii and fading opacity smoothly with `height_above_ground_uu` (**UNVERIFIED**
/// host calibration).
///
/// Returns `None` when `height_above_ground_uu >= SHADOW_MAX_HEIGHT_UU` or inputs are non-finite.
#[allow(clippy::too_many_arguments)]
pub fn project_actor_ground_shadow(
    half_xy_uu: [f32; 2],
    height_uu: f32,
    actor_xy_uu: [f32; 2],
    ground_z_uu: f32,
    height_above_ground_uu: f32,
    yaw_rad: f32,
    scale: f32,
    sun_direction: [f32; 3],
) -> Option<crate::vfx::GroundShadowVisual> {
    if !half_xy_uu.iter().all(|c| c.is_finite() && *c >= 0.0)
        || !(height_uu.is_finite() && height_uu >= 0.0)
        || !actor_xy_uu.iter().all(|c| c.is_finite())
        || !ground_z_uu.is_finite()
        || !yaw_rad.is_finite()
        || !(scale.is_finite() && scale > 0.0)
    {
        return None;
    }
    ShadowBounds {
        half_xy: half_xy_uu,
        height: height_uu,
    }
    .project_above_ground(
        actor_xy_uu,
        ground_z_uu,
        height_above_ground_uu,
        yaw_rad,
        scale,
        sun_direction,
    )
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
        let mut any_finite = false;
        for v in &mesh.vertices {
            if !v.position.iter().all(|c| c.is_finite()) {
                continue;
            }
            any_finite = true;
            for k in 0..3 {
                lo[k] = lo[k].min(v.position[k]);
                hi[k] = hi[k].max(v.position[k]);
            }
        }
        if !any_finite {
            return Self {
                half_xy: [0.0; 2],
                height: 0.0,
            };
        }
        Self {
            half_xy: [0, 1].map(|k| ((hi[k] - lo[k]) * 0.5).max(0.0)),
            height: (hi[2] - lo[2]).max(0.0),
        }
    }

    #[cfg(test)]
    fn project(self, feet: [f32; 3], yaw: f32, scale: f32, sun: [f32; 3]) -> crate::vfx::GroundShadowVisual {
        self.project_above_ground([feet[0], feet[1]], feet[2], 0.0, yaw, scale, sun)
            .expect("grounded shadow projection must always emit a visual")
    }

    fn project_above_ground(
        self,
        actor_xy: [f32; 2],
        ground_z: f32,
        height_above_ground: f32,
        yaw: f32,
        scale: f32,
        sun: [f32; 3],
    ) -> Option<crate::vfx::GroundShadowVisual> {
        let h = sanitize_nonneg_sec(height_above_ground);
        let height_t = (h / SHADOW_MAX_HEIGHT_UU).clamp(0.0, 1.0);
        if height_t >= 1.0 {
            return None;
        }
        let fade = (1.0 - height_t) * (1.0 - height_t);
        let opacity = SHADOW_BASE_OPACITY * fade;
        if opacity <= 1e-4 {
            return None;
        }

        let [sx, sy, sz] = sun.map(f64::from);
        let horizontal = sqrt_f64(sx * sx + sy * sy);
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
        let [x, y] = self
            .half_xy
            .map(|c| if c.is_finite() && c > 0.0 { c } else { 0.0 });
        let safe_height = if self.height.is_finite() && self.height > 0.0 {
            self.height
        } else {
            0.0
        };
        let footprint = ((along * x + across * y) * scale).clamp(4.0, 180.0);
        // Widen minor axis ~1.7x so grazing low-camera angles project a clearly visible ground band
        // matching real BL2's ~18-26 px shadow height (UNVERIFIED host calibration).
        let width = ((across * x + along * y) * scale * 1.7).clamp(4.0, 180.0);
        // Keep the near end attached to the feet even at the VFX size limit.
        let shift = (safe_height * scale * reach * 0.5).clamp(0.0, (260.0 - footprint).max(0.0));
        let height_shift = if h > 0.0 { (h * reach).clamp(0.0, 240.0) } else { 0.0 };
        let spread = 1.0 + SHADOW_HEIGHT_SPREAD_FACTOR * height_t;
        let radius_major_uu = ((footprint + shift) * spread).clamp(4.0, 260.0);
        let radius_minor_uu = (width * spread).clamp(4.0, 180.0);
        let dir_xy = [dx as f32, dy as f32];
        let total_shift = shift + height_shift;
        Some(crate::vfx::GroundShadowVisual {
            center: [
                actor_xy[0] + dir_xy[0] * total_shift,
                actor_xy[1] + dir_xy[1] * total_shift,
                ground_z + 3.5,
            ],
            dir_xy,
            radius_major_uu,
            radius_minor_uu,
            color_rgb: [0.0; 3],
            opacity,
        })
    }
}

/// Cooked Act 1 `ClaptrapIntro` elapsed time (seconds) when Claptrap detaches his snow-digging
/// shovel (`Glacial_Dynamic.upk` `SeqAct_Delay_1.Duration = 22.75 s`; confirmed live in
/// `oracle_v2/claptrap_props_and_path.json`: attached through `17.39 s`, detached by `22.84 s`).
pub const CLAPTRAP_SHOVEL_DETACH_SEC: f32 = 22.75;

/// Cooked Act 2 `Claptrap_Introduction` elapsed time (seconds) when Claptrap picks up the ECHO
/// communicator from the snow (`Ak_Play_Seq_Ep01_Claptrap_Pickup_Echo = 13.037 s`; live
/// `oracle_v2/claptrap_props_and_path.json` shows `Echo_Communicator` attached by `13.16 s`;
/// `12.60 s` lead-in for host framing is **UNVERIFIED**).
pub const CLAPTRAP_ECHO_PICKUP_VISIBLE_START_SEC: f32 = 12.60;

/// Cooked Act 2 `Claptrap_Introduction` elapsed time (seconds) when Claptrap finishes handing the
/// ECHO communicator to the Vault Hunter (`early_campaign::OPENING_ACT2_ECHO_HANDOVER_SEC = 14.80 s`,
/// matching live detach at `anim_t = 15.28 s` in `oracle_v2/claptrap_props_and_path.json` right as
/// `p1.init` bootup triggers).
pub const CLAPTRAP_ECHO_HANDOVER_DETACH_SEC: f32 = 14.80;

/// Cooked Eye-Rip Matinee (`InterpData_11`) `ToggleEyeOff` (`8.20 s` Matinee time -> `7.70 s` into
/// the `0.50 s`-offset `EyeRip` animation track) when Knuckle Dragger rips Claptrap's eye out and
/// begins holding it in his left hand (`lFinger43`, confirmed live in `ORACLE-LIVE-2`).
pub const KD_EYE_RIP_HOLD_START_SEC: f32 = 7.70;

/// Composes a held prop's `StaticMeshComponent` transform (`comp_t`, `comp_r_ru`, `comp_s`)
/// followed by its `SkeletalMeshSocket` / `InterpActor.Relative*` transform (`sock_t`,
/// `sock_r_ru`, `sock_s`) into a single UE3 row-vector [`Affine`] in parent-bone local space
/// (`component_affine.then(&socket_affine)`).
///
/// Rejects non-finite inputs, collapsed/zero scale axes, and singular determinants so malformed
/// socket transforms never collapse a held prop (such as Claptrap's `Bone_FingerR_A` shovel).
pub fn compose_held_prop_local_affine(
    comp_t: [f32; 3],
    comp_r_ru: [i32; 3],
    comp_s: [f32; 3],
    sock_t: [f32; 3],
    sock_r_ru: [i32; 3],
    sock_s: [f32; 3],
) -> Option<Affine> {
    if !comp_t.iter().all(|c| c.is_finite())
        || !comp_s.iter().all(|c| c.is_finite() && c.abs() > 1e-5)
        || !sock_t.iter().all(|c| c.is_finite())
        || !sock_s.iter().all(|c| c.is_finite() && c.abs() > 1e-5)
    {
        return None;
    }
    let comp_place = Placement::new(
        comp_t,
        Rotator::new(comp_r_ru[0], comp_r_ru[1], comp_r_ru[2]),
        1.0,
        comp_s,
    );
    let sock_place = Placement::new(
        sock_t,
        Rotator::new(sock_r_ru[0], sock_r_ru[1], sock_r_ru[2]),
        1.0,
        sock_s,
    );
    let comp_aff = comp_place.affine()?;
    let sock_aff = sock_place.affine()?;
    let combined = comp_aff.then(&sock_aff);
    let det = combined.determinant();
    (combined.is_finite() && det.is_finite() && det.abs() > 1e-9).then_some(combined)
}

/// Precomposes a [`StoryHeldPropAsset`]'s cooked `StaticMeshComponent` transform (`Translation`,
/// `Rotation`, `Scale`) followed by its `SkeletalMeshSocket` / `InterpActor.Relative*` transform
/// (`RelativeLocation`, `RelativeRotation`, `RelativeScale`) into a single UE3 row-vector [`Affine`]
/// in parent-bone local space (`component_affine.then(&socket_affine)`).
///
/// Rejects non-finite inputs, collapsed/zero scale axes, and singular determinants so malformed
/// socket transforms never collapse a held prop (such as Claptrap's `Bone_FingerR_A` shovel).
pub fn held_prop_local_in_bone_affine(prop: &StoryHeldPropAsset) -> Option<Affine> {
    compose_held_prop_local_affine(
        prop.component_translation,
        prop.component_rotation_ru,
        prop.component_scale,
        prop.socket_location,
        prop.socket_rotation_ru,
        prop.socket_scale,
    )
}

/// Computes the engine-space world matrix placing a rigid bone-attached 3D prop on an animated
/// story actor: `actor_world_mat * (prop_local_in_bone.then(bone_model_affine)).to_engine()`.
///
/// Rejects non-finite or collapsed/singular transforms cleanly (`None`).
pub fn compute_held_prop_world_matrix(
    actor_world_mat: &Mat4,
    bone_model_affine: &Affine,
    prop_local_in_bone: &Affine,
) -> Option<Mat4> {
    if !actor_world_mat.is_finite()
        || !bone_model_affine.is_finite()
        || !prop_local_in_bone.is_finite()
    {
        return None;
    }
    let prop_in_actor = prop_local_in_bone.then(bone_model_affine);
    let local_det = prop_in_actor.determinant();
    if !prop_in_actor.is_finite() || !local_det.is_finite() || local_det.abs() <= 1e-9 {
        return None;
    }
    let world = actor_world_mat.mul(&prop_in_actor.to_engine());
    if !world.is_finite() {
        return None;
    }
    let basis_ok = (0..3).all(|c| {
        let col = world.cols[c];
        let norm_sq = f64::from(col[0]) * f64::from(col[0])
            + f64::from(col[1]) * f64::from(col[1])
            + f64::from(col[2]) * f64::from(col[2]);
        norm_sq.is_finite() && norm_sq > 1e-9
    });
    basis_ok.then_some(world)
}

/// Automatically infers which cooked 3D rigid prop (`Shovel`, `EchoDevice`, `ClaptrapEye`, or
/// `None`) a [`StoryActorDrawInstance`] should hold when no explicit per-actor override is set.
/// Works out-of-the-box with untouched `play/drawer.rs` callers while preserving exact cooked
/// attachment windows (`Shovel` on Act 1 `IntroDig < 22.75 s`, `EchoDevice` on Act 2
/// `IntroSpeech 12.60..15.28 s`, `ClaptrapEye` on Knuckle Dragger `EyeRip >= 8.20 s` and live
/// combat while `claptrap_blinded`; combat hand carry is **UNVERIFIED**).
pub fn infer_story_actor_held_prop(
    inst: &StoryActorDrawInstance,
    claptrap_blinded: bool,
) -> StoryHeldPropKind {
    let t = if inst.anim_time_sec.is_finite() && inst.anim_time_sec >= 0.0 {
        inst.anim_time_sec
    } else {
        0.0
    };
    match inst.archetype {
        StoryActorArchetype::Claptrap => match inst.anim_role {
            StoryAnimRole::IntroDig if t < CLAPTRAP_SHOVEL_DETACH_SEC => StoryHeldPropKind::Shovel,
            StoryAnimRole::IntroSpeech
                if (CLAPTRAP_ECHO_PICKUP_VISIBLE_START_SEC..CLAPTRAP_ECHO_HANDOVER_DETACH_SEC)
                    .contains(&t) =>
            {
                StoryHeldPropKind::EchoDevice
            }
            _ => StoryHeldPropKind::None,
        },
        StoryActorArchetype::BossKnuckleDragger => match inst.anim_role {
            StoryAnimRole::EyeRip if t >= KD_EYE_RIP_HOLD_START_SEC => {
                StoryHeldPropKind::ClaptrapEye
            }
            StoryAnimRole::Death | StoryAnimRole::EyeRip => StoryHeldPropKind::None,
            StoryAnimRole::TitleCard => {
                if claptrap_blinded {
                    StoryHeldPropKind::ClaptrapEye
                } else {
                    StoryHeldPropKind::None
                }
            }
            _ if claptrap_blinded || inst.id == "knuckle_dragger" => {
                StoryHeldPropKind::ClaptrapEye
            }
            _ => StoryHeldPropKind::None,
        },
        _ => StoryHeldPropKind::None,
    }
}

/// CPU template for one rigid 3D bone-attached prop uploaded lazily alongside a
/// [`StoryActorTemplate`] (reuses [`SkinnedSharedPipelines`] with a single identity bone).
struct HeldPropTemplate {
    kind: StoryHeldPropKind,
    bone_index: usize,
    local_in_bone: Affine,
    mesh: SkeletalMesh,
    normals: Vec<[f32; 3]>,
    material_diffuses: Vec<Option<GpuTexture>>,
    material_normals: Vec<Option<GpuTexture>>,
    fallback_color: [f32; 3],
}

impl HeldPropTemplate {
    fn from_asset(archetype: StoryActorArchetype, asset: StoryHeldPropAsset) -> Option<Self> {
        if asset.mesh.vertices.is_empty() || asset.mesh.bones.is_empty() {
            return None;
        }
        let local_in_bone = held_prop_local_in_bone_affine(&asset)?;
        let normals = bind_normals(&asset.mesh);
        let prefix = format!("{}_{:?}", archetype.display_name(), asset.kind);
        let material_diffuses = convert_rgba_slots_to_gpu(
            &prefix,
            "dif",
            asset.material_diffuses,
            STORY_ACTOR_MIP_CAP,
        );
        let material_normals = convert_rgba_slots_to_gpu(
            &prefix,
            "nrm",
            asset.material_normals,
            STORY_ACTOR_MIP_CAP,
        );
        let fallback_color = match asset.kind {
            StoryHeldPropKind::Shovel => [0.36, 0.32, 0.28],
            StoryHeldPropKind::EchoDevice => [0.24, 0.32, 0.38],
            StoryHeldPropKind::ClaptrapEye => [0.12, 0.52, 0.68],
            _ => [0.45, 0.45, 0.45],
        };
        Some(Self {
            kind: asset.kind,
            bone_index: asset.bone_index,
            local_in_bone,
            mesh: asset.mesh,
            normals,
            material_diffuses,
            material_normals,
            fallback_color,
        })
    }

    fn build_skinned_slot(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        shared: Arc<SkinnedSharedPipelines>,
    ) -> Result<SkinnedMesh, String> {
        let count = self
            .mesh
            .sections
            .iter()
            .map(|s| s.material.saturating_add(1))
            .max()
            .unwrap_or(0)
            .max(self.mesh.materials.len())
            .max(1);
        let specs: Vec<SkinnedMaterialSpec> = (0..count)
            .map(|i| {
                let mat_name = self.mesh.materials.get(i).map(String::as_str).unwrap_or("");
                let lower = mat_name.to_ascii_lowercase();
                let emissive_color = if self.kind == StoryHeldPropKind::ClaptrapEye
                    && (lower.contains("lens") || lower.contains("eye"))
                {
                    // Subtle cyan optic glint on Claptrap's ripped-out eye in Knuckle Dragger's hand (**UNVERIFIED**).
                    [0.05, 0.65, 0.95]
                } else {
                    [0.0, 0.0, 0.0]
                };
                SkinnedMaterialSpec {
                    base: SkinnedMaterialInput {
                        emissive_color,
                        color_fallback: self.fallback_color,
                        alpha_clip: None,
                        ..SkinnedMaterialInput::default()
                    },
                    gpu_diffuse: self.material_diffuses.get(i).and_then(Clone::clone),
                    gpu_normal: self.material_normals.get(i).and_then(Clone::clone),
                    ink_strength: STORY_ACTOR_INK_STRENGTH,
                    rim_strength: STORY_ACTOR_RIM_STRENGTH,
                    specular_intensity: STORY_ACTOR_SPECULAR_INTENSITY,
                    specular_power: STORY_ACTOR_SPECULAR_POWER,
                    ..SkinnedMaterialSpec::default()
                }
            })
            .collect();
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
    /// Wheel/tire bone index inside `skeleton` for Claptrap's procedural roll spin
    /// (**UNVERIFIED** host polish).
    claptrap_wheel_bone: Option<usize>,
    /// Claptrap `Bone_Body` index inside `skeleton` for subtle clamped look-at pitch (**UNVERIFIED**).
    claptrap_body_bone: Option<usize>,
    /// Claptrap `Bone_Lens` index inside `skeleton` for subtle clamped look-at pitch (**UNVERIFIED**).
    claptrap_lens_bone: Option<usize>,
    /// Cooked or default `SkelControlLookAt` / `WillowSkelControl_LookAtActor` bone controls
    /// (`Head`, `lEye`, `rEye`; **UNVERIFIED** in game).
    look_at_controls: Vec<SkelControlLookAtSpec>,
    /// Bind-pose mean bone XY in model space, paired with `bind_bone_min_z` to track live animated
    /// root/pelvis displacement for Matinee ground contact shadows (**UNVERIFIED** host helper).
    bind_bone_center_xy: [f32; 2],
    /// Bind-pose clearance between the lowest skeleton bone origin and `ground_offset_z_uu`
    /// (`bind_bone_min_z - ground_offset_z_uu`; **UNVERIFIED** host helper).
    foot_clearance_below_lowest_bone_uu: f32,
    clips: DetMap<StoryAnimRole, BoundClip>,
    /// Cooked `AnimNotify_AkEvent` lists keyed by [`StoryAnimRole`] (**UNVERIFIED** in game).
    clip_notifies: DetMap<StoryAnimRole, Vec<StoryAnimNotifyAkEvent>>,
    combat_clips: DetMap<StoryCombatAnimRole, BoundClip>,
    /// Cooked `AnimNotify_AkEvent` lists keyed by [`StoryCombatAnimRole`] (**UNVERIFIED** in game).
    combat_clip_notifies: DetMap<StoryCombatAnimRole, Vec<StoryAnimNotifyAkEvent>>,
    held_props: Vec<HeldPropTemplate>,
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
/// it comfortably clear (`>= 1.65 uu`) of the front lens dome along the lens outward normal so the
/// centered cyan iris flare is never depth-clipped by his convex eye housing/bezel when he leans,
/// bends forward, or turns under reverse-Z `Greater` depth testing (**UNVERIFIED** host
/// presentation).
pub fn locate_claptrap_eye_anchor(mesh: &SkeletalMesh) -> Option<(usize, [f32; 3])> {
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
        let offset = max_fwd.clamp(0.0, 4.0) + 1.65;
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

/// Transforms a bind-space direction vector `d` by the linear 3x3 part of `world_mat * skin_palette[bone]`
/// and normalizes it in world space (returns `None` on degenerate or non-finite input).
fn transform_skinned_direction(
    world_mat: &Mat4,
    palette: &[Mat4],
    bone: usize,
    d: [f32; 3],
) -> Option<[f32; 3]> {
    let skin = palette.get(bone)?;
    let combined = world_mat.mul(skin);
    let m = combined.cols;
    let x = f64::from(d[0]);
    let y = f64::from(d[1]);
    let z = f64::from(d[2]);
    let vx = f64::from(m[0][0]) * x + f64::from(m[1][0]) * y + f64::from(m[2][0]) * z;
    let vy = f64::from(m[0][1]) * x + f64::from(m[1][1]) * y + f64::from(m[2][1]) * z;
    let vz = f64::from(m[0][2]) * x + f64::from(m[1][2]) * y + f64::from(m[2][2]) * z;
    let len_sq = vx * vx + vy * vy + vz * vz;
    if !len_sq.is_finite() || len_sq <= 1e-10 {
        return None;
    }
    let inv = 1.0 / sqrt_f64(len_sq);
    let out = [(vx * inv) as f32, (vy * inv) as f32, (vz * inv) as f32];
    out.iter().all(|c| c.is_finite()).then_some(out)
}

/// Computes Claptrap's forward optic spotlight cone descriptor oriented along his live `Bone_Lens`
/// (and active `SkelControlLookAt` aim) when unblinded (**UNVERIFIED** host visual presentation).
fn build_claptrap_eye_spotlight_cone(
    template: &StoryActorTemplate,
    world_mat: &Mat4,
    palette: &[Mat4],
    effective_scale: f32,
) -> Option<EyeSpotlightConeVisual> {
    if !effective_scale.is_finite() || effective_scale <= 0.0 {
        return None;
    }
    let (origin_bone, origin_local) = if let Some(anchor) = template.claptrap_eye_anchor {
        anchor
    } else if let Some(lens_bone) = template.claptrap_lens_bone {
        let p = template.skeleton.bind_pose().bone_position(lens_bone)?;
        if !p.iter().all(|c| c.is_finite()) {
            return None;
        }
        (lens_bone, [p[0] as f32, p[1] as f32, p[2] as f32])
    } else {
        return None;
    };
    let dir_bone = template.claptrap_lens_bone.unwrap_or(origin_bone);
    let origin = transform_skinned_point(world_mat, palette, origin_bone, origin_local)?;
    // Bind-space model forward is +X (`infer_bone_forward_and_up_axes` aligns `Bone_Lens` +X to
    // look-at targets), so `world_mat * palette[dir_bone] * [1, 0, 0]` tracks live `SkelControlLookAt`.
    let forward = transform_skinned_direction(world_mat, palette, dir_bone, [1.0, 0.0, 0.0])?;
    let cone = EyeSpotlightConeVisual {
        origin,
        forward,
        length_uu: (CLAPTRAP_EYE_SPOTLIGHT_LENGTH_UU * effective_scale).clamp(24.0, 480.0),
        half_angle_rad: CLAPTRAP_EYE_SPOTLIGHT_HALF_ANGLE_RAD,
        color_rgba: CLAPTRAP_EYE_SPOTLIGHT_COLOR_RGBA,
    };
    cone.is_valid().then_some(cone)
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
            Vec::new(),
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
        held_prop_assets: Vec<StoryHeldPropAsset>,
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
        let claptrap_wheel_bone = if archetype == StoryActorArchetype::Claptrap {
            locate_claptrap_wheel_bone(&skeleton)
        } else {
            None
        };
        let claptrap_body_bone = if archetype == StoryActorArchetype::Claptrap {
            skeleton
                .names
                .iter()
                .position(|n| n.eq_ignore_ascii_case("Bone_Body"))
        } else {
            None
        };
        let claptrap_lens_bone = if archetype == StoryActorArchetype::Claptrap {
            skeleton
                .names
                .iter()
                .position(|n| n.eq_ignore_ascii_case("Bone_Lens"))
        } else {
            None
        };
        let look_at_controls = default_look_at_controls_for_skeleton(archetype, &skeleton);
        let (bind_bone_center_xy, bind_bone_min_z) = pose_bone_center_xy_and_min_z(&bind_pose);
        // Clamp clearance to non-negative when `ground_offset_z_uu` is refined from an animated
        // `Idle` stance above a hanging bind-pose appendage (e.g. `Skel_PrimalBeast` fingertips).
        let foot_clearance_below_lowest_bone_uu = (bind_bone_min_z - safe_ground).max(0.0);
        let raw_scale = archetype.default_scale();
        let default_scale = if raw_scale.is_finite() && raw_scale > 0.0 {
            raw_scale
        } else {
            1.0
        };
        let held_props: Vec<HeldPropTemplate> = held_prop_assets
            .into_iter()
            .filter(|p| p.bone_index < skeleton.bone_count())
            .filter_map(|p| HeldPropTemplate::from_asset(archetype, p))
            .collect();
        let mut combat_clips: DetMap<StoryCombatAnimRole, BoundClip> = DetMap::new();
        for clip in clips.values() {
            for role in [
                StoryCombatAnimRole::ThrowRock,
                StoryCombatAnimRole::Leap,
                StoryCombatAnimRole::PhaselockLifted,
            ] {
                if !combat_clips.contains_key(&role) && role.matches_clip_name(&clip.name) {
                    combat_clips.insert(role, clip.clone());
                }
            }
        }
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
            claptrap_wheel_bone,
            claptrap_body_bone,
            claptrap_lens_bone,
            look_at_controls,
            bind_bone_center_xy,
            foot_clearance_below_lowest_bone_uu,
            clips,
            clip_notifies: DetMap::new(),
            combat_clips,
            combat_clip_notifies: DetMap::new(),
            held_props,
            ground_offset_z_uu: safe_ground,
            default_scale,
            fallback_color: story_actor_fallback_color(archetype),
        })
    }

    fn held_prop(&self, kind: StoryHeldPropKind) -> Option<&HeldPropTemplate> {
        self.held_props.iter().find(|p| p.kind == kind)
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
                        [0.12, 0.95, 0.28]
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
                let is_claptrap_chassis = self.archetype == StoryActorArchetype::Claptrap;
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
                    specular_intensity: if is_claptrap_chassis {
                        0.34
                    } else {
                        STORY_ACTOR_SPECULAR_INTENSITY
                    },
                    specular_power: if is_claptrap_chassis {
                        26.0
                    } else {
                        STORY_ACTOR_SPECULAR_POWER
                    },
                    metallic: if is_claptrap_chassis { 0.28 } else { 0.0 },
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

    fn resolve_active_clip_notifies(
        &self,
        role: StoryAnimRole,
        combat_role: Option<StoryCombatAnimRole>,
    ) -> Option<(&str, f32, bool, &[StoryAnimNotifyAkEvent])> {
        let clip_duration = |clip: &BoundClip| -> f32 {
            if clip.frame_rate.is_finite() && clip.frame_rate > 0.0 {
                (clip.frame_count as f64 / f64::from(clip.frame_rate)) as f32
            } else {
                0.0
            }
        };
        // Mirror `sample_clip_locals_with_combat` exactly: check dedicated combat clip first,
        // then `select_story_clip_with_role(&self.clips, cr.fallback_story_role())` using
        // `cr.clamps_at_end()`, then `select_story_clip_with_role(&self.clips, role)`.
        if let Some(cr) = combat_role {
            if let Some(clip) = self.combat_clips.get(&cr) {
                let notifies = self
                    .combat_clip_notifies
                    .get(&cr)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                return Some((clip.name.as_str(), clip_duration(clip), cr.clamps_at_end(), notifies));
            }
            if let Some((fb_role, clip)) =
                select_story_clip_with_role(&self.clips, cr.fallback_story_role())
            {
                let notifies = self
                    .clip_notifies
                    .get(&fb_role)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                return Some((clip.name.as_str(), clip_duration(clip), cr.clamps_at_end(), notifies));
            }
        }
        let (chosen_role, clip) = select_story_clip_with_role(&self.clips, role)?;
        let notifies = self
            .clip_notifies
            .get(&chosen_role)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let clamps_at_end = story_anim_playback(role, 0.0).1 == Wrap::Clamp;
        Some((clip.name.as_str(), clip_duration(clip), clamps_at_end, notifies))
    }

    fn sample_clip_locals_with_combat(
        &self,
        role: StoryAnimRole,
        combat_role: Option<StoryCombatAnimRole>,
        anim_time_sec: f32,
    ) -> (Option<&str>, Vec<Local>) {
        if let Some(cr) = combat_role {
            let wrap = if cr.clamps_at_end() {
                Wrap::Clamp
            } else {
                Wrap::Loop
            };
            let t = if anim_time_sec.is_finite() && anim_time_sec >= 0.0 {
                f64::from(anim_time_sec)
            } else {
                0.0
            };
            if let Some(clip) = self.combat_clips.get(&cr)
                && let Ok(pose) = self.skeleton.sample(clip, t, wrap)
                && pose.locals.len() == self.skeleton.bone_count()
            {
                return (Some(clip.name.as_str()), pose.locals);
            }
            if let Some(clip) = select_story_clip(&self.clips, cr.fallback_story_role())
                && let Ok(pose) = self.skeleton.sample(clip, t, wrap)
                && pose.locals.len() == self.skeleton.bone_count()
            {
                return (Some(clip.name.as_str()), pose.locals);
            }
        }
        if let Some(clip) = select_story_clip(&self.clips, role) {
            let (t, wrap) = story_anim_playback(role, anim_time_sec);
            if let Ok(pose) = self.skeleton.sample(clip, t, wrap)
                && pose.locals.len() == self.skeleton.bone_count()
            {
                return (Some(clip.name.as_str()), pose.locals);
            }
        }
        (None, self.skeleton.bind.clone())
    }

    fn pose_to_palette(&self, pose: &Pose) -> Option<Vec<Mat4>> {
        let palette: Vec<Mat4> = skin_matrices(&self.skeleton, pose)
            .iter()
            .map(Affine::to_engine)
            .collect();
        if palette.len() == self.skeleton.bone_count() && palette.iter().all(Mat4::is_finite) {
            Some(palette)
        } else {
            None
        }
    }

    fn visual_feet_world_pos(&self, world_mat: &Mat4, pose: &Pose) -> [f32; 3] {
        let (live_xy, live_min_z) = pose_bone_center_xy_and_min_z(pose);
        let delta_xy = [
            live_xy[0] - self.bind_bone_center_xy[0],
            live_xy[1] - self.bind_bone_center_xy[1],
        ];
        let local_bottom_z = live_min_z - self.foot_clearance_below_lowest_bone_uu;
        let world = world_mat.apply([delta_xy[0], delta_xy[1], local_bottom_z, 1.0]);
        if world[0].is_finite() && world[1].is_finite() && world[2].is_finite() {
            [world[0], world[1], world[2]]
        } else {
            let fallback = world_mat.apply([0.0, 0.0, self.ground_offset_z_uu, 1.0]);
            [fallback[0], fallback[1], fallback[2]]
        }
    }

    #[cfg(test)]
    fn sample_palette(&self, role: StoryAnimRole, anim_time_sec: f32) -> Option<Vec<Mat4>> {
        let clip = select_story_clip(&self.clips, role)?;
        let (t, wrap) = story_anim_playback(role, anim_time_sec);
        let pose = self.skeleton.sample(clip, t, wrap).ok()?;
        self.pose_to_palette(&pose)
    }
}

/// Returns `(mean_xy, min_z)` across all finite bone origins in `pose` (model space, uu).
fn pose_bone_center_xy_and_min_z(pose: &Pose) -> ([f32; 2], f32) {
    let mut sum_x = 0.0f64;
    let mut sum_y = 0.0f64;
    let mut min_z = f64::INFINITY;
    let mut count = 0usize;
    for m in &pose.model {
        let t = m.translation;
        if t.iter().all(|c| c.is_finite()) {
            sum_x += t[0];
            sum_y += t[1];
            if t[2] < min_z {
                min_z = t[2];
            }
            count += 1;
        }
    }
    if count == 0 {
        ([0.0, 0.0], 0.0)
    } else {
        let inv = 1.0 / (count as f64);
        ([(sum_x * inv) as f32, (sum_y * inv) as f32], min_z as f32)
    }
}

/// Per-actor runtime animation, cross-fade, procedural wheel-spin, temporal look-at smoothing,
/// and grounded floor-Z tracking retained across frames inside [`StoryActorLayer`]
/// (**UNVERIFIED** host state).
#[derive(Debug, Clone)]
struct StoryActorRuntimeState {
    archetype: StoryActorArchetype,
    last_role: StoryAnimRole,
    last_clip_name: Option<String>,
    last_anim_time_sec: f32,
    last_feet_pos_uu: [f32; 3],
    rendered_yaw_rad: f32,
    last_matinee_driven: bool,
    last_locals: Vec<Local>,
    blend_from_locals: Option<Vec<Local>>,
    blend_elapsed_sec: f32,
    wheel_angle_rad: f64,
    claptrap_look_pitch_rad: f64,
    /// Temporally damped model-space look-at target `[x, y, z]` (uu) held steady while blending
    /// out behind the actor so crossing the 180-degree rear seam never snaps (**UNVERIFIED**).
    look_at_smoothed_target_model_uu: Option<[f32; 3]>,
    /// Temporally damped look-at blend weight in `0.0..=1.0` (**UNVERIFIED**).
    look_at_blend_weight: f64,
    last_notify_clip_name: Option<String>,
    last_notify_time_sec: f32,
    clip_zero_notify_fired: bool,
    last_grounded_z_uu: Option<f32>,
    min_matinee_feet_z_uu: Option<f32>,
    last_seen_frame: u64,
}

/// CPU-evaluated per-frame actor pose, skin palette, bone model affines, and projected ground shadow.
struct EvaluatedStoryActor {
    world_mat: Mat4,
    effective_scale: f32,
    palette: Vec<Mat4>,
    bone_models: Vec<Affine>,
    ground_shadow: Option<crate::vfx::GroundShadowVisual>,
    emitted_notifies: Vec<AnimNotifyAudioEvent>,
}

fn sanitize_nonneg_sec(sec: f32) -> f32 {
    if sec.is_finite() && sec >= 0.0 { sec } else { 0.0 }
}

fn infer_anim_dt_sec(prev_t: f32, curr_t: f32) -> f32 {
    let p = sanitize_nonneg_sec(prev_t);
    let c = sanitize_nonneg_sec(curr_t);
    let delta = c - p;
    if delta >= 0.0 {
        delta
    } else if p > 3500.0 && c < 10.0 {
        // Handle `early_campaign::wrap_anim_time` modulo-3600 wrap cleanly.
        ((3600.0 - p) + c).min(0.25)
    } else {
        0.0
    }
}

fn smooth_visual_yaw_rad(current_yaw: f32, target_yaw: f32, dt_sec: f32) -> f32 {
    if !target_yaw.is_finite() {
        return if current_yaw.is_finite() { current_yaw } else { 0.0 };
    }
    if !current_yaw.is_finite() {
        return target_yaw;
    }
    if !dt_sec.is_finite() || dt_sec <= 0.0 {
        return current_yaw;
    }
    let tau = std::f64::consts::TAU;
    let diff = (f64::from(target_yaw) - f64::from(current_yaw) + std::f64::consts::PI)
        .rem_euclid(tau)
        - std::f64::consts::PI;
    // Fast visual slew (6.5 rad/s, tau=0.08 s) passes already-slewed gameplay yaw through cleanly
    // while smoothing raw instant 90/180-deg patrol corner snaps (**UNVERIFIED** host smoothing).
    let max_step = (6.5 * f64::from(dt_sec)).min(std::f64::consts::PI);
    let alpha = (f64::from(dt_sec) / (f64::from(dt_sec) + 0.08)).clamp(0.0, 1.0);
    let step = (diff * alpha).clamp(-max_step, max_step);
    let next =
        (f64::from(current_yaw) + step + std::f64::consts::PI).rem_euclid(tau) - std::f64::consts::PI;
    next as f32
}

/// Checks whether a bone's local axis maps cleanly onto a desired unit model-space direction
/// (`dot >= 0.5`) in the skeleton's bind pose.
fn bind_bone_axis_aligns_with_model_dir(
    skeleton: &Skeleton,
    bone_idx: usize,
    axis: LookAtAxis,
    invert: bool,
    desired_model_dir: [f64; 3],
) -> bool {
    let Some(bm) = skeleton.bind_model.get(bone_idx) else {
        return true;
    };
    let ax = axis.unit_vec(invert);
    let v = [
        ax[0] * bm.rows[0][0] + ax[1] * bm.rows[1][0] + ax[2] * bm.rows[2][0],
        ax[0] * bm.rows[0][1] + ax[1] * bm.rows[1][1] + ax[2] * bm.rows[2][1],
        ax[0] * bm.rows[0][2] + ax[1] * bm.rows[1][2] + ax[2] * bm.rows[2][2],
    ];
    let len = sqrt_f64(v[0] * v[0] + v[1] * v[1] + v[2] * v[2]);
    if !len.is_finite() || len <= 1e-6 {
        return true;
    }
    let dot = (v[0] * desired_model_dir[0]
        + v[1] * desired_model_dir[1]
        + v[2] * desired_model_dir[2])
        / len;
    dot.is_finite() && dot >= 0.5
}

/// Returns the runtime [`SkelControlLookAtSpec`] slice for `template`, keeping the zero-allocation
/// borrowed fast path for all non-Claptrap archetypes and already-calibrated Claptrap controls,
/// while normalizing raw cooked `AnimTree_Claptrap` controls so `Bone_Body` stays subtle and
/// un-locked (`!define_up_axis`, `control_strength <= 0.30`), bind axes face model `+X`/`+Z`, and
/// `Bone_Lens` always participates upright when present (**UNVERIFIED** host calibration).
fn effective_look_at_controls(
    template: &StoryActorTemplate,
) -> std::borrow::Cow<'_, [SkelControlLookAtSpec]> {
    const MODEL_FWD: [f64; 3] = [1.0, 0.0, 0.0];
    const MODEL_UP: [f64; 3] = [0.0, 0.0, 1.0];
    if template.archetype != StoryActorArchetype::Claptrap || template.look_at_controls.is_empty() {
        return std::borrow::Cow::Borrowed(&template.look_at_controls);
    }
    let has_lens_bone = template.claptrap_lens_bone.is_some();
    let mut has_lens_ctrl = false;
    let mut needs_adjust = false;
    for ctrl in &template.look_at_controls {
        let Some(bi) = template
            .skeleton
            .names
            .iter()
            .position(|n| n.eq_ignore_ascii_case(&ctrl.bone))
        else {
            continue;
        };
        if !bind_bone_axis_aligns_with_model_dir(
            &template.skeleton,
            bi,
            ctrl.look_at_axis,
            ctrl.invert_look_at_axis,
            MODEL_FWD,
        ) {
            needs_adjust = true;
        }
        if ctrl.bone.eq_ignore_ascii_case("Bone_Body") {
            if ctrl.define_up_axis || ctrl.control_strength > 0.30 || ctrl.max_angle_deg > 24.0 {
                needs_adjust = true;
            }
        } else if ctrl.bone.eq_ignore_ascii_case("Bone_Lens") {
            has_lens_ctrl = true;
            if !ctrl.define_up_axis
                || !bind_bone_axis_aligns_with_model_dir(
                    &template.skeleton,
                    bi,
                    ctrl.up_axis,
                    ctrl.invert_up_axis,
                    MODEL_UP,
                )
            {
                needs_adjust = true;
            }
        }
    }
    if has_lens_bone && !has_lens_ctrl {
        needs_adjust = true;
    }
    if !needs_adjust {
        return std::borrow::Cow::Borrowed(&template.look_at_controls);
    }

    let mut adjusted = Vec::with_capacity(template.look_at_controls.len() + 1);
    let mut added_lens = false;
    for raw in &template.look_at_controls {
        let mut spec = raw.clone().sanitized();
        if let Some(bi) = template
            .skeleton
            .names
            .iter()
            .position(|n| n.eq_ignore_ascii_case(&spec.bone))
        {
            let (fwd_ax, inv_fwd, up_ax, inv_up) =
                infer_bone_forward_and_up_axes(&template.skeleton, bi);
            if !bind_bone_axis_aligns_with_model_dir(
                &template.skeleton,
                bi,
                spec.look_at_axis,
                spec.invert_look_at_axis,
                MODEL_FWD,
            ) {
                spec.look_at_axis = fwd_ax;
                spec.invert_look_at_axis = inv_fwd;
                spec.up_axis = up_ax;
                spec.invert_up_axis = inv_up;
            }
            if spec.bone.eq_ignore_ascii_case("Bone_Body") {
                spec.define_up_axis = false;
                spec.control_strength = spec.control_strength.min(0.25);
                spec.max_angle_deg = spec.max_angle_deg.min(22.0);
                spec.outer_max_angle_deg = spec.outer_max_angle_deg.clamp(45.0, 95.0);
                spec.target_interp_speed = spec.target_interp_speed.clamp(4.0, 8.0);
                spec.out_of_range_blend_time_sec =
                    spec.out_of_range_blend_time_sec.clamp(0.35, 0.80);
            } else if spec.bone.eq_ignore_ascii_case("Bone_Lens") {
                added_lens = true;
                spec.define_up_axis = true;
                if !bind_bone_axis_aligns_with_model_dir(
                    &template.skeleton,
                    bi,
                    spec.up_axis,
                    spec.invert_up_axis,
                    MODEL_UP,
                ) {
                    spec.up_axis = up_ax;
                    spec.invert_up_axis = inv_up;
                }
                spec.control_strength = spec.control_strength.clamp(0.75, 0.95);
                spec.max_angle_deg = spec.max_angle_deg.clamp(35.0, 48.0);
                spec.outer_max_angle_deg = spec.outer_max_angle_deg.clamp(95.0, 125.0);
                spec.target_interp_speed = spec.target_interp_speed.clamp(6.0, 10.0);
                spec.out_of_range_blend_time_sec =
                    spec.out_of_range_blend_time_sec.clamp(0.30, 0.70);
            }
        }
        adjusted.push(spec.sanitized());
    }
    if !added_lens && let Some(lens_idx) = template.claptrap_lens_bone {
        let (fwd_ax, inv_fwd, up_ax, inv_up) =
            infer_bone_forward_and_up_axes(&template.skeleton, lens_idx);
        let mut spec = SkelControlLookAtSpec::new(
            template.skeleton.names[lens_idx].clone(),
            "WillowGame.WillowSkelControl_LookAtActor",
            format!("DefaultLookAt.{}", template.skeleton.names[lens_idx]),
        );
        spec.look_at_axis = fwd_ax;
        spec.invert_look_at_axis = inv_fwd;
        spec.up_axis = up_ax;
        spec.invert_up_axis = inv_up;
        spec.define_up_axis = true;
        spec.limit_based_on_ref_pose = true;
        spec.dead_zone_angle_deg = 0.0;
        spec.max_angle_deg = 45.0;
        spec.outer_max_angle_deg = 120.0;
        spec.control_strength = 0.90;
        spec.target_interp_speed = 8.5;
        spec.out_of_range_blend_time_sec = 0.40;
        adjusted.push(spec.sanitized());
    }
    std::borrow::Cow::Owned(adjusted)
}

/// Checks whether `target_model_uu` lies inside the active front look-at cone of `controls` and
/// returns `(in_range, interp_speed, blend_out_tau_sec)` for smooth temporal look-at damping
/// (**UNVERIFIED** host smoothing).
fn classify_look_at_target_model(
    template: &StoryActorTemplate,
    controls: &[SkelControlLookAtSpec],
    target_model_uu: [f32; 3],
) -> (bool, f64, f64) {
    if controls.is_empty() || !target_model_uu.iter().all(|c| c.is_finite()) {
        return (false, LOOK_AT_DEFAULT_INTERP_SPEED, LOOK_AT_BLEND_OUT_TAU_SEC);
    }
    let mut best_cutoff = 0.0f64;
    let mut all_limited = true;
    let mut ref_origin = [0.0f64; 3];
    let mut ref_fwd = [1.0f64, 0.0, 0.0];
    let mut best_interp = LOOK_AT_DEFAULT_INTERP_SPEED;
    let mut best_out_tau = LOOK_AT_BLEND_OUT_TAU_SEC;
    let mut found_bone = false;

    for ctrl in controls {
        let Some(bi) = template
            .skeleton
            .names
            .iter()
            .position(|n| n.eq_ignore_ascii_case(&ctrl.bone))
        else {
            continue;
        };
        if !(ctrl.enable_limit && ctrl.disable_beyond_limit) {
            all_limited = false;
        }
        let outer = f64::from(ctrl.outer_max_angle_deg).max(f64::from(ctrl.max_angle_deg));
        if !found_bone || outer >= best_cutoff {
            best_cutoff = outer;
            if let Some(bm) = template.skeleton.bind_model.get(bi) {
                ref_origin = bm.translation;
                let ax = ctrl.look_at_axis.unit_vec(ctrl.invert_look_at_axis);
                let f = [
                    ax[0] * bm.rows[0][0] + ax[1] * bm.rows[1][0] + ax[2] * bm.rows[2][0],
                    ax[0] * bm.rows[0][1] + ax[1] * bm.rows[1][1] + ax[2] * bm.rows[2][1],
                    ax[0] * bm.rows[0][2] + ax[1] * bm.rows[1][2] + ax[2] * bm.rows[2][2],
                ];
                let fl = sqrt_f64(f[0] * f[0] + f[1] * f[1] + f[2] * f[2]);
                if fl.is_finite() && fl > 1e-6 {
                    ref_fwd = [f[0] / fl, f[1] / fl, f[2] / fl];
                }
            }
            if ctrl.target_interp_speed.is_finite() && ctrl.target_interp_speed > 0.0 {
                best_interp = f64::from(ctrl.target_interp_speed).clamp(4.0, 40.0);
            }
            if ctrl.out_of_range_blend_time_sec.is_finite() && ctrl.out_of_range_blend_time_sec > 0.0
            {
                best_out_tau = (f64::from(ctrl.out_of_range_blend_time_sec) * 0.45).clamp(0.08, 0.45);
            }
            found_bone = true;
        }
    }
    if !found_bone {
        return (false, LOOK_AT_DEFAULT_INTERP_SPEED, LOOK_AT_BLEND_OUT_TAU_SEC);
    }
    let dx = f64::from(target_model_uu[0]) - ref_origin[0];
    let dy = f64::from(target_model_uu[1]) - ref_origin[1];
    let dz = f64::from(target_model_uu[2]) - ref_origin[2];
    let dist = sqrt_f64(dx * dx + dy * dy + dz * dz);
    if !dist.is_finite() || dist <= 1e-3 {
        return (false, best_interp, best_out_tau);
    }
    let dot = ((dx * ref_fwd[0] + dy * ref_fwd[1] + dz * ref_fwd[2]) / dist).clamp(-1.0, 1.0);
    let angle_deg = acos_f64(dot).to_degrees();
    let cutoff = if all_limited {
        best_cutoff.min(165.0)
    } else {
        165.0
    };
    (angle_deg.is_finite() && angle_deg <= cutoff, best_interp, best_out_tau)
}

#[allow(clippy::too_many_arguments)]
fn evaluate_actor_frame_cpu(
    template: &StoryActorTemplate,
    inst: &StoryActorDrawInstance,
    pose_override: Option<&StoryActorPoseOverride>,
    look_at_target_uu: Option<[f32; 3]>,
    actor_states: &mut DetMap<String, StoryActorRuntimeState>,
    grounded_refs: &[([f32; 2], f32)],
    explicit_ground_z: Option<f32>,
    explicit_dt_sec: Option<f32>,
    sun_direction: [f32; 3],
    frame_counter: u64,
) -> Option<EvaluatedStoryActor> {
    let scale_mul = if inst.scale_mul.is_finite() && inst.scale_mul > 0.0 {
        inst.scale_mul.clamp(1e-3, 100.0)
    } else {
        1.0
    };
    let effective_scale = template.default_scale * scale_mul;
    // Matinee-driven actors carry exact UE3 `SkeletalMeshActor.Location` origins and must
    // land verbatim without subtracting `ground_offset_z_uu` (lane W6B-INT-WIRE-ALL).
    let ground_offset_z_uu = inst.effective_ground_offset_z_uu(template.ground_offset_z_uu);

    let effective_anim_time = pose_override
        .and_then(|o| o.anim_time_override)
        .unwrap_or(inst.anim_time_sec);
    let combat_role = pose_override.and_then(|o| o.combat_role);
    let pitch_deg = pose_override.map_or(0.0, |o| o.pitch_deg);
    let roll_deg = pose_override.map_or(0.0, |o| o.roll_deg);

    let (clip_name_ref, target_locals) =
        template.sample_clip_locals_with_combat(inst.anim_role, combat_role, effective_anim_time);
    let clip_name_owned = clip_name_ref.map(str::to_owned);
    let safe_anim_time = sanitize_nonneg_sec(effective_anim_time);
    let clean_explicit_dt = explicit_dt_sec.map(sanitize_nonneg_sec);
    let effective_look_at = effective_look_at_controls(template);

    let (
        blended_locals,
        rendered_yaw_rad,
        wheel_angle_rad,
        claptrap_look_pitch_rad,
        look_at_eval_target_model_uu,
        look_at_eval_weight,
        mut cached_grounded_z,
        mut min_matinee_z,
    ) =
        if let Some(state) = actor_states.get_mut(&inst.id) {
            let dist_3d = dist_3d_f64(state.last_feet_pos_uu, inst.feet_pos_uu);
            let dist_xy = dist_xy_f64(
                [state.last_feet_pos_uu[0], state.last_feet_pos_uu[1]],
                [inst.feet_pos_uu[0], inst.feet_pos_uu[1]],
            );
            let archetype_changed =
                state.archetype != inst.archetype || state.last_locals.len() != target_locals.len();
            let teleported =
                !dist_3d.is_finite() || dist_3d > f64::from(CROSSFADE_TELEPORT_DIST_UU);
            let cinematic_cut = is_cinematic_cut_role(state.last_role)
                || is_cinematic_cut_role(inst.anim_role)
                || state.last_matinee_driven != inst.matinee_driven;
            let role_changed = state.last_role != inst.anim_role;
            let clip_changed = state.last_clip_name.as_deref() != clip_name_ref;

            let step_dt_sec = match clean_explicit_dt {
                Some(dt) => dt,
                None if role_changed || clip_changed => 0.0,
                None => infer_anim_dt_sec(state.last_anim_time_sec, safe_anim_time),
            };

            if archetype_changed || teleported || cinematic_cut {
                state.blend_from_locals = None;
                state.blend_elapsed_sec = 0.0;
                state.rendered_yaw_rad = inst.yaw_rad;
                if archetype_changed || teleported {
                    state.wheel_angle_rad = 0.0;
                    state.min_matinee_feet_z_uu = None;
                    if archetype_changed
                        || !inst.matinee_driven
                        || dist_xy > MATINEE_GROUND_REF_SEARCH_RADIUS_UU
                    {
                        state.last_grounded_z_uu = None;
                    }
                }
            } else if clip_changed
                || (role_changed && safe_anim_time < state.last_anim_time_sec)
            {
                state.blend_from_locals = Some(state.last_locals.clone());
                state.blend_elapsed_sec = clean_explicit_dt.unwrap_or(0.0);
            } else if state.blend_from_locals.is_some() {
                state.blend_elapsed_sec += step_dt_sec;
            }

            if inst.archetype == StoryActorArchetype::Claptrap
                && !inst.matinee_driven
                && !is_cinematic_cut_role(inst.anim_role)
                && !archetype_changed
                && !teleported
                && !cinematic_cut
            {
                state.rendered_yaw_rad =
                    smooth_visual_yaw_rad(state.rendered_yaw_rad, inst.yaw_rad, step_dt_sec);
            } else {
                state.rendered_yaw_rad = inst.yaw_rad;
            }

            let blended = if let Some(ref from_locals) = state.blend_from_locals {
                let alpha = f64::from(state.blend_elapsed_sec) / f64::from(CROSSFADE_DURATION_SEC);
                if alpha >= 1.0 {
                    state.blend_from_locals = None;
                    state.blend_elapsed_sec = 0.0;
                    target_locals
                } else {
                    blend_pose_locals(from_locals, &target_locals, alpha.clamp(0.0, 1.0))
                }
            } else {
                target_locals
            };

            // Accumulate Claptrap procedural wheel spin proportional to horizontal travel when
            // moving on the ground (skipped during Matinee / cinematic cuts / teleports).
            if inst.archetype == StoryActorArchetype::Claptrap
                && template.claptrap_wheel_bone.is_some()
                && !inst.matinee_driven
                && !is_cinematic_cut_role(inst.anim_role)
                && !archetype_changed
                && !teleported
            {
                let speed_dt = if let Some(dt) = clean_explicit_dt {
                    dt
                } else if step_dt_sec > 0.0 {
                    step_dt_sec
                } else if dist_xy > 0.0 {
                    // Nominal 60 Hz frame interval when position moved on a clip-switch frame
                    // without an explicit `dt_sec` parameter.
                    1.0 / 60.0
                } else {
                    0.0
                };
                let d_angle = claptrap_wheel_delta_angle_rad(
                    [state.last_feet_pos_uu[0], state.last_feet_pos_uu[1]],
                    [inst.feet_pos_uu[0], inst.feet_pos_uu[1]],
                    state.rendered_yaw_rad,
                    effective_scale,
                    speed_dt,
                );
                if d_angle != 0.0 {
                    state.wheel_angle_rad =
                        (state.wheel_angle_rad + d_angle).rem_euclid(std::f64::consts::TAU);
                }
            }

            // Smooth temporal look-at state (target damping + smooth behind-the-back blend-out).
            let raw_target_model = if !inst.matinee_driven
                && !is_cinematic_cut_role(inst.anim_role)
                && !effective_look_at.is_empty()
                && let Some(target_uu) = look_at_target_uu
            {
                world_point_to_actor_model_uu_with_pitch_roll(
                    inst.feet_pos_uu,
                    state.rendered_yaw_rad,
                    pitch_deg,
                    roll_deg,
                    effective_scale,
                    ground_offset_z_uu,
                    target_uu,
                )
            } else {
                None
            };
            let (in_range, interp_speed, out_tau) = match raw_target_model {
                Some(t) => classify_look_at_target_model(template, &effective_look_at, t),
                None => (false, LOOK_AT_DEFAULT_INTERP_SPEED, LOOK_AT_BLEND_OUT_TAU_SEC),
            };
            // On live inferred-dt (`clean_explicit_dt.is_none()`) frames where `step_dt_sec == 0.0`:
            // - Across role/clip transitions (`role_changed || clip_changed`), hold smoothed gaze
            //   steady instead of snapping to `1.0` / `0.0`.
            // - On repeated same-timestamp frames (clamped clip ends like `IntroDig`/`IntroSpeech`
            //   or sub-tick frames), advance smoothly with a small `1/120 s` step instead of
            //   snapping instantaneously, while explicit paused frames (`Some(0.0)`) stay frozen
            //   (**UNVERIFIED** host smoothing).
            let look_at_dt_sec = if step_dt_sec > 0.0 {
                step_dt_sec
            } else if clean_explicit_dt.is_none() && !role_changed && !clip_changed {
                1.0 / 120.0
            } else {
                0.0
            };
            if archetype_changed || teleported || cinematic_cut {
                if in_range && let Some(t) = raw_target_model {
                    state.look_at_smoothed_target_model_uu = Some(t);
                    state.look_at_blend_weight = 1.0;
                } else {
                    state.look_at_smoothed_target_model_uu = None;
                    state.look_at_blend_weight = 0.0;
                }
            } else if look_at_dt_sec > 0.0 {
                let dt_f64 = f64::from(look_at_dt_sec);
                if in_range && let Some(t) = raw_target_model {
                    let prev_w = state.look_at_blend_weight;
                    let w_alpha =
                        (1.0 - exp_f64(-dt_f64 / LOOK_AT_BLEND_IN_TAU_SEC)).clamp(0.0, 1.0);
                    state.look_at_blend_weight = (prev_w + (1.0 - prev_w) * w_alpha).clamp(0.0, 1.0);
                    state.look_at_smoothed_target_model_uu =
                        if prev_w <= 0.02 || state.look_at_smoothed_target_model_uu.is_none() {
                            Some(t)
                        } else if let Some(prev_t) = state.look_at_smoothed_target_model_uu {
                            let t_alpha = (1.0 - exp_f64(-dt_f64 * interp_speed)).clamp(0.0, 1.0);
                            Some([
                                (f64::from(prev_t[0])
                                    + (f64::from(t[0]) - f64::from(prev_t[0])) * t_alpha)
                                    as f32,
                                (f64::from(prev_t[1])
                                    + (f64::from(t[1]) - f64::from(prev_t[1])) * t_alpha)
                                    as f32,
                                (f64::from(prev_t[2])
                                    + (f64::from(t[2]) - f64::from(prev_t[2])) * t_alpha)
                                    as f32,
                            ])
                        } else {
                            Some(t)
                        };
                } else {
                    let w_alpha = (1.0 - exp_f64(-dt_f64 / out_tau)).clamp(0.0, 1.0);
                    state.look_at_blend_weight =
                        (state.look_at_blend_weight * (1.0 - w_alpha)).clamp(0.0, 1.0);
                    if state.look_at_blend_weight < 1e-4 {
                        state.look_at_blend_weight = 0.0;
                        state.look_at_smoothed_target_model_uu = None;
                    }
                }
            }

            let desired_ct_pitch = look_at_target_uu
                .filter(|_| {
                    inst.archetype == StoryActorArchetype::Claptrap
                        && effective_look_at.is_empty()
                        && !inst.matinee_driven
                        && !is_cinematic_cut_role(inst.anim_role)
                })
                .map_or(0.0, |target_uu| {
                    compute_claptrap_look_pitch_rad(
                        inst.feet_pos_uu,
                        state.rendered_yaw_rad,
                        effective_scale,
                        target_uu,
                    )
                });
            if archetype_changed || teleported || cinematic_cut {
                state.claptrap_look_pitch_rad = desired_ct_pitch;
            } else if look_at_dt_sec > 0.0 {
                let alpha = (1.0
                    - exp_f64(-f64::from(look_at_dt_sec) / CLAPTRAP_LOOK_AT_PITCH_TAU_SEC))
                .clamp(0.0, 1.0);
                state.claptrap_look_pitch_rad +=
                    (desired_ct_pitch - state.claptrap_look_pitch_rad) * alpha;
            }

            state.archetype = inst.archetype;
            state.last_role = inst.anim_role;
            state.last_clip_name = clip_name_owned;
            state.last_anim_time_sec = safe_anim_time;
            state.last_feet_pos_uu = inst.feet_pos_uu;
            state.last_matinee_driven = inst.matinee_driven;
            state.last_locals = blended.clone();
            state.last_seen_frame = frame_counter;

            (
                blended,
                state.rendered_yaw_rad,
                state.wheel_angle_rad,
                state.claptrap_look_pitch_rad,
                state.look_at_smoothed_target_model_uu,
                state.look_at_blend_weight,
                state.last_grounded_z_uu,
                state.min_matinee_feet_z_uu,
            )
        } else {
            let init_grounded = (!inst.matinee_driven).then_some(inst.feet_pos_uu[2]);
            let init_target_model = if !inst.matinee_driven
                && !is_cinematic_cut_role(inst.anim_role)
                && !effective_look_at.is_empty()
                && let Some(target_uu) = look_at_target_uu
            {
                world_point_to_actor_model_uu_with_pitch_roll(
                    inst.feet_pos_uu,
                    inst.yaw_rad,
                    pitch_deg,
                    roll_deg,
                    effective_scale,
                    ground_offset_z_uu,
                    target_uu,
                )
            } else {
                None
            };
            let (init_in_range, _, _) = match init_target_model {
                Some(t) => classify_look_at_target_model(template, &effective_look_at, t),
                None => (false, LOOK_AT_DEFAULT_INTERP_SPEED, LOOK_AT_BLEND_OUT_TAU_SEC),
            };
            let (init_smoothed, init_weight) = if init_in_range && let Some(t) = init_target_model {
                (Some(t), 1.0)
            } else {
                (None, 0.0)
            };
            let init_ct_pitch = look_at_target_uu
                .filter(|_| {
                    inst.archetype == StoryActorArchetype::Claptrap
                        && effective_look_at.is_empty()
                        && !inst.matinee_driven
                        && !is_cinematic_cut_role(inst.anim_role)
                })
                .map_or(0.0, |target_uu| {
                    compute_claptrap_look_pitch_rad(
                        inst.feet_pos_uu,
                        inst.yaw_rad,
                        effective_scale,
                        target_uu,
                    )
                });
            actor_states.insert(
                inst.id.clone(),
                StoryActorRuntimeState {
                    archetype: inst.archetype,
                    last_role: inst.anim_role,
                    last_clip_name: clip_name_owned,
                    last_anim_time_sec: safe_anim_time,
                    last_feet_pos_uu: inst.feet_pos_uu,
                    rendered_yaw_rad: inst.yaw_rad,
                    last_matinee_driven: inst.matinee_driven,
                    last_locals: target_locals.clone(),
                    blend_from_locals: None,
                    blend_elapsed_sec: 0.0,
                    wheel_angle_rad: 0.0,
                    claptrap_look_pitch_rad: init_ct_pitch,
                    look_at_smoothed_target_model_uu: init_smoothed,
                    look_at_blend_weight: init_weight,
                    last_notify_clip_name: None,
                    last_notify_time_sec: 0.0,
                    clip_zero_notify_fired: false,
                    last_grounded_z_uu: init_grounded,
                    min_matinee_feet_z_uu: None,
                    last_seen_frame: frame_counter,
                },
            );
            (
                target_locals,
                inst.yaw_rad,
                0.0,
                init_ct_pitch,
                init_smoothed,
                init_weight,
                init_grounded,
                None,
            )
        };

    let world_mat = story_actor_world_matrix_with_pitch_roll(
        inst.feet_pos_uu,
        rendered_yaw_rad,
        pitch_deg,
        roll_deg,
        effective_scale,
        ground_offset_z_uu,
    )?;

    let mut final_locals = blended_locals;
    if inst.archetype == StoryActorArchetype::Claptrap
        && let Some(wheel_bone_idx) = template.claptrap_wheel_bone
        && !inst.matinee_driven
        && !is_cinematic_cut_role(inst.anim_role)
    {
        let _ = apply_wheel_spin_to_pose(
            &template.skeleton,
            wheel_bone_idx,
            &mut final_locals,
            wheel_angle_rad,
        );
    }

    // Apply bone-level look-at rotations:
    // 1. Cooked / inferred `SkelControlLookAt` (`Bone_Body` + `Bone_Lens` on Claptrap; `Neck`,
    //    `Head`, `lEye`, `rEye` on humanoids; `Head` on Bullymongs & Skags) using temporally
    //    smoothed target & blend weight so behind-the-back crossings and target clears decay
    //    smoothly without snapping (**UNVERIFIED** in running game).
    // 2. Fallback pitch-only tilt for Claptrap only when `look_at_controls` was explicitly cleared.
    if !inst.matinee_driven && !is_cinematic_cut_role(inst.anim_role) {
        if !effective_look_at.is_empty() {
            if look_at_eval_weight > 1e-4
                && let Some(target_model_uu) = look_at_eval_target_model_uu
            {
                let _ = apply_skel_control_look_at(
                    &template.skeleton,
                    &mut final_locals,
                    &effective_look_at,
                    target_model_uu,
                    look_at_eval_weight as f32,
                );
            }
        } else if inst.archetype == StoryActorArchetype::Claptrap
            && claptrap_look_pitch_rad.abs() > 1e-5
        {
            match (template.claptrap_body_bone, template.claptrap_lens_bone) {
                (Some(body), Some(lens)) => {
                    let _ = apply_claptrap_look_pitch_to_bone(
                        &template.skeleton,
                        body,
                        &mut final_locals,
                        claptrap_look_pitch_rad * 0.65,
                    );
                    let _ = apply_claptrap_look_pitch_to_bone(
                        &template.skeleton,
                        lens,
                        &mut final_locals,
                        claptrap_look_pitch_rad * 0.35,
                    );
                }
                (Some(body), None) => {
                    let _ = apply_claptrap_look_pitch_to_bone(
                        &template.skeleton,
                        body,
                        &mut final_locals,
                        claptrap_look_pitch_rad,
                    );
                }
                (None, Some(lens)) => {
                    let _ = apply_claptrap_look_pitch_to_bone(
                        &template.skeleton,
                        lens,
                        &mut final_locals,
                        claptrap_look_pitch_rad,
                    );
                }
                (None, None) => {}
            }
        }
    }

    let final_pose = template
        .skeleton
        .pose_from_locals(final_locals)
        .unwrap_or_else(|_| template.skeleton.bind_pose());
    let palette = template
        .pose_to_palette(&final_pose)
        .unwrap_or_else(|| template.bind_palette.clone());

    let visual_feet_uu = template.visual_feet_world_pos(&world_mat, &final_pose);
    let visual_xy = [visual_feet_uu[0], visual_feet_uu[1]];

    // Resolve grounded floor Z for contact shadow projection (works for both grounded actors and
    // Matinee / cinematic pose overrides, never floating rigidly underneath mid-air feet).
    let ground_z_uu = if let Some(gz) = explicit_ground_z.filter(|z| z.is_finite()) {
        cached_grounded_z = Some(gz);
        gz
    } else if !inst.matinee_driven {
        cached_grounded_z = Some(inst.feet_pos_uu[2]);
        min_matinee_z = None;
        inst.feet_pos_uu[2]
    } else {
        let updated_min = min_matinee_z.map_or(visual_feet_uu[2], |m| m.min(visual_feet_uu[2]));
        min_matinee_z = Some(updated_min);
        if let Some(prev_gz) = cached_grounded_z.filter(|z| z.is_finite()) {
            let clamped = prev_gz.min(visual_feet_uu[2]);
            cached_grounded_z = Some(clamped);
            clamped
        } else {
            // Inherit the nearest grounded actor's floor Z on this frame when available (e.g.
            // Knuckle Dragger leaping above Claptrap on the shelter floor during `InterpData_11`).
            let nearest_ref = grounded_refs
                .iter()
                .filter(|&&(ref_xy, ref_z)| {
                    ref_z.is_finite()
                        && ref_z <= visual_feet_uu[2] + 24.0
                        && dist_xy_f64(ref_xy, visual_xy) <= MATINEE_GROUND_REF_SEARCH_RADIUS_UU
                })
                .min_by(|&&(a_xy, _), &&(b_xy, _)| {
                    dist_xy_f64(a_xy, visual_xy).total_cmp(&dist_xy_f64(b_xy, visual_xy))
                })
                .map(|&(_, ref_z)| ref_z);
            nearest_ref.unwrap_or(updated_min)
        }
    };

    if let Some(state) = actor_states.get_mut(&inst.id) {
        state.last_grounded_z_uu = cached_grounded_z;
        state.min_matinee_feet_z_uu = min_matinee_z;
    }

    let height_above_ground = (visual_feet_uu[2] - ground_z_uu).max(0.0);
    let ground_shadow = template.shadow_bounds.project_above_ground(
        visual_xy,
        ground_z_uu,
        height_above_ground,
        rendered_yaw_rad,
        effective_scale,
        sun_direction,
    );

    // Edge-trigger cooked `AnimNotify_AkEvent` foley/audio events across `(prev_t, curr_t]` with
    // clean wrap-around, zero spam when paused (`dt == 0`), and per-tick deduplication.
    let mut emitted_notifies = Vec::new();
    if let Some((active_clip_name, clip_dur_sec, clamps_at_end, notifies)) =
        template.resolve_active_clip_notifies(inst.anim_role, combat_role)
        && let Some(state) = actor_states.get_mut(&inst.id)
    {
        let normalized_t = if clip_dur_sec.is_finite() && clip_dur_sec > 0.0 {
            if clamps_at_end {
                safe_anim_time.min(clip_dur_sec)
            } else {
                (f64::from(safe_anim_time).rem_euclid(f64::from(clip_dur_sec))) as f32
            }
        } else {
            safe_anim_time
        };
        let paused = clean_explicit_dt.is_some_and(|dt| dt <= 0.0);
        // Never advance `last_notify_time_sec` or switch tracked clip while paused (`dt == 0.0`)
        // so notifies are never swallowed if `anim_time_sec` or clip changes during pause.
        if !paused {
            let notify_clip_changed =
                state.last_notify_clip_name.as_deref() != Some(active_clip_name);
            if notify_clip_changed {
                state.last_notify_clip_name = Some(active_clip_name.to_string());
                state.last_notify_time_sec = normalized_t;
                state.clip_zero_notify_fired = false;
                if !notifies.is_empty() && normalized_t > 0.0 {
                    let mut dedup: BTreeSet<(String, Option<String>, u32)> = BTreeSet::new();
                    for n in notifies {
                        if n.time_sec >= 0.0
                            && n.time_sec <= normalized_t
                            && dedup.insert((
                                n.event_name.clone(),
                                n.bone_name.clone(),
                                n.time_sec.to_bits(),
                            ))
                        {
                            let pos_uu = resolve_notify_world_pos_uu(
                                &template.skeleton,
                                &final_pose,
                                &world_mat,
                                n.bone_name.as_deref(),
                                inst.feet_pos_uu,
                            );
                            emitted_notifies.push(AnimNotifyAudioEvent {
                                actor_id: inst.id.clone(),
                                event_name: n.event_name.clone(),
                                position_uu: pos_uu,
                                bone_name: n.bone_name.clone(),
                                notify_time_sec: n.time_sec,
                            });
                        }
                    }
                    state.clip_zero_notify_fired = true;
                }
            } else {
                let prev_t = state.last_notify_time_sec;
                if !notifies.is_empty() && normalized_t != prev_t {
                    let wrapped = !clamps_at_end && normalized_t < prev_t;
                    let include_zero =
                        !state.clip_zero_notify_fired && prev_t == 0.0 && normalized_t > 0.0;
                    let mut dedup: BTreeSet<(String, Option<String>, u32)> = BTreeSet::new();
                    for n in notifies {
                        let t = n.time_sec;
                        let hit = if wrapped {
                            t > prev_t || t <= normalized_t
                        } else if include_zero {
                            t >= 0.0 && t <= normalized_t
                        } else {
                            t > prev_t && t <= normalized_t
                        };
                        if hit
                            && dedup.insert((
                                n.event_name.clone(),
                                n.bone_name.clone(),
                                t.to_bits(),
                            ))
                        {
                            let pos_uu = resolve_notify_world_pos_uu(
                                &template.skeleton,
                                &final_pose,
                                &world_mat,
                                n.bone_name.as_deref(),
                                inst.feet_pos_uu,
                            );
                            emitted_notifies.push(AnimNotifyAudioEvent {
                                actor_id: inst.id.clone(),
                                event_name: n.event_name.clone(),
                                position_uu: pos_uu,
                                bone_name: n.bone_name.clone(),
                                notify_time_sec: t,
                            });
                        }
                    }
                    if include_zero || wrapped {
                        state.clip_zero_notify_fired = true;
                    }
                }
                state.last_notify_time_sec = normalized_t;
            }
        }
    }

    Some(EvaluatedStoryActor {
        world_mat,
        effective_scale,
        palette,
        bone_models: final_pose.model,
        ground_shadow,
        emitted_notifies,
    })
}

fn push_anim_notify_events_into(
    pending: &mut Vec<AnimNotifyAudioEvent>,
    events: Vec<AnimNotifyAudioEvent>,
) {
    for ev in events {
        if pending.len() >= MAX_PENDING_ANIM_NOTIFY_AUDIO_EVENTS {
            pending.remove(0);
        }
        pending.push(ev);
    }
}

fn resolve_notify_world_pos_uu(
    skeleton: &Skeleton,
    pose: &Pose,
    world_mat: &Mat4,
    bone_name: Option<&str>,
    fallback_pos_uu: [f32; 3],
) -> [f32; 3] {
    if let Some(name) = bone_name
        && let Some(idx) = skeleton
            .names
            .iter()
            .position(|b| b.eq_ignore_ascii_case(name))
        && let Some(bm) = pose.model.get(idx)
    {
        let p = world_mat.apply([
            bm.translation[0] as f32,
            bm.translation[1] as f32,
            bm.translation[2] as f32,
            1.0,
        ]);
        if p[0].is_finite() && p[1].is_finite() && p[2].is_finite() {
            return [p[0], p[1], p[2]];
        }
    }
    if fallback_pos_uu.iter().all(|c| c.is_finite()) {
        fallback_pos_uu
    } else {
        [0.0, 0.0, 0.0]
    }
}

/// Maximum cached dynamic `bHidden` visibility overrides retained on [`StoryActorLayer`]
/// (**UNVERIFIED** host guard).
const MAX_STORY_VISIBILITY_OVERRIDES: usize = 256;

/// Cooked per-material-slot SM3 shader metadata and decoded RGBA8 texture cache for one
/// [`StoryActorArchetype`], ready to bind compiled BL2 `FGPUSkinVertexFactory` shaders via
/// [`crate::render::SceneRenderer::build_sm3_skinned_runtime`] (`UNVERIFIED` against live
/// `Borderlands2.exe`).
#[derive(Debug, Clone, Default)]
pub struct StoryActorSm3MaterialBundle {
    /// Resolved [`crate::draw::Sm3MaterialData`] per material slot (parallel to
    /// `SkeletalMesh::materials` / `NativeSkeletalMesh::material_paths`).
    pub slot_sm3: Vec<Option<crate::draw::Sm3MaterialData>>,
    /// Decoded RGBA8 textures keyed by lowercase UE3 texture path (`(width, height, rgba)`).
    pub texture_cache: DetMap<String, (u32, u32, Vec<u8>)>,
}

/// Summary SM3->WGSL `FGPUSkinVertexFactory` binding and active draw statistics for
/// [`StoryActorLayer`] (`UNVERIFIED` against live `Borderlands2.exe`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StoryActorSm3Stats {
    /// Number of loaded archetypes that bound at least one compiled SM3 skinned section.
    pub sm3_archetypes: usize,
    /// Total sections bound to [`Sm3SkinnedRuntime`] across all loaded archetypes.
    pub bound_sections: usize,
    /// Total draw sections inspected across all archetypes that built an [`Sm3SkinnedRuntime`].
    pub total_sections: usize,
    /// Number of bound sections using `FGPUSkinVertexFactory` / `FGPUSkinMorphVertexFactory`.
    pub gpu_skin_vf_sections: usize,
    /// Number of sections falling back cleanly to [`SkinnedMesh`].
    pub fallback_sections: usize,
    /// Number of active instances drawn via [`Sm3SkinnedRuntime`] during the last `prepare`.
    pub active_sm3_instances: usize,
    /// Number of active instances drawn via fallback [`SkinnedMesh`] during the last `prepare`.
    pub active_fallback_instances: usize,
}

/// Exact reason a [`StoryActorLayer`] skeletal draw section remained on fallback [`SkinnedMesh`]
/// instead of binding a compiled BL2 `FGPUSkinVertexFactory` [`Sm3SkinnedRuntime`] pipeline
/// (`UNVERIFIED` host diagnostic).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StoryActorSm3SectionFallbackReason {
    /// Host-appended synthetic `Claptrap_AntennaBeacon_Emissive` octahedron (no cooked BL2
    /// `RefShaderCache` material or shader exists for this synthetic section).
    SyntheticAntennaBeacon,
    /// No [`StoryActorSm3MaterialBundle`] was ingested for this archetype.
    MissingMaterialBundle,
    /// The ingested [`StoryActorSm3MaterialBundle`] had no resolved `Sm3MaterialData` for this
    /// section's material slot.
    MissingSlotMaterialData,
    /// `Sm3MaterialData` was present, but [`Sm3SkinnedRuntime::build`] did not bind the section
    /// (e.g. absent from `RefShaderCache`, incompatible vertex factory, or shader compile/limit
    /// rejection).
    UnboundInShaderCache,
    /// Template mesh failed strict SM3 GPU-skinning pre-checks (empty mesh, `bone_count == 0`,
    /// `bone_count > MAX_BONES`, out-of-range vertex/bone index, >4 influences, or non-finite
    /// vertex/normal/UV/weight data).
    InvalidMeshOrBoneLimit,
    /// SM3 binding has not been attempted yet (e.g. `sm3_enabled == false`, no
    /// `Sm3ShaderLibrary` available, or no renderer-backed prepare/bind pass has run).
    BuildNotAttempted,
}

/// Per-section SM3 binding outcome and fallback reason for one [`StoryActorArchetype`]
/// (`UNVERIFIED` host diagnostic).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoryActorSm3SectionDiagnostic {
    pub section_index: usize,
    pub material_slot: usize,
    pub material_name: String,
    pub is_sm3_bound: bool,
    pub fallback_reason: Option<StoryActorSm3SectionFallbackReason>,
}

/// Per-archetype SM3 binding summary, decoded texture count, and per-section diagnostics
/// (`UNVERIFIED` host diagnostic).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoryActorSm3ArchetypeDiagnostic {
    pub archetype: StoryActorArchetype,
    pub has_material_bundle: bool,
    pub has_sm3_template: bool,
    pub decoded_texture_count: usize,
    pub bound_sections: usize,
    pub total_sections: usize,
    pub gpu_skin_vf_sections: usize,
    pub fallback_sections: usize,
    pub sections: Vec<StoryActorSm3SectionDiagnostic>,
}

fn validate_story_actor_sm3_mesh(mesh: &SkeletalMesh, normals: &[[f32; 3]]) -> Option<(u32, u32)> {
    let bone_count = mesh.bones.len();
    if bone_count == 0
        || bone_count > MAX_BONES
        || mesh.vertices.is_empty()
        || mesh.indices.is_empty()
        || normals.len() != mesh.vertices.len()
    {
        return None;
    }
    let vertex_count = u32::try_from(mesh.vertices.len()).ok()?;
    let index_count = u32::try_from(mesh.indices.len()).ok()?;
    if mesh.indices.iter().any(|&i| i >= vertex_count) {
        return None;
    }
    for (v, n) in mesh.vertices.iter().zip(normals) {
        if !v.position.iter().all(|c| c.is_finite())
            || !n.iter().all(|c| c.is_finite())
            || !v.uv.iter().all(|c| c.is_finite())
            || !v.uv1.iter().all(|c| c.is_finite())
            || v.influences.len() > 4
            || v.influences
                .iter()
                .any(|inf| inf.bone >= bone_count || !inf.weight.is_finite())
        {
            return None;
        }
    }
    Some((vertex_count, index_count))
}

fn collect_story_actor_sm3_raw_sections(
    mesh: &SkeletalMesh,
    index_count: u32,
) -> Vec<(usize, usize, std::ops::Range<u32>)> {
    if mesh.sections.is_empty() {
        return vec![(0, 0, 0..index_count)];
    }
    mesh.sections
        .iter()
        .enumerate()
        .filter_map(|(si, sec)| {
            let start = u32::try_from(sec.first_index).ok()?;
            let tris = u32::try_from(sec.triangle_count).ok()?;
            let end = start.checked_add(tris.checked_mul(3)?)?;
            (end <= index_count && start < end).then_some((si, sec.material, start..end))
        })
        .collect()
}

/// Validates a bone palette and placement matrix before uploading to [`StoryActorLayer`]'s SM3
/// compute-skinning buffers (`UNVERIFIED` host guard).
pub fn story_sm3_palette_and_place_valid(
    bone_count: usize,
    vertex_count: u32,
    palette: &[Mat4],
    place: &Mat4,
) -> bool {
    bone_count > 0
        && bone_count <= MAX_BONES
        && palette.len() == bone_count
        && vertex_count > 0
        && place.is_finite()
        && palette.iter().all(Mat4::is_finite)
}

/// Pure-CPU diagnostic evaluating whether a [`SkeletalMesh`] and optional
/// [`StoryActorSm3MaterialBundle`] pass strict SM3 GPU-skinning pre-checks and classifying every
/// section's pre-bind status (`UNVERIFIED` host diagnostic).
pub fn diagnose_story_actor_sm3_mesh_and_bundle(
    archetype: StoryActorArchetype,
    mesh: &SkeletalMesh,
    normals: &[[f32; 3]],
    bundle: Option<&StoryActorSm3MaterialBundle>,
) -> StoryActorSm3ArchetypeDiagnostic {
    let has_material_bundle = bundle.is_some();
    let decoded_texture_count = bundle.map_or(0, |b| b.texture_cache.len());
    let mesh_valid = validate_story_actor_sm3_mesh(mesh, normals);
    let raw_sections: Vec<(usize, usize)> = if let Some((_, index_count)) = mesh_valid {
        collect_story_actor_sm3_raw_sections(mesh, index_count)
            .into_iter()
            .map(|(si, mat_slot, _)| (si, mat_slot))
            .collect()
    } else if mesh.sections.is_empty() {
        vec![(0, 0)]
    } else {
        mesh.sections
            .iter()
            .enumerate()
            .map(|(si, sec)| (si, sec.material))
            .collect()
    };

    let mut sections = Vec::with_capacity(raw_sections.len());
    for (si, mat_slot) in raw_sections {
        let material_name = mesh
            .materials
            .get(mat_slot)
            .cloned()
            .unwrap_or_default();
        let reason = if material_name == CLAPTRAP_ANTENNA_BEACON_MAT {
            StoryActorSm3SectionFallbackReason::SyntheticAntennaBeacon
        } else if mesh_valid.is_none() {
            StoryActorSm3SectionFallbackReason::InvalidMeshOrBoneLimit
        } else if let Some(b) = bundle {
            if b.slot_sm3.get(mat_slot).and_then(Option::as_ref).is_some() {
                StoryActorSm3SectionFallbackReason::BuildNotAttempted
            } else {
                StoryActorSm3SectionFallbackReason::MissingSlotMaterialData
            }
        } else {
            StoryActorSm3SectionFallbackReason::MissingMaterialBundle
        };
        sections.push(StoryActorSm3SectionDiagnostic {
            section_index: si,
            material_slot: mat_slot,
            material_name,
            is_sm3_bound: false,
            fallback_reason: Some(reason),
        });
    }
    let total_sections = sections.len();
    StoryActorSm3ArchetypeDiagnostic {
        archetype,
        has_material_bundle,
        has_sm3_template: false,
        decoded_texture_count,
        bound_sections: 0,
        total_sections,
        gpu_skin_vf_sections: 0,
        fallback_sections: total_sections,
        sections,
    }
}

fn sm3_mat_path_is_head_or_face(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.contains("head") || lower.contains("face")
}

fn sm3_mat_path_is_body(path: &str) -> bool {
    path.to_ascii_lowercase().contains("body")
}

fn sm3_mat_path_is_secondary_detail(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.contains("head")
        || lower.contains("face")
        || lower.contains("hair")
        || lower.contains("eye")
        || lower.contains("glass")
        || lower.contains("lens")
        || lower.contains("hat")
        || lower.contains("helmet")
        || lower.contains("mask")
        || lower.contains("beard")
        || lower.contains("teeth")
        || lower.contains("gear")
}

fn sm3_slot_material_candidates<'a>(
    slot_paths: &'a [String],
    slot_idx: usize,
    dominant_slot: usize,
    material_overrides: &'a [&'a str],
) -> Vec<&'a str> {
    let mut out: Vec<&'a str> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut push_unique = |raw: &'a str| {
        let trimmed = raw.trim();
        if !trimmed.is_empty()
            && !trimmed.eq_ignore_ascii_case("none")
            && seen.insert(trimmed.to_ascii_lowercase())
        {
            out.push(trimmed);
        }
    };
    let Some(slot_path) = slot_paths.get(slot_idx).map(String::as_str) else {
        for &ov in material_overrides {
            push_unique(ov);
        }
        return out;
    };
    if slot_paths.len() <= 1 {
        for &ov in material_overrides {
            push_unique(ov);
        }
        push_unique(slot_path);
        return out;
    }
    if sm3_mat_path_is_head_or_face(slot_path) {
        for &ov in material_overrides {
            if sm3_mat_path_is_head_or_face(ov) {
                push_unique(ov);
            }
        }
        push_unique(slot_path);
    } else if sm3_mat_path_is_body(slot_path) {
        for &ov in material_overrides {
            if sm3_mat_path_is_body(ov) {
                push_unique(ov);
            }
        }
        for &ov in material_overrides {
            if !sm3_mat_path_is_head_or_face(ov) && !sm3_mat_path_is_body(ov) {
                push_unique(ov);
            }
        }
        push_unique(slot_path);
    } else if slot_idx == dominant_slot && !sm3_mat_path_is_secondary_detail(slot_path) {
        for &ov in material_overrides {
            if !sm3_mat_path_is_head_or_face(ov) {
                push_unique(ov);
            }
        }
        push_unique(slot_path);
    } else {
        push_unique(slot_path);
    }
    out
}

/// Resolves per-material-slot [`crate::draw::Sm3MaterialData`] and mip-capped RGBA8 textures for
/// each requested [`StoryActorArchetype`] from an already-open [`ow_assets::scene::Scene`] and
/// [`crate::material::MaterialLibrary`] (`UNVERIFIED` against live `Borderlands2.exe`).
pub fn extract_story_actor_sm3_materials_from_scene(
    defs: &mut ow_defs::DefStore,
    space: &mut ow_object::heap::ObjectSpace,
    scene: &ow_assets::scene::Scene,
    mat_lib: &mut crate::material::MaterialLibrary,
    archetypes: &[StoryActorArchetype],
) -> DetMap<StoryActorArchetype, StoryActorSm3MaterialBundle> {
    let mut out = DetMap::new();
    if archetypes.is_empty() {
        return out;
    }
    // Index all `SkeletalMesh` exports across loaded scene sublevels once.
    struct IndexedSkelExport {
        pkg_id: ow_package::package::PackageId,
        export_1based: i32,
        rel_lower: String,
        leaf_lower: String,
    }
    let mut skel_exports: Vec<IndexedSkelExport> = Vec::new();
    for level in &scene.levels {
        let pkg = defs.packages().shared(level.package);
        for (ei, exp) in pkg.exports.iter().enumerate() {
            let Ok(cls) = pkg.path_of(exp.class) else {
                continue;
            };
            if !cls.ends_with("SkeletalMesh") {
                continue;
            }
            let Ok(rel) = pkg.path_of(ei as i32 + 1) else {
                continue;
            };
            let rel_lower = rel.to_ascii_lowercase();
            let leaf_lower = rel_lower
                .rsplit('.')
                .next()
                .unwrap_or(&rel_lower)
                .to_owned();
            skel_exports.push(IndexedSkelExport {
                pkg_id: level.package,
                export_1based: ei as i32 + 1,
                rel_lower,
                leaf_lower,
            });
        }
    }

    let mut resolved_mat_cache: DetMap<String, Option<crate::draw::Sm3MaterialData>> = DetMap::new();
    let mut decoded_tex_cache: DetMap<String, Option<(u32, u32, Vec<u8>)>> = DetMap::new();
    let mut mesh_slots_cache: DetMap<(ow_package::package::PackageId, i32), Option<(Vec<String>, usize)>> =
        DetMap::new();

    for &archetype in archetypes {
        if out.contains_key(&archetype) {
            continue;
        }
        let hints = archetype.mesh_search_hints();
        // Match the archetype's cooked `SkeletalMesh` export (exact suffix first, then leaf name).
        let mut matched_export: Option<(ow_package::package::PackageId, i32)> = None;
        for &want in hints.mesh_exports {
            let wl = want.to_ascii_lowercase();
            if let Some(hit) = skel_exports.iter().find(|e| {
                e.rel_lower == wl || e.rel_lower.ends_with(&format!(".{wl}"))
            }) {
                matched_export = Some((hit.pkg_id, hit.export_1based));
                break;
            }
        }
        if matched_export.is_none() {
            for &want in hints.mesh_exports {
                let leaf = want.rsplit('.').next().unwrap_or(want).to_ascii_lowercase();
                if let Some(hit) = skel_exports.iter().find(|e| e.leaf_lower == leaf) {
                    matched_export = Some((hit.pkg_id, hit.export_1based));
                    break;
                }
            }
        }

        let (slot_paths, dominant_slot): (Vec<String>, usize) = if let Some(key) = matched_export {
            let entry = mesh_slots_cache.entry(key).or_insert_with(|| {
                let pkg = defs.packages().shared(key.0);
                let native = ow_assets::skeletal_lods::lod0_to_skeletal_mesh(&pkg, key.1).ok()?;
                let paths = if !native.material_paths.is_empty() {
                    native.material_paths
                } else {
                    native.mesh.materials
                };
                if paths.is_empty() {
                    return None;
                }
                let mut tri_totals = vec![0usize; paths.len()];
                for sec in &native.mesh.sections {
                    if let Some(tot) = tri_totals.get_mut(sec.material) {
                        *tot = tot.saturating_add(sec.triangle_count);
                    }
                }
                let dom = (0..paths.len())
                    .max_by(|&a, &b| tri_totals[a].cmp(&tri_totals[b]).then_with(|| b.cmp(&a)))
                    .unwrap_or(0);
                Some((paths, dom))
            });
            match entry {
                Some((paths, dom)) => (paths.clone(), *dom),
                None => (Vec::new(), 0),
            }
        } else {
            (Vec::new(), 0)
        };

        let mut bundle = StoryActorSm3MaterialBundle::default();
        let slot_count = if slot_paths.is_empty() {
            hints.material_overrides.len().min(1)
        } else {
            slot_paths.len()
        };
        bundle.slot_sm3.reserve(slot_count);

        for slot_idx in 0..slot_count {
            let candidates = sm3_slot_material_candidates(
                &slot_paths,
                slot_idx,
                dominant_slot,
                hints.material_overrides,
            );
            let mut chosen: Option<crate::draw::Sm3MaterialData> = None;
            let mut fallback_any: Option<crate::draw::Sm3MaterialData> = None;
            for mat_path in candidates {
                let key = mat_path.to_ascii_lowercase();
                let resolved = if let Some(cached) = resolved_mat_cache.get(&key) {
                    cached.clone()
                } else {
                    let r = mat_lib.resolve_material_sm3_data(defs, space, scene, mat_path);
                    resolved_mat_cache.insert(key, r.clone());
                    r
                };
                if let Some(data) = resolved {
                    if data.material_id.is_some() || data.base_material_id.is_some() {
                        chosen = Some(data);
                        break;
                    }
                    if fallback_any.is_none() {
                        fallback_any = Some(data);
                    }
                }
            }
            let chosen = chosen.or(fallback_any);
            if let Some(ref data) = chosen {
                for tp in data
                    .cooked_textures
                    .iter()
                    .flatten()
                    .map(String::as_str)
                    .chain(data.named_textures.iter().map(|(_, p)| p.as_str()))
                {
                    let tkey = tp.to_ascii_lowercase();
                    if bundle.texture_cache.contains_key(&tkey) {
                        continue;
                    }
                    let decoded = if let Some(cached) = decoded_tex_cache.get(&tkey) {
                        cached.clone()
                    } else {
                        let d = crate::material::decode_texture_capped(
                            defs,
                            scene,
                            mat_lib,
                            tp,
                            Some(STORY_ACTOR_MIP_CAP),
                        )
                        .ok()
                        .and_then(|tex| {
                            let mip = tex.mips.first()?;
                            let expected = (mip.width as usize)
                                .checked_mul(mip.height as usize)?
                                .checked_mul(4)?;
                            (mip.width > 0 && mip.height > 0 && mip.rgba.len() == expected)
                                .then(|| (mip.width, mip.height, mip.rgba.clone()))
                        });
                        decoded_tex_cache.insert(tkey.clone(), d.clone());
                        d
                    };
                    if let Some(tex_entry) = decoded {
                        bundle.texture_cache.insert(tkey, tex_entry);
                    }
                }
            }
            bundle.slot_sm3.push(chosen);
        }

        if bundle.slot_sm3.iter().any(Option::is_some) {
            out.insert(archetype, bundle);
        }
    }
    out
}

/// Standalone CPU helper loading cooked SM3 material bundles for `archetypes` on `map_name` from
/// `cooked_dir` (`UNVERIFIED` against live `Borderlands2.exe`).
pub fn load_story_actor_sm3_materials_for_map(
    cooked_dir: &Path,
    map_name: &str,
    archetypes: &[StoryActorArchetype],
) -> DetMap<StoryActorArchetype, StoryActorSm3MaterialBundle> {
    let Ok((scene, mut defs, mut space)) =
        ow_assets::scene::Scene::load_at_cached(cooked_dir, map_name, None)
    else {
        return DetMap::new();
    };
    let mut mat_lib = crate::material::MaterialLibrary::read(&mut defs, &mut space, &scene);
    extract_story_actor_sm3_materials_from_scene(&mut defs, &mut space, &scene, &mut mat_lib, archetypes)
}

const STORY_SM3_SKIN_COMPUTE_WGSL: &str = r#"
struct Params {
    place: mat4x4<f32>,
    count: vec4<u32>,
};

@group(0) @binding(0) var<storage, read> src: array<vec4<f32>>;
@group(0) @binding(1) var<storage, read> bones: array<vec4<u32>>;
@group(0) @binding(2) var<storage, read> palette: array<mat4x4<f32>>;
@group(0) @binding(3) var<storage, read_write> dst: array<vec4<f32>>;
@group(0) @binding(4) var<uniform> params: Params;

@compute @workgroup_size(64)
fn cs_main(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    if (i >= params.count.x) {
        return;
    }
    let p = vec4<f32>(src[4u * i].xyz, 1.0);
    let n = vec4<f32>(src[4u * i + 1u].xyz, 0.0);
    let t_src = src[4u * i + 2u];
    let t = vec4<f32>(t_src.xyz, 0.0);
    let w = src[4u * i + 3u];
    let b = bones[i];
    var sp = vec4<f32>(0.0);
    var sn = vec4<f32>(0.0);
    var st = vec4<f32>(0.0);
    for (var k = 0u; k < 4u; k = k + 1u) {
        if (w[k] != 0.0) {
            let m = palette[b[k]];
            sp = sp + w[k] * (m * p);
            sn = sn + w[k] * (m * n);
            st = st + w[k] * (m * t);
        }
    }
    dst[3u * i] = params.place * vec4<f32>(sp.xyz, 1.0);
    dst[3u * i + 1u] = params.place * vec4<f32>(sn.xyz, 0.0);
    let placed_t = (params.place * vec4<f32>(st.xyz, 0.0)).xyz;
    dst[3u * i + 2u] = vec4<f32>(placed_t, t_src.w);
}
"#;

const STORY_SM3_SHADOW_CASTER_WGSL: &str = r#"
struct ShadowCasterUniform {
    light_view_proj: mat4x4<f32>,
};

@group(0) @binding(0) var<uniform> shadow_caster: ShadowCasterUniform;

@vertex
fn vs_shadow_skinned(@location(0) position: vec4<f32>) -> @builtin(position) vec4<f32> {
    return shadow_caster.light_view_proj * vec4<f32>(position.xyz, 1.0);
}
"#;

const STORY_SM3_SKIN_PARAMS_BYTES: u64 = 80;

struct StorySm3SkinCompute {
    compute_layout: wgpu::BindGroupLayout,
    compute_pipeline: wgpu::ComputePipeline,
    shadow_caster_buf: wgpu::Buffer,
    shadow_caster_group: wgpu::BindGroup,
    shadow_caster_pipeline: wgpu::RenderPipeline,
}

impl StorySm3SkinCompute {
    fn new(device: &wgpu::Device) -> Option<Self> {
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let cs_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("story sm3 skin compute"),
            source: wgpu::ShaderSource::Wgsl(STORY_SM3_SKIN_COMPUTE_WGSL.into()),
        });
        let compute_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("story sm3 skin compute layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: false },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: std::num::NonZeroU64::new(STORY_SM3_SKIN_PARAMS_BYTES),
                    },
                    count: None,
                },
            ],
        });
        let compute_pipe_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("story sm3 skin compute pipeline layout"),
            bind_group_layouts: &[Some(&compute_layout)],
            immediate_size: 0,
        });
        let compute_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("story sm3 skin compute pipeline"),
            layout: Some(&compute_pipe_layout),
            module: &cs_mod,
            entry_point: Some("cs_main"),
            compilation_options: Default::default(),
            cache: None,
        });

        let sh_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("story sm3 shadow caster"),
            source: wgpu::ShaderSource::Wgsl(STORY_SM3_SHADOW_CASTER_WGSL.into()),
        });
        let sh_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("story sm3 shadow caster layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: std::num::NonZeroU64::new(64),
                },
                count: None,
            }],
        });
        let sh_pipe_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("story sm3 shadow caster pipeline layout"),
            bind_group_layouts: &[Some(&sh_layout)],
            immediate_size: 0,
        });
        let shadow_caster_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("story sm3 shadow caster uniform"),
            size: 64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let shadow_caster_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("story sm3 shadow caster group"),
            layout: &sh_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: shadow_caster_buf.as_entire_binding(),
            }],
        });
        let shadow_caster_pipeline =
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("story sm3 shadow caster pipeline"),
                layout: Some(&sh_pipe_layout),
                vertex: wgpu::VertexState {
                    module: &sh_mod,
                    entry_point: Some("vs_shadow_skinned"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: OUT_VERTEX_BYTES,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![0 => Float32x4],
                    })],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    front_face: crate::render::FRONT_FACE,
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::LessEqual),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: None,
                multiview_mask: None,
                cache: None,
            });
        if crate::executor::block_on(scope.pop()).is_some() {
            return None;
        }
        Some(Self {
            compute_layout,
            compute_pipeline,
            shadow_caster_buf,
            shadow_caster_group,
            shadow_caster_pipeline,
        })
    }

    fn set_shadow_caster_view_proj(&self, queue: &wgpu::Queue, light_view_proj: &Mat4) {
        if !light_view_proj.is_finite() {
            return;
        }
        let mut bytes = [0u8; 64];
        let mut off = 0usize;
        for col in &light_view_proj.cols {
            for &v in col {
                bytes[off..off + 4].copy_from_slice(&v.to_le_bytes());
                off += 4;
            }
        }
        queue.write_buffer(&self.shadow_caster_buf, 0, &bytes);
    }

    fn draw_shadow(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        out_vb: &wgpu::Buffer,
        index_buf: &wgpu::Buffer,
        sections: &[StorySm3SectionDraw],
    ) {
        if sections.is_empty() {
            return;
        }
        pass.set_pipeline(&self.shadow_caster_pipeline);
        pass.set_bind_group(0, &self.shadow_caster_group, &[]);
        pass.set_vertex_buffer(0, out_vb.slice(..));
        pass.set_index_buffer(index_buf.slice(..), wgpu::IndexFormat::Uint32);
        for sec in sections {
            pass.draw_indexed(sec.index_range.clone(), 0, 0..1);
        }
    }
}

struct StorySm3SectionDraw {
    section_index: usize,
    material_slot: usize,
    material_name: String,
    index_range: std::ops::Range<u32>,
    is_sm3_bound: bool,
    fallback_reason: Option<StoryActorSm3SectionFallbackReason>,
}

struct StoryActorSm3TemplateGpu {
    runtime: Sm3SkinnedRuntime,
    src_vb: wgpu::Buffer,
    bones_vb: wgpu::Buffer,
    uv_vb: wgpu::Buffer,
    index_buf: wgpu::Buffer,
    vertex_count: u32,
    bone_count: usize,
    sections: Vec<StorySm3SectionDraw>,
    any_section_bound: bool,
    has_unbound_sections: bool,
    unbound_fallback_mesh: Option<SkeletalMesh>,
}

struct StorySm3InstanceSlot {
    palette_buf: wgpu::Buffer,
    out_vb: wgpu::Buffer,
    params_buf: wgpu::Buffer,
    compute_group: wgpu::BindGroup,
}

impl StorySm3InstanceSlot {
    fn new(
        device: &wgpu::Device,
        compute: &StorySm3SkinCompute,
        tpl: &StoryActorSm3TemplateGpu,
    ) -> Option<Self> {
        let palette_bytes = (tpl.bone_count.checked_mul(64)?) as u64;
        let out_bytes = u64::from(tpl.vertex_count).checked_mul(OUT_VERTEX_BYTES)?;
        if palette_bytes == 0 || out_bytes == 0 {
            return None;
        }
        let palette_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("story sm3 palette"),
            size: palette_bytes,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let out_vb = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("story sm3 skinned out vb"),
            size: out_bytes,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::VERTEX,
            mapped_at_creation: false,
        });
        let params_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("story sm3 skin params"),
            size: STORY_SM3_SKIN_PARAMS_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let compute_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("story sm3 skin compute group"),
            layout: &compute.compute_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: tpl.src_vb.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: tpl.bones_vb.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: palette_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: out_vb.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: params_buf.as_entire_binding(),
                },
            ],
        });
        Some(Self {
            palette_buf,
            out_vb,
            params_buf,
            compute_group,
        })
    }

    fn upload_inputs(
        &self,
        queue: &wgpu::Queue,
        bone_count: usize,
        vertex_count: u32,
        palette: &[Mat4],
        place: &Mat4,
    ) -> bool {
        if !story_sm3_palette_and_place_valid(bone_count, vertex_count, palette, place) {
            return false;
        }
        let mut pal_bytes = Vec::with_capacity(bone_count * 64);
        for m in palette {
            for col in &m.cols {
                for &v in col {
                    pal_bytes.extend_from_slice(&v.to_le_bytes());
                }
            }
        }
        queue.write_buffer(&self.palette_buf, 0, &pal_bytes);
        let mut params = [0u8; STORY_SM3_SKIN_PARAMS_BYTES as usize];
        let mut off = 0usize;
        for col in &place.cols {
            for &v in col {
                params[off..off + 4].copy_from_slice(&v.to_le_bytes());
                off += 4;
            }
        }
        params[64..68].copy_from_slice(&vertex_count.to_le_bytes());
        queue.write_buffer(&self.params_buf, 0, &params);
        true
    }
}

fn has_active_emissive_tint(tint: [f32; 3]) -> bool {
    tint.iter().any(|&c| c.is_finite() && c > 1e-4)
}

fn classify_held_prop_visibility_target(actor_id_or_path: &str) -> Option<StoryHeldPropKind> {
    let lower = actor_id_or_path.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return None;
    }
    if lower.contains("shovel") {
        return Some(StoryHeldPropKind::Shovel);
    }
    if lower.contains("echo_communicator") || lower.contains("echodevice") {
        return Some(StoryHeldPropKind::EchoDevice);
    }
    if lower.contains("claptrapeye") || lower.contains("claptrap_eye") {
        return Some(StoryHeldPropKind::ClaptrapEye);
    }
    None
}

fn invert_mat4_f64_clean(m: &Mat4) -> Option<Mat4> {
    if !m.is_finite() {
        return None;
    }
    let mut aug = [[0.0f64; 8]; 4];
    for r in 0..4 {
        for c in 0..4 {
            aug[r][c] = f64::from(m.cols[c][r]);
        }
        aug[r][4 + r] = 1.0;
    }
    for col in 0..4 {
        let mut pivot_row = col;
        let mut pivot_abs = aug[col][col].abs();
        for (r, row) in aug.iter().enumerate().skip(col + 1) {
            let v = row[col].abs();
            if v > pivot_abs {
                pivot_abs = v;
                pivot_row = r;
            }
        }
        if !pivot_abs.is_finite() || pivot_abs <= 1e-12 {
            return None;
        }
        if pivot_row != col {
            aug.swap(col, pivot_row);
        }
        let inv_piv = 1.0 / aug[col][col];
        for entry in aug[col].iter_mut().skip(col) {
            *entry *= inv_piv;
        }
        for r in 0..4 {
            if r == col {
                continue;
            }
            let factor = aug[r][col];
            if factor == 0.0 {
                continue;
            }
            for k in col..8 {
                aug[r][k] -= factor * aug[col][k];
            }
        }
    }
    let mut cols = [[0.0f32; 4]; 4];
    for r in 0..4 {
        for c in 0..4 {
            let v = aug[r][4 + c];
            if !v.is_finite() {
                return None;
            }
            cols[c][r] = v as f32;
        }
    }
    let out = Mat4 { cols };
    out.is_finite().then_some(out)
}

fn build_story_sm3_frame_uniforms(
    renderer: Option<&crate::render::SceneRenderer>,
    size: (u32, u32),
    vp: &Mat4,
    camera_eye: [f32; 3],
    lighting: &Lighting,
    world_elapsed_secs: f32,
    shadow_active: bool,
) -> Sm3FrameUniforms {
    let inv_vp_opt = invert_mat4_f64_clean(vp);
    let safe_eye = if camera_eye.iter().all(|c| c.is_finite()) { camera_eye } else { [0.0; 3] };
    let safe_time = if world_elapsed_secs.is_finite() && world_elapsed_secs >= 0.0 {
        world_elapsed_secs
    } else { 0.0 };
    let (raw_u, raw_l) = lighting
        .fog
        .raw_sky
        .unwrap_or((lighting.sky_upper, lighting.sky_lower));
    let lm_tint = lighting.fog.lightmap_tint.unwrap_or([1.0, 1.0, 1.0]);
    let tod_spec = lighting.fog.tod_specular_tint.unwrap_or(lm_tint);
    if let Some(last) = renderer.and_then(crate::render::SceneRenderer::last_sm3_frame_uniforms) {
        let mut u = last.clone();
        if vp.is_finite() {
            u.view_proj = *vp;
        }
        if let Some(inv_vp) = inv_vp_opt {
            u.inv_view_proj = inv_vp;
        }
        if size.0 > 0 && size.1 > 0 {
            u.viewport_size = [size.0, size.1];
        }
        u.camera_pos = safe_eye;
        u.sun_dir = lighting.sun_direction;
        u.sun_color = lighting.sun;
        u.sky_upper = lighting.sky_upper;
        u.sky_lower = lighting.sky_lower;
        u.raw_sky_upper = raw_u;
        u.raw_sky_lower = raw_l;
        u.receive_dynamic_shadows = shadow_active && inv_vp_opt.is_some();
        if u.time_sec == 0.0 && safe_time > 0.0 {
            u.time_sec = safe_time;
        }
        return u;
    }
    Sm3FrameUniforms {
        view_proj: if vp.is_finite() { *vp } else { Mat4::IDENTITY },
        inv_view_proj: inv_vp_opt.unwrap_or(Mat4::IDENTITY),
        viewport_size: [size.0.max(1), size.1.max(1)],
        near_plane: crate::camera::NEAR,
        camera_pos: safe_eye,
        sun_dir: lighting.sun_direction,
        sun_color: lighting.sun,
        sky_upper: lighting.sky_upper,
        sky_lower: lighting.sky_lower,
        raw_sky_upper: raw_u,
        raw_sky_lower: raw_l,
        lightmap_tint: lm_tint,
        tod_specular_tint: tod_spec,
        sdf_shadow_params: lighting.fog.sdf_shadow_params,
        rim_color: lighting.rim_color().unwrap_or([0.0, 0.0, 0.0]),
        exposure: if lighting.exposure.is_finite() && lighting.exposure > 0.0 {
            lighting.exposure
        } else { 1.0 },
        time_sec: safe_time,
        receive_dynamic_shadows: shadow_active && inv_vp_opt.is_some(),
        sky_time_of_day_override: lighting.fog.sky_time_of_day,
        sky_brightness_override: lighting.fog.sky_brightness_override,
        cloud_brightness_override: lighting.fog.sky_cloud_brightness_override,
        cloud_cap_opacity_override: lighting.fog.sky_cloud_cap_opacity_override,
        sun_spot_brightness_override: lighting
            .fog
            .sky_sun_spot_brightness_override
            .filter(|v| v.is_finite() && *v > 0.0),
        enable_aurora_override: lighting.fog.enable_aurora_override,
        sky_horizon_color_multiplier_override: lighting.fog.sky_horizon_color_multiplier_override,
    }
}

fn upload_story_sm3_rgba_view(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    w: u32,
    h: u32,
    rgba: &[u8],
    srgb: bool,
) -> Option<wgpu::TextureView> {
    use wgpu::util::DeviceExt as _;
    let expected = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
    if w == 0 || h == 0 || rgba.len() != expected {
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
}

fn compute_skeletal_local_center_radius(mesh: &SkeletalMesh) -> [f32; 4] {
    let mut min_p = [f32::INFINITY; 3];
    let mut max_p = [f32::NEG_INFINITY; 3];
    let mut any = false;
    for v in &mesh.vertices {
        if !v.position.iter().all(|c| c.is_finite()) {
            continue;
        }
        any = true;
        for k in 0..3 {
            min_p[k] = min_p[k].min(v.position[k]);
            max_p[k] = max_p[k].max(v.position[k]);
        }
    }
    if !any {
        return [0.0, 0.0, 0.0, 128.0];
    }
    let cx = 0.5 * (min_p[0] + max_p[0]);
    let cy = 0.5 * (min_p[1] + max_p[1]);
    let cz = 0.5 * (min_p[2] + max_p[2]);
    let rx = 0.5 * (max_p[0] - min_p[0]);
    let ry = 0.5 * (max_p[1] - min_p[1]);
    let rz = 0.5 * (max_p[2] - min_p[2]);
    let rad = (sqrt_f64(f64::from(rx * rx + ry * ry + rz * rz)) as f32).max(32.0);
    [cx, cy, cz, rad]
}

fn build_story_actor_sm3_template_gpu<F>(
    device: &wgpu::Device,
    template: &StoryActorTemplate,
    bundle: &StoryActorSm3MaterialBundle,
    build_runtime: F,
) -> Option<StoryActorSm3TemplateGpu>
where
    F: FnOnce(&[Sm3SkinnedSectionInput<'_>]) -> Option<Sm3SkinnedRuntime>,
{
    use wgpu::util::DeviceExt as _;
    let mesh = &template.mesh;
    let bone_count = mesh.bones.len();
    let (vertex_count, index_count) = validate_story_actor_sm3_mesh(mesh, &template.normals)?;
    let raw_sections = collect_story_actor_sm3_raw_sections(mesh, index_count);
    if raw_sections.is_empty() {
        return None;
    }

    let center_radius = compute_skeletal_local_center_radius(mesh);
    let sm3_inputs: Vec<Sm3SkinnedSectionInput<'_>> = raw_sections
        .iter()
        .map(|&(si, mat_slot, _)| {
            let mat_name = mesh.materials.get(mat_slot).map(String::as_str).unwrap_or("");
            let is_synthetic_beacon = mat_name == CLAPTRAP_ANTENNA_BEACON_MAT;
            let sm3_data = if is_synthetic_beacon {
                None
            } else {
                bundle.slot_sm3.get(mat_slot).and_then(Option::as_ref)
            };
            Sm3SkinnedSectionInput {
                section_index: si,
                sm3_data,
                pass: Sm3PassKind::Opaque,
                // Match `SkinnedMesh` (`cull_mode: None`) so thin character cloth hems, straps,
                // collars, and mirrored skeletal UV chunks never back-face cull away (`UNVERIFIED`).
                two_sided: true,
                unlit: false,
                fallback_diffuse_path: None,
                object_center_radius: center_radius,
            }
        })
        .collect();

    let runtime = build_runtime(&sm3_inputs)?;
    let mut sections = Vec::with_capacity(raw_sections.len());
    let mut unbound_mesh_sections: Vec<SkinSection> = Vec::new();
    let mut any_section_bound = false;
    for &(si, mat_slot, ref range) in &raw_sections {
        let is_sm3_bound = runtime.has_section(si);
        any_section_bound |= is_sm3_bound;
        let material_name = mesh.materials.get(mat_slot).cloned().unwrap_or_default();
        let fallback_reason = if is_sm3_bound {
            None
        } else if material_name == CLAPTRAP_ANTENNA_BEACON_MAT {
            Some(StoryActorSm3SectionFallbackReason::SyntheticAntennaBeacon)
        } else if bundle.slot_sm3.get(mat_slot).and_then(Option::as_ref).is_none() {
            Some(StoryActorSm3SectionFallbackReason::MissingSlotMaterialData)
        } else {
            Some(StoryActorSm3SectionFallbackReason::UnboundInShaderCache)
        };
        sections.push(StorySm3SectionDraw {
            section_index: si,
            material_slot: mat_slot,
            material_name,
            index_range: range.clone(),
            is_sm3_bound,
            fallback_reason,
        });
        if !is_sm3_bound {
            let tri_count = (range.end.saturating_sub(range.start) / 3) as usize;
            if tri_count > 0 {
                unbound_mesh_sections.push(SkinSection::new(
                    mat_slot,
                    range.start as usize,
                    tri_count,
                ));
            }
        }
    }
    if !any_section_bound {
        return None;
    }

    let has_unbound_sections = !unbound_mesh_sections.is_empty();
    let unbound_fallback_mesh = has_unbound_sections.then(|| {
        let mut partial = mesh.clone();
        partial.sections = unbound_mesh_sections;
        partial
    });

    let tangents = bind_tangents(mesh, &template.normals);
    let mut src_bytes = Vec::with_capacity(mesh.vertices.len() * 64);
    let mut bones_bytes = Vec::with_capacity(mesh.vertices.len() * 16);
    let mut uv_bytes = Vec::with_capacity(mesh.vertices.len() * 16);
    for ((v, n), t) in mesh.vertices.iter().zip(&template.normals).zip(&tangents) {
        let mut w = [0.0f32; 4];
        let mut b = [0u32; 4];
        for (k, inf) in v.influences.iter().enumerate() {
            w[k] = inf.weight;
            b[k] = inf.bone as u32;
        }
        let pos4 = [v.position[0], v.position[1], v.position[2], 1.0];
        let nrm4 = [n[0], n[1], n[2], 0.0];
        for f in [
            pos4[0], pos4[1], pos4[2], pos4[3],
            nrm4[0], nrm4[1], nrm4[2], nrm4[3],
            t[0], t[1], t[2], t[3],
            w[0], w[1], w[2], w[3],
        ] {
            src_bytes.extend_from_slice(&f.to_le_bytes());
        }
        for bi in b {
            bones_bytes.extend_from_slice(&bi.to_le_bytes());
        }
        for f in [v.uv[0], v.uv[1], v.uv1[0], v.uv1[1]] {
            uv_bytes.extend_from_slice(&f.to_le_bytes());
        }
    }
    let mut index_bytes = Vec::with_capacity(mesh.indices.len() * 4);
    for &idx in &mesh.indices {
        index_bytes.extend_from_slice(&idx.to_le_bytes());
    }

    let src_vb = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("story sm3 src vb"),
        contents: &src_bytes,
        usage: wgpu::BufferUsages::STORAGE,
    });
    let bones_vb = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("story sm3 bones vb"),
        contents: &bones_bytes,
        usage: wgpu::BufferUsages::STORAGE,
    });
    let uv_vb = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("story sm3 uv vb"),
        contents: &uv_bytes,
        usage: wgpu::BufferUsages::VERTEX,
    });
    let index_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("story sm3 ib"),
        contents: &index_bytes,
        usage: wgpu::BufferUsages::INDEX,
    });

    Some(StoryActorSm3TemplateGpu {
        runtime,
        src_vb,
        bones_vb,
        uv_vb,
        index_buf,
        vertex_count,
        bone_count,
        sections,
        any_section_bound,
        has_unbound_sections,
        unbound_fallback_mesh,
    })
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
    /// Pre-warmed Claptrap eye-damaged (`ToggleEyeOff`) GPU pool so switching at `8.20 s` during
    /// Eye-Rip is an O(1) pool swap with ZERO `pools.remove` / GPU buffer rebuild hitch!
    claptrap_blind_pools: Vec<SkinnedMesh>,
    prop_pools: DetMap<(StoryActorArchetype, StoryHeldPropKind), Vec<SkinnedMesh>>,
    active_draws: Vec<(StoryActorArchetype, usize, bool)>,
    active_prop_draws: Vec<(StoryActorArchetype, StoryHeldPropKind, usize)>,
    /// Master toggle enabling compiled BL2 `FGPUSkinVertexFactory` [`Sm3SkinnedRuntime`] draws
    /// (with clean automatic per-section / per-instance fallback to [`SkinnedMesh`]; **UNVERIFIED**).
    sm3_enabled: bool,
    /// Shared lazy GPU compute-skinning + directional shadow-caster pipelines for SM3 story actors.
    sm3_skin_compute: Option<StorySm3SkinCompute>,
    /// Cooked per-archetype SM3 material metadata + decoded texture caches awaiting or backing
    /// [`Sm3SkinnedRuntime`] builds.
    sm3_material_bundles: DetMap<StoryActorArchetype, StoryActorSm3MaterialBundle>,
    /// Built per-archetype [`Sm3SkinnedRuntime`] + shared immutable bind-pose buffers.
    sm3_templates: DetMap<StoryActorArchetype, StoryActorSm3TemplateGpu>,
    /// Archetypes whose SM3 build was already attempted for the current bundle/mesh/format.
    sm3_build_attempted: BTreeSet<StoryActorArchetype>,
    /// Pooled per-instance dynamic skinning buffers (`palette`, `out_vb`, `params`) for SM3 draws.
    sm3_pools: DetMap<StoryActorArchetype, Vec<StorySm3InstanceSlot>>,
    /// Pooled per-instance fallback [`SkinnedMesh`] slots covering ONLY unbound sections on
    /// partially-SM3-bound archetypes (zero double-draws, zero missing sections).
    sm3_partial_fallback_pools: DetMap<StoryActorArchetype, Vec<SkinnedMesh>>,
    /// Shared uploaded SM3 RGBA texture views keyed by `(lowercase_path, srgb)` across archetypes.
    sm3_uploaded_texture_views: DetMap<(String, bool), wgpu::TextureView>,
    /// Last `SceneRenderer::scene_copy_target_size()` bound into [`Sm3SkinnedRuntime`] targets.
    sm3_last_viewport_size: Option<(u32, u32)>,
    /// Scene target format for which `sm3_templates` were built.
    sm3_target_format: Option<wgpu::TextureFormat>,
    /// Active SM3-drawn instances for the current frame: `(archetype, sm3_slot, optional_partial_fallback_slot)`.
    active_sm3_draws: Vec<(StoryActorArchetype, usize, Option<usize>)>,
    /// Dynamic Kismet/Matinee `bHidden` actor visibility overrides keyed by lowercase ID/path
    /// (`false` = hidden, `true` = visible; **UNVERIFIED**).
    actor_visibility_overrides: DetMap<String, bool>,
    /// Dynamic `bHidden` visibility overrides for held props (e.g. Claptrap's shovel; `false` = hidden).
    held_prop_visibility_overrides: DetMap<StoryHeldPropKind, bool>,
    active_glow_flares: Vec<crate::vfx::GlowFlareVisual>,
    active_ground_shadows: Vec<crate::vfx::GroundShadowVisual>,
    active_eye_spotlight_cones: Vec<EyeSpotlightConeVisual>,
    /// Per-instance cross-fade, Claptrap wheel spin, and grounded floor-Z tracking keyed by
    /// logical `StoryActorDrawInstance::id` (**UNVERIFIED** host runtime state).
    actor_states: DetMap<String, StoryActorRuntimeState>,
    /// Optional explicit per-actor grounded floor-Z overrides (uu) supplied by integration callers
    /// for Matinee / elevated actors (**UNVERIFIED** host shadow calibration).
    ground_z_overrides: DetMap<String, f32>,
    /// Optional explicit per-actor 3D held prop overrides (`None` value hides automatic prop).
    held_prop_overrides: DetMap<String, StoryHeldPropKind>,
    /// Optional per-actor pose overrides (monotonic anim clock, pitch/roll, combat role, held prop).
    pose_overrides: DetMap<String, StoryActorPoseOverride>,
    /// Optional per-actor world-space look-at target `[x, y, z]` (uu) applied to cooked
    /// `WillowSkelControl_LookAtActor` / Claptrap `Bone_Body` + `Bone_Lens` pitch (**UNVERIFIED**).
    look_at_targets: DetMap<String, [f32; 3]>,
    /// Per-actor elemental status-effect shader coating + Fresnel shield-hit shell state keyed by
    /// logical `StoryActorDrawInstance::id` (**UNVERIFIED** host combat feedback).
    status_visuals: DetMap<String, StatusEffectVisual>,
    /// Edge-triggered cooked `AnimNotify_AkEvent` foley events queued for draining by Wave A2's
    /// audio bridge (bounded by [`MAX_PENDING_ANIM_NOTIFY_AUDIO_EVENTS`]; **UNVERIFIED**).
    pending_anim_notify_audio_events: Vec<AnimNotifyAudioEvent>,
    /// Monotonic prepare-pass counter used to prune stale `actor_states` entries.
    frame_counter: u64,
    /// True while Claptrap's eye is missing during Chapter 1's `BLINDSIDED` beat and Chapter 2
    /// `SouthernShelf_P` prior to Sir Hammerlock's eye repair (`ToggleEyeOff`).
    claptrap_blinded: bool,
    /// Count of mid-cutscene Claptrap GPU pool rebuilds (stays strictly `0` with pre-warmed dual pools!).
    claptrap_pool_rebuild_count: u64,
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
            claptrap_blind_pools: Vec::new(),
            prop_pools: DetMap::new(),
            active_draws: Vec::new(),
            active_prop_draws: Vec::new(),
            sm3_enabled: true,
            sm3_skin_compute: None,
            sm3_material_bundles: DetMap::new(),
            sm3_templates: DetMap::new(),
            sm3_build_attempted: BTreeSet::new(),
            sm3_pools: DetMap::new(),
            sm3_partial_fallback_pools: DetMap::new(),
            sm3_uploaded_texture_views: DetMap::new(),
            sm3_last_viewport_size: None,
            sm3_target_format: None,
            active_sm3_draws: Vec::new(),
            actor_visibility_overrides: DetMap::new(),
            held_prop_visibility_overrides: DetMap::new(),
            active_glow_flares: Vec::new(),
            active_ground_shadows: Vec::new(),
            active_eye_spotlight_cones: Vec::new(),
            actor_states: DetMap::new(),
            ground_z_overrides: DetMap::new(),
            held_prop_overrides: DetMap::new(),
            pose_overrides: DetMap::new(),
            look_at_targets: DetMap::new(),
            status_visuals: DetMap::new(),
            pending_anim_notify_audio_events: Vec::new(),
            frame_counter: 0,
            claptrap_blinded: false,
            claptrap_pool_rebuild_count: 0,
        }
    }

    /// Enables or disables compiled BL2 `FGPUSkinVertexFactory` [`Sm3SkinnedRuntime`] rendering
    /// (falling back cleanly to [`SkinnedMesh`] when `false`; default `true`; **UNVERIFIED**).
    pub fn set_sm3_enabled(&mut self, enabled: bool) {
        self.sm3_enabled = enabled;
    }

    /// Returns whether compiled [`Sm3SkinnedRuntime`] rendering is enabled on this layer.
    pub fn is_sm3_enabled(&self) -> bool {
        self.sm3_enabled
    }

    /// Ingests CPU-extracted per-archetype SM3 material bundles (`Sm3MaterialData` + decoded RGBA8
    /// textures), scheduling lazy [`Sm3SkinnedRuntime`] compilation on the next renderer-backed
    /// prepare pass (zero blocking during ingest; **UNVERIFIED**).
    pub fn ingest_sm3_materials(
        &mut self,
        bundles: DetMap<StoryActorArchetype, StoryActorSm3MaterialBundle>,
    ) {
        for (archetype, bundle) in bundles {
            self.sm3_material_bundles.insert(archetype, bundle);
            self.sm3_templates.remove(&archetype);
            self.sm3_build_attempted.remove(&archetype);
            self.sm3_pools.remove(&archetype);
            self.sm3_partial_fallback_pools.remove(&archetype);
        }
    }

    /// Number of archetypes currently holding ingested SM3 material bundles.
    pub fn sm3_material_bundle_count(&self) -> usize {
        self.sm3_material_bundles.len()
    }

    /// Returns `true` when `archetype` has at least one section bound in [`Sm3SkinnedRuntime`].
    pub fn has_sm3_archetype(&self, archetype: StoryActorArchetype) -> bool {
        self.sm3_templates
            .get(&archetype)
            .is_some_and(|t| t.any_section_bound)
    }

    /// Returns combined SM3 skinned binding and active draw statistics across all loaded archetypes.
    pub fn sm3_stats(&self) -> StoryActorSm3Stats {
        let mut stats = StoryActorSm3Stats {
            active_sm3_instances: self.active_sm3_draws.len(),
            active_fallback_instances: self.active_draws.len(),
            ..Default::default()
        };
        for tpl in self.sm3_templates.values() {
            if tpl.any_section_bound {
                stats.sm3_archetypes += 1;
            }
            stats.bound_sections += tpl.runtime.stats.bound_sections;
            stats.total_sections += tpl.runtime.stats.total_sections;
            stats.gpu_skin_vf_sections += tpl.runtime.stats.gpu_skin_vf_sections;
            stats.fallback_sections += tpl.runtime.stats.fallback_sections;
        }
        stats
    }

    /// Returns detailed per-section SM3 binding and fallback-reason diagnostics for one loaded
    /// `archetype`, or `None` if `archetype` has not been loaded into this layer (`UNVERIFIED`).
    pub fn sm3_archetype_diagnostic(
        &self,
        archetype: StoryActorArchetype,
    ) -> Option<StoryActorSm3ArchetypeDiagnostic> {
        let template = self.templates.get(&archetype)?;
        let bundle = self.sm3_material_bundles.get(&archetype);
        let decoded_texture_count = bundle.map_or(0, |b| b.texture_cache.len());
        if let Some(sm3_tpl) = self.sm3_templates.get(&archetype) {
            let sections: Vec<StoryActorSm3SectionDiagnostic> = sm3_tpl
                .sections
                .iter()
                .map(|sec| StoryActorSm3SectionDiagnostic {
                    section_index: sec.section_index,
                    material_slot: sec.material_slot,
                    material_name: sec.material_name.clone(),
                    is_sm3_bound: sec.is_sm3_bound,
                    fallback_reason: sec.fallback_reason,
                })
                .collect();
            return Some(StoryActorSm3ArchetypeDiagnostic {
                archetype,
                has_material_bundle: bundle.is_some(),
                has_sm3_template: true,
                decoded_texture_count,
                bound_sections: sm3_tpl.runtime.stats.bound_sections,
                total_sections: sm3_tpl.runtime.stats.total_sections,
                gpu_skin_vf_sections: sm3_tpl.runtime.stats.gpu_skin_vf_sections,
                fallback_sections: sm3_tpl.runtime.stats.fallback_sections,
                sections,
            });
        }

        let mut diag = diagnose_story_actor_sm3_mesh_and_bundle(
            archetype,
            &template.mesh,
            &template.normals,
            bundle,
        );
        if self.sm3_build_attempted.contains(&archetype) {
            for sec in &mut diag.sections {
                if sec.fallback_reason
                    == Some(StoryActorSm3SectionFallbackReason::BuildNotAttempted)
                {
                    sec.fallback_reason =
                        Some(StoryActorSm3SectionFallbackReason::UnboundInShaderCache);
                }
            }
        }
        Some(diag)
    }

    /// Returns detailed per-section SM3 binding and fallback-reason diagnostics for every loaded
    /// archetype in deterministic order (`UNVERIFIED`).
    pub fn sm3_archetype_diagnostics(&self) -> Vec<StoryActorSm3ArchetypeDiagnostic> {
        self.templates
            .keys()
            .copied()
            .filter_map(|arch| self.sm3_archetype_diagnostic(arch))
            .collect()
    }

    /// Number of active instances drawn via [`Sm3SkinnedRuntime`] on the current frame.
    pub fn active_sm3_draw_count(&self) -> usize {
        self.active_sm3_draws.len()
    }

    /// Number of active instances drawn via fallback [`SkinnedMesh`] on the current frame.
    pub fn active_fallback_draw_count(&self) -> usize {
        self.active_draws.len()
    }

    /// Records a dynamic Kismet/Matinee visibility override (`visible == false` corresponds to
    /// UE3 `Actor.bHidden = true`) for an actor ID/path or held prop (such as Claptrap's shovel).
    pub fn set_actor_visibility_override(&mut self, actor_id_or_path: &str, visible: bool) {
        let trimmed = actor_id_or_path.trim();
        if trimmed.is_empty() {
            return;
        }
        if let Some(prop_kind) = classify_held_prop_visibility_target(trimmed) {
            self.held_prop_visibility_overrides.insert(prop_kind, visible);
        }
        let lower = trimmed.to_ascii_lowercase();
        if !self.actor_visibility_overrides.contains_key(&lower)
            && self.actor_visibility_overrides.len() >= MAX_STORY_VISIBILITY_OVERRIDES
            && let Some(first_key) = self.actor_visibility_overrides.keys().next().cloned()
        {
            self.actor_visibility_overrides.remove(&first_key);
        }
        self.actor_visibility_overrides.insert(lower, visible);
    }

    /// Clears a previously recorded dynamic visibility override for `actor_id_or_path`.
    pub fn clear_actor_visibility_override(&mut self, actor_id_or_path: &str) {
        let lower = actor_id_or_path.trim().to_ascii_lowercase();
        if !lower.is_empty() {
            self.actor_visibility_overrides.remove(&lower);
        }
        if let Some(prop_kind) = classify_held_prop_visibility_target(actor_id_or_path) {
            self.held_prop_visibility_overrides.remove(&prop_kind);
        }
    }

    /// Resets all dynamic `bHidden` actor and held-prop visibility overrides.
    pub fn reset_actor_visibility_overrides(&mut self) {
        self.actor_visibility_overrides.clear();
        self.held_prop_visibility_overrides.clear();
    }

    /// Returns `true` when `actor_id` is hidden by a dynamic `bHidden` visibility override.
    pub fn is_actor_hidden_by_override(&self, actor_id: &str) -> bool {
        if self.actor_visibility_overrides.is_empty() {
            return false;
        }
        let lower = actor_id.trim().to_ascii_lowercase();
        if lower.is_empty() {
            return false;
        }
        if let Some(&vis) = self.actor_visibility_overrides.get(&lower) {
            return !vis;
        }
        for (path, &vis) in &self.actor_visibility_overrides {
            if let Some(leaf) = path.rsplit('.').next()
                && leaf == lower
            {
                return !vis;
            }
        }
        false
    }

    /// Explicitly sets dynamic `bHidden` visibility for a held prop kind (e.g. Claptrap's shovel).
    pub fn set_held_prop_visibility(&mut self, prop: StoryHeldPropKind, visible: bool) {
        if prop != StoryHeldPropKind::None {
            self.held_prop_visibility_overrides.insert(prop, visible);
        }
    }

    /// Returns `true` when `prop` is hidden by a dynamic `bHidden` visibility override.
    pub fn is_held_prop_hidden_by_override(&self, prop: StoryHeldPropKind) -> bool {
        self.held_prop_visibility_overrides
            .get(&prop)
            .copied()
            .is_some_and(|vis| !vis)
    }

    /// Explicitly compiles and binds [`Sm3SkinnedRuntime`] pipelines for all loaded archetypes that
    /// have ingested [`StoryActorSm3MaterialBundle`]s using a caller-provided [`Sm3ShaderLibrary`]
    /// (enables synthetic headless `wgpu` tests without requiring an installed `RefShaderCache`;
    /// **UNVERIFIED**).
    #[allow(clippy::too_many_arguments)]
    pub fn bind_sm3_with_library(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        globals_layout: &wgpu::BindGroupLayout,
        library: &Sm3ShaderLibrary,
        scene_format: wgpu::TextureFormat,
        depth_format: wgpu::TextureFormat,
        front_face: wgpu::FrontFace,
        fallbacks: &Sm3FallbackViews<'_>,
    ) -> StoryActorSm3Stats {
        if self.sm3_target_format != Some(scene_format) {
            self.sm3_templates.clear();
            self.sm3_build_attempted.clear();
            self.sm3_pools.clear();
            self.sm3_partial_fallback_pools.clear();
            self.sm3_target_format = Some(scene_format);
        }
        let archetypes: Vec<StoryActorArchetype> = self
            .templates
            .keys()
            .copied()
            .filter(|a| {
                self.sm3_material_bundles.contains_key(a) && !self.sm3_build_attempted.contains(a)
            })
            .collect();
        for arch in archetypes {
            self.sm3_build_attempted.insert(arch);
            let (Some(template), Some(bundle)) = (
                self.templates.get(&arch),
                self.sm3_material_bundles.get(&arch),
            ) else {
                continue;
            };
            let tex_cache = &bundle.texture_cache;
            let uploaded = &mut self.sm3_uploaded_texture_views;
            let built = build_story_actor_sm3_template_gpu(device, template, bundle, |sections| {
                Some(Sm3SkinnedRuntime::build(
                    device,
                    queue,
                    globals_layout,
                    library,
                    scene_format,
                    depth_format,
                    front_face,
                    sections,
                    fallbacks,
                    |path, srgb| {
                        let key = (path.to_ascii_lowercase(), srgb);
                        if let Some(v) = uploaded.get(&key) {
                            return Some(v.clone());
                        }
                        let entry = tex_cache.get(&key.0).or_else(|| {
                            let leaf = key.0.rsplit('.').next().unwrap_or(&key.0);
                            tex_cache.iter().find_map(|(k, v)| {
                                k.rsplit('.').next().is_some_and(|kl| kl == leaf).then_some(v)
                            })
                        })?;
                        let view = upload_story_sm3_rgba_view(
                            device, queue, path, entry.0, entry.1, &entry.2, srgb,
                        )?;
                        uploaded.insert(key, view.clone());
                        Some(view)
                    },
                ))
            });
            if let Some(sm3_tpl) = built {
                self.sm3_templates.insert(arch, sm3_tpl);
                self.sm3_pools.remove(&arch);
                self.sm3_partial_fallback_pools.remove(&arch);
            }
        }
        if !self.sm3_templates.is_empty() && self.sm3_skin_compute.is_none() {
            self.sm3_skin_compute = StorySm3SkinCompute::new(device);
        }
        self.sm3_stats()
    }

    fn ensure_sm3_templates_for_renderer(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        renderer: &crate::render::SceneRenderer,
        scene_format: wgpu::TextureFormat,
    ) {
        if !self.sm3_enabled || renderer.sm3_shader_library().is_none() {
            return;
        }
        if self.sm3_target_format != Some(scene_format) {
            self.sm3_templates.clear();
            self.sm3_build_attempted.clear();
            self.sm3_pools.clear();
            self.sm3_partial_fallback_pools.clear();
            self.sm3_target_format = Some(scene_format);
            self.sm3_last_viewport_size = None;
        }
        let archetypes: Vec<StoryActorArchetype> = self
            .templates
            .keys()
            .copied()
            .filter(|a| {
                self.sm3_material_bundles.contains_key(a) && !self.sm3_build_attempted.contains(a)
            })
            .collect();
        let mut built_any = false;
        for arch in archetypes {
            self.sm3_build_attempted.insert(arch);
            let (Some(template), Some(bundle)) = (
                self.templates.get(&arch),
                self.sm3_material_bundles.get(&arch),
            ) else {
                continue;
            };
            let tex_cache = &bundle.texture_cache;
            let uploaded = &mut self.sm3_uploaded_texture_views;
            let built = build_story_actor_sm3_template_gpu(device, template, bundle, |sections| {
                renderer.build_sm3_skinned_runtime(device, queue, sections, |path, srgb| {
                    let key = (path.to_ascii_lowercase(), srgb);
                    if let Some(v) = uploaded.get(&key) {
                        return Some(v.clone());
                    }
                    let entry = tex_cache.get(&key.0).or_else(|| {
                        let leaf = key.0.rsplit('.').next().unwrap_or(&key.0);
                        tex_cache.iter().find_map(|(k, v)| {
                            k.rsplit('.').next().is_some_and(|kl| kl == leaf).then_some(v)
                        })
                    })?;
                    let view = upload_story_sm3_rgba_view(
                        device, queue, path, entry.0, entry.1, &entry.2, srgb,
                    )?;
                    uploaded.insert(key, view.clone());
                    Some(view)
                })
            });
            if let Some(sm3_tpl) = built {
                self.sm3_templates.insert(arch, sm3_tpl);
                self.sm3_pools.remove(&arch);
                self.sm3_partial_fallback_pools.remove(&arch);
                built_any = true;
            }
        }
        if !self.sm3_templates.is_empty() && self.sm3_skin_compute.is_none() {
            self.sm3_skin_compute = StorySm3SkinCompute::new(device);
        }
        let cur_vp_size = renderer.scene_copy_target_size();
        if (built_any || cur_vp_size != self.sm3_last_viewport_size) && !self.sm3_templates.is_empty() {
            for tpl in self.sm3_templates.values_mut() {
                let _ = renderer.rebind_sm3_skinned_targets(device, &mut tpl.runtime);
            }
            self.sm3_last_viewport_size = cur_vp_size;
        }
    }

    /// Registers a cooked combat animation clip (`ThrowRock`, `Leap`, `PhaselockLifted`) onto a
    /// loaded archetype template, inheriting matching `AnimNotify_AkEvent` entries when a clip
    /// with the same name is already registered on the template.
    pub fn register_combat_clip(
        &mut self,
        archetype: StoryActorArchetype,
        role: StoryCombatAnimRole,
        clip: BoundClip,
    ) -> bool {
        if let Some(tpl) = self.templates.get_mut(&archetype) {
            if !tpl.combat_clip_notifies.contains_key(&role)
                && let Some((_, notifies)) = tpl.clip_notifies.iter().find(|(r, _)| {
                    tpl.clips
                        .get(r)
                        .is_some_and(|c| c.name.eq_ignore_ascii_case(&clip.name))
                })
            {
                tpl.combat_clip_notifies.insert(role, notifies.clone());
            }
            tpl.combat_clips.insert(role, clip);
            true
        } else {
            false
        }
    }

    /// Sets full per-actor pose/clock/prop overrides for `actor_id` (sanitizing non-finite fields).
    pub fn set_actor_pose_override(
        &mut self,
        actor_id: impl Into<String>,
        mut override_: StoryActorPoseOverride,
    ) {
        override_.anim_time_override = override_
            .anim_time_override
            .filter(|t| t.is_finite() && *t >= 0.0);
        if !override_.pitch_deg.is_finite() {
            override_.pitch_deg = 0.0;
        }
        if !override_.roll_deg.is_finite() {
            override_.roll_deg = 0.0;
        }
        self.pose_overrides.insert(actor_id.into(), override_);
    }

    /// Sets an explicit monotonic animation time override (seconds) for `actor_id` so combat
    /// `Death` collapse / `HitReact` / `Run` / `Idle` progress smoothly instead of freezing at `0.0`.
    /// Non-finite or negative times are sanitized to `None`.
    pub fn set_actor_anim_time_override(
        &mut self,
        actor_id: impl Into<String>,
        anim_time_sec: Option<f32>,
    ) {
        let entry = self.pose_overrides.entry(actor_id.into()).or_default();
        entry.anim_time_override = anim_time_sec.filter(|t| t.is_finite() && *t >= 0.0);
    }

    /// Sets explicit world-space `pitch_deg` and `roll_deg` for `actor_id`.
    pub fn set_actor_pitch_roll_deg(
        &mut self,
        actor_id: impl Into<String>,
        pitch_deg: f32,
        roll_deg: f32,
    ) {
        let entry = self.pose_overrides.entry(actor_id.into()).or_default();
        entry.pitch_deg = if pitch_deg.is_finite() { pitch_deg } else { 0.0 };
        entry.roll_deg = if roll_deg.is_finite() { roll_deg } else { 0.0 };
    }

    /// Sets an extended combat animation role (`ThrowRock`, `Leap`, `PhaselockLifted`) for `actor_id`.
    pub fn set_actor_combat_role(
        &mut self,
        actor_id: impl Into<String>,
        role: Option<StoryCombatAnimRole>,
    ) {
        let entry = self.pose_overrides.entry(actor_id.into()).or_default();
        entry.combat_role = role;
    }

    /// Clears all per-actor pose overrides for `actor_id`.
    pub fn clear_actor_pose_override(&mut self, actor_id: &str) {
        self.pose_overrides.remove(actor_id);
    }

    /// Returns the active [`StoryActorPoseOverride`] for `actor_id`, if set.
    pub fn actor_pose_override(&self, actor_id: &str) -> Option<StoryActorPoseOverride> {
        self.pose_overrides.get(actor_id).copied()
    }

    /// Sets or clears an optional world-space look-at target `[x, y, z]` (uu) for `actor_id`.
    /// Non-finite targets are rejected cleanly (removing any active look-at target).
    pub fn set_actor_look_at_target(
        &mut self,
        actor_id: impl Into<String>,
        target_uu: Option<[f32; 3]>,
    ) {
        let key = actor_id.into();
        match target_uu.filter(|t| t.iter().all(|c| c.is_finite())) {
            Some(t) => {
                self.look_at_targets.insert(key, t);
            }
            None => {
                self.look_at_targets.remove(&key);
            }
        }
    }

    /// Returns the active world-space look-at target (uu) for `actor_id`, if set.
    pub fn actor_look_at_target(&self, actor_id: &str) -> Option<[f32; 3]> {
        self.look_at_targets.get(actor_id).copied()
    }

    /// Sets the per-actor elemental status shader coating and/or Fresnel shield-hit shell pulse
    /// for `actor_id` (sanitizing strengths to finite `0.0..=1.0`; setting a neutral visual clears
    /// the entry so the actor renders bit-identically to baseline; **UNVERIFIED**).
    pub fn set_actor_status_visual(
        &mut self,
        actor_id: impl Into<String>,
        visual: StatusEffectVisual,
    ) {
        let key = actor_id.into();
        let clean = visual.sanitized();
        if clean.is_neutral() {
            self.status_visuals.remove(&key);
        } else {
            if !self.status_visuals.contains_key(&key)
                && self.status_visuals.len() >= MAX_STATUS_VISUAL_ENTRIES
                && let Some(first_key) = self.status_visuals.keys().next().cloned()
            {
                self.status_visuals.remove(&first_key);
            }
            self.status_visuals.insert(key, clean);
        }
    }

    /// Returns the active [`StatusEffectVisual`] for `actor_id`, or [`StatusEffectVisual::neutral`]
    /// if none is active.
    pub fn actor_status_visual(&self, actor_id: &str) -> StatusEffectVisual {
        self.status_visuals
            .get(actor_id)
            .copied()
            .unwrap_or_else(StatusEffectVisual::neutral)
    }

    /// Clears any active elemental status coating and shield-hit pulse for `actor_id`.
    pub fn clear_actor_status_visual(&mut self, actor_id: &str) {
        self.status_visuals.remove(actor_id);
    }

    /// Clears all active elemental status coatings and shield-hit pulses across every actor.
    pub fn clear_all_actor_status_visuals(&mut self) {
        self.status_visuals.clear();
    }

    /// Advances automatic linear decay on all active [`StatusEffectVisual`] entries by `dt_sec`
    /// seconds, pruning any actor whose coating and shield-hit pulse have decayed to neutral.
    pub fn tick_actor_status_visuals(&mut self, dt_sec: f32) {
        if !(dt_sec.is_finite() && dt_sec > 0.0) {
            return;
        }
        self.status_visuals.retain(|_, v| {
            v.advance(dt_sec);
            !v.is_neutral()
        });
    }

    /// Clears all per-actor transient runtime state (animation crossfades, elemental status
    /// coatings, shield-hit pulses, overrides, and active draw lists) while retaining loaded
    /// templates and GPU pools across map/encounter resets.
    pub fn reset_runtime_states(&mut self) {
        self.active_draws.clear();
        self.active_sm3_draws.clear();
        self.active_prop_draws.clear();
        self.active_glow_flares.clear();
        self.active_ground_shadows.clear();
        self.active_eye_spotlight_cones.clear();
        self.actor_states.clear();
        self.status_visuals.clear();
        self.ground_z_overrides.clear();
        self.held_prop_overrides.clear();
        self.pose_overrides.clear();
        self.look_at_targets.clear();
        self.actor_visibility_overrides.clear();
        self.held_prop_visibility_overrides.clear();
        self.pending_anim_notify_audio_events.clear();
    }

    /// Replaces the `SkelControlLookAt` / `WillowSkelControl_LookAtActor` specs on a loaded
    /// archetype template (e.g. with cooked controls from `extract_look_at_controls_from_package`).
    pub fn set_archetype_look_at_controls(
        &mut self,
        archetype: StoryActorArchetype,
        controls: Vec<SkelControlLookAtSpec>,
    ) -> bool {
        if let Some(tpl) = self.templates.get_mut(&archetype) {
            tpl.look_at_controls = controls.into_iter().map(SkelControlLookAtSpec::sanitized).collect();
            true
        } else {
            false
        }
    }

    /// Returns the active [`SkelControlLookAtSpec`] list registered for `archetype`, if loaded.
    pub fn archetype_look_at_controls(
        &self,
        archetype: StoryActorArchetype,
    ) -> Option<&[SkelControlLookAtSpec]> {
        self.templates
            .get(&archetype)
            .map(|tpl| tpl.look_at_controls.as_slice())
    }

    /// Returns the temporally damped look-at blend weight (`0.0..=1.0`) currently tracked for
    /// `actor_id`, if any (**UNVERIFIED** host smoothing state).
    pub fn actor_look_at_blend_weight(&self, actor_id: &str) -> Option<f32> {
        self.actor_states
            .get(actor_id)
            .map(|s| s.look_at_blend_weight as f32)
    }

    /// Evaluates one frame of CPU animation poses, look-at bone rotations, and edge-triggered
    /// `AnimNotify_AkEvent` foley events, returning `(actor_id, world_mat, bone_models)` per
    /// active actor for headless bone-aim and socket attachment verification (**UNVERIFIED**).
    pub fn evaluate_cpu_frame_with_bones(
        &mut self,
        instances: &[StoryActorDrawInstance],
        dt_sec: Option<f32>,
    ) -> Vec<(String, Mat4, Vec<Affine>)> {
        self.active_ground_shadows.clear();
        self.active_eye_spotlight_cones.clear();
        self.frame_counter = self.frame_counter.saturating_add(1);
        let selected_indices = select_prioritized_story_actor_indices_with_filter(
            instances,
            None,
            MAX_STORY_ACTOR_INSTANCES,
            MAX_SLOTS_PER_ARCHETYPE,
            |inst| {
                self.templates.contains_key(&inst.archetype)
                    && !self.is_actor_hidden_by_override(&inst.id)
            },
        );
        let grounded_refs =
            self.collect_grounded_refs(instances, &selected_indices, &mut |_, _| None);
        let mut results = Vec::with_capacity(selected_indices.len());
        for idx in selected_indices {
            let inst = &instances[idx];
            if !inst.visible {
                continue;
            }
            let Some(template) = self.templates.get(&inst.archetype) else {
                continue;
            };
            let explicit_gz = self.ground_z_overrides.get(&inst.id).copied();
            let pose_override = self.pose_overrides.get(&inst.id).copied();
            let look_at_target = self.look_at_targets.get(&inst.id).copied();
            let Some(eval) = evaluate_actor_frame_cpu(
                template,
                inst,
                pose_override.as_ref(),
                look_at_target,
                &mut self.actor_states,
                &grounded_refs,
                explicit_gz,
                dt_sec,
                [0.4, 0.3, 0.85],
                self.frame_counter,
            ) else {
                continue;
            };
            if inst.archetype == StoryActorArchetype::Claptrap
                && !self.is_claptrap_eye_hidden(inst, pose_override.as_ref())
                && let Some(cone) = build_claptrap_eye_spotlight_cone(
                    template,
                    &eval.world_mat,
                    &eval.palette,
                    eval.effective_scale,
                )
            {
                self.active_eye_spotlight_cones.push(cone);
            }
            if let Some(sh) = eval.ground_shadow {
                self.active_ground_shadows.push(sh);
            }
            push_anim_notify_events_into(
                &mut self.pending_anim_notify_audio_events,
                eval.emitted_notifies,
            );
            results.push((inst.id.clone(), eval.world_mat, eval.bone_models));
        }
        self.prune_stale_actor_states();
        results
    }

    /// Registers cooked `AnimNotify_AkEvent` entries onto a loaded archetype's `role` clip.
    pub fn register_clip_notifies(
        &mut self,
        archetype: StoryActorArchetype,
        role: StoryAnimRole,
        notifies: Vec<StoryAnimNotifyAkEvent>,
    ) -> bool {
        if let Some(tpl) = self.templates.get_mut(&archetype) {
            tpl.clip_notifies.insert(role, notifies);
            true
        } else {
            false
        }
    }

    /// Registers a CPU template directly from a [`SkeletalMesh`], bound clips, and cooked
    /// `AnimNotify_AkEvent` lists (useful for headless CPU/notify/look-at verification without
    /// loading `.upk` files). Returns `true` when the skeleton built cleanly.
    pub fn register_mesh_template(
        &mut self,
        archetype: StoryActorArchetype,
        mesh: SkeletalMesh,
        clips: DetMap<StoryAnimRole, BoundClip>,
        clip_notifies: DetMap<StoryAnimRole, Vec<StoryAnimNotifyAkEvent>>,
        ground_offset_z_uu: f32,
    ) -> bool {
        if let Some(mut template) = StoryActorTemplate::from_full_parts(
            archetype,
            mesh,
            None,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            clips,
            Vec::new(),
            ground_offset_z_uu,
        ) {
            for (combat_role, combat_clip) in &template.combat_clips {
                if let Some((_, notifies)) = clip_notifies.iter().find(|(r, _)| {
                    template
                        .clips
                        .get(r)
                        .is_some_and(|c| c.name.eq_ignore_ascii_case(&combat_clip.name))
                }) {
                    template
                        .combat_clip_notifies
                        .insert(*combat_role, notifies.clone());
                }
            }
            template.clip_notifies = clip_notifies;
            self.templates.insert(archetype, template);
            self.pools.remove(&archetype);
            self.sm3_templates.remove(&archetype);
            self.sm3_build_attempted.remove(&archetype);
            self.sm3_pools.remove(&archetype);
            self.sm3_partial_fallback_pools.remove(&archetype);
            if archetype == StoryActorArchetype::Claptrap {
                self.claptrap_blind_pools.clear();
            }
            self.prop_pools.retain(|(arch, _), _| *arch != archetype);
            true
        } else {
            false
        }
    }

    /// Drains all edge-triggered cooked `AnimNotify_AkEvent` foley/audio events emitted since the
    /// previous drain (ready for Wave A2's `PlayDrawer` audio bridge; **UNVERIFIED**).
    pub fn take_anim_notify_audio_events(&mut self) -> Vec<AnimNotifyAudioEvent> {
        std::mem::take(&mut self.pending_anim_notify_audio_events)
    }

    /// Evaluates one frame of CPU animation poses, look-at bone rotations, and edge-triggered
    /// `AnimNotify_AkEvent` foley events without requiring a GPU device (sharing the exact CPU
    /// evaluator used by [`Self::prepare`]; **UNVERIFIED**).
    pub fn evaluate_cpu_frame(
        &mut self,
        instances: &[StoryActorDrawInstance],
        dt_sec: Option<f32>,
    ) -> Vec<(String, Vec<Mat4>)> {
        self.active_ground_shadows.clear();
        self.active_eye_spotlight_cones.clear();
        self.frame_counter = self.frame_counter.saturating_add(1);
        let selected_indices = select_prioritized_story_actor_indices_with_filter(
            instances,
            None,
            MAX_STORY_ACTOR_INSTANCES,
            MAX_SLOTS_PER_ARCHETYPE,
            |inst| {
                self.templates.contains_key(&inst.archetype)
                    && !self.is_actor_hidden_by_override(&inst.id)
            },
        );
        let grounded_refs =
            self.collect_grounded_refs(instances, &selected_indices, &mut |_, _| None);
        let mut results = Vec::with_capacity(selected_indices.len());
        for idx in selected_indices {
            let inst = &instances[idx];
            if !inst.visible {
                continue;
            }
            let Some(template) = self.templates.get(&inst.archetype) else {
                continue;
            };
            let explicit_gz = self.ground_z_overrides.get(&inst.id).copied();
            let pose_override = self.pose_overrides.get(&inst.id).copied();
            let look_at_target = self.look_at_targets.get(&inst.id).copied();
            let Some(eval) = evaluate_actor_frame_cpu(
                template,
                inst,
                pose_override.as_ref(),
                look_at_target,
                &mut self.actor_states,
                &grounded_refs,
                explicit_gz,
                dt_sec,
                [0.4, 0.3, 0.85],
                self.frame_counter,
            ) else {
                continue;
            };
            if inst.archetype == StoryActorArchetype::Claptrap
                && !self.is_claptrap_eye_hidden(inst, pose_override.as_ref())
                && let Some(cone) = build_claptrap_eye_spotlight_cone(
                    template,
                    &eval.world_mat,
                    &eval.palette,
                    eval.effective_scale,
                )
            {
                self.active_eye_spotlight_cones.push(cone);
            }
            if let Some(sh) = eval.ground_shadow {
                self.active_ground_shadows.push(sh);
            }
            push_anim_notify_events_into(
                &mut self.pending_anim_notify_audio_events,
                eval.emitted_notifies,
            );
            results.push((inst.id.clone(), eval.palette));
        }
        self.prune_stale_actor_states();
        results
    }

    /// Returns the number of mid-cutscene Claptrap GPU pool rebuilds performed (`0` when pre-warmed).
    pub fn claptrap_pool_rebuild_count(&self) -> u64 {
        self.claptrap_pool_rebuild_count
    }

    /// Returns `true` when Claptrap's eye-damaged (`ToggleEyeOff`) GPU pool is pre-warmed.
    pub fn is_claptrap_blind_pool_prewarmed(&self) -> bool {
        !self.claptrap_blind_pools.is_empty()
    }

    /// Sets an explicit 3D held prop override for `actor_id` (`StoryHeldPropKind::None` forces no
    /// prop; call [`Self::clear_actor_held_prop`] to return to automatic inference).
    pub fn set_actor_held_prop(&mut self, actor_id: impl Into<String>, prop: StoryHeldPropKind) {
        self.held_prop_overrides.insert(actor_id.into(), prop);
    }

    /// Removes any explicit 3D held prop override for `actor_id`, restoring automatic inference.
    pub fn clear_actor_held_prop(&mut self, actor_id: &str) {
        self.held_prop_overrides.remove(actor_id);
    }

    /// Number of bone-attached 3D held props prepared for [`Self::draw`] on the current frame.
    pub fn active_held_prop_draw_count(&self) -> usize {
        self.active_prop_draws.len()
    }

    /// Updates whether Claptrap is currently blinded (`BLINDSIDED` beat), suppressing his cyan iris
    /// optical flare, forward volumetric eye spotlight cone, and dimming his eye lens emissive
    /// until his eye is returned (**UNVERIFIED**).
    pub fn set_claptrap_blinded(&mut self, blinded: bool) {
        self.claptrap_blinded = blinded;
    }

    fn is_claptrap_eye_hidden(
        &self,
        inst: &StoryActorDrawInstance,
        pose_override: Option<&StoryActorPoseOverride>,
    ) -> bool {
        inst.archetype == StoryActorArchetype::Claptrap
            && (self.claptrap_blinded
                || matches!(
                    inst.anim_role,
                    StoryAnimRole::BlindIdle | StoryAnimRole::BlindMove
                )
                || (inst.anim_role == StoryAnimRole::EyeRipVictim
                    && pose_override
                        .and_then(|o| o.anim_time_override)
                        .unwrap_or(inst.anim_time_sec)
                        >= KD_EYE_RIP_HOLD_START_SEC))
    }

    /// Records an explicit grounded floor Z (uu) for `actor_id` so Matinee / leaping contact
    /// shadows project onto that floor surface and fade with height above ground (**UNVERIFIED**).
    pub fn set_actor_ground_z(&mut self, actor_id: impl Into<String>, ground_z_uu: f32) {
        if ground_z_uu.is_finite() {
            self.ground_z_overrides.insert(actor_id.into(), ground_z_uu);
        }
    }

    /// Removes any explicit grounded floor Z override for `actor_id`.
    pub fn remove_actor_ground_z(&mut self, actor_id: &str) {
        self.ground_z_overrides.remove(actor_id);
    }

    /// Clears all explicit per-actor grounded floor Z overrides.
    pub fn clear_actor_ground_z_overrides(&mut self) {
        self.ground_z_overrides.clear();
    }

    /// Returns the accumulated procedural wheel roll angle (radians) for `actor_id`, if tracked.
    pub fn actor_wheel_angle_rad(&self, actor_id: &str) -> Option<f64> {
        self.actor_states.get(actor_id).map(|s| s.wheel_angle_rad)
    }

    /// Returns the smoothed visual yaw angle (radians) currently applied to `actor_id`, if tracked.
    pub fn actor_rendered_yaw_rad(&self, actor_id: &str) -> Option<f32> {
        self.actor_states.get(actor_id).map(|s| s.rendered_yaw_rad)
    }

    /// Returns the active animation cross-fade alpha (`0.0..1.0`) for `actor_id`, or `None` when
    /// no blend is currently in progress.
    pub fn actor_crossfade_alpha(&self, actor_id: &str) -> Option<f32> {
        let state = self.actor_states.get(actor_id)?;
        state.blend_from_locals.as_ref()?;
        Some((state.blend_elapsed_sec / CROSSFADE_DURATION_SEC).clamp(0.0, 1.0))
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

    /// Non-blocking poll of any active background loader, ingesting each ready archetype
    /// incrementally as soon as it arrives (Claptrap FIRST for Frame-0 visibility!).
    /// Returns the number of newly ingested templates (`0` if none arrived on this tick).
    pub fn poll_background_load(&mut self) -> usize {
        let Some(handle) = self.pending_load.as_mut() else {
            return 0;
        };
        let ready = handle.try_recv_ready();
        let still_pending = handle.is_pending();
        if !still_pending {
            self.pending_load = None;
        }
        if ready.is_empty() {
            return 0;
        }
        let before = self.templates.len();
        let mut batch = DetMap::new();
        for (arch, asset) in ready {
            batch.insert(arch, asset);
        }
        self.ingest_loaded_cast(batch);
        self.templates.len().saturating_sub(before)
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
            let mut clips: DetMap<StoryAnimRole, BoundClip> = DetMap::new();
            let mut clip_notifies: DetMap<StoryAnimRole, Vec<StoryAnimNotifyAkEvent>> = DetMap::new();
            for (role, clip) in asset.clips {
                if !clip.ak_notifies.is_empty() {
                    clip_notifies.insert(role, clip.ak_notifies);
                }
                clips.insert(role, clip.bound);
            }
            if let Some(mut template) = StoryActorTemplate::from_full_parts(
                archetype,
                asset.mesh.mesh,
                asset.diffuse_rgba,
                asset.material_diffuses,
                asset.material_normals,
                asset.material_masks,
                asset.material_creature_colors,
                clips,
                asset.held_props,
                asset.ground_offset_z_uu,
            ) {
                for (combat_role, combat_clip) in &template.combat_clips {
                    if let Some((_, notifies)) = clip_notifies.iter().find(|(r, _)| {
                        template
                            .clips
                            .get(r)
                            .is_some_and(|c| c.name.eq_ignore_ascii_case(&combat_clip.name))
                    }) {
                        template
                            .combat_clip_notifies
                            .insert(*combat_role, notifies.clone());
                    }
                }
                template.clip_notifies = clip_notifies;
                self.templates.insert(archetype, template);
                // Drop stale GPU slots if an archetype was reloaded.
                self.pools.remove(&archetype);
                self.sm3_templates.remove(&archetype);
                self.sm3_build_attempted.remove(&archetype);
                self.sm3_pools.remove(&archetype);
                self.sm3_partial_fallback_pools.remove(&archetype);
                if archetype == StoryActorArchetype::Claptrap {
                    self.claptrap_blind_pools.clear();
                }
                self.prop_pools.retain(|(arch, _), _| *arch != archetype);
            }
        }
    }

    /// Polls any pending background cast load, evaluates animation clips (including 0.18 s pose
    /// cross-fading, Claptrap procedural wheel spin, and height-attenuated Matinee ground contact
    /// shadows), updates bone palettes and world transforms, and records compute skinning passes
    /// for all visible ready instances (up to [`MAX_STORY_ACTOR_INSTANCES`] total and
    /// [`MAX_SLOTS_PER_ARCHETYPE`] per archetype).
    ///
    /// Preserves the backwards-compatible signature used by `play/drawer.rs` (inferring per-actor
    /// frame delta cleanly from `anim_time_sec`). Callers with an explicit frame `dt_sec` or live
    /// terrain floor-Z query may call [`Self::prepare_with_dt`] or
    /// [`Self::prepare_with_dt_and_ground_z`].
    ///
    /// Returns the number of drawable instances prepared for [`Self::draw`].
    /// Renderer-aware variant of [`Self::prepare_with_shadow`] that lazily builds and binds
    /// compiled BL2 `FGPUSkinVertexFactory` [`Sm3SkinnedRuntime`] shaders from `renderer`'s
    /// `RefShaderCache` whenever SM3 materials are available, rebinds viewport targets
    /// (`LightAttenuationTexture` / `SceneColorCopy` / `SceneDepthCopy`) on resize, updates
    /// live SM3 lighting/shadow uniforms, and automatically falls back per-section or per-instance
    /// to [`SkinnedMesh`] when shaders are absent, fail compilation, or active status coatings /
    /// blinded-eye swaps require host shader uniforms (**UNVERIFIED**).
    ///
    /// Pair with [`Self::draw_with_sm3`] inside the scene opaque render pass.
    #[allow(clippy::too_many_arguments)]
    pub fn prepare_with_renderer(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        renderer: &crate::render::SceneRenderer,
        size: (u32, u32),
        vp: &Mat4,
        camera_eye: [f32; 3],
        lighting: &Lighting,
        world_elapsed_secs: f32,
        shadow_binding: Option<(&wgpu::TextureView, &wgpu::Sampler, Mat4, [f32; 4])>,
        instances: &[StoryActorDrawInstance],
    ) -> usize {
        self.poll_background_load();
        let scene_format = renderer.scene_color_format();
        self.ensure_sm3_templates_for_renderer(device, queue, renderer, scene_format);
        let shadow_active = shadow_binding.is_some_and(|(_, _, _, p)| p[3].is_finite() && p[3] > 0.5);
        let frame_uniforms = if self.sm3_enabled && !self.sm3_templates.is_empty() {
            Some(build_story_sm3_frame_uniforms(
                Some(renderer),
                size,
                vp,
                camera_eye,
                lighting,
                world_elapsed_secs,
                shadow_active,
            ))
        } else {
            None
        };
        self.prepare_internal(
            device,
            queue,
            encoder,
            scene_format,
            vp,
            lighting,
            shadow_binding,
            frame_uniforms.as_ref(),
            instances,
            None,
            |_, _| None,
        )
    }

    /// Prepares story actors using already-bound [`Sm3SkinnedRuntime`]s (e.g. via
    /// [`Self::bind_sm3_with_library`]) and explicit [`Sm3FrameUniforms`], with automatic
    /// fallback to [`SkinnedMesh`] (**UNVERIFIED**).
    #[allow(clippy::too_many_arguments)]
    pub fn prepare_with_sm3_frame(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        scene_format: wgpu::TextureFormat,
        vp: &Mat4,
        lighting: &Lighting,
        shadow_binding: Option<(&wgpu::TextureView, &wgpu::Sampler, Mat4, [f32; 4])>,
        sm3_frame: Option<&Sm3FrameUniforms>,
        instances: &[StoryActorDrawInstance],
        explicit_dt_sec: Option<f32>,
    ) -> usize {
        self.prepare_internal(
            device,
            queue,
            encoder,
            scene_format,
            vp,
            lighting,
            shadow_binding,
            sm3_frame,
            instances,
            explicit_dt_sec,
            |_, _| None,
        )
    }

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
        self.prepare_internal(
            device,
            queue,
            encoder,
            scene_format,
            vp,
            lighting,
            None,
            None,
            instances,
            None,
            |_, _| None,
        )
    }

    /// Variant of [`Self::prepare`] that binds an optional directional sun shadow map
    /// `(shadow_view, shadow_sampler, shadow_vp, shadow_params)` onto every drawn skinned story
    /// actor and held prop (so indoor NPCs like Claptrap inside Claptrap's Place or actors under
    /// overhangs receive real directional shadows) and uploads `shadow_vp` for
    /// [`Self::draw_shadows`] (**UNVERIFIED**).
    #[allow(clippy::too_many_arguments)]
    pub fn prepare_with_shadow(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        scene_format: wgpu::TextureFormat,
        vp: &Mat4,
        lighting: &Lighting,
        shadow_binding: Option<(&wgpu::TextureView, &wgpu::Sampler, Mat4, [f32; 4])>,
        instances: &[StoryActorDrawInstance],
    ) -> usize {
        self.prepare_internal(
            device,
            queue,
            encoder,
            scene_format,
            vp,
            lighting,
            shadow_binding,
            None,
            instances,
            None,
            |_, _| None,
        )
    }

    /// Variant of [`Self::prepare`] accepting an explicit frame delta `dt_sec` (seconds) for
    /// deterministic 0.18 s animation cross-fading and Claptrap procedural wheel-spin speed gating
    /// (**UNVERIFIED** host polish).
    #[allow(clippy::too_many_arguments)]
    pub fn prepare_with_dt(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        scene_format: wgpu::TextureFormat,
        vp: &Mat4,
        lighting: &Lighting,
        instances: &[StoryActorDrawInstance],
        dt_sec: f32,
    ) -> usize {
        self.prepare_internal(
            device,
            queue,
            encoder,
            scene_format,
            vp,
            lighting,
            None,
            None,
            instances,
            Some(dt_sec),
            |_, _| None,
        )
    }

    /// Variant of [`Self::prepare_with_dt`] also accepting a live terrain/collision floor-Z resolver
    /// `ground_z_fn(instance, live_actor_xy_uu) -> Option<f32>` so Matinee and leaping actors
    /// project height-attenuated contact shadows onto the exact ground surface beneath them
    /// (**UNVERIFIED** host presentation).
    #[allow(clippy::too_many_arguments)]
    pub fn prepare_with_dt_and_ground_z<F>(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        scene_format: wgpu::TextureFormat,
        vp: &Mat4,
        lighting: &Lighting,
        instances: &[StoryActorDrawInstance],
        dt_sec: f32,
        ground_z_fn: F,
    ) -> usize
    where
        F: FnMut(&StoryActorDrawInstance, [f32; 2]) -> Option<f32>,
    {
        self.prepare_internal(
            device,
            queue,
            encoder,
            scene_format,
            vp,
            lighting,
            None,
            None,
            instances,
            Some(dt_sec),
            ground_z_fn,
        )
    }

    /// Full variant of [`Self::prepare`] combining explicit frame delta `dt_sec`, live floor-Z
    /// resolver `ground_z_fn`, and optional directional sun shadow map binding (**UNVERIFIED**).
    #[allow(clippy::too_many_arguments)]
    pub fn prepare_with_dt_ground_z_and_shadow<F>(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        scene_format: wgpu::TextureFormat,
        vp: &Mat4,
        lighting: &Lighting,
        shadow_binding: Option<(&wgpu::TextureView, &wgpu::Sampler, Mat4, [f32; 4])>,
        instances: &[StoryActorDrawInstance],
        dt_sec: f32,
        ground_z_fn: F,
    ) -> usize
    where
        F: FnMut(&StoryActorDrawInstance, [f32; 2]) -> Option<f32>,
    {
        self.prepare_internal(
            device,
            queue,
            encoder,
            scene_format,
            vp,
            lighting,
            shadow_binding,
            None,
            instances,
            Some(dt_sec),
            ground_z_fn,
        )
    }

    fn collect_grounded_refs<F>(
        &self,
        instances: &[StoryActorDrawInstance],
        selected_indices: &[usize],
        ground_z_fn: &mut F,
    ) -> Vec<([f32; 2], f32)>
    where
        F: FnMut(&StoryActorDrawInstance, [f32; 2]) -> Option<f32>,
    {
        let mut refs = Vec::new();
        for &idx in selected_indices {
            let inst = &instances[idx];
            if !inst.visible || self.is_actor_hidden_by_override(&inst.id) {
                continue;
            }
            let xy = [inst.feet_pos_uu[0], inst.feet_pos_uu[1]];
            if let Some(gz) = ground_z_fn(inst, xy)
                .or_else(|| self.ground_z_overrides.get(&inst.id).copied())
                .filter(|z| z.is_finite())
            {
                refs.push((xy, gz));
            } else if !inst.matinee_driven && inst.feet_pos_uu[2].is_finite() {
                refs.push((xy, inst.feet_pos_uu[2]));
            } else if let Some(gz) = self
                .actor_states
                .get(&inst.id)
                .and_then(|s| s.last_grounded_z_uu)
                .filter(|z| z.is_finite())
            {
                refs.push((xy, gz));
            }
        }
        refs
    }

    fn prune_stale_actor_states(&mut self) {
        if self.actor_states.len() <= MAX_STORY_ACTOR_INSTANCES * 2 {
            return;
        }
        let cutoff = self.frame_counter.saturating_sub(ACTOR_STATE_PRUNE_AGE_FRAMES);
        self.actor_states.retain(|_, s| s.last_seen_frame >= cutoff);
    }

    #[cfg(test)]
    fn evaluate_cpu_frame_for_test<F>(
        &mut self,
        sun_direction: [f32; 3],
        instances: &[StoryActorDrawInstance],
        dt_sec: Option<f32>,
        mut ground_z_fn: F,
    ) -> Vec<(String, Vec<Mat4>, Option<crate::vfx::GroundShadowVisual>)>
    where
        F: FnMut(&StoryActorDrawInstance, [f32; 2]) -> Option<f32>,
    {
        self.active_ground_shadows.clear();
        self.frame_counter = self.frame_counter.saturating_add(1);
        let selected_indices = select_prioritized_story_actor_indices_with_filter(
            instances,
            None,
            MAX_STORY_ACTOR_INSTANCES,
            MAX_SLOTS_PER_ARCHETYPE,
            |inst| {
                self.templates.contains_key(&inst.archetype)
                    && !self.is_actor_hidden_by_override(&inst.id)
            },
        );
        let grounded_refs = self.collect_grounded_refs(instances, &selected_indices, &mut ground_z_fn);
        let mut results = Vec::with_capacity(selected_indices.len());
        for idx in selected_indices {
            let inst = &instances[idx];
            let Some(template) = self.templates.get(&inst.archetype) else {
                continue;
            };
            let explicit_gz = ground_z_fn(inst, [inst.feet_pos_uu[0], inst.feet_pos_uu[1]])
                .or_else(|| self.ground_z_overrides.get(&inst.id).copied());
            let pose_override = self.pose_overrides.get(&inst.id).copied();
            let look_at_target = self.look_at_targets.get(&inst.id).copied();
            let Some(eval) = evaluate_actor_frame_cpu(
                template,
                inst,
                pose_override.as_ref(),
                look_at_target,
                &mut self.actor_states,
                &grounded_refs,
                explicit_gz,
                dt_sec,
                sun_direction,
                self.frame_counter,
            ) else {
                continue;
            };
            if let Some(sh) = eval.ground_shadow {
                self.active_ground_shadows.push(sh);
            }
            push_anim_notify_events_into(
                &mut self.pending_anim_notify_audio_events,
                eval.emitted_notifies,
            );
            results.push((inst.id.clone(), eval.palette, eval.ground_shadow));
        }
        self.prune_stale_actor_states();
        results
    }

    /// Tests whether a [`StoryActorDrawInstance`]'s conservative world-space bounding sphere
    /// intersects the active camera `frustum`, skipping pose evaluation, GPU skinning, and draw
    /// submission for behind-camera / off-screen ambient actors (`UNVERIFIED` host culling
    /// optimization).
    ///
    /// Named story leads (`Claptrap`, bosses) and root-motion / cinematic animation roles
    /// (`EyeRip`, `TitleCard`, `IntroDig`, `IntroWave`, `BlindIdle`) are NEVER frustum-culled
    /// because their root-motion clips translate the mesh far from `feet_pos_uu` during Matinee
    /// cutscenes (preventing Claptrap from vanishing during Knuckle Dragger's `EyeRip` ambush).
    fn story_actor_intersects_frustum(
        inst: &StoryActorDrawInstance,
        shadow_bounds: &ShadowBounds,
        frustum: &crate::render::Frustum,
    ) -> bool {
        if !inst.feet_pos_uu.iter().all(|c| c.is_finite()) {
            return true;
        }
        if matches!(
            inst.anim_role,
            StoryAnimRole::EyeRip
                | StoryAnimRole::TitleCard
                | StoryAnimRole::IntroDig
                | StoryAnimRole::IntroSpeech
                | StoryAnimRole::DoorEnter
                | StoryAnimRole::BlindIdle
        ) || matches!(
            inst.archetype,
            StoryActorArchetype::Claptrap
                | StoryActorArchetype::BossKnuckleDragger
                | StoryActorArchetype::BossBoom
                | StoryActorArchetype::BossBewm
                | StoryActorArchetype::BossCaptainFlynt
        ) {
            return true;
        }
        let scale = if inst.scale_mul.is_finite() { inst.scale_mul.clamp(0.1, 10.0) } else { 1.0 };
        let half_h = shadow_bounds.height.max(60.0) * scale * 0.5;
        let r_xy = shadow_bounds.half_xy[0].max(shadow_bounds.half_xy[1]).max(35.0) * scale;
        let center = [inst.feet_pos_uu[0], inst.feet_pos_uu[1], inst.feet_pos_uu[2] + half_h];
        // Conservative L1 upper bound (`half_h + r_xy >= hypot(half_h, r_xy)`) avoids `sqrt` in hot culling.
        frustum.intersects_sphere(center, (half_h + r_xy) * 1.5 + 40.0)
    }

    #[allow(clippy::too_many_arguments)]
    fn prepare_internal<F>(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        scene_format: wgpu::TextureFormat,
        vp: &Mat4,
        lighting: &Lighting,
        shadow_binding: Option<(&wgpu::TextureView, &wgpu::Sampler, Mat4, [f32; 4])>,
        sm3_frame: Option<&Sm3FrameUniforms>,
        instances: &[StoryActorDrawInstance],
        explicit_dt_sec: Option<f32>,
        mut ground_z_fn: F,
    ) -> usize
    where
        F: FnMut(&StoryActorDrawInstance, [f32; 2]) -> Option<f32>,
    {
        self.active_draws.clear();
        self.active_sm3_draws.clear();
        self.active_prop_draws.clear();
        self.active_glow_flares.clear();
        self.active_ground_shadows.clear();
        self.active_eye_spotlight_cones.clear();
        self.poll_background_load();
        self.frame_counter = self.frame_counter.saturating_add(1);

        if instances.is_empty() {
            self.status_visuals.clear();
            return 0;
        }
        if self.templates.is_empty() {
            if let Some(dt) = explicit_dt_sec {
                self.tick_actor_status_visuals(dt);
            }
            return 0;
        }

        // Automatically clear elemental status coatings for despawned or hidden actors so recycled
        // IDs / pool slots never inherit stale combat debuffs.
        if !self.status_visuals.is_empty() {
            let visible_ids: BTreeSet<&str> = instances
                .iter()
                .filter(|inst| inst.visible && !self.is_actor_hidden_by_override(&inst.id))
                .map(|inst| inst.id.as_str())
                .collect();
            self.status_visuals
                .retain(|id, _| visible_ids.contains(id.as_str()));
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
            self.claptrap_blind_pools.clear();
            self.prop_pools.clear();
            self.sm3_partial_fallback_pools.clear();
        }
        let Some(shared) = self.shared_pipelines.as_ref().map(Arc::clone) else {
            return 0;
        };
        if let Some((_, _, shadow_vp, _)) = shadow_binding {
            shared.set_shadow_caster_view_proj(queue, &shadow_vp);
            if let Some(sm3_compute) = self.sm3_skin_compute.as_ref() {
                sm3_compute.set_shadow_caster_view_proj(queue, &shadow_vp);
            }
        }

        let sm3_ready = self.sm3_enabled
            && sm3_frame.is_some()
            && self.sm3_skin_compute.is_some()
            && self.sm3_target_format == Some(scene_format)
            && !self.sm3_templates.is_empty();
        if sm3_ready && let Some(frame_u) = sm3_frame {
            for tpl in self.sm3_templates.values_mut() {
                if tpl.any_section_bound {
                    tpl.runtime.update_uniforms(queue, frame_u);
                }
            }
        }

        let camera_eye_uu = camera_eye_from_vp(vp);
        let camera_frustum = camera_eye_uu.map(|_| crate::render::Frustum::from_view_proj(vp));
        let selected_indices = select_prioritized_story_actor_indices_with_filter(
            instances,
            camera_eye_uu,
            MAX_STORY_ACTOR_INSTANCES,
            MAX_SLOTS_PER_ARCHETYPE,
            |inst| {
                let Some(template) = self.templates.get(&inst.archetype) else {
                    return false;
                };
                if self.is_actor_hidden_by_override(&inst.id) {
                    return false;
                }
                if let Some(frustum) = camera_frustum.as_ref()
                    && !Self::story_actor_intersects_frustum(inst, &template.shadow_bounds, frustum)
                {
                    return false;
                }
                true
            },
        );
        let grounded_refs =
            self.collect_grounded_refs(instances, &selected_indices, &mut ground_z_fn);

        let mut used_fallback_slots: DetMap<StoryActorArchetype, usize> = DetMap::new();
        let mut used_sm3_slots: DetMap<StoryActorArchetype, usize> = DetMap::new();
        let mut used_partial_fb_slots: DetMap<StoryActorArchetype, usize> = DetMap::new();
        let mut used_prop_slots: DetMap<(StoryActorArchetype, StoryHeldPropKind), usize> =
            DetMap::new();
        let mut pending_sm3_dispatches: Vec<(StoryActorArchetype, usize)> = Vec::new();

        for idx in selected_indices {
            let inst = &instances[idx];
            if self.active_draws.len() + self.active_sm3_draws.len() >= MAX_STORY_ACTOR_INSTANCES {
                break;
            }
            if !inst.visible || self.is_actor_hidden_by_override(&inst.id) {
                continue;
            }
            let Some(template) = self.templates.get(&inst.archetype) else {
                continue;
            };
            let fb_slot_idx = *used_fallback_slots.get(&inst.archetype).unwrap_or(&0);
            let sm3_slot_idx = *used_sm3_slots.get(&inst.archetype).unwrap_or(&0);
            if fb_slot_idx + sm3_slot_idx >= MAX_SLOTS_PER_ARCHETYPE {
                continue;
            }

            let explicit_gz = ground_z_fn(inst, [inst.feet_pos_uu[0], inst.feet_pos_uu[1]])
                .or_else(|| self.ground_z_overrides.get(&inst.id).copied());
            let pose_override = self.pose_overrides.get(&inst.id).copied();
            let look_at_target = self.look_at_targets.get(&inst.id).copied();
            let Some(eval) = evaluate_actor_frame_cpu(
                template,
                inst,
                pose_override.as_ref(),
                look_at_target,
                &mut self.actor_states,
                &grounded_refs,
                explicit_gz,
                explicit_dt_sec,
                lighting.sun_direction,
                self.frame_counter,
            ) else {
                continue;
            };
            push_anim_notify_events_into(
                &mut self.pending_anim_notify_audio_events,
                eval.emitted_notifies,
            );
            let world_mat = eval.world_mat;
            let effective_scale = eval.effective_scale;
            let palette: &[Mat4] = &eval.palette;

            let claptrap_eye_hidden = self.is_claptrap_eye_hidden(inst, pose_override.as_ref());
            let use_blind_pool =
                inst.archetype == StoryActorArchetype::Claptrap && claptrap_eye_hidden;
            let status_visual = self
                .status_visuals
                .get(&inst.id)
                .copied()
                .unwrap_or_else(StatusEffectVisual::neutral);
            let inst_lighting = apply_emissive_tint_to_lighting(lighting, inst.emissive_tint);

            // Use compiled BL2 `FGPUSkinVertexFactory` `Sm3SkinnedRuntime` whenever bound AND the
            // instance does not require host status coatings, hit/Phaselock emissive tinting, or
            // Claptrap's dimmed blind-eye swap (those route seamlessly per-instance to `SkinnedMesh`
            // and return to `Sm3SkinnedRuntime` as soon as the effect clears; **UNVERIFIED**).
            let wants_sm3 = sm3_ready
                && !use_blind_pool
                && status_visual.is_neutral()
                && !has_active_emissive_tint(inst.emissive_tint)
                && self
                    .sm3_templates
                    .get(&inst.archetype)
                    .is_some_and(|t| t.any_section_bound);

            let mut drew_via_sm3 = false;
            if wants_sm3
                && let (Some(sm3_compute), Some(sm3_tpl)) = (
                    self.sm3_skin_compute.as_ref(),
                    self.sm3_templates.get(&inst.archetype),
                )
            {
                // If this archetype has partial SM3 coverage (e.g. Claptrap's synthetic antenna
                // beacon or a secondary material absent from `RefShaderCache`), prepare a partial
                // fallback `SkinnedMesh` covering ONLY the unbound sections (zero double-draws!).
                let mut partial_fb_idx: Option<usize> = None;
                let mut partial_ok = true;
                if sm3_tpl.has_unbound_sections {
                    let p_idx = *used_partial_fb_slots.get(&inst.archetype).unwrap_or(&0);
                    if p_idx < MAX_SLOTS_PER_ARCHETYPE
                        && let Some(unbound_mesh) = sm3_tpl.unbound_fallback_mesh.as_ref()
                    {
                        let p_pool = self
                            .sm3_partial_fallback_pools
                            .entry(inst.archetype)
                            .or_default();
                        while p_pool.len() <= p_idx {
                            let specs = template.material_specs_with_claptrap_eye_hidden(false);
                            match SkinnedMesh::new_with_shared_pipelines_and_mip_cap(
                                device,
                                queue,
                                Arc::clone(&shared),
                                unbound_mesh,
                                Some(&template.normals),
                                &specs,
                                Some(STORY_ACTOR_MIP_CAP),
                            ) {
                                Ok(slot) => p_pool.push(slot),
                                Err(_) => break,
                            }
                        }
                        if let Some(p_slot) = p_pool.get_mut(p_idx)
                            && p_slot.skin(queue, encoder, palette, &world_mat).is_ok()
                        {
                            p_slot.set_foot_grounding(if inst.matinee_driven {
                                None
                            } else {
                                Some(inst.feet_pos_uu[2])
                            });
                            if let Some((shadow_view, shadow_sampler, shadow_vp, shadow_params)) =
                                shadow_binding
                            {
                                p_slot.set_directional_shadow_map(
                                    device,
                                    shadow_view,
                                    shadow_sampler,
                                );
                                p_slot.set_directional_shadow(shadow_vp, shadow_params);
                            } else {
                                p_slot.set_directional_shadow(Mat4::IDENTITY, [0.0; 4]);
                            }
                            p_slot.set_status_tint([0.0; 4]);
                            p_slot.set_fresnel_rim([0.0; 4]);
                            p_slot.set_story_actor_view(queue, vp, &inst_lighting);
                            partial_fb_idx = Some(p_idx);
                        } else {
                            partial_ok = false;
                        }
                    } else {
                        partial_ok = false;
                    }
                }

                if partial_ok {
                    let sm3_pool = self.sm3_pools.entry(inst.archetype).or_default();
                    while sm3_pool.len() <= sm3_slot_idx {
                        match StorySm3InstanceSlot::new(device, sm3_compute, sm3_tpl) {
                            Some(slot) => sm3_pool.push(slot),
                            None => break,
                        }
                    }
                    if let Some(slot) = sm3_pool.get(sm3_slot_idx)
                        && slot.upload_inputs(
                            queue,
                            sm3_tpl.bone_count,
                            sm3_tpl.vertex_count,
                            palette,
                            &world_mat,
                        )
                    {
                        if let Some(p_idx) = partial_fb_idx {
                            *used_partial_fb_slots.entry(inst.archetype).or_insert(0) = p_idx + 1;
                        }
                        *used_sm3_slots.entry(inst.archetype).or_insert(0) = sm3_slot_idx + 1;
                        pending_sm3_dispatches.push((inst.archetype, sm3_slot_idx));
                        self.active_sm3_draws
                            .push((inst.archetype, sm3_slot_idx, partial_fb_idx));
                        drew_via_sm3 = true;
                    }
                }
            }

            if !drew_via_sm3 {
                // Pre-warm BOTH normal and eye-damaged Claptrap GPU pools on first upload so the
                // `8.20 s` Eye-Rip `ToggleEyeOff` beat swaps pools in O(1) with ZERO GPU rebuild hitch!
                // Always grow pools safely via `while` + `.get_mut(fb_slot_idx)` (zero unchecked indexing),
                // and never skip drawing normal Claptrap if pre-warming the blind pool fails.
                let slot: &mut SkinnedMesh = if inst.archetype == StoryActorArchetype::Claptrap {
                    let normal_pool = self.pools.entry(StoryActorArchetype::Claptrap).or_default();
                    while normal_pool.len() <= fb_slot_idx {
                        match template.build_skinned_slot_with_claptrap_eye(
                            device,
                            queue,
                            Arc::clone(&shared),
                            false,
                        ) {
                            Ok(slot) => normal_pool.push(slot),
                            Err(_) => break,
                        }
                    }
                    while self.claptrap_blind_pools.len() <= fb_slot_idx {
                        match template.build_skinned_slot_with_claptrap_eye(
                            device,
                            queue,
                            Arc::clone(&shared),
                            true,
                        ) {
                            Ok(slot) => self.claptrap_blind_pools.push(slot),
                            Err(_) => break,
                        }
                    }
                    let chosen = if use_blind_pool {
                        self.claptrap_blind_pools.get_mut(fb_slot_idx)
                    } else {
                        normal_pool.get_mut(fb_slot_idx)
                    };
                    let Some(slot) = chosen else {
                        continue;
                    };
                    slot
                } else {
                    let pool = self.pools.entry(inst.archetype).or_default();
                    while pool.len() <= fb_slot_idx {
                        match template.build_skinned_slot_with_claptrap_eye(
                            device,
                            queue,
                            Arc::clone(&shared),
                            false,
                        ) {
                            Ok(slot) => pool.push(slot),
                            Err(_) => break,
                        }
                    }
                    let Some(slot) = pool.get_mut(fb_slot_idx) else {
                        continue;
                    };
                    slot
                };

                if slot.skin(queue, encoder, palette, &world_mat).is_err() {
                    continue;
                }
                slot.set_foot_grounding(if inst.matinee_driven {
                    None
                } else {
                    Some(inst.feet_pos_uu[2])
                });
                if let Some((shadow_view, shadow_sampler, shadow_vp, shadow_params)) = shadow_binding
                {
                    slot.set_directional_shadow_map(device, shadow_view, shadow_sampler);
                    slot.set_directional_shadow(shadow_vp, shadow_params);
                } else {
                    slot.set_directional_shadow(Mat4::IDENTITY, [0.0; 4]);
                }
                let (status_tint, fresnel_rim) = status_visual.to_gpu_uniforms();
                slot.set_status_tint(status_tint);
                slot.set_fresnel_rim(fresnel_rim);
                slot.set_story_actor_view(queue, vp, &inst_lighting);

                *used_fallback_slots.entry(inst.archetype).or_insert(0) = fb_slot_idx + 1;
                self.active_draws
                    .push((inst.archetype, fb_slot_idx, use_blind_pool));
            }

            // Collect per-frame un-inked additive optical flares (Claptrap antenna beacon halo +
            // eye bloom) and directional ground contact shadow ellipses for `VfxRenderer`
            // (**UNVERIFIED** host presentation).
            if inst.archetype == StoryActorArchetype::Claptrap {
                if let Some((bone, local)) = template.claptrap_beacon_anchor
                    && let Some(world_tip) = transform_skinned_point(&world_mat, palette, bone, local)
                {
                    self.active_glow_flares.push(crate::vfx::GlowFlareVisual {
                        position: world_tip,
                        radius_uu: CLAPTRAP_ANTENNA_FLARE_RADIUS_UU * effective_scale,
                        color_rgb: CLAPTRAP_ANTENNA_FLARE_COLOR_RGB,
                        alpha: CLAPTRAP_ANTENNA_FLARE_ALPHA,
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
                if !claptrap_eye_hidden
                    && let Some(cone) = build_claptrap_eye_spotlight_cone(
                        template,
                        &world_mat,
                        palette,
                        effective_scale,
                    )
                {
                    self.active_eye_spotlight_cones.push(cone);
                }
            }
            if let Some(shadow) = eval.ground_shadow {
                self.active_ground_shadows.push(shadow);
            }

            // Prepare any active bone-attached rigid 3D hand/socket prop (`Shovel`, `EchoDevice`,
            // `ClaptrapEye`) directly on the evaluated parent bone so `StoryActorLayer::draw` /
            // `draw_with_sm3` renders it automatically while honoring dynamic `bHidden` overrides.
            let any_claptrap_blind = self.claptrap_blinded
                || instances.iter().any(|i| {
                    i.visible
                        && !self.is_actor_hidden_by_override(&i.id)
                        && i.archetype == StoryActorArchetype::Claptrap
                        && (matches!(i.anim_role, StoryAnimRole::BlindIdle | StoryAnimRole::BlindMove)
                            || (i.anim_role == StoryAnimRole::EyeRipVictim
                                && i.anim_time_sec >= KD_EYE_RIP_HOLD_START_SEC))
                });
            let desired_prop = pose_override
                .and_then(|o| o.held_prop)
                .or_else(|| self.held_prop_overrides.get(&inst.id).copied())
                .unwrap_or_else(|| infer_story_actor_held_prop(inst, any_claptrap_blind));
            if desired_prop != StoryHeldPropKind::None
                && !self.is_held_prop_hidden_by_override(desired_prop)
                && let Some(prop_tpl) = template.held_prop(desired_prop)
                && let Some(bone_model) = eval.bone_models.get(prop_tpl.bone_index)
                && let Some(prop_world_mat) =
                    compute_held_prop_world_matrix(&world_mat, bone_model, &prop_tpl.local_in_bone)
            {
                let prop_key = (inst.archetype, desired_prop);
                let prop_slot_idx = *used_prop_slots.get(&prop_key).unwrap_or(&0);
                if prop_slot_idx < MAX_SLOTS_PER_ARCHETYPE {
                    let prop_pool = self.prop_pools.entry(prop_key).or_default();
                    if prop_pool.len() <= prop_slot_idx {
                        match prop_tpl.build_skinned_slot(device, queue, Arc::clone(&shared)) {
                            Ok(new_prop_slot) => prop_pool.push(new_prop_slot),
                            Err(err) => {
                                eprintln!(
                                    "[story_actors] failed to build held prop {:?} for {:?}: {err}",
                                    desired_prop, inst.archetype
                                );
                            }
                        }
                    }
                    if let Some(prop_slot) = prop_pool.get_mut(prop_slot_idx)
                        && prop_slot
                            .skin(queue, encoder, &[Mat4::IDENTITY], &prop_world_mat)
                            .is_ok()
                    {
                        prop_slot.set_foot_grounding(None);
                        if let Some((shadow_view, shadow_sampler, shadow_vp, shadow_params)) =
                            shadow_binding
                        {
                            prop_slot.set_directional_shadow_map(
                                device,
                                shadow_view,
                                shadow_sampler,
                            );
                            prop_slot.set_directional_shadow(shadow_vp, shadow_params);
                        } else {
                            prop_slot.set_directional_shadow(Mat4::IDENTITY, [0.0; 4]);
                        }
                        prop_slot.set_status_tint([0.0; 4]);
                        prop_slot.set_fresnel_rim([0.0; 4]);
                        prop_slot.set_story_actor_view(queue, vp, &inst_lighting);
                        used_prop_slots.insert(prop_key, prop_slot_idx + 1);
                        self.active_prop_draws
                            .push((inst.archetype, desired_prop, prop_slot_idx));
                    }
                }
            }
        }

        // Batch all SM3 skinned actor compute dispatches inside a single GPU compute pass.
        if !pending_sm3_dispatches.is_empty()
            && let Some(sm3_compute) = self.sm3_skin_compute.as_ref()
        {
            let mut cpass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("story actors sm3 skin batch"),
                timestamp_writes: None,
            });
            cpass.set_pipeline(&sm3_compute.compute_pipeline);
            for (arch, sm3_slot_idx) in pending_sm3_dispatches {
                if let (Some(sm3_tpl), Some(slot)) = (
                    self.sm3_templates.get(&arch),
                    self.sm3_pools.get(&arch).and_then(|p| p.get(sm3_slot_idx)),
                ) && sm3_tpl.vertex_count > 0
                {
                    cpass.set_bind_group(0, &slot.compute_group, &[]);
                    cpass.dispatch_workgroups(sm3_tpl.vertex_count.div_ceil(WORKGROUP), 1, 1);
                }
            }
        }

        if let Some(dt) = explicit_dt_sec {
            self.tick_actor_status_visuals(dt);
        }
        self.prune_stale_actor_states();
        self.active_draws.len() + self.active_sm3_draws.len()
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

    /// Additive volumetric forward optic spotlight cones collected from visible unblinded Claptrap
    /// actors during the most recent [`Self::prepare`] or CPU frame evaluation (`0` when
    /// `claptrap_blinded == true`; **UNVERIFIED** host visual presentation).
    pub fn active_eye_spotlight_cones(&self) -> &[EyeSpotlightConeVisual] {
        &self.active_eye_spotlight_cones
    }

    /// Draws every story actor (and its bone-attached 3D held props) prepared during the most
    /// recent [`Self::prepare`] call into the scene render pass (fallback [`SkinnedMesh`] path).
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        for &(archetype, slot_idx, use_blind_pool) in &self.active_draws {
            let slot = if use_blind_pool && archetype == StoryActorArchetype::Claptrap {
                self.claptrap_blind_pools.get(slot_idx)
            } else {
                self.pools.get(&archetype).and_then(|p| p.get(slot_idx))
            };
            if let Some(slot) = slot {
                slot.draw_in(pass);
            }
        }
        for &(archetype, prop_kind, prop_slot_idx) in &self.active_prop_draws {
            if let Some(prop_slot) = self
                .prop_pools
                .get(&(archetype, prop_kind))
                .and_then(|p| p.get(prop_slot_idx))
            {
                prop_slot.draw_in(pass);
            }
        }
    }

    /// Draws all prepared story actors using compiled BL2 `FGPUSkinVertexFactory`
    /// [`Sm3SkinnedRuntime`] shaders for every bound section, partial fallback [`SkinnedMesh`] for
    /// any unbound sections, full fallback [`SkinnedMesh`] for unbound / status-coated / blinded
    /// instances, and all active bone-attached 3D held props (**UNVERIFIED**).
    pub fn draw_with_sm3(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        globals_group: &wgpu::BindGroup,
        sun_active: bool,
    ) {
        for &(archetype, sm3_slot_idx, partial_fb_idx) in &self.active_sm3_draws {
            if let (Some(sm3_tpl), Some(slot)) = (
                self.sm3_templates.get(&archetype),
                self.sm3_pools.get(&archetype).and_then(|p| p.get(sm3_slot_idx)),
            ) {
                for sec in &sm3_tpl.sections {
                    if sec.is_sm3_bound {
                        let _ = sm3_tpl.runtime.draw_section(
                            pass,
                            sec.section_index,
                            globals_group,
                            slot.out_vb.slice(..),
                            sm3_tpl.uv_vb.slice(..),
                            sm3_tpl.index_buf.slice(..),
                            sec.index_range.clone(),
                            sun_active,
                        );
                    }
                }
                if let Some(fb_idx) = partial_fb_idx
                    && let Some(fb_slot) = self
                        .sm3_partial_fallback_pools
                        .get(&archetype)
                        .and_then(|p| p.get(fb_idx))
                {
                    fb_slot.draw_in(pass);
                }
            }
        }
        self.draw(pass);
    }

    /// Updates the light-space view-projection matrix used by [`Self::draw_shadows`] for all
    /// pooled story actors and held props sharing this layer's [`SkinnedSharedPipelines`] and
    /// SM3 skinned shadow-caster pipeline.
    pub fn set_shadow_caster_view_proj(&self, queue: &wgpu::Queue, light_view_proj: &Mat4) {
        if let Some(shared) = self.shared_pipelines.as_ref() {
            shared.set_shadow_caster_view_proj(queue, light_view_proj);
        }
        if let Some(sm3_compute) = self.sm3_skin_compute.as_ref() {
            sm3_compute.set_shadow_caster_view_proj(queue, light_view_proj);
        }
    }

    /// Draws every visible, prepared story actor (both [`Sm3SkinnedRuntime`] and fallback
    /// [`SkinnedMesh`], plus bone-attached 3D held props) into a caller-owned `Depth32Float`
    /// directional sun shadow render pass using the already-skinned `dst` vertex buffers
    /// (**UNVERIFIED** real-time skinned shadow casting).
    pub fn draw_shadows(&self, pass: &mut wgpu::RenderPass<'_>) {
        if let Some(sm3_compute) = self.sm3_skin_compute.as_ref() {
            for &(archetype, sm3_slot_idx, _) in &self.active_sm3_draws {
                if let (Some(sm3_tpl), Some(slot)) = (
                    self.sm3_templates.get(&archetype),
                    self.sm3_pools.get(&archetype).and_then(|p| p.get(sm3_slot_idx)),
                ) {
                    sm3_compute.draw_shadow(
                        pass,
                        &slot.out_vb,
                        &sm3_tpl.index_buf,
                        &sm3_tpl.sections,
                    );
                }
            }
        }
        for &(archetype, slot_idx, use_blind_pool) in &self.active_draws {
            let slot = if use_blind_pool && archetype == StoryActorArchetype::Claptrap {
                self.claptrap_blind_pools.get(slot_idx)
            } else {
                self.pools.get(&archetype).and_then(|p| p.get(slot_idx))
            };
            if let Some(slot) = slot {
                slot.draw_shadow(pass);
            }
        }
        for &(archetype, prop_kind, prop_slot_idx) in &self.active_prop_draws {
            if let Some(prop_slot) = self
                .prop_pools
                .get(&(archetype, prop_kind))
                .and_then(|p| p.get(prop_slot_idx))
            {
                prop_slot.draw_shadow(pass);
            }
        }
    }

    /// Convenience helper that writes `light_view_proj`, opens a depth-only `Depth32Float`
    /// directional shadow render pass on `shadow_depth_view` (`Clear(1.0)` when `clear` is `true`,
    /// otherwise `Load`), and draws every visible prepared story actor and held prop via
    /// [`Self::draw_shadows`].
    pub fn draw_shadows_into(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        shadow_depth_view: &wgpu::TextureView,
        light_view_proj: &Mat4,
        clear: bool,
    ) {
        if self.active_draws.is_empty()
            && self.active_sm3_draws.is_empty()
            && self.active_prop_draws.is_empty()
        {
            return;
        }
        if !light_view_proj.is_finite() {
            return;
        }
        self.set_shadow_caster_view_proj(queue, light_view_proj);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("story actors directional shadow pass"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: shadow_depth_view,
                depth_ops: Some(wgpu::Operations {
                    load: if clear {
                        wgpu::LoadOp::Clear(1.0)
                    } else {
                        wgpu::LoadOp::Load
                    },
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        self.draw_shadows(&mut pass);
    }

    /// Returns `true` when at least one story actor is prepared and ready to draw this frame.
    pub fn has_ready_draws(&self) -> bool {
        !self.active_draws.is_empty() || !self.active_sm3_draws.is_empty()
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

// ---------------------------------------------------------------------------
// Wave 21 #2 — Story NPC Idle Liveliness & Gaze/Gesture Schedule (UNVERIFIED)
// ---------------------------------------------------------------------------

/// Maximum step delta-time (seconds) accepted by [`NpcIdleScheduleController::step`] so frame
/// hitches never skip cooldowns or snap head-turn angles (**UNVERIFIED** host clamp).
pub const MAX_NPC_IDLE_STEP_DT_SEC: f32 = 0.25;

/// Absolute anatomical head-turn yaw ceiling (degrees) matching `SkelControlLookAt` limits so NPC
/// necks never twist backwards (**UNVERIFIED** host constraint).
pub const NPC_IDLE_MAX_HEAD_YAW_DEG_CAP: f32 = 75.0;

/// Absolute anatomical head-turn pitch ceiling (degrees) matching `SkelControlLookAt` limits
/// (**UNVERIFIED** host constraint).
pub const NPC_IDLE_MAX_HEAD_PITCH_DEG_CAP: f32 = 35.0;

/// High-level idle liveliness state for stationary story NPCs in Sanctuary, Liar's Berg, and
/// opening-campaign hubs (**UNVERIFIED** host behavior state machine).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NpcIdleBehaviorState {
    /// Calm ambient breathing idle cycle.
    IdleBreathing,
    /// Attentive head/eye tracking toward a nearby player within engagement distance.
    LookAtNearbyPlayer,
    /// Occasional periodic ambient gesture (shift weight, glance, talk/emote).
    AmbientGesture,
    /// Shopkeeper wave/beckon when the player approaches a vendor counter (Marcus, Zed, Moxxi, Scooter).
    ShopkeeperBeckon,
    /// Workbench/console tinkering cycle when the player is away (Scooter, Tannis, Zed, Claptrap).
    Tinkering,
}

impl NpcIdleBehaviorState {
    /// Maps this idle behavior state to a clean [`StoryAnimRole`] fallback (`select_story_clip`
    /// degrades gracefully to `Idle` when an archetype lacks a `Work` or `Talk` clip; **UNVERIFIED**).
    pub fn recommended_anim_role(self) -> StoryAnimRole {
        match self {
            Self::IdleBreathing | Self::LookAtNearbyPlayer => StoryAnimRole::Idle,
            Self::AmbientGesture | Self::ShopkeeperBeckon => StoryAnimRole::Talk,
            Self::Tinkering => StoryAnimRole::Work,
        }
    }
}

/// Per-archetype tuning profile for [`NpcIdleScheduleController`], respecting `SkelControlLookAt`
/// head yaw/pitch bounds and outer rear-cutoff angles so necks never twist backwards
/// (**UNVERIFIED** host behavior heuristics).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NpcIdleLivelinessProfile {
    pub archetype: StoryActorArchetype,
    /// Distance (uu) within which the NPC notices and looks at a nearby player.
    pub look_at_engage_dist_uu: f32,
    /// Hysteresis distance (uu, `>= look_at_engage_dist_uu`) beyond which look-at disengages.
    pub look_at_disengage_dist_uu: f32,
    /// Distance (uu) within which shopkeepers trigger [`NpcIdleBehaviorState::ShopkeeperBeckon`]
    /// (`0.0` for non-shopkeepers).
    pub beckon_dist_uu: f32,
    /// Whether this NPC enters [`NpcIdleBehaviorState::Tinkering`] when idle without a nearby player.
    pub prefers_tinkering: bool,
    /// Whether this NPC is a vendor/shopkeeper who beckons approaching players.
    pub is_shopkeeper: bool,
    /// Cooldown duration (seconds) between ambient gestures or shopkeeper beckons.
    pub gesture_cooldown_sec: f32,
    /// Active duration (seconds) of an [`NpcIdleBehaviorState::AmbientGesture`] or
    /// [`NpcIdleBehaviorState::ShopkeeperBeckon`].
    pub gesture_duration_sec: f32,
    /// Active duration (seconds) of a [`NpcIdleBehaviorState::Tinkering`] work cycle.
    pub tinker_cycle_sec: f32,
    /// Calm breathing oscillation frequency (Hz).
    pub breathing_hz: f32,
    /// Maximum head-turn yaw (degrees, `0..=75`) respecting `SkelControlLookAt` bounds.
    pub max_head_yaw_deg: f32,
    /// Maximum head-turn pitch (degrees, `0..=35`) respecting `SkelControlLookAt` bounds.
    pub max_head_pitch_deg: f32,
    /// Rear cutoff angle (degrees, matching `SkelControlLookAtSpec::outer_max_angle_deg`): targets
    /// behind this bearing smoothly return the head to neutral instead of twisting backwards.
    pub outer_look_at_cutoff_deg: f32,
    /// Maximum head-turn slew rate (degrees/sec) for smooth gaze tracking.
    pub head_slew_deg_per_sec: f32,
    /// Deterministic per-archetype phase seed so hub NPCs do not gesture in lockstep.
    pub phase_seed: u32,
}

impl NpcIdleLivelinessProfile {
    /// Returns the clean-room idle liveliness & gaze-clamp profile for `archetype`, covering all
    /// 10 named story NPCs (Claptrap, Hammerlock, Marcus, Zed, Moxxi, Scooter, Roland, Lilith,
    /// Tannis, Crazy Earl) plus a safe default for other archetypes (**UNVERIFIED**).
    pub fn for_archetype(archetype: StoryActorArchetype) -> Self {
        match archetype {
            StoryActorArchetype::Claptrap => Self {
                archetype,
                look_at_engage_dist_uu: 520.0,
                look_at_disengage_dist_uu: 620.0,
                beckon_dist_uu: 0.0,
                prefers_tinkering: true,
                is_shopkeeper: false,
                gesture_cooldown_sec: 7.5,
                gesture_duration_sec: 2.8,
                tinker_cycle_sec: 6.0,
                breathing_hz: 0.34,
                max_head_yaw_deg: 38.0,
                max_head_pitch_deg: CLAPTRAP_LOOK_AT_MAX_PITCH_DEG,
                outer_look_at_cutoff_deg: 105.0,
                head_slew_deg_per_sec: 120.0,
                phase_seed: 101,
            },
            StoryActorArchetype::SirHammerlock => Self {
                archetype,
                look_at_engage_dist_uu: 480.0,
                look_at_disengage_dist_uu: 570.0,
                beckon_dist_uu: 0.0,
                prefers_tinkering: false,
                is_shopkeeper: false,
                gesture_cooldown_sec: 11.0,
                gesture_duration_sec: 2.6,
                tinker_cycle_sec: 0.0,
                breathing_hz: 0.25,
                max_head_yaw_deg: 55.0,
                max_head_pitch_deg: 22.0,
                outer_look_at_cutoff_deg: 95.0,
                head_slew_deg_per_sec: 95.0,
                phase_seed: 202,
            },
            StoryActorArchetype::Marcus => Self {
                archetype,
                look_at_engage_dist_uu: 500.0,
                look_at_disengage_dist_uu: 600.0,
                beckon_dist_uu: 380.0,
                prefers_tinkering: false,
                is_shopkeeper: true,
                gesture_cooldown_sec: 9.0,
                gesture_duration_sec: 3.0,
                tinker_cycle_sec: 0.0,
                breathing_hz: 0.27,
                max_head_yaw_deg: 52.0,
                max_head_pitch_deg: 20.0,
                outer_look_at_cutoff_deg: 95.0,
                head_slew_deg_per_sec: 105.0,
                phase_seed: 303,
            },
            StoryActorArchetype::DrZed => Self {
                archetype,
                look_at_engage_dist_uu: 480.0,
                look_at_disengage_dist_uu: 580.0,
                beckon_dist_uu: 340.0,
                prefers_tinkering: true,
                is_shopkeeper: true,
                gesture_cooldown_sec: 10.0,
                gesture_duration_sec: 2.8,
                tinker_cycle_sec: 7.5,
                breathing_hz: 0.28,
                max_head_yaw_deg: 54.0,
                max_head_pitch_deg: 22.0,
                outer_look_at_cutoff_deg: 95.0,
                head_slew_deg_per_sec: 100.0,
                phase_seed: 404,
            },
            StoryActorArchetype::Moxxi => Self {
                archetype,
                look_at_engage_dist_uu: 520.0,
                look_at_disengage_dist_uu: 620.0,
                beckon_dist_uu: 400.0,
                prefers_tinkering: false,
                is_shopkeeper: true,
                gesture_cooldown_sec: 8.5,
                gesture_duration_sec: 3.2,
                tinker_cycle_sec: 0.0,
                breathing_hz: 0.26,
                max_head_yaw_deg: 58.0,
                max_head_pitch_deg: 24.0,
                outer_look_at_cutoff_deg: 100.0,
                head_slew_deg_per_sec: 90.0,
                phase_seed: 505,
            },
            StoryActorArchetype::Scooter => Self {
                archetype,
                look_at_engage_dist_uu: 500.0,
                look_at_disengage_dist_uu: 600.0,
                beckon_dist_uu: 360.0,
                prefers_tinkering: true,
                is_shopkeeper: true,
                gesture_cooldown_sec: 8.0,
                gesture_duration_sec: 2.9,
                tinker_cycle_sec: 8.0,
                breathing_hz: 0.31,
                max_head_yaw_deg: 56.0,
                max_head_pitch_deg: 24.0,
                outer_look_at_cutoff_deg: 98.0,
                head_slew_deg_per_sec: 115.0,
                phase_seed: 606,
            },
            StoryActorArchetype::Roland => Self {
                archetype,
                look_at_engage_dist_uu: 520.0,
                look_at_disengage_dist_uu: 620.0,
                beckon_dist_uu: 0.0,
                prefers_tinkering: false,
                is_shopkeeper: false,
                gesture_cooldown_sec: 12.0,
                gesture_duration_sec: 2.5,
                tinker_cycle_sec: 0.0,
                breathing_hz: 0.24,
                max_head_yaw_deg: 50.0,
                max_head_pitch_deg: 20.0,
                outer_look_at_cutoff_deg: 95.0,
                head_slew_deg_per_sec: 95.0,
                phase_seed: 707,
            },
            StoryActorArchetype::Lilith => Self {
                archetype,
                look_at_engage_dist_uu: 500.0,
                look_at_disengage_dist_uu: 600.0,
                beckon_dist_uu: 0.0,
                prefers_tinkering: false,
                is_shopkeeper: false,
                gesture_cooldown_sec: 9.5,
                gesture_duration_sec: 2.7,
                tinker_cycle_sec: 0.0,
                breathing_hz: 0.28,
                max_head_yaw_deg: 58.0,
                max_head_pitch_deg: 24.0,
                outer_look_at_cutoff_deg: 100.0,
                head_slew_deg_per_sec: 105.0,
                phase_seed: 808,
            },
            StoryActorArchetype::Tannis => Self {
                archetype,
                look_at_engage_dist_uu: 420.0,
                look_at_disengage_dist_uu: 510.0,
                beckon_dist_uu: 0.0,
                prefers_tinkering: true,
                is_shopkeeper: false,
                gesture_cooldown_sec: 10.5,
                gesture_duration_sec: 2.6,
                tinker_cycle_sec: 9.0,
                breathing_hz: 0.29,
                max_head_yaw_deg: 48.0,
                max_head_pitch_deg: 22.0,
                outer_look_at_cutoff_deg: 92.0,
                head_slew_deg_per_sec: 100.0,
                phase_seed: 909,
            },
            StoryActorArchetype::CrazyEarl => Self {
                archetype,
                look_at_engage_dist_uu: 320.0,
                look_at_disengage_dist_uu: 390.0,
                beckon_dist_uu: 0.0,
                prefers_tinkering: false,
                is_shopkeeper: false,
                gesture_cooldown_sec: 13.0,
                gesture_duration_sec: 2.2,
                tinker_cycle_sec: 0.0,
                breathing_hz: 0.30,
                // Matches `default_look_at_controls_for_skeleton`: Crazy Earl sits behind his door
                // slit with zero skeletal neck twist.
                max_head_yaw_deg: 0.0,
                max_head_pitch_deg: 0.0,
                outer_look_at_cutoff_deg: 85.0,
                head_slew_deg_per_sec: 60.0,
                phase_seed: 1010,
            },
            other => Self {
                archetype: other,
                look_at_engage_dist_uu: 440.0,
                look_at_disengage_dist_uu: 520.0,
                beckon_dist_uu: 0.0,
                prefers_tinkering: false,
                is_shopkeeper: false,
                gesture_cooldown_sec: 12.0,
                gesture_duration_sec: 2.4,
                tinker_cycle_sec: 0.0,
                breathing_hz: 0.26,
                max_head_yaw_deg: 50.0,
                max_head_pitch_deg: 20.0,
                outer_look_at_cutoff_deg: 95.0,
                head_slew_deg_per_sec: 90.0,
                phase_seed: 1111,
            },
        }
    }

    /// Returns a strictly finite, bounded copy of this profile (preserving anatomical neck-clamp
    /// ceilings and hysteresis ordering).
    pub fn sanitized(self) -> Self {
        let def = Self::for_archetype(self.archetype);
        let finite_or = |v: f32, fallback: f32| if v.is_finite() { v } else { fallback };
        let engage = finite_or(self.look_at_engage_dist_uu, def.look_at_engage_dist_uu)
            .clamp(50.0, 2000.0);
        let disengage = finite_or(self.look_at_disengage_dist_uu, def.look_at_disengage_dist_uu)
            .clamp(engage, 2400.0);
        let beckon = if self.is_shopkeeper { finite_or(self.beckon_dist_uu, def.beckon_dist_uu).clamp(0.0, engage) } else { 0.0 };
        Self {
            archetype: self.archetype,
            look_at_engage_dist_uu: engage,
            look_at_disengage_dist_uu: disengage,
            beckon_dist_uu: beckon,
            prefers_tinkering: self.prefers_tinkering,
            is_shopkeeper: self.is_shopkeeper,
            gesture_cooldown_sec: finite_or(self.gesture_cooldown_sec, def.gesture_cooldown_sec)
                .clamp(1.0, 60.0),
            gesture_duration_sec: finite_or(self.gesture_duration_sec, def.gesture_duration_sec)
                .clamp(0.4, 15.0),
            tinker_cycle_sec: if self.prefers_tinkering { finite_or(self.tinker_cycle_sec, 6.0).clamp(1.0, 45.0) } else { 0.0 },
            breathing_hz: finite_or(self.breathing_hz, def.breathing_hz).clamp(0.05, 1.5),
            max_head_yaw_deg: finite_or(self.max_head_yaw_deg, def.max_head_yaw_deg)
                .clamp(0.0, NPC_IDLE_MAX_HEAD_YAW_DEG_CAP),
            max_head_pitch_deg: finite_or(self.max_head_pitch_deg, def.max_head_pitch_deg)
                .clamp(0.0, NPC_IDLE_MAX_HEAD_PITCH_DEG_CAP),
            outer_look_at_cutoff_deg: finite_or(
                self.outer_look_at_cutoff_deg,
                def.outer_look_at_cutoff_deg,
            )
            .clamp(45.0, 125.0),
            head_slew_deg_per_sec: finite_or(
                self.head_slew_deg_per_sec,
                def.head_slew_deg_per_sec,
            )
            .clamp(10.0, 360.0),
            phase_seed: self.phase_seed,
        }
    }
}

/// Evaluated clamped head-turn gaze angles for an idle story NPC (**UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct NpcIdleGazeAngles {
    /// Clamped local head yaw (degrees, within `[-max_head_yaw_deg, +max_head_yaw_deg]`).
    pub yaw_deg: f32,
    /// Clamped local head pitch (degrees, within `[-max_head_pitch_deg, +max_head_pitch_deg]`).
    pub pitch_deg: f32,
    /// Smooth look-at blend weight in `[0.0, 1.0]`.
    pub weight_01: f32,
    /// `true` when the player is behind the NPC beyond `outer_look_at_cutoff_deg` (causing head
    /// gaze to return safely to neutral so the neck never twists backwards).
    pub target_behind_actor: bool,
}

/// Computes deterministic, `SkelControlLookAt`-bounded head gaze angles from `actor_pos_uu`
/// (facing `actor_yaw_rad`) toward `target_pos_uu` (**UNVERIFIED** host helper).
///
/// Targets behind `profile.outer_look_at_cutoff_deg` or non-finite inputs cleanly return neutral
/// `(0.0, 0.0)` with `weight_01 == 0.0` so necks never twist backwards.
pub fn compute_clamped_head_gaze(
    actor_pos_uu: [f32; 3],
    actor_yaw_rad: f32,
    target_pos_uu: [f32; 3],
    profile: &NpcIdleLivelinessProfile,
) -> NpcIdleGazeAngles {
    let p = profile.sanitized();
    if !actor_pos_uu.iter().all(|v| v.is_finite())
        || !target_pos_uu.iter().all(|v| v.is_finite())
        || !actor_yaw_rad.is_finite()
    {
        return NpcIdleGazeAngles::default();
    }
    let dx = f64::from(target_pos_uu[0]) - f64::from(actor_pos_uu[0]);
    let dy = f64::from(target_pos_uu[1]) - f64::from(actor_pos_uu[1]);
    let dz = f64::from(target_pos_uu[2]) - f64::from(actor_pos_uu[2]);
    let horiz = sqrt_f64(dx * dx + dy * dy);
    if !horiz.is_finite() || horiz < 1.0 {
        return NpcIdleGazeAngles::default();
    }

    let target_yaw = atan2_f64(dy, dx);
    let mut rel_yaw = (target_yaw - f64::from(actor_yaw_rad)).rem_euclid(std::f64::consts::TAU);
    if rel_yaw > std::f64::consts::PI {
        rel_yaw -= std::f64::consts::TAU;
    }
    let rel_yaw_deg = rel_yaw.to_degrees() as f32;
    if !rel_yaw_deg.is_finite() || rel_yaw_deg.abs() > p.outer_look_at_cutoff_deg {
        return NpcIdleGazeAngles {
            yaw_deg: 0.0,
            pitch_deg: 0.0,
            weight_01: 0.0,
            target_behind_actor: true,
        };
    }

    if p.max_head_yaw_deg <= 0.0 && p.max_head_pitch_deg <= 0.0 {
        return NpcIdleGazeAngles {
            yaw_deg: 0.0,
            pitch_deg: 0.0,
            weight_01: 0.0,
            target_behind_actor: false,
        };
    }

    let rel_pitch_deg = atan2_f64(dz, horiz).to_degrees() as f32;
    let clamped_yaw = rel_yaw_deg.clamp(-p.max_head_yaw_deg, p.max_head_yaw_deg);
    let clamped_pitch = if rel_pitch_deg.is_finite() { rel_pitch_deg.clamp(-p.max_head_pitch_deg, p.max_head_pitch_deg) } else { 0.0 };

    NpcIdleGazeAngles {
        yaw_deg: clamped_yaw,
        pitch_deg: clamped_pitch,
        weight_01: 1.0,
        target_behind_actor: false,
    }
}

/// Deterministic, finite-guarded idle liveliness & gaze/gesture schedule controller for a story
/// NPC (**UNVERIFIED** host behavior controller).
#[derive(Debug, Clone, PartialEq)]
pub struct NpcIdleScheduleController {
    profile: NpcIdleLivelinessProfile,
    state: NpcIdleBehaviorState,
    state_elapsed_sec: f32,
    gesture_cooldown_rem_sec: f32,
    total_elapsed_sec: f32,
    gaze: NpcIdleGazeAngles,
    breathing_phase_01: f32,
    transition_count: u64,
}

impl NpcIdleScheduleController {
    /// Creates a new controller initialized with the canonical [`NpcIdleLivelinessProfile`] for
    /// `archetype`.
    pub fn new(archetype: StoryActorArchetype) -> Self {
        Self::with_profile(NpcIdleLivelinessProfile::for_archetype(archetype))
    }

    /// Creates a new controller using a custom sanitized [`NpcIdleLivelinessProfile`].
    pub fn with_profile(profile: NpcIdleLivelinessProfile) -> Self {
        let p = profile.sanitized();
        // Deterministic initial cooldown staggered by `phase_seed` so hub NPCs never gesture in lockstep.
        let stagger = ((p.phase_seed % 7) as f32) / 10.0;
        let initial_cooldown = (p.gesture_cooldown_sec * (0.35 + stagger)).clamp(0.5, p.gesture_cooldown_sec);
        let initial_state = if p.prefers_tinkering {
            NpcIdleBehaviorState::Tinkering
        } else {
            NpcIdleBehaviorState::IdleBreathing
        };
        Self {
            profile: p,
            state: initial_state,
            state_elapsed_sec: 0.0,
            gesture_cooldown_rem_sec: initial_cooldown,
            total_elapsed_sec: 0.0,
            gaze: NpcIdleGazeAngles::default(),
            breathing_phase_01: 0.5,
            transition_count: 0,
        }
    }

    pub fn state(&self) -> NpcIdleBehaviorState {
        self.state
    }

    pub fn profile(&self) -> &NpcIdleLivelinessProfile {
        &self.profile
    }

    pub fn gaze(&self) -> NpcIdleGazeAngles {
        self.gaze
    }

    pub fn breathing_phase_01(&self) -> f32 {
        self.breathing_phase_01
    }

    pub fn gesture_cooldown_remaining_sec(&self) -> f32 {
        self.gesture_cooldown_rem_sec
    }

    pub fn transition_count(&self) -> u64 {
        self.transition_count
    }

    fn set_state(&mut self, next: NpcIdleBehaviorState) {
        if self.state != next {
            self.state = next;
            self.state_elapsed_sec = 0.0;
            self.transition_count = self.transition_count.saturating_add(1);
        }
    }

    /// Advances the NPC idle behavior state machine and slews clamped head gaze by `dt_sec`
    /// (**UNVERIFIED** host schedule).
    ///
    /// Strictly NaN/Inf/zero-dt safe: non-finite or `<= 0.0` `dt_sec` leaves state intact and
    /// guarantees finite outputs; non-finite player positions are treated as absent.
    pub fn step(
        &mut self,
        dt_sec: f32,
        actor_pos_uu: [f32; 3],
        actor_yaw_rad: f32,
        player_pos_uu: Option<[f32; 3]>,
    ) -> NpcIdleBehaviorState {
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return self.state;
        }
        let dt = dt_sec.min(MAX_NPC_IDLE_STEP_DT_SEC);
        self.total_elapsed_sec = (self.total_elapsed_sec + dt).rem_euclid(86_400.0);
        self.state_elapsed_sec += dt;
        self.gesture_cooldown_rem_sec = (self.gesture_cooldown_rem_sec - dt).max(0.0);

        let breath_wave = sin_f64(
            f64::from(self.total_elapsed_sec)
                * std::f64::consts::TAU
                * f64::from(self.profile.breathing_hz),
        );
        self.breathing_phase_01 = ((0.5 + 0.5 * breath_wave) as f32).clamp(0.0, 1.0);

        let actor_valid = actor_pos_uu.iter().all(|v| v.is_finite()) && actor_yaw_rad.is_finite();
        let valid_player = if actor_valid {
            player_pos_uu.filter(|p| p.iter().all(|v| v.is_finite()))
        } else {
            None
        };

        let (player_dist_uu, desired_gaze) = if let Some(p_pos) = valid_player {
            let d = dist_3d_f64(actor_pos_uu, p_pos) as f32;
            let raw_gaze = compute_clamped_head_gaze(actor_pos_uu, actor_yaw_rad, p_pos, &self.profile);
            (if d.is_finite() { Some(d) } else { None }, raw_gaze)
        } else {
            (None, NpcIdleGazeAngles::default())
        };

        let was_looking = matches!(
            self.state,
            NpcIdleBehaviorState::LookAtNearbyPlayer | NpcIdleBehaviorState::ShopkeeperBeckon
        );
        let look_threshold = if was_looking {
            self.profile.look_at_disengage_dist_uu
        } else {
            self.profile.look_at_engage_dist_uu
        };
        let player_in_look_range = player_dist_uu.is_some_and(|d| d <= look_threshold);
        let player_in_beckon_range = self.profile.is_shopkeeper
            && self.profile.beckon_dist_uu > 0.0
            && !desired_gaze.target_behind_actor
            && player_dist_uu.is_some_and(|d| d <= self.profile.beckon_dist_uu);

        // State machine transitions.
        match self.state {
            NpcIdleBehaviorState::ShopkeeperBeckon => {
                if self.state_elapsed_sec >= self.profile.gesture_duration_sec || !player_in_look_range
                {
                    self.gesture_cooldown_rem_sec = self.profile.gesture_cooldown_sec;
                    if player_in_look_range {
                        self.set_state(NpcIdleBehaviorState::LookAtNearbyPlayer);
                    } else if self.profile.prefers_tinkering {
                        self.set_state(NpcIdleBehaviorState::Tinkering);
                    } else {
                        self.set_state(NpcIdleBehaviorState::IdleBreathing);
                    }
                }
            }
            NpcIdleBehaviorState::AmbientGesture => {
                if player_in_beckon_range && self.gesture_cooldown_rem_sec <= 0.0 {
                    self.set_state(NpcIdleBehaviorState::ShopkeeperBeckon);
                } else if self.state_elapsed_sec >= self.profile.gesture_duration_sec {
                    self.gesture_cooldown_rem_sec = self.profile.gesture_cooldown_sec;
                    if player_in_look_range {
                        self.set_state(NpcIdleBehaviorState::LookAtNearbyPlayer);
                    } else if self.profile.prefers_tinkering {
                        self.set_state(NpcIdleBehaviorState::Tinkering);
                    } else {
                        self.set_state(NpcIdleBehaviorState::IdleBreathing);
                    }
                }
            }
            NpcIdleBehaviorState::LookAtNearbyPlayer => {
                if !player_in_look_range {
                    if self.profile.prefers_tinkering {
                        self.set_state(NpcIdleBehaviorState::Tinkering);
                    } else {
                        self.set_state(NpcIdleBehaviorState::IdleBreathing);
                    }
                } else if player_in_beckon_range && self.gesture_cooldown_rem_sec <= 0.0 {
                    self.set_state(NpcIdleBehaviorState::ShopkeeperBeckon);
                } else if !self.profile.is_shopkeeper && self.gesture_cooldown_rem_sec <= 0.0 {
                    self.set_state(NpcIdleBehaviorState::AmbientGesture);
                }
            }
            NpcIdleBehaviorState::Tinkering => {
                if player_in_beckon_range && self.gesture_cooldown_rem_sec <= 0.0 {
                    self.set_state(NpcIdleBehaviorState::ShopkeeperBeckon);
                } else if player_in_look_range {
                    self.set_state(NpcIdleBehaviorState::LookAtNearbyPlayer);
                } else if self.profile.tinker_cycle_sec > 0.0
                    && self.state_elapsed_sec >= self.profile.tinker_cycle_sec
                {
                    if self.gesture_cooldown_rem_sec <= 0.0 {
                        self.set_state(NpcIdleBehaviorState::AmbientGesture);
                    } else {
                        self.set_state(NpcIdleBehaviorState::IdleBreathing);
                    }
                }
            }
            NpcIdleBehaviorState::IdleBreathing => {
                if player_in_beckon_range && self.gesture_cooldown_rem_sec <= 0.0 {
                    self.set_state(NpcIdleBehaviorState::ShopkeeperBeckon);
                } else if player_in_look_range {
                    self.set_state(NpcIdleBehaviorState::LookAtNearbyPlayer);
                } else if self.gesture_cooldown_rem_sec <= 0.0 {
                    self.set_state(NpcIdleBehaviorState::AmbientGesture);
                } else if self.profile.prefers_tinkering
                    && self.state_elapsed_sec >= (self.profile.gesture_cooldown_sec * 0.45).max(1.5)
                {
                    self.set_state(NpcIdleBehaviorState::Tinkering);
                }
            }
        }

        // Smoothly slew head-turn yaw/pitch and look-at weight within anatomical bounds.
        let active_target = if player_in_look_range && !desired_gaze.target_behind_actor {
            desired_gaze
        } else {
            NpcIdleGazeAngles {
                yaw_deg: 0.0,
                pitch_deg: 0.0,
                weight_01: 0.0,
                target_behind_actor: desired_gaze.target_behind_actor,
            }
        };
        let max_step = self.profile.head_slew_deg_per_sec * dt;
        let slew = |cur: f32, tgt: f32, step: f32| -> f32 {
            let delta = tgt - cur;
            if !delta.is_finite() { return 0.0; }
            if delta.abs() <= step { tgt } else { cur + delta.signum() * step }
        };
        let next_yaw = slew(self.gaze.yaw_deg, active_target.yaw_deg, max_step)
            .clamp(-self.profile.max_head_yaw_deg, self.profile.max_head_yaw_deg);
        let next_pitch = slew(self.gaze.pitch_deg, active_target.pitch_deg, max_step)
            .clamp(-self.profile.max_head_pitch_deg, self.profile.max_head_pitch_deg);
        let weight_rate = 3.5 * dt;
        let next_weight = slew(self.gaze.weight_01, active_target.weight_01, weight_rate)
            .clamp(0.0, 1.0);

        self.gaze = NpcIdleGazeAngles {
            yaw_deg: next_yaw,
            pitch_deg: next_pitch,
            weight_01: next_weight,
            target_behind_actor: active_target.target_behind_actor,
        };

        self.state
    }

    /// Applies the controller's recommended idle/work/talk animation role to a stationary
    /// [`StoryActorDrawInstance`] without overriding locomotion or combat roles (**UNVERIFIED**).
    pub fn apply_to_draw_instance(&self, inst: &mut StoryActorDrawInstance) {
        if matches!(
            inst.anim_role,
            StoryAnimRole::Idle | StoryAnimRole::Work | StoryAnimRole::Talk
        ) {
            inst.anim_role = self.state.recommended_anim_role();
        }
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
            radius_uu: CLAPTRAP_ANTENNA_FLARE_RADIUS_UU,
            color_rgb: CLAPTRAP_ANTENNA_FLARE_COLOR_RGB,
            alpha: CLAPTRAP_ANTENNA_FLARE_ALPHA,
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
            tight_y180_px > 0 && tight_y180_px * 2 <= loop8_y180_px && tight_y220_px <= 24,
            "iris flare must stay much tighter than Loop 8's uniform bright disc: tight(180/200/220)=({tight_y180_px}/{tight_y200_px}/{tight_y220_px}) vs loop8_180={loop8_y180_px}"
        );
        assert!(
            (12..=120).contains(&hd_y200_px) && hd_y220_px <= 36,
            "at 1280x720-equivalent scale, boosted iris Y>200 must stay crisp inside the bezel: got 180/200/220=({hd_y180_px}/{hd_y200_px}/{hd_y220_px})"
        );
        assert!(
            beacon_y >= 180.0 && (8..=220).contains(&beacon_hot_px),
            "Claptrap antenna beacon must stay a crisp bright pinpoint (not an oversized orb): RGB={beacon_px:?} Y={beacon_y} hot200={beacon_hot_px}"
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
                StoryActorArchetype::BanditBruiser,
                StoryActorArchetype::BanditMidget,
                StoryActorArchetype::BigBertha,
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
                StoryActorArchetype::CorporalReiss,
                StoryActorArchetype::SkagPup,
                StoryActorArchetype::BullymongMonglet,
                StoryActorArchetype::BullymongAdult,
                StoryActorArchetype::BanditPsycho,
                StoryActorArchetype::BanditMarauder,
                StoryActorArchetype::BanditBruiser,
                StoryActorArchetype::BanditMidget,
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
                [250.0, (i as f32 - 15.0) * 10.0, 0.0],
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
                [320.0, (i as f32 - 15.0) * 10.0, 0.0],
                -0.25,
            ));
        }
        for i in 0..30 {
            instances.push(StoryActorDrawInstance::new(
                format!("marauder_{i}"),
                StoryActorArchetype::BanditMarauder,
                [380.0, (i as f32 - 15.0) * 10.0, 0.0],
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

        // Frustum-culling test: behind-camera and far-off-axis ambient actors skip pose/skinning/draw.
        let culled_instances = [
            StoryActorDrawInstance::new("behind_cam", StoryActorArchetype::BanditMarauder, [-350.0, 0.0, 0.0], 0.0),
            StoryActorDrawInstance::new("far_left", StoryActorArchetype::BanditPsycho, [250.0, 2000.0, 0.0], 0.0),
        ];
        let mut encoder3 = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("story_c2_frustum_cull"),
        });
        let culled_prepared = layer.prepare(
            &device,
            &queue,
            &mut encoder3,
            format,
            &vp,
            &lighting,
            &culled_instances,
        );
        assert_eq!(
            culled_prepared, 0,
            "behind-camera and far-side story actors must be frustum-culled"
        );
        queue.submit([encoder3.finish()]);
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
                asset.held_props.clone(),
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
        // Slot 2: antenna beacon (radiant HDR emerald-green emissive well above bloom threshold,
        // G >> R and G >> B, zero comic ink).
        assert_eq!(specs[2].base.emissive_color, CLAPTRAP_ANTENNA_EMISSIVE);
        assert_eq!(CLAPTRAP_ANTENNA_BEACON_EMISSIVE, [0.22, 6.20, 1.15]);
        assert_eq!(CLAPTRAP_ANTENNA_EMISSIVE, CLAPTRAP_ANTENNA_BEACON_EMISSIVE);
        assert!(
            CLAPTRAP_ANTENNA_BEACON_EMISSIVE[1] > 4.0
                && CLAPTRAP_ANTENNA_BEACON_EMISSIVE[1] > CLAPTRAP_ANTENNA_BEACON_EMISSIVE[2] * 3.0
                && CLAPTRAP_ANTENNA_BEACON_EMISSIVE[1] > CLAPTRAP_ANTENNA_BEACON_EMISSIVE[0] * 10.0
        );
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
            Vec::new(),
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

    #[test]
    fn sanctuary_crowd_spawns_cover_all_10_named_npcs_and_patrol_crowd_deterministically() {
        // 1. Empty discovered anchors emit zero spawns (never invent hardcoded Sanctuary coords).
        let empty = CookedSanctuaryAnchors::default();
        assert!(build_sanctuary_crowd_spawns(&empty).is_empty());
        assert!(spawn_sanctuary_hub_actors(&empty, 0.0).is_empty());
        assert_eq!(SANCTUARY_NAMED_NPCS.len(), 10);
        for spec in SANCTUARY_NAMED_NPCS {
            assert!(
                spec.archetype.is_named_story_npc(),
                "{:?} must be a named story NPC",
                spec.archetype
            );
        }

        // 2. Synthetic Sanctuary anchors (100% invented coordinates, zero game data).
        let mk_pose = |slot: usize| {
            CookedAnchorPose::new([(slot as f32) * 100.0, 0.0, 10.0], (slot as f32) * 0.1)
        };
        let mut anchors = CookedSanctuaryAnchors::default();
        anchors.marcus = Some(mk_pose(1));
        anchors.claptrap = Some(mk_pose(2));
        anchors.scooter = Some(mk_pose(3));
        anchors.zed = Some(mk_pose(4));
        anchors.moxxi = Some(mk_pose(5));
        anchors.roland = Some(mk_pose(6));
        anchors.lilith = Some(mk_pose(7));
        anchors.tannis = Some(mk_pose(8));
        anchors.crazy_earl = Some(mk_pose(9));
        anchors.hammerlock = Some(mk_pose(10));
        anchors.firing_range_anchor = Some(mk_pose(11));
        let loop_rect = |ox: f32, oy: f32, span: f32| -> Vec<[f32; 3]> {
            vec![[ox, oy, 10.0], [ox + span, oy, 10.0], [ox + span, oy + span, 10.0], [ox, oy + span, 10.0]]
        };
        let mut loop0 = vec![[200.0, 40.0, 10.0], [f32::NAN, 0.0, 0.0]];
        loop0.extend(loop_rect(200.0, 40.0, 400.0));
        anchors.patrol_loops = vec![loop0, loop_rect(-500.0, 200.0, 400.0)];

        let spawns_a = build_sanctuary_crowd_spawns(&anchors);
        let spawns_b = build_sanctuary_crowd_spawns(&anchors);
        assert_eq!(spawns_a, spawns_b, "Sanctuary crowd generation must be deterministic");
        assert!(spawns_a.len() <= MAX_STORY_ACTOR_INSTANCES);

        // First 10 spawns must match SANCTUARY_NAMED_NPCS in canonical deterministic order.
        for (i, spec) in SANCTUARY_NAMED_NPCS.iter().enumerate() {
            assert_eq!(spawns_a[i].id, spec.id);
            assert_eq!(spawns_a[i].archetype, spec.archetype);
            let expected_pose = sanctuary_anchor_for_archetype(&anchors, spec.archetype)
                .expect("anchored pose");
            assert_eq!(spawns_a[i].feet_pos_uu, expected_pose.location_uu);
        }

        // Claptrap must claim Loop 0 (nearest to [200, 0, 10]) and patrol it.
        let claptrap = &spawns_a[1];
        assert_eq!(claptrap.id, "claptrap");
        assert!(claptrap.is_patrolling());
        assert_eq!(claptrap.anim_role, StoryAnimRole::Move);
        assert_eq!(claptrap.patrol_waypoints_uu.len(), 4);
        assert!((claptrap.patrol_speed_uu_per_sec - SANCTUARY_AMBIENT_PATROL_SPEED_UU_PER_SEC).abs() < 1e-6);

        // Index 10 is the optional Firing Range TargetDummy.
        assert_eq!(spawns_a[10].id, "target_dummy");
        assert_eq!(spawns_a[10].archetype, StoryActorArchetype::TargetDummy);
        assert_eq!(spawns_a[10].feet_pos_uu, [1100.0, 0.0, 10.0]);

        // Ambient crowd after TargetDummy includes ResistanceFighter + CitizenMale + CitizenFemale.
        let ambient = &spawns_a[11..];
        assert!(
            ambient.len() >= 3,
            "expected at least 3 ambient patrol actors across 2 loops, got {}",
            ambient.len()
        );
        assert!(ambient.iter().any(|s| s.archetype == StoryActorArchetype::ResistanceFighter));
        assert!(ambient.iter().any(|s| s.archetype == StoryActorArchetype::CitizenMale));
        assert!(ambient.iter().any(|s| s.archetype == StoryActorArchetype::CitizenFemale));
        for walker in ambient {
            assert!(walker.is_patrolling());
            assert_eq!(walker.anim_role, StoryAnimRole::Move);
            assert!(walker.yaw_rad.is_finite());
        }

        // Verify unique IDs and non-overlapping initial XY positions.
        let mut ids = BTreeSet::new();
        for (i, s) in spawns_a.iter().enumerate() {
            assert!(ids.insert(s.id.clone()), "duplicate actor ID: {}", s.id);
            for other in &spawns_a[i + 1..] {
                let d = dist_xy_f64(
                    [s.feet_pos_uu[0], s.feet_pos_uu[1]],
                    [other.feet_pos_uu[0], other.feet_pos_uu[1]],
                );
                assert!(
                    d >= SANCTUARY_SPAWN_DEDUP_RADIUS_UU - 1e-3,
                    "overlapping Sanctuary spawns {} and {}: dist={d:?}",
                    s.id,
                    other.id
                );
            }
        }

        // Verify config toggle omits TargetDummy cleanly.
        let no_dummy = build_sanctuary_crowd_spawns_with_config(
            &anchors,
            SanctuaryCrowdConfig {
                include_target_dummy: false,
                ..SanctuaryCrowdConfig::default()
            },
        );
        assert!(!no_dummy.iter().any(|s| s.archetype == StoryActorArchetype::TargetDummy));

        // Verify spawn_sanctuary_hub_actors moves patrolling actors over time while stationary NPCs stay put.
        let frame0 = spawn_sanctuary_hub_actors(&anchors, 0.0);
        let frame2 = spawn_sanctuary_hub_actors(&anchors, 2.0);
        assert_eq!(frame0.len(), spawns_a.len());
        assert_eq!(frame2.len(), spawns_a.len());
        assert_eq!(frame0[0].feet_pos_uu, frame2[0].feet_pos_uu, "stationary Marcus stays anchored");
        let moved_guard = dist_xy_f64(
            [frame0[11].feet_pos_uu[0], frame0[11].feet_pos_uu[1]],
            [frame2[11].feet_pos_uu[0], frame2[11].feet_pos_uu[1]],
        );
        assert!(
            (moved_guard - 2.0 * SANCTUARY_AMBIENT_PATROL_SPEED_UU_PER_SEC).abs() < 2.0,
            "patrol walker should move ~189 uu in 2.0 s, got {moved_guard:?}"
        );
    }

    #[test]
    fn crossfade_blends_smoothly_over_0_18s_shortest_arc_and_skips_cinematic_cuts() {
        assert!((CROSSFADE_DURATION_SEC - 0.18).abs() < 1e-6);

        // 1. Direct shortest-hemisphere quaternion SLERP check with negated target quaternion.
        let half_90 = std::f64::consts::FRAC_PI_4;
        let q_id = [0.0, 0.0, 0.0, 1.0];
        let q_90_neg = [0.0, 0.0, -sin_f64(half_90), -cos_f64(half_90)];
        let q_mid = slerp_quat_shortest(q_id, q_90_neg, 0.5).expect("midway slerp");
        let half_45 = std::f64::consts::FRAC_PI_8;
        let expected_mid = [0.0, 0.0, sin_f64(half_45), cos_f64(half_45)];
        // Shortest arc must hit +45 deg around Z (not the 315 deg long arc).
        let dot_mid = quat_dot(q_mid, expected_mid).abs();
        assert!(
            dot_mid > 0.9999,
            "shortest-hemisphere SLERP at alpha=0.5 must land at 45 deg, got {q_mid:?} (dot={dot_mid:?})"
        );

        // 2. End-to-end StoryActorLayer cross-fade over 0.18 s on a synthetic 2-bone character.
        let mesh = SkeletalMesh::new(
            vec![
                Bone::new("Root", None, BoneTransform::IDENTITY),
                Bone::new("Upper", Some(0), BoneTransform::IDENTITY),
            ],
            vec![
                SkinVertex::new([-10.0, 0.0, 0.0], [0.0, 0.0], 0, vec![Influence::new(0, 1.0)]),
                SkinVertex::new([10.0, 0.0, 0.0], [1.0, 0.0], 1, vec![Influence::new(0, 1.0)]),
                SkinVertex::new([10.0, 0.0, 40.0], [0.5, 1.0], 2, vec![Influence::new(1, 1.0)]),
            ],
            vec![0, 1, 2],
            vec![SkinSection::new(0, 0, 1)],
            vec!["SynthCrossfadeMat".to_string()],
        );
        let q_idle = [0.0f32, 0.0, 0.0, 1.0];
        let q_move_neg = [0.0f32, 0.0, -(sin_f64(half_90) as f32), -(cos_f64(half_90) as f32)];
        let mk_const_clip = |name: &str, rot: [f32; 4], z_off: f32| -> BoundClip {
            let upper = BoneTransform::new(rot, [0.0, 0.0, z_off]);
            BoundClip::new(
                name,
                30.0,
                2,
                vec![
                    Some(vec![BoneTransform::IDENTITY, BoneTransform::IDENTITY]),
                    Some(vec![upper, upper]),
                ],
            )
        };
        let mut clips = DetMap::new();
        clips.insert(StoryAnimRole::Idle, mk_const_clip("SynthIdle", q_idle, 10.0));
        clips.insert(StoryAnimRole::Move, mk_const_clip("SynthMove", q_move_neg, 30.0));
        clips.insert(StoryAnimRole::EyeRip, mk_const_clip("SynthEyeRip", q_idle, 80.0));
        let tmpl = StoryActorTemplate::from_parts(
            StoryActorArchetype::Marcus, mesh, None, Vec::new(), clips, 0.0,
        )
        .expect("template builds");

        let mut layer = StoryActorLayer::new();
        layer.templates.insert(StoryActorArchetype::Marcus, tmpl);

        let eval_upper = |layer: &mut StoryActorLayer, inst: &StoryActorDrawInstance, dt: Option<f32>| -> [f32; 4] {
            let out = layer.evaluate_cpu_frame_for_test([0.0, 0.0, 1.0], &[inst.clone()], dt, |_, _| None);
            out[0].1[1].apply([10.0, 0.0, 0.0, 1.0])
        };

        // Frame 0: initial Idle pose -> bone 1 translation z = 10, rot = 0 deg -> point [10, 0, 10].
        let mut inst = StoryActorDrawInstance::new("marcus", StoryActorArchetype::Marcus, [0.0; 3], 0.0);
        inst.anim_role = StoryAnimRole::Idle;
        inst.anim_time_sec = 0.0;
        let p_idle = eval_upper(&mut layer, &inst, Some(0.0));
        assert!((p_idle[0] - 10.0).abs() < 1e-3 && p_idle[1].abs() < 1e-3 && (p_idle[2] - 10.0).abs() < 1e-3);
        assert_eq!(layer.actor_crossfade_alpha("marcus"), None);

        // Frame 1: switch to Move at t=0.0 -> matches old Idle pose cleanly.
        inst.anim_role = StoryAnimRole::Move;
        inst.anim_time_sec = 0.0;
        let p_t0 = eval_upper(&mut layer, &inst, Some(0.0));
        assert!(
            (p_t0[0] - 10.0).abs() < 1e-3 && p_t0[1].abs() < 1e-3 && (p_t0[2] - 10.0).abs() < 1e-3,
            "cross-fade at t=0 must match old pose, got {p_t0:?}"
        );
        assert_eq!(layer.actor_crossfade_alpha("marcus"), Some(0.0));

        // Frame 2: advance by dt=0.09 (half of 0.18 s) -> z = 20, 45 deg around Z via shortest path!
        inst.anim_time_sec = 0.09;
        let p_mid = eval_upper(&mut layer, &inst, Some(0.09));
        let exp_xy = (10.0 * cos_f64(std::f64::consts::FRAC_PI_4)) as f32;
        assert!(
            (p_mid[0] - exp_xy).abs() < 1e-2
                && (p_mid[1] - exp_xy).abs() < 1e-2
                && (p_mid[2] - 20.0).abs() < 1e-2,
            "cross-fade at t=0.09 must blend midway along shortest arc, got {p_mid:?}"
        );
        assert!(
            layer.actor_crossfade_alpha("marcus").is_some_and(|a| (a - 0.5).abs() < 1e-3),
            "expected alpha ~0.5, got {:?}",
            layer.actor_crossfade_alpha("marcus")
        );

        // Frame 3: advance by another dt=0.09 (t=0.18) -> exact new Move pose ([0, 10, 30]), blend clears.
        inst.anim_time_sec = 0.18;
        let p_end = eval_upper(&mut layer, &inst, Some(0.09));
        assert!(
            p_end[0].abs() < 1e-2
                && (p_end[1] - 10.0).abs() < 1e-2
                && (p_end[2] - 30.0).abs() < 1e-2,
            "cross-fade at t>=0.18 must match new pose, got {p_end:?}"
        );
        assert_eq!(layer.actor_crossfade_alpha("marcus"), None);

        // Frame 4: explicit cinematic cut (`EyeRip`) must skip cross-fade immediately on t=0.
        inst.anim_role = StoryAnimRole::EyeRip;
        inst.anim_time_sec = 0.0;
        let p_cut = eval_upper(&mut layer, &inst, Some(0.0));
        assert!(
            (p_cut[2] - 80.0).abs() < 1e-2,
            "cinematic cut EyeRip must skip blend immediately, got {p_cut:?}"
        );
        assert_eq!(layer.actor_crossfade_alpha("marcus"), None);

        // Frame 5: inferred dt mode (`dt = None`) + teleport (> 250 uu) skips blend cleanly.
        inst.anim_role = StoryAnimRole::Idle;
        inst.anim_time_sec = 0.0;
        let _ = eval_upper(&mut layer, &inst, None);
        inst.feet_pos_uu = [400.0, 0.0, 0.0];
        inst.anim_role = StoryAnimRole::Move;
        inst.anim_time_sec = 0.0;
        let p_tp = eval_upper(&mut layer, &inst, None);
        assert!(
            (p_tp[2] - 30.0).abs() < 1e-2,
            "teleport > 250 uu must skip cross-fade, got {p_tp:?}"
        );
        assert_eq!(layer.actor_crossfade_alpha("marcus"), None);
    }

    #[test]
    fn claptrap_wheel_spin_accumulates_proportionally_and_stays_stable_when_stationary() {
        // 1. Wheel bone matcher picks `Bone_Wheel` and ignores `Bone_WheelFulcrum`.
        let axis_root_q = [0.5f32, -0.5, 0.5, -0.5];
        // Under Bone_ROOT=[0.5,-0.5,0.5,-0.5], local -Y maps to model +Z.
        // Place wheel hub at model [0, 0, 14] -> local [0, -14, 0].
        let claptrap_mesh = SkeletalMesh::new(
            vec![
                Bone::new("Bone_ROOT", None, BoneTransform::new(axis_root_q, [0.0, 0.0, 0.0])),
                Bone::new("Bone_WheelFulcrum", Some(0), BoneTransform::IDENTITY),
                Bone::new(
                    "Bone_Chassis",
                    Some(1),
                    BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, -50.0, 0.0]),
                ),
                Bone::new(
                    "Bone_Wheel",
                    Some(1),
                    BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, -14.0, 0.0]),
                ),
            ],
            vec![
                SkinVertex::new([-10.0, 0.0, 0.0], [0.0, 0.0], 0, vec![Influence::new(3, 1.0)]),
                SkinVertex::new([10.0, 0.0, 0.0], [1.0, 0.0], 1, vec![Influence::new(3, 1.0)]),
                SkinVertex::new([0.0, 0.0, 28.0], [0.5, 1.0], 2, vec![Influence::new(3, 1.0)]),
                SkinVertex::new([0.0, 0.0, 80.0], [0.5, 1.0], 3, vec![Influence::new(2, 1.0)]),
            ],
            vec![0, 1, 2],
            vec![SkinSection::new(0, 0, 1)],
            vec!["Mati_ClapTrapBody".to_string()],
        );
        let skel = Skeleton::new(&claptrap_mesh).expect("valid synthetic Claptrap skeleton");
        assert_eq!(
            locate_claptrap_wheel_bone(&skel),
            Some(3),
            "must select Bone_Wheel (idx 3), never Bone_WheelFulcrum (idx 1)"
        );

        // 2. Unit checks for wheel roll angle math.
        assert_eq!(claptrap_wheel_delta_angle_rad([0.0, 0.0], [0.0, 0.0], 0.0, 1.0, 0.1), 0.0);
        // 4 uu/s <= 5 uu/s minimum speed -> zero spin.
        assert_eq!(claptrap_wheel_delta_angle_rad([0.0, 0.0], [0.4, 0.0], 0.0, 1.0, 0.1), 0.0);
        // 28 uu forward in 0.2 s (140 uu/s) with R=14 uu -> +2.0 rad.
        let fwd_rad = claptrap_wheel_delta_angle_rad([0.0, 0.0], [28.0, 0.0], 0.0, 1.0, 0.2);
        assert!((fwd_rad - 2.0).abs() < 1e-6, "expected +2.0 rad, got {fwd_rad:?}");
        // 14 uu backward -> -1.0 rad.
        let rev_rad = claptrap_wheel_delta_angle_rad([14.0, 0.0], [0.0, 0.0], 0.0, 1.0, 0.1);
        assert!((rev_rad - (-1.0)).abs() < 1e-6, "expected -1.0 rad, got {rev_rad:?}");
        // Teleport > 250 uu -> zero spin.
        assert_eq!(claptrap_wheel_delta_angle_rad([0.0, 0.0], [300.0, 0.0], 0.0, 1.0, 0.1), 0.0);

        // 3. Full StoryActorLayer evaluation: rolling forward 1/4 turn rotates top of wheel
        //    from [0, 0, 28] to [+14, 0, 14] while chassis bone stays completely fixed.
        let tmpl = StoryActorTemplate::from_parts(
            StoryActorArchetype::Claptrap,
            claptrap_mesh,
            None,
            Vec::new(),
            DetMap::new(),
            0.0,
        )
        .expect("Claptrap template builds");
        assert_eq!(tmpl.claptrap_wheel_bone, Some(3));

        let mut layer = StoryActorLayer::new();
        layer.templates.insert(StoryActorArchetype::Claptrap, tmpl);

        let mut inst = StoryActorDrawInstance::new("claptrap", StoryActorArchetype::Claptrap, [0.0, 0.0, 0.0], 0.0);
        // Frame 0: initial stationary frame.
        let r0 = layer.evaluate_cpu_frame_for_test([0.0, 0.0, 1.0], &[inst.clone()], Some(0.1), |_, _| None);
        assert_eq!(layer.actor_wheel_angle_rad("claptrap"), Some(0.0));
        let top0 = r0[0].1[3].apply([0.0, 0.0, 28.0, 1.0]);
        assert!((top0[0]).abs() < 1e-3 && (top0[2] - 28.0).abs() < 1e-3);

        // Frame 1: roll forward by R * pi/2 (~21.991 uu) in 0.2 s -> +pi/2 rad quarter-turn!
        let quarter_turn_dist = (f64::from(CLAPTRAP_WHEEL_RADIUS_UU) * std::f64::consts::FRAC_PI_2) as f32;
        inst.feet_pos_uu = [quarter_turn_dist, 0.0, 0.0];
        inst.anim_role = StoryAnimRole::Move;
        let r1 = layer.evaluate_cpu_frame_for_test([0.0, 0.0, 1.0], &[inst.clone()], Some(0.2), |_, _| None);
        let angle1 = layer.actor_wheel_angle_rad("claptrap").expect("tracked angle");
        assert!(
            (angle1 - std::f64::consts::FRAC_PI_2).abs() < 1e-4,
            "expected quarter-turn pi/2 rad, got {angle1:?}"
        );
        // Top of tire [0, 0, 28] (14 uu above hub [0, 0, 14]) rotates +90 deg forward to [+14, 0, 14]!
        let top1 = r1[0].1[3].apply([0.0, 0.0, 28.0, 1.0]);
        assert!(
            (top1[0] - 14.0).abs() < 1e-2 && top1[1].abs() < 1e-2 && (top1[2] - 14.0).abs() < 1e-2,
            "quarter-turn forward wheel roll must place top tire vertex at [+14, 0, 14], got {top1:?}"
        );
        // Chassis vertex [0, 0, 80] on Bone_Chassis (idx 2) must remain completely stationary!
        let chassis1 = r1[0].1[2].apply([0.0, 0.0, 80.0, 1.0]);
        assert!(
            chassis1[0].abs() < 1e-2 && chassis1[1].abs() < 1e-2 && (chassis1[2] - 80.0).abs() < 1e-2,
            "wheel spin must not rotate Claptrap's chassis, got {chassis1:?}"
        );

        // Frame 2: stationary -> wheel angle holds steady without drifting.
        let _ = layer.evaluate_cpu_frame_for_test([0.0, 0.0, 1.0], &[inst], Some(0.2), |_, _| None);
        let angle2 = layer.actor_wheel_angle_rad("claptrap").expect("tracked angle");
        assert!(
            (angle2 - angle1).abs() < 1e-9,
            "stationary Claptrap wheel must stay stable: before={angle1:?} after={angle2:?}"
        );
    }

    #[test]
    fn contact_shadows_track_matinee_xy_ground_floor_z_and_fade_with_height() {
        // 1. Direct projection & height attenuation check.
        let half_xy = [16.0f32, 12.0];
        let actor_xy = [100.0f32, 50.0];
        let sun_up = [0.0f32, 0.0, 1.0];
        let project_h = |h: f32| {
            project_actor_ground_shadow(half_xy, 60.0, actor_xy, 20.0, h, 0.0, 1.0, sun_up)
        };
        let grounded = project_h(0.0).expect("grounded shadow");
        assert!((grounded.center[0] - 100.0).abs() < 1e-4);
        assert!((grounded.center[1] - 50.0).abs() < 1e-4);
        assert!((grounded.center[2] - 23.5).abs() < 1e-4);
        assert!((grounded.opacity - SHADOW_BASE_OPACITY).abs() < 1e-6);

        let mid_air = project_h(80.0).expect("mid-air shadow");
        let high_air = project_h(160.0).expect("high-air shadow");
        assert!((mid_air.center[2] - 23.5).abs() < 1e-4, "shadow must stay pinned to floor Z");
        assert!((high_air.center[2] - 23.5).abs() < 1e-4, "shadow must stay pinned to floor Z");
        assert!(
            grounded.opacity > mid_air.opacity && mid_air.opacity > high_air.opacity && high_air.opacity > 0.0,
            "shadow opacity must soften with altitude: grounded={:?} mid={:?} high={:?}",
            grounded.opacity,
            mid_air.opacity,
            high_air.opacity
        );
        assert!(
            mid_air.radius_major_uu > grounded.radius_major_uu
                && high_air.radius_major_uu > mid_air.radius_major_uu,
            "penumbra radius must soften/widen with altitude"
        );
        // Above SHADOW_MAX_HEIGHT_UU -> fades completely out.
        assert!(project_h(SHADOW_MAX_HEIGHT_UU).is_none());

        // 2. End-to-end StoryActorLayer Matinee override test (InterpData_11 scenario:
        //    grounded Claptrap -> lifted during EyeRipVictim + newly spawned airborne KD prop -> KD lands).
        let mk_mesh = || {
            let inf = vec![Influence::new(0, 1.0)];
            SkeletalMesh::new(
                vec![Bone::new("Root", None, BoneTransform::IDENTITY)],
                vec![
                    SkinVertex::new([-15.0, -15.0, 0.0], [0.0, 0.0], 0, inf.clone()),
                    SkinVertex::new([15.0, 15.0, 0.0], [1.0, 0.0], 1, inf.clone()),
                    SkinVertex::new([0.0, 0.0, 80.0], [0.5, 1.0], 2, inf),
                ],
                vec![0, 1, 2],
                vec![SkinSection::new(0, 0, 1)],
                vec!["SynthShadowMat".to_string()],
            )
        };
        let mut layer = StoryActorLayer::new();
        for arch in [StoryActorArchetype::Claptrap, StoryActorArchetype::BossKnuckleDragger] {
            let tpl = StoryActorTemplate::from_parts(arch, mk_mesh(), None, Vec::new(), DetMap::new(), 0.0).unwrap();
            layer.templates.insert(arch, tpl);
        }

        let floor_z = 100.0f32;
        let dt_step = Some(0.05f32);

        // Frame 0: Claptrap grounded on shelter floor Z=100.
        let ct_ground = StoryActorDrawInstance::new("claptrap", StoryActorArchetype::Claptrap, [200.0, 50.0, floor_z], 0.0);
        let f0 = layer.evaluate_cpu_frame_for_test(sun_up, &[ct_ground], dt_step, |_, _| None);
        let sh0 = f0[0].2.expect("grounded Claptrap emits shadow");
        assert!((sh0.center[0] - 200.0).abs() < 1e-3);
        assert!((sh0.center[1] - 50.0).abs() < 1e-3);
        assert!((sh0.center[2] - (floor_z + 3.5)).abs() < 1e-3);
        assert!((sh0.opacity - SHADOW_BASE_OPACITY).abs() < 1e-6);

        // Frame 1: EyeRip Matinee override! Claptrap lifted +80 uu at live XY [230, 75], and
        // Knuckle Dragger leaps +160 uu above the shelter floor at live XY [260, 90].
        let mut ct_matinee = StoryActorDrawInstance::new("claptrap", StoryActorArchetype::Claptrap, [230.0, 75.0, floor_z + 80.0], 0.0);
        ct_matinee.anim_role = StoryAnimRole::EyeRipVictim;
        ct_matinee.matinee_driven = true;

        let mut kd_matinee = StoryActorDrawInstance::new(
            "eye_rip_knuckle_dragger_prop", StoryActorArchetype::BossKnuckleDragger, [260.0, 90.0, floor_z + 160.0], 0.0,
        );
        kd_matinee.anim_role = StoryAnimRole::EyeRip;
        kd_matinee.matinee_driven = true;

        let f1 = layer.evaluate_cpu_frame_for_test(sun_up, &[ct_matinee.clone(), kd_matinee.clone()], dt_step, |_, _| None);
        assert_eq!(layer.active_ground_shadows().len(), 2, "both Matinee actors must emit shadows");
        let sh_ct = f1.iter().find(|r| r.0 == "claptrap").unwrap().2.expect("Claptrap Matinee shadow");
        let sh_kd = f1.iter().find(|r| r.0 == "eye_rip_knuckle_dragger_prop").unwrap().2.expect("KD Matinee shadow");
        // Live XY tracking during Matinee override:
        assert!((sh_ct.center[0] - 230.0).abs() < 1e-3 && (sh_ct.center[1] - 75.0).abs() < 1e-3);
        assert!((sh_kd.center[0] - 260.0).abs() < 1e-3 && (sh_kd.center[1] - 90.0).abs() < 1e-3);
        // Floor Z grounding (NOT floating mid-air at 183.5 or 263.5!):
        assert!((sh_ct.center[2] - (floor_z + 3.5)).abs() < 1e-3);
        assert!((sh_kd.center[2] - (floor_z + 3.5)).abs() < 1e-3);
        // Height attenuation: grounded (0.55) > Claptrap (+80) > KD (+160) > 0:
        assert!(SHADOW_BASE_OPACITY > sh_ct.opacity && sh_ct.opacity > sh_kd.opacity && sh_kd.opacity > 0.0);

        // Frame 2: KD lands at live XY [245, 80, floor_z] -> shadow tightens back to full opacity.
        kd_matinee.feet_pos_uu = [245.0, 80.0, floor_z];
        let f2 = layer.evaluate_cpu_frame_for_test(sun_up, &[ct_matinee, kd_matinee.clone()], dt_step, |_, _| None);
        let sh_kd_landed = f2.iter().find(|r| r.0 == "eye_rip_knuckle_dragger_prop").unwrap().2.expect("landed KD Matinee shadow");
        assert!((sh_kd_landed.center[0] - 245.0).abs() < 1e-3 && (sh_kd_landed.center[1] - 80.0).abs() < 1e-3);
        assert!((sh_kd_landed.center[2] - (floor_z + 3.5)).abs() < 1e-3);
        assert!((sh_kd_landed.opacity - SHADOW_BASE_OPACITY).abs() < 1e-6);

        // Explicit floor-Z override via `set_actor_ground_z` projects cleanly onto custom floor Z.
        layer.set_actor_ground_z("eye_rip_knuckle_dragger_prop", 40.0);
        let f3 = layer.evaluate_cpu_frame_for_test(sun_up, &[kd_matinee], dt_step, |_, _| None);
        let sh_override = f3[0].2.expect("explicit floor-Z override shadow");
        assert!((sh_override.center[2] - 43.5).abs() < 1e-3);
        assert!(sh_override.opacity < SHADOW_BASE_OPACITY);
        layer.clear_actor_ground_z_overrides();
    }

    #[test]
    fn story_anim_playback_clamps_hit_react_and_title_card_and_blind_idle_rejects_dance_fallback() {
        for clamped in [
            StoryAnimRole::Death,
            StoryAnimRole::HitReact,
            StoryAnimRole::TitleCard,
            StoryAnimRole::EyeRip,
            StoryAnimRole::EyeRipVictim,
            StoryAnimRole::IntroDig,
            StoryAnimRole::IntroSpeech,
            StoryAnimRole::DoorEnter,
        ] {
            assert_eq!(
                story_anim_playback(clamped, 6.1),
                (f64::from(6.1f32), Wrap::Clamp),
                "{clamped:?} must clamp at its final frame"
            );
            assert_eq!(story_anim_playback(clamped, f32::NAN), (0.0, Wrap::Clamp));
        }
        for looping in [
            StoryAnimRole::Idle,
            StoryAnimRole::Move,
            StoryAnimRole::BlindIdle,
            StoryAnimRole::BlindMove,
        ] {
            assert_eq!(
                story_anim_playback(looping, 1.25),
                (1.25, Wrap::Loop),
                "{looping:?} must loop"
            );
        }

        // BlindIdle must refuse any dance clip even if one were injected into Idle/BlindIdle.
        let mut clips = DetMap::new();
        clips.insert(
            StoryAnimRole::Idle,
            BoundClip::new("idle_dance_var1", 30.0, 2, vec![None]),
        );
        clips.insert(
            StoryAnimRole::Talk,
            BoundClip::new("Talk_Loop", 30.0, 2, vec![None]),
        );
        let picked = select_story_clip(&clips, StoryAnimRole::BlindIdle)
            .expect("BlindIdle must skip dance Idle and fall back to non-dance clip");
        assert_eq!(picked.name, "Talk_Loop");

        // Refined creature ground_offset above a hanging bind bone must clamp foot clearance >= 0.
        let id = [0.0, 0.0, 0.0, 1.0];
        let mesh = SkeletalMesh::new(
            vec![
                Bone::new("Root", None, BoneTransform::new(id, [0.0; 3])),
                Bone::new("HangingFinger", Some(0), BoneTransform::new(id, [0.0, 0.0, -25.0])),
            ],
            vec![
                SkinVertex::new([0.0, 0.0, -34.0], [0.0, 0.0], 0, vec![Influence::new(1, 1.0)]),
                SkinVertex::new([10.0, 0.0, 0.0], [1.0, 0.0], 1, vec![Influence::new(0, 1.0)]),
                SkinVertex::new([0.0, 10.0, 150.0], [0.5, 1.0], 2, vec![Influence::new(0, 1.0)]),
            ],
            vec![0, 1, 2],
            vec![SkinSection::new(0, 0, 1)],
            vec!["SynthCreatureMat".to_string()],
        );
        let tmpl = StoryActorTemplate::from_parts(
            StoryActorArchetype::BossKnuckleDragger,
            mesh,
            None,
            Vec::new(),
            DetMap::new(),
            -13.5,
        )
        .expect("template with refined ground_offset");
        assert!(
            tmpl.foot_clearance_below_lowest_bone_uu >= 0.0,
            "foot clearance must never go negative when bind bone hangs below refined ground_offset"
        );
    }

    #[test]
    #[ignore = "requires local BL2 install; verifies KD Shot_1 upright skinned pose & Claptrap BlindIdle/IntroDig through StoryActorLayer"]
    fn real_install_story_actor_layer_kd_shot1_and_claptrap_grounding_invariants() {
        let root = std::env::var_os("OW_BL2_ROOT")
            .or_else(|| std::env::var_os("OPENWILLOW_BL2"))
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
            });
        let cooked = ow_core::install::cooked_folder(&root)
            .ok()
            .flatten()
            .expect("BL2 CookedPCConsole required");

        let cast = load_story_cast_for_map(
            &cooked,
            "Glacial_P",
            &[
                StoryActorArchetype::BossKnuckleDragger,
                StoryActorArchetype::Claptrap,
            ],
        );
        let mut layer = StoryActorLayer::new();
        layer.ingest_loaded_cast(cast);

        let kd_tmpl = layer
            .templates
            .get(&StoryActorArchetype::BossKnuckleDragger)
            .expect("KD template");
        let skel = &kd_tmpl.skeleton;
        let find_b = |name: &str| -> usize {
            skel.names
                .iter()
                .position(|n| n.eq_ignore_ascii_case(name))
                .unwrap_or_else(|| panic!("missing KD bone {name}"))
        };
        let b_hips = find_b("Hips");
        let b_spine2 = find_b("Spine2");
        let b_head = find_b("Head");
        let b_lfoot = find_b("LFoot");
        let b_rfoot = find_b("RFoot");
        let bind_pose = skel.bind_pose();
        let bind_spine_up_local = {
            let r = bind_pose.model[b_spine2].rows;
            // Column 2 of R^T is row 2 of R: local vector mapping to mesh +Z in bind pose.
            [r[2][0], r[2][1], r[2][2]]
        };
        let floor_z = 200.0f32;
        let sun = [0.4, 0.3, 0.85];

        // 1. Evaluate KD boss title-card across normalized progress 0.0..=1.0 (t = 5.70..6.10 s).
        for &progress in &[0.0f32, 0.043, 0.086, 0.5, 1.0] {
            let t = crate::overlay::boss_title_pose_time(progress);
            let mut inst = StoryActorDrawInstance::new(
                "knuckle_dragger",
                StoryActorArchetype::BossKnuckleDragger,
                [0.0, 0.0, floor_z],
                0.0,
            );
            inst.anim_role = StoryAnimRole::TitleCard;
            inst.anim_time_sec = t;
            let eval = evaluate_actor_frame_cpu(
                kd_tmpl,
                &inst,
                None,
                None,
                &mut layer.actor_states,
                &[],
                Some(floor_z),
                Some(0.016),
                sun,
                1,
            )
            .expect("evaluate KD TitleCard");
            let clip = select_story_clip(&kd_tmpl.clips, StoryAnimRole::TitleCard).expect("Shot_1");
            let (ts, wrap) = story_anim_playback(StoryAnimRole::TitleCard, t);
            assert_eq!(wrap, Wrap::Clamp);
            let pose = skel.sample(clip, ts, wrap).expect("sample Shot_1");
            let head_z = pose.model[b_head].translation[2];
            let spine_z = pose.model[b_spine2].translation[2];
            let hips_z = pose.model[b_hips].translation[2];
            let foot_z = pose.model[b_lfoot].translation[2].min(pose.model[b_rfoot].translation[2]);
            let r = pose.model[b_spine2].rows;
            let spine_up_z = r[2][0] * bind_spine_up_local[0]
                + r[2][1] * bind_spine_up_local[1]
                + r[2][2] * bind_spine_up_local[2];
            assert!(
                head_z > spine_z && spine_z > hips_z && hips_z > 50.0,
                "StoryActorLayer KD TitleCard progress={progress:?} t={t:?} must stay upright: head={head_z:?} spine={spine_z:?} hips={hips_z:?}"
            );
            assert!(
                spine_up_z > 0.4,
                "StoryActorLayer KD TitleCard progress={progress:?} must have positive torso upZ, got {spine_up_z:?}"
            );
            if progress >= 0.086 {
                assert!(
                    hips_z > foot_z,
                    "KD TitleCard hold pose must have Hips > Feet, got hips={hips_z:?} foot={foot_z:?}"
                );
                // Verify world-skinned vertices land above ground (no subterranean burial!).
                let pts = crate::anim::skin::skin(&kd_tmpl.mesh, &skin_matrices(skel, &pose))
                    .expect("skin KD TitleCard");
                let mut world_min_z = f32::INFINITY;
                let mut world_max_z = f32::NEG_INFINITY;
                for p in &pts {
                    let wp = eval.world_mat.apply([p[0], p[1], p[2], 1.0]);
                    world_min_z = world_min_z.min(wp[2]);
                    world_max_z = world_max_z.max(wp[2]);
                }
                assert!(
                    world_min_z >= floor_z - 25.0 && world_min_z <= floor_z + 40.0,
                    "KD TitleCard hold skinned min_z must sit near floor_z={floor_z:?}, got {world_min_z:?}..{world_max_z:?}"
                );
                assert!(
                    world_max_z - world_min_z > 250.0,
                    "KD TitleCard hold silhouette must stand full boss height, got span {:?}",
                    world_max_z - world_min_z
                );
            }
        }

        // 2. Evaluate KD combat Idle grounding: skinned feet/knuckles flush on floor_z (no +30 uu float!).
        let mut kd_idle = StoryActorDrawInstance::new(
            "knuckle_dragger_combat",
            StoryActorArchetype::BossKnuckleDragger,
            [0.0, 0.0, floor_z],
            0.0,
        );
        kd_idle.anim_role = StoryAnimRole::Idle;
        kd_idle.anim_time_sec = 0.5;
        let idle_eval = evaluate_actor_frame_cpu(
            kd_tmpl,
            &kd_idle,
            None,
            None,
            &mut layer.actor_states,
            &[],
            Some(floor_z),
            Some(0.016),
            sun,
            2,
        )
        .expect("evaluate KD Idle");
        let idle_clip = select_story_clip(&kd_tmpl.clips, StoryAnimRole::Idle).expect("Idle");
        let idle_pose = skel.sample(idle_clip, 0.5, Wrap::Loop).expect("sample Idle");
        let idle_pts = crate::anim::skin::skin(&kd_tmpl.mesh, &skin_matrices(skel, &idle_pose))
            .expect("skin KD Idle");
        let idle_world_min_z = idle_pts
            .iter()
            .map(|p| idle_eval.world_mat.apply([p[0], p[1], p[2], 1.0])[2])
            .fold(f32::INFINITY, f32::min);
        assert!(
            (idle_world_min_z - floor_z).abs() <= 10.0,
            "KD combat Idle lowest vertex must land flush on floor_z={floor_z:?}, got {idle_world_min_z:?}"
        );

        // 3. Evaluate Claptrap BlindIdle & IntroDig: wheel bone present, upright, calm non-dance clip.
        let ct_tmpl = layer
            .templates
            .get(&StoryActorArchetype::Claptrap)
            .expect("Claptrap template");
        assert!(
            ct_tmpl.claptrap_wheel_bone.is_some(),
            "Claptrap template must locate Bone_Wheel_Roll"
        );
        let blind_clip = select_story_clip(&ct_tmpl.clips, StoryAnimRole::BlindIdle)
            .expect("Claptrap BlindIdle clip");
        assert!(
            !blind_clip.name.to_ascii_lowercase().contains("dance"),
            "Claptrap BlindIdle must never dance, got {:?}",
            blind_clip.name
        );
        let blind_pose = ct_tmpl
            .skeleton
            .sample(blind_clip, 0.5, Wrap::Loop)
            .expect("sample BlindIdle");
        let blind_pts = crate::anim::skin::skin(
            &ct_tmpl.mesh,
            &skin_matrices(&ct_tmpl.skeleton, &blind_pose),
        )
        .expect("skin Claptrap BlindIdle");
        let mut ct_min_z = f32::INFINITY;
        let mut ct_max_z = f32::NEG_INFINITY;
        for p in &blind_pts {
            ct_min_z = ct_min_z.min(p[2]);
            ct_max_z = ct_max_z.max(p[2]);
        }
        assert!(
            ct_min_z >= -5.0 && ct_min_z <= 5.0 && ct_max_z >= 145.0,
            "Claptrap BlindIdle must stand upright grounded on wheel, got Z={ct_min_z:?}..{ct_max_z:?}"
        );

        // 4. Verify cooked held prop alignment (Shovel, EchoDevice, ClaptrapEye) grips parent hand bone.
        let assert_prop_aligned = |label: &str, tpl: &StoryActorTemplate, role: StoryAnimRole, t: f32, kind: StoryHeldPropKind| {
            let prop = tpl.held_prop(kind).unwrap_or_else(|| panic!("missing prop {label}"));
            let clip = select_story_clip(&tpl.clips, role).unwrap_or_else(|| panic!("missing clip {label}"));
            let (ts, wrap) = story_anim_playback(role, t);
            let pose = tpl.skeleton.sample(clip, ts, wrap).expect("sample prop clip");
            let bone_m = pose.model[prop.bone_index];
            let prop_m = prop.local_in_bone.then(&bone_m);
            let mut min_dist_to_bone = f64::INFINITY;
            for v in &prop.mesh.vertices {
                let p = prop_m.to_engine().apply([v.position[0], v.position[1], v.position[2], 1.0]);
                let dx = f64::from(p[0]) - bone_m.translation[0];
                let dy = f64::from(p[1]) - bone_m.translation[1];
                let dz = f64::from(p[2]) - bone_m.translation[2];
                min_dist_to_bone = min_dist_to_bone.min(sqrt_f64(dx * dx + dy * dy + dz * dz));
            }
            assert!(
                min_dist_to_bone <= 15.0,
                "{label} must sit gripped at parent bone {} (min_dist_to_bone={min_dist_to_bone:?} uu)",
                tpl.skeleton.names[prop.bone_index]
            );
        };
        assert_prop_aligned("Shovel@t0", ct_tmpl, StoryAnimRole::IntroDig, 0.0, StoryHeldPropKind::Shovel);
        assert_prop_aligned("Shovel@t10", ct_tmpl, StoryAnimRole::IntroDig, 10.0, StoryHeldPropKind::Shovel);
        assert_prop_aligned("Echo@t13.5", ct_tmpl, StoryAnimRole::IntroSpeech, 13.5, StoryHeldPropKind::EchoDevice);
        assert_prop_aligned("Eye@t8.5", kd_tmpl, StoryAnimRole::EyeRip, 8.5, StoryHeldPropKind::ClaptrapEye);
    }

    #[test]
    fn held_prop_bone_socket_transform_composes_and_infers_lifecycle_cleanly() {
        // 1. Verify exact component -> socket -> bone -> actor world matrix composition.
        let bone_model = Affine {
            rows: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            translation: [10.0, 20.0, 30.0],
        };
        let prop_local = Affine {
            rows: [[0.5, 0.0, 0.0], [0.0, 0.5, 0.0], [0.0, 0.0, 0.5]],
            translation: [4.0, -2.0, 6.0],
        };
        let actor_world = story_actor_world_matrix([100.0, 200.0, 50.0], 0.0, 1.0, 0.0)
            .expect("actor world mat");
        let prop_world = compute_held_prop_world_matrix(&actor_world, &bone_model, &prop_local)
            .expect("prop world mat");
        // Origin of prop lands at actor(100,200,50) + bone(10,20,30) + local(4,-2,6) = (114,218,86).
        let origin = prop_world.apply([0.0, 0.0, 0.0, 1.0]);
        assert!((origin[0] - 114.0).abs() < 1e-4, "got {origin:?}");
        assert!((origin[1] - 218.0).abs() < 1e-4, "got {origin:?}");
        assert!((origin[2] - 86.0).abs() < 1e-4, "got {origin:?}");
        // Point (2,0,0) in prop local space scales by 0.5 -> +1 along X -> (115, 218, 86).
        let tip = prop_world.apply([2.0, 0.0, 0.0, 1.0]);
        assert!((tip[0] - 115.0).abs() < 1e-4, "got {tip:?}");
        assert!((tip[1] - 218.0).abs() < 1e-4, "got {tip:?}");
        assert!((tip[2] - 86.0).abs() < 1e-4, "got {tip:?}");

        // Non-finite inputs must be rejected strictly.
        let bad_bone = Affine {
            rows: bone_model.rows,
            translation: [f64::NAN, 0.0, 0.0],
        };
        assert!(compute_held_prop_world_matrix(&actor_world, &bad_bone, &prop_local).is_none());

        // 2. Verify automatic prop inference lifecycle for Claptrap & Knuckle Dragger.
        let mut ct = StoryActorDrawInstance::new(
            "claptrap",
            StoryActorArchetype::Claptrap,
            [0.0; 3],
            0.0,
        );
        ct.anim_role = StoryAnimRole::IntroDig;
        ct.anim_time_sec = 5.0;
        assert_eq!(infer_story_actor_held_prop(&ct, false), StoryHeldPropKind::Shovel);
        ct.anim_time_sec = CLAPTRAP_SHOVEL_DETACH_SEC;
        assert_eq!(infer_story_actor_held_prop(&ct, false), StoryHeldPropKind::None);

        ct.anim_role = StoryAnimRole::IntroSpeech;
        ct.anim_time_sec = 6.0;
        assert_eq!(infer_story_actor_held_prop(&ct, false), StoryHeldPropKind::None);
        ct.anim_time_sec = 13.5;
        assert_eq!(
            infer_story_actor_held_prop(&ct, false),
            StoryHeldPropKind::EchoDevice
        );
        ct.anim_time_sec = CLAPTRAP_ECHO_HANDOVER_DETACH_SEC;
        assert_eq!(infer_story_actor_held_prop(&ct, false), StoryHeldPropKind::None);

        let mut kd = StoryActorDrawInstance::new(
            "eye_rip_knuckle_dragger_prop",
            StoryActorArchetype::BossKnuckleDragger,
            [0.0; 3],
            0.0,
        );
        kd.anim_role = StoryAnimRole::EyeRip;
        kd.anim_time_sec = KD_EYE_RIP_HOLD_START_SEC - 0.2;
        assert_eq!(infer_story_actor_held_prop(&kd, false), StoryHeldPropKind::None);
        kd.anim_time_sec = KD_EYE_RIP_HOLD_START_SEC;
        assert_eq!(
            infer_story_actor_held_prop(&kd, true),
            StoryHeldPropKind::ClaptrapEye
        );
        kd.anim_role = StoryAnimRole::Move;
        assert_eq!(
            infer_story_actor_held_prop(&kd, true),
            StoryHeldPropKind::ClaptrapEye
        );
        kd.anim_role = StoryAnimRole::Death;
        assert_eq!(infer_story_actor_held_prop(&kd, true), StoryHeldPropKind::None);
        kd.anim_role = StoryAnimRole::Move;
        assert_eq!(infer_story_actor_held_prop(&kd, false), StoryHeldPropKind::None);
        kd.id = "knuckle_dragger".to_string();
        assert_eq!(
            infer_story_actor_held_prop(&kd, false),
            StoryHeldPropKind::ClaptrapEye
        );
        kd.anim_role = StoryAnimRole::TitleCard;
        assert_eq!(
            infer_story_actor_held_prop(&kd, true),
            StoryHeldPropKind::ClaptrapEye
        );
        assert_eq!(
            infer_story_actor_held_prop(&kd, false),
            StoryHeldPropKind::None
        );

        // 3. Verify Claptrap visual yaw smoothing slews smoothly across sudden 90-deg heading snaps.
        let mut cur = 0.0f32;
        for _ in 0..4 {
            let next = smooth_visual_yaw_rad(cur, std::f32::consts::FRAC_PI_2, 0.05);
            let step = (next - cur).abs();
            assert!(step > 0.05 && step <= 6.5 * 0.05 + 1e-4, "smooth step={step}");
            cur = next;
        }
        assert!(cur < std::f32::consts::FRAC_PI_2 - 0.1, "must not snap in 4 ticks: {cur}");
    }

    #[test]
    fn blind_claptrap_suppresses_eye_emissive_while_keeping_antenna_beacon() {
        let mesh = SkeletalMesh::new(
            vec![
                Bone::new("Bone_ROOT", None, BoneTransform::IDENTITY),
                Bone::new("Bone_Body", Some(0), BoneTransform::IDENTITY),
                Bone::new("Bone_AntennaC", Some(1), BoneTransform::IDENTITY),
            ],
            vec![
                SkinVertex::new([0.0, 0.0, 0.0], [0.0, 0.0], 0, vec![Influence::new(1, 1.0)]),
                SkinVertex::new([10.0, 0.0, 0.0], [1.0, 0.0], 1, vec![Influence::new(1, 1.0)]),
                SkinVertex::new([0.0, 0.0, 50.0], [0.0, 1.0], 2, vec![Influence::new(2, 1.0)]),
            ],
            vec![0, 1, 2],
            vec![
                SkinSection::new(0, 0, 1),
                SkinSection::new(1, 0, 1),
            ],
            vec![
                "Mati_ClapTrapBody".to_string(),
                "Mati_ClapTrapLensScripted".to_string(),
            ],
        );
        let tpl = StoryActorTemplate::from_parts(
            StoryActorArchetype::Claptrap,
            mesh,
            None,
            Vec::new(),
            DetMap::new(),
            0.0,
        )
        .expect("synthetic Claptrap template");

        let lit_specs = tpl.material_specs_with_claptrap_eye_hidden(false);
        let blind_specs = tpl.material_specs_with_claptrap_eye_hidden(true);
        // Slot 1 is `Mati_ClapTrapLensScripted`: lit when sighted, zero emissive when blinded.
        assert!(lit_specs[1].base.emissive_color[2] > 0.1);
        assert_eq!(blind_specs[1].base.emissive_color, [0.0, 0.0, 0.0]);
        // Slot 2 is synthesized antenna beacon: stays lit even while blinded.
        assert!(blind_specs[2].base.emissive_color[1] > 1.0);
    }

    #[test]
    fn w7_3_claptrap_emerald_beacon_and_blind_eye_gpu_hdr_parity() {
        use crate::anim::gpu::tests::headless;
        use crate::vfx::{VfxRenderer, VfxState};

        let f16_to_f32 = |lo: u8, hi: u8| -> f32 {
            let bits = u16::from_le_bytes([lo, hi]);
            let sign = u32::from(bits >> 15) << 31;
            let exp = u32::from((bits >> 10) & 0x1f);
            let frac = u32::from(bits & 0x3ff);
            let f32_bits = if exp == 0 {
                if frac == 0 {
                    sign
                } else {
                    let mut m = frac;
                    let mut e = 127i32 - 14;
                    while (m & 0x400) == 0 {
                        m <<= 1;
                        e -= 1;
                    }
                    sign | ((e as u32) << 23) | ((m & 0x3ff) << 13)
                }
            } else if exp == 31 {
                sign | (0xff << 23) | (frac << 13)
            } else {
                sign | ((exp + 112) << 23) | (frac << 13)
            };
            f32::from_bits(f32_bits)
        };

        // Synthetic 5-bone Claptrap mesh with antenna chain (`Bone_AntennaA -> B -> C`) and eye lens quad.
        let inf_body = vec![Influence::new(1, 1.0)];
        let inf_tip = vec![Influence::new(4, 1.0)];
        let mesh = SkeletalMesh::new(
            vec![
                Bone::new("Bone_ROOT", None, BoneTransform::IDENTITY),
                Bone::new("Bone_Body", Some(0), BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 30.0])),
                Bone::new("Bone_AntennaA", Some(1), BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 20.0])),
                Bone::new("Bone_AntennaB", Some(2), BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 15.0])),
                Bone::new("Bone_AntennaC", Some(3), BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 15.0])),
            ],
            vec![
                // Body section (slot 0)
                SkinVertex::new([0.0, -14.0, 10.0], [0.0, 1.0], 0, inf_body.clone()),
                SkinVertex::new([0.0, 14.0, 10.0], [1.0, 1.0], 1, inf_body.clone()),
                SkinVertex::new([0.0, 14.0, 50.0], [1.0, 0.0], 2, inf_body.clone()),
                SkinVertex::new([0.0, -14.0, 50.0], [0.0, 0.0], 3, inf_body.clone()),
                // Eye lens section (slot 1, facing -X toward camera)
                SkinVertex::new([-2.0, -4.0, 26.0], [0.0, 1.0], 4, inf_body.clone()),
                SkinVertex::new([-2.0, 4.0, 26.0], [1.0, 1.0], 5, inf_body.clone()),
                SkinVertex::new([-2.0, 4.0, 34.0], [1.0, 0.0], 6, inf_body.clone()),
                SkinVertex::new([-2.0, -4.0, 34.0], [0.0, 0.0], 7, inf_body),
                // Antenna tip vertex weighted to Bone_AntennaC (index 4)
                SkinVertex::new([0.0, 0.0, 82.0], [0.5, 0.5], 8, inf_tip),
            ],
            vec![0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7],
            vec![SkinSection::new(0, 0, 2), SkinSection::new(1, 6, 2)],
            vec![
                "Char_ClapTrap.Materials.Mati_ClapTrapBody".into(),
                "Char_ClapTrap.Materials.Mati_ClapTrapLensScripted".into(),
            ],
        );

        let (tip_bone, tip_pos) =
            locate_claptrap_antenna_tip_bone(&mesh).expect("antenna tip bone must resolve");
        assert_eq!(tip_bone, 4, "must resolve deepest antenna bone Bone_AntennaC");
        assert!(
            (tip_pos[2] - 83.5).abs() < 1e-4,
            "tip anchor must resolve at highest antenna vertex Z + 1.5, got {tip_pos:?}"
        );

        let Some((device, queue, errors)) = headless() else {
            return;
        };

        let body_rgba = vec![210u8, 170, 30, 255].repeat(4);
        let tpl = StoryActorTemplate::from_parts(
            StoryActorArchetype::Claptrap,
            mesh,
            Some((2, 2, body_rgba.clone())),
            vec![Some((2, 2, body_rgba)), None],
            DetMap::new(),
            0.0,
        )
        .expect("synthetic Claptrap template");
        let mut layer = StoryActorLayer::new();
        layer.templates.insert(StoryActorArchetype::Claptrap, tpl);
        let mut vfx = VfxRenderer::new(&device, crate::render::SCENE_HDR_FORMAT).unwrap();

        let width = 128u32;
        let height = 128u32;
        let cam_pos = [-150.0, 0.0, 52.0];
        let vp = crate::camera::FlyCamera::at(cam_pos, Rotator::default())
            .view_projection(width, height)
            .unwrap();
        let dark_lighting = Lighting {
            sun_direction: [0.0, 0.0, 1.0],
            sun: [0.0, 0.0, 0.0],
            sky_upper: [0.0, 0.0, 0.0],
            sky_lower: [0.0, 0.0, 0.0],
            exposure: 1.0,
            fog: crate::render::FogParams::disabled(),
        };
        let inst = StoryActorDrawInstance::new("claptrap_test", StoryActorArchetype::Claptrap, [0.0, 0.0, 0.0], 0.0);

        let render_hdr_state = |layer: &mut StoryActorLayer, vfx: &mut VfxRenderer, blinded: bool| -> (usize, Vec<[f32; 4]>) {
            layer.set_claptrap_blinded(blinded);
            let mut enc = device.create_command_encoder(&Default::default());
            let drawn = layer.prepare(
                &device,
                &queue,
                &mut enc,
                crate::render::SCENE_HDR_FORMAT,
                &vp,
                &dark_lighting,
                std::slice::from_ref(&inst),
            );
            assert_eq!(drawn, 1);
            let flares = layer.active_glow_flares().to_vec();
            let _ = vfx
                .update_with_ambient_and_actor_fx(
                    &queue,
                    &vp,
                    cam_pos,
                    [0.0, 1.0, 0.0],
                    [0.0, 0.0, 1.0],
                    &VfxState::new(),
                    None,
                    &flares,
                    &[],
                )
                .unwrap();

            let color_tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("w7_3 claptrap hdr"),
                size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: crate::render::SCENE_HDR_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("w7_3 claptrap depth"),
                size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: DEPTH_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            });
            let color_view = color_tex.create_view(&Default::default());
            let depth_view = depth_tex.create_view(&Default::default());
            {
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("w7_3 claptrap pass"),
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
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                layer.draw(&mut pass);
                vfx.draw(&mut pass);
            }
            let bytes_per_row = (width * 8).next_multiple_of(256);
            let staging = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("w7_3 claptrap readback"),
                size: u64::from(bytes_per_row * height),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            enc.copy_texture_to_buffer(
                color_tex.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &staging,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(bytes_per_row),
                        rows_per_image: Some(height),
                    },
                },
                wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            );
            queue.submit([enc.finish()]);
            let slice = staging.slice(..);
            slice.map_async(wgpu::MapMode::Read, |_| {});
            device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
            let raw = slice.get_mapped_range().unwrap();
            let mut pixels = Vec::with_capacity((width * height) as usize);
            for y in 0..height {
                let row = &raw[(y * bytes_per_row) as usize..];
                for x in 0..width {
                    let o = (x * 8) as usize;
                    let r = f16_to_f32(row[o], row[o + 1]);
                    let g = f16_to_f32(row[o + 2], row[o + 3]);
                    let b = f16_to_f32(row[o + 4], row[o + 5]);
                    let a = f16_to_f32(row[o + 6], row[o + 7]);
                    pixels.push([r, g, b, a]);
                }
            }
            drop(raw);
            staging.unmap();
            (flares.len(), pixels)
        };

        let (sighted_flares, sighted_px) = render_hdr_state(&mut layer, &mut vfx, false);
        let (blind_flares, blind_px) = render_hdr_state(&mut layer, &mut vfx, true);

        // Sighted emits 2 flares (antenna beacon + cyan eye); blinded emits ONLY antenna beacon.
        assert_eq!(sighted_flares, 2, "sighted Claptrap must emit antenna + eye flares");
        assert_eq!(blind_flares, 1, "blinded Claptrap must suppress eye flare while keeping antenna beacon");

        // Top half (y < 64) holds the antenna tip (Z ~ 83.5 vs cam Z = 52); bottom half (y >= 64) holds the eye (Z ~ 30).
        let region_max = |px: &[[f32; 4]], y_range: std::ops::Range<u32>| -> [f32; 3] {
            let mut best = [0.0f32; 3];
            for y in y_range {
                for x in 0..width {
                    let p = px[(y * width + x) as usize];
                    for k in 0..3 {
                        best[k] = best[k].max(p[k]);
                    }
                }
            }
            best
        };
        let sighted_top = region_max(&sighted_px, 0..height / 2);
        let blind_top = region_max(&blind_px, 0..height / 2);
        let sighted_eye = region_max(&sighted_px, height / 2..height);
        let blind_eye = region_max(&blind_px, height / 2..height);

        // Vivid HDR emerald-green antenna beacon (G > 1.0, G >> R and G > B) in BOTH sighted and blind states.
        assert!(
            sighted_top[1] > 1.0 && sighted_top[1] > sighted_top[0] * 2.0 && sighted_top[1] > sighted_top[2] * 1.5,
            "sighted antenna beacon must emit HDR emerald-green (G > 1.0), got {sighted_top:?}"
        );
        assert!(
            blind_top[1] > 1.0 && blind_top[1] > blind_top[0] * 2.0 && blind_top[1] > blind_top[2] * 1.5,
            "blinded antenna beacon must retain HDR emerald-green (G > 1.0), got {blind_top:?}"
        );
        // Cyan optical eye strictly active when sighted and zero/dark cavity when blinded.
        assert!(
            sighted_eye[2] > 0.5 && sighted_eye[2] > sighted_eye[0] * 3.0,
            "sighted Claptrap eye must emit crisp cyan glow, got {sighted_eye:?}"
        );
        assert!(
            blind_eye[0] < 0.05 && blind_eye[1] < 0.05 && blind_eye[2] < 0.05,
            "blinded Claptrap eye must be strictly extinguished/dark cavity, got {blind_eye:?}"
        );
        assert!(errors.lock().unwrap().is_empty(), "unexpected wgpu validation errors");
    }

    #[test]
    fn status_effect_visual_presets_sanitize_decay_and_reset() {
        let neutral = StatusEffectVisual::neutral();
        assert!(neutral.is_neutral());
        assert_eq!(neutral.to_gpu_uniforms(), ([0.0; 4], [0.0; 4]));

        // Presets produce distinct elemental RGB hues and clamped finite strengths.
        let (slag_t, slag_f) = StatusEffectVisual::slag(2.5).to_gpu_uniforms();
        assert_eq!(slag_t[3], 1.0);
        assert!(slag_t[2] > slag_t[0] && slag_t[0] > slag_t[1] * 3.0);
        assert_eq!(slag_f, [0.0; 4]);

        let (burn_t, _) = StatusEffectVisual::burn(0.8).to_gpu_uniforms();
        assert!((burn_t[3] - 0.8).abs() < 1e-6);
        assert!(burn_t[0] > burn_t[1] * 2.0 && burn_t[1] > burn_t[2] * 2.0);

        let (shock_t, _) = StatusEffectVisual::shock(0.75).to_gpu_uniforms();
        assert!(shock_t[2] > shock_t[1] && shock_t[1] > shock_t[0] * 3.0);

        let (corr_t, _) = StatusEffectVisual::corrosive(0.9).to_gpu_uniforms();
        assert!(corr_t[1] > corr_t[0] * 2.0 && corr_t[1] > corr_t[2] * 5.0);

        let (sh_t, sh_f) = StatusEffectVisual::shield_hit(0.9).to_gpu_uniforms();
        assert_eq!(sh_t, [0.0; 4]);
        assert!((sh_f[3] - 0.9).abs() < 1e-6);
        assert!(sh_f[2] > sh_f[1] && sh_f[1] > sh_f[0] * 4.0);

        // Non-finite or negative values sanitize cleanly to neutral.
        assert!(StatusEffectVisual::slag(f32::NAN).is_neutral());
        assert!(StatusEffectVisual::burn(-1.0).is_neutral());
        assert!(StatusEffectVisual::shield_hit(f32::NEG_INFINITY).is_neutral());

        // Layer setter, decay tick, and reset lifecycle.
        let mut layer = StoryActorLayer::new();
        layer.set_actor_status_visual(
            "enemy_1",
            StatusEffectVisual::slag(0.6)
                .with_coat_decay_per_sec(1.0)
                .with_shield_hit(0.7)
                .with_shield_decay_per_sec(2.0),
        );
        assert_eq!(layer.actor_status_visual("enemy_1").kind, StatusEffectKind::Slag);
        layer.tick_actor_status_visuals(0.4);
        let mid = layer.actor_status_visual("enemy_1");
        assert!((mid.coat_strength - 0.2).abs() < 1e-5);
        assert_eq!(mid.shield_hit_pulse, 0.0);

        layer.tick_actor_status_visuals(0.5);
        assert!(layer.actor_status_visual("enemy_1").is_neutral());

        layer.set_actor_status_visual("enemy_2", StatusEffectVisual::corrosive(1.0));
        assert!(!layer.actor_status_visual("enemy_2").is_neutral());
        layer.reset_runtime_states();
        assert!(layer.actor_status_visual("enemy_2").is_neutral());
    }
}
