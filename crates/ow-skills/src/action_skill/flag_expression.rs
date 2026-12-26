//! Owner: lane IMPL-FLAG-EXPRESSION-EVALUATE (extended by IMPL-MAYA-ACTION-SKILL-TAIL, decision `2026-12-05-17` /
//! `NATIVE_MAYA_ACTION_SKILL_TAIL.md`). `FlagExpressionEvaluator.Evaluate(object)` in `ParityMode::Off`, coded from
//! `docs/verification/NATIVE_FLAG_EXPRESSION_EVALUATE.md` and `docs/verification/NATIVE_MAYA_ACTION_SKILL_TAIL.md`
//! alone (clean room). AI-assisted (Claude Code / Antigravity). **Every rule here is UNVERIFIED in the running game.**
//! Reference binds nothing (its stub policy stands).
//!
//! **The rule** ([`evaluate`]): the receiver and the `FlagChain` shape are checked up front; then each conditional when
//! the chain reaches it, so a short-circuited branch is never checked:
//! 1. a None `FlagDefinition` answers false, before the type check;
//! 2. `FlagEvalType` `0` (`IsTrue`), `1` (`IsFalse`), `2` (`HasBeenTrueForXSeconds`), `3` (`HasBeenFalseForXSeconds`);
//!    any value `> 3` is `VmError::Script`. For `2` and `3`, `FlagEvalConditional.TimeSeconds` is evaluated with
//!    `ContextSource` (`AttributeInitializationData`, or scalar float in minimal synthetic fixtures) before dispatching
//!    to the store path or the definition path;
//! 3. the context's rule engine `R` (reads only, worked out once, before the first definition is loaded): with `R`, the
//!    store path (definition lacking a context resolver or a value resolver) queries `R`'s flag store without
//!    auto-creating missing entries (`None` -> `false`, zero writes), refreshing computed entries per `TimeSeconds`
//!    using `R.GetContextSource()` (`None` on base `RuleEngine`, `MyGearboxMind` on `GearboxRuleEngine`);
//! 4. the definition path: a None context answers false; for timed tests (`2`/`3`), a None `ValueResolver` returns
//!    false immediately with zero writes; otherwise the context passes through `ContextResolverChain` (None entries
//!    skipped, a resolver answering None ends it and the context so far stays); a computed flag (`EvaluationExpression`)
//!    is evaluated on the resolved context and, if `ValueResolver` is also set, hands the answer to
//!    `FlagDefinition.SetValue` (re-running `ContextResolverChain` from the resolved context) before returning `ans` /
//!    `!ans` or running the resolver's timed test; without `EvaluationExpression`, dispatches to any of the six
//!    `FlagValueResolver` subclasses (`RuleEngine`, `ObjectFunction`, `ObjectProperty`, `Multiple`, `FromContext`,
//!    `Transformed`); with neither field, `IsTrue` is false and `IsFalse` is `VmError::Script`.
//!
//! The chain combines by `FlagChainOperator` (`CEOP_Or` 0, `CEOP_And` 1, any other value false), with the early exits.
//!
//! **Loads are writes:** a reached handle (the receiver, a definition, its expression, its resolvers, the context
//! resolvers' answers) is loaded when first used, through ow-attr's `ensure_loaded`. The rule engine search alone reads
//! without loading (an unloaded object there is `NotRead`).
//!
//! **Writes** are counted by #518's canonical counters (heap writes, generator draws, definition-store load
//! transitions), snapshot when the native is entered. A `NotYet` is marked "stopped after partial writes: " exactly
//! when a counter moved, its kind and record kept; other errors are returned as they are.

use std::rc::Rc;

use ow_attr::api::EvalCx;
use ow_core::{NotYet, ParityMode};
use ow_object::ids::{ClassId, ObjRef, PropAddr, StructId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;

/// The function path the rule is bound under.
pub const EVALUATE: &str = "GearboxFramework.FlagExpressionEvaluator.Evaluate";
/// The record of the rule.
pub const RECORD: &str = "NATIVE_FLAG_EXPRESSION_EVALUATE.md";
/// The tail record covering timed tests, all 3 `IFlagProvider` stores, and all 6 `FlagValueResolver` subclasses.
pub const RECORD_TAIL: &str = "NATIVE_MAYA_ACTION_SKILL_TAIL.md";
const UNIT: &str = "FlagExpressionEvaluator.Evaluate";

const EVALUATOR: &str = "GearboxFramework.FlagExpressionEvaluator";
const EXPRESSION_EVALUATOR: &str = "Engine.ExpressionEvaluator";
const MIND: &str = "GearboxFramework.GearboxMind";
const RULE_ENGINE: &str = "GearboxFramework.RuleEngine";
const GEARBOX_RULE_ENGINE: &str = "GearboxFramework.GearboxRuleEngine";
const WILLOW_PC: &str = "WillowGame.WillowPlayerController";
const RULE: &str = "GearboxFramework.Rule";
const GEARBOX_PAWN: &str = "GearboxFramework.GearboxPawn";
const WILLOW_AI_PAWN: &str = "WillowGame.WillowAIPawn";
const RULE_ENGINE_OWNER: &str = "GearboxFramework.IRuleEngineOwner";
const FLAG_PROVIDER: &str = "GearboxFramework.IFlagProvider";
const FLAG_PROVIDER_GROUP: &str = "GearboxFramework.IFlagProviderGroup";
const RULE_ENGINE_RESOLVER: &str = "GearboxFramework.RuleEngineFlagValueResolver";
const FUNCTION_RESOLVER: &str = "GearboxFramework.ObjectFunctionFlagValueResolver";
const PROPERTY_RESOLVER: &str = "GearboxFramework.ObjectPropertyFlagValueResolver";
const MULTIPLE_RESOLVER: &str = "GearboxFramework.MultipleFlagValueResolver";
const FROM_CONTEXT_RESOLVER: &str = "WillowGame.FromContextFlagValueResolver";
const TRANSFORMED_RESOLVER: &str = "WillowGame.TransformedFlagValueResolver";
const OBJECT_FLAG_STRUCT: &str = "Core.Object.Flag";
const MAX_FLAG_DELEGATION_DEPTH: usize = 32;
/// The context resolver whose script asks its source for [`AI_INTERFACE`] before anything else (read with
/// `research/script_disasm.py`; lane PREFLIGHT-ORDER-LINK9-CAST).
pub const AI_COMPONENT_RESOLVER: &str = "GearboxFramework.AIComponentAttributeContextResolver";
/// The interface [`AI_COMPONENT_RESOLVER`] asks for.
pub const AI_INTERFACE: &str = "GearboxFramework.IAIInterface";

/// Binds the rule in Off, first-wins; nothing under Reference.
pub fn register(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    ow_combat::hit::bind(
        vm,
        EVALUATE,
        Rc::new(|c: &mut NativeCall<'_>| {
            let me = c.this;
            let context = match c.arg_count() {
                0 => None,
                _ => match c.arg(0)? {
                    Value::Object(o) => *o,
                    other => return Err(script(format!("ContextObject holds {}, not an object reference", other.kind_name()))),
                },
            };
            let start = WriteCounters::of(c.vm);
            let answer = evaluate(c.vm, me, context);
            answer.map(Value::Bool).map_err(|e| match e {
                VmError::NotYet(n) if !start.still(c.vm) => n.after_partial_writes().into(),
                other => other,
            })
        }),
    )
}

fn script(message: String) -> VmError {
    VmError::Script { function: UNIT.to_string(), message: format!("{UNIT}: {message}") }
}

fn not_read(what: String) -> VmError {
    NotYet::not_read(format!("{UNIT}: {what}"), RECORD).into()
}

/// The canonical write counters (#518's tracker): heap writes, generator draws and definition-store load
/// transitions. Each only grows, so a refusal is after a write exactly when one moved since the snapshot.
///
/// It also keeps the VM's code loads (lane COUNTERS-MISS-CLASS-CODE-LOADS) for [`WriteCounters::still`], the tests'
/// "nothing moved" check; [`WriteCounters::moved`], which marks a runtime refusal, still reads only #518's three.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WriteCounters {
    heap: u64,
    draws: u64,
    loads: u64,
    code_loads: u64,
}

impl WriteCounters {
    /// The counters now.
    pub fn of(vm: &Vm) -> Self {
        WriteCounters {
            heap: vm.space.heap.committed_writes(),
            draws: vm.rng.draws(),
            loads: vm.defs.load_transitions(),
            code_loads: vm.class_code_loads(),
        }
    }

    /// Whether one of #518's three counters moved since `self` (not the code loads: see the type).
    pub fn moved(&self, vm: &Vm) -> bool {
        let now = WriteCounters::of(vm);
        (now.heap, now.draws, now.loads) != (self.heap, self.draws, self.loads)
    }

    /// Whether nothing moved since `self`, the code loads included: the tests' write-free check.
    pub fn still(&self, vm: &Vm) -> bool {
        WriteCounters::of(vm) == *self
    }

