//! Owner: lane IMPL-GEARBOXMIND-QUERYINTERFACE (decision 2026-11-19-238), completed by lane IMPL-PAWN-INTERFACE-GAPS
//! (decision 2026-12-05-59). Read-only `QueryInterface` rules for `Engine.Controller`, `WillowGame.WillowMind`,
//! `WillowGame.WillowPlayerController`, `Engine.Pawn`, `WillowGame.WillowAIPawn`, `WillowGame.WillowVehicle`,
//! `WillowGame.WillowWeaponPawn`, `Engine.ActorComponent`, and `WillowGame.ActionSkill` in `ParityMode::Off`.
//! AI-assisted (Antigravity).
//!
//! **Clean room.** Implemented from `docs/verification/NATIVE_PAWN_INTERFACE_GAPS.md` (decision `2026-12-05-57`),
//! `docs/verification/NATIVE_GEARBOXMIND_QUERYINTERFACE.md`, and `docs/verification/NATIVE_PAWN_AI_INTERFACE.md`
//! alone; this lane did not read the executable. **Every behavioral rule here is UNVERIFIED in the running game.**
//!
//! Behavioral and residency stops in this module (direct or inherited skipped decode properties via
//! `DefStore::is_skipped_or_inherited` and undefined receiver/target class stubs refuse write-free with
//! `NotYet { NotRead }`):
//! - Every rule takes `&Vm` and writes, loads, and draws nothing.
//! - Each rule (`ActorComponent`, `Controller`, `WillowPlayerController`, `Pawn`, `WillowAIPawn`, `WillowVehicle`,
//!   `WillowWeaponPawn`, `ActionSkill`) carries its own distinct per-object repeat guard tag on `InterfaceAsking.marks`,
//!   so a re-entrant callback back to the same object for any interface returns none immediately, while subclass
//!   fallbacks into superclass rules run normally.
//! - Unloaded definition handles and undefined/unresolved interface layouts are port-boundary refusals of kind
//!   `NotYet { NotPorted }`.

use std::rc::Rc;

use ow_core::NotYet;
use ow_object::ids::{ClassId, ObjRef, PropAddr};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{InterfaceAsking, ReadOnlyInterfaceRuleFn, Vm};
use ow_vm::error::VmError;

use super::{
    ACTION_SKILL, ACTION_SKILL_RECORD, ACTOR_COMPONENT, AI_COMPONENT, AI_INTERFACE, AI_INTERFACE_LEAF,
    ANIM_BEHAVIOR_LEAF, BALANCED_ACTOR_INTERFACE, COMPONENT_UNIT, GAPS_RECORD, PLAYER_MASTER_INTERFACE, VEHICLE,
    WEATHER_BEHAVIOR_INTERFACE, WILLOW_PLAYER_CONTROLLER, WILLOW_VEHICLE, WILLOW_WEAPON_PAWN, WORLD_BODY_INTERFACE,
    action_skill_pawn_field, check_skipped, class_derives_from, is_unloaded_obj, object_path,
    owner_declaration_read_only, read_component_owner, require_defined_class, unowned_ai_component,
};

/// The original controller-query analyst note.
pub const RECORD: &str = "docs/verification/NATIVE_GEARBOXMIND_QUERYINTERFACE.md";

/// The classes registered with `Controller`'s rule, paired with the field each reads as "its pawn".
pub const CONTROLLER: &str = "Engine.Controller";
pub const WILLOW_MIND: &str = "WillowGame.WillowMind";
pub const CONTROLLER_RULES: [(&str, &str); 2] = [(CONTROLLER, "Pawn"), (WILLOW_MIND, "MyWillowPawn")];
/// The two interface leaf names step 2 of `Controller`'s rule hands to the pawn first (case-insensitive).
pub const PAWN_FIRST: [&str; 2] = ["IWorldBody", "ISoundBehavior"];

