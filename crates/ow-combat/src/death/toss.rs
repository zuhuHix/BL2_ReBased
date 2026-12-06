//! Owner: lane FIX-POOL-SPAWN-B (decision 2026-11-19-29), extended by lane IMPL-L5-LOOT-TOSS-AND-PICKUP-NATIVES
//! (closing `NATIVE_LOOT_SPAWN.md` open question 3 from `docs/verification/NATIVE_L5_LOOT_TOSS_AND_PICKUP_SPAWN.md`,
//! decision `2026-12-04-32`, section 2) and lane IMPL-STANCE-AND-DEATH-TOSS-GAPS
//! (`docs/verification/NATIVE_STANCE_AND_DEATH_TOSS_GAPS.md`, section 3, decision `2026-12-05-94`). AI-assisted (Claude
//! Code; Antigravity).
//!
//! **Clean room.** Implemented from `NATIVE_LOOT_SPAWN.md`, `NATIVE_L5_LOOT_TOSS_AND_PICKUP_SPAWN.md` (section 2), and
//! `NATIVE_STANCE_AND_DEATH_TOSS_GAPS.md` (section 3) alone; this lane did not read the executable, `local/analysis/`,
//! Ghidra, or REA output. **Every rule is UNVERIFIED in the running game.** `ParityMode::Reference` binds nothing and
//! stays unchanged.
//!
//! - **`WillowPawn.GetItemTossVelocity(optional bool bFixed)`:** obtains forward direction `F` via
//!   `IWorldBody.GetWorldBodyRotation()`:
//!   - `Actor`, `Pawn`, `WillowPawn`, and `WillowAIPawn`: full `Actor.Rotation` (`Pitch` and `Yaw`, ignoring `Roll`);
//!   - `WillowPlayerPawn`: horizontal `(0, Yaw, 0)` where `Yaw` is `Controller.Rotation.Yaw` when `Controller` is
//!     non-`None`, else `RemoteViewYaw * 256` (`F.z == 0`).
//!   - Strict write-free, load-free preflight before any RNG draw. When `bFixed == false`, draws from the shared
//!     loot-pool C-runtime stream (`CrtStream::LootPool`) in exact draw order (3 `rand15()` per rejection try), adds
//!     `dot(Actor.Velocity, F)` and `R * 50`, and caps squared length above `160000.0` (`400.0^2`) to `400.0`.
//! - **`WillowAIPawn.GetClosestTossTarget()`:** walks `ItemTossTargetActors` in ascending index order, skipping `None`,
//!   picking the strictly closest non-`None` actor by squared 3D distance (ties keep earlier index).
//! - **`WillowAIPawn.GetItemTossVelocity(optional bool bFixed)`:** delegates to `WillowPawn.GetItemTossVelocity` when
//!   `GetClosestTossTarget()` returns `None`. Otherwise computes the ballistic launch using `ItemTossSpeed`
//!   (`UNVERIFIED` (fitted)) and gravity `WorldInfo.WorldGravityZ` (else `-500.0`): returns `(0.0, 0.0, 0.0)` when
//!   `(double)t < 0.0001`, else `(nx * horiz_speed, ny * horiz_speed, (dz - 0.5 * g * t * t) / t)` with zero RNG draws
//!   and no 400-speed cap.

use std::rc::Rc;

use ow_core::num::{cos_f64, sin_f64, sqrt_f64};
use ow_core::rand::{CrtStream, Rand15};
use ow_core::{NotYet, ParityMode};
use ow_object::ids::{ObjRef, PropAddr, PropId, StructId};
use ow_object::layout::PropKind;
use ow_object::value::{StructValue, Value};
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;
use ow_world::actors::Actors;

use crate::hit::bind_fn;

/// The three natives' function paths.
pub const PAWN_TOSS: &str = "WillowGame.WillowPawn.GetItemTossVelocity";
pub const AI_PAWN_TOSS: &str = "WillowGame.WillowAIPawn.GetItemTossVelocity";
pub const AI_CLOSEST_TOSS_TARGET: &str = "WillowGame.WillowAIPawn.GetClosestTossTarget";

/// The record the toss follows.
pub const RECORD: &str =
    "docs/verification/NATIVE_LOOT_SPAWN.md (GetItemTossVelocity); docs/verification/NATIVE_L5_LOOT_TOSS_AND_PICKUP_SPAWN.md (section 2)";

/// `WillowPawn`'s toss constants.
pub const FORWARD_SPEED: f32 = 200.0;
pub const RANDOM_SPEED: f32 = 50.0;
pub const UP_SPEED: f32 = 150.0;
pub const MAX_SPEED: f32 = 400.0;
/// Default gravity Z when `WorldInfo` is absent.
pub const DEFAULT_GRAVITY_Z: f32 = -500.0;
/// Flight-time threshold below which `WillowAIPawn.GetItemTossVelocity` returns `(0.0, 0.0, 0.0)`.
pub const MIN_FLIGHT_TIME: f64 = 0.0001;

const WILLOW_PAWN_CLASS: &str = "WillowGame.WillowPawn";
const WILLOW_PLAYER_PAWN_CLASS: &str = "WillowGame.WillowPlayerPawn";
const WILLOW_AI_PAWN_CLASS: &str = "WillowGame.WillowAIPawn";

/// Binds the three toss natives in `ParityMode::Off` only (`ParityMode::Reference` binds nothing).
pub fn register(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    bind_fn(vm, PAWN_TOSS, pawn_toss_native)?;
    bind_fn(vm, AI_PAWN_TOSS, ai_pawn_toss_native)?;
    bind_fn(vm, AI_CLOSEST_TOSS_TARGET, ai_closest_toss_target_native)?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------
// Strict write-free, load-free preflight helpers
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
    let short = vm
        .space
        .classes
        .get_layout(x.class)
        .is_some_and(|l| x.slots.len() < l.slot_count() as usize);
    if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || short {
        let name = vm.defs.handle_path(o).unwrap_or_else(|| path_of(vm, o));
        return Err(NotYet::not_ported(
            format!("{what}: {name} is not resident (a load is a write)"),
            RECORD,
        )
        .into());
    }
    Ok(())
}

fn is_a(vm: &Vm, o: ObjRef, wanted: &str) -> Result<bool, VmError> {
    let mut cursor = Some(vm.space.heap.get(o)?.class);
    let mut steps = 0usize;
    while let Some(c) = cursor {
        if steps >= 256 {
            break;
        }
        steps += 1;
        let Some(layout) = vm.space.classes.get_layout(c) else {
            break;
        };
        if layout.path().as_str().eq_ignore_ascii_case(wanted) {
            return Ok(true);
        }
        cursor = layout.super_class();
    }
    Ok(false)
}

