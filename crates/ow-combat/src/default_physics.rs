//! Owner: lane IMPL-SETDEFAULTPHYSICS-AND-MIND-RECALC (decision 2026-11-26-50). `WillowPawn.SetDefaultPhysics()` past
//! its gates, and `WillowPawn.StaticCanCloak()` / `StaticSetCanCloak(bool)`, in `ParityMode::Off`. AI-assisted (Claude
//! Code).
//!
//! **Clean room.** Implemented from docs/verification/NATIVE_SET_DEFAULT_PHYSICS_AND_SPAWN_BALANCE.md section 2 (lane
//! ANALYST-SETDEFAULTPHYSICS-AND-SPAWN-BALANCE, #788 at its r1 fix 7494393) and NATIVE_MIND_ROUTE.md section 1 alone;
//! this lane did not read the executable. **Every rule is UNVERIFIED in the running game.**
//!
//! **The gates** are [`crate::hit::pools::set_default_physics`]'s, unchanged. Past them, **the preflight** (write-free
//! and load-free; each field read with its declared kind, else `VmError::Script`; each object read resident, else
//! [`NOT_LOADED`] as `LayerAbsent("ow-defs")`):
//! 1. the archetype: the untouched copy the spawn recorded for this pawn ([`crate::hit::archetype_of`]); none or not an
//!    `Engine.Pawn` is an exact no-op;
//! 2. the default physics: `WillowAIPawn` (and its children `WillowAICranePawn`, `DeployableTurretActor`) uses the AI
//!    class / mind / nav rule (no `AIClass` `PHYS_Falling`; `bIsTurret` `PHYS_None`; no `MyWillowMind` or `WillowNav`,
//!    class `Physics`; else flying handle or flying class `PHYS_Flying`, otherwise `PHYS_NavMeshWalking`); `WillowPawn`
//!    and `WillowPlayerPawn` use `archetype.Physics` when `!= PHYS_None`, else `PHYS_Falling`;
//! 3. `Actor.SetPhysics`' own preflight for that mode ([`ow_world::world::set_physics::preflight_check`]): its
//!    refusals (the base search, the nav-mesh check) come here, before any write;
//! 4. the collision copy is skipped only when both queries hold: query 1 the pawn's `bCloaked` (a byte, set when not
//!    0), asked first; query 2 only when it is set: false with the can-cloak flag clear or no `BodyClass`; else the
//!    cloak's body class (`BodyClass`, then `AnimationParentBody` while `bCloakUseParentData` and a parent), and with
//!    `bCloakingRequiresShields` false when the maximum shield is above 0 and the current below 0.0001; otherwise true.
//!    The shield: the `ShieldArmor` pool's `CurrentValue` / `MaxValue` when the reference names a live pool (the port's
//!    pool handle rule), else `ShieldVar` / `ShieldMaxVar`;
//! 5. the copy itself (`Actor.SetCollision`): the three flags (`bCollideActors`, `bBlockActors`, `bIgnoreEncroachers`)
//!    equal to the archetype's, nothing; `bCollideActors` `false -> true` refuses write-free with
//!    `LayerAbsent("spatial collision")` ([`SPATIAL_COLLISION_ENABLE`]); `true -> false` first preflights that no
//!    attached components (`CollisionComponent`, `Components`, `AllComponents`) require component collision-state
//!    teardown / live attached-component refresh (refusing write-free with `NotPorted`
//!    [`COLLISION_COMPONENT_REFRESH`] if any are present), then drains `Touching` reciprocally with `UnTouch`, writes
//!    the three flags, calls `CollisionChanged()` if declared, and sets `bNetDirty = true` if declared; flag-only
//!    changes (`bBlockActors` / `bIgnoreEncroachers`) write the flags, call `CollisionChanged()`, and set `bNetDirty =
//!    true`.
//!
//! **The commit:** the physics set through the bound `Actor.SetPhysics`, then `bCollideWorld` from the archetype, then
//! the collision copy when planned. `SetDefaultPhysics` writes nothing before the commit, so a refusal decided in the
//! preflight carries no prefix; any error after a write or class-code load carries `after_partial_writes`.
//!
//! **The can-cloak flag:** a VM-wide value in the combat state, initially true; `StaticCanCloak` reads it and
//! `StaticSetCanCloak` writes it.

