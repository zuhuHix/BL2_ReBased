//! Owner: lane IMPL-PAWN-AI-INTERFACE (decision 2026-11-19-62), completed by lane IMPL-PAWN-INTERFACE-GAPS
//! (decision 2026-12-05-59). How pawns, controllers, and actor components answer `Object.QueryInterface` in
//! `ParityMode::Off`. AI-assisted (Antigravity).
//!
//! **Clean room.** Implemented from `docs/verification/NATIVE_PAWN_INTERFACE_GAPS.md` (decision `2026-12-05-57`),
//! `docs/verification/NATIVE_PAWN_AI_INTERFACE.md`, `docs/verification/NATIVE_GEARBOXMIND_QUERYINTERFACE.md`, and
//! `docs/verification/NATIVE_WILLOWAICOMPONENT_QUERYINTERFACE.md` alone; this lane did not read the executable.
//! **Every behavioral rule here is UNVERIFIED in the running game.**
//!
//! All behavioral/residency `NotRead` stops in this module and [`read_only`] are closed (direct or inherited skipped
//! decode properties via `DefStore::is_skipped_or_inherited` and undefined receiver/target class stubs refuse
//! write-free with `NotYet { NotRead }`): every native `QueryInterface` implementation across
//! `Engine.ActorComponent` (160 classes), `Engine.Controller` (12 classes), `Engine.Pawn` (21 classes), and
//! `WillowGame.ActionSkill` (7 classes) is implemented in `ParityMode::Off`:
//! - **`Engine.ActorComponent`** ([`component_answer`] / [`read_only::component_read_only`]): single rule inherited by
//!   every component subclass — plain `Object` answer, then `Owner` delegation (`Owner` declared as scalar `Actor`
//!   reference; unloaded component or `Owner` is `NotPorted`). For any subclass of `GearboxFramework.AIComponent`,
//!   absent `Owner` with `bAttached == false` keeps the Hub's unattached-component guard as `NotPorted` (component
//!   attachment on map-placed AI components is unported); `bAttached == true` returns none. Non-`AIComponent`
//!   subclasses never read `bAttached`.
//! - **`Engine.Controller`**, **`WillowGame.WillowMind`**, and **`WillowGame.WillowPlayerController`** ([`read_only`]):
//!   registered as read-only rules so both ordinary and read-only dispatch run the same strictly read-only code.
//!   `WillowMind` and `WillowPlayerController` (and descendants) read `MyWillowPawn`; all other controllers read `Pawn`.
//!   `WillowPlayerController` adds an exact `WillowGame.IWeatherBehavior` fallback via `Controller.Pawn` (or
//!   `Vehicle.Driver` when `Controller.Pawn` is an `Engine.Vehicle`).
//! - **`Engine.Pawn`** ([`pawn_answer`] / [`read_only::pawn_read_only`]): plain `Object` answer, then `Controller` (or
//!   `DrivenVehicle.Controller` only when `Controller` is absent), then `Mesh`, else none.
//! - **`WillowGame.WillowAIPawn`** ([`willow_ai_pawn_answer`] / [`read_only::willow_ai_pawn_read_only`], inherited by
//!   `WillowAICranePawn` and `DeployableTurretActor`): per-class reentrancy guard on `this` across any interface
//!   (`NATIVE_COMBAT_MUSIC_KILL_BOOKKEEPING_AND_OPINION.md` §5.1), `Pawn`'s rule, then for exact
//!   `WillowGame.IPlayerMaster`, delegates to `PlayerMaster` when set.
//! - **`WillowGame.WillowVehicle`** ([`willow_vehicle_answer`] / [`read_only::willow_vehicle_read_only`], inherited by
//!   all 5 vehicle subclasses): for leaf name `IAnimBehavior` tries `Mesh` first (falling through to `Pawn`'s rule if
//!   absent or declining); else for leaf name `IAIInterface` when `IsAIControlled` (`!bIsHumanPlayer` on effective
//!   controller) and `Controller` is set tries `Controller` first (falling through if declining); then runs `Pawn`'s
//!   rule.
//! - **`WillowGame.WillowWeaponPawn`** ([`willow_weapon_pawn_answer`] / [`read_only::willow_weapon_pawn_read_only`]):
//!   for exact `Engine.IBalancedActor`, delegates directly to `MyVehicle` when set (returning its answer, none included,
//!   without falling through to `Pawn`'s rule); otherwise runs `Pawn`'s rule.
//! - **`WillowGame.ActionSkill`** ([`action_skill_answer`] / [`read_only::action_skill_read_only`],
//!   `NATIVE_HOLDS_AND_FUNC_NAME_GAPS.md` §3.2, inherited by all 7 `ActionSkill` classes): plain `Object` answer, then
//!   if `iface` derives from `Engine.IWorldBody` or the own answer is none, delegates to `MyWillowPawn` when set
//!   (overriding own answer, none included).
//!
//! **Reference** (R3) registers none of this: `crate::hit::ai_interface_for` keeps the C++ stand-in there.