/// Per-rule repeat-guard tags keyed by `(tag, receiver)` (independent of interface).
const GUARD_COMPONENT: &str = "ActorComponent.QueryInterface";
const GUARD_CONTROLLER: &str = "Controller.QueryInterface";
const GUARD_WILLOW_PC: &str = "WillowPlayerController.QueryInterface";
const GUARD_PAWN: &str = "Pawn.QueryInterface";
/// Per-class reentrancy guard for `WillowAIPawn.QueryInterface` (keyed by `this` across any interface, UNVERIFIED).
const WILLOW_AI_PAWN_GUARD: &str = "WillowAIPawn.QueryInterface";
const GUARD_WILLOW_VEHICLE: &str = "WillowVehicle.QueryInterface";
const GUARD_WILLOW_WEAPON_PAWN: &str = "WillowWeaponPawn.QueryInterface";
/// The repeat-guard tag of `ActionSkill`'s rule, keyed by the action skill alone (independent of interface).
const GUARD_ACTION_SKILL: &str = "ActionSkill.QueryInterface";

/// `this`'s read-only answer to `QueryInterface(iface)`, the entry a caller in Rust uses: `None` is a caller error
/// (`VmError::Script`; the script native returns None before any rule runs).
pub fn query_read_only(vm: &Vm, this: ObjRef, iface: Option<ClassId>) -> Result<Option<ObjRef>, VmError> {
    let Some(iface) = iface else {
        return Err(VmError::Script {
            function: "Object.QueryInterface".into(),
            message: "QueryInterface asked with no interface class (None)".into(),
        });
    };
    vm.query_interface_read_only(&mut InterfaceAsking::default(), this, iface)
}

/// Runs `body` under the per-rule repeat guard `(tag, receiver)`, returning `Ok(None)` immediately on re-entry for
/// any interface and always popping the mark before returning.
fn with_guard<F>(
    asking: &mut InterfaceAsking,
    tag: &'static str,
    receiver: ObjRef,
    body: F,
) -> Result<Option<ObjRef>, VmError>
where
    F: FnOnce(&mut InterfaceAsking) -> Result<Option<ObjRef>, VmError>,
{
    if asking.marks.contains(&(tag, receiver)) {
        return Ok(None);
    }
    asking.marks.push((tag, receiver));
    let answer = body(asking);
    asking.marks.pop();
    answer
}

/// `Controller`'s rule with `pawn_field` as "its pawn" (`NATIVE_GEARBOXMIND_QUERYINTERFACE.md` §2 and
/// `NATIVE_PAWN_INTERFACE_GAPS.md` §3.1; UNVERIFIED in game).
pub fn controller_rule(pawn_field: &'static str) -> ReadOnlyInterfaceRuleFn {
    Rc::new(move |vm: &Vm, asking: &mut InterfaceAsking, c: ObjRef, iface: ClassId| {
        controller_body(vm, asking, c, iface, pawn_field)
    })
}

fn controller_body(
    vm: &Vm,
    asking: &mut InterfaceAsking,
    c: ObjRef,
    iface: ClassId,
    pawn_field: &str,
) -> Result<Option<ObjRef>, VmError> {
    if asking.marks.contains(&(GUARD_CONTROLLER, c)) {
        return Ok(None);
    }
    defined_interface(vm, iface)?;
    with_guard(asking, GUARD_CONTROLLER, c, |asking| {
        controller_steps(vm, asking, c, iface, pawn_field)
    })
}

/// `WillowGame.WillowPlayerController`'s rule (`NATIVE_PAWN_INTERFACE_GAPS.md` §3.2, UNVERIFIED in game; inherited by
/// `WillowPendingLevelPlayerController`):
/// 1. per-controller repeat guard (`GUARD_WILLOW_PC`, distinct from `GUARD_CONTROLLER`);
/// 2. `Controller`'s rule with `MyWillowPawn`;
/// 3. only when step 2 returns none AND `iface` is exact `WillowGame.IWeatherBehavior`: reads base `Controller.Pawn`;
///    if absent returns none; if non-vehicle delegates to `Controller.Pawn`; if `Engine.Vehicle` subclass reads
///    `Driver` and delegates to `Driver` when set (else none).
pub fn willow_player_controller_rule() -> ReadOnlyInterfaceRuleFn {
    Rc::new(willow_player_controller_read_only)
}

