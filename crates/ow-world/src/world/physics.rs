//! Owner: lane H-WORLD-TICK2. `Actor.performPhysics` / `Actor.physicsRotation` (`PHYS_Rotating`), `Pawn.physWalking`
//! (`PHYS_Walking`), and `GearboxPawn.physNavMeshWalking` (`PHYS_NavMeshWalking`) in `ParityMode::Off`, coded
//! clean-room from `docs/verification/NATIVE_HOST_TICK1_PHYSICS_AND_MATINEE.md` sections 2 and 4 alone.
//! AI-assisted (Antigravity / Gemini 4 Neon). **Every rule is UNVERIFIED in the running game.**
//!
//! **ParityMode::Reference invariance:** every entry point refuses write-free and load-free with `NotYet::not_ported`
//! when `vm.parity != ParityMode::Off`.
//!
//! **Preflight discipline:** every residency check, scalar/finite/skip validation, collision-layer boundary
//! (`LayerAbsent`), and unread branch (`NotRead`) runs before any heap write.

use std::rc::Rc;
use std::sync::Arc;

use ow_core::num::{atan2_f64, cos_f64, round_half_even, sin_f64, sqrt_f64, trunc_i32, trunc_i64_wrap_i32};
use ow_core::units::Rotator;
use ow_core::{NotYet, ParityMode};
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ObjRef, PropAddr, PropId};
use ow_object::layout::PropKind;
use ow_object::value::{StructValue, Value};
use ow_vm::api::Vm;
use ow_vm::error::VmError;

use crate::actors::{self, NET_MODE_CLIENT, is_destroyed};
use crate::world::mapload::game_info::WriteMark;

/// Clean-room record for `PHYS_Rotating` (section 2) and AI walking physics (section 4).
pub const RECORD: &str = "docs/verification/NATIVE_HOST_TICK1_PHYSICS_AND_MATINEE.md";

const PHYS_NONE: u8 = 0;
const PHYS_WALKING: u8 = 1;
const PHYS_FALLING: u8 = 2;
const PHYS_INTERPOLATING: u8 = 7;
const PHYS_RIGID_BODY: u8 = 10;
const PHYS_NAV_MESH_WALKING: u8 = 12;

/// `Pawn.startNewPhysics` minimum sub-step duration (section 4).
const MIN_PHYSICS_DT: f32 = 0.0003;
/// `Pawn.physWalking` zero-move per-axis threshold (section 4).
const ZERO_MOVE_EPS: f32 = 0.0001;
/// `Pawn.physWalking` max sub-step duration (section 4).
const MAX_WALKING_SUBSTEP: f32 = 0.05;
/// `Pawn.physFalling` max sub-step duration (`NATIVE_PLAYER_MOVEMENT.md` section 7.3; UNVERIFIED).
const MAX_FALLING_SUBSTEP: f32 = 0.05;
/// Maximum sub-steps executed per physics tick for 3D walking/falling (host safety cap; UNVERIFIED).
pub const MAX_PHYSICS_SUBSTEPS: usize = 8;
/// Maximum wall/ramp slide iterations per substep (host tuning; UNVERIFIED).
const MAX_SLIDE_ITERS: usize = 4;
/// Fallback downward gravity acceleration (uu/s^2) when `WorldInfo.WorldGravityZ` is absent or zero (UNVERIFIED).
pub const DEFAULT_GRAVITY_Z: f32 = -980.0;
/// Fallback walkable floor normal Z cosine threshold (`WalkableFloorZ` absent; UNVERIFIED).
pub const DEFAULT_WALKABLE_FLOOR_Z: f32 = 0.7;
/// Fallback maximum stair step-up height, uu (`MaxStepHeight` absent; UNVERIFIED).
pub const DEFAULT_MAX_STEP_HEIGHT: f32 = 35.0;
/// Fallback terminal velocity magnitude, uu/s (`PhysicsVolume.TerminalVelocity` absent; UNVERIFIED).
pub const DEFAULT_TERMINAL_VELOCITY: f32 = 4000.0;
/// Fallback physics-volume fluid friction while falling (`PhysicsVolume.FluidFriction` absent; UNVERIFIED).
const DEFAULT_FLUID_FRICTION: f32 = 0.3;
/// Fallback horizontal air control factor (`Pawn.AirControl` absent; UNVERIFIED).
const DEFAULT_AIR_CONTROL: f32 = 0.11;
/// Fallback capsule radius, uu, when `CylinderComponent`/`CollisionRadius` is absent (UNVERIFIED).
pub const DEFAULT_CAPSULE_RADIUS: f32 = 42.0;
/// Fallback capsule half-height, uu, when `CylinderComponent`/`CollisionHeight` is absent (UNVERIFIED).
pub const DEFAULT_CAPSULE_HALF_HEIGHT: f32 = 80.0;
/// Minimum non-degenerate capsule extent (radius or half-height), uu (UNVERIFIED host safety clamp).
pub const MIN_CAPSULE_EXTENT: f32 = 0.1;
/// Maximum capsule extent (radius or half-height), uu, preventing coordinate overflow (UNVERIFIED host safety clamp).
pub const MAX_CAPSULE_EXTENT: f32 = 10_000.0;
/// Maximum `MaxStepHeight`, uu, preventing floor-snap probe overflow (UNVERIFIED host safety clamp).
pub const MAX_SAFE_STEP_HEIGHT: f32 = 10_000.0;
/// Maximum effective gravity acceleration magnitude, uu/s^2 (UNVERIFIED host safety clamp).
pub const MAX_SAFE_GRAVITY_Z: f32 = 100_000.0;
/// Maximum `TerminalVelocity`, uu/s (UNVERIFIED host safety clamp).
pub const MAX_SAFE_TERMINAL_VELOCITY: f32 = 100_000.0;
/// Minimum unit-normal Z required for walkable floors/ramps so degenerate zero normals never qualify (UNVERIFIED).
const MIN_WALKABLE_NORMAL_Z: f32 = 1e-4;
/// Extra downward floor-snap probe margin beyond `MaxStepHeight`, uu (host tuning; UNVERIFIED).
const FLOOR_SNAP_EXTRA: f32 = 2.0;
/// `Mesh.RootMotionMode == RMM_Accel` (section 4).
const RMM_ACCEL: u8 = 3;
/// `ActiveSpecialNavMeshMove == GBXNAVSPECIALMOVE_ForceMoveToDestination` (section 4).
const SPECIAL_MOVE_REGULAR_WALKING: u8 = 2;
/// `WillowNavigationHandle.FixMode == PathFix_Failed` (4: skips `UpdateAnchor(false)`, section 4).
const FIX_MODE_SKIP_UPDATE_ANCHOR: u8 = 4;

const HALF_TURN: f64 = 32768.0;

// ---------------------------------------------------------------------------------------------------------------
// Pluggable 3D World Collision Backend (zero extra crate dependencies; UNVERIFIED host interface)
// ---------------------------------------------------------------------------------------------------------------

/// Result of a 3D vertical-capsule sweep against world collision geometry (`UNVERIFIED` host interface).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CapsuleSweepHit {
    /// Fraction of the sweep completed (`0.0..=1.0`; `1.0` when unobstructed).
    pub fraction: f32,
    /// Ending capsule center after the sweep (stopped short of impact surface by the backend's skin margin).
    pub end: [f32; 3],
    /// Unit surface normal at the point of impact (`[0.0, 0.0, 0.0]` when `hit == false`).
    pub normal: [f32; 3],
    /// True when the sweep impacted solid geometry before reaching `start + delta`.
    pub hit: bool,
    /// True when the sweep started penetrating solid geometry.
    pub start_penetrating: bool,
}

/// Result of a downward floor probe beneath a vertical capsule (`UNVERIFIED` host interface).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FloorTraceHit {
    /// World-space Z height of the supporting floor surface (so resting capsule center Z is `floor_z + half_height`).
    pub floor_z: f32,
    /// Unit surface normal of the hit floor.
    pub normal: [f32; 3],
    /// True when the provider considers the surface walkable (physics also checks the pawn's `WalkableFloorZ`).
    pub walkable: bool,
}

/// Pluggable 3D world collision backend stored in a [`Vm`] service slot so `ow-world` executes real 3D
/// `physWalking`, `physFalling`, and `physNavMeshWalking` without depending on `ow-assets`
/// (`UNVERIFIED` host interface).
pub trait WorldCollisionProvider: Send + Sync {
    /// Sweeps a vertical capsule of `(radius, half_height)` from `start` by `delta`.
    fn sweep_capsule(&self, start: [f32; 3], delta: [f32; 3], radius: f32, half_height: f32) -> CapsuleSweepHit;

    /// Traces downward from `origin` by up to `max_drop` to locate supporting floor geometry.
    fn find_floor(&self, origin: [f32; 3], radius: f32, half_height: f32, max_drop: f32) -> Option<FloorTraceHit>;

    /// Returns `true` if a vertical capsule of `(radius, half_height)` at `center` penetrates world geometry.
    fn encroaches_world(&self, center: [f32; 3], radius: f32, half_height: f32) -> bool;
}

/// VM service slot holding the optional [`WorldCollisionProvider`].
#[derive(Clone, Default)]
pub struct WorldCollisionService {
    provider: Option<Arc<dyn WorldCollisionProvider>>,
}

/// Installs (or replaces) a [`WorldCollisionProvider`] on `vm` (`ParityMode::Off` only; no-op in
/// `ParityMode::Reference` so Reference remains write-free and invariant).
pub fn install_world_collision_provider(
    vm: &mut Vm,
    provider: Arc<dyn WorldCollisionProvider>,
) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    let svc = match vm.service::<WorldCollisionService>() {
        Some(s) => s,
        None => vm.add_service(WorldCollisionService::default())?,
    };
    let mut guard = svc
        .try_borrow_mut()
        .map_err(|_| VmError::ServiceBorrowed("ow_world::world::physics::WorldCollisionService"))?;
    guard.provider = Some(provider);
    Ok(())
}

/// Clears any installed [`WorldCollisionProvider`] on `vm` (`ParityMode::Off` only; no-op in `Reference`).
pub fn clear_world_collision_provider(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    if let Some(svc) = vm.service::<WorldCollisionService>() {
        let mut guard = svc
            .try_borrow_mut()
            .map_err(|_| VmError::ServiceBorrowed("ow_world::world::physics::WorldCollisionService"))?;
        guard.provider = None;
    }
    Ok(())
}

/// Returns the installed [`WorldCollisionProvider`] when in `ParityMode::Off`, or `None` in
/// `ParityMode::Reference` or when no provider is installed.
pub fn world_collision_provider(vm: &Vm) -> Option<Arc<dyn WorldCollisionProvider>> {
    if vm.parity != ParityMode::Off {
        return None;
    }
    let svc = vm.service::<WorldCollisionService>()?;
    svc.try_borrow().ok().and_then(|g| g.provider.as_ref().map(Arc::clone))
}

fn script(what: &str, message: impl Into<String>) -> VmError {
    VmError::Script { function: what.to_string(), message: format!("{what}: {}", message.into()) }
}

fn class_path(vm: &Vm, o: ObjRef) -> String {
    vm.space
        .heap
        .get(o)
        .ok()
        .and_then(|x| vm.space.classes.get_layout(x.class))
        .map_or_else(String::new, |l| l.path().to_string())
}

fn require_resident(vm: &Vm, o: ObjRef, what: &str, label: &str) -> Result<(), VmError> {
    let x = vm.space.heap.get(o)?;
    let undefined = vm.space.classes.get_layout(x.class).is_none_or(|l| !l.is_defined());
    let short = vm.space.classes.get_layout(x.class).is_some_and(|l| x.slots.len() < l.slot_count() as usize);
    if undefined || vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || short {
        return Err(NotYet::not_ported(format!("{what}: {label} is not resident (a load is a write)"), RECORD).into());
    }
    Ok(())
}