use std::cell::RefCell;
use std::rc::Rc;

use ow_core::{NotYet, ParityMode};
use ow_object::ids::{ClassId, ObjRef, PropAddr, PropId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{InterfaceRuleFn, ReadOnlyInterfaceRuleFn, Vm};
use ow_vm::error::VmError;

/// The original pawn-interface analyst note.
pub const RECORD: &str = "docs/verification/NATIVE_PAWN_AI_INTERFACE.md";
/// The gaps-closure analyst note (`PR #930`, decision `2026-12-05-57`).
pub const GAPS_RECORD: &str = "docs/verification/NATIVE_PAWN_INTERFACE_GAPS.md";
/// The record of the AI components' unattached-owner guard.
pub const AI_COMPONENT_RECORD: &str = "docs/verification/NATIVE_WILLOWAICOMPONENT_QUERYINTERFACE.md";
/// The analyst note for `ActionSkill.QueryInterface` (`PR #932`, decision `2026-12-05-60`).
pub const ACTION_SKILL_RECORD: &str = "docs/verification/NATIVE_HOLDS_AND_FUNC_NAME_GAPS.md";

/// The classes whose answers are registered.
pub const PAWN: &str = "Engine.Pawn";
pub const VEHICLE: &str = "Engine.Vehicle";
pub const ACTOR_COMPONENT: &str = "Engine.ActorComponent";
pub const SKELETAL_MESH_COMPONENT: &str = "Engine.SkeletalMeshComponent";
pub const AI_COMPONENT: &str = "GearboxFramework.AIComponent";
pub const WILLOW_AI_COMPONENT: &str = "WillowGame.WillowAIComponent";
pub const WILLOW_AI_PAWN: &str = "WillowGame.WillowAIPawn";
pub const WILLOW_VEHICLE: &str = "WillowGame.WillowVehicle";
pub const WILLOW_WEAPON_PAWN: &str = "WillowGame.WillowWeaponPawn";
pub const WILLOW_PLAYER_CONTROLLER: &str = "WillowGame.WillowPlayerController";
pub const ACTION_SKILL: &str = "WillowGame.ActionSkill";

/// Interfaces matched by exact class path or leaf name across the rules.
pub const AI_INTERFACE: &str = "GearboxFramework.IAIInterface";
pub const PLAYER_MASTER_INTERFACE: &str = "WillowGame.IPlayerMaster";
pub const WEATHER_BEHAVIOR_INTERFACE: &str = "WillowGame.IWeatherBehavior";
pub const BALANCED_ACTOR_INTERFACE: &str = "Engine.IBalancedActor";
pub const WORLD_BODY_INTERFACE: &str = "Engine.IWorldBody";
pub const ANIM_BEHAVIOR_LEAF: &str = "IAnimBehavior";
pub const AI_INTERFACE_LEAF: &str = "IAIInterface";

/// The unit the component rule's errors and refusals name.
pub const COMPONENT_UNIT: &str = "ActorComponent.QueryInterface";

/// Registers the `ParityMode::Off` `QueryInterface` rules for `Pawn`, `WillowAIPawn`, `WillowVehicle`,
/// `WillowWeaponPawn`, `ActorComponent`, `ActionSkill` (each with both ordinary and read-only forms), and `Controller`,
/// `WillowMind`, `WillowPlayerController` (registered as read-only rules so both ordinary and read-only dispatch run
/// the same strictly read-only body). Nothing is registered under `ParityMode::Reference`.
///
/// A class that already has an answer keeps it (and its read-only form). A class lookup that fails for another reason
/// than the class being absent is returned as the error, so a class that is present but fails to load never quietly
/// takes a parent's rule (review r1 of #456, item 4).
pub fn register(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    let rules: [(&str, InterfaceRuleFn, ReadOnlyInterfaceRuleFn); 6] = [
        (PAWN, Rc::new(pawn_answer), Rc::new(read_only::pawn_read_only)),
        (WILLOW_AI_PAWN, Rc::new(willow_ai_pawn_answer), Rc::new(read_only::willow_ai_pawn_read_only)),
        (WILLOW_VEHICLE, Rc::new(willow_vehicle_answer), Rc::new(read_only::willow_vehicle_read_only)),
        (WILLOW_WEAPON_PAWN, Rc::new(willow_weapon_pawn_answer), Rc::new(read_only::willow_weapon_pawn_read_only)),
        (ACTOR_COMPONENT, Rc::new(component_answer), Rc::new(read_only::component_read_only)),
        (ACTION_SKILL, Rc::new(action_skill_answer), Rc::new(read_only::action_skill_read_only)),
    ];
    for (path, rule, form) in rules {
        let Some(class) = vm.find_class_if_present(path)? else {
            continue;
        };
        if !vm.has_interface_rule(class) {
            vm.register_interface_rule(class, rule)?;
            vm.register_read_only_form(class, form)?;
        }
    }
    let mut controllers: Vec<(&str, ReadOnlyInterfaceRuleFn)> =
        read_only::CONTROLLER_RULES.iter().map(|&(path, pawn)| (path, read_only::controller_rule(pawn))).collect();
    controllers.push((WILLOW_PLAYER_CONTROLLER, read_only::willow_player_controller_rule()));
    for (path, rule) in controllers {
        let Some(class) = vm.find_class_if_present(path)? else {
            continue;
        };
        if !vm.has_interface_rule(class) && !vm.has_read_only_interface_rule(class) {
            vm.register_read_only_interface_rule(class, rule)?;
        }
    }
    Ok(())
}

/// Whether `o` is an unloaded definition handle, a failed load, or a short-slot stand-in.
pub(crate) fn is_unloaded_obj(vm: &Vm, o: ObjRef) -> Result<bool, VmError> {
    let x = vm.space.heap.get(o)?;
    let short = vm
        .space
        .classes
        .get_layout(x.class)
        .is_some_and(|l| x.slots.len() < l.slot_count() as usize);
    Ok(vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || short)
}

/// Whether `class` derives from `base_path` (checked purely from already-loaded class layouts; load-free).
pub(crate) fn class_derives_from(vm: &Vm, class: ClassId, base_path: &str) -> bool {
    if let Some(base) = vm.space.classes.by_path(base_path)
        && vm.space.classes.is_child_of(class, base)
    {
        return true;
    }
    let mut cursor = Some(class);
    let mut steps = 0usize;
    while let Some(c) = cursor {
        if steps >= 256 {
            break;
        }
        steps += 1;
        let Some(layout) = vm.space.classes.get_layout(c) else {
            break;
        };
        if layout.path().as_str().eq_ignore_ascii_case(base_path) {
            return true;
        }
        cursor = layout.super_class();
    }
    false
}

/// Whether `iface` is exactly the class at `path` (case-insensitive, load-free).
fn is_interface(vm: &Vm, iface: ClassId, path: &str) -> bool {
    class_path(vm, iface).eq_ignore_ascii_case(path)
}

/// The class path of `class`.
fn class_path(vm: &Vm, class: ClassId) -> String {
    vm.space
        .classes
        .get_layout(class)
        .map_or_else(|| format!("{class:?}"), |l| l.path().to_string())
}

/// The leaf name of `class` (the segment after the last `.`, or the full path).
pub(crate) fn class_leaf(vm: &Vm, class: ClassId) -> String {
    let path = class_path(vm, class);
    path.rsplit_once('.').map_or(path.clone(), |(_, leaf)| leaf.to_string())
}

/// Refuses write-free with `NotYet { NotRead }` when `class` is an undefined stub layout.
pub(crate) fn require_defined_class(vm: &Vm, class: ClassId, unit: &str) -> Result<(), VmError> {
    if !vm.space.classes.get_layout(class).is_some_and(|l| l.is_defined()) {
        return Err(
            NotYet::not_read(format!("{unit}: {} has an undefined class layout", class_path(vm, class)), GAPS_RECORD)
                .into(),
        );
    }
    Ok(())
}

/// Refuses write-free with `NotYet { NotRead }` when property `prop` on `o` was skipped during package decode
/// (directly or via archetype/CDO inheritance).
pub(crate) fn check_skipped(vm: &Vm, o: ObjRef, prop: PropId, name: &str, unit: &str) -> Result<(), VmError> {
    if vm.defs.is_skipped_or_inherited(&vm.space, o, prop) {
        let class = vm.space.heap.get(o).map(|x| class_path(vm, x.class)).unwrap_or_default();
        return Err(NotYet::not_read(format!("{unit}: {class}.{name} was skipped during decode"), GAPS_RECORD).into());
    }
    Ok(())
}

/// Scalar object property `name` of `o`, which its class must declare as an object or interface reference (a
/// `VmError::Script` otherwise). Loads nothing: an unloaded handle is `NotYet { NotPorted }`.
fn field(vm: &Vm, o: ObjRef, name: &str) -> Result<Option<ObjRef>, VmError> {
    const UNIT: &str = "the pawn QueryInterface rule";
    if is_unloaded_obj(vm, o)? {
        return Err(NotYet::not_ported(
            format!("{UNIT}: reading {name} of {}, an unloaded definition handle", object_path(vm, o)),
            GAPS_RECORD,
        )
        .into());
    }
    let class = vm.space.heap.get(o)?.class;
    require_defined_class(vm, class, UNIT)?;
    let Some(p) = vm.space.prop(class, name) else {
        return Err(crate::hit::access::error(format!(
            "{UNIT}: {} has no property {name}",
            crate::hit::access::class_name(vm, o)
        )));
    };
    let Some(decl) = vm.space.classes.decl(p) else {
        return Err(crate::hit::access::error(format!(
            "{UNIT}: {}.{name} has no declaration",
            crate::hit::access::class_name(vm, o)
        )));
    };
    if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Object { .. } | PropKind::Interface { .. }) {
        return Err(crate::hit::access::error(format!(
            "{UNIT}: {}.{name} is not declared as a scalar object reference",
            crate::hit::access::class_name(vm, o)
        )));
    }
    check_skipped(vm, o, p, name, UNIT)?;
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Object(x) | Value::Interface(x) => Ok(*x),
        Value::None => Ok(None),
        other => Err(crate::hit::access::error(format!(
            "{UNIT}: {}.{name} holds {}, not an object",
            crate::hit::access::class_name(vm, o),
            other.kind_name()
        ))),
    }
}

