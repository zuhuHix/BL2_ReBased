//! Owner: lane IMPL-ACTOR-SETPHYSICS. `Actor.SetPhysics(byte)` in `ParityMode::Off`, coded from
//! docs/verification/NATIVE_ACTOR_SET_PHYSICS.md section 3 alone (#688 at f361007, decision 2026-11-25-23). Clean
//! room: the analyst lane read the native, this lane did not. AI-assisted (Claude Code). **Every rule is UNVERIFIED in
//! the running game.** Reference binds nothing here: `ow-combat`'s hit pack keeps its plain `Physics` byte write there
//! (and only there).
//!
//! **The layers by class.** From the actor's class up to its first native class (the fitted native bit, as
//! `ow-combat`'s `pawn_interface` walk takes it): `WillowGame.WillowAIPawn` has the AI, `WillowPawn`, `Pawn` and
//! `Actor` layers; `WillowGame.WillowPawn` the last three; `GearboxFramework.GearboxPawn` and `Engine.Pawn` the `Pawn`
//! and `Actor` layers; `Engine.Actor` the `Actor` layer only; `WillowGame.WillowPlayerPawn` `WillowPawn`'s three (it
//! keeps `WillowPawn`'s body, NATIVE_LINK34_AFTER_MIND.md section 3). Any other first native class is
//! `NotYet { NotRead }`, "Actor.SetPhysics: the physics change of <class>".
//!
//! **Preflight, write-free and load-free** (reads by name lookup on resident objects; each field read must have its
//! declared kind, else `VmError::Script` naming it). The actor itself must be resident. The mode is the argument's low
//! byte. A referenced object (`PhysicsVolume`, `Base`, `CollisionComponent`) is checked for residency only on a path
//! that uses it ([`NOT_LOADED`]). In order:
//! 1. the AI layer: `PHYS_NavMeshWalking` (12) is `NotRead` ([`NAV_MESH`]); `PHYS_RigidBody` (10) with `bTearOff`
//!    clear and `Role` not `ROLE_Authority` is `NotRead` ([`RIGID_EVENT`]); `bHardAttach` set and the mode not
//!    `PHYS_Interpolating` (7) answers at once, with nothing changed;
//! 2. the same mode as now answers at once, with nothing changed;
//! 3. the transitions: into `PHYS_None`, `PHYS_Walking`, `PHYS_Rotating` or `PHYS_Spider` (0, 1, 5, 8) runs the
//!    **base search** (NATIVE_LINK34_AFTER_MIND.md section 2, lane IMPL-LINK34-AFTER-MIND): a floor trace 8 units down,
//!    then the base setter when the floor differs from `Base`. No collision service is `LayerAbsent`
//!    ([`BASE_TRACE`], [`BASE_TRACE_LAYER`]); a service with geometry, or `NoLevel` without the setting below, is
//!    `NotRead` ([`BASE_TRACE_FLAGS`]), decided first. **The stand-in** (the hub's rulings on #793, on review of #798,
//!    R1, and on #809; NATIVE_FLOOR_TRACE_FLAGS.md section 6.1, lane IMPL-FLOOR-TRACE-RULINGS; UNVERIFIED in game):
//!    only with the Off-only harness setting [`NoLevelBaseSearch`] on ([`enable_no_level_base_search`]) and a service
//!    with no geometry ([`crate::placement::NoLevel`]), the level part holds nothing to hit, and the actor part walks
//!    every live actor's primitives in the placement walk's order (`CollisionComponent`, then `Components`), each
//!    only rejecting, in the game walkers' order (the note's section 3):
//!    - a primitive that declares `Owner` and holds None (no owner), or whose owner (`trace_filter::owner_of`) is the
//!      actor itself: passed over;
//!    - the skip flag set, `BlockNonZeroExtent` clear, `CollideActors` clear, or the owner's `bCollideActors` clear:
//!      passed over;
//!    - the primitive's bounds (the bounding-cylinder rule's box) disjoint from the **swept box**: the actor's
//!      collision cylinder (radius, radius, half-height) from `Location` plus its component's `Translation`, swept
//!      down by 8 units, per axis, touching counted as meeting (the hub's ruling 2 on #809). The swept box is read
//!      and checked before the walk: a `CollisionComponent` that is not a cylinder is `NotRead`
//!      ([`BASE_EXTENT`]); a start, extent or bounds that is not finite or not non-negative is `NotRead`
//!      ([`BASE_SWEPT_BOX`]); bounds the rule does not answer keep its own `NotYet`;
//!    - the owner in the actor's `Owner` chain, or the actor in the owner's (`trace_filter::owner_chains`, the hub's
//!      ruling 1 on #809, read in the note's section 4, replacing #798's R2 "common convention"): passed over; a link
//!      the store has not loaded that decides it is `NotRead` ([`BASE_OWNER_LINK`]);
//!    - any primitive left is `NotRead` ([`BASE_CANDIDATE`]: the owner's filter and the primitive's own test are not
//!      ported).
//!
//!    With no candidate left there is no floor: with `Base` None that changes nothing (logged as a harness input at
//!    the commit, [`BASE_STAND_IN`]), with a `Base` set it is `NotRead` ([`BASE_SETTER`]). All decided here, before
//!    the mode write. Then into any other mode but `PHYS_Interpolating`, with a `Base` set, is `NotRead`
//!    ([`BASE_CLEAR`]); into or out of `PHYS_RigidBody` with a `CollisionComponent` set is `LayerAbsent`
//!    ([`RIGID_BODY`], [`RIGID_LAYER`]);
//! 4. every script event the commit will call is resolved now, as Off event dispatch resolves it (the active state,
//!    its parent states, then the class chain; `ow_vm::states::find_loaded_event`) and in loaded code only: with a
//!    `PhysicsVolume`, its `PhysicsChangedFor(actor)` on the volume's class; on the `WillowPawn` layer, each of
//!    `StoppedFalling()`, `BeganFalling(byte)`, `BeganWalking(byte)` and `StoppedWalking()` whose condition will hold
//!    (walking is `PHYS_Walking` or `PHYS_NavMeshWalking`), on the actor. Code not loaded is `NotRead`
//!    ([`code_not_loaded`]); a missing event, or one declared with other parameters, is `VmError::Script`: each
//!    parameter a scalar by value, and the volume event's object parameter of a class that accepts the actor.
//!
//! `Physics` is read after step 1, so the AI layer's answers do not depend on it. The rule is bound for `Engine`'s
//! function only, by its package-qualified identity.
//!
//! With the base search's stand-in, the transition commits are reached: `bForceFloorCheck` set on a transition into
//! `PHYS_Walking` (the `Pawn` layer, before the mode), and `Velocity` and `Acceleration` zeroed into `PHYS_None` or
//! `PHYS_Rotating` (each field of the vector set to 0, after the mode).
//!
//! **Commit, in the game's order** (each handler resolved again, load-free, right before its dispatch, so a callback
//! that changes a receiver's state is followed; review r2 of #696): `Physics` = the mode; with a `PhysicsVolume`, its
//! `PhysicsChangedFor(actor)`; the
//! four `WillowPawn` events, in that order, each when its condition holds (`BeganFalling` and `BeganWalking` get the
//! old mode). A refusal after the write is marked "stopped after partial writes: " when #518's counters or
//! `Vm::class_code_loads` moved ([`crate::pools::after_counted_writes`]).

use std::rc::Rc;

use ow_core::NotYet;
use ow_object::ids::{FuncId, ObjRef, PropAddr};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;

/// The record of the rule.
pub const RECORD: &str = "docs/verification/NATIVE_ACTOR_SET_PHYSICS.md";
/// The record of the expanded `SetPhysics` / `FindBase` / `SetBase` rules (decision 2026-12-05-27, UNVERIFIED).
pub const RECORD_GAPS: &str = "docs/verification/NATIVE_SET_PHYSICS_GAPS.md";
/// The native key.
pub const KEY: &str = "Actor.SetPhysics(byte)";
/// A read on an object the store has not loaded.
pub const NOT_LOADED: &str = "Actor.SetPhysics: an object the store has not loaded (a load is a write)";
/// Step 1's nav-mesh check and its absent layer in the headless world.
pub const NAV_MESH: &str = "Actor.SetPhysics: a WillowAIPawn's nav-mesh walking check";
pub const NAV_MESH_LAYER: &str = "navigation mesh (the headless world has none)";
/// Step 1's rigid-body event (retained for compatibility; now dispatches `WillowAIPawn.Stagger(None)`).
pub const RIGID_EVENT: &str = "Actor.SetPhysics: a WillowAIPawn's rigid-body event";
/// Step 3's base search (the floor trace and the base setter; NATIVE_LINK34_AFTER_MIND.md section 2).
pub const BASE_TRACE: &str = "Actor.SetPhysics: the base search's floor trace";
pub const BASE_TRACE_LAYER: &str = "collision (the world has no collision service)";
pub const BASE_TRACE_FLAGS: &str = "Actor.SetPhysics: the base search's floor trace (its trace flags are not decoded)";
pub const BASE_SETTER: &str = "Actor.SetPhysics: the base search's base setter";
/// The harness-input line of the stand-in.
pub const BASE_STAND_IN: &str = "harness input: Actor.SetPhysics' base search found no floor (a world with no level \
     geometry and no other actor's primitive the swept box meets; UNVERIFIED stand-in, the hub's rulings on #793, for \
     lane IMPL-COMBAT-WORLD-COLLISION and on #809)";
