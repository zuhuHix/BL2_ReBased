//! Owner: lane IMPL-LINK1-RBPHYSICS / IMPL-PLAYER-PAWN-TAIL-AND-PAWN-DATA-GAPS. `maya:8` after the collision setters,
//! in `ParityMode::Off`: `WillowPawn.InitializeRBPhysics` (2.A), `WillowPlayerPawn.GetLinearColor` (2.D) and
//! `WillowPlayerPawn.OnNativeApplyBodyClassStartingValuesHook` (2.F). 2.C (`GetFirstPersonWeaponHoldDef`) is in
//! [`super::weapon_hold`]. 2.B (`WillowPawn.InitializeBehaviorProviders`) is not bound here: the kernel pack binds its
//! rule (`ow_behavior::kernel::natives`, NATIVE_INITIALIZE_BEHAVIOR_PROVIDERS.md; #744), and a placeholder here made
//! that binding a duplicate registration (#744's landing check). Nor is 2.E
//! (`MeshComponent.GetInstancedMaterialInstanceConstant`): its rule is `ow_inventory::equip::material_instances`
//! (#744), and the `NotRead` placeholder this module bound kept that rule out wherever both were registered, with no
//! error (lane PLACEHOLDER-SHADOWS). AI-assisted (Claude Code; updated by Antigravity / Gemini 4 Neon).
//!
//! **Clean room.** Implemented from `docs/verification/NATIVE_LINK1_RBPHYSICS_AND_AFTER.md` section 2 (#738),
//! `docs/verification/NATIVE_LINK1_RIGID_BODY_LAYER.md` section 3.1 (#763), and
//! `docs/verification/NATIVE_PLAYER_PAWN_TAIL_AND_PAWN_DATA_GAPS.md` section 1 (#919, decision 2026-12-05-46) alone;
//! this lane did not read the executable. **Every rule is UNVERIFIED in the running game.** Reference keeps the stub
//! policy.
//!
//! **2.A `InitializeRBPhysics`**, load-free. The pawn declares `bDeleteMe`, `Physics` (a byte),
//! `Components` (an array of object references), `CollisionComponent` and `bPushesRigidBodies`, else
//! `VmError::Script`. With `bDeleteMe` set: nothing. Else the walk over `Components` in order, after the `Physics`
//! filter (with `PHYS_RigidBody`, 10, only the `CollisionComponent`), None entries skipped. **The entry checks run
//! first, in one pass, before any answer** (review of #742): over every entry the walk meets, and the
//! `CollisionComponent` when `bPushesRigidBodies` is set, a store handle not loaded (or a slotless stand-in) is
//! [`NOT_LOADED`] (`NotRead`), and the field the attached test reads must be declared (`bAttached` a bool on a
//! template receiver, `Owner` an object on a live one), else `VmError::Script`. Then, in order, whether an entry is
//! **attached**: on a template receiver (`Origin::Default`), its `bAttached`; on a live one, **the attach record under
//! the pawn only** (`actors::attached_to`; NATIVE_COMPONENT_BOUNDS.md section 7 A, as `bounding_cylinder`'s live path
//! reads it): a live entry's own `bAttached` is not read. A live entry not in the record follows refusal L's
//! convention (`bounding_cylinder::REFUSAL_L` and its layer, `LayerAbsent`): attachment is unknown.
//!
//! **A template receiver** (review r1 of #763, the hub's ruling): an attached entry is [`RIGID_BODY`] (`LayerAbsent`,
//! [`RIGID_LAYER`]), as before, and a template is never written.
//!
//! **A live receiver: the 6-bucket class dispatch** (NATIVE_PLAYER_PAWN_TAIL_AND_PAWN_DATA_GAPS.md section 1.1,
//! covering all 160 `Engine.ActorComponent` classes across all 9 installed packages with zero remainder). The visit is
//! **fixed** unless the pawn's `Physics` is `PHYS_RigidBody` (10). Each attached entry is answered by its **first
//! native class** (`render_hooks::first_native`):
//! - **Bucket 2** ([`SET_UP_SKELETAL`], 8 classes: `SkeletalMeshComponent` and its 7 subclasses): the skeletal rule
//!   below;
//! - **Bucket 3** ([`SET_UP_STATIC_MESH`], 6 classes: `StaticMeshComponent` and its 5 non-instanced subclasses): no-op
//!   when `StaticMesh` is None, `BodyInstance` is Some, `bDisableAllRigidBody` is set, or `BlockRigidBody` is clear
//!   (cooked `Engine.upk` name `PrimitiveComponent.BlockRigidBody`, no leading `b`; OR-ed with `BlockRigidBodyPhysX`
//!   when `EngineObject`'s `PhysXLevel > 0`), else [`RIGID_BODY`] (`LayerAbsent`, [`RIGID_LAYER`]);
//! - **Bucket 4** ([`SET_UP_FORCE_FIELD`], 6 classes: `NxForceFieldComponent` and its 5 subclasses): no-op when
//!   `ForceField` pointer is non-zero, else [`RIGID_BODY`] (`LayerAbsent`, [`RIGID_LAYER`]);
//! - **Bucket 5** ([`SET_UP_BRUSH`], `Engine.BrushComponent`): no-op when (`Brush` is None, `BrushPhysDesc` is zero,
//!   and `CachedPhysBrushData.CachedConvexElements` is empty — cooked `Engine.upk` `KCachedConvexData_Mirror` struct),
//!   or `BodyInstance` is Some, or `bDisableAllRigidBody` is set, else [`RIGID_BODY`] (`LayerAbsent`, [`RIGID_LAYER`]);
//! - **Bucket 6** ([`SET_UP_HEIGHTFIELD`], `Engine.TerrainComponent` and
//!   `Engine.LandscapeHeightfieldCollisionComponent`): no-op when `BlockRigidBody` is clear, `BodyInstance` is Some,
//!   or `bDisableAllRigidBody` is set, else [`RIGID_BODY`] (`LayerAbsent`, [`RIGID_LAYER`]);
//! - **Bucket 1** (all remaining 137 `Engine.ActorComponent` subclasses — all 64 non-primitive `ActorComponent`s, all
//!   4 `ApexComponentBase` subclasses, `InstancedStaticMeshComponent`, and all 68 shape-less `PrimitiveComponent`s):
//!   exact no-op with zero writes. A non-`ActorComponent` entry is a `VmError::Script` data error.
//!
//! **The skeletal rule.** With `bDisableAllRigidBody` set: nothing (its attachments are not visited). Else, in order:
//! `bUseSingleBodyPhysics` not 0 is [`RIGID_BODY`] (one body from the asset); `bHasPhysicsAssetInstance` set with a
//! `SkeletalMesh` is [`RIGID_BODY`] (the asset's bodies); when `ClothSim` is zero and `SkeletalMesh` is Some, the mesh
//! must be resident (else [`NOT_LOADED`], `NotRead`), while the cloth-metal helper itself is an exact no-op because
//! `ClothSim` is guaranteed zero inside `InitializeRBPhysics` (section 1.2); `bEnableSoftBodySimulation` set is
//! [`RIGID_BODY`] (the soft body). Otherwise the writes: `bSkelCompFixed` := fixed, and `ClothMeshIndexData` := empty
//! when `ClothSim` is zero. Then each `Attachments` entry's `Component` in the attach record under the same owner gets
//! the same 6-bucket dispatch, recursively, in array order; one not in the record is not visited, unless its
//! `AttachedToSkelComponent` names this entry: then the port's attach record cannot tell whether it is attached, and
//! it is [`UNRECORDED_ATTACHMENT`] (`LayerAbsent`, [`BOUNDS_LAYER`], matching Refusal L; section 1.3).
//!
//! **The preflight.** Every refusal comes **before the first write**, over the whole walk and its recursion: the
//! declarations (each flag and field with its kind, else `VmError::Script`); every entry, attachment component and
//! mesh resident (else [`NOT_LOADED`], `NotRead`); refusal L; the buckets above; and `SetPushesRigidBodies`' own
//! refusal, folded in (set, with a `CollisionComponent`: the same attached test, [`RIGID_BODY`] or refusal L). So no
//! refusal follows a write, and none needs the partial-writes prefix (the game writes component by component; the
//! ordering is the port's). The physics scene is treated as present, as the note rules. Then
//! `SetPushesRigidBodies(bPushesRigidBodies)`: clear (the port makes no pushing body) is nothing, and the same-value
//! write is skipped. No entry and no pushing body: nothing. **UNVERIFIED** in the running game.
//!
//! **2.D `GetLinearColor(C)`:** each of R, G, B and A as `byte as f32 * (1.0f32 / 255.0)` (an f32 multiply by the f32
//! constant, not a divide). Nothing written.
//!
//! **2.F `OnNativeApplyBodyClassStartingValuesHook()`:** `ImmuneToFallingDamage` := true (declared as a bool, else
//! `VmError::Script`); nothing else.

