//! Owner: lanes IMPL-SKELMESH-BOUNDS-SOURCE (decision 2026-11-25-41) and IMPL-SKEL-BOUNDS-AND-RENDER-HOOKS-GAPS. The
//! bounds of a live `Engine.SkeletalMeshComponent` entry for `Actor.GetBoundingCylinder`, in Off. AI-assisted
//! (Claude Code, Antigravity).
//!
//! Coded from `NATIVE_COMPONENT_BOUNDS.md` section 9 and `NATIVE_SKEL_BOUNDS_AND_RENDER_HOOKS_GAPS.md` section 1 alone
//! (clean room: no native code or analysis output was opened). **Every rule is UNVERIFIED in the running game.**
//!
//! The box routine reads a component's stored `Bounds`, which the skeletal bounds update writes; the port has no bounds
//! update, so [`skeletal_box`] recomputes at the query what that update would write, in the note's order. Reads are
//! resident and by name only: nothing is written, loaded or drawn, and no name is interned. A required object that is
//! not resident is the bounding cylinder's refusal N. A field of the wrong kind is a `VmError::Script` naming it.
//!
//! 1. **A sleeping rigid body** (`Owner` set, its `Physics` is `PHYS_RigidBody`, `FramesPhysicsAsleep > 5`, and
//!    `WorldInfo.bBegunPlay` is true): `NotYet { LayerAbsent(BOUNDS_LAYER) }` ([`SLEEPING`]; native keeps previous
//!    `Bounds`). When `WorldInfo.bBegunPlay` is false (or there is no world), continues to step 2.
//! 2. **`bSkipUpdateSkelPose`** set: `NotYet { LayerAbsent(BOUNDS_LAYER) }` ([`SKIP_POSE`]; native keeps previous
//!    `Bounds`).
//! 3. **`DetailMode`** compared against [`ENGINE_DETAIL_MODE`] (`DM_High = 2`, UNVERIFIED PC harness constant): when
//!    `DetailMode > ENGINE_DETAIL_MODE`, `visible = false` (routing to Source a); otherwise `visible` is
//!    `(!HiddenGame && (Owner == None || !Owner.bHidden || bIgnoreOwnerHidden)) || bCastHiddenShadow`.
//! 4. **Source a** (not visible, or `bComponentUseFixedSkelBounds`): `SkeletalMesh == None` is `VmError::Script`
//!    (native dereferences `SkeletalMesh` unchecked); otherwise the mesh's stored bounds through [`stored_box`].
//! 5. **Source b** (a `ParentAnimComponent` with its own `bComponentUseFixedSkelBounds` true and a non-null
//!    `SkeletalMesh`): transforms `ParentAnimComponent.SkeletalMesh.Bounds` plus `ParentAnimComponent.RootBoneTranslation`
//!    by `this.LocalToWorld`, applies step 6's per-bone check on `this`, and scales extent by `this.BoundsScale`.
//! 6. **Sources c and d** (physics-asset bodies): unchanged `LayerAbsent` refusals.
//! 7. **Source e** (no `SkeletalMesh`): keeps [`TEMPLATE`] (`NotRead`, Hub port guard until `new` applies templates).
//! 8. **Source f**: `this.SkeletalMesh`'s stored bounds through [`stored_box`].
//!
//! **World transform** (local-to-world and bounds transform, section 1.6): computes the exact row-vector
//! `LocalToWorld` matrix from `Owner` (`DrawScale`, `DrawScale3D`, `PrePivot`, `Rotation`, `Location`), `Absolute*`
//! flags, component (`Scale` / `bRemoveRootBoneScale`, `Scale3D`, `Rotation`, `Translation`), and mesh asset
//! (`Origin`, `RotOrigin` when `bForceRawOffset == 0` and not parent-transform-driven). Socket/bone parent attachment
//! (`Owner != receiver` with `Owner` set, or `bTransformFromAnimParent != 0` with `ParentAnimComponent`) refuses with
//! `LayerAbsent(BONES_LAYER)`. Non-empty `SpaceBases` with non-empty `PerPolyCollisionBones` refuses with
//! `LayerAbsent(PER_BONE_LAYER)`.

