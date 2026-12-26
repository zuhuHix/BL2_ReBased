//! Owner: lane IMPL-LINK6-AFTER-TAKE (decision 2026-11-26-57). `Actor.SetBase(NewBase, optional NewFloor, optional
//! SkelComp, optional AttachName)` in `ParityMode::Off`. AI-assisted (Claude Code).
//!
//! **Clean room.** Implemented from docs/verification/NATIVE_ACTOR_SETBASE.md section 3 (#795 as landed) alone; this
//! lane did not read the executable. **Every rule is UNVERIFIED in the running game.** Reference binds nothing.
//!
//! **Which receivers.** The rule applies to a receiver whose first native class (the class table only) is one of the
//! seven tables the note read, plus `PawnInteractionProxy` (NATIVE_PAWN_INTERACTION_PROXY.md section 5;
//! [`READ_CLASSES`]). Any other receiver is [`NOT_RESOLVED`] (`NotRead`), decided first.
//! The native callers (`SetPhysics`' base search, the base-clearing transition) are not read: `SetPhysics`' base-setter
//! `NotRead` stands, and this binding does not lift it.
//!
//! **The preflight** (write-free and load-free; each field read with its declared kind, else `VmError::Script`; each
//! base, old base and actor the loop walk reaches resident, else [`NOT_LOADED`]). First the receiver's declarations
//! the commit reads, as the note lists them (`Role` an enum byte, `bHardAttach`, `RelativeLocation`,
//! `RelativeRotation`, `BaseSkelComponent`, `BaseBoneName`; review of #800, item 7), then steps 1 to 5 in order, then
//! step 8's math cases (a base `Rotation` part missing or not an int is `VmError::Script`, item 6):
//! 1. a `NewBase` of `StaticMeshCollectionActor` / `BlockingMeshCollectionActor` (by class names already in the name
//!    table, along its class chain): [`COLLECTION`] (`NotRead`; its replacement actor's lookup is not read);
//! 2. `NewBase`'s `Base` chain reaching the receiver: nothing (a loop that never reaches it is `VmError::Script`);
//! 3. a receiver `bStatic` or not `bMovable`: a moving `NewBase` (not `bStatic`, `bMovable`), or one with `bDeleteMe`,
//!    nothing;
//! 4. a `SkelComp` whose `Owner` is not `NewBase`: nothing; one that passes: [`BONE_PLACEMENT`] (`NotRead`);
//! 5. `NewBase`, `SkelComp` and `AttachName` all as they are: nothing (no event, no `BaseChange`);
//! 8. with a `NewBase` that is not `bWorldGeometry`: a hard-attached receiver that is not a simulated proxy needs the
//!    full inverse ([`HARD_ATTACH`]), except in NATIVE_PAWN_INTERACTION_PROXY.md section 5's identity case (the
//!    receiver exactly on an unturned base with `DrawScale` 1, `DrawScale3D` (1, 1, 1) and `PrePivot` zero, those three
//!    declared on the base), which gets a zero relative pose (lane IMPL-PAWN-INTERACTION-PROXY); a base with a non-zero `Rotation`, or a receiver rotation not normalised (each
//!    part within the 16-bit signed range, pitch within a quarter turn), needs the rotation conversion ([`TURNED`]).
//!
//! **The commit**, steps 6 to 10: the old base (not `bWorldGeometry`) loses every copy of the receiver from `Attached`,
//! then gets `Detach(receiver)`; then the preflight's checks run again on the state that left (a refusal there is
//! prefixed); `Base` := `NewBase`, `BaseSkelComponent` and `BaseBoneName` := None; with a `NewBase` not
//! `bWorldGeometry`: the relative pose when the receiver is not hard-attached or is the authority (`RelativeLocation` :=
//! `Location` − `NewBase.Location`, `RelativeRotation` := `Rotation`), the receiver appended to `NewBase.Attached`, then
//! `Attach(receiver)`; then `BaseChange()`. A refusal after the first write is prefixed. **Gap:** the port's event call
//! has no probe masks (the game skips an event the state ignores).

use ow_core::NotYet;
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;

