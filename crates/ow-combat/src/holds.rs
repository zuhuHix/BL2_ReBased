//! Owner: lane FIX-AIHOLD-NATIVES. The AI component's movement, demigod, god and dialog hold natives in Off, and the
//! hold behavior's run on its contexts. AI-assisted (Claude Code). Decision 2026-11-16-83.
//!
//! **Clean room.** Implemented from `docs/verification/NATIVE_AI_HOLDS.md` alone, by a lane that did not read these
//! natives (the analyst was lane FIX-AIHOLD, decision 2026-11-16-74). Every rule is **UNVERIFIED** in the running game.
//!
//! **Why here.** `ow-ai` owns the AI component's natives (`ow_ai::awareness::holds::Pack` registers these), but
//! `ow-combat`'s pawns reach the demigod kind through their script (`IsDemigodMode`), and `ow-combat` sits below
//! `ow-ai`, so the rule lives here and both crates' packs bind it: [`crate::hit::Pack`] and `ow-ai`'s pack.
//!
//! **The kinds** ([`register`], Off only). Each kind keeps its own `AIHoldData` array of (`HoldName`, `Tag`) pairs on
//! the component ([`KINDS`]); the base and target kinds are `ow-ai`'s (part 2, `ow_ai::awareness::actions`), and this
//! is the same rule on the other four lists:
//! - `Hold<Kind>(HoldName, Tag)`: a None tag does nothing; a pair already in the list does nothing; otherwise the pair
//!   is appended at the end;
//! - `Release<Kind>(HoldName, Tag)`: a None tag does nothing; a pair not in the list does nothing; otherwise the pair
//!   is removed. Whether the entries after it keep their order is not read, so removing a pair that is not the last
//!   entry is `NotYet { NotRead }`, with the list left as it was;
//! - `<Kind>OnHold()`: whether the list has an entry.
//!
//! **Movement side effect.** A new pair is appended first. With a non-null Owner the owner's virtual controller
//! lookup and the vector constant remain unresolved, so the call then returns NotYet without changing motion. That
//! NotYet follows the append, so it is terminal: prefixed [`PARTIAL_WRITES`], its kind kept (review r1 of #456).
//! With no owner there is no motion side effect. A duplicate returns before this lookup.
//!
//! **Which components.** An exact `AIComponent`, and an exact `WillowAIComponent`: the note's second reading
//! (NATIVE_AI_HOLDS.md, read 2026-11-19 by lane LINK-1-NEXT; implemented by lane FIX-AI-HOLDS-SUBCLASS, decision
//! 2026-11-19-43) found that `WillowAIComponent` keeps `AIComponent`'s routines for the movement, demigod, god and
//! dialog kinds (and the target kind, `ow-ai`'s), replacing only the base kind. Any other subclass's table was not
//! read: `NotYet { NotRead }`, as before. Damage-reader behavior is not proven.
//!
//! **`GearboxMind.GetAIComponent`** (lane IMPL-GEARBOXMIND-GETAICOMPONENT, decision 2026-11-19-210), coded from
//! `docs/verification/NATIVE_GEARBOXMIND_GETAICOMPONENT.md` alone (the note as final at 660d0b32; clean room: lane
//! ANALYST-GEARBOXMIND-GETAICOMPONENT wrote it). In Off it is [`get_ai_component`]: the mind's own `AIComponent`, read
//! by name and returned as it is, None included. It writes, loads and draws nothing, and the returned handle is not
//! loaded either. UNVERIFIED in the running game.
//!
//! **A pawn context** (lane IMPL-PAWN-AI-INTERFACE, decision 2026-11-19-62): in Off the script's `QueryInterface`
//! answers by `Pawn`'s rule ([`crate::pawn_interface`], registered here), so the hold behavior runs on a pawn when the
//! rule gives an answer or none, and stops at the rule's `NotYet` (a controller, a vehicle's controller or a mesh whose
//! own answer is not read). In Off every context's question is asked before any script runs
//! ([`apply_hold_behavior`]), so such a refusal leaves every hold list as it was; a script's own refusal after an
//! earlier context's script ran is terminal. Reference keeps its per-context order.
//!
//! **Reference** (R3) binds none of this: `crate::hit` keeps the C++ stand-ins there (the demigod hold as a list of
//! reasons, `GetAIComponent` as the mind's property, the pawn-to-mind context). The Off answer of `GetAIComponent`
//! gives the same value as that stand-in for a mind with its own component.

use std::rc::Rc;

use ow_core::{NotYet, ParityMode};
use ow_object::ids::ObjRef;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, NativeFn, Vm};
use ow_vm::error::VmError;

use crate::hit::access::{class_name, field, get, is_a, object, set, set_field};
use crate::hit::{bind, call_method};

/// The analyst note of the hold kinds and of the pawn question.
pub const RECORD_HOLDS: &str = "docs/verification/NATIVE_AI_HOLDS.md";

/// The four kinds: the natives' kind word and the component's list of `AIHoldData` pairs.
pub const KINDS: [(&str, &str); 4] = [
    ("Movement", "MovementHolds"),
    ("Demigod", "DemigodHolds"),
    ("God", "GodHolds"),
    ("Dialog", "DialogHolds"),
];

