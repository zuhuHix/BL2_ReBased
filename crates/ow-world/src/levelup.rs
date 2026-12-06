//! Owner: lane W5-POOLS. The level-up rebase: `RecalculateAttributeInitializedState` on a controller
//! (NATIVE_LEVEL_UP_ATTRIBUTES.md sections 1 and 2). AI-assisted (Claude Code).
//!
//! **Confirmed in game 2026-10-07 (lane L1, two local captures, REALGAME_GROUND_TRUTH.md):** the player controller's
//! call rewrites the health pool's base and effective maximum and leaves current health untouched; nothing else of the
//! controller, pawn, replication info or pools changed inside it. The rest is read from the executable and
//! **UNVERIFIED**.
//!
//! **What the call does here**, in the record's order (the controller-class part, then the player-controller part):
//! 1. *Class-level pawn attributes* (only with a pawn that is not a vehicle and a `CharacterClass`): the encumbrance
//!    resistance value and twelve damage-modifier attributes from the class's init data. In `ParityMode::Off` they are
//!    written (lane IMPL-LINKS-13-14, NATIVE_LINKS_13_14.md section 3, #796 r1; UNVERIFIED), the controller as the
//!    context source: `Pawn.EncumbranceResistance`'s value only, from `BaseEncumbranceResistance`; then for Normal,
//!    Explosive, Shock, Corrosive, Incendiary and Amp in that order, `<Kind>ImpactDamageModifier` from
//!    `Base<Kind>DamageModifiers.ResistanceToImpact` and `<Kind>StatusEffectDamageModifier` from its
//!    `ResistanceToStatusEffect`, each by its base with the value recomputed from its stack ([`plan_class_part`]). The
//!    plan (declarations, each init-data definition and its chains' resolvers resident, else `NotRead` naming it) is
//!    made before any write; the writes come before the pool rebase.
//! 2. *Pool rebase, always* (even with no pawn): `ResourcePoolManager.RecalculateBaseValues` on the controller's
//!    `ResourcePoolManager`, which runs the installed script `ResourcePool.CalculateBaseValues(true)` on every pool
//!    in slot order (`crate::pools::recalculate_base_values`). The script sets each pool's base maximum from its
//!    definition with the pool's `AssociatedProvider` as context, keeps the modifier stack, and moves current only
//!    when the pool was full at its last `UpdateLastValues` (the follow rule, script).
//! 3. *Status-effect resistances* (a `WillowPlayerController` with a `MyWillowPawn` that has a `StatusEffectComp`,
//!    and a `WillowCharacterClassDefinition`): ten stack attributes of the status component (`RESISTANCES`), written
//!    after the pool rebase by base + stack recompute with no change notification (`RECORD_GAPS` section 3.4,
//!    UNVERIFIED in game).
//!
//! In `ParityMode::Reference` steps 1 and 3 are skipped and their conditions are not read (no `CharacterClass`,
//! `Pawn` or `MyWillowPawn`), as the C++ does (`src/mission_script.cpp`: "not modelled"; for Maya's class the data
//! are the constants 0 and 1). A stand-in pinned by `tests/mission_script_test.py` (scenarios S7 and S7b, `--slice-run`)
//! (W6 lanes). Every refusal is decided before the rebase, so a `NotYet` changes nothing.
//!
//! **The `WillowMind` override** (NATIVE_MIND_ROUTE.md section 3, NATIVE_SET_DEFAULT_PHYSICS_AND_SPAWN_BALANCE.md
//! section 4.1, and `RECORD_GAPS` sections 3.1–3.4; Off only; Reference has no stand-in and stays `NotYet { NotPorted }`),
//! in the game's order: the skill refresh, then the shared controller part above, then the mind's own part
//! ([`plan_mind_part`]). Every refusal of the controller part's class-level step and of the mind's own part is decided
//! first, before the skill refresh writes; an evaluator refusal of the mind part after an earlier write is prefixed.
//! Before all of it the spawn's balance step runs when the spawn recorded one ([`crate::spawn_balance::run_step`]).
//! The `WillowMind` key is bound to this rule too ([`NATIVE_KEYS`]).
//!
//! **Not read:** the `WillowVehicle` thunk (its own native, not registered
//! here). No change notification is sent and no script event fires (record section 1).

use std::rc::Rc;

use ow_core::{NotYet, ParityMode};
use ow_object::ids::{ObjRef, PropAddr, PropId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, NativePack, Vm};
use ow_vm::error::VmError;

use crate::actors::object;
use crate::pools::{self, is_a};

/// The record.
pub const RECORD: &str = "NATIVE_LEVEL_UP_ATTRIBUTES.md sections 1-2";
/// The gaps record closing all remaining `NotRead` stops in this module.
pub const RECORD_GAPS: &str = "docs/verification/NATIVE_WORLD_NAV_DATASTORE_LEVELUP_AND_PATH_NAME_GAPS.md";

/// The script-callable keys the installed packages declare (one shared thunk calls the class's virtual).
pub const NATIVE_KEYS: [&str; 2] = [
    "Controller.RecalculateAttributeInitializedState()",
    "WillowPlayerController.RecalculateAttributeInitializedState()",
];
/// The `WillowMind` key, bound in Off only (lane IMPL-SETDEFAULTPHYSICS-AND-MIND-RECALC, the note's section 4.1;
/// review of #792, item 4: Reference keeps it unbound, as before).
pub const MIND_KEY: &str = "WillowMind.RecalculateAttributeInitializedState()";

/// What [`recalculate_attribute_initialized_state`] ran.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Recalculated {
    /// Steps 1 and 3 were not run and their conditions not read (Reference mode, as the C++).
    pub class_parts_skipped: bool,
    /// The manager whose pools were rebased (None: no manager, nothing rebased).
    pub manager: Option<ObjRef>,
}

/// `RecalculateAttributeInitializedState()` on `controller` (module documentation).
pub fn recalculate_attribute_initialized_state(
    vm: &mut Vm,
    controller: ObjRef,
) -> Result<Recalculated, VmError> {
    let mind = is_a(&vm.space, controller, "WillowMind")?;
    if mind && vm.parity == ParityMode::Reference {
        return Err(NotYet::not_ported(
            "the WillowMind override of RecalculateAttributeInitializedState (no C++ stand-in)",
            RECORD_GAPS,
        )
        .into());
    }
    // The marks and prefix wrapper is Off's (review of #792, item 4): Reference's refusals keep their text.
    let entry = marks(vm);
    let off = vm.parity == ParityMode::Off;
    let result = (|| -> Result<Recalculated, VmError> {
        if mind {
            crate::spawn_balance::run_step(vm, controller)?;
        }
        let skipped = vm.parity == ParityMode::Reference;
        // The refusals up front: step 1 (class-level part), step 3 (player status-effect resistances), then mind part.
        let class_part = if skipped { None } else { plan_class_part(vm, controller)? };
        let player_resistances = if skipped { None } else { plan_player_resistances(vm, controller)? };
        let part = if mind { plan_mind_part(vm, controller)? } else { None };
        if mind {
            skill_refresh(vm, controller)?;
        }
        if let Some(class_part) = class_part {
            apply_mind_part(vm, controller, &class_part)?;
        }
        let manager = if off {
            object_checked(vm, controller, "ResourcePoolManager", "RecalculateAttributeInitializedState")?
        } else {
            object(&vm.space, controller, "ResourcePoolManager")?
        };
        pools::recalculate_base_values(vm, manager)?;
        if let Some(player_resistances) = player_resistances {
            apply_mind_part(vm, controller, &player_resistances)?;
        }
        if let Some(part) = part {
            apply_mind_part(vm, controller, &part)?;
        }
        Ok(Recalculated { class_parts_skipped: skipped, manager })
    })();
    match result {
        Err(e) if off && marks(vm) != entry => Err(pools::after_partial_writes(e)),
        other => other,
    }
}

