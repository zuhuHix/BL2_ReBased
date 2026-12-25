//! Owner: lane IMPL-ACTOR-TRACE (decision 2026-11-19-245), completed by lane IMPL-ACTOR-TRACE-GAPS
//! (decision 2026-12-05-80). `Actor.Trace` in `ParityMode::Off`, the one shared implementation both binding sites use
//! (the Phaselock pack set, `ow_skills::action_skill::Pack`, and the go-down worlds, `ow_combat::go_down`).
//! AI-assisted (Claude Code, Antigravity).
//!
//! **Clean room.** Coded strictly from `docs/verification/NATIVE_ACTOR_TRACE.md`,
//! `docs/verification/NATIVE_FLOOR_TRACE_FLAGS.md`, and `docs/verification/NATIVE_PHASELOCK_TARGET_AND_ACTOR_TRACE_GAPS.md`
//! section 3 (PR `#950`, decision `2026-12-05-78`); no native code or analysis output was opened.
//! **Every rule is UNVERIFIED in the running game.** Off only: the binding sites check the mode, and
//! `ParityMode::Reference` keeps the stub policy and go-down refusal it had.
//!
//! **Residency, behavioral, and skipped-decode stops in this module:**
//! 1. **T1 (residency):** no receiver is `VmError::Script`; an unloaded, failed-load, or short/slotless actor or
//!    component is `NotPorted` (host residency boundary, write-free and load-free). Direct or inherited skipped decode
//!    properties (`DefStore::is_skipped_or_inherited`) refuse write-free with `NotRead`.
//! 2. **Arguments:** `TraceEnd`, optional `TraceStart`, and optional `Extent` are `Core.Object.Vector` ([`VECTOR`]) with
//!    scalar float `X`/`Y`/`Z`; `bTraceActors` and `bTraceBulletListeners` are bool; `ExtraTraceFlags` is int or byte;
//!    `BulletListenerSource` is object. Omitted defaults read receiver `Location`, `bCollideActors`, and zero extent.
//! 3. **T2 (options, §3.1):**
//!    - All 12 mapped `ExtraTraceFlags` bits are mapped into [`trace_flags`]; every unmapped bit is ignored.
//!    - Bits `4` (clear `MOVERS`) and `8` (`PROJ_TARGETS` -> `BLOCKING_ONLY`) are implemented directly; other mapped
//!      bits whose collision-layer effects are not ported refuse with `NotPorted`.
//!    - `BulletListenerSource` is a pure no-op when `bTraceBulletListeners` is false and bit `131072` is clear; when
//!      either is active, bullet-listener collection/dispatch refuses with `NotPorted`.
//!    - `HitInfo` (`TraceHitInfo` out struct) adds `TRACE_MATERIAL` (`2048`). On a miss, writes `Material = None`,
//!      `Item = -1`, `LevelIndex = -1`, `BoneName = None`, `HitComponent = None`, and
//!      `PhysMaterial = GEngine.DefaultPhysMaterial` when [`crate::world::online::EngineObject`] is installed and
//!      resident (else `NotPorted`); on a BSP hit, refuses with `NotPorted` (BSP surface material resolution not ported).
//! 4. **T3 (`Actor.GetAController`, §3.2):** walks `this`'s loaded `Engine.Actor` hierarchy across all 322 `Actor`
//!    classes: `Engine.Controller` subclasses trace as resident `this.Pawn` when non-null (else `this`); every other
//!    `Engine.Actor` subclass traces as `this`; non-`Actor` or engine-native stand-in classes refuse with `NotPorted`.
//! 5. **T4 & `BAD_QUERY` (§3.5):** missing collision service is `LayerAbsent`; non-finite endpoint/extent or negative
//!    extent is `NotPorted`.
//! 6. **T6 (`LEVEL_SWEEP` & `LEVEL_HIT`, §3.3):** `Sweep::Unsupported` is `NotPorted`. On `Sweep::Hit`, shortens the
//!    actor-walk segment by `min(1.0, ((|HitLocation - Start| + 5.0) * t_bsp) / (|HitLocation - Start| + 0.0001))`; if
//!    all candidates clear the shortened segment and `WorldInfo` is resident, writes `HitLocation`/`HitNormal` and
//!    returns `WorldInfo`; missing `WorldInfo` or a competing actor candidate refuses with `NotPorted`.
//! 7. **T7 (actor walk, §3.4 & §3.5):** bidirectional `Owner`-chain exclusion, `Terrain`/`LandscapeProxy` bit `8192`
//!    check, `Volume`/`BlockingVolume`/`PhysicsVolume` `bPawnsOnly` and `bBlockProjectiles`, `Pawn.bIgnoreAllTraces`,
//!    `Mover` `MOVERS` bit, and primitive `CollideActors`/`bCollideActors`/`BulletListener`/`Block*Extent` filters prove
//!    misses; missing bounds is `LayerAbsent`; unsound bounds, stand-in parts, and surviving geometry candidates refuse
//!    with `NotPorted`.
//!    **Hub ruling L14-R5 stand-in (UNVERIFIED, Off only):** when the opt-in [`NoLevelWorldGeometryTraceMiss`] service
//!    is installed ([`enable_no_level_world_geometry_trace_miss`]), `bTraceActors` is `false`, and the collision
//!    service reports `holds_no_geometry() == true` (mapless `NoLevel` world only), step 7's actor walk is skipped
//!    after preflight and a `Sweep::Clear` level sweep, logging [`NO_LEVEL_WORLD_GEOM_TRACE_MISS_LINE`], zeroing
//!    `HitLocation` and `HitNormal` (and populating miss `HitInfo` if supplied), and returning `None`. `--map` worlds
//!    (`holds_no_geometry() == false`), `bTraceActors == true`, and `ParityMode::Reference` remain unchanged.

use ow_core::NotYet;
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ClassId, ObjRef, PropAddr, PropId, StructId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;

use crate::actors::{actors_of, is_destroyed, object, objects};
use crate::placement::{Bounds, Sweep, collision_model};
use crate::trace_filter::{
    BLOCKING_ONLY, LEVEL_BSP, MOVERS, OTHER_ACTORS, PAWNS, PROJ_TARGETS, SWEEP_HASH_MASK, TERRAIN, TERRAIN_HANDLING,
    VOLUMES, WORLD_GEOMETRY, owner_of,
};
use crate::world::online::EngineObject;