/// The class whose script natives these are.
pub const COMPONENT: &str = "GearboxFramework.AIComponent";

/// The subclass that keeps these four kinds' routines (NATIVE_AI_HOLDS.md, read 2026-11-19).
pub const WILLOW_COMPONENT: &str = "WillowGame.WillowAIComponent";

/// The three cooked-package subclasses of `WillowAIComponent` confirmed to inherit every hold virtual unchanged
/// (`docs/verification/NATIVE_STATUS_EFFECTS_APPLY_AND_PHASELOCK.md` section 4, decision `2026-12-04-17`; UNVERIFIED
/// in game). Unknown subclasses outside this list remain refused as `NotRead`.
pub const WILLOW_COMPONENT_SUBCLASSES: [&str; 3] = [
    "WillowGame.WillowAIBlackboardComponent",
    "WillowGame.WillowAIDenComponent",
    "WillowGame.WillowAIEncounterComponent",
];

/// The mind's script native, answered in Off by [`get_ai_component`].
pub const GET_AI_COMPONENT: &str = "GearboxFramework.GearboxMind.GetAIComponent";

/// The analyst note of [`get_ai_component`].
pub const RECORD_GET_AI_COMPONENT: &str = "docs/verification/NATIVE_GEARBOXMIND_GETAICOMPONENT.md";

/// The class the native belongs to.
pub const MIND: &str = "GearboxFramework.GearboxMind";

/// The refusal for a mind whose `AIComponent` is a class default's template component (the note's text).
pub const TEMPLATE_COMPONENT: &str =
    "GearboxMind.GetAIComponent: the mind's AIComponent is its class default's template, not an instance";

/// `WillowAIComponent.PhaseLockOnHold()` (NATIVE_WILLOWAICOMPONENT_QUERYINTERFACE.md section 2; lane
/// IMPL-WILLOWAICOMPONENT-QUERYINTERFACE; extended to the three verified subclasses by lane
/// IMPL-PHASELOCK-TARGETING-AND-HOLDS).
pub const PHASE_LOCK_ON_HOLD: &str = "WillowGame.WillowAIComponent.PhaseLockOnHold";
/// `WillowAIComponent.HoldPhaseLock(name HoldName, Object Tag)` (`NATIVE_STATUS_EFFECTS_APPLY_AND_PHASELOCK.md` section 4,
/// `NATIVE_WILLOWAICOMPONENT_QUERYINTERFACE.md` section 2).
pub const HOLD_PHASE_LOCK: &str = "WillowGame.WillowAIComponent.HoldPhaseLock";
/// `WillowAIComponent.ReleasePhaseLock(name HoldName, Object Tag)` (`NATIVE_STATUS_EFFECTS_APPLY_AND_PHASELOCK.md` section 4,
/// `NATIVE_WILLOWAICOMPONENT_QUERYINTERFACE.md` section 2).
pub const RELEASE_PHASE_LOCK: &str = "WillowGame.WillowAIComponent.ReleasePhaseLock";
/// `WillowAIComponent.HeadLookOnHold()` (`NATIVE_STATUS_EFFECTS_APPLY_AND_PHASELOCK.md` section 4).
pub const HEAD_LOOK_ON_HOLD: &str = "WillowGame.WillowAIComponent.HeadLookOnHold";

fn is_admitted_willow_component(vm: &Vm, class: ow_object::ids::ClassId) -> bool {
    if vm.space.classes.by_path(WILLOW_COMPONENT) == Some(class) {
        return true;
    }
    WILLOW_COMPONENT_SUBCLASSES
        .iter()
        .any(|p| vm.space.classes.by_path(p) == Some(class))
}

fn error(message: String) -> VmError {
    VmError::Script {
        function: "ai holds".to_string(),
        message,
    }
}

/// Binds the four kinds' twelve natives, [`PHASE_LOCK_ON_HOLD`], [`GET_AI_COMPONENT`] ([`get_ai_component`]) and
/// the pawn `QueryInterface` rule
/// ([`crate::pawn_interface::register`]) in Off; nothing under Reference. A key another pack bound first keeps its
/// binding.
pub fn register(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    crate::pawn_interface::register(vm)?;
    for (kind, list) in KINDS {
        bind(vm, &format!("{COMPONENT}.Hold{kind}"), hold(list, kind == "Movement"))?;
        bind(vm, &format!("{COMPONENT}.Release{kind}"), release(list))?;
        bind(vm, &format!("{COMPONENT}.{kind}OnHold"), on_hold(list))?;
    }
    bind(vm, PHASE_LOCK_ON_HOLD, Rc::new(phase_lock_on_hold))?;
    bind(vm, HOLD_PHASE_LOCK, Rc::new(hold_phase_lock))?;
    bind(vm, RELEASE_PHASE_LOCK, Rc::new(release_phase_lock))?;
    bind(vm, HEAD_LOOK_ON_HOLD, Rc::new(head_look_on_hold))?;
    bind(vm, GET_AI_COMPONENT, Rc::new(get_ai_component))
}