/// The swept box's extent when the actor's `CollisionComponent` is not a cylinder (NATIVE_FLOOR_TRACE_FLAGS.md section
/// 6.1, item 2).
pub const BASE_EXTENT: &str = "Actor.SetPhysics: the base search's extent (the bounding-cylinder fallback)";
/// A swept box or a candidate's bounds that are not well formed (NATIVE_FLOOR_TRACE_FLAGS.md section 5).
pub const BASE_SWEPT_BOX: &str = "Actor.SetPhysics: the base search's swept box (a malformed extent or bounds)";
/// An `Owner`-chain link the store has not loaded that decides a candidate (the hub's ruling 1 on #809).
pub const BASE_OWNER_LINK: &str =
    "Actor.SetPhysics: the base search's floor trace (a source Owner-chain link the store has not loaded)";
/// A candidate the game's walker would test (NATIVE_FLOOR_TRACE_FLAGS.md section 6.1, item 4).
pub const BASE_CANDIDATE: &str = "Actor.SetPhysics: the base search's floor trace (a candidate the walker tests: the \
     owner filter's blocked-by test and the primitive's swept-box test are not ported)";
/// The set-up line of [`enable_no_level_base_search`].
pub const BASE_STAND_IN_INPUT: &str = "harness input: the world turns on SetPhysics' no-floor base search for a world \
     with no level geometry (the hub's ruling on review of #798, R1; UNVERIFIED)";
/// The registration key of [`NoLevelBaseSearch`].
pub const BASE_STAND_IN_KEY: &str = "NoLevelBaseSearch";

/// The Off-only harness setting of the base search's stand-in (a VM service; its presence turns it on; module
/// documentation, step 3).
#[derive(Debug, Clone, Copy, Default)]
pub struct NoLevelBaseSearch;

/// Turns the base search's stand-in on for `vm`'s world (world set-up), logging [`BASE_STAND_IN_INPUT`]. Off only, else
/// a registration refusal; turning it on twice is a registration refusal too.
pub fn enable_no_level_base_search(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ow_core::ParityMode::Off {
        return Err(VmError::Registration {
            key: BASE_STAND_IN_KEY.to_string(),
            reason: "the base search's stand-in is an Off harness setting; Reference keeps the refusal",
        });
    }
    vm.add_service(NoLevelBaseSearch)?;
    vm.log.push(BASE_STAND_IN_INPUT.to_string());
    Ok(())
}

/// Step 3's base clearing.
pub const BASE_CLEAR: &str = "Actor.SetPhysics: clearing the base (the base setter is not ported)";
/// Step 3's rigid body, and its layer.
pub const RIGID_BODY: &str = "Actor.SetPhysics: the collision component's rigid body";
pub const RIGID_LAYER: &str = "rigid-body physics (the headless world has none)";
const WHAT: &str = "Actor.SetPhysics";

const PHYS_NONE: u8 = 0;
const PHYS_WALKING: u8 = 1;
const PHYS_FALLING: u8 = 2;
const PHYS_FLYING: u8 = 4;
const PHYS_ROTATING: u8 = 5;
const PHYS_INTERPOLATING: u8 = 7;
const PHYS_SPIDER: u8 = 8;
const PHYS_RIGID_BODY: u8 = 10;
const PHYS_NAV_MESH_WALKING: u8 = 12;
const PHYS_CUSTOM: u8 = 14;

/// `WillowNavigationHandle.PathFixMode.PathFix_Failed` (`NATIVE_SET_PHYSICS_GAPS.md` §2.1, UNVERIFIED).
const PATH_FIX_FAILED: u8 = 4;
/// `IGBXNavMeshSpecialMove.GBXNavMeshSpecialMoveType.GBXNAVSPECIALMOVE_ForceMoveToDestination` (§2.1, UNVERIFIED).
const GBX_NAV_SPECIAL_MOVE_FORCE_MOVE_TO_DEST: u8 = 2;

/// Step 4's text for an event whose code is not loaded.
pub fn code_not_loaded(event: &str, class: &str) -> String {
    format!("Actor.SetPhysics: the code of {event} on {class} is not loaded")
}

/// The layers of a class (module documentation).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Layers {
    ai: bool,
    willow: bool,
    pawn: bool,
}

/// Complete 410-class `Engine.Actor` dispatch (`NATIVE_SET_PHYSICS_GAPS.md` §1 & §6.1, UNVERIFIED).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Dispatch {
    /// `Engine.ApexDestructibleActor` and `WillowGame.WillowAICranePawn`: exact no-op.
    NoOp,
    /// `WillowGame.DeployableTurretActor`: forces `PHYS_Custom (14)` into `WillowAIPawn`.
    DeployableTurret,
    /// `Engine.SVehicle` and its subclasses: filters mode before forwarding to `Pawn`.
    SVehicle,
    /// Direct layer stack (`WillowAIPawn`, `WillowPawn`/`WillowPlayerPawn`, `Pawn`, or `Actor`).
    Layers(Layers),
}

/// The package whose `Actor.SetPhysics` the rule is for.
pub const PACKAGE: &str = "Engine";

/// Binds the rule in Off for `Engine`'s function only (its package-qualified identity, review r1 of #696, item 3):
/// keep-existing there, and another package's same-keyed function is neither bound nor shadowing. Nothing under
/// Reference (the caller binds in Off only).
pub(crate) fn register(vm: &mut Vm) -> Result<(), VmError> {
    if !vm.is_bound_in(PACKAGE, KEY) {
        vm.register_native_in(PACKAGE, KEY, Rc::new(set_physics))?;
    }
    Ok(())
}

fn script(message: String) -> VmError {
    VmError::Script { function: WHAT.to_string(), message: format!("{WHAT}: {message}") }
}

/// `NotYet { NotRead }` ([`NOT_LOADED`]) unless `o` is resident: not a store handle still unloaded (or failed), not an
/// undefined class stub, and not a stand-in with fewer slots than its class.
fn resident(vm: &Vm, o: ObjRef) -> Result<(), VmError> {
    let x = vm.space.heap.get(o)?;
    let undefined = vm.space.classes.get_layout(x.class).is_none_or(|l| !l.is_defined());
    let short = vm.space.classes.get_layout(x.class).is_some_and(|l| x.slots.len() < l.slot_count() as usize);
    if undefined || vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || short {
        return Err(NotYet::not_read(NOT_LOADED, RECORD).into());
    }
    Ok(())
}

fn require_not_skipped(vm: &Vm, o: ObjRef, name: &str) -> Result<(), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let Some(p) = vm.space.prop(class, name) else {
        return Ok(());
    };
    if vm.defs.is_skipped_or_inherited(&vm.space, o, p) {
        return Err(NotYet::not_read(
            format!("{WHAT}: {}.{name} was skipped on decode (tainted default)", class_path(vm, o)),
            RECORD_GAPS,
        )
        .into());
    }
    Ok(())
}

/// Field `name` of the resident `o`, by name lookup, with its declaration; a class that declares none is a script
/// error naming it.
fn field(vm: &Vm, o: ObjRef, name: &str) -> Result<(PropKind, Value), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| script(format!("{} declares no {name}", class_path(vm, o))))?;
    let decl = vm.space.classes.decl(p).ok_or_else(|| script(format!("{name} has no declaration")))?;
    if decl.array_dim != 1 {
        return Err(script(format!("{name} has array_dim {}, expected scalar (1)", decl.array_dim)));
    }
    if vm.defs.is_skipped_or_inherited(&vm.space, o, p) {
        return Err(NotYet::not_read(
            format!("{WHAT}: {}.{name} was skipped on decode (tainted default)", class_path(vm, o)),
            RECORD_GAPS,
        )
        .into());
    }
    let kind = decl.kind.clone();
    Ok((kind, vm.space.read(o, PropAddr::scalar(p))?.clone()))
}

fn byte(vm: &Vm, o: ObjRef, name: &str) -> Result<u8, VmError> {
    match field(vm, o, name)? {
        (PropKind::Byte { .. }, Value::Byte(b)) => Ok(b),
        (k, _) => Err(script(format!("{name} is declared as {}, not a byte", k.kind_name()))),
    }
}

fn flag(vm: &Vm, o: ObjRef, name: &str) -> Result<bool, VmError> {
    match field(vm, o, name)? {
        (PropKind::Bool, Value::Bool(b)) => Ok(b),
        (k, _) => Err(script(format!("{name} is declared as {}, not a bool", k.kind_name()))),
    }
}