/// Step 1 alone, the class-level part (module documentation): planned, then written, as
/// [`recalculate_attribute_initialized_state`] does it; `false` when the part does not apply (no `Pawn`, no
/// `CharacterClass`, or a vehicle pawn). Off only, else a registration refusal. For a harness or test that checks the
/// part's inputs without the rest of the recalculation (review of #803, item 1).
pub fn run_class_part(vm: &mut Vm, controller: ObjRef) -> Result<bool, VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: "the class-level part".to_string(),
            reason: "the class-level part alone is an Off entry; Reference skips step 1",
        });
    }
    let Some(part) = plan_class_part(vm, controller)? else { return Ok(false) };
    apply_mind_part(vm, controller, &part)?;
    Ok(true)
}

/// #518's counters (writes, RNG draws, definition loads, and class code loads).
fn marks(vm: &Vm) -> (u64, u64, u64, u64) {
    (
        vm.space.heap.committed_writes(),
        vm.rng.draws(),
        vm.defs.load_transitions(),
        vm.class_code_loads(),
    )
}

fn check_not_skipped(vm: &Vm, o: ObjRef, prop: PropId, name: &str, what: &str) -> Result<(), VmError> {
    let mut cur = Some(o);
    let mut hops = 0usize;
    while let Some(at) = cur {
        if vm.defs.is_skipped_or_inherited(&vm.space, at, prop) {
            return Err(NotYet::not_read(
                format!("{what}: {name} was skipped when decoded"),
                RECORD_GAPS,
            )
            .into());
        }
        hops += 1;
        if hops >= 64 {
            break;
        }
        cur = vm.space.heap.get(at).ok().and_then(|x| x.archetype);
    }
    Ok(())
}

fn is_a_checked(vm: &Vm, o: ObjRef, short: &str, what: &str) -> Result<bool, VmError> {
    let mut cur = Some(vm.space.heap.get(o)?.class);
    let mut steps = 0usize;
    while let Some(c) = cur.filter(|_| steps < 256) {
        steps += 1;
        let Some(l) = vm.space.classes.get_layout(c) else {
            return Ok(false);
        };
        if l.path().name().eq_ignore_ascii_case(short) {
            return Ok(true);
        }
        if !l.is_defined() {
            return Err(NotYet::not_read(
                format!("{what}: class {} is not defined (ancestry cannot be resolved)", l.path().as_str()),
                RECORD_GAPS,
            )
            .into());
        }
        cur = l.super_class();
    }
    Ok(false)
}

fn object_checked(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<ObjRef>, VmError> {
    let cls = vm.space.heap.get(o)?.class;
    if let Some(p) = vm.space.prop(cls, name) {
        check_not_skipped(vm, o, p, name, what)?;
    }
    object(&vm.space, o, name)
}

fn read_checked(vm: &Vm, o: ObjRef, prop: PropId, name: &str, what: &str) -> Result<Value, VmError> {
    check_not_skipped(vm, o, prop, name, what)?;
    Ok(vm.space.read(o, PropAddr::scalar(prop))?.clone())
}

/// The ten resistances of the mind's own part, in the note's order (section 4.1).
pub const RESISTANCES: [&str; 10] = [
    "IgniteChance",
    "ShockChance",
    "CorrosiveChance",
    "SlowChance",
    "AmpChance",
    "IgniteDuration",
    "ShockDuration",
    "CorrosiveDuration",
    "SlowDuration",
    "AmpDuration",
];
/// A definition the mind part reads that the store has not loaded.
pub const MIND_NOT_LOADED: &str =
    "the WillowMind part of RecalculateAttributeInitializedState: an object the store has not loaded (a load is a write)";

/// Where one value of the mind part lands: a resistance, a stack attribute (written by its base, the value recomputed
/// from its stack), or `CommerceMarkup`, a plain float written as the value (review of #792, item 3).
#[derive(Debug, Clone, Copy)]
enum Target {
    Stack(ObjRef, ow_object::layout::AttrCompanions),
    Plain(ObjRef, ow_object::ids::PropId),
}

/// The mind part's plan: each value's init data and where it lands, in write order.
#[derive(Debug, Clone)]
pub struct MindPart {
    writes: Vec<(ow_attr::api::InitData, Target)>,
}

fn mind_bad(message: impl Into<String>) -> VmError {
    VmError::Script { function: "WillowMind.RecalculateAttributeInitializedState".to_string(), message: message.into() }
}

fn mind_resident(vm: &Vm, o: ObjRef) -> Result<(), VmError> {
    if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) {
        return Err(NotYet::not_ported(MIND_NOT_LOADED, RECORD_GAPS).into());
    }
    let x = vm.space.heap.get(o)?;
    let slotless = vm.space.classes.get_layout(x.class).is_some_and(|l| x.slots.len() < l.slot_count() as usize);
    if slotless {
        return Err(NotYet::not_ported(MIND_NOT_LOADED, RECORD_GAPS).into());
    }
    Ok(())
}

/// `o`'s scalar (`array_dim == 1`) `name`'s declaration.
fn decl_of(vm: &Vm, o: ObjRef, name: &str) -> Result<(ow_object::ids::PropId, ow_object::layout::PropertyDecl), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| mind_bad(format!("no {name}")))?;
    let d = vm.space.classes.decl(p).cloned().ok_or_else(|| mind_bad(format!("{name} undeclared")))?;
    if d.array_dim != 1 {
        return Err(mind_bad(format!("{name} has array_dim {}, expected scalar (1)", d.array_dim)));
    }
    Ok((p, d))
}

/// The init data `field` of the AI class, and its definitions checked resident (with their chains' resolvers).
fn init_data_of(vm: &mut Vm, class: ObjRef, field: &str) -> Result<ow_attr::api::InitData, VmError> {
    let (p, d) = decl_of(vm, class, field)?;
    if !matches!(d.kind, ow_object::layout::PropKind::Struct(_)) {
        return Err(mind_bad(format!("{field} is not declared as a struct")));
    }
    let v = read_checked(vm, class, p, field, "WillowMind.RecalculateAttributeInitializedState")?;
    init_data_resident(vm, &v, mind_resident)
}

/// The init data in the struct value `v`, its definitions checked resident by `resident` (with their chains'
/// resolvers, which the evaluator's read preflight checks).
fn init_data_resident(
    vm: &mut Vm,
    v: &Value,
    resident: fn(&Vm, ObjRef) -> Result<(), VmError>,
) -> Result<ow_attr::api::InitData, VmError> {
    let data = ow_attr::eval::init_data(&vm.space, v)?;
    if let Some(attr) = data.base_value_attribute {
        resident(vm, attr)?;
        let attrs = vm.attrs.clone();
        attrs.preflight_read_resident(attr, &mut ow_attr::api::EvalCx::new(vm))?;
    }
    if let Some(def) = data.initialization_definition {
        resident(vm, def)?;
    }
    Ok(data)
}