/// Where the original rules are written down.
pub const RECORD: &str = "NATIVE_ACTOR_TRACE.md";
/// Where the follow-up gap rules are written down (PR `#950`, decision `2026-12-05-78`).
pub const RECORD_GAPS: &str = "docs/verification/NATIVE_PHASELOCK_TARGET_AND_ACTOR_TRACE_GAPS.md";
/// The function path both binding sites bind.
pub const PATH: &str = "Engine.Actor.Trace";
/// T4's text and layer (go_down's).
pub const NO_COLLISION: &str = "Actor.Trace: the world's collision";
pub const COLLISION_LAYER: &str = "the world's collision";
/// The level part's refusals.
pub const LEVEL_SWEEP: &str = "Actor.Trace: the level sweep";
pub const LEVEL_HIT: &str = "Actor.Trace: the actor answered for a level hit (WorldInfo absent or unresident)";
/// T5's text and layer (the pickup targeting's layer text).
pub const NO_BOUNDS: &str = "Actor.Trace: the colliding components' bounds";
pub const BOUNDS_LAYER: &str = "component bounds (the headless world has none)";
/// T7's rule for a primitive that is not a terrain's.
pub const SOURCE_FILTERS: &str = "the owner filters with a source actor";
/// Legacy public constants kept for source compatibility (T3 now dispatches across the full `Engine.Actor` hierarchy).
pub const SOURCE_CLASS: &str = "WillowGame.WillowAIPawn";
/// Player pawn class whose trace-source virtual shares the same return-null stub (`NATIVE_L14_BLEED_OUT_RESPAWN.md`
/// §3.1; `UNVERIFIED`). Has no native subclasses in cooked packages.
pub const PLAYER_SOURCE_CLASS: &str = "WillowGame.WillowPlayerPawn";
pub const NATIVE_DESCENDANTS: [&str; 2] = ["WillowGame.WillowAICranePawn", "WillowGame.DeployableTurretActor"];
/// The reflected type every vector argument must have (review r1 of #633, item 3).
pub const VECTOR: &str = "Core.Object.Vector";
/// The refusal for a query whose endpoints or extent are not finite, or whose extent is negative (host safety
/// boundary, `NotPorted`).
pub const BAD_QUERY: &str = "Actor.Trace: a query with a non-finite endpoint or extent, or a negative extent (not ported)";
/// The refusal for primitive bounds that are not finite and ordered (host collision-service boundary, `NotPorted`).
pub const BAD_BOUNDS: &str = "Actor.Trace: a primitive's bounds that are not finite and ordered (they cannot prove a miss)";

/// `ExtraTraceFlags` bits mapped by `Actor.Trace` (`NATIVE_PHASELOCK_TARGET_AND_ACTOR_TRACE_GAPS.md` §3.1).
pub const EXTRA_COMPLEX_COLLISION: i64 = 1;
pub const EXTRA_PHYSICS_VOLUMES: i64 = 2;
pub const EXTRA_NO_MOVERS: i64 = 4;
pub const EXTRA_BLOCKING: i64 = 8;
pub const EXTRA_WILLOW_SKIP_CYLINDER: i64 = 8192;
pub const EXTRA_FLAG_16384: i64 = 16384;
pub const EXTRA_FLAG_32768: i64 = 32768;
pub const EXTRA_FLAG_65536: i64 = 65536;
pub const EXTRA_BULLET_LISTENERS: i64 = 131_072;
pub const EXTRA_FLAG_262144: i64 = 262_144;
pub const EXTRA_FLAG_524288: i64 = 524_288;
pub const EXTRA_FLAG_1048576: i64 = 1_048_576;

/// World trace flag bits set by mapped `ExtraTraceFlags` bits and `HitInfo` (§3.1).
pub const TRACE_MATERIAL: u32 = 2048;
pub const TRACE_PHYSICS_VOLUMES: u32 = 32_768;
pub const TRACE_COMPLEX_COLLISION: u32 = 131_072;
pub const TRACE_FLAG_4194304: u32 = 4_194_304;
pub const TRACE_FLAG_8388608: u32 = 8_388_608;
pub const TRACE_FLAG_16777216: u32 = 16_777_216;
pub const TRACE_FLAG_33554432: u32 = 33_554_432;
pub const TRACE_WILLOW_SKIP_CYLINDER: u32 = 67_108_864;
pub const TRACE_FLAG_268435456: u32 = 268_435_456;
pub const TRACE_FLAG_536870912: u32 = 536_870_912;
pub const TRACE_BULLET_LISTENERS: u32 = 1_073_741_824;

/// Mapped `ExtraTraceFlags` bits whose collision-layer effects are not yet ported (`NotPorted` when set).
const EXTRA_UNPORTED_MASK: i64 = EXTRA_COMPLEX_COLLISION
    | EXTRA_PHYSICS_VOLUMES
    | EXTRA_WILLOW_SKIP_CYLINDER
    | EXTRA_FLAG_16384
    | EXTRA_FLAG_32768
    | EXTRA_FLAG_65536
    | EXTRA_BULLET_LISTENERS
    | EXTRA_FLAG_262144
    | EXTRA_FLAG_524288
    | EXTRA_FLAG_1048576;

/// The set-up line of [`enable_no_level_world_geometry_trace_miss`] (Hub ruling L14-R5; UNVERIFIED).
pub const NO_LEVEL_WORLD_GEOM_TRACE_MISS_SETUP: &str = "harness input: Actor.Trace: mapless NoLevel world-geometry \
    trace (bTraceActors=false) returns a logged miss (Hub ruling L14-R5; UNVERIFIED)";
/// The per-call harness-input line when the L14-R5 stand-in answers a miss (UNVERIFIED).
pub const NO_LEVEL_WORLD_GEOM_TRACE_MISS_LINE: &str = "harness input: Actor.Trace: NoLevel world-geometry trace miss \
    (bTraceActors=false, holds_no_geometry=true; Hub ruling L14-R5; UNVERIFIED)";
/// The registration key of [`NoLevelWorldGeometryTraceMiss`].
pub const NO_LEVEL_WORLD_GEOM_TRACE_MISS_KEY: &str = "NoLevelWorldGeometryTraceMiss";

/// Off-only harness setting (Hub ruling L14-R5; UNVERIFIED): when installed and the collision service holds no
/// geometry (`SpawnCollision::holds_no_geometry()`), `Actor.Trace` with `bTraceActors == false` skips the actor bounds
/// walk after preflight and level sweep clear, logs [`NO_LEVEL_WORLD_GEOM_TRACE_MISS_LINE`], zeroes `HitLocation` and
/// `HitNormal`, and returns `None`.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoLevelWorldGeometryTraceMiss;

/// Turns on the L14-R5 mapless `NoLevel` world-geometry trace miss stand-in for `vm`'s world (Off only; Reference or
/// a second call returns `VmError::Registration`), logging [`NO_LEVEL_WORLD_GEOM_TRACE_MISS_SETUP`].
pub fn enable_no_level_world_geometry_trace_miss(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ow_core::ParityMode::Off {
        return Err(VmError::Registration {
            key: NO_LEVEL_WORLD_GEOM_TRACE_MISS_KEY.to_string(),
            reason: "the NoLevel world-geometry trace stand-in is an Off harness setting; Reference keeps the refusal",
        });
    }
    vm.add_service(NoLevelWorldGeometryTraceMiss)?;
    vm.log.push(NO_LEVEL_WORLD_GEOM_TRACE_MISS_SETUP.to_string());
    Ok(())
}

/// The parameters, by index.
const HIT_LOCATION: usize = 0;
const HIT_NORMAL: usize = 1;
const TRACE_END: usize = 2;
const TRACE_START: usize = 3;
const TRACE_ACTORS: usize = 4;
const EXTENT: usize = 5;
const HIT_INFO: usize = 6;
const EXTRA_FLAGS: usize = 7;
const BULLET_LISTENERS: usize = 8;
const LISTENER_SOURCE: usize = 9;

fn script(message: String) -> VmError {
    VmError::Script { function: "Actor.Trace".to_string(), message }
}

fn not_ported(what: impl Into<String>) -> VmError {
    NotYet::not_ported(what.into(), RECORD_GAPS).into()
}

/// The world flag word for `trace_actors` and `extra` (`NATIVE_PHASELOCK_TARGET_AND_ACTOR_TRACE_GAPS.md` §3.1,
/// UNVERIFIED). Maps all 12 `ExtraTraceFlags` bits and ignores every unmapped bit.
pub fn trace_flags(trace_actors: bool, extra: i64) -> u32 {
    let base = MOVERS | LEVEL_BSP | WORLD_GEOMETRY | TERRAIN;
    let mut flags = if !trace_actors {
        base
    } else {
        let narrowing = if extra & EXTRA_BLOCKING != 0 { BLOCKING_ONLY } else { PROJ_TARGETS };
        base | PAWNS | VOLUMES | OTHER_ACTORS | narrowing
    };
    if extra & EXTRA_NO_MOVERS != 0 {
        flags &= !MOVERS;
    }
    if extra & EXTRA_COMPLEX_COLLISION != 0 {
        flags |= TRACE_COMPLEX_COLLISION;
    }
    if extra & EXTRA_PHYSICS_VOLUMES != 0 {
        flags |= TRACE_PHYSICS_VOLUMES;
    }
    if extra & EXTRA_WILLOW_SKIP_CYLINDER != 0 {
        flags |= TRACE_WILLOW_SKIP_CYLINDER;
    }
    if extra & EXTRA_FLAG_16384 != 0 {
        flags |= TRACE_FLAG_33554432;
    }
    if extra & EXTRA_FLAG_32768 != 0 {
        flags |= TRACE_FLAG_536870912;
    }
    if extra & EXTRA_FLAG_65536 != 0 {
        flags |= TRACE_FLAG_268435456;
    }
    if extra & EXTRA_BULLET_LISTENERS != 0 {
        flags |= TRACE_BULLET_LISTENERS;
    }
    if extra & EXTRA_FLAG_262144 != 0 {
        flags |= TRACE_FLAG_8388608;
    }
    if extra & EXTRA_FLAG_524288 != 0 {
        flags |= TRACE_FLAG_4194304;
    }
    if extra & EXTRA_FLAG_1048576 != 0 {
        flags |= TRACE_FLAG_16777216;
    }
    flags
}

/// T2's `NotPorted` refusal for an unported `option` (§3.1).
pub fn option_refusal(option: &str) -> VmError {
    not_ported(format!("Actor.Trace: {option} (not ported)"))
}

/// The T1 residency check naming `o`, unless it is resident: neither an unloaded or failed `DefStore` handle nor a
/// short/slotless stand-in. Never loads; refuses with `NotPorted` (§3.5).
fn resident(vm: &Vm, o: ObjRef, what: &str) -> Result<(), VmError> {
    let space = &vm.space;
    let obj = space.heap.get(o)?;
    let full = u32::try_from(obj.slots.len()).ok() == space.classes.get_layout(obj.class).map(|l| l.slot_count());
    if vm.defs.is_unloaded(space, o) || vm.defs.is_failed(space, o) || !full {
        let name = space.names.text(obj.name);
        return Err(not_ported(format!("Actor.Trace: {what} {name} is not loaded (a load is a write)")));
    }
    Ok(())
}

/// Scalar property lookup enforcing `array_dim == 1` on `class`.
fn scalar_prop(space: &ObjectSpace, class: ClassId, name: &str) -> Result<Option<(PropId, PropKind)>, VmError> {
    let Some(p) = space.prop(class, name) else {
        return Ok(None);
    };
    let decl = space
        .classes
        .decl(p)
        .ok_or_else(|| script(format!("{name} has no declaration")))?;
    if decl.array_dim != 1 {
        return Err(script(format!(
            "{} declares {name} as non-scalar (array_dim {})",
            space.classes.layout(class).path(),
            decl.array_dim
        )));
    }
    Ok(Some((p, decl.kind.clone())))
}

/// Scalar field `name` on `struct_ty` enforcing `array_dim == 1`.
fn struct_scalar_field(space: &ObjectSpace, ty: StructId, name: &str, what: &str) -> Result<(usize, PropKind), VmError> {
    let layout = space
        .classes
        .struct_layout(ty)
        .ok_or_else(|| script(format!("{what} has no struct layout")))?;
    let (entry, decl) = space
        .names
        .find(name)
        .and_then(|id| layout.field(id))
        .ok_or_else(|| script(format!("{what} has no field {name}")))?;
    if decl.array_dim != 1 {
        return Err(script(format!("{what}.{name} is not scalar (array_dim {})", decl.array_dim)));
    }
    let at = usize::try_from(entry).map_err(|_| script(format!("{what}.{name} has an out-of-range index")))?;
    Ok((at, decl.kind.clone()))
}

/// The X, Y and Z of a `Core.Object.Vector` struct value, by field name (lookup only, `array_dim == 1`). A struct of
/// any other reflected type is a `VmError::Script`, even one with float X, Y and Z (review r1 of #633, item 3).
fn vector(space: &ObjectSpace, v: &Value, what: &str) -> Result<[f32; 3], VmError> {
    let s = v.as_struct().ok_or_else(|| script(format!("{what} is a {}, not a vector", v.kind_name())))?;
    if space.classes.struct_by_path(VECTOR) != Some(s.ty) {
        return Err(script(format!("{what} is a struct of another type, not a {VECTOR}")));
    }
    let mut out = [0.0; 3];
    for (k, n) in ["X", "Y", "Z"].iter().enumerate() {
        let (at, kind) = struct_scalar_field(space, s.ty, n, what)?;
        if !matches!(kind, PropKind::Float) {
            return Err(script(format!("{what}.{n} is declared as {}, not a float", kind.kind_name())));
        }
        out[k] = match s.fields.get(at) {
            Some(Value::Float(f)) => *f,
            _ => return Err(script(format!("{what}.{n} is not a float"))),
        };
    }
    Ok(out)
}