fn scalar_prop_opt(
    vm: &Vm,
    o: ObjRef,
    name: &str,
    what: &str,
) -> Result<Option<(PropId, PropKind, Value)>, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let Some(prop) = vm.space.prop(class, name) else {
        return Ok(None);
    };
    let decl = vm
        .space
        .classes
        .decl(prop)
        .ok_or_else(|| script(what, format!("{name} has no declaration")))?;
    if decl.array_dim != 1 {
        return Err(script(what, format!("{name} has array_dim {}, expected scalar (1)", decl.array_dim)));
    }
    if vm.defs.is_skipped_or_inherited(&vm.space, o, prop) {
        return Err(NotYet::not_read(
            format!("{what}: {}.{name} was skipped on decode (tainted default)", class_path(vm, o)),
            RECORD,
        )
        .into());
    }
    let val = vm.space.read(o, PropAddr::scalar(prop))?.clone();
    Ok(Some((prop, decl.kind.clone(), val)))
}

fn req_prop(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, PropKind, Value), VmError> {
    scalar_prop_opt(vm, o, name, what)?
        .ok_or_else(|| script(what, format!("{} declares no {name}", class_path(vm, o))))
}

fn opt_bool(vm: &Vm, o: ObjRef, name: &str, default: bool, what: &str) -> Result<bool, VmError> {
    match scalar_prop_opt(vm, o, name, what)? {
        None => Ok(default),
        Some((_, PropKind::Bool, Value::Bool(b))) => Ok(b),
        Some((_, k, _)) => Err(script(what, format!("{name} is {}, expected bool", k.kind_name()))),
    }
}

fn opt_byte(vm: &Vm, o: ObjRef, name: &str, default: u8, what: &str) -> Result<u8, VmError> {
    match scalar_prop_opt(vm, o, name, what)? {
        None => Ok(default),
        Some((_, PropKind::Byte { .. }, Value::Byte(b))) => Ok(b),
        Some((_, k, _)) => Err(script(what, format!("{name} is {}, expected byte", k.kind_name()))),
    }
}

fn opt_float(vm: &Vm, o: ObjRef, name: &str, default: f32, what: &str) -> Result<f32, VmError> {
    match scalar_prop_opt(vm, o, name, what)? {
        None => Ok(default),
        Some((_, PropKind::Float | PropKind::FloatAttribute, Value::Float(f))) if f.is_finite() => Ok(f),
        Some((_, PropKind::Float | PropKind::FloatAttribute, Value::Float(_))) => {
            Err(script(what, format!("{name} is not finite")))
        }
        Some((_, k, _)) => Err(script(what, format!("{name} is {}, expected float", k.kind_name()))),
    }
}

fn opt_object(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<ObjRef>, VmError> {
    match scalar_prop_opt(vm, o, name, what)? {
        None => Ok(None),
        Some((_, PropKind::Object { .. }, Value::Object(r))) => Ok(r),
        Some((_, k, _)) => Err(script(what, format!("{name} is {}, expected object", k.kind_name()))),
    }
}

fn opt_object_prop(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<PropId>, VmError> {
    match scalar_prop_opt(vm, o, name, what)? {
        None => Ok(None),
        Some((p, PropKind::Object { .. }, _)) => Ok(Some(p)),
        Some((_, k, _)) => Err(script(what, format!("{name} is {}, expected object", k.kind_name()))),
    }
}

fn struct_field_checked<'a>(
    space: &'a ObjectSpace,
    v: &'a Value,
    name: &str,
    what: &str,
) -> Result<(&'a Value, &'a PropKind), VmError> {
    let s = v.as_struct().ok_or_else(|| script(what, format!("{name}: container is not a struct")))?;
    let layout = space
        .classes
        .struct_layout(s.ty)
        .ok_or_else(|| script(what, format!("{name}: missing struct layout")))?;
    let id = space
        .names
        .find(name)
        .ok_or_else(|| script(what, format!("struct missing field {name}")))?;
    let (entry, decl) = layout
        .field(id)
        .ok_or_else(|| script(what, format!("struct layout missing field {name}")))?;
    if decl.array_dim != 1 {
        return Err(script(what, format!("struct field {name} has array_dim {}", decl.array_dim)));
    }
    let idx = usize::try_from(entry).map_err(|_| script(what, format!("struct field {name} index out of range")))?;
    let val = s
        .fields
        .get(idx)
        .ok_or_else(|| script(what, format!("struct missing slot {idx} for {name}")))?;
    Ok((val, &decl.kind))
}

fn read_vec3_value(space: &ObjectSpace, v: &Value, label: &str, what: &str) -> Result<[f32; 3], VmError> {
    let mut out = [0.0f32; 3];
    for (slot, axis) in out.iter_mut().zip(["X", "Y", "Z"]) {
        let (fv, fk) = struct_field_checked(space, v, axis, what)?;
        match (fk, fv) {
            (PropKind::Float, Value::Float(f)) if f.is_finite() => *slot = *f,
            (PropKind::Float, Value::Float(_)) => return Err(script(what, format!("{label}.{axis} is not finite"))),
            _ => return Err(script(what, format!("{label}.{axis} is not a scalar float"))),
        }
    }
    Ok(out)
}

fn read_vec3_prop(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, [f32; 3]), VmError> {
    let (prop, kind, val) = req_prop(vm, o, name, what)?;
    if !matches!(kind, PropKind::Struct(_)) {
        return Err(script(what, format!("{name} is {}, expected Vector struct", kind.kind_name())));
    }
    let xyz = read_vec3_value(&vm.space, &val, name, what)?;
    Ok((prop, xyz))
}

fn opt_vec3_prop(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<(PropId, [f32; 3])>, VmError> {
    let Some((prop, kind, val)) = scalar_prop_opt(vm, o, name, what)? else {
        return Ok(None);
    };
    if !matches!(kind, PropKind::Struct(_)) {
        return Err(script(what, format!("{name} is {}, expected Vector struct", kind.kind_name())));
    }
    let xyz = read_vec3_value(&vm.space, &val, name, what)?;
    Ok(Some((prop, xyz)))
}

fn read_rotator_value(space: &ObjectSpace, v: &Value, label: &str, what: &str) -> Result<Rotator, VmError> {
    let mut vals = [0i32; 3];
    for (slot, axis) in vals.iter_mut().zip(["Pitch", "Yaw", "Roll"]) {
        let (fv, fk) = struct_field_checked(space, v, axis, what)?;
        match (fk, fv) {
            (PropKind::Int, Value::Int(n)) => *slot = *n,
            _ => return Err(script(what, format!("{label}.{axis} is not a scalar int"))),
        }
    }
    Ok(Rotator::new(vals[0], vals[1], vals[2]))
}

fn read_rotator_prop(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, Rotator), VmError> {
    let (prop, kind, val) = req_prop(vm, o, name, what)?;
    if !matches!(kind, PropKind::Struct(_)) {
        return Err(script(what, format!("{name} is {}, expected Rotator struct", kind.kind_name())));
    }
    let rot = read_rotator_value(&vm.space, &val, name, what)?;
    Ok((prop, rot))
}

fn write_vec3_prop(space: &mut ObjectSpace, o: ObjRef, prop: PropId, xyz: [f32; 3], what: &str) -> Result<(), VmError> {
    if !xyz.iter().all(|v| v.is_finite()) {
        return Err(script(what, "refusing to write non-finite vector"));
    }
    let old = space.read(o, PropAddr::scalar(prop))?.clone();
    let s = old.as_struct().ok_or_else(|| script(what, "vector property is not a struct"))?;
    let layout = space
        .classes
        .struct_layout(s.ty)
        .ok_or_else(|| script(what, "vector property has no struct layout"))?;
    let mut fields = s.fields.clone();
    for (axis, val) in ["X", "Y", "Z"].iter().zip(xyz) {
        let id = space.names.find(axis).ok_or_else(|| script(what, format!("Vector missing {axis}")))?;
        let (entry, _) = layout.field(id).ok_or_else(|| script(what, format!("Vector layout missing {axis}")))?;
        let idx = usize::try_from(entry).map_err(|_| script(what, format!("Vector {axis} index out of range")))?;
        let slot = fields.get_mut(idx).ok_or_else(|| script(what, format!("Vector slot {idx} missing")))?;
        *slot = Value::Float(val);
    }
    let ty = s.ty;
    space.write(o, PropAddr::scalar(prop), Value::Struct(Rc::new(StructValue { ty, fields })))?;
    Ok(())
}

fn write_rotator_prop(
    space: &mut ObjectSpace,
    o: ObjRef,
    prop: PropId,
    r: Rotator,
    what: &str,
) -> Result<(), VmError> {
    let old = space.read(o, PropAddr::scalar(prop))?.clone();
    let s = old.as_struct().ok_or_else(|| script(what, "rotator property is not a struct"))?;
    let layout = space
        .classes
        .struct_layout(s.ty)
        .ok_or_else(|| script(what, "rotator property has no struct layout"))?;
    let mut fields = s.fields.clone();
    for (axis, val) in ["Pitch", "Yaw", "Roll"].iter().zip([r.pitch, r.yaw, r.roll]) {
        let id = space.names.find(axis).ok_or_else(|| script(what, format!("Rotator missing {axis}")))?;
        let (entry, _) = layout.field(id).ok_or_else(|| script(what, format!("Rotator layout missing {axis}")))?;
        let idx = usize::try_from(entry).map_err(|_| script(what, format!("Rotator {axis} index out of range")))?;
        let slot = fields.get_mut(idx).ok_or_else(|| script(what, format!("Rotator slot {idx} missing")))?;
        *slot = Value::Int(val);
    }
    let ty = s.ty;
    space.write(o, PropAddr::scalar(prop), Value::Struct(Rc::new(StructValue { ty, fields })))?;
    Ok(())
}

fn is_a(vm: &Vm, o: ObjRef, path: &str) -> Result<bool, VmError> {
    let class = vm.space.heap.get(o)?.class;
    Ok(vm.space.classes.by_path(path).is_some_and(|base| vm.space.classes.is_child_of(class, base)))
}

// ---------------------------------------------------------------------------------------------------------------
// Rotation math (UE3 row-vector left-handed Z-up frame, using ow_core::num choke points)
// ---------------------------------------------------------------------------------------------------------------

fn normalize_axis(angle: i32) -> i32 {
    let low = angle & 0xFFFF;
    if low > 32767 { low - 65536 } else { low }
}

fn axis_radians(units: i32) -> f64 {
    f64::from(normalize_axis(units)) * (std::f64::consts::PI / HALF_TURN)
}

/// UE3 rotator to 3x3 row-vector rotation matrix (`X` forward, `Y` right, `Z` up), wrapping angles modulo 65536.
pub fn rotator_axes(r: Rotator) -> [[f64; 3]; 3] {
    let (p, y, rl) = (axis_radians(r.pitch), axis_radians(r.yaw), axis_radians(r.roll));
    let (sp, cp) = (sin_f64(p), cos_f64(p));
    let (sy, cy) = (sin_f64(y), cos_f64(y));
    let (sr, cr) = (sin_f64(rl), cos_f64(rl));
    [
        [cp * cy, cp * sy, sp],
        [sr * sp * cy - cr * sy, sr * sp * sy + cr * cy, -sr * cp],
        [-(cr * sp * cy + sr * sy), cy * sr - cr * sp * sy, cr * cp],
    ]
}

fn mul_mat3(a: &[[f64; 3]; 3], b: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut out = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            out[i][j] = a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j];
        }
    }
    out
}

fn units_nearest(rad: f64) -> i32 {
    normalize_axis(trunc_i64_wrap_i32(round_half_even(rad * (HALF_TURN / std::f64::consts::PI))))
}

fn rotator_from_axes(m: &[[f64; 3]; 3]) -> Option<Rotator> {
    let norm = |row: [f64; 3]| -> Option<[f64; 3]> {
        let len = sqrt_f64(row[0] * row[0] + row[1] * row[1] + row[2] * row[2]);
        (len.is_finite() && len > 0.0).then(|| [row[0] / len, row[1] / len, row[2] / len])
    };
    let (x, y, z) = (norm(m[0])?, norm(m[1])?, norm(m[2])?);
    let yaw = atan2_f64(x[1], x[0]);
    let pitch = atan2_f64(x[2], sqrt_f64(x[0] * x[0] + x[1] * x[1]));
    let (sy, cy) = (sin_f64(yaw), cos_f64(yaw));
    let free_right = [-sy, cy];
    let roll = atan2_f64(
        z[0] * free_right[0] + z[1] * free_right[1],
        y[0] * free_right[0] + y[1] * free_right[1],
    );
    Some(Rotator::new(units_nearest(pitch), units_nearest(yaw), units_nearest(roll)))
}