/// The record of the rule.
pub const RECORD: &str = "docs/verification/NATIVE_ACTOR_SETBASE.md (section 3)";
/// The record of the expanded 410-class `SetBase` rules (decision 2026-12-05-27, UNVERIFIED in game).
pub const RECORD_GAPS: &str = "docs/verification/NATIVE_SET_PHYSICS_GAPS.md (section 3)";
/// The script native's key and package.
pub const KEY: &str = "Actor.SetBase(object,vector,object,name)";
const PACKAGE: &str = "Engine";
const WHAT: &str = "Actor.SetBase";
/// The first native classes whose tables the earlier note read (retained for compatibility; `SetBase` now covers all
/// 410 `Engine.Actor` subclasses via `Actor` / `Pawn` / `WillowAIPawn` dispatch in `NATIVE_SET_PHYSICS_GAPS.md` §3.2).
pub const READ_CLASSES: [&str; 8] = [
    "Engine.Actor",
    "Engine.Inventory",
    "Engine.Weapon",
    "WillowGame.WillowWeapon",
    "Engine.WillowInventory",
    "Engine.DroppedPickup",
    "WillowGame.WillowPickup",
    // NATIVE_PAWN_INTERACTION_PROXY.md section 5 (lane IMPL-PAWN-INTERACTION-PROXY): the proxy's table holds Actor's body.
    "WillowGame.PawnInteractionProxy",
];
pub const NOT_RESOLVED: &str = "SetBase: the class's own implementation is not resolved";
pub const NOT_LOADED: &str = "SetBase: an object the store has not loaded (a load is a write)";
pub const COLLECTION: &str = "SetBase: a collection actor as the base";
pub const BONE_PLACEMENT: &str = "SetBase: the bone and socket placement";
pub const TURNED: &str = "SetBase: the relative rotation to a turned base";
pub const HARD_ATTACH: &str = "SetBase: the hard-attach relative transform";
const COLLECTION_CLASSES: [&str; 2] = ["StaticMeshCollectionActor", "BlockingMeshCollectionActor"];

/// Which of the three distinct `SetBase` behaviours applies across all 410 `Engine.Actor` subclasses
/// (`NATIVE_SET_PHYSICS_GAPS.md` §3.2, UNVERIFIED).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SetBaseKind {
    /// `Engine.Actor` and all non-`Pawn` `Actor` subclasses (319 native classes + script subclasses).
    Actor,
    /// `Engine.Pawn` and non-`WillowAIPawn` `Pawn` subclasses (17 native classes + script subclasses): writes
    /// `Pawn.Floor = NewFloor` before `Actor.SetBase`.
    Pawn,
    /// `WillowGame.WillowAIPawn`, `WillowAICranePawn`, `DeployableTurretActor` (3 native classes + script subclasses):
    /// saves `Pawn.Floor`, runs `Pawn`'s `SetBase`, and restores prior non-zero `Pawn.Floor` when
    /// `AIClass != None && AIClass.bIsCrawler`.
    WillowAIPawn,
}

/// Classifies `receiver` across all 410 `Engine.Actor` subclasses using resident class inheritance (load-free).
fn set_base_kind(vm: &Vm, receiver: ObjRef) -> Result<SetBaseKind, VmError> {
    let class = vm.space.heap.get(receiver)?.class;
    let classes = &vm.space.classes;
    if !classes.by_path("Engine.Actor").is_some_and(|a| classes.is_child_of(class, a)) {
        return Err(NotYet::not_read(NOT_RESOLVED, RECORD).into());
    }
    if classes.by_path("WillowGame.WillowAIPawn").is_some_and(|ai| classes.is_child_of(class, ai)) {
        return Ok(SetBaseKind::WillowAIPawn);
    }
    if classes.by_path("Engine.Pawn").is_some_and(|p| classes.is_child_of(class, p)) {
        return Ok(SetBaseKind::Pawn);
    }
    Ok(SetBaseKind::Actor)
}

/// Reads `[X, Y, Z]` floats from a vector struct value; returns a script error if malformed.
fn vector_xyz(vm: &Vm, v: &Value, what: &str) -> Result<[f32; 3], VmError> {
    let mut out = [0.0f32; 3];
    for (slot, f) in out.iter_mut().zip(["X", "Y", "Z"]) {
        match struct_field(vm, v, f) {
            Some(Value::Float(x)) => *slot = x,
            other => return Err(script(format!("{what}.{f} is {other:?}, not a float"))),
        }
    }
    Ok(out)
}

/// Returns `template` (a vector struct) with `X`, `Y`, `Z` set to `xyz`.
fn with_xyz(vm: &Vm, template: &Value, xyz: [f32; 3]) -> Result<Value, VmError> {
    let mut out = template.clone();
    let Some(s) = out.struct_mut() else {
        return Err(script("Floor is not a struct".to_string()));
    };
    let Some(layout) = vm.space.classes.struct_layout(s.ty) else {
        return Err(script("Floor's struct has no layout".to_string()));
    };
    for (val, f) in xyz.into_iter().zip(["X", "Y", "Z"]) {
        if !val.is_finite() {
            return Err(script(format!("Floor.{f} is not finite ({val})")));
        }
        let id = vm.space.names.find(f).ok_or_else(|| script(format!("Floor has no {f}")))?;
        let (i, decl) = layout.field(id).ok_or_else(|| script(format!("Floor has no {f}")))?;
        if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Float) {
            return Err(script(format!(
                "Floor.{f} is declared as {} (array_dim {}), expected scalar float",
                decl.kind.kind_name(),
                decl.array_dim
            )));
        }
        let slot = s.fields.get_mut(i as usize).ok_or_else(|| script(format!("Floor.{f} out of range")))?;
        *slot = Value::Float(val);
    }
    Ok(out)
}

