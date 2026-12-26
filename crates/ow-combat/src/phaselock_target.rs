//! Owner: lane IMPL-PHASELOCK-TARGETING-AND-HOLDS (decision 2026-12-04-20), extended by lane
//! IMPL-PHASELOCK-TARGET-GAPS (decision 2026-12-05-79).
//! `Pawn.IsAliveAndWell` and the five `ITargetable` Phaselock targeting queries in `ParityMode::Off`. AI-assisted
//! (Antigravity).
//!
//! **Clean room.** Implemented from `docs/verification/NATIVE_STATUS_EFFECTS_APPLY_AND_PHASELOCK.md` (#839, sections 3
//! and 5.2), `docs/verification/NATIVE_PHASELOCK_TARGETING.md`, `docs/verification/NATIVE_DOWN_TIMERS.md`, hub ruling
//! 2 of `2026-12-04-17`, and `docs/verification/NATIVE_PHASELOCK_TARGET_AND_ACTOR_TRACE_GAPS.md` (PR #950, section 2)
//! alone; this lane did not read the executable, `local/analysis/`, Ghidra or REA output.
//! **Every rule is UNVERIFIED in the running game.** `ParityMode::Reference` is unchanged.
//!
//! - **[`is_alive_and_well`]:** shared body across `Engine.Pawn` and subclasses: returns
//!   `!bDeleteMe && !bIsInjured && !bIsDead`, ignoring `HealthPool`. Non-`Pawn` or unresident receiver -> `NotPorted`.
//! - **The five `ITargetable` queries across all three `ITargetable` families (`Pawn`, `WillowProjectile`,
//!   `WillowInteractiveObject`; classes outside those three families -> `NotPorted`):**
//!   1. [`is_auto_aim_target`]:
//!      - `WillowProjectile`: returns `bAutoAimTarget`.
//!      - `WillowInteractiveObject`: unconditionally returns `true`.
//!      - `WillowVehicle`: unported vehicle visibility/accessibility check -> `NotPorted`.
//!      - All other `Pawn` classes (`Pawn`, `GearboxPawn`, `WillowPawn`, `WillowPlayerPawn`, `WillowAIPawn`, `Vehicle`,
//!        `SVehicle`, `WillowVehicleBase`, `WillowWeaponPawn`): checks `bHidden` (on `WillowAIPawn`) and
//!        `bAutoAimTarget` **first** (short-circuiting to `false` before reading `DrivenVehicle`), then evaluates the
//!        exact `DrivenVehicle` virtuals (Virtual A `IsAttachedRiderSeat` on `WillowWeaponPawn` for non-AI pawns;
//!        Virtual B `DisplayHealthBarForPassenger` on `WillowVehicle` / `WillowWeaponPawn` for `WillowAIPawn`;
//!        constant `false` on the remaining vehicle classes).
//!   2. [`is_targetable`]:
//!      - `WillowProjectile` and `WillowInteractiveObject`: unconditionally return `true`.
//!      - `WillowVehicle`: walks `Seats`, testing `Driver != None` when `SeatPawn == self` else recursing on `SeatPawn`
//!        (cycle-guarded -> `NotPorted`).
//!      - `WillowVehicleBase` / `WillowWeaponPawn`: returns `Driver != None`.
//!      - `WillowAIPawn`: cloak parent walk (`AnimationParentBody` while `bCloakUseParentData`; cycle or missing cloak
//!        field -> `NotPorted`), then `!bDeleteMe && !bIsDead`.
//!      - Other `Pawn` classes: `!bDeleteMe && !bIsDead`, else `bIsInjured` (and `InjuredDeadState == INJUREDDEAD_None`
//!        on `WillowPawn`).
//!   3. [`auto_aim_center`]: `WillowProjectile` returns `Actor.Location`; `WillowInteractiveObject` resolves
//!      `InteractiveObjectDefinition.TargetableSocket` / `TargetableOffset` (unported socket bone transform ->
//!      `NotPorted`); `Pawn` uses `WillowAIPawn` override or `Mesh.Bounds.Origin` / `Actor.Location`.
//!   4. [`auto_aim_radius`]: `WillowProjectile` returns `MyMeshClone.Bounds.SphereRadius` or `0.0`;
//!      `WillowInteractiveObject` returns `NotPorted` (staged multi-component bounding-sphere merge); `Pawn` uses
//!      `WillowAIPawn` override or `Mesh.Bounds.SphereRadius` / `0.0`.
//!   5. [`los_aim_point`]: `WillowProjectile` returns `Actor.Location`; `WillowInteractiveObject` shares
//!      `auto_aim_center`; `WillowVehicle` checks `VehicleDef.TargetableSocket` on `Mesh` (falling back to `Pawn`
//!      when socket is `None` or `Mesh.SkeletalMesh == None`, else `NotPorted`); `WillowPawn` checks
//!      `Mesh.SkeletalMesh` when both `Mesh` and `BodyClass` are non-None (`None` -> immediate fallback to
//!      `Location + (0, 0, BaseEyeHeight)`, non-None -> `NotPorted` for `"SnapZoom"` bone transform); other `Pawn`
//!      classes return `Location + (0, 0, BaseEyeHeight)`.
//! - **Headless harness input (hub ruling 2 of `2026-12-04-17`, Off only):** [`HeadlessTargetBoundsHarness`] gates
//!   logged harness helpers [`set_headless_mesh_bounds`] and [`set_headless_auto_aim_range_override`].