/// Scalar boolean property `name` of `o` (load-free: unloaded `o` is `NotYet { NotPorted }`; undeclared or non-bool
/// is `VmError::Script`).
fn bool_field(vm: &Vm, o: ObjRef, name: &str) -> Result<bool, VmError> {
    const UNIT: &str = "the pawn QueryInterface rule";
    if is_unloaded_obj(vm, o)? {
        return Err(NotYet::not_ported(
            format!("{UNIT}: reading {name} of {}, an unloaded definition handle", object_path(vm, o)),
            GAPS_RECORD,
        )
        .into());
    }
    let class = vm.space.heap.get(o)?.class;
    require_defined_class(vm, class, UNIT)?;
    let Some(p) = vm.space.prop(class, name) else {
        return Err(crate::hit::access::error(format!(
            "{UNIT}: {} has no property {name}",
            crate::hit::access::class_name(vm, o)
        )));
    };
    let Some(decl) = vm.space.classes.decl(p) else {
        return Err(crate::hit::access::error(format!(
            "{UNIT}: {}.{name} has no declaration",
            crate::hit::access::class_name(vm, o)
        )));
    };
    if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Bool) {
        return Err(crate::hit::access::error(format!(
            "{UNIT}: {}.{name} is not declared as a scalar bool",
            crate::hit::access::class_name(vm, o)
        )));
    }
    check_skipped(vm, o, p, name, UNIT)?;
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Bool(b) => Ok(*b),
        other => Err(crate::hit::access::error(format!(
            "{UNIT}: {}.{name} holds {}, not a bool",
            crate::hit::access::class_name(vm, o),
            other.kind_name()
        ))),
    }
}