use std::rc::Rc;

use ow_core::NotYet;
use ow_object::heap::Origin;
use ow_object::ids::{ClassId, ObjRef, PropAddr};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;

use super::bounding_cylinder::{BOUNDS_LAYER, REFUSAL_L};
use super::component_setters::{Want, after_writes, bad, bool_of, fits, object_of, schemas, write};
use super::online::EngineObject;

/// The record of the rules.
pub const RECORD: &str = "docs/verification/NATIVE_LINK1_RBPHYSICS_AND_AFTER.md";
/// The native keys.
pub const INITIALIZE_RB_PHYSICS: &str = "WillowPawn.InitializeRBPhysics()";
pub const GET_LINEAR_COLOR: &str = "WillowPlayerPawn.GetLinearColor(color)";
pub const APPLY_HOOK: &str = "WillowPlayerPawn.OnNativeApplyBodyClassStartingValuesHook()";
/// 2.A's refusals.
pub const RIGID_BODY: &str = "WillowPawn.InitializeRBPhysics: a component's rigid body";
pub const RIGID_LAYER: &str = "a physics layer (rigid bodies)";
pub const NOT_LOADED: &str = "WillowPawn.InitializeRBPhysics: a component the store has not loaded (a load is a write)";
/// The class table's record.
pub const RECORD_LAYER: &str = "docs/verification/NATIVE_LINK1_RIGID_BODY_LAYER.md";
/// The full 160-class dispatch, cloth no-op, and back-linked attachment record.
pub const RECORD_GAPS: &str = "docs/verification/NATIVE_PLAYER_PAWN_TAIL_AND_PAWN_DATA_GAPS.md";
/// Bucket 2: first native classes that take the skeletal rule (all 8 `SkeletalMeshComponent` classes; section 1.1).
pub const SET_UP_SKELETAL: [&str; 8] = [
    "Engine.SkeletalMeshComponent",
    "GearboxFramework.GearboxSkeletalMeshComponent",
    "WillowGame.CustomSkeletalMeshComponent",
    "WillowGame.GearLikenessMeshComponent",
    "WillowGame.WillowPreviewComponent",
    "WillowGame.PerchPreviewComponent",
    "WillowGame.PhysicsJumpPreviewComponent",
    "WillowGame.WillowPopulationPointPreviewComponent",
];
/// Bucket 3: first native classes that take `StaticMeshComponent`'s set-up (all 6 non-instanced subclasses; section 1.1).
pub const SET_UP_STATIC_MESH: [&str; 6] = [
    "Engine.StaticMeshComponent",
    "Engine.BlockingMeshComponent",
    "Engine.CoverMeshComponent",
    "Engine.InteractiveFoliageComponent",
    "Engine.SplineMeshComponent",
    "GearboxFramework.GearboxStaticMeshComponent",
];
/// Bucket 4: first native classes that take `NxForceFieldComponent`'s set-up (all 6 force-field classes; section 1.1).
pub const SET_UP_FORCE_FIELD: [&str; 6] = [
    "Engine.NxForceFieldComponent",
    "Engine.NxForceFieldCylindricalComponent",
    "Engine.NxForceFieldGenericComponent",
    "Engine.NxForceFieldRadialComponent",
    "Engine.NxForceFieldTornadoComponent",
    "WillowGame.NxFootForceFieldComponent",
];
/// Bucket 5: `Engine.BrushComponent` (section 1.1).
pub const SET_UP_BRUSH: [&str; 1] = ["Engine.BrushComponent"];
/// Bucket 6: heightfield components (section 1.1).
pub const SET_UP_HEIGHTFIELD: [&str; 2] = [
    "Engine.TerrainComponent",
    "Engine.LandscapeHeightfieldCollisionComponent",
];
/// An `Attachments` component back-linked to its entry but not in the attach record (`LayerAbsent`, [`BOUNDS_LAYER`]).
pub const UNRECORDED_ATTACHMENT: &str = "WillowPawn.InitializeRBPhysics: an attachment back-linked to its parent but \
     not in the attach record (the port cannot tell whether it is attached)";