fn object(vm: &Vm, o: ObjRef, name: &str) -> Result<Option<ObjRef>, VmError> {
    match field(vm, o, name)? {
        (PropKind::Object { .. }, Value::Object(x)) => Ok(x),
        (k, _) => Err(script(format!("{name} is declared as {}, not an object", k.kind_name()))),
    }
}

fn opt_flag(vm: &Vm, o: ObjRef, name: &str, default: bool) -> Result<bool, VmError> {
    let class = vm.space.heap.get(o)?.class;
    if vm.space.prop(class, name).is_none() {
        return Ok(default);
    }
    flag(vm, o, name)
}

fn opt_byte(vm: &Vm, o: ObjRef, name: &str, default: u8) -> Result<u8, VmError> {
    let class = vm.space.heap.get(o)?.class;
    if vm.space.prop(class, name).is_none() {
        return Ok(default);
    }
    byte(vm, o, name)
}

fn opt_object(vm: &Vm, o: ObjRef, name: &str) -> Result<Option<ObjRef>, VmError> {
    let class = vm.space.heap.get(o)?.class;
    if vm.space.prop(class, name).is_none() {
        return Ok(None);
    }
    object(vm, o, name)
}

fn class_path(vm: &Vm, o: ObjRef) -> String {
    vm.space
        .heap
        .get(o)
        .ok()
        .and_then(|x| vm.space.classes.get_layout(x.class))
        .map_or_else(String::new, |l| l.path().to_string())
}

/// Classifies `o` across all 410 `Engine.Actor` subclasses (`NATIVE_SET_PHYSICS_GAPS.md` §1 & §6.1, UNVERIFIED).
fn dispatch(vm: &Vm, o: ObjRef) -> Result<Dispatch, VmError> {
    let code = vm.defs.code();
    let own_class = vm.space.heap.get(o)?.class;
    let classes = &vm.space.classes;
    let is_child = |path: &str| classes.by_path(path).is_some_and(|c| classes.is_child_of(own_class, c));
    if !is_child("Engine.Actor") {
        return Err(NotYet::not_read(format!("Actor.SetPhysics: the physics change of {}", class_path(vm, o)), RECORD).into());
    }
    let mut cursor = Some(own_class);
    while let Some(c) = cursor {
        let Some(layout) = classes.get_layout(c) else {
            break;
        };
        let native = match code.key_of(c) {
            Some(k) => code.class(k).body.as_ref().map_or(true, |b| b.is_native()),
            None => classes.is_native(c),
        };
        if native {
            let native_is_child = |p: &str| classes.by_path(p).is_some_and(|base| classes.is_child_of(c, base));
            if native_is_child("Engine.ApexDestructibleActor") || native_is_child("WillowGame.WillowAICranePawn") {
                return Ok(Dispatch::NoOp);
            }
            if native_is_child("WillowGame.DeployableTurretActor") {
                return Ok(Dispatch::DeployableTurret);
            }
            if native_is_child("WillowGame.WillowAIPawn") {
                return Ok(Dispatch::Layers(Layers { ai: true, willow: true, pawn: true }));
            }
            if native_is_child("WillowGame.WillowPawn") {
                return Ok(Dispatch::Layers(Layers { ai: false, willow: true, pawn: true }));
            }
            if native_is_child("Engine.SVehicle") {
                return Ok(Dispatch::SVehicle);
            }
            if native_is_child("Engine.Pawn") {
                return Ok(Dispatch::Layers(Layers { ai: false, willow: false, pawn: true }));
            }
            return Ok(Dispatch::Layers(Layers { ai: false, willow: false, pawn: false }));
        }
        cursor = layout.super_class();
    }
    Err(NotYet::not_read(format!("Actor.SetPhysics: the physics change of {}", class_path(vm, o)), RECORD).into())
}

/// Reads struct field `name` from a `Value::Struct`.
fn struct_field(vm: &Vm, v: &Value, name: &str) -> Option<Value> {
    let s = v.as_struct()?;
    let id = vm.space.names.find(name)?;
    let (i, _) = vm.space.classes.struct_layout(s.ty)?.field(id)?;
    s.fields.get(usize::try_from(i).ok()?).cloned()
}

/// `WillowAIPawn` `PHYS_NavMeshWalking (12)` preflight check (`NATIVE_SET_PHYSICS_GAPS.md` §2.1 & §6.2, UNVERIFIED).
/// Returns the effective physics mode (`PHYS_NavMeshWalking` or downgraded `PHYS_Walking`) or `LayerAbsent` when
/// live nav-mesh geometry / polygon count is required. Reads only.
fn resolve_nav_mesh_walking(vm: &Vm, actor: ObjRef) -> Result<u8, VmError> {
    let Some(mind) = object(vm, actor, "MyWillowMind")? else {
        return Ok(PHYS_NAV_MESH_WALKING);
    };
    resident(vm, mind)?;
    let Some(nav) = object(vm, mind, "WillowNav")? else {
        return Ok(PHYS_NAV_MESH_WALKING);
    };
    resident(vm, nav)?;
    let old = byte(vm, actor, "Physics")?;
    let anchor_check = |vm: &Vm, nav: ObjRef| -> Result<bool, VmError> {
        let (_, anchor) = field(vm, nav, "Anchor")?;
        let nav_mesh = match struct_field(vm, &anchor, "NavMesh") {
            Some(Value::Object(o)) => o,
            other => return Err(script(format!("Anchor.NavMesh is {other:?}, not an object"))),
        };
        let poly_idx = match struct_field(vm, &anchor, "PolyIdx") {
            Some(Value::Int(i)) => i,
            other => return Err(script(format!("Anchor.PolyIdx is {other:?}, not an int"))),
        };
        if nav_mesh.is_none() || poly_idx < 0 {
            return Ok(false);
        }
        Err(NotYet::layer_absent(NAV_MESH, NAV_MESH_LAYER, RECORD_GAPS).into())
    };
    // Step 2: anchor refresh on entry (only when `Physics != PHYS_NavMeshWalking`).
    if old != PHYS_NAV_MESH_WALKING {
        let fix_mode = byte(vm, nav, "FixMode")?;
        if fix_mode != PATH_FIX_FAILED {
            return Err(NotYet::layer_absent(NAV_MESH, NAV_MESH_LAYER, RECORD_GAPS).into());
        }
        // `FixMode == PathFix_Failed`: anchor update is a no-op; validating a non-null non-negative Anchor would
        // still require `GBXNavMesh`'s polygon count (if invalid, restoring saved `LastValidAnchor` is a net no-op).
        let _ = anchor_check(vm, nav)?;
    }
    // Step 3: fallback downgrade to `PHYS_Walking (1)` based on `CachedPathParams.SearchExtent`.
    let (_, params) = field(vm, nav, "CachedPathParams")?;
    let extent = struct_field(vm, &params, "SearchExtent")
        .ok_or_else(|| script("CachedPathParams has no SearchExtent".to_string()))?;
    let mut non_zero = false;
    for axis in ["X", "Y", "Z"] {
        match struct_field(vm, &extent, axis) {
            Some(Value::Float(x)) => non_zero |= x != 0.0,
            other => return Err(script(format!("CachedPathParams.SearchExtent.{axis} is {other:?}, not a float"))),
        }
    }
    if !non_zero {
        return Ok(PHYS_NAV_MESH_WALKING);
    }
    // Check incompatibility: `ActiveSpecialNavMeshMove == 2` or Outer/pawn based on `PHYS_Interpolating (7)`.
    if byte(vm, nav, "ActiveSpecialNavMeshMove")? == GBX_NAV_SPECIAL_MOVE_FORCE_MOVE_TO_DEST {
        return Ok(PHYS_WALKING);
    }
    let classes = &vm.space.classes;
    let outer_pawn = match vm.space.heap.get(nav)?.outer {
        Some(o) => {
            let oc = vm.space.heap.get(o)?.class;
            if classes.by_path("Engine.Controller").is_some_and(|c| classes.is_child_of(oc, c)) {
                resident(vm, o)?;
                object(vm, o, "Pawn")?
            } else if classes.by_path("Engine.Pawn").is_some_and(|p| classes.is_child_of(oc, p)) {
                resident(vm, o)?;
                Some(o)
            } else {
                Some(actor)
            }
        }
        None => Some(actor),
    };
    if let Some(p) = outer_pawn {
        resident(vm, p)?;
        if let Some(base) = object(vm, p, "Base")? {
            resident(vm, base)?;
            if byte(vm, base, "Physics")? == PHYS_INTERPOLATING {
                return Ok(PHYS_WALKING);
            }
        }
    }
    // Anchor validity check: invalid (`NavMesh == None || PolyIdx < 0`) downgrades to `PHYS_Walking (1)`;
    // valid-looking anchor needs `GBXNavMesh` native polygon count (`LayerAbsent`).
    if !anchor_check(vm, nav)? {
        return Ok(PHYS_WALKING);
    }
    Ok(PHYS_NAV_MESH_WALKING)
}