/// `GearboxMind.GetAIComponent()` in Off (NATIVE_GEARBOXMIND_GETAICOMPONENT.md section 3, the note as final at
/// 660d0b32): [`mind_ai_component`] on the receiver. No receiver is a `VmError::Script`.
pub fn get_ai_component(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let this = c.this.ok_or_else(|| VmError::Script {
        function: GET_AI_COMPONENT.to_string(),
        message: "called with no mind".to_string(),
    })?;
    Ok(Value::Object(mind_ai_component(c.vm, this)?))
}

/// The mind's own `AIComponent`, as it is (component handle or None), with the note's checks in its order. It writes,
/// loads and draws nothing; the returned handle is not loaded either. `WillowMind` and any other subclass answer the
/// same.
/// 1. The receiver's class must be `GearboxMind` or a subclass, from the class table alone (`by_path`; a class not in
///    the table counts as not one): otherwise a `VmError::Script`.
/// 2. A receiver that is itself an unloaded definition handle (`vm.defs.is_unloaded`, a read): `NotYet { NotRead }`,
///    not loaded first.
/// 3. The field is read with `vm.space.prop` and `vm.space.read`, never `hit::access::get`, which loads. A class that
///    declares no `AIComponent`, or a value that is not an object: `VmError::Script`.
/// 4. A template component ([`is_template_component`]): `NotYet { NotRead }` ([`TEMPLATE_COMPONENT`]). A hold written
///    to it would land on the shared template; this is the port's choice, not the native's.
pub fn mind_ai_component(vm: &Vm, mind: ObjRef) -> Result<Option<ObjRef>, VmError> {
    let fail = |message: String| VmError::Script {
        function: GET_AI_COMPONENT.to_string(),
        message,
    };
    let class = vm.space.heap.get(mind)?.class;
    let base = vm.space.classes.by_path(MIND);
    if !base.is_some_and(|m| vm.space.classes.is_child_of(class, m)) {
        return Err(fail(format!("{} is not a GearboxMind", ow_attr::eval::class_path(&vm.space, mind))));
    }
    if vm.defs.is_unloaded(&vm.space, mind) {
        return Err(NotYet::not_read(
            format!(
                "GearboxMind.GetAIComponent: the mind {} is an unloaded definition handle (reading its AIComponent \
                 would load it)",
                ow_behavior::provider::object_name(vm, mind).unwrap_or_default()
            ),
            RECORD_GET_AI_COMPONENT,
        )
        .into());
    }
    let Some(p) = vm.space.prop(class, "AIComponent") else {
        return Err(fail(format!("{} declares no AIComponent", ow_attr::eval::class_path(&vm.space, mind))));
    };
    let component = match vm.space.read(mind, ow_object::ids::PropAddr::scalar(p))? {
        Value::Object(r) => *r,
        other => return Err(fail(format!("AIComponent holds {}, not an object", other.kind_name()))),
    };
    if let Some(comp) = component
        && is_template_component(vm, comp)?
    {
        return Err(NotYet::not_read(TEMPLATE_COMPONENT, RECORD_GET_AI_COMPONENT).into());
    }
    Ok(component)
}

/// Whether `component` is a class default's template component (the note's template test). It reads only the heap,
/// never the definition store: the component's own `outer` is a class default when that outer's origin is
/// `Origin::Default` (the heap's mark for a class default object) or its name starts with `Default__` (a class
/// default that came in as a package export). A component with no outer, or an outer that is neither, is not a
/// template. An unloaded stand-in is judged by its own heap record the same way, and it is not loaded.
pub fn is_template_component(vm: &Vm, component: ObjRef) -> Result<bool, VmError> {
    let Some(outer) = vm.space.heap.get(component)?.outer else {
        return Ok(false);
    };
    let o = vm.space.heap.get(outer)?;
    Ok(matches!(o.origin, ow_object::heap::Origin::Default { .. })
        || vm.space.names.text(o.name).starts_with("Default__"))
}

/// The text a hold refusal carries once a context's script has run (review r1 of #456, item 2), the kernel's
/// `PARTIAL_WRITES` wording.
pub const PARTIAL_WRITES: &str = "stopped after partial writes";

/// Runs the hold behavior `behavior`'s installed script (`ApplyBehaviorToContext`) on each of `contexts`, with the
/// context itself as `ContextObject` (decision 2026-11-16-74). What may refuse:
/// - a pawn, in Off: the script's question, `QueryInterface(IAIInterface)`, answered by `Pawn`'s rule
///   ([`crate::pawn_interface`], which a world registers through [`register`]); its `NotYet` stops the run. A VM
///   whose pawn class has no rule is an error, not a quiet plain answer;
/// - another context, in Off: the same question by its class's own answer (an open answer bound as `NotYet`, such as
///   a mind's), when the VM holds `IAIInterface`;
/// - a pawn, under Reference: `NotYet { NotRead }`, as before lane IMPL-PAWN-AI-INTERFACE (Reference runs the C++
///   stand-in instead);
/// - a context that is not a pawn and whose `Controller` or `MyWillowMind` is set, in both modes: `NotYet { NotRead }`
///   (its class's answer is not read); a context with neither runs the script.
///
/// **Order.** In Off every context is judged first ([`preflight_hold_contexts`]) and only then is any script run, so
/// those refusals change nothing (the hub's rule: refusals before any write). A refusal from a script itself (an
/// `GetAIComponent` refusal, a hold override, a release out of order) after an earlier context's script has run may
/// follow that script's hold writes, so it is terminal: a `NotYet` is prefixed [`PARTIAL_WRITES`], its kind kept, and
/// other errors are returned unchanged (review r1 of #456, item 2). "Has run" is the honest bound: the port does not
/// tell a script that held something from one that held nothing. Under Reference each context is judged just before
/// its own script, as before this lane, so a plain context ahead of a pawn runs and the pawn then refuses (review r1
/// of #456, item 5).
///
/// An action class without the event is an error.
pub fn apply_hold_behavior(
    vm: &mut Vm,
    behavior: ObjRef,
    contexts: &[ObjRef],
) -> Result<(), VmError> {
    let off = vm.parity == ParityMode::Off;
    if off {
        preflight_hold_contexts(vm, contexts)?;
    }
    let mut ran = false;
    for &context in contexts {
        if !off {
            judge_context(vm, context)?;
        }
        let answer = match call_method(
            vm,
            behavior,
            "ApplyBehaviorToContext",
            vec![Value::Object(Some(context))],
        ) {
            Err(e) if off && ran => return Err(after_partial_writes(e)),
            other => other?,
        };
        if answer.is_none() {
            return Err(error(format!(
                "the hold behavior {} has no ApplyBehaviorToContext",
                class_name(vm, behavior)
            )));
        }
        ran = true;
    }
    Ok(())
}

