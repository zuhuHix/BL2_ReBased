//! Owner: lane IMPL-L5-LOOT-TOSS-AND-PICKUP-NATIVES. Link 5 (`loot_drop_on_kill`) drop-to-pickup natives
//! and explicit opt-in headless Off settings in `ParityMode::Off` only. AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! **Clean room.** Implemented from `docs/verification/NATIVE_L5_LOOT_TOSS_AND_PICKUP_SPAWN.md`
//! (PR #854, decision `2026-12-04-32`, sections 4–6 and Hub rulings R1–R3) alone; this lane did not read
//! the executable, `local/analysis/`, Ghidra, or REA output.
//!
//! **Every rule here is UNVERIFIED in the running game.** `ParityMode::Reference` binds nothing and stays
//! unchanged. Every native runs a strict write-free, load-free preflight before any mutation: unloaded/failed/slotless
//! objects refuse with typed `NotYet { NotPorted }` (preserving `HeapError::SlotMissing` on truncated runtime objects);
//! mistyped receivers, wrong argument or property kinds, `array_dim != 1` scalar fields, out-of-range ring-buffer
//! indices, declared-only structs, and non-finite floats refuse with `VmError::Script`; every heap/out write is dry-run
//! via `Heap::check_write_in` / `NativeCall::check_out` before any write commits.
//!
//! **Natives bound by [`register`] (Off only; keep-existing; zero duplicate keys):**
//! - **Hub ruling R1 (pure telemetry no-op):**
//!   - `WillowLeviathanService.RecordItemSpawnedEventForAllPlayers`
//!   - `WillowLeviathanService.RecordItemSpawnedEventForPlayer`
//! - **Gameplay-state / data natives (strict):**
//!   - `WillowInventory.GetUniqueID` (`DefinitionData.UniqueId` on `WillowWeapon` / `WillowItem` families; `0` on base
//!     `Engine.WillowInventory` and `Engine.Weapon`)
//!   - `RecentDropList.Add` / `Contains` (200-entry circular ring buffer `RecentDrops[200]` + `NextIndex`)
//!   - `SkeletalMeshComponent.GetSocketWorldLocationAndRotation` (fast-path `false` + zero outputs on missing
//!     `SkeletalMesh`, `None` socket name, or unknown socket/bone; typed `LayerAbsent` on matching socket + bone
//!     without modifying outputs)
//!   - `Actor.SpawnForMap` / `ISpawnActor.SpawnForMap` (7-arg stream delegating to `ow_world::actors::spawn`,
//!     supporting `bNoCollisionFail = true`)
//!   - `CylinderComponent.SetCylinderSize(NewRadius, NewHeight)` (writes `CollisionRadius`, `CollisionHeight`, and
//!     `bNeedsReattach = true` after deferred-reattach preflight)
//!   - `Actor.DetachComponent`, `ActorComponent.DetachFromAny`, `SkeletalMeshComponent.DetachComponent`
//!   - `WillowWeapon.NotifyWeaponBoneControl` (complete 3-class `IWeaponBoneController` census across actions `0..=3`,
//!     `SourcePartType` filter and `ControlName` matcher; write-free preflight)
//!   - `WillowPickup.DestroyPickupParticles`
//! - **Hub rulings R2 & R3 (explicit opt-in headless Off stand-ins; refused in `Reference`; typed `LayerAbsent`
//!   when off; logged as `UNVERIFIED` harness inputs when on):**
//!   - R2 ([`HeadlessWeaponPresentationNoOp`] / [`enable_headless_weapon_presentation_no_op`]):
//!     `WillowWeapon.PreRemoveNotify` (clean no-op when `Mesh == None`) and
//!     `WillowWeapon.SetViewDistanceScaleWeaponZoomFactor`
//!   - R3 (`ow_inventory::pickup_take::AtRestBodyPose` / [`enable_pickup_at_rest_rb_no_op`]):
//!     `WillowPickup.InitializeRBPhysics`

use std::rc::Rc;

use ow_core::{NotYet, ParityMode};
use ow_inventory::pickup_take::AtRestBodyPose;
use ow_object::ids::{ClassId, NameId, ObjRef, PropAddr, PropId, StructId};
use ow_object::layout::PropKind;
use ow_object::value::{StructValue, Value};
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;
use ow_world::actors::{SpawnRequest, spawn as world_spawn};
use ow_world::world::component_setters::{REATTACH_FIELDS, Slots, is_zero, reattach_check, schemas};
use ow_world::world::skeletal;

use crate::hit::bind_fn;

/// Where these rules are recorded.
pub const RECORD: &str = "docs/verification/NATIVE_L5_LOOT_TOSS_AND_PICKUP_SPAWN.md";
/// The gaps record closing the remaining stops in this module.
pub const RECORD_GAPS: &str = "docs/verification/NATIVE_VM_INTERFACE_INSTANCING_AND_PICKUP_SPAWN_GAPS.md";

/// Ring buffer capacity of `WillowGame.RecentDropList.RecentDrops`.
pub const RECENT_DROPS_LEN: i32 = 200;

/// Native paths bound by [`register`] in `ParityMode::Off` (keep-existing; 19 unique keys).
pub const RECORD_ITEM_SPAWNED_ALL: &str = "WillowGame.WillowLeviathanService.RecordItemSpawnedEventForAllPlayers";
pub const RECORD_ITEM_SPAWNED_PLAYER: &str = "WillowGame.WillowLeviathanService.RecordItemSpawnedEventForPlayer";
pub const INV_GET_UNIQUE_ID: &str = "Engine.WillowInventory.GetUniqueID";
pub const WEAPON_GET_UNIQUE_ID: &str = "WillowGame.WillowWeapon.GetUniqueID";
pub const ITEM_GET_UNIQUE_ID: &str = "WillowGame.WillowItem.GetUniqueID";
pub const RECENT_DROP_ADD: &str = "WillowGame.RecentDropList.Add";
pub const RECENT_DROP_CONTAINS: &str = "WillowGame.RecentDropList.Contains";
pub const GET_SOCKET_WORLD_LOC_ROT: &str = "Engine.SkeletalMeshComponent.GetSocketWorldLocationAndRotation";
pub const ACTOR_SPAWN_FOR_MAP: &str = "Engine.Actor.SpawnForMap";
pub const ISPAWN_ACTOR_SPAWN_FOR_MAP: &str = "Engine.ISpawnActor.SpawnForMap";
pub const CYLINDER_SET_SIZE: &str = "Engine.CylinderComponent.SetCylinderSize";
pub const ACTOR_DETACH_COMPONENT: &str = "Engine.Actor.DetachComponent";
pub const COMP_DETACH_FROM_ANY: &str = "Engine.ActorComponent.DetachFromAny";
pub const SKEL_DETACH_COMPONENT: &str = "Engine.SkeletalMeshComponent.DetachComponent";
pub const WEAPON_NOTIFY_BONE_CONTROL: &str = "WillowGame.WillowWeapon.NotifyWeaponBoneControl";
pub const WEAPON_PRE_REMOVE_NOTIFY: &str = "WillowGame.WillowWeapon.PreRemoveNotify";
pub const WEAPON_SET_VIEW_DIST_ZOOM: &str = "WillowGame.WillowWeapon.SetViewDistanceScaleWeaponZoomFactor";
pub const PICKUP_INIT_RB_PHYSICS: &str = "WillowGame.WillowPickup.InitializeRBPhysics";
pub const PICKUP_DESTROY_PARTICLES: &str = "WillowGame.WillowPickup.DestroyPickupParticles";

/// All 19 unique native keys bound by [`register`] in `ParityMode::Off`.
pub const ALL_KEYS: [&str; 19] = [
    RECORD_ITEM_SPAWNED_ALL,
    RECORD_ITEM_SPAWNED_PLAYER,
    INV_GET_UNIQUE_ID,
    WEAPON_GET_UNIQUE_ID,
    ITEM_GET_UNIQUE_ID,
    RECENT_DROP_ADD,
    RECENT_DROP_CONTAINS,
    GET_SOCKET_WORLD_LOC_ROT,
    ACTOR_SPAWN_FOR_MAP,
    ISPAWN_ACTOR_SPAWN_FOR_MAP,
    CYLINDER_SET_SIZE,
    ACTOR_DETACH_COMPONENT,
    COMP_DETACH_FROM_ANY,
    SKEL_DETACH_COMPONENT,
    WEAPON_NOTIFY_BONE_CONTROL,
    WEAPON_PRE_REMOVE_NOTIFY,
    WEAPON_SET_VIEW_DIST_ZOOM,
    PICKUP_INIT_RB_PHYSICS,
    PICKUP_DESTROY_PARTICLES,
];

/// Layer names for typed `NotYet { LayerAbsent }` refusals.
pub const BONE_TRANSFORM_LAYER: &str = "the bone-transform layer (SpaceBases / LocalToWorld)";
pub const SCENE_DETACH_LAYER: &str = "a render/scene manager layer (attached component detach)";
pub const RENDERING_OVERLAY_LAYER: &str = "the rendering/material-overlay layer";
pub const RIGID_BODY_PHYSICS_LAYER: &str = "a rigid-body physics layer";

/// Refusal texts for `NotYet` returns.
pub const UNKNOWN_INVENTORY_SUBCLASS: &str = "WillowInventory.GetUniqueID: unknown WillowInventory subclass";
pub const SOCKET_WORLD_TRANSFORM_MSG: &str =
    "SkeletalMeshComponent.GetSocketWorldLocationAndRotation: socket world-matrix evaluation";
pub const DETACH_FROM_ANY_ATTACHED: &str = "ActorComponent.DetachFromAny: attached component scene detach";
pub const ACTOR_DETACH_ATTACHED: &str = "Actor.DetachComponent: attached or scene-bound component detach";
pub const SKEL_DETACH_ATTACHED: &str = "SkeletalMeshComponent.DetachComponent: attached or scene-bound component detach";
pub const WEAPON_BONE_CONTROL_NON_EMPTY: &str =
    "WillowWeapon.NotifyWeaponBoneControl: non-empty WeaponPartBoneControllers virtual dispatch";