/// The damage kinds of the class-level part, in its write order (NATIVE_LINKS_13_14.md section 3).
pub const DAMAGE_KINDS: [&str; 6] = ["Normal", "Explosive", "Shock", "Corrosive", "Incendiary", "Amp"];
/// A class-level part object the store has not loaded (the text names it).
pub const CLASS_NOT_LOADED: &str =
    "the class-level part of RecalculateAttributeInitializedState: an object the store has not loaded (a load is a write)";
/// The record of the class-level part.
pub const RECORD_CLASS: &str = "NATIVE_LINKS_13_14.md section 3";

fn class_bad(message: impl Into<String>) -> VmError {
    VmError::Script { function: "RecalculateAttributeInitializedState".to_string(), message: message.into() }
}

/// [`CLASS_NOT_LOADED`] naming `o` (its handle's path, else its class's).
fn class_resident(vm: &Vm, o: ObjRef) -> Result<(), VmError> {
    if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) {
        let named = vm.defs.handle_path(o).unwrap_or_else(|| ow_attr::eval::class_path(&vm.space, o));
        return Err(NotYet::not_ported(format!("{CLASS_NOT_LOADED}: {named}"), RECORD_GAPS).into());
    }
    let x = vm.space.heap.get(o)?;
    let slotless = vm.space.classes.get_layout(x.class).is_some_and(|l| x.slots.len() < l.slot_count() as usize);
    if slotless {
        let named = vm.defs.handle_path(o).unwrap_or_else(|| ow_attr::eval::class_path(&vm.space, o));
        return Err(NotYet::not_ported(format!("{CLASS_NOT_LOADED}: {named}"), RECORD_GAPS).into());
    }
    Ok(())
}

/// The class-level part, planned (module documentation, step 1): `None` without a pawn, with a `Vehicle` pawn, or
/// without a `CharacterClass`. Reads only, loads nothing.
fn plan_class_part(vm: &mut Vm, controller: ObjRef) -> Result<Option<MindPart>, VmError> {
    const WHAT: &str = "RecalculateAttributeInitializedState";
    let class = object_checked(vm, controller, "CharacterClass", WHAT)?;
    let pawn = object_checked(vm, controller, "Pawn", WHAT)?;
    let (Some(class), Some(pawn)) = (class, pawn) else { return Ok(None) };
    if is_a_checked(vm, pawn, "Vehicle", WHAT)? {
        return Ok(None);
    }
    class_resident(vm, class)?;
    class_resident(vm, pawn)?;
    let struct_field = |vm: &Vm, field: &str| -> Result<Value, VmError> {
        let (p, d) = decl_of(vm, class, field).map_err(|_| class_bad(format!("the class declares no {field}")))?;
        if !matches!(d.kind, ow_object::layout::PropKind::Struct(_)) {
            return Err(class_bad(format!("{field} is not declared as a struct")));
        }
        read_checked(vm, class, p, field, WHAT)
    };
    let member = |vm: &Vm, v: &Value, field: &str, name: &str| -> Result<Value, VmError> {
        let s = v.as_struct().ok_or_else(|| class_bad(format!("{field} is not a struct value")))?;
        let layout = vm.space.classes.struct_layout(s.ty).ok_or_else(|| class_bad(format!("{field}'s struct has no layout")))?;
        let n = vm.space.names.find(name).ok_or_else(|| class_bad(format!("{field} declares no {name}")))?;
        let (i, d) = layout.field(n).ok_or_else(|| class_bad(format!("{field} declares no {name}")))?;
        if d.array_dim != 1 || !matches!(d.kind, ow_object::layout::PropKind::Struct(_)) {
            return Err(class_bad(format!("{field}.{name} is not declared as a scalar struct")));
        }
        let idx = usize::try_from(i).map_err(|_| class_bad(format!("{field}.{name} has negative slot index {i}")))?;
        s.fields
            .get(idx)
            .cloned()
            .ok_or_else(|| class_bad(format!("{field}.{name} slot {idx} missing")))
    };
    let mut writes = Vec::new();
    // The encumbrance resistance: the value only (a float, or the value of an attribute).
    let v = struct_field(vm, "BaseEncumbranceResistance")?;
    let data = init_data_resident(vm, &v, class_resident)?;
    let target = match decl_of(vm, pawn, "EncumbranceResistance") {
        Ok((p, d))
            if matches!(d.kind, ow_object::layout::PropKind::Float | ow_object::layout::PropKind::FloatAttribute)
                && d.attr.is_none_or(|c| c.value == p) =>
        {
            Target::Plain(pawn, p)
        }
        _ => return Err(class_bad("EncumbranceResistance is not declared as a float value")),
    };
    writes.push((data, target));
    for kind in DAMAGE_KINDS {
        let field = format!("Base{kind}DamageModifiers");
        let v = struct_field(vm, &field)?;
        for (member_name, target_name) in
            [("ResistanceToImpact", format!("{kind}ImpactDamageModifier")), ("ResistanceToStatusEffect", format!("{kind}StatusEffectDamageModifier"))]
        {
            let m = member(vm, &v, &field, member_name)?;
            let data = init_data_resident(vm, &m, class_resident)?;
            let target = stack_target(vm, pawn, &target_name).map_err(|e| match e {
                VmError::Script { message, .. } => class_bad(message),
                other => other,
            })?;
            writes.push((data, target));
        }
    }
    Ok(Some(MindPart { writes }))
}

/// The stack attribute `name` of `o`, its companions named `<name>BaseValue` and `<name>ModifierStack`.
fn stack_target(vm: &Vm, o: ObjRef, name: &str) -> Result<Target, VmError> {
    let (p, d) = decl_of(vm, o, name)?;
    let Some(c) = d.attr.filter(|c| c.value == p) else {
        return Err(mind_bad(format!("{name} is not declared as a stack attribute")));
    };
    let (base, base_decl) = decl_of(vm, o, &format!("{name}BaseValue"))?;
    let (stack, stack_decl) = decl_of(vm, o, &format!("{name}ModifierStack"))?;
    let float = |k: &ow_object::layout::PropKind| {
        matches!(k, ow_object::layout::PropKind::Float | ow_object::layout::PropKind::FloatAttribute)
    };
    if base != c.base || stack != c.stack || !float(&d.kind) || !float(&base_decl.kind)
        || !matches!(stack_decl.kind, ow_object::layout::PropKind::Array(_))
    {
        return Err(mind_bad(format!("{name}'s base and stack are not declared as its float companions")));
    }
    Ok(Target::Stack(o, c))
}

/// The mind's own part, planned (module documentation): `None` without both `AIClass` and `MyWillowPawn`. Reads only,
/// loads nothing.
fn plan_mind_part(vm: &mut Vm, mind: ObjRef) -> Result<Option<MindPart>, VmError> {
    const WHAT: &str = "WillowMind.RecalculateAttributeInitializedState";
    let class = object_checked(vm, mind, "AIClass", WHAT)?;
    let pawn = object_checked(vm, mind, "MyWillowPawn", WHAT)?;
    let (Some(class), Some(pawn)) = (class, pawn) else { return Ok(None) };
    mind_resident(vm, class)?;
    mind_resident(vm, pawn)?;
    let mut writes = Vec::new();
    let data = init_data_of(vm, class, "BaseCommerceMarkup")?;
    // `CommerceMarkup` is the value only, a plain float (NATIVE_MIND_ROUTE.md section 3; the installed package
    // declares a `FloatProperty`): any other declaration is a script error.
    let target = match decl_of(vm, pawn, "CommerceMarkup")? {
        (p, d) if matches!(d.kind, ow_object::layout::PropKind::Float) && d.attr.is_none() => Target::Plain(pawn, p),
        _ => return Err(mind_bad("CommerceMarkup is not declared as a plain float")),
    };
    writes.push((data, target));
    let (p, d) = decl_of(vm, pawn, "StatusEffectComp")?;
    if !matches!(d.kind, ow_object::layout::PropKind::Object { .. }) {
        return Err(mind_bad("StatusEffectComp is not declared as an object"));
    }
    if let Value::Object(Some(component)) = read_checked(vm, pawn, p, "StatusEffectComp", WHAT)? {
        mind_resident(vm, component)?;
        for name in RESISTANCES {
            let data = init_data_of(vm, class, &format!("Base{name}ResistanceModifier"))?;
            let target = stack_target(vm, component, &format!("{name}ResistanceModifier"))?;
            writes.push((data, target));
        }
    }
    Ok(Some(MindPart { writes }))
}