use ow_core::NotYet;
use ow_core::num::{cos_f64, sin_f64, sqrt_f64};
use ow_object::ids::ObjRef;
use ow_object::value::Value;
use ow_vm::api::Vm;
use ow_vm::error::VmError;

use crate::actors::{Actors, byte, field, flag, float, object, physics};
use crate::world::bounding_cylinder::{BOUNDS_LAYER, BOUNDS_RECORD, WORLD_TRANSFORM, resident, vector};

/// The record for the resolved/reclassified skeletal-bounds gaps.
pub const GAPS_RECORD: &str = "docs/verification/NATIVE_SKEL_BOUNDS_AND_RENDER_HOOKS_GAPS.md";
/// Step 1: a sleeping rigid body after `WorldInfo.bBegunPlay` keeps its previous bounds.
pub const SLEEPING: &str =
    "Actor.GetBoundingCylinder: a sleeping rigid body's kept bounds (WorldInfo.bBegunPlay set)";
/// Step 2: `bSkipUpdateSkelPose` keeps the previous bounds, which the port does not store.
pub const SKIP_POSE: &str = "Actor.GetBoundingCylinder: a skeletal mesh component's kept bounds (bSkipUpdateSkelPose)";
/// Step 3: retired `DetailMode` text (retained as constant; `ENGINE_DETAIL_MODE` now resolves it).
pub const DETAIL_MODE: &str = "Actor.GetBoundingCylinder: the engine's detail mode";
/// Default PC `GSystemSettings.DetailMode` (`DM_High = 2`), UNVERIFIED PC harness constant.
pub const ENGINE_DETAIL_MODE: u8 = 2;
/// Source a with no mesh (now `VmError::Script`).
pub const HIDDEN_NO_MESH: &str =
    "Actor.GetBoundingCylinder: hidden or fixed-bounds SkeletalMeshComponent has SkeletalMesh == None";
/// A skeletal entry whose box needs the mesh's stored bounds, and the layer that would hold them.
pub const SKELETAL_BOUNDS: &str = "Actor.GetBoundingCylinder: a skeletal mesh component's bounds";
pub const STORED_LAYER: &str = "a skeletal mesh's stored bounds";
/// Source b retired constant (resolved by reading `ParentAnimComponent.RootBoneTranslation`).
pub const PARENT_ROOT: &str =
    "Actor.GetBoundingCylinder: a parent anim component's fixed bounds (whether the root offset is added is not read)";
/// Sources c and d: the physics-asset bodies' box under the current bone transforms.
pub const BODIES: &str = "Actor.GetBoundingCylinder: a skeletal mesh component's physics-asset box (it needs a \
                          skeletal mesh component's bone transforms too)";
pub const BODIES_LAYER: &str = "a physics asset's bodies";
/// Source d with `bUseBoundsFromParentAnimComponent`: a copy of the parent's stored `Bounds`.
pub const PARENT_BOUNDS: &str = "Actor.GetBoundingCylinder: a parent anim component's stored bounds";
/// Step 6: the per-bone collision boxes of a mesh that lists per-poly collision bones, with a non-empty `SpaceBases`.
pub const PER_BONE: &str = "Actor.GetBoundingCylinder: a skeletal mesh's per-bone collision boxes";
pub const PER_BONE_LAYER: &str = "a skeletal mesh's per-poly bone KDOPs";
/// Socket/bone parent attachment transform layer.
pub const BONES_LAYER: &str = "a skeletal mesh component's bone transforms";
/// Source e, a component with no mesh: Hub port guard until `new` applies component templates.
pub const TEMPLATE: &str = "Actor.GetBoundingCylinder: the component's template (option B) is not read";
/// The largest difference between two axes of a combined scale that still counts as uniform.
const UNIFORM: f32 = 0.0001;
const UNREAL_TO_RAD: f64 = std::f64::consts::TAU / 65536.0;