pub const PRE_REMOVE_NOTIFY_MSG: &str = "WillowWeapon.PreRemoveNotify: material-overlay removal notification";
pub const VIEW_DISTANCE_SCALE_MSG: &str =
    "WillowWeapon.SetViewDistanceScaleWeaponZoomFactor: rendering LOD view-distance zoom override";
pub const INIT_RB_PHYSICS_MSG: &str = "WillowPickup.InitializeRBPhysics: pickup rigid-body initialization";

/// Setup harness-input log lines for R2 and R3.
pub const HEADLESS_WEAPON_PRESENTATION_INPUT: &str =
    "harness input: the world turns on headless weapon detach/zoom rendering no-ops \
     (hub ruling R2 of decision 2026-12-04-32; UNVERIFIED)";
pub const PICKUP_AT_REST_RB_INPUT: &str =
    "harness input: the world turns on pickup-at-rest rigid-body no-op for WillowPickup.InitializeRBPhysics \
     (hub ruling R3 of decision 2026-12-04-32; UNVERIFIED)";

/// Per-call harness-input log lines under R2 and R3.
pub const PRE_REMOVE_NOTIFY_HEADLESS_LINE: &str =
    "harness input: WillowWeapon.PreRemoveNotify skipped material-overlay cleanup notification \
     (headless presentation stand-in, hub ruling R2 of 2026-12-04-32; UNVERIFIED)";
pub const VIEW_DISTANCE_SCALE_HEADLESS_PREFIX: &str =
    "harness input: WillowWeapon.SetViewDistanceScaleWeaponZoomFactor skipped rendering view-distance LOD write";
pub const INIT_RB_PHYSICS_HEADLESS_LINE: &str =
    "harness input: WillowPickup.InitializeRBPhysics skipped rigid-body physics setup \
     (pickup-at-rest stand-in, hub ruling R3 of 2026-12-04-32; UNVERIFIED)";

const ACTOR_CLASS: &str = "Engine.Actor";
const ACTOR_COMPONENT_CLASS: &str = "Engine.ActorComponent";
const CYLINDER_COMPONENT_CLASS: &str = "Engine.CylinderComponent";
const SKELETAL_MESH_COMPONENT_CLASS: &str = "Engine.SkeletalMeshComponent";
const WILLOW_INVENTORY_CLASS: &str = "Engine.WillowInventory";
const ENGINE_WEAPON_CLASS: &str = "Engine.Weapon";
const WILLOW_WEAPON_CLASS: &str = "WillowGame.WillowWeapon";
const WILLOW_ITEM_CLASS: &str = "WillowGame.WillowItem";
const RECENT_DROP_LIST_CLASS: &str = "WillowGame.RecentDropList";
const WILLOW_PICKUP_CLASS: &str = "WillowGame.WillowPickup";
const LERP_SINGLE_BONE_CLASS: &str = "WillowGame.WillowSkelControlLerpSingleBone";
const ROTATE_FLAP_CLASS: &str = "WillowGame.WillowSkelControl_RotateFlapFromFiring";
const ROTATE_WEAPON_BONE_CLASS: &str = "WillowGame.WillowSkelControl_RotateWeaponBoneFromFiring";

// ---------------------------------------------------------------------------------------------------------------
// Explicit Off-only opt-in services (Hub rulings R2 and R3 of decision 2026-12-04-32)
// ---------------------------------------------------------------------------------------------------------------

/// Explicit Off-only VM service enabling headless presentation no-ops for `WillowWeapon.PreRemoveNotify` and
/// `WillowWeapon.SetViewDistanceScaleWeaponZoomFactor` (Hub ruling R2 of decision `2026-12-04-32`).
#[derive(Debug, Clone, Copy, Default)]
pub struct HeadlessWeaponPresentationNoOp;

/// Turns [`HeadlessWeaponPresentationNoOp`] on in `ParityMode::Off`, logging
/// [`HEADLESS_WEAPON_PRESENTATION_INPUT`]. Refuses in `ParityMode::Reference` or if already enabled.
pub fn enable_headless_weapon_presentation_no_op(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: "HeadlessWeaponPresentationNoOp".to_string(),
            reason: "headless weapon presentation stand-ins are an Off harness setting; Reference binds nothing",
        });
    }
    vm.add_service(HeadlessWeaponPresentationNoOp)?;
    vm.log.push(HEADLESS_WEAPON_PRESENTATION_INPUT.to_string());
    Ok(())
}

/// Turns on `#574`'s pickup-at-rest service (`ow_inventory::pickup_take::AtRestBodyPose`) in `ParityMode::Off`,
/// logging [`PICKUP_AT_REST_RB_INPUT`] (Hub ruling R3 of decision `2026-12-04-32`). Refuses in `Reference` or
/// if already enabled.
pub fn enable_pickup_at_rest_rb_no_op(vm: &mut Vm) -> Result<(), VmError> {
    ow_inventory::pickup_take::enable_at_rest_body_pose(vm)?;
    vm.log.push(PICKUP_AT_REST_RB_INPUT.to_string());
    Ok(())
}

fn weapon_presentation_enabled(vm: &Vm) -> bool {
    vm.service::<HeadlessWeaponPresentationNoOp>().is_some()
}

fn pickup_at_rest_enabled(vm: &Vm) -> bool {
    vm.service::<AtRestBodyPose>().is_some()
}

// ---------------------------------------------------------------------------------------------------------------
// Registration (Off only; Reference unchanged; keep-existing / first-wins)
// ---------------------------------------------------------------------------------------------------------------