/// The mind part's writes, and the class-level part's (module documentation): each value evaluated with the mind
/// (the controller) as the context source and no override, then written; a resistance by its base, the value recomputed from its modifier stack (`ow-attr`'s stack
/// fold, the one-rounding form, UNVERIFIED).
fn apply_mind_part(vm: &mut Vm, mind: ObjRef, part: &MindPart) -> Result<(), VmError> {
    let attrs = vm.attrs.clone();
    for (data, target) in &part.writes {
        let v = attrs.evaluate_init(data, Some(mind), None, &mut ow_attr::api::EvalCx::new(vm))?;
        if !v.is_finite() {
            return Err(mind_bad(format!("evaluated attribute initialization value is not finite ({v})")));
        }
        match *target {
            Target::Stack(owner, c) => ow_attr::registry::let_base(
                &mut vm.space,
                owner,
                c,
                Value::Float(v),
                ow_attr::stack::CombineForm::WeaponGen,
            )?,
            Target::Plain(owner, p) => vm.space.write(owner, ow_object::ids::PropAddr::scalar(p), Value::Float(v))?,
        }
    }
    Ok(())
}

/// The record of the mind's override (decision 2026-11-19-32).
pub const RECORD_MIND: &str = "NATIVE_MIND_ROUTE.md section 3";

fn read_struct_field<'v>(vm: &Vm, v: &'v Value, name: &str, what: &str) -> Result<(&'v Value, PropKind), VmError> {
    let s = v
        .as_struct()
        .ok_or_else(|| mind_bad(format!("{what}: expected struct for {name}, found {}", v.kind_name())))?;
    let layout = vm
        .space
        .classes
        .struct_layout(s.ty)
        .ok_or_else(|| mind_bad(format!("{what}: struct has no layout for {name}")))?;
    let id = vm
        .space
        .names
        .find(name)
        .ok_or_else(|| mind_bad(format!("{what}: struct declares no {name}")))?;
    let (idx, decl) = layout
        .field(id)
        .ok_or_else(|| mind_bad(format!("{what}: struct declares no {name}")))?;
    if decl.array_dim != 1 {
        return Err(mind_bad(format!("{what}: {name} has array_dim {}, expected scalar (1)", decl.array_dim)));
    }
    let i = usize::try_from(idx).map_err(|_| mind_bad(format!("{what}: bad field index {idx} for {name}")))?;
    let val = s
        .fields
        .get(i)
        .ok_or_else(|| mind_bad(format!("{what}: missing slot {i} for {name}")))?;
    Ok((val, decl.kind.clone()))
}

fn opt_struct_field<'v>(vm: &Vm, v: &'v Value, name: &str, what: &str) -> Result<Option<(&'v Value, PropKind)>, VmError> {
    let s = v
        .as_struct()
        .ok_or_else(|| mind_bad(format!("{what}: expected struct for {name}, found {}", v.kind_name())))?;
    let layout = vm
        .space
        .classes
        .struct_layout(s.ty)
        .ok_or_else(|| mind_bad(format!("{what}: struct has no layout for {name}")))?;
    let Some(id) = vm.space.names.find(name) else {
        return Ok(None);
    };
    let Some((idx, decl)) = layout.field(id) else {
        return Ok(None);
    };
    if decl.array_dim != 1 {
        return Err(mind_bad(format!("{what}: {name} has array_dim {}, expected scalar (1)", decl.array_dim)));
    }
    let i = usize::try_from(idx).map_err(|_| mind_bad(format!("{what}: bad field index {idx} for {name}")))?;
    let val = s
        .fields
        .get(i)
        .ok_or_else(|| mind_bad(format!("{what}: missing slot {i} for {name}")))?;
    Ok(Some((val, decl.kind.clone())))
}

enum PlannedEffectValue {
    Zero,
    Formula {
        base: ow_attr::api::InitData,
        per_grade: Option<ow_attr::api::InitData>,
        steps: i32,
        bonus: f32,
    },
}

struct PlannedSkillEffect {
    modifier: ObjRef,
    val_prop: PropId,
    value: PlannedEffectValue,
    attribute: Option<ObjRef>,
    contexts: Vec<ObjRef>,
}

struct PlannedSkillRefresh {
    skill: ObjRef,
    active: bool,
    inactive_or_no_def: bool,
    force_prop: PropId,
    start_shift: Option<(PropId, f32)>,
    next_time: Option<(PropId, f32)>,
    effects: Vec<PlannedSkillEffect>,
}