use ow_core::detmap::FixedHashSet;
use ow_core::num::{cos_f64, sin_f64};
use ow_core::{NotYet, ParityMode};
use ow_object::ids::{ObjRef, PropAddr, PropId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;

use crate::combat_music::{bad, is_a, path as obj_path};
use crate::hit::bind_fn;
use crate::links34_tail::finite;

/// The original record of the rules.
pub const RECORD: &str = "docs/verification/NATIVE_STATUS_EFFECTS_APPLY_AND_PHASELOCK.md (section 3)";
/// The record closing all remaining `NotRead` stops in this module (decision 2026-12-05-79, UNVERIFIED in game).
pub const RECORD_GAPS: &str = "docs/verification/NATIVE_PHASELOCK_TARGET_AND_ACTOR_TRACE_GAPS.md (section 2)";

pub const BASE_IS_ALIVE_AND_WELL_KEY: &str = "Engine.Pawn.IsAliveAndWell";
/// Subclass `IsAliveAndWell` keys bound by [`register`] (avoiding shadowing `ow-skills`'s `Engine.Pawn.IsAliveAndWell`).
pub const SUBCLASS_IS_ALIVE_AND_WELL_KEYS: [&str; 4] = [
    "GearboxFramework.GearboxPawn.IsAliveAndWell",
    "WillowGame.WillowPawn.IsAliveAndWell",
    "WillowGame.WillowPlayerPawn.IsAliveAndWell",
    "WillowGame.WillowAIPawn.IsAliveAndWell",
];

pub const DRIVEN_VEHICLE_AUTO_AIM: &str =
    "ITargetable.IsAutoAimTarget: Vehicle virtual auto-aim check (DrivenVehicle non-None)";
pub const WILLOW_VEHICLE_AUTO_AIM_VISIBILITY: &str =
    "ITargetable.IsAutoAimTarget: WillowVehicle visibility/accessibility check";
pub const LOS_SOCKET_LOOKUP: &str =
    "ITargetable.GetTargetLocation: WillowPawn static socket FName lookup (Mesh and BodyClass non-None)";
pub const SOCKET_LOOKUP_UNPORTED: &str =
    "ITargetable.GetTargetLocation: skeletal mesh socket world transform lookup";
pub const INTERACTIVE_MULTI_MESH_RADIUS: &str =
    "ITargetable.AutoAimRadius: WillowInteractiveObject multi-component bounding sphere merge";
pub const SEAT_CYCLE: &str =
    "ITargetable.IsTargetable: cycle or depth limit in WillowVehicle.Seats recursion";
pub const CLOAK_PARENT_CYCLE: &str = "ITargetable.IsTargetable: cycle in BodyClass.AnimationParentBody";
pub const CLOAK_MISSING_FIELD: &str = "ITargetable.IsTargetable: missing cloak field on WillowAIPawn or BodyClass";
pub const UNSUPPORTED_TARGET_CLASS: &str = "ITargetable: target class outside Pawn, WillowProjectile, and WillowInteractiveObject";
pub const UNSUPPORTED_ALIVE_CLASS: &str = "Pawn.IsAliveAndWell: receiver class outside Pawn";

/// `INJUREDDEAD_None` byte value (`docs/verification/NATIVE_DOWN_TIMERS.md`, line 95).
pub const INJUREDDEAD_NONE: u8 = 0;

/// Harness setup line when [`enable_headless_target_bounds_harness`] turns on headless `ITargetable` bounds inputs.
pub const HARNESS_BOUNDS_SETUP: &str = "harness input: the world turns on headless Off ITargetable bounds/override \
     inputs for Phaselock targeting (hub ruling 2026-12-04-17; UNVERIFIED)";

const WHAT_ALIVE: &str = "Pawn.IsAliveAndWell";
const WHAT_AUTO_AIM: &str = "ITargetable.IsAutoAimTarget";
const WHAT_TARGETABLE: &str = "ITargetable.IsTargetable";
const WHAT_CENTER: &str = "ITargetable.AutoAimCenter";
const WHAT_RADIUS: &str = "ITargetable.AutoAimRadius";
const WHAT_LOS: &str = "ITargetable.LosAimPoint";

const PAWN: &str = "Engine.Pawn";
const VEHICLE: &str = "Engine.Vehicle";
const WILLOW_PAWN: &str = "WillowGame.WillowPawn";
const WILLOW_AI_PAWN: &str = "WillowGame.WillowAIPawn";
const WILLOW_VEHICLE_BASE: &str = "WillowGame.WillowVehicleBase";
const WILLOW_VEHICLE: &str = "WillowGame.WillowVehicle";
const WILLOW_WEAPON_PAWN: &str = "WillowGame.WillowWeaponPawn";
const WILLOW_PROJECTILE: &str = "WillowGame.WillowProjectile";
const WILLOW_INTERACTIVE_OBJECT: &str = "WillowGame.WillowInteractiveObject";

/// Explicit Off-only service enabling socket-less / single-mesh fallbacks for `ITargetable` Phaselock queries
/// (`auto_aim_center`, `auto_aim_radius`, `los_aim_point`). Default Off and `ParityMode::Reference` are unchanged.
/// **UNVERIFIED** in the running game.
pub struct HeadlessSocketTargetFallback;

/// Harness setup line when [`enable_headless_socket_target_fallback`] turns on headless socket/multi-mesh fallbacks.
pub const HARNESS_SOCKET_FALLBACK_SETUP: &str = "harness input: the world turns on headless Off ITargetable \
     socket/multi-mesh fallback (Location/Offset/BaseEyeHeight/ObjectMesh.Bounds; UNVERIFIED)";

/// Turns [`HeadlessSocketTargetFallback`] on in `ParityMode::Off`, logging [`HARNESS_SOCKET_FALLBACK_SETUP`].
/// `ParityMode::Reference` refuses.
pub fn enable_headless_socket_target_fallback(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: "HeadlessSocketTargetFallback".to_string(),
            reason: "headless ITargetable socket fallback is an Off setting; Reference binds nothing",
        });
    }
    vm.add_service(HeadlessSocketTargetFallback)?;
    vm.log.push(HARNESS_SOCKET_FALLBACK_SETUP.to_string());
    Ok(())
}

fn socket_fallback_enabled(vm: &Vm) -> bool {
    vm.parity == ParityMode::Off && vm.service::<HeadlessSocketTargetFallback>().is_some()
}

/// Explicit Off-only harness service enabling logged `Mesh.Bounds` / `AutoAimRangeOverride` setup for headless
/// Phaselock targeting runs (hub ruling 2 of `2026-12-04-17`). Reference refuses installation.
#[derive(Debug, Clone, Copy, Default)]
pub struct HeadlessTargetBoundsHarness;

/// Turns [`HeadlessTargetBoundsHarness`] on in Off, logging [`HARNESS_BOUNDS_SETUP`]. Reference refuses.
pub fn enable_headless_target_bounds_harness(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: "HeadlessTargetBoundsHarness".to_string(),
            reason: "headless ITargetable bounds inputs are an Off harness setting; Reference binds nothing",
        });
    }
    vm.add_service(HeadlessTargetBoundsHarness)?;
    vm.log.push(HARNESS_BOUNDS_SETUP.to_string());
    Ok(())
}

/// Verifies `o` is resident with all declared slots present (unloaded, failed, or slotless stand-in -> `NotPorted`).
fn resident(vm: &Vm, o: ObjRef) -> Result<(), VmError> {
    let x = vm.space.heap.get(o)?;
    let short = vm.space.classes.get_layout(x.class).is_none_or(|l| x.slots.len() < l.slot_count() as usize);
    if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || short {
        let name = vm.defs.handle_path(o).unwrap_or_else(|| obj_path(vm, o));
        return Err(NotYet::not_ported(
            format!("{name}: an object the store has not loaded (a load is a write)"),
            RECORD_GAPS,
        )
        .into());
    }
    Ok(())
}

/// Refuses with `NotPorted` when `o`'s super chain runs through an engine-native stand-in class (missing its real
/// package class hierarchy).
fn require_non_standin_chain(vm: &Vm, o: ObjRef, what: &'static str) -> Result<(), VmError> {
    let mut cursor = Some(vm.space.heap.get(o)?.class);
    for _ in 0..256 {
        let Some(cid) = cursor else {
            return Ok(());
        };
        if vm.space.classes.is_native(cid) {
            return Err(NotYet::not_ported(what, RECORD_GAPS).into());
        }
        let Some(layout) = vm.space.classes.get_layout(cid) else {
            return Err(NotYet::not_ported(what, RECORD_GAPS).into());
        };
        if !layout.is_defined() {
            return Err(NotYet::not_ported(what, RECORD_GAPS).into());
        }
        cursor = layout.super_class();
    }
    Err(NotYet::not_ported(what, RECORD_GAPS).into())
}

fn require_not_skipped(vm: &Vm, o: ObjRef, prop: PropId, name: &str, what: &str) -> Result<(), VmError> {
    if vm.defs.is_skipped_or_inherited(&vm.space, o, prop) {
        return Err(NotYet::not_read(
            format!("{what}: {name} was skipped on decode (tainted default)"),
            RECORD_GAPS,
        )
        .into());
    }
    Ok(())
}

fn scalar_prop(vm: &Vm, o: ObjRef, name: &str, want: &str, fits: fn(&PropKind) -> bool, what: &str) -> Result<PropId, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| bad(what, format!("declares no {name}")))?;
    require_not_skipped(vm, o, p, name, what)?;
    match vm.space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && fits(&d.kind) => Ok(p),
        other => Err(bad(what, format!("{name} is declared as {other:?}, not a scalar {want}"))),
    }
}

