//! Owner: lane IMPL-BEHAVIOR-KERNEL-PASS2 (decision 2026-11-26-33), extended by lane
//! IMPL-BEHAVIOR-PASS2-AND-PAWN-PROVIDERS (decision 2026-12-05-01). Pass 2 of `IntializeBehaviorProviderForConsumer`,
//! `CustomEnableCondition` lifecycle hooks (`Link`, `AfterLink`, `Unlink`, `Evaluate`, `BeforeEnable`, `BeforeDisable`,
//! `AlreadyEnabled`), per-instance objectives, and headless waypoint stand-ins in `ParityMode::Off`. AI-assisted
//! (Claude Code; Antigravity / Gemini 4 Neon).
//!
//! **Clean room.** Implemented from:
//! - `docs/verification/NATIVE_BEHAVIOR_KERNEL_PASS2.md` section 4 (#771), and
//! - `docs/verification/NATIVE_BEHAVIOR_KERNEL_PASS2_AND_INSTANCEDATA.md` section 2 (#870, decision `2026-12-04-48`,
//!   approved Hub ruling R1 extending `2026-12-04-05`)
//! alone; this lane did not read the executable, `local/analysis/`, Ghidra or REA output. **Every rule is UNVERIFIED
//! in the running game.** Reference mode is unchanged.
//!
//! **Condition hierarchy** (exhaustive 3-class hierarchy across all nine cooked script packages, #870 §2.1–2.3):
//! - `GearboxFramework.BehaviorSequenceCustomEnableCondition`: base class — links `(pid, path, seq)` in
//!   `condition_links`, no-op `AfterLink`/`AlreadyEnabled`, `Evaluate`/`BeforeEnable`/`BeforeDisable` return `false`.
//! - `WillowGame.BehaviorSequenceEnableByMission`: mission/objective condition, including per-instance
//!   `LinkedObjective.bRememberItemsWithinObjective` (`WillowGame.IMissionObjective.GetObjectiveBit()` +
//!   `MissionTracker.IsObjectiveBitSet`, #870 §2.4) and `bCreateWaypoint` hooks under approved Hub ruling R1 (#870 §2.5).
//! - `GearboxFramework.BehaviorSequenceEnableByMultipleConditions`: `EMCL_OR` / `EMCL_AND` combinator over
//!   `EnableConditions` (does not store records in its own `condition_links`; `Evaluate` unconditionally returns
//!   `false`; `BeforeEnable` vetoes on `EMCL_AND` if any linked child evaluates `false`; `BeforeDisable` vetoes on
//!   `EMCL_OR` if any linked child evaluates `true`).
//! - Any other unrecognized condition class stays typed `NotYet::NotRead` ([`other_condition`]).

use ow_core::{NotYet, ParityMode};
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::Vm;
use ow_vm::error::VmError;
use ow_vm::mission_conditions::{self, MissionConditions};
use ow_world::actors::Actors;

use super::{borrow, kernel, set_sequence_enabled_checked, to_vm};
use crate::provider;

/// Record of the base pass-2 rule.
pub const RECORD_PASS2: &str = "docs/verification/NATIVE_BEHAVIOR_KERNEL_PASS2.md (section 4)";
/// Record of the pass-2 extensions (#870, decision `2026-12-04-48`).
pub const RECORD_PASS2_870: &str = "docs/verification/NATIVE_BEHAVIOR_KERNEL_PASS2_AND_INSTANCEDATA.md (section 2)";
/// Base condition class (`GearboxFramework`).
pub const BASE_CONDITION_CLASS: &str = "GearboxFramework.BehaviorSequenceCustomEnableCondition";
/// Mission condition class (`WillowGame`).
pub const CONDITION_CLASS: &str = "WillowGame.BehaviorSequenceEnableByMission";
/// Multi-condition combinator class (`GearboxFramework`).
pub const MULTI_CONDITION_CLASS: &str = "GearboxFramework.BehaviorSequenceEnableByMultipleConditions";
/// The tracker's replication-info class.
const GRI_CLASS: &str = "WillowGame.WillowGameReplicationInfo";
/// Consumer interface for per-instance objectives (`WillowInteractiveObject`, `WillowUsableItem`).
const MISSION_OBJECTIVE_IFACE: &str = "WillowGame.IMissionObjective";
const INTERACTIVE_OBJECT_CLASS: &str = "WillowGame.WillowInteractiveObject";
const USABLE_ITEM_CLASS: &str = "WillowGame.WillowUsableItem";
/// Depth bound guarding against cyclic `EnableConditions` graphs.
const MAX_CONDITION_DEPTH: usize = 32;

pub const CONDITION_NOT_LOADED: &str = "pass 2 of IntializeBehaviorProviderForConsumer: \
    a CustomEnableCondition the store has not loaded (a load is a write)";
pub const TRACKER_NOT_LOADED: &str = "pass 2 of IntializeBehaviorProviderForConsumer: \
    a mission tracker the store has not loaded (a load is a write)";
pub const OBJECTIVE_NOT_LOADED: &str = "pass 2 of IntializeBehaviorProviderForConsumer: \
    a LinkedObjective the store has not loaded (a load is a write)";
pub const MISSION_NOT_LOADED: &str = "pass 2 of IntializeBehaviorProviderForConsumer: \
    a Complete LinkedMission the store has not loaded (a load is a write)";
pub const WORLD_NOT_LOADED: &str = "pass 2 of IntializeBehaviorProviderForConsumer: \
    a WorldInfo or GRI the store has not loaded (a load is a write)";
pub const CONSUMER_NOT_LOADED: &str = "pass 2 of IntializeBehaviorProviderForConsumer: \
    a behavior consumer the store has not loaded (a load is a write)";
pub const NO_ANSWERS: &str =
    "pass 2 of IntializeBehaviorProviderForConsumer: a mission condition's verdict";
pub const NO_ANSWERS_LAYER: &str = "the mission tracker's answers";
pub const WAYPOINT: &str = "pass 2 of IntializeBehaviorProviderForConsumer: the waypoint hooks";
pub const WAYPOINT_LAYER: &str = "HUD waypoint components";
/// Harness setup log line when [`enable_headless_waypoint_stand_in`] turns Hub ruling R1 on.
pub const WAYPOINT_STAND_IN_SETUP: &str = "harness input: the world turns on headless Off presentation stand-in for \
    BehaviorSequenceEnableByMission bCreateWaypoint hooks (Hub ruling R1, decision 2026-12-04-48 extending \
    2026-12-04-05; UNVERIFIED)";
/// Harness log prefix for each skipped waypoint hook under Hub ruling R1.
pub const WAYPOINT_STAND_IN_LINE: &str = "harness input: BehaviorSequenceEnableByMission";

/// Explicit Off-only headless presentation stand-in for `BehaviorSequenceEnableByMission`'s `bCreateWaypoint` hooks
/// (Hub ruling R1, decision `2026-12-04-48`, extending `2026-12-04-05`; `ParityMode::Reference` unchanged; UNVERIFIED).
#[derive(Debug, Clone, Copy, Default)]
pub struct HeadlessWaypointStandIn;

/// Turns [`HeadlessWaypointStandIn`] on in `ParityMode::Off`, logging [`WAYPOINT_STAND_IN_SETUP`]. Refuses in
/// `ParityMode::Reference` or if already installed.
pub fn enable_headless_waypoint_stand_in(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: "HeadlessWaypointStandIn".to_string(),
            reason: "the headless waypoint stand-in is an Off harness setting; Reference is unchanged",
        });
    }
    vm.add_service(HeadlessWaypointStandIn)?;
    vm.log.push(WAYPOINT_STAND_IN_SETUP.to_string());
    Ok(())
}

fn naming(vm: &Vm, what: &str, o: ObjRef) -> String {
    let path = vm
        .defs
        .handle_path(o)
        .filter(|p| !p.is_empty())
        .or_else(|| provider::stock_path(vm, o).ok().filter(|p| !p.is_empty()));
    match path {
        Some(path) => format!("{what}: {path}"),
        None => what.to_string(),
    }
}

/// A condition class other than the three cooked condition classes.
pub fn other_condition(class: &str) -> String {
    format!(
        "pass 2 of IntializeBehaviorProviderForConsumer: a CustomEnableCondition of class {class}"
    )
}

/// One state record: sequence `seq` of provider `path` on kernel process `pid`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Record {
    pub pid: i32,
    pub path: String,
    pub seq: usize,
}

/// Exhaustive classification of the three cooked `BehaviorSequenceCustomEnableCondition` classes (#870 §2.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ConditionKind {
    Base,
    Mission,
    Multiple,
}

/// `BehaviorSequenceEnableByMultipleConditions.EMultiConditionOperator` resolved by enum name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MultiOp {
    Or,
    And,
    Other,
}

/// What pass 2 does for one leaf condition (`Base` or `Mission`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum LeafStep {
    /// A client world or `bInstanced`: nothing.
    Nothing,
    /// Linked, no register (base condition, no tracker, non-authority tracker, or no `LinkedMission`).
    Link,
    /// Linked, registered under `mission` (stored when `store`), verdict applied (per-instance when `per_instance`).
    Register {
        mission: String,
        mission_obj: ObjRef,
        tracker: ObjRef,
        per_instance: bool,
        verdict: bool,
        store: bool,
    },
}