/// Delegates `QueryInterface(iface)` to `o` on the ordinary path; checks residency first so an unloaded target never
/// triggers a lazy load (`NotYet { NotPorted }`). A `NotYet` from `o` is prefixed with the step.
fn ask(vm: &mut Vm, o: ObjRef, iface: ClassId, step: &str) -> Result<Option<ObjRef>, VmError> {
    if is_unloaded_obj(vm, o)? {
        let class = class_path(vm, vm.space.heap.get(o)?.class);
        return Err(NotYet::not_ported(
            format!(
                "a pawn's QueryInterface({}) goes to {step}, an unloaded {class} ({})",
                class_path(vm, iface),
                object_path(vm, o)
            ),
            GAPS_RECORD,
        )
        .into());
    }
    match vm.query_interface(o, iface) {
        Err(VmError::NotYet(n)) => {
            let class = class_path(vm, vm.space.heap.get(o)?.class);
            let text = format!(
                "a pawn's QueryInterface({}) goes to {step}, a {class}: {}",
                class_path(vm, iface),
                n.what
            );
            Err(NotYet::new(text, n.missing, n.record).into())
        }
        other => other,
    }
}

/// `Pawn`'s answer (steps 1 to 4, UNVERIFIED in game):
/// 1. own class (`plain_interface`);
/// 2. `Controller` when set (else `DrivenVehicle.Controller` when both are set);
/// 3. `Mesh` when set;
/// 4. otherwise none.
pub fn pawn_answer(vm: &mut Vm, pawn: ObjRef, iface: ClassId) -> Result<Option<ObjRef>, VmError> {
    if let Some(me) = vm.plain_interface(pawn, iface)? {
        return Ok(Some(me));
    }
    if let Some(controller) = field(vm, pawn, "Controller")? {
        if let Some(answer) = ask(vm, controller, iface, "its Controller")? {
            return Ok(Some(answer));
        }
    } else if let Some(vehicle) = field(vm, pawn, "DrivenVehicle")?
        && let Some(controller) = field(vm, vehicle, "Controller")?
        && let Some(answer) = ask(vm, controller, iface, "its driven vehicle's Controller")?
    {
        return Ok(Some(answer));
    }
    if let Some(mesh) = field(vm, pawn, "Mesh")?
        && let Some(answer) = ask(vm, mesh, iface, "its Mesh")?
    {
        return Ok(Some(answer));
    }
    Ok(None)
}