pub fn willow_player_controller_read_only(
    vm: &Vm,
    asking: &mut InterfaceAsking,
    c: ObjRef,
    iface: ClassId,
) -> Result<Option<ObjRef>, VmError> {
    if asking.marks.contains(&(GUARD_WILLOW_PC, c)) {
        return Ok(None);
    }
    defined_interface(vm, iface)?;
    with_guard(asking, GUARD_WILLOW_PC, c, |asking| {
        if let Some(answer) = controller_body(vm, asking, c, iface, "MyWillowPawn")? {
            return Ok(Some(answer));
        }
        if !class_path(vm, iface).eq_ignore_ascii_case(WEATHER_BEHAVIOR_INTERFACE) {
            return Ok(None);
        }
        let who = "a player controller";
        let Some(pawn) = field(vm, c, "Pawn", who)? else {
            return Ok(None);
        };
        if is_unloaded_obj(vm, pawn)? {
            let p_class = vm.space.heap.get(pawn)?.class;
            return Err(NotYet::not_ported(
                format!(
                    "{who}'s QueryInterface({}) goes to its Pawn, an unloaded {}",
                    class_path(vm, iface),
                    class_path(vm, p_class)
                ),
                ow_vm::api::DISPATCH_RECORD,
            )
            .into());
        }
        let pawn_class = vm.space.heap.get(pawn)?.class;
        require_defined_class(vm, pawn_class, GUARD_WILLOW_PC)?;
        if class_derives_from(vm, pawn_class, VEHICLE) {
            let Some(driver) = field(vm, pawn, "Driver", who)? else {
                return Ok(None);
            };
            ask(vm, asking, driver, iface, who, "its vehicle's Driver")
        } else {
            ask(vm, asking, pawn, iface, who, "its Pawn")
        }
    })
}

/// `iface` must have a defined layout: reserved or unresolved ids are a read-only set-up boundary (`NotPorted`).
fn defined_interface(vm: &Vm, iface: ClassId) -> Result<(), VmError> {
    match vm.space.classes.get_layout(iface) {
        Some(layout) if layout.is_defined() => Ok(()),
        Some(layout) => Err(NotYet::not_ported(
            format!("the interface class {} is reserved but not defined (not loaded at set-up)", layout.path()),
            RECORD,
        )
        .into()),
        None => Err(NotYet::not_ported(format!("the interface class {iface:?} is not resolved at set-up"), RECORD).into()),
    }
}

fn controller_steps(
    vm: &Vm,
    asking: &mut InterfaceAsking,
    c: ObjRef,
    iface: ClassId,
    pawn_field: &str,
) -> Result<Option<ObjRef>, VmError> {
    let who = "a controller";
    // Step 2: IWorldBody / ISoundBehavior go straight to the pawn when set (none included).
    let name = interface_name(vm, iface)?;
    if PAWN_FIRST.iter().any(|n| n.eq_ignore_ascii_case(&name))
        && let Some(p) = field(vm, c, pawn_field, who)?
    {
        return ask(vm, asking, p, iface, who, "its pawn");
    }
    // Step 3: own class chain.
    if let Some(me) = vm.plain_interface_read_only(c, iface)? {
        return Ok(Some(me));
    }
    // Step 4: pawn when set; if no pawn, none (PlayerReplicationInfo is only asked after a set pawn declines).
    let Some(p) = field(vm, c, pawn_field, who)? else {
        return Ok(None);
    };
    if let Some(answer) = ask(vm, asking, p, iface, who, "its pawn")? {
        return Ok(Some(answer));
    }
    // Step 5: PlayerReplicationInfo when set.
    match field(vm, c, "PlayerReplicationInfo", who)? {
        Some(pri) => ask(vm, asking, pri, iface, who, "its PlayerReplicationInfo"),
        None => Ok(None),
    }
}