use ow_core::{NotYet, ParityMode};
use ow_object::ids::{FuncId, ObjRef, PropAddr, PropId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::Vm;
use ow_vm::error::VmError;
use ow_world::pools::{Counters, after_partial_writes};

use crate::hit::bind_fn;

/// The record of the rule.
pub const RECORD: &str = "docs/verification/NATIVE_SET_DEFAULT_PHYSICS_AND_SPAWN_BALANCE.md (section 2)";
pub const GAPS_RECORD: &str = "docs/verification/NATIVE_GAMEPLAY_BALANCE_SKILLS_AND_VM_GAPS.md (section 3.1)";
pub const NO_ARCHETYPE: &str = "SetDefaultPhysics: the pawn's archetype";
pub const NOT_LOADED: &str = "SetDefaultPhysics: an object the store has not loaded (a load is a write)";
pub const NOT_AI: &str = "SetDefaultPhysics: the default physics of a pawn that is not a WillowAIPawn";
pub const SET_COLLISION: &str = "SetDefaultPhysics: the collision copy (Actor.SetCollision with a change)";
pub const SPATIAL_COLLISION_ENABLE: &str = "Actor.SetCollision: FindTouchingActors spatial overlap query";
pub const COLLISION_COMPONENT_REFRESH: &str =
    "Actor.SetCollision: component collision-state teardown and live attached-component refresh";
pub const TOUCH_DRAIN_LIMIT: &str =
    "Actor.SetCollision: Touching drain exceeded 1024 iterations with contacts remaining";
const MAX_TOUCH_DRAIN_STEPS: usize = 1024;

/// Phase passed to [`CollisionComponentRefreshHookOff`] during `Actor.SetCollision` (`bCollideActors: true -> false`)
/// (`NATIVE_GAMEPLAY_BALANCE_SKILLS_AND_VM_GAPS.md` §3.1, UNVERIFIED in the running game).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CollisionRefreshPhase {
    /// Before storing the new collision flags (after `Touching` drain and `UnTouch` callbacks).
    ClearCachedState,
    /// After storing the new collision flags and before `CollisionChanged`, on live non-`bDeleteMe` actors.
    RefreshLiveComponents,
}

/// Off-only VM service hook enabling attached-component collision-state teardown and live component refresh during
/// `Actor.SetCollision` (`bCollideActors: true -> false`). Without this service registered, `SetCollision` retains
/// its strict write-free `NotYet::not_ported(COLLISION_COMPONENT_REFRESH)` refusal (UNVERIFIED in the running game).
#[derive(Clone, Copy)]
pub struct CollisionComponentRefreshHookOff(
    pub fn(&mut Vm, ObjRef, CollisionRefreshPhase) -> Result<(), VmError>,
);

fn collision_refresh_hook_off(
    vm: &Vm,
) -> Result<Option<fn(&mut Vm, ObjRef, CollisionRefreshPhase) -> Result<(), VmError>>, VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(None);
    }
    match vm.service::<CollisionComponentRefreshHookOff>() {
        Some(svc) => Ok(Some(
            svc.try_borrow()
                .map_err(|_| VmError::ServiceBorrowed("CollisionComponentRefreshHookOff"))?
                .0,
        )),
        None => Ok(None),
    }
}

fn actor_is_live_for_refresh(vm: &Vm, actor: ObjRef) -> Result<bool, VmError> {
    let class = vm.space.heap.get(actor)?.class;
    let Some(p_del) = vm.space.prop(class, "bDeleteMe") else {
        return Ok(true);
    };
    if vm.defs.is_skipped_or_inherited(&vm.space, actor, p_del) {
        return Ok(true);
    }
    let Some(decl) = vm.space.classes.decl(p_del) else {
        return Ok(true);
    };
    if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Bool) {
        return Ok(true);
    }
    match vm.space.read(actor, PropAddr::scalar(p_del))? {
        Value::Bool(b) => Ok(!*b),
        _ => Ok(true),
    }
}
pub const CAN_CLOAK: &str = "WillowGame.WillowPawn.StaticCanCloak";
pub const SET_CAN_CLOAK: &str = "WillowGame.WillowPawn.StaticSetCanCloak";
const WHAT: &str = "WillowPawn.SetDefaultPhysics";
/// The two `EFlightMode` values that are not "flying" (the note's section 2).
const NOT_FLYING: [u8; 2] = [0, 4];

fn bad(message: impl Into<String>) -> VmError {
    VmError::Script { function: WHAT.to_string(), message: message.into() }
}

fn read(vm: &Vm, o: ObjRef, name: &str) -> Result<(Value, PropKind), VmError> {
    let class = vm.space.heap.get(o)?.class;
    if vm.space.classes.get_layout(class).is_some_and(|l| !l.is_defined()) {
        return Err(NotYet::not_read(
            format!("{WHAT}: class {} is not defined (reading {name})", path(vm, o)),
            RECORD,
        )
        .into());
    }
    let p = vm.space.prop(class, name).ok_or_else(|| bad(format!("{} declares no {name}", path(vm, o))))?;
    if vm.defs.is_skipped_or_inherited(&vm.space, o, p) {
        return Err(NotYet::not_read(
            format!("{WHAT}: skipped property {name} on {}", path(vm, o)),
            RECORD,
        )
        .into());
    }
    let kind = vm.space.classes.decl(p).map(|d| d.kind.clone()).ok_or_else(|| bad(format!("{name} undeclared")))?;
    Ok((vm.space.read(o, PropAddr::scalar(p))?.clone(), kind))
}

fn path(vm: &Vm, o: ObjRef) -> String {
    vm.space.heap.get(o).ok().and_then(|x| vm.space.classes.get_layout(x.class)).map_or_else(String::new, |l| l.path().to_string())
}