thread_local! {
    /// Per-class reentrancy stack for `WillowAIPawn.QueryInterface` (breaks cycles on `this` across any interface,
    /// matching `NATIVE_COMBAT_MUSIC_KILL_BOOKKEEPING_AND_OPINION.md` section 5.1; UNVERIFIED).
    static WILLOW_AI_PAWN_ASKING: RefCell<Vec<ObjRef>> = const { RefCell::new(Vec::new()) };
}

pub(crate) fn willow_ai_pawn_is_asking(pawn: ObjRef) -> bool {
    WILLOW_AI_PAWN_ASKING.with(|stack| stack.borrow().contains(&pawn))
}

pub(crate) struct WillowAiPawnGuard(ObjRef);

impl WillowAiPawnGuard {
    pub(crate) fn enter(pawn: ObjRef) -> Option<Self> {
        WILLOW_AI_PAWN_ASKING.with(|stack| {
            let mut s = stack.borrow_mut();
            if s.contains(&pawn) {
                return None;
            }
            s.push(pawn);
            Some(Self(pawn))
        })
    }
}

impl Drop for WillowAiPawnGuard {
    fn drop(&mut self) {
        WILLOW_AI_PAWN_ASKING.with(|stack| {
            let mut s = stack.borrow_mut();
            if let Some(pos) = s.iter().rposition(|&o| o == self.0) {
                s.remove(pos);
            }
        });
    }
}

/// `WillowAIPawn`'s answer (`NATIVE_PAWN_INTERFACE_GAPS.md` §4.1 & `NATIVE_COMBAT_MUSIC_KILL_BOOKKEEPING_AND_OPINION.md`
/// §5.1, UNVERIFIED in game; inherited by `WillowAICranePawn` and `DeployableTurretActor`): per-class reentrancy guard
/// on `pawn`, `Pawn`'s rule first, then only when that declines and `iface` is exact `WillowGame.IPlayerMaster`,
/// delegates to `PlayerMaster` when set.
pub fn willow_ai_pawn_answer(vm: &mut Vm, pawn: ObjRef, iface: ClassId) -> Result<Option<ObjRef>, VmError> {
    let Some(_guard) = WillowAiPawnGuard::enter(pawn) else {
        return Ok(None);
    };
    if let Some(answer) = pawn_answer(vm, pawn, iface)? {
        return Ok(Some(answer));
    }
    if is_interface(vm, iface, PLAYER_MASTER_INTERFACE)
        && let Some(master) = field(vm, pawn, "PlayerMaster")?
    {
        return ask(vm, master, iface, "its PlayerMaster");
    }
    Ok(None)
}

/// Reads scalar object field `MyWillowPawn` on `skill` (load-free: unloaded `skill` is `NotYet { NotPorted }`,
/// undeclared or non-object `MyWillowPawn` is `VmError::Script`).
pub(crate) fn action_skill_pawn_field(vm: &Vm, skill: ObjRef) -> Result<Option<ObjRef>, VmError> {
    const UNIT: &str = "ActionSkill.QueryInterface";
    if is_unloaded_obj(vm, skill)? {
        return Err(NotYet::not_ported(
            format!("{UNIT}: reading MyWillowPawn of {}, an unloaded definition handle", object_path(vm, skill)),
            ACTION_SKILL_RECORD,
        )
        .into());
    }
    let class = vm.space.heap.get(skill)?.class;
    require_defined_class(vm, class, UNIT)?;
    let Some(p) = vm.space.prop(class, "MyWillowPawn") else {
        return Err(crate::hit::access::error(format!(
            "{UNIT}: {} has no property MyWillowPawn",
            crate::hit::access::class_name(vm, skill)
        )));
    };
    let Some(decl) = vm.space.classes.decl(p) else {
        return Err(crate::hit::access::error(format!(
            "{UNIT}: {}.MyWillowPawn has no declaration",
            crate::hit::access::class_name(vm, skill)
        )));
    };
    if decl.array_dim != 1
        || !matches!(
            decl.kind,
            ow_object::layout::PropKind::Object { .. } | ow_object::layout::PropKind::Interface { .. }
        )
    {
        return Err(crate::hit::access::error(format!(
            "{UNIT}: {}.MyWillowPawn is not declared as a scalar object reference",
            crate::hit::access::class_name(vm, skill)
        )));
    }
    if vm.parity == ParityMode::Off && vm.defs.is_skipped_or_inherited(&vm.space, skill, p) {
        return Err(NotYet::not_read(
            format!("{UNIT}: {}.MyWillowPawn was skipped when decoded", crate::hit::access::class_name(vm, skill)),
            ACTION_SKILL_RECORD,
        )
        .into());
    }
    match vm.space.read(skill, ow_object::ids::PropAddr::scalar(p))? {
        Value::Object(x) | Value::Interface(x) => Ok(*x),
        Value::None => Ok(None),
        other => Err(crate::hit::access::error(format!(
            "{UNIT}: {}.MyWillowPawn holds {}, not an object",
            crate::hit::access::class_name(vm, skill),
            other.kind_name()
        ))),
    }
}