/// One conditioned action planned by pass 2 (either a single condition or the flattened children of a
/// `BehaviorSequenceEnableByMultipleConditions` combinator, in index order).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PlannedLeaf {
    pub condition: ObjRef,
    pub step: LeafStep,
}

/// One conditioned sequence's pass-2 plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Planned {
    pub seq: usize,
    pub leaves: Vec<PlannedLeaf>,
}

fn not_read(what: impl Into<String>) -> VmError {
    NotYet::not_read(what.into(), RECORD_PASS2).into()
}

fn not_read_870(what: impl Into<String>) -> VmError {
    NotYet::not_read(what.into(), RECORD_PASS2_870).into()
}

fn script(message: String) -> VmError {
    VmError::Script {
        function: "IntializeBehaviorProviderForConsumer".to_string(),
        message,
    }
}

fn is_named(vm: &Vm, o: ObjRef, path: &str) -> Result<bool, VmError> {
    let mut cursor = Some(vm.space.heap.get(o)?.class);
    let mut steps = 0;
    while let Some(c) = cursor.filter(|_| steps < 256) {
        steps += 1;
        let Some(layout) = vm.space.classes.get_layout(c) else {
            return Err(not_read_870(naming(
                vm,
                "pass 2 of IntializeBehaviorProviderForConsumer: an object whose class layout is not defined (a load is a write)",
                o,
            )));
        };
        if layout.path().as_str().eq_ignore_ascii_case(path) {
            return Ok(true);
        }
        if !layout.is_defined() {
            return Err(not_read_870(naming(
                vm,
                "pass 2 of IntializeBehaviorProviderForConsumer: an object whose class layout is not defined (a load is a write)",
                o,
            )));
        }
        cursor = layout.super_class();
    }
    Ok(false)
}

fn classify_condition(vm: &Vm, condition: ObjRef) -> Result<ConditionKind, VmError> {
    if is_named(vm, condition, CONDITION_CLASS)? {
        return Ok(ConditionKind::Mission);
    }
    if is_named(vm, condition, MULTI_CONDITION_CLASS)? {
        return Ok(ConditionKind::Multiple);
    }
    let class = vm.space.heap.get(condition)?.class;
    if vm
        .space
        .classes
        .get_layout(class)
        .is_some_and(|l| l.path().as_str().eq_ignore_ascii_case(BASE_CONDITION_CLASS))
    {
        return Ok(ConditionKind::Base);
    }
    Err(not_read(other_condition(
        &provider::class_path_of(vm, condition).unwrap_or_default(),
    )))
}

fn resident(vm: &Vm, o: ObjRef) -> Result<bool, VmError> {
    let x = vm.space.heap.get(o)?;
    let bad_layout = match vm.space.classes.get_layout(x.class) {
        Some(l) => !l.is_defined() || x.slots.len() < l.slot_count() as usize,
        None => true,
    };
    Ok(!(vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || bad_layout))
}

fn require_prop_not_skipped(
    vm: &Vm,
    o: ObjRef,
    p: ow_object::ids::PropId,
    name: &str,
) -> Result<(), VmError> {
    if vm.parity == ParityMode::Off && vm.defs.is_skipped_or_inherited(&vm.space, o, p) {
        return Err(not_read_870(naming(
            vm,
            &format!(
                "pass 2 of IntializeBehaviorProviderForConsumer: {}.{name} was skipped when loading this object or its archetype",
                provider::class_path_of(vm, o).unwrap_or_default()
            ),
            o,
        )));
    }
    Ok(())
}

fn require_net_mode_not_skipped(vm: &Vm, world: ObjRef) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    let class = vm.space.heap.get(world)?.class;
    if let Some(p) = vm.space.prop(class, "NetMode") {
        require_prop_not_skipped(vm, world, p, "NetMode")?;
    }
    Ok(())
}

/// `o`'s scalar (`array_dim == 1`) property `name`, declared with a kind `ok` accepts, else `VmError::Script`.
fn declared(
    vm: &Vm,
    o: ObjRef,
    name: &str,
    want: &str,
    ok: impl Fn(&PropKind) -> bool,
) -> Result<Value, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| {
        script(format!(
            "{} declares no {name}",
            provider::class_path_of(vm, o).unwrap_or_default()
        ))
    })?;
    match vm.space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && ok(&d.kind) => {}
        _ => return Err(script(format!("{name} is not declared as a scalar {want}"))),
    }
    require_prop_not_skipped(vm, o, p, name)?;
    Ok(vm.space.read(o, PropAddr::scalar(p))?.clone())
}

fn object(vm: &Vm, o: ObjRef, name: &str) -> Result<Option<ObjRef>, VmError> {
    match declared(vm, o, name, "an object", |k| {
        matches!(k, PropKind::Object { .. })
    })? {
        Value::Object(x) => Ok(x),
        other => Err(script(format!(
            "{name} holds {}, not an object",
            other.kind_name()
        ))),
    }
}

fn boolean(vm: &Vm, o: ObjRef, name: &str) -> Result<bool, VmError> {
    match declared(vm, o, name, "a bool", |k| matches!(k, PropKind::Bool))? {
        Value::Bool(b) => Ok(b),
        other => Err(script(format!(
            "{name} holds {}, not a bool",
            other.kind_name()
        ))),
    }
}

fn scalar_int(vm: &Vm, o: ObjRef, name: &str) -> Result<i32, VmError> {
    match declared(vm, o, name, "an int", |k| matches!(k, PropKind::Int))? {
        Value::Int(i) => Ok(i),
        other => Err(script(format!(
            "{name} holds {}, not an int",
            other.kind_name()
        ))),
    }
}

fn object_array(vm: &Vm, o: ObjRef, name: &str) -> Result<Vec<Option<ObjRef>>, VmError> {
    let v = declared(
        vm,
        o,
        name,
        "an array of objects",
        |k| matches!(k, PropKind::Array(inner) if matches!(**inner, PropKind::Object { .. })),
    )?;
    match v {
        Value::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items.iter() {
                match item {
                    Value::Object(r) => out.push(*r),
                    other => {
                        return Err(script(format!(
                            "{name} element holds {}, not an object",
                            other.kind_name()
                        )));
                    }
                }
            }
            Ok(out)
        }
        other => Err(script(format!(
            "{name} holds {}, not an array",
            other.kind_name()
        ))),
    }
}

/// Reads `BehaviorSequenceEnableByMultipleConditions.Operator` using enum names `EMCL_OR` and `EMCL_AND` (never
/// hardcoded constants, #870 §5.1.1).
fn multi_operator(vm: &Vm, condition: ObjRef) -> Result<MultiOp, VmError> {
    let class = vm.space.heap.get(condition)?.class;
    let p = vm.space.prop(class, "Operator").ok_or_else(|| {
        script(format!(
            "{} declares no Operator",
            provider::class_path_of(vm, condition).unwrap_or_default()
        ))
    })?;
    let decl = vm
        .space
        .classes
        .decl(p)
        .ok_or_else(|| script("Operator has no declaration".to_string()))?;
    if decl.array_dim != 1 {
        return Err(script("Operator is not a scalar byte".to_string()));
    }
    let PropKind::Byte { enum_: Some(e) } = decl.kind else {
        return Err(script(
            "BehaviorSequenceEnableByMultipleConditions.Operator is not declared with its enum".to_string(),
        ));
    };
    let layout = vm
        .space
        .classes
        .enum_layout(e)
        .ok_or_else(|| script("EMultiConditionOperator enum has no layout".to_string()))?;
    let find_val = |wanted: &str| {
        layout
            .values()
            .iter()
            .position(|v| vm.space.names.text(*v).eq_ignore_ascii_case(wanted))
            .and_then(|i| u8::try_from(i).ok())
    };
    let (Some(or_val), Some(and_val)) = (find_val("EMCL_OR"), find_val("EMCL_AND")) else {
        return Err(script(
            "EMultiConditionOperator enum lacks EMCL_OR or EMCL_AND".to_string(),
        ));
    };
    require_prop_not_skipped(vm, condition, p, "Operator")?;
    match vm.space.read(condition, PropAddr::scalar(p))? {
        Value::Byte(b) if *b == or_val => Ok(MultiOp::Or),
        Value::Byte(b) if *b == and_val => Ok(MultiOp::And),
        Value::Byte(_) => Ok(MultiOp::Other),
        other => Err(script(format!(
            "Operator holds {}, not a byte",
            other.kind_name()
        ))),
    }
}

/// Validates a `BehaviorSequenceEnableByMission`'s fields, declared with their scalar kinds.
fn declarations(vm: &Vm, condition: ObjRef) -> Result<(), VmError> {
    object(vm, condition, "LinkedMission")?;
    object(vm, condition, "LinkedObjective")?;
    for name in ["bInstanced", "bIsObjectiveSpecific", "bCreateWaypoint"] {
        boolean(vm, condition, name)?;
    }
    for name in ["MissionStatesToLinkTo", "ObjectiveStatesToLinkTo"] {
        declared(vm, condition, name, "a struct", |k| {
            matches!(k, PropKind::Struct(_))
        })?;
    }
    object_array(vm, condition, "ObjectiveSetRestrictions")?;
    Ok(())
}

/// Validates a `BehaviorSequenceEnableByMultipleConditions`'s fields (`EnableConditions` and `Operator`).
fn multi_declarations(vm: &Vm, condition: ObjRef) -> Result<(Vec<Option<ObjRef>>, MultiOp), VmError> {
    let children = object_array(vm, condition, "EnableConditions")?;
    let op = multi_operator(vm, condition)?;
    Ok((children, op))
}