/// The skeletal fields the rule reads, with their kinds (the two arrays' element kinds are checked apart).
const SKELETAL_FIELDS: [(&str, Want); 9] = [
    ("bDisableAllRigidBody", Want::Bool),
    ("bHasPhysicsAssetInstance", Want::Bool),
    ("bSkelCompFixed", Want::Bool),
    ("bEnableSoftBodySimulation", Want::Bool),
    ("bUseSingleBodyPhysics", Want::Int),
    ("ClothSim", Want::Struct),
    ("ClothMeshIndexData", Want::Array),
    ("SkeletalMesh", Want::Object),
    ("Attachments", Want::Array),
];
/// Bucket 3 (`StaticMeshComponent`) fields (cooked `Engine.upk`: `PrimitiveComponent.BlockRigidBody`, no leading `b`).
const STATIC_MESH_FIELDS: [(&str, Want); 4] = [
    ("StaticMesh", Want::Object),
    ("BodyInstance", Want::Object),
    ("bDisableAllRigidBody", Want::Bool),
    ("BlockRigidBody", Want::Bool),
];
/// Bucket 5 (`BrushComponent`) fields (cooked `Engine.upk`: `CachedPhysBrushData` is `KCachedConvexData_Mirror` struct).
const BRUSH_FIELDS: [(&str, Want); 5] = [
    ("Brush", Want::Object),
    ("BrushPhysDesc", Want::Struct),
    ("CachedPhysBrushData", Want::Struct),
    ("BodyInstance", Want::Object),
    ("bDisableAllRigidBody", Want::Bool),
];
/// Bucket 6 (`TerrainComponent` / `LandscapeHeightfieldCollisionComponent`) fields.
const HEIGHTFIELD_FIELDS: [(&str, Want); 3] = [
    ("BlockRigidBody", Want::Bool),
    ("BodyInstance", Want::Object),
    ("bDisableAllRigidBody", Want::Bool),
];