/// `WillowGame.ActionSkill`'s answer (`NATIVE_HOLDS_AND_FUNC_NAME_GAPS.md` §3.2, UNVERIFIED in game; shared by all 7
/// `ActionSkill` classes):
/// 1. plain `Object` answer (`own_answer`);
/// 2. if `iface` is or derives from `Engine.IWorldBody`, OR `own_answer` is none: reads `MyWillowPawn` (unloaded is
///    `NotPorted`, missing/mistyped is `VmError::Script`); when set, checks residency (`NotPorted` if unloaded) and
///    delegates to `MyWillowPawn` (returning its answer, none included, overriding `own_answer`); when absent, returns
///    `own_answer`;
/// 3. otherwise returns `own_answer` without reading `MyWillowPawn`.
pub fn action_skill_answer(vm: &mut Vm, skill: ObjRef, iface: ClassId) -> Result<Option<ObjRef>, VmError> {
    let own_answer = vm.plain_interface(skill, iface)?;
    let is_world_body = class_derives_from(vm, iface, WORLD_BODY_INTERFACE);
    if !is_world_body && own_answer.is_some() {
        return Ok(own_answer);
    }
    let Some(pawn) = action_skill_pawn_field(vm, skill)? else {
        return Ok(own_answer);
    };
    if is_unloaded_obj(vm, pawn)? {
        let p_class = class_path(vm, vm.space.heap.get(pawn)?.class);
        return Err(NotYet::not_ported(
            format!(
                "ActionSkill.QueryInterface({}) goes to its MyWillowPawn, an unloaded {p_class} ({})",
                class_path(vm, iface),
                object_path(vm, pawn)
            ),
            ACTION_SKILL_RECORD,
        )
        .into());
    }
    match vm.query_interface(pawn, iface) {
        Err(VmError::NotYet(n)) => {
            let p_class = class_path(vm, vm.space.heap.get(pawn)?.class);
            let text = format!(
                "ActionSkill.QueryInterface({}) goes to its MyWillowPawn, a {p_class}: {}",
                class_path(vm, iface),
                n.what
            );
            Err(NotYet::new(text, n.missing, n.record).into())
        }
        other => other,
    }
}

/// `WillowVehicle`'s answer (`NATIVE_PAWN_INTERFACE_GAPS.md` §4.2, UNVERIFIED in game; inherited by all 5 subclasses):
/// 1. for leaf name `IAnimBehavior`, tries `Mesh` first (falling through to `Pawn`'s rule if absent or declining);
/// 2. else for leaf name `IAIInterface`, evaluates `IsAIControlled` (`!bIsHumanPlayer` on effective controller: own
///    `Controller`, else `DrivenVehicle.Controller`); when true and own `Controller` is set, tries `Controller` first
///    (falling through if declining);
/// 3. runs `Pawn`'s rule.
pub fn willow_vehicle_answer(vm: &mut Vm, vehicle: ObjRef, iface: ClassId) -> Result<Option<ObjRef>, VmError> {
    let leaf = class_leaf(vm, iface);
    if leaf.eq_ignore_ascii_case(ANIM_BEHAVIOR_LEAF) {
        if let Some(mesh) = field(vm, vehicle, "Mesh")?
            && let Some(answer) = ask(vm, mesh, iface, "its Mesh")?
        {
            return Ok(Some(answer));
        }
    } else if leaf.eq_ignore_ascii_case(AI_INTERFACE_LEAF) {
        let own_controller = field(vm, vehicle, "Controller")?;
        let effective = match own_controller {
            Some(c) => Some(c),
            None => match field(vm, vehicle, "DrivenVehicle")? {
                Some(dv) => field(vm, dv, "Controller")?,
                None => None,
            },
        };
        let is_ai_controlled = match effective {
            Some(c) => !bool_field(vm, c, "bIsHumanPlayer")?,
            None => false,
        };
        if is_ai_controlled
            && let Some(ctrl) = own_controller
            && let Some(answer) = ask(vm, ctrl, iface, "its Controller")?
        {
            return Ok(Some(answer));
        }
    }
    pawn_answer(vm, vehicle, iface)
}

