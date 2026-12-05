//! Owner: lane IMPL-PHASELOCK-TARGETING-AND-HOLDS (decision 2026-12-04-20).
//! `Pawn.IsAliveAndWell` and the five `ITargetable` Phaselock targeting queries in `ParityMode::Off`. AI-assisted
//! (Antigravity / Gemini 4 Neon).
//!
//! **Clean room.** Implemented from `docs/verification/NATIVE_STATUS_EFFECTS_APPLY_AND_PHASELOCK.md` (#839, sections 3
//! and 5.2), `docs/verification/NATIVE_PHASELOCK_TARGETING.md`, `docs/verification/NATIVE_DOWN_TIMERS.md`, and hub
//! ruling 2 of `2026-12-04-17` alone; this lane did not read the executable, `local/analysis/`, Ghidra or REA output.
//! **Every rule is UNVERIFIED in the running game.** `ParityMode::Reference` is unchanged.
//!
//! - **[`is_alive_and_well`]:** shared body across `Pawn`, `GearboxPawn`, `WillowPawn`, `WillowPlayerPawn`, and
//!   `WillowAIPawn`: returns `!bDeleteMe && !bIsInjured && !bIsDead`, ignoring `HealthPool`. Zero writes, loads, or
//!   draws.
//! - **The five `ITargetable` queries called by `WillowAutoAimStrategy`:**
//!   1. [`is_auto_aim_target`]: checks `bAutoAimTarget` (and `!bHidden` on `WillowAIPawn`), refusing `NotRead` when
//!      `DrivenVehicle` is non-None (unread vehicle virtual).
//!   2. [`is_targetable`]: on `WillowAIPawn`, when `!bIgnoreCloak`, `BodyClass != None`, and `bCloaked != 0`, walks
//!      `BodyClass` along `AnimationParentBody` while `bCloakUseParentData` is set (cycle-guarded, refusing `NotRead`
//!      on a cycle) and returns `false` if `CloakStyle != CLOAKSTYLE_VisibleHUD`, else `!bDeleteMe && !bIsDead` (no
//!      injured fallback). On `GearboxPawn` / `WillowPawn` / `WillowPlayerPawn`: `!bDeleteMe && !bIsDead`, else
//!      `bIsInjured` (and `InjuredDeadState == INJUREDDEAD_None` on `WillowPawn` / `WillowPlayerPawn`).
//!   3. [`auto_aim_center`]: on `WillowAIPawn` with `bOverrideAutoAimOrigin`, rotates `AutoAimOriginOverride` by
//!      `Actor.Rotation` (UE3 `GetAxes` matrix) and adds `Actor.Location`; otherwise `Mesh.Bounds.Origin` when `Mesh`
//!      is non-None, else `Actor.Location`.
//!   4. [`auto_aim_radius`]: on `WillowAIPawn` with `bOverrideAutoAimRange`, returns `AutoAimRangeOverride`; otherwise
//!      `Mesh.Bounds.SphereRadius` when `Mesh` is non-None, else `0.0`.
//!   5. [`los_aim_point`]: on `Pawn` / `GearboxPawn`, returns `Actor.Location + (0, 0, BaseEyeHeight)`. On
//!      `WillowPawn` / `WillowPlayerPawn` / `WillowAIPawn`, returns `Actor.Location + (0, 0, BaseEyeHeight)` when
//!      either `Mesh` or `BodyClass` is None, and refuses `NotRead` ([`LOS_SOCKET_LOOKUP`]) when both are non-None.
//! - **Headless harness input (hub ruling 2 of `2026-12-04-17`, Off only):** [`HeadlessTargetBoundsHarness`] gates
//!   logged harness helpers [`set_headless_mesh_bounds`] and [`set_headless_auto_aim_range_override`]. It never
//!   bypasses [`LOS_SOCKET_LOOKUP`] when both `Mesh` and `BodyClass` are non-None.