/// The leaf name of interface class `iface` (a plain read; an unresolved class id is `NotPorted`).
fn interface_name(vm: &Vm, iface: ClassId) -> Result<String, VmError> {
    let Some(layout) = vm.space.classes.get_layout(iface) else {
        return Err(NotYet::not_ported(
            format!("the interface class {iface:?} is not resolved at set-up"),
            ow_vm::api::DISPATCH_RECORD,
        )
        .into());
    };
    let path = layout.path().to_string();
    Ok(path.rsplit_once('.').map_or(path.clone(), |(_, leaf)| leaf.to_string()))
}

/// The class path of `class` (read only).
fn class_path(vm: &Vm, class: ClassId) -> String {
    vm.space.classes.get_layout(class).map_or_else(|| format!("{class:?}"), |l| l.path().to_string())
}

/// Object field `name` of `o`, read-only: an unloaded `o` is `NotYet { NotPorted }`; a field its class does not
/// declare, or that holds something else than an object, is `VmError::Script` (a malformed class).
pub fn field(vm: &Vm, o: ObjRef, name: &str, who: &str) -> Result<Option<ObjRef>, VmError> {
    let class = vm.space.heap.get(o)?.class;
    if is_unloaded_obj(vm, o)? {
        return Err(NotYet::not_ported(
            format!("{who}'s QueryInterface reads {name} of an unloaded {}: reading it is a load", class_path(vm, class)),
            ow_vm::api::DISPATCH_RECORD,
        )
        .into());
    }
    let script = |message: String| VmError::Script { function: "Object.QueryInterface".into(), message };
    require_defined_class(vm, class, who)?;
    let Some(p) = vm.space.prop(class, name) else {
        return Err(script(format!("{who}'s QueryInterface: {} does not declare {name}", class_path(vm, class))));
    };
    let Some(decl) = vm.space.classes.decl(p) else {
        return Err(script(format!("{who}'s QueryInterface: {}.{name} has no declaration", class_path(vm, class))));
    };
    if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Object { .. } | PropKind::Interface { .. }) {
        return Err(script(format!(
            "{who}'s QueryInterface: {}.{name} is not declared as a scalar object reference",
            class_path(vm, class)
        )));
    }
    check_skipped(vm, o, p, name, who)?;
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Object(x) | Value::Interface(x) => Ok(*x),
        Value::None => Ok(None),
        other => Err(script(format!(
            "{who}'s QueryInterface: {}.{name} holds {}, not an object",
            class_path(vm, class),
            other.kind_name()
        ))),
    }
}

/// Scalar boolean field `name` of `o`, read-only: an unloaded `o` is `NotYet { NotPorted }`; undeclared or non-bool
/// is `VmError::Script`.
fn bool_field(vm: &Vm, o: ObjRef, name: &str, who: &str) -> Result<bool, VmError> {
    let class = vm.space.heap.get(o)?.class;
    if is_unloaded_obj(vm, o)? {
        return Err(NotYet::not_ported(
            format!("{who}'s QueryInterface reads {name} of an unloaded {}: reading it is a load", class_path(vm, class)),
            ow_vm::api::DISPATCH_RECORD,
        )
        .into());
    }
    let script = |message: String| VmError::Script { function: "Object.QueryInterface".into(), message };
    require_defined_class(vm, class, who)?;
    let Some(p) = vm.space.prop(class, name) else {
        return Err(script(format!("{who}'s QueryInterface: {} does not declare {name}", class_path(vm, class))));
    };
    let Some(decl) = vm.space.classes.decl(p) else {
        return Err(script(format!("{who}'s QueryInterface: {}.{name} has no declaration", class_path(vm, class))));
    };
    if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Bool) {
        return Err(script(format!(
            "{who}'s QueryInterface: {}.{name} is not declared as a scalar bool",
            class_path(vm, class)
        )));
    }
    check_skipped(vm, o, p, name, who)?;
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Bool(b) => Ok(*b),
        other => Err(script(format!(
            "{who}'s QueryInterface: {}.{name} holds {}, not a bool",
            class_path(vm, class),
            other.kind_name()
        ))),
    }
}