/// The refusals [`apply_hold_behavior`] checks before any script runs, for each of `contexts` in turn; writes nothing.
/// A caller that knows a hold's contexts before an event writes anything (the mission slice, review r1 of #456, item
/// 1) asks this first.
pub fn preflight_hold_contexts(vm: &mut Vm, contexts: &[ObjRef]) -> Result<(), VmError> {
    for &context in contexts {
        judge_context(vm, context)?;
    }
    Ok(())
}

/// A refusal after an earlier context's script ran ([`apply_hold_behavior`]): a `NotYet` is prefixed
/// [`PARTIAL_WRITES`] once, its kind kept; any other error is returned unchanged.
pub fn after_partial_writes(e: VmError) -> VmError {
    match e {
        VmError::NotYet(n) if !n.what.starts_with(PARTIAL_WRITES) => {
            NotYet::new(format!("{PARTIAL_WRITES}: {}", n.what), n.missing, n.record).into()
        }
        other => other,
    }
}

/// Whether the hold behavior may run on `context` ([`apply_hold_behavior`]); writes nothing.
fn judge_context(vm: &mut Vm, context: ObjRef) -> Result<(), VmError> {
    if is_a(vm, context, crate::pawn_interface::PAWN)? {
        if vm.parity != ParityMode::Off {
            return Err(NotYet::not_read("Pawn IAIInterface routing is unread", RECORD_HOLDS).into());
        }
        let class = vm.space.heap.get(context)?.class;
        if vm.interface_rule_for(class).is_none() {
            return Err(error(format!(
                "the pawn {} has no QueryInterface rule registered (ow_combat::pawn_interface::register)",
                class_name(vm, context)
            )));
        }
        let iface = vm.find_class(crate::pawn_interface::AI_INTERFACE)?;
        let answer = vm.query_interface(context, iface)?;
        return judge_mind(vm, answer);
    }
    if vm.parity == ParityMode::Off
        && let Some(iface) = vm.find_class_if_present(crate::pawn_interface::AI_INTERFACE)?
    {
        let answer = vm.query_interface(context, iface)?;
        judge_mind(vm, answer)?;
    }
    for link in ["Controller", "MyWillowMind"] {
        if object(vm, context, link)?.is_some() {
            return Err(NotYet::not_read(
                format!(
                    "Behavior_AIHold on {}, which is not a pawn and whose {link} is set: its class's QueryInterface \
                     answer is not read",
                    class_name(vm, context)
                ),
                RECORD_HOLDS,
            )
            .into());
        }
    }
    Ok(())
}

/// The Off preflight's mind checks (NATIVE_GEARBOXMIND_GETAICOMPONENT.md, "Where a NotYet from this answer lands"):
/// when a context's `IAIInterface` answer is a mind, the script will ask it `GetAIComponent`, so its unloaded-receiver
/// and template refusals ([`mind_ai_component`]) are raised here, before any script runs. An answer that is not a
/// `GearboxMind` (or none) is the script's own business and is not judged here.
fn judge_mind(vm: &Vm, answer: Option<ObjRef>) -> Result<(), VmError> {
    let Some(mind) = answer else {
        return Ok(());
    };
    let class = vm.space.heap.get(mind)?.class;
    if vm.space.classes.by_path(MIND).is_some_and(|m| vm.space.classes.is_child_of(class, m)) {
        mind_ai_component(vm, mind)?;
    }
    Ok(())
}

fn this(c: &mut NativeCall<'_>) -> Result<ObjRef, VmError> {
    let me = c.this.ok_or_else(|| error("a hold native called without an object".to_string()))?;
    crate::hit::access::loaded(c.vm, me)?;
    let class = c.vm.space.heap.get(me)?.class;
    if class != c.vm.find_class(COMPONENT)? && !is_admitted_willow_component(c.vm, class) {
        return Err(NotYet::not_read(
            "AI hold virtual overrides of a component class other than AIComponent, WillowAIComponent and its three verified subclasses are unread",
            RECORD_HOLDS,
        )
        .into());
    }
    Ok(me)
}