/// Binds all 19 link-5 loot-drop and pickup-spawn natives in `ParityMode::Off` only (`ParityMode::Reference`
/// binds nothing). Keep-existing (`bind_fn`).
pub fn register(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    bind_fn(vm, RECORD_ITEM_SPAWNED_ALL, record_item_spawned_all_native)?;
    bind_fn(vm, RECORD_ITEM_SPAWNED_PLAYER, record_item_spawned_player_native)?;
    bind_fn(vm, INV_GET_UNIQUE_ID, get_unique_id_native)?;
    bind_fn(vm, WEAPON_GET_UNIQUE_ID, get_unique_id_native)?;
    bind_fn(vm, ITEM_GET_UNIQUE_ID, get_unique_id_native)?;
    bind_fn(vm, RECENT_DROP_ADD, recent_drop_add_native)?;
    bind_fn(vm, RECENT_DROP_CONTAINS, recent_drop_contains_native)?;
    bind_fn(vm, GET_SOCKET_WORLD_LOC_ROT, get_socket_world_loc_rot_native)?;
    bind_fn(vm, ACTOR_SPAWN_FOR_MAP, spawn_for_map_native)?;
    bind_fn(vm, ISPAWN_ACTOR_SPAWN_FOR_MAP, spawn_for_map_native)?;
    bind_fn(vm, CYLINDER_SET_SIZE, set_cylinder_size_native)?;
    bind_fn(vm, ACTOR_DETACH_COMPONENT, actor_detach_component_native)?;
    bind_fn(vm, COMP_DETACH_FROM_ANY, detach_from_any_native)?;
    bind_fn(vm, SKEL_DETACH_COMPONENT, skel_detach_component_native)?;
    bind_fn(vm, WEAPON_NOTIFY_BONE_CONTROL, notify_weapon_bone_control_native)?;
    bind_fn(vm, WEAPON_PRE_REMOVE_NOTIFY, pre_remove_notify_native)?;
    bind_fn(vm, WEAPON_SET_VIEW_DIST_ZOOM, set_view_distance_scale_zoom_native)?;
    bind_fn(vm, PICKUP_INIT_RB_PHYSICS, initialize_rb_physics_native)?;
    bind_fn(vm, PICKUP_DESTROY_PARTICLES, destroy_pickup_particles_native)?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------
// Shared strict preflight helpers (write-free, load-free)
// ---------------------------------------------------------------------------------------------------------------

fn bad(what: &str, message: impl Into<String>) -> VmError {
    VmError::Script {
        function: what.to_string(),
        message: format!("{what}: {}", message.into()),
    }
}

fn receiver(c: &NativeCall<'_>, what: &str) -> Result<ObjRef, VmError> {
    c.this.ok_or_else(|| bad(what, "called without a receiver"))
}

fn path_of(vm: &Vm, o: ObjRef) -> String {
    vm.space
        .heap
        .get(o)
        .ok()
        .and_then(|x| vm.space.classes.get_layout(x.class))
        .map_or_else(String::new, |l| l.path().to_string())
}

fn resident(vm: &Vm, o: ObjRef, what: &str) -> Result<(), VmError> {
    let x = vm.space.heap.get(o)?;
    let slotless_stand_in = x.slots.is_empty()
        && vm
            .space
            .classes
            .get_layout(x.class)
            .is_some_and(|l| l.slot_count() > 0);
    if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || slotless_stand_in {
        let name = vm.defs.handle_path(o).unwrap_or_else(|| path_of(vm, o));
        return Err(NotYet::not_ported(
            format!("{what}: {name} is not resident (a load is a write)"),
            RECORD_GAPS,
        )
        .into());
    }
    Ok(())
}

fn check_kind_structs_defined(vm: &Vm, kind: &PropKind, stack: &mut Vec<StructId>, what: &str) -> Result<(), VmError> {
    match kind {
        PropKind::Struct(ty) => check_struct_defined(vm, *ty, stack, what),
        PropKind::Array(inner) => check_kind_structs_defined(vm, inner, stack, what),
        _ => Ok(()),
    }
}

fn check_struct_defined(vm: &Vm, ty: StructId, stack: &mut Vec<StructId>, what: &str) -> Result<(), VmError> {
    if stack.contains(&ty) {
        return Err(bad(what, "cyclic struct layout"));
    }
    let Some(layout) = vm.space.classes.struct_layout(ty) else {
        return Err(bad(what, "struct layout is declared but not defined"));
    };
    stack.push(ty);
    for (_, decl) in layout.fields() {
        check_kind_structs_defined(vm, &decl.kind, stack, what)?;
    }
    stack.pop();
    Ok(())
}

fn zero_struct_checked(vm: &Vm, ty: StructId, what: &str) -> Result<Value, VmError> {
    let mut stack = Vec::new();
    check_struct_defined(vm, ty, &mut stack, what)?;
    Ok(vm.space.classes.zero_value(&PropKind::Struct(ty)))
}

fn is_a(vm: &Vm, o: ObjRef, wanted: &str) -> Result<bool, VmError> {
    let mut cursor = Some(vm.space.heap.get(o)?.class);
    for _ in 0..256 {
        let Some(c) = cursor else {
            return Ok(false);
        };
        let Some(layout) = vm.space.classes.get_layout(c).filter(|l| l.is_defined()) else {
            return Err(NotYet::not_ported(
                format!("{} has undefined class layout (a load is a write)", path_of(vm, o)),
                RECORD_GAPS,
            )
            .into());
        };
        if layout.path().as_str().eq_ignore_ascii_case(wanted) {
            return Ok(true);
        }
        cursor = layout.super_class();
    }
    Err(NotYet::not_ported(
        format!("{} class chain exceeded 256 links", path_of(vm, o)),
        RECORD_GAPS,
    )
    .into())
}

fn check_not_skipped(vm: &Vm, o: ObjRef, prop: PropId, name: &str, what: &str) -> Result<(), VmError> {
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

fn is_none_name(vm: &Vm, id: NameId) -> bool {
    let text = vm.space.names.text(id);
    text.is_empty() || text.eq_ignore_ascii_case("None")
}

fn prop_decl(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, i32, PropKind), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let Some(prop) = vm.space.prop(class, name) else {
        return Err(bad(what, format!("declares no {name}")));
    };
    let Some(decl) = vm.space.classes.decl(prop) else {
        return Err(bad(what, format!("{name} has no declaration")));
    };
    Ok((prop, decl.array_dim, decl.kind.clone()))
}

fn scalar_prop(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, PropKind), VmError> {
    let (prop, dim, kind) = prop_decl(vm, o, name, what)?;
    if dim != 1 {
        return Err(bad(what, format!("{name} must be scalar (array_dim == 1), found {dim}")));
    }
    check_not_skipped(vm, o, prop, name, what)?;
    Ok((prop, kind))
}

fn read_bool(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, bool), VmError> {
    let (prop, kind) = scalar_prop(vm, o, name, what)?;
    if !matches!(kind, PropKind::Bool) {
        return Err(bad(what, format!("{name} is declared as {kind:?}, not a bool")));
    }
    match vm.space.read(o, PropAddr::scalar(prop))? {
        Value::Bool(b) => Ok((prop, *b)),
        other => Err(bad(what, format!("{name} holds {}, not a bool", other.kind_name()))),
    }
}

fn read_int(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, i32), VmError> {
    let (prop, kind) = scalar_prop(vm, o, name, what)?;
    if !matches!(kind, PropKind::Int) {
        return Err(bad(what, format!("{name} is declared as {kind:?}, not an int")));
    }
    match vm.space.read(o, PropAddr::scalar(prop))? {
        Value::Int(i) => Ok((prop, *i)),
        other => Err(bad(what, format!("{name} holds {}, not an int", other.kind_name()))),
    }
}

fn read_object(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, Option<ObjRef>), VmError> {
    let (prop, kind) = scalar_prop(vm, o, name, what)?;
    if !matches!(kind, PropKind::Object { .. }) {
        return Err(bad(what, format!("{name} is declared as {kind:?}, not an object")));
    }
    match vm.space.read(o, PropAddr::scalar(prop))? {
        Value::Object(r) => Ok((prop, *r)),
        Value::None => Ok((prop, None)),
        other => Err(bad(what, format!("{name} holds {}, not an object", other.kind_name()))),
    }
}

fn check_write_at(vm: &Vm, o: ObjRef, addr: PropAddr, value: &Value, what: &str) -> Result<(), VmError> {
    vm.space
        .heap
        .check_write_in(&vm.space.classes, o, addr, &[], value)
        .map_err(|e| bad(what, e.to_string()))
}

fn struct_field<'v>(vm: &Vm, v: &'v Value, name: &str, what: &str) -> Result<(&'v Value, PropKind), VmError> {
    let s = v
        .as_struct()
        .ok_or_else(|| bad(what, format!("expected struct for field {name}, found {}", v.kind_name())))?;
    let id = vm
        .space
        .names
        .find(name)
        .ok_or_else(|| bad(what, format!("struct declares no field {name}")))?;
    let layout = vm
        .space
        .classes
        .struct_layout(s.ty)
        .ok_or_else(|| bad(what, format!("struct layout missing for {name}")))?;
    let (idx, decl) = layout
        .field(id)
        .ok_or_else(|| bad(what, format!("struct declares no field {name}")))?;
    if decl.array_dim != 1 {
        return Err(bad(
            what,
            format!("{name} must be a scalar struct field (array_dim == 1), found {}", decl.array_dim),
        ));
    }
    let i = usize::try_from(idx).map_err(|_| bad(what, format!("bad field index for {name}")))?;
    let val = s
        .fields
        .get(i)
        .ok_or_else(|| bad(what, format!("struct missing slot for {name}")))?;
    Ok((val, decl.kind.clone()))
}

fn req_byte_arg(c: &NativeCall<'_>, i: usize, what: &str) -> Result<u8, VmError> {
    if !c.has(i) {
        return Err(bad(what, format!("missing required byte argument {i}")));
    }
    match c.arg(i)? {
        Value::Byte(b) => Ok(*b),
        other => Err(bad(what, format!("argument {i}: expected byte, found {}", other.kind_name()))),
    }
}

fn req_int_arg(c: &NativeCall<'_>, i: usize, what: &str) -> Result<i32, VmError> {
    if !c.has(i) {
        return Err(bad(what, format!("missing required int argument {i}")));
    }
    match c.arg(i)? {
        Value::Int(n) => Ok(*n),
        other => Err(bad(what, format!("argument {i}: expected int, found {}", other.kind_name()))),
    }
}

fn req_finite_float_arg(c: &NativeCall<'_>, i: usize, what: &str) -> Result<f32, VmError> {
    if !c.has(i) {
        return Err(bad(what, format!("missing required float argument {i}")));
    }
    match c.arg(i)? {
        Value::Float(f) if f.is_finite() => Ok(*f),
        Value::Float(f) => Err(bad(what, format!("argument {i}: non-finite float ({f})"))),
        other => Err(bad(what, format!("argument {i}: expected float, found {}", other.kind_name()))),
    }
}

fn req_name_arg(c: &NativeCall<'_>, i: usize, what: &str) -> Result<NameId, VmError> {
    if !c.has(i) {
        return Err(bad(what, format!("missing required name argument {i}")));
    }
    match c.arg(i)? {
        Value::Name(n) => Ok(*n),
        other => Err(bad(what, format!("argument {i}: expected name, found {}", other.kind_name()))),
    }
}

fn opt_object_arg(c: &NativeCall<'_>, i: usize, what: &str) -> Result<Option<ObjRef>, VmError> {
    if !c.has(i) {
        return Ok(None);
    }
    match c.arg(i)? {
        Value::Object(o) => Ok(*o),
        Value::None => Ok(None),
        other => Err(bad(what, format!("argument {i}: expected object, found {}", other.kind_name()))),
    }
}

fn opt_name_arg(c: &NativeCall<'_>, i: usize, what: &str) -> Result<Option<NameId>, VmError> {
    if !c.has(i) {
        return Ok(None);
    }
    match c.arg(i)? {
        Value::Name(n) => Ok(Some(*n)),
        Value::None => Ok(None),
        other => Err(bad(what, format!("argument {i}: expected name, found {}", other.kind_name()))),
    }
}

fn opt_class_arg(c: &NativeCall<'_>, i: usize, what: &str) -> Result<Option<ClassId>, VmError> {
    if !c.has(i) {
        return Ok(None);
    }
    match c.arg(i)? {
        Value::Class(k) => Ok(*k),
        Value::None => Ok(None),
        other => Err(bad(what, format!("argument {i}: expected class, found {}", other.kind_name()))),
    }
}

/// A bool argument; omitted or `Value::None` is `false` (matching `ow_world::actors::arg_bool`).
fn opt_bool_arg(c: &NativeCall<'_>, i: usize, what: &str) -> Result<bool, VmError> {
    if !c.has(i) {
        return Ok(false);
    }
    match c.arg(i)? {
        Value::Bool(b) => Ok(*b),
        Value::None => Ok(false),
        other => Err(bad(what, format!("argument {i}: expected bool, found {}", other.kind_name()))),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// 1. Hub ruling R1: WillowLeviathanService item-spawned telemetry no-ops (§4.1, §5 R1)
// ---------------------------------------------------------------------------------------------------------------

fn record_item_spawned_all_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowLeviathanService.RecordItemSpawnedEventForAllPlayers";
    let _event_type = req_byte_arg(c, 0, WHAT)?;
    if let Some(inv) = opt_object_arg(c, 1, WHAT)? {
        resident(c.vm, inv, WHAT)?;
    }
    let _src_resp = opt_name_arg(c, 2, WHAT)?;
    let _src_def = opt_name_arg(c, 3, WHAT)?;
    Ok(Value::None)
}

fn record_item_spawned_player_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowLeviathanService.RecordItemSpawnedEventForPlayer";
    if let Some(wpc) = opt_object_arg(c, 0, WHAT)? {
        resident(c.vm, wpc, WHAT)?;
    }
    let _event_type = req_byte_arg(c, 1, WHAT)?;
    if let Some(inv) = opt_object_arg(c, 2, WHAT)? {
        resident(c.vm, inv, WHAT)?;
    }
    let _src_resp = opt_name_arg(c, 3, WHAT)?;
    let _src_def = opt_name_arg(c, 4, WHAT)?;
    Ok(Value::None)
}