    /// `e`, marked "stopped after partial writes: " when it is a `NotYet` and a counter moved since `self`.
    pub fn mark(&self, vm: &Vm, e: VmError) -> VmError {
        match e {
            VmError::NotYet(n) if self.moved(vm) => n.after_partial_writes().into(),
            other => other,
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Reads (non-loading)
// ---------------------------------------------------------------------------------------------------------------

fn path_of(vm: &Vm, o: ObjRef) -> String {
    ow_attr::eval::class_path(&vm.space, o).to_string()
}

fn object_name(vm: &Vm, o: ObjRef) -> String {
    match ow_vm::path_name::path_name(vm, o) {
        Ok(p) => p,
        Err(_) => vm.space.heap.get(o).map(|x| vm.space.names.text(x.name).into_owned()).unwrap_or_default(),
    }
}

fn is_a(vm: &Vm, o: ObjRef, path: &str) -> Result<bool, VmError> {
    let class = vm.space.heap.get(o)?.class;
    Ok(vm.space.classes.by_path(path).is_some_and(|b| class == b || vm.space.classes.is_child_of(class, b)))
}

/// Whether `o`'s class declares (or inherits) the interface at `path`, from the class tables alone. An interface class
/// that is not loaded is `NotRead` ([`interface`]), not a "no": [`chain_of`] checks that before any write.
fn implements(vm: &mut Vm, o: ObjRef, path: &str) -> Result<bool, VmError> {
    let iface = interface(vm, path)?;
    let class = vm.space.heap.get(o)?.class;
    vm.implements_checked(class, iface)
}

/// [`implements`] reading only interface-table entries already resolved (lane FIX-FLAG-PROVIDER-ORDER, finding 2): the
/// rule engine search reads only, and resolving a cold entry loads its target class. An entry not resolved yet, when
/// no resolved one answers yes, is `NotYet { NotRead }`, and the entry stays cold.
fn implements_read_only(vm: &Vm, o: ObjRef, path: &str) -> Result<bool, VmError> {
    let iface = interface(vm, path)?;
    let class = vm.space.heap.get(o)?.class;
    match vm.implements_read_only(class, iface)? {
        Some(answer) => Ok(answer),
        None => Err(not_read(format!(
            "the interface table of {} has an entry not resolved (resolving it is a load), asked for {path}",
            ow_attr::eval::class_path(&vm.space, o)
        ))),
    }
}

/// Refuses an object the store has not loaded, where the note reads by reads only (the rule engine's search).
fn loaded(vm: &Vm, o: ObjRef, what: &str) -> Result<(), VmError> {
    if vm.defs.is_unloaded(&vm.space, o) {
        return Err(not_read(format!("the unloaded {what} {}", object_name(vm, o))));
    }
    Ok(())
}

/// Loads a reached handle when it is first used (note section 6, "Loads are writes"): through ow-attr's
/// `ensure_loaded`, so a world with no definition store is `LayerAbsent` and a handle the store leaves a stand-in is
/// `NotRead`. The store's load-transition counter records the load for the mark (a retry of a failed handle changes
/// nothing, so it is not counted).
fn load(vm: &mut Vm, o: ObjRef) -> Result<(), VmError> {
    if ow_inventory::equip::particle_effect::RequireResidentEvaluators::is_active(vm) {
        if vm.defs.is_failed(&vm.space, o) {
            return Err(script("an evaluator dependency failed to load".to_string()));
        }
        if vm.defs.is_unloaded(&vm.space, o) {
            return Err(NotYet::layer_absent(
                ow_inventory::equip::particle_effect::EVALUATOR_NOT_LOADED,
                ow_inventory::equip::particle_effect::DEFS_LAYER,
                ow_inventory::equip::particle_effect::RECORD,
            )
            .into());
        }
        return Ok(());
    }
    ow_attr::eval::ensure_loaded(&mut EvalCx::new(vm), o).map_err(VmError::from)
}

fn resolve_method(vm: &mut Vm, target: ObjRef, name: &str) -> Result<Option<ow_object::ids::FuncId>, VmError> {
    if ow_inventory::equip::particle_effect::RequireResidentEvaluators::is_active(vm) {
        let o = vm.space.heap.get(target)?;
        return match vm.find_loaded_method(o.class, name, o.state) {
            None => Err(NotYet::layer_absent(
                ow_inventory::equip::particle_effect::EVALUATOR_CODE_NOT_LOADED,
                ow_inventory::equip::particle_effect::DEFS_LAYER,
                ow_inventory::equip::particle_effect::RECORD,
            )
            .into()),
            Some(found) => Ok(found),
        };
    }
    crate::action_skill::method_of(vm, target, name)
}

fn field(vm: &Vm, o: ObjRef, name: &str) -> Result<Value, VmError> {
    let class = vm.space.heap.get(o)?.class;
    if vm.space.classes.get_layout(class).is_some_and(|l| !l.is_defined()) {
        return Err(not_read(format!("{} is not defined (reading {name})", path_of(vm, o))));
    }
    let Some(p) = vm.space.prop(class, name) else {
        return Err(script(format!("{} declares no {name}", path_of(vm, o))));
    };
    if vm.defs.is_skipped_or_inherited(&vm.space, o, p) {
        return Err(not_read(format!("skipped property {name} on {}", path_of(vm, o))));
    }
    let decl = vm.space.classes.decl(p).ok_or_else(|| script(format!("{name} has no declaration")))?;
    if decl.array_dim != 1 {
        return Err(script(format!("{name} has array_dim {}, expected scalar (1)", decl.array_dim)));
    }
    Ok(vm.space.read(o, PropAddr::scalar(p))?.clone())
}

fn object_field(vm: &Vm, o: ObjRef, name: &str) -> Result<Option<ObjRef>, VmError> {
    match field(vm, o, name)? {
        Value::Object(r) | Value::Interface(r) => Ok(r),
        other => Err(script(format!("{}.{name} holds {}, not an object reference", path_of(vm, o), other.kind_name()))),
    }
}

/// Field `name` of a struct value, or `Ok(None)` only when the struct's defined layout genuinely declares no such field.
fn optional_struct_field<'a>(vm: &Vm, v: &'a Value, name: &str) -> Result<Option<&'a Value>, VmError> {
    let s = v.as_struct().ok_or_else(|| script(format!("{name}: not in a struct value")))?;
    let layout = vm.space.classes.struct_layout(s.ty).ok_or_else(|| script(format!("{name}: an unknown struct")))?;
    let Some(id) = vm.space.names.find(name) else {
        return Ok(None);
    };
    let Some((entry, decl)) = layout.field(id) else {
        return Ok(None);
    };
    if decl.array_dim != 1 {
        return Err(script(format!("{name} has array_dim {}, expected scalar (1)", decl.array_dim)));
    }
    let val = s.fields.get(entry as usize).ok_or_else(|| script(format!("{name}: past the struct's fields")))?;
    Ok(Some(val))
}

/// Field `name` of a struct value.
fn struct_field<'a>(vm: &Vm, v: &'a Value, name: &str) -> Result<&'a Value, VmError> {
    optional_struct_field(vm, v, name)?.ok_or_else(|| script(format!("the struct declares no {name}")))
}

fn struct_field_mut<'a>(vm: &Vm, v: &'a mut Value, name: &str) -> Result<&'a mut Value, VmError> {
    let ty = v.as_struct().ok_or_else(|| script(format!("{name}: not in a struct value")))?.ty;
    let id = vm.space.names.find(name).ok_or_else(|| script(format!("no field {name}")))?;
    let layout = vm.space.classes.struct_layout(ty).ok_or_else(|| script(format!("{name}: an unknown struct")))?;
    let (entry, _) = layout.field(id).ok_or_else(|| script(format!("the struct declares no {name}")))?;
    let s = v.struct_mut().ok_or_else(|| script(format!("{name}: not in a struct value")))?;
    s.fields.get_mut(entry as usize).ok_or_else(|| script(format!("{name}: past the struct's fields")))
}

fn byte_of(v: &Value, what: &str) -> Result<u8, VmError> {
    match v {
        Value::Byte(b) => Ok(*b),
        other => Err(script(format!("{what} holds {}, not a byte", other.kind_name()))),
    }
}

fn float_of(v: &Value, what: &str) -> Result<f32, VmError> {
    match v {
        Value::Float(f) => Ok(*f),
        other => Err(script(format!("{what} holds {}, not a float", other.kind_name()))),
    }
}

fn object_of(v: &Value, what: &str) -> Result<Option<ObjRef>, VmError> {
    match v {
        Value::Object(o) | Value::Interface(o) => Ok(*o),
        other => Err(script(format!("{what} holds {}, not an object reference", other.kind_name()))),
    }
}

/// The world's time, `WorldInfo.TimeSeconds`.
fn now(vm: &Vm) -> Result<f32, VmError> {
    let actors = ow_world::actors::actors_of(vm)?;
    let info = actors.try_borrow().map_err(|_| VmError::ServiceBorrowed("Actors"))?.world_info();
    let Some(info) = info else {
        return Err(NotYet::layer_absent(format!("{UNIT}: the world's time"), "the map load (WorldInfo)", RECORD).into());
    };
    float_of(&field(vm, info, "TimeSeconds")?, "WorldInfo.TimeSeconds")
}