/// `o` asked `iface` through the read-only dispatch; a `NotYet` gets the step named ahead of it, its kind and record
/// kept.
fn ask(
    vm: &Vm,
    asking: &mut InterfaceAsking,
    o: ObjRef,
    iface: ClassId,
    who: &str,
    step: &str,
) -> Result<Option<ObjRef>, VmError> {
    if is_unloaded_obj(vm, o)? {
        let class = vm.space.heap.get(o).map(|x| class_path(vm, x.class)).unwrap_or_default();
        return Err(NotYet::not_ported(
            format!("{who}'s QueryInterface({}) goes to {step}, an unloaded {class}", class_path(vm, iface)),
            ow_vm::api::DISPATCH_RECORD,
        )
        .into());
    }
    match vm.query_interface_read_only(asking, o, iface) {
        Err(VmError::NotYet(n)) => {
            let class = vm.space.heap.get(o).map(|x| class_path(vm, x.class)).unwrap_or_default();
            let text = format!("{who}'s QueryInterface({}) goes to {step}, a {class}: {}", class_path(vm, iface), n.what);
            Err(NotYet::new(text, n.missing, n.record).into())
        }
        other => other,
    }
}

/// Names a `NotYet` from a field read with the step that read it.
fn stepped<T>(r: Result<T, VmError>, vm: &Vm, iface: ClassId, step: &str) -> Result<T, VmError> {
    match r {
        Err(VmError::NotYet(n)) => {
            let text = format!("a pawn's QueryInterface({}) reads {step}: {}", class_path(vm, iface), n.what);
            Err(NotYet::new(text, n.missing, n.record).into())
        }
        other => other,
    }
}

/// `Engine.ActorComponent`'s rule read-only (`NATIVE_PAWN_INTERFACE_GAPS.md` §2; UNVERIFIED in game).
pub fn component_read_only(
    vm: &Vm,
    asking: &mut InterfaceAsking,
    component: ObjRef,
    iface: ClassId,
) -> Result<Option<ObjRef>, VmError> {
    if asking.marks.contains(&(GUARD_COMPONENT, component)) {
        return Ok(None);
    }
    defined_interface(vm, iface)?;
    with_guard(asking, GUARD_COMPONENT, component, |asking| {
        if let Some(me) = vm.plain_interface_read_only(component, iface)? {
            return Ok(Some(me));
        }
        if is_unloaded_obj(vm, component)? {
            return Err(NotYet::not_ported(
                format!("{COMPONENT_UNIT}: the component {} is an unloaded definition handle", object_path(vm, component)),
                GAPS_RECORD,
            )
            .into());
        }
        let class = vm.space.heap.get(component)?.class;
        require_defined_class(vm, class, COMPONENT_UNIT)?;
        let declaration = owner_declaration_read_only(vm, class);
        let owner = read_component_owner(vm, component, class, declaration)?;
        let Some(owner) = owner else {
            return if class_derives_from(vm, class, AI_COMPONENT) {
                unowned_ai_component(vm, component, class, iface)
            } else {
                Ok(None)
            };
        };
        if is_unloaded_obj(vm, owner)? {
            return Err(NotYet::not_ported(
                format!(
                    "{COMPONENT_UNIT}: the Owner {} of {} is an unloaded definition handle",
                    object_path(vm, owner),
                    object_path(vm, component)
                ),
                GAPS_RECORD,
            )
            .into());
        }
        vm.query_interface_read_only(asking, owner, iface)
    })
}