// ---------------------------------------------------------------------------------------------------------------
// 2. WillowInventory.GetUniqueID (§4.2)
// ---------------------------------------------------------------------------------------------------------------

/// `WillowInventory.GetUniqueID()` (UNVERIFIED in game; gaps section 3.2): returns `DefinitionData.UniqueId` on
/// `WillowWeapon` (4 classes) and `WillowItem` (9 classes), `0` on base `Engine.WillowInventory` and `Engine.Weapon`,
/// `NotPorted` on synthetic subclasses outside the 15-class census, and `VmError::Script` on mistyped receivers or
/// missing/mistyped fields. Load-free, write-free.
pub fn get_unique_id(vm: &Vm, inv: ObjRef) -> Result<i32, VmError> {
    const WHAT: &str = "WillowInventory.GetUniqueID";
    if is_a(vm, inv, WILLOW_WEAPON_CLASS)? || is_a(vm, inv, WILLOW_ITEM_CLASS)? {
        resident(vm, inv, WHAT)?;
        let (p_def, kind) = scalar_prop(vm, inv, "DefinitionData", WHAT)?;
        let PropKind::Struct(expected_ty) = kind else {
            return Err(bad(WHAT, format!("DefinitionData is declared as {kind:?}, not a struct")));
        };
        let data = vm.space.read(inv, PropAddr::scalar(p_def))?;
        let s = data
            .as_struct()
            .ok_or_else(|| bad(WHAT, format!("DefinitionData holds {}, not a struct", data.kind_name())))?;
        if s.ty != expected_ty {
            return Err(bad(WHAT, "DefinitionData struct type mismatch"));
        }
        let (uid_val, uid_kind) = struct_field(vm, data, "UniqueId", WHAT)?;
        if !matches!(uid_kind, PropKind::Int) {
            return Err(bad(WHAT, format!("DefinitionData.UniqueId is declared as {uid_kind:?}, not an int")));
        }
        return match *uid_val {
            Value::Int(id) => Ok(id),
            ref other => Err(bad(
                WHAT,
                format!("DefinitionData.UniqueId holds {}, not an int", other.kind_name()),
            )),
        };
    }
    if is_a(vm, inv, WILLOW_INVENTORY_CLASS)? {
        let exact = path_of(vm, inv);
        if exact.eq_ignore_ascii_case(WILLOW_INVENTORY_CLASS) || exact.eq_ignore_ascii_case(ENGINE_WEAPON_CLASS) {
            return Ok(0);
        }
        return Err(NotYet::not_ported(UNKNOWN_INVENTORY_SUBCLASS, RECORD_GAPS).into());
    }
    Err(bad(WHAT, "receiver is not an Engine.WillowInventory"))
}

fn get_unique_id_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowInventory.GetUniqueID";
    let me = receiver(c, WHAT)?;
    Ok(Value::Int(get_unique_id(c.vm, me)?))
}

// ---------------------------------------------------------------------------------------------------------------
// 3. RecentDropList.Add and RecentDropList.Contains (§4.3)
// ---------------------------------------------------------------------------------------------------------------

fn preflight_recent_drop_list(vm: &Vm, list: ObjRef, what: &str) -> Result<(PropId, PropId, i32), VmError> {
    resident(vm, list, what)?;
    if !is_a(vm, list, RECENT_DROP_LIST_CLASS)? {
        return Err(bad(what, "receiver is not a WillowGame.RecentDropList"));
    }
    let (p_drops, dim, kind) = prop_decl(vm, list, "RecentDrops", what)?;
    if dim != RECENT_DROPS_LEN || !matches!(kind, PropKind::Int) {
        return Err(bad(
            what,
            format!("RecentDrops must be Int[{RECENT_DROPS_LEN}], found {kind:?}[{dim}]"),
        ));
    }
    let (p_next, next_idx) = read_int(vm, list, "NextIndex", what)?;
    if !(0..RECENT_DROPS_LEN).contains(&next_idx) {
        return Err(bad(
            what,
            format!("NextIndex ({next_idx}) is outside 0..{RECENT_DROPS_LEN}"),
        ));
    }
    Ok((p_drops, p_next, next_idx))
}

fn recent_drops_has(vm: &Vm, list: ObjRef, p_drops: PropId, id: i32, what: &str) -> Result<bool, VmError> {
    for i in 0..(RECENT_DROPS_LEN as u32) {
        match vm.space.read(list, PropAddr::element(p_drops, i))? {
            Value::Int(v) if *v == id => return Ok(true),
            Value::Int(_) => {}
            other => {
                return Err(bad(
                    what,
                    format!("RecentDrops[{i}] holds {}, not an int", other.kind_name()),
                ));
            }
        }
    }
    Ok(false)
}

/// `RecentDropList.Contains(int Id)` (UNVERIFIED in game): `0` always returns `false`; non-zero scans all 200
/// slots of `RecentDrops`. Load-free, write-free.
pub fn recent_drop_contains(vm: &Vm, list: ObjRef, id: i32) -> Result<bool, VmError> {
    const WHAT: &str = "RecentDropList.Contains";
    let (p_drops, _, _) = preflight_recent_drop_list(vm, list, WHAT)?;
    if id == 0 {
        return Ok(false);
    }
    recent_drops_has(vm, list, p_drops, id, WHAT)
}

/// `RecentDropList.Add(int Id)` (UNVERIFIED in game): ignores duplicate non-zero `Id` (0 writes); otherwise
/// writes `RecentDrops[NextIndex] = Id` and advances `NextIndex` wrapping `199 -> 0`.
pub fn recent_drop_add(vm: &mut Vm, list: ObjRef, id: i32) -> Result<(), VmError> {
    const WHAT: &str = "RecentDropList.Add";
    let (p_drops, p_next, next_idx) = preflight_recent_drop_list(vm, list, WHAT)?;
    if id != 0 && recent_drops_has(vm, list, p_drops, id, WHAT)? {
        return Ok(());
    }
    let slot = u32::try_from(next_idx).map_err(|_| bad(WHAT, "bad NextIndex"))?;
    let wrapped = if next_idx + 1 >= RECENT_DROPS_LEN { 0 } else { next_idx + 1 };
    let drop_addr = PropAddr::element(p_drops, slot);
    let next_addr = PropAddr::scalar(p_next);
    check_write_at(vm, list, drop_addr, &Value::Int(id), WHAT)?;
    check_write_at(vm, list, next_addr, &Value::Int(wrapped), WHAT)?;
    vm.space.write(list, drop_addr, Value::Int(id))?;
    vm.space.write(list, next_addr, Value::Int(wrapped))?;
    Ok(())
}

fn recent_drop_add_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "RecentDropList.Add";
    let me = receiver(c, WHAT)?;
    let id = req_int_arg(c, 0, WHAT)?;
    recent_drop_add(c.vm, me, id)?;
    Ok(Value::None)
}

fn recent_drop_contains_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "RecentDropList.Contains";
    let me = receiver(c, WHAT)?;
    let id = req_int_arg(c, 0, WHAT)?;
    Ok(Value::Bool(recent_drop_contains(c.vm, me, id)?))
}

// ---------------------------------------------------------------------------------------------------------------
// 4. SkeletalMeshComponent.GetSocketWorldLocationAndRotation & Actor.SpawnForMap (§4.4)
// ---------------------------------------------------------------------------------------------------------------

fn remap_socket_name(vm: &Vm, comp: ObjRef, asked: NameId, what: &str) -> Result<NameId, VmError> {
    let (p_gestalt, kind) = scalar_prop(vm, comp, "GestaltData", what)?;
    if !matches!(kind, PropKind::Struct(_)) {
        return Err(bad(what, format!("GestaltData is declared as {kind:?}, not a struct")));
    }
    let gestalt = vm.space.read(comp, PropAddr::scalar(p_gestalt))?;
    let (mappings, m_kind) = struct_field(vm, gestalt, "SocketMappings", what)?;
    if !matches!(m_kind, PropKind::Array(_)) {
        return Err(bad(what, format!("GestaltData.SocketMappings is {m_kind:?}, not an array")));
    }
    let entries = mappings
        .elements()
        .ok_or_else(|| bad(what, format!("GestaltData.SocketMappings holds {}, not an array", mappings.kind_name())))?;
    for entry in entries {
        let (orig, _) = struct_field(vm, entry, "OriginalSocketName", what)?;
        let (mangled, _) = struct_field(vm, entry, "MangledSocketName", what)?;
        match (orig, mangled) {
            (Value::Name(f), Value::Name(t)) if *f == asked => return Ok(*t),
            (Value::Name(_), Value::Name(_)) => {}
            _ => return Err(bad(what, "SocketMappings entry holds a non-name")),
        }
    }
    Ok(asked)
}

