//! Owner: lane H2-SCENE (host track, stage 1). A map's scene as plain, engine-agnostic data in the game's units (uu,
//! rotator units, Z-up): the static mesh placements of the persistent level and every level it streams, the meshes
//! they draw (decoded by `ow-assets`), the materials and textures those meshes name, the player starts, the lights
//! (kinds and counts only), and the terrain and BSP actors (named, not decoded: `ow-assets` has no reader for them).
//! Nothing here draws, converts to an engine frame (that is `frame.rs`, lane H3) or writes a file.
//!
//! **What is read, and from where.** Levels, actors and components go through the definition store
//! (`ow_defs::DefStore`): each export is loaded at the prefix the store derives (8 for a component, 26 for an actor
//! whose outer is a level, 4 for a level-streaming object), with its class default applied. One class cannot go
//! through the store yet: `Engine.StaticMeshCollectionActor`. Its tags start 4 bytes in (decision 2026-09-10-09, and
//! the C++ and Rust `--scene-records` prefix table), but the store's prefix rule (`ow_defs` `Loader::derive_prefix`,
//! decision 2026-11-16-36: an actor whose outer is a level reads from 26, unchecked) fails on it ("invalid FName").
//! Its tags are therefore walked here with `ow_package::props::read_tagged` from 4,
//! typed by `ow_object::decode::ReflectionTyper`, and its untagged tail is read as decision 2026-09-10-09 records it:
//! exactly 84 bytes per component reference, 16 floats of an affine rotation and translation matrix, 3 floats of
//! Scale3D, 1 float of scale and one int whose meaning is not assigned. Every number must be finite and the matrix
//! affine (the same checks as `tools/prepare_level.py`); a collection that fails them is a [`Gap`] and its
//! components are excluded, never placed at a guessed pose. A null entry is checked and dropped (the tool tolerates
//! one per level and stops on a second); a component two entries list is a [`Gap`] and is excluded (the tool stops
//! there).
//!
//! **Which components are placements.** The selection is `tools/prepare_level.py`'s (the Sanctuary manifest the
//! engine benchmark drew), so the two can be compared component by component:
//! - an export of class exactly `Engine.StaticMeshComponent` whose path in its file starts `TheWorld.PersistentLevel.`
//!   (archetype templates in cooked `GD_*` packages are not placements);
//! - with a `StaticMesh` reference (a component with none is [`Exclusion::NoStaticMesh`]);
//! - posed by its collection actor's tail when a collection lists it, else by its owner actor (the component's outer)
//!   when the owner's class is one of [`PLACED_OWNER_CLASSES`]: actor pose and component pose, kept apart;
//! - a mission pickup spawner's or failsafe's `PreviewMesh` component is an editor preview, excluded; any other owner
//!   is [`Exclusion::UnsupportedOwner`];
//! - an interactive object's second component identical to an earlier one (mesh, materials, pose and the seven
//!   flags of [`DUPLICATE_FLAGS`]) is excluded as a duplicate, as the tool does (the five Sanctuary vault symbols).
//!
//! Which of these the game actually draws is UNVERIFIED beyond what the tool's records say: the hidden flags are the
//! serialized `HiddenGame` of the component and `bHidden` of its owner ([`Placement::is_hidden`]), not Kismet,
//! Matinee or mission state, and none of the old UE5 host's helper-mesh rules (`hidden_visual_mesh`) is applied.
//!
//! **Poses are kept as read.** A placement's [`Pose`] holds the serialized values in uu and rotator units, the actor's
//! and the component's separately (or the collection's matrix): composing them into one world transform needs
//! rotator-to-matrix maths and is left to the consumer. Draw scales are not multiplied either.
//!
//! **Meshes, materials and textures.** A placement's mesh reference is read from the component's own tags, not from
//! the store's object: in `ParityMode::Off` the decoder skips a reference to an object of the engine-native class
//! `Engine.StaticMesh` (see `own_tags`). The decoder's own route, defining that class in the `ClassTable` before any
//! decode, would give the store's handle instead, resolved through its identity policy (`FirstInScanOrder`: the
//! first holder in scan order, slowly), not the reference the component names. An export reference is itself; an
//! import is an export of the scene's levels at its path and class (`tools/prepare_level.py` `Scene.resolve`,
//! narrowed; UNVERIFIED as the game's lookup), else what `PackageStore::resolve` gives, the C++ resolver the tool
//! calls. The mesh is decoded with `ow_assets::mesh::read_mesh` from 4 bytes in, as the tool runs
//! `--mesh`. Materials and textures go through the store (its identity policy picks their holder). A material's
//! textures are the `ParameterValue`s of its `TextureParameterValues` and of its parents', and the `Texture` of each
//! expression of the base `Material` (one level: material function calls are not followed). In addition, each base
//! `Material`'s cooked texture list (its untagged tail, when it matches the recorded 832/46 prefix and names only
//! `Texture2D`/`TextureCube` exports) is registered in [`Scene::textures`] so [`Scene::decode_texture`] can decode
//! textures referenced only by cooked resources (such as fallback diffuse, normal, and emissive maps). Textures are
//! only located here; [`Scene::decode_texture`] decodes one on demand (all of Sanctuary's mips at once would take
//! gigabytes).
//!
//! **Order.** Levels in streaming order (the persistent level, then each `LevelStreaming*` `PackageName` breadth
//! first, as the tool walks them); within a level, export order. Every map here is an [`OrderedMap`] filled in that
//! order, so iteration is deterministic and follows export index.
//!
//! Status: UNVERIFIED as the game's scene. What is verified is how the pieces read on synthetic packages (the tests)
//! and, on the installed game, the comparison with `tools/prepare_level.py` (decision 2026-11-16-46).

use std::collections::VecDeque;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::UNIX_EPOCH;

use crate::mesh::{MeshAsset, MeshLod, MeshSection, MeshVertex, read_mesh};
use crate::texture::{AssetError, TextureAsset, read_texture};
use ow_core::num::{atan2_f64, cos_f64, sin_f64, sqrt_f64};
use ow_core::units::Rotator;
use ow_core::{
    DetMap, DetSet, FixedHashMap, FixedHashSet, Missing, NotYet, OrderedMap, PackageName,
    ParityMode,
};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_defs::overlay::OverlayId;
use ow_defs::store::DefError;
use ow_object::decode::ReflectionTyper;
use ow_object::heap::{HeapError, ObjectSpace, Origin};
use ow_object::ids::{ClassId, ObjRef, PropAddr};
use ow_object::prefix::PropertyPrefix;
use ow_object::reflect::{ClassKey, ReflectError};
use ow_object::value::Value;
use ow_package::PackageId;
use ow_package::header::HeaderError;
use ow_package::package::{Package, PackageError};
use ow_package::props::{self, NoArrayTypes, PropError, PropValue};
use ow_package::reader::ReadError;
use ow_package::store::StoreError;
use ow_package::tables::TableError;

/// Hard synthesis caps and pose bounds for local-space mesh-particle advertisement signs
/// (`Scene::synthesize_mesh_particle_sign_placements`, **UNVERIFIED** host guards).
const MAX_SIGN_EMITTERS_PER_SYSTEM: usize = 64;
const MAX_SIGN_CANDIDATES: usize = 1024;
const MAX_SYNTHESIZED_SIGN_PLACEMENTS: usize = 512;
const SIGN_ACTOR_WORLD_BOUND_UU: f32 = 1_000_000.0;
const SIGN_LOCAL_OFFSET_BOUND_UU: f32 = 50_000.0;
const SIGN_SCALE_MIN: f32 = 0.001;
const SIGN_SCALE_MAX: f32 = 1_000.0;

fn validate_sign_actor_pose(actor: &ActorPose) -> bool {
    actor
        .location
        .iter()
        .all(|c| c.is_finite() && c.abs() <= SIGN_ACTOR_WORLD_BOUND_UU)
        && actor.draw_scale.is_finite()
        && (SIGN_SCALE_MIN..=SIGN_SCALE_MAX).contains(&actor.draw_scale)
        && actor
            .draw_scale3d
            .iter()
            .all(|c| c.is_finite() && (SIGN_SCALE_MIN..=SIGN_SCALE_MAX).contains(c))
}

fn eval_sign_dist_lookup_table(
    table: &[f32],
    op: u8,
    num_elem_opt: Option<u8>,
    chunk_opt: Option<u8>,
) -> Result<[f32; 3], ()> {
    if table.len() < 5 || !table.iter().all(|v| v.is_finite()) {
        return Err(());
    }
    let num_elem = usize::from(num_elem_opt.unwrap_or(if op == 2 { 2 } else { 1 })).max(1);
    let default_chunk = if num_elem >= 2 { 6u8 } else { 3u8 };
    let chunk = usize::from(chunk_opt.unwrap_or(default_chunk)).max(3);
    let min_len = 2usize.checked_add(chunk).ok_or(())?;
    if table.len() < min_len {
        return Err(());
    }
    let samples = table.get(2..).ok_or(())?;
    let val = if chunk >= 6 {
        let s = samples.get(0..6).ok_or(())?;
        [
            0.5 * (s[0] + s[3]),
            0.5 * (s[1] + s[4]),
            0.5 * (s[2] + s[5]),
        ]
    } else {
        let s = samples.get(0..3).ok_or(())?;
        [s[0], s[1], s[2]]
    };
    if val.iter().all(|v| v.is_finite()) {
        Ok(val)
    } else {
        Err(())
    }
}

/// Evaluates a constant/uniform `RawDistributionVector` `LookupTable` from a particle module
/// property struct. Returns:
/// - `Ok(None)` when the struct has no `LookupTable` entry (caller keeps default value),
/// - `Ok(Some(v))` when a valid finite vector was evaluated,
/// - `Err(())` when `LookupTable` is present but malformed, truncated, or contains non-finite
///   values (caller must reject the emitter part rather than silently defaulting).
fn eval_sign_dist_vec3(fields: &[props::PropEntry]) -> Result<Option<[f32; 3]>, ()> {
    let Some(table_entry) = fields
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case("LookupTable"))
    else {
        return Ok(None);
    };
    let PropValue::Array(items) = &table_entry.value else {
        return Err(());
    };
    let mut table = Vec::new();
    table.try_reserve_exact(items.len()).map_err(|_| ())?;
    for item in items {
        let PropValue::Float(v) = item else {
            return Err(());
        };
        if !v.is_finite() {
            return Err(());
        }
        table.push(*v);
    }
    let op = fields
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case("Op"))
        .and_then(|e| match e.value {
            PropValue::Byte(b) => Some(b),
            PropValue::Int(i) => u8::try_from(i).ok(),
            _ => None,
        })
        .unwrap_or(1);
    let num_elem_opt = fields
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case("LookupTableNumElements"))
        .and_then(|e| match e.value {
            PropValue::Byte(b) => Some(b),
            PropValue::Int(i) => u8::try_from(i).ok(),
            _ => None,
        });
    let chunk_opt = fields
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case("LookupTableChunkSize"))
        .and_then(|e| match e.value {
            PropValue::Byte(b) => Some(b),
            PropValue::Int(i) => u8::try_from(i).ok(),
            _ => None,
        });
    eval_sign_dist_lookup_table(&table, op, num_elem_opt, chunk_opt).map(Some)
}

/// The record a `NotYet` of this module names.
pub const RECORD: &str = "docs/decisions/2026-11/2026-11-16-46-rust-host-scene-loading-stage-1-sanctuary-as-plain-data.md";

/// Owner classes whose `StaticMeshComponent`s are placed like a static mesh actor's.
/// Exact class paths, not subclasses.
///
/// Includes `WillowGame.WillowPopulationPoint` (e.g. `Prop_PrimalBeastDen.Mesh.PrimalBeastDenTop`
/// Bullymong den holes in `Glacial_Dynamic.upk` and creature dens map-agnostically),
/// `WillowGame.Perch` (e.g. `PrimalBeastSpike` perches), `Engine.KActor` (placed physics props
/// such as `BrokenClaptrap_01`), `WillowGame.WillowWaterSMActor` (water planes),
/// `Engine.InteractiveFoliageActor`, and `Engine.InstancedFoliageActor`.
/// **UNVERIFIED** against live `Borderlands2.exe` draw-eligibility filters beyond `bHidden` / `HiddenGame`.
pub const PLACED_OWNER_CLASSES: [&str; 10] = [
    "Engine.StaticMeshActor",
    "Engine.InterpActor",
    "GearboxFramework.WiringActor",
    "WillowGame.WillowInteractiveObject",
    "WillowGame.WillowPopulationPoint",
    "WillowGame.Perch",
    "Engine.KActor",
    "WillowGame.WillowWaterSMActor",
    INTERACTIVE_FOLIAGE_ACTOR,
    INSTANCED_FOLIAGE_ACTOR,
];

/// Owner classes whose component is the `PreviewMesh` of a mission item: an editor preview, not placed.
pub const PREVIEW_OWNER_CLASSES: [&str; 2] = [
    "WillowGame.WillowMissionPickupSpawner",
    "WillowGame.WillowMissionPickupFailsafe",
];

/// Owner classes whose actors may serialize the same component twice; the second exact copy is not placed.
pub const DEDUPLICATED_OWNER_CLASSES: [&str; 2] = [
    "WillowGame.WillowInteractiveObject",
    "WillowGame.WillowPopulationPoint",
];

/// The component flags two copies must share to be one (`tools/prepare_level.py` `DUPLICATE_SIGNATURE_PROPERTIES`).
pub const DUPLICATE_FLAGS: [&str; 7] = [
    "HiddenGame",
    "CastShadow",
    "CollideActors",
    "BlockActors",
    "BlockRigidBody",
    "BlockZeroExtent",
    "BlockNonZeroExtent",
];

const STATIC_MESH_COMPONENT: &str = "Engine.StaticMeshComponent";
/// UE3 `StaticMeshComponent` subclass for interactive foliage actors (schema confirmed in `Engine.upk`;
/// 0 exports observed in the 5 First-Hour maps, **UNVERIFIED** against live `Borderlands2.exe`).
pub const INTERACTIVE_FOLIAGE_COMPONENT: &str = "Engine.InteractiveFoliageComponent";
/// UE3 `StaticMeshComponent` subclass for instanced static meshes (`PerInstanceSMData` schema confirmed
/// in `Engine.upk`; 0 exports observed in the 5 First-Hour maps, **UNVERIFIED** against live `Borderlands2.exe`).
pub const INSTANCED_STATIC_MESH_COMPONENT: &str = "Engine.InstancedStaticMeshComponent";
pub const INTERACTIVE_FOLIAGE_ACTOR: &str = "Engine.InteractiveFoliageActor";
pub const INSTANCED_FOLIAGE_ACTOR: &str = "Engine.InstancedFoliageActor";
/// Hard per-component instance cap for `InstancedStaticMeshComponent.PerInstanceSMData` to prevent
/// OOM on corrupt packages (**UNVERIFIED** host guard).
pub const MAX_INSTANCED_FOLIAGE_PER_COMPONENT: usize = 4_096;
/// Hard per-scene total instanced foliage placement cap (**UNVERIFIED** host guard).
pub const MAX_INSTANCED_FOLIAGE_PER_SCENE: usize = 32_768;
/// Raw packed byte stride of one `InstancedStaticMeshInstanceData` element matching `Engine.upk`'s
/// declared fields (`Transform` `FMatrix` 64 B + `LightmapUVBias` `FVector2D` 8 B + `ShadowmapUVBias`
/// `FVector2D` 8 B = 80 B; **UNVERIFIED** against live serialized BL2 instanced foliage exports).
pub const INSTANCED_SM_DATA_STRIDE_BYTES: usize = 80;

/// One decoded `InstancedStaticMeshComponent.PerInstanceSMData` entry (`Transform` 4x4 affine matrix
/// plus lightmap/shadowmap UV bias pairs; **UNVERIFIED** against live `Borderlands2.exe`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InstancedFoliageInstance {
    pub matrix: [f32; 16],
    pub lightmap_uv_bias: [f32; 2],
    pub shadowmap_uv_bias: [f32; 2],
}

fn read_le_f32(bytes: &[u8], offset: usize) -> Option<f32> {
    let slice = bytes.get(offset..offset + 4)?;
    let arr: [u8; 4] = slice.try_into().ok()?;
    let v = f32::from_le_bytes(arr);
    v.is_finite().then_some(v)
}

fn matrix_is_finite_and_affine(m: &[f32; 16]) -> bool {
    m.iter().all(|v| v.is_finite())
        && [3, 7, 11].iter().all(|&k| m[k].abs() <= AFFINE_TOLERANCE)
        && (m[15] - 1.0).abs() <= AFFINE_TOLERANCE
}

fn extract_matrix_from_prop(value: &PropValue) -> Option<[f32; 16]> {
    match value {
        PropValue::Raw(bytes) if bytes.len() == 64 => {
            let mut m = [0.0f32; 16];
            for (i, slot) in m.iter_mut().enumerate() {
                *slot = read_le_f32(bytes, i * 4)?;
            }
            matrix_is_finite_and_affine(&m).then_some(m)
        }
        PropValue::Struct { ty, fields, .. } if ty.eq_ignore_ascii_case("Matrix") => {
            let plane_names = ["XPlane", "YPlane", "ZPlane", "WPlane"];
            let mut m = [0.0f32; 16];
            for (row_idx, plane_name) in plane_names.iter().enumerate() {
                let plane = fields
                    .iter()
                    .find(|f| f.name.eq_ignore_ascii_case(plane_name))?;
                let PropValue::Struct {
                    fields: pfields, ..
                } = &plane.value
                else {
                    return None;
                };
                m[row_idx * 4] = io_prop_float(pfields, "X")?;
                m[row_idx * 4 + 1] = io_prop_float(pfields, "Y")?;
                m[row_idx * 4 + 2] = io_prop_float(pfields, "Z")?;
                m[row_idx * 4 + 3] = io_prop_float(pfields, "W")?;
            }
            matrix_is_finite_and_affine(&m).then_some(m)
        }
        _ => None,
    }
}

fn extract_vec2_from_prop(value: &PropValue) -> Option<[f32; 2]> {
    match value {
        PropValue::Raw(bytes) if bytes.len() == 8 => {
            Some([read_le_f32(bytes, 0)?, read_le_f32(bytes, 4)?])
        }
        PropValue::Struct { fields, .. } => {
            Some([io_prop_float(fields, "X")?, io_prop_float(fields, "Y")?])
        }
        _ => None,
    }
}

/// Decodes `InstancedStaticMeshComponent.PerInstanceSMData` from either a typed `PropValue::Array`
/// of `InstancedStaticMeshInstanceData` structs or a raw `PropValue::Raw` (`u32` count + `count * 80`
/// packed bytes), enforcing `max_instances` BEFORE allocating and validating every matrix is finite
/// and affine (**UNVERIFIED** against live serialized BL2 instanced foliage exports).
pub fn decode_per_instance_sm_data(
    value: &PropValue,
    max_instances: usize,
) -> Result<Vec<InstancedFoliageInstance>, String> {
    match value {
        PropValue::Array(items) => {
            if items.len() > max_instances {
                return Err(format!(
                    "PerInstanceSMData count {} exceeds cap {}",
                    items.len(),
                    max_instances
                ));
            }
            let mut out = Vec::with_capacity(items.len());
            for (idx, item) in items.iter().enumerate() {
                let PropValue::Struct { fields, .. } = item else {
                    return Err(format!("PerInstanceSMData[{idx}] is not a struct"));
                };
                let transform_entry = fields
                    .iter()
                    .find(|f| f.name.eq_ignore_ascii_case("Transform"))
                    .ok_or_else(|| format!("PerInstanceSMData[{idx}] missing Transform"))?;
                let matrix = extract_matrix_from_prop(&transform_entry.value).ok_or_else(|| {
                    format!("PerInstanceSMData[{idx}] has non-finite or non-affine Transform")
                })?;
                let lightmap_uv_bias = fields
                    .iter()
                    .find(|f| f.name.eq_ignore_ascii_case("LightmapUVBias"))
                    .and_then(|f| extract_vec2_from_prop(&f.value))
                    .unwrap_or([0.0, 0.0]);
                let shadowmap_uv_bias = fields
                    .iter()
                    .find(|f| f.name.eq_ignore_ascii_case("ShadowmapUVBias"))
                    .and_then(|f| extract_vec2_from_prop(&f.value))
                    .unwrap_or([0.0, 0.0]);
                out.push(InstancedFoliageInstance {
                    matrix,
                    lightmap_uv_bias,
                    shadowmap_uv_bias,
                });
            }
            Ok(out)
        }
        PropValue::Raw(bytes) => {
            if bytes.len() < 4 {
                return Err(format!(
                    "PerInstanceSMData raw payload truncated ({} bytes)",
                    bytes.len()
                ));
            }
            let count_raw = i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
            let count = usize::try_from(count_raw)
                .map_err(|_| format!("PerInstanceSMData negative count {count_raw}"))?;
            if count > max_instances {
                return Err(format!(
                    "PerInstanceSMData count {count} exceeds cap {max_instances}"
                ));
            }
            let want_bytes = count
                .checked_mul(INSTANCED_SM_DATA_STRIDE_BYTES)
                .and_then(|n| n.checked_add(4))
                .ok_or_else(|| "PerInstanceSMData byte length overflow".to_string())?;
            if bytes.len() != want_bytes {
                return Err(format!(
                    "PerInstanceSMData byte size mismatch: got {} bytes for {} instances (expected {})",
                    bytes.len(),
                    count,
                    want_bytes
                ));
            }
            let mut out = Vec::with_capacity(count);
            for idx in 0..count {
                let base = 4 + idx * INSTANCED_SM_DATA_STRIDE_BYTES;
                let mut matrix = [0.0f32; 16];
                for (k, slot) in matrix.iter_mut().enumerate() {
                    *slot = read_le_f32(bytes, base + k * 4).ok_or_else(|| {
                        format!("PerInstanceSMData[{idx}] non-finite matrix element {k}")
                    })?;
                }
                if !matrix_is_finite_and_affine(&matrix) {
                    return Err(format!(
                        "PerInstanceSMData[{idx}] matrix is non-affine"
                    ));
                }
                let lightmap_uv_bias = [
                    read_le_f32(bytes, base + 64).ok_or_else(|| {
                        format!("PerInstanceSMData[{idx}] non-finite LightmapUVBias.X")
                    })?,
                    read_le_f32(bytes, base + 68).ok_or_else(|| {
                        format!("PerInstanceSMData[{idx}] non-finite LightmapUVBias.Y")
                    })?,
                ];
                let shadowmap_uv_bias = [
                    read_le_f32(bytes, base + 72).ok_or_else(|| {
                        format!("PerInstanceSMData[{idx}] non-finite ShadowmapUVBias.X")
                    })?,
                    read_le_f32(bytes, base + 76).ok_or_else(|| {
                        format!("PerInstanceSMData[{idx}] non-finite ShadowmapUVBias.Y")
                    })?,
                ];
                out.push(InstancedFoliageInstance {
                    matrix,
                    lightmap_uv_bias,
                    shadowmap_uv_bias,
                });
            }
            Ok(out)
        }
        _ => Err("PerInstanceSMData is neither an array nor raw bytes".to_string()),
    }
}

fn ue3_rotator_matrix_f64(rot: Rotator) -> [[f64; 3]; 3] {
    let factor = std::f64::consts::PI / 32768.0;
    let p = f64::from(rot.pitch) * factor;
    let y = f64::from(rot.yaw) * factor;
    let r = f64::from(rot.roll) * factor;
    let (sp, cp) = (sin_f64(p), cos_f64(p));
    let (sy, cy) = (sin_f64(y), cos_f64(y));
    let (sr, cr) = (sin_f64(r), cos_f64(r));
    [
        [cp * cy, cp * sy, sp],
        [sr * sp * cy - cr * sy, sr * sp * sy + cr * cy, -sr * cp],
        [-(cr * sp * cy + sr * sy), cy * sr - cr * sp * sy, cr * cp],
    ]
}

fn pose_to_row_matrix_f64(
    translation: [f32; 3],
    rotation: Rotator,
    scale: f32,
    scale3d: [f32; 3],
) -> Option<[f64; 16]> {
    if !translation.iter().all(|v| v.is_finite())
        || !scale.is_finite()
        || !scale3d.iter().all(|v| v.is_finite())
    {
        return None;
    }
    let rot = ue3_rotator_matrix_f64(rotation);
    let sx = f64::from(scale) * f64::from(scale3d[0]);
    let sy = f64::from(scale) * f64::from(scale3d[1]);
    let sz = f64::from(scale) * f64::from(scale3d[2]);
    let m = [
        rot[0][0] * sx, rot[0][1] * sx, rot[0][2] * sx, 0.0,
        rot[1][0] * sy, rot[1][1] * sy, rot[1][2] * sy, 0.0,
        rot[2][0] * sz, rot[2][1] * sz, rot[2][2] * sz, 0.0,
        f64::from(translation[0]), f64::from(translation[1]), f64::from(translation[2]), 1.0,
    ];
    m.iter().all(|v| v.is_finite()).then_some(m)
}

fn mul_row_matrix_f64(a: &[f64; 16], b: &[f64; 16]) -> Option<[f64; 16]> {
    let mut out = [0.0f64; 16];
    for r in 0..4 {
        for c in 0..4 {
            let sum = a[r * 4] * b[c]
                + a[r * 4 + 1] * b[4 + c]
                + a[r * 4 + 2] * b[8 + c]
                + a[r * 4 + 3] * b[12 + c];
            if !sum.is_finite() {
                return None;
            }
            out[r * 4 + c] = sum;
        }
    }
    Some(out)
}

/// Composes one `PerInstanceSMData.Transform` row-major UE3 4x4 matrix with its owning component
/// and actor poses, returning `None` if any value becomes non-finite or non-affine (**UNVERIFIED**).
fn compose_instanced_matrix(
    inst_matrix: [f32; 16],
    actor: &ActorPose,
    component: &ComponentPose,
) -> Option<[f32; 16]> {
    if !matrix_is_finite_and_affine(&inst_matrix) {
        return None;
    }
    let actor_identity = actor.location == [0.0, 0.0, 0.0]
        && actor.rotation == Rotator::new(0, 0, 0)
        && actor.draw_scale == 1.0
        && actor.draw_scale3d == [1.0, 1.0, 1.0];
    let comp_identity = component.translation == [0.0, 0.0, 0.0]
        && component.rotation == Rotator::new(0, 0, 0)
        && component.scale == 1.0
        && component.scale3d == [1.0, 1.0, 1.0];
    if actor_identity && comp_identity {
        return Some(inst_matrix);
    }
    let inst_f64 = inst_matrix.map(f64::from);
    let comp_m = pose_to_row_matrix_f64(
        component.translation,
        component.rotation,
        component.scale,
        component.scale3d,
    )?;
    let actor_m = pose_to_row_matrix_f64(
        actor.location,
        actor.rotation,
        actor.draw_scale,
        actor.draw_scale3d,
    )?;
    let ic = mul_row_matrix_f64(&inst_f64, &comp_m)?;
    let world = mul_row_matrix_f64(&ic, &actor_m)?;
    let out = world.map(|v| v as f32);
    matrix_is_finite_and_affine(&out).then_some(out)
}
const SOCKET_COMPONENT: &str = "Engine.SocketComponent";
const MESH_COLLECTION: &str = "Engine.StaticMeshCollectionActor";
const LIGHT_COLLECTION: &str = "Engine.StaticLightCollectionActor";
const LEVEL_PREFIX: &str = "TheWorld.PersistentLevel.";
/// Bytes per component in a collection actor's tail (decision 2026-09-10-09).
const COLLECTION_ENTRY: usize = 84;
/// The tail's affine check tolerance (`tools/prepare_level.py` `collection_transforms`).
const AFFINE_TOLERANCE: f32 = 1e-5;
/// How many parents a material chain may have before it is a [`Gap`] (a cycle or a corrupt chain).
const MAX_MATERIAL_CHAIN: usize = 32;
/// Maximum worker threads for bounded parallel scene loading and decoding (`1..=8`; host heuristic, UNVERIFIED).
const MAX_SCENE_WORKERS: usize = 8;

/// Per-package cache mapping an object's `class` reference (`0` -> `"Class"`, `< 0` -> import index, `> 0` -> export
/// index) to its resolved class path string. Eliminates repeated `Package::path_of(entry.class)` allocations across
/// tight export loops while preserving exact `PackageError` propagation on broken references.
struct ClassPathCache {
    imports: Vec<Option<Result<String, PackageError>>>,
    exports: DetMap<i32, Result<String, PackageError>>,
}

impl ClassPathCache {
    fn new(pkg: &Package) -> Self {
        Self {
            imports: vec![None; pkg.imports.len()],
            exports: DetMap::new(),
        }
    }

    fn resolve(&mut self, pkg: &Package, class_ref: i32) -> Result<&str, PackageError> {
        if class_ref == 0 {
            return Ok("Class");
        }
        if class_ref < 0 {
            if let Ok(slot_idx) = usize::try_from(-(i64::from(class_ref) + 1))
                && let Some(slot) = self.imports.get_mut(slot_idx)
            {
                let entry = slot.get_or_insert_with(|| pkg.path_of(class_ref));
                return match entry {
                    Ok(s) => Ok(s.as_str()),
                    Err(e) => Err(e.clone()),
                };
            }
            let entry = self
                .exports
                .entry(class_ref)
                .or_insert_with(|| pkg.path_of(class_ref));
            return match entry {
                Ok(s) => Ok(s.as_str()),
                Err(e) => Err(e.clone()),
            };
        }
        let entry = self
            .exports
            .entry(class_ref)
            .or_insert_with(|| pkg.path_of(class_ref));
        match entry {
            Ok(s) => Ok(s.as_str()),
            Err(e) => Err(e.clone()),
        }
    }

    fn class_of(&mut self, pkg: &Package, export: i32) -> Result<&str, PackageError> {
        let class_ref = pkg.object(export)?.class;
        self.resolve(pkg, class_ref)
    }

    /// Looks up a previously resolved class path for `class_ref` without mutating the cache.
    fn get_cached(&self, class_ref: i32) -> Option<Result<&str, PackageError>> {
        if class_ref == 0 {
            return Some(Ok("Class"));
        }
        if class_ref < 0 {
            let slot_idx = usize::try_from(-(i64::from(class_ref) + 1)).ok()?;
            self.imports.get(slot_idx)?.as_ref().map(|res| match res {
                Ok(s) => Ok(s.as_str()),
                Err(e) => Err(e.clone()),
            })
        } else {
            self.exports.get(&class_ref).map(|res| match res {
                Ok(s) => Ok(s.as_str()),
                Err(e) => Err(e.clone()),
            })
        }
    }
}

/// Returns `true` when export `index` is rooted at an import or a `Core.Package` export (so `full_path` omits the
/// `<pkg.name>.` prefix). Assumes `pkg.path_of(index)` already succeeded.
fn outermost_is_package_or_import(package: &Package, index: i32) -> Result<bool, PackageError> {
    if index <= 0 {
        return Ok(true);
    }
    let mut cursor = index;
    loop {
        let outer = package.object(cursor)?.outer;
        if outer == 0 {
            break;
        }
        if outer < 0 {
            return Ok(true);
        }
        cursor = outer;
    }
    let outermost = package.object(cursor)?;
    Ok(outermost.class != 0 && package.object(outermost.class)?.name == "Package")
}

/// Builds the same object path as [`full_path`] when `rel` (`package.path_of(index)`) is already known.
fn full_path_from_rel(package: &Package, index: i32, rel: &str) -> Result<String, PackageError> {
    if index <= 0 || outermost_is_package_or_import(package, index)? {
        Ok(rel.to_string())
    } else {
        Ok(format!("{}.{rel}", package.name))
    }
}

/// Returns `true` when negative import `reference` has no local positive export in its outer chain (so both
/// `in_levels` and `PackageStore::resolve` depend solely on its folded path and class name, independent of which
/// package imported it).
fn is_pure_external_import(package: &Package, reference: i32) -> bool {
    if reference >= 0 {
        return false;
    }
    let mut cur = reference;
    for _ in 0..ow_package::package::MAX_OUTER_DEPTH {
        let Ok(obj) = package.object(cur) else {
            return false;
        };
        if obj.outer == 0 {
            return true;
        }
        if obj.outer > 0 {
            return false;
        }
        cur = obj.outer;
    }
    false
}

/// Pre-parsed tagged properties of an `Engine.StaticMeshComponent` export read purely from `&Package` on worker
/// threads during [`Loader::predecode_level_meshes`]. Any unexpected tag shape or parse error sets `needs_fallback`
/// so [`Loader::placement`] delegates that export to `DefStore::load_export`.
#[derive(Debug, Clone)]
struct PreParsedComponent {
    static_mesh: Option<i32>,
    sets_scale: bool,
    translation: Option<[f32; 3]>,
    rotation: Option<Rotator>,
    scale: Option<f32>,
    scale3d: Option<[f32; 3]>,
    hidden_game: Option<bool>,
    materials: Option<Vec<i32>>,
    dup_flags: [Option<bool>; 7],
    needs_fallback: bool,
}

impl PreParsedComponent {
    fn fallback() -> Self {
        Self {
            static_mesh: None,
            sets_scale: false,
            translation: None,
            rotation: None,
            scale: None,
            scale3d: None,
            hidden_game: None,
            materials: None,
            dup_flags: [None; 7],
            needs_fallback: true,
        }
    }
}

/// Pre-parsed tagged properties of a placed actor export read purely from `&Package` on worker threads.
#[derive(Debug, Clone, Copy)]
struct PreParsedActor {
    location: Option<[f32; 3]>,
    rotation: Option<Rotator>,
    draw_scale: Option<f32>,
    draw_scale3d: Option<[f32; 3]>,
    b_hidden: Option<bool>,
    needs_fallback: bool,
}

impl PreParsedActor {
    fn fallback() -> Self {
        Self {
            location: None,
            rotation: None,
            draw_scale: None,
            draw_scale3d: None,
            b_hidden: None,
            needs_fallback: true,
        }
    }
}

fn parse_fixed_vec3(v: &PropValue) -> Option<[f32; 3]> {
    let PropValue::Struct { ty, fields, .. } = v else {
        return None;
    };
    if !ty.eq_ignore_ascii_case("Vector") {
        return None;
    }
    let x = io_prop_float(fields, "X")?;
    let y = io_prop_float(fields, "Y")?;
    let z = io_prop_float(fields, "Z")?;
    Some([x, y, z])
}

fn parse_fixed_rotator(v: &PropValue) -> Option<Rotator> {
    let PropValue::Struct { ty, fields, .. } = v else {
        return None;
    };
    if !ty.eq_ignore_ascii_case("Rotator") {
        return None;
    }
    let pitch = io_prop_int(fields, "Pitch")?;
    let yaw = io_prop_int(fields, "Yaw")?;
    let roll = io_prop_int(fields, "Roll")?;
    Some(Rotator::new(pitch, yaw, roll))
}

fn parse_component_tags_fast(pkg: &Package, export: i32) -> PreParsedComponent {
    let Ok(tagged) = props::read_tagged(
        pkg,
        export,
        PropertyPrefix::Component.bytes(),
        &MaterialsOnlyTyper,
    ) else {
        return PreParsedComponent::fallback();
    };
    let mut out = PreParsedComponent {
        static_mesh: None,
        sets_scale: false,
        translation: None,
        rotation: None,
        scale: None,
        scale3d: None,
        hidden_game: None,
        materials: None,
        dup_flags: [None; 7],
        needs_fallback: false,
    };
    for entry in &tagged.entries {
        // Exact matches mirroring `own_tags`.
        match (entry.name.as_str(), &entry.value) {
            ("StaticMesh", PropValue::Object(r)) => out.static_mesh = Some(*r),
            ("StaticMesh", _) => {
                out.needs_fallback = true;
                return out;
            }
            ("Scale3D" | "Scale", _) => out.sets_scale = true,
            _ => {}
        }
        // Case-insensitive property decode mirroring `ValueCx::apply_tags`.
        if entry.name.eq_ignore_ascii_case("Translation") {
            if entry.index != 0 {
                out.needs_fallback = true;
                return out;
            }
            let Some(v) = parse_fixed_vec3(&entry.value) else {
                out.needs_fallback = true;
                return out;
            };
            out.translation = Some(v);
        } else if entry.name.eq_ignore_ascii_case("Rotation") {
            if entry.index != 0 {
                out.needs_fallback = true;
                return out;
            }
            let Some(r) = parse_fixed_rotator(&entry.value) else {
                out.needs_fallback = true;
                return out;
            };
            out.rotation = Some(r);
        } else if entry.name.eq_ignore_ascii_case("Scale") {
            if entry.index != 0 {
                out.needs_fallback = true;
                return out;
            }
            let PropValue::Float(f) = entry.value else {
                out.needs_fallback = true;
                return out;
            };
            if !f.is_finite() {
                out.needs_fallback = true;
                return out;
            }
            out.scale = Some(f);
        } else if entry.name.eq_ignore_ascii_case("Scale3D") {
            if entry.index != 0 {
                out.needs_fallback = true;
                return out;
            }
            let Some(v) = parse_fixed_vec3(&entry.value) else {
                out.needs_fallback = true;
                return out;
            };
            out.scale3d = Some(v);
        } else if entry.name.eq_ignore_ascii_case("Materials") {
            if entry.index != 0 {
                out.needs_fallback = true;
                return out;
            }
            let PropValue::Array(items) = &entry.value else {
                out.needs_fallback = true;
                return out;
            };
            let mut refs = Vec::with_capacity(items.len());
            for item in items {
                let PropValue::Object(r) = *item else {
                    out.needs_fallback = true;
                    return out;
                };
                refs.push(r);
            }
            out.materials = Some(refs);
        } else {
            for (slot, flag) in DUPLICATE_FLAGS.iter().enumerate() {
                if entry.name.eq_ignore_ascii_case(flag) {
                    if entry.index != 0 {
                        out.needs_fallback = true;
                        return out;
                    }
                    let PropValue::Bool(b) = entry.value else {
                        out.needs_fallback = true;
                        return out;
                    };
                    out.dup_flags[slot] = Some(b);
                    if slot == 0 {
                        out.hidden_game = Some(b);
                    }
                    break;
                }
            }
        }
    }
    out
}

fn parse_actor_tags_fast(pkg: &Package, export: i32) -> PreParsedActor {
    let Ok(tagged) = props::read_tagged(
        pkg,
        export,
        PropertyPrefix::PlacedActor.bytes(),
        &NoArrayTypes,
    ) else {
        return PreParsedActor::fallback();
    };
    let mut out = PreParsedActor {
        location: None,
        rotation: None,
        draw_scale: None,
        draw_scale3d: None,
        b_hidden: None,
        needs_fallback: false,
    };
    for entry in &tagged.entries {
        if entry.name.eq_ignore_ascii_case("Location") {
            if entry.index != 0 {
                out.needs_fallback = true;
                return out;
            }
            let Some(v) = parse_fixed_vec3(&entry.value) else {
                out.needs_fallback = true;
                return out;
            };
            out.location = Some(v);
        } else if entry.name.eq_ignore_ascii_case("Rotation") {
            if entry.index != 0 {
                out.needs_fallback = true;
                return out;
            }
            let Some(r) = parse_fixed_rotator(&entry.value) else {
                out.needs_fallback = true;
                return out;
            };
            out.rotation = Some(r);
        } else if entry.name.eq_ignore_ascii_case("DrawScale") {
            if entry.index != 0 {
                out.needs_fallback = true;
                return out;
            }
            let PropValue::Float(f) = entry.value else {
                out.needs_fallback = true;
                return out;
            };
            if !f.is_finite() {
                out.needs_fallback = true;
                return out;
            }
            out.draw_scale = Some(f);
        } else if entry.name.eq_ignore_ascii_case("DrawScale3D") {
            if entry.index != 0 {
                out.needs_fallback = true;
                return out;
            }
            let Some(v) = parse_fixed_vec3(&entry.value) else {
                out.needs_fallback = true;
                return out;
            };
            out.draw_scale3d = Some(v);
        } else if entry.name.eq_ignore_ascii_case("bHidden") {
            if entry.index != 0 {
                out.needs_fallback = true;
                return out;
            }
            let PropValue::Bool(b) = entry.value else {
                out.needs_fallback = true;
                return out;
            };
            out.b_hidden = Some(b);
        }
    }
    out
}

/// Cached CDO / archetype defaults for `Engine.StaticMeshComponent` (evaluated once per unique archetype via
/// `DefStore`, then reused across all placed components sharing that archetype).
#[derive(Debug, Clone)]
struct ComponentDefaults {
    pose: ComponentPose,
    hidden_game: bool,
    materials: Vec<Option<ObjRef>>,
    dup_flags: [bool; 7],
}

/// Cached CDO / archetype defaults for placed actor classes (`StaticMeshActor`, `InterpActor`, `WiringActor`,
/// `WillowInteractiveObject`, `PlayerStart`, `Terrain`).
#[derive(Debug, Clone, Copy)]
struct ActorDefaults {
    pose: ActorPose,
    hidden: bool,
}

/// Per-export metadata extracted in parallel for every export under `TheWorld.PersistentLevel.`.
struct LevelExportRecord {
    export: i32,
    class_ref: i32,
    outer: i32,
    path: String,
}

/// Read-only per-level index and pre-parsed tag data built in a single parallel pass over all loaded level packages.
struct PreScannedLevel {
    class_cache: ClassPathCache,
    collection_exports: Vec<i32>,
    level_exports: Vec<LevelExportRecord>,
    preparsed_components: FixedHashMap<i32, PreParsedComponent>,
    preparsed_actors: FixedHashMap<i32, PreParsedActor>,
    preparsed_previews: FixedHashMap<i32, Result<Option<i32>, String>>,
    terrain_component_counts: FixedHashMap<i32, u32>,
    /// First `PackageError` encountered while resolving class or path on an export, if any.
    first_error: Option<(i32, PackageError)>,
}

/// Per-class classification inside [`Loader::level`], cached once per `class_ref` per level package.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LevelExportKind {
    Ignore,
    StaticMeshComponent,
    InstancedStaticMeshComponent,
    Light,
    PlayerStart,
    Terrain,
    Model,
    ModelComponent,
}

/// Bounded worker count for `work_items` independent scene tasks (`1..=MAX_SCENE_WORKERS`; host heuristic,
/// UNVERIFIED).
fn scene_worker_count(work_items: usize) -> usize {
    if work_items <= 1 {
        return 1;
    }
    let cpus = std::thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(1);
    cpus.clamp(1, MAX_SCENE_WORKERS).min(work_items)
}

/// Maps `f` over `items` using up to [`MAX_SCENE_WORKERS`] scoped threads (`std::thread::scope`) with dynamic
/// work-stealing, returning results in the exact input order of `items` (100% deterministic).
fn parallel_map<T, R, F>(items: &[T], f: F) -> Vec<R>
where
    T: Sync,
    R: Send,
    F: Fn(&T) -> R + Sync,
{
    let workers = scene_worker_count(items.len());
    if workers <= 1 {
        return items.iter().map(f).collect();
    }
    let next = AtomicUsize::new(0);
    let f_ref = &f;
    let next_ref = &next;
    let per_worker: Vec<Vec<(usize, R)>> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(move || {
                    let mut local = Vec::new();
                    loop {
                        let idx = next_ref.fetch_add(1, Ordering::Relaxed);
                        if idx >= items.len() {
                            break;
                        }
                        local.push((idx, f_ref(&items[idx])));
                    }
                    local
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
            .collect()
    });
    let mut slots: Vec<Option<R>> = (0..items.len()).map(|_| None).collect();
    for batch in per_worker {
        for (idx, value) in batch {
            slots[idx] = Some(value);
        }
    }
    slots.into_iter().flatten().collect()
}

/// Decodes static mesh exports `(package, export_index)` in parallel using bounded `std::thread::scope` workers
/// (`1..=MAX_SCENE_WORKERS`), returning results in the exact input order of `jobs`.
///
/// Schedules larger mesh exports first (LPT) across the dynamic worker queue to reduce tail latency while preserving
/// exact input order in the returned `Vec`. Pure read-only decoding over shared `Arc<Package>` references;
/// bit-for-bit identical to calling `ow_assets::mesh::read_mesh` serially on each job.
fn decode_meshes_parallel(jobs: &[(Arc<Package>, i32)]) -> Vec<Result<MeshAsset, AssetError>> {
    let workers = scene_worker_count(jobs.len());
    if workers <= 1 {
        return jobs
            .iter()
            .map(|(pkg, export)| {
                read_mesh(
                    pkg,
                    *export,
                    // An ordinary object's prefix, as the tool passes it (`--property-offset 4`).
                    PropertyPrefix::Ordinary.bytes(),
                    &NoArrayTypes,
                )
            })
            .collect();
    }
    // Longest-processing-time-first order by serialized export size (tie-broken by original index).
    let mut order: Vec<usize> = (0..jobs.len()).collect();
    order.sort_by(|&a, &b| {
        let size_a = jobs[a].0.object(jobs[a].1).map_or(0, |e| e.size);
        let size_b = jobs[b].0.object(jobs[b].1).map_or(0, |e| e.size);
        size_b.cmp(&size_a).then_with(|| a.cmp(&b))
    });
    let ordered_results = parallel_map(&order, |&orig_idx| {
        let (pkg, export) = &jobs[orig_idx];
        (
            orig_idx,
            read_mesh(
                pkg,
                *export,
                // An ordinary object's prefix, as the tool passes it (`--property-offset 4`).
                PropertyPrefix::Ordinary.bytes(),
                &NoArrayTypes,
            ),
        )
    });
    let mut slots: Vec<Option<Result<MeshAsset, AssetError>>> = (0..jobs.len()).map(|_| None).collect();
    for (orig_idx, result) in ordered_results {
        slots[orig_idx] = Some(result);
    }
    slots.into_iter().flatten().collect()
}

/// Why a scene could not be loaded at all. A part that cannot be read is not an error: it is a [`Gap`] or an
/// [`Exclusion`] in the scene. This is the scene's error, not the host's: `ow-host` has no crate-wide error type.
#[derive(Debug, Clone, PartialEq)]
pub enum SceneError {
    /// The definition store failed outside one placement (a level-streaming object, a base-class lookup).
    Defs(DefError),
    /// Something the scene needs is not there yet: a store `NotYet` (an unread class layout, say) outside one
    /// placement.
    NotYet(NotYet),
    /// The object space refused a read (a stale handle).
    Heap(HeapError),
    /// A level package could not be loaded (the persistent one, or one a level names).
    Store(StoreError),
    /// A level package's tables could not be read.
    Package(PackageError),
    /// A level-streaming object's `PackageName` is not a package name.
    BadLevelName { level: String, name: String },
    /// A level-streaming object, player start or terrain actor loaded but lacks a property of the expected type.
    Unreadable { object: String, reason: String },
}

impl fmt::Display for SceneError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SceneError::Defs(e) => write!(f, "{e}"),
            SceneError::NotYet(n) => write!(f, "{n}"),
            SceneError::Heap(e) => write!(f, "{e}"),
            SceneError::Store(e) => write!(f, "{e}"),
            SceneError::Package(e) => write!(f, "{e}"),
            SceneError::BadLevelName { level, name } => {
                write!(f, "{level} streams {name:?}, which is not a package name")
            }
            SceneError::Unreadable { object, reason } => write!(f, "{object}: {reason}"),
        }
    }
}

impl std::error::Error for SceneError {}

impl From<DefError> for SceneError {
    /// A store `NotYet` or heap error is the scene's own variant; any other store error is `Defs`.
    fn from(e: DefError) -> Self {
        match e {
            DefError::NotYet(n) => SceneError::NotYet(n),
            DefError::Heap(h) => SceneError::Heap(h),
            other => SceneError::Defs(other),
        }
    }
}

impl From<StoreError> for SceneError {
    fn from(e: StoreError) -> Self {
        SceneError::Store(e)
    }
}

impl From<PackageError> for SceneError {
    fn from(e: PackageError) -> Self {
        SceneError::Package(e)
    }
}

impl From<HeapError> for SceneError {
    fn from(e: HeapError) -> Self {
        SceneError::Heap(e)
    }
}

/// Where the asset decoders read from: the folder holding the install's texture file caches (`.tfc`), which is the
/// cooked package folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneAssets {
    pub tfc_root: PathBuf,
}

impl SceneAssets {
    pub fn new(tfc_root: impl Into<PathBuf>) -> Self {
        SceneAssets {
            tfc_root: tfc_root.into(),
        }
    }
}

/// An export of one of the scene's levels: the level's place in [`Scene::levels`] and the export's index in its file.
/// Ordered by level, then export index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ExportKey {
    pub level: u32,
    pub export: i32,
}

/// One level of the scene.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneLevel {
    /// The level's package name as the streaming object (or the caller) gives it.
    pub name: String,
    pub package: PackageId,
}

/// An actor's serialized pose: `Location`, `Rotation`, `DrawScale`, `DrawScale3D`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ActorPose {
    /// uu.
    pub location: [f32; 3],
    pub rotation: Rotator,
    pub draw_scale: f32,
    pub draw_scale3d: [f32; 3],
}

/// A component's serialized pose relative to its owner: `Translation`, `Rotation`, `Scale`, `Scale3D`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ComponentPose {
    /// uu.
    pub translation: [f32; 3],
    pub rotation: Rotator,
    pub scale: f32,
    pub scale3d: [f32; 3],
}

/// Which scale a collection placement uses: the component's own `Scale3D` and `Scale` when its tags set either,
/// otherwise the collection tail's copy (decision 2026-09-18-04: the running game applied the property where the two
/// disagreed).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScaleSource {
    Component,
    CollectionTail,
}

/// Where a placement is, as serialized.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Pose {
    /// A component of an actor: the world pose is the actor's pose applied to the component's.
    Attached {
        actor: ActorPose,
        component: ComponentPose,
    },
    /// A component of a static mesh collection: the tail's rotation and translation matrix (16 floats as stored,
    /// translation in uu) and the scale `scale_source` names, as `scale3d` times `scale`.
    Collection {
        matrix: [f32; 16],
        scale3d: [f32; 3],
        scale: f32,
        scale_source: ScaleSource,
    },
}

/// The serialized hidden flags of a placement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HiddenFlags {
    /// The component's `HiddenGame`.
    pub hidden_game: bool,
    /// The owner actor's (or collection actor's) `bHidden`.
    pub owner_hidden: bool,
}

/// A static mesh placement.
#[derive(Debug, Clone, PartialEq)]
pub struct Placement {
    /// The component's path in its level's file.
    pub path: String,
    /// The class path of the actor that owns or poses the component.
    pub owner_class: String,
    /// The mesh's object path: a key of [`Scene::meshes`].
    pub mesh: String,
    pub pose: Pose,
    pub hidden: HiddenFlags,
    /// The component's `Materials`, one per section slot: the material's object path, or `None` where the slot is
    /// empty (the mesh's own section material applies).
    pub materials: Vec<Option<String>>,
}

impl Placement {
    /// Hidden by its serialized flags (component `HiddenGame` or owner `bHidden`). A mover's or interactive object's
    /// flag is only its saved state: Kismet, Matinee or mission state may change it in the game (UNVERIFIED here).
    pub fn is_hidden(&self) -> bool {
        self.hidden.hidden_game || self.hidden.owner_hidden
    }

    /// Returns `true` when this placement started hidden by its serialized flags (`HiddenGame`
    /// or owner `bHidden`), including dynamic `Engine.InterpActor` props later unhidden by
    /// `SeqAct_ToggleHidden` or `InterpTrackVisibility` (**UNVERIFIED**).
    pub fn initially_hidden(&self) -> bool {
        self.is_hidden()
    }

    /// Returns `true` when this placement is an initially-hidden dynamic `Engine.InterpActor`
    /// (`owner_hidden && !hidden_game`) retained for live Kismet/Matinee visibility toggling
    /// without altering static collision digests (**UNVERIFIED**).
    pub fn is_dynamic_initially_hidden(&self) -> bool {
        self.owner_class == "Engine.InterpActor"
            && self.hidden.owner_hidden
            && !self.hidden.hidden_game
    }
}

/// Why a component that looked like a placement is not one.
#[derive(Debug, Clone, PartialEq)]
pub enum Exclusion {
    /// The component names no mesh.
    NoStaticMesh,
    /// The component is a mission pickup's editor preview.
    MissionItemPreview,
    /// A second identical component of the same interactive object.
    DuplicateComponent,
    /// The owner's class is not one this module places (its class path).
    UnsupportedOwner(String),
    /// The component's collection actor could not be read (the reason).
    CollectionUnreadable(String),
    /// The component or its owner could not be loaded or read (the error text).
    LoadFailed(String),
}

/// An excluded component, with why.
#[derive(Debug, Clone, PartialEq)]
pub struct Excluded {
    pub path: String,
    pub reason: Exclusion,
}

/// Where an asset export lives: the file the store's identity policy chose for its path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Holder {
    pub package: PackageId,
    /// The holder file's stem.
    pub file: String,
    pub export: i32,
}

/// What `ow-assets` made of a mesh.
#[derive(Debug, Clone, PartialEq)]
pub enum MeshStatus {
    Decoded(MeshAsset),
    /// Not decodable yet (no holder; see [`Scene::gaps`]).
    NotYet(NotYet),
    /// The `ow-assets` reader refused the export (one of its checks).
    Refused(AssetError),
}

/// A mesh the scene draws.
#[derive(Debug, Clone, PartialEq)]
pub struct SceneMesh {
    pub holder: Option<Holder>,
    pub status: MeshStatus,
    /// LOD 0's section materials, by slot: object paths (`None` for a section with no material).
    pub section_materials: Vec<Option<String>>,
}

impl SceneMesh {
    /// LOD 0's triangle count, for a decoded mesh.
    pub fn lod0_triangles(&self) -> Option<u64> {
        match &self.status {
            MeshStatus::Decoded(m) => m.lods.first().map(|l| (l.indices.len() / 3) as u64),
            _ => None,
        }
    }
}

/// What the scene read of a material.
#[derive(Debug, Clone, PartialEq)]
pub enum MaterialStatus {
    Read,
    /// The material or one of its parents is of a class this module does not follow, or the chain is too long.
    NotYet(NotYet),
    /// The material or one of its parents could not be loaded (the error text).
    Failed(String),
}

/// A material a placement or a mesh section names.
#[derive(Debug, Clone, PartialEq)]
pub struct SceneMaterial {
    /// The material's class path.
    pub class: String,
    pub parent: Option<String>,
    /// Every texture the material and its parents name (see the module documentation), with the parameter or
    /// expression that named it: the material's own instance parameters first, then each parent's, then the base
    /// material's expressions. A texture named twice the same way is listed once.
    pub textures: Vec<MaterialTexture>,
    /// The base material's `TwoSided`; `None` where the chain reaches no base material whose class declares it.
    pub two_sided: Option<bool>,
    pub status: MaterialStatus,
}

/// Where a material named a texture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextureSource {
    /// A `TextureParameterValues` entry of the material or of a parent instance.
    Instance,
    /// The `Texture` of an expression of the base `Material`.
    Expression,
}

/// One texture a material names, and how.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaterialTexture {
    /// The texture's object path: a key of [`Scene::textures`].
    pub path: String,
    /// The `ParameterName` of the instance entry, or of the expression where it declares one (a texture sample
    /// parameter); `None` for an expression with no parameter name (or the name `None`).
    pub parameter: Option<String>,
    pub from: TextureSource,
    /// Where in the parent chain the entry was read: 0 for the material itself, 1 for its parent, and so on; an
    /// expression has its base material's depth. A consumer that wants the tool's override order (a child's
    /// parameter replaces its parent's of the same name) reads it from here.
    pub depth: u32,
}

/// A texture a scene material names. Decoded on demand by [`Scene::decode_texture`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneTexture {
    /// The texture's class path.
    pub class: String,
    /// `None`: no installed package exports it (a [`Gap`]).
    pub holder: Option<Holder>,
}

/// A player start actor (any subclass of `Engine.PlayerStart`).
#[derive(Debug, Clone, PartialEq)]
pub struct PlayerStart {
    pub path: String,
    pub class: String,
    pub pose: ActorPose,
}

/// How many light components of one class the levels hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LightCount {
    pub total: u32,
    /// Those held by a `StaticLightCollectionActor`.
    pub in_collections: u32,
}

/// A terrain actor (any subclass of `Engine.Terrain`), named but not decoded.
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainActor {
    pub path: String,
    pub pose: ActorPose,
    /// How many `Engine.TerrainComponent` exports its file holds inside it.
    pub components: u32,
}

/// A level's BSP: its model exports, named but not decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LevelModels {
    /// `Engine.Model` exports under the level.
    pub models: u32,
    /// `Engine.ModelComponent` exports under the level.
    pub components: u32,
}

/// What a [`Gap`] is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum GapPart {
    Mesh,
    Material,
    Texture,
    Terrain,
    Bsp,
    Collection,
}

/// A part of the scene that is not there yet, with the object it concerns. `not_yet.what` is the same text for every
/// gap of one kind, so gaps can be counted by reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gap {
    pub part: GapPart,
    pub object: String,
    pub not_yet: NotYet,
}

/// One `IDT_Switch` ancestor condition from a cooked `InteractiveObjectDefinition.BodyComposition`
/// attachment tree gating a synthesized component placement (**UNVERIFIED** runtime switch order).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BodyCompositionSwitchCondition {
    /// Switch name (`Data.Name`), e.g. `"Glow"`, `"DoorsClosed_NotGlowing"`, `"ButtonSwitch"`.
    pub switch_name: String,
    /// 1-based `Data.BodyCompositionIndex` of the switch node (matches `InstanceState.Data`).
    pub body_composition_index: i32,
    /// Parent switch value (`SwitchIdentifier`) required to activate this branch.
    pub required_value: i32,
    /// Initial switch value resolved from placed `InstanceState.Data` (or definition `Data.Int`,
    /// defaulting to `0`).
    pub initial_value: i32,
}

/// Cooked `BodyComposition` attachment/visibility metadata recorded for a synthesized
/// `WillowInteractiveObject` placement (**UNVERIFIED** against live `Borderlands2.exe`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InteractiveComponentState {
    /// Definition path in its package.
    pub definition: String,
    /// 1-based `Data.BodyCompositionIndex` of this component entry, when listed in `BodyComposition`.
    pub body_composition_index: Option<i32>,
    /// `true` when the component is attached at root (`AttachmentBaseInstanceDataIndex < 0`) with
    /// no switch ancestors, or when the definition has no `BodyComposition` table.
    pub always_visible: bool,
    /// Ancestor `IDT_Switch` conditions (outermost to innermost) that gate this component.
    pub switch_conditions: Vec<BodyCompositionSwitchCondition>,
}

/// Cooked `Engine.SocketComponent` world-space transform resolved for a placed
/// `WillowGame.WillowInteractiveObject` actor via its `InteractiveObjectDefinition`
/// (e.g. `Ep1_WeaponLocker` `"Item1"`..`"Item6"` item sockets; **UNVERIFIED** against live
/// `Borderlands2.exe`).
#[derive(Debug, Clone, PartialEq)]
pub struct InteractiveObjectSocket {
    /// Level index into [`Scene::levels`] where the placed actor lives.
    pub level: u32,
    /// Placed actor path (e.g. `TheWorld.PersistentLevel.WillowInteractiveObject_0`).
    pub actor_path: String,
    /// `InteractiveObjectDefinition` object path in its package.
    pub definition: String,
    /// Export leaf name of the `SocketComponent` (e.g. `SocketComponent_0`).
    pub component_name: String,
    /// Logical socket name from `SocketComponent.SocketName` (e.g. `"Item1"`).
    pub socket_name: String,
    /// Placed actor pose in Unreal world units.
    pub actor_pose: ActorPose,
    /// Socket's local component pose relative to its owner actor.
    pub component_pose: ComponentPose,
    /// Composed world-space position in Unreal units (`[x, y, z]`).
    pub world_location: [f32; 3],
    /// Composed world-space orientation as a UE3 [`Rotator`] (`pitch`, `yaw`, `roll` in 65536/turn).
    pub world_rotation: Rotator,
    /// Composed UE3 affine transform (`component_to_world`).
    pub world_affine: crate::placement::Affine,
}

/// Cooked collision-mode flags read from an `Engine.StaticMesh` export's tagged properties.
///
/// In UE3, `UseSimpleBoxCollision = False` (or `UseSimpleLineCollision = False`) marks hollow or
/// complex meshes (such as cliffs, ship hulls, bridges, ice caves, walkways, and doorways) that
/// should use per-polygon triangle collision rather than a coarse sealing `RB_BodySetup` box/hull.
/// **UNVERIFIED** against the running game's complete collision filter.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StaticMeshCollisionFlags {
    /// `UseSimpleBoxCollision` / `bUseSimpleBoxCollision` tagged bool, if present (`None` = UE3 default `true`).
    pub use_simple_box_collision: Option<bool>,
    /// `UseSimpleLineCollision` / `bUseSimpleLineCollision` tagged bool, if present (`None` = UE3 default `true`).
    pub use_simple_line_collision: Option<bool>,
    /// `UseSimpleRigidBodyCollision` / `bUseSimpleRigidBodyCollision` tagged bool, if present (`None` = UE3 default `true`).
    pub use_simple_rigid_body_collision: Option<bool>,
}

impl StaticMeshCollisionFlags {
    /// Effective `UseSimpleBoxCollision` flag (defaults to `true` when untagged).
    pub fn uses_simple_box_collision(self) -> bool {
        self.use_simple_box_collision.unwrap_or(true)
    }

    /// Effective `UseSimpleLineCollision` flag (defaults to `true` when untagged).
    pub fn uses_simple_line_collision(self) -> bool {
        self.use_simple_line_collision.unwrap_or(true)
    }

    /// True when the mesh explicitly disables simple box or simple line collision and should use
    /// per-polygon triangle collision instead of a coarse `RB_BodySetup` box/hull (**UNVERIFIED**).
    pub fn requires_per_poly_collision(self) -> bool {
        self.use_simple_box_collision == Some(false) || self.use_simple_line_collision == Some(false)
    }
}

/// Strict upper bound on `AkAmbientSound` placements extracted per map (bounded memory/audio budget;
/// **UNVERIFIED** host cap).
pub const MAX_AMBIENT_SOUND_PLACEMENTS: usize = 4096;

/// A cooked 3D ambient audio emitter extracted from `AkAudio.AkAmbientSound` exports (typically inside
/// `*_Audio` streaming sublevels) for spatial 3D ambient loop playback (**UNVERIFIED** against live
/// `Borderlands2.exe`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct AmbientSoundPlacement {
    /// Level index (into [`Scene::levels`]) and `AkAmbientSound` export index.
    pub key: ExportKey,
    /// Owning level package name (e.g. `"Glacial_Audio"`).
    pub level: String,
    /// Full export path inside its level package (e.g. `"TheWorld.PersistentLevel.AkAmbientSound_0"`).
    pub path: String,
    /// Export leaf actor name (e.g. `"AkAmbientSound_0"`).
    pub name: String,
    /// Full UE3 class path of the ambient sound actor.
    pub class: String,
    /// World-space emitter location in Unreal units (`[x, y, z]`, strictly finite).
    pub location: [f32; 3],
    /// Serialized actor pose in uu and rotator units (all float components strictly finite).
    pub pose: ActorPose,
    /// Resolved `PlayEvent` / `AkEvent` leaf name (e.g. `"Ak_Play_Env_Wind_Loop"`), when present.
    pub play_event: Option<String>,
    /// Full resolved `PlayEvent` / `AkEvent` object path, when present.
    pub play_event_path: Option<String>,
    /// Optional `StopEvent` leaf name, when present.
    pub stop_event: Option<String>,
    /// Optional attenuation / draw radius in uu (from actor, `DrawSphereComponent`, `AkComponent`, or
    /// `AkEvent.MaxAttenuationRadius`), strictly finite and positive when present.
    pub radius: Option<f32>,
    /// Whether the emitter auto-plays on spawn (`bAutoPlay` / `bPlayOnSpawn`, defaults to `true` when untagged;
    /// **UNVERIFIED**).
    pub auto_play: bool,
    /// Optional actor `Tag` name (when set and not `"None"`).
    pub tag: Option<String>,
}

/// Category of a runtime-extracted named level anchor actor (`Scene::extract_named_actors`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NamedActorKind {
    WillowWaypoint,
    WillowPopulationPoint,
    InterpActor,
    DecalActor,
}

/// A named placed actor extracted at runtime from a map's loaded level packages (zero hardcoded
/// coordinates; **UNVERIFIED** against live `Borderlands2.exe`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct NamedActorPlacement {
    /// Level index (into [`Scene::levels`]) and export index in that level package.
    pub key: ExportKey,
    /// Owning level package name (e.g. `"Sanctuary_Dynamic"`).
    pub level: String,
    /// Export path inside its level package (e.g. `"TheWorld.PersistentLevel.WillowWaypoint_9"`).
    pub path: String,
    /// Export leaf name (e.g. `"WillowWaypoint_9"`, `"WillowPopulationPoint_40"`, `"InterpActor_13"`).
    pub name: String,
    /// Full UE3 class path of the actor export.
    pub class: String,
    /// Broad anchor kind.
    pub kind: NamedActorKind,
    /// Serialized actor pose in uu and rotator units (all float components strictly finite).
    pub pose: ActorPose,
    /// Optional actor `Tag` name (when set and not `"None"`).
    pub tag: Option<String>,
    /// Actor's serialized `bHidden` flag (`false` when untagged).
    pub hidden: bool,
    /// Optional cylinder trigger/collision radius from a child or referenced `CylinderComponent` (uu, `>= 0`).
    pub collision_radius: Option<f32>,
    /// Optional cylinder trigger/collision half-height from a child or referenced `CylinderComponent` (uu, `>= 0`).
    pub collision_height: Option<f32>,
}

/// A cooked `Engine.DecalActor` + `Engine.DecalComponent` wall/surface decal extracted at runtime
/// from loaded level packages (**UNVERIFIED** UE3 decal projection defaults when properties are untagged).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct DecalPlacement {
    /// Level index (into [`Scene::levels`]) and `DecalActor` export index.
    pub key: ExportKey,
    /// Owning level package name.
    pub level: String,
    /// `DecalActor` export path inside its level package.
    pub actor_path: String,
    /// `DecalComponent` export path inside its level package.
    pub component_path: String,
    /// Resolved `DecalMaterial` object path, when set.
    pub material: Option<String>,
    /// `DecalActor` world pose in uu and rotator units (strictly finite).
    pub pose: ActorPose,
    /// Serialized hidden flags (`DecalComponent.HiddenGame` and `DecalActor.bHidden`).
    pub hidden: HiddenFlags,
    /// Optional actor `Tag` name (when set and not `"None"`).
    pub tag: Option<String>,
    /// Decal projection width in uu (`Default__DecalComponent` fallback `200.0`, **UNVERIFIED**).
    pub width: f32,
    /// Decal projection height in uu (`Default__DecalComponent` fallback `200.0`, **UNVERIFIED**).
    pub height: f32,
    /// Decal projection thickness in uu (`Default__DecalComponent` fallback `10.0`, **UNVERIFIED**).
    pub thickness: f32,
    /// Decal near plane distance in uu (`Default__DecalComponent` fallback `0.0`, **UNVERIFIED**).
    pub near_plane: f32,
    /// Decal far plane distance in uu (`Default__DecalComponent` fallback `300.0`, **UNVERIFIED**).
    pub far_plane: f32,
    /// Decal projection field of view in degrees (`Default__DecalComponent` fallback `80.0`, **UNVERIFIED**).
    pub field_of_view: f32,
    /// Horizontal UV tiling factor (default `1.0`).
    pub tile_x: f32,
    /// Vertical UV tiling factor (default `1.0`).
    pub tile_y: f32,
    /// In-plane decal rotation in degrees (default `0.0`).
    pub decal_rotation: f32,
    /// Optional baked `DecalComponent.HitLocation` (uu, finite).
    pub hit_location: Option<[f32; 3]>,
    /// Optional baked `DecalComponent.HitNormal` (finite).
    pub hit_normal: Option<[f32; 3]>,
    /// Optional baked `DecalComponent.HitTangent` (finite).
    pub hit_tangent: Option<[f32; 3]>,
    /// Optional baked `DecalComponent.HitBinormal` (finite).
    pub hit_binormal: Option<[f32; 3]>,
}

/// A cooked `Engine.SkeletalMeshActor` / `Engine.SkeletalMeshActorMAT` world prop (such as
/// `Sanctuary_Px` cloth banner meshes) extracted at runtime from loaded level packages (**UNVERIFIED**
/// against live `Borderlands2.exe`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct SkeletalActorPlacement {
    /// Level index (into [`Scene::levels`]) and actor export index.
    pub key: ExportKey,
    /// Owning level package name (e.g. `"Sanctuary_Px"`).
    pub level: String,
    /// Actor export path inside its level package.
    pub actor_path: String,
    /// `SkeletalMeshComponent` export path inside its level package.
    pub component_path: String,
    /// Actor class path (e.g. `"Engine.SkeletalMeshActor"`).
    pub actor_class: String,
    /// Resolved `SkeletalMesh` object path.
    pub skeletal_mesh: String,
    /// Export holder of `skeletal_mesh` when found in the scene's loaded level packages.
    pub mesh_holder: Option<Holder>,
    /// Override `Materials` array from `SkeletalMeshComponent` (`None` for empty slots).
    pub materials: Vec<Option<String>>,
    /// Placed actor pose in uu and rotator units.
    pub actor_pose: ActorPose,
    /// Component pose relative to its owner actor.
    pub component_pose: ComponentPose,
    /// Composed world-space UE3 affine transform (`component_to_world`, strictly finite).
    pub world_affine: crate::placement::Affine,
    /// Serialized hidden flags (`SkeletalMeshComponent.HiddenGame` and actor `bHidden`).
    pub hidden: HiddenFlags,
    /// Optional actor `Tag` name (when set and not `"None"`).
    pub tag: Option<String>,
    /// `true` when the component enables cloth simulation (`bEnableClothSimulation == true`).
    pub is_cloth: bool,
}

/// Cooked lighting metadata read from a placed `Engine.StaticMeshComponent`'s tagged properties
/// (`IrrelevantLights`, `bAcceptsLights`, `bAcceptsDynamicLights`).
///
/// Defaults match UE3 `Default__PrimitiveComponent` (`accepts_lights = true`,
/// `accepts_dynamic_lights = true`, empty `irrelevant_lights`; **UNVERIFIED** against live
/// `Borderlands2.exe` for every subclass).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlacementLightingMetadata {
    /// Light GUIDs `(A, B, C, D)` listed in `StaticMeshComponent.IrrelevantLights`.
    pub irrelevant_lights: Vec<[i32; 4]>,
    /// Effective `bAcceptsLights` value (`true` when untagged).
    pub accepts_lights: bool,
    /// Effective `bAcceptsDynamicLights` value (`true` when untagged).
    pub accepts_dynamic_lights: bool,
    /// `true` when `bAcceptsLights` was explicitly tagged on the component export.
    pub accepts_lights_tagged: bool,
    /// `true` when `bAcceptsDynamicLights` was explicitly tagged on the component export.
    pub accepts_dynamic_lights_tagged: bool,
}

impl Default for PlacementLightingMetadata {
    fn default() -> Self {
        Self {
            irrelevant_lights: Vec::new(),
            accepts_lights: true,
            accepts_dynamic_lights: true,
            accepts_lights_tagged: false,
            accepts_dynamic_lights_tagged: false,
        }
    }
}

impl PlacementLightingMetadata {
    /// Returns `true` when `irrelevant_lights` contains at least one light GUID.
    pub fn has_irrelevant_lights(&self) -> bool {
        !self.irrelevant_lights.is_empty()
    }

    /// Returns `true` when `light_guid` is listed in `IrrelevantLights`.
    pub fn is_light_irrelevant(&self, light_guid: [i32; 4]) -> bool {
        self.irrelevant_lights.contains(&light_guid)
    }

    /// Returns `true` when `sun_guid` is present and listed in `IrrelevantLights` (or when
    /// `accepts_lights` is explicitly false).
    pub fn is_sun_occluded(&self, sun_guid: Option<[i32; 4]>) -> bool {
        !self.accepts_lights || sun_guid.is_some_and(|g| self.irrelevant_lights.contains(&g))
    }
}

/// A map's scene. See the module documentation.
#[derive(Debug, Clone, PartialEq)]
pub struct Scene {
    /// The persistent level's package name as given.
    pub map: String,
    /// Where [`Scene::decode_texture`] reads streamed mips from.
    pub assets: SceneAssets,
    pub levels: Vec<SceneLevel>,
    pub placements: OrderedMap<ExportKey, Placement>,
    /// Cooked `BodyComposition` switch/visibility metadata for placements synthesized by
    /// [`Scene::synthesize_interactive_object_definition_placements`]; empty after [`Scene::load`].
    pub interactive_component_states: OrderedMap<ExportKey, InteractiveComponentState>,
    /// Cooked `Engine.SocketComponent` world transforms for placed `WillowInteractiveObject`
    /// actors extracted by [`Scene::synthesize_interactive_object_definition_placements`];
    /// empty after [`Scene::load`].
    pub interactive_object_sockets: Vec<InteractiveObjectSocket>,
    pub excluded: OrderedMap<ExportKey, Excluded>,
    /// By object path, first-seen order.
    pub meshes: OrderedMap<String, SceneMesh>,
    pub materials: OrderedMap<String, SceneMaterial>,
    pub textures: OrderedMap<String, SceneTexture>,
    pub player_starts: OrderedMap<ExportKey, PlayerStart>,
    /// By light component class path, first-seen order.
    pub lights: OrderedMap<String, LightCount>,
    pub terrains: OrderedMap<ExportKey, TerrainActor>,
    /// By level index (into [`Scene::levels`]), for each level with any model export.
    pub models: OrderedMap<u32, LevelModels>,
    pub gaps: Vec<Gap>,
}

impl Scene {
    /// A scene with no level and nothing in it.
    pub fn empty(map: &str, assets: SceneAssets) -> Scene {
        Scene {
            map: map.to_string(),
            assets,
            levels: Vec::new(),
            placements: OrderedMap::new(),
            interactive_component_states: OrderedMap::new(),
            interactive_object_sockets: Vec::new(),
            excluded: OrderedMap::new(),
            meshes: OrderedMap::new(),
            materials: OrderedMap::new(),
            textures: OrderedMap::new(),
            player_starts: OrderedMap::new(),
            lights: OrderedMap::new(),
            terrains: OrderedMap::new(),
            models: OrderedMap::new(),
            gaps: Vec::new(),
        }
    }

    /// Loads map `map` (a persistent level's package name) and every level it streams, through `defs` and `space`
    /// (the same object space on every call to the store). The scene keeps `assets` for [`Scene::decode_texture`];
    /// meshes need none of it. See the module documentation for what is read and how.
    pub fn load(
        defs: &mut DefStore,
        space: &mut ObjectSpace,
        assets: &SceneAssets,
        map: &PackageName,
    ) -> Result<Scene, SceneError> {
        Scene::load_at(defs, space, assets, map, None)
    }

    /// [`Scene::load`] with the persistent level read from `file` when given (review r2 of #675: the file a caller
    /// already selected, so two files whose names differ only in case are not looked up again by name). The levels
    /// it streams are loaded by name as before.
    ///
    /// Outside `#[cfg(test)]`, transparently uses the validated on-disk binary scene cache under
    /// `OPENWILLOW_CACHE_DIR/scene_v1` (or `<repo_root>/local/cache/scene_v1`) unless
    /// `OPENWILLOW_DISABLE_DISK_CACHE` is set, overlays are active, or the cooked root lies under the OS temp dir.
    pub fn load_at(
        defs: &mut DefStore,
        space: &mut ObjectSpace,
        assets: &SceneAssets,
        map: &PackageName,
        file: Option<&std::path::Path>,
    ) -> Result<Scene, SceneError> {
        #[cfg(not(test))]
        if let Some(cache_dir) = auto_scene_cache_dir_for_store(defs) {
            return Scene::load_at_with_cache_dir(defs, space, assets, map, file, Some(&cache_dir));
        }
        Scene::load_at_cold(defs, space, assets, map, file)
    }

    /// Cold uncached scene load (always reads directly from the packages without consulting or writing disk cache).
    fn load_at_cold(
        defs: &mut DefStore,
        space: &mut ObjectSpace,
        assets: &SceneAssets,
        map: &PackageName,
        file: Option<&std::path::Path>,
    ) -> Result<Scene, SceneError> {
        let mut loader = Loader::new(
            defs,
            space,
            Scene::empty(map.as_str(), assets.clone()),
            DetMap::new(),
        );
        loader.levels(map, file)?;
        loader.predecode_level_meshes();
        for level in 0..loader.scene.levels.len() {
            loader.level(level)?;
        }
        Ok(loader.scene)
    }

    /// Loads map `map` using an explicit on-disk binary cache directory (`cache_dir`). Passing `None` runs a cold
    /// load without reading or writing disk cache. Works in both production and `#[cfg(test)]`.
    pub fn load_at_with_cache_dir(
        defs: &mut DefStore,
        space: &mut ObjectSpace,
        assets: &SceneAssets,
        map: &PackageName,
        file: Option<&Path>,
        cache_dir: Option<&Path>,
    ) -> Result<Scene, SceneError> {
        Scene::load_at_with_cache_status(defs, space, assets, map, file, cache_dir).map(|(s, _)| s)
    }

    /// Loads map `map` controlled by [`SceneDiskCacheConfig`].
    pub fn load_at_with_cache_config(
        defs: &mut DefStore,
        space: &mut ObjectSpace,
        assets: &SceneAssets,
        map: &PackageName,
        file: Option<&Path>,
        config: &SceneDiskCacheConfig,
    ) -> Result<Scene, SceneError> {
        let dir = config.enabled.then_some(config.cache_dir.as_path());
        Scene::load_at_with_cache_dir(defs, space, assets, map, file, dir)
    }

    /// Like [`Scene::load_at_with_cache_dir`], also returning `true` when satisfied from a validated binary cache
    /// hit and `false` when a cold load ran.
    pub fn load_at_with_cache_status(
        defs: &mut DefStore,
        space: &mut ObjectSpace,
        assets: &SceneAssets,
        map: &PackageName,
        file: Option<&Path>,
        cache_dir: Option<&Path>,
    ) -> Result<(Scene, bool), SceneError> {
        let Some(cache_dir) = cache_dir else {
            return Scene::load_at_cold(defs, space, assets, map, file).map(|s| (s, false));
        };
        if scene_disk_cache_disabled_by_env() {
            return Scene::load_at_cold(defs, space, assets, map, file).map(|s| (s, false));
        }
        let Some(context_hash) = compute_scene_cache_context_hash(defs, map, file) else {
            return Scene::load_at_cold(defs, space, assets, map, file).map(|s| (s, false));
        };
        let cache_path = scene_cache_file_path(cache_dir, map.as_str(), context_hash);

        if let Ok(scene) = try_load_scene_from_cache(&cache_path, context_hash, defs, assets) {
            return Ok((scene, true));
        }

        let scene = Scene::load_at_cold(defs, space, assets, map, file)?;
        let _ = save_scene_to_cache(&cache_path, context_hash, &scene, defs, file);
        Ok((scene, false))
    }

    /// Convenience one-shot cached loader: opens a [`DefStore`] over `cooked_dir` (`FirstInScanOrder`,
    /// `ParityMode::Off`), creates an [`ObjectSpace`], and loads `map_name` using `cache_dir` (or
    /// [`Scene::default_cache_dir`] when `cache_dir` is `None`).
    pub fn load_at_cached(
        cooked_dir: &Path,
        map_name: &str,
        cache_dir: Option<&Path>,
    ) -> Result<(Scene, DefStore, ObjectSpace), SceneError> {
        let parsed = PackageName::parse(map_name).map_err(|_| SceneError::BadLevelName {
            level: map_name.to_string(),
            name: map_name.to_string(),
        })?;
        let mut defs = DefStore::open(
            cooked_dir.to_path_buf(),
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )?;
        let mut space = ObjectSpace::new();
        let assets = SceneAssets::new(cooked_dir.to_path_buf());
        let default_dir = if cache_dir.is_none() {
            Scene::default_cache_dir()
        } else {
            None
        };
        let effective_dir = cache_dir.or(default_dir.as_deref());
        let scene = Scene::load_at_with_cache_dir(
            &mut defs,
            &mut space,
            &assets,
            &parsed,
            None,
            effective_dir,
        )?;
        Ok((scene, defs, space))
    }

    /// Resolves the default on-disk binary scene cache directory (`OPENWILLOW_CACHE_DIR/scene_v1`, else
    /// `<repo_root>/local/cache/scene_v1`, else OS local cache dir). Strictly returns `None` under `#[cfg(test)]`
    /// or when `OPENWILLOW_DISABLE_DISK_CACHE` is set so unit tests remain hermetic.
    pub fn default_cache_dir() -> Option<PathBuf> {
        if cfg!(test) || scene_disk_cache_disabled_by_env() {
            return None;
        }
        resolve_scene_cache_dir()
    }

    /// Serializes this [`Scene`]'s plain data payload into a deterministic little-endian binary buffer.
    pub fn serialize_binary(&self) -> Result<Vec<u8>, SceneCacheError> {
        encode_scene_payload(self)
    }

    /// Deserializes a [`Scene`] payload produced by [`Scene::serialize_binary`], restoring `assets` and validating
    /// every collection count against strict bounded allocation limits.
    pub fn deserialize_binary(
        bytes: &[u8],
        assets: SceneAssets,
    ) -> Result<Scene, SceneCacheError> {
        decode_scene_payload(bytes, assets)
    }

    /// Computes a deterministic 64-bit fingerprint covering the scene's map identity, geometry counts, and every
    /// source `.upk` file referenced by its levels, meshes, and textures (`(path, file_len, modified_nanos,
    /// small_file_fnv1a <= 256 KiB)`). Produces the exact same value on both cold and disk-cached warm loads,
    /// suitable for keying downstream caches such as
    /// [`crate::movement::collide::CollisionWorld::load_or_build_cached`].
    pub fn source_fingerprint(&self, defs: &DefStore) -> Option<u64> {
        let (hydrate_paths, _) = build_compact_hydrate_table(self, defs).ok()?;
        let mut unique_paths: DetSet<String> = DetSet::new();
        for p in hydrate_paths {
            unique_paths.insert(p);
        }
        let sorted_paths: Vec<String> = unique_paths.into_iter().collect();
        let stamps: Vec<Option<SourceFileStamp>> = if sorted_paths.len() >= 8 {
            parallel_map(&sorted_paths, |p| stamp_source_file(Path::new(p)))
        } else {
            sorted_paths
                .iter()
                .map(|p| stamp_source_file(Path::new(p)))
                .collect()
        };
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        h = fnv1a_update(h, self.map.to_ascii_lowercase().as_bytes());
        h = fnv1a_update(h, &(self.placements.len() as u64).to_le_bytes());
        h = fnv1a_update(h, &(self.meshes.len() as u64).to_le_bytes());
        h = fnv1a_update(h, &(self.terrains.len() as u64).to_le_bytes());
        h = fnv1a_update(h, &(self.models.len() as u64).to_le_bytes());
        h = fnv1a_update(h, &(stamps.len() as u64).to_le_bytes());
        for maybe_entry in stamps {
            let entry = maybe_entry?;
            h = fnv1a_update(
                h,
                normalized_key_for_path(Path::new(&entry.path)).as_bytes(),
            );
            h = fnv1a_update(h, &[0]);
            h = fnv1a_update(h, &entry.file_len.to_le_bytes());
            h = fnv1a_update(h, &entry.modified_nanos.to_le_bytes());
            h = fnv1a_update(h, &[u8::from(entry.has_small_hash)]);
            h = fnv1a_update(h, &entry.small_fnv1a.to_le_bytes());
        }
        Some(h)
    }

    /// Computes a bit-exact 64-bit canonical content digest over every field of this [`Scene`] (every placement,
    /// decoded mesh vertex/index/section, material, texture, player start, light, terrain, BSP model, and gap),
    /// canonicalizing transient `PackageStore` slot IDs to their resolved `(source_path, file, export)` in `defs`.
    pub fn canonical_digest(&self, defs: &DefStore) -> Result<u64, SceneCacheError> {
        let (hydrate_packages, id_to_compact) = build_compact_hydrate_table(self, defs)?;
        let payload = encode_scene_payload_with_remap(self, Some(&id_to_compact))?;
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        h = fnv1a_update(h, &(hydrate_packages.len() as u64).to_le_bytes());
        for p in &hydrate_packages {
            h = fnv1a_update(h, normalized_key_for_path(Path::new(p)).as_bytes());
            h = fnv1a_update(h, &[0]);
        }
        h = fnv1a_update(h, &(payload.len() as u64).to_le_bytes());
        h = fnv1a_update(h, &scene_checksum64(&payload).to_le_bytes());
        Ok(h)
    }

    /// Decodes texture `path` (a key of [`Scene::textures`]) with `ow_assets::texture::read_texture`, from 4 bytes in,
    /// its streamed mips from [`Scene::assets`]. A texture with no holder, or of a class outside [`TEXTURE_CLASSES`]
    /// (a `TextureCube`, say), is `NotYet`.
    ///
    /// `defs` must be the store the scene was loaded with: a holder's package id means nothing in another store,
    /// whose `PackageStore::get` panics on an id it did not hand out.
    pub fn decode_texture(
        &self,
        defs: &DefStore,
        path: &str,
    ) -> Result<TextureAsset, TextureError> {
        let texture = self
            .textures
            .get(path)
            .ok_or_else(|| TextureError::NotInScene(path.to_string()))?;
        let holder = texture
            .holder
            .as_ref()
            .ok_or_else(|| TextureError::NotYet(no_holder("Texture")))?;
        if !is_texture_class(&texture.class) {
            return Err(TextureError::NotYet(texture_class_not_yet()));
        }
        read_texture(
            defs.packages().get(holder.package),
            holder.export,
            // An ordinary object's prefix, as the tool passes it (`--property-offset 4`).
            PropertyPrefix::Ordinary.bytes(),
            &NoArrayTypes,
            &self.assets.tfc_root,
        )
        .map_err(TextureError::Refused)
    }

    /// Registers `texture` at `path` in [`Scene::textures`] when no entry for `path` is present yet, so
    /// [`Scene::decode_texture`] can locate and decode textures discovered outside the material tag walk.
    pub fn register_texture(&mut self, path: String, texture: SceneTexture) {
        if !self.textures.contains_key(path.as_str()) {
            self.textures.insert(path, texture);
        }
    }

    /// Reads cooked complex-collision flags (`UseSimpleBoxCollision`, `UseSimpleLineCollision`,
    /// `UseSimpleRigidBodyCollision`) from the `Engine.StaticMesh` export backing `mesh_path`, if
    /// present in [`Scene::meshes`] with a resolved holder.
    pub fn mesh_collision_flags(
        &self,
        defs: &DefStore,
        mesh_path: &str,
    ) -> Option<StaticMeshCollisionFlags> {
        let holder = self.meshes.get(mesh_path)?.holder.as_ref()?;
        read_static_mesh_collision_flags(defs.packages().get(holder.package), holder.export)
    }

    /// Extracts cooked named level anchors (`WillowWaypoint`, `WillowPopulationPoint`,
    /// `InterpActor`, `DecalActor`) across all loaded levels in deterministic level + export order.
    ///
    /// Actors with non-finite `Location`, `DrawScale`, or `DrawScale3D` are rejected. Zero
    /// hardcoded map coordinates (**UNVERIFIED** against live `Borderlands2.exe`).
    pub fn extract_named_actors(&self, defs: &DefStore) -> Vec<NamedActorPlacement> {
        self.extract_named_actors_excluding(defs, &[])
    }

    /// [`Scene::extract_named_actors`], skipping any level listed in `excluded_levels` (matched
    /// ASCII case-insensitively).
    pub fn extract_named_actors_excluding(
        &self,
        defs: &DefStore,
        excluded_levels: &[String],
    ) -> Vec<NamedActorPlacement> {
        let packages = defs.packages();
        let active_levels: Vec<(u32, String, Arc<Package>)> = self
            .levels
            .iter()
            .enumerate()
            .filter(|(_, level)| {
                !excluded_levels
                    .iter()
                    .any(|ex| ex.eq_ignore_ascii_case(&level.name))
            })
            .map(|(level_idx, level)| {
                (
                    u32::try_from(level_idx).unwrap_or(u32::MAX),
                    level.name.clone(),
                    packages.shared(level.package),
                )
            })
            .collect();
        let per_level = parallel_map(&active_levels, |(level_u32, level_name, pkg)| {
            let mut local = Vec::new();
            let count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);
            let mut class_cache = ClassPathCache::new(pkg);
            // Single pass over exports: index direct child CylinderComponents by outer actor and
            // collect candidate named actors without repeating `pkg.path_of(entry.class)`.
            let mut child_cylinders: FixedHashMap<i32, i32> = FixedHashMap::default();
            let mut candidates: Vec<(i32, String, NamedActorKind)> = Vec::new();
            for export in 1..=count {
                let Ok(entry) = pkg.object(export) else { continue };
                if entry.class == 0 {
                    continue;
                }
                let Ok(cls) = class_cache.resolve(pkg, entry.class) else {
                    continue;
                };
                let class_short = cls.rsplit('.').next().unwrap_or(cls);
                if entry.outer > 0 && class_short.eq_ignore_ascii_case("CylinderComponent") {
                    child_cylinders.entry(entry.outer).or_insert(export);
                }
                if let Some(kind) = classify_named_actor(class_short) {
                    candidates.push((export, cls.to_string(), kind));
                }
            }
            for (export, class, kind) in candidates {
                let Ok(path) = pkg.path_of(export) else { continue };
                if !path.starts_with(LEVEL_PREFIX) || is_default_object_path(&path) {
                    continue;
                }
                let Some(entries) = read_placed_actor_tags(pkg, export) else {
                    continue;
                };
                let Some(pose) = read_actor_pose_strict(&entries) else {
                    continue;
                };
                let tag = io_prop_name_or_str(&entries, "Tag")
                    .filter(|t| !t.is_empty() && !t.eq_ignore_ascii_case("None"))
                    .map(str::to_string);
                let hidden = io_prop_bool(&entries, "bHidden").unwrap_or(false);
                let cyl_exp = io_prop_object(&entries, "CollisionComponent")
                    .filter(|&r| r > 0)
                    .or_else(|| child_cylinders.get(&export).copied());
                let (collision_radius, collision_height) = cyl_exp
                    .and_then(|c| read_cylinder_dimensions(pkg, c))
                    .unwrap_or((None, None));
                let name = path.rsplit('.').next().unwrap_or(&path).to_string();
                local.push(NamedActorPlacement {
                    key: ExportKey {
                        level: *level_u32,
                        export,
                    },
                    level: level_name.clone(),
                    path,
                    name,
                    class,
                    kind,
                    pose,
                    tag,
                    hidden,
                    collision_radius,
                    collision_height,
                });
            }
            local
        });
        let total: usize = per_level.iter().map(Vec::len).sum();
        let mut out = Vec::with_capacity(total);
        for batch in per_level {
            out.extend(batch);
        }
        out
    }

    /// Finds the first cooked [`NamedActorPlacement`] matching `name_or_path` (matches leaf actor
    /// name like `"WillowWaypoint_9"`, full export path like
    /// `"TheWorld.PersistentLevel.WillowWaypoint_9"`, or `"<Level>:<Path>"`, ASCII
    /// case-insensitively).
    pub fn find_named_actor(
        &self,
        defs: &DefStore,
        name_or_path: &str,
    ) -> Option<NamedActorPlacement> {
        let needle = name_or_path.trim();
        if needle.is_empty() {
            return None;
        }
        self.extract_named_actors(defs).into_iter().find(|a| {
            a.name.eq_ignore_ascii_case(needle)
                || a.path.eq_ignore_ascii_case(needle)
                || needle
                    .split_once(':')
                    .is_some_and(|(lvl, rest)| {
                        a.level.eq_ignore_ascii_case(lvl)
                            && (a.path.eq_ignore_ascii_case(rest)
                                || a.name.eq_ignore_ascii_case(rest))
                    })
        })
    }

    /// Extracts cooked `AkAudio.AkAmbientSound` 3D ambient audio emitter placements across all loaded levels
    /// (including `*_Audio` streaming sublevels) in deterministic level + export order, bounded by
    /// [`MAX_AMBIENT_SOUND_PLACEMENTS`]. Zero hardcoded coordinates (**UNVERIFIED** against live
    /// `Borderlands2.exe`).
    pub fn extract_ambient_sound_placements(&self, defs: &DefStore) -> Vec<AmbientSoundPlacement> {
        self.extract_ambient_sound_placements_excluding(defs, &[])
    }

    /// [`Scene::extract_ambient_sound_placements`], skipping any level listed in `excluded_levels` (matched
    /// ASCII case-insensitively).
    pub fn extract_ambient_sound_placements_excluding(
        &self,
        defs: &DefStore,
        excluded_levels: &[String],
    ) -> Vec<AmbientSoundPlacement> {
        let packages = defs.packages();
        let active_levels: Vec<(u32, String, Arc<Package>)> = self
            .levels
            .iter()
            .enumerate()
            .filter(|(_, level)| {
                !excluded_levels
                    .iter()
                    .any(|ex| ex.eq_ignore_ascii_case(&level.name))
            })
            .map(|(level_idx, level)| {
                (
                    u32::try_from(level_idx).unwrap_or(u32::MAX),
                    level.name.clone(),
                    packages.shared(level.package),
                )
            })
            .collect();

        let per_level = parallel_map(&active_levels, |(level_u32, level_name, pkg)| {
            let mut local = Vec::new();
            let count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);
            let mut class_cache = ClassPathCache::new(pkg);
            let mut child_ak_comps: FixedHashMap<i32, i32> = FixedHashMap::default();
            let mut child_spheres: FixedHashMap<i32, i32> = FixedHashMap::default();
            let mut child_cylinders: FixedHashMap<i32, i32> = FixedHashMap::default();
            let mut candidates: Vec<(i32, String)> = Vec::new();

            for export in 1..=count {
                let Ok(entry) = pkg.object(export) else { continue };
                if entry.class == 0 {
                    continue;
                }
                let Ok(cls) = class_cache.resolve(pkg, entry.class) else {
                    continue;
                };
                let short = cls.rsplit('.').next().unwrap_or(cls);
                if entry.outer > 0 {
                    if short.eq_ignore_ascii_case("AkComponent")
                        || short.eq_ignore_ascii_case("WillowAkComponent")
                    {
                        child_ak_comps.entry(entry.outer).or_insert(export);
                    } else if short.eq_ignore_ascii_case("DrawSphereComponent")
                        || short.eq_ignore_ascii_case("DrawSoundRadiusComponent")
                    {
                        child_spheres.entry(entry.outer).or_insert(export);
                    } else if short.eq_ignore_ascii_case("CylinderComponent") {
                        child_cylinders.entry(entry.outer).or_insert(export);
                    }
                }
                if short.eq_ignore_ascii_case("AkAmbientSound")
                    || short.eq_ignore_ascii_case("WillowAkAmbientSound")
                {
                    candidates.push((export, cls.to_string()));
                }
            }

            let resolve_event_ref = |r: i32| -> Option<(String, String, Option<f32>)> {
                if r == 0 {
                    return None;
                }
                let ev_path = pkg.path_of(r).ok()?;
                let leaf = ev_path.rsplit('.').next().unwrap_or(&ev_path).to_string();
                if leaf.is_empty() || leaf.eq_ignore_ascii_case("None") {
                    return None;
                }
                let ev_radius = if r > 0 {
                    props::read_tagged(pkg, r, PropertyPrefix::Ordinary.bytes(), &NoArrayTypes)
                        .ok()
                        .and_then(|t| {
                            ["MaxAttenuationRadius", "AttenuationRadius", "Radius"]
                                .into_iter()
                                .find_map(|p| io_prop_float(&t.entries, p))
                                .filter(|v| v.is_finite() && *v > 0.0)
                        })
                } else {
                    None
                };
                Some((leaf, ev_path, ev_radius))
            };

            let read_comp_radius = |comp_exp: i32| -> Option<f32> {
                let tagged =
                    props::read_tagged(pkg, comp_exp, PropertyPrefix::Component.bytes(), &NoArrayTypes).ok()?;
                [
                    "SphereRadius",
                    "MaxAttenuationRadius",
                    "AttenuationRadius",
                    "Radius",
                    "MaxRadius",
                    "CollisionRadius",
                ]
                .into_iter()
                .find_map(|p| io_prop_float(&tagged.entries, p))
                .filter(|v| v.is_finite() && *v > 0.0)
            };

            for (export, class) in candidates {
                if local.len() >= MAX_AMBIENT_SOUND_PLACEMENTS {
                    break;
                }
                let Ok(path) = pkg.path_of(export) else { continue };
                if !path.starts_with(LEVEL_PREFIX) || is_default_object_path(&path) {
                    continue;
                }
                let Some(entries) = read_placed_actor_tags(pkg, export) else {
                    continue;
                };
                let Some(pose) = read_actor_pose_strict(&entries) else {
                    continue;
                };

                // Optional child/referenced AkComponent for component-hosted PlayEvent / attenuation fields.
                let ak_comp_exp = io_prop_object(&entries, "AkComponent")
                    .filter(|&r| r > 0)
                    .or_else(|| child_ak_comps.get(&export).copied());
                let ak_comp_entries = ak_comp_exp.and_then(|c| {
                    props::read_tagged(pkg, c, PropertyPrefix::Component.bytes(), &NoArrayTypes)
                        .ok()
                        .map(|t| t.entries)
                });

                let play_ref = ["PlayEvent", "AkEvent", "AmbientEvent", "SoundEvent"]
                    .into_iter()
                    .find_map(|p| io_prop_object(&entries, p))
                    .or_else(|| {
                        ak_comp_entries.as_deref().and_then(|ce| {
                            ["PlayEvent", "AkEvent", "AmbientEvent", "SoundEvent"]
                                .into_iter()
                                .find_map(|p| io_prop_object(ce, p))
                        })
                    });
                let (play_event, play_event_path, event_radius) = match play_ref.and_then(resolve_event_ref) {
                    Some((leaf, full, r)) => (Some(leaf), Some(full), r),
                    None => (None, None, None),
                };

                let stop_event = io_prop_object(&entries, "StopEvent")
                    .or_else(|| ak_comp_entries.as_deref().and_then(|ce| io_prop_object(ce, "StopEvent")))
                    .and_then(resolve_event_ref)
                    .map(|(leaf, _, _)| leaf);

                let actor_radius = ["Radius", "AttenuationRadius", "MaxAttenuationRadius", "MaxRadius", "SphereRadius"]
                    .into_iter()
                    .find_map(|p| io_prop_float(&entries, p))
                    .filter(|v| v.is_finite() && *v > 0.0);

                let comp_radius = ak_comp_entries
                    .as_deref()
                    .and_then(|ce| {
                        ["MaxAttenuationRadius", "AttenuationRadius", "Radius", "MaxRadius", "SphereRadius"]
                            .into_iter()
                            .find_map(|p| io_prop_float(ce, p))
                            .filter(|v| v.is_finite() && *v > 0.0)
                    })
                    .or_else(|| child_spheres.get(&export).copied().and_then(read_comp_radius))
                    .or_else(|| child_cylinders.get(&export).copied().and_then(read_comp_radius));

                let radius = actor_radius.or(comp_radius).or(event_radius);
                let auto_play = io_prop_bool(&entries, "bAutoPlay")
                    .or_else(|| io_prop_bool(&entries, "bPlayOnSpawn"))
                    .or_else(|| ak_comp_entries.as_deref().and_then(|ce| io_prop_bool(ce, "bAutoPlay")))
                    .unwrap_or(true);
                let tag = io_prop_name_or_str(&entries, "Tag")
                    .filter(|t| !t.is_empty() && !t.eq_ignore_ascii_case("None"))
                    .map(str::to_string);
                let name = path.rsplit('.').next().unwrap_or(&path).to_string();

                local.push(AmbientSoundPlacement {
                    key: ExportKey {
                        level: *level_u32,
                        export,
                    },
                    level: level_name.clone(),
                    path,
                    name,
                    class,
                    location: pose.location,
                    pose,
                    play_event,
                    play_event_path,
                    stop_event,
                    radius,
                    auto_play,
                    tag,
                });
            }
            local
        });

        let mut out = Vec::new();
        for batch in per_level {
            for item in batch {
                if out.len() >= MAX_AMBIENT_SOUND_PLACEMENTS {
                    return out;
                }
                out.push(item);
            }
        }
        out
    }

    /// Extracts cooked `Engine.DecalActor` + `Engine.DecalComponent` placements across all loaded
    /// levels in deterministic level + export order (**UNVERIFIED** fallback defaults for untagged
    /// `DecalComponent` projection dimensions).
    pub fn extract_decals(&self, defs: &DefStore) -> Vec<DecalPlacement> {
        self.extract_decals_excluding(defs, &[])
    }

    /// [`Scene::extract_decals`], skipping any level listed in `excluded_levels` (matched ASCII
    /// case-insensitively).
    pub fn extract_decals_excluding(
        &self,
        defs: &DefStore,
        excluded_levels: &[String],
    ) -> Vec<DecalPlacement> {
        // Public UE3 Default__DecalComponent fallback dimensions (UNVERIFIED on live BL2).
        const DEFAULT_WIDTH: f32 = 200.0;
        const DEFAULT_HEIGHT: f32 = 200.0;
        const DEFAULT_THICKNESS: f32 = 10.0;
        const DEFAULT_NEAR_PLANE: f32 = 0.0;
        const DEFAULT_FAR_PLANE: f32 = 300.0;
        const DEFAULT_FOV: f32 = 80.0;

        let packages = defs.packages();
        let active_levels: Vec<(u32, String, Arc<Package>)> = self
            .levels
            .iter()
            .enumerate()
            .filter(|(_, level)| {
                !excluded_levels
                    .iter()
                    .any(|ex| ex.eq_ignore_ascii_case(&level.name))
            })
            .map(|(level_idx, level)| {
                (
                    u32::try_from(level_idx).unwrap_or(u32::MAX),
                    level.name.clone(),
                    packages.shared(level.package),
                )
            })
            .collect();
        let per_level = parallel_map(&active_levels, |(level_u32, level_name, pkg)| {
            let mut local = Vec::new();
            let count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);
            let mut class_cache = ClassPathCache::new(pkg);
            let mut child_decals: FixedHashMap<i32, i32> = FixedHashMap::default();
            let mut decal_actors: Vec<i32> = Vec::new();
            for export in 1..=count {
                let Ok(entry) = pkg.object(export) else { continue };
                if entry.class == 0 {
                    continue;
                }
                let Ok(cls) = class_cache.resolve(pkg, entry.class) else {
                    continue;
                };
                let short = cls.rsplit('.').next().unwrap_or(cls);
                if entry.outer > 0 && short.eq_ignore_ascii_case("DecalComponent") {
                    child_decals.entry(entry.outer).or_insert(export);
                } else if short.eq_ignore_ascii_case("DecalActor") {
                    decal_actors.push(export);
                }
            }

            for export in decal_actors {
                let Ok(actor_path) = pkg.path_of(export) else { continue };
                if !actor_path.starts_with(LEVEL_PREFIX) || is_default_object_path(&actor_path) {
                    continue;
                }
                let Some(actor_entries) = read_placed_actor_tags(pkg, export) else {
                    continue;
                };
                let Some(pose) = read_actor_pose_strict(&actor_entries) else {
                    continue;
                };
                let owner_hidden = io_prop_bool(&actor_entries, "bHidden").unwrap_or(false);
                let tag = io_prop_name_or_str(&actor_entries, "Tag")
                    .filter(|t| !t.is_empty() && !t.eq_ignore_ascii_case("None"))
                    .map(str::to_string);

                let comp_exp = io_prop_object(&actor_entries, "Decal")
                    .filter(|&r| r > 0)
                    .or_else(|| child_decals.get(&export).copied());
                let Some(comp_exp) = comp_exp else {
                    continue;
                };
                let Ok(comp_entry) = pkg.object(comp_exp) else { continue };
                if comp_entry.class == 0 {
                    continue;
                }
                let Ok(comp_cls) = class_cache.resolve(pkg, comp_entry.class) else {
                    continue;
                };
                if !comp_cls
                    .rsplit('.')
                    .next()
                    .is_some_and(|c| c.eq_ignore_ascii_case("DecalComponent"))
                {
                    continue;
                }
                let Ok(component_path) = pkg.path_of(comp_exp) else { continue };
                let Ok(comp_stream) = props::read_tagged(
                    pkg,
                    comp_exp,
                    PropertyPrefix::Component.bytes(),
                    &NoArrayTypes,
                ) else {
                    continue;
                };
                let comp_entries = &comp_stream.entries;
                let Some(width) = strict_prop_nonneg_float(comp_entries, "Width", DEFAULT_WIDTH)
                else {
                    continue;
                };
                let Some(height) = strict_prop_nonneg_float(comp_entries, "Height", DEFAULT_HEIGHT)
                else {
                    continue;
                };
                let Some(thickness) =
                    strict_prop_nonneg_float(comp_entries, "Thickness", DEFAULT_THICKNESS)
                else {
                    continue;
                };
                let Some(near_plane) =
                    strict_prop_nonneg_float(comp_entries, "NearPlane", DEFAULT_NEAR_PLANE)
                else {
                    continue;
                };
                let Some(far_plane) =
                    strict_prop_nonneg_float(comp_entries, "FarPlane", DEFAULT_FAR_PLANE)
                else {
                    continue;
                };
                let Some(field_of_view) =
                    strict_prop_nonneg_float(comp_entries, "FieldOfView", DEFAULT_FOV)
                else {
                    continue;
                };
                let Some(tile_x) = strict_prop_float(comp_entries, "TileX", 1.0) else {
                    continue;
                };
                let Some(tile_y) = strict_prop_float(comp_entries, "TileY", 1.0) else {
                    continue;
                };
                let Some(decal_rotation) = strict_prop_float(comp_entries, "DecalRotation", 0.0)
                else {
                    continue;
                };
                let Ok(hit_location) = strict_prop_opt_vec3(comp_entries, "HitLocation") else {
                    continue;
                };
                let Ok(hit_normal) = strict_prop_opt_vec3(comp_entries, "HitNormal") else {
                    continue;
                };
                let Ok(hit_tangent) = strict_prop_opt_vec3(comp_entries, "HitTangent") else {
                    continue;
                };
                let Ok(hit_binormal) = strict_prop_opt_vec3(comp_entries, "HitBinormal") else {
                    continue;
                };
                let material = io_prop_object(comp_entries, "DecalMaterial")
                    .filter(|&r| r != 0)
                    .and_then(|r| full_path(pkg, r).ok());
                let hidden_game = io_prop_bool(comp_entries, "HiddenGame").unwrap_or(false);

                local.push(DecalPlacement {
                    key: ExportKey {
                        level: *level_u32,
                        export,
                    },
                    level: level_name.clone(),
                    actor_path,
                    component_path,
                    material,
                    pose,
                    hidden: HiddenFlags {
                        hidden_game,
                        owner_hidden,
                    },
                    tag,
                    width,
                    height,
                    thickness,
                    near_plane,
                    far_plane,
                    field_of_view,
                    tile_x,
                    tile_y,
                    decal_rotation,
                    hit_location,
                    hit_normal,
                    hit_tangent,
                    hit_binormal,
                });
            }
            local
        });
        let total: usize = per_level.iter().map(Vec::len).sum();
        let mut out = Vec::with_capacity(total);
        for batch in per_level {
            out.extend(batch);
        }
        out
    }

    /// Extracts cooked placed `Engine.SkeletalMeshActor` / `Engine.SkeletalMeshActorMAT` world
    /// props (such as `Sanctuary_Px` cloth banner meshes) across all loaded levels in deterministic
    /// level + export order (**UNVERIFIED** against live `Borderlands2.exe`).
    pub fn extract_skeletal_actors(&self, defs: &DefStore) -> Vec<SkeletalActorPlacement> {
        self.extract_skeletal_actors_excluding(defs, &[])
    }

    /// [`Scene::extract_skeletal_actors`], skipping any level listed in `excluded_levels` (matched
    /// ASCII case-insensitively).
    pub fn extract_skeletal_actors_excluding(
        &self,
        defs: &DefStore,
        excluded_levels: &[String],
    ) -> Vec<SkeletalActorPlacement> {
        let packages = defs.packages();
        let all_levels: Vec<(u32, String, PackageId, Arc<Package>, bool)> = self
            .levels
            .iter()
            .enumerate()
            .map(|(level_idx, level)| {
                let excluded = excluded_levels
                    .iter()
                    .any(|ex| ex.eq_ignore_ascii_case(&level.name));
                (
                    u32::try_from(level_idx).unwrap_or(u32::MAX),
                    level.name.clone(),
                    level.package,
                    packages.shared(level.package),
                    excluded,
                )
            })
            .collect();

        // Single parallel pass across all loaded scene levels: index SkeletalMesh exports (all
        // levels, so cross-level imports resolve without disk I/O), direct child
        // SkeletalMeshComponents, and candidate SkeletalMeshActor / SkeletalMeshActorMAT exports.
        struct SkelLevelScan {
            mesh_entries: Vec<(String, Holder)>,
            child_skel_comps: FixedHashMap<i32, i32>,
            actor_candidates: Vec<(i32, String)>,
        }
        let scans = parallel_map(&all_levels, |(_, _, pid, pkg, excluded)| {
            let mut mesh_entries = Vec::new();
            let mut child_skel_comps: FixedHashMap<i32, i32> = FixedHashMap::default();
            let mut actor_candidates = Vec::new();
            let mut class_cache = ClassPathCache::new(pkg);
            let count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);
            for export in 1..=count {
                let Ok(entry) = pkg.object(export) else { continue };
                if entry.class == 0 {
                    continue;
                }
                let Ok(cls) = class_cache.resolve(pkg, entry.class) else {
                    continue;
                };
                let short = cls.rsplit('.').next().unwrap_or(cls);
                if short.eq_ignore_ascii_case("SkeletalMesh") {
                    let holder = Holder {
                        package: *pid,
                        file: pkg.name.clone(),
                        export,
                    };
                    if let Ok(rel) = pkg.path_of(export) {
                        let rel_lower = rel.to_ascii_lowercase();
                        mesh_entries.push((rel_lower, holder.clone()));
                        if let Ok(full) = full_path_from_rel(pkg, export, &rel) {
                            mesh_entries.push((full.to_ascii_lowercase(), holder));
                        }
                    }
                } else if !*excluded {
                    if entry.outer > 0 && short.eq_ignore_ascii_case("SkeletalMeshComponent") {
                        child_skel_comps.entry(entry.outer).or_insert(export);
                    } else if short.eq_ignore_ascii_case("SkeletalMeshActor")
                        || short.eq_ignore_ascii_case("SkeletalMeshActorMAT")
                    {
                        actor_candidates.push((export, cls.to_string()));
                    }
                }
            }
            SkelLevelScan {
                mesh_entries,
                child_skel_comps,
                actor_candidates,
            }
        });

        let mut skel_mesh_holders: FixedHashMap<String, Holder> = FixedHashMap::default();
        for scan in &scans {
            for (key, holder) in &scan.mesh_entries {
                skel_mesh_holders
                    .entry(key.clone())
                    .or_insert_with(|| holder.clone());
            }
        }

        let work: Vec<(u32, String, PackageId, Arc<Package>, FixedHashMap<i32, i32>, Vec<(i32, String)>)> =
            all_levels
                .into_iter()
                .zip(scans)
                .filter(|((_, _, _, _, excluded), scan)| !*excluded && !scan.actor_candidates.is_empty())
                .map(|((lvl_u32, lvl_name, pid, pkg, _), scan)| {
                    (
                        lvl_u32,
                        lvl_name,
                        pid,
                        pkg,
                        scan.child_skel_comps,
                        scan.actor_candidates,
                    )
                })
                .collect();

        let per_level = parallel_map(
            &work,
            |(level_u32, level_name, pid, pkg, child_skel_comps, actor_candidates)| {
                let mut local = Vec::new();
                for (export, actor_class) in actor_candidates {
                    let Ok(actor_path) = pkg.path_of(*export) else { continue };
                    if !actor_path.starts_with(LEVEL_PREFIX) || is_default_object_path(&actor_path) {
                        continue;
                    }
                    let Some(actor_entries) = read_placed_actor_tags(pkg, *export) else {
                        continue;
                    };
                    let Some(actor_pose) = read_actor_pose_strict(&actor_entries) else {
                        continue;
                    };
                    let owner_hidden = io_prop_bool(&actor_entries, "bHidden").unwrap_or(false);
                    let tag = io_prop_name_or_str(&actor_entries, "Tag")
                        .filter(|t| !t.is_empty() && !t.eq_ignore_ascii_case("None"))
                        .map(str::to_string);

                    let comp_exp = io_prop_object(&actor_entries, "SkeletalMeshComponent")
                        .filter(|&r| r > 0)
                        .or_else(|| child_skel_comps.get(export).copied());
                    let Some(comp_exp) = comp_exp else {
                        continue;
                    };
                    let Ok(component_path) = pkg.path_of(comp_exp) else { continue };
                    let Ok(comp_stream) = props::read_tagged(
                        pkg,
                        comp_exp,
                        PropertyPrefix::Component.bytes(),
                        &MaterialsOnlyTyper,
                    ) else {
                        continue;
                    };
                    let comp_entries = &comp_stream.entries;
                    let Some(mesh_ref) =
                        io_prop_object(comp_entries, "SkeletalMesh").filter(|&r| r != 0)
                    else {
                        continue;
                    };
                    let Ok(skeletal_mesh) = full_path(pkg, mesh_ref) else {
                        continue;
                    };
                    let mesh_holder = if mesh_ref > 0 {
                        Some(Holder {
                            package: *pid,
                            file: pkg.name.clone(),
                            export: mesh_ref,
                        })
                    } else {
                        let lower = skeletal_mesh.to_ascii_lowercase();
                        skel_mesh_holders.get(&lower).cloned().or_else(|| {
                            pkg.path_of(mesh_ref).ok().and_then(|p| {
                                skel_mesh_holders.get(&p.to_ascii_lowercase()).cloned()
                            })
                        })
                    };
                    let Some(component_pose) = read_component_pose_strict(comp_entries) else {
                        continue;
                    };
                    let actor_pl = crate::placement::Placement::new(
                        actor_pose.location,
                        actor_pose.rotation,
                        actor_pose.draw_scale,
                        actor_pose.draw_scale3d,
                    );
                    let comp_pl = crate::placement::Placement::new(
                        component_pose.translation,
                        component_pose.rotation,
                        component_pose.scale,
                        component_pose.scale3d,
                    );
                    let Some(world_affine) =
                        crate::placement::component_to_world(&comp_pl, &actor_pl)
                    else {
                        continue;
                    };
                    if !world_affine.is_finite() {
                        continue;
                    }
                    let materials = io_prop_object_array(comp_entries, "Materials")
                        .into_iter()
                        .map(|r| {
                            if r == 0 {
                                None
                            } else {
                                full_path(pkg, r).ok()
                            }
                        })
                        .collect();
                    let hidden_game = io_prop_bool(comp_entries, "HiddenGame").unwrap_or(false);
                    let mesh_lower = skeletal_mesh.to_ascii_lowercase();
                    let is_cloth = io_prop_bool(comp_entries, "bEnableClothSimulation")
                        == Some(true)
                        || io_prop_bool(comp_entries, "bEnableClothBendConstraints") == Some(true)
                        || mesh_lower.contains("cloth")
                        || mesh_lower.contains("banner");

                    local.push(SkeletalActorPlacement {
                        key: ExportKey {
                            level: *level_u32,
                            export: *export,
                        },
                        level: level_name.clone(),
                        actor_path,
                        component_path,
                        actor_class: actor_class.clone(),
                        skeletal_mesh,
                        mesh_holder,
                        materials,
                        actor_pose,
                        component_pose,
                        world_affine,
                        hidden: HiddenFlags {
                            hidden_game,
                            owner_hidden,
                        },
                        tag,
                        is_cloth,
                    });
                }
                local
            },
        );
        let total: usize = per_level.iter().map(Vec::len).sum();
        let mut out = Vec::with_capacity(total);
        for batch in per_level {
            out.extend(batch);
        }
        out
    }

    /// Reads cooked lighting metadata (`IrrelevantLights`, `bAcceptsLights`,
    /// `bAcceptsDynamicLights`) for a single placement `key` in [`Scene::placements`].
    ///
    /// Returns `None` if `key` is not in [`Scene::placements`], or default metadata for synthesized
    /// placements (`key.export <= 0`).
    pub fn placement_lighting(
        &self,
        defs: &DefStore,
        key: ExportKey,
    ) -> Option<PlacementLightingMetadata> {
        if !self.placements.contains_key(&key) {
            return None;
        }
        if key.export <= 0 {
            return Some(PlacementLightingMetadata::default());
        }
        let level = self.levels.get(key.level as usize)?;
        read_component_lighting_metadata(defs.packages().get(level.package), key.export)
    }

    /// Extracts cooked lighting metadata (`IrrelevantLights`, `bAcceptsLights`,
    /// `bAcceptsDynamicLights`) for every placement in [`Scene::placements`] in deterministic
    /// placement order.
    pub fn extract_placement_lighting(
        &self,
        defs: &DefStore,
    ) -> OrderedMap<ExportKey, PlacementLightingMetadata> {
        let packages = defs.packages();
        let level_pkgs: Vec<Arc<Package>> = self
            .levels
            .iter()
            .map(|l| packages.shared(l.package))
            .collect();
        let keys: Vec<ExportKey> = self.placements.keys().copied().collect();
        let decoded = parallel_map(&keys, |&key| {
            if key.export <= 0 {
                return Some(PlacementLightingMetadata::default());
            }
            let pkg = level_pkgs.get(key.level as usize)?;
            read_component_lighting_metadata(pkg, key.export)
        });
        let mut out = OrderedMap::new();
        for (key, meta) in keys.into_iter().zip(decoded) {
            if let Some(meta) = meta {
                out.insert(key, meta);
            }
        }
        out
    }

    /// Returns the first cooked [`InteractiveObjectSocket`] whose `definition` path contains
    /// `definition_substr` and whose `socket_name` matches `socket_name` (both ASCII
    /// case-insensitive).
    pub fn interactive_object_socket(
        &self,
        definition_substr: &str,
        socket_name: &str,
    ) -> Option<&InteractiveObjectSocket> {
        let def_needle = definition_substr.to_ascii_lowercase();
        self.interactive_object_sockets.iter().find(|s| {
            s.definition.to_ascii_lowercase().contains(&def_needle)
                && s.socket_name.eq_ignore_ascii_case(socket_name)
        })
    }

    /// Returns all cooked [`InteractiveObjectSocket`] entries whose `definition` path contains
    /// `definition_substr` (ASCII case-insensitive), in deterministic scene order.
    pub fn interactive_object_sockets_for_definition(
        &self,
        definition_substr: &str,
    ) -> Vec<&InteractiveObjectSocket> {
        let def_needle = definition_substr.to_ascii_lowercase();
        self.interactive_object_sockets
            .iter()
            .filter(|s| s.definition.to_ascii_lowercase().contains(&def_needle))
            .collect()
    }

    /// Synthesizes static-mesh [`Placement`]s for placed `WillowGame.WillowInteractiveObject` actors
    /// whose visual `StaticMeshComponent`s live under their `InteractiveObjectDefinition` rather than
    /// directly under the actor in `TheWorld.PersistentLevel` (e.g. `Ep1_WeaponLocker` gun cabinet,
    /// `GenericButton` breaker switch, `Bank_Igloo`, `ClaptrapsSecretStash_Igloo`).
    ///
    /// Respects cooked component visibility flags (`HiddenGame` / `bHidden`) and evaluates the
    /// definition's cooked `BodyComposition.Attachments` `IDT_Switch` tree (overlaid with each placed
    /// actor's `InstanceState.Data` switch values) so only initially active branches are emitted
    /// while recording [`InteractiveComponentState`] metadata in
    /// [`Scene::interactive_component_states`].
    ///
    /// AI-assisted (Antigravity / Gemini 4 Neon); opt-in post-pass so [`Scene::load`] stays
    /// bit-for-bit identical for existing scene digests. Initial switch-state visibility and
    /// `GenericButton` multi-bulb preservation remain **UNVERIFIED** against live `Borderlands2.exe`.
    pub fn synthesize_interactive_object_definition_placements(
        &mut self,
        defs: &mut DefStore,
        space: &mut ObjectSpace,
    ) -> Result<usize, SceneError> {
        // Track placed WillowInteractiveObject actors that already have direct placements.
        let mut existing_wio_owners: DetSet<(u32, String)> = DetSet::new();
        for (key, placement) in self.placements.iter() {
            if placement.owner_class == "WillowGame.WillowInteractiveObject"
                && let Some((owner_path, _)) = placement.path.rsplit_once('.')
            {
                existing_wio_owners.insert((key.level, owner_path.to_ascii_lowercase()));
            }
        }

        struct InteractiveStateArrayTyper;
        impl props::ArrayTyper for InteractiveStateArrayTyper {
            fn element(
                &self,
                scope: &props::ArrayScope<'_>,
                property: &str,
            ) -> Option<props::ElementType> {
                let parent = scope.path.last().map(String::as_str).unwrap_or("");
                if property.eq_ignore_ascii_case("Attachments")
                    && parent.eq_ignore_ascii_case("BodyComposition")
                {
                    Some(props::ElementType::Struct(
                        "BodyCompositionAttachment".to_string(),
                    ))
                } else if property.eq_ignore_ascii_case("Data")
                    && parent.eq_ignore_ascii_case("InstanceState")
                {
                    Some(props::ElementType::Struct("InstanceDataUnion".to_string()))
                } else {
                    None
                }
            }
        }

        struct RawWioCandidate {
            level_idx: u32,
            pkg_id: PackageId,
            wio_path: String,
            actor: ActorPose,
            def_ref: i32,
            def_import_lower: Option<String>,
            instance_switches: Vec<(i32, i32)>,
            has_direct_placements: bool,
        }

        struct SynthLevelScan {
            pkg_id: PackageId,
            paths: FixedHashMap<String, Vec<i32>>,
            iodefs: Vec<(String, i32)>,
            child_sockets: FixedHashMap<i32, Vec<i32>>,
            child_smcs: FixedHashMap<i32, Vec<i32>>,
            wios: Vec<RawWioCandidate>,
        }

        // Single fused parallel pass over all loaded levels: builds filtered folded path lookup
        // tables for StaticMesh/Texture exports, indexes InteractiveObjectDefinitions, indexes
        // direct SocketComponent & StaticMeshComponent children by outer export (eliminating
        // O(defs * exports) scans), and pre-parses placed WillowInteractiveObject actor tags.
        let level_pkgs: Vec<(u32, PackageId, Arc<Package>)> = self
            .levels
            .iter()
            .enumerate()
            .map(|(idx, lvl)| {
                (
                    u32::try_from(idx).unwrap_or(u32::MAX),
                    lvl.package,
                    defs.packages().shared(lvl.package),
                )
            })
            .collect();
        let existing_ref = &existing_wio_owners;
        let scans = parallel_map(&level_pkgs, |(level_u32, pid, pkg)| {
            let mut paths: FixedHashMap<String, Vec<i32>> = FixedHashMap::default();
            let mut iodefs: Vec<(String, i32)> = Vec::new();
            let mut child_sockets: FixedHashMap<i32, Vec<i32>> = FixedHashMap::default();
            let mut child_smcs: FixedHashMap<i32, Vec<i32>> = FixedHashMap::default();
            let mut wios: Vec<RawWioCandidate> = Vec::new();
            let mut class_cache = ClassPathCache::new(pkg);

            for idx in 1..=pkg.exports.len() {
                let Ok(exp) = i32::try_from(idx) else { break };
                let Ok(o) = pkg.object(exp) else { continue };
                if o.class == 0 {
                    continue;
                }
                let Ok(cls) = class_cache.resolve(pkg, o.class) else {
                    continue;
                };
                let short = cls.rsplit('.').next().unwrap_or(cls);
                if o.outer > 0 {
                    if cls == STATIC_MESH_COMPONENT {
                        child_smcs.entry(o.outer).or_default().push(exp);
                        continue;
                    } else if cls == SOCKET_COMPONENT || short.eq_ignore_ascii_case("SocketComponent") {
                        child_sockets.entry(o.outer).or_default().push(exp);
                        continue;
                    }
                }
                let is_mesh_or_tex =
                    matches!(short, "StaticMesh" | "Texture2D" | "TextureCube");
                let is_iodef = short.eq_ignore_ascii_case("InteractiveObjectDefinition");
                let is_wio = cls == "WillowGame.WillowInteractiveObject";
                if !is_mesh_or_tex && !is_iodef && !is_wio {
                    continue;
                }
                let Ok(path) = pkg.path_of(exp) else { continue };
                if is_mesh_or_tex {
                    paths
                        .entry(path.to_ascii_lowercase())
                        .or_default()
                        .push(exp);
                } else if is_iodef {
                    iodefs.push((path.to_ascii_lowercase(), exp));
                } else if is_wio && path.starts_with(LEVEL_PREFIX) {
                    let lower = path.to_ascii_lowercase();
                    let has_direct_placements = existing_ref.contains(&(*level_u32, lower));
                    let Ok(stream) = ow_package::props::read_tagged(
                        pkg,
                        exp,
                        PropertyPrefix::PlacedActor.bytes(),
                        &InteractiveStateArrayTyper,
                    ) else {
                        continue;
                    };
                    if io_prop_bool(&stream.entries, "bHidden") == Some(true) {
                        continue;
                    }
                    let Some(def_ref) =
                        io_prop_object(&stream.entries, "InteractiveObjectDefinition")
                    else {
                        continue;
                    };
                    if def_ref == 0 {
                        continue;
                    }
                    let def_import_lower = if def_ref < 0 {
                        let Ok(p) = pkg.path_of(def_ref) else { continue };
                        Some(p.to_ascii_lowercase())
                    } else {
                        None
                    };
                    let location = io_prop_vec3(&stream.entries, "Location").unwrap_or([0.0; 3]);
                    let rotation =
                        io_prop_rotator(&stream.entries, "Rotation").unwrap_or_default();
                    let draw_scale = io_prop_float(&stream.entries, "DrawScale").unwrap_or(1.0);
                    let draw_scale3d =
                        io_prop_vec3(&stream.entries, "DrawScale3D").unwrap_or([1.0; 3]);
                    if !location.iter().all(|c| c.is_finite())
                        || !draw_scale.is_finite()
                        || !draw_scale3d.iter().all(|c| c.is_finite())
                    {
                        continue;
                    }
                    let instance_switches = parse_instance_state_switches(&stream.entries);
                    wios.push(RawWioCandidate {
                        level_idx: *level_u32,
                        pkg_id: *pid,
                        wio_path: path,
                        actor: ActorPose {
                            location,
                            rotation,
                            draw_scale,
                            draw_scale3d,
                        },
                        def_ref,
                        def_import_lower,
                        instance_switches,
                        has_direct_placements,
                    });
                }
            }

            SynthLevelScan {
                pkg_id: *pid,
                paths,
                iodefs,
                child_sockets,
                child_smcs,
                wios,
            }
        });

        // Fold per-level indices in exact ascending level + export order.
        let mut level_paths: DetMap<PackageId, FixedHashMap<String, Vec<i32>>> = DetMap::new();
        let mut global_iodefs: FixedHashMap<String, (PackageId, i32)> = FixedHashMap::default();
        let mut level_child_sockets: DetMap<PackageId, FixedHashMap<i32, Vec<i32>>> = DetMap::new();
        let mut level_child_smcs: DetMap<PackageId, FixedHashMap<i32, Vec<i32>>> = DetMap::new();
        let mut raw_wios: Vec<RawWioCandidate> = Vec::new();
        for scan in scans {
            for (lower, exp) in scan.iodefs {
                global_iodefs.entry(lower).or_insert((scan.pkg_id, exp));
            }
            level_paths.insert(scan.pkg_id, scan.paths);
            level_child_sockets.insert(scan.pkg_id, scan.child_sockets);
            level_child_smcs.insert(scan.pkg_id, scan.child_smcs);
            raw_wios.extend(scan.wios);
        }

        // Collect (level_idx, wio_path, actor_pose, def_pkg, def_exp, instance_switches) for all
        // placed non-hidden WIOs in exact ascending level + export order.
        struct PendingWio {
            level_idx: u32,
            wio_path: String,
            actor: ActorPose,
            def_pkg: PackageId,
            def_exp: i32,
            instance_switches: Vec<(i32, i32)>,
            has_direct_placements: bool,
        }
        let mut pending: Vec<PendingWio> = Vec::with_capacity(raw_wios.len());
        for cand in raw_wios {
            let resolved_def = if cand.def_ref > 0 {
                Some((cand.pkg_id, cand.def_ref))
            } else {
                cand.def_import_lower
                    .as_deref()
                    .and_then(|p| global_iodefs.get(p).copied())
            };
            let Some((def_pkg, def_exp)) = resolved_def else {
                continue;
            };
            pending.push(PendingWio {
                level_idx: cand.level_idx,
                wio_path: cand.wio_path,
                actor: cand.actor,
                def_pkg,
                def_exp,
                instance_switches: cand.instance_switches,
                has_direct_placements: cand.has_direct_placements,
            });
        }
        if pending.is_empty() {
            return Ok(0);
        }

        // Reuse `Loader`'s cross-level mesh/material/texture registration cleanly.
        let assets_copy = self.assets.clone();
        let mut loader = Loader::new(
            defs,
            space,
            std::mem::replace(self, Scene::empty("", assets_copy)),
            level_paths,
        );
        loader.level_paths_filtered_only = true;

        struct MaterialsArrayTyper;
        impl props::ArrayTyper for MaterialsArrayTyper {
            fn element(
                &self,
                _scope: &props::ArrayScope<'_>,
                property: &str,
            ) -> Option<props::ElementType> {
                if property.eq_ignore_ascii_case("Materials") {
                    Some(props::ElementType::Object)
                } else {
                    None
                }
            }
        }

        struct TemplateComp {
            comp_exp: i32,
            comp_leaf: String,
            mesh_ref: i32,
            mesh_path: String,
            component_pose: ComponentPose,
            materials: Vec<Option<String>>,
            state: InteractiveComponentState,
        }

        struct TemplateSocket {
            comp_leaf: String,
            socket_name: String,
            component_pose: ComponentPose,
        }

        let mut def_body_comp_cache: DetMap<(PackageId, i32), Vec<BodyCompositionAttachment>> =
            DetMap::new();
        let mut def_templates_cache: DetMap<(PackageId, i32, Vec<(i32, i32)>), Vec<TemplateComp>> =
            DetMap::new();
        let mut def_sockets_cache: DetMap<(PackageId, i32), (String, Vec<TemplateSocket>)> =
            DetMap::new();
        let mut seen_sockets: DetSet<(u32, String, String)> = loader
            .scene
            .interactive_object_sockets
            .iter()
            .map(|s| {
                (
                    s.level,
                    s.actor_path.to_ascii_lowercase(),
                    s.component_name.to_ascii_lowercase(),
                )
            })
            .collect();
        let mut synth_export: i32 = -1;
        let mut added: usize = 0;

        for wio in pending {
            let def_id = (wio.def_pkg, wio.def_exp);
            // Extract cooked `Engine.SocketComponent` entries from `def_exp` (O(children) via
            // pre-indexed `level_child_sockets`, cached per definition) and compose each socket
            // into world space for this placed `WillowInteractiveObject`.
            let (socket_def_path, template_sockets) =
                def_sockets_cache.entry(def_id).or_insert_with(|| {
                    let pkg = loader.defs.packages().get(wio.def_pkg);
                    let def_path = pkg.path_of(wio.def_exp).unwrap_or_default();
                    let mut sockets: Vec<TemplateSocket> = Vec::new();
                    let children = level_child_sockets
                        .get(&wio.def_pkg)
                        .and_then(|m| m.get(&wio.def_exp))
                        .map(Vec::as_slice)
                        .unwrap_or(&[]);
                    for &comp_exp in children {
                        let Ok(stream) = ow_package::props::read_tagged(
                            pkg,
                            comp_exp,
                            PropertyPrefix::Component.bytes(),
                            &NoArrayTypes,
                        ) else {
                            continue;
                        };
                        let Some(raw_socket_name) =
                            io_prop_name_or_str(&stream.entries, "SocketName")
                        else {
                            continue;
                        };
                        if raw_socket_name.is_empty()
                            || raw_socket_name.eq_ignore_ascii_case("None")
                        {
                            continue;
                        }
                        let translation =
                            io_prop_vec3(&stream.entries, "Translation").unwrap_or([0.0; 3]);
                        let rotation =
                            io_prop_rotator(&stream.entries, "Rotation").unwrap_or_default();
                        let scale = io_prop_float(&stream.entries, "Scale").unwrap_or(1.0);
                        let scale3d =
                            io_prop_vec3(&stream.entries, "Scale3D").unwrap_or([1.0; 3]);
                        if !translation.iter().all(|c| c.is_finite())
                            || !scale.is_finite()
                            || !scale3d.iter().all(|c| c.is_finite())
                        {
                            continue;
                        }
                        let comp_leaf = pkg
                            .path_of(comp_exp)
                            .ok()
                            .and_then(|p| p.rsplit('.').next().map(str::to_string))
                            .unwrap_or_else(|| format!("SocketComponent_{comp_exp}"));
                        sockets.push(TemplateSocket {
                            comp_leaf,
                            socket_name: raw_socket_name.to_string(),
                            component_pose: ComponentPose {
                                translation,
                                rotation,
                                scale,
                                scale3d,
                            },
                        });
                    }
                    (def_path, sockets)
                });
            if !template_sockets.is_empty() {
                let actor_pl = crate::placement::Placement::new(
                    wio.actor.location,
                    wio.actor.rotation,
                    wio.actor.draw_scale,
                    wio.actor.draw_scale3d,
                );
                let actor_lower = wio.wio_path.to_ascii_lowercase();
                for sock in template_sockets.iter() {
                    let dedup_key = (
                        wio.level_idx,
                        actor_lower.clone(),
                        sock.comp_leaf.to_ascii_lowercase(),
                    );
                    if !seen_sockets.insert(dedup_key) {
                        continue;
                    }
                    let comp_pl = crate::placement::Placement::new(
                        sock.component_pose.translation,
                        sock.component_pose.rotation,
                        sock.component_pose.scale,
                        sock.component_pose.scale3d,
                    );
                    let Some(world_affine) =
                        crate::placement::component_to_world(&comp_pl, &actor_pl)
                    else {
                        continue;
                    };
                    let world_location = [
                        world_affine.translation[0] as f32,
                        world_affine.translation[1] as f32,
                        world_affine.translation[2] as f32,
                    ];
                    let world_rotation =
                        affine_to_rotator(&world_affine).unwrap_or(wio.actor.rotation);
                    loader
                        .scene
                        .interactive_object_sockets
                        .push(InteractiveObjectSocket {
                            level: wio.level_idx,
                            actor_path: wio.wio_path.clone(),
                            definition: socket_def_path.clone(),
                            component_name: sock.comp_leaf.clone(),
                            socket_name: sock.socket_name.clone(),
                            actor_pose: wio.actor,
                            component_pose: sock.component_pose,
                            world_location,
                            world_rotation,
                            world_affine,
                        });
                }
            }
            if wio.has_direct_placements {
                continue;
            }

            let body_comp = def_body_comp_cache.entry(def_id).or_insert_with(|| {
                let pkg = loader.defs.packages().get(wio.def_pkg);
                ow_package::props::read_tagged(
                    pkg,
                    wio.def_exp,
                    PropertyPrefix::Ordinary.bytes(),
                    &InteractiveStateArrayTyper,
                )
                .map(|s| parse_body_composition(&s.entries))
                .unwrap_or_default()
            });
            let template_key = (wio.def_pkg, wio.def_exp, wio.instance_switches.clone());
            if !def_templates_cache.contains_key(&template_key) {
                // Gather visible StaticMeshComponent children of `def_exp` (O(children) via
                // pre-indexed `level_child_smcs`), filtering by cooked `BodyComposition.Attachments`
                // initial switch state when present (and falling back to per-slot deduplication
                // when a definition carries no `BodyComposition` table).
                struct RawComp {
                    comp_exp: i32,
                    comp_leaf: String,
                    mesh_ref: i32,
                    mesh_path: String,
                    mesh_leaf_lower: String,
                    component_pose: ComponentPose,
                    material_refs: Vec<i32>,
                    material_paths_lower: Vec<String>,
                    rot_mag: i64,
                    state: InteractiveComponentState,
                }
                let def_path = loader
                    .defs
                    .packages()
                    .get(wio.def_pkg)
                    .path_of(wio.def_exp)
                    .unwrap_or_default();
                let def_path_lower = def_path.to_ascii_lowercase();
                let is_generic_button = def_path_lower.contains("genericbutton");
                let has_body_comp = !body_comp.is_empty();
                let mut raws: Vec<RawComp> = Vec::new();
                {
                    let pkg = loader.defs.packages().get(wio.def_pkg);
                    let children = level_child_smcs
                        .get(&wio.def_pkg)
                        .and_then(|m| m.get(&wio.def_exp))
                        .map(Vec::as_slice)
                        .unwrap_or(&[]);
                    for &comp_exp in children {
                        let Ok(stream) = ow_package::props::read_tagged(
                            pkg,
                            comp_exp,
                            PropertyPrefix::Component.bytes(),
                            &MaterialsArrayTyper,
                        ) else {
                            continue;
                        };
                        if io_prop_bool(&stream.entries, "HiddenGame") == Some(true)
                            || io_prop_bool(&stream.entries, "bHidden") == Some(true)
                        {
                            continue;
                        }
                        let state = if has_body_comp {
                            let eval = evaluate_body_composition(
                                body_comp,
                                comp_exp,
                                &wio.instance_switches,
                            );
                            match eval {
                                Some(ev) if ev.is_active || is_generic_button => {
                                    InteractiveComponentState {
                                        definition: def_path.clone(),
                                        body_composition_index: Some(ev.body_composition_index),
                                        always_visible: ev.switch_conditions.is_empty(),
                                        switch_conditions: ev.switch_conditions,
                                    }
                                }
                                // Inactive switch branch or unattached sub-component: exclude.
                                _ => continue,
                            }
                        } else {
                            InteractiveComponentState {
                                definition: def_path.clone(),
                                body_composition_index: None,
                                always_visible: true,
                                switch_conditions: Vec::new(),
                            }
                        };
                        let Some(mesh_ref) = io_prop_object(&stream.entries, "StaticMesh") else {
                            continue;
                        };
                        if mesh_ref == 0 {
                            continue;
                        }
                        let Ok(mesh_path) = pkg.path_of(mesh_ref) else { continue };
                        let comp_leaf = pkg
                            .path_of(comp_exp)
                            .ok()
                            .and_then(|p| p.rsplit('.').next().map(str::to_string))
                            .unwrap_or_else(|| format!("StaticMeshComponent_{comp_exp}"));
                        let translation =
                            io_prop_vec3(&stream.entries, "Translation").unwrap_or([0.0; 3]);
                        let rotation =
                            io_prop_rotator(&stream.entries, "Rotation").unwrap_or_default();
                        let scale = io_prop_float(&stream.entries, "Scale").unwrap_or(1.0);
                        let scale3d =
                            io_prop_vec3(&stream.entries, "Scale3D").unwrap_or([1.0; 3]);
                        if !translation.iter().all(|c| c.is_finite())
                            || !scale.is_finite()
                            || !scale3d.iter().all(|c| c.is_finite())
                        {
                            continue;
                        }
                        let material_refs = io_prop_object_array(&stream.entries, "Materials");
                        let material_paths_lower = material_refs
                            .iter()
                            .filter_map(|&mref| {
                                if mref == 0 {
                                    None
                                } else {
                                    pkg.path_of(mref).ok().map(|p| p.to_ascii_lowercase())
                                }
                            })
                            .collect();
                        let rot_mag = i64::from(rotation.pitch).abs()
                            + i64::from(rotation.yaw).abs()
                            + i64::from(rotation.roll).abs();
                        let mesh_leaf_lower = mesh_path
                            .rsplit('.')
                            .next()
                            .unwrap_or(&mesh_path)
                            .to_ascii_lowercase();
                        raws.push(RawComp {
                            comp_exp,
                            comp_leaf,
                            mesh_ref,
                            mesh_path,
                            mesh_leaf_lower,
                            component_pose: ComponentPose {
                                translation,
                                rotation,
                                scale,
                                scale3d,
                            },
                            material_refs,
                            material_paths_lower,
                            rot_mag,
                            state,
                        });
                    }
                }
                let chosen: Vec<RawComp> = if has_body_comp && !is_generic_button {
                    // Cooked `BodyComposition` already resolved active switch branches; keep every
                    // active component in deterministic export order.
                    let mut active = raws;
                    active.sort_by_key(|r| r.comp_exp);
                    active
                } else {
                    let generic_button_priority = |r: &RawComp| -> u8 {
                        let has_kw = |kw: &str| {
                            r.material_paths_lower.iter().any(|p| p.contains(kw))
                        };
                        match r.mesh_leaf_lower.as_str() {
                            "buttonred" => {
                                if has_kw("redglow") {
                                    0
                                } else if has_kw("glow") {
                                    1
                                } else if !r.material_refs.is_empty() {
                                    2
                                } else {
                                    3
                                }
                            }
                            "buttongreen" => {
                                if has_kw("greenglow") {
                                    0
                                } else if has_kw("glow") {
                                    1
                                } else if !r.material_refs.is_empty() {
                                    2
                                } else {
                                    3
                                }
                            }
                            "button" => {
                                if has_kw("dim") {
                                    0
                                } else if !r.material_refs.is_empty() {
                                    1
                                } else {
                                    2
                                }
                            }
                            _ => 0,
                        }
                    };
                    let has_button_red = raws.iter().any(|r| r.mesh_leaf_lower == "buttonred");
                    let mut by_slot: DetMap<(String, i32, i32, i32), RawComp> = DetMap::new();
                    for r in raws {
                        // For `GenericButton`, preserve housing (`Button`), glowing red bulb
                        // (`ButtonRed`), AND glowing green bulb (`ButtonGreen`) so the host can
                        // swap red <-> green bulbs.
                        if !is_generic_button && has_button_red && r.mesh_leaf_lower == "buttongreen" {
                            continue;
                        }
                        let slot_key = if is_generic_button {
                            // Collapse depressed/extended button states into one housing (`Button`),
                            // one glowing red bulb (`ButtonRed`), and one glowing green bulb (`ButtonGreen`).
                            (r.mesh_path.to_ascii_lowercase(), 0, 0, 0)
                        } else {
                            let qx = (r.component_pose.translation[0] * 2.0).round() as i32;
                            let qy = (r.component_pose.translation[1] * 2.0).round() as i32;
                            let qz = (r.component_pose.translation[2] * 2.0).round() as i32;
                            (r.mesh_path.to_ascii_lowercase(), qx, qy, qz)
                        };
                        let keep_prev = match by_slot.get(&slot_key) {
                            Some(prev) if is_generic_button => {
                                (generic_button_priority(prev), prev.rot_mag, prev.comp_exp)
                                    <= (generic_button_priority(&r), r.rot_mag, r.comp_exp)
                            }
                            Some(prev) => (prev.rot_mag, prev.comp_exp) <= (r.rot_mag, r.comp_exp),
                            None => false,
                        };
                        if !keep_prev {
                            by_slot.insert(slot_key, r);
                        }
                    }
                    let mut picked: Vec<RawComp> = by_slot.into_values().collect();
                    picked.sort_by_key(|r| r.comp_exp);
                    picked
                };
                let mut resolved_templates = Vec::with_capacity(chosen.len());
                for r in chosen {
                    if let Ok(decoded_path) = loader.mesh(wio.def_pkg, r.mesh_ref)
                        && loader
                            .scene
                            .meshes
                            .get(&decoded_path)
                            .is_some_and(|m| matches!(m.status, MeshStatus::Decoded(_)))
                    {
                        let mut materials = Vec::with_capacity(r.material_refs.len());
                        for &mat_ref in &r.material_refs {
                            if mat_ref == 0 {
                                materials.push(None);
                                continue;
                            }
                            let mat_res = if mat_ref < 0
                                && let Ok(Some((mat_pkg, mat_exp))) =
                                    loader.in_levels(wio.def_pkg, mat_ref)
                            {
                                loader.section_material(mat_pkg, mat_exp)
                            } else {
                                loader.section_material(wio.def_pkg, mat_ref)
                            };
                            match mat_res {
                                Ok(mat_path) => materials.push(mat_path),
                                Err(_) => materials.push(None),
                            }
                        }
                        resolved_templates.push(TemplateComp {
                            comp_exp: r.comp_exp,
                            comp_leaf: r.comp_leaf,
                            mesh_ref: r.mesh_ref,
                            mesh_path: decoded_path,
                            component_pose: r.component_pose,
                            materials,
                            state: r.state,
                        });
                    }
                }
                def_templates_cache.insert(template_key.clone(), resolved_templates);
            }

            if let Some(templates) = def_templates_cache.get(&template_key) {
                for tmpl in templates {
                    let _ = (tmpl.comp_exp, tmpl.mesh_ref);
                    let key = ExportKey {
                        level: wio.level_idx,
                        export: synth_export,
                    };
                    synth_export = synth_export.saturating_sub(1);
                    loader.scene.placements.insert(
                        key,
                        Placement {
                            path: format!("{}.{}", wio.wio_path, tmpl.comp_leaf),
                            owner_class: "WillowGame.WillowInteractiveObject".to_string(),
                            mesh: tmpl.mesh_path.clone(),
                            pose: Pose::Attached {
                                actor: wio.actor,
                                component: tmpl.component_pose,
                            },
                            hidden: HiddenFlags {
                                hidden_game: false,
                                owner_hidden: false,
                            },
                            materials: tmpl.materials.clone(),
                        },
                    );
                    loader
                        .scene
                        .interactive_component_states
                        .insert(key, tmpl.state.clone());
                    added += 1;
                }
            }
        }

        *self = loader.scene;
        Ok(added)
    }

    /// Synthesizes world static-mesh [`Placement`]s from placed `Engine.Emitter` actors whose
    /// cooked `Engine.ParticleSystem` renders static local-space mesh-particle signs (such as
    /// `FX_ENV_Advertisements.Particles.Part_Welcome` on `Glacial_P` or neon/hologram signs across
    /// Borderlands 2 maps).
    ///
    /// AI-assisted (Antigravity / Gemini 4 Neon); opt-in post-pass so [`Scene::load`] stays
    /// deterministic and existing scene digests remain unchanged.
    ///
    /// Strictly validates every `StartLocation`, `StartSize`, and `StartRotation` vector is finite
    /// and within sane bounds (`0.001..=1000.0` scale) before emitting a placement. Kismet sign
    /// activation scripting (`SignScripting` / `bAutoActivate = false` on `FX_ENV_Advertisements`)
    /// and per-letter dynamic material parameters remain **UNVERIFIED** against live
    /// `Borderlands2.exe`.
    pub fn synthesize_mesh_particle_sign_placements(
        &mut self,
        defs: &mut DefStore,
        space: &mut ObjectSpace,
    ) -> Result<usize, SceneError> {
        struct ParticleArrayTyper;
        impl props::ArrayTyper for ParticleArrayTyper {
            fn element(
                &self,
                _scope: &props::ArrayScope<'_>,
                property: &str,
            ) -> Option<props::ElementType> {
                if property.eq_ignore_ascii_case("Modules")
                    || property.eq_ignore_ascii_case("Emitters")
                    || property.eq_ignore_ascii_case("LODLevels")
                {
                    Some(props::ElementType::Object)
                } else if property.eq_ignore_ascii_case("LookupTable") {
                    Some(props::ElementType::Float)
                } else {
                    None
                }
            }
        }

        fn turns_to_rot_units(turns: f32) -> i32 {
            if !turns.is_finite() {
                return 0;
            }
            let frac = turns.rem_euclid(1.0);
            let raw = (f64::from(frac) * 65536.0).round() as i64;
            let wrapped = raw.rem_euclid(65536);
            if wrapped >= 32768 {
                (wrapped - 65536) as i32
            } else {
                wrapped as i32
            }
        }

        struct RawSignEmitter {
            level_idx: u32,
            pkg_id: PackageId,
            actor_path: String,
            actor: ActorPose,
            template_ref: i32,
            template_path_lower: String,
        }

        struct SignLevelScan {
            pkg_id: PackageId,
            paths: FixedHashMap<String, Vec<i32>>,
            particle_systems: Vec<(String, i32)>,
            sprite_emitters_by_ps: FixedHashMap<i32, Vec<i32>>,
            lods_by_emitter: FixedHashMap<i32, Vec<i32>>,
            emitters: Vec<RawSignEmitter>,
        }

        let level_pkgs: Vec<(u32, PackageId, Arc<Package>)> = self
            .levels
            .iter()
            .enumerate()
            .map(|(idx, lvl)| {
                (
                    u32::try_from(idx).unwrap_or(u32::MAX),
                    lvl.package,
                    defs.packages().shared(lvl.package),
                )
            })
            .collect();

        let scans = parallel_map(&level_pkgs, |(level_u32, pid, pkg)| {
            let mut paths: FixedHashMap<String, Vec<i32>> = FixedHashMap::default();
            let mut particle_systems: Vec<(String, i32)> = Vec::new();
            let mut sprite_emitters_by_ps: FixedHashMap<i32, Vec<i32>> = FixedHashMap::default();
            let mut lods_by_emitter: FixedHashMap<i32, Vec<i32>> = FixedHashMap::default();
            let mut child_pscs: FixedHashMap<i32, i32> = FixedHashMap::default();
            let mut emitter_actors: Vec<i32> = Vec::new();
            let mut class_cache = ClassPathCache::new(pkg);

            for idx in 1..=pkg.exports.len() {
                let Ok(exp) = i32::try_from(idx) else { break };
                let Ok(o) = pkg.object(exp) else { continue };
                if o.class == 0 {
                    continue;
                }
                let Ok(cls) = class_cache.resolve(pkg, o.class) else {
                    continue;
                };
                let short = cls.rsplit('.').next().unwrap_or(cls);
                if short.eq_ignore_ascii_case("StaticMesh")
                    || short.eq_ignore_ascii_case("Material")
                    || short.eq_ignore_ascii_case("MaterialInstanceConstant")
                    || short.eq_ignore_ascii_case("Texture2D")
                    || short.eq_ignore_ascii_case("TextureCube")
                {
                    if let Ok(rel) = pkg.path_of(exp) {
                        paths
                            .entry(rel.to_ascii_lowercase())
                            .or_default()
                            .push(exp);
                        if let Ok(full) = full_path_from_rel(pkg, exp, &rel) {
                            let lower = full.to_ascii_lowercase();
                            let bucket = paths.entry(lower).or_default();
                            if !bucket.contains(&exp) {
                                bucket.push(exp);
                            }
                        }
                    }
                } else if short.eq_ignore_ascii_case("ParticleSystem") {
                    if let Ok(rel) = pkg.path_of(exp) {
                        particle_systems.push((rel.to_ascii_lowercase(), exp));
                        if let Ok(full) = full_path_from_rel(pkg, exp, &rel) {
                            particle_systems.push((full.to_ascii_lowercase(), exp));
                        }
                    }
                } else if o.outer > 0 && short.eq_ignore_ascii_case("ParticleSpriteEmitter") {
                    sprite_emitters_by_ps.entry(o.outer).or_default().push(exp);
                } else if o.outer > 0 && short.eq_ignore_ascii_case("ParticleLODLevel") {
                    lods_by_emitter.entry(o.outer).or_default().push(exp);
                } else if o.outer > 0 && short.eq_ignore_ascii_case("ParticleSystemComponent") {
                    child_pscs.entry(o.outer).or_insert(exp);
                } else if short.eq_ignore_ascii_case("Emitter") {
                    emitter_actors.push(exp);
                }
            }

            let mut emitters: Vec<RawSignEmitter> = Vec::new();
            for actor_exp in emitter_actors {
                let Ok(actor_path) = pkg.path_of(actor_exp) else {
                    continue;
                };
                if !actor_path.starts_with(LEVEL_PREFIX) || is_default_object_path(&actor_path) {
                    continue;
                }
                let Some(actor_entries) = read_placed_actor_tags(pkg, actor_exp) else {
                    continue;
                };
                if io_prop_bool(&actor_entries, "bHidden").unwrap_or(false) {
                    continue;
                }
                let Some(actor) = read_actor_pose_strict(&actor_entries) else {
                    continue;
                };
                if !validate_sign_actor_pose(&actor) {
                    continue;
                }
                let psc_exp = io_prop_object(&actor_entries, "ParticleSystemComponent")
                    .filter(|&r| r > 0)
                    .or_else(|| child_pscs.get(&actor_exp).copied());
                let Some(psc_exp) = psc_exp else {
                    continue;
                };
                let Ok(psc_stream) = props::read_tagged(
                    pkg,
                    psc_exp,
                    PropertyPrefix::Component.bytes(),
                    &NoArrayTypes,
                ) else {
                    continue;
                };
                if io_prop_bool(&psc_stream.entries, "HiddenGame").unwrap_or(false) {
                    continue;
                }
                let Some(template_ref) =
                    io_prop_object(&psc_stream.entries, "Template").filter(|&r| r != 0)
                else {
                    continue;
                };
                let Ok(template_path) = pkg.path_of(template_ref) else {
                    continue;
                };
                if is_default_object_path(&template_path) {
                    continue;
                }
                let template_path_lower = template_path.to_ascii_lowercase();
                // Restrict to advertisement/neon/hologram sign ParticleSystems (`FX_ENV_Advertisements.*`),
                // avoiding transient combat/weather burst emitters.
                if !template_path_lower.contains("fx_env_advertisements") {
                    continue;
                }
                emitters.push(RawSignEmitter {
                    level_idx: *level_u32,
                    pkg_id: *pid,
                    actor_path,
                    actor,
                    template_ref,
                    template_path_lower,
                });
            }

            SignLevelScan {
                pkg_id: *pid,
                paths,
                particle_systems,
                sprite_emitters_by_ps,
                lods_by_emitter,
                emitters,
            }
        });

        let mut level_paths: DetMap<PackageId, FixedHashMap<String, Vec<i32>>> = DetMap::new();
        let mut ps_index: FixedHashMap<String, (PackageId, i32)> = FixedHashMap::default();
        let mut sprite_emitters_index: FixedHashMap<(PackageId, i32), Vec<i32>> =
            FixedHashMap::default();
        let mut lods_index: FixedHashMap<(PackageId, i32), Vec<i32>> = FixedHashMap::default();
        let mut candidates: Vec<RawSignEmitter> = Vec::new();
        for scan in scans {
            level_paths.insert(scan.pkg_id, scan.paths);
            for (k, exp) in scan.particle_systems {
                ps_index.entry(k).or_insert((scan.pkg_id, exp));
            }
            for (ps_exp, ems) in scan.sprite_emitters_by_ps {
                sprite_emitters_index.insert((scan.pkg_id, ps_exp), ems);
            }
            for (em_exp, lods) in scan.lods_by_emitter {
                lods_index.insert((scan.pkg_id, em_exp), lods);
            }
            candidates.extend(scan.emitters);
        }

        if candidates.is_empty() {
            return Ok(0);
        }
        candidates.truncate(MAX_SIGN_CANDIDATES);

        let assets_copy = self.assets.clone();
        let mut loader = Loader::new(
            defs,
            space,
            std::mem::replace(self, Scene::empty("", assets_copy)),
            level_paths,
        );
        loader.level_paths_filtered_only = true;

        struct SignMeshPart {
            part_name: String,
            mesh_path: String,
            material_path: Option<String>,
            component_pose: ComponentPose,
        }

        let mut ps_parts_cache: DetMap<(PackageId, i32), Vec<SignMeshPart>> = DetMap::new();
        let min_existing = loader
            .scene
            .placements
            .keys()
            .map(|k| k.export)
            .min()
            .unwrap_or(0);
        let mut synth_export: i32 = min_existing.min(0).saturating_sub(1);
        let mut added: usize = 0;

        for cand in candidates {
            if added >= MAX_SYNTHESIZED_SIGN_PLACEMENTS {
                break;
            }
            let resolved_ps = if cand.template_ref > 0 {
                Some((cand.pkg_id, cand.template_ref))
            } else {
                ps_index.get(&cand.template_path_lower).copied()
            };
            let Some((ps_pkg, ps_exp)) = resolved_ps else {
                continue;
            };

            if !ps_parts_cache.contains_key(&(ps_pkg, ps_exp)) {
                let mut parts: Vec<SignMeshPart> = Vec::new();
                let em_exps = sprite_emitters_index
                    .get(&(ps_pkg, ps_exp))
                    .cloned()
                    .unwrap_or_default();
                for em_exp in em_exps.into_iter().take(MAX_SIGN_EMITTERS_PER_SYSTEM) {
                    let lod_exp = lods_index
                        .get(&(ps_pkg, em_exp))
                        .and_then(|v| v.first().copied());
                    let Some(lod_exp) = lod_exp else {
                        continue;
                    };
                    let (em_name, req_ref, td_ref, mod_refs) = {
                        let pkg = loader.defs.packages().get(ps_pkg);
                        let em_name = props::read_tagged(
                            pkg,
                            em_exp,
                            PropertyPrefix::Ordinary.bytes(),
                            &NoArrayTypes,
                        )
                        .ok()
                        .and_then(|s| {
                            io_prop_name_or_str(&s.entries, "EmitterName").map(str::to_string)
                        })
                        .unwrap_or_else(|| format!("Emitter_{em_exp}"));
                        let Ok(lod_stream) = props::read_tagged(
                            pkg,
                            lod_exp,
                            PropertyPrefix::Ordinary.bytes(),
                            &ParticleArrayTyper,
                        ) else {
                            continue;
                        };
                        let req_ref = io_prop_object(&lod_stream.entries, "RequiredModule")
                            .filter(|&r| r > 0);
                        let td_ref = io_prop_object(&lod_stream.entries, "TypeDataModule")
                            .filter(|&r| r > 0);
                        let mod_refs: Vec<i32> = lod_stream
                            .entries
                            .iter()
                            .find(|e| e.name.eq_ignore_ascii_case("Modules"))
                            .and_then(|e| match &e.value {
                                PropValue::Array(items) => Some(
                                    items
                                        .iter()
                                        .filter_map(|v| match v {
                                            PropValue::Object(r) if *r > 0 => Some(*r),
                                            _ => None,
                                        })
                                        .collect(),
                                ),
                                _ => None,
                            })
                            .unwrap_or_default();
                        (em_name, req_ref, td_ref, mod_refs)
                    };

                    let (Some(req_exp), Some(td_exp)) = (req_ref, td_ref) else {
                        continue;
                    };

                    let parsed = {
                        let pkg = loader.defs.packages().get(ps_pkg);
                        let Ok(req_stream) = props::read_tagged(
                            pkg,
                            req_exp,
                            PropertyPrefix::Ordinary.bytes(),
                            &NoArrayTypes,
                        ) else {
                            continue;
                        };
                        if !io_prop_bool(&req_stream.entries, "bUseLocalSpace").unwrap_or(false) {
                            continue;
                        }
                        let mat_ref = io_prop_object(&req_stream.entries, "Material")
                            .filter(|&r| r != 0);

                        let Ok(td_stream) = props::read_tagged(
                            pkg,
                            td_exp,
                            PropertyPrefix::Ordinary.bytes(),
                            &NoArrayTypes,
                        ) else {
                            continue;
                        };
                        let Some(mesh_ref) =
                            io_prop_object(&td_stream.entries, "Mesh").filter(|&r| r != 0)
                        else {
                            continue;
                        };

                        let mut loc = [0.0f32; 3];
                        let mut scale3d = [1.0f32; 3];
                        let mut rot = Rotator::default();
                        let mut valid_pose = true;

                        for m_exp in mod_refs {
                            let Ok(m_obj) = pkg.object(m_exp) else { continue };
                            if m_obj.class == 0 {
                                continue;
                            }
                            let Ok(m_cls) = pkg.path_of(m_obj.class) else {
                                continue;
                            };
                            let m_short = m_cls.rsplit('.').next().unwrap_or(&m_cls);
                            if !m_short.eq_ignore_ascii_case("ParticleModuleLocation")
                                && !m_short.eq_ignore_ascii_case("ParticleModuleSize")
                                && !m_short.eq_ignore_ascii_case("ParticleModuleMeshRotation")
                            {
                                continue;
                            }
                            let Ok(m_stream) = props::read_tagged(
                                pkg,
                                m_exp,
                                PropertyPrefix::Ordinary.bytes(),
                                &ParticleArrayTyper,
                            ) else {
                                continue;
                            };
                            if m_short.eq_ignore_ascii_case("ParticleModuleLocation")
                                && let Some(PropValue::Struct { fields, .. }) = m_stream
                                    .entries
                                    .iter()
                                    .find(|e| e.name.eq_ignore_ascii_case("StartLocation"))
                                    .map(|e| &e.value)
                            {
                                match eval_sign_dist_vec3(fields) {
                                    Ok(Some(v)) => {
                                        for k in 0..3 {
                                            loc[k] += v[k];
                                        }
                                        if !loc.iter().all(|c| c.is_finite()) {
                                            valid_pose = false;
                                            break;
                                        }
                                    }
                                    Ok(None) => {}
                                    Err(()) => {
                                        valid_pose = false;
                                        break;
                                    }
                                }
                            } else if m_short.eq_ignore_ascii_case("ParticleModuleSize")
                                && let Some(PropValue::Struct { fields, .. }) = m_stream
                                    .entries
                                    .iter()
                                    .find(|e| e.name.eq_ignore_ascii_case("StartSize"))
                                    .map(|e| &e.value)
                            {
                                match eval_sign_dist_vec3(fields) {
                                    Ok(Some(v)) => {
                                        if v.iter().all(|c| {
                                            c.is_finite()
                                                && (SIGN_SCALE_MIN..=SIGN_SCALE_MAX).contains(c)
                                        }) {
                                            for k in 0..3 {
                                                scale3d[k] *= v[k];
                                            }
                                            if !scale3d.iter().all(|c| c.is_finite()) {
                                                valid_pose = false;
                                                break;
                                            }
                                        } else {
                                            valid_pose = false;
                                            break;
                                        }
                                    }
                                    Ok(None) => {}
                                    Err(()) => {
                                        valid_pose = false;
                                        break;
                                    }
                                }
                            } else if m_short.eq_ignore_ascii_case("ParticleModuleMeshRotation")
                                && let Some(PropValue::Struct { fields, .. }) = m_stream
                                    .entries
                                    .iter()
                                    .find(|e| e.name.eq_ignore_ascii_case("StartRotation"))
                                    .map(|e| &e.value)
                            {
                                match eval_sign_dist_vec3(fields) {
                                    Ok(Some(v)) => {
                                        rot = Rotator::new(
                                            turns_to_rot_units(v[1]),
                                            turns_to_rot_units(v[2]),
                                            turns_to_rot_units(v[0]),
                                        );
                                    }
                                    Ok(None) => {}
                                    Err(()) => {
                                        valid_pose = false;
                                        break;
                                    }
                                }
                            }
                        }

                        if !valid_pose
                            || !loc
                                .iter()
                                .all(|c| c.is_finite() && c.abs() <= SIGN_LOCAL_OFFSET_BOUND_UU)
                            || !scale3d.iter().all(|c| {
                                c.is_finite() && (SIGN_SCALE_MIN..=SIGN_SCALE_MAX).contains(c)
                            })
                        {
                            continue;
                        }
                        (
                            mesh_ref,
                            mat_ref,
                            ComponentPose {
                                translation: loc,
                                rotation: rot,
                                scale: 1.0,
                                scale3d,
                            },
                        )
                    };

                    let (mesh_ref, mat_ref, component_pose) = parsed;
                    if let Ok(decoded_mesh) = loader.mesh(ps_pkg, mesh_ref)
                        && loader
                            .scene
                            .meshes
                            .get(&decoded_mesh)
                            .is_some_and(|m| matches!(m.status, MeshStatus::Decoded(_)))
                    {
                        let material_path = mat_ref.and_then(|mr| {
                            let res = if mr < 0
                                && let Ok(Some((mp, me))) = loader.in_levels(ps_pkg, mr)
                            {
                                loader.section_material(mp, me)
                            } else {
                                loader.section_material(ps_pkg, mr)
                            };
                            res.ok().flatten()
                        });
                        parts.push(SignMeshPart {
                            part_name: em_name,
                            mesh_path: decoded_mesh,
                            material_path,
                            component_pose,
                        });
                    }
                }
                ps_parts_cache.insert((ps_pkg, ps_exp), parts);
            }

            if let Some(parts) = ps_parts_cache.get(&(ps_pkg, ps_exp)) {
                for part in parts {
                    if added >= MAX_SYNTHESIZED_SIGN_PLACEMENTS {
                        break;
                    }
                    let key = ExportKey {
                        level: cand.level_idx,
                        export: synth_export,
                    };
                    synth_export = synth_export.saturating_sub(1);
                    let materials = match part.material_path.as_ref() {
                        Some(m) => vec![Some(m.clone())],
                        None => Vec::new(),
                    };
                    loader.scene.placements.insert(
                        key,
                        Placement {
                            path: format!("{}.{}", cand.actor_path, part.part_name),
                            owner_class: "Engine.Emitter".to_string(),
                            mesh: part.mesh_path.clone(),
                            pose: Pose::Attached {
                                actor: cand.actor,
                                component: part.component_pose,
                            },
                            hidden: HiddenFlags {
                                hidden_game: false,
                                owner_hidden: false,
                            },
                            materials,
                        },
                    );
                    added += 1;
                }
            }
        }

        *self = loader.scene;
        Ok(added)
    }

    /// On-demand decode of every `Engine.Terrain` actor recorded in [`Scene::terrains`] into world-space
    /// [`crate::terrain::TerrainMesh`]es (lane V4 wiring; does not alter [`Scene::placements`], collision, or
    /// `ParityMode::Reference`).
    ///
    /// Cross-package layer setup and `TerrainMaterial` imports are resolved across all levels in [`Scene::levels`]
    /// in deterministic level order. Maps with 0 terrain actors return empty results with no errors. Per-actor decode
    /// errors are recorded in [`DecodedTerrains::errors`] without aborting other actors.
    ///
    /// **Status: UNVERIFIED** in the running game (all terrain visual/blending/hole rules remain host approximations).
    pub fn decode_terrains(&self, defs: &DefStore) -> DecodedTerrains {
        self.decode_terrains_excluding(defs, &[])
    }

    /// [`Scene::decode_terrains`], skipping any terrain actor owned by a level listed in `excluded_levels` (matched
    /// ASCII case-insensitively).
    pub fn decode_terrains_excluding(
        &self,
        defs: &DefStore,
        excluded_levels: &[String],
    ) -> DecodedTerrains {
        let mut out = DecodedTerrains::default();
        if self.terrains.is_empty() {
            return out;
        }
        // Build a deterministic folded path -> (PackageId, export) index across all loaded level packages in
        // parallel so cross-level TerrainLayerSetup / TerrainMaterial imports (e.g. Sanctuary_Land -> Sanctuary_P)
        // resolve without duplicating `pkg.path_of(export)`.
        let packages = defs.packages();
        let level_pkgs: Vec<(PackageId, Arc<Package>)> = self
            .levels
            .iter()
            .map(|l| (l.package, packages.shared(l.package)))
            .collect();
        let per_level_exports = parallel_map(&level_pkgs, |(pid, pkg)| {
            let count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);
            let mut entries = Vec::with_capacity(pkg.exports.len().saturating_mul(2));
            for export in 1..=count {
                if let Ok(rel) = pkg.path_of(export) {
                    let rel_lower = rel.to_ascii_lowercase();
                    if let Ok(full) = full_path_from_rel(pkg, export, &rel) {
                        let full_lower = full.to_ascii_lowercase();
                        entries.push((rel_lower.clone(), (*pid, export)));
                        if full_lower != rel_lower {
                            entries.push((full_lower, (*pid, export)));
                        }
                    } else {
                        entries.push((rel_lower, (*pid, export)));
                    }
                }
            }
            entries
        });
        let mut level_exports: FixedHashMap<String, (PackageId, i32)> = FixedHashMap::default();
        for batch in per_level_exports {
            for (path, target) in batch {
                level_exports.entry(path).or_insert(target);
            }
        }
        for (key, actor) in self.terrains.iter() {
            let Some(level) = self.levels.get(key.level as usize) else {
                continue;
            };
            if excluded_levels
                .iter()
                .any(|ex| ex.eq_ignore_ascii_case(&level.name))
            {
                continue;
            }
            let pkg = packages.get(level.package);
            let mut decoded = match crate::terrain::decode_terrain(pkg, key.export) {
                Ok(t) => t,
                Err(e) => {
                    out.errors.push(format!("{}:{}: {e}", level.name, actor.path));
                    continue;
                }
            };
            // Honor CDO-inherited ActorPose from ObjectSpace (e.g. Default__Terrain DrawScale3D = [256, 256, 256]
            // or subclass overrides) whenever it forms a valid finite affine transform.
            let pose_transform = crate::terrain::TerrainActorTransform {
                location: actor.pose.location,
                rotation: actor.pose.rotation,
                draw_scale: actor.pose.draw_scale,
                draw_scale3d: actor.pose.draw_scale3d,
            };
            if pose_transform.affine().is_ok() {
                decoded.transform = pose_transform;
            }
            let layers = match crate::terrain::resolve_terrain_layers_with(pkg, &decoded, |path| {
                let folded = path.to_ascii_lowercase();
                level_exports
                    .get(&folded)
                    .or_else(|| {
                        folded
                            .split_once('.')
                            .and_then(|(_, rest)| level_exports.get(rest))
                    })
                    .map(|&(pid, exp)| (packages.get(pid), exp))
            }) {
                Ok(l) => l,
                Err(e) => {
                    out.errors
                        .push(format!("{}:{} layers: {e}", level.name, actor.path));
                    continue;
                }
            };
            let mesh_result = if !decoded.components.is_empty() {
                let mut geometries = Vec::with_capacity(decoded.components.len());
                let mut comp_err: Option<String> = None;
                for &comp_ref in &decoded.components {
                    match crate::terrain::decode_terrain_component(pkg, comp_ref)
                        .and_then(|comp| {
                            let geom = crate::terrain::decode_component_geometry(pkg, &decoded, &comp)?;
                            crate::terrain::validate_leaf_coverage(&comp, &geom)?;
                            Ok(geom)
                        }) {
                        Ok(geom) => geometries.push(geom),
                        Err(e) => {
                            comp_err = Some(e.to_string());
                            break;
                        }
                    }
                }
                if let Some(err) = comp_err {
                    out.errors
                        .push(format!("{}:{} components: {err}", level.name, actor.path));
                    crate::terrain::build_terrain_mesh(Some(pkg), &decoded, &layers, None)
                } else {
                    match crate::terrain::build_terrain_mesh(
                        Some(pkg),
                        &decoded,
                        &layers,
                        Some(&geometries),
                    ) {
                        Ok(mesh) => Ok(mesh),
                        Err(e) => {
                            out.errors.push(format!(
                                "{}:{} component tiling: {e}",
                                level.name, actor.path
                            ));
                            crate::terrain::build_terrain_mesh(Some(pkg), &decoded, &layers, None)
                        }
                    }
                }
            } else {
                crate::terrain::build_terrain_mesh(Some(pkg), &decoded, &layers, None)
            };
            match mesh_result {
                Ok(mesh) => {
                    out.meshes.push(mesh);
                    out.mesh_levels.push(level.name.clone());
                }
                Err(e) => out
                    .errors
                    .push(format!("{}:{} mesh: {e}", level.name, actor.path)),
            }
        }
        out
    }

    /// On-demand decode of persistent-level root `Engine.Model` BSP exports across every level in [`Scene::models`]
    /// into triangulated [`crate::bsp::BspSurfaceBatch`]es (lane V4 wiring; does not alter [`Scene::placements`],
    /// collision, or `ParityMode::Reference`).
    ///
    /// Maps with 0 BSP models return empty results with no errors. Per-model decode errors are recorded in
    /// [`DecodedBsp::errors`] without aborting other levels.
    ///
    /// **Status: UNVERIFIED** in the running game (poly flag masks, UV projection scale, and V orientation remain
    /// host approximations).
    pub fn decode_bsp_batches(
        &self,
        defs: &DefStore,
        options: &crate::bsp::BspBatchOptions,
    ) -> DecodedBsp {
        self.decode_bsp_batches_excluding(defs, options, &[])
    }

    /// [`Scene::decode_bsp_batches`], skipping any level listed in `excluded_levels` (matched ASCII
    /// case-insensitively).
    pub fn decode_bsp_batches_excluding(
        &self,
        defs: &DefStore,
        options: &crate::bsp::BspBatchOptions,
        excluded_levels: &[String],
    ) -> DecodedBsp {
        let mut out = DecodedBsp::default();
        if self.models.is_empty() {
            return out;
        }
        let packages = defs.packages();
        for &level_key in self.models.keys() {
            let Some(level) = self.levels.get(level_key as usize) else {
                continue;
            };
            if excluded_levels
                .iter()
                .any(|ex| ex.eq_ignore_ascii_case(&level.name))
            {
                continue;
            }
            let pkg = packages.get(level.package);
            let count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);
            let mut class_cache = ClassPathCache::new(pkg);
            for export in 1..=count {
                let Ok(entry) = pkg.object(export) else { continue };
                if !class_cache
                    .resolve(pkg, entry.class)
                    .is_ok_and(|c| c == "Engine.Model")
                {
                    continue;
                }
                if crate::bsp::require_persistent_level_root(pkg, export, "Engine.Model").is_err() {
                    continue;
                }
                let model = match crate::bsp::decode_model(
                    pkg,
                    export,
                    crate::bsp::MODEL_PROPERTY_OFFSET,
                    &NoArrayTypes,
                ) {
                    Ok(m) => m,
                    Err(e) => {
                        let path = pkg.path_of(export).unwrap_or_else(|_| format!("export#{export}"));
                        out.errors.push(format!("{}:{path}: {e}", level.name));
                        continue;
                    }
                };
                match crate::bsp::build_surface_batches(&model, options) {
                    Ok(batches) => out.batches.extend(batches),
                    Err(e) => out
                        .errors
                        .push(format!("{}:{} batches: {e}", level.name, model.path)),
                }
            }
        }
        out
    }

    /// The effective material of each LOD 0 section of placement `p`: the override at the section's slot where it
    /// has one, else the mesh's section material. Empty for a mesh that did not decode.
    ///
    /// The tool's rule differs for a mesh with a triangle-less section: `prepare_level.py` drops such sections first
    /// and then indexes `Materials` by the position in the shortened list, so every later section takes the override
    /// of the slot before its own. Here `Materials[i]` always overrides section `i`.
    pub fn effective_materials(&self, p: &Placement) -> Vec<Option<String>> {
        let Some(mesh) = self.meshes.get(p.mesh.as_str()) else {
            return Vec::new();
        };
        mesh.section_materials
            .iter()
            .enumerate()
            .map(|(slot, own)| match p.materials.get(slot) {
                Some(Some(over)) => Some(over.clone()),
                _ => own.clone(),
            })
            .collect()
    }

    /// Returns all initially-hidden dynamic `Engine.InterpActor` placements retained for runtime
    /// Kismet/Matinee visibility toggling (`SeqAct_ToggleHidden`, `InterpTrackVisibility`;
    /// **UNVERIFIED**).
    pub fn initially_hidden_dynamic_placements(&self) -> Vec<(ExportKey, &Placement)> {
        self.placements
            .iter()
            .filter(|(_, p)| p.is_dynamic_initially_hidden())
            .map(|(&k, p)| (k, p))
            .collect()
    }

    /// Finds all placements owned by `actor_path_or_leaf` (matching an exact component path or
    /// an actor path prefix `"<actor>."`, ASCII case-insensitively; bare leaf names without `.`
    /// additionally match any `".<leaf>."` segment), including initially-hidden `Engine.InterpActor`
    /// placements so Kismet/Matinee visibility overrides resolve directly to [`ExportKey`]s without
    /// cross-sublevel aliasing (**UNVERIFIED**).
    pub fn find_placements_for_actor(&self, actor_path_or_leaf: &str) -> Vec<(ExportKey, &Placement)> {
        let needle = actor_path_or_leaf.trim();
        if needle.is_empty() {
            return Vec::new();
        }
        let needle_lower = needle.to_ascii_lowercase();
        let is_bare_leaf = !needle_lower.contains('.');
        let actor_prefix = format!("{needle_lower}.");
        let leaf_segment = is_bare_leaf.then(|| format!(".{needle_lower}."));
        let mut exact_or_prefix = Vec::new();
        let mut leaf_matches = Vec::new();
        for (&key, placement) in self.placements.iter() {
            let p_lower = placement.path.to_ascii_lowercase();
            if p_lower == needle_lower || p_lower.starts_with(&actor_prefix) {
                exact_or_prefix.push((key, placement));
            } else if let Some(ref seg) = leaf_segment
                && p_lower.contains(seg.as_str())
            {
                leaf_matches.push((key, placement));
            }
        }
        if !exact_or_prefix.is_empty() {
            exact_or_prefix
        } else {
            leaf_matches
        }
    }

    /// The counts a report needs, over every placement and over the ones not hidden.
    pub fn summary(&self) -> SceneSummary {
        let mut s = SceneSummary::default();
        let mut meshes_drawn = DetSet::new();
        let mut textures_all = DetSet::new();
        let mut textures_drawn = DetSet::new();
        for p in self.placements.values() {
            s.placements = s.placements.saturating_add(1);
            let hidden = p.is_hidden();
            if hidden {
                s.hidden = s.hidden.saturating_add(1);
            } else {
                meshes_drawn.insert(p.mesh.clone());
            }
            let triangles = self
                .meshes
                .get(p.mesh.as_str())
                .and_then(SceneMesh::lod0_triangles)
                .unwrap_or(0);
            s.triangles_all = s.triangles_all.saturating_add(triangles);
            if !hidden {
                s.triangles_drawn = s.triangles_drawn.saturating_add(triangles);
            }
            for material in self.effective_materials(p).into_iter().flatten() {
                if let Some(m) = self.materials.get(material.as_str()) {
                    for t in &m.textures {
                        textures_all.insert(t.path.clone());
                        if !hidden {
                            textures_drawn.insert(t.path.clone());
                        }
                    }
                }
            }
        }
        s.meshes = self.meshes.len();
        s.meshes_drawn = meshes_drawn.len();
        for m in self.meshes.values() {
            match m.status {
                MeshStatus::Decoded(_) => s.meshes_decoded = s.meshes_decoded.saturating_add(1),
                MeshStatus::NotYet(_) => s.meshes_not_yet = s.meshes_not_yet.saturating_add(1),
                MeshStatus::Refused(_) => s.meshes_refused = s.meshes_refused.saturating_add(1),
            }
        }
        s.textures_named = self.textures.len();
        s.textures_all = textures_all.len();
        s.textures_drawn = textures_drawn.len();
        for g in &self.gaps {
            let n = s
                .gaps
                .entry((g.part, g.not_yet.what.to_string()))
                .or_insert(0);
            *n = n.saturating_add(1);
        }
        s
    }
}

/// The counts of [`Scene::summary`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SceneSummary {
    pub placements: usize,
    pub hidden: usize,
    /// Distinct meshes over every placement, and over the ones not hidden.
    pub meshes: usize,
    pub meshes_drawn: usize,
    pub meshes_decoded: usize,
    pub meshes_not_yet: usize,
    pub meshes_refused: usize,
    /// Every texture a scene material names, and those the effective materials of all (or of the not hidden)
    /// placements name.
    pub textures_named: usize,
    pub textures_all: usize,
    pub textures_drawn: usize,
    /// LOD 0 triangles summed over placements (a mesh that did not decode counts 0).
    pub triangles_all: u64,
    pub triangles_drawn: u64,
    /// Gaps by part and reason.
    pub gaps: DetMap<(GapPart, String), usize>,
}

/// Output of [`Scene::decode_terrains`]: decoded world-space terrain meshes and any per-actor errors.
#[non_exhaustive]
#[derive(Debug, Clone, Default)]
pub struct DecodedTerrains {
    pub meshes: Vec<crate::terrain::TerrainMesh>,
    /// Owning level package name for each entry of [`Self::meshes`], in the same order.
    pub mesh_levels: Vec<String>,
    pub errors: Vec<String>,
}

impl DecodedTerrains {
    /// Total triangles across all decoded terrain meshes.
    pub fn total_triangles(&self) -> usize {
        self.meshes.iter().map(|m| m.triangle_count).sum()
    }
}

/// Output of [`Scene::decode_bsp_batches`]: material-grouped BSP surface batches and any per-model errors.
#[non_exhaustive]
#[derive(Debug, Clone, Default)]
pub struct DecodedBsp {
    pub batches: Vec<crate::bsp::BspSurfaceBatch>,
    pub errors: Vec<String>,
}

impl DecodedBsp {
    /// Total triangles across all decoded BSP batches.
    pub fn total_triangles(&self) -> usize {
        self.batches.iter().map(|b| b.indices.len() / 3).sum()
    }
}

/// Why [`Scene::decode_texture`] gave no texture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextureError {
    NotInScene(String),
    NotYet(NotYet),
    Refused(AssetError),
}

impl fmt::Display for TextureError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TextureError::NotInScene(p) => write!(f, "texture {p} is not in the scene"),
            TextureError::NotYet(n) => write!(f, "{n}"),
            TextureError::Refused(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for TextureError {}

/// The texture classes `ow_assets::texture::read_texture` decodes.
pub const TEXTURE_CLASSES: [&str; 2] = ["Engine.Texture2D", "Engine.TerrainWeightMapTexture"];

/// Whether `cls` names a texture class `ow_assets::texture::read_texture` decodes (ASCII case-insensitive).
pub fn is_texture_class(cls: &str) -> bool {
    TEXTURE_CLASSES.iter().any(|c| c.eq_ignore_ascii_case(cls))
}

fn texture_class_not_yet() -> NotYet {
    NotYet::layer_absent(
        "a texture class ow-assets does not read (it reads Texture2D and TerrainWeightMapTexture)",
        "an ow-assets reader for the class",
        RECORD,
    )
}

fn no_holder(kind: &str) -> NotYet {
    NotYet::not_read(
        format!("{kind} export: no installed package holds its path"),
        RECORD,
    )
}

/// A collection actor's component, as its tail poses it.
#[derive(Debug, Clone, Copy)]
struct CollectionEntry {
    collection: i32,
    matrix: [f32; 16],
    scale3d: [f32; 3],
    scale: f32,
}

/// Why a component is not placed: an exclusion recorded in the scene, or an error that stops the load.
enum Skip {
    Excluded(Exclusion),
    Fatal(SceneError),
}

impl Skip {
    /// The component or its owner could not be loaded or read: an exclusion, not an error of the scene.
    fn load_failed(reason: impl ToString) -> Skip {
        Skip::Excluded(Exclusion::LoadFailed(reason.to_string()))
    }
}

impl<E: Into<SceneError>> From<E> for Skip {
    fn from(e: E) -> Self {
        Skip::Fatal(e.into())
    }
}

/// What a reference resolved to: the export `(package, index)` that defines it, if any.
type Resolved = Result<Option<(PackageId, i32)>, StoreError>;

/// One level's collection actors, read before its components.
#[derive(Debug, Default)]
struct Collections {
    /// Component export -> its tail pose.
    poses: DetMap<i32, CollectionEntry>,
    /// Collection export -> its `bHidden`.
    hidden: DetMap<i32, bool>,
    /// Collection export -> why it could not be read.
    broken: DetMap<i32, String>,
    /// Components two entries list (a gap; never placed).
    listed_twice: DetSet<i32>,
}

/// Cached outcome of visiting a single `Material` or `MaterialInstance` node in a parent chain so
/// shared parent/master materials are not re-walked and their `Expressions` arrays are not re-scanned
/// for every child `MaterialInstance` (100% deterministic; partial-error nodes are not cached).
#[derive(Debug, Clone)]
enum CachedMatStep {
    LoadFailed(String),
    NotYet {
        class: String,
        not_yet: NotYet,
    },
    Instance {
        class: String,
        textures: Vec<(String, Option<String>)>,
        parent: Option<ObjRef>,
        parent_path: Option<String>,
    },
    Base {
        class: String,
        two_sided: Option<bool>,
        textures: Vec<(String, Option<String>)>,
    },
}

/// The load in progress.
struct Loader<'a> {
    defs: &'a mut DefStore,
    space: &'a mut ObjectSpace,
    /// `true` when `defs` has any installed overlay (disables direct tag fast path).
    has_overlays: bool,
    /// `true` when `level_paths` only indexed `StaticMesh`/`Texture2D`/`TextureCube` exports
    /// (other classes fall back to a package scan in `in_levels`).
    level_paths_filtered_only: bool,
    /// Class path -> its reflection `ClassKey`, where the store has one (avoids laying out unrelated classes).
    class_keys: DetMap<String, Option<ClassKey>>,
    /// Base class path -> its reflection `ClassKey` (`base_class_key`).
    base_keys: DetMap<String, ClassKey>,
    /// Base class path -> its layout (`base_class`).
    bases: DetMap<String, ClassId>,
    scene: Scene,
    /// Duplicate signatures of interactive-object components seen so far.
    signatures: DetSet<String>,
    /// Mesh / cooked-texture references already resolved by `(package, reference)`.
    resolved: DetMap<(PackageId, i32), Resolved>,
    /// Cross-package cache for pure external imports keyed by `(folded_path, import_class_name)`.
    resolved_imports: FixedHashMap<(String, String), Resolved>,
    /// Cached mesh paths keyed by `(package, reference)` once registered in `scene.meshes`.
    mesh_paths: FixedHashMap<(PackageId, i32), String>,
    /// Cached section-material paths keyed by `(package, reference)`.
    section_material_cache: FixedHashMap<(PackageId, i32), Option<String>>,
    /// Cached override material handles keyed by `(package, reference)`.
    override_handle_cache: FixedHashMap<(PackageId, i32), ObjRef>,
    /// Cached material paths keyed by `ObjRef` once registered in `scene.materials`.
    material_paths: FixedHashMap<ObjRef, String>,
    /// Cached single-node step results along material parent chains keyed by `ObjRef`.
    material_steps: FixedHashMap<ObjRef, CachedMatStep>,
    /// Per level package: folded export path -> the exports at it, in export order (lookup-only).
    level_paths: DetMap<PackageId, FixedHashMap<String, Vec<i32>>>,
    /// Per level index: pre-scanned export tables, class caches, and pre-parsed component/actor tags.
    pre_scanned: Vec<Option<PreScannedLevel>>,
    /// Base `Material` objects whose cooked texture list has already been scanned into [`Scene::textures`].
    cooked_materials_done: DetSet<ObjRef>,
    /// In-level `StaticMesh` exports pre-decoded in parallel via [`decode_meshes_parallel`] before level walks.
    predecoded_meshes: DetMap<(PackageId, i32), Result<MeshAsset, AssetError>>,
    /// Cached CDO defaults for `LevelStreaming*` classes (`None` = use slow `DefStore::load_export` path).
    streaming_cdo_defaults: DetMap<String, Option<String>>,
    /// Cached CDO defaults for `Engine.StaticMeshComponent` (`Some(None)` = use slow fallback).
    smc_cdo_defaults: Option<Option<ComponentDefaults>>,
    /// Cached archetype defaults for `(package, archetype_ref)` of `Engine.StaticMeshComponent`.
    smc_archetype_defaults: DetMap<(PackageId, i32), Option<ComponentDefaults>>,
    /// Cached CDO defaults per placed actor class (`None` = use slow fallback).
    actor_cdo_defaults: DetMap<String, Option<ActorDefaults>>,
    /// Cached archetype defaults per `(package, archetype_ref, class_path)` for placed actors.
    actor_archetype_defaults: DetMap<(PackageId, i32, String), Option<ActorDefaults>>,
    /// Running count of expanded `InstancedStaticMeshComponent` placements across the scene.
    instanced_foliage_count: usize,
    /// Next deterministic negative export key for expanded `InstancedStaticMeshComponent` instances.
    next_instanced_export: i32,
}

impl<'a> Loader<'a> {
    fn new(
        defs: &'a mut DefStore,
        space: &'a mut ObjectSpace,
        scene: Scene,
        level_paths: DetMap<PackageId, FixedHashMap<String, Vec<i32>>>,
    ) -> Self {
        let has_overlays = defs.overlay_status(OverlayId::new(0)).is_some();
        Loader {
            defs,
            space,
            has_overlays,
            level_paths_filtered_only: false,
            class_keys: DetMap::new(),
            base_keys: DetMap::new(),
            bases: DetMap::new(),
            scene,
            signatures: DetSet::new(),
            resolved: DetMap::new(),
            resolved_imports: FixedHashMap::default(),
            mesh_paths: FixedHashMap::default(),
            section_material_cache: FixedHashMap::default(),
            override_handle_cache: FixedHashMap::default(),
            material_paths: FixedHashMap::default(),
            material_steps: FixedHashMap::default(),
            level_paths,
            pre_scanned: Vec::new(),
            cooked_materials_done: DetSet::new(),
            predecoded_meshes: DetMap::new(),
            streaming_cdo_defaults: DetMap::new(),
            smc_cdo_defaults: None,
            smc_archetype_defaults: DetMap::new(),
            actor_cdo_defaults: DetMap::new(),
            actor_archetype_defaults: DetMap::new(),
            instanced_foliage_count: 0,
            next_instanced_export: -1_000_000,
        }
    }

    fn can_fast_read_package(&self, package: PackageId) -> bool {
        if self.has_overlays || !matches!(self.defs.policy(), IdentityPolicy::FirstInScanOrder) {
            return false;
        }
        let pkg = self.package(package);
        self.defs.packages().paths_named(&pkg.name).len() == 1
    }

    /// Reads `PackageName` of a `LevelStreaming*` export directly from its tags + CDO defaults when eligible,
    /// avoiding triggering global index / heap allocations before sublevels finish loading. Returns `Ok(None)` when
    /// the export must fall back to [`DefStore::load_export`].
    fn streaming_package_name_fast(
        &mut self,
        package: PackageId,
        index: i32,
        class: &str,
        fast_pkg: bool,
    ) -> Result<Option<String>, SceneError> {
        if !fast_pkg {
            return Ok(None);
        }
        let (archetype, rel_path, rooted_at_pkg) = {
            let pkg = self.package(package);
            let entry = pkg.object(index)?;
            let rel = pkg.path_of(index)?;
            let rooted = outermost_is_package_or_import(pkg, index)?;
            (entry.archetype, rel, rooted)
        };
        if rooted_at_pkg || is_default_object_path(&rel_path) {
            return Ok(None);
        }
        if self.defs.mode() != ParityMode::Reference
            && archetype != 0
            && !arch_is_exact_cdo(self.package(package), archetype, class)
        {
            return Ok(None);
        }
        let default_name = match self.streaming_cdo_defaults.get(class) {
            Some(cached) => cached.clone(),
            None => {
                let computed = self.load_streaming_cdo_default(class)?;
                self.streaming_cdo_defaults
                    .insert(class.to_string(), computed.clone());
                computed
            }
        };
        let Some(default_name) = default_name else {
            return Ok(None);
        };
        let pkg = self.package(package);
        let Ok(tagged) = props::read_tagged(
            pkg,
            index,
            PropertyPrefix::Ordinary.bytes(),
            &NoArrayTypes,
        ) else {
            return Ok(None);
        };
        let mut found: Option<String> = None;
        for entry in &tagged.entries {
            if entry.name.eq_ignore_ascii_case("PackageName") {
                if entry.index != 0 {
                    return Ok(None);
                }
                match &entry.value {
                    PropValue::Name(s) => found = Some(s.clone()),
                    _ => return Ok(None),
                }
            }
        }
        Ok(Some(found.unwrap_or(default_name)))
    }

    fn load_streaming_cdo_default(&mut self, class: &str) -> Result<Option<String>, SceneError> {
        let class_id = self.base_class(class)?;
        let actor = self.base_class("Engine.Actor")?;
        let component = self.base_class("Core.Component")?;
        if self.space.classes.is_child_of(class_id, actor)
            || self.space.classes.is_child_of(class_id, component)
        {
            return Ok(None);
        }
        let Ok(cdo) = self.defs.class_default(self.space, class) else {
            return Ok(None);
        };
        match read(self.space, cdo, "PackageName") {
            Ok(Some(Value::Name(n))) => Ok(Some(self.space.names.text(*n).to_string())),
            _ => Ok(None),
        }
    }

    fn ensure_smc_cdo_defaults(&mut self) -> Result<Option<ComponentDefaults>, SceneError> {
        if let Some(cached) = &self.smc_cdo_defaults {
            return Ok(cached.clone());
        }
        let smc_class = match self.base_class(STATIC_MESH_COMPONENT) {
            Ok(c) => c,
            Err(_) => {
                self.smc_cdo_defaults = Some(None);
                return Ok(None);
            }
        };
        let actor_comp = match self.base_class("Engine.ActorComponent") {
            Ok(c) => c,
            Err(_) => {
                self.smc_cdo_defaults = Some(None);
                return Ok(None);
            }
        };
        if !self.space.classes.is_child_of(smc_class, actor_comp) {
            self.smc_cdo_defaults = Some(None);
            return Ok(None);
        }
        let Ok(cdo) = self.defs.class_default(self.space, STATIC_MESH_COMPONENT) else {
            self.smc_cdo_defaults = Some(None);
            return Ok(None);
        };
        let parsed = read_component_defaults(self.space, cdo, None);
        self.smc_cdo_defaults = Some(parsed.clone());
        Ok(parsed)
    }

    fn smc_defaults_for(
        &mut self,
        package: PackageId,
        archetype: i32,
    ) -> Result<Option<ComponentDefaults>, SceneError> {
        let Some(cdo_defaults) = self.ensure_smc_cdo_defaults()? else {
            return Ok(None);
        };
        if self.defs.mode() == ParityMode::Reference || archetype == 0 {
            return Ok(Some(cdo_defaults));
        }
        if let Some(cached) = self.smc_archetype_defaults.get(&(package, archetype)) {
            return Ok(cached.clone());
        }
        let computed = if arch_is_exact_cdo(self.package(package), archetype, STATIC_MESH_COMPONENT) {
            Some(cdo_defaults)
        } else if self
            .package(package)
            .object(archetype)
            .is_ok_and(|e| e.name.starts_with("Default__"))
        {
            None
        } else {
            match self.defs.resolve_ref(self.space, package, archetype) {
                Ok(Some(arch_obj)) if self.defs.is_loaded(self.space, arch_obj) => {
                    let smc_class = self.base_class(STATIC_MESH_COMPONENT)?;
                    let arch_class = self.space.heap.get(arch_obj)?.class;
                    if self.space.classes.is_child_of(smc_class, arch_class) {
                        read_component_defaults(self.space, arch_obj, Some(&cdo_defaults))
                    } else {
                        None
                    }
                }
                _ => None,
            }
        };
        self.smc_archetype_defaults
            .insert((package, archetype), computed.clone());
        Ok(computed)
    }

    fn ensure_actor_cdo_defaults(
        &mut self,
        class_path: &str,
    ) -> Result<Option<ActorDefaults>, SceneError> {
        if let Some(&cached) = self.actor_cdo_defaults.get(class_path) {
            return Ok(cached);
        }
        if class_path.contains("CollectionActor") {
            self.actor_cdo_defaults.insert(class_path.to_string(), None);
            return Ok(None);
        }
        let computed = (|| -> Option<ActorDefaults> {
            let class_id = self.base_class(class_path).ok()?;
            let actor_id = self.base_class("Engine.Actor").ok()?;
            if !self.space.classes.is_child_of(class_id, actor_id) {
                return None;
            }
            let cdo = self.defs.class_default(self.space, class_path).ok()?;
            let pose = actor_pose(self.space, cdo).ok()?;
            let hidden = read_bool(self.space, cdo, "bHidden").ok()?;
            Some(ActorDefaults { pose, hidden })
        })();
        self.actor_cdo_defaults
            .insert(class_path.to_string(), computed);
        Ok(computed)
    }

    fn actor_defaults_for(
        &mut self,
        package: PackageId,
        class_path: &str,
        archetype: i32,
    ) -> Result<Option<ActorDefaults>, SceneError> {
        let Some(cdo_defaults) = self.ensure_actor_cdo_defaults(class_path)? else {
            return Ok(None);
        };
        if self.defs.mode() == ParityMode::Reference || archetype == 0 {
            return Ok(Some(cdo_defaults));
        }
        let key = (package, archetype, class_path.to_string());
        if let Some(&cached) = self.actor_archetype_defaults.get(&key) {
            return Ok(cached);
        }
        let computed = if arch_is_exact_cdo(self.package(package), archetype, class_path) {
            Some(cdo_defaults)
        } else if self
            .package(package)
            .object(archetype)
            .is_ok_and(|e| e.name.starts_with("Default__"))
        {
            None
        } else {
            match self.defs.resolve_ref(self.space, package, archetype) {
                Ok(Some(arch_obj)) if self.defs.is_loaded(self.space, arch_obj) => {
                    let class_id = self.base_class(class_path)?;
                    let arch_class = self.space.heap.get(arch_obj)?.class;
                    if self.space.classes.is_child_of(class_id, arch_class) {
                        let pose = actor_pose(self.space, arch_obj).ok();
                        let hidden = read_bool(self.space, arch_obj, "bHidden").ok();
                        pose.zip(hidden).map(|(pose, hidden)| ActorDefaults { pose, hidden })
                    } else {
                        None
                    }
                }
                _ => None,
            }
        };
        self.actor_archetype_defaults.insert(key, computed);
        Ok(computed)
    }

    // ------------------------------------------------------------------------------------------------- levels

    /// The persistent level and every level a `LevelStreaming*` object names, breadth first, each once (folded).
    ///
    /// Discovered streaming sublevels queued in `pending` are pre-read and LZO-decompressed concurrently via bounded
    /// `std::thread::scope` workers (`1..=MAX_SCENE_WORKERS`), then adopted into `PackageStore` in exact BFS order
    /// when popped so `PackageId` assignment, `Scene::levels` order, and error ordering are bit-for-bit identical to
    /// serial loading.
    fn levels(&mut self, map: &PackageName, file: Option<&std::path::Path>) -> Result<(), SceneError> {
        let mut pending = VecDeque::from([map.as_str().to_string()]);
        let mut seen = DetSet::new();
        let mut preloaded: DetMap<PathBuf, Arc<Package>> = DetMap::new();
        while let Some(name) = pending.pop_front() {
            if !seen.insert(name.to_ascii_lowercase()) {
                continue;
            }
            let parsed = PackageName::parse(&name).map_err(|_| SceneError::BadLevelName {
                level: self.scene.map.clone(),
                name: name.clone(),
            })?;
            let store = self.defs.code_mut().1;
            let package = match file {
                Some(path) if self.scene.levels.is_empty() => store.load_path(path)?,
                _ => {
                    let cached = {
                        let paths = store.paths_named(parsed.as_str());
                        if paths.len() == 1 {
                            preloaded.remove(&paths[0])
                        } else {
                            None
                        }
                    };
                    match cached {
                        Some(pkg) => store.adopt(pkg)?,
                        None => store.load(&parsed)?,
                    }
                }
            };
            self.scene.levels.push(SceneLevel {
                name: name.clone(),
                package,
            });
            let pkg_arc = self.defs.packages().shared(package);
            // Pre-load unloaded script packages referenced by this level's class imports (plus `Engine`/`Core`)
            // concurrently so LZO decompression runs in parallel, while adopting each package strictly on demand
            // in exact export/reflection order.
            {
                let store = self.defs.packages();
                let mut script_paths: Vec<PathBuf> = Vec::new();
                let mut queued_scripts: DetSet<PathBuf> = DetSet::new();
                let mut maybe_queue = |pkg_name: &str| {
                    let Ok(parsed_pkg) = PackageName::parse(pkg_name) else {
                        return;
                    };
                    let paths = store.paths_named(parsed_pkg.as_str());
                    if paths.len() != 1 {
                        return;
                    }
                    let path = &paths[0];
                    if preloaded.contains_key(path) || !queued_scripts.insert(path.clone()) {
                        return;
                    }
                    if matches!(store.loaded_named(&parsed_pkg), Ok(None)) {
                        script_paths.push(path.clone());
                    }
                };
                maybe_queue("Engine");
                maybe_queue("Core");
                for (i, imp) in pkg_arc.imports.iter().enumerate() {
                    if imp.class_name != "Class" {
                        continue;
                    }
                    let Ok(mut cur) = i32::try_from(i + 1).map(|v| -v) else {
                        break;
                    };
                    for _ in 0..ow_package::package::MAX_OUTER_DEPTH {
                        let Ok(obj) = pkg_arc.object(cur) else {
                            break;
                        };
                        if obj.outer == 0 {
                            maybe_queue(&obj.name);
                            break;
                        }
                        if obj.outer > 0 {
                            break;
                        }
                        cur = obj.outer;
                    }
                }
                if script_paths.len() > 1 {
                    let mut sized: Vec<(u64, usize, PathBuf)> = script_paths
                        .into_iter()
                        .enumerate()
                        .map(|(i, p)| {
                            let bytes = std::fs::metadata(&p).map_or(0, |m| m.len());
                            (bytes, i, p)
                        })
                        .collect();
                    sized.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
                    let scheduled: Vec<PathBuf> = sized.into_iter().map(|(_, _, p)| p).collect();
                    let loaded = parallel_map(&scheduled, |path| Package::load(path));
                    for (path, res) in scheduled.into_iter().zip(loaded) {
                        if let Ok(pkg) = res {
                            preloaded.insert(path, pkg);
                        }
                    }
                }
            }
            // Adopt `Engine` and `Core` in exact lookup order if pre-loaded.
            for core_name in ["Engine", "Core"] {
                let adopt_pkg = {
                    let paths = self.defs.packages().paths_named(core_name);
                    if paths.len() == 1 {
                        preloaded.remove(&paths[0])
                    } else {
                        None
                    }
                };
                if let Some(pkg) = adopt_pkg {
                    self.defs.code_mut().1.adopt(pkg)?;
                }
            }
            // Looked up once a level has loaded, so a missing map is reported as such.
            let streaming = self.base_class_key("Engine.LevelStreaming")?;
            let fast_pkg = self.can_fast_read_package(package);
            let count = pkg_arc.exports.len();
            let mut class_cache = ClassPathCache::new(&pkg_arc);
            // Cache `is_child_of(class_ref, streaming)` per distinct class_ref in this package so
            // tight export loops touch reflection at most once per unique class.
            let mut is_streaming_by_import: Vec<Option<bool>> = vec![None; pkg_arc.imports.len()];
            let mut is_streaming_by_export: DetMap<i32, bool> = DetMap::new();
            for index in 1..=i32::try_from(count).unwrap_or(i32::MAX) {
                let class_ref = pkg_arc.object(index)?.class;
                let cached = if class_ref == 0 {
                    Some(false)
                } else if class_ref < 0 {
                    usize::try_from(-(i64::from(class_ref) + 1))
                        .ok()
                        .and_then(|s| is_streaming_by_import.get(s).copied().flatten())
                } else {
                    is_streaming_by_export.get(&class_ref).copied()
                };
                let is_streaming = match cached {
                    Some(b) => b,
                    None => {
                        let class_str = class_cache.resolve(&pkg_arc, class_ref)?.to_string();
                        if let Some((pkg_prefix, _)) = class_str.split_once('.') {
                            let adopt_pkg = {
                                let paths = self.defs.packages().paths_named(pkg_prefix);
                                if paths.len() == 1 {
                                    preloaded.remove(&paths[0])
                                } else {
                                    None
                                }
                            };
                            if let Some(pkg) = adopt_pkg {
                                self.defs.code_mut().1.adopt(pkg)?;
                            }
                        }
                        let b = self.is_child_key(&class_str, streaming)?;
                        if class_ref < 0
                            && let Ok(s) = usize::try_from(-(i64::from(class_ref) + 1))
                            && s < is_streaming_by_import.len()
                        {
                            is_streaming_by_import[s] = Some(b);
                        } else if class_ref > 0 {
                            is_streaming_by_export.insert(class_ref, b);
                        }
                        b
                    }
                };
                if !is_streaming {
                    continue;
                }
                let class_str = class_cache.resolve(&pkg_arc, class_ref)?.to_string();
                let sub = match self.streaming_package_name_fast(package, index, &class_str, fast_pkg)? {
                    Some(sub) => sub,
                    None => {
                        let o = self.defs.load_export(
                            self.space,
                            package,
                            index,
                            PropertyPrefix::Ordinary,
                        )?;
                        let sub = match read(self.space, o, "PackageName") {
                            Ok(Some(Value::Name(n))) => Ok(self.space.names.text(*n).to_string()),
                            Ok(Some(v)) => {
                                Err(format!("PackageName is a {}, not a name", v.kind_name()))
                            }
                            Ok(None) => Err("the class declares no PackageName".to_string()),
                            Err(reason) => Err(reason),
                        };
                        match sub {
                            Ok(sub) => sub,
                            Err(reason) => {
                                let path = pkg_arc.path_of(index)?;
                                return Err(bad(&format!("{name}:{path}"), &reason));
                            }
                        }
                    }
                };
                if sub != "None" {
                    pending.push_back(sub);
                }
            }
            // Pre-load any newly discovered, unique, unloaded streaming sublevels in parallel so LZO decompression
            // runs across multiple cores while adoption stays strictly in BFS pop order above.
            if pending.len() > 1 {
                let store = self.defs.packages();
                let mut to_load: Vec<PathBuf> = Vec::new();
                let mut queued_paths: DetSet<PathBuf> = DetSet::new();
                for candidate in &pending {
                    if seen.contains(&candidate.to_ascii_lowercase()) {
                        continue;
                    }
                    let Ok(parsed_cand) = PackageName::parse(candidate) else {
                        continue;
                    };
                    let paths = store.paths_named(parsed_cand.as_str());
                    if paths.len() != 1 {
                        continue;
                    }
                    let path = &paths[0];
                    if preloaded.contains_key(path) || !queued_paths.insert(path.clone()) {
                        continue;
                    }
                    if matches!(store.loaded_named(&parsed_cand), Ok(None)) {
                        to_load.push(path.clone());
                    }
                }
                if to_load.len() > 1 {
                    // Schedule largest streaming sublevels first (LPT) so big sublevels (e.g. Sanctuary_Dynamic)
                    // overlap with smaller sublevels rather than creating a single-thread tail straggler.
                    let mut sized: Vec<(u64, usize, PathBuf)> = to_load
                        .into_iter()
                        .enumerate()
                        .map(|(i, p)| {
                            let bytes = std::fs::metadata(&p).map_or(0, |m| m.len());
                            (bytes, i, p)
                        })
                        .collect();
                    sized.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
                    let scheduled: Vec<PathBuf> = sized.into_iter().map(|(_, _, p)| p).collect();
                    let loaded = parallel_map(&scheduled, |path| Package::load(path));
                    for (path, res) in scheduled.into_iter().zip(loaded) {
                        if let Ok(pkg) = res {
                            preloaded.insert(path, pkg);
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// Pre-builds per-level path tables, pre-scans level exports & component/actor tags, and decodes unique in-level
    /// `StaticMesh` exports referenced by placed or collection `StaticMeshComponent`s concurrently across bounded
    /// `std::thread::scope` workers.
    ///
    /// Pure read-only pass over the already-loaded level `Arc<Package>`s: never mutates `PackageStore`, `DefStore`,
    /// or `ObjectSpace`, and hands pre-scanned metadata and decoded `MeshAsset`s to [`Loader::level`] and
    /// [`Loader::mesh`] in exact ascending level and export order.
    fn predecode_level_meshes(&mut self) {
        if self.scene.levels.is_empty() {
            return;
        }
        let level_pkgs: Vec<(PackageId, Arc<Package>)> = self
            .scene
            .levels
            .iter()
            .map(|l| (l.package, self.defs.packages().shared(l.package)))
            .collect();

        // Single fused read-only parallel pass over all loaded levels: builds folded export path tables
        // (`level_paths`), caches class paths, counts `TerrainComponent` children, indexes collection actors and
        // `TheWorld.PersistentLevel.*` exports, pre-parses `StaticMeshComponent` / placed actor / preview tags, and
        // collects `StaticMesh` references for parallel decoding.
        let scanned: Vec<(
            Option<FixedHashMap<String, Vec<i32>>>,
            PreScannedLevel,
            Vec<(PackageId, i32)>,
        )> = parallel_map(&level_pkgs, |(pid, pkg)| {
            let mut index_map: FixedHashMap<String, Vec<i32>> = FixedHashMap::default();
            let mut path_table_ok = true;
            let mut refs = Vec::new();
            let mut class_cache = ClassPathCache::new(pkg);
            let mut collection_exports = Vec::new();
            let mut level_exports = Vec::new();
            let mut preparsed_components: FixedHashMap<i32, PreParsedComponent> =
                FixedHashMap::default();
            let mut preparsed_actors: FixedHashMap<i32, PreParsedActor> = FixedHashMap::default();
            let mut preparsed_previews: FixedHashMap<i32, Result<Option<i32>, String>> =
                FixedHashMap::default();
            let mut terrain_component_counts: FixedHashMap<i32, u32> = FixedHashMap::default();
            let mut first_error: Option<(i32, PackageError)> = None;

            let count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);
            for index in 1..=count {
                let entry = match pkg.object(index) {
                    Ok(e) => e,
                    Err(err) => {
                        if first_error.is_none() {
                            first_error = Some((index, err));
                        }
                        path_table_ok = false;
                        continue;
                    }
                };
                let class_str = match class_cache.resolve(pkg, entry.class) {
                    Ok(c) => c,
                    Err(err) => {
                        if first_error.is_none() {
                            first_error = Some((index, err));
                        }
                        path_table_ok = false;
                        continue;
                    }
                };
                if class_str == MESH_COLLECTION {
                    collection_exports.push(index);
                } else if class_str == "Engine.TerrainComponent" && entry.outer > 0 {
                    let n = terrain_component_counts.entry(entry.outer).or_insert(0);
                    *n = n.saturating_add(1);
                }

                let path = match pkg.path_of(index) {
                    Ok(p) => {
                        if path_table_ok {
                            index_map
                                .entry(p.to_ascii_lowercase())
                                .or_default()
                                .push(index);
                        }
                        p
                    }
                    Err(err) => {
                        if first_error.is_none() {
                            first_error = Some((index, err));
                        }
                        path_table_ok = false;
                        continue;
                    }
                };

                if !path.starts_with(LEVEL_PREFIX) {
                    continue;
                }

                // Pre-parse placed component / actor / preview tags in parallel on this worker thread.
                let is_smc = class_str == STATIC_MESH_COMPONENT
                    || class_str == INTERACTIVE_FOLIAGE_COMPONENT;
                let is_placed_owner = PLACED_OWNER_CLASSES.contains(&class_str);
                let is_preview_owner = PREVIEW_OWNER_CLASSES.contains(&class_str);
                let is_level_actor_candidate = is_placed_owner
                    || class_str == "Engine.PlayerStart"
                    || class_str == "Engine.Terrain";

                if is_smc {
                    let parsed = parse_component_tags_fast(pkg, index);
                    if let Some(mesh_ref) = parsed.static_mesh
                        && mesh_ref != 0
                        && entry.outer > 0
                        && let Ok(owner_class) = class_cache.class_of(pkg, entry.outer)
                        && (owner_class == MESH_COLLECTION
                            || owner_class == "Engine.Level"
                            || PLACED_OWNER_CLASSES.contains(&owner_class))
                    {
                        refs.push((*pid, mesh_ref));
                    }
                    preparsed_components.insert(index, parsed);
                } else if is_level_actor_candidate && entry.outer > 0 {
                    if class_cache
                        .class_of(pkg, entry.outer)
                        .is_ok_and(|c| c == "Engine.Level")
                    {
                        preparsed_actors.insert(index, parse_actor_tags_fast(pkg, index));
                    }
                } else if is_preview_owner {
                    preparsed_previews.insert(index, preview_mesh(pkg, index));
                }

                level_exports.push(LevelExportRecord {
                    export: index,
                    class_ref: entry.class,
                    outer: entry.outer,
                    path,
                });
            }

            let pre = PreScannedLevel {
                class_cache,
                collection_exports,
                level_exports,
                preparsed_components,
                preparsed_actors,
                preparsed_previews,
                terrain_component_counts,
                first_error,
            };
            (path_table_ok.then_some(index_map), pre, refs)
        });

        let mut per_level_refs: Vec<Vec<(PackageId, i32)>> = Vec::with_capacity(scanned.len());
        self.pre_scanned = Vec::with_capacity(scanned.len());
        for ((id, _), (table, pre, refs)) in level_pkgs.iter().zip(scanned) {
            if let Some(table) = table {
                self.level_paths.insert(*id, table);
            }
            self.pre_scanned.push(Some(pre));
            per_level_refs.push(refs);
        }

        let mut seen: DetSet<(PackageId, i32)> = DetSet::new();
        let mut keys: Vec<(PackageId, i32)> = Vec::new();
        let mut jobs: Vec<(Arc<Package>, i32)> = Vec::new();
        for level_refs in per_level_refs {
            for (pid, mesh_ref) in level_refs {
                let target = if mesh_ref > 0 {
                    Some((pid, mesh_ref))
                } else {
                    self.in_levels(pid, mesh_ref).ok().flatten()
                };
                if let Some(key) = target {
                    if seen.insert(key) {
                        keys.push(key);
                        jobs.push((self.defs.packages().shared(key.0), key.1));
                    }
                }
            }
        }
        if jobs.is_empty() {
            return;
        }
        let decoded = decode_meshes_parallel(&jobs);
        for (key, result) in keys.into_iter().zip(decoded) {
            self.predecoded_meshes.insert(key, result);
        }
    }

    /// Everything of level `level`, in export order.
    fn level(&mut self, level: usize) -> Result<(), SceneError> {
        let level_key = u32::try_from(level).unwrap_or(u32::MAX);
        let package = self.scene.levels[level].package;
        let player_start = self.base_class_key("Engine.PlayerStart")?;
        let light = self.base_class_key("Engine.LightComponent")?;
        let terrain = self.base_class_key("Engine.Terrain")?;
        let fast_pkg = self.can_fast_read_package(package);

        let pre = self.pre_scanned.get_mut(level).and_then(Option::take);
        let Some(pre) = pre else {
            return self.level_unscanned(level, level_key, package, player_start, light, terrain);
        };
        if pre.first_error.is_some() {
            // Preserve exact per-export error order on packages with malformed export/class/path tables.
            return self.level_unscanned(level, level_key, package, player_start, light, terrain);
        }

        // Collection tails first: they pose components that come before them in export order.
        let mut collections = Collections::default();
        for &index in &pre.collection_exports {
            match self.collection(package, index) {
                Ok((hidden, entries)) => {
                    collections.hidden.insert(index, hidden);
                    for (component, entry) in entries {
                        // A component two entries list has no one pose. The tool stops there
                        // (`prepare_level.py` `Scene.build`, "Duplicate collection component"); here it
                        // is a gap, and `placement` excludes the component.
                        if collections.poses.insert(component, entry).is_some()
                            && collections.listed_twice.insert(component)
                        {
                            let path = self.package(package).path_of(component)?;
                            self.scene.gaps.push(Gap {
                                part: GapPart::Collection,
                                object: format!("{}:{path}", self.scene.levels[level].name),
                                not_yet: NotYet::not_read(
                                    "a component two StaticMeshCollectionActor entries list",
                                    RECORD,
                                ),
                            });
                        }
                    }
                }
                Err(reason) => {
                    let path = self.package(package).path_of(index)?;
                    self.scene.gaps.push(Gap {
                        part: GapPart::Collection,
                        object: format!("{}:{path}", self.scene.levels[level].name),
                        not_yet: NotYet::not_read(
                            "StaticMeshCollectionActor tail outside the recorded layout",
                            RECORD,
                        ),
                    });
                    collections.broken.insert(index, reason);
                }
            }
        }

        let pkg_arc = self.defs.packages().shared(package);
        let mut kind_by_import: Vec<Option<LevelExportKind>> = vec![None; pkg_arc.imports.len()];
        let mut kind_by_export: DetMap<i32, LevelExportKind> = DetMap::new();

        for rec in &pre.level_exports {
            let key = ExportKey {
                level: level_key,
                export: rec.export,
            };
            let class_str = match pre.class_cache.get_cached(rec.class_ref) {
                Some(Ok(c)) => c,
                Some(Err(e)) => return Err(e.into()),
                None => return Err(self.class_of(package, rec.export).unwrap_err()),
            };
            let cached_kind = if rec.class_ref == 0 {
                Some(LevelExportKind::Ignore)
            } else if rec.class_ref < 0 {
                usize::try_from(-(i64::from(rec.class_ref) + 1))
                    .ok()
                    .and_then(|s| kind_by_import.get(s).copied().flatten())
            } else {
                kind_by_export.get(&rec.class_ref).copied()
            };
            let kind = match cached_kind {
                Some(k) => k,
                None => {
                    let k = if class_str == STATIC_MESH_COMPONENT
                        || class_str == INTERACTIVE_FOLIAGE_COMPONENT
                    {
                        LevelExportKind::StaticMeshComponent
                    } else if class_str == INSTANCED_STATIC_MESH_COMPONENT {
                        LevelExportKind::InstancedStaticMeshComponent
                    } else if self.is_child_key(class_str, light)? {
                        LevelExportKind::Light
                    } else if self.is_child_key(class_str, player_start)? {
                        LevelExportKind::PlayerStart
                    } else if self.is_child_key(class_str, terrain)? {
                        LevelExportKind::Terrain
                    } else if class_str == "Engine.Model" {
                        LevelExportKind::Model
                    } else if class_str == "Engine.ModelComponent" {
                        LevelExportKind::ModelComponent
                    } else {
                        LevelExportKind::Ignore
                    };
                    if rec.class_ref < 0
                        && let Ok(s) = usize::try_from(-(i64::from(rec.class_ref) + 1))
                        && s < kind_by_import.len()
                    {
                        kind_by_import[s] = Some(k);
                    } else if rec.class_ref > 0 {
                        kind_by_export.insert(rec.class_ref, k);
                    }
                    k
                }
            };
            match kind {
                LevelExportKind::Ignore => {}
                LevelExportKind::StaticMeshComponent => {
                    self.component_fast(
                        level,
                        key,
                        &rec.path,
                        rec.outer,
                        &collections,
                        &pre,
                        fast_pkg,
                    )?;
                }
                LevelExportKind::InstancedStaticMeshComponent => {
                    self.instanced_component(level, key, &rec.path, &collections)?;
                }
                LevelExportKind::Light => {
                    let in_collection = if rec.outer > 0 {
                        let outer_cls = pkg_arc.object(rec.outer)?.class;
                        match pre.class_cache.get_cached(outer_cls) {
                            Some(Ok(c)) => c == LIGHT_COLLECTION,
                            Some(Err(e)) => return Err(e.into()),
                            None => self.class_of(package, rec.outer)? == LIGHT_COLLECTION,
                        }
                    } else {
                        false
                    };
                    let mut n = self
                        .scene
                        .lights
                        .get(class_str)
                        .copied()
                        .unwrap_or_default();
                    n.total = n.total.saturating_add(1);
                    n.in_collections = n.in_collections.saturating_add(u32::from(in_collection));
                    self.scene.lights.insert(class_str.to_string(), n);
                }
                LevelExportKind::PlayerStart => {
                    let pose = self.read_placed_actor_pose_fast_or_load(
                        package,
                        rec.export,
                        class_str,
                        rec.outer,
                        &rec.path,
                        &pre,
                        fast_pkg,
                    )?;
                    self.scene.player_starts.insert(
                        key,
                        PlayerStart {
                            path: rec.path.clone(),
                            class: class_str.to_string(),
                            pose,
                        },
                    );
                }
                LevelExportKind::Terrain => {
                    let pose = self.read_placed_actor_pose_fast_or_load(
                        package,
                        rec.export,
                        class_str,
                        rec.outer,
                        &rec.path,
                        &pre,
                        fast_pkg,
                    )?;
                    let components = pre
                        .terrain_component_counts
                        .get(&key.export)
                        .copied()
                        .unwrap_or(0);
                    self.scene.terrains.insert(
                        key,
                        TerrainActor {
                            path: rec.path.clone(),
                            pose,
                            components,
                        },
                    );
                    self.scene.gaps.push(Gap {
                        part: GapPart::Terrain,
                        object: format!("{}:{}", self.scene.levels[level].name, rec.path),
                        not_yet: NotYet::layer_absent(
                            "terrain height and layer data",
                            "an ow-assets Terrain reader",
                            RECORD,
                        ),
                    });
                }
                LevelExportKind::Model | LevelExportKind::ModelComponent => {
                    let first = !self.scene.models.contains_key(&level_key);
                    let mut m = self
                        .scene
                        .models
                        .get(&level_key)
                        .copied()
                        .unwrap_or_default();
                    if kind == LevelExportKind::Model {
                        m.models = m.models.saturating_add(1);
                    } else {
                        m.components = m.components.saturating_add(1);
                    }
                    self.scene.models.insert(level_key, m);
                    if first {
                        self.scene.gaps.push(Gap {
                            part: GapPart::Bsp,
                            object: self.scene.levels[level].name.clone(),
                            not_yet: NotYet::layer_absent(
                                "BSP model geometry",
                                "an ow-assets Model reader",
                                RECORD,
                            ),
                        });
                    }
                }
            }
        }
        self.place_population_point_def_attachments(level_key, package)?;
        Ok(())
    }

    /// Fallback path for [`Loader::level`] when pre-scanning was skipped or encountered a package table error,
    /// preserving exact per-export error reporting.
    fn level_unscanned(
        &mut self,
        level: usize,
        level_key: u32,
        package: PackageId,
        player_start: ClassKey,
        light: ClassKey,
        terrain: ClassKey,
    ) -> Result<(), SceneError> {
        let count = i32::try_from(self.package(package).exports.len()).unwrap_or(i32::MAX);
        let mut collections = Collections::default();
        for index in 1..=count {
            if self.class_of(package, index)? != MESH_COLLECTION {
                continue;
            }
            match self.collection(package, index) {
                Ok((hidden, entries)) => {
                    collections.hidden.insert(index, hidden);
                    for (component, entry) in entries {
                        if collections.poses.insert(component, entry).is_some()
                            && collections.listed_twice.insert(component)
                        {
                            let path = self.package(package).path_of(component)?;
                            self.scene.gaps.push(Gap {
                                part: GapPart::Collection,
                                object: format!("{}:{path}", self.scene.levels[level].name),
                                not_yet: NotYet::not_read(
                                    "a component two StaticMeshCollectionActor entries list",
                                    RECORD,
                                ),
                            });
                        }
                    }
                }
                Err(reason) => {
                    let path = self.package(package).path_of(index)?;
                    self.scene.gaps.push(Gap {
                        part: GapPart::Collection,
                        object: format!("{}:{path}", self.scene.levels[level].name),
                        not_yet: NotYet::not_read(
                            "StaticMeshCollectionActor tail outside the recorded layout",
                            RECORD,
                        ),
                    });
                    collections.broken.insert(index, reason);
                }
            }
        }

        for index in 1..=count {
            let key = ExportKey {
                level: level_key,
                export: index,
            };
            let class = self.class_of(package, index)?;
            let path = self.package(package).path_of(index)?;
            if !path.starts_with(LEVEL_PREFIX) {
                continue;
            }
            if class == STATIC_MESH_COMPONENT || class == INTERACTIVE_FOLIAGE_COMPONENT {
                self.component(level, key, &path, &collections)?;
            } else if class == INSTANCED_STATIC_MESH_COMPONENT {
                self.instanced_component(level, key, &path, &collections)?;
            } else if self.is_child_key(&class, light)? {
                let outer = self.package(package).object(index)?.outer;
                let in_collection = outer > 0 && self.class_of(package, outer)? == LIGHT_COLLECTION;
                let mut n = self
                    .scene
                    .lights
                    .get(class.as_str())
                    .copied()
                    .unwrap_or_default();
                n.total = n.total.saturating_add(1);
                n.in_collections = n.in_collections.saturating_add(u32::from(in_collection));
                self.scene.lights.insert(class, n);
            } else if self.is_child_key(&class, player_start)? {
                let o = self.defs.load_export(
                    self.space,
                    package,
                    index,
                    PropertyPrefix::PlacedActor,
                )?;
                let pose = actor_pose(self.space, o).map_err(|reason| bad(&path, &reason))?;
                self.scene
                    .player_starts
                    .insert(key, PlayerStart { path, class, pose });
            } else if self.is_child_key(&class, terrain)? {
                self.terrain(level, key, &path)?;
            } else if class == "Engine.Model" || class == "Engine.ModelComponent" {
                let first = !self.scene.models.contains_key(&level_key);
                let mut m = self
                    .scene
                    .models
                    .get(&level_key)
                    .copied()
                    .unwrap_or_default();
                if class == "Engine.Model" {
                    m.models = m.models.saturating_add(1);
                } else {
                    m.components = m.components.saturating_add(1);
                }
                self.scene.models.insert(level_key, m);
                if first {
                    self.scene.gaps.push(Gap {
                        part: GapPart::Bsp,
                        object: self.scene.levels[level].name.clone(),
                        not_yet: NotYet::layer_absent(
                            "BSP model geometry",
                            "an ow-assets Model reader",
                            RECORD,
                        ),
                    });
                }
            }
        }
        self.place_population_point_def_attachments(level_key, package)?;
        Ok(())
    }

    /// Instantiates unbaked `StaticMeshComponent` attachments declared on a
    /// `WillowGame.WillowPopulationPointDefinition` (`PointDef`, e.g. `Common_Meshes.Fogsheet` /
    /// `Mati_FogsheetShadowThick` dark hole caps inside `PopPointDef_PrimalDen_JumpDown1` /
    /// `PopPointDef_PrimalDen_Walk`) onto placed `WillowGame.WillowPopulationPoint` actors in
    /// `package` (**UNVERIFIED** against live `Borderlands2.exe` `BodyComposition` spawning).
    ///
    /// Meshes already placed directly on the `WillowPopulationPoint` actor (e.g. Lightmass-baked
    /// `PrimalBeastDenTop`) are skipped to guarantee zero duplicate geometry. Component
    /// translations are shifted by `-StretchyOffset` (exact structural match verified to
    /// `< 1e-3 uu` on `Glacial_Dynamic.upk` `WillowPopulationPoint_2`, `_31`, and `_67`).
    fn place_population_point_def_attachments(
        &mut self,
        level_key: u32,
        package: PackageId,
    ) -> Result<(), SceneError> {
        const POP_POINT_CLASS: &str = "WillowGame.WillowPopulationPoint";
        const POP_POINT_DEF_CLASS: &str = "WillowGame.WillowPopulationPointDefinition";

        let pkg_arc = self.defs.packages().shared(package);
        let export_count = i32::try_from(pkg_arc.exports.len()).unwrap_or(i32::MAX);

        // 1. Collect StaticMeshComponents owned by a WillowPopulationPointDefinition in this package.
        let mut def_smcs: DetMap<i32, Vec<(i32, String)>> = DetMap::new();
        let mut pop_points: Vec<(i32, String)> = Vec::new();
        for index in 1..=export_count {
            let Ok(entry) = pkg_arc.object(index) else {
                continue;
            };
            if entry.class == 0 {
                continue;
            }
            let Ok(cls) = pkg_arc.path_of(entry.class) else {
                continue;
            };
            if cls == STATIC_MESH_COMPONENT && entry.outer > 0 {
                if let Ok(outer_entry) = pkg_arc.object(entry.outer)
                    && outer_entry.class != 0
                    && pkg_arc
                        .path_of(outer_entry.class)
                        .is_ok_and(|c| c == POP_POINT_DEF_CLASS)
                {
                    let name = pkg_arc
                        .path_of(index)
                        .ok()
                        .and_then(|p| p.rsplit('.').next().map(str::to_string))
                        .unwrap_or_else(|| format!("StaticMeshComponent_{index}"));
                    def_smcs.entry(entry.outer).or_default().push((index, name));
                }
            } else if cls == POP_POINT_CLASS
                && let Ok(path) = pkg_arc.path_of(index)
                && path.starts_with(LEVEL_PREFIX)
            {
                pop_points.push((index, path));
            }
        }
        if def_smcs.is_empty() || pop_points.is_empty() {
            return Ok(());
        }

        // 2. Index meshes already placed directly on each WillowPopulationPoint actor in this level
        //    so Lightmass-baked actor components are never duplicated.
        let mut existing_actor_meshes: DetSet<(String, String)> = DetSet::new();
        for (ek, pl) in self.scene.placements.iter() {
            if ek.level == level_key && pl.owner_class == POP_POINT_CLASS {
                if let Some((actor_prefix, _)) = pl.path.rsplit_once('.') {
                    existing_actor_meshes.insert((actor_prefix.to_string(), pl.mesh.clone()));
                }
            }
        }

        // 3. Instantiate missing PointDef attachment components on each placed WillowPopulationPoint.
        for (actor_export, actor_path) in pop_points {
            let entries = [PropertyPrefix::PlacedActor.bytes(), 26usize, PropertyPrefix::Ordinary.bytes()]
                .into_iter()
                .find_map(|off| props::read_tagged(&pkg_arc, actor_export, off, &NoArrayTypes).ok())
                .map(|stream| stream.entries);
            let Some(entries) = entries else {
                continue;
            };
            let Some(point_def) = io_prop_object(&entries, "PointDef") else {
                continue;
            };
            if point_def <= 0 {
                continue;
            }
            let Some(attachments) = def_smcs.get(&point_def) else {
                continue;
            };
            let Some(actor_pose_val) = read_actor_pose_strict(&entries) else {
                continue;
            };
            let owner_hidden = entries
                .iter()
                .find(|e| e.name.eq_ignore_ascii_case("bHidden"))
                .and_then(|e| match e.value {
                    PropValue::Bool(b) => Some(b),
                    _ => None,
                })
                .unwrap_or(false);
            let stretchy = strict_prop_opt_vec3(&entries, "StretchyOffset")
                .ok()
                .flatten()
                .unwrap_or([0.0, 0.0, 0.0]);

            for (def_smc_export, def_smc_name) in attachments {
                let parsed = parse_component_tags_fast(&pkg_arc, *def_smc_export);
                let Some(mesh_ref) = parsed.static_mesh.filter(|&r| r != 0) else {
                    continue;
                };
                let Ok(mesh_path) = self.mesh(package, mesh_ref) else {
                    continue;
                };
                if existing_actor_meshes.contains(&(actor_path.clone(), mesh_path.clone())) {
                    continue;
                }
                let raw_t = parsed.translation.unwrap_or([0.0, 0.0, 0.0]);
                let translation = [
                    raw_t[0] - stretchy[0],
                    raw_t[1] - stretchy[1],
                    raw_t[2] - stretchy[2],
                ];
                if !translation.iter().all(|v| v.is_finite()) {
                    continue;
                }
                let component_pose = ComponentPose {
                    translation,
                    rotation: parsed.rotation.unwrap_or_default(),
                    scale: parsed.scale.unwrap_or(1.0),
                    scale3d: parsed.scale3d.unwrap_or([1.0, 1.0, 1.0]),
                };
                let hidden_game = parsed.hidden_game.unwrap_or(false);
                let mut materials = Vec::new();
                if let Some(mat_refs) = &parsed.materials {
                    materials.reserve(mat_refs.len());
                    for &r in mat_refs {
                        if r != 0
                            && let Ok(o) = self.defs.handle_of_ref(self.space, package, r)
                            && let Ok(m) = self.material(o)
                        {
                            materials.push(Some(m));
                        } else {
                            materials.push(None);
                        }
                    }
                }
                let mut candidate = ExportKey {
                    level: level_key,
                    export: self.next_instanced_export,
                };
                self.next_instanced_export = self.next_instanced_export.saturating_sub(1);
                while self.scene.placements.contains_key(&candidate) {
                    candidate.export = self.next_instanced_export;
                    self.next_instanced_export = self.next_instanced_export.saturating_sub(1);
                }
                existing_actor_meshes.insert((actor_path.clone(), mesh_path.clone()));
                self.scene.placements.insert(
                    candidate,
                    Placement {
                        path: format!("{actor_path}.{def_smc_name}"),
                        owner_class: POP_POINT_CLASS.to_string(),
                        mesh: mesh_path,
                        pose: Pose::Attached {
                            actor: actor_pose_val,
                            component: component_pose,
                        },
                        hidden: HiddenFlags {
                            hidden_game,
                            owner_hidden,
                        },
                        materials,
                    },
                );
            }
        }
        Ok(())
    }

    fn read_placed_actor_pose_fast_or_load(
        &mut self,
        package: PackageId,
        export: i32,
        class_path: &str,
        outer: i32,
        path: &str,
        pre: &PreScannedLevel,
        fast_pkg: bool,
    ) -> Result<ActorPose, SceneError> {
        if fast_pkg
            && outer > 0
            && !is_default_object_path(path)
            && let Some(actor_res) = self.read_actor_fast(package, export, class_path, outer, pre)?
        {
            return Ok(actor_res.pose);
        }
        let o =
            self.defs
                .load_export(self.space, package, export, PropertyPrefix::PlacedActor)?;
        actor_pose(self.space, o).map_err(|reason| bad(path, &reason))
    }

    fn read_actor_fast(
        &mut self,
        package: PackageId,
        export: i32,
        class_path: &str,
        outer: i32,
        pre: &PreScannedLevel,
    ) -> Result<Option<ActorDefaults>, SceneError> {
        let outer_is_level = {
            let pkg = self.package(package);
            outer > 0
                && pkg
                    .object(outer)
                    .ok()
                    .and_then(|e| pre.class_cache.get_cached(e.class))
                    .is_some_and(|r| r.is_ok_and(|c| c == "Engine.Level"))
        };
        if !outer_is_level {
            return Ok(None);
        }
        let (archetype, rooted_at_pkg) = {
            let pkg = self.package(package);
            let entry = pkg.object(export)?;
            let rooted = outermost_is_package_or_import(pkg, export)?;
            (entry.archetype, rooted)
        };
        if rooted_at_pkg {
            return Ok(None);
        }
        let parsed = match pre.preparsed_actors.get(&export).copied() {
            Some(p) => p,
            None => parse_actor_tags_fast(self.package(package), export),
        };
        if parsed.needs_fallback {
            return Ok(None);
        }
        let Some(defaults) = self.actor_defaults_for(package, class_path, archetype)? else {
            return Ok(None);
        };
        Ok(Some(ActorDefaults {
            pose: ActorPose {
                location: parsed.location.unwrap_or(defaults.pose.location),
                rotation: parsed.rotation.unwrap_or(defaults.pose.rotation),
                draw_scale: parsed.draw_scale.unwrap_or(defaults.pose.draw_scale),
                draw_scale3d: parsed.draw_scale3d.unwrap_or(defaults.pose.draw_scale3d),
            },
            hidden: parsed.b_hidden.unwrap_or(defaults.hidden),
        }))
    }

    // --------------------------------------------------------------------------------------------- placements

    /// Fast component placement backed by parallel pre-parsed component/actor tags and cached archetype/CDO defaults;
    /// falls back to [`Loader::component`] for any edge case (overlays, non-unique files, broken tags/archetypes).
    #[allow(clippy::too_many_arguments)]
    fn component_fast(
        &mut self,
        level: usize,
        key: ExportKey,
        path: &str,
        outer: i32,
        collections: &Collections,
        pre: &PreScannedLevel,
        fast_pkg: bool,
    ) -> Result<(), SceneError> {
        match self.placement_fast(level, key, path, outer, collections, pre, fast_pkg) {
            Ok(Some(p)) => {
                self.scene.placements.insert(key, p);
                Ok(())
            }
            Ok(None) => self.component(level, key, path, collections),
            Err(Skip::Excluded(reason)) => {
                self.scene.excluded.insert(
                    key,
                    Excluded {
                        path: path.to_string(),
                        reason,
                    },
                );
                Ok(())
            }
            Err(Skip::Fatal(e)) => Err(e),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn placement_fast(
        &mut self,
        level: usize,
        key: ExportKey,
        path: &str,
        outer: i32,
        collections: &Collections,
        pre: &PreScannedLevel,
        fast_pkg: bool,
    ) -> Result<Option<Placement>, Skip> {
        if !fast_pkg || is_default_object_path(path) {
            return Ok(None);
        }
        let package = self.scene.levels[level].package;
        let Some(parsed) = pre.preparsed_components.get(&key.export) else {
            return Ok(None);
        };
        if parsed.needs_fallback {
            return Ok(None);
        }
        let (archetype, rooted_at_pkg) = {
            let pkg = self.package(package);
            let entry = pkg.object(key.export)?;
            let rooted = outermost_is_package_or_import(pkg, key.export)?;
            (entry.archetype, rooted)
        };
        if rooted_at_pkg {
            return Ok(None);
        }

        let mesh = match parsed.static_mesh {
            Some(r) if r != 0 => r,
            _ => return Err(Skip::Excluded(Exclusion::NoStaticMesh)),
        };
        let owner_class = if outer > 0 {
            let outer_cls_ref = self.package(package).object(outer)?.class;
            match pre.class_cache.get_cached(outer_cls_ref) {
                Some(Ok(c)) => c.to_string(),
                Some(Err(e)) => return Err(e.into()),
                None => self.class_of(package, outer)?,
            }
        } else {
            String::from("None")
        };

        // Check exclusion predicates before resolving component archetype or owner actor defaults so unsupported
        // owners (e.g. KActor, Perch, Emitter) never trigger wasted DefStore archetype prefetches.
        if collections.listed_twice.contains(&key.export) {
            return Err(Skip::Excluded(Exclusion::CollectionUnreadable(
                "listed by two collection entries".to_string(),
            )));
        }
        let col_entry = collections.poses.get(&key.export).copied();
        if col_entry.is_none() {
            if let Some(reason) = collections.broken.get(&outer) {
                return Err(Skip::Excluded(Exclusion::CollectionUnreadable(
                    reason.clone(),
                )));
            } else if PREVIEW_OWNER_CLASSES.contains(&owner_class.as_str()) {
                let preview = match pre.preparsed_previews.get(&outer) {
                    Some(res) => res.clone().map_err(Skip::load_failed)?,
                    None => preview_mesh(self.package(package), outer).map_err(Skip::load_failed)?,
                };
                return Err(Skip::Excluded(if preview == Some(key.export) {
                    Exclusion::MissionItemPreview
                } else {
                    Exclusion::UnsupportedOwner(owner_class)
                }));
            } else if !PLACED_OWNER_CLASSES.contains(&owner_class.as_str()) {
                return Err(Skip::Excluded(Exclusion::UnsupportedOwner(owner_class)));
            }
        }

        let Some(comp_defaults) = self.smc_defaults_for(package, archetype)? else {
            return Ok(None);
        };
        let component_pose = ComponentPose {
            translation: parsed.translation.unwrap_or(comp_defaults.pose.translation),
            rotation: parsed.rotation.unwrap_or(comp_defaults.pose.rotation),
            scale: parsed.scale.unwrap_or(comp_defaults.pose.scale),
            scale3d: parsed.scale3d.unwrap_or(comp_defaults.pose.scale3d),
        };

        let (pose, owner_hidden) = if let Some(entry) = col_entry {
            let (scale3d, scale, scale_source) = if parsed.sets_scale {
                (
                    component_pose.scale3d,
                    component_pose.scale,
                    ScaleSource::Component,
                )
            } else {
                (entry.scale3d, entry.scale, ScaleSource::CollectionTail)
            };
            let pose = Pose::Collection {
                matrix: entry.matrix,
                scale3d,
                scale,
                scale_source,
            };
            let hidden = collections
                .hidden
                .get(&entry.collection)
                .copied()
                .unwrap_or(false);
            (pose, hidden)
        } else {
            let owner_outer = self.package(package).object(outer)?.outer;
            let owner_res = self.read_actor_fast(package, outer, &owner_class, owner_outer, pre)?;
            let (actor, hidden) = match owner_res {
                Some(ad) => (ad.pose, ad.hidden),
                None => {
                    let owner = self
                        .defs
                        .load_export(self.space, package, outer, PropertyPrefix::PlacedActor)
                        .map_err(Skip::load_failed)?;
                    let actor = actor_pose(self.space, owner).map_err(Skip::load_failed)?;
                    let hidden =
                        read_bool(self.space, owner, "bHidden").map_err(Skip::load_failed)?;
                    (actor, hidden)
                }
            };
            (
                Pose::Attached {
                    actor,
                    component: component_pose,
                },
                hidden,
            )
        };

        let hidden_game = parsed.hidden_game.unwrap_or(comp_defaults.hidden_game);
        let overrides: Vec<Option<ObjRef>> = match &parsed.materials {
            Some(mat_refs) => {
                let mut out = Vec::with_capacity(mat_refs.len());
                for &r in mat_refs {
                    if r == 0 {
                        out.push(None);
                    } else if let Some(&o) = self.override_handle_cache.get(&(package, r)) {
                        out.push(Some(o));
                    } else {
                        let o = self
                            .defs
                            .handle_of_ref(self.space, package, r)
                            .map_err(Skip::load_failed)?;
                        self.override_handle_cache.insert((package, r), o);
                        out.push(Some(o));
                    }
                }
                out
            }
            None => comp_defaults.materials,
        };

        let mesh_path = self.mesh(package, mesh)?;
        let mut materials = Vec::with_capacity(overrides.len());
        for o in overrides {
            materials.push(match o {
                Some(o) => Some(self.material(o)?),
                None => None,
            });
        }

        if DEDUPLICATED_OWNER_CLASSES.contains(&owner_class.as_str()) {
            let mut signature = format!("{}|{outer}|{mesh_path}|{materials:?}|", key.level);
            if let Pose::Attached { component: c, .. } = &pose {
                for v in c.translation.iter().chain(&c.scale3d).chain([&c.scale]) {
                    signature.push_str(&v.to_bits().to_string());
                    signature.push(',');
                }
                let r = c.rotation;
                signature.push_str(&format!("{},{},{}|", r.pitch, r.yaw, r.roll));
            }
            for (slot, _) in DUPLICATE_FLAGS.iter().enumerate() {
                let set = parsed.dup_flags[slot].unwrap_or(comp_defaults.dup_flags[slot]);
                signature.push(if set { '1' } else { '0' });
            }
            if !self.signatures.insert(signature) {
                return Err(Skip::Excluded(Exclusion::DuplicateComponent));
            }
        }

        Ok(Some(Placement {
            path: path.to_string(),
            owner_class,
            mesh: mesh_path,
            pose,
            hidden: HiddenFlags {
                hidden_game,
                owner_hidden,
            },
            materials,
        }))
    }

    /// `Engine.InstancedStaticMeshComponent`: decodes `PerInstanceSMData` (when present) with strict
    /// per-component (`MAX_INSTANCED_FOLIAGE_PER_COMPONENT`) and per-scene
    /// (`MAX_INSTANCED_FOLIAGE_PER_SCENE`) caps, falling back to single-instance [`Loader::component`]
    /// when no `PerInstanceSMData` array is tagged (**UNVERIFIED** against live `Borderlands2.exe`).
    fn instanced_component(
        &mut self,
        level: usize,
        key: ExportKey,
        path: &str,
        collections: &Collections,
    ) -> Result<(), SceneError> {
        let package = self.scene.levels[level].package;
        let tagged = match props::read_tagged(
            self.package(package),
            key.export,
            PropertyPrefix::Component.bytes(),
            &MaterialsOnlyTyper,
        ) {
            Ok(t) => t,
            Err(err) => {
                self.scene.excluded.insert(
                    key,
                    Excluded {
                        path: path.to_string(),
                        reason: Exclusion::LoadFailed(prop_text(&err)),
                    },
                );
                return Ok(());
            }
        };
        let per_instance_entry = tagged
            .entries
            .iter()
            .find(|e| e.name.eq_ignore_ascii_case("PerInstanceSMData"));
        let Some(per_instance_entry) = per_instance_entry else {
            return self.component(level, key, path, collections);
        };
        let instances = match decode_per_instance_sm_data(
            &per_instance_entry.value,
            MAX_INSTANCED_FOLIAGE_PER_COMPONENT,
        ) {
            Ok(list) => list,
            Err(reason) => {
                self.scene.excluded.insert(
                    key,
                    Excluded {
                        path: path.to_string(),
                        reason: Exclusion::LoadFailed(reason),
                    },
                );
                return Ok(());
            }
        };
        if instances.is_empty() {
            return self.component(level, key, path, collections);
        }
        let mesh = match tagged.entries.iter().find_map(|e| match (e.name.as_str(), &e.value) {
            ("StaticMesh", PropValue::Object(r)) => Some(*r),
            _ => None,
        }) {
            Some(r) if r != 0 => r,
            _ => {
                self.scene.excluded.insert(
                    key,
                    Excluded {
                        path: path.to_string(),
                        reason: Exclusion::NoStaticMesh,
                    },
                );
                return Ok(());
            }
        };
        let outer = self.package(package).object(key.export)?.outer;
        let owner_class = if outer > 0 {
            self.class_of(package, outer)?
        } else {
            String::from("None")
        };
        if !PLACED_OWNER_CLASSES.contains(&owner_class.as_str()) {
            self.scene.excluded.insert(
                key,
                Excluded {
                    path: path.to_string(),
                    reason: Exclusion::UnsupportedOwner(owner_class),
                },
            );
            return Ok(());
        }
        let component_pose = ComponentPose {
            translation: tagged
                .entries
                .iter()
                .find(|e| e.name.eq_ignore_ascii_case("Translation"))
                .and_then(|e| parse_fixed_vec3(&e.value))
                .unwrap_or([0.0, 0.0, 0.0]),
            rotation: tagged
                .entries
                .iter()
                .find(|e| e.name.eq_ignore_ascii_case("Rotation"))
                .and_then(|e| parse_fixed_rotator(&e.value))
                .unwrap_or_else(|| Rotator::new(0, 0, 0)),
            scale: tagged
                .entries
                .iter()
                .find(|e| e.name.eq_ignore_ascii_case("Scale"))
                .and_then(|e| match e.value {
                    PropValue::Float(f) if f.is_finite() => Some(f),
                    _ => None,
                })
                .unwrap_or(1.0),
            scale3d: tagged
                .entries
                .iter()
                .find(|e| e.name.eq_ignore_ascii_case("Scale3D"))
                .and_then(|e| parse_fixed_vec3(&e.value))
                .unwrap_or([1.0, 1.0, 1.0]),
        };
        let hidden_game = tagged
            .entries
            .iter()
            .find(|e| e.name.eq_ignore_ascii_case("HiddenGame"))
            .and_then(|e| match e.value {
                PropValue::Bool(b) => Some(b),
                _ => None,
            })
            .unwrap_or(false);
        let (actor_pose_val, owner_hidden) = match self
            .defs
            .load_export(self.space, package, outer, PropertyPrefix::PlacedActor)
        {
            Ok(owner) => {
                let pose = match actor_pose(self.space, owner) {
                    Ok(p) => p,
                    Err(reason) => {
                        self.scene.excluded.insert(
                            key,
                            Excluded {
                                path: path.to_string(),
                                reason: Exclusion::LoadFailed(reason),
                            },
                        );
                        return Ok(());
                    }
                };
                let hidden = read_bool(self.space, owner, "bHidden").unwrap_or(false);
                (pose, hidden)
            }
            Err(_) => {
                let parsed_actor = parse_actor_tags_fast(self.package(package), outer);
                (
                    ActorPose {
                        location: parsed_actor.location.unwrap_or([0.0, 0.0, 0.0]),
                        rotation: parsed_actor.rotation.unwrap_or_else(|| Rotator::new(0, 0, 0)),
                        draw_scale: parsed_actor.draw_scale.unwrap_or(1.0),
                        draw_scale3d: parsed_actor.draw_scale3d.unwrap_or([1.0, 1.0, 1.0]),
                    },
                    parsed_actor.b_hidden.unwrap_or(false),
                )
            }
        };
        let mesh_path = self.mesh(package, mesh)?;
        let mut materials = Vec::new();
        if let Some(PropValue::Array(items)) = tagged
            .entries
            .iter()
            .find(|e| e.name.eq_ignore_ascii_case("Materials"))
            .map(|e| &e.value)
        {
            materials.reserve(items.len());
            for item in items {
                match item {
                    PropValue::Object(r) if *r != 0 => {
                        let o = match self.defs.handle_of_ref(self.space, package, *r) {
                            Ok(h) => h,
                            Err(err) => {
                                self.scene.excluded.insert(
                                    key,
                                    Excluded {
                                        path: path.to_string(),
                                        reason: Exclusion::LoadFailed(err.to_string()),
                                    },
                                );
                                return Ok(());
                            }
                        };
                        materials.push(Some(self.material(o)?));
                    }
                    _ => materials.push(None),
                }
            }
        }
        for (idx, inst) in instances.iter().enumerate() {
            if self.instanced_foliage_count >= MAX_INSTANCED_FOLIAGE_PER_SCENE {
                break;
            }
            let Some(world_matrix) =
                compose_instanced_matrix(inst.matrix, &actor_pose_val, &component_pose)
            else {
                continue;
            };
            let inst_key = if idx == 0 {
                key
            } else {
                let mut candidate = ExportKey {
                    level: key.level,
                    export: self.next_instanced_export,
                };
                self.next_instanced_export = self.next_instanced_export.saturating_sub(1);
                while self.scene.placements.contains_key(&candidate) {
                    candidate.export = self.next_instanced_export;
                    self.next_instanced_export = self.next_instanced_export.saturating_sub(1);
                }
                candidate
            };
            let inst_path = if idx == 0 {
                path.to_string()
            } else {
                format!("{path}#inst{idx}")
            };
            self.scene.placements.insert(
                inst_key,
                Placement {
                    path: inst_path,
                    owner_class: owner_class.clone(),
                    mesh: mesh_path.clone(),
                    pose: Pose::Collection {
                        matrix: world_matrix,
                        scale3d: [1.0, 1.0, 1.0],
                        scale: 1.0,
                        scale_source: ScaleSource::CollectionTail,
                    },
                    hidden: HiddenFlags {
                        hidden_game,
                        owner_hidden,
                    },
                    materials: materials.clone(),
                },
            );
            self.instanced_foliage_count += 1;
        }
        Ok(())
    }

    /// Component `key`: a placement, or an exclusion with its reason.
    fn component(
        &mut self,
        level: usize,
        key: ExportKey,
        path: &str,
        collections: &Collections,
    ) -> Result<(), SceneError> {
        match self.placement(level, key, path, collections) {
            Ok(p) => {
                self.scene.placements.insert(key, p);
            }
            Err(Skip::Excluded(reason)) => {
                let path = path.to_string();
                self.scene.excluded.insert(key, Excluded { path, reason });
            }
            Err(Skip::Fatal(e)) => return Err(e),
        }
        Ok(())
    }

    fn placement(
        &mut self,
        level: usize,
        key: ExportKey,
        path: &str,
        collections: &Collections,
    ) -> Result<Placement, Skip> {
        let package = self.scene.levels[level].package;
        let component = self
            .defs
            .load_export(self.space, package, key.export, PropertyPrefix::Component)
            .map_err(Skip::load_failed)?;
        // The component's own tags: its StaticMesh reference (see `own_tags`) and whether it sets a scale.
        let tags = own_tags(self.package(package), key.export).map_err(Skip::load_failed)?;
        let mesh = match tags.static_mesh {
            Some(r) if r != 0 => r,
            _ => return Err(Skip::Excluded(Exclusion::NoStaticMesh)),
        };
        let outer = self.package(package).object(key.export)?.outer;
        let owner_class = if outer > 0 {
            self.class_of(package, outer)?
        } else {
            String::from("None")
        };
        let component_pose = component_pose(self.space, component).map_err(Skip::load_failed)?;

        let (pose, owner_hidden) = if collections.listed_twice.contains(&key.export) {
            return Err(Skip::Excluded(Exclusion::CollectionUnreadable(
                "listed by two collection entries".to_string(),
            )));
        } else if let Some(entry) = collections.poses.get(&key.export) {
            let (scale3d, scale, scale_source) = if tags.sets_scale {
                (
                    component_pose.scale3d,
                    component_pose.scale,
                    ScaleSource::Component,
                )
            } else {
                (entry.scale3d, entry.scale, ScaleSource::CollectionTail)
            };
            let pose = Pose::Collection {
                matrix: entry.matrix,
                scale3d,
                scale,
                scale_source,
            };
            let hidden = collections
                .hidden
                .get(&entry.collection)
                .copied()
                .unwrap_or(false);
            (pose, hidden)
        } else if let Some(reason) = collections.broken.get(&outer) {
            return Err(Skip::Excluded(Exclusion::CollectionUnreadable(
                reason.clone(),
            )));
        } else if PREVIEW_OWNER_CLASSES.contains(&owner_class.as_str()) {
            let preview = preview_mesh(self.package(package), outer).map_err(Skip::load_failed)?;
            return Err(Skip::Excluded(if preview == Some(key.export) {
                Exclusion::MissionItemPreview
            } else {
                Exclusion::UnsupportedOwner(owner_class)
            }));
        } else if !PLACED_OWNER_CLASSES.contains(&owner_class.as_str()) {
            return Err(Skip::Excluded(Exclusion::UnsupportedOwner(owner_class)));
        } else {
            let owner = self
                .defs
                .load_export(self.space, package, outer, PropertyPrefix::PlacedActor)
                .map_err(Skip::load_failed)?;
            let actor = actor_pose(self.space, owner).map_err(Skip::load_failed)?;
            let hidden = read_bool(self.space, owner, "bHidden").map_err(Skip::load_failed)?;
            let pose = Pose::Attached {
                actor,
                component: component_pose,
            };
            (pose, hidden)
        };

        let hidden_game =
            read_bool(self.space, component, "HiddenGame").map_err(Skip::load_failed)?;
        let overrides =
            read_objects(self.space, component, "Materials").map_err(Skip::load_failed)?;
        let mesh_path = self.mesh(package, mesh)?;
        let mut materials = Vec::with_capacity(overrides.len());
        for o in overrides {
            materials.push(match o {
                Some(o) => Some(self.material(o)?),
                None => None,
            });
        }

        if DEDUPLICATED_OWNER_CLASSES.contains(&owner_class.as_str()) {
            let mut signature = format!("{}|{outer}|{mesh_path}|{materials:?}|", key.level);
            if let Pose::Attached { component: c, .. } = &pose {
                for v in c.translation.iter().chain(&c.scale3d).chain([&c.scale]) {
                    signature.push_str(&v.to_bits().to_string());
                    signature.push(',');
                }
                let r = c.rotation;
                signature.push_str(&format!("{},{},{}|", r.pitch, r.yaw, r.roll));
            }
            for flag in DUPLICATE_FLAGS {
                let set = read_bool(self.space, component, flag).map_err(Skip::load_failed)?;
                signature.push(if set { '1' } else { '0' });
            }
            if !self.signatures.insert(signature) {
                return Err(Skip::Excluded(Exclusion::DuplicateComponent));
            }
        }

        Ok(Placement {
            path: path.to_string(),
            owner_class,
            mesh: mesh_path,
            pose,
            hidden: HiddenFlags {
                hidden_game,
                owner_hidden,
            },
            materials,
        })
    }

    /// A collection actor's `bHidden` and its components with their tail poses. `Err`: why the actor does not read as
    /// decision 2026-09-10-09 records.
    fn collection(
        &mut self,
        package: PackageId,
        index: i32,
    ) -> Result<(bool, Vec<(i32, CollectionEntry)>), String> {
        // The class's layout, and the export's class reference resolved, for the reflection typer's cache.
        self.defs
            .class_id(self.space, MESH_COLLECTION)
            .map_err(|e| e.to_string())?;
        let class_ref = self
            .package(package)
            .object(index)
            .map_err(|e| e.to_string())?
            .class;
        {
            let (code, store) = self.defs.code_mut();
            code.class_at(store, package, class_ref)
                .map_err(|e| e.to_string())?;
        }
        let pkg = self.defs.packages().get(package);
        let typer = ReflectionTyper::new(
            self.defs.packages(),
            self.defs.code(),
            self.space,
            package,
            self.defs.mode(),
        );
        let tagged = props::read_tagged(pkg, index, PropertyPrefix::Ordinary.bytes(), &typer)
            .map_err(|e| prop_text(&e))?;
        let mut hidden = false;
        let mut refs = Vec::new();
        for entry in &tagged.entries {
            match (entry.name.as_str(), &entry.value) {
                ("bHidden", PropValue::Bool(b)) => hidden = *b,
                ("StaticMeshComponents", PropValue::Array(items)) => {
                    for item in items {
                        match item {
                            PropValue::Object(r) => refs.push(*r),
                            _ => return Err("StaticMeshComponents holds a non-object".into()),
                        }
                    }
                }
                ("StaticMeshComponents", _) => {
                    return Err("StaticMeshComponents is not an object array".into());
                }
                _ => {}
            }
        }
        let object = pkg.object(index).map_err(|e| e.to_string())?;
        let offset = usize::try_from(object.offset).map_err(|_| "a negative export offset")?;
        let size = usize::try_from(object.size).map_err(|_| "a negative export size")?;
        let start = offset
            .checked_add(tagged.end)
            .ok_or("tail start overflows")?;
        let end = offset.checked_add(size).ok_or("export end overflows")?;
        let want = refs
            .len()
            .checked_mul(COLLECTION_ENTRY)
            .ok_or("tail size overflows")?;
        if end < start || end - start != want {
            return Err(format!(
                "tail of {} bytes for {} components",
                end.saturating_sub(start),
                refs.len()
            ));
        }
        let mut r = pkg.reader();
        r.set_pos(start);
        r.set_limit(end);
        let mut out = Vec::with_capacity(refs.len());
        for component in refs {
            let mut row = [0f32; 20];
            for v in &mut row {
                *v = f32::from_bits(r.u32().map_err(|e| e.to_string())?);
                if !v.is_finite() {
                    return Err("a non-finite tail value".into());
                }
            }
            r.i32().map_err(|e| e.to_string())?;
            let affine = [3, 7, 11].iter().all(|&k| row[k].abs() <= AFFINE_TOLERANCE)
                && (row[15] - 1.0).abs() <= AFFINE_TOLERANCE;
            if !affine {
                return Err("a non-affine tail matrix".into());
            }
            // A null entry poses nothing: its 84 bytes are checked and dropped. The tool zips the two arrays and
            // keeps the pose under reference 0, which no component has, so it tolerates one null per level and stops
            // on a second ("Duplicate collection component", `prepare_level.py` `Scene.build`); every null is dropped
            // here.
            if component == 0 {
                continue;
            }
            if component < 0 {
                return Err(format!("component reference {component} is not an export"));
            }
            let mut matrix = [0f32; 16];
            matrix.copy_from_slice(&row[..16]);
            out.push((
                component,
                CollectionEntry {
                    collection: index,
                    matrix,
                    scale3d: [row[16], row[17], row[18]],
                    scale: row[19],
                },
            ));
        }
        Ok((hidden, out))
    }

    fn terrain(&mut self, level: usize, key: ExportKey, path: &str) -> Result<(), SceneError> {
        let package = self.scene.levels[level].package;
        let o =
            self.defs
                .load_export(self.space, package, key.export, PropertyPrefix::PlacedActor)?;
        let pose = actor_pose(self.space, o).map_err(|reason| bad(path, &reason))?;
        let pkg = self.package(package);
        let mut components = 0u32;
        for e in &pkg.exports {
            if e.outer == key.export && e.class != 0 {
                let class = pkg.path_of(e.class)?;
                if class == "Engine.TerrainComponent" {
                    components = components.saturating_add(1);
                }
            }
        }
        self.scene.terrains.insert(
            key,
            TerrainActor {
                path: path.to_string(),
                pose,
                components,
            },
        );
        self.scene.gaps.push(Gap {
            part: GapPart::Terrain,
            object: format!("{}:{path}", self.scene.levels[level].name),
            not_yet: NotYet::layer_absent(
                "terrain height and layer data",
                "an ow-assets Terrain reader",
                RECORD,
            ),
        });
        Ok(())
    }

    // ------------------------------------------------------------------------------------ meshes and materials

    /// Resolves `reference` of `package` via `in_levels` then `PackageStore::resolve`, caching both per-package
    /// references and pure external imports across packages.
    fn resolve_package_ref(&mut self, package: PackageId, reference: i32) -> Result<Resolved, SceneError> {
        if reference == 0 {
            return Ok(Ok(None));
        }
        if reference > 0 {
            self.package(package).object(reference)?;
            return Ok(Ok(Some((package, reference))));
        }
        if let Some(cached) = self.resolved.get(&(package, reference)) {
            return Ok(cached.clone());
        }
        let external_key = {
            let pkg = self.package(package);
            if is_pure_external_import(pkg, reference) {
                let path = pkg.path_of(reference)?.to_ascii_lowercase();
                let cls = pkg.object(reference)?.class_name.clone();
                Some((path, cls))
            } else {
                None
            }
        };
        if let Some(ref key) = external_key
            && let Some(cached) = self.resolved_imports.get(key)
        {
            self.resolved.insert((package, reference), cached.clone());
            return Ok(cached.clone());
        }
        let r = match self.in_levels(package, reference)? {
            Some(found) => Ok(Some(found)),
            None => self.defs.code_mut().1.resolve(package, reference),
        };
        if let Some(key) = external_key {
            self.resolved_imports.insert(key, r.clone());
        }
        self.resolved.insert((package, reference), r.clone());
        Ok(r)
    }

    /// The mesh reference `reference` of level `package` names, decoded once. An export is itself. An import is an
    /// export of the scene's levels with the import's path and class name (`in_levels`, the tool's `Scene.resolve`
    /// narrowed; UNVERIFIED as the game's lookup), else what the package store resolves it to (C++
    /// `PackageStore::resolve`, whose global fallback reads candidate files in scan order).
    fn mesh(&mut self, package: PackageId, reference: i32) -> Result<String, SceneError> {
        if let Some(cached) = self.mesh_paths.get(&(package, reference)) {
            return Ok(cached.clone());
        }
        let resolved = self.resolve_package_ref(package, reference)?;
        let (path, holder) = match resolved {
            Ok(Some((p, i))) => {
                let pkg = self.package(p);
                let holder = Holder {
                    package: p,
                    file: pkg.name.clone(),
                    export: i,
                };
                (full_path(pkg, i)?, Some(holder))
            }
            Ok(None) => (String::from("None"), None),
            Err(StoreError::ImportNotFound { .. } | StoreError::PackageNotFound(_)) => {
                (self.package(package).path_of(reference)?, None)
            }
            Err(e) => return Err(e.into()),
        };
        if self.scene.meshes.contains_key(path.as_str()) {
            self.mesh_paths.insert((package, reference), path.clone());
            return Ok(path);
        }
        let Some(holder) = holder else {
            let not_yet = no_holder("StaticMesh");
            self.scene.gaps.push(Gap {
                part: GapPart::Mesh,
                object: path.clone(),
                not_yet: not_yet.clone(),
            });
            self.scene.meshes.insert(
                path.clone(),
                SceneMesh {
                    holder: None,
                    status: MeshStatus::NotYet(not_yet),
                    section_materials: Vec::new(),
                },
            );
            self.mesh_paths.insert((package, reference), path.clone());
            return Ok(path);
        };
        let decoded = match self.predecoded_meshes.remove(&(holder.package, holder.export)) {
            Some(predecoded) => predecoded,
            None => read_mesh(
                self.defs.packages().get(holder.package),
                holder.export,
                // An ordinary object's prefix, as the tool passes it (`--property-offset 4`).
                PropertyPrefix::Ordinary.bytes(),
                &NoArrayTypes,
            ),
        };
        let mut section_materials = Vec::new();
        let status = match decoded {
            Ok(mesh) => {
                let refs: Vec<i32> = mesh
                    .lods
                    .first()
                    .map(|l| l.sections.iter().map(|s| s.material).collect())
                    .unwrap_or_default();
                for r in refs {
                    section_materials.push(self.section_material(holder.package, r)?);
                }
                MeshStatus::Decoded(mesh)
            }
            Err(e) => MeshStatus::Refused(e),
        };
        self.scene.meshes.insert(
            path.clone(),
            SceneMesh {
                holder: Some(holder),
                status,
                section_materials,
            },
        );
        self.mesh_paths.insert((package, reference), path.clone());
        Ok(path)
    }

    /// A mesh section's material reference (in the mesh's file): its path, read once.
    fn section_material(
        &mut self,
        package: PackageId,
        reference: i32,
    ) -> Result<Option<String>, SceneError> {
        if reference == 0 {
            return Ok(None);
        }
        if let Some(cached) = self.section_material_cache.get(&(package, reference)) {
            return Ok(cached.clone());
        }
        let out = match self.defs.resolve_ref(self.space, package, reference) {
            Ok(Some(o)) => Some(self.material(o)?),
            Ok(None) => None,
            Err(e) => {
                let path = self.package(package).path_of(reference)?;
                if !self.scene.materials.contains_key(path.as_str()) {
                    self.scene.materials.insert(
                        path.clone(),
                        SceneMaterial {
                            class: String::new(),
                            parent: None,
                            textures: Vec::new(),
                            two_sided: None,
                            status: MaterialStatus::Failed(e.to_string()),
                        },
                    );
                }
                Some(path)
            }
        };
        self.section_material_cache
            .insert((package, reference), out.clone());
        Ok(out)
    }

    /// Material handle `o`: its path, its chain read once (module documentation).
    fn material(&mut self, o: ObjRef) -> Result<String, SceneError> {
        if let Some(path) = self.material_paths.get(&o) {
            return Ok(path.clone());
        }
        let (path, _) = self.locate(o)?;
        if self.scene.materials.contains_key(path.as_str()) {
            self.material_paths.insert(o, path.clone());
            return Ok(path);
        }
        let instance = self.base_class("Engine.MaterialInstance")?;
        let base = self.base_class("Engine.Material")?;
        let mut entry = SceneMaterial {
            class: String::new(),
            parent: None,
            textures: Vec::new(),
            two_sided: None,
            status: MaterialStatus::Read,
        };
        let mut cursor = Some(o);
        let mut depth = 0usize;
        while let Some(m) = cursor.take() {
            if depth == MAX_MATERIAL_CHAIN {
                entry.status = MaterialStatus::NotYet(NotYet::not_read(
                    "a material chain longer than 32 parents",
                    RECORD,
                ));
                break;
            }
            depth += 1;
            // The depth this material sits at in the chain: 0 for the material asked for.
            let at = u32::try_from(depth - 1).unwrap_or(u32::MAX);
            if let Some(step) = self.material_steps.get(&m) {
                match step {
                    CachedMatStep::LoadFailed(reason) => {
                        entry.status = MaterialStatus::Failed(reason.clone());
                        break;
                    }
                    CachedMatStep::NotYet { class, not_yet } => {
                        if depth == 1 {
                            entry.class = class.clone();
                        }
                        entry.status = MaterialStatus::NotYet(not_yet.clone());
                        break;
                    }
                    CachedMatStep::Instance {
                        class,
                        textures,
                        parent,
                        parent_path,
                    } => {
                        if depth == 1 {
                            entry.class = class.clone();
                            entry.parent = parent_path.clone();
                        }
                        for (tex_path, parameter) in textures {
                            let mt = MaterialTexture {
                                path: tex_path.clone(),
                                parameter: parameter.clone(),
                                from: TextureSource::Instance,
                                depth: at,
                            };
                            if !entry.textures.contains(&mt) {
                                entry.textures.push(mt);
                            }
                        }
                        cursor = *parent;
                    }
                    CachedMatStep::Base {
                        class,
                        two_sided,
                        textures,
                    } => {
                        if depth == 1 {
                            entry.class = class.clone();
                        }
                        entry.two_sided = *two_sided;
                        for (tex_path, parameter) in textures {
                            let mt = MaterialTexture {
                                path: tex_path.clone(),
                                parameter: parameter.clone(),
                                from: TextureSource::Expression,
                                depth: at,
                            };
                            if !entry.textures.contains(&mt) {
                                entry.textures.push(mt);
                            }
                        }
                    }
                }
                continue;
            }

            if let Err(e) = self.defs.ensure_loaded(self.space, m) {
                let reason = e.to_string();
                self.material_steps
                    .insert(m, CachedMatStep::LoadFailed(reason.clone()));
                entry.status = MaterialStatus::Failed(reason);
                break;
            }
            let class = self.space.heap.get(m)?.class;
            let class_path = self.class_path(class);
            if depth == 1 {
                entry.class = class_path.clone();
            }
            if self.space.classes.is_child_of(class, instance) {
                let mut step_textures = Vec::new();
                let inst_res = self.instance_textures(m, at, &mut step_textures);
                for mt in &step_textures {
                    if !entry.textures.contains(mt) {
                        entry.textures.push(mt.clone());
                    }
                }
                if let Err(reason) = inst_res {
                    entry.status = MaterialStatus::Failed(reason);
                    break;
                }
                let parent = match read_object(self.space, m, "Parent") {
                    Ok(parent) => parent,
                    Err(reason) => {
                        entry.status = MaterialStatus::Failed(reason);
                        break;
                    }
                };
                let parent_path = match parent {
                    Some(p) => Some(self.locate(p)?.0),
                    None => None,
                };
                if depth == 1 {
                    entry.parent = parent_path.clone();
                }
                let cached_textures = step_textures
                    .into_iter()
                    .map(|mt| (mt.path, mt.parameter))
                    .collect();
                self.material_steps.insert(
                    m,
                    CachedMatStep::Instance {
                        class: class_path,
                        textures: cached_textures,
                        parent,
                        parent_path,
                    },
                );
                cursor = parent;
            } else if self.space.classes.is_child_of(class, base) {
                let two_sided = match read(self.space, m, "TwoSided") {
                    Ok(Some(Value::Bool(b))) => Some(*b),
                    _ => None,
                };
                entry.two_sided = two_sided;
                let mut step_textures = Vec::new();
                let expr_res = self.expression_textures(m, at, &mut step_textures);
                for mt in &step_textures {
                    if !entry.textures.contains(mt) {
                        entry.textures.push(mt.clone());
                    }
                }
                if let Err(reason) = expr_res {
                    entry.status = MaterialStatus::Failed(reason);
                    break;
                }
                self.cooked_material_textures(m);
                let cached_textures = step_textures
                    .into_iter()
                    .map(|mt| (mt.path, mt.parameter))
                    .collect();
                self.material_steps.insert(
                    m,
                    CachedMatStep::Base {
                        class: class_path,
                        two_sided,
                        textures: cached_textures,
                    },
                );
            } else {
                let not_yet = NotYet::not_read(
                    "a material class outside Engine.Material and Engine.MaterialInstance",
                    RECORD,
                );
                self.material_steps.insert(
                    m,
                    CachedMatStep::NotYet {
                        class: class_path,
                        not_yet: not_yet.clone(),
                    },
                );
                entry.status = MaterialStatus::NotYet(not_yet);
                break;
            }
        }
        if let MaterialStatus::NotYet(n) = &entry.status {
            self.scene.gaps.push(Gap {
                part: GapPart::Material,
                object: format!("{path} ({})", entry.class),
                not_yet: n.clone(),
            });
        }
        self.scene.materials.insert(path.clone(), entry);
        self.material_paths.insert(o, path.clone());
        Ok(path)
    }

    /// The textures of a material instance's `TextureParameterValues`, with their `ParameterName`s.
    fn instance_textures(
        &mut self,
        m: ObjRef,
        depth: u32,
        out: &mut Vec<MaterialTexture>,
    ) -> Result<(), String> {
        let values = match read(self.space, m, "TextureParameterValues")? {
            Some(Value::Array(items)) => items.clone(),
            Some(_) => return Err("TextureParameterValues is not an array".into()),
            None => return Ok(()),
        };
        for item in values.iter() {
            if let Some(Value::Object(Some(t))) = struct_field(self.space, item, "ParameterValue") {
                let parameter = match struct_field(self.space, item, "ParameterName") {
                    Some(Value::Name(n)) => parameter_name(&self.space.names.text(*n)),
                    _ => None,
                };
                self.texture(*t, parameter, TextureSource::Instance, depth, out)
                    .map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }

    /// The `Texture` of each expression of a base material, with the expression's `ParameterName` where its class
    /// declares one.
    fn expression_textures(
        &mut self,
        m: ObjRef,
        depth: u32,
        out: &mut Vec<MaterialTexture>,
    ) -> Result<(), String> {
        let expressions = read_objects(self.space, m, "Expressions")?;
        for e in expressions.into_iter().flatten() {
            self.defs
                .ensure_loaded(self.space, e)
                .map_err(|e| e.to_string())?;
            if let Some(t) = read_object(self.space, e, "Texture")? {
                let parameter = match read(self.space, e, "ParameterName")? {
                    Some(Value::Name(n)) => parameter_name(&self.space.names.text(*n)),
                    _ => None,
                };
                self.texture(t, parameter, TextureSource::Expression, depth, out)
                    .map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }

    /// Registers `Texture2D`/`TextureCube` entries from base `Material` `m`'s cooked untagged tail into
    /// [`Scene::textures`] so [`Scene::decode_texture`] can find textures named only in cooked resource lists.
    /// A missing, truncated, or non-texture tail is ignored here (the material reader reports it on `MaterialInfo`).
    fn cooked_material_textures(&mut self, m: ObjRef) {
        if !self.cooked_materials_done.insert(m) {
            return;
        }
        let Some(tail) = self.defs.raw_tail(m) else {
            return;
        };
        let tail_package = tail.package;
        let Ok(refs) = cooked_texture_references(tail.bytes()) else {
            return;
        };
        let mut resolved_entries = Vec::with_capacity(refs.len());
        for r in refs {
            if r == 0 {
                continue;
            }
            // Fast path: if `r` is a negative import naming a texture already registered in `Scene::textures` with a
            // resolved `Texture2D`/`TextureCube` holder (typically just registered by `expression_textures`), skip
            // `PackageStore::resolve`'s expensive `find_export` scan since `register_texture` would be a no-op.
            if r < 0
                && let Ok(import_path) = self.package(tail_package).path_of(r)
                && let Some(existing) = self.scene.textures.get(import_path.as_str())
                && existing.holder.is_some()
                && (existing.class.eq_ignore_ascii_case("Engine.Texture2D")
                    || existing.class.eq_ignore_ascii_case("Engine.TextureCube"))
            {
                continue;
            }
            let Ok(resolved) = self.resolve_package_ref(tail_package, r) else {
                return;
            };
            let (package, index) = match resolved {
                Ok(Some(found)) => found,
                Ok(None) => continue,
                Err(_) => return,
            };
            let pkg = self.defs.packages().get(package);
            let Ok(entry) = pkg.object(index) else {
                return;
            };
            let class = match entry.class {
                0 => String::from("Core.Class"),
                c if c < 0 => match pkg.path_of(c) {
                    Ok(p) => p,
                    Err(_) => return,
                },
                c => match pkg.path_of(c) {
                    Ok(p) => format!("{}.{p}", pkg.name),
                    Err(_) => return,
                },
            };
            if !class.eq_ignore_ascii_case("Engine.Texture2D")
                && !class.eq_ignore_ascii_case("Engine.TextureCube")
            {
                return;
            }
            let Ok(path) = full_path(pkg, index) else {
                return;
            };
            let holder = (index > 0).then(|| Holder {
                package,
                file: pkg.name.clone(),
                export: index,
            });
            resolved_entries.push((path, SceneTexture { class, holder }));
        }
        for (path, texture) in resolved_entries {
            self.scene.register_texture(path, texture);
        }
    }

    /// Texture handle `t`, named by `parameter` from `from`: located once, and added to `out` unless the same entry is
    /// there already.
    fn texture(
        &mut self,
        t: ObjRef,
        parameter: Option<String>,
        from: TextureSource,
        depth: u32,
        out: &mut Vec<MaterialTexture>,
    ) -> Result<(), SceneError> {
        let (path, holder) = self.locate(t)?;
        if !self.scene.textures.contains_key(path.as_str()) {
            let class = self.space.heap.get(t)?.class;
            let class = self.class_path(class);
            let gap = if holder.is_none() {
                Some(no_holder("Texture"))
            } else if !is_texture_class(&class) {
                Some(texture_class_not_yet())
            } else {
                None
            };
            if let Some(not_yet) = gap {
                self.scene.gaps.push(Gap {
                    part: GapPart::Texture,
                    object: format!("{path} ({class})"),
                    not_yet,
                });
            }
            self.scene
                .textures
                .insert(path.clone(), SceneTexture { class, holder });
        }
        let entry = MaterialTexture {
            path,
            parameter,
            from,
            depth,
        };
        if !out.contains(&entry) {
            out.push(entry);
        }
        Ok(())
    }

    /// Import `reference` of `package` as an export of one of the scene's levels: in load order, the first export at
    /// the import's path (folded) whose class has the import's class name. Every export at that path is tried, not
    /// only the first.
    ///
    /// This is the lookup of `tools/prepare_level.py` `Scene.resolve`, narrowed in two ways (decision 2026-11-16-46):
    /// the tool searches every package it has read so far (`Startup`, then the levels, then whatever earlier
    /// `--resolve` calls loaded), this searches the scene's levels only; and the tool accepts an import with no class
    /// name, this does not. What is not found here goes to `PackageStore::resolve`, as in the tool.
    fn in_levels(
        &mut self,
        package: PackageId,
        reference: i32,
    ) -> Result<Option<(PackageId, i32)>, SceneError> {
        if reference >= 0 {
            return Ok(None);
        }
        let from = self.package(package);
        let path = from.path_of(reference)?.to_ascii_lowercase();
        let class = from.object(reference)?.class_name.clone();
        let use_indexed = !self.level_paths_filtered_only
            || matches!(class.as_str(), "StaticMesh" | "Texture2D" | "TextureCube");
        for level in 0..self.scene.levels.len() {
            let id = self.scene.levels[level].package;
            if !use_indexed {
                let pkg = self.defs.packages().get(id);
                for export in 1..=i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX) {
                    let object = pkg.object(export)?;
                    let found = if object.class == 0 {
                        "Class"
                    } else {
                        pkg.object(object.class)?.name.as_str()
                    };
                    if found == class && pkg.path_of(export)?.to_ascii_lowercase() == path {
                        return Ok(Some((id, export)));
                    }
                }
                continue;
            }
            if !self.level_paths.contains_key(&id) {
                let pkg = self.package(id);
                let mut index: FixedHashMap<String, Vec<i32>> = FixedHashMap::default();
                for export in 1..=i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX) {
                    let at = pkg.path_of(export)?.to_ascii_lowercase();
                    index.entry(at).or_default().push(export);
                }
                self.level_paths.insert(id, index);
            }
            let Some(candidates) = self.level_paths.get(&id).and_then(|index| index.get(&path))
            else {
                continue;
            };
            let pkg = self.defs.packages().get(id);
            for &export in candidates {
                let object = pkg.object(export)?;
                let found = if object.class == 0 {
                    "Class"
                } else {
                    pkg.object(object.class)?.name.as_str()
                };
                if found == class {
                    return Ok(Some((id, export)));
                }
            }
        }
        Ok(None)
    }

    // ------------------------------------------------------------------------------------------------ helpers

    fn package(&self, id: PackageId) -> &Package {
        self.defs.packages().get(id)
    }

    /// The object path of store object `o` and, for an export, its holder. The store's handles name the export of
    /// the holder its policy chose (`Origin::Resource` while unloaded, `Origin::Export` once loaded); a reference no
    /// holder has stays a stand-in naming the import (a negative index).
    fn locate(&self, o: ObjRef) -> Result<(String, Option<Holder>), SceneError> {
        let (package, index) = match self.space.heap.get(o)?.origin {
            Origin::Export { package, index } | Origin::Resource { package, index } => {
                (package, index)
            }
            other => {
                return Ok((format!("<object {other:?}>"), None));
            }
        };
        let pkg = self.package(package);
        let path = full_path(pkg, index)?;
        let holder = (index > 0).then(|| Holder {
            package,
            file: pkg.name.clone(),
            export: index,
        });
        Ok((path, holder))
    }

    /// The class path of export or import `index` of `package`, as `--exports` prints it (`Class` for a class).
    fn class_of(&self, package: PackageId, index: i32) -> Result<String, SceneError> {
        let pkg = self.package(package);
        let class = pkg.object(index)?.class;
        Ok(if class == 0 {
            String::from("Class")
        } else {
            pkg.path_of(class)?
        })
    }

    /// The reflection key of a base class (`Engine.LevelStreaming`, `Engine.PlayerStart`, etc.), cached without
    /// building full property/struct layouts for unrelated classes.
    fn base_class_key(&mut self, path: &str) -> Result<ClassKey, SceneError> {
        if let Some(&k) = self.base_keys.get(path) {
            return Ok(k);
        }
        let (code, store) = self.defs.code_mut();
        let k = code.find_class(store, path).map_err(DefError::from)?;
        self.base_keys.insert(path.to_string(), k);
        Ok(k)
    }

    /// The reflection key of an export's class, cached. `None` only where no installed package exports the class.
    fn export_class_key(&mut self, path: &str) -> Result<Option<ClassKey>, SceneError> {
        if let Some(&k) = self.class_keys.get(path) {
            return Ok(k);
        }
        let (code, store) = self.defs.code_mut();
        let k = match code.find_class(store, path) {
            Ok(k) => Some(k),
            Err(ReflectError::ClassNotFound(_))
            | Err(ReflectError::Store(StoreError::PackageNotFound(_))) => None,
            Err(e) => return Err(DefError::from(e).into()),
        };
        self.class_keys.insert(path.to_string(), k);
        Ok(k)
    }

    /// Whether an export of class `class_path` is `base` or a subclass of it, using `CodeIndex::is_child_of` without
    /// defining full property layouts for unrelated classes.
    fn is_child_key(&mut self, class_path: &str, base: ClassKey) -> Result<bool, SceneError> {
        if class_path == "Class" {
            return Ok(false);
        }
        Ok(match self.export_class_key(class_path)? {
            Some(k) => self.defs.code().is_child_of(k, base),
            None => false,
        })
    }

    /// The layout of a class the scene needs (`Engine.Material`, `Engine.StaticMeshComponent`, etc.), cached.
    fn base_class(&mut self, path: &str) -> Result<ClassId, SceneError> {
        if let Some(&c) = self.bases.get(path) {
            return Ok(c);
        }
        let c = self.defs.class_id(self.space, path)?;
        self.bases.insert(path.to_string(), c);
        Ok(c)
    }

    fn class_path(&self, class: ClassId) -> String {
        self.space
            .classes
            .get_layout(class)
            .map(|l| l.path().as_str().to_string())
            .unwrap_or_default()
    }
}

/// Returns `true` when `archetype` in `pkg` names the exact class default object `<Pkg>.Default__<Class>` of
/// `class_path` (e.g. `Engine.Default__StaticMeshActor` for `Engine.StaticMeshActor`).
fn arch_is_exact_cdo(pkg: &Package, archetype: i32, class_path: &str) -> bool {
    let Some((pkg_part, cls_part)) = class_path.split_once('.') else {
        return false;
    };
    let Ok(entry) = pkg.object(archetype) else {
        return false;
    };
    let Some(rest) = entry.name.strip_prefix("Default__") else {
        return false;
    };
    if !rest.eq_ignore_ascii_case(cls_part) {
        return false;
    }
    let Ok(full) = full_path(pkg, archetype) else {
        return false;
    };
    full.split_once('.')
        .is_some_and(|(p, n)| p.eq_ignore_ascii_case(pkg_part) && n.eq_ignore_ascii_case(&entry.name))
}

/// Extracts [`ComponentDefaults`] from a loaded `StaticMeshComponent` (or superclass) CDO / archetype object `o`,
/// falling back to `fallback` for properties not declared on a superclass archetype.
fn read_component_defaults(
    space: &ObjectSpace,
    o: ObjRef,
    fallback: Option<&ComponentDefaults>,
) -> Option<ComponentDefaults> {
    let class = space.heap.get(o).ok()?.class;
    let pose = match component_pose(space, o) {
        Ok(p) => p,
        Err(_) => fallback?.pose,
    };
    let hidden_game = match read_bool(space, o, "HiddenGame") {
        Ok(b) => b,
        Err(_) => fallback?.hidden_game,
    };
    let materials = if space.prop(class, "Materials").is_some() {
        read_objects(space, o, "Materials").ok()?
    } else {
        fallback?.materials.clone()
    };
    let mut dup_flags = fallback.map_or([false; 7], |f| f.dup_flags);
    for (slot, flag) in DUPLICATE_FLAGS.iter().enumerate() {
        if space.prop(class, flag).is_some() {
            dup_flags[slot] = read_bool(space, o, flag).ok()?;
        } else if fallback.is_none() {
            return None;
        }
    }
    Some(ComponentDefaults {
        pose,
        hidden_game,
        materials,
        dup_flags,
    })
}

/// The texture references of a cooked `Engine.Material`'s untagged tail (`tools/prepare_level.py`
/// `cooked_texture_references`): two empty arrays (error and dependency lists; anything else is refused), a resource
/// int, a GUID and a resource int (36 bytes up to the array), then the texture-reference count and the references.
pub fn cooked_texture_references(tail: &[u8]) -> Result<Vec<i32>, String> {
    let word = |at: usize| -> Option<i32> {
        let end = at.checked_add(4)?;
        tail.get(at..end)
            .map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    if tail.len() < 36 {
        return Err("truncated cooked material resource prefix".into());
    }
    if (word(0), word(4)) != (Some(0), Some(0)) {
        return Err("unsupported cooked material error/dependency arrays".into());
    }
    let count = word(32).ok_or("truncated cooked material resource prefix")?;
    let room = (tail.len() - 36) / 4;
    let count = usize::try_from(count)
        .ok()
        .filter(|&c| c <= room)
        .ok_or("invalid cooked material texture count")?;
    (0..count)
        .map(|i| {
            let off = i
                .checked_mul(4)
                .and_then(|d| 36usize.checked_add(d))
                .ok_or_else(|| "texture reference offset overflow".to_string())?;
            word(off).ok_or_else(|| "truncated texture reference".to_string())
        })
        .collect()
}

/// A `ParameterName` value: `None` for the name `None`.
pub fn parameter_name(name: &str) -> Option<String> {
    (name != "None").then(|| name.to_string())
}

/// The object path of `index` in `package` as the game names it: an import's path is full; an export whose outermost
/// export is a `Package` object is named by its path in the file, any other by `<file stem>.<path in the file>` (the
/// definition store's rule, `ow_defs::identity`).
pub fn full_path(package: &Package, index: i32) -> Result<String, PackageError> {
    let path = package.path_of(index)?;
    if index <= 0 {
        return Ok(path);
    }
    let mut cursor = index;
    // path_of has checked that the chain ends within its bound.
    loop {
        let outer = package.object(cursor)?.outer;
        if outer == 0 {
            break;
        }
        if outer < 0 {
            return Ok(path);
        }
        cursor = outer;
    }
    let outermost = package.object(cursor)?;
    let is_package = outermost.class != 0 && package.object(outermost.class)?.name == "Package";
    Ok(if is_package {
        path
    } else {
        format!("{}.{path}", package.name)
    })
}

/// What a component's own tags say that the store's object cannot: the `StaticMesh` reference as a package
/// reference, and whether the tags set `Scale3D` or `Scale`.
struct OwnTags {
    static_mesh: Option<i32>,
    sets_scale: bool,
}

/// Export `index`'s own tags, walked from 8 bytes in (a component) with no array typing.
///
/// The `StaticMesh` reference is read here, not from the store's object: `Engine.StaticMesh` is an engine-native
/// class no installed package exports, and in `ParityMode::Off` the decoder skips a reference to an object of such
/// a class (`ow_object::decode`, "defaults: skipped StaticMeshComponent.StaticMesh"), so the store's slot is always
/// `None`. A component that does not tag it has none of its own; its archetype's is not read (as the tool).
fn own_tags(package: &Package, index: i32) -> Result<OwnTags, String> {
    let tagged = props::read_tagged(
        package,
        index,
        PropertyPrefix::Component.bytes(),
        &NoArrayTypes,
    )
    .map_err(|e| prop_text(&e))?;
    let mut tags = OwnTags {
        static_mesh: None,
        sets_scale: false,
    };
    for entry in &tagged.entries {
        match (entry.name.as_str(), &entry.value) {
            ("StaticMesh", PropValue::Object(r)) => tags.static_mesh = Some(*r),
            ("StaticMesh", _) => return Err("StaticMesh is not an object reference".into()),
            ("Scale3D" | "Scale", _) => tags.sets_scale = true,
            _ => {}
        }
    }
    Ok(tags)
}

/// A mission pickup spawner's or failsafe's `PreviewMesh` reference, from its own tags (26 bytes in). The cooked
/// class does not declare `PreviewMesh` (an editor-only property), so the store's decoder drops the tag.
fn preview_mesh(package: &Package, owner: i32) -> Result<Option<i32>, String> {
    let tagged = props::read_tagged(
        package,
        owner,
        PropertyPrefix::PlacedActor.bytes(),
        &NoArrayTypes,
    )
    .map_err(|e| prop_text(&e))?;
    Ok(tagged
        .entries
        .iter()
        .find_map(|e| match (e.name.as_str(), &e.value) {
            ("PreviewMesh", PropValue::Object(r)) => Some(*r),
            _ => None,
        }))
}

fn prop_text(e: &PropError) -> String {
    e.to_string()
}

fn bad(object: &str, reason: &str) -> SceneError {
    SceneError::Unreadable {
        object: object.to_string(),
        reason: reason.to_string(),
    }
}

// ---------------------------------------------------------------------------------------------- value readers

/// Property `name` of loaded object `o`, or `None` where its class declares no such property.
pub fn read<'w>(space: &'w ObjectSpace, o: ObjRef, name: &str) -> Result<Option<&'w Value>, String> {
    let class = space.heap.get(o).map_err(|e| e.to_string())?.class;
    let Some(p) = space.prop(class, name) else {
        return Ok(None);
    };
    space
        .read(o, PropAddr::scalar(p))
        .map(Some)
        .map_err(|e| format!("{name}: {e}"))
}

pub fn read_object(space: &ObjectSpace, o: ObjRef, name: &str) -> Result<Option<ObjRef>, String> {
    match read(space, o, name)? {
        Some(Value::Object(r)) => Ok(*r),
        None => Ok(None),
        Some(v) => Err(format!("{name} is a {}, not an object", v.kind_name())),
    }
}

pub fn read_objects(space: &ObjectSpace, o: ObjRef, name: &str) -> Result<Vec<Option<ObjRef>>, String> {
    match read(space, o, name)? {
        Some(Value::Array(items)) => items
            .iter()
            .map(|v| match v {
                Value::Object(r) => Ok(*r),
                v => Err(format!("{name} holds a {}, not an object", v.kind_name())),
            })
            .collect(),
        None => Ok(Vec::new()),
        Some(v) => Err(format!("{name} is a {}, not an array", v.kind_name())),
    }
}

pub fn read_bool(space: &ObjectSpace, o: ObjRef, name: &str) -> Result<bool, String> {
    match read(space, o, name)? {
        Some(Value::Bool(b)) => Ok(*b),
        Some(v) => Err(format!("{name} is a {}, not a bool", v.kind_name())),
        None => Err(format!("the class declares no {name}")),
    }
}

pub fn read_float(space: &ObjectSpace, o: ObjRef, name: &str) -> Result<f32, String> {
    match read(space, o, name)? {
        Some(Value::Float(f)) => Ok(*f),
        Some(v) => Err(format!("{name} is a {}, not a float", v.kind_name())),
        None => Err(format!("the class declares no {name}")),
    }
}

/// Field `name` of struct value `v`, or `None`.
pub fn struct_field<'v>(space: &ObjectSpace, v: &'v Value, name: &str) -> Option<&'v Value> {
    let s = v.as_struct()?;
    let layout = space.classes.struct_layout(s.ty)?;
    let (entry, _) = layout.field(space.names.find(name)?)?;
    s.fields.get(usize::try_from(entry).ok()?)
}

fn read_vector(space: &ObjectSpace, o: ObjRef, name: &str) -> Result<[f32; 3], String> {
    let v = read(space, o, name)?.ok_or_else(|| format!("the class declares no {name}"))?;
    let mut out = [0f32; 3];
    for (slot, field) in out.iter_mut().zip(["X", "Y", "Z"]) {
        *slot = match struct_field(space, v, field) {
            Some(Value::Float(f)) => *f,
            _ => return Err(format!("{name}.{field} is not a float")),
        };
    }
    Ok(out)
}

pub fn read_rotator(space: &ObjectSpace, o: ObjRef, name: &str) -> Result<Rotator, String> {
    let v = read(space, o, name)?.ok_or_else(|| format!("the class declares no {name}"))?;
    let mut out = [0i32; 3];
    for (slot, field) in out.iter_mut().zip(["Pitch", "Yaw", "Roll"]) {
        *slot = match struct_field(space, v, field) {
            Some(Value::Int(i)) => *i,
            _ => return Err(format!("{name}.{field} is not an int")),
        };
    }
    Ok(Rotator::new(out[0], out[1], out[2]))
}

fn actor_pose(space: &ObjectSpace, o: ObjRef) -> Result<ActorPose, String> {
    let location = read_vector(space, o, "Location")?;
    let draw_scale = read_float(space, o, "DrawScale")?;
    let draw_scale3d = read_vector(space, o, "DrawScale3D")?;
    if !location.iter().all(|v| v.is_finite())
        || !draw_scale.is_finite()
        || !draw_scale3d.iter().all(|v| v.is_finite())
    {
        return Err("non-finite actor pose".into());
    }
    Ok(ActorPose {
        location,
        rotation: read_rotator(space, o, "Rotation")?,
        draw_scale,
        draw_scale3d,
    })
}

fn component_pose(space: &ObjectSpace, o: ObjRef) -> Result<ComponentPose, String> {
    let translation = read_vector(space, o, "Translation")?;
    let scale = read_float(space, o, "Scale")?;
    let scale3d = read_vector(space, o, "Scale3D")?;
    if !translation.iter().all(|v| v.is_finite())
        || !scale.is_finite()
        || !scale3d.iter().all(|v| v.is_finite())
    {
        return Err("non-finite component pose".into());
    }
    Ok(ComponentPose {
        translation,
        rotation: read_rotator(space, o, "Rotation")?,
        scale,
        scale3d,
    })
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod texture_class_tests {
    use super::is_texture_class;

    #[test]
    fn is_texture_class_matches_ascii_case_insensitively() {
        assert!(is_texture_class("Engine.Texture2D"));
        assert!(is_texture_class("engine.Texture2D"));
        assert!(is_texture_class("ENGINE.TEXTURE2D"));
        assert!(is_texture_class("Engine.TerrainWeightMapTexture"));
        assert!(is_texture_class("engine.TerrainWeightMapTexture"));
        assert!(is_texture_class("engine.terrainweightmaptexture"));
        assert!(!is_texture_class("Engine.TextureCube"));
        assert!(!is_texture_class("engine.TextureCube"));
        assert!(!is_texture_class("Texture2D"));
        assert!(!is_texture_class(""));
    }
}

#[cfg(test)]
mod parallel_scene_tests {
    use super::{
        DUPLICATE_FLAGS, MAX_SCENE_WORKERS, Scene, SceneAssets, decode_meshes_parallel,
        scene_worker_count,
    };
    use crate::mesh::read_mesh;
    use crate::texture::AssetError;
    use ow_core::{PackageName, ParityMode};
    use ow_defs::DefStore;
    use ow_defs::identity::IdentityPolicy;
    use ow_object::heap::ObjectSpace;
    use ow_object::prefix::PropertyPrefix;
    use ow_package::package::Package;
    use ow_package::props::NoArrayTypes;
    use ow_package::testkit::reflect::Declarations;
    use ow_package::testkit::{Export, PackageBuilder, ints, words};
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn f32s(values: &[f32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    /// Synthetic static mesh payload with `scale` distinguishing each mesh's geometry and `extra_tris` varying its
    /// serialized export size so LPT scheduling reorders work relative to input order.
    fn synthetic_mesh_payload(p: &mut PackageBuilder, material: i32, scale: f32, extra_tris: u32) -> Vec<u8> {
        let tri_count = 1u32 + extra_tris;
        let vert_count = tri_count * 3;
        let index_count = vert_count;
        let mut native = vec![0u8; 28 + 4 + 24];
        native.extend(words(&[6, 0, 8, 0, 18, 0, 0, 0, 1]));
        native.extend(words(&[0, 0, 0, 0, 1]));
        native.extend(material.to_le_bytes());
        native.extend(words(&[0, 0, 1, 0, tri_count, 0, vert_count - 1, 0, 0]));
        native.push(0);
        native.extend(words(&[12, vert_count, 12, vert_count]));
        for t in 0..tri_count {
            let base = (t as f32) * 10.0 + scale;
            native.extend(f32s(&[
                base, 0.0, 0.0,
                base + scale, 0.0, 0.0,
                base, scale, 0.0,
            ]));
        }
        native.extend(words(&[1, 16, vert_count, 1, 16, vert_count]));
        for v in 0..vert_count {
            let u = (v % 3) as f32 * 0.5;
            let w = (v / 3) as f32 * 0.25;
            native.extend([255, 128, 128, 255, 128, 128, 255, 255]);
            native.extend(f32s(&[u, w]));
        }
        native.extend(words(&[0, 0]));
        native.extend(words(&[index_count, 2, index_count]));
        for i in 0..index_count {
            native.extend((i as u16).to_le_bytes());
        }
        let mut out = ints(&[0]);
        out.extend(p.none());
        out.extend(native);
        out
    }

    fn build_mesh_package(name: &str, specs: &[(f32, u32)]) -> (Arc<Package>, Vec<i32>, i32, i32) {
        let mut p = PackageBuilder::new_empty();
        let engine = p.add_import("Core", "Package", 0, "Engine");
        let mesh_cls = p.add_import("Core", "Class", engine, "StaticMesh");
        let mat_cls = p.add_import("Core", "Class", engine, "Material");
        let mut mat_payload = ints(&[0]);
        mat_payload.extend(p.none());
        let mat_export = p.add_export(mat_cls, "Mat_0", mat_payload);

        let mut mesh_exports = Vec::with_capacity(specs.len());
        for (i, &(scale, extra_tris)) in specs.iter().enumerate() {
            let payload = synthetic_mesh_payload(&mut p, mat_export, scale, extra_tris);
            let idx = p.add_export(mesh_cls, &format!("Mesh_{i}"), payload);
            mesh_exports.push(idx);
        }
        // Truncated StaticMesh export (triggers a decode error) and non-mesh export (NotStaticMesh).
        let mut bad_mesh = ints(&[0]);
        bad_mesh.extend(p.none());
        bad_mesh.extend([0u8; 8]);
        let truncated_export = p.add_export(mesh_cls, "BrokenMesh", bad_mesh);
        let bytes = p.build();
        let pkg = Arc::new(
            Package::from_bytes(PathBuf::from(format!("{name}.upk")), name.to_string(), &bytes)
                .expect("synthetic mesh package parses"),
        );
        (pkg, mesh_exports, mat_export, truncated_export)
    }

    #[test]
    fn worker_count_is_bounded_between_one_and_max() {
        assert_eq!(scene_worker_count(0), 1);
        assert_eq!(scene_worker_count(1), 1);
        assert!((1..=2).contains(&scene_worker_count(2)));
        assert!((1..=MAX_SCENE_WORKERS).contains(&scene_worker_count(100)));
    }

    #[test]
    fn parallel_mesh_decode_matches_serial_bit_for_bit() {
        let (pkg_a, meshes_a, mat_a, trunc_a) = build_mesh_package(
            "SynthMeshesA",
            &[
                (10.0, 0),
                (20.0, 5),
                (30.0, 1),
                (40.0, 12),
                (50.0, 2),
                (60.0, 8),
            ],
        );
        let (pkg_b, meshes_b, mat_b, trunc_b) = build_mesh_package(
            "SynthMeshesB",
            &[
                (15.0, 3),
                (25.0, 0),
                (35.0, 9),
                (45.0, 4),
                (55.0, 15),
                (65.0, 1),
            ],
        );

        let serial = |jobs: &[(Arc<Package>, i32)]| -> Vec<Result<_, AssetError>> {
            jobs.iter()
                .map(|(pkg, idx)| {
                    read_mesh(pkg, *idx, PropertyPrefix::Ordinary.bytes(), &NoArrayTypes)
                })
                .collect()
        };

        // 1. Empty job list.
        let empty: Vec<(Arc<Package>, i32)> = Vec::new();
        assert_eq!(decode_meshes_parallel(&empty), serial(&empty));

        // 2. Single-mesh job list.
        let one = vec![(Arc::clone(&pkg_a), meshes_a[0])];
        let one_par = decode_meshes_parallel(&one);
        assert_eq!(one_par, serial(&one));
        assert!(one_par[0].is_ok());

        // 3. Multi-mesh across two Arc<Package>s with mixed valid meshes, non-mesh exports, truncated exports, and
        //    out-of-range export indices.
        let mut mixed: Vec<(Arc<Package>, i32)> = Vec::new();
        for (&a, &b) in meshes_a.iter().zip(&meshes_b) {
            mixed.push((Arc::clone(&pkg_a), a));
            mixed.push((Arc::clone(&pkg_b), b));
        }
        mixed.push((Arc::clone(&pkg_a), mat_a)); // NotStaticMesh error
        mixed.push((Arc::clone(&pkg_a), trunc_a)); // truncated native header error
        mixed.push((Arc::clone(&pkg_b), mat_b)); // NotStaticMesh error
        mixed.push((Arc::clone(&pkg_b), trunc_b)); // truncated native header error
        mixed.push((Arc::clone(&pkg_b), 9999)); // out-of-range export index error

        let par_results = decode_meshes_parallel(&mixed);
        let ser_results = serial(&mixed);
        assert_eq!(par_results.len(), mixed.len());
        assert_eq!(par_results, ser_results);
        assert_eq!(
            par_results.iter().filter(|r| r.is_ok()).count(),
            meshes_a.len() + meshes_b.len()
        );
        assert!(matches!(par_results[12], Err(AssetError::NotStaticMesh)));
        assert!(par_results[13].is_err());
        assert!(matches!(par_results[14], Err(AssetError::NotStaticMesh)));
        assert!(par_results[15].is_err());
        assert!(par_results[16].is_err());
    }

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            static COUNTER: AtomicUsize = AtomicUsize::new(0);
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "ow-scene-par-{label}-{}-{n}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("create temp dir");
            TempDir(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn core_pkg() -> Vec<u8> {
        let mut d = Declarations::new(&["Float", "Int"]);
        let object = d.cls("Object", 0);
        d.default_object(object, "Object");
        let vector = d.struct_in(object, "Vector", 0, None);
        for f in ["Z", "Y", "X"] {
            d.prop("Float", vector, f, 0);
        }
        let rotator = d.struct_in(object, "Rotator", 0, None);
        for f in ["Roll", "Yaw", "Pitch"] {
            d.prop("Int", rotator, f, 0);
        }
        let component = d.cls("Component", object);
        d.default_object(component, "Component");
        let package = d.cls("Package", object);
        d.default_object(package, "Package");
        d.build()
    }

    fn engine_pkg() -> Vec<u8> {
        let mut d = Declarations::new(&["Bool", "Float", "Struct", "Object", "Array", "Name"]);
        let core = d.p.add_import("Core", "Package", 0, "Core");
        let object = d.p.add_import("Core", "Class", core, "Object");
        let component = d.p.add_import("Core", "Class", core, "Component");
        let vector = d.p.add_import("Core", "ScriptStruct", object, "Vector");
        let rotator = d.p.add_import("Core", "ScriptStruct", object, "Rotator");
        let one = f32s(&[1.0, 1.0, 1.0]);

        let actor = d.cls("Actor", object);
        d.prop("Struct", actor, "Location", vector);
        d.prop("Struct", actor, "Rotation", rotator);
        d.prop("Float", actor, "DrawScale", 0);
        d.prop("Struct", actor, "DrawScale3D", vector);
        d.prop("Bool", actor, "bHidden", 0);
        let mut cdo = ints(&[0]);
        cdo.extend(d.p.float_tag("DrawScale", 1.0));
        cdo.extend(d.p.struct_tag("DrawScale3D", "Vector", &one));
        cdo.extend_from_slice(&d.none);
        d.p.add_export(actor, "Default__Actor", cdo);

        let actor_component = d.cls("ActorComponent", component);
        d.default_object(actor_component, "ActorComponent");
        let primitive = d.cls("PrimitiveComponent", actor_component);
        for flag in DUPLICATE_FLAGS {
            d.prop("Bool", primitive, flag, 0);
        }
        d.prop("Struct", primitive, "Translation", vector);
        d.prop("Struct", primitive, "Rotation", rotator);
        d.prop("Float", primitive, "Scale", 0);
        d.prop("Struct", primitive, "Scale3D", vector);
        let mut cdo = ints(&[0]);
        cdo.extend(d.p.float_tag("Scale", 1.0));
        cdo.extend(d.p.struct_tag("Scale3D", "Vector", &one));
        cdo.extend_from_slice(&d.none);
        d.p.add_export(primitive, "Default__PrimitiveComponent", cdo);

        let mesh_component = d.cls("StaticMeshComponent", primitive);
        d.prop("Object", mesh_component, "StaticMesh", object);
        d.array_of(mesh_component, "Materials", "Object", object);
        d.default_object(mesh_component, "StaticMeshComponent");

        let streaming = d.cls("LevelStreaming", object);
        d.prop("Name", streaming, "PackageName", 0);
        d.default_object(streaming, "LevelStreaming");
        let kismet = d.cls("LevelStreamingKismet", streaming);
        d.default_object(kismet, "LevelStreamingKismet");
        for (name, super_ref) in [
            ("StaticMeshActor", actor),
            ("PlayerStart", actor),
            ("LightComponent", actor_component),
            ("Terrain", actor),
            ("Level", object),
            ("World", object),
        ] {
            let cls = d.cls(name, super_ref);
            d.default_object(cls, name);
        }
        let mat_if = d.cls("MaterialInterface", object);
        d.default_object(mat_if, "MaterialInterface");
        let mat = d.cls("Material", mat_if);
        d.array_of(mat, "Expressions", "Object", object);
        d.default_object(mat, "Material");
        let mat_inst = d.cls("MaterialInstance", mat_if);
        d.prop("Object", mat_inst, "Parent", mat_if);
        d.default_object(mat_inst, "MaterialInstance");
        d.build()
    }

    fn build_streaming_sublevel(mesh_name: &str, scale: f32, extra_tris: u32) -> Vec<u8> {
        let mut p = PackageBuilder::new_empty();
        let core = p.add_import("Core", "Package", 0, "Core");
        let engine = p.add_import("Core", "Package", 0, "Engine");
        let pkg_cls = p.add_import("Core", "Class", core, "Package");
        let world_cls = p.add_import("Core", "Class", engine, "World");
        let level_cls = p.add_import("Core", "Class", engine, "Level");
        let sma_cls = p.add_import("Core", "Class", engine, "StaticMeshActor");
        let smc_cls = p.add_import("Core", "Class", engine, "StaticMeshComponent");
        let sm_cls = p.add_import("Core", "Class", engine, "StaticMesh");
        let mat_cls = p.add_import("Core", "Class", engine, "Material");

        fn make_exp(
            p: &mut PackageBuilder,
            cls: i32,
            name: &str,
            outer: i32,
            data: Vec<u8>,
        ) -> i32 {
            let mut e = Export::new(cls, name, data);
            e.outer = outer;
            p.add_export_with(e)
        }
        let world_data = {
            let mut b = vec![0u8; 4];
            b.extend(p.none());
            b
        };
        let world = make_exp(&mut p, world_cls, "TheWorld", 0, world_data);
        let level_data = {
            let mut b = vec![0u8; 4];
            b.extend(p.none());
            b
        };
        let level = make_exp(&mut p, level_cls, "PersistentLevel", world, level_data);
        let actor_data = {
            let mut b = vec![0u8; 26];
            b.extend(p.none());
            b
        };
        let actor = make_exp(&mut p, sma_cls, "StaticMeshActor_0", level, actor_data);
        let group_data = {
            let mut b = vec![0u8; 4];
            b.extend(p.none());
            b
        };
        let group = make_exp(&mut p, pkg_cls, "SubMeshes", 0, group_data);
        let mat_data = {
            let mut b = vec![0u8; 4];
            b.extend(p.none());
            b
        };
        let mat = make_exp(&mut p, mat_cls, &format!("Mat_{mesh_name}"), group, mat_data);
        let mesh_data = synthetic_mesh_payload(&mut p, mat, scale, extra_tris);
        let mesh = make_exp(&mut p, sm_cls, mesh_name, group, mesh_data);
        let comp_data = {
            let mut b = vec![0u8; 8];
            b.extend(p.object_tag("StaticMesh", mesh));
            b.extend(p.none());
            b
        };
        make_exp(&mut p, smc_cls, "StaticMeshComponent_0", actor, comp_data);
        p.build()
    }

    #[test]
    fn parallel_streaming_sublevels_preserve_bfs_order_and_determinism() {
        let dir = TempDir::new("sublevels");
        let sub_names = [
            "ParMap_SubA",
            "ParMap_SubB",
            "ParMap_SubC",
            "ParMap_SubD",
            "ParMap_SubE",
            "ParMap_SubF",
        ];

        // Persistent level streams all 6 sublevels plus a duplicate entry ("ParMap_SubB") and "None".
        let mut p = PackageBuilder::new_empty();
        let engine = p.add_import("Core", "Package", 0, "Engine");
        let world_cls = p.add_import("Core", "Class", engine, "World");
        let level_cls = p.add_import("Core", "Class", engine, "Level");
        let stream_cls = p.add_import("Core", "Class", engine, "LevelStreamingKismet");
        let mut world_data = vec![0u8; 4];
        world_data.extend(p.none());
        let world = p.add_export(world_cls, "TheWorld", world_data);
        let mut level_data = vec![0u8; 4];
        level_data.extend(p.none());
        let mut lvl_exp = Export::new(level_cls, "PersistentLevel", level_data);
        lvl_exp.outer = world;
        p.add_export_with(lvl_exp);

        let stream_list = [
            "ParMap_SubA",
            "ParMap_SubB",
            "ParMap_SubC",
            "ParMap_SubB", // duplicate: must be deduplicated cleanly
            "None",        // ignored
            "ParMap_SubD",
            "ParMap_SubE",
            "ParMap_SubF",
        ];
        for (i, &sub) in stream_list.iter().enumerate() {
            let mut data = vec![0u8; 4];
            data.extend(p.name_tag("PackageName", sub));
            data.extend(p.none());
            let mut e = Export::new(stream_cls, &format!("LevelStreamingKismet_{i}"), data);
            e.outer = world;
            p.add_export_with(e);
        }
        let persistent = p.build();

        let sub_bytes: Vec<(String, Vec<u8>)> = sub_names
            .iter()
            .enumerate()
            .map(|(i, &name)| {
                (
                    format!("{name}.upk"),
                    build_streaming_sublevel(
                        &format!("Mesh_{i}"),
                        10.0 * (i as f32 + 1.0),
                        (i as u32) * 3,
                    ),
                )
            })
            .collect();

        let core = core_pkg();
        let engine = engine_pkg();
        let mut files: Vec<(&str, &[u8])> = vec![
            ("Core.upk", &core),
            ("Engine.upk", &engine),
            ("ParMap_P.upk", &persistent),
        ];
        for (fname, bytes) in &sub_bytes {
            files.push((fname.as_str(), bytes.as_slice()));
        }

        let load_once = |subdir: &str| {
            let root = dir.0.join(subdir);
            let mut defs = DefStore::from_synthetic(
                &root,
                &files,
                IdentityPolicy::FirstInScanOrder,
                ParityMode::Off,
            )
            .expect("synthetic DefStore");
            let mut space = ObjectSpace::new();
            let map = PackageName::parse("ParMap_P").unwrap();
            Scene::load(&mut defs, &mut space, &SceneAssets::new(root), &map)
                .expect("Scene::load succeeds")
        };

        let first = load_once("run1");
        let second = load_once("run2");
        assert_eq!(first.levels, second.levels);
        assert_eq!(first.placements, second.placements);
        assert_eq!(first.meshes, second.meshes);
        assert_eq!(first.materials, second.materials);
        assert_eq!(first.textures, second.textures);
        assert_eq!(first.gaps, second.gaps);

        let level_names: Vec<&str> = first.levels.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(
            level_names,
            vec![
                "ParMap_P",
                "ParMap_SubA",
                "ParMap_SubB",
                "ParMap_SubC",
                "ParMap_SubD",
                "ParMap_SubE",
                "ParMap_SubF",
            ]
        );
        assert_eq!(first.placements.len(), sub_names.len());
        assert_eq!(first.meshes.len(), sub_names.len());
        let expected_tris: Vec<u64> = (0..sub_names.len()).map(|i| 1 + (i as u64) * 3).collect();
        let actual_tris: Vec<Option<u64>> = first
            .meshes
            .values()
            .map(super::SceneMesh::lod0_triangles)
            .collect();
        assert_eq!(
            actual_tris,
            expected_tris.into_iter().map(Some).collect::<Vec<_>>()
        );
    }

    #[test]
    fn synthesize_generic_button_preserves_materials_and_emits_both_bulbs() {
        let dir = TempDir::new("generic-button-synth");
        let core = core_pkg();
        let engine = engine_pkg();

        // Synthetic WillowGame.upk declaring WillowInteractiveObject & InteractiveObjectDefinition.
        let willow = {
            let mut d = Declarations::new(&["Object"]);
            let core_pkg = d.p.add_import("Core", "Package", 0, "Core");
            let obj_cls = d.p.add_import("Core", "Class", core_pkg, "Object");
            let eng_pkg = d.p.add_import("Core", "Package", 0, "Engine");
            let actor_cls = d.p.add_import("Core", "Class", eng_pkg, "Actor");
            let iodef = d.cls("InteractiveObjectDefinition", obj_cls);
            d.default_object(iodef, "InteractiveObjectDefinition");
            let wio = d.cls("WillowInteractiveObject", actor_cls);
            d.prop("Object", wio, "InteractiveObjectDefinition", iodef);
            d.default_object(wio, "WillowInteractiveObject");
            d.build()
        };

        let level_bytes = {
            let mut p = PackageBuilder::new_empty();
            let core_imp = p.add_import("Core", "Package", 0, "Core");
            let eng_imp = p.add_import("Core", "Package", 0, "Engine");
            let wg_imp = p.add_import("Core", "Package", 0, "WillowGame");
            let pkg_cls = p.add_import("Core", "Class", core_imp, "Package");
            let world_cls = p.add_import("Core", "Class", eng_imp, "World");
            let level_cls = p.add_import("Core", "Class", eng_imp, "Level");
            let smc_cls = p.add_import("Core", "Class", eng_imp, "StaticMeshComponent");
            let sm_cls = p.add_import("Core", "Class", eng_imp, "StaticMesh");
            let mat_cls = p.add_import("Core", "Class", eng_imp, "Material");
            let wio_cls = p.add_import("Core", "Class", wg_imp, "WillowInteractiveObject");
            let iodef_cls = p.add_import("Core", "Class", wg_imp, "InteractiveObjectDefinition");

            let make_exp = |p: &mut PackageBuilder, cls: i32, name: &str, outer: i32, data: Vec<u8>| {
                let mut e = Export::new(cls, name, data);
                e.outer = outer;
                p.add_export_with(e)
            };
            let empty_obj = |p: &mut PackageBuilder| {
                let mut b = vec![0u8; 4];
                b.extend(p.none());
                b
            };

            let world_data = empty_obj(&mut p);
            let world = make_exp(&mut p, world_cls, "TheWorld", 0, world_data);
            let level_data = empty_obj(&mut p);
            let level = make_exp(&mut p, level_cls, "PersistentLevel", world, level_data);

            let sw_group_data = empty_obj(&mut p);
            let sw_group = make_exp(&mut p, pkg_cls, "SynthSwitches", 0, sw_group_data);
            let mat_dim_data = empty_obj(&mut p);
            let mat_dim = make_exp(&mut p, mat_cls, "Mati_Button_Dim", sw_group, mat_dim_data);
            let mat_red_data = empty_obj(&mut p);
            let mat_red = make_exp(&mut p, mat_cls, "Mati_Button_RedGlow", sw_group, mat_red_data);
            let mat_green_data = empty_obj(&mut p);
            let mat_green = make_exp(&mut p, mat_cls, "Mati_Button_GreenGlow", sw_group, mat_green_data);

            let mesh_housing_data = synthetic_mesh_payload(&mut p, mat_dim, 10.0, 0);
            let mesh_housing = make_exp(&mut p, sm_cls, "Button", sw_group, mesh_housing_data);
            let mesh_red_data = synthetic_mesh_payload(&mut p, mat_dim, 5.0, 0);
            let mesh_red = make_exp(&mut p, sm_cls, "ButtonRed", sw_group, mesh_red_data);
            let mesh_green_data = synthetic_mesh_payload(&mut p, mat_dim, 5.0, 0);
            let mesh_green = make_exp(&mut p, sm_cls, "ButtonGreen", sw_group, mesh_green_data);

            let iodef_data = empty_obj(&mut p);
            let iodef = make_exp(&mut p, iodef_cls, "GenericButton", sw_group, iodef_data);

            let make_tmpl_comp =
                |p: &mut PackageBuilder, name: &str, mesh: i32, mat: i32, z_offset: f32| {
                    let mut b = vec![0u8; 8];
                    b.extend(p.object_tag("StaticMesh", mesh));
                    b.extend(p.array_tag("Materials", 1, &mat.to_le_bytes()));
                    if z_offset != 0.0 {
                        b.extend(p.struct_tag("Translation", "Vector", &f32s(&[0.0, 0.0, z_offset])));
                    }
                    b.extend(p.none());
                    make_exp(p, smc_cls, name, iodef, b)
                };
            make_tmpl_comp(&mut p, "StaticMeshComponent_Housing", mesh_housing, mat_dim, 0.0);
            // Put dim/offset variants before glowing variants to verify GenericButton collapses states
            // per mesh and prefers the glowing red & green bulbs.
            make_tmpl_comp(&mut p, "StaticMeshComponent_RedDim", mesh_red, mat_dim, -2.0);
            make_tmpl_comp(&mut p, "StaticMeshComponent_RedGlow", mesh_red, mat_red, 0.0);
            make_tmpl_comp(&mut p, "StaticMeshComponent_GreenDim", mesh_green, mat_dim, -2.0);
            make_tmpl_comp(&mut p, "StaticMeshComponent_GreenGlow", mesh_green, mat_green, 0.0);

            let mut wio_data = vec![0u8; 26];
            wio_data.extend(p.object_tag("InteractiveObjectDefinition", iodef));
            wio_data.extend(p.struct_tag("Location", "Vector", &f32s(&[100.0, 200.0, 50.0])));
            wio_data.extend(p.none());
            make_exp(&mut p, wio_cls, "WillowInteractiveObject_0", level, wio_data);

            p.build()
        };

        let root = dir.0.join("run");
        let files: [(&str, &[u8]); 4] = [
            ("Core.upk", &core),
            ("Engine.upk", &engine),
            ("WillowGame.upk", &willow),
            ("ButtonTest_P.upk", &level_bytes),
        ];
        let mut defs = DefStore::from_synthetic(
            &root,
            &files,
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .expect("synthetic DefStore");
        let mut space = ObjectSpace::new();
        let map = PackageName::parse("ButtonTest_P").unwrap();
        let mut scene = Scene::load(&mut defs, &mut space, &SceneAssets::new(&root), &map)
            .expect("Scene::load");
        let added = scene
            .synthesize_interactive_object_definition_placements(&mut defs, &mut space)
            .expect("synthesize");
        assert_eq!(added, 3, "GenericButton must emit housing + red bulb + green bulb");

        let find_mesh = |leaf: &str| {
            scene
                .placements
                .values()
                .find(|p| {
                    p.mesh
                        .rsplit('.')
                        .next()
                        .is_some_and(|n| n.eq_ignore_ascii_case(leaf))
                })
                .cloned()
        };
        let housing = find_mesh("Button").expect("housing placement");
        let red = find_mesh("ButtonRed").expect("red bulb placement");
        let green = find_mesh("ButtonGreen").expect("green bulb placement");

        let mat_of = |p: &super::Placement| {
            p.materials
                .first()
                .and_then(|m| m.as_deref())
                .unwrap_or("")
                .to_string()
        };
        assert!(mat_of(&housing).ends_with("Mati_Button_Dim"), "housing mat={}", mat_of(&housing));
        assert!(mat_of(&red).ends_with("Mati_Button_RedGlow"), "red mat={}", mat_of(&red));
        assert!(mat_of(&green).ends_with("Mati_Button_GreenGlow"), "green mat={}", mat_of(&green));
        assert!(scene.materials.contains_key(mat_of(&housing).as_str()));
        assert!(scene.materials.contains_key(mat_of(&red).as_str()));
        assert!(scene.materials.contains_key(mat_of(&green).as_str()));
    }

    #[test]
    fn synthesize_interactive_def_respects_visibility_flags_and_body_composition_switches() {
        let dir = TempDir::new("iodef-bodycomp-visibility");
        let core = core_pkg();
        let engine = engine_pkg();

        let willow = {
            let mut d = Declarations::new(&["Object"]);
            let core_pkg = d.p.add_import("Core", "Package", 0, "Core");
            let obj_cls = d.p.add_import("Core", "Class", core_pkg, "Object");
            let eng_pkg = d.p.add_import("Core", "Package", 0, "Engine");
            let actor_cls = d.p.add_import("Core", "Class", eng_pkg, "Actor");
            let iodef = d.cls("InteractiveObjectDefinition", obj_cls);
            d.default_object(iodef, "InteractiveObjectDefinition");
            let wio = d.cls("WillowInteractiveObject", actor_cls);
            d.prop("Object", wio, "InteractiveObjectDefinition", iodef);
            d.default_object(wio, "WillowInteractiveObject");
            d.build()
        };

        let level_bytes = {
            let mut p = PackageBuilder::new_empty();
            let core_imp = p.add_import("Core", "Package", 0, "Core");
            let eng_imp = p.add_import("Core", "Package", 0, "Engine");
            let wg_imp = p.add_import("Core", "Package", 0, "WillowGame");
            let pkg_cls = p.add_import("Core", "Class", core_imp, "Package");
            let world_cls = p.add_import("Core", "Class", eng_imp, "World");
            let level_cls = p.add_import("Core", "Class", eng_imp, "Level");
            let smc_cls = p.add_import("Core", "Class", eng_imp, "StaticMeshComponent");
            let sm_cls = p.add_import("Core", "Class", eng_imp, "StaticMesh");
            let mat_cls = p.add_import("Core", "Class", eng_imp, "Material");
            let wio_cls = p.add_import("Core", "Class", wg_imp, "WillowInteractiveObject");
            let iodef_cls = p.add_import("Core", "Class", wg_imp, "InteractiveObjectDefinition");

            let make_exp = |p: &mut PackageBuilder, cls: i32, name: &str, outer: i32, data: Vec<u8>| {
                let mut e = Export::new(cls, name, data);
                e.outer = outer;
                p.add_export_with(e)
            };
            let empty_obj = |p: &mut PackageBuilder| {
                let mut b = vec![0u8; 4];
                b.extend(p.none());
                b
            };

            let world_data = empty_obj(&mut p);
            let world = make_exp(&mut p, world_cls, "TheWorld", 0, world_data);
            let level_data = empty_obj(&mut p);
            let level = make_exp(&mut p, level_cls, "PersistentLevel", world, level_data);

            let group_data = empty_obj(&mut p);
            let group = make_exp(&mut p, pkg_cls, "SynthLockerGroup", 0, group_data);
            let mat_data = empty_obj(&mut p);
            let mat = make_exp(&mut p, mat_cls, "SynthMat", group, mat_data);

            let mut make_mesh = |name: &str, size: f32| {
                let data = synthetic_mesh_payload(&mut p, mat, size, 0);
                make_exp(&mut p, sm_cls, name, group, data)
            };
            let mesh_body = make_mesh("MeshBody", 20.0);
            let mesh_body_ghost = make_mesh("MeshBodyGhost", 20.0);
            let mesh_door_closed = make_mesh("MeshDoorClosed", 10.0);
            let mesh_door_open = make_mesh("MeshDoorOpen", 10.0);
            let mesh_interior = make_mesh("MeshInterior", 6.0);
            let mesh_hidden_game = make_mesh("MeshHiddenGame", 8.0);
            let mesh_flag_hidden = make_mesh("MeshFlagHidden", 8.0);
            let mesh_orphan = make_mesh("MeshOrphan", 8.0);

            // Placeholder payload for the definition; filled once component exports exist.
            let iodef = make_exp(&mut p, iodef_cls, "SynthLockerDef", group, Vec::new());

            let make_comp = |p: &mut PackageBuilder,
                             name: &str,
                             mesh: i32,
                             hidden_game: Option<bool>,
                             b_hidden: Option<bool>| {
                let mut b = vec![0u8; 8];
                b.extend(p.object_tag("StaticMesh", mesh));
                if let Some(hg) = hidden_game {
                    b.extend(p.bool_tag("HiddenGame", hg));
                }
                if let Some(bh) = b_hidden {
                    b.extend(p.bool_tag("bHidden", bh));
                }
                b.extend(p.none());
                make_exp(p, smc_cls, name, iodef, b)
            };

            let comp_body = make_comp(&mut p, "Comp_Body", mesh_body, Some(false), None);
            let comp_body_ghost = make_comp(&mut p, "Comp_BodyGhost", mesh_body_ghost, None, None);
            let comp_door_closed =
                make_comp(&mut p, "Comp_DoorClosed", mesh_door_closed, None, None);
            let comp_door_open = make_comp(&mut p, "Comp_DoorOpen", mesh_door_open, None, None);
            let comp_interior = make_comp(&mut p, "Comp_Interior", mesh_interior, Some(false), None);
            let comp_hidden_game =
                make_comp(&mut p, "Comp_HiddenGame", mesh_hidden_game, Some(true), None);
            let comp_flag_hidden =
                make_comp(&mut p, "Comp_FlagHidden", mesh_flag_hidden, None, Some(true));
            let _comp_orphan = make_comp(&mut p, "Comp_Orphan", mesh_orphan, None, None);

            let encode_switch_att = |p: &mut PackageBuilder,
                                     name: &str,
                                     default_int: i32,
                                     bc_index: i32,
                                     parent: i32,
                                     sw_id: u8| {
                let mut data = Vec::new();
                data.extend(p.name_tag("Name", name));
                data.extend(p.enum_tag("Type", "EInstanceDataType", "IDT_Switch"));
                data.extend(p.int_tag("Int", default_int));
                data.extend(p.int_tag("BodyCompositionIndex", bc_index));
                data.extend(p.none());

                let mut att = Vec::new();
                att.extend(p.struct_tag("Data", "InstanceDataUnion", &data));
                att.extend(p.int_tag("AttachmentBaseInstanceDataIndex", parent));
                att.extend(p.byte_tag("SwitchIdentifier", sw_id));
                att.extend(p.none());
                att
            };

            let encode_comp_att = |p: &mut PackageBuilder,
                                   comp: i32,
                                   bc_index: i32,
                                   parent: i32,
                                   sw_id: u8| {
                let mut cd = Vec::new();
                cd.extend(p.object_tag("Component", comp));
                cd.extend(p.none());

                let mut data = Vec::new();
                data.extend(p.name_tag("Name", "None"));
                data.extend(p.enum_tag("Type", "EInstanceDataType", "IDT_Component"));
                data.extend(p.struct_tag("ComponentData", "ComponentData", &cd));
                data.extend(p.int_tag("BodyCompositionIndex", bc_index));
                data.extend(p.none());

                let mut att = Vec::new();
                att.extend(p.struct_tag("Data", "InstanceDataUnion", &data));
                att.extend(p.int_tag("AttachmentBaseInstanceDataIndex", parent));
                att.extend(p.byte_tag("SwitchIdentifier", sw_id));
                att.extend(p.none());
                att
            };

            let mut attachments_body = Vec::new();
            // [0] BC=1: Glow switch (default 0)
            attachments_body.extend(encode_switch_att(&mut p, "Glow", 0, 1, -1, 0));
            // [1] BC=2: Body (Glow == 0 -> active)
            attachments_body.extend(encode_comp_att(&mut p, comp_body, 2, 0, 0));
            // [2] BC=3: Ghost body (Glow == 1 -> inactive)
            attachments_body.extend(encode_comp_att(&mut p, comp_body_ghost, 3, 0, 1));
            // [3] BC=4: OpenState switch (default 0)
            attachments_body.extend(encode_switch_att(&mut p, "OpenState", 0, 4, -1, 0));
            // [4] BC=5: Closed door (OpenState == 0 -> active by default)
            attachments_body.extend(encode_comp_att(&mut p, comp_door_closed, 5, 3, 0));
            // [5] BC=6: Open door (OpenState == 1 -> inactive unless overridden by InstanceState)
            attachments_body.extend(encode_comp_att(&mut p, comp_door_open, 6, 3, 1));
            // [6] BC=7: Always-visible root interior prop
            attachments_body.extend(encode_comp_att(&mut p, comp_interior, 7, -1, 0));
            // [7] BC=8: Root-attached component with HiddenGame = true
            attachments_body.extend(encode_comp_att(&mut p, comp_hidden_game, 8, -1, 0));
            // [8] BC=9: Root-attached component with bHidden = true
            attachments_body.extend(encode_comp_att(&mut p, comp_flag_hidden, 9, -1, 0));

            let mut bc_body = Vec::new();
            bc_body.extend(p.array_tag("Attachments", 9, &attachments_body));
            bc_body.extend(p.none());

            let mut iodef_data = vec![0u8; 4];
            iodef_data.extend(p.struct_tag("BodyComposition", "BodyComposition", &bc_body));
            iodef_data.extend(p.none());
            p.set_payload(iodef, iodef_data);

            // Placed actor 1: default initial switch values.
            let mut wio_default = vec![0u8; 26];
            wio_default.extend(p.object_tag("InteractiveObjectDefinition", iodef));
            wio_default.extend(p.struct_tag("Location", "Vector", &f32s(&[10.0, 20.0, 30.0])));
            wio_default.extend(p.none());
            make_exp(&mut p, wio_cls, "WillowInteractiveObject_Default", level, wio_default);

            // Placed actor 2: InstanceState overrides OpenState (BC=4) -> 1.
            let mut sw_override = Vec::new();
            sw_override.extend(p.name_tag("Name", "OpenState"));
            sw_override.extend(p.enum_tag("Type", "EInstanceDataType", "IDT_Switch"));
            sw_override.extend(p.int_tag("Int", 1));
            sw_override.extend(p.int_tag("BodyCompositionIndex", 4));
            sw_override.extend(p.none());
            let mut inst_state_body = Vec::new();
            inst_state_body.extend(p.array_tag("Data", 1, &sw_override));
            inst_state_body.extend(p.none());

            let mut wio_opened = vec![0u8; 26];
            wio_opened.extend(p.object_tag("InteractiveObjectDefinition", iodef));
            wio_opened.extend(p.struct_tag("Location", "Vector", &f32s(&[200.0, 20.0, 30.0])));
            wio_opened.extend(p.struct_tag("InstanceState", "InstanceState", &inst_state_body));
            wio_opened.extend(p.none());
            make_exp(&mut p, wio_cls, "WillowInteractiveObject_Opened", level, wio_opened);

            // Placed actor 3: hidden actor (bHidden = true) must emit nothing.
            let mut wio_hidden = vec![0u8; 26];
            wio_hidden.extend(p.bool_tag("bHidden", true));
            wio_hidden.extend(p.object_tag("InteractiveObjectDefinition", iodef));
            wio_hidden.extend(p.struct_tag("Location", "Vector", &f32s(&[400.0, 20.0, 30.0])));
            wio_hidden.extend(p.none());
            make_exp(&mut p, wio_cls, "WillowInteractiveObject_Hidden", level, wio_hidden);

            p.build()
        };

        let root = dir.0.join("run");
        let files: [(&str, &[u8]); 4] = [
            ("Core.upk", &core),
            ("Engine.upk", &engine),
            ("WillowGame.upk", &willow),
            ("LockerStateTest_P.upk", &level_bytes),
        ];
        let mut defs = DefStore::from_synthetic(
            &root,
            &files,
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .expect("synthetic DefStore");
        let mut space = ObjectSpace::new();
        let map = PackageName::parse("LockerStateTest_P").unwrap();
        let mut scene = Scene::load(&mut defs, &mut space, &SceneAssets::new(&root), &map)
            .expect("Scene::load");
        assert!(scene.interactive_component_states.is_empty());

        let added = scene
            .synthesize_interactive_object_definition_placements(&mut defs, &mut space)
            .expect("synthesize");
        assert_eq!(
            added, 6,
            "expected 3 active placements for Default + 3 for Opened (0 for Hidden)"
        );
        assert_eq!(scene.interactive_component_states.len(), 6);

        let owner_meshes = |owner_leaf: &str| -> Vec<String> {
            let mut out: Vec<String> = scene
                .placements
                .values()
                .filter(|p| p.path.contains(owner_leaf))
                .map(|p| p.mesh.rsplit('.').next().unwrap_or(&p.mesh).to_string())
                .collect();
            out.sort();
            out
        };
        assert_eq!(
            owner_meshes("WillowInteractiveObject_Default"),
            vec!["MeshBody", "MeshDoorClosed", "MeshInterior"]
        );
        assert_eq!(
            owner_meshes("WillowInteractiveObject_Opened"),
            vec!["MeshBody", "MeshDoorOpen", "MeshInterior"]
        );
        assert!(owner_meshes("WillowInteractiveObject_Hidden").is_empty());

        // Verify recorded BodyComposition metadata on Default instance.
        let state_for = |owner_leaf: &str, comp_leaf: &str| {
            let (&key, _) = scene
                .placements
                .iter()
                .find(|(_, p)| p.path.contains(owner_leaf) && p.path.ends_with(comp_leaf))
                .expect("synthesized placement");
            scene
                .interactive_component_states
                .get(&key)
                .expect("component state metadata")
        };

        let interior_state = state_for("WillowInteractiveObject_Default", ".Comp_Interior");
        assert!(interior_state.always_visible);
        assert_eq!(interior_state.body_composition_index, Some(7));
        assert!(interior_state.switch_conditions.is_empty());

        let body_state = state_for("WillowInteractiveObject_Default", ".Comp_Body");
        assert!(!body_state.always_visible);
        assert_eq!(body_state.body_composition_index, Some(2));
        assert_eq!(
            body_state.switch_conditions,
            vec![super::BodyCompositionSwitchCondition {
                switch_name: "Glow".to_string(),
                body_composition_index: 1,
                required_value: 0,
                initial_value: 0,
            }]
        );

        let opened_door_state = state_for("WillowInteractiveObject_Opened", ".Comp_DoorOpen");
        assert!(!opened_door_state.always_visible);
        assert_eq!(opened_door_state.body_composition_index, Some(6));
        assert_eq!(
            opened_door_state.switch_conditions,
            vec![super::BodyCompositionSwitchCondition {
                switch_name: "OpenState".to_string(),
                body_composition_index: 4,
                required_value: 1,
                initial_value: 1,
            }]
        );
    }

    #[test]
    fn synthesize_interactive_def_preserves_exact_subcomponent_transform_composition() {
        let dir = TempDir::new("iodef-subcomp-transform");
        let core = core_pkg();
        let engine = engine_pkg();

        let willow = {
            let mut d = Declarations::new(&["Object"]);
            let core_pkg = d.p.add_import("Core", "Package", 0, "Core");
            let obj_cls = d.p.add_import("Core", "Class", core_pkg, "Object");
            let eng_pkg = d.p.add_import("Core", "Package", 0, "Engine");
            let actor_cls = d.p.add_import("Core", "Class", eng_pkg, "Actor");
            let iodef = d.cls("InteractiveObjectDefinition", obj_cls);
            d.default_object(iodef, "InteractiveObjectDefinition");
            let wio = d.cls("WillowInteractiveObject", actor_cls);
            d.prop("Object", wio, "InteractiveObjectDefinition", iodef);
            d.default_object(wio, "WillowInteractiveObject");
            d.build()
        };

        let actor_loc = [100.0_f32, 200.0, 300.0];
        let actor_rot = super::Rotator {
            pitch: 0,
            yaw: 16384, // +90 deg: local +X -> world +Y, local +Y -> world -X
            roll: 0,
        };
        let actor_draw_scale = 1.5_f32;
        let actor_draw_scale3d = [1.0_f32, 1.0, 2.0];

        let comp_trans = [-12.5_f32, 4.0, 40.0];
        let comp_rot = super::Rotator {
            pitch: -4096,
            yaw: 8192,
            roll: -2048,
        };
        let comp_scale = 0.08_f32;
        let comp_scale3d = [1.0_f32, 1.25, 0.75];

        let rot_bytes = |r: super::Rotator| {
            let mut out = Vec::with_capacity(12);
            out.extend_from_slice(&r.pitch.to_le_bytes());
            out.extend_from_slice(&r.yaw.to_le_bytes());
            out.extend_from_slice(&r.roll.to_le_bytes());
            out
        };

        let level_bytes = {
            let mut p = PackageBuilder::new_empty();
            let core_imp = p.add_import("Core", "Package", 0, "Core");
            let eng_imp = p.add_import("Core", "Package", 0, "Engine");
            let wg_imp = p.add_import("Core", "Package", 0, "WillowGame");
            let pkg_cls = p.add_import("Core", "Class", core_imp, "Package");
            let world_cls = p.add_import("Core", "Class", eng_imp, "World");
            let level_cls = p.add_import("Core", "Class", eng_imp, "Level");
            let smc_cls = p.add_import("Core", "Class", eng_imp, "StaticMeshComponent");
            let sm_cls = p.add_import("Core", "Class", eng_imp, "StaticMesh");
            let mat_cls = p.add_import("Core", "Class", eng_imp, "Material");
            let wio_cls = p.add_import("Core", "Class", wg_imp, "WillowInteractiveObject");
            let iodef_cls = p.add_import("Core", "Class", wg_imp, "InteractiveObjectDefinition");

            let make_exp = |p: &mut PackageBuilder, cls: i32, name: &str, outer: i32, data: Vec<u8>| {
                let mut e = Export::new(cls, name, data);
                e.outer = outer;
                p.add_export_with(e)
            };
            let empty_obj = |p: &mut PackageBuilder| {
                let mut b = vec![0u8; 4];
                b.extend(p.none());
                b
            };

            let world_data = empty_obj(&mut p);
            let world = make_exp(&mut p, world_cls, "TheWorld", 0, world_data);
            let level_data = empty_obj(&mut p);
            let level = make_exp(&mut p, level_cls, "PersistentLevel", world, level_data);

            let group_data = empty_obj(&mut p);
            let group = make_exp(&mut p, pkg_cls, "SynthTransformGroup", 0, group_data);
            let mat_data = empty_obj(&mut p);
            let mat = make_exp(&mut p, mat_cls, "SynthMat", group, mat_data);
            let mesh_data = synthetic_mesh_payload(&mut p, mat, 10.0, 0);
            let mesh = make_exp(&mut p, sm_cls, "MeshScaledProp", group, mesh_data);

            let iodef_data = empty_obj(&mut p);
            let iodef = make_exp(&mut p, iodef_cls, "SynthTransformDef", group, iodef_data);

            let mut comp_data = vec![0u8; 8];
            comp_data.extend(p.object_tag("StaticMesh", mesh));
            comp_data.extend(p.struct_tag("Translation", "Vector", &f32s(&comp_trans)));
            comp_data.extend(p.struct_tag("Rotation", "Rotator", &rot_bytes(comp_rot)));
            comp_data.extend(p.float_tag("Scale", comp_scale));
            comp_data.extend(p.struct_tag("Scale3D", "Vector", &f32s(&comp_scale3d)));
            comp_data.extend(p.none());
            make_exp(&mut p, smc_cls, "Comp_ScaledProp", iodef, comp_data);

            let mut wio_data = vec![0u8; 26];
            wio_data.extend(p.object_tag("InteractiveObjectDefinition", iodef));
            wio_data.extend(p.struct_tag("Location", "Vector", &f32s(&actor_loc)));
            wio_data.extend(p.struct_tag("Rotation", "Rotator", &rot_bytes(actor_rot)));
            wio_data.extend(p.float_tag("DrawScale", actor_draw_scale));
            wio_data.extend(p.struct_tag("DrawScale3D", "Vector", &f32s(&actor_draw_scale3d)));
            wio_data.extend(p.none());
            make_exp(&mut p, wio_cls, "WillowInteractiveObject_0", level, wio_data);

            p.build()
        };

        let root = dir.0.join("run");
        let files: [(&str, &[u8]); 4] = [
            ("Core.upk", &core),
            ("Engine.upk", &engine),
            ("WillowGame.upk", &willow),
            ("TransformTest_P.upk", &level_bytes),
        ];
        let mut defs = DefStore::from_synthetic(
            &root,
            &files,
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .expect("synthetic DefStore");
        let mut space = ObjectSpace::new();
        let map = PackageName::parse("TransformTest_P").unwrap();
        let mut scene = Scene::load(&mut defs, &mut space, &SceneAssets::new(&root), &map)
            .expect("Scene::load");
        let added = scene
            .synthesize_interactive_object_definition_placements(&mut defs, &mut space)
            .expect("synthesize");
        assert_eq!(added, 1);

        let placement = scene.placements.values().next().expect("placement");
        let super::Pose::Attached { actor, component } = placement.pose else {
            panic!("expected Pose::Attached");
        };
        assert_eq!(actor.location, actor_loc);
        assert_eq!(actor.rotation, actor_rot);
        assert_eq!(actor.draw_scale, actor_draw_scale);
        assert_eq!(actor.draw_scale3d, actor_draw_scale3d);
        assert_eq!(component.translation, comp_trans);
        assert_eq!(component.rotation, comp_rot);
        assert_eq!(component.scale, comp_scale);
        assert_eq!(component.scale3d, comp_scale3d);

        // Verify exact composed world transform via `crate::placement::component_to_world`.
        let c_pl = crate::placement::Placement::new(
            component.translation,
            component.rotation,
            component.scale,
            component.scale3d,
        );
        let a_pl = crate::placement::Placement::new(
            actor.location,
            actor.rotation,
            actor.draw_scale,
            actor.draw_scale3d,
        );
        let world = crate::placement::component_to_world(&c_pl, &a_pl).expect("valid world affine");
        // Yaw +90 deg maps local (+X, +Y, +Z) -> world (+Y, -X, +Z), scaled by (1.5, 1.5, 3.0):
        // world_origin = (100 - 4*1.5, 200 + (-12.5)*1.5, 300 + 40*3.0) = (94.0, 181.25, 420.0).
        let expected_origin = [94.0_f64, 181.25, 420.0];
        for axis in 0..3 {
            assert!(
                (world.translation[axis] - expected_origin[axis]).abs() < 1e-4,
                "axis {axis}: got {}, expected {}",
                world.translation[axis],
                expected_origin[axis]
            );
        }
        let cs = f64::from(comp_scale);
        let ds = f64::from(actor_draw_scale);
        let expected_det = (cs * cs * cs)
            * f64::from(comp_scale3d[0])
            * f64::from(comp_scale3d[1])
            * f64::from(comp_scale3d[2])
            * (ds * ds * ds)
            * f64::from(actor_draw_scale3d[0])
            * f64::from(actor_draw_scale3d[1])
            * f64::from(actor_draw_scale3d[2]);
        assert!(
            (world.determinant() - expected_det).abs() < 1e-6,
            "det={} expected={}",
            world.determinant(),
            expected_det
        );
    }

    #[test]
    #[ignore = "requires local Borderlands 2 installation"]
    fn real_install_glacial_synthesizes_cabinet_button_bank_and_stash() {
        let root = std::env::var_os("OPENWILLOW_BL2")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"));
        let cooked = ow_core::install::cooked_or_join(&root).expect("BL2 CookedPCConsole");
        let mut defs = DefStore::open(
            cooked.clone(),
            ow_defs::identity::IdentityPolicy::FirstInScanOrder,
            ow_core::ParityMode::Off,
        )
        .expect("DefStore");
        let mut space = ObjectSpace::new();
        let assets = SceneAssets::new(&cooked);
        let map = PackageName::parse("Glacial_P").expect("map name");
        let mut scene = Scene::load(&mut defs, &mut space, &assets, &map).expect("Scene::load");
        let before = scene.placements.len();
        let added = scene
            .synthesize_interactive_object_definition_placements(&mut defs, &mut space)
            .expect("synthesize");
        eprintln!("Synthesized {added} InteractiveObjectDefinition placements (total {} -> {})", before, scene.placements.len());
        let mut synthesized: Vec<(String, String)> = Vec::new();
        for (k, p) in scene.placements.iter() {
            if k.export < 0 {
                eprintln!("  [{}:{}] {} -> {}", k.level, k.export, p.path, p.mesh);
                synthesized.push((p.path.clone(), p.mesh.clone()));
            }
        }
        assert!(added >= 6, "expected cabinet, doors, button, bank; got {added}");
        assert!(synthesized.iter().any(|(_, m)| m.contains("MedicalCabinet_02")));
        assert!(synthesized.iter().any(|(_, m)| m.contains("MedicalCabinetDoorL_03")));
        assert!(synthesized.iter().any(|(_, m)| m.contains("MedicalCabinetDoorR_03")));
        assert!(synthesized.iter().any(|(_, m)| m.contains("Prop_Switches.Meshes.Button")));
        assert!(synthesized.iter().any(|(_, m)| m.contains("Prop_Bank.Meshes.Vault")));
        assert!(scene.placements.values().any(|p| p.mesh.contains("ClapStash")));
        let item1 = scene
            .interactive_object_socket("Ep1_WeaponLocker", "Item1")
            .expect("Ep1_WeaponLocker Item1 socket");
        assert!(item1.world_location.iter().all(|c| c.is_finite()));
        assert!(item1.world_affine.is_finite());
        eprintln!(
            "Ep1_WeaponLocker sockets: {} (Item1 component={})",
            scene.interactive_object_sockets_for_definition("Ep1_WeaponLocker").len(),
            item1.component_name
        );
    }

    #[test]
    fn synthesize_interactive_object_sockets_resolves_world_transform_and_queries() {
        let dir = TempDir::new("synth-iodef-sockets");
        let core = core_pkg();
        let engine = engine_pkg();
        let willow = {
            let mut d = Declarations::new(&["Object"]);
            let core_pkg = d.p.add_import("Core", "Package", 0, "Core");
            let obj_cls = d.p.add_import("Core", "Class", core_pkg, "Object");
            let eng_pkg = d.p.add_import("Core", "Package", 0, "Engine");
            let actor_cls = d.p.add_import("Core", "Class", eng_pkg, "Actor");
            let iodef = d.cls("InteractiveObjectDefinition", obj_cls);
            d.default_object(iodef, "InteractiveObjectDefinition");
            let wio = d.cls("WillowInteractiveObject", actor_cls);
            d.prop("Object", wio, "InteractiveObjectDefinition", iodef);
            d.default_object(wio, "WillowInteractiveObject");
            d.build()
        };

        let actor_loc = [500.0_f32, -200.0, 100.0];
        let actor_rot = super::Rotator::new(0, 16384, 0); // +90 deg yaw: local (+X, +Y, +Z) -> world (+Y, -X, +Z)
        let sock_trans = [10.0_f32, 20.0, 30.0];
        let sock_rot = super::Rotator::new(4096, -2048, 0);

        let rot_bytes = |r: super::Rotator| {
            let mut out = Vec::with_capacity(12);
            out.extend_from_slice(&r.pitch.to_le_bytes());
            out.extend_from_slice(&r.yaw.to_le_bytes());
            out.extend_from_slice(&r.roll.to_le_bytes());
            out
        };

        let level_bytes = {
            let mut p = PackageBuilder::new_empty();
            let core_imp = p.add_import("Core", "Package", 0, "Core");
            let eng_imp = p.add_import("Core", "Package", 0, "Engine");
            let wg_imp = p.add_import("Core", "Package", 0, "WillowGame");
            let pkg_cls = p.add_import("Core", "Class", core_imp, "Package");
            let world_cls = p.add_import("Core", "Class", eng_imp, "World");
            let level_cls = p.add_import("Core", "Class", eng_imp, "Level");
            let sock_cls = p.add_import("Core", "Class", eng_imp, "SocketComponent");
            let wio_cls = p.add_import("Core", "Class", wg_imp, "WillowInteractiveObject");
            let iodef_cls = p.add_import("Core", "Class", wg_imp, "InteractiveObjectDefinition");

            let make_exp = |p: &mut PackageBuilder, cls: i32, name: &str, outer: i32, data: Vec<u8>| {
                let mut e = Export::new(cls, name, data);
                e.outer = outer;
                p.add_export_with(e)
            };
            let empty_obj = |p: &mut PackageBuilder| {
                let mut b = vec![0u8; 4];
                b.extend(p.none());
                b
            };

            let world_data = empty_obj(&mut p);
            let world = make_exp(&mut p, world_cls, "TheWorld", 0, world_data);
            let level_data = empty_obj(&mut p);
            let level = make_exp(&mut p, level_cls, "PersistentLevel", world, level_data);
            let group_data = empty_obj(&mut p);
            let group = make_exp(&mut p, pkg_cls, "SynthLockerGroup", 0, group_data);
            let iodef_data = empty_obj(&mut p);
            let iodef = make_exp(&mut p, iodef_cls, "SynthWeaponLocker", group, iodef_data);

            // Named SocketComponent_0 -> "Item1"
            let mut s1 = vec![0u8; 8];
            s1.extend(p.name_tag("SocketName", "Item1"));
            s1.extend(p.struct_tag("Translation", "Vector", &f32s(&sock_trans)));
            s1.extend(p.struct_tag("Rotation", "Rotator", &rot_bytes(sock_rot)));
            s1.extend(p.none());
            make_exp(&mut p, sock_cls, "SocketComponent_0", iodef, s1);

            // Unnamed SocketComponent_1 ("None") must be skipped.
            let mut s_none = vec![0u8; 8];
            s_none.extend(p.name_tag("SocketName", "None"));
            s_none.extend(p.none());
            make_exp(&mut p, sock_cls, "SocketComponent_1", iodef, s_none);

            let mut wio_data = vec![0u8; 26];
            wio_data.extend(p.object_tag("InteractiveObjectDefinition", iodef));
            wio_data.extend(p.struct_tag("Location", "Vector", &f32s(&actor_loc)));
            wio_data.extend(p.struct_tag("Rotation", "Rotator", &rot_bytes(actor_rot)));
            wio_data.extend(p.none());
            make_exp(&mut p, wio_cls, "WillowInteractiveObject_0", level, wio_data);

            p.build()
        };

        let root = dir.0.join("run");
        let files: [(&str, &[u8]); 4] = [
            ("Core.upk", &core),
            ("Engine.upk", &engine),
            ("WillowGame.upk", &willow),
            ("SocketTest_P.upk", &level_bytes),
        ];
        let mut defs = DefStore::from_synthetic(
            &root,
            &files,
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .expect("synthetic DefStore");
        let mut space = ObjectSpace::new();
        let map = PackageName::parse("SocketTest_P").unwrap();
        let mut scene = Scene::load(&mut defs, &mut space, &SceneAssets::new(&root), &map)
            .expect("Scene::load");
        // Scene::load keeps interactive_object_sockets empty for digest determinism.
        assert!(scene.interactive_object_sockets.is_empty());

        let _ = scene
            .synthesize_interactive_object_definition_placements(&mut defs, &mut space)
            .expect("synthesize");
        assert_eq!(scene.interactive_object_sockets.len(), 1);
        let sock = scene
            .interactive_object_socket("synthweaponlocker", "item1")
            .expect("found Item1 socket");
        assert_eq!(sock.component_name, "SocketComponent_0");
        assert_eq!(sock.socket_name, "Item1");
        // Actor yaw +90 deg maps local (10, 20, 30) -> world (-20, +10, +30) added to (500, -200, 100):
        let expected_loc = [480.0_f32, -190.0, 130.0];
        for axis in 0..3 {
            assert!(
                (sock.world_location[axis] - expected_loc[axis]).abs() < 1e-3,
                "axis {axis}: got {}, expected {}",
                sock.world_location[axis],
                expected_loc[axis]
            );
        }
        // Actor yaw +16384 + socket yaw -2048 -> +14336; socket pitch +4096 preserved.
        assert!((sock.world_rotation.pitch - 4096).abs() <= 2, "pitch={}", sock.world_rotation.pitch);
        assert!((sock.world_rotation.yaw - 14336).abs() <= 2, "yaw={}", sock.world_rotation.yaw);
        assert!(sock.world_rotation.roll.abs() <= 2, "roll={}", sock.world_rotation.roll);

        // Calling synthesize a second time must not duplicate socket entries.
        let _ = scene
            .synthesize_interactive_object_definition_placements(&mut defs, &mut space)
            .expect("synthesize repeat");
        assert_eq!(scene.interactive_object_sockets.len(), 1);
    }

    #[test]
    fn extract_named_actors_decals_skeletal_props_lighting_and_mesh_collision_flags_synthetic() {
        let dir = TempDir::new("w2-scene-extractors");
        let core = core_pkg();
        let engine = {
            let mut d = Declarations::new(&["Bool", "Float", "Struct", "Object", "Array", "Name"]);
            let core_imp = d.p.add_import("Core", "Package", 0, "Core");
            let object = d.p.add_import("Core", "Class", core_imp, "Object");
            let component = d.p.add_import("Core", "Class", core_imp, "Component");
            let vector = d.p.add_import("Core", "ScriptStruct", object, "Vector");
            let rotator = d.p.add_import("Core", "ScriptStruct", object, "Rotator");
            let one = f32s(&[1.0, 1.0, 1.0]);

            let actor = d.cls("Actor", object);
            d.prop("Struct", actor, "Location", vector);
            d.prop("Struct", actor, "Rotation", rotator);
            d.prop("Float", actor, "DrawScale", 0);
            d.prop("Struct", actor, "DrawScale3D", vector);
            d.prop("Bool", actor, "bHidden", 0);
            let mut cdo = ints(&[0]);
            cdo.extend(d.p.float_tag("DrawScale", 1.0));
            cdo.extend(d.p.struct_tag("DrawScale3D", "Vector", &one));
            cdo.extend_from_slice(&d.none);
            d.p.add_export(actor, "Default__Actor", cdo);

            let actor_component = d.cls("ActorComponent", component);
            d.default_object(actor_component, "ActorComponent");
            let primitive = d.cls("PrimitiveComponent", actor_component);
            for flag in DUPLICATE_FLAGS {
                d.prop("Bool", primitive, flag, 0);
            }
            d.prop("Struct", primitive, "Translation", vector);
            d.prop("Struct", primitive, "Rotation", rotator);
            d.prop("Float", primitive, "Scale", 0);
            d.prop("Struct", primitive, "Scale3D", vector);
            let mut cdo = ints(&[0]);
            cdo.extend(d.p.float_tag("Scale", 1.0));
            cdo.extend(d.p.struct_tag("Scale3D", "Vector", &one));
            cdo.extend_from_slice(&d.none);
            d.p.add_export(primitive, "Default__PrimitiveComponent", cdo);

            let mesh_component = d.cls("StaticMeshComponent", primitive);
            d.prop("Object", mesh_component, "StaticMesh", object);
            d.array_of(mesh_component, "Materials", "Object", object);
            d.default_object(mesh_component, "StaticMeshComponent");

            let streaming = d.cls("LevelStreaming", object);
            d.prop("Name", streaming, "PackageName", 0);
            d.default_object(streaming, "LevelStreaming");
            let kismet = d.cls("LevelStreamingKismet", streaming);
            d.default_object(kismet, "LevelStreamingKismet");
            for (name, super_ref) in [
                ("StaticMeshActor", actor),
                ("InterpActor", actor),
                ("DecalActor", actor),
                ("SkeletalMeshActor", actor),
                ("PlayerStart", actor),
                ("LightComponent", actor_component),
                ("CylinderComponent", primitive),
                ("DecalComponent", primitive),
                ("SkeletalMeshComponent", primitive),
                ("SkeletalMesh", object),
                ("Terrain", actor),
                ("Level", object),
                ("World", object),
            ] {
                let cls = d.cls(name, super_ref);
                d.default_object(cls, name);
            }
            let mat_if = d.cls("MaterialInterface", object);
            d.default_object(mat_if, "MaterialInterface");
            let mat = d.cls("Material", mat_if);
            d.array_of(mat, "Expressions", "Object", object);
            d.default_object(mat, "Material");
            let decal_mat = d.cls("DecalMaterial", mat);
            d.default_object(decal_mat, "DecalMaterial");
            let mat_inst = d.cls("MaterialInstance", mat_if);
            d.prop("Object", mat_inst, "Parent", mat_if);
            d.default_object(mat_inst, "MaterialInstance");
            d.build()
        };
        let willow = {
            let mut d = Declarations::new(&["Object"]);
            let eng_pkg = d.p.add_import("Core", "Package", 0, "Engine");
            let actor_cls = d.p.add_import("Core", "Class", eng_pkg, "Actor");
            for name in ["WillowWaypoint", "WillowPopulationPoint"] {
                let cls = d.cls(name, actor_cls);
                d.default_object(cls, name);
            }
            d.build()
        };

        let guid_bytes = |g: [i32; 4]| -> Vec<u8> {
            g.iter().flat_map(|v| v.to_le_bytes()).collect()
        };
        let rot_bytes = |r: super::Rotator| -> Vec<u8> {
            [r.pitch, r.yaw, r.roll]
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect()
        };

        let level_bytes = {
            let mut p = PackageBuilder::new_empty();
            let core_imp = p.add_import("Core", "Package", 0, "Core");
            let eng_imp = p.add_import("Core", "Package", 0, "Engine");
            let wg_imp = p.add_import("Core", "Package", 0, "WillowGame");
            let pkg_cls = p.add_import("Core", "Class", core_imp, "Package");
            let world_cls = p.add_import("Core", "Class", eng_imp, "World");
            let level_cls = p.add_import("Core", "Class", eng_imp, "Level");
            let sma_cls = p.add_import("Core", "Class", eng_imp, "StaticMeshActor");
            let smc_cls = p.add_import("Core", "Class", eng_imp, "StaticMeshComponent");
            let sm_cls = p.add_import("Core", "Class", eng_imp, "StaticMesh");
            let interp_cls = p.add_import("Core", "Class", eng_imp, "InterpActor");
            let decal_actor_cls = p.add_import("Core", "Class", eng_imp, "DecalActor");
            let decal_comp_cls = p.add_import("Core", "Class", eng_imp, "DecalComponent");
            let decal_mat_cls = p.add_import("Core", "Class", eng_imp, "DecalMaterial");
            let skel_actor_cls = p.add_import("Core", "Class", eng_imp, "SkeletalMeshActor");
            let skel_comp_cls = p.add_import("Core", "Class", eng_imp, "SkeletalMeshComponent");
            let skel_mesh_cls = p.add_import("Core", "Class", eng_imp, "SkeletalMesh");
            let cyl_cls = p.add_import("Core", "Class", eng_imp, "CylinderComponent");
            let mat_cls = p.add_import("Core", "Class", eng_imp, "Material");
            let wp_cls = p.add_import("Core", "Class", wg_imp, "WillowWaypoint");
            let pop_cls = p.add_import("Core", "Class", wg_imp, "WillowPopulationPoint");

            let make_exp = |p: &mut PackageBuilder, cls: i32, name: &str, outer: i32, data: Vec<u8>| {
                let mut e = Export::new(cls, name, data);
                e.outer = outer;
                p.add_export_with(e)
            };
            let empty_obj = |p: &mut PackageBuilder| {
                let mut b = vec![0u8; 4];
                b.extend(p.none());
                b
            };

            let w_data = empty_obj(&mut p);
            let world = make_exp(&mut p, world_cls, "TheWorld", 0, w_data);
            let l_data = empty_obj(&mut p);
            let level = make_exp(&mut p, level_cls, "PersistentLevel", world, l_data);
            let g_data = empty_obj(&mut p);
            let group = make_exp(&mut p, pkg_cls, "SynthAssets", 0, g_data);
            let mat_data = empty_obj(&mut p);
            let mat = make_exp(&mut p, mat_cls, "SynthMat", group, mat_data);
            let dmat_data = empty_obj(&mut p);
            let decal_mat = make_exp(&mut p, decal_mat_cls, "SynthDecalMat", group, dmat_data);
            let skel_data = empty_obj(&mut p);
            let skel_mesh = make_exp(&mut p, skel_mesh_cls, "SynthBannerCloth", group, skel_data);

            // 1. StaticMeshes with UseSimpleBoxCollision=false and bUseSimpleLineCollision=false.
            let mut sm_complex_data = synthetic_mesh_payload(&mut p, mat, 10.0, 0);
            // Prepend UseSimpleBoxCollision = false before the `None` terminator (offset 4).
            let mut sm_box_false = ints(&[0]);
            sm_box_false.extend(p.bool_tag("UseSimpleBoxCollision", false));
            sm_box_false.extend_from_slice(&sm_complex_data[4..]);
            let mesh_box_false = make_exp(&mut p, sm_cls, "MeshComplexBox", group, sm_box_false);

            let mut sm_line_false = ints(&[0]);
            sm_line_false.extend(p.bool_tag("bUseSimpleLineCollision", false));
            sm_line_false.extend_from_slice(&sm_complex_data[4..]);
            let mesh_line_false = make_exp(&mut p, sm_cls, "MeshComplexLine", group, sm_line_false);
            let _ = &mut sm_complex_data;

            // StaticMeshActor #1 with IrrelevantLights (2 GUIDs) + bAcceptsLights=false + bAcceptsDynamicLights=false.
            let mut sma1_data = vec![0u8; 26];
            sma1_data.extend(p.none());
            let sma1 = make_exp(&mut p, sma_cls, "StaticMeshActor_Lit", level, sma1_data);
            let mut irr_bytes = Vec::new();
            irr_bytes.extend(guid_bytes([11, 22, 33, 44]));
            irr_bytes.extend(guid_bytes([55, 66, 77, 88]));
            let mut smc1_data = vec![0u8; 8];
            smc1_data.extend(p.object_tag("StaticMesh", mesh_box_false));
            smc1_data.extend(p.array_tag("IrrelevantLights", 2, &irr_bytes));
            smc1_data.extend(p.bool_tag("bAcceptsLights", false));
            smc1_data.extend(p.bool_tag("bAcceptsDynamicLights", false));
            smc1_data.extend(p.none());
            make_exp(&mut p, smc_cls, "StaticMeshComponent_Lit", sma1, smc1_data);

            // StaticMeshActor #2 with default untagged lighting flags.
            let mut sma2_data = vec![0u8; 26];
            sma2_data.extend(p.none());
            let sma2 = make_exp(&mut p, sma_cls, "StaticMeshActor_Default", level, sma2_data);
            let mut smc2_data = vec![0u8; 8];
            smc2_data.extend(p.object_tag("StaticMesh", mesh_line_false));
            smc2_data.extend(p.none());
            make_exp(&mut p, smc_cls, "StaticMeshComponent_Default", sma2, smc2_data);

            // 2. Named WillowWaypoint with CylinderComponent + corrupt NaN WillowWaypoint (must be skipped).
            let mut wp_data = vec![0u8; 26];
            wp_data.extend(p.struct_tag("Location", "Vector", &f32s(&[120.0, 240.0, 36.0])));
            wp_data.extend(p.name_tag("Tag", "RangeMarker"));
            wp_data.extend(p.none());
            let wp = make_exp(&mut p, wp_cls, "WillowWaypoint_Synth9", level, wp_data);
            let mut cyl_data = vec![0u8; 8];
            cyl_data.extend(p.float_tag("CollisionRadius", 320.0));
            cyl_data.extend(p.float_tag("CollisionHeight", 140.0));
            cyl_data.extend(p.none());
            make_exp(&mut p, cyl_cls, "CylinderComponent_0", wp, cyl_data);

            let mut wp_nan = vec![0u8; 26];
            wp_nan.extend(p.struct_tag("Location", "Vector", &f32s(&[f32::NAN, 0.0, 0.0])));
            wp_nan.extend(p.none());
            make_exp(&mut p, wp_cls, "WillowWaypoint_Nan", level, wp_nan);

            // 3. WillowPopulationPoint and InterpActor.
            let mut pop_data = vec![0u8; 26];
            pop_data.extend(p.struct_tag("Location", "Vector", &f32s(&[400.0, -50.0, 20.0])));
            pop_data.extend(p.struct_tag("Rotation", "Rotator", &rot_bytes(super::Rotator::new(0, 16384, 0))));
            pop_data.extend(p.none());
            make_exp(&mut p, pop_cls, "WillowPopulationPoint_Synth40", level, pop_data);

            let mut interp_data = vec![0u8; 26];
            interp_data.extend(p.struct_tag("Location", "Vector", &f32s(&[500.0, 600.0, 70.0])));
            interp_data.extend(p.bool_tag("bHidden", true));
            interp_data.extend(p.none());
            make_exp(&mut p, interp_cls, "InterpActor_Synth13", level, interp_data);

            // 4. Valid DecalActor + corrupt negative-width DecalActor.
            let mut da_data = vec![0u8; 26];
            da_data.extend(p.struct_tag("Location", "Vector", &f32s(&[10.0, 20.0, 30.0])));
            da_data.extend(p.name_tag("Tag", "WallGraffiti"));
            da_data.extend(p.none());
            let da = make_exp(&mut p, decal_actor_cls, "DecalActor_Synth0", level, da_data);
            let mut dc_data = vec![0u8; 8];
            dc_data.extend(p.object_tag("DecalMaterial", decal_mat));
            dc_data.extend(p.float_tag("Width", 128.0));
            dc_data.extend(p.float_tag("Height", 64.0));
            dc_data.extend(p.float_tag("Thickness", 12.0));
            dc_data.extend(p.float_tag("FarPlane", 180.0));
            dc_data.extend(p.struct_tag("HitNormal", "Vector", &f32s(&[0.0, 1.0, 0.0])));
            dc_data.extend(p.none());
            make_exp(&mut p, decal_comp_cls, "DecalComponent_0", da, dc_data);

            let mut da_bad = vec![0u8; 26];
            da_bad.extend(p.struct_tag("Location", "Vector", &f32s(&[15.0, 25.0, 35.0])));
            da_bad.extend(p.none());
            let da_bad_exp = make_exp(&mut p, decal_actor_cls, "DecalActor_BadWidth", level, da_bad);
            let mut dc_bad = vec![0u8; 8];
            dc_bad.extend(p.float_tag("Width", -5.0));
            dc_bad.extend(p.none());
            make_exp(&mut p, decal_comp_cls, "DecalComponent_Bad", da_bad_exp, dc_bad);

            // 5. Cloth SkeletalMeshActor (Sanctuary_Px banner analogue).
            let mut sk_actor_data = vec![0u8; 26];
            sk_actor_data.extend(p.struct_tag("Location", "Vector", &f32s(&[100.0, 200.0, 300.0])));
            sk_actor_data.extend(p.struct_tag("Rotation", "Rotator", &rot_bytes(super::Rotator::new(0, 16384, 0))));
            sk_actor_data.extend(p.none());
            let sk_actor = make_exp(&mut p, skel_actor_cls, "SkeletalMeshActor_Banner0", level, sk_actor_data);
            let mut sk_comp_data = vec![0u8; 8];
            sk_comp_data.extend(p.object_tag("SkeletalMesh", skel_mesh));
            sk_comp_data.extend(p.array_tag("Materials", 1, &mat.to_le_bytes()));
            sk_comp_data.extend(p.struct_tag("Translation", "Vector", &f32s(&[10.0, 0.0, 5.0])));
            sk_comp_data.extend(p.bool_tag("bEnableClothSimulation", true));
            sk_comp_data.extend(p.none());
            make_exp(&mut p, skel_comp_cls, "SkeletalMeshComponent_0", sk_actor, sk_comp_data);

            p.build()
        };

        let root = dir.0.join("run");
        let files: [(&str, &[u8]); 4] = [
            ("Core.upk", &core),
            ("Engine.upk", &engine),
            ("WillowGame.upk", &willow),
            ("ExtractorTest_P.upk", &level_bytes),
        ];
        let mut defs = DefStore::from_synthetic(
            &root,
            &files,
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .expect("synthetic DefStore");
        let mut space = ObjectSpace::new();
        let map = PackageName::parse("ExtractorTest_P").unwrap();
        let scene = Scene::load(&mut defs, &mut space, &SceneAssets::new(&root), &map)
            .expect("Scene::load");

        // 1. StaticMeshCollisionFlags
        let box_flags = scene
            .mesh_collision_flags(&defs, "SynthAssets.MeshComplexBox")
            .expect("box flags");
        assert_eq!(box_flags.use_simple_box_collision, Some(false));
        assert!(box_flags.requires_per_poly_collision());
        let line_flags = scene
            .mesh_collision_flags(&defs, "SynthAssets.MeshComplexLine")
            .expect("line flags");
        assert_eq!(line_flags.use_simple_line_collision, Some(false));
        assert!(line_flags.requires_per_poly_collision());

        // 2. Named actors (NaN waypoint must be rejected).
        let named = scene.extract_named_actors(&defs);
        assert!(named.iter().all(|a| a.name != "WillowWaypoint_Nan"));
        let wp = scene
            .find_named_actor(&defs, "willowwaypoint_synth9")
            .expect("waypoint");
        assert_eq!(wp.kind, super::NamedActorKind::WillowWaypoint);
        assert_eq!(wp.pose.location, [120.0, 240.0, 36.0]);
        assert_eq!(wp.tag.as_deref(), Some("RangeMarker"));
        assert_eq!(wp.collision_radius, Some(320.0));
        assert_eq!(wp.collision_height, Some(140.0));

        let pop = scene
            .find_named_actor(&defs, "ExtractorTest_P:WillowPopulationPoint_Synth40")
            .expect("pop point");
        assert_eq!(pop.kind, super::NamedActorKind::WillowPopulationPoint);
        assert_eq!(pop.pose.location, [400.0, -50.0, 20.0]);
        assert_eq!(pop.pose.rotation.yaw, 16384);

        let interp = scene
            .find_named_actor(&defs, "TheWorld.PersistentLevel.InterpActor_Synth13")
            .expect("interp actor");
        assert_eq!(interp.kind, super::NamedActorKind::InterpActor);
        assert!(interp.hidden);

        // 3. Decals (negative-width decal rejected).
        let decals = scene.extract_decals(&defs);
        assert_eq!(decals.len(), 1);
        assert_eq!(decals[0].material.as_deref(), Some("SynthAssets.SynthDecalMat"));
        assert_eq!(decals[0].width, 128.0);
        assert_eq!(decals[0].height, 64.0);
        assert_eq!(decals[0].thickness, 12.0);
        assert_eq!(decals[0].far_plane, 180.0);
        assert_eq!(decals[0].hit_normal, Some([0.0, 1.0, 0.0]));
        assert_eq!(decals[0].tag.as_deref(), Some("WallGraffiti"));

        // 4. SkeletalMeshActor (cloth banner prop).
        let skels = scene.extract_skeletal_actors(&defs);
        assert_eq!(skels.len(), 1);
        assert_eq!(skels[0].skeletal_mesh, "SynthAssets.SynthBannerCloth");
        assert!(skels[0].mesh_holder.is_some());
        assert!(skels[0].is_cloth);
        assert_eq!(skels[0].materials, vec![Some("SynthAssets.SynthMat".to_string())]);
        // Yaw +90 deg maps local (+10, 0, +5) -> world (0, +10, +5) + (100, 200, 300) = (100, 210, 305).
        assert!((skels[0].world_affine.translation[0] - 100.0).abs() < 1e-4);
        assert!((skels[0].world_affine.translation[1] - 210.0).abs() < 1e-4);
        assert!((skels[0].world_affine.translation[2] - 305.0).abs() < 1e-4);

        // 5. Placement lighting metadata (IrrelevantLights + bAcceptsLights + bAcceptsDynamicLights).
        let lighting = scene.extract_placement_lighting(&defs);
        assert_eq!(lighting.len(), 2);
        let (&lit_key, _) = scene
            .placements
            .iter()
            .find(|(_, p)| p.path.ends_with("StaticMeshComponent_Lit"))
            .expect("lit placement");
        let lit_meta = scene.placement_lighting(&defs, lit_key).expect("lit meta");
        assert_eq!(lit_meta.irrelevant_lights, vec![[11, 22, 33, 44], [55, 66, 77, 88]]);
        assert!(lit_meta.has_irrelevant_lights());
        assert!(lit_meta.is_light_irrelevant([11, 22, 33, 44]));
        assert!(!lit_meta.accepts_lights);
        assert!(!lit_meta.accepts_dynamic_lights);
        assert!(lit_meta.accepts_lights_tagged);
        assert!(lit_meta.accepts_dynamic_lights_tagged);
        assert!(lit_meta.is_sun_occluded(Some([55, 66, 77, 88])));

        let (&def_key, _) = scene
            .placements
            .iter()
            .find(|(_, p)| p.path.ends_with("StaticMeshComponent_Default"))
            .expect("default placement");
        let def_meta = lighting.get(&def_key).expect("default meta");
        assert!(!def_meta.has_irrelevant_lights());
        assert!(def_meta.accepts_lights);
        assert!(def_meta.accepts_dynamic_lights);
        assert!(!def_meta.accepts_lights_tagged);
        assert!(!def_meta.accepts_dynamic_lights_tagged);
        assert!(!def_meta.is_sun_occluded(Some([11, 22, 33, 44])));
    }

    #[test]
    #[ignore = "requires local Borderlands 2 installation"]
    fn real_install_sanctuary_and_southern_shelf_anchors_decals_banners_and_lighting() {
        let root = std::env::var_os("OPENWILLOW_BL2")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"));
        let cooked = ow_core::install::cooked_or_join(&root).expect("BL2 CookedPCConsole");

        // 1. Sanctuary_P: firing range anchors, decals, Sanctuary_Px cloth banners, lighting metadata.
        {
            let mut defs = DefStore::open(
                cooked.clone(),
                IdentityPolicy::FirstInScanOrder,
                ParityMode::Off,
            )
            .expect("DefStore");
            let mut space = ObjectSpace::new();
            let assets = SceneAssets::new(&cooked);
            let map = PackageName::parse("Sanctuary_P").expect("map name");
            let scene = Scene::load(&mut defs, &mut space, &assets, &map).expect("Scene::load");

            for anchor_name in [
                "WillowWaypoint_9",
                "WillowPopulationPoint_40",
                "InterpActor_13",
                "InterpActor_4",
            ] {
                let anchor = scene
                    .find_named_actor(&defs, anchor_name)
                    .unwrap_or_else(|| panic!("Sanctuary_P missing {anchor_name}"));
                assert!(anchor.pose.location.iter().all(|c| c.is_finite()));
            }
            let wp9 = scene.find_named_actor(&defs, "WillowWaypoint_9").unwrap();
            assert!(wp9.collision_radius.is_some_and(|r| r > 0.0));
            assert!(wp9.collision_height.is_some_and(|h| h > 0.0));

            let decals = scene.extract_decals(&defs);
            assert!(decals.len() >= 200, "expected >= 200 Sanctuary decals, got {}", decals.len());

            let skels = scene.extract_skeletal_actors(&defs);
            let px_banners: Vec<_> = skels
                .iter()
                .filter(|s| s.level.eq_ignore_ascii_case("Sanctuary_Px"))
                .collect();
            assert!(
                px_banners.len() >= 20,
                "expected >= 20 Sanctuary_Px skeletal banners, got {}",
                px_banners.len()
            );

            let lighting = scene.extract_placement_lighting(&defs);
            let with_irr = lighting.values().filter(|m| m.has_irrelevant_lights()).count();
            let no_lights = lighting.values().filter(|m| !m.accepts_lights).count();
            let no_dyn = lighting.values().filter(|m| !m.accepts_dynamic_lights).count();
            eprintln!(
                "Sanctuary_P: decals={} skel_actors={} px_banners={} lighting_total={} with_irrelevant_lights={} accepts_lights_false={} accepts_dyn_false={}",
                decals.len(),
                skels.len(),
                px_banners.len(),
                lighting.len(),
                with_irr,
                no_lights,
                no_dyn,
            );
            assert!(with_irr > 0, "expected Sanctuary_P SMCs with IrrelevantLights");
        }

        // 2. SouthernShelf_P: complex StaticMeshes + IrrelevantLights census.
        {
            let mut defs = DefStore::open(
                cooked.clone(),
                IdentityPolicy::FirstInScanOrder,
                ParityMode::Off,
            )
            .expect("DefStore");
            let mut space = ObjectSpace::new();
            let assets = SceneAssets::new(&cooked);
            let map = PackageName::parse("SouthernShelf_P").expect("map name");
            let scene = Scene::load(&mut defs, &mut space, &assets, &map).expect("Scene::load");

            let complex_box = scene
                .meshes
                .keys()
                .filter(|m| {
                    scene
                        .mesh_collision_flags(&defs, m)
                        .is_some_and(|f| f.use_simple_box_collision == Some(false))
                })
                .count();
            let complex_any = scene
                .meshes
                .keys()
                .filter(|m| {
                    scene
                        .mesh_collision_flags(&defs, m)
                        .is_some_and(super::StaticMeshCollisionFlags::requires_per_poly_collision)
                })
                .count();
            let lighting = scene.extract_placement_lighting(&defs);
            let with_irr = lighting.values().filter(|m| m.has_irrelevant_lights()).count();
            eprintln!(
                "SouthernShelf_P: placements={} meshes={} complex_box={} complex_any={} lighting_total={} with_irrelevant_lights={}",
                scene.placements.len(),
                scene.meshes.len(),
                complex_box,
                complex_any,
                lighting.len(),
                with_irr,
            );
            assert!(
                complex_box >= 40,
                "expected >= 40 SouthernShelf_P StaticMeshes with UseSimpleBoxCollision=false, got {complex_box}"
            );
            assert!(
                with_irr >= 1000,
                "expected >= 1000 SouthernShelf_P SMCs with IrrelevantLights, got {with_irr}"
            );
        }
    }
}

/// Reads cooked collision-mode flags (`UseSimpleBoxCollision`, `UseSimpleLineCollision`,
/// `UseSimpleRigidBodyCollision`, accepting both bare and `b`-prefixed UE3 names) from an
/// `Engine.StaticMesh` export's tagged properties.
pub fn read_static_mesh_collision_flags(
    package: &Package,
    export: i32,
) -> Option<StaticMeshCollisionFlags> {
    let tagged = props::read_tagged(
        package,
        export,
        PropertyPrefix::Ordinary.bytes(),
        &NoArrayTypes,
    )
    .ok()?;
    let mut flags = StaticMeshCollisionFlags::default();
    for entry in &tagged.entries {
        let PropValue::Bool(v) = entry.value else {
            continue;
        };
        if entry.name.eq_ignore_ascii_case("UseSimpleBoxCollision")
            || entry.name.eq_ignore_ascii_case("bUseSimpleBoxCollision")
        {
            flags.use_simple_box_collision = Some(v);
        } else if entry.name.eq_ignore_ascii_case("UseSimpleLineCollision")
            || entry.name.eq_ignore_ascii_case("bUseSimpleLineCollision")
        {
            flags.use_simple_line_collision = Some(v);
        } else if entry.name.eq_ignore_ascii_case("UseSimpleRigidBodyCollision")
            || entry.name.eq_ignore_ascii_case("bUseSimpleRigidBodyCollision")
        {
            flags.use_simple_rigid_body_collision = Some(v);
        }
    }
    Some(flags)
}

/// Reads cooked lighting metadata (`IrrelevantLights`, `bAcceptsLights`, `bAcceptsDynamicLights`)
/// from a `StaticMeshComponent` (or `PrimitiveComponent`) export's tagged properties.
pub fn read_component_lighting_metadata(
    package: &Package,
    export: i32,
) -> Option<PlacementLightingMetadata> {
    let tagged = props::read_tagged(
        package,
        export,
        PropertyPrefix::Component.bytes(),
        &IrrelevantLightsTyper,
    )
    .ok()?;
    let mut meta = PlacementLightingMetadata::default();
    for entry in &tagged.entries {
        if entry.name.eq_ignore_ascii_case("IrrelevantLights") {
            match &entry.value {
                PropValue::Array(items) => {
                    for item in items {
                        if let PropValue::Struct { fields, .. } = item
                            && let (Some(a), Some(b), Some(c), Some(d)) = (
                                io_prop_int(fields, "A"),
                                io_prop_int(fields, "B"),
                                io_prop_int(fields, "C"),
                                io_prop_int(fields, "D"),
                            )
                        {
                            meta.irrelevant_lights.push([a, b, c, d]);
                        }
                    }
                }
                PropValue::Raw(bytes) if bytes.len() % 16 == 0 => {
                    for chunk in bytes.chunks_exact(16) {
                        let a = i32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                        let b = i32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]);
                        let c = i32::from_le_bytes([chunk[8], chunk[9], chunk[10], chunk[11]]);
                        let d = i32::from_le_bytes([chunk[12], chunk[13], chunk[14], chunk[15]]);
                        meta.irrelevant_lights.push([a, b, c, d]);
                    }
                }
                _ => {}
            }
        } else if entry.name.eq_ignore_ascii_case("bAcceptsLights")
            && let PropValue::Bool(v) = entry.value
        {
            meta.accepts_lights = v;
            meta.accepts_lights_tagged = true;
        } else if entry.name.eq_ignore_ascii_case("bAcceptsDynamicLights")
            && let PropValue::Bool(v) = entry.value
        {
            meta.accepts_dynamic_lights = v;
            meta.accepts_dynamic_lights_tagged = true;
        }
    }
    Some(meta)
}

struct IrrelevantLightsTyper;

impl props::ArrayTyper for IrrelevantLightsTyper {
    fn element(&self, scope: &props::ArrayScope<'_>, property: &str) -> Option<props::ElementType> {
        if scope.path.is_empty() && property.eq_ignore_ascii_case("IrrelevantLights") {
            Some(props::ElementType::Struct("Guid".to_string()))
        } else {
            None
        }
    }
}

struct MaterialsOnlyTyper;

impl props::ArrayTyper for MaterialsOnlyTyper {
    fn element(
        &self,
        _scope: &props::ArrayScope<'_>,
        property: &str,
    ) -> Option<props::ElementType> {
        if property.eq_ignore_ascii_case("Materials") {
            Some(props::ElementType::Object)
        } else {
            None
        }
    }
}

fn classify_named_actor(class_short: &str) -> Option<NamedActorKind> {
    if class_short.eq_ignore_ascii_case("WillowWaypoint") {
        Some(NamedActorKind::WillowWaypoint)
    } else if class_short.eq_ignore_ascii_case("WillowPopulationPoint")
        || class_short.eq_ignore_ascii_case("PopulationPoint")
    {
        Some(NamedActorKind::WillowPopulationPoint)
    } else if class_short.eq_ignore_ascii_case("InterpActor") {
        Some(NamedActorKind::InterpActor)
    } else if class_short.eq_ignore_ascii_case("DecalActor") {
        Some(NamedActorKind::DecalActor)
    } else {
        None
    }
}

fn is_default_object_path(path: &str) -> bool {
    path.split('.').any(|seg| {
        seg.as_bytes().len() >= 9 && seg.as_bytes()[..9].eq_ignore_ascii_case(b"Default__")
    })
}

fn read_placed_actor_tags(package: &Package, export: i32) -> Option<Vec<props::PropEntry>> {
    for prefix in [PropertyPrefix::PlacedActor, PropertyPrefix::Ordinary] {
        if let Ok(stream) = props::read_tagged(package, export, prefix.bytes(), &NoArrayTypes) {
            return Some(stream.entries);
        }
    }
    None
}

fn strict_prop_float(entries: &[props::PropEntry], name: &str, default: f32) -> Option<f32> {
    let mut found = None;
    for e in entries {
        if e.name.eq_ignore_ascii_case(name) {
            let PropValue::Float(v) = e.value else {
                return None;
            };
            if !v.is_finite() {
                return None;
            }
            found = Some(v);
            break;
        }
    }
    Some(found.unwrap_or(default))
}

fn strict_prop_nonneg_float(
    entries: &[props::PropEntry],
    name: &str,
    default: f32,
) -> Option<f32> {
    let v = strict_prop_float(entries, name, default)?;
    (v >= 0.0).then_some(v)
}

fn strict_prop_opt_vec3(entries: &[props::PropEntry], name: &str) -> Result<Option<[f32; 3]>, ()> {
    for e in entries {
        if e.name.eq_ignore_ascii_case(name) {
            let PropValue::Struct { fields, .. } = &e.value else {
                return Err(());
            };
            let x = strict_prop_float(fields, "X", 0.0).ok_or(())?;
            let y = strict_prop_float(fields, "Y", 0.0).ok_or(())?;
            let z = strict_prop_float(fields, "Z", 0.0).ok_or(())?;
            return Ok(Some([x, y, z]));
        }
    }
    Ok(None)
}

fn read_actor_pose_strict(entries: &[props::PropEntry]) -> Option<ActorPose> {
    let location = strict_prop_opt_vec3(entries, "Location").ok()?.unwrap_or([0.0; 3]);
    let rotation = io_prop_rotator(entries, "Rotation").unwrap_or_default();
    let draw_scale = strict_prop_float(entries, "DrawScale", 1.0)?;
    let draw_scale3d = strict_prop_opt_vec3(entries, "DrawScale3D")
        .ok()?
        .unwrap_or([1.0; 3]);
    Some(ActorPose {
        location,
        rotation,
        draw_scale,
        draw_scale3d,
    })
}

fn read_component_pose_strict(entries: &[props::PropEntry]) -> Option<ComponentPose> {
    let translation = strict_prop_opt_vec3(entries, "Translation")
        .ok()?
        .unwrap_or([0.0; 3]);
    let rotation = io_prop_rotator(entries, "Rotation").unwrap_or_default();
    let scale = strict_prop_float(entries, "Scale", 1.0)?;
    let scale3d = strict_prop_opt_vec3(entries, "Scale3D")
        .ok()?
        .unwrap_or([1.0; 3]);
    Some(ComponentPose {
        translation,
        rotation,
        scale,
        scale3d,
    })
}

fn read_cylinder_dimensions(package: &Package, export: i32) -> Option<(Option<f32>, Option<f32>)> {
    let entry = package.object(export).ok()?;
    if entry.class == 0 {
        return None;
    }
    let cls = package.path_of(entry.class).ok()?;
    if !cls
        .rsplit('.')
        .next()
        .is_some_and(|c| c.eq_ignore_ascii_case("CylinderComponent"))
    {
        return None;
    }
    let stream = props::read_tagged(
        package,
        export,
        PropertyPrefix::Component.bytes(),
        &NoArrayTypes,
    )
    .ok()?;
    let read_opt_nonneg = |name: &str| -> Option<f32> {
        stream.entries.iter().find_map(|e| {
            if e.name.eq_ignore_ascii_case(name)
                && let PropValue::Float(v) = e.value
                && v.is_finite()
                && v >= 0.0
            {
                Some(v)
            } else {
                None
            }
        })
    };
    Some((
        read_opt_nonneg("CollisionRadius"),
        read_opt_nonneg("CollisionHeight"),
    ))
}

fn io_prop_bool(entries: &[ow_package::props::PropEntry], name: &str) -> Option<bool> {
    entries.iter().find_map(|e| {
        if e.name.eq_ignore_ascii_case(name)
            && let PropValue::Bool(v) = e.value
        {
            Some(v)
        } else {
            None
        }
    })
}

fn io_prop_object(entries: &[ow_package::props::PropEntry], name: &str) -> Option<i32> {
    entries.iter().find_map(|e| {
        if e.name.eq_ignore_ascii_case(name)
            && let PropValue::Object(v) = e.value
        {
            Some(v)
        } else {
            None
        }
    })
}

fn io_prop_object_array(entries: &[ow_package::props::PropEntry], name: &str) -> Vec<i32> {
    entries
        .iter()
        .find_map(|e| {
            if e.name.eq_ignore_ascii_case(name)
                && let PropValue::Array(items) = &e.value
            {
                Some(
                    items
                        .iter()
                        .map(|v| match v {
                            PropValue::Object(r) => *r,
                            _ => 0,
                        })
                        .collect(),
                )
            } else {
                None
            }
        })
        .unwrap_or_default()
}

fn io_prop_float(entries: &[ow_package::props::PropEntry], name: &str) -> Option<f32> {
    entries.iter().find_map(|e| {
        if e.name.eq_ignore_ascii_case(name)
            && let PropValue::Float(v) = e.value
            && v.is_finite()
        {
            Some(v)
        } else {
            None
        }
    })
}

fn io_prop_int(entries: &[ow_package::props::PropEntry], name: &str) -> Option<i32> {
    entries.iter().find_map(|e| {
        if e.name.eq_ignore_ascii_case(name)
            && let PropValue::Int(v) = e.value
        {
            Some(v)
        } else {
            None
        }
    })
}

fn io_prop_vec3(entries: &[ow_package::props::PropEntry], name: &str) -> Option<[f32; 3]> {
    entries.iter().find_map(|e| {
        if e.name.eq_ignore_ascii_case(name)
            && let PropValue::Struct { fields, .. } = &e.value
        {
            let x = io_prop_float(fields, "X")?;
            let y = io_prop_float(fields, "Y")?;
            let z = io_prop_float(fields, "Z")?;
            Some([x, y, z])
        } else {
            None
        }
    })
}

fn io_prop_rotator(entries: &[ow_package::props::PropEntry], name: &str) -> Option<Rotator> {
    entries.iter().find_map(|e| {
        if e.name.eq_ignore_ascii_case(name)
            && let PropValue::Struct { fields, .. } = &e.value
        {
            let pitch = io_prop_int(fields, "Pitch")?;
            let yaw = io_prop_int(fields, "Yaw")?;
            let roll = io_prop_int(fields, "Roll")?;
            Some(Rotator { pitch, yaw, roll })
        } else {
            None
        }
    })
}

fn io_prop_struct<'a>(
    entries: &'a [ow_package::props::PropEntry],
    name: &str,
) -> Option<&'a [ow_package::props::PropEntry]> {
    entries.iter().find_map(|e| {
        if e.name.eq_ignore_ascii_case(name)
            && let PropValue::Struct { fields, .. } = &e.value
        {
            Some(fields.as_slice())
        } else {
            None
        }
    })
}

fn io_prop_array<'a>(
    entries: &'a [ow_package::props::PropEntry],
    name: &str,
) -> Option<&'a [PropValue]> {
    entries.iter().find_map(|e| {
        if e.name.eq_ignore_ascii_case(name)
            && let PropValue::Array(items) = &e.value
        {
            Some(items.as_slice())
        } else {
            None
        }
    })
}

fn io_prop_name<'a>(entries: &'a [ow_package::props::PropEntry], name: &str) -> Option<&'a str> {
    entries.iter().find_map(|e| {
        if e.name.eq_ignore_ascii_case(name)
            && let PropValue::Name(v) = &e.value
        {
            Some(v.as_str())
        } else {
            None
        }
    })
}

fn io_prop_name_or_str<'a>(
    entries: &'a [ow_package::props::PropEntry],
    name: &str,
) -> Option<&'a str> {
    entries.iter().find_map(|e| {
        if e.name.eq_ignore_ascii_case(name) {
            match &e.value {
                PropValue::Name(v) | PropValue::Str(v) => Some(v.as_str()),
                _ => None,
            }
        } else {
            None
        }
    })
}

/// Inverts [`crate::placement::rotator_axes`] on a non-mirroring UE3 [`crate::placement::Affine`]
/// to recover world-space `Rotator` angles in 65536-per-turn units (**UNVERIFIED** algebraic inverse).
fn affine_to_rotator(a: &crate::placement::Affine) -> Option<Rotator> {
    let norm_row = |r: [f64; 3]| -> Option<[f64; 3]> {
        let len = sqrt_f64(r[0] * r[0] + r[1] * r[1] + r[2] * r[2]);
        (len.is_finite() && len > 0.0).then(|| [r[0] / len, r[1] / len, r[2] / len])
    };
    let x = norm_row(a.rows[0])?;
    let y = norm_row(a.rows[1])?;
    let z = norm_row(a.rows[2])?;
    let det = x[0] * (y[1] * z[2] - y[2] * z[1]) - x[1] * (y[0] * z[2] - y[2] * z[0])
        + x[2] * (y[0] * z[1] - y[1] * z[0]);
    if !det.is_finite() || det <= 0.0 {
        return None;
    }
    let yaw = atan2_f64(x[1], x[0]);
    let pitch = atan2_f64(x[2], sqrt_f64(x[0] * x[0] + x[1] * x[1]));
    let (sy, cy) = (sin_f64(yaw), cos_f64(yaw));
    let free_right = [-sy, cy];
    let roll = atan2_f64(
        z[0] * free_right[0] + z[1] * free_right[1],
        y[0] * free_right[0] + y[1] * free_right[1],
    );
    let scale = crate::placement::HALF_TURN / std::f64::consts::PI;
    let to_units = |rad: f64| -> i32 {
        let u = (rad * scale).round();
        if u.is_finite() {
            crate::placement::normalize_axis(u as i32)
        } else {
            0
        }
    };
    Some(Rotator::new(to_units(pitch), to_units(yaw), to_units(roll)))
}

fn io_prop_byte_or_int(entries: &[ow_package::props::PropEntry], name: &str) -> Option<i32> {
    entries.iter().find_map(|e| {
        if e.name.eq_ignore_ascii_case(name) {
            match e.value {
                PropValue::Byte(v) => Some(i32::from(v)),
                PropValue::Int(v) => Some(v),
                _ => None,
            }
        } else {
            None
        }
    })
}

fn io_prop_is_idt_switch(entries: &[ow_package::props::PropEntry]) -> bool {
    entries.iter().any(|e| {
        e.name.eq_ignore_ascii_case("Type")
            && match &e.value {
                PropValue::Enum(v) => v.eq_ignore_ascii_case("IDT_Switch"),
                // Raw enum index fallback (9 == IDT_Switch in EInstanceDataType).
                PropValue::Byte(9) => true,
                _ => false,
            }
    })
}

#[derive(Debug, Clone)]
struct BodyCompositionAttachment {
    name: String,
    is_switch: bool,
    default_int: i32,
    body_composition_index: i32,
    component_ref: i32,
    parent_index: i32,
    switch_identifier: i32,
}

#[derive(Debug, Clone)]
struct EvaluatedCompState {
    is_active: bool,
    body_composition_index: i32,
    switch_conditions: Vec<BodyCompositionSwitchCondition>,
}

fn parse_body_composition(
    entries: &[ow_package::props::PropEntry],
) -> Vec<BodyCompositionAttachment> {
    let Some(bc_fields) = io_prop_struct(entries, "BodyComposition") else {
        return Vec::new();
    };
    let Some(items) = io_prop_array(bc_fields, "Attachments") else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(items.len());
    for (idx, item) in items.iter().enumerate() {
        let PropValue::Struct { fields, .. } = item else {
            continue;
        };
        let data_fields = io_prop_struct(fields, "Data").unwrap_or(&[]);
        let name = io_prop_name(data_fields, "Name")
            .unwrap_or("None")
            .to_string();
        let is_switch = io_prop_is_idt_switch(data_fields);
        let default_int = io_prop_int(data_fields, "Int").unwrap_or(0);
        let default_bc_idx = i32::try_from(idx + 1).unwrap_or(i32::MAX);
        let body_composition_index =
            io_prop_int(data_fields, "BodyCompositionIndex").unwrap_or(default_bc_idx);
        let component_ref = io_prop_struct(data_fields, "ComponentData")
            .and_then(|cd| io_prop_object(cd, "Component"))
            .unwrap_or(0);
        let parent_index = io_prop_int(fields, "AttachmentBaseInstanceDataIndex").unwrap_or(-1);
        let switch_identifier = io_prop_byte_or_int(fields, "SwitchIdentifier").unwrap_or(0);
        out.push(BodyCompositionAttachment {
            name,
            is_switch,
            default_int,
            body_composition_index,
            component_ref,
            parent_index,
            switch_identifier,
        });
    }
    out
}

fn parse_instance_state_switches(entries: &[ow_package::props::PropEntry]) -> Vec<(i32, i32)> {
    let Some(state_fields) = io_prop_struct(entries, "InstanceState") else {
        return Vec::new();
    };
    let Some(items) = io_prop_array(state_fields, "Data") else {
        return Vec::new();
    };
    let mut switches: DetMap<i32, i32> = DetMap::new();
    for item in items {
        let PropValue::Struct { fields, .. } = item else {
            continue;
        };
        if !io_prop_is_idt_switch(fields) {
            continue;
        }
        let Some(bc_idx) = io_prop_int(fields, "BodyCompositionIndex") else {
            continue;
        };
        if bc_idx <= 0 {
            continue;
        }
        let val = io_prop_int(fields, "Int").unwrap_or(0);
        switches.insert(bc_idx, val);
    }
    switches.into_iter().collect()
}

fn evaluate_body_composition(
    table: &[BodyCompositionAttachment],
    comp_exp: i32,
    instance_switches: &[(i32, i32)],
) -> Option<EvaluatedCompState> {
    const MAX_BC_DEPTH: usize = 32;
    let mut first_inactive: Option<EvaluatedCompState> = None;
    for (start_idx, att) in table.iter().enumerate() {
        if att.component_ref != comp_exp {
            continue;
        }
        let mut is_active = true;
        let mut conditions = Vec::new();
        let mut visited = DetSet::new();
        let mut cur = start_idx;
        let mut depth = 0usize;
        loop {
            if !visited.insert(cur) || depth >= MAX_BC_DEPTH {
                is_active = false;
                break;
            }
            depth += 1;
            let parent = table[cur].parent_index;
            if parent < 0 {
                break;
            }
            let Ok(parent_idx) = usize::try_from(parent) else {
                is_active = false;
                break;
            };
            let Some(parent_att) = table.get(parent_idx) else {
                is_active = false;
                break;
            };
            if parent_att.is_switch {
                let initial_value = instance_switches
                    .iter()
                    .find_map(|&(bc, v)| (bc == parent_att.body_composition_index).then_some(v))
                    .unwrap_or(parent_att.default_int);
                let required_value = table[cur].switch_identifier;
                if required_value != initial_value {
                    is_active = false;
                }
                conditions.push(BodyCompositionSwitchCondition {
                    switch_name: parent_att.name.clone(),
                    body_composition_index: parent_att.body_composition_index,
                    required_value,
                    initial_value,
                });
            }
            cur = parent_idx;
        }
        conditions.reverse();
        let evaluated = EvaluatedCompState {
            is_active,
            body_composition_index: att.body_composition_index,
            switch_conditions: conditions,
        };
        if evaluated.is_active {
            return Some(evaluated);
        }
        if first_inactive.is_none() {
            first_inactive = Some(evaluated);
        }
    }
    first_inactive
}

// =================================================================================================
// On-disk binary Scene cache (pure Rust, zero external crates, checksummed & manifest-validated)
// =================================================================================================

/// Magic header for on-disk binary [`Scene`] cache files.
pub const SCENE_CACHE_MAGIC: [u8; 8] = *b"OWSCEN01";

/// Explicit wire format version for on-disk [`Scene`] cache files.
pub const SCENE_CACHE_FORMAT_VERSION: u32 = 1;

const fn mix_u64(mut h: u64, v: u64) -> u64 {
    h ^= v;
    h = h.wrapping_mul(0x0100_0000_01b3);
    h
}

const fn mix_str_const(mut h: u64, s: &str) -> u64 {
    let bytes = s.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        h ^= bytes[i] as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
        i += 1;
    }
    mix_u64(h, 0xff)
}

/// Compile-time schema hash invalidating cached scenes whenever format constants or placement rules change.
pub const SCENE_CACHE_SCHEMA_HASH: u64 = {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    h = mix_u64(h, SCENE_CACHE_FORMAT_VERSION as u64);
    h = mix_str_const(h, RECORD);
    h = mix_u64(h, COLLECTION_ENTRY as u64);
    h = mix_u64(h, AFFINE_TOLERANCE.to_bits() as u64);
    h = mix_u64(h, MAX_MATERIAL_CHAIN as u64);
    h = mix_str_const(h, INTERACTIVE_FOLIAGE_COMPONENT);
    h = mix_str_const(h, INSTANCED_STATIC_MESH_COMPONENT);
    h = mix_u64(h, MAX_INSTANCED_FOLIAGE_PER_COMPONENT as u64);
    h = mix_u64(h, MAX_INSTANCED_FOLIAGE_PER_SCENE as u64);
    let mut i = 0usize;
    while i < PLACED_OWNER_CLASSES.len() {
        h = mix_str_const(h, PLACED_OWNER_CLASSES[i]);
        i += 1;
    }
    let mut i = 0usize;
    while i < PREVIEW_OWNER_CLASSES.len() {
        h = mix_str_const(h, PREVIEW_OWNER_CLASSES[i]);
        i += 1;
    }
    let mut i = 0usize;
    while i < DEDUPLICATED_OWNER_CLASSES.len() {
        h = mix_str_const(h, DEDUPLICATED_OWNER_CLASSES[i]);
        i += 1;
    }
    let mut i = 0usize;
    while i < DUPLICATE_FLAGS.len() {
        h = mix_str_const(h, DUPLICATE_FLAGS[i]);
        i += 1;
    }
    let mut i = 0usize;
    while i < TEXTURE_CLASSES.len() {
        h = mix_str_const(h, TEXTURE_CLASSES[i]);
        i += 1;
    }
    h = mix_str_const(h, "pop_point_def_attachments_v1");
    h
};

const SCENE_CACHE_HEADER_BYTES: usize = 68;
/// Small files (`<= 256 KiB`) carry an exact full-file FNV-1a 64-bit hash for NTFS/ext4 coarse-mtime safety.
const SMALL_FILE_FINGERPRINT_MAX_BYTES: u64 = 256 * 1024;
const MAX_SCENE_CACHE_FILE_BYTES: u64 = 512 * 1024 * 1024;

// Strict bounded allocation guards preventing OOM/panic on any corrupted or crafted cache file.
const MAX_CACHE_STRING_BYTES: usize = 16 * 1024 * 1024;
const MAX_CACHE_MANIFEST_FILES: usize = 32_768;
const MAX_CACHE_LEVELS: usize = 4_096;
const MAX_CACHE_PLACEMENTS: usize = 2_000_000;
const MAX_CACHE_SOCKETS: usize = 262_144;
const MAX_CACHE_EXCLUDED: usize = 2_000_000;
const MAX_CACHE_MESHES: usize = 262_144;
const MAX_CACHE_MATERIALS: usize = 262_144;
const MAX_CACHE_TEXTURES: usize = 262_144;
const MAX_CACHE_PLAYER_STARTS: usize = 65_536;
const MAX_CACHE_LIGHTS: usize = 65_536;
const MAX_CACHE_TERRAINS: usize = 65_536;
const MAX_CACHE_MODELS: usize = 65_536;
const MAX_CACHE_GAPS: usize = 1_000_000;
const MAX_CACHE_MAT_SLOTS: usize = 4_096;
const MAX_CACHE_SWITCH_CONDS: usize = 256;
const MAX_CACHE_LODS_PER_MESH: usize = 32;
const MAX_CACHE_SECTIONS_PER_LOD: usize = 4_096;
const MAX_CACHE_VERTICES_PER_LOD: usize = 4_000_000;
const MAX_CACHE_INDICES_PER_LOD: usize = 12_000_000;
const MAX_CACHE_UV_SETS: usize = 8;
const MAX_CACHE_MAT_TEXTURES: usize = 4_096;
const MAX_CACHE_PROP_ERROR_DEPTH: usize = 64;

/// Known `&'static str` layer messages emitted by [`Scene::load_at`] in [`Missing::LayerAbsent`].
const KNOWN_LAYER_ABSENT: [&str; 3] = [
    "an ow-assets reader for the class",
    "an ow-assets Terrain reader",
    "an ow-assets Model reader",
];

/// Explicit configuration for the on-disk binary [`Scene`] cache.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneDiskCacheConfig {
    /// Directory where `.owscene` cache files are stored.
    pub cache_dir: PathBuf,
    /// When `false`, disables both cache reads and writes.
    pub enabled: bool,
}

impl SceneDiskCacheConfig {
    pub fn new(cache_dir: impl Into<PathBuf>) -> Self {
        Self {
            cache_dir: cache_dir.into(),
            enabled: true,
        }
    }

    pub fn disabled() -> Self {
        Self {
            cache_dir: PathBuf::new(),
            enabled: false,
        }
    }
}

/// Why an on-disk binary [`Scene`] cache entry could not be read or encoded.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SceneCacheError {
    Io(String),
    BadMagic,
    VersionMismatch { found: u32, expected: u32 },
    SchemaMismatch { found: u64, expected: u64 },
    ContextMismatch { found: u64, expected: u64 },
    ChecksumMismatch { section: &'static str, found: u64, expected: u64 },
    StaleSource { path: String },
    Truncated,
    TrailingBytes,
    CorruptData(String),
    UnsupportedValue(String),
}

impl fmt::Display for SceneCacheError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SceneCacheError::Io(msg) => write!(f, "scene cache I/O error: {msg}"),
            SceneCacheError::BadMagic => f.write_str("scene cache magic mismatch"),
            SceneCacheError::VersionMismatch { found, expected } => {
                write!(f, "scene cache version mismatch (found {found}, expected {expected})")
            }
            SceneCacheError::SchemaMismatch { found, expected } => {
                write!(f, "scene cache schema mismatch (found {found:016x}, expected {expected:016x})")
            }
            SceneCacheError::ContextMismatch { found, expected } => {
                write!(f, "scene cache context mismatch (found {found:016x}, expected {expected:016x})")
            }
            SceneCacheError::ChecksumMismatch {
                section,
                found,
                expected,
            } => {
                write!(
                    f,
                    "scene cache {section} checksum mismatch (found {found:016x}, expected {expected:016x})"
                )
            }
            SceneCacheError::StaleSource { path } => {
                write!(f, "scene cache invalidated by modified source package: {path}")
            }
            SceneCacheError::Truncated => f.write_str("scene cache is truncated"),
            SceneCacheError::TrailingBytes => f.write_str("scene cache has unexpected trailing bytes"),
            SceneCacheError::CorruptData(msg) => write!(f, "corrupt scene cache: {msg}"),
            SceneCacheError::UnsupportedValue(msg) => write!(f, "unsupported scene cache value: {msg}"),
        }
    }
}

impl std::error::Error for SceneCacheError {}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SourceFileStamp {
    path: String,
    file_len: u64,
    modified_nanos: u128,
    has_small_hash: bool,
    small_fnv1a: u64,
}

#[derive(Debug, Clone)]
struct SceneCacheManifest {
    source_files: Vec<SourceFileStamp>,
    hydrate_packages: Vec<String>,
}

fn fnv1a_update(mut h: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    fnv1a_update(0xcbf2_9ce4_8422_2325, bytes)
}

/// Fast 4-lane 64-bit FNV-1a / SplitMix64 kernel over one slice (zero unsafe, zero external crates).
fn scene_checksum64_stripe(bytes: &[u8]) -> u64 {
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut h0: u64 = 0xcbf2_9ce4_8422_2325;
    let mut h1: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut h2: u64 = 0xbf58_476d_1ce4_e5b9;
    let mut h3: u64 = 0x94d0_49bb_1331_11eb;

    let (blocks, rem) = bytes.as_chunks::<32>();
    for blk in blocks {
        let w0 = u64::from_le_bytes([blk[0], blk[1], blk[2], blk[3], blk[4], blk[5], blk[6], blk[7]]);
        let w1 = u64::from_le_bytes([blk[8], blk[9], blk[10], blk[11], blk[12], blk[13], blk[14], blk[15]]);
        let w2 = u64::from_le_bytes([blk[16], blk[17], blk[18], blk[19], blk[20], blk[21], blk[22], blk[23]]);
        let w3 = u64::from_le_bytes([blk[24], blk[25], blk[26], blk[27], blk[28], blk[29], blk[30], blk[31]]);
        h0 = (h0 ^ w0).wrapping_mul(PRIME);
        h1 = (h1 ^ w1).wrapping_mul(PRIME);
        h2 = (h2 ^ w2).wrapping_mul(PRIME);
        h3 = (h3 ^ w3).wrapping_mul(PRIME);
    }

    let mut acc = h0 ^ h1.rotate_left(13) ^ h2.rotate_left(29) ^ h3.rotate_left(47);
    for &b in rem {
        acc = (acc ^ u64::from(b)).wrapping_mul(PRIME);
    }
    acc ^= bytes.len() as u64;
    acc = (acc ^ (acc >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    acc = (acc ^ (acc >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    acc ^ (acc >> 31)
}

/// Deterministic 8-stripe 64-bit checksum (parallelized via `std::thread::scope` for buffers `>= 256 KiB`;
/// bit-identical regardless of thread count).
fn scene_checksum64(bytes: &[u8]) -> u64 {
    const STRIPES: usize = 8;
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let stride = bytes.len().div_ceil(STRIPES).max(1);
    let mut ranges = [(0usize, 0usize); STRIPES];
    let mut start = 0usize;
    for slot in &mut ranges {
        let end = start.saturating_add(stride).min(bytes.len());
        *slot = (start, end);
        start = end;
    }
    let stripe_hashes: [u64; STRIPES] = if bytes.len() >= 256 * 1024 {
        let mut out = [0u64; STRIPES];
        std::thread::scope(|scope| {
            let handles: Vec<_> = ranges
                .iter()
                .map(|&(lo, hi)| {
                    let s = &bytes[lo..hi];
                    scope.spawn(move || scene_checksum64_stripe(s))
                })
                .collect();
            for (slot, h) in out.iter_mut().zip(handles) {
                *slot = h.join().unwrap_or_else(|e| std::panic::resume_unwind(e));
            }
        });
        out
    } else {
        let mut out = [0u64; STRIPES];
        for (i, &(lo, hi)) in ranges.iter().enumerate() {
            out[i] = scene_checksum64_stripe(&bytes[lo..hi]);
        }
        out
    };
    let mut acc = 0xcbf2_9ce4_8422_2325u64 ^ (bytes.len() as u64);
    for h in stripe_hashes {
        acc = (acc ^ h).wrapping_mul(PRIME);
    }
    acc = (acc ^ (acc >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    acc = (acc ^ (acc >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    acc ^ (acc >> 31)
}

fn scene_disk_cache_disabled_by_env() -> bool {
    let Some(val) = std::env::var_os("OPENWILLOW_DISABLE_DISK_CACHE") else {
        return false;
    };
    let s = val.to_string_lossy();
    let trimmed = s.trim();
    !trimmed.is_empty()
        && trimmed != "0"
        && !trimmed.eq_ignore_ascii_case("false")
        && !trimmed.eq_ignore_ascii_case("no")
}

fn find_scene_repo_root_from(start: &Path) -> Option<PathBuf> {
    let mut cur = start;
    loop {
        if cur.join("Cargo.toml").is_file() && cur.join("AGENTS.md").is_file() {
            return Some(cur.to_path_buf());
        }
        cur = cur.parent()?;
    }
}

fn resolve_scene_cache_dir() -> Option<PathBuf> {
    if let Some(env_dir) = std::env::var_os("OPENWILLOW_CACHE_DIR")
        && !env_dir.is_empty()
    {
        return Some(PathBuf::from(env_dir).join("scene_v1"));
    }
    if let Ok(cwd) = std::env::current_dir()
        && let Some(root) = find_scene_repo_root_from(&cwd)
    {
        return Some(root.join("local").join("cache").join("scene_v1"));
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(parent) = exe.parent()
        && let Some(root) = find_scene_repo_root_from(parent)
    {
        return Some(root.join("local").join("cache").join("scene_v1"));
    }
    #[cfg(windows)]
    {
        if let Some(base) = std::env::var_os("LOCALAPPDATA")
            && !base.is_empty()
        {
            return Some(PathBuf::from(base).join("OpenWillow").join("cache").join("scene_v1"));
        }
    }
    #[cfg(not(windows))]
    {
        if let Some(base) = std::env::var_os("XDG_CACHE_HOME")
            && !base.is_empty()
        {
            return Some(PathBuf::from(base).join("openwillow").join("scene_v1"));
        }
        if let Some(base) = std::env::var_os("HOME")
            && !base.is_empty()
        {
            return Some(PathBuf::from(base).join(".cache").join("openwillow").join("scene_v1"));
        }
    }
    Some(std::env::temp_dir().join("openwillow-cache").join("scene_v1"))
}

#[cfg(not(test))]
fn auto_scene_cache_dir_for_store(defs: &DefStore) -> Option<PathBuf> {
    if scene_disk_cache_disabled_by_env() {
        return None;
    }
    if defs.overlay_status(OverlayId::new(0)).is_some() {
        return None;
    }
    let root = defs.packages().root();
    if root.as_os_str().is_empty() {
        return None;
    }
    // Keep synthetic external integration tests running against temp-dir fixtures hermetic unless
    // `OPENWILLOW_CACHE_DIR` was explicitly set.
    let explicit_env = std::env::var_os("OPENWILLOW_CACHE_DIR")
        .is_some_and(|v| !v.is_empty());
    if !explicit_env {
        let tmp = std::env::temp_dir();
        let norm_tmp = std::path::absolute(&tmp).unwrap_or(tmp);
        if root.starts_with(&norm_tmp) {
            return None;
        }
    }
    resolve_scene_cache_dir()
}

fn normalized_key_for_path(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    if cfg!(windows) {
        raw.to_ascii_lowercase()
    } else {
        raw
    }
}

fn compute_scene_cache_context_hash(
    defs: &DefStore,
    map: &PackageName,
    file: Option<&Path>,
) -> Option<u64> {
    if defs.overlay_status(OverlayId::new(0)).is_some() {
        return None;
    }
    let root = defs.packages().root();
    if root.as_os_str().is_empty() {
        return None;
    }
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    h = fnv1a_update(h, normalized_key_for_path(root).as_bytes());
    h = fnv1a_update(h, &[0]);
    h = fnv1a_update(h, map.as_str().to_ascii_lowercase().as_bytes());
    h = fnv1a_update(h, &[0]);
    if let Some(f) = file {
        let abs = std::path::absolute(f).unwrap_or_else(|_| f.to_path_buf());
        h = fnv1a_update(h, &[1]);
        h = fnv1a_update(h, normalized_key_for_path(&abs).as_bytes());
    } else {
        h = fnv1a_update(h, &[0]);
    }
    h = fnv1a_update(h, &[0]);
    match defs.policy() {
        IdentityPolicy::FirstInScanOrder => {
            h = fnv1a_update(h, &[1]);
        }
        IdentityPolicy::Loaded(set) => {
            h = fnv1a_update(h, &[2]);
            h = fnv1a_update(h, &(set.packages.len() as u64).to_le_bytes());
            for p in &set.packages {
                h = fnv1a_update(h, p.as_str().to_ascii_lowercase().as_bytes());
                h = fnv1a_update(h, &[0]);
            }
        }
        _ => return None,
    }
    match defs.mode() {
        ParityMode::Off => h = fnv1a_update(h, &[0]),
        ParityMode::Reference => h = fnv1a_update(h, &[1]),
    }
    let scan_order = defs.packages().scan_order();
    h = fnv1a_update(h, &(scan_order.len() as u64).to_le_bytes());
    for p in scan_order {
        h = fnv1a_update(h, normalized_key_for_path(p).as_bytes());
        h = fnv1a_update(h, &[0]);
    }
    Some(h)
}

fn scene_cache_file_path(cache_dir: &Path, map_name: &str, context_hash: u64) -> PathBuf {
    let stem: String = map_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    let stem = if stem.is_empty() {
        "scene".to_string()
    } else {
        stem
    };
    cache_dir.join(format!("{stem}_{context_hash:016x}.owscene"))
}

fn stamp_source_file(path: &Path) -> Option<SourceFileStamp> {
    let path_str = path.to_str()?.to_string();
    if path_str.is_empty() {
        return None;
    }
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let file_len = meta.len();
    let modified_nanos = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_nanos();
    let (has_small_hash, small_fnv1a) = if file_len <= SMALL_FILE_FINGERPRINT_MAX_BYTES {
        let bytes = std::fs::read(path).ok()?;
        if bytes.len() as u64 != file_len {
            return None;
        }
        (true, fnv1a_64(&bytes))
    } else {
        (false, 0)
    };
    Some(SourceFileStamp {
        path: path_str,
        file_len,
        modified_nanos,
        has_small_hash,
        small_fnv1a,
    })
}

fn verify_source_file_stamp(expected: &SourceFileStamp) -> bool {
    let path = Path::new(&expected.path);
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() || meta.len() != expected.file_len {
        return false;
    }
    let Ok(modified) = meta.modified() else {
        return false;
    };
    let Ok(dur) = modified.duration_since(UNIX_EPOCH) else {
        return false;
    };
    if dur.as_nanos() != expected.modified_nanos {
        return false;
    }
    if expected.file_len <= SMALL_FILE_FINGERPRINT_MAX_BYTES {
        if !expected.has_small_hash {
            return false;
        }
        let Ok(bytes) = std::fs::read(path) else {
            return false;
        };
        bytes.len() as u64 == expected.file_len && fnv1a_64(&bytes) == expected.small_fnv1a
    } else {
        !expected.has_small_hash
    }
}

fn collect_source_manifest(
    defs: &DefStore,
    explicit_file: Option<&Path>,
) -> Option<Vec<SourceFileStamp>> {
    let packages = defs.packages();
    let mut unique_paths: DetSet<String> = DetSet::new();
    for id in 0..packages.loaded_count() {
        let src = &packages.get(id as PackageId).source;
        let s = src.to_str()?;
        if s.is_empty() {
            return None;
        }
        unique_paths.insert(s.to_string());
    }
    if let Some(f) = explicit_file {
        let abs = std::path::absolute(f).unwrap_or_else(|_| f.to_path_buf());
        let s = abs.to_str()?;
        if !s.is_empty() {
            unique_paths.insert(s.to_string());
        }
    }
    if unique_paths.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(unique_paths.len());
    for p in unique_paths {
        out.push(stamp_source_file(Path::new(&p))?);
    }
    // `DetSet` iterates in strictly ascending lexicographical order.
    Some(out)
}

/// Builds the compact deduplicated list of `.upk` paths actually referenced by `scene.levels`,
/// `scene.meshes[*].holder`, and `scene.textures[*].holder` (in deterministic first-seen order), plus the mapping
/// from `defs` `PackageId` -> compact `0..K` index for cache serialization. Unreferenced script/material-only UPKs
/// remain in `manifest.source_files` for full staleness checking without paying decompression cost on warm hits.
fn build_compact_hydrate_table(
    scene: &Scene,
    defs: &DefStore,
) -> Result<(Vec<String>, FixedHashMap<PackageId, PackageId>), SceneCacheError> {
    let packages = defs.packages();
    let loaded_count = packages.loaded_count();
    let mut hydrate_packages: Vec<String> = Vec::new();
    let mut path_to_compact: FixedHashMap<String, PackageId> = FixedHashMap::default();
    let mut id_to_compact: FixedHashMap<PackageId, PackageId> = FixedHashMap::default();

    let mut register = |pkg_id: PackageId| -> Result<(), SceneCacheError> {
        if id_to_compact.contains_key(&pkg_id) {
            return Ok(());
        }
        if (pkg_id as usize) >= loaded_count {
            return Err(SceneCacheError::CorruptData(format!(
                "referenced PackageId {pkg_id} exceeds loaded package count {loaded_count}"
            )));
        }
        let src = packages.get(pkg_id).source.to_str().ok_or_else(|| {
            SceneCacheError::UnsupportedValue("non-UTF-8 package path".into())
        })?;
        if src.is_empty() {
            return Err(SceneCacheError::UnsupportedValue("empty package source path".into()));
        }
        let compact_id = if let Some(&existing) = path_to_compact.get(src) {
            existing
        } else {
            let next_id = hydrate_packages.len() as PackageId;
            hydrate_packages.push(src.to_string());
            path_to_compact.insert(src.to_string(), next_id);
            next_id
        };
        id_to_compact.insert(pkg_id, compact_id);
        Ok(())
    };

    for lvl in &scene.levels {
        register(lvl.package)?;
    }
    for mesh in scene.meshes.values() {
        if let Some(holder) = &mesh.holder {
            register(holder.package)?;
        }
    }
    for tex in scene.textures.values() {
        if let Some(holder) = &tex.holder {
            register(holder.package)?;
        }
    }
    Ok((hydrate_packages, id_to_compact))
}

fn remap_scene_package_ids(scene: &mut Scene, remap: &[PackageId]) -> Result<(), SceneCacheError> {
    let map_id = |id: PackageId| -> Result<PackageId, SceneCacheError> {
        remap.get(id as usize).copied().ok_or_else(|| {
            SceneCacheError::CorruptData(format!(
                "cached PackageId {id} out of range for hydrate table length {}",
                remap.len()
            ))
        })
    };
    for lvl in &mut scene.levels {
        lvl.package = map_id(lvl.package)?;
    }
    for (_, mesh) in scene.meshes.iter_mut() {
        if let Some(holder) = &mut mesh.holder {
            holder.package = map_id(holder.package)?;
        }
    }
    for (_, tex) in scene.textures.iter_mut() {
        if let Some(holder) = &mut tex.holder {
            holder.package = map_id(holder.package)?;
        }
    }
    Ok(())
}

fn save_scene_to_cache(
    cache_path: &Path,
    context_hash: u64,
    scene: &Scene,
    defs: &DefStore,
    explicit_file: Option<&Path>,
) -> Result<(), SceneCacheError> {
    let source_files = collect_source_manifest(defs, explicit_file)
        .ok_or_else(|| SceneCacheError::UnsupportedValue("un-stampable source packages".into()))?;
    let (hydrate_packages, id_to_compact) = build_compact_hydrate_table(scene, defs)?;

    let manifest = SceneCacheManifest {
        source_files,
        hydrate_packages,
    };
    let manifest_bytes = encode_scene_manifest(&manifest);
    let payload_bytes = encode_scene_payload_with_remap(scene, Some(&id_to_compact))?;
    let manifest_checksum = scene_checksum64(&manifest_bytes);
    let payload_checksum = scene_checksum64(&payload_bytes);

    let total_len = SCENE_CACHE_HEADER_BYTES
        .saturating_add(manifest_bytes.len())
        .saturating_add(payload_bytes.len());
    let mut out = Vec::with_capacity(total_len);
    out.extend_from_slice(&SCENE_CACHE_MAGIC);
    out.extend_from_slice(&SCENE_CACHE_FORMAT_VERSION.to_le_bytes());
    out.extend_from_slice(&SCENE_CACHE_SCHEMA_HASH.to_le_bytes());
    out.extend_from_slice(&context_hash.to_le_bytes());
    out.extend_from_slice(&(manifest_bytes.len() as u64).to_le_bytes());
    out.extend_from_slice(&manifest_checksum.to_le_bytes());
    out.extend_from_slice(&(payload_bytes.len() as u64).to_le_bytes());
    out.extend_from_slice(&payload_checksum.to_le_bytes());
    out.extend_from_slice(&0u64.to_le_bytes());
    debug_assert_eq!(out.len(), SCENE_CACHE_HEADER_BYTES);
    out.extend_from_slice(&manifest_bytes);
    out.extend_from_slice(&payload_bytes);

    write_scene_file_atomic(cache_path, &out)
}

fn try_load_scene_from_cache(
    cache_path: &Path,
    expected_context_hash: u64,
    defs: &mut DefStore,
    assets: &SceneAssets,
) -> Result<Scene, SceneCacheError> {
    let meta = std::fs::metadata(cache_path).map_err(|e| SceneCacheError::Io(e.to_string()))?;
    if !meta.is_file() {
        return Err(SceneCacheError::Io("scene cache path is not a regular file".into()));
    }
    if meta.len() > MAX_SCENE_CACHE_FILE_BYTES {
        return Err(SceneCacheError::CorruptData(format!(
            "scene cache file size {} exceeds cap {MAX_SCENE_CACHE_FILE_BYTES}",
            meta.len()
        )));
    }
    let bytes = std::fs::read(cache_path).map_err(|e| SceneCacheError::Io(e.to_string()))?;
    if bytes.len() < SCENE_CACHE_HEADER_BYTES {
        return Err(SceneCacheError::Truncated);
    }
    if bytes[0..8] != SCENE_CACHE_MAGIC {
        return Err(SceneCacheError::BadMagic);
    }
    let version = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
    if version != SCENE_CACHE_FORMAT_VERSION {
        return Err(SceneCacheError::VersionMismatch {
            found: version,
            expected: SCENE_CACHE_FORMAT_VERSION,
        });
    }
    let schema = read_u64_le(&bytes[12..20]);
    if schema != SCENE_CACHE_SCHEMA_HASH {
        return Err(SceneCacheError::SchemaMismatch {
            found: schema,
            expected: SCENE_CACHE_SCHEMA_HASH,
        });
    }
    let context_hash = read_u64_le(&bytes[20..28]);
    if context_hash != expected_context_hash {
        return Err(SceneCacheError::ContextMismatch {
            found: context_hash,
            expected: expected_context_hash,
        });
    }
    let manifest_len_u64 = read_u64_le(&bytes[28..36]);
    let manifest_checksum = read_u64_le(&bytes[36..44]);
    let payload_len_u64 = read_u64_le(&bytes[44..52]);
    let payload_checksum = read_u64_le(&bytes[52..60]);
    let reserved_flags = read_u64_le(&bytes[60..68]);
    if reserved_flags != 0 {
        return Err(SceneCacheError::CorruptData(format!(
            "non-zero reserved header flags {reserved_flags:016x}"
        )));
    }

    let manifest_len = usize::try_from(manifest_len_u64).map_err(|_| SceneCacheError::Truncated)?;
    let payload_len = usize::try_from(payload_len_u64).map_err(|_| SceneCacheError::Truncated)?;
    let manifest_end = SCENE_CACHE_HEADER_BYTES
        .checked_add(manifest_len)
        .ok_or(SceneCacheError::Truncated)?;
    let total_expected = manifest_end
        .checked_add(payload_len)
        .ok_or(SceneCacheError::Truncated)?;
    if bytes.len() < total_expected {
        return Err(SceneCacheError::Truncated);
    }
    if bytes.len() > total_expected {
        return Err(SceneCacheError::TrailingBytes);
    }

    let manifest_bytes = &bytes[SCENE_CACHE_HEADER_BYTES..manifest_end];
    let actual_manifest_sum = scene_checksum64(manifest_bytes);
    if actual_manifest_sum != manifest_checksum {
        return Err(SceneCacheError::ChecksumMismatch {
            section: "manifest",
            found: actual_manifest_sum,
            expected: manifest_checksum,
        });
    }
    let manifest = decode_scene_manifest(manifest_bytes)?;
    if manifest.source_files.is_empty() {
        return Err(SceneCacheError::CorruptData("empty source manifest".into()));
    }

    // Validate every source package file before verifying or deserializing the scene payload.
    if manifest.source_files.len() >= 8 {
        let checks = parallel_map(&manifest.source_files, verify_source_file_stamp);
        for (stamp, ok) in manifest.source_files.iter().zip(checks) {
            if !ok {
                return Err(SceneCacheError::StaleSource {
                    path: stamp.path.clone(),
                });
            }
        }
    } else {
        for stamp in &manifest.source_files {
            if !verify_source_file_stamp(stamp) {
                return Err(SceneCacheError::StaleSource {
                    path: stamp.path.clone(),
                });
            }
        }
    }

    let payload_bytes = &bytes[manifest_end..total_expected];
    let actual_payload_sum = scene_checksum64(payload_bytes);
    if actual_payload_sum != payload_checksum {
        return Err(SceneCacheError::ChecksumMismatch {
            section: "payload",
            found: actual_payload_sum,
            expected: payload_checksum,
        });
    }

    // Build size-ordered unique hydration list (largest UPK first for LPT scheduling).
    // Every path in `hydrate_packages` must have been validated in `manifest.source_files`.
    let mut size_by_path: FixedHashMap<&str, u64> = FixedHashMap::default();
    for stamp in &manifest.source_files {
        size_by_path.insert(stamp.path.as_str(), stamp.file_len);
    }
    let mut seen_hydrate: FixedHashSet<&str> = FixedHashSet::default();
    let mut unique_hydrate: Vec<(u64, usize, &str)> = Vec::new();
    for (idx, p) in manifest.hydrate_packages.iter().enumerate() {
        let Some(&sz) = size_by_path.get(p.as_str()) else {
            return Err(SceneCacheError::CorruptData(format!(
                "hydrate package {p} absent from validated source manifest"
            )));
        };
        if seen_hydrate.insert(p.as_str()) {
            unique_hydrate.push((sz, idx, p.as_str()));
        }
    }
    unique_hydrate.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let scheduled_paths: Vec<&str> = unique_hydrate.into_iter().map(|(_, _, p)| p).collect();

    // Overlap Scene binary payload decoding with parallel Package::load hydration (up to 16 bounded workers for
    // I/O + LZO1X across referenced packages; deterministic adoption order below).
    let hydrate_workers = std::thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(1)
        .clamp(1, 16)
        .min(scheduled_paths.len().max(1));
    let (scene_res, loaded_pkgs) = std::thread::scope(|scope| {
        let decode_handle = scope.spawn(|| decode_scene_payload(payload_bytes, assets.clone()));
        let loaded: Vec<Result<Arc<Package>, PackageError>> = if hydrate_workers <= 1 {
            scheduled_paths
                .iter()
                .map(|&p| Package::load(Path::new(p)))
                .collect()
        } else {
            let next = AtomicUsize::new(0);
            let next_ref = &next;
            let paths_ref = &scheduled_paths;
            let per_worker: Vec<Vec<(usize, Result<Arc<Package>, PackageError>)>> =
                std::thread::scope(|inner| {
                    let handles: Vec<_> = (0..hydrate_workers)
                        .map(|_| {
                            inner.spawn(move || {
                                let mut local = Vec::new();
                                loop {
                                    let idx = next_ref.fetch_add(1, Ordering::Relaxed);
                                    if idx >= paths_ref.len() {
                                        break;
                                    }
                                    local.push((idx, Package::load(Path::new(paths_ref[idx]))));
                                }
                                local
                            })
                        })
                        .collect();
                    handles
                        .into_iter()
                        .map(|h| h.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
                        .collect()
                });
            let mut slots: Vec<Option<Result<Arc<Package>, PackageError>>> =
                (0..scheduled_paths.len()).map(|_| None).collect();
            for batch in per_worker {
                for (idx, res) in batch {
                    slots[idx] = Some(res);
                }
            }
            slots
                .into_iter()
                .map(|s| s.expect("every hydrate package was processed"))
                .collect()
        };
        let scene_res = decode_handle
            .join()
            .unwrap_or_else(|e| std::panic::resume_unwind(e));
        (scene_res, loaded)
    });

    let mut scene = scene_res?;
    let mut pkg_map: FixedHashMap<&str, Arc<Package>> = FixedHashMap::default();
    for (path_str, res) in scheduled_paths.into_iter().zip(loaded_pkgs) {
        let pkg = res.map_err(|e| SceneCacheError::Io(format!("hydrate {path_str}: {e}")))?;
        pkg_map.insert(path_str, pkg);
    }

    let store = defs.code_mut().1;
    let mut remap = Vec::with_capacity(manifest.hydrate_packages.len());
    for path_str in &manifest.hydrate_packages {
        let pkg = pkg_map
            .get(path_str.as_str())
            .ok_or_else(|| SceneCacheError::CorruptData("missing hydrated package".into()))?;
        let new_id = store
            .adopt(Arc::clone(pkg))
            .map_err(|e| SceneCacheError::Io(format!("adopt {path_str}: {e}")))?;
        remap.push(new_id);
    }

    remap_scene_package_ids(&mut scene, &remap)?;
    Ok(scene)
}

fn write_scene_file_atomic(target: &Path, bytes: &[u8]) -> Result<(), SceneCacheError> {
    static TMP_SEQ: AtomicU64 = AtomicU64::new(0);
    if let Some(parent) = target.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|e| SceneCacheError::Io(e.to_string()))?;
    }
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let file_name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "scene".to_string());
    let tmp_path = target.with_file_name(format!("{file_name}.tmp.{}.{seq}", std::process::id()));
    if let Err(e) = std::fs::write(&tmp_path, bytes) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(SceneCacheError::Io(e.to_string()));
    }
    if let Err(e) = std::fs::rename(&tmp_path, target) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(SceneCacheError::Io(e.to_string()));
    }
    Ok(())
}

#[inline]
fn read_u64_le(bytes: &[u8]) -> u64 {
    u64::from_le_bytes([
        bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
    ])
}

struct BinWriter {
    buf: Vec<u8>,
}

impl BinWriter {
    fn with_capacity(cap: usize) -> Self {
        Self {
            buf: Vec::with_capacity(cap),
        }
    }

    #[inline]
    fn u8(&mut self, v: u8) {
        self.buf.push(v);
    }

    #[inline]
    fn bool(&mut self, v: bool) {
        self.buf.push(u8::from(v));
    }

    #[inline]
    fn u16(&mut self, v: u16) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    #[inline]
    fn u32(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    #[inline]
    fn i32(&mut self, v: i32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    #[inline]
    fn u64(&mut self, v: u64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    #[inline]
    fn u128(&mut self, v: u128) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    #[inline]
    fn f32(&mut self, v: f32) {
        self.u32(v.to_bits());
    }

    #[inline]
    fn f64(&mut self, v: f64) {
        self.u64(v.to_bits());
    }

    #[inline]
    fn str(&mut self, s: &str) {
        self.u32(u32::try_from(s.len()).expect("string length fits u32"));
        self.buf.extend_from_slice(s.as_bytes());
    }

    #[inline]
    fn opt_str(&mut self, s: &Option<String>) {
        match s {
            Some(v) => {
                self.u8(1);
                self.str(v);
            }
            None => self.u8(0),
        }
    }

    #[inline]
    fn vec3_f32(&mut self, v: [f32; 3]) {
        self.f32(v[0]);
        self.f32(v[1]);
        self.f32(v[2]);
    }

    #[inline]
    fn rotator(&mut self, r: Rotator) {
        self.i32(r.pitch);
        self.i32(r.yaw);
        self.i32(r.roll);
    }

    #[inline]
    fn actor_pose(&mut self, p: ActorPose) {
        self.vec3_f32(p.location);
        self.rotator(p.rotation);
        self.f32(p.draw_scale);
        self.vec3_f32(p.draw_scale3d);
    }

    #[inline]
    fn component_pose(&mut self, p: ComponentPose) {
        self.vec3_f32(p.translation);
        self.rotator(p.rotation);
        self.f32(p.scale);
        self.vec3_f32(p.scale3d);
    }

    #[inline]
    fn export_key(&mut self, k: ExportKey) {
        self.u32(k.level);
        self.i32(k.export);
    }
}

struct BinReader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> BinReader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    #[inline]
    fn remaining(&self) -> usize {
        self.bytes.len().saturating_sub(self.pos)
    }

    #[inline]
    fn take(&mut self, n: usize) -> Result<&'a [u8], SceneCacheError> {
        let end = self.pos.checked_add(n).ok_or(SceneCacheError::Truncated)?;
        if end > self.bytes.len() {
            return Err(SceneCacheError::Truncated);
        }
        let slice = &self.bytes[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    #[inline]
    fn u8(&mut self) -> Result<u8, SceneCacheError> {
        Ok(self.take(1)?[0])
    }

    #[inline]
    fn bool(&mut self) -> Result<bool, SceneCacheError> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            other => Err(SceneCacheError::CorruptData(format!(
                "invalid bool byte {other}"
            ))),
        }
    }

    #[inline]
    fn u32(&mut self) -> Result<u32, SceneCacheError> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    #[inline]
    fn i32(&mut self) -> Result<i32, SceneCacheError> {
        let b = self.take(4)?;
        Ok(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    #[inline]
    fn u64(&mut self) -> Result<u64, SceneCacheError> {
        let b = self.take(8)?;
        Ok(read_u64_le(b))
    }

    #[inline]
    fn u128(&mut self) -> Result<u128, SceneCacheError> {
        let b = self.take(16)?;
        Ok(u128::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7], b[8], b[9], b[10], b[11], b[12],
            b[13], b[14], b[15],
        ]))
    }

    #[inline]
    fn f32(&mut self) -> Result<f32, SceneCacheError> {
        Ok(f32::from_bits(self.u32()?))
    }

    #[inline]
    fn f64(&mut self) -> Result<f64, SceneCacheError> {
        Ok(f64::from_bits(self.u64()?))
    }

    #[inline]
    fn read_count(
        &mut self,
        max_cap: usize,
        min_bytes_per_item: usize,
        what: &str,
    ) -> Result<usize, SceneCacheError> {
        let count = self.u32()? as usize;
        if count > max_cap {
            return Err(SceneCacheError::CorruptData(format!(
                "{what} count {count} exceeds cap {max_cap}"
            )));
        }
        let min_bytes = count
            .checked_mul(min_bytes_per_item)
            .ok_or_else(|| SceneCacheError::CorruptData(format!("{what} byte size overflow")))?;
        if min_bytes > self.remaining() {
            return Err(SceneCacheError::Truncated);
        }
        Ok(count)
    }

    #[inline]
    fn str(&mut self) -> Result<String, SceneCacheError> {
        let len = self.read_count(MAX_CACHE_STRING_BYTES, 1, "string")?;
        let raw = self.take(len)?;
        let text = std::str::from_utf8(raw)
            .map_err(|_| SceneCacheError::CorruptData("invalid UTF-8 string".into()))?;
        Ok(text.to_string())
    }

    #[inline]
    fn opt_str(&mut self) -> Result<Option<String>, SceneCacheError> {
        match self.u8()? {
            0 => Ok(None),
            1 => Ok(Some(self.str()?)),
            other => Err(SceneCacheError::CorruptData(format!(
                "invalid option string tag {other}"
            ))),
        }
    }

    #[inline]
    fn vec3_f32(&mut self) -> Result<[f32; 3], SceneCacheError> {
        Ok([self.f32()?, self.f32()?, self.f32()?])
    }

    #[inline]
    fn rotator(&mut self) -> Result<Rotator, SceneCacheError> {
        Ok(Rotator::new(self.i32()?, self.i32()?, self.i32()?))
    }

    #[inline]
    fn actor_pose(&mut self) -> Result<ActorPose, SceneCacheError> {
        Ok(ActorPose {
            location: self.vec3_f32()?,
            rotation: self.rotator()?,
            draw_scale: self.f32()?,
            draw_scale3d: self.vec3_f32()?,
        })
    }

    #[inline]
    fn component_pose(&mut self) -> Result<ComponentPose, SceneCacheError> {
        Ok(ComponentPose {
            translation: self.vec3_f32()?,
            rotation: self.rotator()?,
            scale: self.f32()?,
            scale3d: self.vec3_f32()?,
        })
    }

    #[inline]
    fn export_key(&mut self) -> Result<ExportKey, SceneCacheError> {
        Ok(ExportKey {
            level: self.u32()?,
            export: self.i32()?,
        })
    }

    #[inline]
    fn holder(&mut self) -> Result<Holder, SceneCacheError> {
        Ok(Holder {
            package: self.u32()?,
            file: self.str()?,
            export: self.i32()?,
        })
    }

    #[inline]
    fn opt_holder(&mut self) -> Result<Option<Holder>, SceneCacheError> {
        match self.u8()? {
            0 => Ok(None),
            1 => Ok(Some(self.holder()?)),
            other => Err(SceneCacheError::CorruptData(format!(
                "invalid option holder tag {other}"
            ))),
        }
    }

    fn finish(&self) -> Result<(), SceneCacheError> {
        if self.pos != self.bytes.len() {
            return Err(SceneCacheError::TrailingBytes);
        }
        Ok(())
    }
}

fn encode_scene_manifest(manifest: &SceneCacheManifest) -> Vec<u8> {
    let mut w = BinWriter::with_capacity(
        manifest.source_files.len().saturating_mul(96)
            + manifest.hydrate_packages.len().saturating_mul(64)
            + 16,
    );
    w.u32(manifest.source_files.len() as u32);
    for entry in &manifest.source_files {
        w.str(&entry.path);
        w.u64(entry.file_len);
        w.u128(entry.modified_nanos);
        w.bool(entry.has_small_hash);
        w.u64(entry.small_fnv1a);
    }
    w.u32(manifest.hydrate_packages.len() as u32);
    for p in &manifest.hydrate_packages {
        w.str(p);
    }
    w.buf
}

fn decode_scene_manifest(bytes: &[u8]) -> Result<SceneCacheManifest, SceneCacheError> {
    let mut r = BinReader::new(bytes);
    let src_count = r.read_count(MAX_CACHE_MANIFEST_FILES, 37, "manifest source files")?;
    let mut source_files: Vec<SourceFileStamp> = Vec::with_capacity(src_count);
    for _ in 0..src_count {
        let path = r.str()?;
        let file_len = r.u64()?;
        let modified_nanos = r.u128()?;
        let has_small_hash = r.bool()?;
        let small_fnv1a = r.u64()?;
        if let Some(prev) = source_files.last()
            && prev.path >= path
        {
            return Err(SceneCacheError::CorruptData(
                "manifest source paths are not strictly sorted".into(),
            ));
        }
        source_files.push(SourceFileStamp {
            path,
            file_len,
            modified_nanos,
            has_small_hash,
            small_fnv1a,
        });
    }
    let hyd_count = r.read_count(MAX_CACHE_MANIFEST_FILES, 4, "manifest hydrate packages")?;
    let mut hydrate_packages = Vec::with_capacity(hyd_count);
    for _ in 0..hyd_count {
        hydrate_packages.push(r.str()?);
    }
    r.finish()?;
    Ok(SceneCacheManifest {
        source_files,
        hydrate_packages,
    })
}

fn write_not_yet(w: &mut BinWriter, ny: &NotYet) -> Result<(), SceneCacheError> {
    if ny.record != RECORD {
        return Err(SceneCacheError::UnsupportedValue(format!(
            "unrecognized NotYet record {:?}",
            ny.record
        )));
    }
    w.str(ny.what.as_ref());
    match ny.missing {
        Missing::NotRead => w.u8(0),
        Missing::NotPorted => w.u8(1),
        Missing::LayerAbsent(layer) => {
            let idx = KNOWN_LAYER_ABSENT
                .iter()
                .position(|&s| s == layer)
                .ok_or_else(|| {
                    SceneCacheError::UnsupportedValue(format!(
                        "unrecognized Missing::LayerAbsent({layer:?})"
                    ))
                })?;
            w.u8(2);
            w.u8(idx as u8);
        }
        Missing::NeedsRealGame(q) => {
            w.u8(3);
            w.u8(q);
        }
        other => {
            return Err(SceneCacheError::UnsupportedValue(format!(
                "unsupported Missing variant {other:?}"
            )));
        }
    }
    Ok(())
}

fn read_not_yet(r: &mut BinReader<'_>) -> Result<NotYet, SceneCacheError> {
    let what = r.str()?;
    let missing = match r.u8()? {
        0 => Missing::NotRead,
        1 => Missing::NotPorted,
        2 => {
            let idx = usize::from(r.u8()?);
            let layer = *KNOWN_LAYER_ABSENT.get(idx).ok_or_else(|| {
                SceneCacheError::CorruptData(format!("invalid LayerAbsent index {idx}"))
            })?;
            Missing::LayerAbsent(layer)
        }
        3 => Missing::NeedsRealGame(r.u8()?),
        other => {
            return Err(SceneCacheError::CorruptData(format!(
                "invalid Missing tag {other}"
            )));
        }
    };
    Ok(NotYet::new(what, missing, RECORD))
}

fn write_read_error(w: &mut BinWriter, e: ReadError) -> Result<(), SceneCacheError> {
    let tag = match e {
        ReadError::Truncated => 0,
        ReadError::StringTooLarge => 1,
        ReadError::UnterminatedString => 2,
        ReadError::InvalidSurrogate => 3,
        ReadError::InvalidTableBounds => 4,
        ReadError::InvalidName => 5,
        ReadError::InvalidReference => 6,
        other => {
            return Err(SceneCacheError::UnsupportedValue(format!(
                "unsupported ReadError {other:?}"
            )));
        }
    };
    w.u8(tag);
    Ok(())
}

fn read_read_error(r: &mut BinReader<'_>) -> Result<ReadError, SceneCacheError> {
    match r.u8()? {
        0 => Ok(ReadError::Truncated),
        1 => Ok(ReadError::StringTooLarge),
        2 => Ok(ReadError::UnterminatedString),
        3 => Ok(ReadError::InvalidSurrogate),
        4 => Ok(ReadError::InvalidTableBounds),
        5 => Ok(ReadError::InvalidName),
        6 => Ok(ReadError::InvalidReference),
        other => Err(SceneCacheError::CorruptData(format!(
            "invalid ReadError tag {other}"
        ))),
    }
}

fn write_package_error(w: &mut BinWriter, e: &PackageError) -> Result<(), SceneCacheError> {
    match e {
        PackageError::Open => w.u8(0),
        PackageError::OuterChain => w.u8(1),
        PackageError::Read(re) => {
            w.u8(2);
            write_read_error(w, *re)?;
        }
        PackageError::Header(he) => {
            w.u8(3);
            match he {
                HeaderError::Read(re) => {
                    w.u8(0);
                    write_read_error(w, *re)?;
                }
                HeaderError::BadTag => w.u8(1),
                HeaderError::BadVersion => w.u8(2),
                HeaderError::BadHeaderSize => w.u8(3),
                other => {
                    return Err(SceneCacheError::UnsupportedValue(format!(
                        "unsupported HeaderError {other:?}"
                    )));
                }
            }
        }
        PackageError::Table(te) => {
            w.u8(4);
            match te {
                TableError::Read(re) => {
                    w.u8(0);
                    write_read_error(w, *re)?;
                }
                TableError::PayloadBounds => w.u8(1),
                TableError::NetObjectCount => w.u8(2),
                other => {
                    return Err(SceneCacheError::UnsupportedValue(format!(
                        "unsupported TableError {other:?}"
                    )));
                }
            }
        }
        other => {
            return Err(SceneCacheError::UnsupportedValue(format!(
                "unsupported PackageError {other:?}"
            )));
        }
    }
    Ok(())
}

fn read_package_error(r: &mut BinReader<'_>) -> Result<PackageError, SceneCacheError> {
    match r.u8()? {
        0 => Ok(PackageError::Open),
        1 => Ok(PackageError::OuterChain),
        2 => Ok(PackageError::Read(read_read_error(r)?)),
        3 => {
            let he = match r.u8()? {
                0 => HeaderError::Read(read_read_error(r)?),
                1 => HeaderError::BadTag,
                2 => HeaderError::BadVersion,
                3 => HeaderError::BadHeaderSize,
                other => {
                    return Err(SceneCacheError::CorruptData(format!(
                        "invalid HeaderError tag {other}"
                    )));
                }
            };
            Ok(PackageError::Header(he))
        }
        4 => {
            let te = match r.u8()? {
                0 => TableError::Read(read_read_error(r)?),
                1 => TableError::PayloadBounds,
                2 => TableError::NetObjectCount,
                other => {
                    return Err(SceneCacheError::CorruptData(format!(
                        "invalid TableError tag {other}"
                    )));
                }
            };
            Ok(PackageError::Table(te))
        }
        other => Err(SceneCacheError::CorruptData(format!(
            "invalid PackageError tag {other}"
        ))),
    }
}

fn write_prop_error(w: &mut BinWriter, e: &PropError, depth: usize) -> Result<(), SceneCacheError> {
    if depth > MAX_CACHE_PROP_ERROR_DEPTH {
        return Err(SceneCacheError::UnsupportedValue("PropError nesting too deep".into()));
    }
    match e {
        PropError::Package(pe) => {
            w.u8(0);
            write_package_error(w, pe)?;
        }
        PropError::NotPositiveExport => w.u8(1),
        PropError::OffsetPastExport => w.u8(2),
        PropError::TooDeep => w.u8(3),
        PropError::NegativeSizeOrIndex => w.u8(4),
        PropError::InvalidBool => w.u8(5),
        PropError::NonFiniteFloat => w.u8(6),
        PropError::NonFiniteStructFloat => w.u8(7),
        PropError::InvalidBoxValidity => w.u8(8),
        PropError::InvalidArrayCount => w.u8(9),
        PropError::UnsupportedElementType => w.u8(10),
        PropError::SizeMismatch => w.u8(11),
        PropError::InStruct { ty, error } => {
            w.u8(12);
            w.str(ty);
            write_prop_error(w, error, depth + 1)?;
        }
        other => {
            return Err(SceneCacheError::UnsupportedValue(format!(
                "unsupported PropError {other:?}"
            )));
        }
    }
    Ok(())
}

fn read_prop_error(r: &mut BinReader<'_>, depth: usize) -> Result<PropError, SceneCacheError> {
    if depth > MAX_CACHE_PROP_ERROR_DEPTH {
        return Err(SceneCacheError::CorruptData("PropError nesting exceeds cap".into()));
    }
    match r.u8()? {
        0 => Ok(PropError::Package(read_package_error(r)?)),
        1 => Ok(PropError::NotPositiveExport),
        2 => Ok(PropError::OffsetPastExport),
        3 => Ok(PropError::TooDeep),
        4 => Ok(PropError::NegativeSizeOrIndex),
        5 => Ok(PropError::InvalidBool),
        6 => Ok(PropError::NonFiniteFloat),
        7 => Ok(PropError::NonFiniteStructFloat),
        8 => Ok(PropError::InvalidBoxValidity),
        9 => Ok(PropError::InvalidArrayCount),
        10 => Ok(PropError::UnsupportedElementType),
        11 => Ok(PropError::SizeMismatch),
        12 => {
            let ty = r.str()?;
            let error = Box::new(read_prop_error(r, depth + 1)?);
            Ok(PropError::InStruct { ty, error })
        }
        other => Err(SceneCacheError::CorruptData(format!(
            "invalid PropError tag {other}"
        ))),
    }
}

fn write_asset_error(w: &mut BinWriter, e: &AssetError) -> Result<(), SceneCacheError> {
    use AssetError as E;
    match e {
        E::Read(re) => {
            w.u8(0);
            write_read_error(w, *re)?;
        }
        E::Package(pe) => {
            w.u8(1);
            write_package_error(w, pe)?;
        }
        E::Props(pe) => {
            w.u8(2);
            write_prop_error(w, pe, 0)?;
        }
        E::ZeroStride => w.u8(10),
        E::NegativeCount => w.u8(11),
        E::ArrayPastPayload => w.u8(12),
        E::BulkArrayStride => w.u8(13),
        E::NonFiniteCoordinate => w.u8(14),
        E::NonFiniteHalf => w.u8(15),
        E::OpenOutput => w.u8(16),
        E::WriteOutput => w.u8(17),
        E::CreateMipDirectory => w.u8(18),
        E::PngDimensions => w.u8(19),
        E::PngBufferSize => w.u8(20),
        E::TextureDimensions => w.u8(21),
        E::ArgbSize => w.u8(22),
        E::G8Size => w.u8(23),
        E::DxtSize => w.u8(24),
        E::NegativePropertySize => w.u8(25),
        E::PropertyPastPayload => w.u8(26),
        E::NotTexture => w.u8(27),
        E::UnsupportedFormat => w.u8(28),
        E::TerrainFormat => w.u8(29),
        E::MipCount => w.u8(30),
        E::BulkFlags => w.u8(31),
        E::MipDimensions => w.u8(32),
        E::InlineMipPastPayload => w.u8(33),
        E::DecodedSize => w.u8(34),
        E::CompressedLimit => w.u8(35),
        E::DecodedLimit => w.u8(36),
        E::NoResidentMip => w.u8(37),
        E::MipUnavailable => w.u8(38),
        E::TfcName => w.u8(39),
        E::TfcOpen => w.u8(40),
        E::TfcRange => w.u8(41),
        E::TfcTooLarge => w.u8(42),
        E::TfcRead => w.u8(43),
        E::NotStaticMesh => w.u8(44),
        E::SourceLod => w.u8(45),
        E::LodCount => w.u8(46),
        E::Ps3Section => w.u8(47),
        E::PositionStream => w.u8(48),
        E::PositionBulkStride => w.u8(49),
        E::PositionCount => w.u8(50),
        E::UvStream => w.u8(51),
        E::UvBulkStride => w.u8(52),
        E::UvBulkCount => w.u8(53),
        E::ColorStream => w.u8(54),
        E::ColorBulkStride => w.u8(55),
        E::ColorBulkCount => w.u8(56),
        E::LodVertexCount => w.u8(57),
        E::IndexWidth => w.u8(58),
        E::NonTriangle => w.u8(59),
        E::IndexRange => w.u8(60),
        E::SectionRange => w.u8(61),
        E::LodUnavailable => w.u8(62),
        E::NoUvSet => w.u8(63),
        E::NotLightingTexture => w.u8(64),
        E::LightingTrailer => w.u8(65),
        other => {
            return Err(SceneCacheError::UnsupportedValue(format!(
                "unsupported AssetError {other:?}"
            )));
        }
    }
    Ok(())
}

fn read_asset_error(r: &mut BinReader<'_>) -> Result<AssetError, SceneCacheError> {
    use AssetError as E;
    match r.u8()? {
        0 => Ok(E::Read(read_read_error(r)?)),
        1 => Ok(E::Package(read_package_error(r)?)),
        2 => Ok(E::Props(read_prop_error(r, 0)?)),
        10 => Ok(E::ZeroStride),
        11 => Ok(E::NegativeCount),
        12 => Ok(E::ArrayPastPayload),
        13 => Ok(E::BulkArrayStride),
        14 => Ok(E::NonFiniteCoordinate),
        15 => Ok(E::NonFiniteHalf),
        16 => Ok(E::OpenOutput),
        17 => Ok(E::WriteOutput),
        18 => Ok(E::CreateMipDirectory),
        19 => Ok(E::PngDimensions),
        20 => Ok(E::PngBufferSize),
        21 => Ok(E::TextureDimensions),
        22 => Ok(E::ArgbSize),
        23 => Ok(E::G8Size),
        24 => Ok(E::DxtSize),
        25 => Ok(E::NegativePropertySize),
        26 => Ok(E::PropertyPastPayload),
        27 => Ok(E::NotTexture),
        28 => Ok(E::UnsupportedFormat),
        29 => Ok(E::TerrainFormat),
        30 => Ok(E::MipCount),
        31 => Ok(E::BulkFlags),
        32 => Ok(E::MipDimensions),
        33 => Ok(E::InlineMipPastPayload),
        34 => Ok(E::DecodedSize),
        35 => Ok(E::CompressedLimit),
        36 => Ok(E::DecodedLimit),
        37 => Ok(E::NoResidentMip),
        38 => Ok(E::MipUnavailable),
        39 => Ok(E::TfcName),
        40 => Ok(E::TfcOpen),
        41 => Ok(E::TfcRange),
        42 => Ok(E::TfcTooLarge),
        43 => Ok(E::TfcRead),
        44 => Ok(E::NotStaticMesh),
        45 => Ok(E::SourceLod),
        46 => Ok(E::LodCount),
        47 => Ok(E::Ps3Section),
        48 => Ok(E::PositionStream),
        49 => Ok(E::PositionBulkStride),
        50 => Ok(E::PositionCount),
        51 => Ok(E::UvStream),
        52 => Ok(E::UvBulkStride),
        53 => Ok(E::UvBulkCount),
        54 => Ok(E::ColorStream),
        55 => Ok(E::ColorBulkStride),
        56 => Ok(E::ColorBulkCount),
        57 => Ok(E::LodVertexCount),
        58 => Ok(E::IndexWidth),
        59 => Ok(E::NonTriangle),
        60 => Ok(E::IndexRange),
        61 => Ok(E::SectionRange),
        62 => Ok(E::LodUnavailable),
        63 => Ok(E::NoUvSet),
        64 => Ok(E::NotLightingTexture),
        65 => Ok(E::LightingTrailer),
        other => Err(SceneCacheError::CorruptData(format!(
            "invalid AssetError tag {other}"
        ))),
    }
}

fn write_mesh_asset(w: &mut BinWriter, mesh: &MeshAsset) {
    w.str(&mesh.path);
    w.i32(mesh.body_setup);
    w.u32(mesh.lods.len() as u32);
    for lod in &mesh.lods {
        w.u32(lod.index_width);
        w.u32(lod.uv_set_count as u32);
        w.u32(lod.sections.len() as u32);
        for sec in &lod.sections {
            w.i32(sec.material);
            w.str(&sec.material_path);
            w.bool(sec.enable_collision);
            w.u32(sec.first_index);
            w.u32(sec.face_count);
            w.u32(sec.min_vertex);
            w.u32(sec.max_vertex);
        }

        // Packed vertex encoding when all vertices share `lod.uv_set_count` (fast bulk path).
        let uniform_uvs = lod.uv_set_count <= MAX_CACHE_UV_SETS
            && lod.vertices.iter().all(|v| v.uvs.len() == lod.uv_set_count);
        let no_colors = lod
            .vertices
            .iter()
            .all(|v| !v.has_color && v.color == [0; 4]);
        w.u32(lod.vertices.len() as u32);
        if uniform_uvs && no_colors {
            w.u8(1);
            for v in &lod.vertices {
                w.vec3_f32(v.position);
                w.vec3_f32(v.normal);
                for uv in &v.uvs {
                    w.f32(uv[0]);
                    w.f32(uv[1]);
                }
            }
        } else if uniform_uvs {
            w.u8(2);
            for v in &lod.vertices {
                w.vec3_f32(v.position);
                w.vec3_f32(v.normal);
                for uv in &v.uvs {
                    w.f32(uv[0]);
                    w.f32(uv[1]);
                }
                w.buf.extend_from_slice(&v.color);
                w.bool(v.has_color);
            }
        } else {
            w.u8(0);
            for v in &lod.vertices {
                w.vec3_f32(v.position);
                w.vec3_f32(v.normal);
                w.u32(v.uvs.len() as u32);
                for uv in &v.uvs {
                    w.f32(uv[0]);
                    w.f32(uv[1]);
                }
                w.buf.extend_from_slice(&v.color);
                w.bool(v.has_color);
            }
        }

        // Compact 16-bit index encoding when every index fits u16 (lossless `u32::from`).
        let fits_u16 = lod.indices.iter().all(|&i| i <= u32::from(u16::MAX));
        w.u32(lod.indices.len() as u32);
        if fits_u16 {
            w.u8(1);
            for &idx in &lod.indices {
                w.u16(idx as u16);
            }
        } else {
            w.u8(0);
            for &idx in &lod.indices {
                w.u32(idx);
            }
        }
    }
}

#[inline]
fn f32_le_slice(b: &[u8]) -> f32 {
    f32::from_bits(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn read_mesh_asset(r: &mut BinReader<'_>) -> Result<MeshAsset, SceneCacheError> {
    let path = r.str()?;
    let body_setup = r.i32()?;
    let lod_count = r.read_count(MAX_CACHE_LODS_PER_MESH, 20, "mesh LODs")?;
    let mut lods = Vec::with_capacity(lod_count);
    for _ in 0..lod_count {
        let index_width = r.u32()?;
        let uv_set_count = r.u32()? as usize;
        if uv_set_count > MAX_CACHE_UV_SETS {
            return Err(SceneCacheError::CorruptData(format!(
                "mesh uv_set_count {uv_set_count} exceeds cap {MAX_CACHE_UV_SETS}"
            )));
        }
        let sec_count = r.read_count(MAX_CACHE_SECTIONS_PER_LOD, 25, "mesh sections")?;
        let mut sections = Vec::with_capacity(sec_count);
        for _ in 0..sec_count {
            let material = r.i32()?;
            let material_path = r.str()?;
            let enable_collision = r.bool()?;
            let first_index = r.u32()?;
            let face_count = r.u32()?;
            let min_vertex = r.u32()?;
            let max_vertex = r.u32()?;
            sections.push(MeshSection {
                material,
                material_path,
                enable_collision,
                first_index,
                face_count,
                min_vertex,
                max_vertex,
            });
        }

        let vert_count = r.u32()? as usize;
        if vert_count > MAX_CACHE_VERTICES_PER_LOD {
            return Err(SceneCacheError::CorruptData(format!(
                "mesh vertex count {vert_count} exceeds cap {MAX_CACHE_VERTICES_PER_LOD}"
            )));
        }
        let vert_mode = r.u8()?;
        let vertices = match vert_mode {
            1 => {
                let stride = 24usize + uv_set_count * 8;
                let total_bytes = vert_count
                    .checked_mul(stride)
                    .ok_or_else(|| SceneCacheError::CorruptData("vertex byte size overflow".into()))?;
                let raw = r.take(total_bytes)?;
                let mut verts = Vec::with_capacity(vert_count);
                if uv_set_count == 1 {
                    let (chunks, _) = raw.as_chunks::<32>();
                    for c in chunks {
                        verts.push(MeshVertex {
                            position: [f32_le_slice(&c[0..4]), f32_le_slice(&c[4..8]), f32_le_slice(&c[8..12])],
                            normal: [f32_le_slice(&c[12..16]), f32_le_slice(&c[16..20]), f32_le_slice(&c[20..24])],
                            uvs: vec![[f32_le_slice(&c[24..28]), f32_le_slice(&c[28..32])]],
                            color: [0; 4],
                            has_color: false,
                        });
                    }
                } else {
                    for c in raw.chunks_exact(stride) {
                        let mut uvs = Vec::with_capacity(uv_set_count);
                        let (uv_chunks, _) = c[24..].as_chunks::<8>();
                        for uv in uv_chunks {
                            uvs.push([f32_le_slice(&uv[0..4]), f32_le_slice(&uv[4..8])]);
                        }
                        verts.push(MeshVertex {
                            position: [f32_le_slice(&c[0..4]), f32_le_slice(&c[4..8]), f32_le_slice(&c[8..12])],
                            normal: [f32_le_slice(&c[12..16]), f32_le_slice(&c[16..20]), f32_le_slice(&c[20..24])],
                            uvs,
                            color: [0; 4],
                            has_color: false,
                        });
                    }
                }
                verts
            }
            2 => {
                let stride = 29usize + uv_set_count * 8;
                let total_bytes = vert_count
                    .checked_mul(stride)
                    .ok_or_else(|| SceneCacheError::CorruptData("vertex byte size overflow".into()))?;
                let raw = r.take(total_bytes)?;
                let mut verts = Vec::with_capacity(vert_count);
                let uv_end = 24 + uv_set_count * 8;
                for c in raw.chunks_exact(stride) {
                    let mut uvs = Vec::with_capacity(uv_set_count);
                    let (uv_chunks, _) = c[24..uv_end].as_chunks::<8>();
                    for uv in uv_chunks {
                        uvs.push([f32_le_slice(&uv[0..4]), f32_le_slice(&uv[4..8])]);
                    }
                    let color = [c[uv_end], c[uv_end + 1], c[uv_end + 2], c[uv_end + 3]];
                    let has_color = match c[uv_end + 4] {
                        0 => false,
                        1 => true,
                        other => {
                            return Err(SceneCacheError::CorruptData(format!(
                                "invalid vertex has_color byte {other}"
                            )));
                        }
                    };
                    verts.push(MeshVertex {
                        position: [f32_le_slice(&c[0..4]), f32_le_slice(&c[4..8]), f32_le_slice(&c[8..12])],
                        normal: [f32_le_slice(&c[12..16]), f32_le_slice(&c[16..20]), f32_le_slice(&c[20..24])],
                        uvs,
                        color,
                        has_color,
                    });
                }
                verts
            }
            0 => {
                let min_bytes = vert_count
                    .checked_mul(33)
                    .ok_or_else(|| SceneCacheError::CorruptData("vertex byte size overflow".into()))?;
                if min_bytes > r.remaining() {
                    return Err(SceneCacheError::Truncated);
                }
                let mut verts = Vec::with_capacity(vert_count);
                for _ in 0..vert_count {
                    let position = r.vec3_f32()?;
                    let normal = r.vec3_f32()?;
                    let uv_len = r.read_count(MAX_CACHE_UV_SETS, 8, "vertex UVs")?;
                    let mut uvs = Vec::with_capacity(uv_len);
                    for _ in 0..uv_len {
                        uvs.push([r.f32()?, r.f32()?]);
                    }
                    let cb = r.take(4)?;
                    let color = [cb[0], cb[1], cb[2], cb[3]];
                    let has_color = r.bool()?;
                    verts.push(MeshVertex {
                        position,
                        normal,
                        uvs,
                        color,
                        has_color,
                    });
                }
                verts
            }
            other => {
                return Err(SceneCacheError::CorruptData(format!(
                    "invalid vertex encoding mode {other}"
                )));
            }
        };

        let idx_count = r.u32()? as usize;
        if idx_count > MAX_CACHE_INDICES_PER_LOD {
            return Err(SceneCacheError::CorruptData(format!(
                "mesh index count {idx_count} exceeds cap {MAX_CACHE_INDICES_PER_LOD}"
            )));
        }
        let idx_mode = r.u8()?;
        let indices = match idx_mode {
            1 => {
                let total_bytes = idx_count
                    .checked_mul(2)
                    .ok_or_else(|| SceneCacheError::CorruptData("index byte size overflow".into()))?;
                let raw = r.take(total_bytes)?;
                let mut out = Vec::with_capacity(idx_count);
                let (chunks, _) = raw.as_chunks::<2>();
                for c in chunks {
                    out.push(u32::from(u16::from_le_bytes(*c)));
                }
                out
            }
            0 => {
                let total_bytes = idx_count
                    .checked_mul(4)
                    .ok_or_else(|| SceneCacheError::CorruptData("index byte size overflow".into()))?;
                let raw = r.take(total_bytes)?;
                let mut out = Vec::with_capacity(idx_count);
                let (chunks, _) = raw.as_chunks::<4>();
                for c in chunks {
                    out.push(u32::from_le_bytes(*c));
                }
                out
            }
            other => {
                return Err(SceneCacheError::CorruptData(format!(
                    "invalid index encoding mode {other}"
                )));
            }
        };

        lods.push(MeshLod {
            vertices,
            indices,
            sections,
            index_width,
            uv_set_count,
        });
    }
    Ok(MeshAsset {
        path,
        body_setup,
        lods,
    })
}

fn encode_scene_payload(scene: &Scene) -> Result<Vec<u8>, SceneCacheError> {
    encode_scene_payload_with_remap(scene, None)
}

fn encode_scene_payload_with_remap(
    scene: &Scene,
    pkg_remap: Option<&FixedHashMap<PackageId, PackageId>>,
) -> Result<Vec<u8>, SceneCacheError> {
    let map_pkg = |id: PackageId| -> Result<PackageId, SceneCacheError> {
        match pkg_remap {
            Some(m) => m.get(&id).copied().ok_or_else(|| {
                SceneCacheError::CorruptData(format!(
                    "unmapped PackageId {id} during scene serialization"
                ))
            }),
            None => Ok(id),
        }
    };
    let mut w = BinWriter::with_capacity(64 * 1024);
    w.str(&scene.map);

    // 1. Levels
    w.u32(scene.levels.len() as u32);
    for lvl in &scene.levels {
        w.str(&lvl.name);
        w.u32(map_pkg(lvl.package)?);
    }

    // 2. Placements
    w.u32(scene.placements.len() as u32);
    for (&key, p) in scene.placements.iter() {
        w.export_key(key);
        w.str(&p.path);
        w.str(&p.owner_class);
        w.str(&p.mesh);
        match p.pose {
            Pose::Attached { actor, component } => {
                w.u8(0);
                w.actor_pose(actor);
                w.component_pose(component);
            }
            Pose::Collection {
                matrix,
                scale3d,
                scale,
                scale_source,
            } => {
                w.u8(1);
                for &m in &matrix {
                    w.f32(m);
                }
                w.vec3_f32(scale3d);
                w.f32(scale);
                w.u8(match scale_source {
                    ScaleSource::Component => 0,
                    ScaleSource::CollectionTail => 1,
                });
            }
        }
        w.u8(u8::from(p.hidden.hidden_game) | (u8::from(p.hidden.owner_hidden) << 1));
        w.u32(p.materials.len() as u32);
        for mat in &p.materials {
            w.opt_str(mat);
        }
    }

    // 3. Interactive component states
    w.u32(scene.interactive_component_states.len() as u32);
    for (&key, st) in scene.interactive_component_states.iter() {
        w.export_key(key);
        w.str(&st.definition);
        match st.body_composition_index {
            Some(idx) => {
                w.u8(1);
                w.i32(idx);
            }
            None => w.u8(0),
        }
        w.bool(st.always_visible);
        w.u32(st.switch_conditions.len() as u32);
        for cond in &st.switch_conditions {
            w.str(&cond.switch_name);
            w.i32(cond.body_composition_index);
            w.i32(cond.required_value);
            w.i32(cond.initial_value);
        }
    }

    // 4. Interactive object sockets
    w.u32(scene.interactive_object_sockets.len() as u32);
    for sock in &scene.interactive_object_sockets {
        w.u32(sock.level);
        w.str(&sock.actor_path);
        w.str(&sock.definition);
        w.str(&sock.component_name);
        w.str(&sock.socket_name);
        w.actor_pose(sock.actor_pose);
        w.component_pose(sock.component_pose);
        w.vec3_f32(sock.world_location);
        w.rotator(sock.world_rotation);
        for row in &sock.world_affine.rows {
            for &c in row {
                w.f64(c);
            }
        }
        for &c in &sock.world_affine.translation {
            w.f64(c);
        }
    }

    // 5. Excluded components
    w.u32(scene.excluded.len() as u32);
    for (&key, ex) in scene.excluded.iter() {
        w.export_key(key);
        w.str(&ex.path);
        match &ex.reason {
            Exclusion::NoStaticMesh => w.u8(0),
            Exclusion::MissionItemPreview => w.u8(1),
            Exclusion::DuplicateComponent => w.u8(2),
            Exclusion::UnsupportedOwner(s) => {
                w.u8(3);
                w.str(s);
            }
            Exclusion::CollectionUnreadable(s) => {
                w.u8(4);
                w.str(s);
            }
            Exclusion::LoadFailed(s) => {
                w.u8(5);
                w.str(s);
            }
        }
    }

    // 6. Meshes
    w.u32(scene.meshes.len() as u32);
    for (path, mesh) in scene.meshes.iter() {
        w.str(path);
        match &mesh.holder {
            Some(h) => {
                w.u8(1);
                w.u32(map_pkg(h.package)?);
                w.str(&h.file);
                w.i32(h.export);
            }
            None => w.u8(0),
        }
        match &mesh.status {
            MeshStatus::Decoded(asset) => {
                w.u8(0);
                write_mesh_asset(&mut w, asset);
            }
            MeshStatus::NotYet(ny) => {
                w.u8(1);
                write_not_yet(&mut w, ny)?;
            }
            MeshStatus::Refused(err) => {
                w.u8(2);
                write_asset_error(&mut w, err)?;
            }
        }
        w.u32(mesh.section_materials.len() as u32);
        for sm in &mesh.section_materials {
            w.opt_str(sm);
        }
    }

    // 7. Materials
    w.u32(scene.materials.len() as u32);
    for (path, mat) in scene.materials.iter() {
        w.str(path);
        w.str(&mat.class);
        w.opt_str(&mat.parent);
        w.u32(mat.textures.len() as u32);
        for tex in &mat.textures {
            w.str(&tex.path);
            w.opt_str(&tex.parameter);
            w.u8(match tex.from {
                TextureSource::Instance => 0,
                TextureSource::Expression => 1,
            });
            w.u32(tex.depth);
        }
        w.u8(match mat.two_sided {
            None => 0,
            Some(false) => 1,
            Some(true) => 2,
        });
        match &mat.status {
            MaterialStatus::Read => w.u8(0),
            MaterialStatus::NotYet(ny) => {
                w.u8(1);
                write_not_yet(&mut w, ny)?;
            }
            MaterialStatus::Failed(reason) => {
                w.u8(2);
                w.str(reason);
            }
        }
    }

    // 8. Textures
    w.u32(scene.textures.len() as u32);
    for (path, tex) in scene.textures.iter() {
        w.str(path);
        w.str(&tex.class);
        match &tex.holder {
            Some(h) => {
                w.u8(1);
                w.u32(map_pkg(h.package)?);
                w.str(&h.file);
                w.i32(h.export);
            }
            None => w.u8(0),
        }
    }

    // 9. Player starts
    w.u32(scene.player_starts.len() as u32);
    for (&key, ps) in scene.player_starts.iter() {
        w.export_key(key);
        w.str(&ps.path);
        w.str(&ps.class);
        w.actor_pose(ps.pose);
    }

    // 10. Lights
    w.u32(scene.lights.len() as u32);
    for (cls, count) in scene.lights.iter() {
        w.str(cls);
        w.u32(count.total);
        w.u32(count.in_collections);
    }

    // 11. Terrains
    w.u32(scene.terrains.len() as u32);
    for (&key, tr) in scene.terrains.iter() {
        w.export_key(key);
        w.str(&tr.path);
        w.actor_pose(tr.pose);
        w.u32(tr.components);
    }

    // 12. Models (BSP)
    w.u32(scene.models.len() as u32);
    for (&level_idx, lm) in scene.models.iter() {
        w.u32(level_idx);
        w.u32(lm.models);
        w.u32(lm.components);
    }

    // 13. Gaps
    w.u32(scene.gaps.len() as u32);
    for gap in &scene.gaps {
        w.u8(match gap.part {
            GapPart::Mesh => 0,
            GapPart::Material => 1,
            GapPart::Texture => 2,
            GapPart::Terrain => 3,
            GapPart::Bsp => 4,
            GapPart::Collection => 5,
        });
        w.str(&gap.object);
        write_not_yet(&mut w, &gap.not_yet)?;
    }

    Ok(w.buf)
}

fn decode_scene_payload(bytes: &[u8], assets: SceneAssets) -> Result<Scene, SceneCacheError> {
    let mut r = BinReader::new(bytes);
    let map = r.str()?;

    // 1. Levels
    let level_count = r.read_count(MAX_CACHE_LEVELS, 8, "levels")?;
    let mut levels = Vec::with_capacity(level_count);
    for _ in 0..level_count {
        let name = r.str()?;
        let package = r.u32()?;
        levels.push(SceneLevel { name, package });
    }

    // 2. Placements
    let placement_count = r.read_count(MAX_CACHE_PLACEMENTS, 90, "placements")?;
    let mut placements = OrderedMap::new();
    for _ in 0..placement_count {
        let key = r.export_key()?;
        let path = r.str()?;
        let owner_class = r.str()?;
        let mesh = r.str()?;
        let pose = match r.u8()? {
            0 => Pose::Attached {
                actor: r.actor_pose()?,
                component: r.component_pose()?,
            },
            1 => {
                let mut matrix = [0.0f32; 16];
                for m in &mut matrix {
                    *m = r.f32()?;
                }
                let scale3d = r.vec3_f32()?;
                let scale = r.f32()?;
                let scale_source = match r.u8()? {
                    0 => ScaleSource::Component,
                    1 => ScaleSource::CollectionTail,
                    other => {
                        return Err(SceneCacheError::CorruptData(format!(
                            "invalid ScaleSource tag {other}"
                        )));
                    }
                };
                Pose::Collection {
                    matrix,
                    scale3d,
                    scale,
                    scale_source,
                }
            }
            other => {
                return Err(SceneCacheError::CorruptData(format!(
                    "invalid Pose tag {other}"
                )));
            }
        };
        let hidden_bits = r.u8()?;
        if hidden_bits > 3 {
            return Err(SceneCacheError::CorruptData(format!(
                "invalid HiddenFlags bits {hidden_bits}"
            )));
        }
        let hidden = HiddenFlags {
            hidden_game: (hidden_bits & 1) != 0,
            owner_hidden: (hidden_bits & 2) != 0,
        };
        let mat_count = r.read_count(MAX_CACHE_MAT_SLOTS, 1, "placement materials")?;
        let mut materials = Vec::with_capacity(mat_count);
        for _ in 0..mat_count {
            materials.push(r.opt_str()?);
        }
        placements.insert(
            key,
            Placement {
                path,
                owner_class,
                mesh,
                pose,
                hidden,
                materials,
            },
        );
    }

    // 3. Interactive component states
    let ics_count = r.read_count(MAX_CACHE_PLACEMENTS, 18, "interactive component states")?;
    let mut interactive_component_states = OrderedMap::new();
    for _ in 0..ics_count {
        let key = r.export_key()?;
        let definition = r.str()?;
        let body_composition_index = match r.u8()? {
            0 => None,
            1 => Some(r.i32()?),
            other => {
                return Err(SceneCacheError::CorruptData(format!(
                    "invalid body_composition_index tag {other}"
                )));
            }
        };
        let always_visible = r.bool()?;
        let cond_count = r.read_count(MAX_CACHE_SWITCH_CONDS, 16, "switch conditions")?;
        let mut switch_conditions = Vec::with_capacity(cond_count);
        for _ in 0..cond_count {
            switch_conditions.push(BodyCompositionSwitchCondition {
                switch_name: r.str()?,
                body_composition_index: r.i32()?,
                required_value: r.i32()?,
                initial_value: r.i32()?,
            });
        }
        interactive_component_states.insert(
            key,
            InteractiveComponentState {
                definition,
                body_composition_index,
                always_visible,
                switch_conditions,
            },
        );
    }

    // 4. Interactive object sockets
    let sock_count = r.read_count(MAX_CACHE_SOCKETS, 200, "interactive object sockets")?;
    let mut interactive_object_sockets = Vec::with_capacity(sock_count);
    for _ in 0..sock_count {
        let level = r.u32()?;
        let actor_path = r.str()?;
        let definition = r.str()?;
        let component_name = r.str()?;
        let socket_name = r.str()?;
        let actor_pose = r.actor_pose()?;
        let component_pose = r.component_pose()?;
        let world_location = r.vec3_f32()?;
        let world_rotation = r.rotator()?;
        let mut rows = [[0.0f64; 3]; 3];
        for row in &mut rows {
            for c in row {
                *c = r.f64()?;
            }
        }
        let translation = [r.f64()?, r.f64()?, r.f64()?];
        interactive_object_sockets.push(InteractiveObjectSocket {
            level,
            actor_path,
            definition,
            component_name,
            socket_name,
            actor_pose,
            component_pose,
            world_location,
            world_rotation,
            world_affine: crate::placement::Affine { rows, translation },
        });
    }

    // 5. Excluded
    let ex_count = r.read_count(MAX_CACHE_EXCLUDED, 13, "excluded components")?;
    let mut excluded = OrderedMap::new();
    for _ in 0..ex_count {
        let key = r.export_key()?;
        let path = r.str()?;
        let reason = match r.u8()? {
            0 => Exclusion::NoStaticMesh,
            1 => Exclusion::MissionItemPreview,
            2 => Exclusion::DuplicateComponent,
            3 => Exclusion::UnsupportedOwner(r.str()?),
            4 => Exclusion::CollectionUnreadable(r.str()?),
            5 => Exclusion::LoadFailed(r.str()?),
            other => {
                return Err(SceneCacheError::CorruptData(format!(
                    "invalid Exclusion tag {other}"
                )));
            }
        };
        excluded.insert(key, Excluded { path, reason });
    }

    // 6. Meshes
    let mesh_count = r.read_count(MAX_CACHE_MESHES, 10, "meshes")?;
    let mut meshes = OrderedMap::new();
    for _ in 0..mesh_count {
        let path = r.str()?;
        let holder = r.opt_holder()?;
        let status = match r.u8()? {
            0 => MeshStatus::Decoded(read_mesh_asset(&mut r)?),
            1 => MeshStatus::NotYet(read_not_yet(&mut r)?),
            2 => MeshStatus::Refused(read_asset_error(&mut r)?),
            other => {
                return Err(SceneCacheError::CorruptData(format!(
                    "invalid MeshStatus tag {other}"
                )));
            }
        };
        let sec_mat_count = r.read_count(MAX_CACHE_MAT_SLOTS, 1, "mesh section materials")?;
        let mut section_materials = Vec::with_capacity(sec_mat_count);
        for _ in 0..sec_mat_count {
            section_materials.push(r.opt_str()?);
        }
        meshes.insert(
            path,
            SceneMesh {
                holder,
                status,
                section_materials,
            },
        );
    }

    // 7. Materials
    let mat_count = r.read_count(MAX_CACHE_MATERIALS, 15, "materials")?;
    let mut materials = OrderedMap::new();
    for _ in 0..mat_count {
        let path = r.str()?;
        let class = r.str()?;
        let parent = r.opt_str()?;
        let tex_count = r.read_count(MAX_CACHE_MAT_TEXTURES, 10, "material textures")?;
        let mut textures = Vec::with_capacity(tex_count);
        for _ in 0..tex_count {
            let tpath = r.str()?;
            let parameter = r.opt_str()?;
            let from = match r.u8()? {
                0 => TextureSource::Instance,
                1 => TextureSource::Expression,
                other => {
                    return Err(SceneCacheError::CorruptData(format!(
                        "invalid TextureSource tag {other}"
                    )));
                }
            };
            let depth = r.u32()?;
            textures.push(MaterialTexture {
                path: tpath,
                parameter,
                from,
                depth,
            });
        }
        let two_sided = match r.u8()? {
            0 => None,
            1 => Some(false),
            2 => Some(true),
            other => {
                return Err(SceneCacheError::CorruptData(format!(
                    "invalid two_sided tag {other}"
                )));
            }
        };
        let status = match r.u8()? {
            0 => MaterialStatus::Read,
            1 => MaterialStatus::NotYet(read_not_yet(&mut r)?),
            2 => MaterialStatus::Failed(r.str()?),
            other => {
                return Err(SceneCacheError::CorruptData(format!(
                    "invalid MaterialStatus tag {other}"
                )));
            }
        };
        materials.insert(
            path,
            SceneMaterial {
                class,
                parent,
                textures,
                two_sided,
                status,
            },
        );
    }

    // 8. Textures
    let tex_count = r.read_count(MAX_CACHE_TEXTURES, 9, "textures")?;
    let mut textures = OrderedMap::new();
    for _ in 0..tex_count {
        let path = r.str()?;
        let class = r.str()?;
        let holder = r.opt_holder()?;
        textures.insert(path, SceneTexture { class, holder });
    }

    // 9. Player starts
    let ps_count = r.read_count(MAX_CACHE_PLAYER_STARTS, 56, "player starts")?;
    let mut player_starts = OrderedMap::new();
    for _ in 0..ps_count {
        let key = r.export_key()?;
        let path = r.str()?;
        let class = r.str()?;
        let pose = r.actor_pose()?;
        player_starts.insert(key, PlayerStart { path, class, pose });
    }

    // 10. Lights
    let light_count = r.read_count(MAX_CACHE_LIGHTS, 12, "lights")?;
    let mut lights = OrderedMap::new();
    for _ in 0..light_count {
        let cls = r.str()?;
        let total = r.u32()?;
        let in_collections = r.u32()?;
        lights.insert(
            cls,
            LightCount {
                total,
                in_collections,
            },
        );
    }

    // 11. Terrains
    let terrain_count = r.read_count(MAX_CACHE_TERRAINS, 56, "terrains")?;
    let mut terrains = OrderedMap::new();
    for _ in 0..terrain_count {
        let key = r.export_key()?;
        let path = r.str()?;
        let pose = r.actor_pose()?;
        let components = r.u32()?;
        terrains.insert(
            key,
            TerrainActor {
                path,
                pose,
                components,
            },
        );
    }

    // 12. Models
    let model_count = r.read_count(MAX_CACHE_MODELS, 12, "models")?;
    let mut models = OrderedMap::new();
    for _ in 0..model_count {
        let level_idx = r.u32()?;
        let m_count = r.u32()?;
        let c_count = r.u32()?;
        models.insert(
            level_idx,
            LevelModels {
                models: m_count,
                components: c_count,
            },
        );
    }

    // 13. Gaps
    let gap_count = r.read_count(MAX_CACHE_GAPS, 10, "gaps")?;
    let mut gaps = Vec::with_capacity(gap_count);
    for _ in 0..gap_count {
        let part = match r.u8()? {
            0 => GapPart::Mesh,
            1 => GapPart::Material,
            2 => GapPart::Texture,
            3 => GapPart::Terrain,
            4 => GapPart::Bsp,
            5 => GapPart::Collection,
            other => {
                return Err(SceneCacheError::CorruptData(format!(
                    "invalid GapPart tag {other}"
                )));
            }
        };
        let object = r.str()?;
        let not_yet = read_not_yet(&mut r)?;
        gaps.push(Gap {
            part,
            object,
            not_yet,
        });
    }

    r.finish()?;
    Ok(Scene {
        map,
        assets,
        levels,
        placements,
        interactive_component_states,
        interactive_object_sockets,
        excluded,
        meshes,
        materials,
        textures,
        player_starts,
        lights,
        terrains,
        models,
        gaps,
    })
}

#[cfg(test)]
mod disk_cache_tests {
    use super::*;
    use ow_package::testkit::reflect::Declarations;
    use ow_package::testkit::{Export, PackageBuilder, ints, words};
    use std::fmt::Write as _;

    struct DebugDigest {
        hash: u64,
        bytes: u64,
    }

    impl DebugDigest {
        fn of(value: &dyn fmt::Debug) -> (u64, u64) {
            let mut d = Self {
                hash: 0xcbf2_9ce4_8422_2325,
                bytes: 0,
            };
            let _ = write!(d, "{value:?}");
            (d.hash, d.bytes)
        }
    }

    impl fmt::Write for DebugDigest {
        fn write_str(&mut self, s: &str) -> fmt::Result {
            for b in s.bytes() {
                self.hash ^= u64::from(b);
                self.hash = self.hash.wrapping_mul(0x0100_0000_01b3);
            }
            self.bytes += s.len() as u64;
            Ok(())
        }
    }

    struct ScratchDir(PathBuf);

    impl ScratchDir {
        fn new(label: &str) -> Self {
            static SEQ: AtomicU64 = AtomicU64::new(0);
            let n = SEQ.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "ow-scene-disk-cache-{label}-{}-{n}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("create scratch dir");
            Self(dir)
        }
    }

    impl Drop for ScratchDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn f32s(values: &[f32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    fn synthetic_mesh_bytes(p: &mut PackageBuilder, material: i32, scale: f32) -> Vec<u8> {
        let mut native = vec![0u8; 28 + 4 + 24];
        native.extend(words(&[6, 0, 8, 0, 18, 0, 0, 0, 1]));
        native.extend(words(&[0, 0, 0, 0, 1]));
        native.extend(material.to_le_bytes());
        native.extend(words(&[0, 0, 1, 0, 1, 0, 2, 0, 0]));
        native.push(0);
        native.extend(words(&[12, 3, 12, 3]));
        native.extend(f32s(&[0.0, 0.0, 0.0, scale, 0.0, 0.0, 0.0, scale, 0.0]));
        native.extend(words(&[1, 16, 3, 1, 16, 3]));
        for v in 0..3u32 {
            native.extend([255, 128, 128, 255, 128, 128, 255, 255]);
            native.extend(f32s(&[v as f32 * 0.5, 0.25]));
        }
        native.extend(words(&[0, 0]));
        native.extend(words(&[3, 2, 3]));
        for i in 0..3u16 {
            native.extend(i.to_le_bytes());
        }
        let mut out = ints(&[0]);
        out.extend(p.none());
        out.extend(native);
        out
    }

    fn build_synthetic_map_fixture(root: &Path, loc_x: f32, extra_pad: usize) {
        let core = {
            let mut d = Declarations::new(&["Float", "Int"]);
            let object = d.cls("Object", 0);
            d.default_object(object, "Object");
            let vector = d.struct_in(object, "Vector", 0, None);
            for f in ["Z", "Y", "X"] {
                d.prop("Float", vector, f, 0);
            }
            let rotator = d.struct_in(object, "Rotator", 0, None);
            for f in ["Roll", "Yaw", "Pitch"] {
                d.prop("Int", rotator, f, 0);
            }
            let component = d.cls("Component", object);
            d.default_object(component, "Component");
            let package = d.cls("Package", object);
            d.default_object(package, "Package");
            d.build()
        };
        let engine = {
            let mut d = Declarations::new(&["Bool", "Float", "Struct", "Object", "Array", "Name"]);
            let core_imp = d.p.add_import("Core", "Package", 0, "Core");
            let object = d.p.add_import("Core", "Class", core_imp, "Object");
            let component = d.p.add_import("Core", "Class", core_imp, "Component");
            let vector = d.p.add_import("Core", "ScriptStruct", object, "Vector");
            let rotator = d.p.add_import("Core", "ScriptStruct", object, "Rotator");
            let one = f32s(&[1.0, 1.0, 1.0]);

            let actor = d.cls("Actor", object);
            d.prop("Struct", actor, "Location", vector);
            d.prop("Struct", actor, "Rotation", rotator);
            d.prop("Float", actor, "DrawScale", 0);
            d.prop("Struct", actor, "DrawScale3D", vector);
            d.prop("Bool", actor, "bHidden", 0);
            let mut cdo = ints(&[0]);
            cdo.extend(d.p.float_tag("DrawScale", 1.0));
            cdo.extend(d.p.struct_tag("DrawScale3D", "Vector", &one));
            cdo.extend_from_slice(&d.none);
            d.p.add_export(actor, "Default__Actor", cdo);

            let actor_component = d.cls("ActorComponent", component);
            d.default_object(actor_component, "ActorComponent");
            let primitive = d.cls("PrimitiveComponent", actor_component);
            for flag in DUPLICATE_FLAGS {
                d.prop("Bool", primitive, flag, 0);
            }
            d.prop("Struct", primitive, "Translation", vector);
            d.prop("Struct", primitive, "Rotation", rotator);
            d.prop("Float", primitive, "Scale", 0);
            d.prop("Struct", primitive, "Scale3D", vector);
            let mut cdo = ints(&[0]);
            cdo.extend(d.p.float_tag("Scale", 1.0));
            cdo.extend(d.p.struct_tag("Scale3D", "Vector", &one));
            cdo.extend_from_slice(&d.none);
            d.p.add_export(primitive, "Default__PrimitiveComponent", cdo);

            let smc = d.cls("StaticMeshComponent", primitive);
            d.prop("Object", smc, "StaticMesh", object);
            d.array_of(smc, "Materials", "Object", object);
            d.default_object(smc, "StaticMeshComponent");

            let streaming = d.cls("LevelStreaming", object);
            d.prop("Name", streaming, "PackageName", 0);
            d.default_object(streaming, "LevelStreaming");
            for (name, super_ref) in [
                ("StaticMeshActor", actor),
                ("PlayerStart", actor),
                ("LightComponent", actor_component),
                ("Terrain", actor),
                ("Level", object),
                ("World", object),
            ] {
                let cls = d.cls(name, super_ref);
                d.default_object(cls, name);
            }
            let mat_if = d.cls("MaterialInterface", object);
            d.default_object(mat_if, "MaterialInterface");
            let mat = d.cls("Material", mat_if);
            d.array_of(mat, "Expressions", "Object", object);
            d.default_object(mat, "Material");
            let mat_inst = d.cls("MaterialInstance", mat_if);
            d.prop("Object", mat_inst, "Parent", mat_if);
            d.default_object(mat_inst, "MaterialInstance");
            d.build()
        };

        let mut p = PackageBuilder::new_empty();
        let core_imp = p.add_import("Core", "Package", 0, "Core");
        let eng_imp = p.add_import("Core", "Package", 0, "Engine");
        let pkg_cls = p.add_import("Core", "Class", core_imp, "Package");
        let world_cls = p.add_import("Core", "Class", eng_imp, "World");
        let level_cls = p.add_import("Core", "Class", eng_imp, "Level");
        let sma_cls = p.add_import("Core", "Class", eng_imp, "StaticMeshActor");
        let smc_cls = p.add_import("Core", "Class", eng_imp, "StaticMeshComponent");
        let sm_cls = p.add_import("Core", "Class", eng_imp, "StaticMesh");
        let mat_cls = p.add_import("Core", "Class", eng_imp, "Material");
        let ps_cls = p.add_import("Core", "Class", eng_imp, "PlayerStart");

        let add = |p: &mut PackageBuilder, cls: i32, name: &str, outer: i32, data: Vec<u8>| {
            let mut e = Export::new(cls, name, data);
            e.outer = outer;
            p.add_export_with(e)
        };
        let empty = |p: &mut PackageBuilder| {
            let mut b = vec![0u8; 4];
            b.extend(p.none());
            b
        };
        let world_data = empty(&mut p);
        let world = add(&mut p, world_cls, "TheWorld", 0, world_data);
        let level_data = empty(&mut p);
        let level = add(&mut p, level_cls, "PersistentLevel", world, level_data);

        let group_data = empty(&mut p);
        let group = add(&mut p, pkg_cls, "CacheSynth", 0, group_data);
        let mut mat_data = empty(&mut p);
        mat_data.extend(vec![0u8; extra_pad]);
        let mat = add(&mut p, mat_cls, "Mat_Cache", group, mat_data);
        let mesh_data = synthetic_mesh_bytes(&mut p, mat, 42.0);
        let mesh = add(&mut p, sm_cls, "Mesh_Cache", group, mesh_data);

        let mut actor_data = vec![0u8; 26];
        actor_data.extend(p.struct_tag("Location", "Vector", &f32s(&[loc_x, 20.0, 30.0])));
        actor_data.extend(p.none());
        let actor = add(&mut p, sma_cls, "StaticMeshActor_0", level, actor_data);
        let mut comp_data = vec![0u8; 8];
        comp_data.extend(p.object_tag("StaticMesh", mesh));
        comp_data.extend(p.none());
        add(&mut p, smc_cls, "StaticMeshComponent_0", actor, comp_data);

        let mut ps_data = vec![0u8; 26];
        ps_data.extend(p.struct_tag("Location", "Vector", &f32s(&[0.0, 0.0, 100.0])));
        ps_data.extend(p.none());
        add(&mut p, ps_cls, "PlayerStart_0", level, ps_data);

        let map_bytes = p.build();

        std::fs::create_dir_all(root).expect("create cooked dir");
        std::fs::write(root.join("Core.upk"), core).expect("write Core.upk");
        std::fs::write(root.join("Engine.upk"), engine).expect("write Engine.upk");
        std::fs::write(root.join("CacheMap_P.upk"), map_bytes).expect("write CacheMap_P.upk");
    }

    #[test]
    fn scene_payload_binary_roundtrip_preserves_every_field_bit_for_bit() {
        assert!(
            Scene::default_cache_dir().is_none(),
            "default auto-cache dir must be disabled under cfg(test)"
        );

        let mut scene = Scene::empty("SynthAll_P", SceneAssets::new("unused_tfc_root"));
        scene.levels.push(SceneLevel {
            name: "SynthAll_P".into(),
            package: 0,
        });
        scene.levels.push(SceneLevel {
            name: "SynthAll_Sub".into(),
            package: 3,
        });
        scene.placements.insert(
            ExportKey { level: 0, export: 10 },
            Placement {
                path: "TheWorld.PersistentLevel.SMA_0.SMC_0".into(),
                owner_class: "Engine.StaticMeshActor".into(),
                mesh: "Pkg.MeshA".into(),
                pose: Pose::Attached {
                    actor: ActorPose {
                        location: [1.5, -2.25, 3.75],
                        rotation: Rotator::new(100, -200, 300),
                        draw_scale: 1.25,
                        draw_scale3d: [1.0, 2.0, 0.5],
                    },
                    component: ComponentPose {
                        translation: [0.0, 4.0, -8.0],
                        rotation: Rotator::new(0, 16384, 0),
                        scale: 0.75,
                        scale3d: [1.0, 1.0, 1.0],
                    },
                },
                hidden: HiddenFlags {
                    hidden_game: true,
                    owner_hidden: false,
                },
                materials: vec![Some("Pkg.MatA".into()), None],
            },
        );
        scene.placements.insert(
            ExportKey { level: 1, export: 22 },
            Placement {
                path: "TheWorld.PersistentLevel.SMCA_0.SMC_1".into(),
                owner_class: "Engine.StaticMeshCollectionActor".into(),
                mesh: "Pkg.MeshB".into(),
                pose: Pose::Collection {
                    matrix: [
                        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 10.0, 20.0,
                        30.0, 1.0,
                    ],
                    scale3d: [1.5, 1.5, 1.5],
                    scale: 2.0,
                    scale_source: ScaleSource::CollectionTail,
                },
                hidden: HiddenFlags {
                    hidden_game: false,
                    owner_hidden: true,
                },
                materials: Vec::new(),
            },
        );
        scene.interactive_component_states.insert(
            ExportKey { level: 0, export: -1 },
            InteractiveComponentState {
                definition: "Pkg.DefLocker".into(),
                body_composition_index: Some(4),
                always_visible: false,
                switch_conditions: vec![BodyCompositionSwitchCondition {
                    switch_name: "Glow".into(),
                    body_composition_index: 2,
                    required_value: 1,
                    initial_value: 1,
                }],
            },
        );
        scene.interactive_object_sockets.push(InteractiveObjectSocket {
            level: 0,
            actor_path: "TheWorld.PersistentLevel.WIO_0".into(),
            definition: "Pkg.DefLocker".into(),
            component_name: "SocketComponent_0".into(),
            socket_name: "Item1".into(),
            actor_pose: ActorPose {
                location: [10.0, 20.0, 30.0],
                rotation: Rotator::new(0, 8192, 0),
                draw_scale: 1.0,
                draw_scale3d: [1.0; 3],
            },
            component_pose: ComponentPose {
                translation: [1.0, 2.0, 3.0],
                rotation: Rotator::default(),
                scale: 1.0,
                scale3d: [1.0; 3],
            },
            world_location: [11.0, 22.0, 33.0],
            world_rotation: Rotator::new(0, 8192, 0),
            world_affine: crate::placement::Affine::IDENTITY,
        });
        scene.excluded.insert(
            ExportKey { level: 0, export: 50 },
            Excluded {
                path: "TheWorld.PersistentLevel.Ex_0".into(),
                reason: Exclusion::UnsupportedOwner("Engine.KActor".into()),
            },
        );
        scene.meshes.insert(
            "Pkg.MeshA".into(),
            SceneMesh {
                holder: Some(Holder {
                    package: 0,
                    file: "SynthAll_P".into(),
                    export: 7,
                }),
                status: MeshStatus::Decoded(MeshAsset {
                    path: "Pkg.MeshA".into(),
                    body_setup: 9,
                    lods: vec![
                        MeshLod {
                            vertices: vec![
                                MeshVertex {
                                    position: [0.0, 0.0, 0.0],
                                    normal: [0.0, 0.0, 1.0],
                                    uvs: vec![[0.0, 0.0]],
                                    color: [0; 4],
                                    has_color: false,
                                },
                                MeshVertex {
                                    position: [10.0, 0.0, 0.0],
                                    normal: [0.0, 0.0, 1.0],
                                    uvs: vec![[1.0, 0.0]],
                                    color: [0; 4],
                                    has_color: false,
                                },
                                MeshVertex {
                                    position: [0.0, 10.0, 0.0],
                                    normal: [0.0, 0.0, 1.0],
                                    uvs: vec![[0.0, 1.0]],
                                    color: [0; 4],
                                    has_color: false,
                                },
                            ],
                            indices: vec![0, 1, 2],
                            sections: vec![MeshSection {
                                material: 5,
                                material_path: "Pkg.MatA".into(),
                                enable_collision: true,
                                first_index: 0,
                                face_count: 1,
                                min_vertex: 0,
                                max_vertex: 2,
                            }],
                            index_width: 2,
                            uv_set_count: 1,
                        },
                        MeshLod {
                            vertices: vec![MeshVertex {
                                position: [1.0, 2.0, 3.0],
                                normal: [0.0, 1.0, 0.0],
                                uvs: vec![[0.1, 0.2], [0.3, 0.4]],
                                color: [10, 20, 30, 255],
                                has_color: true,
                            }],
                            indices: vec![70_000, 70_001, 70_002],
                            sections: Vec::new(),
                            index_width: 4,
                            uv_set_count: 2,
                        },
                    ],
                }),
                section_materials: vec![Some("Pkg.MatA".into())],
            },
        );
        scene.meshes.insert(
            "Pkg.MeshB".into(),
            SceneMesh {
                holder: Some(Holder {
                    package: 3,
                    file: "SynthAll_Sub".into(),
                    export: 11,
                }),
                status: MeshStatus::Refused(AssetError::LodCount),
                section_materials: Vec::new(),
            },
        );
        scene.meshes.insert(
            "Pkg.MeshMissing".into(),
            SceneMesh {
                holder: None,
                status: MeshStatus::NotYet(no_holder("StaticMesh")),
                section_materials: Vec::new(),
            },
        );
        scene.materials.insert(
            "Pkg.MatA".into(),
            SceneMaterial {
                class: "Engine.MaterialInstanceConstant".into(),
                parent: Some("Pkg.Master".into()),
                textures: vec![
                    MaterialTexture {
                        path: "Pkg.TexDif".into(),
                        parameter: Some("Diffuse".into()),
                        from: TextureSource::Instance,
                        depth: 0,
                    },
                    MaterialTexture {
                        path: "Pkg.TexExpr".into(),
                        parameter: None,
                        from: TextureSource::Expression,
                        depth: 1,
                    },
                ],
                two_sided: Some(true),
                status: MaterialStatus::Read,
            },
        );
        scene.textures.insert(
            "Pkg.TexDif".into(),
            SceneTexture {
                class: "Engine.Texture2D".into(),
                holder: Some(Holder {
                    package: 0,
                    file: "SynthAll_P".into(),
                    export: 99,
                }),
            },
        );
        scene.player_starts.insert(
            ExportKey { level: 0, export: 3 },
            PlayerStart {
                path: "TheWorld.PersistentLevel.PlayerStart_0".into(),
                class: "Engine.PlayerStart".into(),
                pose: ActorPose {
                    location: [0.0, 0.0, 120.0],
                    rotation: Rotator::new(0, 4096, 0),
                    draw_scale: 1.0,
                    draw_scale3d: [1.0; 3],
                },
            },
        );
        scene.lights.insert(
            "Engine.PointLightComponent".into(),
            LightCount {
                total: 12,
                in_collections: 4,
            },
        );
        scene.terrains.insert(
            ExportKey { level: 1, export: 8 },
            TerrainActor {
                path: "TheWorld.PersistentLevel.Terrain_0".into(),
                pose: ActorPose {
                    location: [-1024.0, -1024.0, 0.0],
                    rotation: Rotator::default(),
                    draw_scale: 1.0,
                    draw_scale3d: [256.0, 256.0, 256.0],
                },
                components: 4,
            },
        );
        scene.models.insert(
            0,
            LevelModels {
                models: 1,
                components: 6,
            },
        );
        scene.gaps.push(Gap {
            part: GapPart::Terrain,
            object: "SynthAll_Sub:TheWorld.PersistentLevel.Terrain_0".into(),
            not_yet: NotYet::layer_absent(
                "terrain height and layer data",
                "an ow-assets Terrain reader",
                RECORD,
            ),
        });

        let encoded = scene.serialize_binary().expect("serialize_binary");
        let decoded = Scene::deserialize_binary(&encoded, SceneAssets::new("unused_tfc_root"))
            .expect("deserialize_binary");
        assert_eq!(decoded, scene);
        assert_eq!(DebugDigest::of(&decoded), DebugDigest::of(&scene));
    }

    #[test]
    fn scene_disk_cache_cold_warm_stale_invalidation_and_corruption_recovery() {
        let scratch = ScratchDir::new("e2e");
        let cooked = scratch.0.join("cooked");
        let cache_dir = scratch.0.join("cache");
        build_synthetic_map_fixture(&cooked, 123.0, 0);

        let map = PackageName::parse("CacheMap_P").expect("map name");
        let load_with = |cooked_dir: &Path, cdir: &Path| {
            let mut defs = DefStore::open(
                cooked_dir.to_path_buf(),
                IdentityPolicy::FirstInScanOrder,
                ParityMode::Off,
            )
            .expect("DefStore::open");
            let mut space = ObjectSpace::new();
            let assets = SceneAssets::new(cooked_dir);
            let (scene, hit) =
                Scene::load_at_with_cache_status(&mut defs, &mut space, &assets, &map, None, Some(cdir))
                    .expect("load_at_with_cache_status");
            (scene, defs, hit)
        };

        // 1. Cold load populates disk cache atomically with zero leftover `.tmp.` files.
        let (cold_scene, _defs_cold, hit1) = load_with(&cooked, &cache_dir);
        assert!(!hit1, "first load must miss and write cache");
        let cache_files: Vec<PathBuf> = std::fs::read_dir(&cache_dir)
            .expect("read cache_dir")
            .filter_map(|e| e.ok().map(|d| d.path()))
            .collect();
        assert_eq!(cache_files.len(), 1, "expected exactly 1 .owscene file, got {cache_files:?}");
        assert!(
            cache_files[0]
                .extension()
                .is_some_and(|e| e == "owscene"),
            "unexpected cache file extension: {:?}",
            cache_files[0]
        );
        let cache_file = cache_files[0].clone();

        // 2. Warm load hits cache with bit-identical Scene + exact Debug digest + valid DefStore handles.
        let (warm_scene, defs_warm, hit2) = load_with(&cooked, &cache_dir);
        assert!(hit2, "second load must hit validated binary disk cache");
        assert_eq!(warm_scene, cold_scene);
        assert_eq!(DebugDigest::of(&warm_scene), DebugDigest::of(&cold_scene));
        assert_eq!(
            warm_scene.source_fingerprint(&defs_warm),
            cold_scene.source_fingerprint(&_defs_cold),
            "source_fingerprint must match across cold and warm cached loads"
        );
        // Verify hydrated PackageIds actually index valid packages in defs_warm.
        for lvl in &warm_scene.levels {
            assert_eq!(defs_warm.packages().get(lvl.package).name, lvl.name);
        }
        for mesh in warm_scene.meshes.values() {
            if let Some(h) = &mesh.holder {
                assert_eq!(defs_warm.packages().get(h.package).name, h.file);
            }
        }

        // Also test convenience `Scene::load_at_cached` API.
        let (conv_scene, _conv_defs, _conv_space) =
            Scene::load_at_cached(&cooked, "CacheMap_P", Some(&cache_dir)).expect("load_at_cached");
        assert_eq!(conv_scene, cold_scene);

        // 3. Same-size in-place modification on small file (<= 256 KiB) invalidates via FNV-1a even if mtime ties!
        build_synthetic_map_fixture(&cooked, 777.0, 0);
        let (rebuilt_same_size, _, hit3) = load_with(&cooked, &cache_dir);
        assert!(!hit3, "in-place same-size UPK rewrite must invalidate via small-file FNV-1a");
        let loc_x = match rebuilt_same_size.placements.values().next().unwrap().pose {
            Pose::Attached { actor, .. } => actor.location[0],
            _ => panic!("expected Attached pose"),
        };
        assert_eq!(loc_x, 777.0);
        let (warm_after_rewrite, _, hit4) = load_with(&cooked, &cache_dir);
        assert!(hit4, "updated cache must hit after rewrite");
        assert_eq!(warm_after_rewrite, rebuilt_same_size);

        // 4. Size-changing modification invalidates cleanly.
        build_synthetic_map_fixture(&cooked, 999.0, 64);
        let (rebuilt_bigger, _, hit5) = load_with(&cooked, &cache_dir);
        assert!(!hit5, "resized source UPK must invalidate cache");
        let loc_x2 = match rebuilt_bigger.placements.values().next().unwrap().pose {
            Pose::Attached { actor, .. } => actor.location[0],
            _ => panic!("expected Attached pose"),
        };
        assert_eq!(loc_x2, 999.0);

        // 5. Corruption recovery: bit-flip in payload, truncation, bad magic, and forged-checksum absurd count.
        let good_bytes = std::fs::read(&cache_file).expect("read good cache");

        // 5a. Bit flip inside payload.
        let mut flipped = good_bytes.clone();
        let last_idx = flipped.len() - 1;
        flipped[last_idx] ^= 0x80;
        std::fs::write(&cache_file, &flipped).expect("write flipped");
        let (healed_1, _, hit_flip) = load_with(&cooked, &cache_dir);
        assert!(!hit_flip, "bit-flipped payload must miss and heal");
        assert_eq!(healed_1, rebuilt_bigger);

        // 5b. Truncated file.
        std::fs::write(&cache_file, &good_bytes[..24]).expect("write truncated");
        let (healed_2, _, hit_trunc) = load_with(&cooked, &cache_dir);
        assert!(!hit_trunc, "truncated cache must miss and heal");
        assert_eq!(healed_2, rebuilt_bigger);

        // 5c. Forged-checksum bogus count must fail cleanly via bounded allocation guard without OOM/panic.
        let mut bogus_payload = Vec::new();
        bogus_payload.extend_from_slice(&0u32.to_le_bytes()); // empty map string
        bogus_payload.extend_from_slice(&u32::MAX.to_le_bytes()); // absurd level count
        assert!(matches!(
            Scene::deserialize_binary(&bogus_payload, SceneAssets::new(&cooked)),
            Err(SceneCacheError::CorruptData(_))
        ));

        // 5d. Verify healed cache hits again cleanly.
        let (final_warm, _, hit_final) = load_with(&cooked, &cache_dir);
        assert!(hit_final, "healed cache must hit cleanly");
        assert_eq!(final_warm, rebuilt_bigger);
    }

    #[test]
    #[ignore = "requires local Borderlands 2 installation (OPENWILLOW_BL2 / OW_BL2_ROOT / Steam default)"]
    fn real_install_glacial_scene_and_collision_disk_cache_cold_vs_warm_benchmark() {
        use crate::movement::collide::{CollisionWorld, Shape};
        use crate::movement::level::{self, CollisionOptions};
        use std::time::Instant;

        let cooked = std::env::var_os("OW_BL2_ROOT")
            .or_else(|| std::env::var_os("OPENWILLOW_BL2"))
            .map(PathBuf::from)
            .and_then(|r| ow_core::install::cooked_or_join(&r).ok())
            .or_else(|| {
                [
                    r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2",
                    r"D:\SteamLibrary\steamapps\common\Borderlands 2",
                ]
                .into_iter()
                .find_map(|p| ow_core::install::cooked_or_join(Path::new(p)).ok())
            })
            .expect("local Borderlands 2 CookedPCConsole directory not found");

        let scratch = ScratchDir::new("glacial-bench");
        let scene_cache_dir = scratch.0.join("scene_v1");
        let coll_cache_path = scratch.0.join("collision_v1").join("glacial_p.owcbvh");
        let map = PackageName::parse("Glacial_P").expect("parse Glacial_P");
        let map_file = ow_core::install::resolve(&cooked, "Glacial_P.upk")
            .expect("resolve Glacial_P.upk");

        // --- 1. COLD Scene::load_at (empty Package::load cache & empty disk cache) ---
        Package::clear_load_cache();
        ow_package::PackageStore::clear_global_index_cache();
        DefStore::clear_file_index_cache();

        let t_defs_cold = Instant::now();
        let mut defs_cold = DefStore::open(
            cooked.clone(),
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .expect("DefStore::open cold");
        let defs_open_cold_ms = t_defs_cold.elapsed().as_secs_f64() * 1000.0;

        let t_cold_scene = Instant::now();
        let mut space_cold = ObjectSpace::new();
        let assets = SceneAssets::new(cooked.clone());
        let (scene_cold, hit_cold) = Scene::load_at_with_cache_status(
            &mut defs_cold,
            &mut space_cold,
            &assets,
            &map,
            map_file.as_deref(),
            Some(&scene_cache_dir),
        )
        .expect("cold Scene::load_at Glacial_P");
        let cold_scene_ms = t_cold_scene.elapsed().as_secs_f64() * 1000.0;
        assert!(!hit_cold, "cold run must miss disk cache");

        let (cold_debug_digest, cold_debug_bytes) = DebugDigest::of(&scene_cold);
        let cold_canonical = scene_cold
            .canonical_digest(&defs_cold)
            .expect("cold canonical_digest");
        let source_fp = scene_cold
            .source_fingerprint(&defs_cold)
            .expect("Glacial_P source_fingerprint");

        // --- 2. COLD CollisionWorld build (full_play) ---
        let coll_opts = CollisionOptions::full_play(Vec::new());
        let t_cold_coll = Instant::now();
        let (coll_cold, coll_hit_cold) =
            CollisionWorld::load_or_build_cached_with_status(&coll_cache_path, source_fp, || {
                level::build_with_options(&scene_cold, &mut defs_cold, &mut space_cold, &coll_opts)
                    .world
            });
        let cold_coll_ms = t_cold_coll.elapsed().as_secs_f64() * 1000.0;
        assert!(!coll_hit_cold, "cold collision run must miss disk cache");

        // --- 3. WARM Scene::load_at (in-process warm Package::load cache) ---
        let t_defs_inproc = Instant::now();
        let mut defs_warm_inproc = DefStore::open(
            cooked.clone(),
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .expect("DefStore::open warm inproc");
        let defs_open_inproc_ms = t_defs_inproc.elapsed().as_secs_f64() * 1000.0;
        let t_warm_scene_inproc = Instant::now();
        let mut space_warm_inproc = ObjectSpace::new();
        let (scene_warm_inproc, hit_warm_inproc) = Scene::load_at_with_cache_status(
            &mut defs_warm_inproc,
            &mut space_warm_inproc,
            &assets,
            &map,
            map_file.as_deref(),
            Some(&scene_cache_dir),
        )
        .expect("warm inproc Scene::load_at Glacial_P");
        let warm_scene_inproc_ms = t_warm_scene_inproc.elapsed().as_secs_f64() * 1000.0;
        assert!(hit_warm_inproc, "warm in-process run must hit disk cache");

        // --- 4. WARM Scene::load_at (FRESH-PROCESS simulation: Package::load cache CLEARED!) ---
        Package::clear_load_cache();
        ow_package::PackageStore::clear_global_index_cache();
        DefStore::clear_file_index_cache();

        let t_defs_fresh = Instant::now();
        let mut defs_warm_fresh = DefStore::open(
            cooked.clone(),
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .expect("DefStore::open warm fresh");
        let defs_open_fresh_ms = t_defs_fresh.elapsed().as_secs_f64() * 1000.0;
        let t_warm_scene_fresh = Instant::now();
        let mut space_warm_fresh = ObjectSpace::new();
        let (scene_warm_fresh, hit_warm_fresh) = Scene::load_at_with_cache_status(
            &mut defs_warm_fresh,
            &mut space_warm_fresh,
            &assets,
            &map,
            map_file.as_deref(),
            Some(&scene_cache_dir),
        )
        .expect("warm fresh Scene::load_at Glacial_P");
        let warm_scene_fresh_ms = t_warm_scene_fresh.elapsed().as_secs_f64() * 1000.0;
        assert!(hit_warm_fresh, "warm fresh-process run must hit disk cache");

        // --- 5. WARM CollisionWorld load from binary SAH-BVH disk cache ---
        let source_fp_warm = scene_warm_fresh
            .source_fingerprint(&defs_warm_fresh)
            .expect("warm Glacial_P source_fingerprint");
        assert_eq!(
            source_fp_warm, source_fp,
            "Glacial_P source_fingerprint must stay identical across cold and warm Scene loads"
        );
        let t_warm_coll = Instant::now();
        let (coll_warm, coll_hit_warm) =
            CollisionWorld::load_or_build_cached_with_status(&coll_cache_path, source_fp_warm, || {
                panic!("warm collision load must hit disk cache")
            });
        let warm_coll_ms = t_warm_coll.elapsed().as_secs_f64() * 1000.0;
        assert!(coll_hit_warm, "warm collision run must hit disk cache");

        // --- 6. Verify bit-for-bit Scene equivalence, canonical digest, downstream reads, and 2,000 traces ---
        let assert_scene_equivalent = |label: &str, warm: &Scene, defs_w: &DefStore| {
            assert_eq!(warm.map, scene_cold.map, "{label}: map mismatch");
            assert_eq!(warm.assets, scene_cold.assets, "{label}: assets mismatch");
            assert_eq!(warm.placements, scene_cold.placements, "{label}: placements mismatch");
            assert_eq!(
                warm.interactive_component_states,
                scene_cold.interactive_component_states,
                "{label}: interactive_component_states mismatch"
            );
            assert_eq!(
                warm.interactive_object_sockets,
                scene_cold.interactive_object_sockets,
                "{label}: interactive_object_sockets mismatch"
            );
            assert_eq!(warm.excluded, scene_cold.excluded, "{label}: excluded mismatch");
            assert_eq!(warm.materials, scene_cold.materials, "{label}: materials mismatch");
            assert_eq!(warm.player_starts, scene_cold.player_starts, "{label}: player_starts mismatch");
            assert_eq!(warm.lights, scene_cold.lights, "{label}: lights mismatch");
            assert_eq!(warm.terrains, scene_cold.terrains, "{label}: terrains mismatch");
            assert_eq!(warm.models, scene_cold.models, "{label}: models mismatch");
            assert_eq!(warm.gaps, scene_cold.gaps, "{label}: gaps mismatch");

            assert_eq!(warm.levels.len(), scene_cold.levels.len(), "{label}: levels len");
            for (wl, cl) in warm.levels.iter().zip(&scene_cold.levels) {
                assert_eq!(wl.name, cl.name, "{label}: level name mismatch");
                assert_eq!(
                    defs_w.packages().get(wl.package).source,
                    defs_cold.packages().get(cl.package).source,
                    "{label}: level {} source path mismatch",
                    cl.name
                );
            }
            assert_eq!(warm.meshes.len(), scene_cold.meshes.len(), "{label}: meshes len");
            for ((wk, wm), (ck, cm)) in warm.meshes.iter().zip(scene_cold.meshes.iter()) {
                assert_eq!(wk, ck, "{label}: mesh key order mismatch");
                assert_eq!(wm.status, cm.status, "{label}: mesh {ck} status/geometry mismatch");
                assert_eq!(
                    wm.section_materials, cm.section_materials,
                    "{label}: mesh {ck} section_materials mismatch"
                );
                match (&wm.holder, &cm.holder) {
                    (Some(wh), Some(ch)) => {
                        assert_eq!(wh.file, ch.file, "{label}: mesh {ck} holder file");
                        assert_eq!(wh.export, ch.export, "{label}: mesh {ck} holder export");
                        assert_eq!(
                            defs_w.packages().get(wh.package).source,
                            defs_cold.packages().get(ch.package).source,
                            "{label}: mesh {ck} holder source"
                        );
                    }
                    (None, None) => {}
                    _ => panic!("{label}: mesh {ck} holder presence mismatch"),
                }
            }
            assert_eq!(warm.textures.len(), scene_cold.textures.len(), "{label}: textures len");
            for ((wk, wt), (ck, ct)) in warm.textures.iter().zip(scene_cold.textures.iter()) {
                assert_eq!(wk, ck, "{label}: texture key order mismatch");
                assert_eq!(wt.class, ct.class, "{label}: texture {ck} class mismatch");
                match (&wt.holder, &ct.holder) {
                    (Some(wh), Some(ch)) => {
                        assert_eq!(wh.file, ch.file, "{label}: texture {ck} holder file");
                        assert_eq!(wh.export, ch.export, "{label}: texture {ck} holder export");
                        assert_eq!(
                            defs_w.packages().get(wh.package).source,
                            defs_cold.packages().get(ch.package).source,
                            "{label}: texture {ck} holder source"
                        );
                    }
                    (None, None) => {}
                    _ => panic!("{label}: texture {ck} holder presence mismatch"),
                }
            }
        };

        assert_scene_equivalent("warm_inproc", &scene_warm_inproc, &defs_warm_inproc);
        assert_scene_equivalent("warm_fresh", &scene_warm_fresh, &defs_warm_fresh);
        let warm_inproc_canonical = scene_warm_inproc
            .canonical_digest(&defs_warm_inproc)
            .expect("warm_inproc canonical_digest");
        let warm_fresh_canonical = scene_warm_fresh
            .canonical_digest(&defs_warm_fresh)
            .expect("warm_fresh canonical_digest");
        assert_eq!(warm_inproc_canonical, cold_canonical);
        assert_eq!(warm_fresh_canonical, cold_canonical);
        assert_eq!(scene_warm_inproc, scene_warm_fresh);

        // Verify hydrated `defs_warm_fresh` supports on-demand texture decode, terrain decode, and collision flags.
        let first_tex = scene_warm_fresh
            .textures
            .iter()
            .find(|(_, t)| t.holder.is_some() && is_texture_class(&t.class))
            .map(|(k, _)| k.clone())
            .expect("Glacial_P decodable texture");
        let tex_cold = scene_cold.decode_texture(&defs_cold, &first_tex).expect("cold decode_texture");
        let tex_warm = scene_warm_fresh
            .decode_texture(&defs_warm_fresh, &first_tex)
            .expect("warm decode_texture");
        assert_eq!(tex_warm, tex_cold, "warm hydrated decode_texture must match cold bit-for-bit");
        assert_eq!(
            scene_warm_fresh.decode_terrains(&defs_warm_fresh).total_triangles(),
            scene_cold.decode_terrains(&defs_cold).total_triangles(),
            "warm hydrated decode_terrains must match cold"
        );

        assert_eq!(coll_warm, coll_cold, "warm CollisionWorld differs from cold");

        // Verify 2,000 swept traces around Glacial_P's cooked PlayerStart match bit-for-bit.
        let ps = scene_cold
            .player_starts
            .values()
            .next()
            .expect("Glacial_P PlayerStart");
        let origin = [
            f64::from(ps.pose.location[0]),
            f64::from(ps.pose.location[1]),
            f64::from(ps.pose.location[2]),
        ];
        let shapes = [
            Shape::Cylinder {
                radius: 42.0,
                half_height: 80.0,
            },
            Shape::Capsule {
                radius: 36.0,
                half_height: 78.0,
            },
            Shape::Cylinder {
                radius: 0.0,
                half_height: 0.0,
            },
        ];
        let mut rng_state = 0x5EED_CAFE_61AC_1A10u64;
        let mut next_f64 = |lo: f64, hi: f64| -> f64 {
            let mut x = rng_state;
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            rng_state = x;
            let u = (x >> 11) as f64 / ((1u64 << 53) as f64);
            lo + (hi - lo) * u
        };
        let mut trace_hits = 0usize;
        for step in 0..2_000usize {
            let shape = &shapes[step % shapes.len()];
            let start = [
                origin[0] + next_f64(-600.0, 600.0),
                origin[1] + next_f64(-600.0, 600.0),
                origin[2] + next_f64(-100.0, 300.0),
            ];
            let end = [
                start[0] + next_f64(-500.0, 500.0),
                start[1] + next_f64(-500.0, 500.0),
                start[2] + next_f64(-400.0, 200.0),
            ];
            let hc = coll_cold.trace(shape, start, end);
            let hw = coll_warm.trace(shape, start, end);
            assert_eq!(hw.brush, hc.brush, "trace {step} brush mismatch");
            assert_eq!(hw.start_solid, hc.start_solid, "trace {step} start_solid mismatch");
            assert_eq!(
                hw.fraction.to_bits(),
                hc.fraction.to_bits(),
                "trace {step} fraction bits mismatch"
            );
            for k in 0..3 {
                assert_eq!(hw.end[k].to_bits(), hc.end[k].to_bits());
                assert_eq!(hw.normal[k].to_bits(), hc.normal[k].to_bits());
            }
            if hw.blocked() {
                trace_hits += 1;
            }
        }
        assert!(trace_hits > 50, "expected real geometry hits on Glacial_P, got {trace_hits}");

        let scene_cache_bytes: u64 = std::fs::read_dir(&scene_cache_dir)
            .expect("read scene_cache_dir")
            .filter_map(|e| e.ok().and_then(|d| d.metadata().ok()).map(|m| m.len()))
            .sum();
        let coll_cache_bytes = std::fs::metadata(&coll_cache_path)
            .expect("coll cache metadata")
            .len();

        let fmt2 = |v: f64| ow_core::fmt::fmt_f(v, 2);
        eprintln!("================================================================================");
        eprintln!(" [W6-2] REAL-INSTALL Glacial_P BINARY DISK CACHE COLD vs WARM BENCHMARK");
        eprintln!("================================================================================");
        eprintln!(
            "DefStore::open (cold / warm_inproc / fresh)    : {} / {} / {} ms",
            fmt2(defs_open_cold_ms),
            fmt2(defs_open_inproc_ms),
            fmt2(defs_open_fresh_ms),
        );
        eprintln!(
            "Scene::load_at COLD                            : {} ms (canonical={cold_canonical:016x}, debug={cold_debug_digest:016x} over {cold_debug_bytes} B)",
            fmt2(cold_scene_ms)
        );
        eprintln!(
            "Scene::load_at WARM (in-process pkg cache)     : {} ms (canonical={warm_inproc_canonical:016x})",
            fmt2(warm_scene_inproc_ms)
        );
        eprintln!(
            "Scene::load_at WARM (fresh-process cold pkgs)  : {} ms (canonical={warm_fresh_canonical:016x})",
            fmt2(warm_scene_fresh_ms)
        );
        eprintln!(
            "CollisionWorld COLD build (full_play)          : {} ms (brushes={}, planes={}, bvh_nodes={})",
            fmt2(cold_coll_ms),
            coll_cold.brushes().len(),
            coll_cold.plane_arena().len(),
            coll_cold.bvh_node_count(),
        );
        eprintln!(
            "CollisionWorld WARM load (SAH-BVH disk cache)  : {} ms (2000/2000 bit-exact traces, hits={trace_hits})",
            fmt2(warm_coll_ms)
        );
        eprintln!(
            "TOTAL COLD (Scene::load_at + CollisionWorld)   : {} ms",
            fmt2(cold_scene_ms + cold_coll_ms)
        );
        eprintln!(
            "TOTAL WARM (fresh-process Scene + Collision)   : {} ms",
            fmt2(warm_scene_fresh_ms + warm_coll_ms)
        );
        eprintln!(
            "TOTAL WARM (in-process Scene + Collision)      : {} ms",
            fmt2(warm_scene_inproc_ms + warm_coll_ms)
        );
        eprintln!(
            "Cache disk sizes & hydrated pkgs               : scene={} KiB, collision={} KiB, cold_pkgs={}, warm_hydrated_pkgs={}",
            scene_cache_bytes / 1024,
            coll_cache_bytes / 1024,
            defs_cold.packages().loaded_count(),
            defs_warm_fresh.packages().loaded_count(),
        );
        eprintln!("================================================================================");
    }

    #[test]
    fn synthetic_extract_ambient_sound_placements_decodes_location_event_and_radius() {
        let scratch = std::env::temp_dir().join(format!("ow-assets-ambient-sound-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&scratch);
        let core_bytes = {
            let mut d = ow_package::testkit::reflect::Declarations::new(&["Float", "Int"]);
            let obj = d.cls("Object", 0);
            d.default_object(obj, "Object");
            d.build()
        };
        let audio_level_bytes = {
            let mut p = ow_package::testkit::PackageBuilder::new_empty();
            p.names(["None"]);
            let engine = p.add_import("Core", "Package", 0, "Engine");
            let ak_pkg = p.add_import("Core", "Package", 0, "AkAudio");
            let cls_world = p.add_import("Core", "Class", engine, "World");
            let cls_level = p.add_import("Core", "Class", engine, "Level");
            let cls_ak_amb = p.add_import("Core", "Class", ak_pkg, "AkAmbientSound");
            let cls_ak_ev = p.add_import("Core", "Class", ak_pkg, "AkEvent");
            let cls_draw_sphere = p.add_import("Core", "Class", engine, "DrawSphereComponent");

            let world = p.add_export(cls_world, "TheWorld", vec![0u8; 4]);
            let mut lvl = ow_package::testkit::Export::new(cls_level, "PersistentLevel", vec![0u8; 4]);
            lvl.outer = world;
            let level = p.add_export_with(lvl);

            let mut ev_body = vec![0u8; 4];
            ev_body.extend(p.float_tag("MaxAttenuationRadius", 1800.0));
            ev_body.extend(p.none());
            let ak_ev = p.add_export(cls_ak_ev, "Ak_Play_Env_Glacial_Wind", ev_body);

            let loc_bytes: Vec<u8> = [120.0f32, -450.0, 88.5]
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect();
            let mut a1_body = vec![0u8; 26];
            a1_body.extend(p.struct_tag("Location", "Vector", &loc_bytes));
            a1_body.extend(p.object_tag("PlayEvent", ak_ev));
            a1_body.extend(p.float_tag("Radius", 2400.0));
            a1_body.extend(p.bool_tag("bAutoPlay", true));
            a1_body.extend(p.none());
            let mut a1 = ow_package::testkit::Export::new(cls_ak_amb, "AkAmbientSound_0", a1_body);
            a1.outer = level;
            let a1_idx = p.add_export_with(a1);

            let mut a2_body = vec![0u8; 26];
            a2_body.extend(p.struct_tag("Location", "Vector", &loc_bytes));
            a2_body.extend(p.object_tag("PlayEvent", ak_ev));
            a2_body.extend(p.bool_tag("bAutoPlay", false));
            a2_body.extend(p.none());
            let mut a2 = ow_package::testkit::Export::new(cls_ak_amb, "AkAmbientSound_1", a2_body);
            a2.outer = level;
            let a2_idx = p.add_export_with(a2);

            let mut sph_body = vec![0u8; 8];
            sph_body.extend(p.float_tag("SphereRadius", 1500.0));
            sph_body.extend(p.none());
            let mut sph = ow_package::testkit::Export::new(cls_draw_sphere, "DrawSphereComponent_0", sph_body);
            sph.outer = a2_idx;
            let _ = p.add_export_with(sph);
            let _ = a1_idx;
            p.build()
        };

        let files: [(&str, &[u8]); 2] = [("Core.upk", &core_bytes), ("Synth_Audio.upk", &audio_level_bytes)];
        let mut defs = ow_defs::DefStore::from_synthetic(
            &scratch,
            &files,
            ow_defs::identity::IdentityPolicy::FirstInScanOrder,
            ow_core::ParityMode::Off,
        )
        .expect("synthetic DefStore");
        let audio_pkg = defs
            .code_mut()
            .1
            .load(&ow_core::PackageName::parse("Synth_Audio").unwrap())
            .unwrap();
        let mut scene = Scene::empty("Synth_P", SceneAssets::new(&scratch));
        scene.levels.push(SceneLevel {
            name: "Synth_Audio".into(),
            package: audio_pkg,
        });

        let emitters = scene.extract_ambient_sound_placements(&defs);
        assert_eq!(emitters.len(), 2);
        assert_eq!(emitters[0].name, "AkAmbientSound_0");
        assert_eq!(emitters[0].location, [120.0, -450.0, 88.5]);
        assert_eq!(emitters[0].play_event.as_deref(), Some("Ak_Play_Env_Glacial_Wind"));
        assert_eq!(emitters[0].radius, Some(2400.0));
        assert!(emitters[0].auto_play);

        assert_eq!(emitters[1].name, "AkAmbientSound_1");
        assert_eq!(emitters[1].play_event.as_deref(), Some("Ak_Play_Env_Glacial_Wind"));
        assert_eq!(emitters[1].radius, Some(1500.0));
        assert!(!emitters[1].auto_play);

        let _ = std::fs::remove_dir_all(&scratch);
    }

    #[test]
    #[ignore = "requires local installed Borderlands 2 Glacial_Audio.upk"]
    fn real_install_glacial_audio_ak_ambient_sound_extraction() {
        let root = std::env::var_os("OW_GAME_DIR")
            .or_else(|| std::env::var_os("OPENWILLOW_BL2"))
            .or_else(|| std::env::var_os("OW_BL2_ROOT"))
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::path::PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"));
        let cooked = ow_core::install::cooked_or_join(&root).expect("BL2 CookedPCConsole");
        let assets = SceneAssets::new(&cooked);
        let packages = ow_package::store::PackageStore::open(cooked).expect("open PackageStore");
        let mut defs = ow_defs::DefStore::new(
            packages,
            ow_defs::identity::IdentityPolicy::FirstInScanOrder,
            ow_core::ParityMode::Off,
        );
        let audio_pkg = defs
            .code_mut()
            .1
            .load(&ow_core::PackageName::parse("Glacial_Audio").unwrap())
            .expect("load Glacial_Audio.upk");
        let mut scene = Scene::empty("Glacial_P", assets);
        scene.levels.push(SceneLevel {
            name: "Glacial_Audio".into(),
            package: audio_pkg,
        });
        let emitters = scene.extract_ambient_sound_placements(&defs);
        let with_event = emitters.iter().filter(|e| e.play_event.is_some()).count();
        let with_radius = emitters.iter().filter(|e| e.radius.is_some()).count();
        println!(
            "Glacial_Audio AkAmbientSound extraction: total={} with_play_event={} with_radius={}",
            emitters.len(),
            with_event,
            with_radius
        );
        for e in emitters.iter().take(10) {
            println!(
                "  {} loc={:?} play_event={:?} radius={:?} auto_play={}",
                e.name, e.location, e.play_event, e.radius, e.auto_play
            );
        }
        assert!(
            !emitters.is_empty(),
            "expected >= 1 AkAmbientSound emitter in Glacial_Audio.upk"
        );
        assert!(
            with_event > 0,
            "expected >= 1 AkAmbientSound emitter with resolved PlayEvent in Glacial_Audio.upk"
        );
    }

    #[test]
    fn wave_g3_placed_owner_classes_and_population_point_dedup() {
        assert!(PLACED_OWNER_CLASSES.contains(&"WillowGame.WillowPopulationPoint"));
        assert!(PLACED_OWNER_CLASSES.contains(&"WillowGame.Perch"));
        assert!(PLACED_OWNER_CLASSES.contains(&"Engine.KActor"));
        assert!(PLACED_OWNER_CLASSES.contains(&"WillowGame.WillowWaterSMActor"));
        assert!(DEDUPLICATED_OWNER_CLASSES.contains(&"WillowGame.WillowPopulationPoint"));

        // Build a synthetic package containing a `WillowGame.WillowPopulationPoint` with TWO
        // identical child `StaticMeshComponent`s and verify `Scene::load` places the first and
        // deduplicates the second (`Exclusion::DuplicateComponent`).
        let scratch = std::env::temp_dir().join(format!(
            "ow_scene_pop_dedup_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&scratch);
        std::fs::create_dir_all(&scratch).unwrap();

        let core = {
            let mut d = Declarations::new(&["Int", "Float"]);
            let object = d.cls("Object", 0);
            d.default_object(object, "Object");
            let vector = d.struct_in(object, "Vector", 0, None);
            for f in ["Z", "Y", "X"] {
                d.prop("Float", vector, f, 0);
            }
            let rotator = d.struct_in(object, "Rotator", 0, None);
            for f in ["Roll", "Yaw", "Pitch"] {
                d.prop("Int", rotator, f, 0);
            }
            let component = d.cls("Component", object);
            d.default_object(component, "Component");
            let package = d.cls("Package", object);
            d.default_object(package, "Package");
            d.build()
        };
        let engine = {
            let mut d = Declarations::new(&["Bool", "Float", "Struct", "Object", "Array", "Name"]);
            let core_imp = d.p.add_import("Core", "Package", 0, "Core");
            let object = d.p.add_import("Core", "Class", core_imp, "Object");
            let component = d.p.add_import("Core", "Class", core_imp, "Component");
            let vector = d.p.add_import("Core", "ScriptStruct", object, "Vector");
            let rotator = d.p.add_import("Core", "ScriptStruct", object, "Rotator");
            let one = f32s(&[1.0, 1.0, 1.0]);

            let actor = d.cls("Actor", object);
            d.prop("Struct", actor, "Location", vector);
            d.prop("Struct", actor, "Rotation", rotator);
            d.prop("Float", actor, "DrawScale", 0);
            d.prop("Struct", actor, "DrawScale3D", vector);
            d.prop("Bool", actor, "bHidden", 0);
            let mut cdo = ints(&[0]);
            cdo.extend(d.p.float_tag("DrawScale", 1.0));
            cdo.extend(d.p.struct_tag("DrawScale3D", "Vector", &one));
            cdo.extend_from_slice(&d.none);
            d.p.add_export(actor, "Default__Actor", cdo);

            let actor_component = d.cls("ActorComponent", component);
            d.default_object(actor_component, "ActorComponent");
            let primitive = d.cls("PrimitiveComponent", actor_component);
            for flag in DUPLICATE_FLAGS {
                d.prop("Bool", primitive, flag, 0);
            }
            d.prop("Struct", primitive, "Translation", vector);
            d.prop("Struct", primitive, "Rotation", rotator);
            d.prop("Float", primitive, "Scale", 0);
            d.prop("Struct", primitive, "Scale3D", vector);
            let mut cdo = ints(&[0]);
            cdo.extend(d.p.float_tag("Scale", 1.0));
            cdo.extend(d.p.struct_tag("Scale3D", "Vector", &one));
            cdo.extend_from_slice(&d.none);
            d.p.add_export(primitive, "Default__PrimitiveComponent", cdo);

            let smc = d.cls("StaticMeshComponent", primitive);
            d.prop("Object", smc, "StaticMesh", object);
            d.array_of(smc, "Materials", "Object", object);
            d.default_object(smc, "StaticMeshComponent");

            let streaming = d.cls("LevelStreaming", object);
            d.prop("Name", streaming, "PackageName", 0);
            d.default_object(streaming, "LevelStreaming");
            for (name, super_ref) in [
                ("StaticMeshActor", actor),
                ("PlayerStart", actor),
                ("LightComponent", actor_component),
                ("Terrain", actor),
                ("Level", object),
                ("World", object),
            ] {
                let cls = d.cls(name, super_ref);
                d.default_object(cls, name);
            }
            let mat_if = d.cls("MaterialInterface", object);
            d.default_object(mat_if, "MaterialInterface");
            let mat = d.cls("Material", mat_if);
            d.array_of(mat, "Expressions", "Object", object);
            d.default_object(mat, "Material");
            let mat_inst = d.cls("MaterialInstance", mat_if);
            d.prop("Object", mat_inst, "Parent", mat_if);
            d.default_object(mat_inst, "MaterialInstance");
            d.build()
        };
        let willow = {
            let mut d = Declarations::new(&[]);
            let eng_imp = d.p.add_import("Core", "Package", 0, "Engine");
            let actor = d.p.add_import("Core", "Class", eng_imp, "Actor");
            let pop = d.cls("WillowPopulationPoint", actor);
            d.default_object(pop, "WillowPopulationPoint");
            d.build()
        };

        let mut p = PackageBuilder::new_empty();
        let core_imp = p.add_import("Core", "Package", 0, "Core");
        let eng_imp = p.add_import("Core", "Package", 0, "Engine");
        let wg_imp = p.add_import("Core", "Package", 0, "WillowGame");
        let pkg_cls = p.add_import("Core", "Class", core_imp, "Package");
        let world_cls = p.add_import("Core", "Class", eng_imp, "World");
        let level_cls = p.add_import("Core", "Class", eng_imp, "Level");
        let pop_cls = p.add_import("Core", "Class", wg_imp, "WillowPopulationPoint");
        let smc_cls = p.add_import("Core", "Class", eng_imp, "StaticMeshComponent");
        let sm_cls = p.add_import("Core", "Class", eng_imp, "StaticMesh");
        let mat_cls = p.add_import("Core", "Class", eng_imp, "Material");

        let add = |p: &mut PackageBuilder, cls: i32, name: &str, outer: i32, data: Vec<u8>| {
            let mut e = Export::new(cls, name, data);
            e.outer = outer;
            p.add_export_with(e)
        };
        let empty = |p: &mut PackageBuilder| {
            let mut b = vec![0u8; 4];
            b.extend(p.none());
            b
        };
        let w_data = empty(&mut p);
        let world = add(&mut p, world_cls, "TheWorld", 0, w_data);
        let l_data = empty(&mut p);
        let level = add(&mut p, level_cls, "PersistentLevel", world, l_data);
        let g_data = empty(&mut p);
        let group = add(&mut p, pkg_cls, "SynthDen", 0, g_data);
        let m_data = empty(&mut p);
        let mat = add(&mut p, mat_cls, "Mat_Den", group, m_data);
        let mesh_data = synthetic_mesh_bytes(&mut p, mat, 24.0);
        let mesh = add(&mut p, sm_cls, "PrimalBeastDenTop", group, mesh_data);

        let mut pop_data = vec![0u8; 26];
        pop_data.extend(p.struct_tag("Location", "Vector", &f32s(&[120.0, 240.0, 60.0])));
        pop_data.extend(p.none());
        let pop = add(&mut p, pop_cls, "WillowPopulationPoint_0", level, pop_data);

        let mut comp1 = vec![0u8; 8];
        comp1.extend(p.object_tag("StaticMesh", mesh));
        comp1.extend(p.none());
        add(&mut p, smc_cls, "StaticMeshComponent_0", pop, comp1);

        let mut comp2 = vec![0u8; 8];
        comp2.extend(p.object_tag("StaticMesh", mesh));
        comp2.extend(p.none());
        add(&mut p, smc_cls, "StaticMeshComponent_1", pop, comp2);

        std::fs::write(scratch.join("Core.upk"), core).unwrap();
        std::fs::write(scratch.join("Engine.upk"), engine).unwrap();
        std::fs::write(scratch.join("WillowGame.upk"), willow).unwrap();
        std::fs::write(scratch.join("PopDedup_P.upk"), p.build()).unwrap();

        let packages = ow_package::store::PackageStore::open(scratch.clone()).unwrap();
        let mut defs = ow_defs::DefStore::new(
            packages,
            ow_defs::identity::IdentityPolicy::FirstInScanOrder,
            ow_core::ParityMode::Off,
        );
        let mut space = ObjectSpace::new();
        let scene = Scene::load(
            &mut defs,
            &mut space,
            &SceneAssets::new(&scratch),
            &ow_core::PackageName::parse("PopDedup_P").unwrap(),
        )
        .expect("load synthetic WillowPopulationPoint scene");
        assert_eq!(
            scene.placements.len(),
            1,
            "duplicate StaticMeshComponent on WillowPopulationPoint must be deduplicated"
        );
        let placed = scene.placements.values().next().unwrap();
        assert_eq!(placed.owner_class, "WillowGame.WillowPopulationPoint");
        assert!(
            scene
                .excluded
                .values()
                .any(|e| matches!(e.reason, Exclusion::DuplicateComponent)),
            "second identical StaticMeshComponent must be recorded as Exclusion::DuplicateComponent"
        );
        let _ = std::fs::remove_dir_all(&scratch);
    }

    #[test]
    fn wave_g3_mesh_particle_sign_synthesis_respects_bounds_and_non_finite() {
        // 1. Verify hard synthesis caps are strictly bounded and positive.
        assert!(MAX_SIGN_EMITTERS_PER_SYSTEM > 0 && MAX_SIGN_EMITTERS_PER_SYSTEM <= 64);
        assert!(MAX_SIGN_CANDIDATES > 0 && MAX_SIGN_CANDIDATES <= 1024);
        assert!(MAX_SYNTHESIZED_SIGN_PLACEMENTS > 0 && MAX_SYNTHESIZED_SIGN_PLACEMENTS <= 512);

        // 2. Verify `validate_sign_actor_pose` accepts valid finite world poses and rejects NaN,
        //    Inf, out-of-world-bound coordinates (> 1_000_000 uu), and zero/negative/huge scales.
        let valid_actor = ActorPose {
            location: [33_022.0, 24_241.0, 8_782.0],
            rotation: Rotator::default(),
            draw_scale: 1.0,
            draw_scale3d: [1.0, 1.0, 1.0],
        };
        assert!(validate_sign_actor_pose(&valid_actor));
        assert!(!validate_sign_actor_pose(&ActorPose {
            location: [f32::NAN, 0.0, 0.0],
            ..valid_actor
        }));
        assert!(!validate_sign_actor_pose(&ActorPose {
            location: [SIGN_ACTOR_WORLD_BOUND_UU + 1.0, 0.0, 0.0],
            ..valid_actor
        }));
        assert!(!validate_sign_actor_pose(&ActorPose {
            draw_scale: 0.0,
            ..valid_actor
        }));
        assert!(!validate_sign_actor_pose(&ActorPose {
            draw_scale: -1.0,
            ..valid_actor
        }));
        assert!(!validate_sign_actor_pose(&ActorPose {
            draw_scale3d: [1.0, SIGN_SCALE_MAX + 1.0, 1.0],
            ..valid_actor
        }));

        // 3. Verify `eval_sign_dist_vec3` / `eval_sign_dist_lookup_table` reject non-finite or
        //    truncated `LookupTable` with Err(()) instead of silently defaulting to [0,0,0] / [1,1,1],
        //    while an absent `LookupTable` returns Ok(None) and valid tables return Ok(..).
        assert_eq!(eval_sign_dist_vec3(&[]), Ok(None));
        assert_eq!(
            eval_sign_dist_lookup_table(&[0.0, 1.0, f32::NAN, 2.0, 3.0], 1, None, None),
            Err(())
        );
        assert_eq!(
            eval_sign_dist_lookup_table(&[0.0, 1.0, f32::INFINITY, 2.0, 3.0], 1, None, None),
            Err(())
        );
        assert_eq!(
            eval_sign_dist_lookup_table(&[0.0, 1.0], 1, None, None),
            Err(())
        );
        assert_eq!(
            eval_sign_dist_lookup_table(&[0.0, 1.0, 10.0, -20.0, 30.0], 1, None, None),
            Ok([10.0, -20.0, 30.0])
        );
        assert_eq!(
            eval_sign_dist_lookup_table(
                &[0.0, 1.0, 10.0, 20.0, 30.0, 30.0, 40.0, 50.0],
                2,
                Some(2),
                Some(6),
            ),
            Ok([20.0, 30.0, 40.0])
        );

        // 4. Empty scene synthesizes 0 sign placements cleanly.
        let scratch = std::env::temp_dir().join(format!(
            "ow_scene_sign_synth_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&scratch);
        std::fs::create_dir_all(&scratch).unwrap();
        let packages = ow_package::store::PackageStore::open(scratch.clone()).unwrap();
        let mut defs = ow_defs::DefStore::new(
            packages,
            ow_defs::identity::IdentityPolicy::FirstInScanOrder,
            ow_core::ParityMode::Off,
        );
        let mut space = ObjectSpace::new();
        let mut scene = Scene::empty("Synth_P", SceneAssets::new(&scratch));
        let added = scene
            .synthesize_mesh_particle_sign_placements(&mut defs, &mut space)
            .expect("empty scene sign synthesis");
        assert_eq!(added, 0);
        assert!(scene.placements.is_empty());
        let _ = std::fs::remove_dir_all(&scratch);
    }

    #[test]
    fn wave33_instanced_foliage_per_instance_sm_data_and_compose() {
        assert!(PLACED_OWNER_CLASSES.contains(&INTERACTIVE_FOLIAGE_ACTOR));
        assert!(PLACED_OWNER_CLASSES.contains(&INSTANCED_FOLIAGE_ACTOR));

        // Raw 80-byte PerInstanceSMData with 2 valid affine transforms.
        let mut raw = Vec::new();
        raw.extend_from_slice(&2i32.to_le_bytes());
        for tx in [100.0f32, -250.0f32] {
            let m: [f32; 16] = [
                1.0, 0.0, 0.0, 0.0,
                0.0, 1.0, 0.0, 0.0,
                0.0, 0.0, 1.0, 0.0,
                tx, 50.0, 10.0, 1.0,
            ];
            for f in m {
                raw.extend_from_slice(&f.to_le_bytes());
            }
            for bias in [0.25f32, 0.5, 0.125, 0.75] {
                raw.extend_from_slice(&bias.to_le_bytes());
            }
        }
        let decoded = decode_per_instance_sm_data(
            &PropValue::Raw(raw),
            MAX_INSTANCED_FOLIAGE_PER_COMPONENT,
        )
        .expect("valid raw PerInstanceSMData");
        assert_eq!(decoded.len(), 2);
        assert_eq!(decoded[0].matrix[12], 100.0);
        assert_eq!(decoded[1].matrix[12], -250.0);
        assert_eq!(decoded[0].lightmap_uv_bias, [0.25, 0.5]);
        assert_eq!(decoded[0].shadowmap_uv_bias, [0.125, 0.75]);

        // Huge / corrupt count rejected BEFORE allocation.
        let huge = (MAX_INSTANCED_FOLIAGE_PER_COMPONENT as i32 + 1).to_le_bytes().to_vec();
        assert!(
            decode_per_instance_sm_data(
                &PropValue::Raw(huge),
                MAX_INSTANCED_FOLIAGE_PER_COMPONENT
            )
            .is_err()
        );
        let neg = (-5i32).to_le_bytes().to_vec();
        assert!(
            decode_per_instance_sm_data(
                &PropValue::Raw(neg),
                MAX_INSTANCED_FOLIAGE_PER_COMPONENT
            )
            .is_err()
        );

        // Compose with non-identity actor translation preserves affine invariant.
        let actor = ActorPose {
            location: [10.0, 20.0, 30.0],
            rotation: Rotator::new(0, 0, 0),
            draw_scale: 1.0,
            draw_scale3d: [1.0, 1.0, 1.0],
        };
        let comp = ComponentPose {
            translation: [0.0, 0.0, 0.0],
            rotation: Rotator::new(0, 0, 0),
            scale: 1.0,
            scale3d: [1.0, 1.0, 1.0],
        };
        let world = compose_instanced_matrix(decoded[0].matrix, &actor, &comp)
            .expect("valid composed world matrix");
        assert!((world[12] - 110.0).abs() < 1e-4);
        assert!((world[13] - 70.0).abs() < 1e-4);
        assert!((world[14] - 40.0).abs() < 1e-4);
        assert!((world[15] - 1.0).abs() < 1e-5);
    }
}