// ---------------------------------------------------------------------------------------------------------------
// The evaluator
// ---------------------------------------------------------------------------------------------------------------

/// One conditional of a chain.
struct Conditional {
    kind: u8,
    definition: Option<ObjRef>,
    time_seconds: Option<Value>,
}

/// Which test to run on a flag (`Rule.EFlagEvalType`, `NATIVE_MAYA_ACTION_SKILL_TAIL.md` §1.1).
#[derive(Clone, Copy, Debug)]
enum FlagTest {
    IsTrue,
    IsFalse,
    HeldTrue(f32),
    HeldFalse(f32),
}

impl FlagTest {
    fn is_timed(self) -> bool {
        matches!(self, FlagTest::HeldTrue(_) | FlagTest::HeldFalse(_))
    }
}

/// The three cooked `IFlagProvider` store classes (`NATIVE_MAYA_ACTION_SKILL_TAIL.md` §1.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StoreKind {
    Mind,
    WillowPlayerController,
    RuleEngine,
    GearboxRuleEngine,
}

impl StoreKind {
    fn auto_create(self) -> bool {
        matches!(self, StoreKind::Mind | StoreKind::WillowPlayerController)
    }
}

/// Evaluates `FlagEvalConditional.TimeSeconds` (`AttributeInitializationData` in cooked `GearboxFramework.upk`, or
/// scalar `Float` in minimal synthetic fixtures) against `context` (`ContextSource`).
fn eval_time_seconds(vm: &mut Vm, val: Option<&Value>, context: Option<ObjRef>) -> Result<f32, VmError> {
    match val {
        Some(v @ Value::Struct(_)) => {
            let data = ow_attr::eval::init_data(&vm.space, v).map_err(VmError::from)?;
            let attrs = vm.attrs.clone();
            let t = attrs.evaluate_init(&data, context, None, &mut EvalCx::new(vm)).map_err(VmError::from)?;
            if !t.is_finite() {
                return Err(script(format!("TimeSeconds evaluated to non-finite float ({t})")));
            }
            Ok(t)
        }
        Some(Value::Float(f)) => {
            if !f.is_finite() {
                return Err(script(format!("TimeSeconds is not finite ({f})")));
            }
            Ok(*f)
        }
        None => Err(script("FlagEvalConditional declares no TimeSeconds".to_string())),
        Some(other) => Err(script(format!(
            "TimeSeconds holds {}, not an AttributeInitializationData struct or float",
            other.kind_name()
        ))),
    }
}

/// The receiver's chain and operator: the note's eager checks (section 6), the receiver loaded when it is a handle.
/// With a context, a receiver handle's load needs both interface classes first (module documentation), and the rule
/// engine search must be able to answer by reads alone (review r2 of #630, item 2): its refusal, an interface-table
/// entry not resolved for instance, comes before the load, since the receiver's chain is unknown until then.
fn chain_of(vm: &mut Vm, me: Option<ObjRef>, context: Option<ObjRef>) -> Result<(ObjRef, Vec<Conditional>, u8), VmError> {
    let me = me.ok_or_else(|| script("called with no evaluator".to_string()))?;
    if !is_a(vm, me, EVALUATOR)? {
        return Err(script(format!("{} is not a FlagExpressionEvaluator", path_of(vm, me))));
    }
    if context.is_some() && vm.defs.is_unloaded(&vm.space, me) {
        for path in [RULE_ENGINE_OWNER, FLAG_PROVIDER] {
            interface(vm, path)?;
        }
        rule_engine(vm, context)?;
    }
    load(vm, me)?;
    let chain = field(vm, me, "FlagChain")?;
    let items = chain.elements().ok_or_else(|| script("FlagChain is not an array".to_string()))?;
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let time_seconds = optional_struct_field(vm, item, "TimeSeconds")?.cloned();
        out.push(Conditional {
            kind: byte_of(struct_field(vm, item, "FlagEvalType")?, "FlagEvalType")?,
            definition: object_of(struct_field(vm, item, "FlagDefinition")?, "FlagDefinition")?,
            time_seconds,
        });
    }
    let operator = byte_of(&field(vm, me, "FlagChainOperator")?, "FlagChainOperator")?;
    Ok((me, out, operator))
}

/// The context's rule engine `R` (note section 3, step 1), by reads only (nothing resolved or loaded: the interface
/// question reads resolved entries only, finding 2); a None context gives none.
fn rule_engine(vm: &Vm, context: Option<ObjRef>) -> Result<Option<ObjRef>, VmError> {
    let Some(c) = context else {
        return Ok(None);
    };
    let owner_engine = |vm: &Vm, o: ObjRef| -> Result<Option<Option<ObjRef>>, VmError> {
        if !implements_read_only(vm, o, RULE_ENGINE_OWNER)? {
            return Ok(None);
        }
        loaded(vm, o, "rule engine owner")?;
        if !is_a(vm, o, MIND)? {
            // 9-UPK census (NATIVE_MAYA_ACTION_SKILL_TAIL.md §1.2): GearboxMind is the only cooked IRuleEngineOwner.
            return Err(not_read(format!("the rule engine of a {} (only GearboxMind's is read)", path_of(vm, o))));
        }
        Ok(Some(object_field(vm, o, "MyRuleEngine")?))
    };
    if let Some(engine) = owner_engine(vm, c)? {
        if engine.is_some() {
            return Ok(engine);
        }
    } else if is_a(vm, c, GEARBOX_PAWN)? {
        loaded(vm, c, "pawn")?;
        let controller = match object_field(vm, c, "Controller")? {
            Some(controller) => Some(controller),
            None => match object_field(vm, c, "DrivenVehicle")? {
                Some(vehicle) => {
                    loaded(vm, vehicle, "vehicle")?;
                    object_field(vm, vehicle, "Controller")?
                }
                None => None,
            },
        };
        if let Some(controller) = controller
            && let Some(engine) = owner_engine(vm, controller)?
            && engine.is_some()
        {
            return Ok(engine);
        }
    }
    if is_a(vm, c, RULE_ENGINE)? {
        return Ok(Some(c));
    }
    if is_a(vm, c, RULE)? {
        loaded(vm, c, "rule")?;
        return object_field(vm, c, "MyRuleEngine");
    }
    Ok(None)
}

/// `FlagExpressionEvaluator.Evaluate(context)` on `me` (module documentation); the caller marks a `NotYet` after a
/// write ([`WriteCounters::mark`]). Only the receiver and the chain's shape are checked up front; each conditional is
/// checked when it is reached (note section 6, "Per conditional").
///
/// VM-scoped active `FlagExpressionEvaluator` evaluation path, shared across VM re-entry (e.g.,
/// `Flag -> ExpressionTree -> same Flag` or `Flag -> CompoundExpressionEvaluator -> same Flag`) so mixed
/// composite/flag cycles are rejected cleanly before overflowing the native stack.
#[derive(Debug, Default)]
struct ActiveFlagEvaluators(Vec<ObjRef>);

struct ActiveFlagPop(Rc<std::cell::RefCell<ActiveFlagEvaluators>>);

impl Drop for ActiveFlagPop {
    fn drop(&mut self) {
        if let Ok(mut g) = self.0.try_borrow_mut() {
            g.0.pop();
        }
    }
}

pub fn evaluate(vm: &mut Vm, me: Option<ObjRef>, context: Option<ObjRef>) -> Result<bool, VmError> {
    let _pop = match me {
        Some(node) => {
            let service = match vm.service::<ActiveFlagEvaluators>() {
                Some(s) => s,
                None => vm.add_service(ActiveFlagEvaluators::default())?,
            };
            {
                let mut g = service
                    .try_borrow_mut()
                    .map_err(|_| VmError::ServiceBorrowed("ActiveFlagEvaluators"))?;
                if g.0.contains(&node) {
                    return Err(script(
                        "a FlagExpressionEvaluator whose EvaluationExpression loops back on itself".to_string(),
                    ));
                }
                g.0.push(node);
            }
            Some(ActiveFlagPop(service))
        }
        None => None,
    };
    evaluate_body(vm, me, context)
}