/// Converts a row-vector rotation matrix `m` (`v' = v * m`) to a unit quaternion `(x, y, z, w)`.
pub fn axes_to_quat(m: &[[f64; 3]; 3]) -> [f64; 4] {
    // Column-vector equivalent R = m^T: R[r][c] = m[c][r].
    let trace = m[0][0] + m[1][1] + m[2][2];
    let (x, y, z, w) = if trace > 0.0 {
        let s = sqrt_f64(trace + 1.0) * 2.0;
        ((m[1][2] - m[2][1]) / s, (m[2][0] - m[0][2]) / s, (m[0][1] - m[1][0]) / s, 0.25 * s)
    } else if m[0][0] > m[1][1] && m[0][0] > m[2][2] {
        let s = sqrt_f64(1.0 + m[0][0] - m[1][1] - m[2][2]) * 2.0;
        (0.25 * s, (m[0][1] + m[1][0]) / s, (m[0][2] + m[2][0]) / s, (m[1][2] - m[2][1]) / s)
    } else if m[1][1] > m[2][2] {
        let s = sqrt_f64(1.0 + m[1][1] - m[0][0] - m[2][2]) * 2.0;
        ((m[0][1] + m[1][0]) / s, 0.25 * s, (m[1][2] + m[2][1]) / s, (m[2][0] - m[0][2]) / s)
    } else {
        let s = sqrt_f64(1.0 + m[2][2] - m[0][0] - m[1][1]) * 2.0;
        ((m[0][2] + m[2][0]) / s, (m[1][2] + m[2][1]) / s, 0.25 * s, (m[0][1] - m[1][0]) / s)
    };
    let len = sqrt_f64(x * x + y * y + z * z + w * w);
    if len.is_finite() && len > 0.0 {
        [x / len, y / len, z / len, w / len]
    } else {
        [0.0, 0.0, 0.0, 1.0]
    }
}

/// Computes `Actor.AngularVelocity` from `(old_rot, new_rot, dt)` per section 2 (UNVERIFIED in game):
/// zero if `old_rot == new_rot` component-wise or `dt == 0.0`; else builds the rotation matrix of
/// `DeltaRot = new_rot - old_rot`, converts to a quaternion, extracts axis-angle in radians, and divides by `dt`.
pub fn compute_angular_velocity(old_rot: Rotator, new_rot: Rotator, dt: f32) -> [f32; 3] {
    if old_rot == new_rot || dt <= 0.0 {
        return [0.0, 0.0, 0.0];
    }
    let delta = Rotator::new(
        new_rot.pitch.wrapping_sub(old_rot.pitch),
        new_rot.yaw.wrapping_sub(old_rot.yaw),
        new_rot.roll.wrapping_sub(old_rot.roll),
    );
    let m = rotator_axes(delta);
    let mut q = axes_to_quat(&m);
    if q[3] < 0.0 {
        q = [-q[0], -q[1], -q[2], -q[3]];
    }
    let sin_half = sqrt_f64(q[0] * q[0] + q[1] * q[1] + q[2] * q[2]);
    if !sin_half.is_finite() || sin_half < 1e-8 {
        return [0.0, 0.0, 0.0];
    }
    let angle = 2.0 * atan2_f64(sin_half, q[3]);
    let scale = (angle / sin_half) / f64::from(dt);
    let out = [(q[0] * scale) as f32, (q[1] * scale) as f32, (q[2] * scale) as f32];
    if out.iter().all(|v| v.is_finite()) { out } else { [0.0, 0.0, 0.0] }
}

// ---------------------------------------------------------------------------------------------------------------
// Section 2: `PHYS_Rotating` (`Actor.performPhysics` + `Actor.physicsRotation`)
// ---------------------------------------------------------------------------------------------------------------

struct RigidChildUpdate {
    child: ObjRef,
    loc_prop: PropId,
    new_loc: [f32; 3],
    rot_prop: PropId,
    new_rot: Rotator,
}