fn scalar_int(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<i32, VmError> {
    let p = scalar_prop(vm, o, name, "int", |k| matches!(k, PropKind::Int), what)?;
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Int(i) => Ok(*i),
        other => Err(bad(what, format!("{name} holds {}, not an int", other.kind_name()))),
    }
}

fn scalar_name(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<String, VmError> {
    let p = scalar_prop(vm, o, name, "name", |k| matches!(k, PropKind::Name), what)?;
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Name(n) => Ok(vm.space.names.text(*n).into_owned()),
        other => Err(bad(what, format!("{name} holds {}, not a name", other.kind_name()))),
    }
}

fn scalar_struct_array(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Vec<Value>, VmError> {
    let p = scalar_prop(
        vm,
        o,
        name,
        "struct array",
        |k| matches!(k, PropKind::Array(inner) if matches!(inner.as_ref(), PropKind::Struct(_))),
        what,
    )?;
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Array(items) => Ok((**items).clone()),
        other => Err(bad(what, format!("{name} holds {}, not an array", other.kind_name()))),
    }
}

fn struct_object_field(vm: &Vm, v: &Value, name: &str, what: &str) -> Result<Option<ObjRef>, VmError> {
    match struct_field(vm, v, name, what)? {
        (Value::Object(r), PropKind::Object { .. }) => Ok(*r),
        (other, kind) => Err(bad(what, format!("{name} holds {} (declared {kind:?}), not an object", other.kind_name()))),
    }
}

fn scalar_bool(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<bool, VmError> {
    let p = scalar_prop(vm, o, name, "bool", |k| matches!(k, PropKind::Bool), what)?;
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Bool(b) => Ok(*b),
        other => Err(bad(what, format!("{name} holds {}, not a bool", other.kind_name()))),
    }
}

fn scalar_byte(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(u8, Option<ow_object::ids::EnumId>), VmError> {
    let p = scalar_prop(vm, o, name, "byte", |k| matches!(k, PropKind::Byte { .. }), what)?;
    let enum_id = match vm.space.classes.decl(p) {
        Some(d) => match d.kind {
            PropKind::Byte { enum_ } => enum_,
            _ => None,
        },
        None => None,
    };
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Byte(b) => Ok((*b, enum_id)),
        other => Err(bad(what, format!("{name} holds {}, not a byte", other.kind_name()))),
    }
}

fn scalar_float(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<f32, VmError> {
    let p = scalar_prop(vm, o, name, "float", |k| matches!(k, PropKind::Float | PropKind::FloatAttribute), what)?;
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Float(f) => finite(what, name, *f),
        other => Err(bad(what, format!("{name} holds {}, not a float", other.kind_name()))),
    }
}

fn scalar_object(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<ObjRef>, VmError> {
    let p = scalar_prop(vm, o, name, "object", |k| matches!(k, PropKind::Object { .. }), what)?;
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Object(r) => Ok(*r),
        other => Err(bad(what, format!("{name} holds {}, not an object", other.kind_name()))),
    }
}

fn scalar_struct(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, Value), VmError> {
    let p = scalar_prop(vm, o, name, "struct", |k| matches!(k, PropKind::Struct(_)), what)?;
    Ok((p, vm.space.read(o, PropAddr::scalar(p))?.clone()))
}

fn struct_field<'a>(vm: &Vm, v: &'a Value, name: &str, what: &str) -> Result<(&'a Value, PropKind), VmError> {
    let s = v.as_struct().ok_or_else(|| bad(what, format!("holder of {name} is not a struct")))?;
    let layout = vm
        .space
        .classes
        .struct_layout(s.ty)
        .ok_or_else(|| bad(what, format!("struct for {name} has no layout")))?;
    let id = vm.space.names.find(name).ok_or_else(|| bad(what, format!("struct declares no {name}")))?;
    let (idx, decl) = layout.field(id).ok_or_else(|| bad(what, format!("struct declares no {name}")))?;
    if decl.array_dim != 1 {
        return Err(bad(what, format!("{name} has array_dim {}, not 1", decl.array_dim)));
    }
    let fv = s
        .fields
        .get(idx as usize)
        .ok_or_else(|| bad(what, format!("{name} field index {idx} out of range")))?;
    Ok((fv, decl.kind.clone()))
}

fn read_vector_value(vm: &Vm, v: &Value, label: &str, what: &str) -> Result<[f32; 3], VmError> {
    let mut out = [0.0f32; 3];
    for (slot, axis) in out.iter_mut().zip(["X", "Y", "Z"]) {
        match struct_field(vm, v, axis, what)? {
            (Value::Float(f), PropKind::Float) => *slot = finite(what, &format!("{label}.{axis}"), *f)?,
            (other, kind) => {
                return Err(bad(
                    what,
                    format!("{label}.{axis} holds {} (declared {kind:?}), not a float", other.kind_name()),
                ));
            }
        }
    }
    Ok(out)
}