/// Whether `actor`'s `Role` is `ROLE_Authority`, by that value's place in the enum `Role` is declared with.
pub(super) fn is_authority(vm: &Vm, actor: ObjRef) -> Result<bool, VmError> {
    let class = vm.space.heap.get(actor)?.class;
    let p = vm
        .space
        .prop(class, "Role")
        .ok_or_else(|| script("the actor declares no Role".to_string()))?;
    let decl = vm
        .space
        .classes
        .decl(p)
        .ok_or_else(|| script("Role has no declaration".to_string()))?;
    if decl.array_dim != 1 {
        return Err(script("Role is not a scalar byte".to_string()));
    }
    let PropKind::Byte { enum_: Some(e) } = decl.kind else {
        return Err(not_read(
            "pass 2 of IntializeBehaviorProviderForConsumer: a Role not declared with its enum",
        ));
    };
    let authority = vm
        .space
        .classes
        .enum_layout(e)
        .and_then(|l| {
            l.values().iter().position(|v| {
                vm.space
                    .names
                    .text(*v)
                    .eq_ignore_ascii_case("ROLE_Authority")
            })
        })
        .and_then(|i| u8::try_from(i).ok());
    let Some(authority) = authority else {
        return Err(not_read(
            "pass 2 of IntializeBehaviorProviderForConsumer: a Role enum with no ROLE_Authority",
        ));
    };
    require_prop_not_skipped(vm, actor, p, "Role")?;
    match vm.space.read(actor, PropAddr::scalar(p))? {
        Value::Byte(r) => Ok(*r == authority),
        other => Err(script(format!(
            "Role holds {}, not a byte",
            other.kind_name()
        ))),
    }
}

/// Resolves the `WorldInfo` for `consumer`: `consumer.WorldInfo` when declared and set, else the world-level
/// `WorldInfo` from `ow_world::actors::Actors` (#870 §2.6). Returns `Ok(None)` when no `WorldInfo` exists anywhere.
pub(super) fn resolve_world_info(vm: &Vm, consumer: ObjRef) -> Result<Option<ObjRef>, VmError> {
    let class = vm.space.heap.get(consumer)?.class;
    if !vm.space.classes.get_layout(class).is_some_and(|l| l.is_defined()) {
        return Err(not_read_870(naming(vm, CONSUMER_NOT_LOADED, consumer)));
    }
    if vm.space.prop(class, "WorldInfo").is_some() {
        if !resident(vm, consumer)? {
            return Err(not_read_870(naming(vm, CONSUMER_NOT_LOADED, consumer)));
        }
        if let Some(w) = object(vm, consumer, "WorldInfo")? {
            return Ok(Some(w));
        }
    }
    match vm.service::<Actors>() {
        Some(a) => Ok(a
            .try_borrow()
            .map_err(|_| VmError::ServiceBorrowed("Actors"))?
            .world_info()),
        None => Ok(None),
    }
}

/// Returns whether `consumer`'s world is a client (`NM_Client`), checking `WorldInfo` residency first (#870 §2.6).
/// Returns `Ok(false)` when no `WorldInfo` exists.
pub(super) fn world_is_client(vm: &Vm, consumer: ObjRef, who: &str) -> Result<bool, VmError> {
    let Some(world) = resolve_world_info(vm, consumer)? else {
        return Ok(false);
    };
    if !resident(vm, world)? {
        return Err(not_read_870(naming(vm, WORLD_NOT_LOADED, world)));
    }
    require_net_mode_not_skipped(vm, world)?;
    super::super::run::is_client(vm, world, who)
}

/// `(client, tracker)` of `consumer`'s world (#870 §2.6): `client` for a client world (then no tracker is read);
/// `None` tracker when `WorldInfo`, `GRI`, or `MissionTracker` is missing.
fn tracker(vm: &Vm, consumer: ObjRef) -> Result<(bool, Option<ObjRef>), VmError> {
    let Some(world) = resolve_world_info(vm, consumer)? else {
        // No WorldInfo in the host: treat as non-client with no tracker -> Link only (#870 §2.6).
        return Ok((false, None));
    };
    if !resident(vm, world)? {
        return Err(not_read_870(naming(vm, WORLD_NOT_LOADED, world)));
    }
    require_net_mode_not_skipped(vm, world)?;
    if super::super::run::is_client(vm, world, "IntializeBehaviorProviderForConsumer")? {
        return Ok((true, None));
    }
    let Some(gri) = object(vm, world, "GRI")? else {
        return Ok((false, None));
    };
    if !is_named(vm, gri, GRI_CLASS)? {
        return Ok((false, None));
    }
    if !resident(vm, gri)? {
        return Err(not_read_870(naming(vm, WORLD_NOT_LOADED, gri)));
    }
    Ok((false, object(vm, gri, "MissionTracker")?))
}

/// Whether `consumer` implements `WillowGame.IMissionObjective` (load-free; #870 §2.4).
fn implements_mission_objective(vm: &Vm, consumer: ObjRef) -> Result<bool, VmError> {
    let class = vm.space.heap.get(consumer)?.class;
    if let Some(iface) = vm.space.classes.by_path(MISSION_OBJECTIVE_IFACE) {
        match vm.implements_read_only(class, iface)? {
            Some(yes) => return Ok(yes),
            None => {
                if is_named(vm, consumer, INTERACTIVE_OBJECT_CLASS)?
                    || is_named(vm, consumer, USABLE_ITEM_CLASS)?
                {
                    return Ok(true);
                }
                return Err(not_read_870(
                    "pass 2 per-instance objective: consumer's IMissionObjective interface table is not resolved",
                ));
            }
        }
    }
    Ok(is_named(vm, consumer, INTERACTIVE_OBJECT_CLASS)?
        || is_named(vm, consumer, USABLE_ITEM_CLASS)?)
}

/// Validates a consumer's `IMissionObjective.GetObjectiveBit()` in write-free preflight and returns its `ObjectiveBit`
/// when available read-only (stock `WillowInteractiveObject` / `WillowUsableItem`).
fn preflight_objective_bit(vm: &Vm, consumer: ObjRef) -> Result<Option<i32>, VmError> {
    if !implements_mission_objective(vm, consumer)? {
        return Ok(None);
    }
    if !resident(vm, consumer)? {
        return Err(not_read_870(naming(
            vm,
            "pass 2 per-instance objective: consumer is not loaded",
            consumer,
        )));
    }
    let (class, state) = {
        let x = vm.space.heap.get(consumer)?;
        (x.class, x.state)
    };
    // Match `eval_objective_bit`'s precedence: check `GetObjectiveBit` first (write-free), including `check_call`
    // so an unloaded class body, unbound native, or wrong-arity method fails in preflight rather than after writes.
    match vm.find_loaded_method(class, "GetObjectiveBit", state) {
        None => {
            return Err(not_read_870(naming(
                vm,
                "pass 2 per-instance objective: consumer class code for GetObjectiveBit is not loaded (a load is a write)",
                consumer,
            )));
        }
        Some(Some(fn_id)) => {
            vm.check_call(fn_id, Vec::new())?;
            let has_scalar_int_bit = vm
                .space
                .prop(class, "ObjectiveBit")
                .and_then(|p| vm.space.classes.decl(p))
                .is_some_and(|d| d.array_dim == 1 && matches!(d.kind, PropKind::Int));
            return Ok(Some(if has_scalar_int_bit {
                scalar_int(vm, consumer, "ObjectiveBit")?
            } else {
                0
            }));
        }
        Some(None) => {}
    }
    if vm.space.prop(class, "ObjectiveBit").is_some() {
        return Ok(Some(scalar_int(vm, consumer, "ObjectiveBit")?));
    }
    Err(script(format!(
        "{} implements IMissionObjective but declares neither GetObjectiveBit nor ObjectiveBit",
        provider::class_path_of(vm, consumer).unwrap_or_default()
    )))
}

/// Evaluates `IMissionObjective.GetObjectiveBit()` on `consumer` during commit/evaluation (#870 §2.4): dispatches
/// `GetObjectiveBit()` when declared on `consumer`, else reads scalar `Int` `ObjectiveBit`. Returns `Ok(None)` if
/// `consumer` does not implement `IMissionObjective`.
fn eval_objective_bit(vm: &mut Vm, consumer: ObjRef) -> Result<Option<i32>, VmError> {
    if !implements_mission_objective(vm, consumer)? {
        return Ok(None);
    }
    if !resident(vm, consumer)? {
        return Err(not_read_870(naming(
            vm,
            "pass 2 per-instance objective: consumer is not loaded",
            consumer,
        )));
    }
    let (class, state) = {
        let x = vm.space.heap.get(consumer)?;
        (x.class, x.state)
    };
    let fn_id = match vm.find_loaded_method(class, "GetObjectiveBit", state) {
        Some(found) => found,
        None => vm.find_method(class, "GetObjectiveBit", state)?,
    };
    if let Some(fn_id) = fn_id {
        let out = vm.call(fn_id, Some(consumer), Vec::new())?;
        return match out.ret {
            Value::Int(bit) => Ok(Some(bit)),
            other => Err(script(format!(
                "IMissionObjective.GetObjectiveBit returned {}, expected int",
                other.kind_name()
            ))),
        };
    }
    Ok(Some(scalar_int(vm, consumer, "ObjectiveBit")?))
}