/// `v` (a `Vector` struct) with X, Y and Z set to `xyz`.
fn with_xyz(space: &ObjectSpace, v: &Value, xyz: [f32; 3], what: &str) -> Result<Value, VmError> {
    vector(space, v, what)?;
    let mut out = v.clone();
    let ty = out
        .as_struct()
        .ok_or_else(|| script(format!("{what} is not a struct")))?
        .ty;
    let at: [usize; 3] = [
        struct_scalar_field(space, ty, "X", what)?.0,
        struct_scalar_field(space, ty, "Y", what)?.0,
        struct_scalar_field(space, ty, "Z", what)?.0,
    ];
    let s = out
        .struct_mut()
        .ok_or_else(|| script(format!("{what} is not a struct")))?;
    for (k, i) in at.into_iter().enumerate() {
        let slot = s
            .fields
            .get_mut(i)
            .ok_or_else(|| script(format!("{what} is missing vector field slot {i}")))?;
        *slot = Value::Float(xyz[k]);
    }
    Ok(out)
}

/// `v` (a `Vector` struct) with X, Y and Z zero: the out answer of a miss.
fn zeroed(space: &ObjectSpace, v: &Value, what: &str) -> Result<Value, VmError> {
    with_xyz(space, v, [0.0; 3], what)
}

/// Refuses write-free with `NotYet { NotRead }` when property `name` on `o` was skipped during package decode
/// (directly or via archetype/CDO inheritance).
fn checked_skip(vm: &Vm, o: ObjRef, name: &str) -> Result<(), VmError> {
    let class = vm.space.heap.get(o)?.class;
    if let Some(p) = vm.space.prop(class, name)
        && vm.defs.is_skipped_or_inherited(&vm.space, o, p)
    {
        return Err(NotYet::not_read(
            format!("Actor.Trace: {}.{name} was skipped during decode", ow_attr::eval::class_path(&vm.space, o)),
            RECORD_GAPS,
        )
        .into());
    }
    Ok(())
}

/// The receiver's own scalar field `name` (resident, lookup-only name, `array_dim == 1`); a field its class does not
/// declare is a `VmError::Script`.
fn own_field(vm: &Vm, this: ObjRef, name: &str) -> Result<Value, VmError> {
    let space = &vm.space;
    let class = space.heap.get(this)?.class;
    let Some((p, _)) = scalar_prop(space, class, name)? else {
        return Err(script(format!("{} declares no {name}", ow_attr::eval::class_path(space, this))));
    };
    checked_skip(vm, this, name)?;
    Ok(space.read(this, PropAddr::scalar(p))?.clone())
}

/// Required scalar object field `name` on `o` (`PropKind::Object`, `array_dim == 1`).
fn required_object_field(vm: &Vm, o: ObjRef, name: &str) -> Result<Option<ObjRef>, VmError> {
    let space = &vm.space;
    let class = space.heap.get(o)?.class;
    let Some((p, kind)) = scalar_prop(space, class, name)? else {
        return Err(script(format!("{} declares no {name}", ow_attr::eval::class_path(space, o))));
    };
    if !matches!(kind, PropKind::Object { .. }) {
        return Err(script(format!(
            "{} declares {name} as {}, not an object",
            ow_attr::eval::class_path(space, o),
            kind.kind_name()
        )));
    }
    checked_skip(vm, o, name)?;
    match space.read(o, PropAddr::scalar(p))? {
        Value::Object(v) => Ok(*v),
        other => Err(script(format!("{}.{name} holds {}, not an object", ow_attr::eval::class_path(space, o), other.kind_name()))),
    }
}

/// Optional scalar bool field `name` on `o`: `Ok(None)` when undeclared, enforces `PropKind::Bool` + `array_dim == 1`
/// whenever declared.
fn optional_bool_field(vm: &Vm, o: ObjRef, name: &str) -> Result<Option<bool>, VmError> {
    let space = &vm.space;
    let class = space.heap.get(o)?.class;
    let Some((p, kind)) = scalar_prop(space, class, name)? else {
        return Ok(None);
    };
    if !matches!(kind, PropKind::Bool) {
        return Err(script(format!(
            "{} declares {name} as {}, not a bool",
            ow_attr::eval::class_path(space, o),
            kind.kind_name()
        )));
    }
    checked_skip(vm, o, name)?;
    match space.read(o, PropAddr::scalar(p))? {
        Value::Bool(b) => Ok(Some(*b)),
        other => Err(script(format!("{}.{name} holds {}, not a bool", ow_attr::eval::class_path(space, o), other.kind_name()))),
    }
}

/// Whether `class` or a loaded ancestor has `path` (case-insensitive). Loads nothing.
fn derives_from_path(space: &ObjectSpace, class: ClassId, path: &str) -> bool {
    let mut cursor = Some(class);
    for _ in 0..256 {
        let Some(c) = cursor else {
            return false;
        };
        let Some(layout) = space.classes.get_layout(c) else {
            return false;
        };
        if layout.path().as_str().eq_ignore_ascii_case(path) {
            return true;
        }
        cursor = layout.super_class();
    }
    false
}

/// Resolves the `SourceActor` for `this` via `Actor.GetAController` across all 322 `Engine.Actor` classes
/// (`NATIVE_PHASELOCK_TARGET_AND_ACTOR_TRACE_GAPS.md` §3.2, UNVERIFIED):
/// - `Engine.Controller` subtree: resident `this.Pawn` if non-null, else `this`;
/// - any other `Engine.Actor` subclass: `this`;
/// - non-`Actor` or engine-native stand-in blocking the super chain: `NotPorted`.
fn resolve_trace_source(vm: &Vm, this: ObjRef) -> Result<ObjRef, VmError> {
    let space = &vm.space;
    let start_class = space.heap.get(this)?.class;
    let controller = space.classes.by_path("Engine.Controller");
    let actor = space.classes.by_path("Engine.Actor");
    let mut cur = Some(start_class);
    for _ in 0..256 {
        let Some(cid) = cur else {
            break;
        };
        if controller == Some(cid) {
            if let Some(pawn) = required_object_field(vm, this, "Pawn")? {
                resident(vm, pawn, "the actor")?;
                return Ok(pawn);
            }
            return Ok(this);
        }
        if actor == Some(cid) {
            return Ok(this);
        }
        if space.classes.is_native(cid) {
            break;
        }
        let Some(layout) = space.classes.get_layout(cid) else {
            break;
        };
        cur = layout.super_class();
    }
    Err(not_ported(format!(
        "Actor.Trace: the trace source of {} (class chain does not reach Engine.Actor)",
        ow_attr::eval::class_path(space, this)
    )))
}