/// `Pawn`'s rule read-only (steps 1 to 4, UNVERIFIED in game).
pub fn pawn_read_only(
    vm: &Vm,
    asking: &mut InterfaceAsking,
    pawn: ObjRef,
    iface: ClassId,
) -> Result<Option<ObjRef>, VmError> {
    if asking.marks.contains(&(GUARD_PAWN, pawn)) {
        return Ok(None);
    }
    defined_interface(vm, iface)?;
    with_guard(asking, GUARD_PAWN, pawn, |asking| {
        let who = "a pawn";
        if let Some(me) = vm.plain_interface_read_only(pawn, iface)? {
            return Ok(Some(me));
        }
        if let Some(controller) = field(vm, pawn, "Controller", who)? {
            if let Some(answer) = ask(vm, asking, controller, iface, who, "its Controller")? {
                return Ok(Some(answer));
            }
        } else if let Some(vehicle) = field(vm, pawn, "DrivenVehicle", who)?
            && let Some(controller) = stepped(field(vm, vehicle, "Controller", who), vm, iface, "its driven vehicle's Controller")?
            && let Some(answer) = ask(vm, asking, controller, iface, who, "its driven vehicle's Controller")?
        {
            return Ok(Some(answer));
        }
        if let Some(mesh) = field(vm, pawn, "Mesh", who)?
            && let Some(answer) = ask(vm, asking, mesh, iface, who, "its Mesh")?
        {
            return Ok(Some(answer));
        }
        Ok(None)
    })
}

/// `WillowAIPawn`'s rule read-only (`NATIVE_PAWN_INTERFACE_GAPS.md` §4.1 &
/// `NATIVE_COMBAT_MUSIC_KILL_BOOKKEEPING_AND_OPINION.md` §5.1, UNVERIFIED in game): per-class reentrancy guard on
/// `pawn`, `Pawn`'s rule first, then for exact `WillowGame.IPlayerMaster`, forwards `PlayerMaster.QueryInterface` when
/// `PlayerMaster` is non-`None`.
pub fn willow_ai_pawn_read_only(
    vm: &Vm,
    asking: &mut InterfaceAsking,
    pawn: ObjRef,
    iface: ClassId,
) -> Result<Option<ObjRef>, VmError> {
    if asking.marks.contains(&(WILLOW_AI_PAWN_GUARD, pawn)) || super::willow_ai_pawn_is_asking(pawn) {
        return Ok(None);
    }
    defined_interface(vm, iface)?;
    let Some(_guard) = super::WillowAiPawnGuard::enter(pawn) else {
        return Ok(None);
    };
    with_guard(asking, WILLOW_AI_PAWN_GUARD, pawn, |asking| {
        if let Some(answer) = pawn_read_only(vm, asking, pawn, iface)? {
            return Ok(Some(answer));
        }
        if class_path(vm, iface).eq_ignore_ascii_case(PLAYER_MASTER_INTERFACE)
            && let Some(master) = stepped(field(vm, pawn, "PlayerMaster", "a pawn"), vm, iface, "its PlayerMaster")?
        {
            return ask(vm, asking, master, iface, "a pawn", "its PlayerMaster");
        }
        Ok(None)
    })
}

/// `WillowGame.ActionSkill`'s rule read-only (`NATIVE_HOLDS_AND_FUNC_NAME_GAPS.md` §3.2, UNVERIFIED in game):
/// per-action-skill repeat guard (`GUARD_ACTION_SKILL`), plain `Object` answer (`own_answer`), then if `iface` derives
/// from `Engine.IWorldBody` or `own_answer` is none, reads `MyWillowPawn` and delegates to it when set (overriding
/// `own_answer`, none included), else returns `own_answer`.
pub fn action_skill_read_only(
    vm: &Vm,
    asking: &mut InterfaceAsking,
    skill: ObjRef,
    iface: ClassId,
) -> Result<Option<ObjRef>, VmError> {
    if asking.marks.contains(&(GUARD_ACTION_SKILL, skill)) {
        return Ok(None);
    }
    defined_interface(vm, iface)?;
    with_guard(asking, GUARD_ACTION_SKILL, skill, |asking| action_skill_read_only_body(vm, asking, skill, iface))
}