use ow_core::num::{cos_f64, sin_f64};
use ow_core::{NotYet, ParityMode};
use ow_object::ids::{ObjRef, PropAddr, PropId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;

use crate::combat_music::{bad, is_a};
use crate::hit::bind_fn;
use crate::links34_tail::{finite, resident};

/// The record of the rules.
pub const RECORD: &str = "docs/verification/NATIVE_STATUS_EFFECTS_APPLY_AND_PHASELOCK.md (section 3)";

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
pub const LOS_SOCKET_LOOKUP: &str =
    "ITargetable.GetTargetLocation: WillowPawn static socket FName lookup (Mesh and BodyClass non-None)";
pub const CLOAK_PARENT_CYCLE: &str = "ITargetable.IsTargetable: cycle in BodyClass.AnimationParentBody";
pub const CLOAK_MISSING_FIELD: &str = "ITargetable.IsTargetable: missing cloak field on WillowAIPawn or BodyClass";
pub const UNSUPPORTED_TARGET_CLASS: &str = "ITargetable: target class outside Pawn";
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
const WILLOW_PAWN: &str = "WillowGame.WillowPawn";
const WILLOW_AI_PAWN: &str = "WillowGame.WillowAIPawn";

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

fn scalar_prop(vm: &Vm, o: ObjRef, name: &str, want: &str, fits: fn(&PropKind) -> bool, what: &str) -> Result<PropId, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| bad(what, format!("declares no {name}")))?;
    match vm.space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && fits(&d.kind) => Ok(p),
        other => Err(bad(what, format!("{name} is declared as {other:?}, not a scalar {want}"))),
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