fn get_socket_world_loc_rot_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "SkeletalMeshComponent.GetSocketWorldLocationAndRotation";
    let me = receiver(c, WHAT)?;
    resident(c.vm, me, WHAT)?;
    if !is_a(c.vm, me, SKELETAL_MESH_COMPONENT_CLASS)? {
        return Err(bad(WHAT, "receiver is not an Engine.SkeletalMeshComponent"));
    }
    let asked = req_name_arg(c, 0, WHAT)?;
    if !c.has(1) {
        return Err(bad(WHAT, "missing required out vector OutLocation (arg 1)"));
    }
    let loc_ty = c
        .arg(1)?
        .as_struct()
        .ok_or_else(|| bad(WHAT, "argument 1 (OutLocation) must be a Vector struct"))?
        .ty;
    let zero_loc = zero_struct_checked(c.vm, loc_ty, WHAT)?;
    c.check_out(1, &zero_loc)?;

    let zero_rot = if c.has(2) {
        let rot_ty = c
            .arg(2)?
            .as_struct()
            .ok_or_else(|| bad(WHAT, "argument 2 (OutRotation) must be a Rotator struct"))?
            .ty;
        let zr = zero_struct_checked(c.vm, rot_ty, WHAT)?;
        c.check_out(2, &zr)?;
        Some(zr)
    } else {
        None
    };

    if c.has(3) {
        match c.arg(3)? {
            Value::Int(_) => {}
            other => {
                return Err(bad(
                    WHAT,
                    format!("argument 3 (Space): expected int, found {}", other.kind_name()),
                ));
            }
        }
    }

    let remapped = remap_socket_name(c.vm, me, asked, WHAT)?;
    let (_, mesh) = read_object(c.vm, me, "SkeletalMesh", WHAT)?;

    let mut matched = false;
    if let Some(mesh) = mesh
        && !is_none_name(c.vm, remapped)
    {
        resident(c.vm, mesh, WHAT)?;
        if let Some(found) = skeletal::find_socket(c.vm, mesh, remapped)?
            && !is_none_name(c.vm, found.bone)
            && skeletal::find_bone(c.vm, mesh, found.bone)?.is_some()
        {
            matched = true;
        }
    }

    if matched {
        return Err(NotYet::layer_absent(SOCKET_WORLD_TRANSFORM_MSG, BONE_TRANSFORM_LAYER, RECORD).into());
    }

    c.set_out(1, zero_loc)?;
    if let Some(zr) = zero_rot {
        c.set_out(2, zr)?;
    }
    Ok(Value::Bool(false))
}

fn spawn_for_map_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "Actor.SpawnForMap";
    let spawner = receiver(c, WHAT)?;
    resident(c.vm, spawner, WHAT)?;
    if !is_a(c.vm, spawner, ACTOR_CLASS)? {
        return Err(bad(WHAT, "receiver is not an Engine.Actor"));
    }
    let class = opt_class_arg(c, 0, WHAT)?;
    let owner = opt_object_arg(c, 1, WHAT)?;
    let _tag = opt_name_arg(c, 2, WHAT)?;
    let location = if c.has(3) {
        let v = c.arg(3)?;
        if v.as_struct().is_none() {
            return Err(bad(
                WHAT,
                format!("argument 3 (SpawnLocation): expected Vector struct, found {}", v.kind_name()),
            ));
        }
        Some(v.clone())
    } else {
        None
    };
    let rotation = if c.has(4) {
        let v = c.arg(4)?;
        if v.as_struct().is_none() {
            return Err(bad(
                WHAT,
                format!("argument 4 (SpawnRotation): expected Rotator struct, found {}", v.kind_name()),
            ));
        }
        Some(v.clone())
    } else {
        None
    };
    let template = opt_object_arg(c, 5, WHAT)?;
    let no_collision_fail = opt_bool_arg(c, 6, WHAT)?;

    if class.is_none() {
        return Ok(Value::Object(None));
    }
    if let Some(o) = owner {
        resident(c.vm, o, WHAT)?;
    }
    if let Some(t) = template {
        resident(c.vm, t, WHAT)?;
    }

    let mut req = SpawnRequest::new(class)
        .with_owner(owner)
        .with_template(template)
        .with_no_collision_fail(no_collision_fail);
    if let Some(loc) = location {
        req = req.with_location(loc);
    }
    if let Some(rot) = rotation {
        req = req.with_rotation(rot);
    }
    // §4.4's level choice is inherited from `Actor.Spawn` (`ow_world::actors::spawn`).
    Ok(Value::Object(world_spawn(c.vm, spawner, &req)?))
}

// ---------------------------------------------------------------------------------------------------------------
// 5. CylinderComponent.SetCylinderSize & component detach natives (§4.5)
// ---------------------------------------------------------------------------------------------------------------

/// `CylinderComponent.SetCylinderSize(float NewRadius, float NewHeight)` (UNVERIFIED in game):
/// writes `CollisionRadius = new_radius`, `CollisionHeight = new_height`, and `bNeedsReattach = true` after
/// strict declaration and deferred-reattach preflight.
pub fn set_cylinder_size(vm: &mut Vm, cyl: ObjRef, new_radius: f32, new_height: f32) -> Result<(), VmError> {
    const WHAT: &str = "CylinderComponent.SetCylinderSize";
    if !new_radius.is_finite() || !new_height.is_finite() {
        return Err(bad(
            WHAT,
            format!("NewRadius ({new_radius}) and NewHeight ({new_height}) must be finite"),
        ));
    }
    resident(vm, cyl, WHAT)?;
    if !is_a(vm, cyl, CYLINDER_COMPONENT_CLASS)? {
        return Err(bad(WHAT, "receiver is not an Engine.CylinderComponent"));
    }
    let (p_radius, k_r) = scalar_prop(vm, cyl, "CollisionRadius", WHAT)?;
    if !matches!(k_r, PropKind::Float) {
        return Err(bad(WHAT, format!("CollisionRadius is declared as {k_r:?}, not a float")));
    }
    let (p_height, k_h) = scalar_prop(vm, cyl, "CollisionHeight", WHAT)?;
    if !matches!(k_h, PropKind::Float) {
        return Err(bad(WHAT, format!("CollisionHeight is declared as {k_h:?}, not a float")));
    }
    schemas(vm, cyl, &REATTACH_FIELDS, WHAT)?;
    reattach_check(vm, Slots::of(cyl), WHAT)?;
    let (p_reattach, _) = scalar_prop(vm, cyl, "bNeedsReattach", WHAT)?;

    let r_val = Value::Float(new_radius);
    let h_val = Value::Float(new_height);
    let flag_val = Value::Bool(true);
    check_write_at(vm, cyl, PropAddr::scalar(p_radius), &r_val, WHAT)?;
    check_write_at(vm, cyl, PropAddr::scalar(p_height), &h_val, WHAT)?;
    check_write_at(vm, cyl, PropAddr::scalar(p_reattach), &flag_val, WHAT)?;

    vm.space.write(cyl, PropAddr::scalar(p_height), h_val)?;
    vm.space.write(cyl, PropAddr::scalar(p_radius), r_val)?;
    vm.space.write(cyl, PropAddr::scalar(p_reattach), flag_val)?;
    Ok(())
}

fn set_cylinder_size_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "CylinderComponent.SetCylinderSize";
    let me = receiver(c, WHAT)?;
    let new_radius = req_finite_float_arg(c, 0, WHAT)?;
    let new_height = req_finite_float_arg(c, 1, WHAT)?;
    set_cylinder_size(c.vm, me, new_radius, new_height)?;
    Ok(Value::None)
}

/// `ActorComponent.DetachFromAny()` (UNVERIFIED in game): exact no-op when `!bAttached`; typed `LayerAbsent`
/// when `bAttached`. Load-free, write-free.
pub fn detach_from_any(vm: &Vm, comp: ObjRef) -> Result<(), VmError> {
    const WHAT: &str = "ActorComponent.DetachFromAny";
    resident(vm, comp, WHAT)?;
    if !is_a(vm, comp, ACTOR_COMPONENT_CLASS)? {
        return Err(bad(WHAT, "receiver is not an Engine.ActorComponent"));
    }
    let (_, attached) = read_bool(vm, comp, "bAttached", WHAT)?;
    if !attached {
        return Ok(());
    }
    Err(NotYet::layer_absent(DETACH_FROM_ANY_ATTACHED, SCENE_DETACH_LAYER, RECORD).into())
}

fn detach_from_any_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "ActorComponent.DetachFromAny";
    let me = receiver(c, WHAT)?;
    detach_from_any(c.vm, me)?;
    Ok(Value::None)
}

struct PreparedActorDetach {
    p_components: PropId,
    filtered: Value,
    comp: ObjRef,
    p_owner: PropId,
    p_scene: PropId,
    zero_scene: Value,
}

fn preflight_actor_detach(
    vm: &Vm,
    actor: ObjRef,
    ex: Option<ObjRef>,
    what: &str,
) -> Result<Option<PreparedActorDetach>, VmError> {
    resident(vm, actor, what)?;
    if !is_a(vm, actor, ACTOR_CLASS)? {
        return Err(bad(what, "receiver is not an Engine.Actor"));
    }
    let Some(ex) = ex else {
        return Ok(None);
    };
    let (p_components, kind) = scalar_prop(vm, actor, "Components", what)?;
    let PropKind::Array(elem_kind) = kind else {
        return Err(bad(what, format!("Components is declared as {kind:?}, not an array")));
    };
    if !matches!(*elem_kind, PropKind::Object { .. }) {
        return Err(bad(what, format!("Components element is {elem_kind:?}, not an object")));
    }
    let val = vm.space.read(actor, PropAddr::scalar(p_components))?;
    let elems = val
        .elements()
        .ok_or_else(|| bad(what, format!("Components holds {}, not an array", val.kind_name())))?;
    let mut found = false;
    let mut kept = Vec::with_capacity(elems.len());
    for e in elems {
        match e {
            Value::Object(Some(o)) if *o == ex => found = true,
            Value::Object(_) | Value::None => kept.push(e.clone()),
            other => return Err(bad(what, format!("Components entry holds {}, not an object", other.kind_name()))),
        }
    }
    if !found {
        return Ok(None);
    }
    resident(vm, ex, what)?;
    if !is_a(vm, ex, ACTOR_COMPONENT_CLASS)? {
        return Err(bad(what, "ExComponent is not an Engine.ActorComponent"));
    }
    let (_, attached) = read_bool(vm, ex, "bAttached", what)?;
    let (p_owner, _) = read_object(vm, ex, "Owner", what)?;
    let (p_scene, scene_kind) = scalar_prop(vm, ex, "Scene", what)?;
    let PropKind::Struct(scene_ty) = scene_kind else {
        return Err(bad(what, format!("Scene is declared as {scene_kind:?}, not a struct")));
    };
    let scene_val = vm.space.read(ex, PropAddr::scalar(p_scene))?;
    if attached || !is_zero(scene_val, what)? {
        return Err(NotYet::layer_absent(ACTOR_DETACH_ATTACHED, SCENE_DETACH_LAYER, RECORD).into());
    }
    let filtered = Value::Array(Rc::new(kept));
    let zero_scene = zero_struct_checked(vm, scene_ty, what)?;
    check_write_at(vm, actor, PropAddr::scalar(p_components), &filtered, what)?;
    check_write_at(vm, ex, PropAddr::scalar(p_owner), &Value::Object(None), what)?;
    check_write_at(vm, ex, PropAddr::scalar(p_scene), &zero_scene, what)?;
    Ok(Some(PreparedActorDetach {
        p_components,
        filtered,
        comp: ex,
        p_owner,
        p_scene,
        zero_scene,
    }))
}