fn read_vector_prop(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<[f32; 3], VmError> {
    let (_, v) = scalar_struct(vm, o, name, what)?;
    read_vector_value(vm, &v, name, what)
}

fn read_rotator_prop(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<[i32; 3], VmError> {
    let (_, v) = scalar_struct(vm, o, name, what)?;
    let mut out = [0i32; 3];
    for (slot, axis) in out.iter_mut().zip(["Pitch", "Yaw", "Roll"]) {
        match struct_field(vm, &v, axis, what)? {
            (Value::Int(i), PropKind::Int) => *slot = *i,
            (other, kind) => {
                return Err(bad(
                    what,
                    format!("{name}.{axis} holds {} (declared {kind:?}), not an int", other.kind_name()),
                ));
            }
        }
    }
    Ok(out)
}

/// Rotates local vector `v` by UE3 `FRotator` `[Pitch, Yaw, Roll]` (65536 units = 360 deg), matching
/// `ow_vm::natives_core`'s `GetAxes` convention (X forward, Y right, Z up).
pub fn rotate_by_rotator(v: [f32; 3], rot: [i32; 3], what: &str) -> Result<[f32; 3], VmError> {
    let k = std::f64::consts::PI / 32768.0;
    let pitch = f64::from(rot[0]) * k;
    let yaw = f64::from(rot[1]) * k;
    let roll = f64::from(rot[2]) * k;
    let (cp, sp) = (cos_f64(pitch), sin_f64(pitch));
    let (cy, sy) = (cos_f64(yaw), sin_f64(yaw));
    let (cr, sr) = (cos_f64(roll), sin_f64(roll));
    let x_axis = [cp * cy, cp * sy, sp];
    let y_axis = [sr * sp * cy - cr * sy, sr * sp * sy + cr * cy, -sr * cp];
    let z_axis = [-(cr * sp * cy + sr * sy), cy * sr - cr * sp * sy, cr * cp];
    let (vx, vy, vz) = (f64::from(v[0]), f64::from(v[1]), f64::from(v[2]));
    let rx = (vx * x_axis[0] + vy * y_axis[0] + vz * z_axis[0]) as f32;
    let ry = (vx * x_axis[1] + vy * y_axis[1] + vz * z_axis[1]) as f32;
    let rz = (vx * x_axis[2] + vy * y_axis[2] + vz * z_axis[2]) as f32;
    Ok([
        finite(what, "rotated.X", rx)?,
        finite(what, "rotated.Y", ry)?,
        finite(what, "rotated.Z", rz)?,
    ])
}

fn enum_value_by_name(vm: &Vm, enum_id: ow_object::ids::EnumId, entry: &str, what: &str) -> Result<u8, VmError> {
    let id = vm
        .space
        .names
        .find(entry)
        .ok_or_else(|| bad(what, format!("enum entry {entry} is not interned")))?;
    let idx = vm
        .space
        .classes
        .enum_layout(enum_id)
        .and_then(|l| l.index_of(id))
        .ok_or_else(|| bad(what, format!("enum has no entry {entry}")))?;
    u8::try_from(idx).map_err(|_| bad(what, format!("enum entry {entry} index {idx} overflows u8")))
}

// --- 1. Pawn.IsAliveAndWell -----------------------------------------------------------------------------------------

/// `Pawn.IsAliveAndWell()` across `Engine.Pawn` and its subclasses (`#839` section 3.1,
/// `NATIVE_PHASELOCK_TARGET_AND_ACTOR_TRACE_GAPS.md` section 2.1): `!bDeleteMe && !bIsInjured && !bIsDead`, ignoring
/// `HealthPool`. Zero writes, loads, or draws.
pub fn is_alive_and_well(vm: &Vm, pawn: ObjRef) -> Result<bool, VmError> {
    resident(vm, pawn)?;
    if !is_a(vm, pawn, PAWN)? {
        return Err(NotYet::not_ported(UNSUPPORTED_ALIVE_CLASS, RECORD_GAPS).into());
    }
    let delete_me = scalar_bool(vm, pawn, "bDeleteMe", WHAT_ALIVE)?;
    let injured = scalar_bool(vm, pawn, "bIsInjured", WHAT_ALIVE)?;
    let dead = scalar_bool(vm, pawn, "bIsDead", WHAT_ALIVE)?;
    Ok(!delete_me && !injured && !dead)
}

// --- 2. ITargetable queries -----------------------------------------------------------------------------------------

fn cloak_prop(vm: &Vm, o: ObjRef, name: &str, want: &str, fits: fn(&PropKind) -> bool) -> Result<PropId, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let Some(p) = vm.space.prop(class, name) else {
        return Err(NotYet::not_ported(CLOAK_MISSING_FIELD, RECORD_GAPS).into());
    };
    require_not_skipped(vm, o, p, name, WHAT_TARGETABLE)?;
    match vm.space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && fits(&d.kind) => Ok(p),
        other => Err(bad(WHAT_TARGETABLE, format!("{name} is declared as {other:?}, not a scalar {want}"))),
    }
}

fn cloak_scalar_bool(vm: &Vm, o: ObjRef, name: &str) -> Result<bool, VmError> {
    let p = cloak_prop(vm, o, name, "bool", |k| matches!(k, PropKind::Bool))?;
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Bool(b) => Ok(*b),
        other => Err(bad(WHAT_TARGETABLE, format!("{name} holds {}, not a bool", other.kind_name()))),
    }
}

fn cloak_scalar_byte(vm: &Vm, o: ObjRef, name: &str) -> Result<(u8, Option<ow_object::ids::EnumId>), VmError> {
    let p = cloak_prop(vm, o, name, "byte", |k| matches!(k, PropKind::Byte { .. }))?;
    let enum_id = match vm.space.classes.decl(p) {
        Some(d) => match d.kind {
            PropKind::Byte { enum_ } => enum_,
            _ => None,
        },
        None => None,
    };
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Byte(b) => Ok((*b, enum_id)),
        other => Err(bad(WHAT_TARGETABLE, format!("{name} holds {}, not a byte", other.kind_name()))),
    }
}

fn cloak_scalar_object(vm: &Vm, o: ObjRef, name: &str) -> Result<Option<ObjRef>, VmError> {
    let p = cloak_prop(vm, o, name, "object", |k| matches!(k, PropKind::Object { .. }))?;
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Object(r) => Ok(*r),
        other => Err(bad(WHAT_TARGETABLE, format!("{name} holds {}, not an object", other.kind_name()))),
    }
}

/// Evaluates `DrivenVehicle` auto-aim virtuals across all 9 `Vehicle` classes
/// (`NATIVE_PHASELOCK_TARGET_AND_ACTOR_TRACE_GAPS.md` section 2.3, **UNVERIFIED**).
fn driven_vehicle_auto_aim(vm: &Vm, vehicle: ObjRef, is_ai: bool) -> Result<bool, VmError> {
    resident(vm, vehicle)?;
    require_non_standin_chain(vm, vehicle, DRIVEN_VEHICLE_AUTO_AIM)?;
    if !is_a(vm, vehicle, VEHICLE)? {
        return Err(NotYet::not_ported(DRIVEN_VEHICLE_AUTO_AIM, RECORD_GAPS).into());
    }
    if is_ai {
        // Virtual B (AI passenger health-bar / auto-aim check).
        if is_a(vm, vehicle, WILLOW_WEAPON_PAWN)? {
            if scalar_object(vm, vehicle, "Driver", WHAT_AUTO_AIM)?.is_none() {
                return Ok(false);
            }
            let Some(my_vehicle) = scalar_object(vm, vehicle, "MyVehicle", WHAT_AUTO_AIM)? else {
                return Ok(false);
            };
            resident(vm, my_vehicle)?;
            require_non_standin_chain(vm, my_vehicle, DRIVEN_VEHICLE_AUTO_AIM)?;
            let Some(vehicle_def) = scalar_object(vm, my_vehicle, "VehicleDef", WHAT_AUTO_AIM)? else {
                return Ok(false);
            };
            resident(vm, vehicle_def)?;
            require_non_standin_chain(vm, vehicle_def, DRIVEN_VEHICLE_AUTO_AIM)?;
            let seats = scalar_struct_array(vm, my_vehicle, "Seats", WHAT_AUTO_AIM)?;
            let mut seat_idx: Option<usize> = None;
            for (idx, seat) in seats.iter().enumerate() {
                if struct_object_field(vm, seat, "SeatPawn", WHAT_AUTO_AIM)? == Some(vehicle) {
                    seat_idx = Some(idx);
                    break;
                }
            }
            let Some(i) = seat_idx else {
                return Ok(false);
            };
            let def_seats = scalar_struct_array(vm, vehicle_def, "Seats", WHAT_AUTO_AIM)?;
            let Some(def_seat) = def_seats.get(i) else {
                return Ok(false);
            };
            let Some(seat_def) = struct_object_field(vm, def_seat, "SeatDefinition", WHAT_AUTO_AIM)? else {
                return Ok(false);
            };
            resident(vm, seat_def)?;
            require_non_standin_chain(vm, seat_def, DRIVEN_VEHICLE_AUTO_AIM)?;
            return scalar_bool(vm, seat_def, "DisplayHealthBarForPassenger", WHAT_AUTO_AIM);
        }
        if is_a(vm, vehicle, WILLOW_VEHICLE)? {
            if scalar_object(vm, vehicle, "Driver", WHAT_AUTO_AIM)?.is_none() {
                return Ok(false);
            }
            let Some(vehicle_def) = scalar_object(vm, vehicle, "VehicleDef", WHAT_AUTO_AIM)? else {
                return Ok(false);
            };
            resident(vm, vehicle_def)?;
            require_non_standin_chain(vm, vehicle_def, DRIVEN_VEHICLE_AUTO_AIM)?;
            let def_seats = scalar_struct_array(vm, vehicle_def, "Seats", WHAT_AUTO_AIM)?;
            let Some(first_seat) = def_seats.first() else {
                return Ok(false);
            };
            let Some(seat_def) = struct_object_field(vm, first_seat, "SeatDefinition", WHAT_AUTO_AIM)? else {
                return Ok(false);
            };
            resident(vm, seat_def)?;
            require_non_standin_chain(vm, seat_def, DRIVEN_VEHICLE_AUTO_AIM)?;
            return scalar_bool(vm, seat_def, "DisplayHealthBarForPassenger", WHAT_AUTO_AIM);
        }
        // `Vehicle`, `SVehicle`, and `WillowVehicleBase`: shared constant-false stub.
        return Ok(false);
    }

    // Virtual A (non-AI pawn attached-rider check).
    if is_a(vm, vehicle, WILLOW_WEAPON_PAWN)? {
        if !scalar_bool(vm, vehicle, "SeatIndexReceived", WHAT_AUTO_AIM)? {
            return Ok(false);
        }
        let Some(my_vehicle) = scalar_object(vm, vehicle, "MyVehicle", WHAT_AUTO_AIM)? else {
            return Ok(false);
        };
        resident(vm, my_vehicle)?;
        require_non_standin_chain(vm, my_vehicle, DRIVEN_VEHICLE_AUTO_AIM)?;
        let Some(vehicle_def) = scalar_object(vm, my_vehicle, "VehicleDef", WHAT_AUTO_AIM)? else {
            return Ok(false);
        };
        resident(vm, vehicle_def)?;
        require_non_standin_chain(vm, vehicle_def, DRIVEN_VEHICLE_AUTO_AIM)?;
        let idx = scalar_int(vm, vehicle, "MySeatIndex", WHAT_AUTO_AIM)?;
        let Ok(i) = usize::try_from(idx) else {
            return Ok(false);
        };
        let def_seats = scalar_struct_array(vm, vehicle_def, "Seats", WHAT_AUTO_AIM)?;
        let Some(def_seat) = def_seats.get(i) else {
            return Ok(false);
        };
        let Some(seat_def) = struct_object_field(vm, def_seat, "SeatDefinition", WHAT_AUTO_AIM)? else {
            return Ok(false);
        };
        resident(vm, seat_def)?;
        require_non_standin_chain(vm, seat_def, DRIVEN_VEHICLE_AUTO_AIM)?;
        return scalar_bool(vm, seat_def, "IsAttachedRiderSeat", WHAT_AUTO_AIM);
    }
    // All other 8 vehicle classes (`Vehicle`, `SVehicle`, `WillowVehicleBase`, `WillowVehicle` and subclasses).
    Ok(false)
}