/// Whether `o`'s `Role` is exactly `ROLE_Authority`, by the `Role` property's enum.
fn authority(vm: &Vm, o: ObjRef) -> Result<bool, VmError> {
    let (kind, value) = field(vm, o, "Role")?;
    let (PropKind::Byte { enum_: Some(e) }, Value::Byte(raw)) = (kind, value) else {
        return Err(script("Role is not declared as an enum byte".to_string()));
    };
    let index = vm
        .space
        .names
        .find("ROLE_Authority")
        .and_then(|id| vm.space.classes.enum_layout(e).and_then(|l| l.index_of(id)))
        .ok_or_else(|| script("Role's enum has no ROLE_Authority".to_string()))?;
    Ok(usize::from(raw) == index)
}

/// Which parameters an event must declare.
#[derive(Clone, Copy)]
enum Shape {
    None,
    Byte,
    Object,
    /// Any scalar `ObjectProperty` parameter (e.g. `WillowAIPawn.Stagger(None)`).
    AnyObject,
}

/// Step 4: the event `name` sent to `o`, in loaded code only, with the parameters `shape`. The lookup is the one Off
/// event dispatch makes (`ow_vm::states::find_loaded_event`): the active state, its parent states, then the class
/// chain (review r1 of #696, item 1). The preflight validates it, and the commit resolves it again right before each
/// dispatch, since an earlier callback may change the receiver's state (review r2 of #696). Each parameter must be a scalar
/// by value (no static array, no `out`), and an object parameter's class must accept `actor` (item 2).
fn event(vm: &Vm, o: ObjRef, name: &str, shape: Shape, actor: ObjRef) -> Result<FuncId, VmError> {
    let class = class_path(vm, o);
    let f = match ow_vm::states::find_loaded_event(vm, o, name)? {
        None => return Err(NotYet::not_read(code_not_loaded(name, &class), RECORD).into()),
        Some(None) => return Err(script(format!("{class} declares no {name}"))),
        Some(Some(f)) => f,
    };
    let params = vm.function(f).map(|d| d.params.clone()).unwrap_or_default();
    let actor_class = vm.space.heap.get(actor)?.class;
    let scalar = |p: &ow_object::layout::PropertyDecl| p.array_dim == 1 && !p.is_out();
    let fits = match (shape, params.as_slice()) {
        (Shape::None, []) => true,
        (Shape::Byte, [p]) => scalar(p) && matches!(p.kind, PropKind::Byte { .. }),
        (Shape::Object, [p]) => {
            scalar(p) && matches!(p.kind, PropKind::Object { class } if vm.space.classes.is_child_of(actor_class, class))
        }
        (Shape::AnyObject, [p]) => scalar(p) && matches!(p.kind, PropKind::Object { .. }),
        _ => false,
    };
    if !fits {
        return Err(script(format!("{class}.{name} is declared with other parameters than the rule calls")));
    }
    Ok(f)
}