fn evaluate_body(vm: &mut Vm, me: Option<ObjRef>, context: Option<ObjRef>) -> Result<bool, VmError> {
    let (_, chain, operator) = chain_of(vm, me, context)?;
    let mut engine: Option<Option<ObjRef>> = None;
    provider_first(vm, &chain, context, &mut engine, operator)?;
    let mut result = true;
    for (i, c) in chain.iter().enumerate() {
        let answer = match c.definition {
            // Step 1: a None definition answers false, before the type check.
            None => false,
            Some(definition) => {
                // Step 2: the test type (and TimeSeconds threshold evaluation for timed tests 2/3, §1.1 step 1).
                let test = match c.kind {
                    0 => FlagTest::IsTrue,
                    1 => FlagTest::IsFalse,
                    2 => FlagTest::HeldTrue(eval_time_seconds(vm, c.time_seconds.as_ref(), context)?),
                    3 => FlagTest::HeldFalse(eval_time_seconds(vm, c.time_seconds.as_ref(), context)?),
                    other => return Err(script(format!("FlagEvalType {other} is not a flag test"))),
                };
                // Step 3: the context's rule engine, by reads only, before the definition is loaded (the note's
                // order), so a refusal there is not marked because of the definition's load.
                if engine.is_none() {
                    engine = Some(rule_engine(vm, context)?);
                }
                // Check whether a loaded definition takes the RuleEngine store path and misses cleanly (zero writes,
                // no IFlagProvider needed). `is_unloaded` already covers failed DefStore handles; `is_slotless_resource`
                // ensures stand-in resource definitions still route through `load()` for `slotless_refusal`.
                let on_store_path = !vm.defs.is_unloaded(&vm.space, definition)
                    && !vm.defs.is_failed(&vm.space, definition)
                    && !is_slotless_resource(vm, definition)
                    && takes_store_path(vm, definition, engine.flatten())?;
                if on_store_path {
                    let Some(re) = engine.flatten() else {
                        return Err(script("rule engine missing on store path".to_string()));
                    };
                    if !store_has_definition_ro(vm, re, definition)? {
                        false
                    } else {
                        if context.is_some() && may_need_store(vm, definition)? {
                            interface(vm, FLAG_PROVIDER)?;
                        }
                        store_path_answer(vm, re, definition, test)?
                    }
                } else {
                    if context.is_some() && may_need_store(vm, definition)? {
                        interface(vm, FLAG_PROVIDER)?;
                    }
                    if let Some(c_obj) = context
                        && may_ask_ai_first(vm, definition)?
                    {
                        ai_question(vm, c_obj)?;
                    }
                    load(vm, definition)?;
                    if takes_store_path(vm, definition, engine.flatten())? {
                        let Some(re) = engine.flatten() else {
                            return Err(script("rule engine missing on store path".to_string()));
                        };
                        store_path_answer(vm, re, definition, test)?
                    } else {
                        definition_answer(vm, definition, context, test, 0)?
                    }
                }
            }
        };
        result = if i == 0 {
            answer
        } else {
            match operator {
                0 => result || answer,
                1 => result && answer,
                _ => false,
            }
        };
        if (operator == 0 && result) || (operator == 1 && !result) {
            return Ok(result);
        }
    }
    Ok(result)
}

/// Whether `o` is a slotless `Origin::Resource` stand-in (not in `DefStore` as unloaded, yet holding no slots for a
/// class that declares properties). Such handles must route through `load()` so `slotless_refusal` reports a typed
/// `NotYet` instead of `HeapError::SlotMissing`.
fn is_slotless_resource(vm: &Vm, o: ObjRef) -> bool {
    vm.space.heap.get(o).is_ok_and(|obj| {
        matches!(obj.origin, ow_object::heap::Origin::Resource { .. })
            && vm.space.classes.get_layout(obj.class).is_some_and(|l| obj.slots.len() < l.slot_count() as usize)
    })
}

/// Checks read-only whether a resident `RuleEngine` store already contains `definition`. Returns `Ok(true)` if the
/// store is unloaded, failed, a slotless resource stand-in, or has out-of-step arrays so the main path handles its
/// error cleanly.
fn store_has_definition_ro(vm: &Vm, store: ObjRef, definition: ObjRef) -> Result<bool, VmError> {
    if vm.defs.is_unloaded(&vm.space, store) || vm.defs.is_failed(&vm.space, store) || is_slotless_resource(vm, store) {
        return Ok(true);
    }
    let Ok(definitions) = field(vm, store, "DynamicFlagDefinitions") else {
        return Ok(true);
    };
    let Ok(flags) = field(vm, store, "DynamicFlags") else {
        return Ok(true);
    };
    let (Some(defs), Some(entries)) = (definitions.elements(), flags.elements()) else {
        return Ok(true);
    };
    if defs.len() != entries.len() {
        return Ok(true);
    }
    Ok(defs.iter().any(|v| matches!(v, Value::Object(Some(o)) if *o == definition)))
}

/// Evaluates `definition` on `re`'s own flag store (`NATIVE_MAYA_ACTION_SKILL_TAIL.md` §1.3): `RuleEngine` /
/// `GearboxRuleEngine` never auto-creates missing entries (`None` -> `false`, zero writes).
fn store_path_answer(vm: &mut Vm, re: ObjRef, definition: ObjRef, test: FlagTest) -> Result<bool, VmError> {
    let kind = check_store(vm, re)?;
    let Some(index) = lookup_in_store(vm, re, kind, definition, true)? else {
        return Ok(false);
    };
    eval_flag_test_in_store(vm, re, index, test)
}

/// The `IFlagProvider` guard ahead of the chain's first side effect (lane FIX-FLAG-PROVIDER-ORDER, finding 1, and
/// review r1 of #630). Reads the chain in order, as the loop will reach it, by reads only.
fn provider_first(
    vm: &Vm,
    chain: &[Conditional],
    context: Option<ObjRef>,
    engine: &mut Option<Option<ObjRef>>,
    operator: u8,
) -> Result<(), VmError> {
    if context.is_none() {
        return Ok(());
    }
    let mut result = true;
    for (i, c) in chain.iter().enumerate() {
        let answer = match c.definition {
            None => false,
            Some(definition) => {
                if c.kind > 3 {
                    return Ok(());
                }
                if engine.is_none() {
                    *engine = Some(rule_engine(vm, context)?);
                }
                let resident = !vm.defs.is_unloaded(&vm.space, definition)
                    && !vm.defs.is_failed(&vm.space, definition)
                    && !is_slotless_resource(vm, definition);
                if resident && takes_store_path(vm, definition, engine.flatten())? {
                    let Some(re) = engine.flatten() else {
                        return Err(script("rule engine missing on store path".to_string()));
                    };
                    if !store_has_definition_ro(vm, re, definition)? {
                        // RuleEngine store miss: returns false with zero writes, no IFlagProvider needed.
                        false
                    } else {
                        if may_need_store(vm, definition)? {
                            interface(vm, FLAG_PROVIDER)?;
                        }
                        return Ok(());
                    }
                } else {
                    if (c.kind == 2 || c.kind == 3)
                        && resident
                        && object_field(vm, definition, "ValueResolver")?.is_none()
                    {
                        // Timed test on definition path with ValueResolver == None: returns false (§1.1 item 4).
                        // If TimeSeconds is an AttributeInitializationData struct, leave evaluation to the loop.
                        if matches!(c.time_seconds, Some(Value::Struct(_))) {
                            return Ok(());
                        }
                        false
                    } else if may_need_store(vm, definition)? {
                        interface(vm, FLAG_PROVIDER)?;
                        return Ok(());
                    } else {
                        // Loaded, with neither field: its context resolvers decide whether anything runs first.
                        let Ok(first) = first_resolver(vm, definition) else {
                            return Ok(());
                        };
                        if let Some(resolver) = first {
                            let resident = !vm.defs.is_unloaded(&vm.space, resolver) && !vm.defs.is_failed(&vm.space, resolver);
                            if resident && vm.attrs.context_resolver(&vm.space, resolver).is_err() {
                                return Ok(());
                            }
                            if vm.space.classes.by_path(FLAG_PROVIDER).is_none() {
                                return Err(not_read(MUTABLE_PATH.to_string()));
                            }
                            return Ok(());
                        }
                        if c.kind == 1 {
                            // IsFalse with neither field: the loop's own VmError::Script, with nothing run.
                            return Ok(());
                        }
                        false
                    }
                }
            }
        };
        result = if i == 0 {
            answer
        } else {
            match operator {
                0 => result || answer,
                1 => result && answer,
                _ => false,
            }
        };
        if (operator == 0 && result) || (operator == 1 && !result) {
            return Ok(());
        }
    }
    Ok(())
}

/// The refusal of [`provider_first`] for a reached context resolver while `IFlagProvider` is not loaded (review r1 of
/// #630, item 2).
pub const MUTABLE_PATH: &str = "a context resolver runs before the chain's store needs are known (it may set a \
     ValueResolver or EvaluationExpression), and the interface class GearboxFramework.IFlagProvider is not loaded (a \
     load is a write)";

/// The first resolver [`resolve`] reaches in a definition's `ContextResolverChain` (its first non-None entry, decoded
/// as `resolve` decodes it), by reads only. A malformed chain or entry is `resolve`'s own error.
fn first_resolver(vm: &Vm, definition: ObjRef) -> Result<Option<ObjRef>, VmError> {
    let chain = field(vm, definition, "ContextResolverChain")?;
    let entries = chain.elements().ok_or_else(|| script("ContextResolverChain is not an array".to_string()))?;
    for entry in entries {
        if let Some(resolver) = object_of(entry, "ContextResolverChain entry")? {
            return Ok(Some(resolver));
        }
    }
    Ok(None)
}