/// The hold name and the tag of a hold native's call (arguments 0 and 1; a missing tag is None).
fn pair(c: &NativeCall<'_>) -> Result<(Value, Option<ObjRef>), VmError> {
    let name = c.arg(0)?.clone();
    let tag = if c.arg_count() > 1 {
        match c.arg(1)? {
            Value::Object(o) => *o,
            _ => None,
        }
    } else {
        None
    };
    Ok((name, tag))
}

fn read_list(vm: &mut Vm, me: ObjRef, list: &str) -> Result<Vec<Value>, VmError> {
    match get(vm, me, list)? {
        Some(Value::Array(items)) => Ok((*items).clone()),
        _ => Err(error(format!("AIComponent has no {list} array"))),
    }
}

/// The component's `list` and where the pair (`name`, `tag`) is in it.
fn find(
    vm: &mut Vm,
    me: ObjRef,
    list: &str,
    name: &Value,
    tag: ObjRef,
) -> Result<(Vec<Value>, Option<usize>), VmError> {
    let items = read_list(vm, me, list)?;
    let at = items.iter().position(|v| {
        field(vm, v, "HoldName").as_ref() == Some(name)
            && field(vm, v, "Tag") == Some(Value::Object(Some(tag)))
    });
    Ok((items, at))
}

/// A new `AIHoldData` entry of the component's `list` (the array's element type, defaults, then the pair).
fn entry(vm: &mut Vm, me: ObjRef, list: &str, name: Value, tag: ObjRef) -> Result<Value, VmError> {
    let class = vm.space.heap.get(me)?.class;
    let kind = vm
        .space
        .classes
        .props(class)
        .map_err(ow_object::heap::HeapError::from)?
        .into_iter()
        .find(|(_, d)| vm.space.names.text(d.name).eq_ignore_ascii_case(list))
        .and_then(|(_, d)| match &d.kind {
            ow_object::layout::PropKind::Array(inner) => Some((**inner).clone()),
            _ => None,
        })
        .ok_or_else(|| {
            error(format!(
                "the component {} has no {list} array",
                class_name(vm, me)
            ))
        })?;
    let mut v = vm
        .space
        .classes
        .default_value(&kind)
        .map_err(ow_object::heap::HeapError::from)?;
    if !set_field(vm, &mut v, "HoldName", name) || !set_field(vm, &mut v, "Tag", Value::Object(Some(tag))) {
        return Err(error(format!(
            "the entries of {list} have no HoldName and Tag"
        )));
    }
    Ok(v)
}

/// `Hold<Kind>` on `list`; with `movement`, the side effect of a newly added pair (module documentation).
fn hold(list: &'static str, movement: bool) -> NativeFn {
    Rc::new(move |c: &mut NativeCall<'_>| {
        let me = this(c)?;
        let (name, tag) = pair(c)?;
        let Some(tag) = tag else {
            return Ok(Value::None);
        };
        let (mut items, at) = find(c.vm, me, list, &name, tag)?;
        if at.is_some() {
            return Ok(Value::None);
        }
        items.push(entry(c.vm, me, list, name, tag)?);
        set(c.vm, me, list, Value::Array(Rc::new(items)))?;
        if movement && object(c.vm, me, "Owner")?.is_some() {
            // After the append: terminal, as the hub's rule has it for a NotYet that follows a write.
            return Err(NotYet::not_read(
                format!(
                    "{PARTIAL_WRITES}: HoldMovement appended the pair; owner controller virtual and motion vector                      constant unresolved"
                ),
                RECORD_HOLDS,
            ).into());
        }
        Ok(Value::None)
    })
}

/// `Release<Kind>` on `list` (module documentation).
fn release(list: &'static str) -> NativeFn {
    Rc::new(move |c: &mut NativeCall<'_>| {
        let me = this(c)?;
        let (name, tag) = pair(c)?;
        let Some(tag) = tag else {
            return Ok(Value::None);
        };
        let (mut items, at) = find(c.vm, me, list, &name, tag)?;
        let Some(at) = at else {
            return Ok(Value::None);
        };
        if at + 1 != items.len() {
            return Err(NotYet::not_read(
                format!(
                    "{list}: removing entry {at} of {} (whether the entries after a removed hold keep their order is \
                     not read)",
                    items.len()
                ),
                RECORD_HOLDS,
            )
            .into());
        }
        items.pop();
        set(c.vm, me, list, Value::Array(Rc::new(items)))?;
        Ok(Value::None)
    })
}

/// The record of `PhaseLockOnHold` and of the AI components' `QueryInterface`.
pub const RECORD_PHASE_LOCK: &str = "docs/verification/NATIVE_WILLOWAICOMPONENT_QUERYINTERFACE.md";