fn same_object(vm: &Vm, a: ObjRef, b: ObjRef) -> Result<bool, VmError> {
    if a == b {
        return Ok(true);
    }
    let pa = provider::stock_path(vm, a).map_err(to_vm)?;
    let pb = provider::stock_path(vm, b).map_err(to_vm)?;
    Ok(!pa.is_empty() && pa.eq_ignore_ascii_case(&pb))
}

fn struct_field_checked<'v>(
    vm: &Vm,
    s: &'v Value,
    name: &str,
    want: &str,
    ok: impl Fn(&PropKind) -> bool,
) -> Result<&'v Value, VmError> {
    let st = s
        .as_struct()
        .ok_or_else(|| script(format!("expected struct holding {name}, got {}", s.kind_name())))?;
    let id = vm
        .space
        .names
        .find(name)
        .ok_or_else(|| script(format!("struct declares no {name}")))?;
    let layout = vm
        .space
        .classes
        .struct_layout(st.ty)
        .ok_or_else(|| script(format!("struct holding {name} has no layout")))?;
    let (slot, decl) = layout
        .field(id)
        .ok_or_else(|| script(format!("struct declares no {name}")))?;
    if decl.array_dim != 1 || !ok(&decl.kind) {
        return Err(script(format!("{name} is not declared as a scalar {want}")));
    }
    let idx = usize::try_from(slot).map_err(|_| script(format!("{name} has invalid slot index")))?;
    st.fields
        .get(idx)
        .ok_or_else(|| script(format!("struct missing {name} slot")))
}

/// Checks `MissionTracker.IsObjectiveBitSet(Objective, Bit)` read-only from `tracker.MissionList` (#870 §2.4):
/// returns `false` if `Bit == 0`, mission absent, status is `NotStarted` or `Failed`, or objective index is invalid;
/// otherwise `(ObjectivesProgress[idx] & Bit) != 0`.
fn is_objective_bit_set(
    vm: &Vm,
    tracker: ObjRef,
    mission: ObjRef,
    objective: ObjRef,
    bit: i32,
) -> Result<bool, VmError> {
    if !resident(vm, tracker)? {
        return Err(not_read(TRACKER_NOT_LOADED));
    }
    let tracker_class = vm.space.heap.get(tracker)?.class;
    if vm.space.prop(tracker_class, "MissionList").is_none() {
        return Err(NotYet::layer_absent(
            "MissionTracker.IsObjectiveBitSet",
            "MissionTracker.MissionList",
            RECORD_PASS2_870,
        )
        .into());
    }
    let list = declared(
        vm,
        tracker,
        "MissionList",
        "an array of structs",
        |k| matches!(k, PropKind::Array(inner) if matches!(**inner, PropKind::Struct(_))),
    )?;
    if bit == 0 {
        return Ok(false);
    }
    let Value::Array(entries) = list else {
        return Err(script("MissionList does not hold an array".to_string()));
    };
    for entry in entries.iter() {
        let mdef = match struct_field_checked(vm, entry, "MissionDef", "an object", |k| {
            matches!(k, PropKind::Object { .. })
        })? {
            Value::Object(Some(m)) => *m,
            Value::Object(None) => continue,
            other => {
                return Err(script(format!(
                    "MissionDef holds {}, not an object",
                    other.kind_name()
                )));
            }
        };
        if !same_object(vm, mdef, mission)? {
            continue;
        }
        // Check mission status: Active, RequiredObjectivesComplete, ReadyToTurnIn, Complete qualify; NotStarted / Failed -> false.
        let status_active = mission_entry_status_allows_bit(vm, entry)?;
        if !status_active {
            return Ok(false);
        }
        if !resident(vm, mission)? {
            return Err(not_read(naming(vm, MISSION_NOT_LOADED, mission)));
        }
        let obj_defs = object_array(vm, mission, "ObjectiveDefs")?;
        let mut idx = None;
        for (i, o) in obj_defs.iter().enumerate() {
            if let Some(o) = o
                && same_object(vm, *o, objective)?
            {
                idx = Some(i);
                break;
            }
        }
        let Some(idx) = idx else {
            return Ok(false);
        };
        let progress = struct_field_checked(
            vm,
            entry,
            "ObjectivesProgress",
            "an array of ints",
            |k| matches!(k, PropKind::Array(inner) if matches!(**inner, PropKind::Int)),
        )?;
        let Value::Array(words) = progress else {
            return Err(script("ObjectivesProgress does not hold an array".to_string()));
        };
        let Some(word) = words.get(idx) else {
            return Ok(false);
        };
        return match word {
            Value::Int(w) => Ok((*w & bit) != 0),
            other => Err(script(format!(
                "ObjectivesProgress[{idx}] holds {}, not an int",
                other.kind_name()
            ))),
        };
    }
    Ok(false)
}

/// Whether a `MissionList` entry's `Status` is in `{Active, RequiredObjectivesComplete, ReadyToTurnIn, Complete}`
/// (false for `NotStarted` or `Failed`; #870 §2.4).
fn mission_entry_status_allows_bit(vm: &Vm, entry: &Value) -> Result<bool, VmError> {
    let st = entry
        .as_struct()
        .ok_or_else(|| script("MissionList entry is not a struct".to_string()))?;
    let id = vm
        .space
        .names
        .find("Status")
        .ok_or_else(|| script("MissionList entry declares no Status".to_string()))?;
    let layout = vm
        .space
        .classes
        .struct_layout(st.ty)
        .ok_or_else(|| script("MissionList entry struct has no layout".to_string()))?;
    let (slot, decl) = layout
        .field(id)
        .ok_or_else(|| script("MissionList entry declares no Status".to_string()))?;
    if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Byte { .. }) {
        return Err(script("MissionList entry Status is not a scalar byte".to_string()));
    }
    let idx = usize::try_from(slot).map_err(|_| script("Status has invalid slot index".to_string()))?;
    let byte = match st.fields.get(idx) {
        Some(Value::Byte(b)) => *b,
        Some(other) => return Err(script(format!("Status holds {}, not a byte", other.kind_name()))),
        None => return Err(script("MissionList entry missing Status slot".to_string())),
    };
    if let PropKind::Byte { enum_: Some(e) } = decl.kind
        && let Some(el) = vm.space.classes.enum_layout(e)
        && let Some(name_id) = el.values().get(usize::from(byte))
    {
        let text = vm.space.names.text(*name_id);
        return Ok(matches!(
            text.to_ascii_lowercase().as_str(),
            "ms_active"
                | "ms_requiredobjectivescomplete"
                | "ms_ready_to_turn_in"
                | "ms_readytoturnin"
                | "ms_complete"
        ));
    }
    // Raw byte fallback when a toy struct declares Status without its enum: 1..=4 are Active..Complete; 0 (NotStarted) & 5 (Failed) are false.
    Ok((1..=4).contains(&byte))
}

/// Checks `ObjectiveSetRestrictions` on `condition` against `tracker.MissionList`'s entry for `mission` when a
/// per-instance bit classified the objective as Complete.
fn objective_set_restrictions_match(
    vm: &Vm,
    tracker: ObjRef,
    mission: ObjRef,
    condition: ObjRef,
) -> Result<bool, VmError> {
    let restrictions = object_array(vm, condition, "ObjectiveSetRestrictions")?;
    if restrictions.is_empty() {
        return Ok(true);
    }
    let list = declared(
        vm,
        tracker,
        "MissionList",
        "an array of structs",
        |k| matches!(k, PropKind::Array(inner) if matches!(**inner, PropKind::Struct(_))),
    )?;
    let Value::Array(entries) = list else {
        return Ok(false);
    };
    for entry in entries.iter() {
        let mdef = match struct_field_checked(vm, entry, "MissionDef", "an object", |k| {
            matches!(k, PropKind::Object { .. })
        })? {
            Value::Object(Some(m)) => *m,
            _ => continue,
        };
        if !same_object(vm, mdef, mission)? {
            continue;
        }
        let mut active_sets: Vec<ObjRef> = Vec::new();
        if let Value::Object(Some(active)) = struct_field_checked(
            vm,
            entry,
            "ActiveObjectiveSet",
            "an object",
            |k| matches!(k, PropKind::Object { .. }),
        )? {
            active_sets.push(*active);
        }
        if let Value::Array(subs) = struct_field_checked(
            vm,
            entry,
            "SubObjectiveSets",
            "an array of objects",
            |k| matches!(k, PropKind::Array(inner) if matches!(**inner, PropKind::Object { .. })),
        )? {
            for s in subs.iter() {
                if let Value::Object(Some(o)) = s {
                    active_sets.push(*o);
                }
            }
        }
        for want in restrictions.into_iter().flatten() {
            for active in &active_sets {
                if same_object(vm, *active, want)? {
                    return Ok(true);
                }
            }
        }
        return Ok(false);
    }
    Ok(false)
}