fn object(vm: &Vm, o: ObjRef, name: &str) -> Result<Option<ObjRef>, VmError> {
    match read(vm, o, name)? {
        (Value::Object(x), PropKind::Object { .. }) => Ok(x),
        _ => Err(bad(format!("{name} is not declared as an object"))),
    }
}

fn boolean(vm: &Vm, o: ObjRef, name: &str) -> Result<bool, VmError> {
    match read(vm, o, name)? {
        (Value::Bool(b), PropKind::Bool) => Ok(b),
        _ => Err(bad(format!("{name} is not declared as a bool"))),
    }
}

fn byte(vm: &Vm, o: ObjRef, name: &str) -> Result<u8, VmError> {
    match read(vm, o, name)? {
        (Value::Byte(b), PropKind::Byte { .. }) => Ok(b),
        _ => Err(bad(format!("{name} is not declared as a byte"))),
    }
}

fn float(vm: &Vm, o: ObjRef, name: &str) -> Result<f32, VmError> {
    match read(vm, o, name)? {
        (Value::Float(f), PropKind::Float | PropKind::FloatAttribute) => Ok(f),
        _ => Err(bad(format!("{name} is not declared as a float"))),
    }
}

fn resident(vm: &Vm, o: ObjRef) -> Result<(), VmError> {
    let x = vm.space.heap.get(o)?;
    let short = vm.space.classes.get_layout(x.class).is_some_and(|l| x.slots.len() < l.slot_count() as usize);
    if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || short {
        // NATIVE_GAMEPLAY_BALANCE_SKILLS_AND_VM_GAPS.md §3.1: confirmed load-free (no LoadObject in native).
        return Err(NotYet::layer_absent(NOT_LOADED, "ow-defs", GAPS_RECORD).into());
    }
    Ok(())
}

fn is_a(vm: &Vm, o: ObjRef, wanted: &str) -> Result<bool, VmError> {
    let mut cursor = Some(vm.space.heap.get(o)?.class);
    let mut steps = 0;
    while let Some(c) = cursor.filter(|_| steps < 256) {
        steps += 1;
        let Some(l) = vm.space.classes.get_layout(c) else { return Ok(false) };
        if l.path().as_str().eq_ignore_ascii_case(wanted) {
            return Ok(true);
        }
        cursor = l.super_class();
    }
    Ok(false)
}

/// The value of `EPhysics` entry `name`, by its place in the enum `Physics` is declared with on `o`.
pub(crate) fn physics_mode(vm: &Vm, o: ObjRef, name: &str) -> Result<u8, VmError> {
    let (_, kind) = read(vm, o, "Physics")?;
    let PropKind::Byte { enum_: Some(e) } = kind else {
        return Err(bad("Physics is not declared as a byte of an enum"));
    };
    let at = vm
        .space
        .classes
        .enum_layout(e)
        .and_then(|l| l.values().iter().position(|n| vm.space.names.text(*n).eq_ignore_ascii_case(name)))
        .ok_or_else(|| bad(format!("EPhysics has no {name}")))?;
    u8::try_from(at).map_err(|_| bad(format!("{name} is past a byte")))
}

/// The default physics (`NATIVE_GAMEPLAY_BALANCE_SKILLS_AND_VM_GAPS.md` §3.1, UNVERIFIED in game):
/// - `WillowAIPawn` (and its children `WillowAICranePawn`, `DeployableTurretActor`): AI class / mind / nav rule.
/// - `WillowPawn` and `WillowPlayerPawn`: archetype's `Physics` when non-`PHYS_None`, else `PHYS_Falling`.
/// Reads only.
fn default_physics(vm: &Vm, pawn: ObjRef, archetype: ObjRef) -> Result<u8, VmError> {
    let mode = |name: &str| physics_mode(vm, pawn, name);
    if !is_a(vm, pawn, "WillowGame.WillowAIPawn")? {
        let arch_phys = byte(vm, archetype, "Physics")?;
        return if arch_phys != mode("PHYS_None")? {
            Ok(arch_phys)
        } else {
            mode("PHYS_Falling")
        };
    }
    let Some(class) = object(vm, pawn, "AIClass")? else {
        return mode("PHYS_Falling");
    };
    resident(vm, class)?;
    if boolean(vm, class, "bIsTurret")? {
        return mode("PHYS_None");
    }
    let class_physics = byte(vm, class, "Physics")?;
    let Some(mind) = object(vm, pawn, "MyWillowMind")? else {
        return Ok(class_physics);
    };
    resident(vm, mind)?;
    let Some(nav) = object(vm, mind, "WillowNav")? else {
        return Ok(class_physics);
    };
    resident(vm, nav)?;
    let flying = !NOT_FLYING.contains(&byte(vm, nav, "FlightMode")?);
    if !flying && class_physics != mode("PHYS_Flying")? {
        mode("PHYS_NavMeshWalking")
    } else {
        mode("PHYS_Flying")
    }
}