/// Load-free, write-free Off check shared by `AIComponent`'s five typed hold queries (`MovementOnHold`,
/// `DemigodOnHold`, `GodOnHold`, `DialogOnHold`, and `TargetOnHold` in `ow-ai`; review r1 of #842, finding 3):
/// 1. receiver present (`VmError::Script`);
/// 2. receiver class is exact `GearboxFramework.AIComponent`, `WillowGame.WillowAIComponent`, or one of
///    [`WILLOW_COMPONENT_SUBCLASSES`], checked from the class table without loading (else `NotRead`);
/// 3. receiver is resident (not unloaded, failed, or short-slot; else `NotRead`, never loaded);
/// 4. `list` is declared as a scalar dynamic array (`array_dim == 1`, `PropKind::Array(_)`, else `VmError::Script`);
/// 5. stored slot holds `Value::Array` (else `VmError::Script`), returning `!items.is_empty()`.
pub fn typed_hold_query_off(vm: &Vm, this_obj: Option<ObjRef>, list: &str) -> Result<bool, VmError> {
    let me = this_obj.ok_or_else(|| error(format!("{list}: hold query called without an object")))?;
    let x = vm.space.heap.get(me)?;
    let class = x.class;
    if vm.space.classes.by_path(COMPONENT) != Some(class) && !is_admitted_willow_component(vm, class) {
        return Err(NotYet::not_read(
            "AI hold virtual overrides of a component class other than AIComponent, WillowAIComponent and its three verified subclasses are unread",
            RECORD_HOLDS,
        )
        .into());
    }
    let short = vm.space.classes.get_layout(class).is_some_and(|l| x.slots.len() < l.slot_count() as usize);
    if vm.defs.is_unloaded(&vm.space, me) || vm.defs.is_failed(&vm.space, me) || short {
        return Err(NotYet::not_read(
            format!("{list}: the component is an unloaded definition handle (a load is a write)"),
            RECORD_HOLDS,
        )
        .into());
    }
    let Some(p) = vm.space.prop(class, list) else {
        return Err(error(format!("AIComponent has no {list} array")));
    };
    match vm.space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && matches!(d.kind, ow_object::layout::PropKind::Array(_)) => {}
        other => {
            return Err(error(format!(
                "AIComponent.{list} is declared as {other:?}, not a scalar dynamic array"
            )));
        }
    }
    match vm.space.read(me, ow_object::ids::PropAddr::scalar(p))? {
        Value::Array(items) => Ok(!items.is_empty()),
        other => Err(error(format!("AIComponent.{list} holds {}, not an array", other.kind_name()))),
    }
}

/// Validates that `ty` is a struct declaring scalar `HoldName` (`Name`) and scalar `Tag` (`Object`) (`AIHoldData`),
/// returning their field entry indices. Write-free and load-free.
fn ai_hold_data_slots(vm: &Vm, ty: ow_object::ids::StructId, unit: &str, field: &str) -> Result<(usize, usize), VmError> {
    let layout = vm
        .space
        .classes
        .struct_layout(ty)
        .ok_or_else(|| error(format!("{unit}: {WILLOW_COMPONENT}.{field}'s struct has no layout")))?;
    let hold_name_id = vm
        .space
        .names
        .find("HoldName")
        .ok_or_else(|| error(format!("{unit}: {WILLOW_COMPONENT}.{field} struct declares no HoldName")))?;
    let tag_id = vm
        .space
        .names
        .find("Tag")
        .ok_or_else(|| error(format!("{unit}: {WILLOW_COMPONENT}.{field} struct declares no Tag")))?;
    let (name_slot, name_decl) = layout
        .field(hold_name_id)
        .ok_or_else(|| error(format!("{unit}: {WILLOW_COMPONENT}.{field} struct declares no HoldName")))?;
    if name_decl.array_dim != 1 || !matches!(name_decl.kind, ow_object::layout::PropKind::Name) {
        return Err(error(format!(
            "{unit}: {WILLOW_COMPONENT}.{field} struct HoldName is {:?}[{}], not a scalar Name",
            name_decl.kind, name_decl.array_dim
        )));
    }
    let (tag_slot, tag_decl) = layout
        .field(tag_id)
        .ok_or_else(|| error(format!("{unit}: {WILLOW_COMPONENT}.{field} struct declares no Tag")))?;
    if tag_decl.array_dim != 1 || !matches!(tag_decl.kind, ow_object::layout::PropKind::Object { .. }) {
        return Err(error(format!(
            "{unit}: {WILLOW_COMPONENT}.{field} struct Tag is {:?}[{}], not a scalar Object",
            tag_decl.kind, tag_decl.array_dim
        )));
    }
    Ok((name_slot as usize, tag_slot as usize))
}