fn script(message: String) -> VmError {
    VmError::Script { function: WHAT.to_string(), message: format!("{WHAT}: {message}") }
}

pub(crate) fn resident(vm: &Vm, o: ObjRef) -> Result<(), VmError> {
    let x = vm.space.heap.get(o)?;
    let undefined = vm.space.classes.get_layout(x.class).is_none_or(|l| !l.is_defined());
    let short = vm.space.classes.get_layout(x.class).is_some_and(|l| x.slots.len() < l.slot_count() as usize);
    if undefined || vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || short {
        return Err(NotYet::not_read(NOT_LOADED, RECORD).into());
    }
    Ok(())
}

fn field(vm: &Vm, o: ObjRef, name: &str) -> Result<(PropKind, Value), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| script(format!("{} declares no {name}", class_path(vm, o))))?;
    let decl = vm.space.classes.decl(p).ok_or_else(|| script(format!("{name} undeclared")))?;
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
    Ok((decl.kind.clone(), vm.space.read(o, PropAddr::scalar(p))?.clone()))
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

fn name_of(vm: &Vm, o: ObjRef, name: &str) -> Result<Value, VmError> {
    match field(vm, o, name)? {
        (PropKind::Name, v @ Value::Name(_)) => Ok(v),
        (k, _) => Err(script(format!("{name} is declared as {}, not a name", k.kind_name()))),
    }
}

fn structure(vm: &Vm, o: ObjRef, name: &str) -> Result<Value, VmError> {
    match field(vm, o, name)? {
        (PropKind::Struct(_), v) => Ok(v),
        (k, _) => Err(script(format!("{name} is declared as {}, not a struct", k.kind_name()))),
    }
}

fn objects(vm: &Vm, o: ObjRef, name: &str) -> Result<Vec<Value>, VmError> {
    match field(vm, o, name)? {
        (PropKind::Array(_), Value::Array(items)) => Ok((*items).clone()),
        (k, _) => Err(script(format!("{name} is declared as {}, not an array", k.kind_name()))),
    }
}

fn class_path(vm: &Vm, o: ObjRef) -> String {
    vm.space.heap.get(o).ok().and_then(|x| vm.space.classes.get_layout(x.class)).map_or_else(String::new, |l| l.path().to_string())
}

/// Whether any class on `o`'s chain is named one of `names` (names already in the table only; nothing interned).
fn chain_named(vm: &Vm, o: ObjRef, names: &[&str]) -> Result<bool, VmError> {
    let ids: Vec<_> = names.iter().filter_map(|n| vm.space.names.find(n)).collect();
    if ids.is_empty() {
        return Ok(false);
    }
    let max_steps = vm.space.classes.len();
    let mut cursor = Some(vm.space.heap.get(o)?.class);
    for _ in 0..max_steps {
        let Some(c) = cursor else { break };
        let Some(layout) = vm.space.classes.get_layout(c) else { break };
        let leaf = layout.path().as_str().rsplit('.').next().unwrap_or_default().to_string();
        if names.iter().any(|n| n.eq_ignore_ascii_case(&leaf)) {
            return Ok(true);
        }
        cursor = layout.super_class();
    }
    Ok(false)
}

fn struct_field(vm: &Vm, v: &Value, name: &str) -> Option<Value> {
    let s = v.as_struct()?;
    let id = vm.space.names.find(name)?;
    let (i, _) = vm.space.classes.struct_layout(s.ty)?.field(id)?;
    s.fields.get(usize::try_from(i).ok()?).cloned()
}

/// Whether the byte `Role` of `o` is its enum's `wanted`.
fn role_is(vm: &Vm, o: ObjRef, wanted: &str) -> Result<bool, VmError> {
    let (kind, value) = field(vm, o, "Role")?;
    let (PropKind::Byte { enum_: Some(e) }, Value::Byte(raw)) = (kind, value) else {
        return Err(script("Role is not declared as an enum byte".to_string()));
    };
    let at = vm
        .space
        .names
        .find(wanted)
        .and_then(|id| vm.space.classes.enum_layout(e).and_then(|l| l.index_of(id)))
        .ok_or_else(|| script(format!("Role's enum has no {wanted}")))?;
    Ok(usize::from(raw) == at)
}

/// Whether the rotator `r` is zero: each of `Pitch`, `Yaw` and `Roll` an int (review of #800, item 6: a missing or
/// non-int part is `VmError::Script`, not 0).
fn is_zero_rotation(vm: &Vm, r: &Value) -> Result<bool, VmError> {
    let mut zero = true;
    for p in ["Pitch", "Yaw", "Roll"] {
        match struct_field(vm, r, p) {
            Some(Value::Int(i)) => zero &= i == 0,
            other => return Err(script(format!("the base's Rotation.{p} is {other:?}, not an int"))),
        }
    }
    Ok(zero)
}