/// Whether a reached definition may still ask for `IFlagProvider` (module documentation), by reads only: a handle not
/// loaded yet, or a set `ValueResolver` or `EvaluationExpression`. A field the class does not declare, or one that
/// holds no object reference, counts as "may": the reads after the load report it.
fn may_need_store(vm: &Vm, definition: ObjRef) -> Result<bool, VmError> {
    if vm.defs.is_unloaded(&vm.space, definition) || is_slotless_resource(vm, definition) {
        return Ok(true);
    }
    let class = vm.space.heap.get(definition)?.class;
    if vm.space.classes.get_layout(class).is_some_and(|l| !l.is_defined()) {
        return Err(not_read(format!("{} is not defined", path_of(vm, definition))));
    }
    for name in ["ValueResolver", "EvaluationExpression"] {
        let Some(p) = vm.space.prop(class, name) else {
            return Ok(true);
        };
        if vm.defs.is_skipped_or_inherited(&vm.space, definition, p) {
            return Err(not_read(format!("skipped property {name} on {}", path_of(vm, definition))));
        }
        let Some(decl) = vm.space.classes.decl(p) else {
            return Ok(true);
        };
        if decl.array_dim != 1 {
            return Err(script(format!("{name} has array_dim {}, expected scalar (1)", decl.array_dim)));
        }
        match vm.space.read(definition, PropAddr::scalar(p))? {
            Value::Object(None) | Value::Interface(None) => {}
            _ => return Ok(true),
        }
    }
    Ok(false)
}

/// Whether a reached definition asks its context for [`AI_INTERFACE`] before anything changes that context (lane
/// PREFLIGHT-ORDER-LINK9-CAST), by reads only: a resident definition whose chain's first set entry
/// ([`first_resolver`], None entries skipped) is an [`AI_COMPONENT_RESOLVER`] (its script asks its source, the
/// context, first).
fn may_ask_ai_first(vm: &Vm, definition: ObjRef) -> Result<bool, VmError> {
    if vm.defs.is_unloaded(&vm.space, definition) || is_slotless_resource(vm, definition) {
        return Ok(false);
    }
    match first_resolver(vm, definition) {
        Ok(Some(resolver)) => is_a(vm, resolver, AI_COMPONENT_RESOLVER),
        Ok(None) | Err(_) => Ok(false),
    }
}

/// The preflight of the AI component resolver's first question (lane PREFLIGHT-ORDER-LINK9-CAST).
fn ai_question(vm: &Vm, context: ObjRef) -> Result<(), VmError> {
    let Some(iface) = vm.space.classes.by_path(AI_INTERFACE) else {
        return Ok(());
    };
    match vm.query_interface_read_only(&mut ow_vm::api::InterfaceAsking::default(), context, iface) {
        Err(VmError::NotYet(n)) if n.record != ow_vm::api::DISPATCH_RECORD => Err(n.into()),
        _ => Ok(()),
    }
}

/// Whether a definition takes the store path (note section 3, step 3.2) given `R`.
fn takes_store_path(vm: &Vm, definition: ObjRef, engine: Option<ObjRef>) -> Result<bool, VmError> {
    if engine.is_none() {
        return Ok(false);
    }
    let chain = field(vm, definition, "ContextResolverChain")?;
    let has_context = chain.elements().is_some_and(|e| e.iter().any(|v| matches!(v, Value::Object(Some(_)))));
    Ok(!has_context || object_field(vm, definition, "ValueResolver")?.is_none())
}