/// `ITargetable.IsAutoAimTarget()` (`#839` section 3.2, `NATIVE_PHASELOCK_TARGET_AND_ACTOR_TRACE_GAPS.md` sections
/// 2.2–2.3, **UNVERIFIED**). Checks `bHidden` (on `WillowAIPawn`) and `bAutoAimTarget` before reading `DrivenVehicle`,
/// then runs the exact `Vehicle` virtuals. Zero writes, loads, or draws.
pub fn is_auto_aim_target(vm: &Vm, target: ObjRef) -> Result<bool, VmError> {
    resident(vm, target)?;
    if is_a(vm, target, WILLOW_PROJECTILE)? {
        return scalar_bool(vm, target, "bAutoAimTarget", WHAT_AUTO_AIM);
    }
    if is_a(vm, target, WILLOW_INTERACTIVE_OBJECT)? {
        return Ok(true);
    }
    if !is_a(vm, target, PAWN)? {
        return Err(NotYet::not_ported(UNSUPPORTED_TARGET_CLASS, RECORD_GAPS).into());
    }
    if is_a(vm, target, WILLOW_VEHICLE)? {
        return Err(NotYet::not_ported(WILLOW_VEHICLE_AUTO_AIM_VISIBILITY, RECORD_GAPS).into());
    }
    let is_ai = is_a(vm, target, WILLOW_AI_PAWN)?;
    if is_ai && scalar_bool(vm, target, "bHidden", WHAT_AUTO_AIM)? {
        return Ok(false);
    }
    if !scalar_bool(vm, target, "bAutoAimTarget", WHAT_AUTO_AIM)? {
        return Ok(false);
    }
    if let Some(vehicle) = scalar_object(vm, target, "DrivenVehicle", WHAT_AUTO_AIM)? {
        return driven_vehicle_auto_aim(vm, vehicle, is_ai);
    }
    Ok(true)
}

fn is_targetable_inner(
    vm: &Vm,
    target: ObjRef,
    ignore_cloak: bool,
    active: &mut Vec<ObjRef>,
    evaluated_false: &mut FixedHashSet<ObjRef>,
) -> Result<bool, VmError> {
    resident(vm, target)?;
    if is_a(vm, target, WILLOW_PROJECTILE)? || is_a(vm, target, WILLOW_INTERACTIVE_OBJECT)? {
        return Ok(true);
    }
    if !is_a(vm, target, PAWN)? {
        return Err(NotYet::not_ported(UNSUPPORTED_TARGET_CLASS, RECORD_GAPS).into());
    }
    if is_a(vm, target, WILLOW_VEHICLE)? {
        let seats = scalar_struct_array(vm, target, "Seats", WHAT_TARGETABLE)?;
        for seat in &seats {
            let Some(seat_pawn) = struct_object_field(vm, seat, "SeatPawn", WHAT_TARGETABLE)? else {
                continue;
            };
            if seat_pawn == target {
                if scalar_object(vm, target, "Driver", WHAT_TARGETABLE)?.is_some() {
                    return Ok(true);
                }
            } else {
                if evaluated_false.contains(&seat_pawn) {
                    continue;
                }
                if active.contains(&seat_pawn) || active.len() >= 256 {
                    return Err(NotYet::not_ported(SEAT_CYCLE, RECORD_GAPS).into());
                }
                active.push(seat_pawn);
                let hit = is_targetable_inner(vm, seat_pawn, ignore_cloak, active, evaluated_false)?;
                active.pop();
                if hit {
                    return Ok(true);
                }
                evaluated_false.insert(seat_pawn);
            }
        }
        return Ok(false);
    }
    if is_a(vm, target, WILLOW_VEHICLE_BASE)? || is_a(vm, target, WILLOW_WEAPON_PAWN)? {
        return Ok(scalar_object(vm, target, "Driver", WHAT_TARGETABLE)?.is_some());
    }
    if is_a(vm, target, WILLOW_AI_PAWN)? {
        if !ignore_cloak {
            let (cloaked, _) = cloak_scalar_byte(vm, target, "bCloaked")?;
            if cloaked != 0
                && let Some(bc) = cloak_scalar_object(vm, target, "BodyClass")?
            {
                let mut cloak_visited: Vec<ObjRef> = vec![bc];
                let mut cur = bc;
                loop {
                    resident(vm, cur)?;
                    let use_parent = cloak_scalar_bool(vm, cur, "bCloakUseParentData")?;
                    if use_parent
                        && let Some(next) = cloak_scalar_object(vm, cur, "AnimationParentBody")?
                    {
                        if cloak_visited.contains(&next) || cloak_visited.len() >= 256 {
                            return Err(NotYet::not_ported(CLOAK_PARENT_CYCLE, RECORD_GAPS).into());
                        }
                        cloak_visited.push(next);
                        cur = next;
                        continue;
                    }
                    break;
                }
                let (style, enum_id) = cloak_scalar_byte(vm, cur, "CloakStyle")?;
                let enum_id = enum_id.ok_or_else(|| bad(WHAT_TARGETABLE, "CloakStyle is not declared as an enum byte"))?;
                let visible_hud = enum_value_by_name(vm, enum_id, "CLOAKSTYLE_VisibleHUD", WHAT_TARGETABLE)?;
                if style != visible_hud {
                    return Ok(false);
                }
            }
        }
        let delete_me = scalar_bool(vm, target, "bDeleteMe", WHAT_TARGETABLE)?;
        let dead = scalar_bool(vm, target, "bIsDead", WHAT_TARGETABLE)?;
        return Ok(!delete_me && !dead);
    }
    let delete_me = scalar_bool(vm, target, "bDeleteMe", WHAT_TARGETABLE)?;
    let dead = scalar_bool(vm, target, "bIsDead", WHAT_TARGETABLE)?;
    if !delete_me && !dead {
        return Ok(true);
    }
    if !scalar_bool(vm, target, "bIsInjured", WHAT_TARGETABLE)? {
        return Ok(false);
    }
    if is_a(vm, target, WILLOW_PAWN)? {
        let (state, enum_id) = scalar_byte(vm, target, "InjuredDeadState", WHAT_TARGETABLE)?;
        let none_val = match enum_id {
            Some(e) => enum_value_by_name(vm, e, "INJUREDDEAD_None", WHAT_TARGETABLE)?,
            None => INJUREDDEAD_NONE,
        };
        return Ok(state == none_val);
    }
    Ok(true)
}