fn commit_actor_detach(vm: &mut Vm, actor: ObjRef, plan: PreparedActorDetach) -> Result<(), VmError> {
    vm.space
        .write(actor, PropAddr::scalar(plan.p_components), plan.filtered)?;
    vm.space
        .write(plan.comp, PropAddr::scalar(plan.p_owner), Value::Object(None))?;
    vm.space
        .write(plan.comp, PropAddr::scalar(plan.p_scene), plan.zero_scene)?;
    Ok(())
}

/// `Actor.DetachComponent(ActorComponent ExComponent)` (UNVERIFIED in game): removes all occurrences of
/// `ExComponent` from `Actor.Components` preserving order and clears `Owner` and `Scene` when `!bAttached` and
/// `Scene == 0`. Absent component or `None` is an exact no-op; `bAttached` or non-zero `Scene` refuses
/// write-free with typed `LayerAbsent`.
pub fn actor_detach_component(vm: &mut Vm, actor: ObjRef, ex: Option<ObjRef>) -> Result<(), VmError> {
    const WHAT: &str = "Actor.DetachComponent";
    if let Some(plan) = preflight_actor_detach(vm, actor, ex, WHAT)? {
        commit_actor_detach(vm, actor, plan)?;
    }
    Ok(())
}

fn actor_detach_component_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "Actor.DetachComponent";
    let me = receiver(c, WHAT)?;
    let ex = opt_object_arg(c, 0, WHAT)?;
    actor_detach_component(c.vm, me, ex)?;
    Ok(Value::None)
}

/// `SkeletalMeshComponent.DetachComponent(ActorComponent Component)` (UNVERIFIED in game): removes the first
/// matching entry in `Attachments`, clears `Owner`/`Scene`, and (when `Component` is a `SkeletalMeshComponent`)
/// clears `ParentAnimComponent = None`. Refuses write-free with typed `LayerAbsent` if `bAttached` or `Scene != 0`.
pub fn skel_detach_component(vm: &mut Vm, skel: ObjRef, comp: Option<ObjRef>) -> Result<(), VmError> {
    const WHAT: &str = "SkeletalMeshComponent.DetachComponent";
    resident(vm, skel, WHAT)?;
    if !is_a(vm, skel, SKELETAL_MESH_COMPONENT_CLASS)? {
        return Err(bad(WHAT, "receiver is not an Engine.SkeletalMeshComponent"));
    }
    let Some(comp) = comp else {
        return Ok(());
    };
    let (p_attachments, kind) = scalar_prop(vm, skel, "Attachments", WHAT)?;
    let PropKind::Array(elem_kind) = kind else {
        return Err(bad(WHAT, format!("Attachments is declared as {kind:?}, not an array")));
    };
    if !matches!(*elem_kind, PropKind::Struct(_)) {
        return Err(bad(WHAT, format!("Attachments element is {elem_kind:?}, not a struct")));
    }
    let val = vm.space.read(skel, PropAddr::scalar(p_attachments))?;
    let elems = val
        .elements()
        .ok_or_else(|| bad(WHAT, format!("Attachments holds {}, not an array", val.kind_name())))?;
    let mut match_idx = None;
    for (i, entry) in elems.iter().enumerate() {
        let (c_val, c_kind) = struct_field(vm, entry, "Component", WHAT)?;
        if !matches!(c_kind, PropKind::Object { .. }) {
            return Err(bad(WHAT, format!("Attachment.Component is {c_kind:?}, not an object")));
        }
        match c_val {
            Value::Object(Some(o)) if *o == comp => {
                match_idx = Some(i);
                break;
            }
            Value::Object(_) | Value::None => {}
            other => {
                return Err(bad(
                    WHAT,
                    format!("Attachment.Component holds {}, not an object", other.kind_name()),
                ));
            }
        }
    }
    let Some(idx) = match_idx else {
        return Ok(());
    };

    resident(vm, comp, WHAT)?;
    if !is_a(vm, comp, ACTOR_COMPONENT_CLASS)? {
        return Err(bad(WHAT, "Component is not an Engine.ActorComponent"));
    }
    let (_, attached) = read_bool(vm, comp, "bAttached", WHAT)?;
    let (p_owner, _) = read_object(vm, comp, "Owner", WHAT)?;
    let (p_scene, scene_kind) = scalar_prop(vm, comp, "Scene", WHAT)?;
    let PropKind::Struct(scene_ty) = scene_kind else {
        return Err(bad(WHAT, format!("Scene is declared as {scene_kind:?}, not a struct")));
    };
    let scene_val = vm.space.read(comp, PropAddr::scalar(p_scene))?;
    let p_parent_anim = if is_a(vm, comp, SKELETAL_MESH_COMPONENT_CLASS)? {
        Some(read_object(vm, comp, "ParentAnimComponent", WHAT)?.0)
    } else {
        None
    };

    if attached || !is_zero(scene_val, WHAT)? {
        return Err(NotYet::layer_absent(SKEL_DETACH_ATTACHED, SCENE_DETACH_LAYER, RECORD).into());
    }

    let mut updated = Vec::with_capacity(elems.len().saturating_sub(1));
    updated.extend_from_slice(&elems[..idx]);
    updated.extend_from_slice(&elems[idx + 1..]);
    let updated_val = Value::Array(Rc::new(updated));
    let zero_scene = zero_struct_checked(vm, scene_ty, WHAT)?;

    check_write_at(vm, skel, PropAddr::scalar(p_attachments), &updated_val, WHAT)?;
    check_write_at(vm, comp, PropAddr::scalar(p_owner), &Value::Object(None), WHAT)?;
    check_write_at(vm, comp, PropAddr::scalar(p_scene), &zero_scene, WHAT)?;
    if let Some(p_pa) = p_parent_anim {
        check_write_at(vm, comp, PropAddr::scalar(p_pa), &Value::Object(None), WHAT)?;
    }

    vm.space.write(skel, PropAddr::scalar(p_attachments), updated_val)?;
    vm.space
        .write(comp, PropAddr::scalar(p_owner), Value::Object(None))?;
    vm.space.write(comp, PropAddr::scalar(p_scene), zero_scene)?;
    if let Some(p_pa) = p_parent_anim {
        vm.space.write(comp, PropAddr::scalar(p_pa), Value::Object(None))?;
    }
    Ok(())
}

fn skel_detach_component_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "SkeletalMeshComponent.DetachComponent";
    let me = receiver(c, WHAT)?;
    let comp = opt_object_arg(c, 0, WHAT)?;
    skel_detach_component(c.vm, me, comp)?;
    Ok(Value::None)
}

// ---------------------------------------------------------------------------------------------------------------
// 6. WillowWeapon.NotifyWeaponBoneControl, PreRemoveNotify, SetViewDistanceScaleWeaponZoomFactor (§4.6, §4.7, R2)
// ---------------------------------------------------------------------------------------------------------------

fn read_float_or_attr(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, f32), VmError> {
    let (prop, kind) = scalar_prop(vm, o, name, what)?;
    if !matches!(kind, PropKind::Float | PropKind::FloatAttribute) {
        return Err(bad(what, format!("{name} is declared as {kind:?}, not a float")));
    }
    match vm.space.read(o, PropAddr::scalar(prop))? {
        Value::Float(f) => Ok((prop, *f)),
        other => Err(bad(what, format!("{name} holds {}, not a float", other.kind_name()))),
    }
}

fn read_name(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, NameId), VmError> {
    let (prop, kind) = scalar_prop(vm, o, name, what)?;
    if !matches!(kind, PropKind::Name) {
        return Err(bad(what, format!("{name} is declared as {kind:?}, not a name")));
    }
    match vm.space.read(o, PropAddr::scalar(prop))? {
        Value::Name(n) => Ok((prop, *n)),
        other => Err(bad(what, format!("{name} holds {}, not a name", other.kind_name()))),
    }
}

fn read_rotator_components(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, StructId, [i32; 3]), VmError> {
    let (prop, kind) = scalar_prop(vm, o, name, what)?;
    let PropKind::Struct(expected_ty) = kind else {
        return Err(bad(what, format!("{name} is declared as {kind:?}, not a struct")));
    };
    let val = vm.space.read(o, PropAddr::scalar(prop))?;
    let s = val
        .as_struct()
        .ok_or_else(|| bad(what, format!("{name} holds {}, not a struct", val.kind_name())))?;
    if s.ty != expected_ty {
        return Err(bad(what, format!("{name} struct type mismatch")));
    }
    let mut comps = [0i32; 3];
    for (slot, axis) in comps.iter_mut().zip(["Pitch", "Yaw", "Roll"]) {
        let (fv, fk) = struct_field(vm, val, axis, what)?;
        if !matches!(fk, PropKind::Int) {
            return Err(bad(what, format!("{name}.{axis} is declared as {fk:?}, not an int")));
        }
        *slot = match *fv {
            Value::Int(i) => i,
            ref other => return Err(bad(what, format!("{name}.{axis} holds {}, not an int", other.kind_name()))),
        };
    }
    Ok((prop, expected_ty, comps))
}