/// Returns whether `r` is one of the six concrete cooked `FlagValueResolver` subclasses (`§1.4`).
fn is_known_value_resolver(vm: &Vm, r: ObjRef) -> Result<bool, VmError> {
    for path in [
        RULE_ENGINE_RESOLVER,
        FUNCTION_RESOLVER,
        PROPERTY_RESOLVER,
        MULTIPLE_RESOLVER,
        FROM_CONTEXT_RESOLVER,
        TRANSFORMED_RESOLVER,
    ] {
        if is_a(vm, r, path)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `FlagDefinition.SetValue(context, value)` (`NATIVE_MAYA_ACTION_SKILL_TAIL.md` §1.5 item 1):
/// - If `ValueResolver == None`: returns `false` without touching `ContextResolverChain` or any store.
/// - Otherwise re-runs `ContextResolverChain` from `context` and dispatches to `ValueResolver.SetValue`.
fn definition_set_value(
    vm: &mut Vm,
    definition: ObjRef,
    context: ObjRef,
    answer: bool,
    depth: usize,
) -> Result<bool, VmError> {
    if depth > MAX_FLAG_DELEGATION_DEPTH {
        return Err(script("FlagDefinition delegation depth exceeded (possible cycle)".to_string()));
    }
    let Some(resolver) = object_field(vm, definition, "ValueResolver")? else {
        return Ok(false);
    };
    load(vm, resolver)?;
    if !is_known_value_resolver(vm, resolver)? {
        return Err(NotYet::not_read(
            format!("FlagDefinition: the value resolver class {} is not read", path_of(vm, resolver)),
            RECORD_TAIL,
        )
        .into());
    }
    let re_resolved = resolve(vm, definition, context)?;
    resolver_set_value(vm, resolver, definition, re_resolved, answer, depth + 1)
}

/// A flag definition's answer on the definition path (`NATIVE_FLAG_EXPRESSION_EVALUATE.md` §4.0 &
/// `NATIVE_MAYA_ACTION_SKILL_TAIL.md` §§1.1, 1.4, 1.5).
fn definition_answer(
    vm: &mut Vm,
    definition: ObjRef,
    context: Option<ObjRef>,
    test: FlagTest,
    depth: usize,
) -> Result<bool, VmError> {
    if depth > MAX_FLAG_DELEGATION_DEPTH {
        return Err(script("FlagDefinition delegation depth exceeded (possible cycle)".to_string()));
    }
    // Step 1: a None context answers false, and nothing else runs.
    let Some(context) = context else {
        return Ok(false);
    };
    // Timed tests (§1.1 item 4): None ValueResolver returns false immediately with zero writes.
    if test.is_timed() && object_field(vm, definition, "ValueResolver")?.is_none() {
        return Ok(false);
    }
    let resolved = resolve(vm, definition, context)?;
    let resolver = object_field(vm, definition, "ValueResolver")?;
    if let Some(r) = resolver {
        load(vm, r)?;
        if !is_known_value_resolver(vm, r)? {
            return Err(NotYet::not_read(
                format!("FlagDefinition: the value resolver class {} is not read", path_of(vm, r)),
                RECORD_TAIL,
            )
            .into());
        }
    }
    if let Some(expression) = object_field(vm, definition, "EvaluationExpression")? {
        let answer = call_evaluate(vm, expression, Some(resolved))?;
        if resolver.is_some() {
            let _ = definition_set_value(vm, definition, resolved, answer, depth + 1)?;
        }
        return match test {
            FlagTest::IsTrue => Ok(answer),
            FlagTest::IsFalse => Ok(!answer),
            FlagTest::HeldTrue(_) | FlagTest::HeldFalse(_) => {
                let Some(r) = resolver else {
                    return Ok(false);
                };
                resolver_test(vm, r, definition, resolved, test, depth + 1, false)
            }
        };
    }
    let Some(resolver) = resolver else {
        // Neither EvaluationExpression nor ValueResolver (§1.5 item 2):
        // IsTrue is false; IsFalse dereferences null ValueResolver in the executable -> VmError::Script in Off.
        return match test {
            FlagTest::IsTrue => Ok(false),
            FlagTest::IsFalse => Err(script(
                "FlagDefinition: IsFalse with neither an EvaluationExpression nor a ValueResolver".to_string(),
            )),
            FlagTest::HeldTrue(_) | FlagTest::HeldFalse(_) => Ok(false),
        };
    };
    resolver_test(vm, resolver, definition, resolved, test, depth + 1, true)
}

/// Dispatches `IsTrue` / `IsFalse` / `HasBeenTrueForXSeconds` / `HasBeenFalseForXSeconds` across all six
/// `FlagValueResolver` subclasses (`NATIVE_MAYA_ACTION_SKILL_TAIL.md` §1.4).
fn resolver_test(
    vm: &mut Vm,
    resolver: ObjRef,
    definition: ObjRef,
    resolved: ObjRef,
    test: FlagTest,
    depth: usize,
    allow_refresh: bool,
) -> Result<bool, VmError> {
    if is_a(vm, resolver, RULE_ENGINE_RESOLVER)? {
        let Some((store, kind)) = rule_engine_store(vm, resolved)? else {
            return Ok(false);
        };
        let Some(entry) = lookup_in_store(vm, store, kind, definition, allow_refresh)? else {
            return Ok(false);
        };
        return eval_flag_test_in_store(vm, store, entry, test);
    }
    if is_a(vm, resolver, FUNCTION_RESOLVER)? {
        let Some(store) = vm.query_interface(resolved, interface(vm, FLAG_PROVIDER)?)? else {
            return Ok(false);
        };
        let kind = check_store(vm, store)?;
        let Some(entry) = lookup_in_store(vm, store, kind, definition, allow_refresh)? else {
            return Ok(false);
        };
        function_update(vm, store, entry, resolver, resolved)?;
        return eval_flag_test_in_store(vm, store, entry, test);
    }
    if is_a(vm, resolver, PROPERTY_RESOLVER)? {
        let Some(prop_id) = resolve_flag_property(vm, resolver, resolved)? else {
            return Ok(false);
        };
        // Copy-on-read (§1.4 item 3): timed-flag expiry on the copy must NOT write back to the object's property.
        let mut copy = vm.space.read(resolved, PropAddr::scalar(prop_id))?.clone();
        let (answer, _) = eval_flag_test_on_value(vm, &mut copy, test)?;
        return Ok(answer);
    }
    if is_a(vm, resolver, MULTIPLE_RESOLVER)? {
        // 9-UPK census (§1.4 item 4): zero stock classes implement IFlagProviderGroup.
        if let Some(grp_iface) = vm.space.classes.by_path(FLAG_PROVIDER_GROUP)
            && vm.query_interface(resolved, grp_iface)?.is_some()
        {
            return Err(NotYet::not_read(
                format!(
                    "MultipleFlagValueResolver: IFlagProviderGroup member iterator on {} is not read",
                    path_of(vm, resolved)
                ),
                RECORD_TAIL,
            )
            .into());
        }
        return Ok(false);
    }
    if is_a(vm, resolver, FROM_CONTEXT_RESOLVER)? {
        let Some(sub_def) = object_field(vm, resolver, "MyFlagDef")? else {
            return Ok(false);
        };
        load(vm, sub_def)?;
        return definition_answer(vm, sub_def, Some(resolved), test, depth + 1);
    }
    if is_a(vm, resolver, TRANSFORMED_RESOLVER)? {
        let wanted = byte_of(&field(vm, resolver, "Transform")?, "TransformedFlagValueResolver.Transform")?;
        let matched = if is_a(vm, resolved, WILLOW_AI_PAWN)? {
            load(vm, resolved)?;
            byte_of(&field(vm, resolved, "TransformType")?, "WillowAIPawn.TransformType")? == wanted
        } else {
            false
        };
        return Ok(match test {
            FlagTest::IsTrue | FlagTest::HeldTrue(_) => matched,
            FlagTest::IsFalse | FlagTest::HeldFalse(_) => !matched,
        });
    }
    Err(NotYet::not_read(
        format!("FlagDefinition: the value resolver class {} is not read", path_of(vm, resolver)),
        RECORD_TAIL,
    )
    .into())
}

/// Dispatches `ValueResolver.SetValue(FlagDef, Context, Value)` across all six `FlagValueResolver` subclasses
/// (`NATIVE_MAYA_ACTION_SKILL_TAIL.md` §1.4).
fn resolver_set_value(
    vm: &mut Vm,
    resolver: ObjRef,
    definition: ObjRef,
    resolved: ObjRef,
    answer: bool,
    depth: usize,
) -> Result<bool, VmError> {
    if is_a(vm, resolver, RULE_ENGINE_RESOLVER)? {
        let Some((store, kind)) = rule_engine_store(vm, resolved)? else {
            return Ok(false);
        };
        let Some(entry) = lookup_in_store(vm, store, kind, definition, false)? else {
            return Ok(false);
        };
        set_flag(vm, store, entry, answer, false)?;
        return Ok(true);
    }
    if is_a(vm, resolver, FUNCTION_RESOLVER)? {
        let Some(store) = vm.query_interface(resolved, interface(vm, FLAG_PROVIDER)?)? else {
            return Ok(false);
        };
        let kind = check_store(vm, store)?;
        let Some(entry) = lookup_in_store(vm, store, kind, definition, false)? else {
            return Ok(false);
        };
        // SetValue updates the flag entry directly (refresh = false) without calling FunctionCall (§1.4 item 2).
        set_flag(vm, store, entry, answer, false)?;
        return Ok(true);
    }
    if is_a(vm, resolver, PROPERTY_RESOLVER)? {
        let Some(prop_id) = resolve_flag_property(vm, resolver, resolved)? else {
            return Ok(false);
        };
        let time = now(vm)?;
        let mut flag_val = vm.space.read(resolved, PropAddr::scalar(prop_id))?.clone();
        apply_set_flag_value(vm, &mut flag_val, answer, false, time)?;
        vm.space.write(resolved, PropAddr::scalar(prop_id), flag_val)?;
        return Ok(true);
    }
    if is_a(vm, resolver, MULTIPLE_RESOLVER)? || is_a(vm, resolver, TRANSFORMED_RESOLVER)? {
        return Ok(false);
    }
    if is_a(vm, resolver, FROM_CONTEXT_RESOLVER)? {
        let Some(sub_def) = object_field(vm, resolver, "MyFlagDef")? else {
            return Ok(false);
        };
        load(vm, sub_def)?;
        return definition_set_value(vm, sub_def, resolved, answer, depth + 1);
    }
    Err(NotYet::not_read(
        format!("FlagDefinition: the value resolver class {} is not read", path_of(vm, resolver)),
        RECORD_TAIL,
    )
    .into())
}

/// Resolves `ObjectPropertyFlagValueResolver.PropertyName` on `resolved`: returns `Some(PropId)` iff the class
/// declares a scalar `StructProperty` of struct `Core.Object.Flag`, else `None` (`§1.4 item 3`).
fn resolve_flag_property(
    vm: &mut Vm,
    resolver: ObjRef,
    resolved: ObjRef,
) -> Result<Option<ow_object::ids::PropId>, VmError> {
    let prop_name = match field(vm, resolver, "PropertyName")? {
        Value::Name(n) => vm.space.names.text(n).into_owned(),
        other => {
            return Err(script(format!(
                "ObjectPropertyFlagValueResolver.PropertyName holds {}, not a name",
                other.kind_name()
            )));
        }
    };
    if prop_name.is_empty() || prop_name.eq_ignore_ascii_case("None") {
        return Ok(None);
    }
    let class = vm.space.heap.get(resolved)?.class;
    if vm.space.classes.get_layout(class).is_some_and(|l| !l.is_defined()) {
        return Err(not_read(format!("{} is not defined (reading {prop_name})", path_of(vm, resolved))));
    }
    let Some(prop_id) = vm.space.prop(class, &prop_name) else {
        return Ok(None);
    };
    let Some(decl) = vm.space.classes.decl(prop_id) else {
        return Ok(None);
    };
    if decl.array_dim != 1 {
        return Ok(None);
    }
    let PropKind::Struct(sid) = decl.kind else {
        return Ok(None);
    };
    let is_flag = vm
        .space
        .classes
        .struct_layout(sid)
        .is_some_and(|l| l.path().as_str().eq_ignore_ascii_case(OBJECT_FLAG_STRUCT));
    if !is_flag {
        return Ok(None);
    }
    load(vm, resolved)?;
    if vm.defs.is_skipped_or_inherited(&vm.space, resolved, prop_id) {
        return Err(not_read(format!("skipped property {prop_name} on {}", path_of(vm, resolved))));
    }
    Ok(Some(prop_id))
}

/// The interface class at `path`, which must be loaded: the class tables only answer for a loaded class, and loading
/// one is a write the rule does not make (lane FIX-FLAG-IMPLEMENTS-NOTYET).
fn interface(vm: &Vm, path: &str) -> Result<ClassId, VmError> {
    vm.space
        .classes
        .by_path(path)
        .ok_or_else(|| not_read(format!("the interface class {path} is not loaded (a load is a write)")))
}

/// The context through the definition's `ContextResolverChain` (note section 4.0, step 2).
fn resolve(vm: &mut Vm, definition: ObjRef, context: ObjRef) -> Result<ObjRef, VmError> {
    let chain = field(vm, definition, "ContextResolverChain")?;
    let entries = chain.elements().ok_or_else(|| script("ContextResolverChain is not an array".to_string()))?.to_vec();
    let mut current = context;
    let attrs = vm.attrs.clone();
    for entry in entries {
        let Some(resolver) = object_of(&entry, "ContextResolverChain entry")? else {
            continue;
        };
        load(vm, resolver)?;
        let r = attrs.context_resolver(&vm.space, resolver).map_err(VmError::from)?;
        match r.resolve(&attrs, resolver, definition, Some(current), &mut EvalCx::new(vm)).map_err(VmError::from)? {
            Some(next) => {
                load(vm, next)?;
                current = next;
            }
            None => break,
        }
    }
    Ok(current)
}

/// The store `RuleEngineFlagValueResolver` reads for `context` (`NATIVE_MAYA_ACTION_SKILL_TAIL.md` §1.4 item 1):
/// `RuleEngine` or any `IFlagProvider` directly; else an `Engine.Pawn` with a non-None `Controller` whose rule engine
/// is non-None; else `None`.
fn rule_engine_store(vm: &mut Vm, context: ObjRef) -> Result<Option<(ObjRef, StoreKind)>, VmError> {
    if is_a(vm, context, RULE_ENGINE)? {
        let kind = check_store(vm, context)?;
        return Ok(Some((context, kind)));
    }
    if implements(vm, context, FLAG_PROVIDER)? {
        let kind = check_store(vm, context)?;
        return Ok(Some((context, kind)));
    }
    if is_a(vm, context, "Engine.Pawn")? {
        load(vm, context)?;
        if let Some(controller) = object_field(vm, context, "Controller")?
            && let Some(re) = rule_engine(vm, Some(controller))?
        {
            let kind = check_store(vm, re)?;
            return Ok(Some((re, kind)));
        }
    }
    Ok(None)
}

/// Validates and classifies one of the three cooked `IFlagProvider` stores (`GearboxMind`, `WillowPlayerController`,
/// `RuleEngine`/`GearboxRuleEngine`; `NATIVE_MAYA_ACTION_SKILL_TAIL.md` §1.3).
fn check_store(vm: &mut Vm, store: ObjRef) -> Result<StoreKind, VmError> {
    let kind = if is_a(vm, store, MIND)? {
        StoreKind::Mind
    } else if is_a(vm, store, WILLOW_PC)? {
        StoreKind::WillowPlayerController
    } else if is_a(vm, store, GEARBOX_RULE_ENGINE)? {
        StoreKind::GearboxRuleEngine
    } else if is_a(vm, store, RULE_ENGINE)? {
        StoreKind::RuleEngine
    } else {
        return Err(NotYet::not_read(
            format!("FlagDefinition: the flag store of a {} is not read", path_of(vm, store)),
            RECORD_TAIL,
        )
        .into());
    };
    load(vm, store)?;
    Ok(kind)
}

// ---------------------------------------------------------------------------------------------------------------
// Flag stores (GearboxMind, WillowPlayerController, RuleEngine / GearboxRuleEngine)
// ---------------------------------------------------------------------------------------------------------------

/// The `DynamicFlags` element struct of `store`'s class.
fn flags_struct(vm: &Vm, store: ObjRef) -> Result<StructId, VmError> {
    let class = vm.space.heap.get(store)?.class;
    let p = vm.space.prop(class, "DynamicFlags").ok_or_else(|| script(format!("{} declares no DynamicFlags", path_of(vm, store))))?;
    let decl = vm.space.classes.decl(p).ok_or_else(|| script("DynamicFlags has no declaration".to_string()))?;
    if decl.array_dim != 1 {
        return Err(script(format!("DynamicFlags has array_dim {}, expected scalar (1)", decl.array_dim)));
    }
    match &decl.kind {
        PropKind::Array(inner) => match inner.as_ref() {
            PropKind::Struct(s) => Ok(*s),
            _ => Err(script("DynamicFlags is not an array of structs".to_string())),
        },
        _ => Err(script("DynamicFlags is not an array".to_string())),
    }
}

fn write_field(vm: &mut Vm, o: ObjRef, name: &str, v: Value) -> Result<(), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| script(format!("{} declares no {name}", path_of(vm, o))))?;
    let decl = vm.space.classes.decl(p).ok_or_else(|| script(format!("{name} has no declaration")))?;
    if decl.array_dim != 1 {
        return Err(script(format!("{name} has array_dim {}, expected scalar (1)", decl.array_dim)));
    }
    vm.space.write(o, PropAddr::scalar(p), v)?;
    Ok(())
}