fn scalar_prop(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, PropKind), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let Some(prop) = vm.space.prop(class, name) else {
        return Err(bad(what, format!("declares no {name}")));
    };
    if vm.defs.is_skipped_or_inherited(&vm.space, o, prop) {
        return Err(NotYet::not_read(
            format!("{what}: {}.{name} was skipped on decode (tainted default)", path_of(vm, o)),
            RECORD,
        )
        .into());
    }
    let Some(decl) = vm.space.classes.decl(prop) else {
        return Err(bad(what, format!("{name} has no declaration")));
    };
    if decl.array_dim != 1 {
        return Err(bad(
            what,
            format!("{name} must be scalar (array_dim == 1), found {}", decl.array_dim),
        ));
    }
    Ok((prop, decl.kind.clone()))
}

fn read_object(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<ObjRef>, VmError> {
    let (prop, kind) = scalar_prop(vm, o, name, what)?;
    if !matches!(kind, PropKind::Object { .. }) {
        return Err(bad(what, format!("{name} is declared as {kind:?}, not an object")));
    }
    match vm.space.read(o, PropAddr::scalar(prop))? {
        Value::Object(r) => Ok(*r),
        Value::None => Ok(None),
        other => Err(bad(what, format!("{name} holds {}, not an object", other.kind_name()))),
    }
}

fn read_byte(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<u8, VmError> {
    let (prop, kind) = scalar_prop(vm, o, name, what)?;
    if !matches!(kind, PropKind::Byte { .. }) {
        return Err(bad(what, format!("{name} is declared as {kind:?}, not a byte")));
    }
    match vm.space.read(o, PropAddr::scalar(prop))? {
        Value::Byte(b) => Ok(*b),
        other => Err(bad(what, format!("{name} holds {}, not a byte", other.kind_name()))),
    }
}

fn read_finite_float(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<f32, VmError> {
    let (prop, kind) = scalar_prop(vm, o, name, what)?;
    if !matches!(kind, PropKind::Float) {
        return Err(bad(what, format!("{name} is declared as {kind:?}, not a float")));
    }
    match vm.space.read(o, PropAddr::scalar(prop))? {
        Value::Float(f) if f.is_finite() => Ok(*f),
        Value::Float(f) => Err(bad(what, format!("{name} holds non-finite float ({f})"))),
        other => Err(bad(what, format!("{name} holds {}, not a float", other.kind_name()))),
    }
}

fn read_vector_with_ty(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<([f32; 3], StructId), VmError> {
    let (prop, kind) = scalar_prop(vm, o, name, what)?;
    let PropKind::Struct(ty) = kind else {
        return Err(bad(what, format!("{name} is declared as {kind:?}, not a struct")));
    };
    let val = vm.space.read(o, PropAddr::scalar(prop))?;
    let s = val
        .as_struct()
        .ok_or_else(|| bad(what, format!("{name} holds {}, not a struct", val.kind_name())))?;
    let layout = vm
        .space
        .classes
        .struct_layout(s.ty)
        .ok_or_else(|| bad(what, format!("{name} struct layout missing")))?;
    let mut out = [0.0f32; 3];
    for (slot, axis) in ["X", "Y", "Z"].iter().enumerate() {
        let id = vm
            .space
            .names
            .find(axis)
            .ok_or_else(|| bad(what, format!("{name} missing field {axis}")))?;
        let (idx, decl) = layout
            .field(id)
            .ok_or_else(|| bad(what, format!("{name} missing field {axis}")))?;
        if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Float) {
            return Err(bad(what, format!("{name}.{axis} is not a scalar float")));
        }
        let i = usize::try_from(idx).map_err(|_| bad(what, format!("{name}.{axis} bad index")))?;
        match s.fields.get(i) {
            Some(Value::Float(f)) if f.is_finite() => out[slot] = *f,
            Some(Value::Float(f)) => return Err(bad(what, format!("{name}.{axis} is not finite ({f})"))),
            other => return Err(bad(what, format!("{name}.{axis} holds {other:?}, not a float"))),
        }
    }
    Ok((out, ty))
}

fn read_rotator(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<[i32; 3], VmError> {
    let (prop, kind) = scalar_prop(vm, o, name, what)?;
    if !matches!(kind, PropKind::Struct(_)) {
        return Err(bad(what, format!("{name} is declared as {kind:?}, not a struct")));
    }
    let val = vm.space.read(o, PropAddr::scalar(prop))?;
    let s = val
        .as_struct()
        .ok_or_else(|| bad(what, format!("{name} holds {}, not a struct", val.kind_name())))?;
    let layout = vm
        .space
        .classes
        .struct_layout(s.ty)
        .ok_or_else(|| bad(what, format!("{name} struct layout missing")))?;
    let mut out = [0i32; 3];
    for (slot, axis) in ["Pitch", "Yaw", "Roll"].iter().enumerate() {
        let id = vm
            .space
            .names
            .find(axis)
            .ok_or_else(|| bad(what, format!("{name} missing field {axis}")))?;
        let (idx, decl) = layout
            .field(id)
            .ok_or_else(|| bad(what, format!("{name} missing field {axis}")))?;
        if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Int) {
            return Err(bad(what, format!("{name}.{axis} is not a scalar int")));
        }
        let i = usize::try_from(idx).map_err(|_| bad(what, format!("{name}.{axis} bad index")))?;
        match s.fields.get(i) {
            Some(Value::Int(n)) => out[slot] = *n,
            other => return Err(bad(what, format!("{name}.{axis} holds {other:?}, not an int"))),
        }
    }
    Ok(out)
}

fn vector_struct_layout(vm: &Vm, vec_ty: StructId, what: &str) -> Result<(usize, [usize; 3]), VmError> {
    let layout = vm
        .space
        .classes
        .struct_layout(vec_ty)
        .ok_or_else(|| bad(what, "return Vector struct layout missing"))?;
    let total = usize::try_from(layout.slot_count()).map_err(|_| bad(what, "bad Vector slot count"))?;
    let mut indices = [0usize; 3];
    for (slot, axis) in ["X", "Y", "Z"].iter().enumerate() {
        let id = vm
            .space
            .names
            .find(axis)
            .ok_or_else(|| bad(what, format!("return Vector missing field {axis}")))?;
        let (idx, decl) = layout
            .field(id)
            .ok_or_else(|| bad(what, format!("return Vector missing field {axis}")))?;
        if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Float) {
            return Err(bad(what, format!("return Vector.{axis} is not a scalar float")));
        }
        let i = usize::try_from(idx).map_err(|_| bad(what, format!("return Vector.{axis} bad index")))?;
        if i >= total {
            return Err(bad(what, format!("return Vector.{axis} index out of range")));
        }
        indices[slot] = i;
    }
    Ok((total, indices))
}

fn make_vector_value(vec_ty: StructId, total: usize, indices: [usize; 3], v: [f32; 3]) -> Value {
    let mut fields = vec![Value::Float(0.0); total];
    fields[indices[0]] = Value::Float(v[0]);
    fields[indices[1]] = Value::Float(v[1]);
    fields[indices[2]] = Value::Float(v[2]);
    Value::Struct(Rc::new(StructValue { ty: vec_ty, fields }))
}

fn resolve_return_vector_ty(c: &NativeCall<'_>, fallback: StructId) -> StructId {
    match c
        .vm
        .function(c.function)
        .and_then(|d| d.result.as_ref())
        .map(|r| &r.kind)
    {
        Some(PropKind::Struct(ty)) => *ty,
        _ => fallback,
    }
}

fn opt_bool_arg(c: &NativeCall<'_>, i: usize, what: &str) -> Result<bool, VmError> {
    if !c.has(i) {
        return Ok(false);
    }
    match c.arg(i)? {
        Value::Bool(b) => Ok(*b),
        other => Err(bad(what, format!("argument {i}: expected bool, found {}", other.kind_name()))),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Core arithmetic and Off rules
// ---------------------------------------------------------------------------------------------------------------

/// The unit vector of a rotation's pitch and yaw (UE3 units, 65536 to a turn), by the engine's usual conversion:
/// `(cos p cos y, cos p sin y, sin p)`. Roll does not enter.
/// UNVERIFIED (precision: §2.1 sine table not modelled).
pub fn forward_of(pitch: i32, yaw: i32) -> [f32; 3] {
    let unit = std::f32::consts::PI * 2.0 / 65536.0;
    let (p, y) = (pitch as f32 * unit, yaw as f32 * unit);
    let (p, y) = (f64::from(p), f64::from(y));
    // Each function in double and rounded once (ow_core::num); UNVERIFIED (precision: §2.1 sine table not modelled).
    let (cp, sp, cy, sy) = (
        cos_f64(p) as f32,
        sin_f64(p) as f32,
        cos_f64(y) as f32,
        sin_f64(y) as f32,
    );
    [cp * cy, cp * sy, sp]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The length of `v`: the single-precision square root (through double, rounded once, which is exact).
#[cfg(test)]
fn length(v: [f32; 3]) -> f32 {
    sqrt_f64(f64::from(dot(v, v))) as f32
}

/// The random direction: three draws per try, the first for x, the second for y and the third for z, each
/// `rand x (1 / 32767) x 2 - 1`. A try is kept when its squared length is at most 1 (a point on the sphere's surface
/// is kept), otherwise all three are drawn again; the kept point is normalised.
pub fn random_direction(r: &mut dyn Rand15) -> [f32; 3] {
    let scale = 1.0f32 / 32767.0;
    loop {
        let mut v = [0.0f32; 3];
        for c in &mut v {
            *c = f32::from(r.rand15()) * scale * 2.0 - 1.0;
        }
        let sq = dot(v, v);
        if sq <= 1.0 {
            // UNVERIFIED: rsqrt / reciprocal-length normalisation step.
            let inv_len = 1.0f32 / (sqrt_f64(f64::from(sq)) as f32);
            return [v[0] * inv_len, v[1] * inv_len, v[2] * inv_len];
        }
    }
}

/// `WillowPawn`'s toss once `forward` is known. `fixed` is the bool argument: `forward x 200 + (0, 0, 150)` with no
/// draw and no 400 cap. Without it (what `DropLootOnDeath` uses):
/// `forward x (velocity . forward + 200) + R x 50 + (0, 0, 150)`, `R` from [`random_direction`], and a result whose
/// squared length exceeds `160000.0` (`400^2`) scaled down to length `400.0`.
pub fn base_toss(
    forward: [f32; 3],
    velocity: [f32; 3],
    fixed: bool,
    r: &mut dyn Rand15,
) -> [f32; 3] {
    if fixed {
        return [
            forward[0] * FORWARD_SPEED,
            forward[1] * FORWARD_SPEED,
            forward[2] * FORWARD_SPEED + UP_SPEED,
        ];
    }
    let rd = random_direction(r);
    let along = dot(velocity, forward) + FORWARD_SPEED;
    let mut v = [
        forward[0] * along + rd[0] * RANDOM_SPEED,
        forward[1] * along + rd[1] * RANDOM_SPEED,
        forward[2] * along + rd[2] * RANDOM_SPEED + UP_SPEED,
    ];
    let sq = dot(v, v);
    if sq > MAX_SPEED * MAX_SPEED {
        // UNVERIFIED: rsqrt / reciprocal-length normalisation step before multiplying by MAX_SPEED.
        let inv_len = 1.0f32 / (sqrt_f64(f64::from(sq)) as f32);
        v = [
            (v[0] * inv_len) * MAX_SPEED,
            (v[1] * inv_len) * MAX_SPEED,
            (v[2] * inv_len) * MAX_SPEED,
        ];
    }
    v
}

/// `IWorldBody.GetWorldBodyRotation()` converted to unit forward `F` (section 2.1, UNVERIFIED in game):
/// - `WillowPlayerPawn`: horizontal `(0, Yaw, 0)` from `Controller.Rotation.Yaw` (when resident) or `RemoteViewYaw * 256`;
/// - `Actor` / `Pawn` / `WillowPawn` / `WillowAIPawn`: full `Actor.Rotation` (`Pitch` and `Yaw`, ignoring `Roll`).
/// Write-free and load-free.
pub fn world_body_forward(vm: &Vm, pawn: ObjRef, what: &str) -> Result<[f32; 3], VmError> {
    if is_a(vm, pawn, WILLOW_PLAYER_PAWN_CLASS)? {
        let controller = read_object(vm, pawn, "Controller", what)?;
        let remote_yaw = read_byte(vm, pawn, "RemoteViewYaw", what)?;
        let yaw = match controller {
            Some(ctrl) => {
                resident(vm, ctrl, what)?;
                read_rotator(vm, ctrl, "Rotation", what)?[1]
            }
            None => i32::from(remote_yaw) * 256,
        };
        Ok(forward_of(0, yaw))
    } else {
        let rot = read_rotator(vm, pawn, "Rotation", what)?;
        Ok(forward_of(rot[0], rot[1]))
    }
}

/// `WillowAIPawn.GetClosestTossTarget()` (section 2.2, UNVERIFIED in game): walks `ItemTossTargetActors` in ascending
/// index order, skipping `None`, selecting the strictly closest non-`None` actor by squared 3D distance (ties keep the
/// earlier index). Write-free, load-free, RNG-free.
pub fn closest_toss_target(vm: &Vm, ai_pawn: ObjRef) -> Result<Option<ObjRef>, VmError> {
    const WHAT: &str = "WillowAIPawn.GetClosestTossTarget";
    resident(vm, ai_pawn, WHAT)?;
    if !is_a(vm, ai_pawn, WILLOW_AI_PAWN_CLASS)? {
        return Err(bad(WHAT, "receiver is not a WillowGame.WillowAIPawn"));
    }
    let (pawn_loc, _) = read_vector_with_ty(vm, ai_pawn, "Location", WHAT)?;
    let (prop, kind) = scalar_prop(vm, ai_pawn, "ItemTossTargetActors", WHAT)?;
    let PropKind::Array(elem_kind) = kind else {
        return Err(bad(WHAT, format!("ItemTossTargetActors is declared as {kind:?}, not an array")));
    };
    if !matches!(*elem_kind, PropKind::Object { .. }) {
        return Err(bad(
            WHAT,
            format!("ItemTossTargetActors element is {elem_kind:?}, not an object"),
        ));
    }
    let val = vm.space.read(ai_pawn, PropAddr::scalar(prop))?;
    let elems = val
        .elements()
        .ok_or_else(|| bad(WHAT, format!("ItemTossTargetActors holds {}, not an array", val.kind_name())))?;
    let mut best: Option<(ObjRef, f32)> = None;
    for entry in elems {
        let target = match entry {
            Value::Object(o) => *o,
            Value::None => None,
            other => {
                return Err(bad(
                    WHAT,
                    format!("ItemTossTargetActors entry holds {}, not an object", other.kind_name()),
                ));
            }
        };
        let Some(target) = target else {
            continue;
        };
        resident(vm, target, WHAT)?;
        let (target_loc, _) = read_vector_with_ty(vm, target, "Location", WHAT)?;
        let dx = pawn_loc[0] - target_loc[0];
        let dy = pawn_loc[1] - target_loc[1];
        let dz = pawn_loc[2] - target_loc[2];
        let sq = dx * dx + dy * dy + dz * dz;
        if !sq.is_finite() {
            return Err(bad(WHAT, "squared distance to toss target is not finite"));
        }
        if best.is_none_or(|(_, best_sq)| sq < best_sq) {
            best = Some((target, sq));
        }
    }
    Ok(best.map(|(t, _)| t))
}

/// Ballistic launch velocity for `WillowAIPawn.GetItemTossVelocity` toward `target_loc` (section 2.2, UNVERIFIED in
/// game): returns `(0.0, 0.0, 0.0)` when `(double)t < 0.0001`, else exact ballistic launch velocity with zero RNG draws
/// and no 400-speed cap.
pub fn ballistic_toss(
    pawn_loc: [f32; 3],
    target_loc: [f32; 3],
    item_toss_speed: f32,
    gravity_z: f32,
) -> Result<[f32; 3], VmError> {
    const WHAT: &str = "WillowAIPawn.GetItemTossVelocity";
    if !item_toss_speed.is_finite() || item_toss_speed == 0.0 {
        return Err(bad(
            WHAT,
            format!("ItemTossSpeed must be finite and non-zero, found {item_toss_speed}"),
        ));
    }
    if !gravity_z.is_finite() {
        return Err(bad(WHAT, format!("WorldGravityZ is not finite ({gravity_z})")));
    }
    let dx = target_loc[0] - pawn_loc[0];
    let dy = target_loc[1] - pawn_loc[1];
    let dz = target_loc[2] - pawn_loc[2];
    let dist_sq = dx * dx + dy * dy + dz * dz;
    if !dist_sq.is_finite() {
        return Err(bad(WHAT, "squared distance to toss target is not finite"));
    }
    let dist = sqrt_f64(f64::from(dist_sq)) as f32;
    let t = dist / item_toss_speed;
    if !t.is_finite() {
        return Err(bad(WHAT, format!("flight time is not finite ({t})")));
    }
    if f64::from(t) < MIN_FLIGHT_TIME {
        return Ok([0.0, 0.0, 0.0]);
    }
    let inv_t = 1.0f32 / t;
    let horiz_sq = dx * dx + dy * dy;
    let horiz_len = sqrt_f64(f64::from(horiz_sq)) as f32;
    let horiz_speed = horiz_len * inv_t;
    let (nx, ny) = if horiz_sq < 1e-8 {
        (0.0f32, 0.0f32)
    } else if horiz_sq == 1.0 {
        (dx, dy)
    } else {
        // UNVERIFIED: rsqrt / reciprocal-length normalisation step.
        let inv_horiz = 1.0f32 / horiz_len;
        (dx * inv_horiz, dy * inv_horiz)
    };
    let out = [
        nx * horiz_speed,
        ny * horiz_speed,
        (dz - 0.5 * gravity_z * t * t) * inv_t,
    ];
    if !out.iter().all(|c| c.is_finite()) {
        return Err(bad(WHAT, format!("computed ballistic velocity is not finite ({out:?})")));
    }
    Ok(out)
}

fn world_gravity_z(vm: &Vm, pawn: ObjRef, what: &str) -> Result<f32, VmError> {
    let class = vm.space.heap.get(pawn)?.class;
    let from_actor = if vm.space.prop(class, "WorldInfo").is_some() {
        read_object(vm, pawn, "WorldInfo", what)?
    } else {
        None
    };
    let wi = match from_actor {
        Some(w) => Some(w),
        None => match vm.service::<Actors>() {
            Some(a) => a.try_borrow().map_err(|_| VmError::ServiceBorrowed("Actors"))?.world_info(),
            None => None,
        },
    };
    let Some(wi) = wi else {
        return Ok(DEFAULT_GRAVITY_Z);
    };
    resident(vm, wi, what)?;
    read_finite_float(vm, wi, "WorldGravityZ", what)
}

fn pawn_toss_preflight_and_compute(
    c: &mut NativeCall<'_>,
    pawn: ObjRef,
    fixed: bool,
    what: &str,
) -> Result<Value, VmError> {
    // Strictly write-free, load-free preflight BEFORE any RNG draw.
    resident(c.vm, pawn, what)?;
    if !is_a(c.vm, pawn, WILLOW_PAWN_CLASS)? {
        return Err(bad(what, "receiver is not a WillowGame.WillowPawn"));
    }
    let forward = world_body_forward(c.vm, pawn, what)?;
    let (velocity, vel_ty) = read_vector_with_ty(c.vm, pawn, "Velocity", what)?;
    let vec_ty = resolve_return_vector_ty(c, vel_ty);
    let (total, indices) = vector_struct_layout(c.vm, vec_ty, what)?;
    let out = base_toss(forward, velocity, fixed, c.vm.rng.crt(CrtStream::LootPool));
    Ok(make_vector_value(vec_ty, total, indices, out))
}

fn pawn_toss_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPawn.GetItemTossVelocity";
    let me = receiver(c, WHAT)?;
    let fixed = opt_bool_arg(c, 0, WHAT)?;
    pawn_toss_preflight_and_compute(c, me, fixed, WHAT)
}

fn ai_closest_toss_target_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowAIPawn.GetClosestTossTarget";
    let me = receiver(c, WHAT)?;
    Ok(Value::Object(closest_toss_target(c.vm, me)?))
}

fn ai_pawn_toss_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowAIPawn.GetItemTossVelocity";
    let me = receiver(c, WHAT)?;
    let fixed = opt_bool_arg(c, 0, WHAT)?;
    resident(c.vm, me, WHAT)?;
    if !is_a(c.vm, me, WILLOW_AI_PAWN_CLASS)? {
        return Err(bad(WHAT, "receiver is not a WillowGame.WillowAIPawn"));
    }
    let Some(target) = closest_toss_target(c.vm, me)? else {
        return pawn_toss_preflight_and_compute(c, me, fixed, WHAT);
    };
    let (pawn_loc, loc_ty) = read_vector_with_ty(c.vm, me, "Location", WHAT)?;
    let (target_loc, _) = read_vector_with_ty(c.vm, target, "Location", WHAT)?;
    // UNVERIFIED (fitted): WillowAIPawn.ItemTossSpeed scalar float (§2.2).
    let speed = read_finite_float(c.vm, me, "ItemTossSpeed", WHAT)?;
    let gravity_z = world_gravity_z(c.vm, me, WHAT)?;
    let vec_ty = resolve_return_vector_ty(c, loc_ty);
    let (total, indices) = vector_struct_layout(c.vm, vec_ty, WHAT)?;
    let out = ballistic_toss(pawn_loc, target_loc, speed, gravity_z)?;
    Ok(make_vector_value(vec_ty, total, indices, out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ow_core::notyet::Missing;
    use ow_core::rand::CrtRand;
    use ow_object::heap::{ObjectSpace, Origin};
    use ow_object::ids::ClassId;
    use ow_object::layout::PropertyDecl;

    /// A generator that returns the given values in turn.
    struct Seq(Vec<u16>, usize);
    impl Rand15 for Seq {
        fn rand15(&mut self) -> u16 {
            self.1 += 1;
            self.0[self.1 - 1]
        }
    }

    fn decl(space: &mut ObjectSpace, name: &str, kind: PropKind) -> PropertyDecl {
        PropertyDecl::new(space.names.intern(name), kind)
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    struct TossMarks {
        writes: u64,
        loads: u64,
        names: usize,
        draws: u64,
    }

    struct TossFx {
        vm: Vm,
        pawn_cls: ClassId,
        player_cls: ClassId,
        ai_cls: ClassId,
        ctrl_cls: ClassId,
        wi_cls: ClassId,
        vec_ty: StructId,
        rot_ty: StructId,
    }

    impl TossFx {
        fn new(mode: ParityMode) -> Self {
            let mut space = ObjectSpace::new();
            let object = space.classes.define("Core.Object", None, vec![]).unwrap();
            let o = PropKind::Object { class: object };
            let vec_props = vec![
                decl(&mut space, "X", PropKind::Float),
                decl(&mut space, "Y", PropKind::Float),
                decl(&mut space, "Z", PropKind::Float),
            ];
            let vec_ty = space.classes.define_struct("Core.Object.Vector", None, vec_props).unwrap();
            let rot_props = vec![
                decl(&mut space, "Pitch", PropKind::Int),
                decl(&mut space, "Yaw", PropKind::Int),
                decl(&mut space, "Roll", PropKind::Int),
            ];
            let rot_ty = space.classes.define_struct("Core.Object.Rotator", None, rot_props).unwrap();
            let actor_props = vec![
                decl(&mut space, "Location", PropKind::Struct(vec_ty)),
                decl(&mut space, "Rotation", PropKind::Struct(rot_ty)),
                decl(&mut space, "Velocity", PropKind::Struct(vec_ty)),
                decl(&mut space, "WorldInfo", o.clone()),
            ];
            let actor = space.classes.define("Engine.Actor", Some(object), actor_props).unwrap();
            let wi_props = vec![decl(&mut space, "WorldGravityZ", PropKind::Float)];
            let wi_cls = space.classes.define("Engine.WorldInfo", Some(actor), wi_props).unwrap();
            let ctrl_cls = space.classes.define("Engine.Controller", Some(actor), vec![]).unwrap();
            let pawn_props = vec![
                decl(&mut space, "Controller", o.clone()),
                decl(&mut space, "RemoteViewYaw", PropKind::Byte { enum_: None }),
            ];
            let pawn_base = space.classes.define("Engine.Pawn", Some(actor), pawn_props).unwrap();
            let pawn_cls = space.classes.define(WILLOW_PAWN_CLASS, Some(pawn_base), vec![]).unwrap();
            let player_cls = space
                .classes
                .define(WILLOW_PLAYER_PAWN_CLASS, Some(pawn_cls), vec![])
                .unwrap();
            let ai_props = vec![
                decl(&mut space, "ItemTossSpeed", PropKind::Float),
                decl(&mut space, "ItemTossTargetActors", PropKind::Array(Box::new(o.clone()))),
            ];
            let ai_cls = space.classes.define(WILLOW_AI_PAWN_CLASS, Some(pawn_cls), ai_props).unwrap();

            let mut vm = Vm::new(
                space,
                ow_defs::DefStore::new_empty(),
                Rc::new(ow_attr::AttributeSystem::new_empty()),
                mode,
            );
            vm.stub_policy = ow_vm::api::StubPolicy::refuse_all();

            let mut opt_bool = PropertyDecl::new(vm.space.names.intern("bWeapon"), PropKind::Bool);
            opt_bool.flags |= PropertyDecl::OPTIONAL;
            let vec_ret = PropertyDecl::new(vm.space.names.intern("ReturnValue"), PropKind::Struct(vec_ty));
            let obj_ret = PropertyDecl::new(vm.space.names.intern("ReturnValue"), o);
            for (path, owner, key, params, ret) in [
                (PAWN_TOSS, pawn_cls, "WillowPawn.GetItemTossVelocity(bool)", vec![opt_bool.clone()], vec_ret.clone()),
                (AI_PAWN_TOSS, ai_cls, "WillowAIPawn.GetItemTossVelocity(bool)", vec![opt_bool], vec_ret),
                (AI_CLOSEST_TOSS_TARGET, ai_cls, "WillowAIPawn.GetClosestTossTarget()", vec![], obj_ret),
            ] {
                let f = ow_vm::api::FunctionDecl::native(ow_core::ObjectPath::parse(path).unwrap(), key)
                    .with_owner(owner)
                    .with_params(params)
                    .with_result(ret);
                vm.declare_function(f).unwrap();
            }
            register(&mut vm).unwrap();
            TossFx {
                vm,
                pawn_cls,
                player_cls,
                ai_cls,
                ctrl_cls,
                wi_cls,
                vec_ty,
                rot_ty,
            }
        }

        fn make(&mut self, cls: ClassId) -> ObjRef {
            self.vm.space.alloc(cls, "Toy", None, Origin::Runtime).unwrap()
        }

        fn lazy(&mut self, cls: ClassId) -> ObjRef {
            self.vm
                .space
                .alloc_stand_in(cls, "Lazy", Origin::Default { class: cls })
                .unwrap()
        }

        fn set(&mut self, o: ObjRef, name: &str, v: Value) {
            let cls = self.vm.space.heap.get(o).unwrap().class;
            let p = self.vm.space.prop(cls, name).unwrap();
            self.vm.space.write(o, PropAddr::scalar(p), v).unwrap();
        }

        fn vec_val(&self, x: f32, y: f32, z: f32) -> Value {
            Value::Struct(Rc::new(StructValue {
                ty: self.vec_ty,
                fields: vec![Value::Float(x), Value::Float(y), Value::Float(z)],
            }))
        }

        fn rot_val(&self, pitch: i32, yaw: i32, roll: i32) -> Value {
            Value::Struct(Rc::new(StructValue {
                ty: self.rot_ty,
                fields: vec![Value::Int(pitch), Value::Int(yaw), Value::Int(roll)],
            }))
        }

        fn unwrap_vec(&self, v: &Value) -> [f32; 3] {
            let s = v.as_struct().unwrap();
            let f = |i: usize| match s.fields[i] {
                Value::Float(x) => x,
                _ => panic!("expected float"),
            };
            [f(0), f(1), f(2)]
        }

        fn call(&mut self, path: &str, me: ObjRef, args: Vec<Value>) -> Result<Value, VmError> {
            let f = self.vm.find_function(path)?;
            Ok(self.vm.call(f, Some(me), args)?.ret)
        }

        fn marks(&self) -> TossMarks {
            TossMarks {
                writes: self.vm.space.heap.committed_writes(),
                loads: self.vm.defs.load_transitions(),
                names: self.vm.space.names.len(),
                draws: self.vm.rng.draws(),
            }
        }
    }

    #[test]
    fn forward_of_turns_by_yaw_and_pitch() {
        let f = forward_of(0, 0);
        assert_eq!(f, [1.0, 0.0, 0.0]);
        let f = forward_of(0, 16384);
        assert!(
            f[0].abs() < 1e-6 && (f[1] - 1.0).abs() < 1e-6 && f[2] == 0.0,
            "{f:?}"
        );
        let f = forward_of(16384, 0);
        assert!(f[0].abs() < 1e-6 && (f[2] - 1.0).abs() < 1e-6, "{f:?}");
    }

    #[test]
    fn the_fixed_toss_draws_nothing() {
        let mut r = Seq(vec![], 0);
        let v = base_toss([1.0, 0.0, 0.0], [999.0, 0.0, 0.0], true, &mut r);
        assert_eq!(v, [200.0, 0.0, 150.0]);
        assert_eq!(r.1, 0, "no draw");
    }

    #[test]
    fn the_random_direction_retries_outside_the_ball_three_draws_a_try() {
        let mut r = Seq(vec![32767, 32767, 32767, 24575, 16383, 16383], 0);
        let d = random_direction(&mut r);
        assert_eq!(r.1, 6, "two tries, three draws each");
        assert!(
            (d[0] - 1.0).abs() < 1e-3 && d[1].abs() < 1e-3 && d[2].abs() < 1e-3,
            "{d:?}"
        );
        let len = length(d);
        assert!((len - 1.0).abs() < 1e-6);
    }

    #[test]
    fn the_random_toss_adds_the_pawns_speed_and_caps_at_400() {
        let mut r = Seq(vec![16384, 16384, 32766], 0);
        let v = base_toss([1.0, 0.0, 0.0], [0.0, 0.0, 0.0], false, &mut r);
        assert!(
            (v[0] - 200.0).abs() < 0.01 && v[1].abs() < 0.01 && (v[2] - 200.0).abs() < 0.01,
            "{v:?}"
        );
        let mut r = Seq(vec![16384, 16384, 32766], 0);
        let v = base_toss([1.0, 0.0, 0.0], [600.0, 0.0, 0.0], false, &mut r);
        assert!((length(v) - 400.0).abs() < 1e-3, "{v:?}");
        assert!(v[0] > 380.0 && v[2] > 0.0);
    }

    #[test]
    fn oracle1_pawn_and_player_pawn_rotation_sources_and_unloaded_controller_refusal() {
        let mut x = TossFx::new(ParityMode::Off);
        // 1. WillowPawn: bFixed=true uses Actor.Rotation (Pitch=16384 -> +Z, ignoring Roll), draws 0 RNG.
        let p = x.make(x.pawn_cls);
        let r_val = x.rot_val(16384, 0, 12345);
        x.set(p, "Rotation", r_val);
        let rng_before = x.vm.rng.crt(CrtStream::LootPool).clone();
        let out = x.call(PAWN_TOSS, p, vec![Value::Bool(true)]).unwrap();
        let v = x.unwrap_vec(&out);
        assert!(v[0].abs() < 1e-4 && v[1].abs() < 1e-4 && (v[2] - 350.0).abs() < 1e-4, "{v:?}");
        assert_eq!(*x.vm.rng.crt(CrtStream::LootPool), rng_before);

        // 2. WillowPawn: bFixed=false draws from LootPool CRT stream and caps at 400.
        let r0 = x.rot_val(0, 0, 0);
        let fast = x.vec_val(800.0, 0.0, 0.0);
        x.set(p, "Rotation", r0);
        x.set(p, "Velocity", fast);
        let draws_before = x.vm.rng.draws();
        let out = x.call(PAWN_TOSS, p, vec![Value::Bool(false)]).unwrap();
        let v = x.unwrap_vec(&out);
        assert!((length(v) - 400.0).abs() < 1e-3, "{v:?}");
        assert!(x.vm.rng.draws() > draws_before);

        // 3. WillowPlayerPawn with resident Controller: ignores pawn Rotation and Controller.Pitch,
        //    uses horizontal Controller.Rotation.Yaw (16384 -> +Y, F.z == 0).
        let player = x.make(x.player_cls);
        let ctrl = x.make(x.ctrl_cls);
        let pawn_rot = x.rot_val(16384, 0, 0);
        let ctrl_rot = x.rot_val(16384, 16384, 999);
        x.set(player, "Rotation", pawn_rot);
        x.set(ctrl, "Rotation", ctrl_rot);
        x.set(player, "Controller", Value::Object(Some(ctrl)));
        let rng_before = x.vm.rng.crt(CrtStream::LootPool).clone();
        let out = x.call(PAWN_TOSS, player, vec![Value::Bool(true)]).unwrap();
        let v = x.unwrap_vec(&out);
        assert!(v[0].abs() < 1e-4 && (v[1] - 200.0).abs() < 1e-4 && (v[2] - 150.0).abs() < 1e-4, "{v:?}");
        assert_eq!(*x.vm.rng.crt(CrtStream::LootPool), rng_before);

        // 4. WillowPlayerPawn with Controller == None: uses horizontal RemoteViewYaw * 256 (64 * 256 = 16384 -> +Y).
        x.set(player, "Controller", Value::Object(None));
        x.set(player, "RemoteViewYaw", Value::Byte(64));
        let out = x.call(PAWN_TOSS, player, vec![Value::Bool(true)]).unwrap();
        let v = x.unwrap_vec(&out);
        assert!(v[0].abs() < 1e-4 && (v[1] - 200.0).abs() < 1e-4 && (v[2] - 150.0).abs() < 1e-4, "{v:?}");

        // 5. WillowPlayerPawn with unloaded Controller (DT1): typed NotPorted BEFORE any RNG draw, write, load, or name intern.
        let lazy_ctrl = x.lazy(x.ctrl_cls);
        x.set(player, "Controller", Value::Object(Some(lazy_ctrl)));
        let before = x.marks();
        let err = x.call(PAWN_TOSS, player, vec![Value::Bool(false)]).unwrap_err();
        assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotPorted), "{err:?}");
        assert_eq!(x.marks(), before);

        // 6. Unloaded WillowPawn receiver (DT5): typed NotPorted BEFORE any RNG draw, write, load, or name intern.
        let lazy_pawn = x.lazy(x.pawn_cls);
        let before = x.marks();
        let err = x.call(PAWN_TOSS, lazy_pawn, vec![Value::Bool(false)]).unwrap_err();
        assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotPorted), "{err:?}");
        assert_eq!(x.marks(), before);
    }

    #[test]
    fn oracle2_ai_closest_target_and_ballistic_toss() {
        let mut x = TossFx::new(ParityMode::Off);
        let ai = x.make(x.ai_cls);
        let origin = x.vec_val(0.0, 0.0, 0.0);
        x.set(ai, "Location", origin);
        x.set(ai, "ItemTossSpeed", Value::Float(100.0));

        // 1. Empty / all-None ItemTossTargetActors -> None, falls through to WillowPawn rule (Actor.Rotation).
        x.set(ai, "ItemTossTargetActors", Value::array(vec![Value::Object(None)]));
        assert_eq!(x.call(AI_CLOSEST_TOSS_TARGET, ai, vec![]).unwrap(), Value::Object(None));
        let rot = x.rot_val(0, 16384, 0);
        x.set(ai, "Rotation", rot);
        let out = x.call(AI_PAWN_TOSS, ai, vec![Value::Bool(true)]).unwrap();
        let v = x.unwrap_vec(&out);
        assert!(v[0].abs() < 1e-4 && (v[1] - 200.0).abs() < 1e-4 && (v[2] - 150.0).abs() < 1e-4, "{v:?}");

        // 2. Multiple targets: picks strictly closest; ties keep earlier index; skips None.
        let t_far = x.make(x.pawn_cls);
        let t_near_a = x.make(x.pawn_cls);
        let t_near_b = x.make(x.pawn_cls);
        let v_far = x.vec_val(300.0, 0.0, 0.0);
        let v_a = x.vec_val(100.0, 0.0, 0.0);
        let v_b = x.vec_val(0.0, 100.0, 0.0);
        x.set(t_far, "Location", v_far);
        x.set(t_near_a, "Location", v_a);
        x.set(t_near_b, "Location", v_b);
        x.set(
            ai,
            "ItemTossTargetActors",
            Value::array(vec![
                Value::Object(None),
                Value::Object(Some(t_far)),
                Value::Object(Some(t_near_a)),
                Value::Object(Some(t_near_b)),
            ]),
        );
        assert_eq!(x.call(AI_CLOSEST_TOSS_TARGET, ai, vec![]).unwrap(), Value::Object(Some(t_near_a)));

        // 3. Ballistic toss with WorldInfo == None (default gravity -500.0):
        //    dist = 100, speed = 100 -> t = 1.0; dx = 100, dy = 0, dz = 0 -> vx = 100, vy = 0, vz = 0 - 0.5*(-500)*1 = 250.
        let draws_before = x.vm.rng.draws();
        let out = x.call(AI_PAWN_TOSS, ai, vec![Value::Bool(false)]).unwrap();
        let v = x.unwrap_vec(&out);
        assert!((v[0] - 100.0).abs() < 1e-4 && v[1].abs() < 1e-4 && (v[2] - 250.0).abs() < 1e-4, "{v:?}");
        assert_eq!(x.vm.rng.draws(), draws_before, "ballistic toss draws no RNG");

        // 4. Ballistic toss with WorldInfo.WorldGravityZ = -1000.0 and high speed (no 400 cap):
        //    dist = 1000, speed = 500 -> t = 2.0; dz = 0 -> vx = 500, vz = -0.5*(-1000)*4 / 2 = 1000.
        let wi = x.make(x.wi_cls);
        x.set(wi, "WorldGravityZ", Value::Float(-1000.0));
        x.set(ai, "WorldInfo", Value::Object(Some(wi)));
        x.set(ai, "ItemTossSpeed", Value::Float(500.0));
        let v_high = x.vec_val(1000.0, 0.0, 0.0);
        x.set(t_near_a, "Location", v_high);
        x.set(ai, "ItemTossTargetActors", Value::array(vec![Value::Object(Some(t_near_a))]));
        let out = x.call(AI_PAWN_TOSS, ai, vec![Value::Bool(false)]).unwrap();
        let v = x.unwrap_vec(&out);
        assert!((v[0] - 500.0).abs() < 1e-3 && v[1].abs() < 1e-3 && (v[2] - 1000.0).abs() < 1e-3, "{v:?}");

        // 5. Flight time t < 0.0001 (target at pawn's own location): exact (0.0, 0.0, 0.0).
        let v_same = x.vec_val(0.0, 0.0, 0.0);
        x.set(t_near_a, "Location", v_same);
        let out = x.call(AI_PAWN_TOSS, ai, vec![Value::Bool(false)]).unwrap();
        assert_eq!(x.unwrap_vec(&out), [0.0, 0.0, 0.0]);

        // 6. Unloaded target actor (DT3) -> typed NotPorted, 0 writes/loads/names/draws.
        let lazy_target = x.lazy(x.pawn_cls);
        x.set(ai, "ItemTossTargetActors", Value::array(vec![Value::Object(Some(lazy_target))]));
        let before = x.marks();
        let err = x.call(AI_PAWN_TOSS, ai, vec![Value::Bool(false)]).unwrap_err();
        assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotPorted), "{err:?}");
        assert_eq!(x.marks(), before);

        // 7. Unloaded WorldInfo (DT4) -> typed NotPorted, 0 writes/loads/names/draws.
        let lazy_wi = x.lazy(x.wi_cls);
        x.set(ai, "ItemTossTargetActors", Value::array(vec![Value::Object(Some(t_near_a))]));
        x.set(ai, "WorldInfo", Value::Object(Some(lazy_wi)));
        let before = x.marks();
        let err = x.call(AI_PAWN_TOSS, ai, vec![Value::Bool(false)]).unwrap_err();
        assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotPorted), "{err:?}");
        assert_eq!(x.marks(), before);

        // 8. Unloaded WillowAIPawn receiver in GetClosestTossTarget (DT2) and GetItemTossVelocity (DT6) -> NotPorted.
        let lazy_ai = x.lazy(x.ai_cls);
        for (path, args) in [(AI_CLOSEST_TOSS_TARGET, vec![]), (AI_PAWN_TOSS, vec![Value::Bool(false)])] {
            let before = x.marks();
            let err = x.call(path, lazy_ai, args).unwrap_err();
            assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotPorted), "{path}: {err:?}");
            assert_eq!(x.marks(), before, "{path}");
        }
    }

    #[test]
    fn reference_leaves_the_toss_natives_unbound() {
        let mut x = TossFx::new(ParityMode::Reference);
        for (path, cls) in [
            (PAWN_TOSS, x.pawn_cls),
            (AI_PAWN_TOSS, x.ai_cls),
            (AI_CLOSEST_TOSS_TARGET, x.ai_cls),
        ] {
            let me = x.make(cls);
            let before = x.marks();
            assert!(
                matches!(x.call(path, me, vec![]), Err(VmError::UnboundNative(_))),
                "{path}"
            );
            assert_eq!(x.marks(), before, "{path}");
        }
    }

    #[test]
    fn a_real_generator_gives_a_unit_direction() {
        let mut r = CrtRand::new(7);
        for _ in 0..200 {
            let d = random_direction(&mut r);
            assert!((length(d) - 1.0).abs() < 1e-5);
        }
    }

    #[test]
    fn skipped_direct_and_nested_properties_refuse_write_free_with_not_read() {
        use ow_attr::AttributeSystem;
        use ow_core::ObjectPath;
        use ow_defs::DefStore;
        use ow_defs::identity::IdentityPolicy;
        use ow_object::heap::ObjectSpace;
        use ow_package::testkit::script::ScriptToy;
        use ow_package::testkit::{Export, ints};
        use std::sync::atomic::{AtomicU64, Ordering};

        static DIR_ID: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "ow-toss-skip-{}-{}",
            std::process::id(),
            DIR_ID.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);

        let engine = {
            let mut t = ScriptToy::with_imports(&[
                "Class",
                "ScriptStruct",
                "IntProperty",
                "ObjectProperty",
                "StructProperty",
            ]);
            let object = t.class("Object", 0);
            let rot_st = t.p.add_export_with(Export::new(t.import("ScriptStruct"), "Rotator", vec![0u8; 16]));
            t.prop("Int", rot_st, "Pitch", 0, 0);
            t.prop("Int", rot_st, "Yaw", 0, 0);
            t.prop("Int", rot_st, "Roll", 0, 0);
            let actor = t.class("Actor", object);
            t.prop("Struct", actor, "Rotation", 0, rot_st);
            let pawn = t.class("Pawn", actor);
            t.prop("Object", pawn, "Controller", 0, object);

            // Direct skip on Controller + nested struct skip on Rotation.Yaw.
            let mut inner = Vec::new();
            inner.extend(t.p.tag("Yaw", "ObjectProperty", &[0x01]));
            inner.extend_from_slice(&t.none);
            let mut body = ints(&[0]);
            body.extend(t.p.tag("Controller", "ObjectProperty", &[0x01]));
            body.extend(t.p.struct_tag("Rotation", "Rotator", &inner));
            body.extend_from_slice(&t.none);
            t.p.add_export(pawn, "Pawn_SkippedTossProps", body);
            t.build()
        };

        let defs = DefStore::from_synthetic(
            &dir,
            &[("Engine.upk", engine.as_slice())],
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .unwrap();
        let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
        let _ = vm.find_class("Engine.Pawn").unwrap();
        let p = vm.defs.find(&mut vm.space, &ObjectPath::parse("Engine.Pawn_SkippedTossProps").unwrap()).unwrap().unwrap();

        let before = (vm.space.heap.committed_writes(), vm.rng.draws());
        for field in ["Controller", "Rotation"] {
            match scalar_prop(&vm, p, field, PAWN_TOSS) {
                Err(VmError::NotYet(n)) => {
                    assert_eq!(n.missing, Missing::NotRead, "{field}: {n:?}");
                    assert!(n.what.contains(field), "{field}: {n:?}");
                }
                other => panic!("expected NotRead({field}), got {other:?}"),
            }
        }
        assert_eq!((vm.space.heap.committed_writes(), vm.rng.draws()), before);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