fn build_rotator_value(vm: &Vm, base: &Value, expected_ty: StructId, comps: [i32; 3], what: &str) -> Result<Value, VmError> {
    let s = base
        .as_struct()
        .ok_or_else(|| bad(what, format!("expected rotator struct, found {}", base.kind_name())))?;
    if s.ty != expected_ty {
        return Err(bad(what, "rotator struct type mismatch"));
    }
    let layout = vm
        .space
        .classes
        .struct_layout(expected_ty)
        .ok_or_else(|| bad(what, "rotator struct layout is undefined"))?;
    let mut updated = StructValue::clone(s);
    for (val, axis) in comps.into_iter().zip(["Pitch", "Yaw", "Roll"]) {
        let id = vm
            .space
            .names
            .find(axis)
            .ok_or_else(|| bad(what, format!("rotator declares no {axis}")))?;
        let (idx, decl) = layout
            .field(id)
            .ok_or_else(|| bad(what, format!("rotator declares no {axis}")))?;
        if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Int) {
            return Err(bad(what, format!("rotator.{axis} must be a scalar int")));
        }
        let i = usize::try_from(idx).map_err(|_| bad(what, format!("bad field index for {axis}")))?;
        let slot = updated
            .fields
            .get_mut(i)
            .ok_or_else(|| bad(what, format!("rotator missing slot for {axis}")))?;
        *slot = Value::Int(val);
    }
    Ok(Value::Struct(Rc::new(updated)))
}

fn rot_delta_i16(extent_comp: i32, inc: f32, what: &str) -> Result<i32, VmError> {
    let prod = (extent_comp as f32) * inc;
    if !prod.is_finite() {
        return Err(bad(what, format!("RotationExtent * IncrementSize is non-finite ({prod})")));
    }
    let as_i32 = prod as i32;
    Ok(i32::from(as_i32 as i16))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BoneControllerKind {
    LerpSingleBone,
    RotateFromFiring,
}

fn classify_bone_controller(vm: &Vm, ctrl: ObjRef) -> Result<Option<BoneControllerKind>, VmError> {
    if is_a(vm, ctrl, LERP_SINGLE_BONE_CLASS)? {
        return Ok(Some(BoneControllerKind::LerpSingleBone));
    }
    if is_a(vm, ctrl, ROTATE_FLAP_CLASS)? || is_a(vm, ctrl, ROTATE_WEAPON_BONE_CLASS)? {
        return Ok(Some(BoneControllerKind::RotateFromFiring));
    }
    Ok(None)
}

/// `WillowWeapon.NotifyWeaponBoneControl(BoneControlName, Action, optional Filter = 255)` (UNVERIFIED in game; gaps
/// section 3.3): complete 3-class `IWeaponBoneController` dispatch across actions `0..=3`, with `SourcePartType`
/// filter and `SkelControlBase.ControlName` matching. Load-free, write-free preflight before committing any write.
pub fn notify_weapon_bone_control(
    vm: &mut Vm,
    weapon: ObjRef,
    bone_control_name: NameId,
    action: u8,
    filter: u8,
) -> Result<(), VmError> {
    const WHAT: &str = "WillowWeapon.NotifyWeaponBoneControl";
    if !is_a(vm, weapon, WILLOW_WEAPON_CLASS)? {
        return Err(bad(WHAT, "receiver is not a WillowGame.WillowWeapon"));
    }
    resident(vm, weapon, WHAT)?;
    let (p_ctrls, kind) = scalar_prop(vm, weapon, "WeaponPartBoneControllers", WHAT)?;
    let PropKind::Array(elem_kind) = kind else {
        return Err(bad(
            WHAT,
            format!("WeaponPartBoneControllers is declared as {kind:?}, not an array"),
        ));
    };
    let PropKind::Struct(entry_ty) = *elem_kind else {
        return Err(bad(
            WHAT,
            format!("WeaponPartBoneControllers element is {elem_kind:?}, not a struct"),
        ));
    };
    let val = vm.space.read(weapon, PropAddr::scalar(p_ctrls))?;
    let elems = val
        .elements()
        .ok_or_else(|| bad(WHAT, format!("WeaponPartBoneControllers holds {}, not an array", val.kind_name())))?;

    let check_name = !is_none_name(vm, bone_control_name);
    let wanted_name_text = vm.space.names.text(bone_control_name);
    let mut cached_fire_interval: Option<f32> = None;
    let mut writes: Vec<(ObjRef, PropAddr, Value)> = Vec::new();

    for entry in elems {
        let s = entry
            .as_struct()
            .ok_or_else(|| bad(WHAT, format!("WeaponPartBoneControllers entry holds {}, not a struct", entry.kind_name())))?;
        if s.ty != entry_ty {
            return Err(bad(WHAT, "WeaponPartBoneControllers entry struct type mismatch"));
        }
        let (bc_val, bc_kind) = struct_field(vm, entry, "BoneController", WHAT)?;
        if !matches!(bc_kind, PropKind::Interface { .. } | PropKind::Object { .. }) {
            return Err(bad(
                WHAT,
                format!("BoneController is declared as {bc_kind:?}, not an interface or object"),
            ));
        }
        let ctrl = match *bc_val {
            Value::Interface(r) | Value::Object(r) => r,
            Value::None => None,
            ref other => {
                return Err(bad(
                    WHAT,
                    format!("BoneController holds {}, not an interface or object", other.kind_name()),
                ));
            }
        };
        let (src_val, src_kind) = struct_field(vm, entry, "SourcePartType", WHAT)?;
        if !matches!(src_kind, PropKind::Byte { .. }) {
            return Err(bad(
                WHAT,
                format!("SourcePartType is declared as {src_kind:?}, not a byte"),
            ));
        }
        let src_part = match *src_val {
            Value::Byte(b) => b,
            ref other => {
                return Err(bad(
                    WHAT,
                    format!("SourcePartType holds {}, not a byte", other.kind_name()),
                ));
            }
        };
        let Some(ctrl) = ctrl else {
            continue;
        };
        if filter != 255 && src_part != filter {
            continue;
        }
        let Some(ctrl_kind) = classify_bone_controller(vm, ctrl)? else {
            return Err(NotYet::not_ported(
                format!("{WEAPON_BONE_CONTROL_NON_EMPTY}: {}", path_of(vm, ctrl)),
                RECORD_GAPS,
            )
            .into());
        };
        resident(vm, ctrl, WHAT)?;
        if check_name {
            let (_, ctrl_name) = read_name(vm, ctrl, "ControlName", WHAT)?;
            if !vm.space.names.text(ctrl_name).eq_ignore_ascii_case(&wanted_name_text) {
                continue;
            }
        }
        match (ctrl_kind, action) {
            (BoneControllerKind::LerpSingleBone, 0) => {
                let fire_interval = match cached_fire_interval {
                    Some(fi) => fi,
                    None => {
                        let (_, fi) = read_float_or_attr(vm, weapon, "FireInterval", WHAT)?;
                        if !fi.is_finite() {
                            return Err(bad(WHAT, format!("FireInterval is non-finite ({fi})")));
                        }
                        cached_fire_interval = Some(fi);
                        fi
                    }
                };
                let (_, inc) = read_float_or_attr(vm, ctrl, "IncrementSize", WHAT)?;
                if !inc.is_finite() {
                    return Err(bad(WHAT, format!("IncrementSize is non-finite ({inc})")));
                }
                let (_, rotation_rate) = read_float_or_attr(vm, ctrl, "RotationRate", WHAT)?;
                if !rotation_rate.is_finite() {
                    return Err(bad(WHAT, format!("RotationRate is non-finite ({rotation_rate})")));
                }
                let (_, adjust_by_fi) = read_bool(vm, ctrl, "bAdjustRotationRateByFireInterval", WHAT)?;
                let (_, _, start_rot) = read_rotator_components(vm, ctrl, "StartRotation", WHAT)?;
                let (_, _, extent_rot) = read_rotator_components(vm, ctrl, "RotationExtent", WHAT)?;
                let (p_dest_rot, dest_ty, _) = read_rotator_components(vm, ctrl, "DestinationRotation", WHAT)?;
                let (p_remaining, _) = read_float_or_attr(vm, ctrl, "RemainingRotations", WHAT)?;
                let (p_cur_rate, _) = read_float_or_attr(vm, ctrl, "CurrentRotationRate", WHAT)?;

                let new_comps = [
                    start_rot[0].wrapping_add(rot_delta_i16(extent_rot[0], inc, WHAT)?),
                    start_rot[1].wrapping_add(rot_delta_i16(extent_rot[1], inc, WHAT)?),
                    start_rot[2].wrapping_add(rot_delta_i16(extent_rot[2], inc, WHAT)?),
                ];
                let dest_base = vm.space.read(ctrl, PropAddr::scalar(p_dest_rot))?;
                let new_dest_rot = build_rotator_value(vm, dest_base, dest_ty, new_comps, WHAT)?;
                let new_remaining = Value::Float(inc.abs());
                let rate = if adjust_by_fi && fire_interval > 0.0 {
                    rotation_rate / fire_interval
                } else {
                    rotation_rate
                };
                if !rate.is_finite() {
                    return Err(bad(
                        WHAT,
                        format!("computed CurrentRotationRate is non-finite ({rotation_rate} / {fire_interval})"),
                    ));
                }
                let new_rate = Value::Float(rate);

                let a_dest = PropAddr::scalar(p_dest_rot);
                let a_rem = PropAddr::scalar(p_remaining);
                let a_rate = PropAddr::scalar(p_cur_rate);
                check_write_at(vm, ctrl, a_dest, &new_dest_rot, WHAT)?;
                check_write_at(vm, ctrl, a_rem, &new_remaining, WHAT)?;
                check_write_at(vm, ctrl, a_rate, &new_rate, WHAT)?;
                writes.push((ctrl, a_dest, new_dest_rot));
                writes.push((ctrl, a_rem, new_remaining));
                writes.push((ctrl, a_rate, new_rate));
            }
            (BoneControllerKind::RotateFromFiring, 1) => {
                let (p_blend, _) = read_float_or_attr(vm, ctrl, "BlendPercent", WHAT)?;
                let (p_blend_rate, _) = read_float_or_attr(vm, ctrl, "BlendPercentRate", WHAT)?;
                let (p_blend_delay, _) = read_float_or_attr(vm, ctrl, "BlendPercentRateDelay", WHAT)?;
                let (p_bone_rot, rot_ty, _) = read_rotator_components(vm, ctrl, "BoneRotation", WHAT)?;
                let bone_base = vm.space.read(ctrl, PropAddr::scalar(p_bone_rot))?;
                let zero_rot = build_rotator_value(vm, bone_base, rot_ty, [0, 0, 0], WHAT)?;

                let a_blend = PropAddr::scalar(p_blend);
                let a_rate = PropAddr::scalar(p_blend_rate);
                let a_delay = PropAddr::scalar(p_blend_delay);
                let a_rot = PropAddr::scalar(p_bone_rot);
                check_write_at(vm, ctrl, a_blend, &Value::Float(0.0), WHAT)?;
                check_write_at(vm, ctrl, a_rate, &Value::Float(0.0), WHAT)?;
                check_write_at(vm, ctrl, a_delay, &Value::Float(0.0), WHAT)?;
                check_write_at(vm, ctrl, a_rot, &zero_rot, WHAT)?;
                writes.push((ctrl, a_blend, Value::Float(0.0)));
                writes.push((ctrl, a_rate, Value::Float(0.0)));
                writes.push((ctrl, a_delay, Value::Float(0.0)));
                writes.push((ctrl, a_rot, zero_rot));
            }
            (BoneControllerKind::RotateFromFiring, 2) => {
                let (p_paused, _) = read_bool(vm, ctrl, "bPaused", WHAT)?;
                let a_paused = PropAddr::scalar(p_paused);
                check_write_at(vm, ctrl, a_paused, &Value::Bool(true), WHAT)?;
                writes.push((ctrl, a_paused, Value::Bool(true)));
            }
            (BoneControllerKind::RotateFromFiring, 3) => {
                let (p_paused, _) = read_bool(vm, ctrl, "bPaused", WHAT)?;
                let a_paused = PropAddr::scalar(p_paused);
                check_write_at(vm, ctrl, a_paused, &Value::Bool(false), WHAT)?;
                writes.push((ctrl, a_paused, Value::Bool(false)));
            }
            _ => {}
        }
    }

    for (target, addr, v) in writes {
        vm.space.write(target, addr, v)?;
    }
    Ok(())
}

fn notify_weapon_bone_control_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowWeapon.NotifyWeaponBoneControl";
    let me = receiver(c, WHAT)?;
    let bone_control_name = req_name_arg(c, 0, WHAT)?;
    let action = req_byte_arg(c, 1, WHAT)?;
    let filter = if c.has(2) {
        match c.arg(2)? {
            Value::Byte(b) => *b,
            Value::None => 255,
            other => return Err(bad(WHAT, format!("argument 2: expected byte, found {}", other.kind_name()))),
        }
    } else {
        255
    };
    notify_weapon_bone_control(c.vm, me, bone_control_name, action, filter)?;
    Ok(Value::None)
}