/// Evaluates `condition` for a per-instance objective given `bit` (#870 §2.4): when `bit != 0` and
/// `IsObjectiveBitSet(objective, bit)` is true, classifies the objective as Complete (`ObjectiveStatesToLinkTo.bComplete`
/// + `ObjectiveSetRestrictions`); otherwise delegates to `MissionConditions::verdict`.
fn per_instance_verdict_with_bit(
    vm: &Vm,
    condition: ObjRef,
    tracker: ObjRef,
    mission: ObjRef,
    objective: ObjRef,
    bit: i32,
) -> Result<bool, VmError> {
    if is_objective_bit_set(vm, tracker, mission, objective, bit)? {
        let states = declared(vm, condition, "ObjectiveStatesToLinkTo", "a struct", |k| {
            matches!(k, PropKind::Struct(_))
        })?;
        let b_complete = match struct_field_checked(vm, &states, "bComplete", "a bool", |k| {
            matches!(k, PropKind::Bool)
        })? {
            Value::Bool(b) => *b,
            other => {
                return Err(script(format!(
                    "ObjectiveStatesToLinkTo.bComplete holds {}, not a bool",
                    other.kind_name()
                )));
            }
        };
        if !b_complete {
            return Ok(false);
        }
        return objective_set_restrictions_match(vm, tracker, mission, condition);
    }
    let Some(answers) = mission_conditions::answers(vm)? else {
        return Err(NotYet::layer_absent(NO_ANSWERS, NO_ANSWERS_LAYER, RECORD_PASS2).into());
    };
    answers.verdict(vm, condition)
}

/// Checks whether `condition` is a per-instance objective condition (`bIsObjectiveSpecific && LinkedObjective != None
/// && LinkedObjective.bRememberItemsWithinObjective`) and validates objective residency.
fn is_per_instance_condition(vm: &Vm, condition: ObjRef) -> Result<Option<ObjRef>, VmError> {
    if let Some(objective) = object(vm, condition, "LinkedObjective")? {
        if !resident(vm, objective)? {
            return Err(not_read(naming(vm, OBJECTIVE_NOT_LOADED, objective)));
        }
        if boolean(vm, condition, "bIsObjectiveSpecific")?
            && boolean(vm, objective, "bRememberItemsWithinObjective")?
        {
            return Ok(Some(objective));
        }
    }
    Ok(None)
}

/// The verdict of a standard (non-per-instance) mission `condition`.
fn standard_verdict(vm: &Vm, condition: ObjRef) -> Result<bool, VmError> {
    if let Some(objective) = object(vm, condition, "LinkedObjective")? {
        if !resident(vm, objective)? {
            return Err(not_read(naming(vm, OBJECTIVE_NOT_LOADED, objective)));
        }
        boolean(vm, objective, "bRememberItemsWithinObjective")?;
    }
    let Some(answers) = mission_conditions::answers(vm)? else {
        return Err(NotYet::layer_absent(NO_ANSWERS, NO_ANSWERS_LAYER, RECORD_PASS2).into());
    };
    answers.verdict(vm, condition)
}

/// The store decision for `mission`.
fn store_decision(vm: &Vm, mission: ObjRef) -> Result<bool, VmError> {
    let Some(answers) = mission_conditions::answers(vm)? else {
        return Err(NotYet::layer_absent(NO_ANSWERS, NO_ANSWERS_LAYER, RECORD_PASS2).into());
    };
    if !answers.mission_complete(vm, mission)? {
        return Ok(true);
    }
    if !resident(vm, mission)? {
        return Err(not_read(naming(vm, MISSION_NOT_LOADED, mission)));
    }
    boolean(vm, mission, "bRepeatable")
}

/// The current enabled state of `record`, read directly from `Process`'s `seq_enabled` table (works even while the
/// provider is lent out / running, #870 §2.6!). Returns `None` only if the process or provider no longer exists.
fn record_enabled(vm: &Vm, record: &Record) -> Result<Option<bool>, VmError> {
    let k = kernel(vm)?;
    let k = borrow(&k)?;
    Ok(k.processes
        .get(&record.pid)
        .and_then(|p| p.providers.iter().find(|b| b.path == record.path))
        .and_then(|b| b.seq_enabled.get(record.seq).copied()))
}

/// Preflight waypoint check (Hub ruling R1, decision `2026-12-04-48`, #870 §2.5): when `bCreateWaypoint` is true,
/// `LinkedObjective` is set, and a transition or already-enabled hook would execute:
/// - if [`HeadlessWaypointStandIn`] is installed -> `Ok(())` (logged stand-in during commit);
/// - if not installed -> `NotYet::LayerAbsent` ([`WAYPOINT`], [`WAYPOINT_LAYER`]).
pub(super) fn check_waypoint_for_condition(
    vm: &Vm,
    condition: ObjRef,
    would_trigger: bool,
) -> Result<(), VmError> {
    if !would_trigger {
        return Ok(());
    }
    if !is_named(vm, condition, CONDITION_CLASS)? {
        return Ok(());
    }
    if !boolean(vm, condition, "bCreateWaypoint")? {
        return Ok(());
    }
    if object(vm, condition, "LinkedObjective")?.is_none() {
        return Ok(());
    }
    if vm.service::<HeadlessWaypointStandIn>().is_some() {
        return Ok(());
    }
    Err(NotYet::layer_absent(WAYPOINT, WAYPOINT_LAYER, RECORD_PASS2_870).into())
}

/// Preflight waypoint check across a top-level condition (including `BehaviorSequenceEnableByMultipleConditions`
/// children) when a sequence transitions or stays enabled. Uses both an active-ancestor stack (immediate cycle
/// detection) and a seen set (O(V+E) over DAGs) alongside `MAX_CONDITION_DEPTH`.
pub(super) fn check_waypoint_tree(
    vm: &Vm,
    condition: ObjRef,
    would_trigger: bool,
    depth: usize,
) -> Result<(), VmError> {
    if !would_trigger {
        return Ok(());
    }
    let mut active = Vec::new();
    let mut seen = Vec::new();
    check_waypoint_tree_inner(vm, condition, depth, &mut active, &mut seen)
}

fn check_waypoint_tree_inner(
    vm: &Vm,
    condition: ObjRef,
    depth: usize,
    active: &mut Vec<ObjRef>,
    seen: &mut Vec<ObjRef>,
) -> Result<(), VmError> {
    if active.contains(&condition) || depth > MAX_CONDITION_DEPTH {
        return Err(script("cyclic CustomEnableCondition hierarchy".to_string()));
    }
    if seen.contains(&condition) {
        return Ok(());
    }
    if !resident(vm, condition)? {
        return Err(not_read(naming(vm, CONDITION_NOT_LOADED, condition)));
    }
    match classify_condition(vm, condition)? {
        ConditionKind::Base => {
            seen.push(condition);
            Ok(())
        }
        ConditionKind::Mission => {
            check_waypoint_for_condition(vm, condition, true)?;
            seen.push(condition);
            Ok(())
        }
        ConditionKind::Multiple => {
            let (children, _) = multi_declarations(vm, condition)?;
            active.push(condition);
            let res: Result<(), VmError> = (|| {
                for child in children.into_iter().flatten() {
                    check_waypoint_tree_inner(vm, child, depth + 1, active, seen)?;
                }
                Ok(())
            })();
            active.pop();
            res?;
            seen.push(condition);
            Ok(())
        }
    }
}

/// Runs the waypoint hook on `condition` during commit (`BeforeEnable`, `BeforeDisable`, or `AlreadyEnabled`) when
/// `bCreateWaypoint` is true, `LinkedObjective != None`, and the consumer's world is non-client (#870 §2.5).
fn run_waypoint_hook(
    vm: &mut Vm,
    pid: i32,
    condition: ObjRef,
    hook_name: &str,
) -> Result<(), VmError> {
    if !boolean(vm, condition, "bCreateWaypoint")? {
        return Ok(());
    }
    if object(vm, condition, "LinkedObjective")?.is_none() {
        return Ok(());
    }
    let consumer = {
        let k = kernel(vm)?;
        let k = borrow(&k)?;
        k.processes.get(&pid).map(|p| p.consumer)
    };
    let Some(consumer) = consumer else {
        return Ok(());
    };
    if let Some(world) = resolve_world_info(vm, consumer)? {
        if !resident(vm, world)? {
            return Err(not_read_870(naming(vm, WORLD_NOT_LOADED, world)));
        }
        require_net_mode_not_skipped(vm, world)?;
        if super::super::run::is_client(vm, world, "IntializeBehaviorProviderForConsumer")? {
            return Ok(());
        }
    }
    if vm.service::<HeadlessWaypointStandIn>().is_none() {
        return Err(NotYet::layer_absent(WAYPOINT, WAYPOINT_LAYER, RECORD_PASS2_870).into());
    }
    vm.log.push(format!(
        "{WAYPOINT_STAND_IN_LINE}.{hook_name}: skipped MissionObjectiveWaypointComponent \
         (headless presentation stand-in; Hub ruling R1, decision 2026-12-04-48 extending 2026-12-04-05; UNVERIFIED)"
    ));
    Ok(())
}

/// The current states of the records already linked to `condition` (works even while a provider is lent out, #870 §2.6).
fn linked_states(vm: &Vm, condition: ObjRef) -> Result<Vec<(Record, bool)>, VmError> {
    let records = {
        let k = kernel(vm)?;
        let k = borrow(&k)?;
        k.condition_links
            .get(&condition)
            .cloned()
            .unwrap_or_default()
    };
    let mut out = Vec::with_capacity(records.len());
    for r in records {
        if let Some(state) = record_enabled(vm, &r)? {
            out.push((r, state));
        }
    }
    Ok(out)
}