/// Prepares the exact miss `TraceHitInfo` struct (`NATIVE_PHASELOCK_TARGET_AND_ACTOR_TRACE_GAPS.md` §3.1, UNVERIFIED):
/// `Material = None`, `PhysMaterial = GEngine.DefaultPhysMaterial`, `Item = -1`, `LevelIndex = -1`,
/// `BoneName = None`, `HitComponent = None`. Refuses with `NotPorted` if [`EngineObject`] is absent or unresident.
fn prepare_miss_hit_info(vm: &Vm, info_arg: &Value) -> Result<Value, VmError> {
    let space = &vm.space;
    let s = info_arg
        .as_struct()
        .ok_or_else(|| script(format!("HitInfo is a {}, not a struct", info_arg.kind_name())))?;
    let hit_layout = space
        .classes
        .struct_layout(s.ty)
        .ok_or_else(|| script("HitInfo struct has no layout".to_string()))?;
    if !hit_layout
        .path()
        .as_str()
        .rsplit('.')
        .next()
        .is_some_and(|n| n.eq_ignore_ascii_case("TraceHitInfo"))
    {
        return Err(script(format!(
            "HitInfo is a {}, not a TraceHitInfo struct",
            hit_layout.path().as_str()
        )));
    }
    let engine = match vm.service::<EngineObject>() {
        Some(svc) => svc
            .try_borrow()
            .map_err(|_| VmError::ServiceBorrowed("EngineObject"))?
            .0,
        None => {
            return Err(option_refusal("a HitInfo argument without EngineObject.DefaultPhysMaterial"));
        }
    };
    resident(vm, engine, "the engine")?;
    let default_phys_mat = required_object_field(vm, engine, "DefaultPhysMaterial")?;
    if let Some(pm) = default_phys_mat {
        resident(vm, pm, "the physical material")?;
    }

    let (idx_mat, k_mat) = struct_scalar_field(space, s.ty, "Material", "HitInfo")?;
    let (idx_phys, k_phys) = struct_scalar_field(space, s.ty, "PhysMaterial", "HitInfo")?;
    let (idx_item, k_item) = struct_scalar_field(space, s.ty, "Item", "HitInfo")?;
    let (idx_lvl, k_lvl) = struct_scalar_field(space, s.ty, "LevelIndex", "HitInfo")?;
    let (idx_bone, k_bone) = struct_scalar_field(space, s.ty, "BoneName", "HitInfo")?;
    let (idx_comp, k_comp) = struct_scalar_field(space, s.ty, "HitComponent", "HitInfo")?;
    if !matches!(k_mat, PropKind::Object { .. })
        || !matches!(k_phys, PropKind::Object { .. })
        || !matches!(k_item, PropKind::Int)
        || !matches!(k_lvl, PropKind::Int)
        || !matches!(k_bone, PropKind::Name)
        || !matches!(k_comp, PropKind::Object { .. })
    {
        return Err(script("HitInfo does not declare the expected TraceHitInfo field kinds".to_string()));
    }
    for (idx, field_name) in [
        (idx_mat, "Material"),
        (idx_phys, "PhysMaterial"),
        (idx_item, "Item"),
        (idx_lvl, "LevelIndex"),
        (idx_bone, "BoneName"),
        (idx_comp, "HitComponent"),
    ] {
        if idx >= s.fields.len() {
            return Err(script(format!("HitInfo is truncated (missing {field_name} slot {idx})")));
        }
    }

    let none_name = space
        .names
        .find("None")
        .ok_or_else(|| script("HitInfo cannot resolve the None name without interning".to_string()))?;
    let mut out = info_arg.clone();
    let out_s = out
        .struct_mut()
        .ok_or_else(|| script("HitInfo is not a struct".to_string()))?;
    for (idx, val, field_name) in [
        (idx_mat, Value::Object(None), "Material"),
        (idx_phys, Value::Object(default_phys_mat), "PhysMaterial"),
        (idx_item, Value::Int(-1), "Item"),
        (idx_lvl, Value::Int(-1), "LevelIndex"),
        (idx_bone, Value::Name(none_name), "BoneName"),
        (idx_comp, Value::Object(None), "HitComponent"),
    ] {
        let slot = out_s
            .fields
            .get_mut(idx)
            .ok_or_else(|| script(format!("HitInfo is truncated (missing {field_name} slot {idx})")))?;
        *slot = val;
    }
    Ok(out)
}

/// The query the preflight settled.
struct Query {
    start: [f32; 3],
    end: [f32; 3],
    extent: [f32; 3],
    trace_actors: bool,
    flags: u32,
    has_hit_info: bool,
}

/// The proven trace outcome (either a miss, the L14-R5 mapless stand-in miss, or a BSP hit returning `WorldInfo`).
#[derive(Debug)]
enum TraceAnswer {
    Miss,
    /// Hub ruling L14-R5: `bTraceActors == false` on a mapless `NoLevel` world with [`NoLevelWorldGeometryTraceMiss`].
    NoLevelWorldGeomMiss,
    BspHit {
        world_info: ObjRef,
        location: [f32; 3],
        normal: [f32; 3],
    },
}

/// Prepared out-parameter values from preflight.
struct PreparedOuts {
    zero_location: Value,
    zero_normal: Value,
    miss_hit_info: Option<Value>,
}

/// The native (module documentation).
pub fn trace(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let this = c.this.ok_or_else(|| script("called with no actor".to_string()))?;
    let (source, query, outs) = preflight(c, this)?;
    let ans = answer(c.vm, source, &query)?;
    match ans {
        TraceAnswer::Miss | TraceAnswer::NoLevelWorldGeomMiss => {
            let log_stand_in = matches!(ans, TraceAnswer::NoLevelWorldGeomMiss);
            let before = crate::pools::Counters::read(c.vm);
            let res: Result<Value, VmError> = (|| {
                c.set_out(HIT_LOCATION, outs.zero_location)?;
                c.set_out(HIT_NORMAL, outs.zero_normal)?;
                if let Some(info) = outs.miss_hit_info {
                    c.set_out(HIT_INFO, info)?;
                }
                if log_stand_in {
                    c.vm.log.push(NO_LEVEL_WORLD_GEOM_TRACE_MISS_LINE.to_string());
                }
                Ok(Value::Object(None))
            })();
            res.map_err(|e| crate::pools::after_counted_writes(c.vm, before, e))
        }
        TraceAnswer::BspHit { world_info, location, normal } => {
            let hit_location = with_xyz(&c.vm.space, &outs.zero_location, location, "HitLocation")?;
            let hit_normal = with_xyz(&c.vm.space, &outs.zero_normal, normal, "HitNormal")?;
            c.check_out(HIT_LOCATION, &hit_location)?;
            c.check_out(HIT_NORMAL, &hit_normal)?;
            let before = crate::pools::Counters::read(c.vm);
            let res: Result<Value, VmError> = (|| {
                c.set_out(HIT_LOCATION, hit_location)?;
                c.set_out(HIT_NORMAL, hit_normal)?;
                Ok(Value::Object(Some(world_info)))
            })();
            res.map_err(|e| crate::pools::after_counted_writes(c.vm, before, e))
        }
    }
}