/// [`NOT_LOADED`] naming the entry: `"<NOT_LOADED>: <class> <path>"`, the path the store's handle records (else the
/// object's path), as `tree_ticks::not_loaded` names its object.
pub fn not_loaded(vm: &Vm, entry: ObjRef) -> String {
    let class = vm
        .space
        .heap
        .get(entry)
        .ok()
        .and_then(|x| vm.space.classes.get_layout(x.class))
        .map_or_else(String::new, |l| l.path().as_str().to_string());
    let path = vm.defs.handle_path(entry).unwrap_or_else(|| crate::pools::object_path(&vm.space, entry));
    format!("{NOT_LOADED}: {class} {path}")
}
/// `PHYS_RigidBody`.
pub const PHYS_RIGID_BODY: u8 = 10;
const RB: &str = "WillowPawn.InitializeRBPhysics";

fn check_not_skipped(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let Some(prop) = vm.space.prop(class, name) else {
        return Ok(());
    };
    let mut cur = Some(o);
    for _ in 0..64 {
        let Some(h) = cur else {
            break;
        };
        if vm.defs.is_skipped_or_inherited(&vm.space, h, prop) {
            return Err(NotYet::not_read(format!("{what}: {name} was skipped during decode"), RECORD_GAPS).into());
        }
        cur = vm.space.heap.get(h).ok().and_then(|obj| obj.archetype);
    }
    Ok(())
}