/// `ITargetable.IsTargetable(bIgnoreCloak)` (`#839` section 3.2 & section 5.2,
/// `NATIVE_PHASELOCK_TARGET_AND_ACTOR_TRACE_GAPS.md` sections 2.2 & 2.4, **UNVERIFIED**). Zero writes, loads, or draws.
pub fn is_targetable(vm: &Vm, target: ObjRef, ignore_cloak: bool) -> Result<bool, VmError> {
    let mut active = vec![target];
    let mut evaluated_false = FixedHashSet::default();
    is_targetable_inner(vm, target, ignore_cloak, &mut active, &mut evaluated_false)
}

/// Checks whether a mesh component's `SkeletalMesh` is definitely `None` (so `GetSocketWorldLocationAndRotation`
/// returns `false` immediately per section 2.5). Returns `Ok(true)` if `SkeletalMesh` is declared and `None`;
/// `Ok(false)` if `SkeletalMesh` is non-None or undeclared on the mesh class.
fn mesh_has_no_skeletal_mesh(vm: &Vm, mesh: ObjRef, what: &str) -> Result<bool, VmError> {
    resident(vm, mesh)?;
    let mesh_class = vm.space.heap.get(mesh)?.class;
    if vm.space.prop(mesh_class, "SkeletalMesh").is_none() {
        return Ok(false);
    }
    Ok(scalar_object(vm, mesh, "SkeletalMesh", what)?.is_none())
}

fn is_non_empty_socket_name(name: &str) -> bool {
    !name.is_empty() && !name.eq_ignore_ascii_case("None")
}

/// `WillowInteractiveObject` target location shared by `AutoAimCenter`, `GetTargetableLocation`, and `LosAimPoint`
/// (`NATIVE_PHASELOCK_TARGET_AND_ACTOR_TRACE_GAPS.md` section 2.2, **UNVERIFIED**).
fn interactive_target_location(vm: &Vm, target: ObjRef, what: &str) -> Result<[f32; 3], VmError> {
    let location = read_vector_prop(vm, target, "Location", what)?;
    let Some(def) = scalar_object(vm, target, "InteractiveObjectDefinition", what)? else {
        return Ok(location);
    };
    resident(vm, def)?;
    let socket = scalar_name(vm, def, "TargetableSocket", what)?;
    if is_non_empty_socket_name(&socket)
        && let Some(mesh) = scalar_object(vm, target, "ObjectMesh", what)?
        && !mesh_has_no_skeletal_mesh(vm, mesh, what)?
        && !socket_fallback_enabled(vm)
    {
        return Err(NotYet::not_ported(SOCKET_LOOKUP_UNPORTED, RECORD_GAPS).into());
    }
    let offset = read_vector_prop(vm, def, "TargetableOffset", what)?;
    if offset == [0.0, 0.0, 0.0] {
        return Ok(location);
    }
    let rotation = read_rotator_prop(vm, target, "Rotation", what)?;
    let rotated = rotate_by_rotator(offset, rotation, what)?;
    Ok([
        finite(what, "center.X", location[0] + rotated[0])?,
        finite(what, "center.Y", location[1] + rotated[1])?,
        finite(what, "center.Z", location[2] + rotated[2])?,
    ])
}

/// `ITargetable` auto-aim center (`#839` section 3.2, `NATIVE_PHASELOCK_TARGET_AND_ACTOR_TRACE_GAPS.md` section 2.2,
/// **UNVERIFIED**). Zero writes, loads, or draws.
pub fn auto_aim_center(vm: &Vm, target: ObjRef) -> Result<[f32; 3], VmError> {
    resident(vm, target)?;
    if is_a(vm, target, WILLOW_PROJECTILE)? {
        return read_vector_prop(vm, target, "Location", WHAT_CENTER);
    }
    if is_a(vm, target, WILLOW_INTERACTIVE_OBJECT)? {
        return interactive_target_location(vm, target, WHAT_CENTER);
    }
    if !is_a(vm, target, PAWN)? {
        return Err(NotYet::not_ported(UNSUPPORTED_TARGET_CLASS, RECORD_GAPS).into());
    }
    let location = read_vector_prop(vm, target, "Location", WHAT_CENTER)?;
    if is_a(vm, target, WILLOW_AI_PAWN)? && scalar_bool(vm, target, "bOverrideAutoAimOrigin", WHAT_CENTER)? {
        let offset = read_vector_prop(vm, target, "AutoAimOriginOverride", WHAT_CENTER)?;
        let rotation = read_rotator_prop(vm, target, "Rotation", WHAT_CENTER)?;
        let rotated = rotate_by_rotator(offset, rotation, WHAT_CENTER)?;
        return Ok([
            finite(WHAT_CENTER, "center.X", location[0] + rotated[0])?,
            finite(WHAT_CENTER, "center.Y", location[1] + rotated[1])?,
            finite(WHAT_CENTER, "center.Z", location[2] + rotated[2])?,
        ]);
    }
    if let Some(mesh) = scalar_object(vm, target, "Mesh", WHAT_CENTER)? {
        resident(vm, mesh)?;
        let (_, bounds) = scalar_struct(vm, mesh, "Bounds", WHAT_CENTER)?;
        let (origin, kind) = struct_field(vm, &bounds, "Origin", WHAT_CENTER)?;
        if !matches!(kind, PropKind::Struct(_)) {
            return Err(bad(WHAT_CENTER, format!("Bounds.Origin is declared as {kind:?}, not a struct")));
        }
        return read_vector_value(vm, origin, "Bounds.Origin", WHAT_CENTER);
    }
    Ok(location)
}