/// Checks whether `condition` is linked to `(pid, path, seq)`: for `Base` / `Mission`, checks `condition_links`;
/// for `MultipleConditions` (whose `Link` always returns `true` without storing in its own list, #870 §2.3), returns
/// `true` so outer `MultipleConditions` evaluate nested combinators (yielding `false`).
fn is_linked_to(vm: &Vm, condition: ObjRef, pid: i32, path: &str, seq: usize) -> Result<bool, VmError> {
    if is_named(vm, condition, MULTI_CONDITION_CLASS)? {
        return Ok(true);
    }
    let k = kernel(vm)?;
    let k = borrow(&k)?;
    Ok(k.condition_links
        .get(&condition)
        .is_some_and(|list| list.iter().any(|r| r.pid == pid && r.path == path && r.seq == seq)))
}

/// `Evaluate(handle, record)` on a condition (#870 §2.2–2.4), used by `BehaviorSequenceEnableByMultipleConditions`
/// inside `BeforeEnable` (`EMCL_AND`) and `BeforeDisable` (`EMCL_OR`).
fn evaluate_condition(
    vm: &mut Vm,
    condition: ObjRef,
    pid: i32,
    _path: &str,
    _seq: usize,
) -> Result<bool, VmError> {
    if !resident(vm, condition)? {
        return Err(not_read(naming(vm, CONDITION_NOT_LOADED, condition)));
    }
    match classify_condition(vm, condition)? {
        // Base & MultipleConditions unconditionally evaluate to `false` (#870 §2.2, §2.3)!
        ConditionKind::Base | ConditionKind::Multiple => Ok(false),
        ConditionKind::Mission => {
            declarations(vm, condition)?;
            let consumer = {
                let k = kernel(vm)?;
                let k = borrow(&k)?;
                k.processes.get(&pid).map(|p| p.consumer)
            };
            let Some(consumer) = consumer else {
                return Ok(false);
            };
            let (client, tracker_ref) = tracker(vm, consumer)?;
            if client {
                return Ok(false);
            }
            let Some(tracker_obj) = tracker_ref else {
                return Ok(false);
            };
            if !resident(vm, tracker_obj)? {
                return Err(not_read(TRACKER_NOT_LOADED));
            }
            let Some(mission) = object(vm, condition, "LinkedMission")? else {
                return Ok(false);
            };
            if let Some(objective) = is_per_instance_condition(vm, condition)? {
                let Some(bit) = eval_objective_bit(vm, consumer)? else {
                    // Consumer does not implement IMissionObjective -> Evaluate returns false (#870 §2.4).
                    return Ok(false);
                };
                return per_instance_verdict_with_bit(vm, condition, tracker_obj, mission, objective, bit);
            }
            standard_verdict(vm, condition)
        }
    }
}

/// `BeforeEnable(handle, record)` on a sequence's top-level `CustomEnableCondition` (#870 §2.2, §2.3, §2.5).
/// Returns `Ok(true)` to VETO enabling, `Ok(false)` to allow.
pub(super) fn before_enable(
    vm: &mut Vm,
    pid: i32,
    path: &str,
    seq: usize,
    condition: ObjRef,
) -> Result<bool, VmError> {
    let mut visited = Vec::new();
    before_enable_inner(vm, pid, path, seq, condition, &mut visited)
}

fn before_enable_inner(
    vm: &mut Vm,
    pid: i32,
    path: &str,
    seq: usize,
    condition: ObjRef,
    visited: &mut Vec<ObjRef>,
) -> Result<bool, VmError> {
    if visited.contains(&condition) || visited.len() >= MAX_CONDITION_DEPTH {
        return Err(script("cyclic CustomEnableCondition hierarchy".to_string()));
    }
    if !resident(vm, condition)? {
        return Err(not_read(naming(vm, CONDITION_NOT_LOADED, condition)));
    }
    match classify_condition(vm, condition)? {
        ConditionKind::Base => Ok(false),
        ConditionKind::Mission => {
            run_waypoint_hook(vm, pid, condition, "BeforeEnable")?;
            Ok(false)
        }
        ConditionKind::Multiple => {
            let (children, op) = multi_declarations(vm, condition)?;
            if op == MultiOp::And {
                for child in children.iter().flatten() {
                    if is_linked_to(vm, *child, pid, path, seq)?
                        && !evaluate_condition(vm, *child, pid, path, seq)?
                    {
                        return Ok(true);
                    }
                }
            }
            visited.push(condition);
            let res: Result<bool, VmError> = (|| {
                for child in children.into_iter().flatten() {
                    if is_linked_to(vm, child, pid, path, seq)? {
                        let _ = before_enable_inner(vm, pid, path, seq, child, visited)?;
                    }
                }
                Ok(false)
            })();
            visited.pop();
            res
        }
    }
}

/// `BeforeDisable(handle, record)` on a sequence's top-level `CustomEnableCondition` (#870 §2.2, §2.3, §2.5).
/// Returns `Ok(true)` to VETO disabling, `Ok(false)` to allow.
pub(super) fn before_disable(
    vm: &mut Vm,
    pid: i32,
    path: &str,
    seq: usize,
    condition: ObjRef,
) -> Result<bool, VmError> {
    let mut visited = Vec::new();
    before_disable_inner(vm, pid, path, seq, condition, &mut visited)
}

fn before_disable_inner(
    vm: &mut Vm,
    pid: i32,
    path: &str,
    seq: usize,
    condition: ObjRef,
    visited: &mut Vec<ObjRef>,
) -> Result<bool, VmError> {
    if visited.contains(&condition) || visited.len() >= MAX_CONDITION_DEPTH {
        return Err(script("cyclic CustomEnableCondition hierarchy".to_string()));
    }
    if !resident(vm, condition)? {
        return Err(not_read(naming(vm, CONDITION_NOT_LOADED, condition)));
    }
    match classify_condition(vm, condition)? {
        ConditionKind::Base => Ok(false),
        ConditionKind::Mission => {
            run_waypoint_hook(vm, pid, condition, "BeforeDisable")?;
            Ok(false)
        }
        ConditionKind::Multiple => {
            let (children, op) = multi_declarations(vm, condition)?;
            if op == MultiOp::Or {
                for child in children.iter().flatten() {
                    if is_linked_to(vm, *child, pid, path, seq)?
                        && evaluate_condition(vm, *child, pid, path, seq)?
                    {
                        return Ok(true);
                    }
                }
            }
            visited.push(condition);
            let res: Result<bool, VmError> = (|| {
                for child in children.into_iter().flatten() {
                    if is_linked_to(vm, child, pid, path, seq)? {
                        let _ = before_disable_inner(vm, pid, path, seq, child, visited)?;
                    }
                }
                Ok(false)
            })();
            visited.pop();
            res
        }
    }
}

/// `AlreadyEnabled(handle)` on a sequence's top-level `CustomEnableCondition` (#870 §2.2, §2.3, §2.5).
pub(super) fn already_enabled(vm: &mut Vm, pid: i32, condition: ObjRef) -> Result<(), VmError> {
    if !resident(vm, condition)? {
        return Err(not_read(naming(vm, CONDITION_NOT_LOADED, condition)));
    }
    match classify_condition(vm, condition)? {
        ConditionKind::Base | ConditionKind::Multiple => Ok(()),
        ConditionKind::Mission => run_waypoint_hook(vm, pid, condition, "AlreadyEnabled"),
    }
}