/// `WillowWeaponPawn`'s answer (`NATIVE_PAWN_INTERFACE_GAPS.md` §4.3, UNVERIFIED in game):
/// for exact `Engine.IBalancedActor`, when `MyVehicle` is set, delegates directly to `MyVehicle` and returns its
/// answer (none included, without falling through to `Pawn`'s rule); otherwise runs `Pawn`'s rule.
pub fn willow_weapon_pawn_answer(vm: &mut Vm, weapon_pawn: ObjRef, iface: ClassId) -> Result<Option<ObjRef>, VmError> {
    if is_interface(vm, iface, BALANCED_ACTOR_INTERFACE)
        && let Some(vehicle) = field(vm, weapon_pawn, "MyVehicle")?
    {
        return ask(vm, vehicle, iface, "its MyVehicle");
    }
    pawn_answer(vm, weapon_pawn, iface)
}

/// How a component class declares `Owner`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnerDeclaration {
    /// A scalar object reference to `Engine.Actor` or a subclass.
    Actor(PropId),
    /// Not declared.
    Missing,
    /// Declared with another type or non-scalar array dimension.
    Mistyped,
}

/// `class`'s `Owner` declaration (ordinary path: checks loaded class layouts first with zero loads, then falls back
/// to package class metadata when the target class is reserved/undefined so an uninstantiated or unsupported-layout
/// `Actor` subclass is still judged cleanly).
pub fn owner_declaration(vm: &mut Vm, class: ClassId) -> Result<OwnerDeclaration, VmError> {
    let Some(prop) = vm.space.prop(class, "Owner") else {
        return Ok(OwnerDeclaration::Missing);
    };
    let target = match vm.space.classes.decl(prop) {
        Some(d) if d.array_dim == 1 => match d.kind {
            PropKind::Object { class: target } => target,
            _ => return Ok(OwnerDeclaration::Mistyped),
        },
        _ => return Ok(OwnerDeclaration::Mistyped),
    };
    if class_derives_from(vm, target, "Engine.Actor") {
        return Ok(OwnerDeclaration::Actor(prop));
    }
    let path = class_path(vm, target);
    let derives = {
        let (code, store) = vm.defs.code_mut();
        match (code.find_class(store, &path), code.find_class(store, "Engine.Actor")) {
            (Ok(t), Ok(a)) => code.super_chain(t).any(|k| k == a),
            _ => false,
        }
    };
    Ok(if derives {
        OwnerDeclaration::Actor(prop)
    } else {
        OwnerDeclaration::Mistyped
    })
}

/// `class`'s `Owner` declaration strictly read-only from already-loaded class layouts (plus already-indexed package
/// metadata in `vm.defs.code()`, zero loads).
pub(crate) fn owner_declaration_read_only(vm: &Vm, class: ClassId) -> OwnerDeclaration {
    let Some(prop) = vm.space.prop(class, "Owner") else {
        return OwnerDeclaration::Missing;
    };
    let target = match vm.space.classes.decl(prop) {
        Some(d) if d.array_dim == 1 => match d.kind {
            PropKind::Object { class: target } => target,
            _ => return OwnerDeclaration::Mistyped,
        },
        _ => return OwnerDeclaration::Mistyped,
    };
    if class_derives_from(vm, target, "Engine.Actor") {
        return OwnerDeclaration::Actor(prop);
    }
    let code = vm.defs.code();
    let path = class_path(vm, target);
    let target_key = code
        .key_of(target)
        .or_else(|| code.classes().find(|(_, info)| info.path.eq_ignore_ascii_case(&path)).map(|(k, _)| k));
    let actor_key = vm
        .space
        .classes
        .by_path("Engine.Actor")
        .and_then(|a| code.key_of(a))
        .or_else(|| code.classes().find(|(_, info)| info.path.eq_ignore_ascii_case("Engine.Actor")).map(|(k, _)| k));
    let derives = target_key.zip(actor_key).is_some_and(|(t, a)| code.super_chain(t).any(|k| k == a));
    if derives {
        OwnerDeclaration::Actor(prop)
    } else {
        OwnerDeclaration::Mistyped
    }
}

/// `class`'s `bAttached`, when declared as a scalar bool (load-free).
pub(crate) fn attached_declaration(vm: &Vm, class: ClassId) -> Option<PropId> {
    let prop = vm.space.prop(class, "bAttached")?;
    vm.space
        .classes
        .decl(prop)
        .filter(|d| d.array_dim == 1 && matches!(d.kind, PropKind::Bool))
        .map(|_| prop)
}