fn read_mesh_sphere_radius(vm: &Vm, mesh: ObjRef, what: &str) -> Result<f32, VmError> {
    resident(vm, mesh)?;
    let (_, bounds) = scalar_struct(vm, mesh, "Bounds", what)?;
    match struct_field(vm, &bounds, "SphereRadius", what)? {
        (Value::Float(r), PropKind::Float) => finite(what, "Bounds.SphereRadius", *r),
        (other, kind) => Err(bad(
            what,
            format!("Bounds.SphereRadius holds {} (declared {kind:?}), not a float", other.kind_name()),
        )),
    }
}

/// `ITargetable` auto-aim target radius (`#839` section 3.2, `NATIVE_PHASELOCK_TARGET_AND_ACTOR_TRACE_GAPS.md`
/// section 2.2, **UNVERIFIED**). Zero writes, loads, or draws.
pub fn auto_aim_radius(vm: &Vm, target: ObjRef) -> Result<f32, VmError> {
    resident(vm, target)?;
    if is_a(vm, target, WILLOW_PROJECTILE)? {
        if let Some(mesh) = scalar_object(vm, target, "MyMeshClone", WHAT_RADIUS)? {
            return read_mesh_sphere_radius(vm, mesh, WHAT_RADIUS);
        }
        return Ok(0.0);
    }
    if is_a(vm, target, WILLOW_INTERACTIVE_OBJECT)? {
        if socket_fallback_enabled(vm) {
            if let Some(mesh) = scalar_object(vm, target, "ObjectMesh", WHAT_RADIUS)? {
                return read_mesh_sphere_radius(vm, mesh, WHAT_RADIUS);
            }
            return Ok(0.0);
        }
        return Err(NotYet::not_ported(INTERACTIVE_MULTI_MESH_RADIUS, RECORD_GAPS).into());
    }
    if !is_a(vm, target, PAWN)? {
        return Err(NotYet::not_ported(UNSUPPORTED_TARGET_CLASS, RECORD_GAPS).into());
    }
    if is_a(vm, target, WILLOW_AI_PAWN)? && scalar_bool(vm, target, "bOverrideAutoAimRange", WHAT_RADIUS)? {
        return scalar_float(vm, target, "AutoAimRangeOverride", WHAT_RADIUS);
    }
    if let Some(mesh) = scalar_object(vm, target, "Mesh", WHAT_RADIUS)? {
        return read_mesh_sphere_radius(vm, mesh, WHAT_RADIUS);
    }
    Ok(0.0)
}

/// `ITargetable` LOS aim point (`#839` section 3.2, `NATIVE_PHASELOCK_TARGET_AND_ACTOR_TRACE_GAPS.md` sections 2.2 &
/// 2.5, **UNVERIFIED**). Zero writes, loads, or draws.
pub fn los_aim_point(vm: &Vm, target: ObjRef) -> Result<[f32; 3], VmError> {
    resident(vm, target)?;
    if is_a(vm, target, WILLOW_PROJECTILE)? {
        return read_vector_prop(vm, target, "Location", WHAT_LOS);
    }
    if is_a(vm, target, WILLOW_INTERACTIVE_OBJECT)? {
        return interactive_target_location(vm, target, WHAT_LOS);
    }
    if !is_a(vm, target, PAWN)? {
        return Err(NotYet::not_ported(UNSUPPORTED_TARGET_CLASS, RECORD_GAPS).into());
    }
    if is_a(vm, target, WILLOW_VEHICLE)? {
        let mesh = scalar_object(vm, target, "Mesh", WHAT_LOS)?;
        let vehicle_def = scalar_object(vm, target, "VehicleDef", WHAT_LOS)?;
        if let (Some(mesh_obj), Some(vdef)) = (mesh, vehicle_def) {
            resident(vm, vdef)?;
            let socket = scalar_name(vm, vdef, "TargetableSocket", WHAT_LOS)?;
            if is_non_empty_socket_name(&socket)
                && !mesh_has_no_skeletal_mesh(vm, mesh_obj, WHAT_LOS)?
                && !socket_fallback_enabled(vm)
            {
                return Err(NotYet::not_ported(SOCKET_LOOKUP_UNPORTED, RECORD_GAPS).into());
            }
        }
    } else if is_a(vm, target, WILLOW_PAWN)? {
        let mesh = scalar_object(vm, target, "Mesh", WHAT_LOS)?;
        let body_class = scalar_object(vm, target, "BodyClass", WHAT_LOS)?;
        if let Some(mesh_obj) = mesh
            && body_class.is_some()
            && !mesh_has_no_skeletal_mesh(vm, mesh_obj, WHAT_LOS)?
            && !socket_fallback_enabled(vm)
        {
            return Err(NotYet::not_ported(LOS_SOCKET_LOOKUP, RECORD_GAPS).into());
        }
    }
    let location = read_vector_prop(vm, target, "Location", WHAT_LOS)?;
    let eye = scalar_float(vm, target, "BaseEyeHeight", WHAT_LOS)?;
    Ok([location[0], location[1], finite(WHAT_LOS, "Location.Z + BaseEyeHeight", location[2] + eye)?])
}

// --- 3. Headless Off harness inputs (hub ruling 2 of 2026-12-04-17) -------------------------------------------------