/// Transition writes and events after `bHardAttach` and same-mode gates pass.
struct Transition {
    mode: u8,
    /// Optional `SetBase(new_base, new_floor)` call (`BASE_CLEAR` or `BASE_SETTER`) right after writing `Physics`.
    set_base: Option<(Option<ObjRef>, [f32; 3])>,
    /// The volume whose `PhysicsChangedFor` the commit calls (validated in preflight).
    volume: Option<ObjRef>,
    /// The `WillowPawn` events to fire, in order: name, parameter shape and arguments (validated in preflight; the
    /// handler is resolved again at dispatch, review r2 of #696).
    events: Vec<(&'static str, Shape, Vec<Value>)>,
    /// The base search passed by the stand-in (logged at the commit).
    stand_in: bool,
    /// `bForceFloorCheck` set before the mode (into `PHYS_Walking`, the `Pawn` layer).
    force_floor: bool,
    /// `Velocity` and `Acceleration` zeroed after the mode (into `PHYS_None` or `PHYS_Rotating`).
    zero: bool,
}

/// What the commit does, every check passed.
struct Plan {
    actor: ObjRef,
    layers: Layers,
    mode: u8,
    /// `WillowAIPawn.Stagger(None)` when `mode == PHYS_RigidBody && !bTearOff && Role != ROLE_Authority`, dispatched
    /// BEFORE `bHardAttach` and same-mode exits (`NATIVE_SET_PHYSICS_GAPS.md` §2.2, UNVERIFIED).
    stagger: bool,
    /// Mode transition writes/events (`None` when `Stagger(None)` fired before a `bHardAttach` or same-mode early exit).
    transition: Option<Transition>,
}

/// `FindBase` dispatch across `Engine.Actor` subclasses (`NATIVE_SET_PHYSICS_GAPS.md` §4.1 & §6.3, UNVERIFIED).
enum NavFindBase {
    /// Normal `Engine.Actor.FindBase` (calls `FindFloor(8.0)` then `SetBase` if hit actor differs from `Base`).
    Actor,
    /// `NavigationPoint` / `TargetPoint` / `DynamicPylon` with `WorldInfo.bBegunPlay == true`: exact no-op.
    NoOp,
    /// `DynamicPylon` with `WorldInfo.bBegunPlay == false`: clears `Base` via `SetBase(None, (0,0,0))`.
    ClearBase,
}

fn nav_find_base_rule(vm: &Vm, actor: ObjRef) -> Result<NavFindBase, VmError> {
    let class = vm.space.heap.get(actor)?.class;
    let classes = &vm.space.classes;
    let is_pylon = classes.by_path("Engine.DynamicPylon").is_some_and(|c| classes.is_child_of(class, c));
    let is_nav_pt = ["Engine.NavigationPoint", "Engine.TargetPoint"]
        .iter()
        .any(|p| classes.by_path(p).is_some_and(|c| classes.is_child_of(class, c)));
    if !is_pylon && !is_nav_pt {
        return Ok(NavFindBase::Actor);
    }
    let begun = match object(vm, actor, "WorldInfo")? {
        Some(wi) => {
            resident(vm, wi)?;
            flag(vm, wi, "bBegunPlay")?
        }
        None => false,
    };
    if begun {
        return Ok(NavFindBase::NoOp);
    }
    if is_pylon {
        return Ok(NavFindBase::ClearBase);
    }
    Err(NotYet::not_ported(
        "Actor.SetPhysics: pre-play NavigationPoint/TargetPoint FindBase snapping (bBegunPlay == false)",
        RECORD_GAPS,
    )
    .into())
}

/// Transition preflight after `WillowAIPawn` nav-mesh / `Stagger(None)` steps (`bHardAttach` gate through events).
/// Reads only; returns `Ok(None)` when `bHardAttach` or same-mode causes an early exit.
fn preflight_transition(vm: &Vm, actor: ObjRef, layers: Layers, mode: u8) -> Result<Option<Transition>, VmError> {
    if layers.ai && flag(vm, actor, "bHardAttach")? && mode != PHYS_INTERPOLATING {
        return Ok(None);
    }
    // Step 2.
    let old = byte(vm, actor, "Physics")?;
    if mode == old {
        return Ok(None);
    }
    // Step 3: the base search, decided here (`NATIVE_SET_PHYSICS_GAPS.md` §3-5).
    let base_search = matches!(mode, PHYS_NONE | PHYS_WALKING | PHYS_ROTATING | PHYS_SPIDER);
    let mut set_base: Option<(Option<ObjRef>, [f32; 3])> = None;
    let mut stand_in = false;
    if base_search {
        match nav_find_base_rule(vm, actor)? {
            NavFindBase::NoOp => {}
            NavFindBase::ClearBase => {
                if let Some(base) = object(vm, actor, "Base")? {
                    resident(vm, base)?;
                    super::set_base::preflight_native(vm, actor, None, [0.0, 0.0, 0.0])?;
                    set_base = Some((None, [0.0, 0.0, 0.0]));
                }
            }
            NavFindBase::Actor => {
                let sr = search_base(vm, actor)?;
                stand_in = sr.stand_in;
                let (out_actor, out_normal) = match sr.hit {
                    Some((a, n)) => (Some(a), n),
                    None => (None, [0.0, 0.0, 0.0]),
                };
                if out_actor != object(vm, actor, "Base")? {
                    super::set_base::preflight_native(vm, actor, out_actor, out_normal)?;
                    set_base = Some((out_actor, out_normal));
                }
            }
        }
    } else if mode != PHYS_INTERPOLATING
        && let Some(base) = object(vm, actor, "Base")?
    {
        resident(vm, base)?;
        super::set_base::preflight_native(vm, actor, None, [0.0, 0.0, 1.0])?;
        set_base = Some((None, [0.0, 0.0, 1.0]));
    }
    let force_floor = layers.pawn && mode == PHYS_WALKING && old != PHYS_WALKING;
    if force_floor {
        flag(vm, actor, "bForceFloorCheck")?;
    }
    let zero = matches!(mode, PHYS_NONE | PHYS_ROTATING);
    if zero {
        for f in ["Velocity", "Acceleration"] {
            if !matches!(field(vm, actor, f)?.0, PropKind::Struct(_)) {
                return Err(script(format!("{f} is not declared as a struct")));
            }
        }
    }
    if (mode == PHYS_RIGID_BODY || old == PHYS_RIGID_BODY)
        && let Some(component) = object(vm, actor, "CollisionComponent")?
    {
        resident(vm, component)?;
        return Err(NotYet::layer_absent(RIGID_BODY, RIGID_LAYER, RECORD).into());
    }
    // Step 4, the events the commit will call.
    let volume = match object(vm, actor, "PhysicsVolume")? {
        Some(v) => {
            resident(vm, v)?;
            event(vm, v, "PhysicsChangedFor", Shape::Object, actor)?;
            Some(v)
        }
        None => None,
    };
    let mut events = Vec::new();
    if layers.willow {
        let walking = |m: u8| m == PHYS_WALKING || m == PHYS_NAV_MESH_WALKING;
        let old_arg = || vec![Value::Byte(old)];
        let cases: [(&str, &'static str, bool, Shape, Vec<Value>); 4] = [
            ("bNotifyStopFalling", "StoppedFalling", old == PHYS_FALLING && mode != PHYS_FALLING, Shape::None, vec![]),
            ("bNotifyBeginFalling", "BeganFalling", old != PHYS_FALLING && mode == PHYS_FALLING, Shape::Byte, old_arg()),
            ("bNotifyBeginWalking", "BeganWalking", !walking(old) && walking(mode), Shape::Byte, old_arg()),
            ("bNotifyStopWalking", "StoppedWalking", walking(old) && !walking(mode), Shape::None, vec![]),
        ];
        for (notify, name, transition, shape, args) in cases {
            if transition && flag(vm, actor, notify)? {
                event(vm, actor, name, shape, actor)?;
                events.push((name, shape, args));
            }
        }
    }
    Ok(Some(Transition { mode, set_base, volume, events, stand_in, force_floor, zero }))
}

/// The preflight (module documentation): `Ok(None)` when nothing changes. Reads only.
fn preflight(vm: &Vm, actor: ObjRef, mut mode: u8) -> Result<Option<Plan>, VmError> {
    resident(vm, actor)?;
    let layers = match dispatch(vm, actor)? {
        Dispatch::NoOp => return Ok(None),
        Dispatch::DeployableTurret => {
            mode = PHYS_CUSTOM;
            Layers { ai: true, willow: true, pawn: true }
        }
        Dispatch::SVehicle => {
            let allowed = matches!(mode, PHYS_RIGID_BODY | PHYS_NONE | PHYS_INTERPOLATING)
                || (mode == PHYS_FLYING && flag(vm, actor, "bAllowPhysFlying")?);
            if !allowed {
                return Ok(None);
            }
            Layers { ai: false, willow: false, pawn: true }
        }
        Dispatch::Layers(l) => l,
    };
    // Step 1, the AI layer, before `bHardAttach` and same-mode gates (`NATIVE_SET_PHYSICS_GAPS.md` §2).
    let mut stagger = false;
    if layers.ai {
        if mode == PHYS_NAV_MESH_WALKING {
            mode = resolve_nav_mesh_walking(vm, actor)?;
        }
        if mode == PHYS_RIGID_BODY && !flag(vm, actor, "bTearOff")? && !authority(vm, actor)? {
            event(vm, actor, "Stagger", Shape::AnyObject, actor)?;
            stagger = true;
        }
    }
    let transition = preflight_transition(vm, actor, layers, mode)?;
    if !stagger && transition.is_none() {
        return Ok(None);
    }
    Ok(Some(Plan { actor, layers, mode, stagger, transition }))
}

/// Outcome of `search_base` under `NoLevelBaseSearch`.
struct BaseSearchResult {
    /// Nearest `CylinderComponent` hit `(actor, normal)`, or `None` when no floor was hit.
    hit: Option<(ObjRef, [f32; 3])>,
    /// Whether the no-floor stand-in log line should be emitted at commit.
    stand_in: bool,
}

/// `CylinderComponent.LineCheck` (swept-box vs cylinder; `NATIVE_SET_PHYSICS_GAPS.md` §5.1, UNVERIFIED).
/// Returns `Some((hit_time, hit_normal))` on hit, `None` on miss.
pub fn cylinder_line_check(
    start: [f32; 3],
    end: [f32; 3],
    extent: [f32; 3],
    center: [f32; 3],
    radius: f32,
    half_height: f32,
) -> Option<(f32, [f32; 3])> {
    let rx = extent[0] + radius;
    let ry = extent[1] + radius;
    let h = extent[2] + half_height;
    let halves = [rx, ry, h];
    // 3. AABB pre-check (NaN and degenerate lo > hi fail cleanly).
    for axis in 0..3 {
        let lo = center[axis] - halves[axis];
        let hi = center[axis] + halves[axis];
        if lo > hi {
            return None;
        }
        if !(start[axis] <= hi || end[axis] <= hi) || !(start[axis] >= lo || end[axis] >= lo) {
            return None;
        }
        if start[axis].is_nan() || end[axis].is_nan() || lo.is_nan() || hi.is_nan() {
            return None;
        }
    }
    // 4. Vertical slab clip (boundary equality included so grazing endpoints close [t0, t1]).
    let mut t0 = 0.0f32;
    let mut t1 = 1.0f32;
    let mut normal = [0.0f32, 0.0, 1.0];
    let top = center[2] + h;
    let bot = center[2] - h;
    let dz = end[2] - start[2];
    if start[2] > top && end[2] <= top {
        let t = (top - start[2]) / dz;
        if t > t0 {
            t0 = t;
            normal = [0.0, 0.0, 1.0];
        }
    } else if start[2] <= top && end[2] > top {
        let t = (top - start[2]) / dz;
        if t < t1 {
            t1 = t;
        }
    }
    if start[2] < bot && end[2] >= bot {
        let t = (bot - start[2]) / dz;
        if t > t0 {
            t0 = t;
            normal = [0.0, 0.0, -1.0];
        }
    } else if start[2] >= bot && end[2] < bot {
        let t = (bot - start[2]) / dz;
        if t < t1 {
            t1 = t;
        }
    }
    if !(t0 < t1) {
        return None;
    }
    // 5. Horizontal cylinder check (R = rx = Ex + CollisionRadius).
    let dx = end[0] - start[0];
    let dy = end[1] - start[1];
    let ox = start[0] - center[0];
    let oy = start[1] - center[1];
    let a = dx * dx + dy * dy;
    let b = 2.0 * (dx * ox + dy * oy);
    let c = ox * ox + oy * oy - rx * rx;
    let sqrt_f32 = |x: f32| ow_core::num::sqrt_f64(f64::from(x)) as f32;
    if c < 1.0 && start[2] > bot && start[2] < top {
        if dx * ox + dy * oy < -0.1 {
            let len = sqrt_f32(ox * ox + oy * oy);
            let n = if len > 0.0 { [ox / len, oy / len, 0.0] } else { [1.0, 0.0, 0.0] };
            return Some((0.0, n));
        }
        return None;
    }
    let disc = b * b - 4.0 * a * c;
    if disc < 0.0 || disc.is_nan() {
        return None;
    }
    if a >= 1e-8 {
        let root = sqrt_f32(disc);
        let enter = (-b - root) / (2.0 * a);
        let exit = (-b + root) / (2.0 * a);
        if enter > t0 {
            t0 = enter;
            let hx = ox + dx * t0;
            let hy = oy + dy * t0;
            let len = sqrt_f32(hx * hx + hy * hy);
            normal = if len > 0.0 { [hx / len, hy / len, 0.0] } else { [0.0, 0.0, 1.0] };
        }
        if exit < t1 {
            t1 = exit;
        }
        if t0 >= t1 {
            return None;
        }
    } else if c > 0.0 {
        return None;
    }
    // 6. Hit output: non-accurate trace subtracts 0.001 and clamps to [0, 1].
    let time = (t0 - 0.001).clamp(0.0, 1.0);
    Some((time, normal))
}

/// Exact-class owner filter rows read in `NATIVE_FLOOR_TRACE_FLAGS.md` §3 (UNVERIFIED).
/// Subclasses are not inherited because they may override the native filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FloorOwnerRow {
    /// `Engine.Actor`, `Engine.StaticMeshActor`, `Engine.Brush`, `Engine.Terrain`.
    Actor,
    /// `Engine.InterpActor`, `Engine.KActor`.
    Mover,
    /// `Engine.Pawn`.
    Pawn,
    /// `WillowGame.WillowPawn`, `WillowGame.WillowAIPawn`, `WillowGame.WillowPlayerPawn`.
    WillowPawn(ActorFilterKind),
}

/// Actor class family for the blocked-by and ignore-blocking virtuals (`NATIVE_FLOOR_TRACE_FLAGS.md` §3, UNVERIFIED).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActorFilterKind {
    Actor,
    Pawn,
    WillowPawn,
    WillowAIPawn,
    WillowPlayerPawn,
}