fn read(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Value, VmError> {
    check_not_skipped(vm, o, name, what)?;
    super::component_setters::Slots::of(o).required(vm, name, what)
}

fn resident(vm: &Vm, o: ObjRef) -> Result<bool, VmError> {
    let x = vm.space.heap.get(o)?;
    let slotless = vm.space.classes.get_layout(x.class).is_some_and(|l| x.slots.len() < l.slot_count() as usize);
    Ok(!(vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || slotless))
}

/// The entry checks of the first pass (module documentation): resident, and the attached test's field declared.
fn check_entry(vm: &Vm, template: bool, entry: ObjRef) -> Result<(), VmError> {
    if !resident(vm, entry)? {
        return Err(NotYet::not_read(not_loaded(vm, entry), RECORD).into());
    }
    if template {
        schemas(vm, entry, &[("bAttached", Want::Bool)], RB)
    } else {
        schemas(vm, entry, &[("Owner", Want::Object)], RB)
    }
}

/// Whether `entry` (checked) counts as attached (module documentation): `Some(true)` attached, `Some(false)` not
/// attached (a template entry with `bAttached` clear), `None` unknown (a live entry not in the attach record).
fn attached(vm: &Vm, pawn: ObjRef, template: bool, entry: ObjRef) -> Result<Option<bool>, VmError> {
    if template {
        return Ok(Some(bool_of(&read(vm, entry, "bAttached", RB)?, "bAttached", RB)?));
    }
    Ok(if crate::actors::attached_to(vm, entry, pawn)? { Some(true) } else { None })
}

/// The refusal for an entry by its attached state (`Ok` for a template entry not attached).
fn answer(state: Option<bool>) -> Result<(), VmError> {
    match state {
        Some(true) => Err(NotYet::layer_absent(RIGID_BODY, RIGID_LAYER, RECORD).into()),
        Some(false) => Ok(()),
        None => Err(NotYet::layer_absent(REFUSAL_L, BOUNDS_LAYER, RECORD).into()),
    }
}

/// One skeletal entry's writes (module documentation): `bSkelCompFixed`, and `ClothMeshIndexData` emptied when
/// `ClothSim` is zero.
struct SkeletalWrite {
    component: ObjRef,
    empty_cloth: bool,
}

/// `o` resident, else [`NOT_LOADED`] naming it.
fn require_resident(vm: &Vm, o: ObjRef) -> Result<(), VmError> {
    if resident(vm, o)? { Ok(()) } else { Err(NotYet::not_read(not_loaded(vm, o), RECORD).into()) }
}

/// The element kind of the array `name` on `o` (declared as an array, else a data error).
fn element_kind(vm: &Vm, o: ObjRef, name: &str) -> Result<PropKind, VmError> {
    match super::component_setters::declared(vm, o, name, RB)? {
        PropKind::Array(inner) => Ok(*inner),
        other => Err(bad(RB, format!("{name} is declared as {}, not an array", other.kind_name()))),
    }
}

/// Whether the pointer struct `v` is zero: every field an int 0, at any depth.
fn pointer_zero(v: &Value, name: &str) -> Result<bool, VmError> {
    match v {
        Value::Int(i) => Ok(*i == 0),
        Value::Struct(s) => {
            for f in &s.fields {
                if !pointer_zero(f, name)? {
                    return Ok(false);
                }
            }
            Ok(true)
        }
        other => Err(bad(RB, format!("{name} holds {}, not a pointer struct of ints", other.kind_name()))),
    }
}

fn flag(vm: &Vm, o: ObjRef, name: &str) -> Result<bool, VmError> {
    bool_of(&read(vm, o, name, RB)?, name, RB)
}

/// Whether `class` is `Engine.ActorComponent` or inherits from it. Refuses with `NotRead` if any hop along the
/// chain is an undefined class stub (or exceeds 256 links).
fn is_actor_component(vm: &Vm, entry: ObjRef, class: ClassId) -> Result<bool, VmError> {
    let mut cur = Some(class);
    for _ in 0..256 {
        let Some(c) = cur else {
            return Ok(false);
        };
        let Some(layout) = vm.space.classes.get_layout(c).filter(|l| l.is_defined()) else {
            return Err(NotYet::not_read(not_loaded(vm, entry), RECORD_GAPS).into());
        };
        if layout.path().as_str().eq_ignore_ascii_case("Engine.ActorComponent") {
            return Ok(true);
        }
        cur = layout.super_class();
    }
    Err(NotYet::not_read(not_loaded(vm, entry), RECORD_GAPS).into())
}

/// The world's `Engine.PhysXLevel`, or `0` when no `EngineObject` service is registered (section 1.1).
fn physx_level(vm: &Vm) -> Result<i32, VmError> {
    let Some(engine) = vm.service::<EngineObject>() else {
        return Ok(0);
    };
    let engine = engine.try_borrow().map_err(|_| VmError::ServiceBorrowed("EngineObject"))?.0;
    require_resident(vm, engine)?;
    check_not_skipped(vm, engine, "PhysXLevel", RB)?;
    let class = vm.space.heap.get(engine)?.class;
    let p = vm.space.prop(class, "PhysXLevel").ok_or_else(|| bad(RB, "the engine object declares no PhysXLevel"))?;
    match vm.space.classes.decl(p).map(|d| (&d.kind, d.array_dim)) {
        Some((PropKind::Int, 1)) => {}
        Some((k, _)) => return Err(bad(RB, format!("PhysXLevel is declared as {}, not a scalar int", k.kind_name()))),
        None => return Err(bad(RB, "PhysXLevel has no declaration")),
    }
    match vm.space.read(engine, PropAddr::scalar(p))? {
        Value::Int(i) => Ok(*i),
        other => Err(bad(RB, format!("PhysXLevel holds {}, not an int", other.kind_name()))),
    }
}

/// Bucket 3 (`StaticMeshComponent` and its 5 non-instanced subclasses; section 1.1, UNVERIFIED in game).
fn plan_static_mesh(vm: &Vm, entry: ObjRef) -> Result<(), VmError> {
    schemas(vm, entry, &STATIC_MESH_FIELDS, RB)?;
    if object_of(&read(vm, entry, "StaticMesh", RB)?, RB)?.is_none()
        || object_of(&read(vm, entry, "BodyInstance", RB)?, RB)?.is_some()
        || flag(vm, entry, "bDisableAllRigidBody")?
    {
        return Ok(());
    }
    let level = physx_level(vm)?;
    let mut block_rb = flag(vm, entry, "BlockRigidBody")?;
    if level > 0 {
        schemas(vm, entry, &[("BlockRigidBodyPhysX", Want::Bool)], RB)?;
        if flag(vm, entry, "BlockRigidBodyPhysX")? {
            block_rb = true;
        }
    }
    if !block_rb {
        return Ok(());
    }
    Err(NotYet::layer_absent(RIGID_BODY, RIGID_LAYER, RECORD_GAPS).into())
}

/// Bucket 4 (`NxForceFieldComponent` and its 5 subclasses; section 1.1, UNVERIFIED in game).
fn plan_force_field(vm: &Vm, entry: ObjRef) -> Result<(), VmError> {
    schemas(vm, entry, &[("ForceField", Want::Struct)], RB)?;
    if !pointer_zero(&read(vm, entry, "ForceField", RB)?, "ForceField")? {
        return Ok(());
    }
    Err(NotYet::layer_absent(RIGID_BODY, RIGID_LAYER, RECORD_GAPS).into())
}

/// Whether `BrushComponent.CachedPhysBrushData` (`KCachedConvexData_Mirror` in cooked `Engine.upk`) has an empty
/// `CachedConvexElements` array.
fn cached_convex_empty(vm: &Vm, entry: ObjRef) -> Result<bool, VmError> {
    let val = read(vm, entry, "CachedPhysBrushData", RB)?;
    let s = val.as_struct().ok_or_else(|| bad(RB, format!("CachedPhysBrushData holds {}, not a struct", val.kind_name())))?;
    let layout = vm.space.classes.struct_layout(s.ty).ok_or_else(|| bad(RB, "CachedPhysBrushData struct has no layout"))?;
    let (idx, decl) = vm
        .space
        .names
        .find("CachedConvexElements")
        .and_then(|n| layout.field(n))
        .ok_or_else(|| bad(RB, "CachedPhysBrushData declares no CachedConvexElements"))?;
    if !matches!(decl.kind, PropKind::Array(_)) || decl.array_dim != 1 {
        return Err(bad(
            RB,
            format!("CachedPhysBrushData.CachedConvexElements is declared as {}, not an array", decl.kind.kind_name()),
        ));
    }
    let elements = s
        .fields
        .get(idx as usize)
        .and_then(Value::elements)
        .ok_or_else(|| bad(RB, "CachedPhysBrushData.CachedConvexElements does not hold an array"))?;
    Ok(elements.is_empty())
}

/// Bucket 5 (`Engine.BrushComponent`; section 1.1, UNVERIFIED in game).
fn plan_brush(vm: &Vm, entry: ObjRef) -> Result<(), VmError> {
    schemas(vm, entry, &BRUSH_FIELDS, RB)?;
    let brush_none = object_of(&read(vm, entry, "Brush", RB)?, RB)?.is_none();
    let desc_zero = pointer_zero(&read(vm, entry, "BrushPhysDesc", RB)?, "BrushPhysDesc")?;
    let cached_empty = cached_convex_empty(vm, entry)?;
    let has_body = object_of(&read(vm, entry, "BodyInstance", RB)?, RB)?.is_some();
    let disabled = flag(vm, entry, "bDisableAllRigidBody")?;
    if (brush_none && desc_zero && cached_empty) || has_body || disabled {
        return Ok(());
    }
    Err(NotYet::layer_absent(RIGID_BODY, RIGID_LAYER, RECORD_GAPS).into())
}

/// Bucket 6 (`Engine.TerrainComponent` and `Engine.LandscapeHeightfieldCollisionComponent`; section 1.1, UNVERIFIED in game).
fn plan_heightfield(vm: &Vm, entry: ObjRef) -> Result<(), VmError> {
    schemas(vm, entry, &HEIGHTFIELD_FIELDS, RB)?;
    if !flag(vm, entry, "BlockRigidBody")?
        || object_of(&read(vm, entry, "BodyInstance", RB)?, RB)?.is_some()
        || flag(vm, entry, "bDisableAllRigidBody")?
    {
        return Ok(());
    }
    Err(NotYet::layer_absent(RIGID_BODY, RIGID_LAYER, RECORD_GAPS).into())
}

/// The 6-bucket dispatch on the attached, resident `entry` (module documentation): reads only. A skeletal entry that
/// passes adds its writes to `writes`, then its attachments in the record under `owner` are planned the same way.
/// `seen` stops a component met twice: a port guard (a data error here); the note does not rule a double visit, and the
/// attach record maps a component to its owner actor, not to an attachment parent (review of #768).
fn plan(
    vm: &Vm,
    owner: ObjRef,
    entry: ObjRef,
    seen: &mut Vec<ObjRef>,
    writes: &mut Vec<SkeletalWrite>,
) -> Result<(), VmError> {
    if seen.contains(&entry) {
        return Err(bad(RB, "a component met twice in the walk"));
    }
    seen.push(entry);
    let class = vm.space.heap.get(entry)?.class;
    let native = super::render_hooks::first_native(vm, class);
    let is = |list: &[&str]| native.as_deref().is_some_and(|n| list.iter().any(|p| n.eq_ignore_ascii_case(p)));
    if is(&SET_UP_STATIC_MESH) {
        return plan_static_mesh(vm, entry);
    }
    if is(&SET_UP_FORCE_FIELD) {
        return plan_force_field(vm, entry);
    }
    if is(&SET_UP_BRUSH) {
        return plan_brush(vm, entry);
    }
    if is(&SET_UP_HEIGHTFIELD) {
        return plan_heightfield(vm, entry);
    }
    if !is(&SET_UP_SKELETAL) {
        if is_actor_component(vm, entry, class)? {
            // Bucket 1 (137 of 160 classes; section 1.1): exact no-op with zero writes.
            return Ok(());
        }
        let named = native.unwrap_or_else(|| ow_attr::eval::class_path(&vm.space, entry));
        return Err(bad(RB, format!("{named} is not an Engine.ActorComponent")));
    }
    schemas(vm, entry, &SKELETAL_FIELDS, RB)?;
    if !matches!(element_kind(vm, entry, "ClothMeshIndexData")?, PropKind::Int) {
        return Err(bad(RB, "ClothMeshIndexData is not declared as an array of ints"));
    }
    let PropKind::Struct(attachment) = element_kind(vm, entry, "Attachments")? else {
        return Err(bad(RB, "Attachments is not declared as an array of structs"));
    };
    let member = vm.space.names.find("Component").and_then(|n| vm.space.classes.struct_layout(attachment)?.field(n));
    if !matches!(member, Some((_, d)) if matches!(d.kind, PropKind::Object { .. })) {
        return Err(bad(RB, "an Attachments entry declares no Component object"));
    }
    if flag(vm, entry, "bDisableAllRigidBody")? {
        return Ok(());
    }
    let single = match read(vm, entry, "bUseSingleBodyPhysics", RB)? {
        Value::Int(i) => i,
        other => return Err(bad(RB, format!("bUseSingleBodyPhysics holds {}, not an int", other.kind_name()))),
    };
    if single != 0 {
        return Err(NotYet::layer_absent(RIGID_BODY, RIGID_LAYER, RECORD).into());
    }
    let mesh = object_of(&read(vm, entry, "SkeletalMesh", RB)?, RB)?;
    if flag(vm, entry, "bHasPhysicsAssetInstance")? && mesh.is_some() {
        return Err(NotYet::layer_absent(RIGID_BODY, RIGID_LAYER, RECORD).into());
    }
    let empty_cloth = pointer_zero(&read(vm, entry, "ClothSim", RB)?, "ClothSim")?;
    if empty_cloth && let Some(mesh) = mesh {
        // Residency guard kept (section 0.1): native inspects SkeletalMesh before the cloth-metal helper no-ops when
        // ClothSim is zero (section 1.2).
        require_resident(vm, mesh)?;
    }
    if flag(vm, entry, "bEnableSoftBodySimulation")? {
        return Err(NotYet::layer_absent(RIGID_BODY, RIGID_LAYER, RECORD).into());
    }
    writes.push(SkeletalWrite { component: entry, empty_cloth });
    let list = read(vm, entry, "Attachments", RB)?;
    for item in list.elements().unwrap_or(&[]) {
        let component = super::body_composition::field(vm, item, "Component", "an Attachments entry")?;
        let Some(component) = object_of(&component, RB)? else { continue };
        require_resident(vm, component)?;
        if crate::actors::attached_to(vm, component, owner)? {
            plan(vm, owner, component, seen, writes)?;
        } else if back_linked(vm, component, entry)? {
            // Section 1.3: native checks Component.bAttached, not AttachedToSkelComponent; unknown attachment in the
            // port's attach record matches Refusal L's LayerAbsent boundary.
            return Err(NotYet::layer_absent(UNRECORDED_ATTACHMENT, BOUNDS_LAYER, RECORD_GAPS).into());
        }
    }
    Ok(())
}

/// Whether the resident `component`'s `AttachedToSkelComponent` names `parent` (false when its class declares none;
/// declared as anything but an object, a data error).
fn back_linked(vm: &Vm, component: ObjRef, parent: ObjRef) -> Result<bool, VmError> {
    let class = vm.space.heap.get(component)?.class;
    let Some(p) = vm.space.prop(class, "AttachedToSkelComponent") else {
        return Ok(false);
    };
    if !matches!(vm.space.classes.decl(p).map(|d| &d.kind), Some(PropKind::Object { .. })) {
        return Err(bad(RB, "AttachedToSkelComponent is not declared as an object"));
    }
    Ok(object_of(&read(vm, component, "AttachedToSkelComponent", RB)?, RB)? == Some(parent))
}

/// `WillowPawn.InitializeRBPhysics()` in Off (module documentation). Every refusal comes before the first write.
pub fn initialize_rb_physics(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let pawn = c.this.ok_or_else(|| bad(RB, "called without a pawn"))?;
    let vm: &Vm = c.vm;
    require_resident(vm, pawn)?;
    schemas(
        vm,
        pawn,
        &[
            ("bDeleteMe", Want::Bool),
            ("Components", Want::Array),
            ("CollisionComponent", Want::Object),
            ("bPushesRigidBodies", Want::Bool),
        ],
        RB,
    )?;
    if !matches!(super::component_setters::declared(vm, pawn, "Physics", RB)?, PropKind::Byte { .. }) {
        return Err(bad(RB, "Physics is not declared as a byte"));
    }
    let physics = match read(vm, pawn, "Physics", RB)? {
        Value::Byte(b) => b,
        other => return Err(bad(RB, format!("Physics holds {}, not a byte", other.kind_name()))),
    };
    if bool_of(&read(vm, pawn, "bDeleteMe", RB)?, "bDeleteMe", RB)? {
        return Ok(Value::None);
    }
    let template = matches!(vm.space.heap.get(pawn)?.origin, Origin::Default { .. });
    let collision = object_of(&read(vm, pawn, "CollisionComponent", RB)?, RB)?;
    let components = read(vm, pawn, "Components", RB)?;
    let mut walk = Vec::new();
    for item in components.elements().unwrap_or(&[]) {
        let Some(entry) = object_of(item, RB)? else { continue };
        if physics == PHYS_RIGID_BODY && Some(entry) != collision {
            continue;
        }
        walk.push(entry);
    }
    let pushing = if bool_of(&read(vm, pawn, "bPushesRigidBodies", RB)?, "bPushesRigidBodies", RB)? { collision } else { None };
    // The first pass: every entry's checks, before any answer.
    for &entry in walk.iter().chain(pushing.iter()) {
        check_entry(vm, template, entry)?;
    }
    if template {
        // Review r1 of #763: a template receiver keeps the physics `LayerAbsent` and is never written.
        for &entry in walk.iter().chain(pushing.iter()) {
            answer(attached(vm, pawn, template, entry)?)?;
        }
        return Ok(Value::None);
    }
    // A live receiver: the class table, every refusal before the first write.
    let fixed = physics != PHYS_RIGID_BODY;
    let (mut seen, mut writes) = (Vec::new(), Vec::new());
    for &entry in &walk {
        match attached(vm, pawn, false, entry)? {
            Some(_) => plan(vm, pawn, entry, &mut seen, &mut writes)?,
            None => answer(None)?,
        }
    }
    // `SetPushesRigidBodies`' own refusal, folded into the preflight (the hub's ruling).
    if let Some(entry) = pushing {
        answer(attached(vm, pawn, false, entry)?)?;
    }
    for w in &writes {
        fits(vm, w.component, "bSkelCompFixed", &Value::Bool(fixed), RB)?;
        if w.empty_cloth {
            fits(vm, w.component, "ClothMeshIndexData", &Value::array(Vec::new()), RB)?;
        }
    }
    let mut written = false;
    for w in writes {
        let done = write(c.vm, w.component, "bSkelCompFixed", Value::Bool(fixed), RB);
        if written {
            done.map_err(after_writes)?;
        } else {
            done?;
        }
        written = true;
        if w.empty_cloth {
            write(c.vm, w.component, "ClothMeshIndexData", Value::array(Vec::new()), RB).map_err(after_writes)?;
        }
    }
    Ok(Value::None)
}

/// The 2.D conversion of one byte.
pub fn byte_to_linear(b: u8) -> f32 {
    const SCALE: f32 = 1.0 / 255.0;
    f32::from(b) * SCALE
}

/// `WillowPlayerPawn.GetLinearColor(Color C)` (2.D).
pub fn get_linear_color(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPlayerPawn.GetLinearColor";
    let vm: &Vm = c.vm;
    let color = c.arg(0)?;
    let s = color.as_struct().ok_or_else(|| bad(WHAT, format!("C holds {}, not a struct", color.kind_name())))?;
    let layout = vm.space.classes.struct_layout(s.ty).ok_or_else(|| bad(WHAT, "a Color with no layout"))?;
    let field = |name: &str| -> Result<u8, VmError> {
        let (i, _) = vm.space.names.find(name).and_then(|n| layout.field(n)).ok_or_else(|| bad(WHAT, format!("Color has no {name}")))?;
        match s.fields.get(i as usize) {
            Some(Value::Byte(b)) => Ok(*b),
            other => Err(bad(WHAT, format!("Color.{name} holds {other:?}, not a byte"))),
        }
    };
    let rgba = [field("R")?, field("G")?, field("B")?, field("A")?];
    let ty = match vm.function(c.function).and_then(|d| d.result.as_ref()).map(|r| &r.kind) {
        Some(PropKind::Struct(t)) => *t,
        _ => return Err(bad(WHAT, "the return value is not declared as a struct")),
    };
    let out = vm.space.classes.struct_layout(ty).ok_or_else(|| bad(WHAT, "a LinearColor with no layout"))?;
    let mut fields = match out.zero() {
        Value::Struct(z) => z.fields.clone(),
        _ => return Err(bad(WHAT, "a LinearColor with no zero value")),
    };
    for (name, b) in ["R", "G", "B", "A"].into_iter().zip(rgba) {
        let (i, decl) =
            vm.space.names.find(name).and_then(|n| out.field(n)).ok_or_else(|| bad(WHAT, format!("LinearColor has no {name}")))?;
        if !matches!(decl.kind, PropKind::Float) {
            return Err(bad(WHAT, format!("LinearColor.{name} is not a float")));
        }
        fields[i as usize] = Value::Float(byte_to_linear(b));
    }
    Ok(Value::structure(ty, fields))
}

/// `WillowPlayerPawn.OnNativeApplyBodyClassStartingValuesHook()` (2.F).
pub fn apply_hook(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPlayerPawn.OnNativeApplyBodyClassStartingValuesHook";
    let pawn = c.this.ok_or_else(|| bad(WHAT, "called without a pawn"))?;
    require_resident(c.vm, pawn)?;
    schemas(c.vm, pawn, &[("ImmuneToFallingDamage", Want::Bool)], WHAT)?;
    write(c.vm, pawn, "ImmuneToFallingDamage", Value::Bool(true), WHAT)?;
    Ok(Value::None)
}

/// Binds the three keys (Off only; the caller checks the mode). A key bound first keeps its binding.
pub(crate) fn register(vm: &mut Vm) -> Result<(), VmError> {
    for (key, f) in [
        (INITIALIZE_RB_PHYSICS, initialize_rb_physics as fn(&mut NativeCall<'_>) -> Result<Value, VmError>),
        (GET_LINEAR_COLOR, get_linear_color),
        (APPLY_HOOK, apply_hook),
    ] {
        if !vm.has_native(key) {
            vm.register_native(key, Rc::new(f))?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "player_pawn_tail_tests.rs"]
mod tests;