/// Populates `mesh.Bounds.Origin` / `mesh.Bounds.SphereRadius` and attaches `mesh` to `pawn.Mesh` as an explicit
/// logged Off harness input for Phaselock targeting (hub ruling 2 of `2026-12-04-17`, review r1 of #842, finding 6).
/// Requires [`HeadlessTargetBoundsHarness`], `ParityMode::Off`, `pawn.Mesh == None`, an unattached `mesh`, and strict
/// scalar (`array_dim == 1`) nested `Bounds` / `Origin` / `SphereRadius` / `X` / `Y` / `Z` declarations.
pub fn set_headless_mesh_bounds(
    vm: &mut Vm,
    pawn: ObjRef,
    mesh: ObjRef,
    origin: [f32; 3],
    sphere_radius: f32,
) -> Result<(), VmError> {
    const WHAT: &str = "set_headless_mesh_bounds";
    if vm.parity != ParityMode::Off || vm.service::<HeadlessTargetBoundsHarness>().is_none() {
        return Err(bad(WHAT, "requires ParityMode::Off with HeadlessTargetBoundsHarness enabled"));
    }
    resident(vm, pawn)?;
    if !is_a(vm, pawn, PAWN)? {
        return Err(bad(WHAT, "target is not a Pawn"));
    }
    let mesh_prop = scalar_prop(vm, pawn, "Mesh", "object", |k| matches!(k, PropKind::Object { .. }), WHAT)?;
    if scalar_object(vm, pawn, "Mesh", WHAT)?.is_some() {
        return Err(bad(WHAT, "hub ruling 2 restricts headless mesh bounds setup to pawns with Mesh == None"));
    }
    resident(vm, mesh)?;
    let mesh_class = vm.space.heap.get(mesh)?.class;
    if vm.space.prop(mesh_class, "bAttached").is_some() && scalar_bool(vm, mesh, "bAttached", WHAT)? {
        return Err(bad(WHAT, "cannot overwrite Bounds on an already-attached mesh"));
    }
    if vm.space.prop(mesh_class, "Owner").is_some() && scalar_object(vm, mesh, "Owner", WHAT)?.is_some() {
        return Err(bad(WHAT, "cannot overwrite Bounds on an already-owned mesh"));
    }
    for (axis, v) in ["X", "Y", "Z"].into_iter().zip(origin) {
        finite(WHAT, axis, v)?;
    }
    finite(WHAT, "SphereRadius", sphere_radius)?;
    let (bounds_prop, mut bounds) = scalar_struct(vm, mesh, "Bounds", WHAT)?;
    {
        let s = bounds.struct_mut().ok_or_else(|| bad(WHAT, "Bounds is not a struct"))?;
        let layout = vm.space.classes.struct_layout(s.ty).ok_or_else(|| bad(WHAT, "Bounds has no layout"))?;
        let origin_id = vm.space.names.find("Origin").ok_or_else(|| bad(WHAT, "Bounds declares no Origin"))?;
        let radius_id = vm.space.names.find("SphereRadius").ok_or_else(|| bad(WHAT, "Bounds declares no SphereRadius"))?;
        let (o_idx, o_decl) = layout.field(origin_id).ok_or_else(|| bad(WHAT, "Bounds declares no Origin"))?;
        if o_decl.array_dim != 1 || !matches!(o_decl.kind, PropKind::Struct(_)) {
            return Err(bad(WHAT, format!("Bounds.Origin is declared as {:?}[{}], not a scalar struct", o_decl.kind, o_decl.array_dim)));
        }
        let (r_idx, r_decl) = layout.field(radius_id).ok_or_else(|| bad(WHAT, "Bounds declares no SphereRadius"))?;
        if r_decl.array_dim != 1 || !matches!(r_decl.kind, PropKind::Float) {
            return Err(bad(WHAT, format!("Bounds.SphereRadius is declared as {:?}[{}], not a scalar float", r_decl.kind, r_decl.array_dim)));
        }
        let r_slot = r_idx as usize;
        if !matches!(s.fields.get(r_slot), Some(Value::Float(_))) {
            return Err(bad(WHAT, "Bounds.SphereRadius slot is missing or not a float"));
        }
        {
            let ov = s
                .fields
                .get_mut(o_idx as usize)
                .and_then(|v| v.struct_mut())
                .ok_or_else(|| bad(WHAT, "Bounds.Origin is not a struct"))?;
            let ol = vm.space.classes.struct_layout(ov.ty).ok_or_else(|| bad(WHAT, "Bounds.Origin has no layout"))?;
            let mut axis_slots = [0usize; 3];
            for (slot_out, axis) in axis_slots.iter_mut().zip(["X", "Y", "Z"]) {
                let id = vm.space.names.find(axis).ok_or_else(|| bad(WHAT, format!("Origin declares no {axis}")))?;
                let (i, d) = ol.field(id).ok_or_else(|| bad(WHAT, format!("Origin declares no {axis}")))?;
                if d.array_dim != 1 || !matches!(d.kind, PropKind::Float) {
                    return Err(bad(WHAT, format!("Origin.{axis} is declared as {:?}[{}], not a scalar float", d.kind, d.array_dim)));
                }
                let idx = i as usize;
                if !matches!(ov.fields.get(idx), Some(Value::Float(_))) {
                    return Err(bad(WHAT, format!("Origin.{axis} slot is missing or not a float")));
                }
                *slot_out = idx;
            }
            for (idx, val) in axis_slots.into_iter().zip(origin) {
                ov.fields[idx] = Value::Float(val);
            }
        }
        s.fields[r_slot] = Value::Float(sphere_radius);
    }
    vm.space
        .heap
        .check_write_in(&vm.space.classes, mesh, PropAddr::scalar(bounds_prop), &[], &bounds)
        .map_err(|e| bad(WHAT, e.to_string()))?;
    vm.space
        .heap
        .check_write_in(&vm.space.classes, pawn, PropAddr::scalar(mesh_prop), &[], &Value::Object(Some(mesh)))
        .map_err(|e| bad(WHAT, e.to_string()))?;
    vm.space.write(mesh, PropAddr::scalar(bounds_prop), bounds)?;
    vm.space.write(pawn, PropAddr::scalar(mesh_prop), Value::Object(Some(mesh)))?;
    vm.log.push(format!(
        "harness input: Mesh.Bounds set to Origin=({}, {}, {}) SphereRadius={} (hub ruling 2026-12-04-17; UNVERIFIED)",
        origin[0], origin[1], origin[2], sphere_radius
    ));
    Ok(())
}

/// Populates `ai_pawn.bOverrideAutoAimRange = true` and `ai_pawn.AutoAimRangeOverride = range` as an explicit logged
/// Off harness input (hub ruling 2 of `2026-12-04-17`, review r1 of #842, finding 6). Requires
/// [`HeadlessTargetBoundsHarness`], `ParityMode::Off`, and `ai_pawn.Mesh == None`.
pub fn set_headless_auto_aim_range_override(vm: &mut Vm, ai_pawn: ObjRef, range: f32) -> Result<(), VmError> {
    const WHAT: &str = "set_headless_auto_aim_range_override";
    if vm.parity != ParityMode::Off || vm.service::<HeadlessTargetBoundsHarness>().is_none() {
        return Err(bad(WHAT, "requires ParityMode::Off with HeadlessTargetBoundsHarness enabled"));
    }
    resident(vm, ai_pawn)?;
    if !is_a(vm, ai_pawn, WILLOW_AI_PAWN)? {
        return Err(bad(WHAT, "target is not a WillowAIPawn"));
    }
    if scalar_object(vm, ai_pawn, "Mesh", WHAT)?.is_some() {
        return Err(bad(WHAT, "hub ruling 2 restricts headless range override to pawns with Mesh == None"));
    }
    finite(WHAT, "AutoAimRangeOverride", range)?;
    let flag_prop = scalar_prop(vm, ai_pawn, "bOverrideAutoAimRange", "bool", |k| matches!(k, PropKind::Bool), WHAT)?;
    let val_prop = scalar_prop(vm, ai_pawn, "AutoAimRangeOverride", "float", |k| matches!(k, PropKind::Float), WHAT)?;
    vm.space
        .heap
        .check_write_in(&vm.space.classes, ai_pawn, PropAddr::scalar(flag_prop), &[], &Value::Bool(true))
        .map_err(|e| bad(WHAT, e.to_string()))?;
    vm.space
        .heap
        .check_write_in(&vm.space.classes, ai_pawn, PropAddr::scalar(val_prop), &[], &Value::Float(range))
        .map_err(|e| bad(WHAT, e.to_string()))?;
    vm.space.write(ai_pawn, PropAddr::scalar(flag_prop), Value::Bool(true))?;
    vm.space.write(ai_pawn, PropAddr::scalar(val_prop), Value::Float(range))?;
    vm.log.push(format!(
        "harness input: WillowAIPawn.AutoAimRangeOverride set to {} (hub ruling 2026-12-04-17; UNVERIFIED)",
        range
    ));
    Ok(())
}

/// Shared strict, load-free Off native body of `Engine.Pawn.IsAliveAndWell` (review r1 of #842, finding 2: single
/// implementation used by both `ow-combat` and `ow-skills::action_skill::special_move`).
pub fn alive_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let pawn = c.this.ok_or_else(|| bad(WHAT_ALIVE, "called without a receiver"))?;
    Ok(Value::Bool(is_alive_and_well(c.vm, pawn)?))
}

/// Binds `Engine.Pawn.IsAliveAndWell` (and any declared subclass keys) in Off to the single strict, load-free
/// [`alive_native`] implementation. Reference binds nothing.
pub fn register(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    bind_fn(vm, BASE_IS_ALIVE_AND_WELL_KEY, alive_native)?;
    for key in SUBCLASS_IS_ALIVE_AND_WELL_KEYS {
        bind_fn(vm, key, alive_native)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "phaselock_target_tests.rs"]
mod tests;