/// `Pawn.IsAliveAndWell()` across `Pawn`, `GearboxPawn`, `WillowPawn`, `WillowPlayerPawn`, and `WillowAIPawn`
/// (`#839` section 3.1): `!bDeleteMe && !bIsInjured && !bIsDead`, ignoring `HealthPool`. Zero writes, loads, or draws.
pub fn is_alive_and_well(vm: &Vm, pawn: ObjRef) -> Result<bool, VmError> {
    resident(vm, pawn)?;
    if !is_a(vm, pawn, PAWN)? {
        return Err(NotYet::not_read(UNSUPPORTED_ALIVE_CLASS, RECORD).into());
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
        return Err(NotYet::not_read(CLOAK_MISSING_FIELD, RECORD).into());
    };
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

/// `ITargetable.IsAutoAimTarget()` (`#839` section 3.2, query 1; review r1 of #842, finding 4). Refuses `NotRead`
/// whenever `DrivenVehicle` is non-None BEFORE returning `false` on hidden AI pawn or `!bAutoAimTarget`. Zero writes,
/// loads, or draws.
pub fn is_auto_aim_target(vm: &Vm, target: ObjRef) -> Result<bool, VmError> {
    resident(vm, target)?;
    if !is_a(vm, target, PAWN)? {
        return Err(NotYet::not_read(UNSUPPORTED_TARGET_CLASS, RECORD).into());
    }
    if let Some(vehicle) = scalar_object(vm, target, "DrivenVehicle", WHAT_AUTO_AIM)? {
        resident(vm, vehicle)?;
        return Err(NotYet::not_read(DRIVEN_VEHICLE_AUTO_AIM, RECORD).into());
    }
    if is_a(vm, target, WILLOW_AI_PAWN)? && scalar_bool(vm, target, "bHidden", WHAT_AUTO_AIM)? {
        return Ok(false);
    }
    if !scalar_bool(vm, target, "bAutoAimTarget", WHAT_AUTO_AIM)? {
        return Ok(false);
    }
    Ok(true)
}

/// `ITargetable.IsTargetable(bIgnoreCloak)` (`#839` section 3.2, query 2 & section 5.2; review r1 of #842, finding 5).
/// Skips cloak reads when `ignore_cloak` is true, skips `AnimationParentBody` when `bCloakUseParentData` is false, and
/// returns `NotRead` (`CLOAK_MISSING_FIELD`) when a required cloak field is missing. Zero writes, loads, or draws.
pub fn is_targetable(vm: &Vm, target: ObjRef, ignore_cloak: bool) -> Result<bool, VmError> {
    resident(vm, target)?;
    if !is_a(vm, target, PAWN)? {
        return Err(NotYet::not_read(UNSUPPORTED_TARGET_CLASS, RECORD).into());
    }
    if is_a(vm, target, WILLOW_AI_PAWN)? {
        if !ignore_cloak {
            let (cloaked, _) = cloak_scalar_byte(vm, target, "bCloaked")?;
            if cloaked != 0
                && let Some(bc) = cloak_scalar_object(vm, target, "BodyClass")?
            {
                let mut visited: Vec<ObjRef> = vec![bc];
                let mut cur = bc;
                loop {
                    resident(vm, cur)?;
                    let use_parent = cloak_scalar_bool(vm, cur, "bCloakUseParentData")?;
                    if use_parent
                        && let Some(next) = cloak_scalar_object(vm, cur, "AnimationParentBody")?
                    {
                        if visited.contains(&next) || visited.len() >= 256 {
                            return Err(NotYet::not_read(CLOAK_PARENT_CYCLE, RECORD).into());
                        }
                        visited.push(next);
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

/// `ITargetable` auto-aim center (`#839` section 3.2, query 3). Zero writes, loads, or draws.
pub fn auto_aim_center(vm: &Vm, target: ObjRef) -> Result<[f32; 3], VmError> {
    resident(vm, target)?;
    if !is_a(vm, target, PAWN)? {
        return Err(NotYet::not_read(UNSUPPORTED_TARGET_CLASS, RECORD).into());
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

/// `ITargetable` auto-aim target radius (`#839` section 3.2, query 4). Zero writes, loads, or draws.
pub fn auto_aim_radius(vm: &Vm, target: ObjRef) -> Result<f32, VmError> {
    resident(vm, target)?;
    if !is_a(vm, target, PAWN)? {
        return Err(NotYet::not_read(UNSUPPORTED_TARGET_CLASS, RECORD).into());
    }
    if is_a(vm, target, WILLOW_AI_PAWN)? && scalar_bool(vm, target, "bOverrideAutoAimRange", WHAT_RADIUS)? {
        return scalar_float(vm, target, "AutoAimRangeOverride", WHAT_RADIUS);
    }
    if let Some(mesh) = scalar_object(vm, target, "Mesh", WHAT_RADIUS)? {
        resident(vm, mesh)?;
        let (_, bounds) = scalar_struct(vm, mesh, "Bounds", WHAT_RADIUS)?;
        return match struct_field(vm, &bounds, "SphereRadius", WHAT_RADIUS)? {
            (Value::Float(r), PropKind::Float) => finite(WHAT_RADIUS, "Bounds.SphereRadius", *r),
            (other, kind) => Err(bad(
                WHAT_RADIUS,
                format!("Bounds.SphereRadius holds {} (declared {kind:?}), not a float", other.kind_name()),
            )),
        };
    }
    Ok(0.0)
}

/// `ITargetable` LOS aim point (`#839` section 3.2, query 5). Zero writes, loads, or draws.
pub fn los_aim_point(vm: &Vm, target: ObjRef) -> Result<[f32; 3], VmError> {
    resident(vm, target)?;
    if !is_a(vm, target, PAWN)? {
        return Err(NotYet::not_read(UNSUPPORTED_TARGET_CLASS, RECORD).into());
    }
    if is_a(vm, target, WILLOW_PAWN)? {
        let mesh = scalar_object(vm, target, "Mesh", WHAT_LOS)?;
        let body_class = scalar_object(vm, target, "BodyClass", WHAT_LOS)?;
        if mesh.is_some() && body_class.is_some() {
            return Err(NotYet::not_read(LOS_SOCKET_LOOKUP, RECORD).into());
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