/// Executes `Actor.performPhysics` + `Actor.physicsRotation` for `PHYS_Rotating` in `ParityMode::Off`
/// (`NATIVE_HOST_TICK1_PHYSICS_AND_MATINEE.md` section 2, UNVERIFIED in game).
/// Refuses write-free in `ParityMode::Reference`.
pub fn perform_physics_rotating(vm: &mut Vm, actor: ObjRef, dt: f32) -> Result<(), VmError> {
    const WHAT: &str = "Actor.performPhysics(PHYS_Rotating)";
    if vm.parity != ParityMode::Off {
        return Err(NotYet::not_ported(
            "Actor.performPhysics (PHYS_Rotating) under ParityMode::Reference",
            RECORD,
        )
        .into());
    }
    if !(dt.is_finite() && dt >= 0.0) {
        return Err(script(
            WHAT,
            format!("delta must be finite and not negative, got {}", ow_core::fmt::fmt_g(f64::from(dt), 9)),
        ));
    }
    require_resident(vm, actor, WHAT, "actor")?;
    if is_destroyed(&vm.space, actor)? {
        return Ok(());
    }

    // Section 2: `Pawn.startNewPhysics` does not support `PHYS_Rotating`; its default branch calls `SetPhysics(PHYS_None)`.
    if is_a(vm, actor, "Engine.Pawn")? {
        if dt < MIN_PHYSICS_DT {
            return Ok(());
        }
        return crate::world::set_physics::run_native(vm, actor, PHYS_NONE);
    }

    let phys_name = actors::physics(&vm.space, actor)?;
    if matches!(phys_name.as_str(), "PHYS_None" | "PHYS_Interpolating" | "PHYS_RigidBody") {
        return Ok(());
    }

    // Post-switch rotation gate (section 2): low-16-bit bitwise OR of `RotationRate` must be non-zero.
    let (_, rate) = read_rotator_prop(vm, actor, "RotationRate", WHAT)?;
    if ((rate.pitch | rate.yaw | rate.roll) & 65535) == 0 {
        return Ok(());
    }

    // Actor.physicsRotation preflight (all reads and checks before any write).
    let (rot_prop, old_rot) = read_rotator_prop(vm, actor, "Rotation", WHAT)?;
    let ang_vel_prop = opt_vec3_prop(vm, actor, "AngularVelocity", WHAT)?.map(|(p, _)| p);

    let d_pitch = trunc_i32((rate.pitch as f32) * dt);
    let d_yaw = trunc_i32((rate.yaw as f32) * dt);
    let d_roll = trunc_i32((rate.roll as f32) * dt);
    // No wrap or 16-bit mask applied to `NewRot` (section 2).
    let new_rot = Rotator::new(
        old_rot.pitch.wrapping_add(d_pitch),
        old_rot.yaw.wrapping_add(d_yaw),
        old_rot.roll.wrapping_add(d_roll),
    );

    // Intentional asymmetry in binary: compare unmasked `NewRot` against low-16-bit masked `OldRot`.
    let changed = new_rot.pitch != (old_rot.pitch & 65535)
        || new_rot.yaw != (old_rot.yaw & 65535)
        || new_rot.roll != (old_rot.roll & 65535);

    let b_static = opt_bool(vm, actor, "bStatic", false, WHAT)?;
    let b_movable = opt_bool(vm, actor, "bMovable", true, WHAT)?;
    let can_move = changed && !b_static && b_movable;

    let mut rigid_children = Vec::new();
    if can_move {
        let collide_actors = opt_bool(vm, actor, "bCollideActors", false, WHAT)?;
        let encroach = opt_bool(vm, actor, "bCollideAsEncroacher", false, WHAT)?;
        let no_encroach = opt_bool(vm, actor, "bNoEncroachCheck", false, WHAT)?;
        if collide_actors && encroach && !no_encroach {
            return Err(NotYet::layer_absent(
                "Actor.MoveActor CheckEncroachment for a colliding encroacher during PHYS_Rotating",
                "collision (world encroachment geometry)",
                RECORD,
            )
            .into());
        }

        // Preflight Attached children (section 2 & section 3 step 5).
        if let Some((_, PropKind::Array(_), Value::Array(attached))) = scalar_prop_opt(vm, actor, "Attached", WHAT)? {
            let live_children: Vec<ObjRef> = attached
                .iter()
                .filter_map(|v| match v {
                    Value::Object(Some(c)) => Some(*c),
                    _ => None,
                })
                .filter(|&c| !is_destroyed(&vm.space, c).unwrap_or(true))
                .collect();
            if !live_children.is_empty() {
                let (_, parent_loc) = read_vec3_prop(vm, actor, "Location", WHAT)?;
                let parent_axes = rotator_axes(new_rot);
                for child in live_children {
                    require_resident(vm, child, WHAT, "Attached child")?;
                    // Skeletal bone/socket attachments update with the skeletal mesh component, skipped here.
                    if opt_object(vm, child, "BaseSkelComponent", WHAT)?.is_some() {
                        continue;
                    }
                    let child_interp = actors::physics(&vm.space, child)?.as_str() == "PHYS_Interpolating";
                    let child_hard = opt_bool(vm, child, "bHardAttach", false, WHAT)?;
                    let child_block = opt_bool(vm, child, "bBlockActors", false, WHAT)?;
                    if child_interp || (child_hard && !child_block) {
                        let (_, rel_loc) = read_vec3_prop(vm, child, "RelativeLocation", WHAT)?;
                        let (_, rel_rot) = read_rotator_prop(vm, child, "RelativeRotation", WHAT)?;
                        let ignore_base_rot = opt_bool(vm, child, "bIgnoreBaseRotation", false, WHAT)?;
                        let (loc_prop, _) = read_vec3_prop(vm, child, "Location", WHAT)?;
                        let (c_rot_prop, cur_rot) = read_rotator_prop(vm, child, "Rotation", WHAT)?;
                        let rl = [f64::from(rel_loc[0]), f64::from(rel_loc[1]), f64::from(rel_loc[2])];
                        let world_off = [
                            rl[0] * parent_axes[0][0] + rl[1] * parent_axes[1][0] + rl[2] * parent_axes[2][0],
                            rl[0] * parent_axes[0][1] + rl[1] * parent_axes[1][1] + rl[2] * parent_axes[2][1],
                            rl[0] * parent_axes[0][2] + rl[1] * parent_axes[1][2] + rl[2] * parent_axes[2][2],
                        ];
                        let new_loc = [
                            (f64::from(parent_loc[0]) + world_off[0]) as f32,
                            (f64::from(parent_loc[1]) + world_off[1]) as f32,
                            (f64::from(parent_loc[2]) + world_off[2]) as f32,
                        ];
                        if !new_loc.iter().all(|v| v.is_finite()) {
                            return Err(script(WHAT, "attached child location became non-finite"));
                        }
                        let new_child_rot = if ignore_base_rot {
                            cur_rot
                        } else {
                            let composed = mul_mat3(&rotator_axes(rel_rot), &parent_axes);
                            rotator_from_axes(&composed).ok_or_else(|| {
                                script(WHAT, "attached child composed rotation matrix is degenerate")
                            })?
                        };
                        rigid_children.push(RigidChildUpdate {
                            child,
                            loc_prop,
                            new_loc,
                            rot_prop: c_rot_prop,
                            new_rot: new_child_rot,
                        });
                    } else {
                        return Err(NotYet::not_read(
                            "Actor.MoveActor non-rigid Attached child update during PHYS_Rotating",
                            RECORD,
                        )
                        .into());
                    }
                }
            }
        }
    }

    let ang_vel = compute_angular_velocity(old_rot, new_rot, dt);

    // Commit phase (preflight passed; track writes so any unexpected failure carries partial-writes prefix).
    let mark = WriteMark::now(vm);
    if can_move {
        write_rotator_prop(&mut vm.space, actor, rot_prop, new_rot, WHAT).map_err(|e| mark.mark_all(vm, e))?;
        for u in rigid_children {
            write_vec3_prop(&mut vm.space, u.child, u.loc_prop, u.new_loc, WHAT).map_err(|e| mark.mark_all(vm, e))?;
            write_rotator_prop(&mut vm.space, u.child, u.rot_prop, u.new_rot, WHAT)
                .map_err(|e| mark.mark_all(vm, e))?;
        }
    }
    if let Some(av_prop) = ang_vel_prop {
        write_vec3_prop(&mut vm.space, actor, av_prop, ang_vel, WHAT).map_err(|e| mark.mark_all(vm, e))?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------
// Section 4: `Pawn.physWalking` & `GearboxPawn.physNavMeshWalking`
// ---------------------------------------------------------------------------------------------------------------

enum WalkPlan {
    /// Controller-less fast path: zero `Acceleration` and `Velocity` and skip collision/floor traces.
    ZeroAndReturn {
        accel_prop: Option<PropId>,
        vel_prop: Option<PropId>,
    },
    /// Stationary fast path (`|Delta| < 0.0001` on `bWorldGeometry` base with unchanged `RelativeLocation`):
    /// write horizontal-integrated `Velocity`/`Acceleration` (Z zeroed) and skip `MoveActor` and `FindFloor`.
    StationaryFloorSkip {
        accel_prop: PropId,
        accel: [f32; 3],
        vel_prop: PropId,
        vel: [f32; 3],
    },
    /// 3D collision-backed walking/falling simulation step (`WorldCollisionProvider` installed, `ParityMode::Off`;
    /// UNVERIFIED host physics).
    Simulated3D {
        loc_prop: PropId,
        loc: [f32; 3],
        accel_prop: PropId,
        accel: [f32; 3],
        vel_prop: PropId,
        vel: [f32; 3],
        floor_prop: Option<PropId>,
        floor_normal: [f32; 3],
        phys_prop: PropId,
        final_physics: u8,
        base_prop: Option<PropId>,
        clear_base: bool,
    },
}

impl WalkPlan {
    fn final_physics(&self, default_mode: u8) -> u8 {
        match self {
            WalkPlan::Simulated3D { final_physics, .. } => *final_physics,
            _ => default_mode,
        }
    }
}

fn finite_vec3(v: [f32; 3]) -> bool {
    v.iter().all(|c| c.is_finite())
}

fn len_horiz_f64(v: [f32; 3]) -> f64 {
    sqrt_f64(f64::from(v[0]) * f64::from(v[0]) + f64::from(v[1]) * f64::from(v[1]))
}

fn len_3d_f64(v: [f32; 3]) -> f64 {
    sqrt_f64(
        f64::from(v[0]) * f64::from(v[0])
            + f64::from(v[1]) * f64::from(v[1])
            + f64::from(v[2]) * f64::from(v[2]),
    )
}

fn normalize_horiz(v: [f32; 3]) -> Option<[f32; 2]> {
    let len = len_horiz_f64(v);
    if !len.is_finite() || len <= 1e-6 {
        return None;
    }
    let out = [(f64::from(v[0]) / len) as f32, (f64::from(v[1]) / len) as f32];
    (out[0].is_finite() && out[1].is_finite()).then_some(out)
}

fn normalize_3d(v: [f32; 3]) -> Option<[f32; 3]> {
    let len = len_3d_f64(v);
    if !len.is_finite() || len <= 1e-6 {
        return None;
    }
    let out = [
        (f64::from(v[0]) / len) as f32,
        (f64::from(v[1]) / len) as f32,
        (f64::from(v[2]) / len) as f32,
    ];
    finite_vec3(out).then_some(out)
}

fn along_plane_3d(v: [f32; 3], n: [f32; 3]) -> [f32; 3] {
    let d = f64::from(v[0]) * f64::from(n[0])
        + f64::from(v[1]) * f64::from(n[1])
        + f64::from(v[2]) * f64::from(n[2]);
    [
        (f64::from(v[0]) - f64::from(n[0]) * d) as f32,
        (f64::from(v[1]) - f64::from(n[1]) * d) as f32,
        (f64::from(v[2]) - f64::from(n[2]) * d) as f32,
    ]
}

fn validate_sweep_hit(hit: CapsuleSweepHit, what: &str) -> Result<CapsuleSweepHit, VmError> {
    if !hit.fraction.is_finite() || !finite_vec3(hit.end) || !finite_vec3(hit.normal) {
        return Err(script(what, "collision provider returned non-finite sweep result"));
    }
    // Canonicalize unit impact normal so non-unit or degenerate normals from a provider cannot skew ramp
    // projections, walkable-floor checks, or wall-slide math (UNVERIFIED host safety guard).
    let normal = if hit.hit {
        normalize_3d(hit.normal).unwrap_or([0.0, 0.0, 0.0])
    } else {
        [0.0, 0.0, 0.0]
    };
    Ok(CapsuleSweepHit {
        fraction: hit.fraction.clamp(0.0, 1.0),
        normal,
        ..hit
    })
}

fn validate_floor_hit(hit: FloorTraceHit, what: &str) -> Result<FloorTraceHit, VmError> {
    if !hit.floor_z.is_finite() || !finite_vec3(hit.normal) {
        return Err(script(what, "collision provider returned non-finite floor result"));
    }
    // Normalize floor normal; reject degenerate zero/near-zero normals as non-walkable (UNVERIFIED host safety guard).
    match normalize_3d(hit.normal) {
        Some(unit) => Ok(FloorTraceHit {
            floor_z: hit.floor_z,
            normal: unit,
            walkable: hit.walkable,
        }),
        None => Ok(FloorTraceHit {
            floor_z: hit.floor_z,
            normal: [0.0, 0.0, 0.0],
            walkable: false,
        }),
    }
}

fn is_object_resident(vm: &Vm, o: ObjRef) -> bool {
    let Ok(x) = vm.space.heap.get(o) else {
        return false;
    };
    let defined = vm
        .space
        .classes
        .get_layout(x.class)
        .is_some_and(|l| l.is_defined() && x.slots.len() >= l.slot_count() as usize);
    defined && !vm.defs.is_unloaded(&vm.space, o) && !vm.defs.is_failed(&vm.space, o)
}

/// Reads positive finite `(radius, half_height)` from `CylinderComponent` / `CollisionComponent` (when resident)
/// or directly from `pawn`, falling back to `(DEFAULT_CAPSULE_RADIUS, DEFAULT_CAPSULE_HALF_HEIGHT)` and clamping to
/// `MIN_CAPSULE_EXTENT..=MAX_CAPSULE_EXTENT` (UNVERIFIED host safety bounds).
fn read_pawn_capsule(vm: &Vm, pawn: ObjRef, what: &str) -> Result<(f32, f32), VmError> {
    for comp_name in ["CylinderComponent", "CollisionComponent"] {
        if let Some(comp) = opt_object(vm, pawn, comp_name, what)?
            && is_object_resident(vm, comp)
        {
            let r = opt_float(vm, comp, "CollisionRadius", 0.0, what)?;
            let h = opt_float(vm, comp, "CollisionHeight", 0.0, what)?;
            if r > 0.0 && h > 0.0 {
                return Ok((
                    r.clamp(MIN_CAPSULE_EXTENT, MAX_CAPSULE_EXTENT),
                    h.clamp(MIN_CAPSULE_EXTENT, MAX_CAPSULE_EXTENT),
                ));
            }
        }
    }
    let r = opt_float(vm, pawn, "CollisionRadius", 0.0, what)?;
    let h = opt_float(vm, pawn, "CollisionHeight", 0.0, what)?;
    let radius = if r > 0.0 { r } else { DEFAULT_CAPSULE_RADIUS };
    let half_height = if h > 0.0 { h } else { DEFAULT_CAPSULE_HALF_HEIGHT };
    Ok((
        radius.clamp(MIN_CAPSULE_EXTENT, MAX_CAPSULE_EXTENT),
        half_height.clamp(MIN_CAPSULE_EXTENT, MAX_CAPSULE_EXTENT),
    ))
}

/// Reads `WorldInfo.WorldGravityZ` from `pawn.WorldInfo` or the world's `Actors` service when resident and non-zero,
/// falling back to [`DEFAULT_GRAVITY_Z`] (`-980.0` uu/s^2; UNVERIFIED).
fn read_world_gravity_z(vm: &Vm, pawn: ObjRef, what: &str) -> Result<f32, VmError> {
    let wi_opt = opt_object(vm, pawn, "WorldInfo", what)?.or_else(|| {
        vm.service::<actors::Actors>()
            .and_then(|a| a.try_borrow().ok().and_then(|g| g.world_info()))
    });
    if let Some(wi) = wi_opt
        && is_object_resident(vm, wi)
    {
        let g = opt_float(vm, wi, "WorldGravityZ", 0.0, what)?;
        if g != 0.0 {
            return Ok(g);
        }
    }
    Ok(DEFAULT_GRAVITY_Z)
}

/// Attempts a single UE3-style step-up over an obstacle up to `max_step_height` uu tall (UNVERIFIED host step-up):
/// sweep up by `max_step_height`, sweep across horizontally by `across`, probe downward with `find_floor`, and
/// confirm the landing surface is walkable and non-penetrating.
fn try_step_up_3d(
    provider: &dyn WorldCollisionProvider,
    start: [f32; 3],
    across: [f32; 3],
    radius: f32,
    half_height: f32,
    max_step_height: f32,
    walkable_floor_z: f32,
    what: &str,
) -> Result<Option<([f32; 3], [f32; 3])>, VmError> {
    let across_len = len_horiz_f64(across);
    if max_step_height <= 0.0 || across_len < f64::from(ZERO_MOVE_EPS) {
        return Ok(None);
    }
    let up = validate_sweep_hit(
        provider.sweep_capsule(start, [0.0, 0.0, max_step_height], radius, half_height),
        what,
    )?;
    let lifted = up.end[2] - start[2];
    if up.start_penetrating || !lifted.is_finite() || lifted <= 0.05 {
        return Ok(None);
    }
    let over = validate_sweep_hit(
        provider.sweep_capsule(up.end, [across[0], across[1], 0.0], radius, half_height),
        what,
    )?;
    if over.start_penetrating {
        return Ok(None);
    }
    let net_dx = over.end[0] - start[0];
    let net_dy = over.end[1] - start[1];
    let net_horiz = len_horiz_f64([net_dx, net_dy, 0.0]);
    if net_horiz < f64::from(ZERO_MOVE_EPS) || net_horiz < 0.25 * across_len.min(1.0) {
        return Ok(None);
    }
    let probe_drop = lifted + FLOOR_SNAP_EXTRA;
    if !probe_drop.is_finite() || probe_drop <= 0.0 {
        return Ok(None);
    }
    let Some(raw_floor) = provider.find_floor(over.end, radius, half_height, probe_drop) else {
        return Ok(None);
    };
    let floor = validate_floor_hit(raw_floor, what)?;
    if !floor.walkable || floor.normal[2] < walkable_floor_z || floor.normal[2] <= MIN_WALKABLE_NORMAL_Z {
        return Ok(None);
    }
    let target_z = floor.floor_z + half_height;
    if !target_z.is_finite() || target_z - start[2] > max_step_height + 0.5 {
        return Ok(None);
    }
    let candidate = [over.end[0], over.end[1], target_z];
    if !finite_vec3(candidate) || provider.encroaches_world(candidate, radius, half_height) {
        return Ok(None);
    }
    Ok(Some((candidate, floor.normal)))
}

/// 3D collision-backed `Pawn.physWalking` preflight simulation (`WorldCollisionProvider` installed,
/// `ParityMode::Off`; host physics tunings UNVERIFIED in the running game).
fn preflight_walking_3d(
    vm: &Vm,
    pawn: ObjRef,
    dt: f32,
    provider: &dyn WorldCollisionProvider,
    what: &str,
) -> Result<WalkPlan, VmError> {
    let controller = opt_object(vm, pawn, "Controller", what)?;
    let b_run_no_ctrl = opt_bool(vm, pawn, "bRunPhysicsWithNoController", false, what)?;
    if controller.is_none() && !b_run_no_ctrl {
        let accel_prop = opt_vec3_prop(vm, pawn, "Acceleration", what)?.map(|(p, _)| p);
        let vel_prop = opt_vec3_prop(vm, pawn, "Velocity", what)?.map(|(p, _)| p);
        return Ok(WalkPlan::ZeroAndReturn { accel_prop, vel_prop });
    }
    if let Some(ctrl) = controller {
        require_resident(vm, ctrl, what, "Pawn.Controller")?;
    }

    let (loc_prop, mut loc) = read_vec3_prop(vm, pawn, "Location", what)?;
    let (vel_prop, mut vel) = read_vec3_prop(vm, pawn, "Velocity", what)?;
    let (accel_prop, mut accel) = read_vec3_prop(vm, pawn, "Acceleration", what)?;
    let phys_prop = req_prop(vm, pawn, "Physics", what)?.0;
    let floor_opt = opt_vec3_prop(vm, pawn, "Floor", what)?;
    let floor_prop = floor_opt.map(|(p, _)| p);
    let mut floor_normal = floor_opt.map_or([0.0, 0.0, 1.0], |(_, n)| n);
    let base_prop = opt_object_prop(vm, pawn, "Base", what)?;

    let ground_speed = opt_float(vm, pawn, "GroundSpeed", 0.0, what)?;
    let accel_rate = opt_float(vm, pawn, "AccelRate", 0.0, what)?;
    let braking_decel = opt_float(vm, pawn, "BrakingDeceleration", 0.0, what)?.max(0.0);
    let max_step_height = opt_float(vm, pawn, "MaxStepHeight", DEFAULT_MAX_STEP_HEIGHT, what)?
        .clamp(0.0, MAX_SAFE_STEP_HEIGHT);
    let walkable_floor_z = opt_float(vm, pawn, "WalkableFloorZ", DEFAULT_WALKABLE_FLOOR_Z, what)?.clamp(0.0, 1.0);
    let (radius, half_height) = read_pawn_capsule(vm, pawn, what)?;

    let physics_volume = opt_object(vm, pawn, "PhysicsVolume", what)?;
    let mut friction = 8.0f32;
    let mut zone_vel: Option<[f32; 3]> = None;
    if let Some(pv) = physics_volume {
        require_resident(vm, pv, what, "Pawn.PhysicsVolume")?;
        friction = opt_float(vm, pv, "GroundFriction", 8.0, what)?.max(0.0);
        if opt_bool(vm, pv, "bVelocityAffectsWalking", false, what)? {
            zone_vel = Some(read_vec3_prop(vm, pv, "ZoneVelocity", what)?.1);
        }
    }

    vel[2] = 0.0;
    accel[2] = 0.0;
    // Clamp horizontal acceleration magnitude to `AccelRate` when declared and positive (UNVERIFIED).
    if accel_rate > 0.0 {
        let a_len = len_horiz_f64(accel);
        if a_len > f64::from(accel_rate) {
            let scale = f64::from(accel_rate) / a_len;
            accel[0] = (f64::from(accel[0]) * scale) as f32;
            accel[1] = (f64::from(accel[1]) * scale) as f32;
        }
    }

    let mut remaining = dt;
    let mut substeps = 0usize;
    let mut final_physics = PHYS_WALKING;

    while remaining > 0.0 && substeps < MAX_PHYSICS_SUBSTEPS {
        substeps += 1;
        let sub_dt = remaining.min(MAX_WALKING_SUBSTEP);
        remaining -= sub_dt;

        vel[2] = 0.0;
        let a_sq = f64::from(accel[0]) * f64::from(accel[0]) + f64::from(accel[1]) * f64::from(accel[1]);
        let v_sq = f64::from(vel[0]) * f64::from(vel[0]) + f64::from(vel[1]) * f64::from(vel[1]);
        if a_sq == 0.0 {
            if v_sq > 0.0 {
                let vlen = sqrt_f64(v_sq);
                let decel = f64::from(braking_decel) + vlen.max(100.0) * f64::from(friction);
                let new_len = (vlen - decel * f64::from(sub_dt)).max(0.0);
                let scale = new_len / vlen;
                vel[0] = (f64::from(vel[0]) * scale) as f32;
                vel[1] = (f64::from(vel[1]) * scale) as f32;
            }
        } else {
            vel[0] += accel[0] * sub_dt;
            vel[1] += accel[1] * sub_dt;
            let new_sq = f64::from(vel[0]) * f64::from(vel[0]) + f64::from(vel[1]) * f64::from(vel[1]);
            if ground_speed > 0.0 && new_sq > f64::from(ground_speed) * f64::from(ground_speed) {
                let scale = f64::from(ground_speed) / sqrt_f64(new_sq);
                vel[0] = (f64::from(vel[0]) * scale) as f32;
                vel[1] = (f64::from(vel[1]) * scale) as f32;
            }
        }
        if let Some(zv) = zone_vel {
            vel[0] += zv[0] * 25.0 * sub_dt;
            vel[1] += zv[1] * 25.0 * sub_dt;
        }
        if !finite_vec3(vel) {
            return Err(script(what, "integrated walking Velocity is not finite"));
        }

        // Horizontal 3D capsule sweep with ramp projection, step-up, and wall-slide.
        let mut move_rem = [vel[0] * sub_dt, vel[1] * sub_dt, 0.0];
        if !finite_vec3(move_rem) {
            return Err(script(what, "walking move delta is not finite"));
        }
        if move_rem[0].abs() >= ZERO_MOVE_EPS || move_rem[1].abs() >= ZERO_MOVE_EPS {
            let mut stepped = false;
            let mut slide_normals: Vec<[f32; 2]> = Vec::new();
            for _ in 0..MAX_SLIDE_ITERS {
                if len_3d_f64(move_rem) < f64::from(ZERO_MOVE_EPS) {
                    break;
                }
                let hit = validate_sweep_hit(
                    provider.sweep_capsule(loc, move_rem, radius, half_height),
                    what,
                )?;
                loc = hit.end;
                if !hit.hit {
                    break;
                }
                let remain_frac = (1.0 - hit.fraction).max(0.0);
                let left = [
                    move_rem[0] * remain_frac,
                    move_rem[1] * remain_frac,
                    move_rem[2] * remain_frac,
                ];
                if !finite_vec3(left) {
                    return Err(script(what, "walking remaining move delta is not finite"));
                }
                if hit.normal[2] >= walkable_floor_z && hit.normal[2] > MIN_WALKABLE_NORMAL_Z {
                    // Walkable ramp: redirect horizontal remainder along the ramp plane.
                    let rise = -(f64::from(hit.normal[0]) * f64::from(left[0])
                        + f64::from(hit.normal[1]) * f64::from(left[1]))
                        / f64::from(hit.normal[2]);
                    let next_rem = [left[0], left[1], rise as f32];
                    if !finite_vec3(next_rem) {
                        return Err(script(what, "ramp projection became non-finite"));
                    }
                    move_rem = next_rem;
                    continue;
                }
                // Try step-up over obstacles <= MaxStepHeight before sliding along as a wall.
                if !stepped && max_step_height > 0.0 {
                    stepped = true;
                    if let Some((stepped_loc, step_n)) = try_step_up_3d(
                        provider,
                        loc,
                        [left[0], left[1], 0.0],
                        radius,
                        half_height,
                        max_step_height,
                        walkable_floor_z,
                        what,
                    )? {
                        loc = stepped_loc;
                        floor_normal = step_n;
                        break;
                    }
                }
                // Wall slide: strip velocity and remaining displacement pushing into the wall normal.
                let Some(wall_n) = normalize_horiz(hit.normal) else {
                    break;
                };
                let into_rem = f64::from(left[0]) * f64::from(wall_n[0])
                    + f64::from(left[1]) * f64::from(wall_n[1]);
                let slide = [
                    (f64::from(left[0]) - f64::from(wall_n[0]) * into_rem) as f32,
                    (f64::from(left[1]) - f64::from(wall_n[1]) * into_rem) as f32,
                ];
                let corner_blocked = slide_normals.iter().any(|w| {
                    f64::from(slide[0]) * f64::from(w[0]) + f64::from(slide[1]) * f64::from(w[1]) < -1e-6
                });
                let into_vel = f64::from(vel[0]) * f64::from(wall_n[0])
                    + f64::from(vel[1]) * f64::from(wall_n[1]);
                if into_vel < 0.0 {
                    vel[0] = (f64::from(vel[0]) - f64::from(wall_n[0]) * into_vel) as f32;
                    vel[1] = (f64::from(vel[1]) - f64::from(wall_n[1]) * into_vel) as f32;
                }
                if !slide[0].is_finite() || !slide[1].is_finite() || !finite_vec3(vel) {
                    return Err(script(what, "walking wall-slide produced non-finite vector"));
                }
                if corner_blocked {
                    vel[0] = 0.0;
                    vel[1] = 0.0;
                    break;
                }
                slide_normals.push(wall_n);
                move_rem = [slide[0], slide[1], 0.0];
            }
        }

        // Downward floor check: snap onto walkable floor or transition to PHYS_Falling off a ledge.
        let max_drop = max_step_height + FLOOR_SNAP_EXTRA;
        if let Some(raw_floor) = provider.find_floor(loc, radius, half_height, max_drop) {
            let floor = validate_floor_hit(raw_floor, what)?;
            if floor.walkable && floor.normal[2] >= walkable_floor_z && floor.normal[2] > MIN_WALKABLE_NORMAL_Z {
                let snapped_z = floor.floor_z + half_height;
                if !snapped_z.is_finite() {
                    return Err(script(what, "snapped floor Z is not finite"));
                }
                loc[2] = snapped_z;
                floor_normal = floor.normal;
                vel[2] = 0.0;
            } else {
                final_physics = PHYS_FALLING;
                break;
            }
        } else {
            final_physics = PHYS_FALLING;
            break;
        }
    }

    if !finite_vec3(loc) || !finite_vec3(vel) || !finite_vec3(accel) {
        return Err(script(what, "3D walking step produced non-finite kinematics"));
    }

    Ok(WalkPlan::Simulated3D {
        loc_prop,
        loc,
        accel_prop,
        accel,
        vel_prop,
        vel,
        floor_prop,
        floor_normal,
        phys_prop,
        final_physics,
        base_prop,
        clear_base: final_physics == PHYS_FALLING,
    })
}

/// 3D collision-backed `Pawn.physFalling` preflight simulation (`WorldCollisionProvider` installed,
/// `ParityMode::Off`; host physics tunings UNVERIFIED in the running game).
fn preflight_falling_3d(
    vm: &Vm,
    pawn: ObjRef,
    dt: f32,
    provider: &dyn WorldCollisionProvider,
    what: &str,
) -> Result<WalkPlan, VmError> {
    if let Some(ctrl) = opt_object(vm, pawn, "Controller", what)? {
        require_resident(vm, ctrl, what, "Pawn.Controller")?;
    }

    let (loc_prop, mut loc) = read_vec3_prop(vm, pawn, "Location", what)?;
    let (vel_prop, mut vel) = read_vec3_prop(vm, pawn, "Velocity", what)?;
    let (accel_prop, accel) = read_vec3_prop(vm, pawn, "Acceleration", what)?;
    let phys_prop = req_prop(vm, pawn, "Physics", what)?.0;
    let floor_opt = opt_vec3_prop(vm, pawn, "Floor", what)?;
    let floor_prop = floor_opt.map(|(p, _)| p);
    let mut floor_normal = floor_opt.map_or([0.0, 0.0, 1.0], |(_, n)| n);
    let base_prop = opt_object_prop(vm, pawn, "Base", what)?;
    let landing_physics = match opt_byte(vm, pawn, "WalkingPhysics", PHYS_WALKING, what)? {
        PHYS_NAV_MESH_WALKING => PHYS_NAV_MESH_WALKING,
        _ => PHYS_WALKING,
    };

    let walkable_floor_z = opt_float(vm, pawn, "WalkableFloorZ", DEFAULT_WALKABLE_FLOOR_Z, what)?.clamp(0.0, 1.0);
    let air_control = opt_float(vm, pawn, "AirControl", DEFAULT_AIR_CONTROL, what)?.clamp(0.0, 1.0);
    let accel_rate = opt_float(vm, pawn, "AccelRate", 0.0, what)?.max(0.0);
    let gravity_scale = if scalar_prop_opt(vm, pawn, "GravityScale", what)?.is_some() {
        opt_float(vm, pawn, "GravityScale", 1.0, what)?
    } else {
        opt_float(vm, pawn, "CustomGravityScaling", 1.0, what)?
    };
    let world_gravity_z = read_world_gravity_z(vm, pawn, what)?;
    let raw_gravity_z = (f64::from(world_gravity_z) * f64::from(gravity_scale)) as f32;
    if !raw_gravity_z.is_finite() {
        return Err(script(what, "effective gravity acceleration is not finite"));
    }
    let gravity_z = raw_gravity_z.clamp(-MAX_SAFE_GRAVITY_Z, MAX_SAFE_GRAVITY_Z);

    let physics_volume = opt_object(vm, pawn, "PhysicsVolume", what)?;
    let mut fluid_friction = DEFAULT_FLUID_FRICTION;
    let mut terminal_velocity = DEFAULT_TERMINAL_VELOCITY;
    if let Some(pv) = physics_volume {
        require_resident(vm, pv, what, "Pawn.PhysicsVolume")?;
        fluid_friction = opt_float(vm, pv, "FluidFriction", DEFAULT_FLUID_FRICTION, what)?.max(0.0);
        let tv = opt_float(vm, pv, "TerminalVelocity", DEFAULT_TERMINAL_VELOCITY, what)?;
        if tv > 0.0 {
            terminal_velocity = tv.min(MAX_SAFE_TERMINAL_VELOCITY);
        }
    }

    let (radius, half_height) = read_pawn_capsule(vm, pawn, what)?;

    // Horizontal air acceleration scaled by AirControl and capped by AccelRate * AirControl when set (UNVERIFIED).
    let mut air_accel = [accel[0] * air_control, accel[1] * air_control, 0.0];
    if accel_rate > 0.0 {
        let cap = f64::from(accel_rate) * f64::from(air_control);
        let a_len = len_horiz_f64(air_accel);
        if a_len > cap && a_len > 0.0 {
            let scale = cap / a_len;
            air_accel[0] = (f64::from(air_accel[0]) * scale) as f32;
            air_accel[1] = (f64::from(air_accel[1]) * scale) as f32;
        }
    }

    let mut remaining = dt;
    let mut substeps = 0usize;
    let mut final_physics = PHYS_FALLING;

    while remaining > 0.0 && substeps < MAX_PHYSICS_SUBSTEPS {
        substeps += 1;
        let sub_dt = remaining.min(MAX_FALLING_SUBSTEP);
        remaining -= sub_dt;

        let damp = (1.0 - (f64::from(fluid_friction) * f64::from(sub_dt)).min(1.0)).max(0.0);
        vel[0] = (f64::from(vel[0]) * damp + f64::from(air_accel[0]) * f64::from(sub_dt)) as f32;
        vel[1] = (f64::from(vel[1]) * damp + f64::from(air_accel[1]) * f64::from(sub_dt)) as f32;
        vel[2] = (f64::from(vel[2]) * damp + f64::from(gravity_z) * f64::from(sub_dt)) as f32;

        // Clamp total velocity magnitude to TerminalVelocity (UNVERIFIED).
        let speed = len_3d_f64(vel);
        if speed > f64::from(terminal_velocity) && speed > 0.0 {
            let scale = f64::from(terminal_velocity) / speed;
            vel[0] = (f64::from(vel[0]) * scale) as f32;
            vel[1] = (f64::from(vel[1]) * scale) as f32;
            vel[2] = (f64::from(vel[2]) * scale) as f32;
        }
        if !finite_vec3(vel) {
            return Err(script(what, "integrated falling Velocity is not finite"));
        }

        let mut move_rem = [vel[0] * sub_dt, vel[1] * sub_dt, vel[2] * sub_dt];
        if !finite_vec3(move_rem) {
            return Err(script(what, "falling move delta is not finite"));
        }
        let mut landed = false;
        let mut slide_normals: Vec<[f32; 3]> = Vec::new();
        for _ in 0..MAX_SLIDE_ITERS {
            if len_3d_f64(move_rem) < 1e-6 {
                break;
            }
            let hit = validate_sweep_hit(
                provider.sweep_capsule(loc, move_rem, radius, half_height),
                what,
            )?;
            loc = hit.end;
            if !hit.hit {
                break;
            }
            if hit.normal[2] >= walkable_floor_z && hit.normal[2] > MIN_WALKABLE_NORMAL_Z {
                vel[2] = 0.0;
                floor_normal = hit.normal;
                final_physics = landing_physics;
                landed = true;
                break;
            }
            // Zero-length impact normal (e.g. `solid_block_brush` start-penetrating): break instead of
            // wasting the remaining slide iterations (UNVERIFIED).
            let Some(hit_n) = normalize_3d(hit.normal) else {
                break;
            };
            let remain_frac = (1.0 - hit.fraction).max(0.0);
            let left = [
                move_rem[0] * remain_frac,
                move_rem[1] * remain_frac,
                move_rem[2] * remain_frac,
            ];
            if !finite_vec3(left) {
                return Err(script(what, "falling remaining move delta is not finite"));
            }
            let slide = along_plane_3d(left, hit_n);
            let corner_blocked = slide_normals.iter().any(|w| {
                f64::from(slide[0]) * f64::from(w[0])
                    + f64::from(slide[1]) * f64::from(w[1])
                    + f64::from(slide[2]) * f64::from(w[2])
                    < -1e-6
            });
            let into = f64::from(vel[0]) * f64::from(hit_n[0])
                + f64::from(vel[1]) * f64::from(hit_n[1])
                + f64::from(vel[2]) * f64::from(hit_n[2]);
            if into < 0.0 {
                vel[0] = (f64::from(vel[0]) - f64::from(hit_n[0]) * into) as f32;
                vel[1] = (f64::from(vel[1]) - f64::from(hit_n[1]) * into) as f32;
                vel[2] = (f64::from(vel[2]) - f64::from(hit_n[2]) * into) as f32;
            }
            if !finite_vec3(slide) || !finite_vec3(vel) {
                return Err(script(what, "falling wall-slide produced non-finite vector"));
            }
            if corner_blocked {
                vel[0] = 0.0;
                vel[1] = 0.0;
                vel[2] = 0.0;
                break;
            }
            slide_normals.push(hit_n);
            move_rem = slide;
        }
        if landed {
            break;
        }
    }

    if !finite_vec3(loc) || !finite_vec3(vel) {
        return Err(script(what, "3D falling step produced non-finite kinematics"));
    }

    Ok(WalkPlan::Simulated3D {
        loc_prop,
        loc,
        accel_prop,
        accel,
        vel_prop,
        vel,
        floor_prop,
        floor_normal,
        phys_prop,
        final_physics,
        base_prop,
        clear_base: final_physics == PHYS_FALLING,
    })
}

fn fixed_turn(current: i32, desired: i32, delta_rate: i32) -> i32 {
    if delta_rate == 0 {
        return current & 65535;
    }
    let mut cur = current & 65535;
    let des = desired & 65535;
    if cur == des {
        return cur;
    }
    let step = delta_rate.saturating_abs();
    if cur > des {
        if cur - des < 32768 {
            cur -= (cur - des).min(step);
        } else {
            cur += (des + 65536 - cur).min(step);
        }
    } else if des - cur < 32768 {
        cur += (des - cur).min(step);
    } else {
        cur -= (cur + 65536 - des).min(step);
    }
    cur & 65535
}

enum PawnRotPlan {
    None,
    Rotate {
        rot_prop: PropId,
        new_rot: Rotator,
        ang_vel_prop: Option<PropId>,
        ang_vel: [f32; 3],
    },
}

fn preflight_pawn_entry(vm: &Vm, pawn: ObjRef, what: &str) -> Result<bool, VmError> {
    if !is_a(vm, pawn, "Engine.Pawn")? {
        return Err(NotYet::not_read(
            format!("{what}: non-Pawn actor {} in walking physics", class_path(vm, pawn)),
            RECORD,
        )
        .into());
    }
    // Root-motion early exit (section 4): Mesh != None && Mesh.RootMotionMode == RMM_Accel (3) && !bForceRegularVelocity.
    if !opt_bool(vm, pawn, "bForceRegularVelocity", false, what)?
        && let Some(mesh) = opt_object(vm, pawn, "Mesh", what)?
    {
        require_resident(vm, mesh, what, "Pawn.Mesh")?;
        if opt_byte(vm, mesh, "RootMotionMode", 0, what)? == RMM_ACCEL {
            return Ok(false);
        }
    }
    // Crouch/uncrouch cylinder resize check (section 4).
    let wants_crouch = opt_bool(vm, pawn, "bWantsToCrouch", false, what)?;
    let can_crouch = opt_bool(vm, pawn, "bCanCrouch", false, what)?;
    let is_crouched = opt_bool(vm, pawn, "bIsCrouched", false, what)?;
    let try_uncrouch = opt_bool(vm, pawn, "bTryToUncrouch", false, what)?;
    if (wants_crouch && can_crouch && !is_crouched) || ((!wants_crouch || try_uncrouch) && is_crouched) {
        return Err(NotYet::not_read("Pawn.performPhysics crouch/uncrouch cylinder resize", RECORD).into());
    }
    Ok(true)
}

fn preflight_pawn_rotation(
    vm: &Vm,
    pawn: ObjRef,
    controller: Option<ObjRef>,
    final_physics: u8,
    dt: f32,
    what: &str,
) -> Result<PawnRotPlan, VmError> {
    let b_run_no_ctrl = opt_bool(vm, pawn, "bRunPhysicsWithNoController", false, what)?;
    if (controller.is_none() && !b_run_no_ctrl)
        || final_physics == PHYS_RIGID_BODY
        || final_physics == PHYS_INTERPOLATING
    {
        return Ok(PawnRotPlan::None);
    }
    // `Pawn.physicsRotation` returns early if `Controller == None` (section 2).
    if controller.is_none() {
        return Ok(PawnRotPlan::None);
    }
    // `WillowAIPawn.physicsRotation` overrides `Pawn.physicsRotation` and drives turning from
    // `WillowMind`, `WillowNav`, `AIComponent`, and `BodyClass` (section 2): check before `bDesiredRotationSet`.
    if is_a(vm, pawn, "WillowGame.WillowAIPawn")? {
        return Err(NotYet::not_read(
            "WillowAIPawn.physicsRotation turning from WillowMind, WillowNav, AIComponent, and BodyClass",
            RECORD,
        )
        .into());
    }
    let ang_vel_prop = opt_vec3_prop(vm, pawn, "AngularVelocity", what)?.map(|(p, _)| p);
    let desired_set = opt_bool(vm, pawn, "bDesiredRotationSet", false, what)?;
    if !desired_set {
        return Err(NotYet::not_read(
            "Pawn.physicsRotation Controller desired-rotation query when bDesiredRotationSet is false",
            RECORD,
        )
        .into());
    }
    // Stock `Pawn.physicsRotation` using `fixedTurn` (section 2).
    let (rot_prop, old_rot) = read_rotator_prop(vm, pawn, "Rotation", what)?;
    let (_, rate) = read_rotator_prop(vm, pawn, "RotationRate", what)?;
    let (_, mut desired) = read_rotator_prop(vm, pawn, "DesiredRotation", what)?;
    let roll_to_desired = opt_bool(vm, pawn, "bRollToDesired", false, what)?;
    if matches!(final_physics, PHYS_WALKING | PHYS_FALLING | PHYS_NAV_MESH_WALKING) && !roll_to_desired {
        desired.pitch = 0;
    }
    let dp = trunc_i32((rate.pitch as f32) * dt);
    let dy = trunc_i32((rate.yaw as f32) * dt);
    let dr = trunc_i32((rate.roll as f32) * dt);
    let new_rot = Rotator::new(
        fixed_turn(old_rot.pitch, desired.pitch, dp),
        fixed_turn(old_rot.yaw, desired.yaw, dy),
        fixed_turn(old_rot.roll, desired.roll, dr),
    );
    let ang_vel = compute_angular_velocity(old_rot, new_rot, dt);
    Ok(PawnRotPlan::Rotate { rot_prop, new_rot, ang_vel_prop, ang_vel })
}

fn preflight_walking(vm: &Vm, pawn: ObjRef, dt: f32, what: &str) -> Result<WalkPlan, VmError> {
    let controller = opt_object(vm, pawn, "Controller", what)?;
    let b_run_no_ctrl = opt_bool(vm, pawn, "bRunPhysicsWithNoController", false, what)?;
    // Step 1: controller-less idle fast path (first check on entry, section 4).
    if controller.is_none() && !b_run_no_ctrl {
        let accel_prop = opt_vec3_prop(vm, pawn, "Acceleration", what)?.map(|(p, _)| p);
        let vel_prop = opt_vec3_prop(vm, pawn, "Velocity", what)?.map(|(p, _)| p);
        return Ok(WalkPlan::ZeroAndReturn { accel_prop, vel_prop });
    }
    if let Some(ctrl) = controller {
        require_resident(vm, ctrl, what, "Pawn.Controller")?;
    }

    // Step 2: velocity integration (horizontal only).
    let (vel_prop, mut vel) = read_vec3_prop(vm, pawn, "Velocity", what)?;
    let (accel_prop, mut accel) = read_vec3_prop(vm, pawn, "Acceleration", what)?;
    vel[2] = 0.0;
    accel[2] = 0.0;

    let ground_speed = opt_float(vm, pawn, "GroundSpeed", 0.0, what)?;
    let physics_volume = opt_object(vm, pawn, "PhysicsVolume", what)?;
    let mut friction = 8.0f32;
    if let Some(pv) = physics_volume {
        require_resident(vm, pv, what, "Pawn.PhysicsVolume")?;
        friction = opt_float(vm, pv, "GroundFriction", 8.0, what)?;
    }

    // CalcVelocity horizontal braking/acceleration (leaves (0,0,0) unchanged when idle).
    let accel_sq = f64::from(accel[0]) * f64::from(accel[0]) + f64::from(accel[1]) * f64::from(accel[1]);
    let vel_sq = f64::from(vel[0]) * f64::from(vel[0]) + f64::from(vel[1]) * f64::from(vel[1]);
    if accel_sq == 0.0 {
        if vel_sq > 0.0 {
            let vlen = sqrt_f64(vel_sq);
            let drop = vlen.max(100.0) * f64::from(friction) * f64::from(dt);
            let new_len = (vlen - drop).max(0.0);
            let scale = new_len / vlen;
            vel[0] = (f64::from(vel[0]) * scale) as f32;
            vel[1] = (f64::from(vel[1]) * scale) as f32;
        }
    } else {
        vel[0] += accel[0] * dt;
        vel[1] += accel[1] * dt;
        let new_sq = f64::from(vel[0]) * f64::from(vel[0]) + f64::from(vel[1]) * f64::from(vel[1]);
        if ground_speed > 0.0 && new_sq > f64::from(ground_speed) * f64::from(ground_speed) {
            let scale = f64::from(ground_speed) / sqrt_f64(new_sq);
            vel[0] = (f64::from(vel[0]) * scale) as f32;
            vel[1] = (f64::from(vel[1]) * scale) as f32;
        }
    }

    if let Some(pv) = physics_volume
        && opt_bool(vm, pv, "bVelocityAffectsWalking", false, what)?
    {
        let (_, zv) = read_vec3_prop(vm, pv, "ZoneVelocity", what)?;
        vel[0] += zv[0] * 25.0 * dt;
        vel[1] += zv[1] * 25.0 * dt;
    }

    if !vel.iter().all(|v| v.is_finite()) {
        return Err(script(what, "integrated Velocity is not finite"));
    }

    // Step 3: sub-step loop zero-move fast path.
    let sub_time = dt.min(MAX_WALKING_SUBSTEP);
    let delta = [vel[0] * sub_time, vel[1] * sub_time, 0.0];
    if delta[0].abs() >= ZERO_MOVE_EPS || delta[1].abs() >= ZERO_MOVE_EPS || delta[2].abs() >= ZERO_MOVE_EPS {
        return Err(NotYet::layer_absent(
            "Pawn.physWalking MoveActor 3D collision sweep",
            "collision (3D world collision geometry)",
            RECORD,
        )
        .into());
    }

    // Stationary floor-trace skip (section 4): Base != None, Base.bWorldGeometry, (Base.bCollideActors || WorldInfo),
    // !bForceFloorCheck, and RelativeLocation == Location - Base.Location.
    let force_floor = opt_bool(vm, pawn, "bForceFloorCheck", false, what)?;
    let base = opt_object(vm, pawn, "Base", what)?;
    let can_skip_floor = if !force_floor
        && let Some(b) = base
    {
        require_resident(vm, b, what, "Pawn.Base")?;
        let world_geom = opt_bool(vm, b, "bWorldGeometry", false, what)?;
        let base_collides = opt_bool(vm, b, "bCollideActors", false, what)? || is_a(vm, b, "Engine.WorldInfo")?;
        if world_geom && base_collides {
            let (_, loc) = read_vec3_prop(vm, pawn, "Location", what)?;
            let (_, base_loc) = read_vec3_prop(vm, b, "Location", what)?;
            let (_, rel_loc) = read_vec3_prop(vm, pawn, "RelativeLocation", what)?;
            rel_loc[0] == loc[0] - base_loc[0]
                && rel_loc[1] == loc[1] - base_loc[1]
                && rel_loc[2] == loc[2] - base_loc[2]
        } else {
            false
        }
    } else {
        false
    };

    if !can_skip_floor {
        return Err(NotYet::layer_absent(
            "Pawn.physWalking FindFloor downward collision trace",
            "collision (3D world collision geometry)",
            RECORD,
        )
        .into());
    }

    Ok(WalkPlan::StationaryFloorSkip { accel_prop, accel, vel_prop, vel })
}

struct PostPhysicsPlan {
    sim_grav_prop: Option<PropId>,
    sim_grav_val: bool,
    move_timer: Option<(ObjRef, PropId, f32)>,
    rot_plan: PawnRotPlan,
    avg_phys_time: Option<(PropId, f32)>,
}

fn preflight_post_physics(
    vm: &Vm,
    pawn: ObjRef,
    final_physics: u8,
    dt: f32,
    what: &str,
) -> Result<PostPhysicsPlan, VmError> {
    let sim_grav_prop = match scalar_prop_opt(vm, pawn, "bSimulateGravity", what)? {
        Some((p, PropKind::Bool, _)) => Some(p),
        Some((_, k, _)) => return Err(script(what, format!("bSimulateGravity is {}, expected bool", k.kind_name()))),
        None => None,
    };
    let sim_grav_val = matches!(final_physics, PHYS_WALKING | PHYS_FALLING | PHYS_NAV_MESH_WALKING);

    let controller = opt_object(vm, pawn, "Controller", what)?;
    let move_timer = if let Some(ctrl) = controller {
        require_resident(vm, ctrl, what, "Pawn.Controller")?;
        match scalar_prop_opt(vm, ctrl, "MoveTimer", what)? {
            Some((p, PropKind::Float, Value::Float(t))) if t.is_finite() => {
                let next = t - dt;
                if !next.is_finite() {
                    return Err(script(what, "Controller.MoveTimer became non-finite"));
                }
                Some((ctrl, p, next))
            }
            Some((_, PropKind::Float, Value::Float(_))) => {
                return Err(script(what, "Controller.MoveTimer is not finite"));
            }
            Some((_, k, _)) => {
                return Err(script(what, format!("Controller.MoveTimer is {}, expected float", k.kind_name())));
            }
            None => None,
        }
    } else {
        None
    };

    let rot_plan = preflight_pawn_rotation(vm, pawn, controller, final_physics, dt, what)?;

    let avg_phys_time = match scalar_prop_opt(vm, pawn, "AvgPhysicsTime", what)? {
        Some((p, PropKind::Float, Value::Float(cur))) if cur.is_finite() => {
            let next = cur * 0.8 + dt * 0.2;
            if !next.is_finite() {
                return Err(script(what, "AvgPhysicsTime became non-finite"));
            }
            Some((p, next))
        }
        Some((_, PropKind::Float, Value::Float(_))) => return Err(script(what, "AvgPhysicsTime is not finite")),
        Some((_, k, _)) => return Err(script(what, format!("AvgPhysicsTime is {}, expected float", k.kind_name()))),
        None => None,
    };

    Ok(PostPhysicsPlan { sim_grav_prop, sim_grav_val, move_timer, rot_plan, avg_phys_time })
}

fn commit_walk_plan(vm: &mut Vm, pawn: ObjRef, plan: &WalkPlan, what: &str) -> Result<(), VmError> {
    match plan {
        WalkPlan::ZeroAndReturn { accel_prop, vel_prop } => {
            if let Some(p) = *accel_prop {
                write_vec3_prop(&mut vm.space, pawn, p, [0.0, 0.0, 0.0], what)?;
            }
            if let Some(p) = *vel_prop {
                write_vec3_prop(&mut vm.space, pawn, p, [0.0, 0.0, 0.0], what)?;
            }
        }
        WalkPlan::StationaryFloorSkip { accel_prop, accel, vel_prop, vel } => {
            write_vec3_prop(&mut vm.space, pawn, *accel_prop, *accel, what)?;
            write_vec3_prop(&mut vm.space, pawn, *vel_prop, *vel, what)?;
        }
        WalkPlan::Simulated3D {
            loc_prop,
            loc,
            accel_prop,
            accel,
            vel_prop,
            vel,
            floor_prop,
            floor_normal,
            phys_prop,
            final_physics,
            base_prop,
            clear_base,
        } => {
            write_vec3_prop(&mut vm.space, pawn, *loc_prop, *loc, what)?;
            write_vec3_prop(&mut vm.space, pawn, *accel_prop, *accel, what)?;
            write_vec3_prop(&mut vm.space, pawn, *vel_prop, *vel, what)?;
            if let Some(fp) = *floor_prop {
                write_vec3_prop(&mut vm.space, pawn, fp, *floor_normal, what)?;
            }
            vm.space
                .write(pawn, PropAddr::scalar(*phys_prop), Value::Byte(*final_physics))?;
            if *clear_base
                && let Some(bp) = *base_prop
            {
                vm.space.write(pawn, PropAddr::scalar(bp), Value::Object(None))?;
            }
        }
    }
    Ok(())
}

fn commit_post_physics(vm: &mut Vm, pawn: ObjRef, post: &PostPhysicsPlan, what: &str) -> Result<(), VmError> {
    if let Some(p) = post.sim_grav_prop {
        vm.space.write(pawn, PropAddr::scalar(p), Value::Bool(post.sim_grav_val))?;
    }
    if let Some((ctrl, p, next)) = post.move_timer {
        vm.space.write(ctrl, PropAddr::scalar(p), Value::Float(next))?;
    }
    match &post.rot_plan {
        PawnRotPlan::None => {}
        PawnRotPlan::Rotate { rot_prop, new_rot, ang_vel_prop, ang_vel } => {
            write_rotator_prop(&mut vm.space, pawn, *rot_prop, *new_rot, what)?;
            if let Some(p) = *ang_vel_prop {
                write_vec3_prop(&mut vm.space, pawn, p, *ang_vel, what)?;
            }
        }
    }
    if let Some((p, next)) = post.avg_phys_time {
        vm.space.write(pawn, PropAddr::scalar(p), Value::Float(next))?;
    }
    Ok(())
}

/// Executes `Pawn.performPhysics` -> `Pawn.physWalking` (`PHYS_Walking`) in `ParityMode::Off`
/// (`NATIVE_HOST_TICK1_PHYSICS_AND_MATINEE.md` section 4, UNVERIFIED in game).
/// Refuses write-free in `ParityMode::Reference`.
pub fn perform_physics_walking(vm: &mut Vm, pawn: ObjRef, dt: f32) -> Result<(), VmError> {
    const WHAT: &str = "Pawn.performPhysics(PHYS_Walking)";
    if vm.parity != ParityMode::Off {
        return Err(NotYet::not_ported(
            "Pawn.physWalking under ParityMode::Reference",
            RECORD,
        )
        .into());
    }
    if !(dt.is_finite() && dt >= 0.0) {
        return Err(script(
            WHAT,
            format!("delta must be finite and not negative, got {}", ow_core::fmt::fmt_g(f64::from(dt), 9)),
        ));
    }
    require_resident(vm, pawn, WHAT, "pawn")?;
    if is_destroyed(&vm.space, pawn)? {
        return Ok(());
    }
    if !preflight_pawn_entry(vm, pawn, WHAT)? {
        return Ok(());
    }

    let provider = world_collision_provider(vm);
    let walk_plan = if dt >= MIN_PHYSICS_DT {
        Some(match provider {
            Some(p) => preflight_walking_3d(vm, pawn, dt, p.as_ref(), WHAT)?,
            None => preflight_walking(vm, pawn, dt, WHAT)?,
        })
    } else {
        None
    };
    let final_physics = walk_plan
        .as_ref()
        .map_or(PHYS_WALKING, |wp| wp.final_physics(PHYS_WALKING));
    let post = preflight_post_physics(vm, pawn, final_physics, dt, WHAT)?;

    let mark = WriteMark::now(vm);
    if let Some(wp) = &walk_plan {
        commit_walk_plan(vm, pawn, wp, WHAT).map_err(|e| mark.mark_all(vm, e))?;
    }
    commit_post_physics(vm, pawn, &post, WHAT).map_err(|e| mark.mark_all(vm, e))?;
    Ok(())
}

/// Executes `Pawn.performPhysics` -> `Pawn.physFalling` (`PHYS_Falling`) in `ParityMode::Off` when a
/// [`WorldCollisionProvider`] is installed (UNVERIFIED host 3D falling physics).
/// Refuses write-free in `ParityMode::Reference` (`NotPorted`) or when no collision provider is installed
/// (`LayerAbsent`).
pub fn perform_physics_falling(vm: &mut Vm, pawn: ObjRef, dt: f32) -> Result<(), VmError> {
    const WHAT: &str = "Pawn.performPhysics(PHYS_Falling)";
    if vm.parity != ParityMode::Off {
        return Err(NotYet::not_ported(
            "Pawn.physFalling under ParityMode::Reference",
            RECORD,
        )
        .into());
    }
    if !(dt.is_finite() && dt >= 0.0) {
        return Err(script(
            WHAT,
            format!("delta must be finite and not negative, got {}", ow_core::fmt::fmt_g(f64::from(dt), 9)),
        ));
    }
    require_resident(vm, pawn, WHAT, "pawn")?;
    if is_destroyed(&vm.space, pawn)? {
        return Ok(());
    }
    if !preflight_pawn_entry(vm, pawn, WHAT)? {
        return Ok(());
    }
    let Some(provider) = world_collision_provider(vm) else {
        return Err(NotYet::layer_absent(
            "Pawn.physFalling 3D collision sweep",
            "collision (3D world collision geometry)",
            RECORD,
        )
        .into());
    };

    let fall_plan = if dt >= MIN_PHYSICS_DT {
        Some(preflight_falling_3d(vm, pawn, dt, provider.as_ref(), WHAT)?)
    } else {
        None
    };
    let final_physics = fall_plan
        .as_ref()
        .map_or(PHYS_FALLING, |fp| fp.final_physics(PHYS_FALLING));
    let post = preflight_post_physics(vm, pawn, final_physics, dt, WHAT)?;

    let mark = WriteMark::now(vm);
    if let Some(fp) = &fall_plan {
        commit_walk_plan(vm, pawn, fp, WHAT).map_err(|e| mark.mark_all(vm, e))?;
    }
    commit_post_physics(vm, pawn, &post, WHAT).map_err(|e| mark.mark_all(vm, e))?;
    Ok(())
}

/// Executes `Pawn.performPhysics` -> `GearboxPawn.physNavMeshWalking` (`PHYS_NavMeshWalking`) in `ParityMode::Off`
/// (`NATIVE_HOST_TICK1_PHYSICS_AND_MATINEE.md` section 4, UNVERIFIED in game).
/// Refuses write-free in `ParityMode::Reference`.
pub fn perform_physics_nav_mesh_walking(vm: &mut Vm, pawn: ObjRef, dt: f32) -> Result<(), VmError> {
    const WHAT: &str = "GearboxPawn.performPhysics(PHYS_NavMeshWalking)";
    if vm.parity != ParityMode::Off {
        return Err(NotYet::not_ported(
            "GearboxPawn.physNavMeshWalking under ParityMode::Reference",
            RECORD,
        )
        .into());
    }
    if !(dt.is_finite() && dt >= 0.0) {
        return Err(script(
            WHAT,
            format!("delta must be finite and not negative, got {}", ow_core::fmt::fmt_g(f64::from(dt), 9)),
        ));
    }
    require_resident(vm, pawn, WHAT, "pawn")?;
    if is_destroyed(&vm.space, pawn)? {
        return Ok(());
    }
    if !is_a(vm, pawn, "GearboxFramework.GearboxPawn")? {
        return Err(NotYet::not_read(
            format!("{WHAT}: stock Pawn.physNavMeshWalking on non-GearboxPawn {}", class_path(vm, pawn)),
            RECORD,
        )
        .into());
    }
    if !preflight_pawn_entry(vm, pawn, WHAT)? {
        return Ok(());
    }

    // Step 1 (section 4): dead/deleting guard (`bDeleteMe || bIsDead`).
    let is_dead = opt_bool(vm, pawn, "bIsDead", false, WHAT)?;
    if dt < MIN_PHYSICS_DT || is_dead {
        let post = preflight_post_physics(vm, pawn, PHYS_NAV_MESH_WALKING, dt, WHAT)?;
        let mark = WriteMark::now(vm);
        commit_post_physics(vm, pawn, &post, WHAT).map_err(|e| mark.mark_all(vm, e))?;
        return Ok(());
    }

    // Step 2: GetNavigationHandle().
    if is_a(vm, pawn, "WillowGame.WillowAIPawn")?
        && let Some(wi) = opt_object(vm, pawn, "WorldInfo", WHAT)?
    {
        require_resident(vm, wi, WHAT, "WorldInfo")?;
        if opt_byte(vm, wi, "NetMode", 0, WHAT)? == NET_MODE_CLIENT {
            return Err(NotYet::not_read(
                "WillowAIPawn.GetNavigationHandle client-side lazy WillowNavigationHandle construction",
                RECORD,
            )
            .into());
        }
    }
    let controller = opt_object(vm, pawn, "Controller", WHAT)?;
    let nav: Option<ObjRef> = if let Some(ctrl) = controller {
        require_resident(vm, ctrl, WHAT, "Pawn.Controller")?;
        if let Some(h) = opt_object(vm, ctrl, "NavigationHandle", WHAT)? {
            require_resident(vm, h, WHAT, "Controller.NavigationHandle")?;
            is_a(vm, h, "GearboxFramework.GearboxNavigationHandle")?.then_some(h)
        } else {
            None
        }
    } else {
        None
    };

    // Step 3: NeedsRegularWalkingPhysics().
    let needs_regular = if let Some(nav_ref) = nav {
        let base_interp = if let Some(base) = opt_object(vm, pawn, "Base", WHAT)? {
            require_resident(vm, base, WHAT, "Pawn.Base")?;
            opt_byte(vm, base, "Physics", 0, WHAT)? == PHYS_INTERPOLATING
        } else {
            false
        };
        let special = opt_byte(vm, nav_ref, "ActiveSpecialNavMeshMove", 0, WHAT)?;
        base_interp || special == SPECIAL_MOVE_REGULAR_WALKING
    } else {
        false
    };

    let provider = world_collision_provider(vm);

    // Step 4: Anchor refresh & validation (only when nav != None && !needs_regular && no 3D collision provider).
    // When a `WorldCollisionProvider` is installed in `ParityMode::Off`, route cleanly through floor-snapped
    // 3D `physWalking` while preserving `PHYS_NavMeshWalking` on grounded pawns instead of failing with `NotYet`
    // (`UNVERIFIED` host navmesh-walking fallback).
    if provider.is_none()
        && let Some(nav_ref) = nav
        && !needs_regular
    {
        // `UpdateAnchor(bForce = false)` runs unless `WillowNavigationHandle.FixMode == 4` (section 4).
        let fix_mode = opt_byte(vm, nav_ref, "FixMode", 0, WHAT)?;
        if fix_mode != FIX_MODE_SKIP_UPDATE_ANCHOR {
            return Err(NotYet::layer_absent(
                "GearboxPawn.physNavMeshWalking UpdateAnchor",
                "navigation mesh (GBXNavMesh polygon layer)",
                RECORD,
            )
            .into());
        }
        let (_, kind, anchor_val) = req_prop(vm, nav_ref, "Anchor", WHAT)?;
        if !matches!(kind, PropKind::Struct(_)) {
            return Err(script(WHAT, format!("Anchor is {}, expected PolyReference struct", kind.kind_name())));
        }
        let nav_mesh = match struct_field_checked(&vm.space, &anchor_val, "NavMesh", WHAT)? {
            (Value::Object(o), PropKind::Object { .. }) => *o,
            _ => return Err(script(WHAT, "Anchor.NavMesh is not a scalar object")),
        };
        let poly_idx = match struct_field_checked(&vm.space, &anchor_val, "PolyIdx", WHAT)? {
            (Value::Int(i), PropKind::Int) => *i,
            _ => return Err(script(WHAT, "Anchor.PolyIdx is not a scalar int")),
        };
        if nav_mesh.is_some() && poly_idx >= 0 {
            // Valid-looking anchor requires `GBXNavMesh.PolyCount` and `MoveOnNavMesh` polygon projection/sliding.
            return Err(NotYet::layer_absent(
                "GearboxPawn.physNavMeshWalking GBXNavMesh anchor validation and MoveOnNavMesh",
                "navigation mesh (GBXNavMesh polygon layer)",
                RECORD,
            )
            .into());
        }
    }

    // Step 5: Automatic fallback to `PHYS_Walking` for this tick (when nav == None || needs_regular || !IsAnchorValid
    // || a 3D `WorldCollisionProvider` is installed in `ParityMode::Off`).
    let walk_plan = match provider {
        Some(p) => preflight_walking_3d(vm, pawn, dt, p.as_ref(), WHAT)?,
        None => preflight_walking(vm, pawn, dt, WHAT)?,
    };
    let phys_prop = req_prop(vm, pawn, "Physics", WHAT)?.0;
    let walk_phys_prop = match scalar_prop_opt(vm, pawn, "WalkingPhysics", WHAT)? {
        Some((p, PropKind::Byte { .. }, _)) => Some(p),
        Some((_, k, _)) => return Err(script(WHAT, format!("WalkingPhysics is {}, expected byte", k.kind_name()))),
        None => None,
    };
    let post_physics = match walk_plan.final_physics(PHYS_WALKING) {
        PHYS_WALKING => PHYS_NAV_MESH_WALKING,
        other => other,
    };
    let post = preflight_post_physics(vm, pawn, post_physics, dt, WHAT)?;

    // Commit fallback: switch Physics/WalkingPhysics to PHYS_Walking, run physWalking, then restore PHYS_NavMeshWalking.
    let mark = WriteMark::now(vm);
    vm.space
        .write(pawn, PropAddr::scalar(phys_prop), Value::Byte(PHYS_WALKING))
        .map_err(|e| mark.mark_all(vm, e.into()))?;
    if let Some(wp) = walk_phys_prop {
        vm.space
            .write(pawn, PropAddr::scalar(wp), Value::Byte(PHYS_WALKING))
            .map_err(|e| mark.mark_all(vm, e.into()))?;
    }
    commit_walk_plan(vm, pawn, &walk_plan, WHAT).map_err(|e| mark.mark_all(vm, e))?;
    // Restore Physics = PHYS_NavMeshWalking if still PHYS_Walking, and unconditionally restore WalkingPhysics.
    let after_phys = match vm.space.read(pawn, PropAddr::scalar(phys_prop)).map_err(|e| mark.mark_all(vm, e.into()))? {
        Value::Byte(b) => *b,
        _ => PHYS_WALKING,
    };
    if after_phys == PHYS_WALKING {
        vm.space
            .write(pawn, PropAddr::scalar(phys_prop), Value::Byte(PHYS_NAV_MESH_WALKING))
            .map_err(|e| mark.mark_all(vm, e.into()))?;
    }
    if let Some(wp) = walk_phys_prop {
        vm.space
            .write(pawn, PropAddr::scalar(wp), Value::Byte(PHYS_NAV_MESH_WALKING))
            .map_err(|e| mark.mark_all(vm, e.into()))?;
    }
    commit_post_physics(vm, pawn, &post, WHAT).map_err(|e| mark.mark_all(vm, e))?;
    Ok(())
}

#[cfg(test)]
#[path = "physics_tests.rs"]
mod tests;