/// Load-free, write-free preflight shared by `PhaseLockOnHold`, `HoldPhaseLock`, `ReleasePhaseLock`, and
/// `HeadLookOnHold`: checks receiver presence, admitted `WillowAIComponent` class (or one of the three verified
/// subclasses), scalar array declaration (`array_dim == 1`; and `array<AIHoldData>` when `require_ai_hold_data`),
/// and receiver residency without loading.
fn willow_hold_list_prop(
    vm: &Vm,
    this_obj: Option<ObjRef>,
    unit: &str,
    field: &str,
    require_ai_hold_data: bool,
) -> Result<(ObjRef, ow_object::ids::PropId, Option<(ow_object::ids::StructId, usize, usize)>), VmError> {
    let me = this_obj.ok_or_else(|| error(format!("{unit} called without an object")))?;
    let x = vm.space.heap.get(me)?;
    let class = x.class;
    if !is_admitted_willow_component(vm, class) {
        return Err(NotYet::not_read(
            format!("{unit} on a {} is not read", vm.space.classes.layout(class).path()),
            RECORD_PHASE_LOCK,
        )
        .into());
    }
    let Some(p) = vm.space.prop(class, field) else {
        return Err(error(format!("{unit}: {WILLOW_COMPONENT} declares no {field}")));
    };
    let struct_info = match vm.space.classes.decl(p) {
        Some(d) if d.array_dim == 1 => match &d.kind {
            ow_object::layout::PropKind::Array(inner) => {
                if require_ai_hold_data {
                    let ow_object::layout::PropKind::Struct(ty) = **inner else {
                        return Err(error(format!("{unit}: {WILLOW_COMPONENT}.{field} is not an array of AIHoldData structs")));
                    };
                    let (name_slot, tag_slot) = ai_hold_data_slots(vm, ty, unit, field)?;
                    Some((ty, name_slot, tag_slot))
                } else {
                    None
                }
            }
            _ => return Err(error(format!("{unit}: {WILLOW_COMPONENT}.{field} is not an array"))),
        },
        _ => return Err(error(format!("{unit}: {WILLOW_COMPONENT}.{field} is not an array"))),
    };
    let short = vm.space.classes.get_layout(class).is_some_and(|l| x.slots.len() < l.slot_count() as usize);
    if vm.defs.is_unloaded(&vm.space, me) || vm.defs.is_failed(&vm.space, me) || short {
        return Err(NotYet::not_read(
            format!("{unit}: the component is an unloaded definition handle (a load is a write)"),
            RECORD_PHASE_LOCK,
        )
        .into());
    }
    Ok((me, p, struct_info))
}

/// `WillowAIComponent.PhaseLockOnHold()` in Off (NATIVE_WILLOWAICOMPONENT_QUERYINTERFACE.md +
/// NATIVE_STATUS_EFFECTS_APPLY_AND_PHASELOCK.md section 4, UNVERIFIED): whether `PhaseLockHolds` has an entry,
/// admitting `WillowAIComponent` and its three verified subclasses (`WillowAIBlackboardComponent`,
/// `WillowAIDenComponent`, `WillowAIEncounterComponent`) while refusing any other subclass as `NotRead`.
fn phase_lock_on_hold(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const UNIT: &str = "PhaseLockOnHold";
    let (me, p, _) = willow_hold_list_prop(c.vm, c.this, UNIT, "PhaseLockHolds", false)?;
    match c.vm.space.read(me, ow_object::ids::PropAddr::scalar(p))? {
        Value::Array(items) => Ok(Value::Bool(!items.is_empty())),
        other => Err(error(format!("{UNIT}: {WILLOW_COMPONENT}.PhaseLockHolds holds {}, not an array", other.kind_name()))),
    }
}

/// `WillowAIComponent.HeadLookOnHold()` in Off (`NATIVE_STATUS_EFFECTS_APPLY_AND_PHASELOCK.md` section 4, UNVERIFIED):
/// whether `HeadLookHolds` has an entry, write-free and load-free.
fn head_look_on_hold(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const UNIT: &str = "HeadLookOnHold";
    let (me, p, _) = willow_hold_list_prop(c.vm, c.this, UNIT, "HeadLookHolds", false)?;
    match c.vm.space.read(me, ow_object::ids::PropAddr::scalar(p))? {
        Value::Array(items) => Ok(Value::Bool(!items.is_empty())),
        other => Err(error(format!("{UNIT}: {WILLOW_COMPONENT}.HeadLookHolds holds {}, not an array", other.kind_name()))),
    }
}

/// Parses `(name HoldName, Object Tag)` for `HoldPhaseLock` / `ReleasePhaseLock` using `c.has(...)` so an omitted
/// argument is rejected as `VmError::Script` rather than silently treated as an explicit `None` tag (review r1 of
/// #842, finding 1).
fn phase_lock_pair_arg(c: &NativeCall<'_>, unit: &str) -> Result<(Value, Option<ObjRef>), VmError> {
    if c.arg_count() < 2 || !c.has(0) || !c.has(1) {
        return Err(error(format!("{unit}: expected HoldName and Tag arguments")));
    }
    let name = match c.arg(0)? {
        v @ Value::Name(_) => v.clone(),
        other => return Err(error(format!("{unit}: HoldName argument holds {}, not a name", other.kind_name()))),
    };
    let tag = match c.arg(1)? {
        Value::None | Value::Object(None) => None,
        Value::Object(Some(o)) => Some(*o),
        other => return Err(error(format!("{unit}: Tag argument holds {}, not an object", other.kind_name()))),
    };
    Ok((name, tag))
}

fn read_phase_lock_entries(
    vm: &Vm,
    me: ObjRef,
    p: ow_object::ids::PropId,
    hold_ty: ow_object::ids::StructId,
    unit: &str,
) -> Result<Vec<Value>, VmError> {
    let items = match vm.space.read(me, ow_object::ids::PropAddr::scalar(p))? {
        Value::Array(items) => (**items).clone(),
        other => {
            return Err(error(format!(
                "{unit}: {WILLOW_COMPONENT}.PhaseLockHolds holds {}, not an array",
                other.kind_name()
            )));
        }
    };
    for item in &items {
        match item {
            Value::Struct(s) if s.ty == hold_ty => {}
            Value::Struct(_) => {
                return Err(error(format!(
                    "{unit}: {WILLOW_COMPONENT}.PhaseLockHolds contains a struct of the wrong type"
                )));
            }
            other => {
                return Err(error(format!(
                    "{unit}: {WILLOW_COMPONENT}.PhaseLockHolds contains {}, not an AIHoldData struct",
                    other.kind_name()
                )));
            }
        }
    }
    Ok(items)
}