/// The mind override's skill refresh (`NATIVE_MIND_ROUTE.md` §3 step 1 & `RECORD_GAPS` §3.3, UNVERIFIED in game),
/// Off only: fetches `WillowGameInfo.GetSkillManager()`, checks re-entrancy (`bUpdatingSkills`), preflights every
/// matching `ActiveSkills` entry (`SkillInstigator == mind`), then runs the direct native `Skill` update pass
/// (grade formula recompute + stack modifier detach/re-attach + `bForceRefreshModifiersNextTick` / `NextContextUpdateTime`).
fn skill_refresh(vm: &mut Vm, mind: ObjRef) -> Result<(), VmError> {
    const WHAT: &str = "WillowMind.RecalculateAttributeInitializedState (skill refresh)";
    let world_info = object_checked(vm, mind, "WorldInfo", WHAT)?;
    let game = match world_info {
        Some(w) => {
            mind_resident(vm, w)?;
            object_checked(vm, w, "Game", WHAT)?
        }
        None => None,
    };
    let Some(game) = game else {
        return Ok(());
    };
    if !is_a_checked(vm, game, "WillowGameInfo", WHAT)? {
        return Ok(());
    }
    mind_resident(vm, game)?;
    let f = vm.find_function("WillowGame.WillowGameInfo.GetSkillManager")?;
    vm.check_call(f, Vec::new())?;
    let manager = match vm.call(f, Some(game), Vec::new())?.ret {
        Value::Object(o) => o,
        _ => None,
    };
    let Some(manager) = manager else { return Ok(()) };
    mind_resident(vm, manager)?;

    let (p_updating, d_updating) = decl_of(vm, manager, "bUpdatingSkills")?;
    if !matches!(d_updating.kind, PropKind::Bool) {
        return Err(mind_bad("SkillManager.bUpdatingSkills is not declared as a bool"));
    }
    match read_checked(vm, manager, p_updating, "bUpdatingSkills", WHAT)? {
        Value::Bool(true) => return Ok(()),
        Value::Bool(false) => {}
        other => return Err(mind_bad(format!("SkillManager.bUpdatingSkills holds {}, not a bool", other.kind_name()))),
    }

    let (p_active_skills, d_active_skills) = decl_of(vm, manager, "ActiveSkills")?;
    if !matches!(d_active_skills.kind, PropKind::Array(_)) {
        return Err(mind_bad("SkillManager.ActiveSkills is not declared as an array"));
    }
    let active_skills: Vec<ObjRef> = match read_checked(vm, manager, p_active_skills, "ActiveSkills", WHAT)? {
        Value::Array(items) => items
            .iter()
            .filter_map(|v| match v {
                Value::Object(Some(o)) | Value::Interface(Some(o)) => Some(*o),
                _ => None,
            })
            .collect(),
        other => return Err(mind_bad(format!("SkillManager.ActiveSkills holds {}, not an array", other.kind_name()))),
    };

    let mut matching = Vec::new();
    for skill in active_skills {
        mind_resident(vm, skill)?;
        let (p_inst, d_inst) = decl_of(vm, skill, "SkillInstigator")?;
        if !matches!(d_inst.kind, PropKind::Object { .. } | PropKind::Interface { .. }) {
            return Err(mind_bad("Skill.SkillInstigator is not declared as an object"));
        }
        let inst = match read_checked(vm, skill, p_inst, "SkillInstigator", WHAT)? {
            Value::Object(o) | Value::Interface(o) => o,
            Value::None => None,
            other => return Err(mind_bad(format!("Skill.SkillInstigator holds {}, not an object", other.kind_name()))),
        };
        if inst == Some(mind) {
            matching.push(skill);
        }
    }
    if matching.is_empty() {
        return Ok(());
    }

    let world_time: Option<f32> = if let Some(w) = world_info {
        let w_cls = vm.space.heap.get(w)?.class;
        if vm.space.prop(w_cls, "TimeSeconds").is_some() {
            let (p_t, d_t) = decl_of(vm, w, "TimeSeconds")?;
            if !matches!(d_t.kind, PropKind::Float) {
                return Err(mind_bad("WorldInfo.TimeSeconds is not declared as a float"));
            }
            match read_checked(vm, w, p_t, "TimeSeconds", WHAT)? {
                Value::Float(t) if t.is_finite() => Some(t),
                Value::Float(t) => return Err(mind_bad(format!("WorldInfo.TimeSeconds is non-finite ({t})"))),
                other => return Err(mind_bad(format!("WorldInfo.TimeSeconds holds {}, not a float", other.kind_name()))),
            }
        } else {
            None
        }
    } else {
        None
    };

    // Preflight all matching skills before mutating any state.
    vm.space
        .heap
        .check_write_in(&vm.space.classes, manager, PropAddr::scalar(p_updating), &[], &Value::Bool(true))?;
    vm.space
        .heap
        .check_write_in(&vm.space.classes, manager, PropAddr::scalar(p_updating), &[], &Value::Bool(false))?;

    let mut plans = Vec::with_capacity(matching.len());
    for skill in matching {
        let (force_prop, d_force) = decl_of(vm, skill, "bForceRefreshModifiersNextTick")?;
        if !matches!(d_force.kind, PropKind::Bool) {
            return Err(mind_bad("Skill.bForceRefreshModifiersNextTick is not declared as a bool"));
        }
        vm.space
            .heap
            .check_write_in(&vm.space.classes, skill, PropAddr::scalar(force_prop), &[], &Value::Bool(true))?;
        vm.space
            .heap
            .check_write_in(&vm.space.classes, skill, PropAddr::scalar(force_prop), &[], &Value::Bool(false))?;

        let (p_state, d_state) = decl_of(vm, skill, "SkillState")?;
        if !matches!(d_state.kind, PropKind::Byte { .. }) {
            return Err(mind_bad("Skill.SkillState is not declared as a byte"));
        }
        let state = match read_checked(vm, skill, p_state, "SkillState", WHAT)? {
            Value::Byte(b) => b,
            other => return Err(mind_bad(format!("Skill.SkillState holds {}, not a byte", other.kind_name()))),
        };
        let (p_def, d_def) = decl_of(vm, skill, "Definition")?;
        if !matches!(d_def.kind, PropKind::Object { .. }) {
            return Err(mind_bad("Skill.Definition is not declared as an object"));
        }
        let def_opt = match read_checked(vm, skill, p_def, "Definition", WHAT)? {
            Value::Object(o) => o,
            Value::None => None,
            other => return Err(mind_bad(format!("Skill.Definition holds {}, not an object", other.kind_name()))),
        };
        // Step 3.1: Early exit if SKILL_STATE_Inactive (0) or Definition == None.
        let Some(def) = def_opt.filter(|_| state != 0) else {
            plans.push(PlannedSkillRefresh {
                skill,
                active: false,
                inactive_or_no_def: true,
                force_prop,
                start_shift: None,
                next_time: None,
                effects: Vec::new(),
            });
            continue;
        };
        if state != 1 {
            return Err(NotYet::not_ported(
                "WillowMind skill refresh: non-Active skill state transition",
                RECORD_GAPS,
            )
            .into());
        }
        mind_resident(vm, def)?;
        let def_cls = vm.space.heap.get(def)?.class;
        let skill_cls = vm.space.heap.get(skill)?.class;

        // Step 3.3: SkillConstraints (non-empty -> NotPorted per §3.3 host boundary note).
        if vm.space.prop(def_cls, "SkillConstraints").is_some() {
            let (p_c, d_c) = decl_of(vm, def, "SkillConstraints")?;
            if !matches!(d_c.kind, PropKind::Array(_)) {
                return Err(mind_bad("SkillDefinition.SkillConstraints is not declared as an array"));
            }
            let empty = match read_checked(vm, def, p_c, "SkillConstraints", WHAT)? {
                Value::Array(items) => items.is_empty(),
                other => return Err(mind_bad(format!("SkillConstraints holds {}, not an array", other.kind_name()))),
            };
            if !empty {
                return Err(NotYet::not_ported(
                    "WillowMind skill refresh: SkillDefinition.SkillConstraints evaluation",
                    RECORD_GAPS,
                )
                .into());
            }
        }

        // Step 3.4: Timed duration expiry when DurationType != 0.
        let duration_type = if vm.space.prop(def_cls, "DurationType").is_some() {
            let (p_dt, d_dt) = decl_of(vm, def, "DurationType")?;
            if !matches!(d_dt.kind, PropKind::Byte { .. }) {
                return Err(mind_bad("SkillDefinition.DurationType is not declared as a byte"));
            }
            match read_checked(vm, def, p_dt, "DurationType", WHAT)? {
                Value::Byte(b) => b,
                other => return Err(mind_bad(format!("DurationType holds {}, not a byte", other.kind_name()))),
            }
        } else {
            0
        };
        let mut start_shift = None;
        if duration_type != 0 {
            let Some(now) = world_time else {
                return Err(NotYet::not_ported(
                    "WillowMind skill refresh: WorldInfo.TimeSeconds absent for timed skill",
                    RECORD_GAPS,
                )
                .into());
            };
            let (p_start, d_start) = decl_of(vm, skill, "StartTime")?;
            if !matches!(d_start.kind, PropKind::Float) {
                return Err(mind_bad("Skill.StartTime is not declared as a float"));
            }
            let mut start_time = match read_checked(vm, skill, p_start, "StartTime", WHAT)? {
                Value::Float(f) if f.is_finite() => f,
                Value::Float(f) => return Err(mind_bad(format!("Skill.StartTime is non-finite ({f})"))),
                other => return Err(mind_bad(format!("Skill.StartTime holds {}, not a float", other.kind_name()))),
            };
            let (p_dur, d_dur) = decl_of(vm, skill, "Duration")?;
            if !matches!(d_dur.kind, PropKind::Float | PropKind::FloatAttribute) {
                return Err(mind_bad("Skill.Duration is not declared as a float"));
            }
            let duration = match read_checked(vm, skill, p_dur, "Duration", WHAT)? {
                Value::Float(f) if f.is_finite() => f,
                Value::Float(f) => return Err(mind_bad(format!("Skill.Duration is non-finite ({f})"))),
                other => return Err(mind_bad(format!("Skill.Duration holds {}, not a float", other.kind_name()))),
            };
            let do_not_shift = if vm.space.prop(def_cls, "bDoNotShiftPastCurrentTime").is_some() {
                let (p_s, d_s) = decl_of(vm, def, "bDoNotShiftPastCurrentTime")?;
                if !matches!(d_s.kind, PropKind::Bool) {
                    return Err(mind_bad("bDoNotShiftPastCurrentTime is not declared as a bool"));
                }
                matches!(read_checked(vm, def, p_s, "bDoNotShiftPastCurrentTime", WHAT)?, Value::Bool(true))
            } else {
                false
            };
            if now < start_time && do_not_shift {
                start_time = now;
                vm.space.heap.check_write_in(
                    &vm.space.classes,
                    skill,
                    PropAddr::scalar(p_start),
                    &[],
                    &Value::Float(now),
                )?;
                start_shift = Some((p_start, now));
            }
            let effective_dur = duration.max(0.0);
            let expire_at = start_time + effective_dur;
            if !expire_at.is_finite() {
                return Err(mind_bad("Skill StartTime + Duration is non-finite"));
            }
            if expire_at <= now {
                return Err(NotYet::not_ported(
                    "WillowMind skill refresh: timed skill expiration / deactivation transition",
                    RECORD_GAPS,
                )
                .into());
            }
        }

        // Step 3.6: Modifier refresh.
        if vm.space.prop(def_cls, "EffectSourceInstanceDataName").is_some() {
            let (p_es, d_es) = decl_of(vm, def, "EffectSourceInstanceDataName")?;
            if !matches!(d_es.kind, PropKind::Name) {
                return Err(mind_bad("EffectSourceInstanceDataName is not declared as a name"));
            }
            if let Value::Name(n) = read_checked(vm, def, p_es, "EffectSourceInstanceDataName", WHAT)? {
                let txt = vm.space.names.text(n);
                if !txt.is_empty() && !txt.eq_ignore_ascii_case("None") {
                    return Err(NotYet::not_ported(
                        "WillowMind skill refresh: EffectSourceInstanceDataName lookup",
                        RECORD_GAPS,
                    )
                    .into());
                }
            }
        }

        let grade = {
            let (p_g, d_g) = decl_of(vm, skill, "Grade")?;
            if !matches!(d_g.kind, PropKind::Int | PropKind::IntAttribute) {
                return Err(mind_bad("Skill.Grade is not declared as an int"));
            }
            match read_checked(vm, skill, p_g, "Grade", WHAT)? {
                Value::Int(i) => i,
                other => return Err(mind_bad(format!("Skill.Grade holds {}, not an int", other.kind_name()))),
            }
        };

        let next_time = if vm.space.prop(skill_cls, "NextContextUpdateTime").is_some()
            && let Some(now) = world_time
        {
            let (p_nt, d_nt) = decl_of(vm, skill, "NextContextUpdateTime")?;
            if !matches!(d_nt.kind, PropKind::Float) {
                return Err(mind_bad("Skill.NextContextUpdateTime is not declared as a float"));
            }
            let interval = if vm.space.prop(def_cls, "SkillEffectUpdateIterval").is_some() {
                let (p_iv, d_iv) = decl_of(vm, def, "SkillEffectUpdateIterval")?;
                if !matches!(d_iv.kind, PropKind::Float) {
                    return Err(mind_bad("SkillEffectUpdateIterval is not declared as a float"));
                }
                match read_checked(vm, def, p_iv, "SkillEffectUpdateIterval", WHAT)? {
                    Value::Float(f) if f.is_finite() => f,
                    Value::Float(f) => return Err(mind_bad(format!("SkillEffectUpdateIterval is non-finite ({f})"))),
                    other => return Err(mind_bad(format!("SkillEffectUpdateIterval holds {}, not a float", other.kind_name()))),
                }
            } else {
                0.0
            };
            let next = now + interval;
            if !next.is_finite() {
                return Err(mind_bad("TimeSeconds + SkillEffectUpdateIterval is non-finite"));
            }
            vm.space.heap.check_write_in(
                &vm.space.classes,
                skill,
                PropAddr::scalar(p_nt),
                &[],
                &Value::Float(next),
            )?;
            Some((p_nt, next))
        } else {
            None
        };

        let skill_effects: Vec<Value> = if vm.space.prop(skill_cls, "SkillEffects").is_some() {
            let (p_se, d_se) = decl_of(vm, skill, "SkillEffects")?;
            if !matches!(d_se.kind, PropKind::Array(_)) {
                return Err(mind_bad("Skill.SkillEffects is not declared as an array"));
            }
            match read_checked(vm, skill, p_se, "SkillEffects", WHAT)? {
                Value::Array(items) => (*items).clone(),
                other => return Err(mind_bad(format!("Skill.SkillEffects holds {}, not an array", other.kind_name()))),
            }
        } else {
            Vec::new()
        };

        let mut planned_effects = Vec::new();
        for entry in &skill_effects {
            let (mod_val, mod_kind) = read_struct_field(vm, entry, "Modifier", WHAT)?;
            if !matches!(mod_kind, PropKind::Object { .. }) {
                return Err(mind_bad("SkillEffects.Modifier is not declared as an object"));
            }
            let mod_obj = match *mod_val {
                Value::Object(o) => o,
                Value::None => None,
                ref other => return Err(mind_bad(format!("SkillEffects.Modifier holds {}, not an object", other.kind_name()))),
            };
            let Some(modifier) = mod_obj else {
                continue;
            };
            mind_resident(vm, modifier)?;
            let (val_prop, d_val) = decl_of(vm, modifier, "Value")?;
            if !matches!(d_val.kind, PropKind::Float) {
                return Err(mind_bad("AttributeModifier.Value is not declared as a float"));
            }

            let (effect_data, ed_kind) = read_struct_field(vm, entry, "EffectData", WHAT)?;
            if !matches!(ed_kind, PropKind::Struct(_)) {
                return Err(mind_bad("SkillEffects.EffectData is not declared as a struct"));
            }
            let effect_data = effect_data.clone();

            let attribute = match opt_struct_field(vm, &effect_data, "AttributeToModify", WHAT)? {
                Some((v, k)) => {
                    if !matches!(k, PropKind::Object { .. }) {
                        return Err(mind_bad("EffectData.AttributeToModify is not declared as an object"));
                    }
                    match *v {
                        Value::Object(o) => o,
                        Value::None => None,
                        ref other => return Err(mind_bad(format!("AttributeToModify holds {}, not an object", other.kind_name()))),
                    }
                }
                None => None,
            };
            let is_simple = match attribute {
                Some(attr) => {
                    mind_resident(vm, attr)?;
                    let attr_cls = vm.space.heap.get(attr)?.class;
                    match vm.space.prop(attr_cls, "bIsSimpleAttribute") {
                        Some(p) => {
                            let d = vm
                                .space
                                .classes
                                .decl(p)
                                .ok_or_else(|| mind_bad("bIsSimpleAttribute has no declaration"))?;
                            if !matches!(d.kind, PropKind::Bool) {
                                return Err(mind_bad(
                                    "AttributeDefinitionBase.bIsSimpleAttribute is not declared as a bool",
                                ));
                            }
                            match read_checked(vm, attr, p, "bIsSimpleAttribute", WHAT)? {
                                Value::Bool(b) => b,
                                other => {
                                    return Err(mind_bad(format!(
                                        "bIsSimpleAttribute holds {}, not a bool",
                                        other.kind_name()
                                    )));
                                }
                            }
                        }
                        None => false,
                    }
                }
                None => false,
            };
            let modifier_attribute = if is_simple { None } else { attribute };

            let contexts: Vec<ObjRef> = match opt_struct_field(vm, entry, "Contexts", WHAT)? {
                Some((v, k)) => {
                    if !matches!(k, PropKind::Array(_)) {
                        return Err(mind_bad("SkillEffects.Contexts is not declared as an array"));
                    }
                    let elems = v
                        .elements()
                        .ok_or_else(|| mind_bad(format!("SkillEffects.Contexts holds {}, not an array", v.kind_name())))?;
                    let mut out = Vec::new();
                    for c in elems {
                        match *c {
                            Value::Object(Some(o)) | Value::Interface(Some(o)) => {
                                mind_resident(vm, o)?;
                                out.push(o);
                            }
                            Value::Object(None) | Value::Interface(None) | Value::None => {}
                            ref other => return Err(mind_bad(format!("SkillEffects.Contexts entry holds {}", other.kind_name()))),
                        }
                    }
                    out
                }
                None => Vec::new(),
            };

            let grade_to_start = match opt_struct_field(vm, &effect_data, "GradeToStartApplyingEffect", WHAT)? {
                Some((v, k)) => {
                    if !matches!(k, PropKind::Int) {
                        return Err(mind_bad("GradeToStartApplyingEffect is not declared as an int"));
                    }
                    match *v {
                        Value::Int(i) => i,
                        ref other => return Err(mind_bad(format!("GradeToStartApplyingEffect holds {}", other.kind_name()))),
                    }
                }
                None => 0,
            };

            let planned_value = if grade < grade_to_start {
                PlannedEffectValue::Zero
            } else {
                let (base_v, base_k) = read_struct_field(vm, &effect_data, "BaseModifierValue", WHAT)?;
                if !matches!(base_k, PropKind::Struct(_)) {
                    return Err(mind_bad("BaseModifierValue is not declared as a struct"));
                }
                let base_v = base_v.clone();
                let base_init = init_data_resident(vm, &base_v, mind_resident)?;
                if !base_init.base_value_constant.is_finite() || !base_init.base_value_scale_constant.is_finite() {
                    return Err(mind_bad("BaseModifierValue has a non-finite init constant"));
                }

                let per_grade_interval = match opt_struct_field(vm, &effect_data, "PerGradeUpgradeInterval", WHAT)? {
                    Some((v, k)) => {
                        if !matches!(k, PropKind::Int) {
                            return Err(mind_bad("PerGradeUpgradeInterval is not declared as an int"));
                        }
                        match *v {
                            Value::Int(i) => i,
                            ref other => return Err(mind_bad(format!("PerGradeUpgradeInterval holds {}", other.kind_name()))),
                        }
                    }
                    None => 1,
                };
                let interval = per_grade_interval.max(1);
                let steps = (grade.saturating_sub(grade_to_start)) / interval;

                let per_grade_init = match opt_struct_field(vm, &effect_data, "PerGradeUpgrade", WHAT)? {
                    Some((v, k)) => {
                        if !matches!(k, PropKind::Struct(_)) {
                            return Err(mind_bad("PerGradeUpgrade is not declared as a struct"));
                        }
                        let v = v.clone();
                        let init = init_data_resident(vm, &v, mind_resident)?;
                        if !init.base_value_constant.is_finite() || !init.base_value_scale_constant.is_finite() {
                            return Err(mind_bad("PerGradeUpgrade has a non-finite init constant"));
                        }
                        Some(init)
                    }
                    None => None,
                };

                // Preflight InitData residency & resolver targets load-free and RNG-free; defer evaluate_init to commit.
                let attrs = vm.attrs.clone();
                ow_attr::eval::read_only_load_free(WHAT, || -> Result<(), ow_attr::api::AttrError> {
                    let mut cx = ow_attr::api::EvalCx::new(vm);
                    attrs.preflight_init_resident_on(&base_init, Some(mind), &mut cx)?;
                    if let Some(ref init) = per_grade_init {
                        attrs.preflight_init_resident_on(init, Some(mind), &mut cx)?;
                    }
                    Ok(())
                })?;

                // BonusUpgradeList: `SkillBonusUpgradeData { GradeToApplyAt: int/byte, Modifier: float }`.
                // Pick the entry with smallest non-negative `grade - GradeToApplyAt` (initial best_diff = 9999).
                let bonus = match opt_struct_field(vm, &effect_data, "BonusUpgradeList", WHAT)? {
                    Some((v, k)) => {
                        if !matches!(k, PropKind::Array(_)) {
                            return Err(mind_bad("BonusUpgradeList is not declared as an array"));
                        }
                        let elems = v
                            .elements()
                            .ok_or_else(|| mind_bad(format!("BonusUpgradeList holds {}, not an array", v.kind_name())))?
                            .to_vec();
                        let mut best_diff: i32 = 9999;
                        let mut best_val: f32 = 0.0;
                        for b_entry in &elems {
                            let (bg_v, bg_k) = read_struct_field(vm, b_entry, "GradeToApplyAt", WHAT)?;
                            if !matches!(bg_k, PropKind::Int | PropKind::Byte { .. }) {
                                return Err(mind_bad("BonusUpgradeList.GradeToApplyAt is not declared as an int/byte"));
                            }
                            let bg = match *bg_v {
                                Value::Int(i) => i,
                                Value::Byte(b) => i32::from(b),
                                ref other => {
                                    return Err(mind_bad(format!(
                                        "BonusUpgradeList.GradeToApplyAt holds {}",
                                        other.kind_name()
                                    )));
                                }
                            };
                            let (mv, mk) = read_struct_field(vm, b_entry, "Modifier", WHAT)?;
                            if !matches!(mk, PropKind::Float) {
                                return Err(mind_bad("BonusUpgradeList.Modifier is not declared as a float"));
                            }
                            let m = match *mv {
                                Value::Float(x) if x.is_finite() => x,
                                Value::Float(x) => {
                                    return Err(mind_bad(format!("BonusUpgradeList.Modifier is not finite ({x})")));
                                }
                                ref other => {
                                    return Err(mind_bad(format!(
                                        "BonusUpgradeList.Modifier holds {}",
                                        other.kind_name()
                                    )));
                                }
                            };
                            let diff = grade.saturating_sub(bg);
                            if (0..best_diff).contains(&diff) {
                                best_diff = diff;
                                best_val = m;
                            }
                        }
                        best_val
                    }
                    None => 0.0,
                };

                PlannedEffectValue::Formula {
                    base: base_init,
                    per_grade: per_grade_init,
                    steps,
                    bonus,
                }
            };

            vm.space.heap.check_write_in(
                &vm.space.classes,
                modifier,
                PropAddr::scalar(val_prop),
                &[],
                &Value::Float(0.0),
            )?;
            if state == 1
                && let Some(attr) = modifier_attribute
            {
                let attrs = vm.attrs.clone();
                for &ctx in &contexts {
                    ow_attr::eval::load_free(WHAT, || {
                        attrs.check_modifier_chain(
                            attr,
                            ctx,
                            ow_attr::api::ProbeOp::Remove(modifier),
                            &mut ow_attr::api::EvalCx::new(vm),
                        )?;
                        attrs.check_modifier_chain(
                            attr,
                            ctx,
                            ow_attr::api::ProbeOp::Add,
                            &mut ow_attr::api::EvalCx::new(vm),
                        )
                    })?;
                }
            }
            planned_effects.push(PlannedSkillEffect {
                modifier,
                val_prop,
                value: planned_value,
                attribute: modifier_attribute,
                contexts,
            });
        }

        plans.push(PlannedSkillRefresh {
            skill,
            active: state == 1,
            inactive_or_no_def: false,
            force_prop,
            start_shift,
            next_time,
            effects: planned_effects,
        });
    }

    // Commit: set bUpdatingSkills = true, update every matching skill, clear bUpdatingSkills = false.
    vm.space.write(manager, PropAddr::scalar(p_updating), Value::Bool(true))?;
    let commit = (|| -> Result<(), VmError> {
        let attrs = vm.attrs.clone();
        for plan in plans {
            vm.space.write(plan.skill, PropAddr::scalar(plan.force_prop), Value::Bool(true))?;
            if plan.inactive_or_no_def {
                continue;
            }
            if let Some((p_start, shifted)) = plan.start_shift {
                vm.space.write(plan.skill, PropAddr::scalar(p_start), Value::Float(shifted))?;
            }
            if plan.active {
                for eff in &plan.effects {
                    if let Some(attr) = eff.attribute {
                        for &ctx in &eff.contexts {
                            attrs.remove_modifier(attr, Some(ctx), eff.modifier, true, &mut ow_attr::api::EvalCx::new(vm))?;
                        }
                    }
                }
            }
            for eff in &plan.effects {
                let new_value = match &eff.value {
                    PlannedEffectValue::Zero => 0.0,
                    PlannedEffectValue::Formula {
                        base,
                        per_grade,
                        steps,
                        bonus,
                    } => {
                        let (b, p) = ow_attr::eval::read_only_load_free(
                            WHAT,
                            || -> Result<(f32, f32), ow_attr::api::AttrError> {
                                let mut cx = ow_attr::api::EvalCx::new(vm);
                                let b = attrs.evaluate_init(base, Some(mind), None, &mut cx)?;
                                let p = match per_grade {
                                    Some(init) => attrs.evaluate_init(init, Some(mind), None, &mut cx)?,
                                    None => 0.0,
                                };
                                Ok((b, p))
                            },
                        )?;
                        let computed = b + p * (*steps as f32) + *bonus;
                        if !computed.is_finite() {
                            return Err(mind_bad(format!("computed Skill Modifier.Value is non-finite ({computed})")));
                        }
                        computed
                    }
                };
                vm.space
                    .write(eff.modifier, PropAddr::scalar(eff.val_prop), Value::Float(new_value))?;
            }
            if plan.active {
                for eff in &plan.effects {
                    if let Some(attr) = eff.attribute {
                        for &ctx in &eff.contexts {
                            attrs.add_modifier(attr, Some(ctx), eff.modifier, false, &mut ow_attr::api::EvalCx::new(vm))?;
                        }
                    }
                }
            }
            vm.space.write(plan.skill, PropAddr::scalar(plan.force_prop), Value::Bool(false))?;
            if let Some((p_nt, next)) = plan.next_time {
                vm.space.write(plan.skill, PropAddr::scalar(p_nt), Value::Float(next))?;
            }
        }
        Ok(())
    })();
    let clear = vm.space.write(manager, PropAddr::scalar(p_updating), Value::Bool(false));
    commit?;
    clear?;
    Ok(())
}