type Mat4 = [[f64; 4]; 4];

fn mat_identity() -> Mat4 {
    [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

fn mat_mul(a: Mat4, b: Mat4) -> Mat4 {
    let mut out = [[0.0; 4]; 4];
    for r in 0..4 {
        for c in 0..4 {
            out[r][c] = a[r][0] * b[0][c] + a[r][1] * b[1][c] + a[r][2] * b[2][c] + a[r][3] * b[3][c];
        }
    }
    out
}

fn mat_translation(t: [f64; 3]) -> Mat4 {
    [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [t[0], t[1], t[2], 1.0],
    ]
}

fn mat_scale(s: [f64; 3]) -> Mat4 {
    [
        [s[0], 0.0, 0.0, 0.0],
        [0.0, s[1], 0.0, 0.0],
        [0.0, 0.0, s[2], 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

/// UE3 row-vector rotation matrix for `(Pitch, Yaw, Roll)` in Unreal rotator units (`[0..65535]` -> `2*pi`),
/// matching section 1.6 step 3.
fn mat_rotation(rot: [i32; 3]) -> Mat4 {
    let [pitch, yaw, roll] = rot;
    let p = (pitch & 0xFFFF) as f64 * UNREAL_TO_RAD;
    let y = (yaw & 0xFFFF) as f64 * UNREAL_TO_RAD;
    let r = (roll & 0xFFFF) as f64 * UNREAL_TO_RAD;
    let (sp, cp) = (sin_f64(p), cos_f64(p));
    let (sy, cy) = (sin_f64(y), cos_f64(y));
    let (sr, cr) = (sin_f64(r), cos_f64(r));
    [
        [cy * cp, sy * cp, sp, 0.0],
        [sp * sr * cy - cr * sy, sp * sr * sy + cr * cy, -cp * sr, 0.0],
        [-(cr * sp * cy + sr * sy), cy * sr - cr * sp * sy, cp * cr, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

/// Whether `GWorld.HasBegunPlay()` (`WorldInfo.bBegunPlay`) is true; `false` with no world. Read-only.
fn world_has_begun_play(vm: &Vm) -> Result<bool, VmError> {
    let wi = match vm.service::<Actors>() {
        Some(a) => a.try_borrow().map_err(|_| VmError::ServiceBorrowed("Actors"))?.world_info(),
        None => None,
    };
    match wi {
        Some(wi) => {
            resident(vm, wi)?;
            sk_flag(vm, wi, "bBegunPlay")
        }
        None => Ok(false),
    }
}

/// Refuses with `NotYet { NotRead }` when property `name` on `o` was skipped during package decode (directly or via
/// archetype/CDO inheritance).
fn checked_prop(vm: &Vm, o: ObjRef, name: &str) -> Result<(), VmError> {
    let class = vm.space.heap.get(o)?.class;
    if let Some(prop) = vm.space.prop(class, name)
        && vm.defs.is_skipped_or_inherited(&vm.space, o, prop)
    {
        return Err(NotYet::not_read(
            format!(
                "Actor.GetBoundingCylinder: {}.{name} was skipped during decode",
                ow_attr::eval::class_path(&vm.space, o)
            ),
            GAPS_RECORD,
        )
        .into());
    }
    Ok(())
}

fn sk_field(vm: &Vm, o: ObjRef, name: &str) -> Result<Value, VmError> {
    checked_prop(vm, o, name)?;
    field(&vm.space, o, name)
}

fn sk_flag(vm: &Vm, o: ObjRef, name: &str) -> Result<bool, VmError> {
    checked_prop(vm, o, name)?;
    flag(&vm.space, o, name)
}

fn sk_byte(vm: &Vm, o: ObjRef, name: &str) -> Result<u8, VmError> {
    checked_prop(vm, o, name)?;
    byte(&vm.space, o, name)
}

fn sk_float(vm: &Vm, o: ObjRef, name: &str) -> Result<f32, VmError> {
    checked_prop(vm, o, name)?;
    float(&vm.space, o, name)
}

fn sk_object(vm: &Vm, o: ObjRef, name: &str) -> Result<Option<ObjRef>, VmError> {
    checked_prop(vm, o, name)?;
    object(&vm.space, o, name)
}

fn sk_physics(vm: &Vm, o: ObjRef) -> Result<String, VmError> {
    checked_prop(vm, o, "Physics")?;
    physics(&vm.space, o)
}

/// The box (origin, box extent) of live, recorded, colliding entry `c` of exact class `Engine.SkeletalMeshComponent`
/// on receiver `owner` (module documentation, steps 1 to 8). Writes, loads and draws nothing.
pub fn skeletal_box(vm: &Vm, owner: ObjRef, c: ObjRef) -> Result<([f32; 3], [f32; 3]), VmError> {
    let component_owner = sk_object(vm, c, "Owner")?;
    // 1. A sleeping rigid body (section 1.1: gated on WorldInfo.bBegunPlay).
    if let Some(o) = component_owner {
        resident(vm, o)?;
        if sk_physics(vm, o)? == "PHYS_RigidBody" && int(vm, c, "FramesPhysicsAsleep")? > 5 && world_has_begun_play(vm)? {
            return Err(NotYet::layer_absent(SLEEPING, BOUNDS_LAYER, GAPS_RECORD).into());
        }
    }
    // 2. A skipped pose update (section 1.2: keeps previous Bounds).
    if sk_flag(vm, c, "bSkipUpdateSkelPose")? {
        return Err(NotYet::layer_absent(SKIP_POSE, BOUNDS_LAYER, GAPS_RECORD).into());
    }
    // 3. Visible or not (section 1.3: DetailMode > ENGINE_DETAIL_MODE forces visible = false).
    let detail_mode = sk_byte(vm, c, "DetailMode")?;
    let visible = if detail_mode > ENGINE_DETAIL_MODE {
        false
    } else {
        let owner_shown = match component_owner {
            None => true,
            Some(o) => !sk_flag(vm, o, "bHidden")? || sk_flag(vm, c, "bIgnoreOwnerHidden")?,
        };
        (!sk_flag(vm, c, "HiddenGame")? && owner_shown) || sk_flag(vm, c, "bCastHiddenShadow")?
    };
    let mesh = resident_object(vm, c, "SkeletalMesh")?;
    // 4. Source a (section 1.4: unchecked SkeletalMesh dereference -> VmError::Script).
    if !visible || sk_flag(vm, c, "bComponentUseFixedSkelBounds")? {
        let Some(mesh) = mesh else {
            return Err(VmError::Script {
                function: "Actor.GetBoundingCylinder".to_string(),
                message: HIDDEN_NO_MESH.to_string(),
            });
        };
        // Source a / local_to_world only checks whether `ParentAnimComponent` is set (never reads its fields),
        // so an unloaded parent handle must not trigger a spurious residency refusal here.
        let parent = sk_object(vm, c, "ParentAnimComponent")?;
        return stored_box(vm, owner, c, mesh, c, Some(mesh), parent);
    }
    // 5. Source b (section 1.5: ParentAnimComponent fixed bounds + ParentAnimComponent.RootBoneTranslation).
    let parent = resident_object(vm, c, "ParentAnimComponent")?;
    if let Some(p) = parent
        && sk_flag(vm, p, "bComponentUseFixedSkelBounds")?
        && let Some(parent_mesh) = resident_object(vm, p, "SkeletalMesh")?
    {
        return stored_box(vm, owner, c, parent_mesh, p, mesh, parent);
    }
    // 6. Sources c and d.
    let parent_asset = match parent {
        Some(p) => sk_object(vm, p, "PhysicsAsset")?.is_some(),
        None => false,
    };
    if sk_object(vm, c, "PhysicsAsset")?.is_some()
        && sk_flag(vm, c, "bHasValidBodies")?
        && can_use_bones(vm, c, component_owner, mesh, parent_asset)?
    {
        return Err(NotYet::layer_absent(BODIES, BODIES_LAYER, BOUNDS_RECORD).into());
    }
    if parent_asset && can_use_bones(vm, c, component_owner, mesh, parent_asset)? {
        if sk_flag(vm, c, "bUseBoundsFromParentAnimComponent")? {
            return Err(NotYet::layer_absent(PARENT_BOUNDS, BOUNDS_LAYER, BOUNDS_RECORD).into());
        }
        return Err(NotYet::layer_absent(BODIES, BODIES_LAYER, BOUNDS_RECORD).into());
    }
    // 7. Source e: Hub port guard until `new` applies templates (section 1.8), and 8. Source f.
    match mesh {
        None => Err(NotYet::not_read(TEMPLATE, BOUNDS_RECORD).into()),
        Some(mesh) => stored_box(vm, owner, c, mesh, c, Some(mesh), parent),
    }
}

/// Computes the skeletal component local-to-world matrix for component `c` on receiver `owner` (section 1.6). Read-only.
fn local_to_world(vm: &Vm, owner: ObjRef, c: ObjRef, own_mesh: Option<ObjRef>, parent: Option<ObjRef>) -> Result<Mat4, VmError> {
    let space = &vm.space;
    let component_owner = sk_object(vm, c, "Owner")?;
    let transform_from_parent = int(vm, c, "bTransformFromAnimParent")? != 0;
    if parent.is_some() && transform_from_parent {
        return Err(NotYet::layer_absent(WORLD_TRANSFORM, BONES_LAYER, GAPS_RECORD).into());
    }
    // 1. Parent matrix M_parent.
    let mut m_parent = match component_owner {
        None => mat_identity(),
        Some(o) if o != owner => {
            return Err(NotYet::layer_absent(WORLD_TRANSFORM, BONES_LAYER, GAPS_RECORD).into());
        }
        Some(o) => {
            let draw = sk_float(vm, o, "DrawScale")? as f64;
            let draw3 = vector(space, o, &sk_field(vm, o, "DrawScale3D")?, "DrawScale3D")?;
            let pre_pivot = vector(space, o, &sk_field(vm, o, "PrePivot")?, "PrePivot")?;
            let owner_rot = rotator(vm, o, "Rotation")?;
            let location = vector(space, o, &sk_field(vm, o, "Location")?, "Location")?;
            let s = mat_scale([draw * draw3[0] as f64, draw * draw3[1] as f64, draw * draw3[2] as f64]);
            let neg_pivot = mat_translation([-(pre_pivot[0] as f64), -(pre_pivot[1] as f64), -(pre_pivot[2] as f64)]);
            let rot = mat_rotation(owner_rot);
            let loc = mat_translation([location[0] as f64, location[1] as f64, location[2] as f64]);
            mat_mul(mat_mul(mat_mul(s, neg_pivot), rot), loc)
        }
    };
    // 2. Absolute* modifiers applied to M_parent in exact order.
    if sk_flag(vm, c, "AbsoluteTranslation")? {
        m_parent[3][0] = 0.0;
        m_parent[3][1] = 0.0;
        m_parent[3][2] = 0.0;
    }
    if sk_flag(vm, c, "AbsoluteScale")? {
        for row in m_parent.iter_mut().take(3) {
            let sq = row[0] * row[0] + row[1] * row[1] + row[2] * row[2];
            if sq > 1e-8 {
                let inv = 1.0 / sqrt_f64(sq);
                row[0] *= inv;
                row[1] *= inv;
                row[2] *= inv;
            }
        }
    }
    if sk_flag(vm, c, "AbsoluteRotation")? {
        let mut lens = [0.0; 3];
        for r in 0..3 {
            let sq = m_parent[r][0] * m_parent[r][0] + m_parent[r][1] * m_parent[r][1] + m_parent[r][2] * m_parent[r][2];
            lens[r] = sqrt_f64(sq);
        }
        for r in 0..3 {
            for k in 0..3 {
                m_parent[r][k] = if r == k { lens[r] } else { 0.0 };
            }
        }
    }
    // 3. Component local matrix M_comp.
    let s_comp = if int(vm, c, "bRemoveRootBoneScale")? != 0 {
        1.0
    } else {
        sk_float(vm, c, "Scale")? as f64
    };
    let scale3 = vector(space, c, &sk_field(vm, c, "Scale3D")?, "Scale3D")?;
    let comp_rot = rotator(vm, c, "Rotation")?;
    let comp_trans = vector(space, c, &sk_field(vm, c, "Translation")?, "Translation")?;
    let m_comp = mat_mul(
        mat_mul(
            mat_scale([s_comp * scale3[0] as f64, s_comp * scale3[1] as f64, s_comp * scale3[2] as f64]),
            mat_rotation(comp_rot),
        ),
        mat_translation([comp_trans[0] as f64, comp_trans[1] as f64, comp_trans[2] as f64]),
    );
    let mut m = mat_mul(m_comp, m_parent);
    // 4. Skeletal mesh asset origin / rotation offset (M_mesh).
    let force_raw = int(vm, c, "bForceRawOffset")? != 0;
    if let Some(mesh) = own_mesh
        && !force_raw
        && (parent.is_none() || !transform_from_parent)
    {
        let mesh_origin = vector(space, mesh, &sk_field(vm, mesh, "Origin")?, "Origin")?;
        let mesh_rot = rotator(vm, mesh, "RotOrigin")?;
        let m_mesh = mat_mul(
            mat_translation([mesh_origin[0] as f64, mesh_origin[1] as f64, mesh_origin[2] as f64]),
            mat_rotation(mesh_rot),
        );
        m = mat_mul(m_mesh, m);
    }
    Ok(m)
}

/// The simplest world transform kept for `CylinderComponent`'s [`translated_unit_transform`].
fn simple_transform(vm: &Vm, owner: ObjRef, c: ObjRef) -> Result<Option<(f32, [f32; 3])>, VmError> {
    let space = &vm.space;
    let component_owner = sk_object(vm, c, "Owner")?;
    let translation = vector(space, c, &sk_field(vm, c, "Translation")?, "Translation")?;
    let mut absolute = false;
    for name in ["AbsoluteTranslation", "AbsoluteRotation", "AbsoluteScale"] {
        absolute |= sk_flag(vm, c, name)?;
    }
    if absolute
        || component_owner != Some(owner)
        || !rotation_zero(vm, c)?
        || !rotation_zero(vm, owner)?
        || vector(space, owner, &sk_field(vm, owner, "PrePivot")?, "PrePivot")? != [0.0; 3]
    {
        return Ok(None);
    }
    let Some(s) = uniform_scale(combined_scale(vm, c, component_owner)?) else { return Ok(None) };
    if translation != [0.0; 3] && s != 1.0 {
        return Ok(None);
    }
    Ok(Some((s, translation)))
}

/// The translated case of the simplest world transform, for `CylinderComponent`: the component's `Translation` when
/// the three Absolute flags are clear, `owner` is its `Owner`, both rotations and the owner's `PrePivot` are zero and
/// the combined scale is exactly 1 on every axis; `None` otherwise. Reads only.
pub(crate) fn translated_unit_transform(vm: &Vm, owner: ObjRef, c: ObjRef) -> Result<Option<[f32; 3]>, VmError> {
    Ok(match simple_transform(vm, owner, c)? {
        Some((s, t)) if s == 1.0 => Some(t),
        _ => None,
    })
}

fn uniform_scale(scale: [f32; 3]) -> Option<f32> {
    let s = scale[0];
    (scale[1] == s && scale[2] == s && s.is_finite() && s > 0.0).then_some(s)
}

/// Step 6's "can use the bones".
fn can_use_bones(
    vm: &Vm,
    c: ObjRef,
    component_owner: Option<ObjRef>,
    mesh: Option<ObjRef>,
    parent_asset: bool,
) -> Result<bool, VmError> {
    let scale = combined_scale(vm, c, component_owner)?;
    let uniform = (scale[0] - scale[1]).abs() <= UNIFORM
        && (scale[1] - scale[2]).abs() <= UNIFORM
        && (scale[0] - scale[2]).abs() <= UNIFORM;
    let Some(mesh) = mesh.filter(|_| uniform) else {
        return Ok(false);
    };
    if parent_asset {
        return Ok(true);
    }
    let bases = space_bases(vm, c)?;
    if bases == 0 {
        return Ok(false);
    }
    match crate::world::skeletal::mesh_bounds(vm, mesh)? {
        Some(b) => Ok(bases == b.bones),
        None => Err(NotYet::layer_absent(SKELETAL_BOUNDS, STORED_LAYER, BOUNDS_RECORD).into()),
    }
}

/// Sources a, b, and f: transforms `bounds_mesh`'s stored bounds plus `root_source.RootBoneTranslation` by `c`'s
/// `LocalToWorld`, checks step 6 (`PER_BONE` on `own_mesh`), and applies `c.BoundsScale`.
fn stored_box(
    vm: &Vm,
    owner: ObjRef,
    c: ObjRef,
    bounds_mesh: ObjRef,
    root_source: ObjRef,
    own_mesh: Option<ObjRef>,
    parent: Option<ObjRef>,
) -> Result<([f32; 3], [f32; 3]), VmError> {
    let space = &vm.space;
    let Some(bounds) = crate::world::skeletal::mesh_bounds(vm, bounds_mesh)? else {
        return Err(NotYet::layer_absent(SKELETAL_BOUNDS, STORED_LAYER, BOUNDS_RECORD).into());
    };
    let m = local_to_world(vm, owner, c, own_mesh, parent)?;
    // Step 6 (section 1.7): per-poly collision bone KDOP union on `this`.
    if let Some(m_own) = own_mesh
        && space_bases(vm, c)? > 0
        && list_len(vm, m_own, "PerPolyCollisionBones")? > 0
    {
        return Err(NotYet::layer_absent(PER_BONE, PER_BONE_LAYER, GAPS_RECORD).into());
    }
    let root = vector(space, root_source, &sk_field(vm, root_source, "RootBoneTranslation")?, "RootBoneTranslation")?;
    let bounds_scale = sk_float(vm, c, "BoundsScale")? as f64;
    let o = [
        bounds.origin[0] as f64 + root[0] as f64,
        bounds.origin[1] as f64 + root[1] as f64,
        bounds.origin[2] as f64 + root[2] as f64,
    ];
    let ex = bounds.extent[0] as f64;
    let ey = bounds.extent[1] as f64;
    let ez = bounds.extent[2] as f64;
    let mut origin = [0.0f32; 3];
    let mut extent = [0.0f32; 3];
    for k in 0..3 {
        origin[k] = (o[0] * m[0][k] + o[1] * m[1][k] + o[2] * m[2][k] + m[3][k]) as f32;
        extent[k] = (((ex * m[0][k]).abs() + (ey * m[1][k]).abs() + (ez * m[2][k]).abs()) * bounds_scale) as f32;
    }
    Ok((origin, extent))
}

/// `Scale` × `Scale3D`, times the owner's `DrawScale` × `DrawScale3D` when there is an owner.
fn combined_scale(vm: &Vm, c: ObjRef, component_owner: Option<ObjRef>) -> Result<[f32; 3], VmError> {
    let space = &vm.space;
    let own = sk_float(vm, c, "Scale")?;
    let own3 = vector(space, c, &sk_field(vm, c, "Scale3D")?, "Scale3D")?;
    let mut out = own3.map(|v| v * own);
    if let Some(o) = component_owner {
        let draw = sk_float(vm, o, "DrawScale")?;
        let draw3 = vector(space, o, &sk_field(vm, o, "DrawScale3D")?, "DrawScale3D")?;
        for k in 0..3 {
            out[k] *= draw * draw3[k];
        }
    }
    Ok(out)
}

/// The length of `c`'s `SpaceBases` (a script array).
fn space_bases(vm: &Vm, c: ObjRef) -> Result<usize, VmError> {
    list_len(vm, c, "SpaceBases")
}

/// The length of array field `name` of `o`; another kind is a `VmError::Script` naming it.
fn list_len(vm: &Vm, o: ObjRef, name: &str) -> Result<usize, VmError> {
    let v = sk_field(vm, o, name)?;
    v.elements().map(<[Value]>::len).ok_or_else(|| wrong(vm, o, name, "an array", &v))
}

/// Int field `name` of `o`; another kind is a `VmError::Script` naming it.
fn int(vm: &Vm, o: ObjRef, name: &str) -> Result<i32, VmError> {
    match sk_field(vm, o, name)? {
        Value::Int(i) => Ok(i),
        other => Err(wrong(vm, o, name, "an int", &other)),
    }
}

/// Reads rotator field `name` of `o` as `[Pitch, Yaw, Roll]`, read by name lookup only.
fn rotator(vm: &Vm, o: ObjRef, name: &str) -> Result<[i32; 3], VmError> {
    let space = &vm.space;
    let v = sk_field(vm, o, name)?;
    let s = v.as_struct().ok_or_else(|| wrong(vm, o, name, "a rotator", &v))?;
    let layout = space.classes.struct_layout(s.ty).ok_or_else(|| wrong(vm, o, name, "a rotator", &v))?;
    let mut out = [0i32; 3];
    for (idx, member) in ["Pitch", "Yaw", "Roll"].iter().enumerate() {
        let slot = space
            .names
            .find(member)
            .and_then(|id| layout.field(id))
            .filter(|(_, d)| matches!(d.kind, ow_object::layout::PropKind::Int) && d.array_dim == 1)
            .and_then(|(entry, _)| usize::try_from(entry).ok())
            .and_then(|i| s.fields.get(i));
        match slot {
            Some(Value::Int(n)) => out[idx] = *n,
            _ => return Err(wrong(vm, o, name, "a rotator", &v)),
        }
    }
    Ok(out)
}

/// Whether rotator field `Rotation` of `o` is zero in its three members, read by name lookup only.
fn rotation_zero(vm: &Vm, o: ObjRef) -> Result<bool, VmError> {
    Ok(rotator(vm, o, "Rotation")? == [0, 0, 0])
}

/// Object field `name` of `o`, which must be resident when set (else refusal N).
fn resident_object(vm: &Vm, o: ObjRef, name: &str) -> Result<Option<ObjRef>, VmError> {
    let found = sk_object(vm, o, name)?;
    if let Some(x) = found {
        resident(vm, x)?;
    }
    Ok(found)
}

/// A `VmError::Script` naming field `name` of `o` and the kind it held.
fn wrong(vm: &Vm, o: ObjRef, name: &str, wanted: &str, v: &Value) -> VmError {
    VmError::Script {
        function: "Actor.GetBoundingCylinder".to_string(),
        message: format!("{}.{name} holds {}, expected {wanted}", ow_attr::eval::class_path(&vm.space, o), v.kind_name()),
    }
}

// The tests are in `bounding_cylinder_tests.rs`, beside the bounding cylinder's fixture.