/// `WillowAIComponent.HoldPhaseLock(name HoldName, Object Tag)` in Off (`NATIVE_STATUS_EFFECTS_APPLY_AND_PHASELOCK.md`
/// section 4, `NATIVE_WILLOWAICOMPONENT_QUERYINTERFACE.md` section 2; review r1 of #842, finding 1): deduped append of
/// `(HoldName, Tag)` to `PhaseLockHolds` (`array<AIHoldData>`), ignoring explicit `None` tag.
fn hold_phase_lock(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const UNIT: &str = "HoldPhaseLock";
    let (me, p, struct_info) = willow_hold_list_prop(c.vm, c.this, UNIT, "PhaseLockHolds", true)?;
    let (hold_ty, name_slot, tag_slot) = struct_info.expect("AIHoldData checked above");
    let (name, tag) = phase_lock_pair_arg(c, UNIT)?;
    let Some(tag) = tag else {
        return Ok(Value::None);
    };
    let mut items = read_phase_lock_entries(c.vm, me, p, hold_ty, UNIT)?;
    let tag_val = Value::Object(Some(tag));
    let exists = items.iter().any(|v| {
        let Value::Struct(s) = v else { return false };
        s.fields.get(name_slot) == Some(&name) && s.fields.get(tag_slot) == Some(&tag_val)
    });
    if exists {
        return Ok(Value::None);
    }
    let mut entry = c
        .vm
        .space
        .classes
        .struct_defaults(hold_ty)
        .map_err(ow_object::heap::HeapError::from)?;
    if let Some(s) = entry.struct_mut() {
        s.fields[name_slot] = name;
        s.fields[tag_slot] = tag_val;
    }
    items.push(entry);
    let updated = Value::Array(Rc::new(items));
    c.vm.space
        .heap
        .check_write_in(&c.vm.space.classes, me, ow_object::ids::PropAddr::scalar(p), &[], &updated)
        .map_err(|e| error(format!("{UNIT}: {e}")))?;
    c.vm.space.write(me, ow_object::ids::PropAddr::scalar(p), updated)?;
    Ok(Value::None)
}

/// `WillowAIComponent.ReleasePhaseLock(name HoldName, Object Tag)` in Off (`NATIVE_STATUS_EFFECTS_APPLY_AND_PHASELOCK.md`
/// section 4, `NATIVE_WILLOWAICOMPONENT_QUERYINTERFACE.md` section 2; review r1 of #842, finding 1): removes matching
/// `(HoldName, Tag)` pair from `PhaseLockHolds` (`array<AIHoldData>`), ignoring explicit `None` tag and refusing
/// non-last removal as `NotRead` (consistent with `release`).
fn release_phase_lock(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const UNIT: &str = "ReleasePhaseLock";
    let (me, p, struct_info) = willow_hold_list_prop(c.vm, c.this, UNIT, "PhaseLockHolds", true)?;
    let (hold_ty, name_slot, tag_slot) = struct_info.expect("AIHoldData checked above");
    let (name, tag) = phase_lock_pair_arg(c, UNIT)?;
    let Some(tag) = tag else {
        return Ok(Value::None);
    };
    let mut items = read_phase_lock_entries(c.vm, me, p, hold_ty, UNIT)?;
    let tag_val = Value::Object(Some(tag));
    let Some(at) = items.iter().position(|v| {
        let Value::Struct(s) = v else { return false };
        s.fields.get(name_slot) == Some(&name) && s.fields.get(tag_slot) == Some(&tag_val)
    }) else {
        return Ok(Value::None);
    };
    if at + 1 != items.len() {
        return Err(NotYet::not_read(
            format!(
                "PhaseLockHolds: removing entry {at} of {} (whether the entries after a removed hold keep their order is \
                 not read)",
                items.len()
            ),
            RECORD_HOLDS,
        )
        .into());
    }
    items.pop();
    let updated = Value::Array(Rc::new(items));
    c.vm.space
        .heap
        .check_write_in(&c.vm.space.classes, me, ow_object::ids::PropAddr::scalar(p), &[], &updated)
        .map_err(|e| error(format!("{UNIT}: {e}")))?;
    c.vm.space.write(me, ow_object::ids::PropAddr::scalar(p), updated)?;
    Ok(Value::None)
}

/// `<Kind>OnHold` on `list` (review r1 of #842, finding 3: load-free, write-free, resident, scalar dynamic array,
/// exact-class admission).
fn on_hold(list: &'static str) -> NativeFn {
    Rc::new(move |c: &mut NativeCall<'_>| Ok(Value::Bool(typed_hold_query_off(c.vm, c.this, list)?)))
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "holds/spawn_attach_tests.rs"]
mod spawn_attach_tests;