/// Step 3 (`RECORD_GAPS` section 3.4, UNVERIFIED in game): on a `WillowPlayerController` with a
/// `WillowCharacterClassDefinition` and a `MyWillowPawn` holding a `StatusEffectComp`, plans the 10
/// `StatusEffectsComponent` resistance base + stack-recompute writes in exact write order (`RESISTANCES`).
/// Reads only, loads nothing.
fn plan_player_resistances(vm: &mut Vm, controller: ObjRef) -> Result<Option<MindPart>, VmError> {
    const WHAT: &str = "RecalculateAttributeInitializedState";
    if !is_a_checked(vm, controller, "WillowPlayerController", WHAT)? {
        return Ok(None);
    }
    let Some(class_def) = object_checked(vm, controller, "CharacterClass", WHAT)? else {
        return Ok(None);
    };
    if !is_a_checked(vm, class_def, "WillowCharacterClassDefinition", WHAT)? {
        return Ok(None);
    }
    let Some(pawn) = object_checked(vm, controller, "MyWillowPawn", WHAT)? else {
        return Ok(None);
    };
    class_resident(vm, pawn)?;
    let Some(component) = object_checked(vm, pawn, "StatusEffectComp", WHAT)? else {
        return Ok(None);
    };
    class_resident(vm, class_def)?;
    class_resident(vm, component)?;
    let mut writes = Vec::with_capacity(RESISTANCES.len());
    for name in RESISTANCES {
        let field = format!("Base{name}ResistanceModifier");
        let (p, d) = decl_of(vm, class_def, &field).map_err(|_| class_bad(format!("the class declares no {field}")))?;
        if !matches!(d.kind, PropKind::Struct(_)) {
            return Err(class_bad(format!("{field} is not declared as a struct")));
        }
        let v = read_checked(vm, class_def, p, &field, WHAT)?;
        let data = init_data_resident(vm, &v, class_resident)?;
        let target = stack_target(vm, component, &format!("{name}ResistanceModifier")).map_err(|e| match e {
            VmError::Script { message, .. } => class_bad(message),
            other => other,
        })?;
        writes.push((data, target));
    }
    Ok(Some(MindPart { writes }))
}

/// The two `RecalculateAttributeInitializedState` keys as a [`NativePack`]. `World::new` registers it.
#[derive(Debug, Clone, Copy, Default)]
pub struct Pack;

impl NativePack for Pack {
    fn register(&self, vm: &mut Vm) -> Result<(), VmError> {
        for key in NATIVE_KEYS {
            vm.register_native(
                key,
                Rc::new(move |c: &mut NativeCall<'_>| {
                    let controller = c.this.ok_or_else(|| VmError::Script {
                        function: key.to_string(),
                        message: "called without a controller".to_string(),
                    })?;
                    recalculate_attribute_initialized_state(c.vm, controller)?;
                    Ok(Value::None)
                }),
            )?;
        }
        if vm.parity == ParityMode::Off {
            vm.register_native(
                MIND_KEY,
                Rc::new(|c: &mut NativeCall<'_>| {
                    let mind = c.this.ok_or_else(|| VmError::Script {
                        function: MIND_KEY.to_string(),
                        message: "called without a mind".to_string(),
                    })?;
                    recalculate_attribute_initialized_state(c.vm, mind)?;
                    Ok(Value::None)
                }),
            )?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "levelup_tests.rs"]
mod tests;