fn action_skill_read_only_body(
    vm: &Vm,
    asking: &mut InterfaceAsking,
    skill: ObjRef,
    iface: ClassId,
) -> Result<Option<ObjRef>, VmError> {
    let own_answer = vm.plain_interface_read_only(skill, iface)?;
    let is_world_body = class_derives_from(vm, iface, WORLD_BODY_INTERFACE);
    if !is_world_body && own_answer.is_some() {
        return Ok(own_answer);
    }
    let Some(pawn) = action_skill_pawn_field(vm, skill)? else {
        return Ok(own_answer);
    };
    if is_unloaded_obj(vm, pawn)? {
        let p_class = vm.space.heap.get(pawn).map(|x| class_path(vm, x.class)).unwrap_or_default();
        return Err(NotYet::not_ported(
            format!(
                "ActionSkill.QueryInterface({}) goes to its MyWillowPawn, an unloaded {p_class}",
                class_path(vm, iface)
            ),
            ACTION_SKILL_RECORD,
        )
        .into());
    }
    ask(vm, asking, pawn, iface, "an action skill", "its MyWillowPawn")
}

/// `WillowVehicle`'s rule read-only (`NATIVE_PAWN_INTERFACE_GAPS.md` §4.2, UNVERIFIED in game).
pub fn willow_vehicle_read_only(
    vm: &Vm,
    asking: &mut InterfaceAsking,
    vehicle: ObjRef,
    iface: ClassId,
) -> Result<Option<ObjRef>, VmError> {
    if asking.marks.contains(&(GUARD_WILLOW_VEHICLE, vehicle)) {
        return Ok(None);
    }
    defined_interface(vm, iface)?;
    with_guard(asking, GUARD_WILLOW_VEHICLE, vehicle, |asking| {
        let who = "a vehicle";
        let leaf = interface_name(vm, iface)?;
        if leaf.eq_ignore_ascii_case(ANIM_BEHAVIOR_LEAF) {
            if let Some(mesh) = field(vm, vehicle, "Mesh", who)?
                && let Some(answer) = ask(vm, asking, mesh, iface, who, "its Mesh")?
            {
                return Ok(Some(answer));
            }
        } else if leaf.eq_ignore_ascii_case(AI_INTERFACE_LEAF) {
            let own_controller = field(vm, vehicle, "Controller", who)?;
            let effective = match own_controller {
                Some(c) => Some(c),
                None => match field(vm, vehicle, "DrivenVehicle", who)? {
                    Some(dv) => field(vm, dv, "Controller", who)?,
                    None => None,
                },
            };
            let is_ai_controlled = match effective {
                Some(c) => !bool_field(vm, c, "bIsHumanPlayer", who)?,
                None => false,
            };
            if is_ai_controlled
                && let Some(ctrl) = own_controller
                && let Some(answer) = ask(vm, asking, ctrl, iface, who, "its Controller")?
            {
                return Ok(Some(answer));
            }
        }
        pawn_read_only(vm, asking, vehicle, iface)
    })
}

/// `WillowWeaponPawn`'s rule read-only (`NATIVE_PAWN_INTERFACE_GAPS.md` §4.3, UNVERIFIED in game).
pub fn willow_weapon_pawn_read_only(
    vm: &Vm,
    asking: &mut InterfaceAsking,
    weapon_pawn: ObjRef,
    iface: ClassId,
) -> Result<Option<ObjRef>, VmError> {
    if asking.marks.contains(&(GUARD_WILLOW_WEAPON_PAWN, weapon_pawn)) {
        return Ok(None);
    }
    defined_interface(vm, iface)?;
    with_guard(asking, GUARD_WILLOW_WEAPON_PAWN, weapon_pawn, |asking| {
        if class_path(vm, iface).eq_ignore_ascii_case(BALANCED_ACTOR_INTERFACE)
            && let Some(vehicle) = field(vm, weapon_pawn, "MyVehicle", "a weapon pawn")?
        {
            return ask(vm, asking, vehicle, iface, "a weapon pawn", "its MyVehicle");
        }
        pawn_read_only(vm, asking, weapon_pawn, iface)
    })
}