/// Steps 1 to 6 of the module documentation: resolved trace source, query, and prepared out answers. Reads only.
fn preflight(c: &NativeCall<'_>, this: ObjRef) -> Result<(ObjRef, Query, PreparedOuts), VmError> {
    let vm: &Vm = c.vm;
    let space = &vm.space;
    resident(vm, this, "the actor")?;
    // Step 2, the arguments' shapes.
    let supplied = |i: usize| c.has(i);
    let end = vector(space, c.arg(TRACE_END)?, "TraceEnd")?;
    let start = if supplied(TRACE_START) { Some(vector(space, c.arg(TRACE_START)?, "TraceStart")?) } else { None };
    let trace_actors = if supplied(TRACE_ACTORS) {
        match c.arg(TRACE_ACTORS)? {
            Value::Bool(b) => Some(*b),
            other => return Err(script(format!("bTraceActors is a {}, not a bool", other.kind_name()))),
        }
    } else {
        None
    };
    let extent = if supplied(EXTENT) { vector(space, c.arg(EXTENT)?, "Extent")? } else { [0.0; 3] };
    let extra = if supplied(EXTRA_FLAGS) {
        match c.arg(EXTRA_FLAGS)? {
            Value::Int(i) => i64::from(*i),
            Value::Byte(b) => i64::from(*b),
            other => return Err(script(format!("ExtraTraceFlags is a {}, not an int", other.kind_name()))),
        }
    } else {
        0
    };
    let listeners = if supplied(BULLET_LISTENERS) {
        match c.arg(BULLET_LISTENERS)? {
            Value::Bool(b) => *b,
            other => return Err(script(format!("bTraceBulletListeners is a {}, not a bool", other.kind_name()))),
        }
    } else {
        false
    };
    let _listener_source = if supplied(LISTENER_SOURCE) {
        match c.arg(LISTENER_SOURCE)? {
            Value::Object(o) => *o,
            Value::None => None,
            other => return Err(script(format!("BulletListenerSource is a {}, not an object", other.kind_name()))),
        }
    } else {
        None
    };

    // Step 3, T2 (§3.1):
    // - `bTraceBulletListeners` or `ExtraTraceFlags` bit 131072 activates NotifyBulletListeners (not ported).
    // - When both are clear, `BulletListenerSource` is never read (pure no-op).
    // - Unmapped `ExtraTraceFlags` bits are ignored; bits 4 and 8 are implemented directly; other mapped bits -> NotPorted.
    if listeners || (extra & EXTRA_BULLET_LISTENERS != 0) {
        return Err(option_refusal("bTraceBulletListeners / NotifyBulletListeners"));
    }
    let unported_extra = extra & EXTRA_UNPORTED_MASK;
    if unported_extra != 0 {
        return Err(option_refusal(&format!("ExtraTraceFlags {extra} (mapped bit mask {unported_extra})")));
    }

    let has_hit_info = supplied(HIT_INFO);
    let miss_hit_info = if has_hit_info {
        let info_out = vm
            .function(c.function)
            .and_then(|f| f.params.get(HIT_INFO))
            .is_some_and(|p| p.is_out());
        if !info_out {
            return Err(script("the function does not declare HitInfo as out".to_string()));
        }
        let prepared = prepare_miss_hit_info(vm, c.arg(HIT_INFO)?)?;
        c.check_out(HIT_INFO, &prepared)?;
        Some(prepared)
    } else {
        None
    };

    // Step 4, T3 (§3.2): `Actor.GetAController` across all 322 `Actor` classes.
    let source = resolve_trace_source(vm, this)?;

    // Step 5, T4.
    if collision_model(vm)?.is_none() {
        return Err(NotYet::layer_absent(NO_COLLISION, COLLISION_LAYER, RECORD).into());
    }
    // The defaults (note section 1), read from the resident receiver.
    let start = match start {
        Some(s) => s,
        None => vector(space, &own_field(vm, this, "Location")?, "Location")?,
    };
    let trace_actors = match trace_actors {
        Some(b) => b,
        None => match own_field(vm, this, "bCollideActors")? {
            Value::Bool(b) => b,
            other => return Err(script(format!("bCollideActors is a {}, not a bool", other.kind_name()))),
        },
    };
    // Host safety boundary (§3.5): non-finite endpoints/extent, negative extent, or overflowing swept box -> NotPorted.
    if !start.iter().chain(&end).chain(&extent).all(|v| v.is_finite())
        || extent.iter().any(|&e| e < 0.0)
        || !swept_segment(start, end, extent).is_sound()
    {
        return Err(not_ported(BAD_QUERY));
    }
    // Step 6, the out destinations, before any write.
    let outs = vm
        .function(c.function)
        .map(|f| [HIT_LOCATION, HIT_NORMAL].iter().all(|&i| f.params.get(i).is_some_and(|p| p.is_out())));
    if c.arg_count() <= HIT_NORMAL || outs != Some(true) {
        return Err(script("the function does not declare HitLocation and HitNormal as out".to_string()));
    }
    let zero_location = zeroed(space, c.arg(HIT_LOCATION)?, "HitLocation")?;
    let zero_normal = zeroed(space, c.arg(HIT_NORMAL)?, "HitNormal")?;
    c.check_out(HIT_LOCATION, &zero_location)?;
    c.check_out(HIT_NORMAL, &zero_normal)?;

    let mut flags = trace_flags(trace_actors, extra);
    if has_hit_info {
        flags |= TRACE_MATERIAL;
    }
    Ok((
        source,
        Query { start, end, extent, trace_actors, flags, has_hit_info },
        PreparedOuts { zero_location, zero_normal, miss_hit_info },
    ))
}

/// The box `extent` swept from `start` to `end`, as bounds.
fn swept_segment(start: [f32; 3], end: [f32; 3], extent: [f32; 3]) -> Bounds {
    let mut b = Bounds { min: [0.0; 3], max: [0.0; 3] };
    for k in 0..3 {
        b.min[k] = start[k].min(end[k]) - extent[k];
        b.max[k] = start[k].max(end[k]) + extent[k];
    }
    b
}