fn is_normalised(vm: &Vm, r: &Value) -> bool {
    let part = |p: &str| match struct_field(vm, r, p) {
        Some(Value::Int(i)) => Some(i),
        _ => None,
    };
    let in_short = |i: i32| (-32768..=32767).contains(&i);
    match (part("Pitch"), part("Yaw"), part("Roll")) {
        (Some(p), Some(y), Some(r)) => in_short(p) && in_short(y) && in_short(r) && (-16384..=16384).contains(&p),
        _ => false,
    }
}

/// The declarations an actor in the call must have (module documentation).
fn check_actor(vm: &Vm, o: ObjRef) -> Result<(), VmError> {
    resident(vm, o)?;
    object(vm, o, "Base")?;
    for f in ["bStatic", "bMovable", "bDeleteMe", "bWorldGeometry"] {
        flag(vm, o, f)?;
    }
    for f in ["Location", "Rotation"] {
        structure(vm, o, f)?;
    }
    objects(vm, o, "Attached")?;
    Ok(())
}

/// Off-only opt-in service allowing `Actor.SetBase` on a hard-attached actor whose `Location` and `Rotation`
/// coincide with its turned, unit-scaled, zero-pivot base (`RelativeLocation = (0,0,0)`, `RelativeRotation = (0,0,0)`),
/// used by `ow-host` when spawning `PawnInteractionProxy` on a rotated `PlayerStart` (UNVERIFIED).
#[derive(Debug, Default)]
pub struct AllowCoincidentTurnedHardAttach;

/// Enables [`AllowCoincidentTurnedHardAttach`] in `ParityMode::Off` (no-op if already installed; refused under
/// `ParityMode::Reference`).
pub fn enable_coincident_turned_hard_attach(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ow_core::ParityMode::Off {
        return Err(NotYet::not_ported(
            "AllowCoincidentTurnedHardAttach under ParityMode::Reference",
            RECORD,
        )
        .into());
    }
    if vm.service::<AllowCoincidentTurnedHardAttach>().is_none() {
        vm.add_service(AllowCoincidentTurnedHardAttach)?;
        vm.log.push(
            "harness input: enable coincident turned hard-attach identity pose in SetBase (UNVERIFIED)".into(),
        );
    }
    Ok(())
}

/// How step 8 writes `RelativeLocation` and `RelativeRotation`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PoseMode {
    None,
    Standard,
    CoincidentIdentity,
}

/// What `Actor.SetBase` steps 6-10 do when steps 2-5 do not early-return.
struct ActorBodyPlan {
    old: Option<ObjRef>,
    new: Option<ObjRef>,
    pose: PoseMode,
}

/// What the commit does.
struct Plan {
    /// On `Pawn` / `WillowAIPawn`: preflighted `Pawn.Floor = new_floor` value written before `Actor.SetBase` (even when
    /// `Actor.SetBase` returns early; `NATIVE_SET_PHYSICS_GAPS.md` §3.2).
    floor_write: Option<Value>,
    /// On `WillowAIPawn`: if `AIClass != None && AIClass.bIsCrawler` and prior `Floor != (0, 0, 0)`, restore it after
    /// `Pawn`'s `SetBase`.
    restore_floor: Option<Value>,
    /// `Some` when `Actor.SetBase` steps 6-10 execute; `None` when steps 2-5 returned early.
    actor_body: Option<ActorBodyPlan>,
}

/// The receiver's declarations the commit reads (`Role` an enum byte, `bHardAttach`, `BaseSkelComponent`,
/// `BaseBoneName`, `RelativeLocation`, `RelativeRotation`), checked up front as the note lists them (review of #800,
/// item 7), before any step can answer.
fn check_receiver(vm: &Vm, receiver: ObjRef) -> Result<(), VmError> {
    check_actor(vm, receiver)?;
    object(vm, receiver, "BaseSkelComponent")?;
    name_of(vm, receiver, "BaseBoneName")?;
    flag(vm, receiver, "bHardAttach")?;
    for f in ["RelativeLocation", "RelativeRotation"] {
        structure(vm, receiver, f)?;
    }
    role_is(vm, receiver, "ROLE_Authority")?;
    Ok(())
}