/// The classes a harness set-up resolves for the rules (`NATIVE_PAWN_INTERFACE_GAPS.md` §5.2 &
/// `NATIVE_HOLDS_AND_FUNC_NAME_GAPS.md` §3.2).
pub const SETUP_CLASSES: [&str; 16] = [
    AI_INTERFACE,
    PLAYER_MASTER_INTERFACE,
    "GearboxFramework.IRuleEngineOwner",
    CONTROLLER,
    "GearboxFramework.GearboxMind",
    WILLOW_MIND,
    ACTOR_COMPONENT,
    VEHICLE,
    BALANCED_ACTOR_INTERFACE,
    AI_COMPONENT,
    WEATHER_BEHAVIOR_INTERFACE,
    WILLOW_PLAYER_CONTROLLER,
    WILLOW_VEHICLE,
    WILLOW_WEAPON_PAWN,
    ACTION_SKILL,
    WORLD_BODY_INTERFACE,
];

/// The object fields the set-up follows from its roots to find the objects the rules can ask.
pub const SETUP_FIELDS: [&str; 11] = [
    "Controller",
    "Pawn",
    "MyWillowPawn",
    "MyWillowMind",
    "DrivenVehicle",
    "Mesh",
    "PlayerReplicationInfo",
    "Owner",
    "PlayerMaster",
    "MyVehicle",
    "Driver",
];

/// A harness set-up step, before any question (a write the caller logs, UNVERIFIED stand-in for the game having
/// these loaded): resolves [`SETUP_CLASSES`] (and their super-class interface tables), then the interface-table
/// entries of the class chain of every object reachable from `roots` through [`SETUP_FIELDS`] (loaded objects only: an
/// unloaded one is noted and not loaded, so the rule meets it as `NotPorted`). Returns one `harness input:` line per
/// class, in order.
pub fn prepare(vm: &mut Vm, roots: &[ObjRef]) -> Result<Vec<String>, VmError> {
    let mut lines = Vec::new();
    let mut classes: Vec<ClassId> = Vec::new();
    let push_chain = |vm: &Vm, class: ClassId, classes: &mut Vec<ClassId>| {
        let mut cursor = Some(class);
        while let Some(c) = cursor {
            if !classes.contains(&c) {
                classes.push(c);
            }
            cursor = vm.space.classes.layout(c).super_class();
        }
    };
    for path in SETUP_CLASSES {
        let before = vm.space.classes.by_path(path).is_some();
        let line = match vm.find_class_if_present(path)? {
            Some(c) => {
                push_chain(vm, c, &mut classes);
                if before {
                    "in the class table already, nothing loaded"
                } else {
                    "loaded at set-up (a write; UNVERIFIED stand-in for the game having it loaded)"
                }
            }
            None => "not in the packages, nothing loaded",
        };
        lines.push(format!("harness input: interface set-up class {path}: {line}"));
    }
    let mut seen: Vec<ObjRef> = Vec::new();
    let mut queue: Vec<ObjRef> = roots.to_vec();
    while let Some(o) = queue.pop() {
        if seen.contains(&o) {
            continue;
        }
        seen.push(o);
        if is_unloaded_obj(vm, o)? {
            let class = vm.space.heap.get(o)?.class;
            lines.push(format!(
                "harness input: interface set-up: an unloaded {} is left unloaded (the rule refuses it NotPorted)",
                class_path(vm, class)
            ));
            continue;
        }
        let class = vm.space.heap.get(o)?.class;
        push_chain(vm, class, &mut classes);
        for name in SETUP_FIELDS {
            if let Some(p) = vm.space.prop(class, name)
                && let Value::Object(Some(x)) | Value::Interface(Some(x)) = vm.space.read(o, PropAddr::scalar(p))?
            {
                queue.push(*x);
            }
        }
    }
    for c in classes {
        let resolved = vm.resolve_interface_tables(c);
        if resolved > 0 {
            lines.push(format!(
                "harness input: interface tables of {}: {resolved} entries resolved at set-up (a load; UNVERIFIED stand-in for the game having them resolved)",
                class_path(vm, c)
            ));
        }
    }
    // The store's own lines for these loads follow the harness lines (review r1 of #602, item 6).
    lines.extend(vm.defs.take_log());
    Ok(lines)
}

#[cfg(test)]
#[path = "read_only_tests.rs"]
mod tests;