/// Looks up `definition` in `store` (`NATIVE_MAYA_ACTION_SKILL_TAIL.md` §1.3):
/// - `RuleEngine` / `GearboxRuleEngine`: does NOT auto-create on miss (`Ok(None)`, zero writes).
/// - `GearboxMind` / `WillowPlayerController`: auto-creates on miss.
/// - When an entry is found and `allow_refresh` is true, refreshes `EvaluationExpression` once per `TimeSeconds` using
///   `store` (Mind/WPC), `None` (base `RuleEngine`), or `MyGearboxMind` (`GearboxRuleEngine`).
fn lookup_in_store(
    vm: &mut Vm,
    store: ObjRef,
    kind: StoreKind,
    definition: ObjRef,
    allow_refresh: bool,
) -> Result<Option<usize>, VmError> {
    let definitions = field(vm, store, "DynamicFlagDefinitions")?;
    let flags = field(vm, store, "DynamicFlags")?;
    let (Some(defs), Some(entries)) = (definitions.elements(), flags.elements()) else {
        return Err(script("DynamicFlagDefinitions or DynamicFlags is not an array".to_string()));
    };
    if defs.len() != entries.len() {
        return Err(not_read("a flag store whose DynamicFlagDefinitions and DynamicFlags are out of step".to_string()));
    }
    let index = match defs.iter().position(|v| matches!(v, Value::Object(Some(o)) if *o == definition)) {
        Some(i) => i,
        None => {
            if !kind.auto_create() {
                return Ok(None);
            }
            let s = flags_struct(vm, store)?;
            let zero = vm.space.classes.struct_defaults(s).map_err(|e| script(e.to_string()))?;
            let mut defs = defs.to_vec();
            let mut entries = entries.to_vec();
            defs.push(Value::Object(Some(definition)));
            entries.push(zero);
            let i = defs.len() - 1;
            write_field(vm, store, "DynamicFlagDefinitions", Value::array(defs))?;
            write_field(vm, store, "DynamicFlags", Value::array(entries))?;
            i
        }
    };
    if allow_refresh && let Some(expr) = object_field(vm, definition, "EvaluationExpression")? {
        let entry = entry_value(vm, store, index)?;
        let last_eval = float_of(struct_field(vm, &entry, "LastEvaluatedExpressionTime")?, "LastEvaluatedExpressionTime")?;
        let current_time = now(vm)?;
        if last_eval != current_time {
            let refresh_ctx = match kind {
                StoreKind::Mind | StoreKind::WillowPlayerController => Some(store),
                StoreKind::RuleEngine => None,
                StoreKind::GearboxRuleEngine => {
                    let mind = object_field(vm, store, "MyGearboxMind")?;
                    if let Some(m) = mind {
                        load(vm, m)?;
                    }
                    mind
                }
            };
            let ans = call_evaluate(vm, expr, refresh_ctx)?;
            set_flag(vm, store, index, ans, false)?;
            update_entry(vm, store, index, |vm, e| {
                *struct_field_mut(vm, e, "LastEvaluatedExpressionTime")? = Value::Float(current_time);
                Ok(())
            })?;
        }
    }
    Ok(Some(index))
}

fn entry_value(vm: &Vm, store: ObjRef, index: usize) -> Result<Value, VmError> {
    let flags = field(vm, store, "DynamicFlags")?;
    flags.elements().and_then(|e| e.get(index)).cloned().ok_or_else(|| script("a flag entry past DynamicFlags".to_string()))
}

fn update_entry(
    vm: &mut Vm,
    store: ObjRef,
    index: usize,
    f: impl FnOnce(&Vm, &mut Value) -> Result<(), VmError>,
) -> Result<(), VmError> {
    let flags = field(vm, store, "DynamicFlags")?;
    let mut entries = flags.elements().map(<[Value]>::to_vec).unwrap_or_default();
    let entry = entries.get_mut(index).ok_or_else(|| script("a flag entry past DynamicFlags".to_string()))?;
    f(vm, entry)?;
    write_field(vm, store, "DynamicFlags", Value::array(entries))
}

fn flag_get(vm: &Vm, entry: &Value, name: &str) -> Result<Value, VmError> {
    Ok(struct_field(vm, struct_field(vm, entry, "DynamicFlag")?, name)?.clone())
}

/// Applies `Object.Flag.SetValue(value, refresh)` in place on a `Core.Object.Flag` struct value
/// (`NATIVE_MAYA_ACTION_SKILL_TAIL.md` §1.1 item 2): transitions clear the opposite timestamp (`LoweredTime = 0.0` on
/// raise, `RaisedTime = 0.0` on lower) and always clear `Duration = 0.0`.
fn apply_set_flag_value(vm: &Vm, flag_val: &mut Value, value: bool, refresh: bool, time: f32) -> Result<(), VmError> {
    let was = byte_of(struct_field(vm, flag_val, "Value")?, "Flag.Value")? != 0;
    if value != was {
        *struct_field_mut(vm, flag_val, "Value")? = Value::Byte(u8::from(value));
        *struct_field_mut(vm, flag_val, "Raised")? = Value::Byte(u8::from(value));
        *struct_field_mut(vm, flag_val, "Lowered")? = Value::Byte(u8::from(!value));
        if value {
            *struct_field_mut(vm, flag_val, "RaisedTime")? = Value::Float(time);
            *struct_field_mut(vm, flag_val, "LoweredTime")? = Value::Float(0.0);
        } else {
            *struct_field_mut(vm, flag_val, "LoweredTime")? = Value::Float(time);
            *struct_field_mut(vm, flag_val, "RaisedTime")? = Value::Float(0.0);
        }
    } else if refresh {
        *struct_field_mut(vm, flag_val, if value { "RaisedTime" } else { "LoweredTime" })? = Value::Float(time);
    }
    *struct_field_mut(vm, flag_val, "Duration")? = Value::Float(0.0);
    Ok(())
}