/// `Engine.ActorComponent`'s answer (`NATIVE_PAWN_INTERFACE_GAPS.md` §2, UNVERIFIED in game; shared by all 160
/// subclasses of `Engine.ActorComponent`):
/// 1. plain `Object` answer: an object, `NotYet`, or error passes through; only a successful none continues;
/// 2. residency check on `component` (`NotYet { NotPorted }` if unloaded);
/// 3. `Owner` schema validation on `component`'s actual class (must be scalar object reference to `Engine.Actor` or
///    subclass, else `VmError::Script`);
/// 4. if `Owner` is `None`: for any `GearboxFramework.AIComponent` subclass, checks `bAttached` (false -> `NotPorted`
///    Hub guard; true -> `Ok(None)`; undeclared/non-bool -> `VmError::Script`); for all other components, `Ok(None)`
///    without reading `bAttached`;
/// 5. if `Owner` is set: checks `Owner` residency (`NotPorted` if unloaded), then delegates to `Owner` via
///    [`Vm::query_interface`].
///
/// Writes nothing and loads nothing.
pub fn component_answer(vm: &mut Vm, component: ObjRef, iface: ClassId) -> Result<Option<ObjRef>, VmError> {
    // Plain answer first: an object, NotYet, or error passes through unchanged; only a successful None continues.
    if let Some(me) = vm.plain_interface(component, iface)? {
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
    let declaration = owner_declaration(vm, class)?;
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
    vm.query_interface(owner, iface)
}

/// Validates and reads `Owner` on `component` from a resolved [`OwnerDeclaration`].
pub(crate) fn read_component_owner(
    vm: &Vm,
    component: ObjRef,
    class: ClassId,
    declaration: OwnerDeclaration,
) -> Result<Option<ObjRef>, VmError> {
    let script = |message: String| VmError::Script { function: COMPONENT_UNIT.to_string(), message };
    let prop = match declaration {
        OwnerDeclaration::Actor(prop) => prop,
        OwnerDeclaration::Missing => {
            return Err(script(format!("{COMPONENT_UNIT}: {} declares no Owner", class_path(vm, class))));
        }
        OwnerDeclaration::Mistyped => {
            return Err(script(format!(
                "{COMPONENT_UNIT}: {}.Owner is not an object reference to Engine.Actor",
                class_path(vm, class)
            )));
        }
    };
    check_skipped(vm, component, prop, "Owner", COMPONENT_UNIT)?;
    match vm.space.read(component, PropAddr::scalar(prop))? {
        Value::Object(o) => Ok(*o),
        Value::None => Ok(None),
        _ => Err(script(format!(
            "{COMPONENT_UNIT}: {}.Owner is not an object reference to Engine.Actor",
            class_path(vm, class)
        ))),
    }
}

/// `Owner` None on an `AIComponent` subclass (`NATIVE_PAWN_INTERFACE_GAPS.md` §2.2): none when `bAttached == true`;
/// `NotYet { NotPorted }` when `bAttached == false` (the Hub's unattached-component guard); `VmError::Script` when
/// `bAttached` is undeclared or not a scalar bool. Reads only.
pub(crate) fn unowned_ai_component(
    vm: &Vm,
    component: ObjRef,
    class: ClassId,
    iface: ClassId,
) -> Result<Option<ObjRef>, VmError> {
    let path = class_path(vm, class);
    let script = |message: String| VmError::Script { function: COMPONENT_UNIT.to_string(), message };
    let Some(p) = attached_declaration(vm, class) else {
        return Err(script(format!("{COMPONENT_UNIT}: {path}.bAttached is not declared as a bool")));
    };
    check_skipped(vm, component, p, "bAttached", COMPONENT_UNIT)?;
    match vm.space.read(component, PropAddr::scalar(p))? {
        Value::Bool(true) => Ok(None),
        Value::Bool(false) => Err(NotYet::not_ported(
            format!(
                "the component {} has no Owner and is not attached: the attach step that sets Owner is not ported \
                 (asked for {})",
                object_path(vm, component),
                class_path(vm, iface)
            ),
            AI_COMPONENT_RECORD,
        )
        .into()),
        other => Err(script(format!("{COMPONENT_UNIT}: {path}.bAttached holds {}, not a bool", other.kind_name()))),
    }
}

/// `o`'s full path name for a refusal's text, best effort (review r1 of #524, item 4).
pub(crate) fn object_path(vm: &Vm, o: ObjRef) -> String {
    match ow_vm::path_name::path_name(vm, o) {
        Ok(path) => path,
        Err(_) => vm
            .space
            .heap
            .get(o)
            .map(|object| vm.space.names.text(object.name).into_owned())
            .unwrap_or_else(|_| "an object".to_string()),
    }
}

pub mod read_only;

#[cfg(test)]
mod tests;