/// The checks of the receiver and the new base that step 8 needs (also run again after `Detach`).
fn check_pose(vm: &Vm, receiver: ObjRef, new: Option<ObjRef>) -> Result<PoseMode, VmError> {
    check_receiver(vm, receiver)?;
    let Some(new) = new else { return Ok(PoseMode::None) };
    check_actor(vm, new)?;
    if flag(vm, new, "bWorldGeometry")? {
        return Ok(PoseMode::None);
    }
    let hard = flag(vm, receiver, "bHardAttach")?;
    let simulated = role_is(vm, receiver, "ROLE_SimulatedProxy")?;
    // Off-only opt-in for coincident hard-attach on a turned base (e.g. PawnInteractionProxy on a rotated
    // PlayerStart): M_base^-1 * M_base = I -> zero RelativeLocation and zero RelativeRotation (UNVERIFIED).
    if hard
        && !simulated
        && vm.parity == ow_core::ParityMode::Off
        && vm.service::<AllowCoincidentTurnedHardAttach>().is_some()
        && coincident_identity(vm, receiver, new)?
    {
        return Ok(PoseMode::CoincidentIdentity);
    }
    // The identity case (NATIVE_PAWN_INTERACTION_PROXY.md section 5): a hard-attached receiver that is not a simulated
    // proxy, sitting exactly on an unturned, unscaled, unpivoted base, gets a zero relative pose; any other is the full
    // inverse's `NotRead`.
    if hard && !simulated && !identity(vm, receiver, new)? {
        return Err(NotYet::not_read(HARD_ATTACH, RECORD).into());
    }
    let pose = !hard || !simulated;
    if pose {
        let base_rotation = structure(vm, new, "Rotation")?;
        let rotation = structure(vm, receiver, "Rotation")?;
        if !is_zero_rotation(vm, &base_rotation)? || !is_normalised(vm, &rotation) {
            return Err(NotYet::not_read(TURNED, RECORD).into());
        }
        Ok(PoseMode::Standard)
    } else {
        Ok(PoseMode::None)
    }
}

/// Whether every float field of the vector struct `v` is `want` (a missing or non-float field is a data error).
fn vector_is(vm: &Vm, v: &Value, want: f32, what: &str) -> Result<bool, VmError> {
    let mut all = true;
    for f in ["X", "Y", "Z"] {
        match struct_field(vm, v, f) {
            Some(Value::Float(x)) => all &= x == want,
            other => return Err(script(format!("{what}.{f} is {other:?}, not a float"))),
        }
    }
    Ok(all)
}

/// Section 5's identity case (module documentation): the receiver's `Location` and `Rotation` equal the base's, the
/// base's `Rotation` zero, `DrawScale` 1, `DrawScale3D` (1, 1, 1) and `PrePivot` zero. The base's three scale fields
/// must be declared (a float and two structs), else `VmError::Script`. Reads only.
fn identity(vm: &Vm, receiver: ObjRef, new: ObjRef) -> Result<bool, VmError> {
    let base_rotation = structure(vm, new, "Rotation")?;
    Ok(coincident_identity(vm, receiver, new)? && is_zero_rotation(vm, &base_rotation)?)
}

/// Coincident pose regardless of `new.Rotation`: receiver's `Location` (finite) and `Rotation` equal the base's,
/// `DrawScale` 1, `DrawScale3D` (1, 1, 1) and `PrePivot` zero. Reads only.
fn coincident_identity(vm: &Vm, receiver: ObjRef, new: ObjRef) -> Result<bool, VmError> {
    let scale = match field(vm, new, "DrawScale")? {
        (PropKind::Float, Value::Float(f)) => f,
        (k, _) => return Err(script(format!("DrawScale is declared as {}, not a float", k.kind_name()))),
    };
    let scale_3d = structure(vm, new, "DrawScale3D")?;
    let pivot = structure(vm, new, "PrePivot")?;
    let (base_location, base_rotation) = (structure(vm, new, "Location")?, structure(vm, new, "Rotation")?);
    let (location, rotation) = (structure(vm, receiver, "Location")?, structure(vm, receiver, "Rotation")?);
    // Each Location part finite (review of #805), so equal infinities cannot pass and write NaN.
    let finite = |v: &Value| v.as_struct().is_some_and(|s| s.fields.iter().all(|f| matches!(f, Value::Float(x) if x.is_finite())));
    Ok(finite(&location)
        && location == base_location
        && rotation == base_rotation
        && scale == 1.0
        && vector_is(vm, &scale_3d, 1.0, "DrawScale3D")?
        && vector_is(vm, &pivot, 0.0, "PrePivot")?)
}

fn zero_rotator(template: &Value) -> Value {
    let mut out = template.clone();
    if let Some(s) = out.struct_mut() {
        for f in &mut s.fields {
            *f = Value::Int(0);
        }
    }
    out
}

/// `SetBase(new, new_floor, None, 'None')` preflight for native callers (`SetPhysics` `BASE_CLEAR` and `FindBase`
/// `BASE_SETTER`; `NATIVE_SET_PHYSICS_GAPS.md` §3.1, UNVERIFIED). Reads only.
pub(crate) fn preflight_native(vm: &Vm, receiver: ObjRef, new: Option<ObjRef>, new_floor: [f32; 3]) -> Result<(), VmError> {
    plan_with_floor(vm, receiver, new, new_floor, None, &Value::Name(ow_object::ids::NameId::NONE)).map(|_| ())
}