impl FloorOwnerRow {
    fn filter_kind(self) -> ActorFilterKind {
        match self {
            FloorOwnerRow::Actor | FloorOwnerRow::Mover => ActorFilterKind::Actor,
            FloorOwnerRow::Pawn => ActorFilterKind::Pawn,
            FloorOwnerRow::WillowPawn(kind) => kind,
        }
    }
}

fn floor_owner_row(space: &ow_object::heap::ObjectSpace, class: ow_object::ids::ClassId) -> Option<FloorOwnerRow> {
    const ALLOW: [(&str, FloorOwnerRow); 10] = [
        ("Engine.Actor", FloorOwnerRow::Actor),
        ("Engine.StaticMeshActor", FloorOwnerRow::Actor),
        ("Engine.Brush", FloorOwnerRow::Actor),
        ("Engine.Terrain", FloorOwnerRow::Actor),
        ("Engine.InterpActor", FloorOwnerRow::Mover),
        ("Engine.KActor", FloorOwnerRow::Mover),
        ("Engine.Pawn", FloorOwnerRow::Pawn),
        ("WillowGame.WillowPawn", FloorOwnerRow::WillowPawn(ActorFilterKind::WillowPawn)),
        ("WillowGame.WillowAIPawn", FloorOwnerRow::WillowPawn(ActorFilterKind::WillowAIPawn)),
        ("WillowGame.WillowPlayerPawn", FloorOwnerRow::WillowPawn(ActorFilterKind::WillowPlayerPawn)),
    ];
    ALLOW.into_iter().find(|(path, _)| space.classes.by_path(path) == Some(class)).map(|(_, row)| row)
}

/// Resolves `source`'s blocked-by / ignore-blocking class family by walking up to its first native class
/// (same native walk as [`dispatch`]). Script-only subclasses inherit their native parent's virtual.
fn source_filter_kind(vm: &Vm, source: ObjRef) -> Result<Option<ActorFilterKind>, VmError> {
    let code = vm.defs.code();
    let classes = &vm.space.classes;
    let mut cursor = Some(vm.space.heap.get(source)?.class);
    while let Some(c) = cursor {
        let Some(layout) = classes.get_layout(c) else {
            break;
        };
        let native = match code.key_of(c) {
            Some(k) => code.class(k).body.as_ref().map_or(true, |b| b.is_native()),
            None => classes.is_native(c),
        };
        if native {
            return Ok(floor_owner_row(&vm.space, c).map(FloorOwnerRow::filter_kind));
        }
        cursor = layout.super_class();
    }
    Ok(None)
}

/// Encroacher test (`NATIVE_FLOOR_TRACE_FLAGS.md` §3, UNVERIFIED):
/// `bCollideActors && (Physics == PHYS_RigidBody || Physics == PHYS_Interpolating || bCollideAsEncroacher)`.
fn is_encroacher(vm: &Vm, o: ObjRef) -> Result<bool, VmError> {
    if !opt_flag(vm, o, "bCollideActors", false)? {
        return Ok(false);
    }
    let phys = opt_byte(vm, o, "Physics", PHYS_NONE)?;
    if phys == PHYS_RIGID_BODY || phys == PHYS_INTERPOLATING {
        return Ok(true);
    }
    opt_flag(vm, o, "bCollideAsEncroacher", false)
}

/// Ignore-blocking test (`NATIVE_FLOOR_TRACE_FLAGS.md` §3, UNVERIFIED).
fn ignores_blocking(vm: &Vm, a: ObjRef, a_kind: ActorFilterKind, other: ObjRef) -> Result<bool, VmError> {
    if a_kind == ActorFilterKind::WillowAIPawn {
        return Err(NotYet::not_read(BASE_CANDIDATE, RECORD_FLOOR).into());
    }
    if matches!(a_kind, ActorFilterKind::WillowPawn | ActorFilterKind::WillowPlayerPawn)
        && opt_flag(vm, other, "bIsWillowInteractiveObject", false)?
    {
        return Err(NotYet::not_read(BASE_CANDIDATE, RECORD_FLOOR).into());
    }
    if matches!(a_kind, ActorFilterKind::Pawn | ActorFilterKind::WillowPawn | ActorFilterKind::WillowPlayerPawn)
        && opt_byte(vm, a, "Physics", PHYS_NONE)? == PHYS_RIGID_BODY
        && opt_flag(vm, other, "bIgnoreRigidBodyPawns", false)?
    {
        return Ok(true);
    }
    if opt_flag(vm, a, "bIgnoreEncroachers", false)? && is_encroacher(vm, other)? {
        return Ok(true);
    }
    Ok(false)
}

/// The source's blocked-by test (`NATIVE_FLOOR_TRACE_FLAGS.md` §3, UNVERIFIED).
fn source_blocked_by(
    vm: &Vm,
    source: ObjRef,
    owner: ObjRef,
    owner_kind: ActorFilterKind,
    part: ObjRef,
) -> Result<bool, VmError> {
    let Some(source_kind) = source_filter_kind(vm, source)? else {
        return Err(NotYet::not_read(BASE_CANDIDATE, RECORD_FLOOR).into());
    };
    // Willow pawn overrides (most-derived first, falling back up to Actor's body).
    if source_kind == ActorFilterKind::WillowPlayerPawn {
        if opt_flag(vm, owner, "bIsBlockingMesh", false)? {
            return Err(NotYet::not_read(BASE_CANDIDATE, RECORD_FLOOR).into());
        }
        if opt_object(vm, source, "TemporaryNonBlockedBy")? == Some(owner) {
            return Ok(false);
        }
    } else if source_kind == ActorFilterKind::WillowAIPawn && opt_flag(vm, owner, "bIsBlockingMesh", false)? {
        return Err(NotYet::not_read(BASE_CANDIDATE, RECORD_FLOOR).into());
    }
    if matches!(
        source_kind,
        ActorFilterKind::WillowPawn | ActorFilterKind::WillowAIPawn | ActorFilterKind::WillowPlayerPawn
    ) && opt_flag(vm, owner, "bIsWillowInteractiveObject", false)?
    {
        return Err(NotYet::not_read(BASE_CANDIDATE, RECORD_FLOOR).into());
    }
    // Actor's body (kept by Pawn):
    // 1. PrimitiveComponent.BlockActors clear -> does not block (when declared).
    if !opt_flag(vm, part, "BlockActors", true)? {
        return Ok(false);
    }
    // 2. owner.bIsBlockingMesh set -> does not block (WillowAIPawn/WillowPlayerPawn already refused above).
    if opt_flag(vm, owner, "bIsBlockingMesh", false)? {
        return Ok(false);
    }
    // 3. owner.bWorldGeometry set -> source.bCollideWorld && owner.bBlockActors.
    if opt_flag(vm, owner, "bWorldGeometry", false)? {
        return Ok(opt_flag(vm, source, "bCollideWorld", false)? && opt_flag(vm, owner, "bBlockActors", false)?);
    }
    // 4. owner ignores source, or source ignores owner -> does not block.
    match ignores_blocking(vm, owner, owner_kind, source) {
        Ok(true) => return Ok(false),
        Ok(false) => {
            if ignores_blocking(vm, source, source_kind, owner)? {
                return Ok(false);
            }
        }
        Err(err @ VmError::NotYet(_)) => {
            if ignores_blocking(vm, source, source_kind, owner)? {
                return Ok(false);
            }
            return Err(err);
        }
        Err(err) => return Err(err),
    }
    // 5. owner is an encroacher -> source.bCollideWorld && owner.bBlockActors.
    if is_encroacher(vm, owner)? {
        return Ok(opt_flag(vm, source, "bCollideWorld", false)? && opt_flag(vm, owner, "bBlockActors", false)?);
    }
    // 6. source is an encroacher -> owner.bCollideWorld && source.bBlockActors.
    if is_encroacher(vm, source)? {
        return Ok(opt_flag(vm, owner, "bCollideWorld", false)? && opt_flag(vm, source, "bBlockActors", false)?);
    }
    // 7. otherwise -> both have bBlockActors.
    Ok(opt_flag(vm, owner, "bBlockActors", false)? && opt_flag(vm, source, "bBlockActors", false)?)
}