/// Sets the flag in `store.DynamicFlags[index]`; `refresh` stamps the time again when the value does not change.
fn set_flag(vm: &mut Vm, store: ObjRef, index: usize, value: bool, refresh: bool) -> Result<(), VmError> {
    let time = now(vm)?;
    update_entry(vm, store, index, |vm, e| {
        let flag_val = struct_field_mut(vm, e, "DynamicFlag")?;
        apply_set_flag_value(vm, flag_val, value, refresh, time)
    })
}

/// Evaluates `test` on a `Core.Object.Flag` struct value after running timed-flag expiry (`§1.1 items 2-3`).
/// Returns `(answer, expired)` where `expired` is true iff the struct value was mutated by expiry.
fn eval_flag_test_on_value(vm: &Vm, flag_val: &mut Value, test: FlagTest) -> Result<(bool, bool), VmError> {
    let mut value = byte_of(struct_field(vm, flag_val, "Value")?, "Flag.Value")? != 0;
    let duration = float_of(struct_field(vm, flag_val, "Duration")?, "Flag.Duration")?;
    if !duration.is_finite() {
        return Err(script(format!("Flag.Duration is not finite ({duration})")));
    }
    let need_time = test.is_timed() || (value && duration > 0.0001);
    let time = if need_time {
        let t = now(vm)?;
        if !t.is_finite() {
            return Err(script(format!("WorldInfo.TimeSeconds is not finite ({t})")));
        }
        Some(t)
    } else {
        None
    };
    let mut expired = false;
    if value && duration > 0.0001 {
        let t = time.ok_or_else(|| script("missing world time for timed flag expiry".to_string()))?;
        let raised = float_of(struct_field(vm, flag_val, "RaisedTime")?, "Flag.RaisedTime")?;
        if !raised.is_finite() {
            return Err(script(format!("Flag.RaisedTime is not finite ({raised})")));
        }
        if t < raised || t - raised > duration {
            apply_set_flag_value(vm, flag_val, false, false, t)?;
            value = false;
            expired = true;
        }
    }
    let answer = match test {
        FlagTest::IsTrue => value,
        FlagTest::IsFalse => !value,
        FlagTest::HeldTrue(threshold) => {
            if !threshold.is_finite() {
                return Err(script(format!("Flag hold threshold is not finite ({threshold})")));
            }
            let t = time.ok_or_else(|| script("missing world time for HeldTrue flag test".to_string()))?;
            let elapsed = if value {
                let raised = float_of(struct_field(vm, flag_val, "RaisedTime")?, "Flag.RaisedTime")?;
                if !raised.is_finite() {
                    return Err(script(format!("Flag.RaisedTime is not finite ({raised})")));
                }
                if t > raised { t - raised } else { 0.0 }
            } else {
                0.0
            };
            threshold <= elapsed
        }
        FlagTest::HeldFalse(threshold) => {
            if !threshold.is_finite() {
                return Err(script(format!("Flag hold threshold is not finite ({threshold})")));
            }
            let t = time.ok_or_else(|| script("missing world time for HeldFalse flag test".to_string()))?;
            let elapsed = if value {
                0.0
            } else {
                let lowered = float_of(struct_field(vm, flag_val, "LoweredTime")?, "Flag.LoweredTime")?;
                if !lowered.is_finite() {
                    return Err(script(format!("Flag.LoweredTime is not finite ({lowered})")));
                }
                if t > lowered { t - lowered } else { 0.0 }
            };
            threshold <= elapsed
        }
    };
    Ok((answer, expired))
}

/// Evaluates `test` on `store.DynamicFlags[index].DynamicFlag`, writing back on timed-flag expiry.
fn eval_flag_test_in_store(vm: &mut Vm, store: ObjRef, index: usize, test: FlagTest) -> Result<bool, VmError> {
    let entry = entry_value(vm, store, index)?;
    let mut flag_val = struct_field(vm, &entry, "DynamicFlag")?.clone();
    let (answer, expired) = eval_flag_test_on_value(vm, &mut flag_val, test)?;
    if expired {
        update_entry(vm, store, index, |vm, e| {
            *struct_field_mut(vm, e, "DynamicFlag")? = flag_val;
            Ok(())
        })?;
    }
    Ok(answer)
}

fn check_struct_defined(
    classes: &ow_object::layout::ClassTable,
    sid: ow_object::ids::StructId,
    stack: &mut Vec<ow_object::ids::StructId>,
) -> Result<(), String> {
    if stack.contains(&sid) {
        return Err("cyclic struct layout".to_string());
    }
    let Some(layout) = classes.struct_layout(sid) else {
        return Err("struct layout is not defined".to_string());
    };
    stack.push(sid);
    for (_, decl) in layout.fields() {
        if let PropKind::Struct(nested) = decl.kind {
            check_struct_defined(classes, nested, stack)?;
        }
    }
    stack.pop();
    Ok(())
}

fn checked_zero_value(vm: &Vm, kind: &PropKind) -> Result<Value, VmError> {
    if let PropKind::Struct(sid) = kind {
        let mut stack = Vec::new();
        check_struct_defined(&vm.space.classes, *sid, &mut stack)
            .map_err(|e| script(format!("FunctionCall parameter: {e}")))?;
    }
    Ok(vm.space.classes.zero_value(kind))
}

/// `ObjectFunctionFlagValueResolver` (`NATIVE_MAYA_ACTION_SKILL_TAIL.md` §1.4 item 2):
/// when `now - last_changed >= CheckRate`, parses the function name from `FunctionCall`, calls it with zero-filled
/// arguments (returning `0.0` without error if missing/empty), converts only `Float`/`Int`/`Bool` returns (else `0.0`),
/// rounds with round-to-nearest-even (`f32::round_ties_even()`), and updates the flag with `refresh = true`.
fn function_update(
    vm: &mut Vm,
    store: ObjRef,
    index: usize,
    resolver: ObjRef,
    context: ObjRef,
) -> Result<(), VmError> {
    let rate = float_of(&field(vm, resolver, "CheckRate")?, "CheckRate")?;
    let raw_call = match field(vm, resolver, "FunctionCall")? {
        Value::Str(s) => s.to_string(),
        other => return Err(script(format!("FunctionCall holds {}, not a string", other.kind_name()))),
    };
    let entry = entry_value(vm, store, index)?;
    let value = byte_of(&flag_get(vm, &entry, "Value")?, "Flag.Value")? != 0;
    let changed = float_of(&flag_get(vm, &entry, if value { "RaisedTime" } else { "LoweredTime" })?, "the flag's time")?;
    if now(vm)? - changed < rate {
        return Ok(());
    }
    let fn_name = raw_call
        .trim()
        .split(|ch: char| ch.is_whitespace() || ch == '(')
        .next()
        .unwrap_or("");
    let numeric: f32 = if fn_name.is_empty() {
        0.0
    } else if let Some(f) = resolve_method(vm, context, fn_name)? {
        let params = vm.function(f).map(|d| d.params.clone()).unwrap_or_default();
        let mut args = Vec::with_capacity(params.len());
        for p in &params {
            args.push(checked_zero_value(vm, &p.kind)?);
        }
        match vm.call(f, Some(context), args)?.ret {
            Value::Float(x) => x,
            Value::Int(i) => i as f32,
            Value::Bool(b) => if b { 1.0 } else { 0.0 },
            // Only FloatProperty, IntProperty, and BoolProperty convert; all other types yield 0.0 (§1.4 item 2).
            _ => 0.0,
        }
    } else {
        // Non-throwing FindFunction miss yields 0.0 without error (§1.4 item 2).
        0.0
    };
    let rounded = numeric.round_ties_even();
    set_flag(vm, store, index, rounded != 0.0 && !rounded.is_nan(), true)
}

/// An expression's `Evaluate(context)` through the VM; a nested flag evaluator goes through this rule directly (with
/// VM-scoped active-path cycle rejection). The counters see the writes of either (`NATIVE_MAYA_ACTION_SKILL_TAIL.md`
/// §1.5 item 3).
fn call_evaluate(vm: &mut Vm, expression: ObjRef, context: Option<ObjRef>) -> Result<bool, VmError> {
    if is_a(vm, expression, EVALUATOR)? {
        return evaluate(vm, Some(expression), context);
    }
    if !is_a(vm, expression, EXPRESSION_EVALUATOR)? {
        return Err(script(format!(
            "EvaluationExpression {} is not an Engine.ExpressionEvaluator",
            path_of(vm, expression)
        )));
    }
    load(vm, expression)?;
    let Some(f) = resolve_method(vm, expression, "Evaluate")? else {
        return Err(script(format!(
            "Evaluate on {} (its class declares no such function)",
            path_of(vm, expression)
        )));
    };
    match vm.call(f, Some(expression), vec![Value::Object(context)])?.ret {
        Value::Bool(b) => Ok(b),
        other => Err(script(format!("an expression's Evaluate answered {}, not a bool", other.kind_name()))),
    }
}

#[cfg(test)]
#[path = "flag_expression_tests.rs"]
mod tests;