/// `SetBase(new, new_floor, None, 'None')` for native callers (`SetPhysics` `BASE_CLEAR` and `FindBase` `BASE_SETTER`;
/// `NATIVE_SET_PHYSICS_GAPS.md` §3.1, UNVERIFIED).
pub(crate) fn run_native(vm: &mut Vm, receiver: ObjRef, new: Option<ObjRef>, new_floor: [f32; 3]) -> Result<(), VmError> {
    let Some(plan) = plan_with_floor(vm, receiver, new, new_floor, None, &Value::Name(ow_object::ids::NameId::NONE))? else {
        return Ok(());
    };
    let entry = crate::pools::Counters::read(vm);
    commit(vm, receiver, &plan, true).map_err(|e| crate::pools::after_counted_writes(vm, entry, e))
}

/// `SetBase(new, , skel, attach)`'s preflight alone, for a caller that must decide its refusals before its own writes
/// (lane IMPL-PAWN-INTERACTION-PROXY: `SetHardAttach`'s first `SetBase(None)`). Reads only.
pub(crate) fn preflight(vm: &Vm, receiver: ObjRef, new: Option<ObjRef>, skel: Option<ObjRef>, attach: &Value) -> Result<(), VmError> {
    plan(vm, receiver, new, skel, attach).map(|_| ())
}

/// `SetBase(new, , skel, attach)` as the native runs it, with `bNotifyActor` controllable (`false` for
/// `SetHardAttach`'s internal `SetBase` calls so `BaseChange` does not fire; NATIVE_ATTR_BALANCED_AND_WORLD_MISC_GAPS.md
/// section 4.3, UNVERIFIED in game): the preflight, then the commit, a refusal after its first write prefixed.
pub(crate) fn run_with_notify(
    vm: &mut Vm,
    receiver: ObjRef,
    new: Option<ObjRef>,
    skel: Option<ObjRef>,
    attach: &Value,
    b_notify_actor: bool,
) -> Result<(), VmError> {
    let Some(plan) = plan(vm, receiver, new, skel, attach)? else {
        return Ok(());
    };
    let entry = crate::pools::Counters::read(vm);
    commit(vm, receiver, &plan, b_notify_actor).map_err(|e| crate::pools::after_counted_writes(vm, entry, e))
}

/// `SetBase(None, , None, 'None')` preflight alone (load-free, write-free), for `Actor.Destroy` unbasing
/// (`NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md` §4.2; UNVERIFIED).
pub(crate) fn preflight_unbase(vm: &Vm, actor: ObjRef) -> Result<(), VmError> {
    preflight(vm, actor, None, None, &Value::Name(ow_object::ids::NameId::NONE))
}

/// `SetBase(None, , None, 'None')` commit (re-checking live state, clearing `Base`/`BaseSkelComponent`/`BaseBoneName`,
/// detaching from old base's `Attached`, and firing `Detach` + `BaseChange`), for `Actor.Destroy` unbasing
/// (`NATIVE_ACTOR_DESTROY_ENGINE_NOTIFICATION.md` §4.2; UNVERIFIED).
pub(crate) fn commit_unbase(vm: &mut Vm, actor: ObjRef) -> Result<(), VmError> {
    run_with_notify(vm, actor, None, None, &Value::Name(ow_object::ids::NameId::NONE), true)
}

/// The preflight (module documentation): `None` for nothing to do. Reads only.
fn plan(vm: &Vm, receiver: ObjRef, new: Option<ObjRef>, skel: Option<ObjRef>, attach: &Value) -> Result<Option<Plan>, VmError> {
    plan_with_floor(vm, receiver, new, [0.0, 0.0, 0.0], skel, attach)
}