/// Whether `start`'s `Owner` chain reaches `target` (cycle-guarded at 256 steps). Any unloaded/failed/short link
/// refuses with `NotPorted` (§3.4 & §3.5).
fn owner_chain_reaches(vm: &Vm, start: ObjRef, target: ObjRef) -> Result<bool, VmError> {
    let space = &vm.space;
    let mut seen = vec![start];
    let mut cur = start;
    for _ in 0..256 {
        resident(vm, cur, "the actor")?;
        let class = space.heap.get(cur)?.class;
        if space.prop(class, "Owner").is_none() {
            return Ok(false);
        }
        let Some(next) = required_object_field(vm, cur, "Owner")? else {
            return Ok(false);
        };
        if next == target {
            return Ok(true);
        }
        if seen.contains(&next) {
            return Ok(false);
        }
        seen.push(next);
        cur = next;
    }
    Ok(false)
}

/// Evaluates read source-aware owner and primitive filters (`NATIVE_PHASELOCK_TARGET_AND_ACTOR_TRACE_GAPS.md` §3.4,
/// UNVERIFIED) when bounds meet `region`. Returns `Ok(true)` iff the candidate is provably skipped (a miss).
fn candidate_filtered_out(
    vm: &Vm,
    part: ObjRef,
    owner: ObjRef,
    source: ObjRef,
    q: &Query,
) -> Result<bool, VmError> {
    let space = &vm.space;
    // Primitive BulletListener skip (unless TRACE_BULLET_LISTENERS is set).
    if q.flags & TRACE_BULLET_LISTENERS == 0 && optional_bool_field(vm, part, "BulletListener")? == Some(true) {
        return Ok(true);
    }
    // Primitive BlockZeroExtent / BlockNonZeroExtent check when declared.
    let block_extent = if q.extent == [0.0; 3] { "BlockZeroExtent" } else { "BlockNonZeroExtent" };
    if optional_bool_field(vm, part, block_extent)? == Some(false) {
        return Ok(true);
    }

    let owner_class = space.heap.get(owner)?.class;
    let source_class = space.heap.get(source)?.class;

    // Volume / BlockingVolume / PhysicsVolume rules (PR #946 §3 & #950 §3.4).
    let is_physics_vol = derives_from_path(space, owner_class, "Engine.PhysicsVolume");
    let is_blocking_vol = derives_from_path(space, owner_class, "Engine.BlockingVolume");
    let is_volume = is_physics_vol || is_blocking_vol || derives_from_path(space, owner_class, "Engine.Volume");
    if is_volume {
        if optional_bool_field(vm, owner, "bPawnsOnly")? == Some(true)
            && !derives_from_path(space, source_class, "Engine.Pawn")
        {
            return Ok(true);
        }
        if is_physics_vol && (q.flags & TRACE_PHYSICS_VOLUMES != 0) {
            return Ok(false);
        }
        let world_geom = optional_bool_field(vm, owner, "bWorldGeometry")?;
        if world_geom == Some(true) && (q.flags & WORLD_GEOMETRY != 0) {
            return Ok(false);
        }
        if !is_physics_vol
            && !is_blocking_vol
            && derives_from_path(space, source_class, "Engine.Projectile")
            && optional_bool_field(vm, owner, "bBlockProjectiles")? == Some(false)
        {
            return Ok(true);
        }
        if world_geom == Some(false) && (q.flags & VOLUMES == 0) {
            return Ok(true);
        }
        return Ok(false);
    }

    // Mover (`InterpActor` / `KActor`) rules: cleared by `ExtraTraceFlags` bit 4 (`EXTRA_NO_MOVERS`).
    if derives_from_path(space, owner_class, "Engine.InterpActor")
        || derives_from_path(space, owner_class, "Engine.KActor")
    {
        if q.flags & MOVERS == 0 {
            return Ok(true);
        }
        return Ok(false);
    }

    // Pawn rules: `bIgnoreAllTraces` and `PAWNS` / `bStationary` flags.
    if derives_from_path(space, owner_class, "Engine.Pawn") {
        if optional_bool_field(vm, owner, "bIgnoreAllTraces")? == Some(true) {
            return Ok(true);
        }
        if q.flags & PAWNS == 0 {
            if let Some(stationary) = optional_bool_field(vm, owner, "bStationary")?
                && !(stationary && q.flags & OTHER_ACTORS != 0)
            {
                return Ok(true);
            }
        }
        return Ok(false);
    }

    // Base `Actor` / `StaticMeshActor` / `Brush` rule when `bWorldGeometry` is explicitly declared false and
    // `OTHER_ACTORS` is clear (`bTraceActors == false`).
    let is_actor_row = space
        .classes
        .get_layout(owner_class)
        .is_some_and(|l| matches!(l.path().as_str(), "Engine.Actor" | "Engine.StaticMeshActor" | "Engine.Brush"));
    if is_actor_row && q.flags & OTHER_ACTORS == 0 && optional_bool_field(vm, owner, "bWorldGeometry")? == Some(false) {
        return Ok(true);
    }

    Ok(false)
}