/// Recursively preflights one condition (Base, Mission, or MultipleConditions), appending leaf actions in child order.
#[allow(clippy::too_many_arguments)]
fn plan_condition(
    vm: &Vm,
    consumer: ObjRef,
    condition: ObjRef,
    on_spawn: bool,
    in_multi: bool,
    world: &mut Option<(bool, Option<ObjRef>)>,
    planned: &mut Vec<(ObjRef, bool)>,
    visited: &mut Vec<ObjRef>,
    out_leaves: &mut Vec<PlannedLeaf>,
) -> Result<(), VmError> {
    if visited.contains(&condition) || visited.len() >= MAX_CONDITION_DEPTH {
        return Err(script("cyclic CustomEnableCondition hierarchy".to_string()));
    }
    if !resident(vm, condition)? {
        return Err(not_read(naming(vm, CONDITION_NOT_LOADED, condition)));
    }
    match classify_condition(vm, condition)? {
        ConditionKind::Base => {
            planned.push((condition, on_spawn));
            out_leaves.push(PlannedLeaf {
                condition,
                step: LeafStep::Link,
            });
            Ok(())
        }
        ConditionKind::Multiple => {
            let (children, op) = multi_declarations(vm, condition)?;
            let start = out_leaves.len();
            visited.push(condition);
            for child in children.into_iter().flatten() {
                plan_condition(
                    vm,
                    consumer,
                    child,
                    on_spawn,
                    true,
                    world,
                    planned,
                    visited,
                    out_leaves,
                )?;
            }
            visited.pop();
            if !in_multi {
                // Top-level MultipleConditions: check child waypoint hooks only when a transition will not be vetoed.
                let slice = &out_leaves[start..];
                let any_true = slice.iter().any(|l| matches!(l.step, LeafStep::Register { verdict: true, .. }));
                let any_false = slice.iter().any(|l| matches!(l.step, LeafStep::Register { verdict: false, .. }));
                let all_linked_true = !slice.is_empty()
                    && slice.iter().all(|l| match l.step {
                        LeafStep::Nothing => true,
                        LeafStep::Register { verdict, .. } => verdict,
                        LeafStep::Link => false,
                    });
                let all_linked_false = slice.iter().all(|l| match l.step {
                    LeafStep::Nothing => true,
                    LeafStep::Register { verdict, .. } => !verdict,
                    LeafStep::Link => true,
                });
                let can_enable = match op {
                    MultiOp::And => !on_spawn && any_true && all_linked_true,
                    MultiOp::Or | MultiOp::Other => !on_spawn && any_true,
                };
                let can_disable = match op {
                    MultiOp::Or => on_spawn && any_false && all_linked_false,
                    MultiOp::And | MultiOp::Other => on_spawn && any_false,
                };
                if can_enable || can_disable {
                    for leaf in slice {
                        if leaf.step != LeafStep::Nothing {
                            check_waypoint_for_condition(vm, leaf.condition, true)?;
                        }
                    }
                }
            }
            Ok(())
        }
        ConditionKind::Mission => {
            declarations(vm, condition)?;
            let (client, tracker_ref) = match *world {
                Some(w) => w,
                None => {
                    let w = tracker(vm, consumer)?;
                    *world = Some(w);
                    w
                }
            };
            if client || boolean(vm, condition, "bInstanced")? {
                out_leaves.push(PlannedLeaf {
                    condition,
                    step: LeafStep::Nothing,
                });
                return Ok(());
            }
            let link_only = |planned: &mut Vec<(ObjRef, bool)>, out_leaves: &mut Vec<PlannedLeaf>| {
                planned.push((condition, on_spawn));
                out_leaves.push(PlannedLeaf {
                    condition,
                    step: LeafStep::Link,
                });
            };
            let Some(tracker_obj) = tracker_ref else {
                link_only(planned, out_leaves);
                return Ok(());
            };
            if !resident(vm, tracker_obj)? {
                return Err(not_read(TRACKER_NOT_LOADED));
            }
            let Some(mission) = object(vm, condition, "LinkedMission")? else {
                link_only(planned, out_leaves);
                return Ok(());
            };
            if !is_authority(vm, tracker_obj)? {
                link_only(planned, out_leaves);
                return Ok(());
            }
            let per_instance_obj = is_per_instance_condition(vm, condition)?;
            let (per_instance, v) = if let Some(obj) = per_instance_obj {
                // Validate IMissionObjective & MissionTracker.MissionList read-only in preflight.
                let bit_opt = preflight_objective_bit(vm, consumer)?;
                let v = match bit_opt {
                    Some(bit) => per_instance_verdict_with_bit(vm, condition, tracker_obj, mission, obj, bit)?,
                    None => {
                        // Consumer does not implement IMissionObjective -> skipped on reaction, but still check
                        // MissionConditions service presence so store_decision runs cleanly.
                        false
                    }
                };
                (true, v)
            } else {
                (false, standard_verdict(vm, condition)?)
            };
            let store = store_decision(vm, mission)?;
            if store
                && let Some(cell) = vm.service::<MissionConditions>()
                && cell.try_borrow_mut().is_err()
            {
                return Err(VmError::ServiceBorrowed("MissionConditions"));
            }
            let mission_path = mission_key(vm, mission)?;
            let existing = linked_states(vm, condition)?;
            let mut known: Vec<bool> = existing.iter().map(|(_, s)| *s).collect();
            known.extend(
                planned
                    .iter()
                    .filter(|(c, _)| *c == condition)
                    .map(|(_, s)| *s),
            );
            known.push(on_spawn);
            if !in_multi {
                let would_trigger = if per_instance {
                    preflight_objective_bit(vm, consumer)?.is_some()
                        && (known.iter().any(|&s| s != v) || v)
                } else {
                    known.iter().any(|&s| s != v) || v
                };
                check_waypoint_for_condition(vm, condition, would_trigger)?;
            }
            planned.push((condition, v));
            out_leaves.push(PlannedLeaf {
                condition,
                step: LeafStep::Register {
                    mission: mission_path,
                    mission_obj: mission,
                    tracker: tracker_obj,
                    per_instance,
                    verdict: v,
                    store,
                },
            });
            Ok(())
        }
    }
}

/// The plan of `definition`'s pass 2 on `consumer` (module documentation), read only. `definition` must be resident
/// (its raw `BehaviorSequences` are read).
pub(super) fn plan(vm: &Vm, consumer: ObjRef, definition: ObjRef) -> Result<Vec<Planned>, VmError> {
    let class = vm.space.heap.get(definition)?.class;
    if !vm.space.classes.get_layout(class).is_some_and(|l| l.is_defined()) {
        return Err(not_read_870(naming(
            vm,
            "pass 2 of IntializeBehaviorProviderForConsumer: provider definition class layout is not defined (a load is a write)",
            definition,
        )));
    }
    let sequences = match vm.space.prop(class, "BehaviorSequences") {
        Some(p) => {
            if !vm.space.classes.decl(p).is_some_and(|d| d.array_dim == 1) {
                return Err(script(format!(
                    "{}.BehaviorSequences is not a scalar property (array_dim != 1)",
                    provider::class_path_of(vm, definition).unwrap_or_default()
                )));
            }
            require_prop_not_skipped(vm, definition, p, "BehaviorSequences")?;
            match vm.space.read(definition, PropAddr::scalar(p))? {
                Value::Array(items) => items.as_ref().clone(),
                _ => Vec::new(),
            }
        }
        None => Vec::new(),
    };
    let mut out = Vec::new();
    let mut planned: Vec<(ObjRef, bool)> = Vec::new();
    let mut world: Option<(bool, Option<ObjRef>)> = None;
    for (seq, item) in sequences.iter().enumerate() {
        let Some(Value::Object(Some(condition))) =
            provider::field(&vm.space, item, "CustomEnableCondition")
        else {
            continue;
        };
        let condition = *condition;
        let on_spawn = provider::field(&vm.space, item, "bEnabledOnSpawn")
            .is_none_or(|v| v.truth(&vm.space.names));
        let mut leaves = Vec::new();
        let mut visited = Vec::new();
        plan_condition(
            vm,
            consumer,
            condition,
            on_spawn,
            false,
            &mut world,
            &mut planned,
            &mut visited,
            &mut leaves,
        )?;
        out.push(Planned { seq, leaves });
    }
    Ok(out)
}

/// The service's identity of `mission`: its stock path, the identity the verdict compares. A run-time object is keyed
/// by its own name, marked so it meets no package path.
pub fn mission_key(vm: &Vm, mission: ObjRef) -> Result<String, VmError> {
    let path = provider::stock_path(vm, mission).map_err(to_vm)?;
    if !path.is_empty() {
        return Ok(path);
    }
    let name = vm.space.heap.get(mission)?.name;
    Ok(format!("(run time) {}", vm.space.names.text(name)))
}

/// Applies `condition`'s verdict to every record in `condition`'s linked list, routing every transition through the
/// kernel's shared `set_sequence_enabled_checked` (so top-level `MultipleConditions` `BeforeEnable` / `BeforeDisable`
/// veto hooks, `bCreateWaypoint` hooks, and replicated snapshot mirroring always run).
fn react(
    vm: &mut Vm,
    condition: ObjRef,
    per_instance_ctx: Option<(ObjRef, ObjRef, ObjRef)>,
    standard_v: bool,
    mutated: Option<&mut bool>,
) -> Result<(), VmError> {
    let records = {
        let k = kernel(vm)?;
        let k = borrow(&k)?;
        k.condition_links
            .get(&condition)
            .cloned()
            .unwrap_or_default()
    };
    let mut mutated = mutated;
    for r in records {
        let found = {
            let k = kernel(vm)?;
            let k = borrow(&k)?;
            k.processes.get(&r.pid).and_then(|p| {
                p.providers
                    .iter()
                    .position(|b| b.path == r.path)
                    .map(|slot| (p.consumer, slot))
            })
        };
        let Some((consumer, slot)) = found else {
            continue;
        };
        let desired = if let Some((tracker_obj, mission_obj, objective_obj)) = per_instance_ctx {
            let Some(bit) = eval_objective_bit(vm, consumer)? else {
                // Consumer does not implement IMissionObjective -> skip without enabling or disabling (#870 §2.4).
                continue;
            };
            per_instance_verdict_with_bit(vm, condition, tracker_obj, mission_obj, objective_obj, bit)?
        } else {
            standard_v
        };
        set_sequence_enabled_checked(vm, r.pid, slot, r.seq, desired)?;
        if let Some(flag) = mutated.as_deref_mut() {
            *flag = true;
        }
    }
    Ok(())
}