/// `WillowWeapon.PreRemoveNotify(SkeletalMeshComponent Comp)` (Hub ruling R2, UNVERIFIED in game):
/// `None` is an exact no-op; non-`None` refuses with typed `LayerAbsent` unless
/// [`HeadlessWeaponPresentationNoOp`] is enabled (in which case it logs and no-ops).
pub fn pre_remove_notify(vm: &mut Vm, weapon: ObjRef, comp: Option<ObjRef>) -> Result<(), VmError> {
    const WHAT: &str = "WillowWeapon.PreRemoveNotify";
    resident(vm, weapon, WHAT)?;
    if !is_a(vm, weapon, WILLOW_WEAPON_CLASS)? {
        return Err(bad(WHAT, "receiver is not a WillowGame.WillowWeapon"));
    }
    let Some(comp) = comp else {
        return Ok(());
    };
    resident(vm, comp, WHAT)?;
    if !is_a(vm, comp, SKELETAL_MESH_COMPONENT_CLASS)? {
        return Err(bad(WHAT, "Mesh argument is not an Engine.SkeletalMeshComponent"));
    }
    if !weapon_presentation_enabled(vm) {
        return Err(NotYet::layer_absent(PRE_REMOVE_NOTIFY_MSG, RENDERING_OVERLAY_LAYER, RECORD).into());
    }
    vm.log.push(PRE_REMOVE_NOTIFY_HEADLESS_LINE.to_string());
    Ok(())
}

fn pre_remove_notify_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowWeapon.PreRemoveNotify";
    let me = receiver(c, WHAT)?;
    let comp = opt_object_arg(c, 0, WHAT)?;
    pre_remove_notify(c.vm, me, comp)?;
    Ok(Value::None)
}

/// `WillowWeapon.SetViewDistanceScaleWeaponZoomFactor(float Scale)` (Hub ruling R2, UNVERIFIED in game):
/// refuses with typed `LayerAbsent` unless [`HeadlessWeaponPresentationNoOp`] is enabled (in which case it logs
/// and no-ops).
pub fn set_view_distance_scale_zoom(vm: &mut Vm, weapon: ObjRef, scale: f32) -> Result<(), VmError> {
    const WHAT: &str = "WillowWeapon.SetViewDistanceScaleWeaponZoomFactor";
    if !scale.is_finite() {
        return Err(bad(WHAT, format!("ZoomFactor is not finite ({scale})")));
    }
    resident(vm, weapon, WHAT)?;
    if !is_a(vm, weapon, WILLOW_WEAPON_CLASS)? {
        return Err(bad(WHAT, "receiver is not a WillowGame.WillowWeapon"));
    }
    if !weapon_presentation_enabled(vm) {
        return Err(NotYet::layer_absent(VIEW_DISTANCE_SCALE_MSG, RENDERING_OVERLAY_LAYER, RECORD).into());
    }
    vm.log.push(format!(
        "{VIEW_DISTANCE_SCALE_HEADLESS_PREFIX} (ZoomFactor={scale}; headless presentation stand-in, \
         hub ruling R2 of 2026-12-04-32; UNVERIFIED)"
    ));
    Ok(())
}

fn set_view_distance_scale_zoom_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowWeapon.SetViewDistanceScaleWeaponZoomFactor";
    let me = receiver(c, WHAT)?;
    let scale = req_finite_float_arg(c, 0, WHAT)?;
    set_view_distance_scale_zoom(c.vm, me, scale)?;
    Ok(Value::None)
}

// ---------------------------------------------------------------------------------------------------------------
// 7. WillowPickup.InitializeRBPhysics & WillowPickup.DestroyPickupParticles (§4.8, R3)
// ---------------------------------------------------------------------------------------------------------------

/// `WillowPickup.InitializeRBPhysics()` (Hub ruling R3, UNVERIFIED in game): refuses with typed `LayerAbsent`
/// by default; logs and no-ops when `#574`'s pickup-at-rest setting (`ow_inventory::pickup_take::AtRestBodyPose`)
/// is enabled.
pub fn initialize_rb_physics(vm: &mut Vm, pickup: ObjRef) -> Result<(), VmError> {
    const WHAT: &str = "WillowPickup.InitializeRBPhysics";
    resident(vm, pickup, WHAT)?;
    if !is_a(vm, pickup, WILLOW_PICKUP_CLASS)? {
        return Err(bad(WHAT, "receiver is not a WillowGame.WillowPickup"));
    }
    let (_, delete_me) = read_bool(vm, pickup, "bDeleteMe", WHAT)?;
    if delete_me {
        return Ok(());
    }
    if !pickup_at_rest_enabled(vm) {
        return Err(NotYet::layer_absent(INIT_RB_PHYSICS_MSG, RIGID_BODY_PHYSICS_LAYER, RECORD).into());
    }
    vm.log.push(INIT_RB_PHYSICS_HEADLESS_LINE.to_string());
    Ok(())
}

fn initialize_rb_physics_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPickup.InitializeRBPhysics";
    let me = receiver(c, WHAT)?;
    initialize_rb_physics(c.vm, me)?;
    Ok(Value::None)
}

/// `WillowPickup.DestroyPickupParticles()` (§4.8, UNVERIFIED in game): exact no-op when
/// `PickupParticleComponent == None`; otherwise detaches it via `Actor.DetachComponent` (preflighted before any
/// write) and clears `PickupParticleComponent = None`.
pub fn destroy_pickup_particles(vm: &mut Vm, pickup: ObjRef) -> Result<(), VmError> {
    const WHAT: &str = "WillowPickup.DestroyPickupParticles";
    resident(vm, pickup, WHAT)?;
    if !is_a(vm, pickup, WILLOW_PICKUP_CLASS)? {
        return Err(bad(WHAT, "receiver is not a WillowGame.WillowPickup"));
    }
    let (p_part, part) = read_object(vm, pickup, "PickupParticleComponent", WHAT)?;
    let Some(part) = part else {
        return Ok(());
    };
    let detach_plan = preflight_actor_detach(vm, pickup, Some(part), WHAT)?;
    check_write_at(vm, pickup, PropAddr::scalar(p_part), &Value::Object(None), WHAT)?;
    if let Some(plan) = detach_plan {
        commit_actor_detach(vm, pickup, plan)?;
    }
    vm.space
        .write(pickup, PropAddr::scalar(p_part), Value::Object(None))?;
    Ok(())
}

fn destroy_pickup_particles_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPickup.DestroyPickupParticles";
    let me = receiver(c, WHAT)?;
    destroy_pickup_particles(c.vm, me)?;
    Ok(Value::None)
}

#[cfg(test)]
#[path = "l5_pickup_spawn_tests.rs"]
mod tests;