/// Steps 6 and 7: returns [`TraceAnswer::Miss`], [`TraceAnswer::NoLevelWorldGeomMiss`] (L14-R5 stand-in), or
/// [`TraceAnswer::BspHit`] when proven, or a typed refusal.
fn answer(vm: &Vm, source: ObjRef, q: &Query) -> Result<TraceAnswer, VmError> {
    let model = collision_model(vm)?.ok_or_else(|| NotYet::layer_absent(NO_COLLISION, COLLISION_LAYER, RECORD))?;
    let level = if q.extent == [0.0; 3] {
        model.point_sweep(q.start, q.end)?
    } else {
        model.box_sweep(q.extent, q.start, q.end)?
    };
    let (bsp_hit, walk_end) = match level {
        Sweep::Unsupported => return Err(not_ported(LEVEL_SWEEP)),
        Sweep::Clear => (None, q.end),
        Sweep::Hit { location, normal, fraction } => {
            if !location.iter().chain(&normal).all(|v| v.is_finite())
                || !fraction.is_finite()
                || !(0.0..=1.0).contains(&fraction)
            {
                return Err(not_ported(LEVEL_SWEEP));
            }
            if q.has_hit_info {
                return Err(option_refusal("a HitInfo argument on a BSP hit (surface material resolution)"));
            }
            let dx = f64::from(location[0]) - f64::from(q.start[0]);
            let dy = f64::from(location[1]) - f64::from(q.start[1]);
            let dz = f64::from(location[2]) - f64::from(q.start[2]);
            let dist = ow_core::num::sqrt_f64(dx * dx + dy * dy + dz * dz);
            let scale = (((dist + 5.0) * f64::from(fraction)) / (dist + 0.0001)).clamp(0.0, 1.0);
            let shortened = [
                (f64::from(q.start[0]) + (f64::from(q.end[0]) - f64::from(q.start[0])) * scale) as f32,
                (f64::from(q.start[1]) + (f64::from(q.end[1]) - f64::from(q.start[1])) * scale) as f32,
                (f64::from(q.start[2]) + (f64::from(q.end[2]) - f64::from(q.start[2])) * scale) as f32,
            ];
            if !dist.is_finite() || !scale.is_finite() || !shortened.iter().all(|v| v.is_finite()) {
                return Err(not_ported(LEVEL_SWEEP));
            }
            (Some((location, normal)), shortened)
        }
    };

    if q.flags & SWEEP_HASH_MASK != 0 {
        if bsp_hit.is_none()
            && !q.trace_actors
            && model.holds_no_geometry()
            && vm.service::<NoLevelWorldGeometryTraceMiss>().is_some()
        {
            return Ok(TraceAnswer::NoLevelWorldGeomMiss);
        }
        let space = &vm.space;
        let primitive = space.classes.by_path("Engine.PrimitiveComponent");
        let is_terrain = |o: ObjRef| -> Result<bool, VmError> {
            let c = space.heap.get(o)?.class;
            Ok(derives_from_path(space, c, "Engine.Terrain") || derives_from_path(space, c, "Engine.LandscapeProxy"))
        };
        let region = swept_segment(q.start, walk_end, q.extent);
        if !region.is_sound() {
            return Err(not_ported(BAD_QUERY));
        }
        let list = actors_of(vm)?.try_borrow().map_err(|_| VmError::ServiceBorrowed("Actors"))?.list().to_vec();
        for actor in list {
            if actor == source {
                continue;
            }
            resident(vm, actor, "the actor")?;
            checked_skip(vm, actor, "bDeleteMe")?;
            if is_destroyed(space, actor)? {
                continue;
            }
            let class = space.heap.get(actor)?.class;
            let mut parts: Vec<ObjRef> = Vec::new();
            if space.prop(class, "CollisionComponent").is_some() {
                checked_skip(vm, actor, "CollisionComponent")?;
                parts.extend(object(space, actor, "CollisionComponent")?);
            }
            if space.prop(class, "Components").is_some() {
                checked_skip(vm, actor, "Components")?;
                for c in objects(space, actor, "Components")?.into_iter().flatten() {
                    if !parts.contains(&c) {
                        parts.push(c);
                    }
                }
            }
            for part in parts {
                match crate::trace_filter::part_class(space, space.heap.get(part)?.class, primitive) {
                    crate::trace_filter::PartClass::Primitive => {}
                    crate::trace_filter::PartClass::Other => continue,
                    crate::trace_filter::PartClass::Uncertain(path) => {
                        let clear = model.actor_bounds(space, part)?.is_some_and(|b| b.is_sound() && !b.meets(&region));
                        if clear {
                            continue;
                        }
                        let who = space.names.text(space.heap.get(actor)?.name);
                        let what = space.names.text(space.heap.get(part)?.name);
                        return Err(not_ported(format!(
                            "Actor.Trace: {} {path}, so whether it is a primitive is not known (the live actor \
                             component {who}'s {what})",
                            crate::trace_filter::STAND_IN_PART
                        )));
                    }
                }
                resident(vm, part, "the component")?;
                checked_skip(vm, part, "Owner")?;
                let owner = owner_of(space, part, actor)?;
                resident(vm, owner, "the actor")?;
                // Bidirectional Owner-chain exclusion (§3.4).
                if owner == source
                    || owner_chain_reaches(vm, owner, source)?
                    || owner_chain_reaches(vm, source, owner)?
                {
                    continue;
                }
                let terrain_part = is_terrain(actor)? || is_terrain(owner)?;
                if terrain_part {
                    // Terrain trace filtering tests only the terrain trace bit (8192).
                    if q.flags & TERRAIN == 0 {
                        continue;
                    }
                } else if !collide_flag(vm, part, "CollideActors")? || !collide_flag(vm, owner, "bCollideActors")? {
                    continue;
                }
                let Some(bounds) = model.actor_bounds(space, part)? else {
                    return Err(NotYet::layer_absent(NO_BOUNDS, BOUNDS_LAYER, RECORD).into());
                };
                if !bounds.is_sound() {
                    return Err(not_ported(BAD_BOUNDS));
                }
                if !bounds.meets(&region) {
                    continue;
                }
                if !terrain_part && candidate_filtered_out(vm, part, owner, source, q)? {
                    continue;
                }
                let rule = if terrain_part { TERRAIN_HANDLING } else { SOURCE_FILTERS };
                let who = space.names.text(space.heap.get(actor)?.name);
                let what = space.names.text(space.heap.get(part)?.name);
                return Err(not_ported(format!("Actor.Trace: {rule} (the live actor primitive {who}'s {what})")));
            }
        }
    }
    match bsp_hit {
        None => Ok(TraceAnswer::Miss),
        Some((location, normal)) => {
            let world_info = actors_of(vm)?
                .try_borrow()
                .map_err(|_| VmError::ServiceBorrowed("Actors"))?
                .world_info()
                .ok_or_else(|| not_ported(LEVEL_HIT))?;
            resident(vm, world_info, "the actor")?;
            Ok(TraceAnswer::BspHit { world_info, location, normal })
        }
    }
}

/// The scalar bool `name` on `o` (NATIVE_ACTOR_TRACE.md section 5): its class must declare it as one scalar bool
/// (`array_dim == 1`, not an int, not a static bool array), else a `VmError::Script` naming the class.
fn collide_flag(vm: &Vm, o: ObjRef, name: &str) -> Result<bool, VmError> {
    let space = &vm.space;
    let class = space.heap.get(o)?.class;
    let path = || space.classes.layout(class).path().to_string();
    let Some(p) = space.prop(class, name) else {
        return Err(script(format!("{} declares no {name}", path())));
    };
    if !space.classes.decl(p).is_some_and(|d| matches!(d.kind, PropKind::Bool) && d.array_dim == 1) {
        return Err(script(format!("{} declares {name} as something other than a bool", path())));
    }
    checked_skip(vm, o, name)?;
    match space.read(o, PropAddr::scalar(p))? {
        Value::Bool(b) => Ok(*b),
        other => Err(script(format!("{}.{name} holds {}, not a bool", path(), other.kind_name()))),
    }
}

#[cfg(test)]
#[path = "actor_trace_tests.rs"]
mod tests;