/// The commit of `planned` for provider `path` on process `pid`, after pass 1.
/// Runs all `Link` steps first per sequence (matching `MultipleConditions::Link` linking all children before
/// `AfterLink` runs each linked child's `AfterLink`!), then runs each linked child's `AfterLink` (react + store).
pub(super) fn commit(
    vm: &mut Vm,
    pid: i32,
    path: &str,
    planned: &[Planned],
) -> Result<(), VmError> {
    for seq_plan in planned {
        // Step A (Link): link every non-Nothing leaf for this sequence before running any leaf's AfterLink
        // (crucial for BehaviorSequenceEnableByMultipleConditions so all children are linked before BeforeEnable/BeforeDisable!).
        for leaf in &seq_plan.leaves {
            if leaf.step == LeafStep::Nothing {
                continue;
            }
            let k = kernel(vm)?;
            let mut k = borrow(&k)?;
            let record = Record {
                pid,
                path: path.to_string(),
                seq: seq_plan.seq,
            };
            let list = k.condition_links.entry(leaf.condition).or_default();
            if !list.contains(&record) {
                list.push(record);
            }
        }
        // Step C + B (AfterLink): react and store for each Register leaf in child order.
        for leaf in &seq_plan.leaves {
            let LeafStep::Register {
                mission,
                mission_obj,
                tracker: tracker_obj,
                per_instance,
                verdict,
                store,
            } = &leaf.step
            else {
                continue;
            };
            let pi_ctx = if *per_instance {
                object(vm, leaf.condition, "LinkedObjective")?
                    .map(|obj| (*tracker_obj, *mission_obj, obj))
            } else {
                None
            };
            react(vm, leaf.condition, pi_ctx, *verdict, None)?;
            if *store
                && let Some(cell) = vm.service::<MissionConditions>()
            {
                cell.try_borrow_mut()
                    .map_err(|_| VmError::ServiceBorrowed("MissionConditions"))?
                    .store(mission, leaf.condition);
            }
        }
    }
    Ok(())
}

/// Removes `(pid, path)` from `condition_links` (and, for `MultipleConditions`, every child's links).
pub(super) fn unlink_provider(k: &mut super::Kernel, pid: i32, path: &str) {
    for records in k.condition_links.values_mut() {
        records.retain(|r| !(r.pid == pid && r.path == path));
    }
}

/// Re-evaluates every kernel-registered condition stored under the mission whose stock path is `mission`, in
/// registration order: resolves per-instance objectives (`IMissionObjective.GetObjectiveBit()` + `IsObjectiveBitSet`)
/// or standard mission verdicts, routes transitions through `set_sequence_enabled_checked` (so `MultipleConditions`
/// `BeforeEnable`/`BeforeDisable` and `bCreateWaypoint` hooks run), and returns any typed refusal.
pub fn reevaluate_conditions(vm: &mut Vm, mission: &str) -> Result<(), VmError> {
    let marks = |vm: &Vm| {
        (vm.space.heap.committed_writes(), vm.rng.draws(), vm.defs.load_transitions(), vm.class_code_loads())
    };
    let before = marks(vm);
    let mut mutated = false;
    let res = reevaluate_conditions_inner(vm, mission, &mut mutated);
    match res {
        Err(VmError::NotYet(n)) if mutated || marks(vm) != before => Err(n.after_partial_writes().into()),
        other => other,
    }
}

fn reevaluate_conditions_inner(vm: &mut Vm, mission: &str, mutated: &mut bool) -> Result<(), VmError> {
    let stored = match vm.service::<MissionConditions>() {
        None => return Ok(()),
        Some(cell) => cell
            .try_borrow()
            .map_err(|_| VmError::ServiceBorrowed("MissionConditions"))?
            .stored_under(mission),
    };
    for condition in stored {
        if !resident(vm, condition)? {
            return Err(not_read(naming(vm, CONDITION_NOT_LOADED, condition)));
        }
        declarations(vm, condition)?;
        let per_instance_obj = is_per_instance_condition(vm, condition)?;
        if let Some(objective_obj) = per_instance_obj {
            let Some(mission_obj) = object(vm, condition, "LinkedMission")? else {
                continue;
            };
            let records = {
                let k = kernel(vm)?;
                let k = borrow(&k)?;
                k.condition_links
                    .get(&condition)
                    .cloned()
                    .unwrap_or_default()
            };
            for r in records {
                let found = {
                    let k = kernel(vm)?;
                    let k = borrow(&k)?;
                    k.processes.get(&r.pid).and_then(|p| {
                        p.providers
                            .iter()
                            .position(|b| b.path == r.path)
                            .map(|slot| (p.consumer, slot))
                    })
                };
                let Some((consumer, slot)) = found else {
                    continue;
                };
                let (client, tracker_ref) = tracker(vm, consumer)?;
                if client {
                    continue;
                }
                let Some(tracker_obj) = tracker_ref else {
                    continue;
                };
                if !resident(vm, tracker_obj)? {
                    return Err(not_read(TRACKER_NOT_LOADED));
                }
                let Some(bit) = eval_objective_bit(vm, consumer)? else {
                    continue;
                };
                let desired =
                    per_instance_verdict_with_bit(vm, condition, tracker_obj, mission_obj, objective_obj, bit)?;
                set_sequence_enabled_checked(vm, r.pid, slot, r.seq, desired)?;
                *mutated = true;
            }
        } else {
            let v = standard_verdict(vm, condition)?;
            let existing = linked_states(vm, condition)?;
            check_waypoint_for_condition(vm, condition, existing.iter().any(|(_, s)| *s != v))?;
            react(vm, condition, None, v, Some(mutated))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod array_dim_tests {
    use super::*;
    use ow_attr::AttributeSystem;
    use ow_core::ParityMode;
    use ow_defs::DefStore;
    use ow_object::heap::{ObjectSpace, Origin};
    use ow_object::layout::PropertyDecl;
    use std::rc::Rc;

    #[test]
    fn plan_rejects_static_array_behavior_sequences_write_free() {
        let mut space = ObjectSpace::new();
        let obj_cls = space.classes.define("Core.Object", None, vec![]).unwrap();
        let mut seq_decl = PropertyDecl::new(
            space.names.intern("BehaviorSequences"),
            PropKind::Array(Box::new(PropKind::Int)),
        );
        seq_decl.array_dim = 2;
        let bad_def_cls = space
            .classes
            .define("Test.StaticBehaviorProviderDef", Some(obj_cls), vec![seq_decl])
            .unwrap();
        let consumer = space.alloc(obj_cls, "Consumer", None, Origin::Runtime).unwrap();
        let def = space.alloc(bad_def_cls, "BadDef", None, Origin::Runtime).unwrap();
        let vm = Vm::new(
            space,
            DefStore::new_empty(),
            Rc::new(AttributeSystem::new_empty()),
            ParityMode::Off,
        );
        let before = vm.space.heap.committed_writes();
        match plan(&vm, consumer, def) {
            Err(VmError::Script { message, .. }) => assert!(message.contains("BehaviorSequences"), "{message}"),
            other => panic!("expected VmError::Script for static-array BehaviorSequences, got {other:?}"),
        }
        assert_eq!(vm.space.heap.committed_writes(), before, "static-array refusal must be write-free");
    }

    #[test]
    fn check_waypoint_tree_rejects_cycles_and_dedups_diamond_dags() {
        let mut space = ObjectSpace::new();
        let obj_cls = space.classes.define("Core.Object", None, vec![]).unwrap();
        let base_cond_cls = space
            .classes
            .define(BASE_CONDITION_CLASS, Some(obj_cls), vec![])
            .unwrap();
        let enable_decl = PropertyDecl::new(
            space.names.intern("EnableConditions"),
            PropKind::Array(Box::new(PropKind::Object { class: base_cond_cls })),
        );
        let op_enum = space
            .classes
            .define_enum("GearboxFramework.EMultipleConditionLogic", vec![
                space.names.intern("EMCL_OR"),
                space.names.intern("EMCL_AND"),
            ])
            .unwrap();
        let op_decl = PropertyDecl::new(
            space.names.intern("Operator"),
            PropKind::Byte { enum_: Some(op_enum) },
        );
        let multi_cls = space
            .classes
            .define(MULTI_CONDITION_CLASS, Some(base_cond_cls), vec![enable_decl, op_decl])
            .unwrap();

        let leaf = space.alloc(base_cond_cls, "Leaf", None, Origin::Runtime).unwrap();
        let mid_a = space.alloc(multi_cls, "MidA", None, Origin::Runtime).unwrap();
        let mid_b = space.alloc(multi_cls, "MidB", None, Origin::Runtime).unwrap();
        let root = space.alloc(multi_cls, "Root", None, Origin::Runtime).unwrap();
        let ec = space.prop(multi_cls, "EnableConditions").unwrap();

        // Diamond DAG: root -> [mid_a, mid_b], mid_a -> [leaf], mid_b -> [leaf].
        space
            .write(mid_a, PropAddr::scalar(ec), Value::Array(Rc::new(vec![Value::Object(Some(leaf))])))
            .unwrap();
        space
            .write(mid_b, PropAddr::scalar(ec), Value::Array(Rc::new(vec![Value::Object(Some(leaf))])))
            .unwrap();
        space
            .write(
                root,
                PropAddr::scalar(ec),
                Value::Array(Rc::new(vec![Value::Object(Some(mid_a)), Value::Object(Some(mid_b))])),
            )
            .unwrap();
        let vm = Vm::new(
            space,
            DefStore::new_empty(),
            Rc::new(AttributeSystem::new_empty()),
            ParityMode::Off,
        );
        check_waypoint_tree(&vm, root, true, 0).expect("diamond DAG must succeed");

        // Now introduce a cycle: root -> mid_a -> root.
        let mut vm = vm;
        vm.space
            .write(mid_a, PropAddr::scalar(ec), Value::Array(Rc::new(vec![Value::Object(Some(root))])))
            .unwrap();
        match check_waypoint_tree(&vm, root, true, 0) {
            Err(VmError::Script { message, .. }) => {
                assert!(message.contains("cyclic CustomEnableCondition"), "{message}");
            }
            other => panic!("expected cyclic error, got {other:?}"),
        }
    }
}