fn plan_with_floor(
    vm: &Vm,
    receiver: ObjRef,
    new: Option<ObjRef>,
    new_floor: [f32; 3],
    skel: Option<ObjRef>,
    attach: &Value,
) -> Result<Option<Plan>, VmError> {
    let kind = set_base_kind(vm, receiver)?;
    check_receiver(vm, receiver)?;
    let (floor_write, restore_floor) = match kind {
        SetBaseKind::Actor => (None, None),
        SetBaseKind::Pawn => {
            let cur = structure(vm, receiver, "Floor")?;
            let _ = vector_xyz(vm, &cur, "Floor")?;
            let floor_val = with_xyz(vm, &cur, new_floor)?;
            let r_cls = vm.space.heap.get(receiver)?.class;
            let p_floor = vm.space.prop(r_cls, "Floor").ok_or_else(|| script("no Floor".to_string()))?;
            let d_floor = vm.space.classes.decl(p_floor).ok_or_else(|| script("Floor has no declaration".to_string()))?;
            if d_floor.array_dim != 1 {
                return Err(script(format!("Floor has array_dim {}, expected scalar (1)", d_floor.array_dim)));
            }
            vm.space.heap.check_write_in(&vm.space.classes, receiver, PropAddr::scalar(p_floor), &[], &floor_val)?;
            (Some(floor_val), None)
        }
        SetBaseKind::WillowAIPawn => {
            let cur = structure(vm, receiver, "Floor")?;
            let xyz = vector_xyz(vm, &cur, "Floor")?;
            let floor_val = with_xyz(vm, &cur, new_floor)?;
            let r_cls = vm.space.heap.get(receiver)?.class;
            let p_floor = vm.space.prop(r_cls, "Floor").ok_or_else(|| script("no Floor".to_string()))?;
            let d_floor = vm.space.classes.decl(p_floor).ok_or_else(|| script("Floor has no declaration".to_string()))?;
            if d_floor.array_dim != 1 {
                return Err(script(format!("Floor has array_dim {}, expected scalar (1)", d_floor.array_dim)));
            }
            vm.space.heap.check_write_in(&vm.space.classes, receiver, PropAddr::scalar(p_floor), &[], &floor_val)?;
            let crawler = match object(vm, receiver, "AIClass")? {
                Some(ai_class) => {
                    resident(vm, ai_class)?;
                    flag(vm, ai_class, "bIsCrawler")?
                }
                None => false,
            };
            let nonzero = xyz[0] != 0.0 || xyz[1] != 0.0 || xyz[2] != 0.0;
            let restore = (crawler && nonzero).then_some(cur);
            if let Some(ref saved) = restore {
                vm.space.heap.check_write_in(&vm.space.classes, receiver, PropAddr::scalar(p_floor), &[], saved)?;
            }
            (Some(floor_val), restore)
        }
    };
    let early = || {
        Ok(floor_write
            .clone()
            .map(|fw| Plan { floor_write: Some(fw), restore_floor: restore_floor.clone(), actor_body: None }))
    };
    let old = object(vm, receiver, "Base")?;
    if let Some(o) = old {
        check_actor(vm, o)?;
    }
    if let Some(n) = new {
        check_actor(vm, n)?;
        // Step 1.
        if chain_named(vm, n, &COLLECTION_CLASSES)? {
            return Err(NotYet::not_read(COLLECTION, RECORD).into());
        }
        // Step 2: the loop walk.
        let mut seen = Vec::new();
        let mut cursor = Some(n);
        while let Some(c) = cursor {
            if c == receiver {
                return early();
            }
            if seen.contains(&c) || seen.len() > 1024 {
                return Err(script("the new base's Base chain loops without reaching the receiver".to_string()));
            }
            seen.push(c);
            resident(vm, c)?;
            cursor = object(vm, c, "Base")?;
        }
        // Step 3.
        if flag(vm, receiver, "bStatic")? || !flag(vm, receiver, "bMovable")? {
            if (!flag(vm, n, "bStatic")? && flag(vm, n, "bMovable")?) || flag(vm, n, "bDeleteMe")? {
                return early();
            }
        }
    }
    // Step 4.
    if let Some(s) = skel {
        resident(vm, s)?;
        if object(vm, s, "Owner")? != new {
            return early();
        }
        return Err(NotYet::not_read(BONE_PLACEMENT, RECORD).into());
    }
    // Step 5.
    let same_skel = object(vm, receiver, "BaseSkelComponent")?.is_none();
    if new == old && same_skel && name_of(vm, receiver, "BaseBoneName")? == *attach {
        return early();
    }
    let pose = check_pose(vm, receiver, new)?;
    Ok(Some(Plan { floor_write, restore_floor, actor_body: Some(ActorBodyPlan { old, new, pose }) }))
}

fn write(vm: &mut Vm, o: ObjRef, name: &str, v: Value) -> Result<(), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| script(format!("no {name}")))?;
    vm.space.write(o, PropAddr::scalar(p), v)?;
    Ok(())
}

/// `a - b` for two vector structs, field by field (floats).
fn minus(vm: &Vm, a: &Value, b: &Value) -> Value {
    let mut out = a.clone();
    if let Some(s) = out.struct_mut() {
        for f in ["X", "Y", "Z"] {
            let Some(id) = vm.space.names.find(f) else { continue };
            let Some((i, _)) = vm.space.classes.struct_layout(s.ty).and_then(|l| l.field(id)) else { continue };
            let i = i as usize;
            if let (Some(Value::Float(x)), Some(Value::Float(y))) = (s.fields.get(i).cloned(), struct_field(vm, b, f))
                && let Some(slot) = s.fields.get_mut(i)
            {
                *slot = Value::Float(x - y);
            }
        }
    }
    out
}