/// The base search's preflight (module documentation, step 3; NATIVE_FLOOR_TRACE_FLAGS.md section 6.1;
/// NATIVE_SET_PHYSICS_GAPS.md sections 4-5). Reads only.
fn search_base(vm: &Vm, actor: ObjRef) -> Result<BaseSearchResult, VmError> {
    // 1. No collision service.
    let Some(model) = crate::placement::collision_model(vm)? else {
        return Err(NotYet::layer_absent(BASE_TRACE, BASE_TRACE_LAYER, RECORD).into());
    };
    // 3. The level part: the stand-in only under its harness setting and only for a service that holds no geometry
    // (the hub's ruling on review of #798, R1; the guard kept by review r1 of #809). Decided first.
    if !model.holds_no_geometry() || vm.service::<NoLevelBaseSearch>().is_none() {
        return Err(NotYet::not_read(BASE_TRACE_FLAGS, RECORD).into());
    }
    // 4. The actor part, over every live actor's primitives in the placement walk's order.
    let space = &vm.space;
    let primitive = space.classes.by_path("Engine.PrimitiveComponent");
    let cylinder_cls = space.classes.by_path("Engine.CylinderComponent");
    let mesh_cls = space.classes.by_path("Engine.MeshComponent");
    // A handle the store has not loaded or failed to load, or a short-slotted stand-in, is an unloaded link
    // (the touch walk's rule; review of #816, item 2), so a chain never reads a missing slot.
    let unloaded = |o: ObjRef| {
        let short = vm.space.heap.get(o).ok().is_some_and(|x| {
            vm.space
                .classes
                .get_layout(x.class)
                .is_some_and(|l| x.slots.len() < l.slot_count() as usize)
        });
        vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || short
    };
    let actors = crate::actors::actors_of(vm)?;
    let list = actors.try_borrow().map_err(|_| VmError::ServiceBorrowed("Actors"))?.list().to_vec();
    // 2. The swept box, read and checked before the walk (review of #816, item 1): a source without a cylinder, or a
    // malformed extent, refuses even with no candidate.
    let swept = swept_box(vm, actor)?;
    let end = [swept.start[0], swept.start[1], swept.start[2] - FLOOR_TRACE_LENGTH];
    let swept_extent = [swept.radius, swept.radius, swept.half_height];
    let mut best: Option<(f32, ObjRef, [f32; 3])> = None;
    for walked in list {
        require_not_skipped(vm, walked, "bDeleteMe")?;
        if crate::actors::is_destroyed(space, walked)? {
            continue;
        }
        resident(vm, walked)?;
        let class = space.heap.get(walked)?.class;
        let mut parts: Vec<ObjRef> = Vec::new();
        if space.prop(class, "CollisionComponent").is_some() {
            parts.extend(object(vm, walked, "CollisionComponent")?);
        }
        if space.prop(class, "Components").is_some() {
            require_not_skipped(vm, walked, "Components")?;
            for c in crate::actors::objects(space, walked, "Components")?.into_iter().flatten() {
                if !parts.contains(&c) {
                    parts.push(c);
                }
            }
        }
        for part in parts {
            resident(vm, part)?;
            match crate::trace_filter::part_class(space, space.heap.get(part)?.class, primitive) {
                crate::trace_filter::PartClass::Primitive => {}
                crate::trace_filter::PartClass::Other => continue,
                crate::trace_filter::PartClass::Uncertain(path) => {
                    if walked == actor {
                        continue;
                    }
                    return Err(NotYet::not_read(
                        format!("{BASE_TRACE}: {} {path}", crate::trace_filter::STAND_IN_PART),
                        RECORD_FLOOR,
                    )
                    .into());
                }
            }
            // In the walkers' order (NATIVE_FLOOR_TRACE_FLAGS.md section 3): the owner, the skip flag, the extent
            // flag, the per-component test, the bounds, the Owner chains; only rejecting.
            // A primitive with no owner is passed over (the walkers' first step; review of #816, item 3): a component
            // that declares `Owner` and holds None. One that does not declare it is the walked actor's.
            let part_class = space.heap.get(part)?.class;
            if space.prop(part_class, "Owner").is_some() && object(vm, part, "Owner")?.is_none() {
                continue;
            }
            let owner = crate::trace_filter::owner_of(space, part, walked)?;
            if owner == actor {
                continue;
            }
            for f in [crate::trace_filter::SKIP_FLAG_FIELD, "BlockNonZeroExtent", "CollideActors"] {
                require_not_skipped(vm, part, f)?;
            }
            if crate::actors::flag(space, part, crate::trace_filter::SKIP_FLAG_FIELD)? {
                continue;
            }
            if !crate::actors::flag(space, part, "BlockNonZeroExtent")? {
                continue;
            }
            if !crate::actors::flag(space, part, "CollideActors")? {
                continue;
            }
            resident(vm, owner)?;
            require_not_skipped(vm, owner, "bCollideActors")?;
            if !crate::actors::flag(space, owner, "bCollideActors")? {
                continue;
            }
            let s = swept;
            let (centre, extent) = crate::world::bounding_cylinder::entry_box(vm, owner, part)?;
            if !(centre.iter().chain(extent.iter()).all(|v| v.is_finite()) && extent.iter().all(|v| *v >= 0.0)) {
                return Err(NotYet::not_read(BASE_SWEPT_BOX, RECORD_FLOOR).into());
            }
            if s.disjoint(centre, extent) {
                continue;
            }
            require_not_skipped(vm, actor, "Owner")?;
            require_not_skipped(vm, owner, "Owner")?;
            match crate::trace_filter::owner_chains(space, actor, owner, &unloaded)? {
                crate::trace_filter::Chain::Excluded => continue,
                crate::trace_filter::Chain::Unloaded => {
                    return Err(NotYet::not_read(BASE_OWNER_LINK, RECORD_FLOOR).into());
                }
                crate::trace_filter::Chain::Outside => {}
            }
            // Owner filter and source blocked-by test (`NATIVE_FLOOR_TRACE_FLAGS.md` §3, UNVERIFIED).
            let owner_class = space.heap.get(owner)?.class;
            let Some(owner_row) = floor_owner_row(space, owner_class) else {
                return Err(NotYet::not_read(BASE_CANDIDATE, RECORD_FLOOR).into());
            };
            let passes_owner_filter = match owner_row {
                FloorOwnerRow::Actor => {
                    if opt_flag(vm, owner, "bWorldGeometry", false)? {
                        true
                    } else {
                        source_blocked_by(vm, actor, owner, owner_row.filter_kind(), part)?
                    }
                }
                FloorOwnerRow::Mover => source_blocked_by(vm, actor, owner, owner_row.filter_kind(), part)?,
                FloorOwnerRow::Pawn => {
                    if opt_flag(vm, owner, "bIgnoreAllTraces", false)? {
                        false
                    } else {
                        source_blocked_by(vm, actor, owner, owner_row.filter_kind(), part)?
                    }
                }
                FloorOwnerRow::WillowPawn(_) => {
                    let mesh_skip = mesh_cls.is_some_and(|m| space.classes.is_child_of(part_class, m))
                        && !opt_flag(vm, owner, "bAllowProjectilesToCollideWithSkeletalMesh", false)?
                        && opt_flag(vm, actor, "bTraceIgnoreRigidBodyForPawns", false)?;
                    if mesh_skip || opt_flag(vm, owner, "bIgnoreAllTraces", false)? {
                        false
                    } else {
                        source_blocked_by(vm, actor, owner, owner_row.filter_kind(), part)?
                    }
                }
            };
            if !passes_owner_filter {
                continue;
            }
            // Evaluate `CylinderComponent.LineCheck` for CylinderComponent candidates; non-cylinder
            // primitives return `LayerAbsent` (§5.2 & §6.5).
            let is_cyl = cylinder_cls.is_some_and(|c| space.classes.is_child_of(part_class, c));
            if is_cyl {
                require_not_skipped(vm, part, "CollisionRadius")?;
                require_not_skipped(vm, part, "CollisionHeight")?;
                let cr = crate::actors::float(space, part, "CollisionRadius")?;
                let ch = crate::actors::float(space, part, "CollisionHeight")?;
                if !(cr.is_finite() && ch.is_finite()) || cr < 0.0 || ch < 0.0 {
                    return Err(NotYet::not_read(BASE_SWEPT_BOX, RECORD_FLOOR).into());
                }
                if let Some((time, normal)) = cylinder_line_check(s.start, end, swept_extent, centre, cr, ch)
                    && best.is_none_or(|(bt, _, _)| time < bt)
                {
                    best = Some((time, owner, normal));
                }
                continue;
            }
            return Err(NotYet::layer_absent(
                BASE_CANDIDATE,
                "mesh/collision geometry (non-cylinder primitive)",
                RECORD_GAPS,
            )
            .into());
        }
    }
    Ok(BaseSearchResult { hit: best.map(|(_, o, n)| (o, n)), stand_in: best.is_none() })
}

/// The floor trace's length (NATIVE_LINK34_AFTER_MIND.md section 2): 8 units straight down.
pub const FLOOR_TRACE_LENGTH: f32 = 8.0;
/// The record of the floor trace's flags, candidates and swept box.
pub const RECORD_FLOOR: &str = "docs/verification/NATIVE_FLOOR_TRACE_FLAGS.md";