/// The shield's current and maximum (module documentation, step 4).
fn shield(vm: &Vm, pawn: ObjRef) -> Result<(f32, f32), VmError> {
    let (reference, _) = read(vm, pawn, "ShieldArmor")?;
    // A mistyped reference is an error, not a fall-back to the plain fields (review of #792, item 7).
    let r = ow_world::pools::read_ref(&vm.space, &reference)?;
    // The manager resident before its slots are read (review of #798, finding 8).
    if let Some(manager) = r.manager {
        resident(vm, manager)?;
    }
    if let (_, Some(pool)) = ow_world::pools::resolve(&vm.space, r)? {
        resident(vm, pool)?;
        return Ok((float(vm, pool, "CurrentValue")?, float(vm, pool, "MaxValue")?));
    }
    Ok((float(vm, pawn, "ShieldVar")?, float(vm, pawn, "ShieldMaxVar")?))
}

/// Query 2 (module documentation, step 4): the cloak's shield requirement is met.
fn cloak_allowed(vm: &Vm, pawn: ObjRef) -> Result<bool, VmError> {
    if !crate::hit::with_state(vm, |s| s.can_cloak())? {
        return Ok(false);
    }
    let Some(mut body) = object(vm, pawn, "BodyClass")? else {
        return Ok(false);
    };
    resident(vm, body)?;
    for _ in 0..64 {
        if !boolean(vm, body, "bCloakUseParentData")? {
            break;
        }
        let Some(parent) = object(vm, body, "AnimationParentBody")? else { break };
        resident(vm, parent)?;
        body = parent;
    }
    if boolean(vm, body, "bCloakingRequiresShields")? {
        let (current, max) = shield(vm, pawn)?;
        if max > 0.0 && current < 0.0001 {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Collision copy plan when `Actor.SetCollision` runs (`NATIVE_GAMEPLAY_BALANCE_SKILLS_AND_VM_GAPS.md` §3.1).
/// Shared between `WillowPawn.SetDefaultPhysics` and the bound `Engine.Actor.SetCollision` native.
pub(crate) struct CollisionPlan {
    collide_actors: bool,
    block_actors: bool,
    ignore_encroachers: bool,
    p_col: PropId,
    p_block: PropId,
    p_ignore: PropId,
    p_dirty: Option<PropId>,
    drain_touching: bool,
}

/// Requested collision copy carried through `SetPhysics` so post-`SetPhysics` flag mutations are rechecked even
/// when the three flags initially matched the archetype.
enum PlannedCollision {
    Skip,
    Copy {
        new_col: bool,
        new_block: bool,
        new_ignore: bool,
    },
}

/// What the commit does.
struct Plan {
    mode: u8,
    collide_world: bool,
    p_collide_world: PropId,
    collision: PlannedCollision,
}

fn scalar_bool_prop(vm: &Vm, o: ObjRef, name: &str) -> Result<(PropId, bool), VmError> {
    let class = vm.space.heap.get(o)?.class;
    if vm.space.classes.get_layout(class).is_some_and(|l| !l.is_defined()) {
        return Err(NotYet::not_read(
            format!("{WHAT}: class {} is not defined (reading {name})", path(vm, o)),
            GAPS_RECORD,
        )
        .into());
    }
    let p = vm.space.prop(class, name).ok_or_else(|| bad(format!("{} declares no {name}", path(vm, o))))?;
    if vm.defs.is_skipped_or_inherited(&vm.space, o, p) {
        return Err(NotYet::not_read(
            format!("{WHAT}: skipped property {name} on {}", path(vm, o)),
            GAPS_RECORD,
        )
        .into());
    }
    let decl = vm.space.classes.decl(p).ok_or_else(|| bad(format!("{name} undeclared")))?;
    if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Bool) {
        return Err(bad(format!("{name} is not declared as a scalar bool")));
    }
    let Value::Bool(b) = vm.space.read(o, PropAddr::scalar(p))? else {
        return Err(bad(format!("{name} does not hold a bool")));
    };
    Ok((p, *b))
}

/// Resolves a preloaded event `fn_name` on `o` strictly without loading class code or initializing a state frame,
/// and verifies `vm.check_call(f, args)` write-free. When `find_loaded_event` returns `Ok(None)` (unloaded class
/// code or unframed state), always refuses write-free with `LayerAbsent("ow-vm")` so neither preflight nor post-write
/// dispatch ever loads class code.
fn preflight_event(vm: &Vm, o: ObjRef, fn_name: &str, args: Vec<Value>) -> Result<Option<FuncId>, VmError> {
    match ow_vm::states::find_loaded_event(vm, o, fn_name)? {
        Some(Some(f)) => {
            vm.check_call(f, args)?;
            Ok(Some(f))
        }
        Some(None) => Ok(None),
        None => Err(NotYet::layer_absent(
            format!("Actor.SetCollision: {fn_name} event/state code is not loaded (loading class code is a write)"),
            "ow-vm",
            GAPS_RECORD,
        )
        .into()),
    }
}

/// Write-free preflight for `Actor.SetCollision` `bCollideActors: true -> false`
/// (`NATIVE_GAMEPLAY_BALANCE_SKILLS_AND_VM_GAPS.md` §3.1): checks attached components (`CollisionComponent`,
/// `Components`, `AllComponents`). Returns `Ok(true)` when at least one non-null attached component is present and
/// [`CollisionComponentRefreshHookOff`] is registered in `ParityMode::Off`; otherwise refuses write-free with
/// `NotYet::not_ported(COLLISION_COMPONENT_REFRESH)`.
fn preflight_attached_components(vm: &Vm, pawn: ObjRef) -> Result<bool, VmError> {
    let class = vm.space.heap.get(pawn)?.class;
    if vm.space.classes.get_layout(class).is_some_and(|l| !l.is_defined()) {
        return Err(NotYet::not_read(
            format!("{WHAT}: class {} is not defined (checking attached components)", path(vm, pawn)),
            GAPS_RECORD,
        )
        .into());
    }
    let has_hook = collision_refresh_hook_off(vm)?.is_some();
    let mut has_attached = false;
    if let Some(p_col_comp) = vm.space.prop(class, "CollisionComponent") {
        if vm.defs.is_skipped_or_inherited(&vm.space, pawn, p_col_comp) {
            return Err(NotYet::not_read(
                format!("{WHAT}: skipped property CollisionComponent on {}", path(vm, pawn)),
                GAPS_RECORD,
            )
            .into());
        }
        let decl = vm
            .space
            .classes
            .decl(p_col_comp)
            .ok_or_else(|| bad("CollisionComponent undeclared"))?;
        if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Object { .. }) {
            return Err(bad("CollisionComponent is not declared as a scalar object"));
        }
        match vm.space.read(pawn, PropAddr::scalar(p_col_comp))? {
            Value::Object(None) => {}
            Value::Object(Some(_)) => {
                if !has_hook {
                    return Err(NotYet::not_ported(COLLISION_COMPONENT_REFRESH, GAPS_RECORD).into());
                }
                has_attached = true;
            }
            other => {
                return Err(bad(format!(
                    "CollisionComponent holds {}, not an object",
                    other.kind_name()
                )));
            }
        }
    }
    for prop_name in ["Components", "AllComponents"] {
        let Some(p_arr) = vm.space.prop(class, prop_name) else {
            continue;
        };
        if vm.defs.is_skipped_or_inherited(&vm.space, pawn, p_arr) {
            return Err(NotYet::not_read(
                format!("{WHAT}: skipped property {prop_name} on {}", path(vm, pawn)),
                GAPS_RECORD,
            )
            .into());
        }
        let decl = vm
            .space
            .classes
            .decl(p_arr)
            .ok_or_else(|| bad(format!("{prop_name} undeclared")))?;
        if decl.array_dim != 1
            || !matches!(&decl.kind, PropKind::Array(inner) if matches!(**inner, PropKind::Object { .. }))
        {
            return Err(bad(format!("{prop_name} is not declared as an object array")));
        }
        let Value::Array(items) = vm.space.read(pawn, PropAddr::scalar(p_arr))? else {
            return Err(bad(format!("{prop_name} does not hold an array")));
        };
        for item in items.iter() {
            match item {
                Value::Object(None) => {}
                Value::Object(Some(_)) => {
                    if !has_hook {
                        return Err(NotYet::not_ported(COLLISION_COMPONENT_REFRESH, GAPS_RECORD).into());
                    }
                    has_attached = true;
                }
                other => {
                    return Err(bad(format!(
                        "{prop_name} holds {}, not an object",
                        other.kind_name()
                    )));
                }
            }
        }
    }
    Ok(has_attached)
}

/// Write-free preflight for `Actor.SetCollision(new_col, new_block, new_ignore)` on `actor`
/// (`NATIVE_GAMEPLAY_BALANCE_SKILLS_AND_VM_GAPS.md` §3.1, UNVERIFIED in game). Returns `Ok(None)` when all three
/// flags already equal the actor's current values (exact no-op).
pub(crate) fn plan_set_collision(
    vm: &Vm,
    actor: ObjRef,
    new_col: bool,
    new_block: bool,
    new_ignore: bool,
) -> Result<Option<CollisionPlan>, VmError> {
    resident(vm, actor)?;
    let (p_col, cur_col) = scalar_bool_prop(vm, actor, "bCollideActors")?;
    let (p_block, cur_block) = scalar_bool_prop(vm, actor, "bBlockActors")?;
    let (p_ignore, cur_ignore) = scalar_bool_prop(vm, actor, "bIgnoreEncroachers")?;
    if (new_col, new_block, new_ignore) == (cur_col, cur_block, cur_ignore) {
        return Ok(None);
    }
    if !cur_col && new_col {
        return Err(NotYet::layer_absent(SPATIAL_COLLISION_ENABLE, "spatial collision", GAPS_RECORD).into());
    }
    let drain_touching = cur_col && !new_col;
    if drain_touching {
        let _ = preflight_attached_components(vm, actor)?;
        let class = vm.space.heap.get(actor)?.class;
        if let Some(p_touch) = vm.space.prop(class, "Touching") {
            if vm.defs.is_skipped_or_inherited(&vm.space, actor, p_touch) {
                return Err(NotYet::not_read(
                    format!("{WHAT}: skipped property Touching on {}", path(vm, actor)),
                    GAPS_RECORD,
                )
                .into());
            }
            let decl = vm.space.classes.decl(p_touch).ok_or_else(|| bad("Touching undeclared"))?;
            if decl.array_dim != 1
                || !matches!(&decl.kind, PropKind::Array(inner) if matches!(**inner, PropKind::Object { .. }))
            {
                return Err(bad("Touching is not declared as an object array"));
            }
            let Value::Array(items) = vm.space.read(actor, PropAddr::scalar(p_touch))? else {
                return Err(bad("Touching does not hold an array"));
            };
            if !items.is_empty() {
                vm.space.heap.check_write_in(
                    &vm.space.classes,
                    actor,
                    PropAddr::scalar(p_touch),
                    &[],
                    &Value::array(Vec::new()),
                )?;
            }
            let mut checked_me_untouch = false;
            let mut me_untouch: Option<FuncId> = None;
            for item in items.iter() {
                match item {
                    Value::Object(None) => {}
                    Value::Object(Some(other)) => {
                        resident(vm, *other)?;
                        let o_cls = vm.space.heap.get(*other)?.class;
                        if let Some(op_touch) = vm.space.prop(o_cls, "Touching") {
                            if vm.defs.is_skipped_or_inherited(&vm.space, *other, op_touch) {
                                return Err(NotYet::not_read(
                                    format!("{WHAT}: skipped property Touching on {}", path(vm, *other)),
                                    GAPS_RECORD,
                                )
                                .into());
                            }
                            let o_decl = vm.space.classes.decl(op_touch).ok_or_else(|| bad("Touching undeclared"))?;
                            if o_decl.array_dim != 1
                                || !matches!(&o_decl.kind, PropKind::Array(inner) if matches!(**inner, PropKind::Object { .. }))
                            {
                                return Err(bad("Touching is not declared as an object array"));
                            }
                            let Value::Array(o_items) = vm.space.read(*other, PropAddr::scalar(op_touch))? else {
                                return Err(bad("Touching does not hold an array"));
                            };
                            if o_items.iter().any(|v| matches!(v, Value::Object(Some(x)) if *x == actor)) {
                                vm.space.heap.check_write_in(
                                    &vm.space.classes,
                                    *other,
                                    PropAddr::scalar(op_touch),
                                    &[],
                                    &Value::array(Vec::new()),
                                )?;
                            }
                        }
                        if !checked_me_untouch {
                            me_untouch = preflight_event(vm, actor, "UnTouch", vec![Value::Object(Some(*other))])?;
                            checked_me_untouch = true;
                        } else if let Some(f) = me_untouch {
                            vm.check_call(f, vec![Value::Object(Some(*other))])?;
                        }
                        let _ = preflight_event(vm, *other, "UnTouch", vec![Value::Object(Some(actor))])?;
                    }
                    other => return Err(bad(format!("Touching holds {}, not an object", other.kind_name()))),
                }
            }
        }
    }
    let _ = preflight_event(vm, actor, "CollisionChanged", Vec::new())?;
    let class = vm.space.heap.get(actor)?.class;
    let p_dirty = if vm.space.prop(class, "bNetDirty").is_some() {
        let (p, _) = scalar_bool_prop(vm, actor, "bNetDirty")?;
        vm.space
            .heap
            .check_write_in(&vm.space.classes, actor, PropAddr::scalar(p), &[], &Value::Bool(true))?;
        Some(p)
    } else {
        None
    };
    vm.space
        .heap
        .check_write_in(&vm.space.classes, actor, PropAddr::scalar(p_col), &[], &Value::Bool(new_col))?;
    vm.space
        .heap
        .check_write_in(&vm.space.classes, actor, PropAddr::scalar(p_block), &[], &Value::Bool(new_block))?;
    vm.space
        .heap
        .check_write_in(&vm.space.classes, actor, PropAddr::scalar(p_ignore), &[], &Value::Bool(new_ignore))?;
    Ok(Some(CollisionPlan {
        collide_actors: new_col,
        block_actors: new_block,
        ignore_encroachers: new_ignore,
        p_col,
        p_block,
        p_ignore,
        p_dirty,
        drain_touching,
    }))
}

/// Commits a preflighted [`CollisionPlan`], re-checking live attached-component state across callbacks (`SetPhysics`
/// and `UnTouch`) and resolving `CollisionChanged` live via resident-only [`ow_vm::states::find_loaded_event`] (never
/// loading class code or initializing a state frame after writing flags). Callers wrap post-write errors with
/// `after_partial_writes`.
pub(crate) fn commit_set_collision(vm: &mut Vm, actor: ObjRef, col: &CollisionPlan) -> Result<(), VmError> {
    let (_, live_col) = scalar_bool_prop(vm, actor, "bCollideActors")?;
    if !live_col && col.collide_actors {
        return Err(NotYet::layer_absent(SPATIAL_COLLISION_ENABLE, "spatial collision", GAPS_RECORD).into());
    }
    let need_drain = col.drain_touching || (live_col && !col.collide_actors);
    let mut refresh_attached = false;
    if need_drain {
        let _ = preflight_attached_components(vm, actor)?;
        drain_touching_pairs(vm, actor)?;
        let has_attached = preflight_attached_components(vm, actor)?;
        if has_attached {
            let Some(hook) = collision_refresh_hook_off(vm)? else {
                return Err(NotYet::not_ported(COLLISION_COMPONENT_REFRESH, GAPS_RECORD).into());
            };
            hook(vm, actor, CollisionRefreshPhase::ClearCachedState)?;
            refresh_attached = true;
        }
    }
    vm.space.write(actor, PropAddr::scalar(col.p_col), Value::Bool(col.collide_actors))?;
    vm.space.write(actor, PropAddr::scalar(col.p_block), Value::Bool(col.block_actors))?;
    vm.space.write(actor, PropAddr::scalar(col.p_ignore), Value::Bool(col.ignore_encroachers))?;
    if refresh_attached && actor_is_live_for_refresh(vm, actor)? {
        let Some(hook) = collision_refresh_hook_off(vm)? else {
            return Err(NotYet::not_ported(COLLISION_COMPONENT_REFRESH, GAPS_RECORD).into());
        };
        hook(vm, actor, CollisionRefreshPhase::RefreshLiveComponents)?;
    }
    if let Some(f) = preflight_event(vm, actor, "CollisionChanged", Vec::new())? {
        vm.call(f, Some(actor), Vec::new())?;
    }
    if let Some(p_dirty) = col.p_dirty {
        vm.space.write(actor, PropAddr::scalar(p_dirty), Value::Bool(true))?;
    }
    Ok(())
}

/// The preflight past the gates (`NATIVE_GAMEPLAY_BALANCE_SKILLS_AND_VM_GAPS.md` §3.1). Reads only.
/// Returns `Ok(None)` when `ObjectArchetype` is missing or not an `Engine.Pawn` (exact native no-op).
fn plan(vm: &Vm, pawn: ObjRef) -> Result<Option<Plan>, VmError> {
    let Some(archetype) = crate::hit::archetype_of(vm, pawn)? else {
        return Ok(None);
    };
    if !is_a(vm, archetype, "Engine.Pawn")? {
        return Ok(None);
    }
    resident(vm, archetype)?;
    let mode = default_physics(vm, pawn, archetype)?;
    ow_world::world::set_physics::preflight_check(vm, pawn, mode)?;
    let (_, collide_world) = scalar_bool_prop(vm, archetype, "bCollideWorld")?;
    let (p_collide_world, _) = scalar_bool_prop(vm, pawn, "bCollideWorld")?;
    vm.space
        .heap
        .check_write_in(&vm.space.classes, pawn, PropAddr::scalar(p_collide_world), &[], &Value::Bool(collide_world))?;
    let cloaked = byte(vm, pawn, "bCloaked")? != 0;
    let skip = cloaked && cloak_allowed(vm, pawn)?;
    let collision = if skip {
        PlannedCollision::Skip
    } else {
        let (_, new_col) = scalar_bool_prop(vm, archetype, "bCollideActors")?;
        let (_, new_block) = scalar_bool_prop(vm, archetype, "bBlockActors")?;
        let (_, new_ignore) = scalar_bool_prop(vm, archetype, "bIgnoreEncroachers")?;
        let _ = plan_set_collision(vm, pawn, new_col, new_block, new_ignore)?;
        PlannedCollision::Copy {
            new_col,
            new_block,
            new_ignore,
        }
    };
    Ok(Some(Plan {
        mode,
        collide_world,
        p_collide_world,
        collision,
    }))
}

fn drain_touching_pairs(vm: &mut Vm, me: ObjRef) -> Result<(), VmError> {
    let class = vm.space.heap.get(me)?.class;
    let Some(p_touch) = vm.space.prop(class, "Touching") else {
        return Ok(());
    };
    if vm.defs.is_skipped_or_inherited(&vm.space, me, p_touch) {
        return Err(NotYet::not_read(
            format!("{WHAT}: skipped property Touching on {}", path(vm, me)),
            GAPS_RECORD,
        )
        .into());
    }
    let mut guard = 0usize;
    while guard < MAX_TOUCH_DRAIN_STEPS {
        guard += 1;
        let next = {
            let Value::Array(items) = vm.space.read(me, PropAddr::scalar(p_touch))? else {
                break;
            };
            let Some(pos) = items.iter().position(|v| matches!(v, Value::Object(Some(_)))) else {
                if !items.is_empty() {
                    vm.space.write(me, PropAddr::scalar(p_touch), Value::array(Vec::new()))?;
                }
                break;
            };
            let Value::Object(Some(other)) = items[pos] else { break };
            let mut rest = (**items).clone();
            rest.remove(pos);
            (other, rest)
        };
        let (other, rest) = next;
        vm.space.write(me, PropAddr::scalar(p_touch), Value::array(rest))?;
        if vm.space.heap.get(other).is_ok() {
            resident(vm, other)?;
            let o_cls = vm.space.heap.get(other)?.class;
            if let Some(op_touch) = vm.space.prop(o_cls, "Touching") {
                if vm.defs.is_skipped_or_inherited(&vm.space, other, op_touch) {
                    return Err(NotYet::not_read(
                        format!("{WHAT}: skipped property Touching on {}", path(vm, other)),
                        GAPS_RECORD,
                    )
                    .into());
                }
                let o_decl = vm.space.classes.decl(op_touch).ok_or_else(|| bad("Touching undeclared"))?;
                if o_decl.array_dim != 1 || !matches!(&o_decl.kind, PropKind::Array(inner) if matches!(**inner, PropKind::Object { .. })) {
                    return Err(bad("Touching is not declared as an object array"));
                }
                let Value::Array(o_items) = vm.space.read(other, PropAddr::scalar(op_touch))? else {
                    return Err(bad("Touching does not hold an array"));
                };
                let kept: Vec<Value> = o_items
                    .iter()
                    .filter(|v| !matches!(v, Value::Object(Some(x)) if *x == me))
                    .cloned()
                    .collect();
                if kept.len() != o_items.len() {
                    vm.space.write(other, PropAddr::scalar(op_touch), Value::array(kept))?;
                }
            }
            if let Some(f) = preflight_event(vm, me, "UnTouch", vec![Value::Object(Some(other))])? {
                vm.call(f, Some(me), vec![Value::Object(Some(other))])?;
            }
            if vm.space.heap.get(other).is_ok()
                && let Some(f) = preflight_event(vm, other, "UnTouch", vec![Value::Object(Some(me))])?
            {
                vm.call(f, Some(other), vec![Value::Object(Some(me))])?;
            }
        }
    }
    let has_remaining = match vm.space.read(me, PropAddr::scalar(p_touch))? {
        Value::Array(items) => {
            if items.iter().any(|v| matches!(v, Value::Object(Some(_)))) {
                true
            } else {
                if !items.is_empty() {
                    vm.space.write(me, PropAddr::scalar(p_touch), Value::array(Vec::new()))?;
                }
                false
            }
        }
        _ => false,
    };
    if has_remaining {
        return Err(NotYet::not_ported(TOUCH_DRAIN_LIMIT, GAPS_RECORD).into());
    }
    Ok(())
}

/// `SetDefaultPhysics` past its gates (`NATIVE_GAMEPLAY_BALANCE_SKILLS_AND_VM_GAPS.md` §3.1), Off.
pub fn past_the_gates(vm: &mut Vm, pawn: ObjRef) -> Result<(), VmError> {
    let Some(plan) = plan(vm, pawn)? else {
        return Ok(());
    };
    let before = Counters::read(vm);
    let code_loads = vm.class_code_loads();
    let mark = |vm: &Vm, e: VmError| {
        if before.moved(vm) || vm.class_code_loads() != code_loads {
            after_partial_writes(e)
        } else {
            e
        }
    };
    let set_physics = vm.find_function("Engine.Actor.SetPhysics").map_err(|e| mark(vm, e))?;
    vm.call(set_physics, Some(pawn), vec![Value::Byte(plan.mode)]).map_err(|e| mark(vm, e))?;
    vm.space
        .write(pawn, PropAddr::scalar(plan.p_collide_world), Value::Bool(plan.collide_world))
        .map_err(|e| mark(vm, e.into()))?;
    if let PlannedCollision::Copy {
        new_col,
        new_block,
        new_ignore,
    } = plan.collision
        && let Some(col) = plan_set_collision(vm, pawn, new_col, new_block, new_ignore).map_err(|e| mark(vm, e))?
    {
        commit_set_collision(vm, pawn, &col).map_err(|e| mark(vm, e))?;
    }
    Ok(())
}

/// Applies `Actor.SetCollision(new_col, new_block, new_ignore)` through the shared write-free preflight and
/// live commit path (UNVERIFIED in the running game). Wraps post-write failures with `after_partial_writes`.
pub fn apply_set_collision(
    vm: &mut Vm,
    actor: ObjRef,
    new_col: bool,
    new_block: bool,
    new_ignore: bool,
) -> Result<(), VmError> {
    let Some(col) = plan_set_collision(vm, actor, new_col, new_block, new_ignore)? else {
        return Ok(());
    };
    let before = Counters::read(vm);
    let code_loads = vm.class_code_loads();
    commit_set_collision(vm, actor, &col).map_err(|e| {
        if before.moved(vm) || vm.class_code_loads() != code_loads {
            after_partial_writes(e)
        } else {
            e
        }
    })
}

/// Binds the can-cloak natives in Off (keep-existing).
pub fn register(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    bind_fn(vm, CAN_CLOAK, |c| Ok(Value::Bool(crate::hit::with_state(c.vm, |s| s.can_cloak())?)))?;
    bind_fn(vm, SET_CAN_CLOAK, |c| {
        let on = match c.arg(0)? {
            Value::Bool(b) => *b,
            other => return Err(VmError::Script { function: SET_CAN_CLOAK.to_string(), message: format!("the flag is {}", other.kind_name()) }),
        };
        crate::hit::with_state(c.vm, |s| s.set_can_cloak(on))?;
        Ok(Value::None)
    })?;
    Ok(())
}

#[cfg(test)]
#[path = "default_physics_tests.rs"]
mod tests;