fn commit(vm: &mut Vm, receiver: ObjRef, plan: &Plan, b_notify_actor: bool) -> Result<(), VmError> {
    if let Some(nf) = &plan.floor_write {
        write(vm, receiver, "Floor", nf.clone())?;
    }
    if let Some(body) = &plan.actor_body {
        // Step 6.
        if let Some(old) = body.old
            && !flag(vm, old, "bWorldGeometry")?
        {
            let kept: Vec<Value> =
                objects(vm, old, "Attached")?.into_iter().filter(|v| *v != Value::Object(Some(receiver))).collect();
            write(vm, old, "Attached", Value::array(kept))?;
            crate::actors::send_event(vm, old, "Detach", vec![Value::Object(Some(receiver))])?;
        }
        // The checks again, on the state `Detach` left.
        let pose = if body.old.is_some() { check_pose(vm, receiver, body.new)? } else { body.pose };
        // Step 7.
        write(vm, receiver, "Base", Value::Object(body.new))?;
        write(vm, receiver, "BaseSkelComponent", Value::Object(None))?;
        write(vm, receiver, "BaseBoneName", Value::Name(ow_object::ids::NameId::NONE))?;
        if let Some(new) = body.new
            && !flag(vm, new, "bWorldGeometry")?
        {
            // Step 8.
            match pose {
                PoseMode::None => {}
                PoseMode::Standard => {
                    let relative = minus(vm, &structure(vm, receiver, "Location")?, &structure(vm, new, "Location")?);
                    write(vm, receiver, "RelativeLocation", relative)?;
                    let rotation = structure(vm, receiver, "Rotation")?;
                    write(vm, receiver, "RelativeRotation", rotation)?;
                }
                PoseMode::CoincidentIdentity => {
                    let loc = structure(vm, receiver, "Location")?;
                    let relative = minus(vm, &loc, &loc);
                    write(vm, receiver, "RelativeLocation", relative)?;
                    let zero_rot = zero_rotator(&structure(vm, receiver, "Rotation")?);
                    write(vm, receiver, "RelativeRotation", zero_rot)?;
                }
            }
            // Step 9.
            let mut attached = objects(vm, new, "Attached")?;
            attached.push(Value::Object(Some(receiver)));
            write(vm, new, "Attached", Value::array(attached))?;
            crate::actors::send_event(vm, new, "Attach", vec![Value::Object(Some(receiver))])?;
        }
        // Step 10: BaseChange fires only when bNotifyActor is true (Actor.SetHardAttach passes false).
        if b_notify_actor {
            crate::actors::send_event(vm, receiver, "BaseChange", vec![])?;
        }
    }
    if let Some(saved) = &plan.restore_floor {
        write(vm, receiver, "Floor", saved.clone())?;
    }
    Ok(())
}

fn set_base(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let receiver = c.this.ok_or_else(|| script("called with no actor".to_string()))?;
    let object_arg = |c: &NativeCall<'_>, i: usize| -> Result<Option<ObjRef>, VmError> {
        if i >= c.arg_count() || !c.has(i) {
            return Ok(None);
        }
        match c.arg(i)? {
            Value::Object(o) => Ok(*o),
            Value::None => Ok(None),
            other => Err(script(format!("argument {i} is {}, not an object", other.kind_name()))),
        }
    };
    let new = object_arg(c, 0)?;
    let new_floor = if c.arg_count() > 1 && c.has(1) {
        match c.arg(1)? {
            v @ Value::Struct(_) => vector_xyz(c.vm, v, "NewFloor")?,
            Value::None => [0.0, 0.0, 0.0],
            other => return Err(script(format!("NewFloor is {}, not a vector", other.kind_name()))),
        }
    } else {
        [0.0, 0.0, 0.0]
    };
    let skel = object_arg(c, 2)?;
    let attach = if c.arg_count() > 3 && c.has(3) {
        match c.arg(3)? {
            v @ Value::Name(_) => v.clone(),
            Value::None => Value::Name(ow_object::ids::NameId::NONE),
            other => return Err(script(format!("AttachName is {}, not a name", other.kind_name()))),
        }
    } else {
        Value::Name(ow_object::ids::NameId::NONE)
    };
    let Some(plan) = plan_with_floor(c.vm, receiver, new, new_floor, skel, &attach)? else {
        return Ok(Value::None);
    };
    let entry = crate::pools::Counters::read(c.vm);
    commit(c.vm, receiver, &plan, true).map_err(|e| crate::pools::after_counted_writes(c.vm, entry, e))?;
    Ok(Value::None)
}

/// Binds the key in Off (the caller binds in Off only; keep-existing).
pub(crate) fn register(vm: &mut Vm) -> Result<(), VmError> {
    if !vm.is_bound_in(PACKAGE, KEY) {
        vm.register_native_in(PACKAGE, KEY, std::rc::Rc::new(set_base))?;
    }
    Ok(())
}

// Tests: `world/tests.rs`, module `link6` (they need the world fixture).