/// The floor trace's swept box (NATIVE_FLOOR_TRACE_FLAGS.md section 2): from `start` down by [`FLOOR_TRACE_LENGTH`],
/// with the half-extent (`radius`, `radius`, `half_height`) of the actor's collision cylinder.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Swept {
    start: [f32; 3],
    radius: f32,
    half_height: f32,
}

impl Swept {
    /// Whether a box centred on `centre` with half-extent `extent` misses the swept box (NATIVE_FLOOR_TRACE_FLAGS.md
    /// section 5, the hub's ruling 2 on #809): apart on X or Y by more than the two half-widths, or wholly above or
    /// below it. Touching counts as meeting. Both boxes are well formed by now.
    fn disjoint(&self, centre: [f32; 3], extent: [f32; 3]) -> bool {
        let (s, c, e) = (self.start.map(f64::from), centre.map(f64::from), extent.map(f64::from));
        let (rs, hs) = (f64::from(self.radius), f64::from(self.half_height));
        (s[0] - c[0]).abs() > e[0] + rs
            || (s[1] - c[1]).abs() > e[1] + rs
            || s[2] - f64::from(FLOOR_TRACE_LENGTH) - hs > c[2] + e[2]
            || s[2] + hs < c[2] - e[2]
    }
}

/// The actor's swept box (`NATIVE_FLOOR_TRACE_FLAGS.md` §6.1; `NATIVE_SET_PHYSICS_GAPS.md` §4.2 & §6.4, UNVERIFIED):
/// - If `CollisionComponent` is a resident `CylinderComponent` (or subclass): `start = Location + Translation`,
///   `(radius, half_height) = (CollisionRadius, CollisionHeight)`.
/// - Otherwise (`CollisionComponent == None` or non-cylinder): `start = Location` (plus `CollisionComponent.Translation`
///   when `CollisionComponent != None`), and `(radius, half_height)` comes from `bounding_cylinder::answer(vm, actor)`.
/// A start, radius or half-height that is not finite, or a negative radius or half-height, is [`BASE_SWEPT_BOX`]. Reads only.
fn swept_box(vm: &Vm, actor: ObjRef) -> Result<Swept, VmError> {
    let space = &vm.space;
    let vector = |o: ObjRef, name: &str| -> Result<[f32; 3], VmError> {
        require_not_skipped(vm, o, name)?;
        let v = crate::actors::field(space, o, name)?;
        crate::world::bounding_cylinder::vector(space, o, &v, name)
    };
    let location = vector(actor, "Location")?;
    let (start, radius, half_height) = match object(vm, actor, "CollisionComponent")? {
        Some(component) => {
            resident(vm, component)?;
            let translation = vector(component, "Translation")?;
            let start = [0, 1, 2].map(|k| location[k] + translation[k]);
            let class = space.heap.get(component)?.class;
            let cylinder =
                space.classes.by_path("Engine.CylinderComponent").is_some_and(|c| space.classes.is_child_of(class, c));
            if cylinder {
                require_not_skipped(vm, component, "CollisionRadius")?;
                require_not_skipped(vm, component, "CollisionHeight")?;
                let radius = crate::actors::float(space, component, "CollisionRadius")?;
                let half_height = crate::actors::float(space, component, "CollisionHeight")?;
                (start, radius, half_height)
            } else {
                let (radius, half_height) = crate::world::bounding_cylinder::answer(vm, actor)?;
                (start, radius, half_height)
            }
        }
        None => {
            let (radius, half_height) = crate::world::bounding_cylinder::answer(vm, actor)?;
            (location, radius, half_height)
        }
    };
    if !(start.iter().all(|v| v.is_finite()) && radius.is_finite() && half_height.is_finite())
        || radius < 0.0
        || half_height < 0.0
    {
        return Err(NotYet::not_read(BASE_SWEPT_BOX, RECORD_FLOOR).into());
    }
    Ok(Swept { start, radius, half_height })
}

/// `v`, a vector struct, with every float field 0.
fn zeroed(v: &Value) -> Value {
    let mut out = v.clone();
    if let Some(s) = out.struct_mut() {
        for f in s.fields.iter_mut() {
            if matches!(f, Value::Float(_)) {
                *f = Value::Float(0.0);
            }
        }
    }
    out
}

/// The preflight alone (module documentation), for a caller that must decide `SetPhysics`' refusals before its own
/// first write (lane IMPL-SETDEFAULTPHYSICS-AND-MIND-RECALC: `WillowPawn.SetDefaultPhysics`). Reads only; `Ok(())`
/// also when nothing would change.
pub fn preflight_check(vm: &Vm, actor: ObjRef, mode: u8) -> Result<(), VmError> {
    preflight(vm, actor, mode).map(|_| ())
}

/// Executes `Actor.SetPhysics(mode)` directly from native code (e.g. `Pawn.startNewPhysics` default branch falling
/// back to `PHYS_None`, `NATIVE_HOST_TICK1_PHYSICS_AND_MATINEE.md` section 2). Same preflight and commit as the
/// script native; Off only.
pub(crate) fn run_native(vm: &mut Vm, actor: ObjRef, mode: u8) -> Result<(), VmError> {
    let Some(plan) = preflight(vm, actor, mode)? else {
        return Ok(());
    };
    let entry = crate::pools::Counters::read(vm);
    commit_vm(vm, &plan).map_err(|e| crate::pools::after_counted_writes(vm, entry, e))
}

/// The native (module documentation).
fn set_physics(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let actor = c.this.ok_or_else(|| script("called with no actor".to_string()))?;
    let mode = match c.arg(0)? {
        Value::Byte(b) => *b,
        Value::Int(i) => (*i & 0xFF) as u8,
        other => return Err(script(format!("the mode is {}, not a byte", other.kind_name()))),
    };
    run_native(c.vm, actor, mode)?;
    Ok(Value::None)
}

fn commit_vm(vm: &mut Vm, plan: &Plan) -> Result<(), VmError> {
    // `WillowAIPawn.Stagger(None)` runs BEFORE `bHardAttach` and same-mode exits (`NATIVE_SET_PHYSICS_GAPS.md` §2.2).
    // Re-evaluate the post-stagger transition against live state because `Stagger` may mutate `bHardAttach`, `Physics`,
    // `Base`, or `PhysicsVolume`.
    let live_transition;
    let tr = if plan.stagger {
        let f = event(vm, plan.actor, "Stagger", Shape::AnyObject, plan.actor)?;
        vm.call(f, Some(plan.actor), vec![Value::Object(None)])?;
        live_transition = preflight_transition(vm, plan.actor, plan.layers, plan.mode)?;
        match &live_transition {
            Some(t) => t,
            None => return Ok(()),
        }
    } else {
        match &plan.transition {
            Some(t) => t,
            None => return Ok(()),
        }
    };
    let class = vm.space.heap.get(plan.actor)?.class;
    if tr.stand_in {
        vm.log.push(BASE_STAND_IN.to_string());
    }
    if tr.force_floor {
        let p = vm.space.prop(class, "bForceFloorCheck").ok_or_else(|| script("no bForceFloorCheck".to_string()))?;
        let decl = vm.space.classes.decl(p).ok_or_else(|| script("bForceFloorCheck has no declaration".to_string()))?;
        if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Bool) {
            return Err(script(format!(
                "bForceFloorCheck is declared as {}[{}], expected scalar bool",
                decl.kind.kind_name(),
                decl.array_dim
            )));
        }
        vm.space.write(plan.actor, PropAddr::scalar(p), Value::Bool(true))?;
    }
    let p = vm.space.prop(class, "Physics").ok_or_else(|| script("the class declares no Physics".to_string()))?;
    vm.space.write(plan.actor, PropAddr::scalar(p), Value::Byte(tr.mode))?;
    if let Some((new_base, new_floor)) = tr.set_base {
        super::set_base::run_native(vm, plan.actor, new_base, new_floor)?;
    }
    if tr.zero {
        for f in ["Velocity", "Acceleration"] {
            let p = vm.space.prop(class, f).ok_or_else(|| script(format!("no {f}")))?;
            let v = zeroed(vm.space.read(plan.actor, PropAddr::scalar(p))?);
            vm.space.write(plan.actor, PropAddr::scalar(p), v)?;
        }
    }
    // Each handler is resolved again, load-free, right before its dispatch: an earlier callback may have changed the
    // receiver's state (review r2 of #696). A refusal here comes after the Physics write, so it is marked.
    if let Some(volume) = tr.volume {
        let f = event(vm, volume, "PhysicsChangedFor", Shape::Object, plan.actor)?;
        vm.call(f, Some(volume), vec![Value::Object(Some(plan.actor))])?;
    }
    for (name, shape, args) in &tr.events {
        let f = event(vm, plan.actor, name, *shape, plan.actor)?;
        vm.call(f, Some(plan.actor), args.clone())?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "set_physics_tests.rs"]
mod tests;
