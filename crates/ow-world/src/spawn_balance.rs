//! Owner: lane IMPL-SETDEFAULTPHYSICS-AND-MIND-RECALC (decision 2026-11-26-50). The spawn's `BalanceDefinitionState`
//! step, a logged, UNVERIFIED harness input in `ParityMode::Off` (NATIVE_SET_DEFAULT_PHYSICS_AND_SPAWN_BALANCE.md
//! section 3, the hub's ruling on #788). AI-assisted (Claude Code).
//!
//! In the game the population factory runs `pawn.InitializeBalanceDefinitionState(PawnBalanceDefinition, -1)` after
//! the mind's class step and the attribute starting values, and before the mind's
//! `RecalculateAttributeInitializedState`. The port's spawn has no factory: `ow-combat`'s spawn picks the balance (the
//! harness input, logged there) and records it here; the step runs at the start of the mind's recalculation
//! ([`run_step`], called by [`crate::levelup`]), which is the place the factory's order gives it, since the port's
//! attribute starting values run inside the mind's class-defaults script just before that call.
//!
//! The step: no record, nothing; a recorded refusal (no balance matched, or more than one) is `NotYet { LayerAbsent }`
//! on the population-factory layer (`NATIVE_WORLD_LEVEL_CONTROL_AND_SPAWN_GAPS.md` section 1.1, UNVERIFIED in game); a
//! balance or pawn the store has not loaded is `NotYet { NotPorted }` ([`NOT_LOADED`], section 1.2, UNVERIFIED in
//! game); otherwise the pawn's installed script `InitializeBalanceDefinitionState(balance, -1)` is preflighted with
//! `check_call`, the record is spent, and the script runs. Refusals come before the step's first write. Reference
//! records nothing.

use ow_core::{DetMap, NotYet, ParityMode};
use ow_object::ids::ObjRef;
use ow_object::value::Value;
use ow_vm::api::Vm;
use ow_vm::error::VmError;

/// The record of the rule.
pub const RECORD: &str = "docs/verification/NATIVE_SET_DEFAULT_PHYSICS_AND_SPAWN_BALANCE.md (section 3)";
/// The follow-up analyst record closing all remaining `NotRead` stops in this module (UNVERIFIED in game).
pub const RECORD_GAPS: &str = "docs/verification/NATIVE_WORLD_LEVEL_CONTROL_AND_SPAWN_GAPS.md";
/// Missing layer named when the harness could not resolve a balance without a population factory (section 1.1).
pub const FACTORY_LAYER: &str = "population factory";
pub const NOT_LOADED: &str = "the spawn's balance step: a balance definition the store has not loaded";

/// Spawned pawn -> the balance its spawn picked, or why none was.
#[derive(Default)]
pub struct PendingBalances {
    map: DetMap<ObjRef, Result<ObjRef, String>>,
}

fn borrowed() -> VmError {
    VmError::ServiceBorrowed("PendingBalances")
}

/// Records `pick` for `pawn` (installs the service on first use).
pub fn record(vm: &mut Vm, pawn: ObjRef, pick: Result<ObjRef, String>) -> Result<(), VmError> {
    let s = match vm.service::<PendingBalances>() {
        Some(s) => s,
        None => vm.add_service(PendingBalances::default())?,
    };
    s.try_borrow_mut().map_err(|_| borrowed())?.map.insert(pawn, pick);
    Ok(())
}

/// What is recorded for `pawn`, if anything.
pub fn pending(vm: &Vm, pawn: ObjRef) -> Result<Option<Result<ObjRef, String>>, VmError> {
    match vm.service::<PendingBalances>() {
        Some(s) => Ok(s.try_borrow().map_err(|_| borrowed())?.map.get(&pawn).cloned()),
        None => Ok(None),
    }
}

fn require_resident(vm: &Vm, obj: ObjRef, what: &'static str) -> Result<(), VmError> {
    let x = vm.space.heap.get(obj)?;
    let short = vm.space.classes.get_layout(x.class).is_some_and(|l| x.slots.len() < l.slot_count() as usize);
    if short || vm.defs.is_unloaded(&vm.space, obj) || vm.defs.is_failed(&vm.space, obj) {
        return Err(NotYet::not_ported(what, RECORD_GAPS).into());
    }
    Ok(())
}

/// The step for `mind`'s pawn (module documentation).
pub fn run_step(vm: &mut Vm, mind: ObjRef) -> Result<(), VmError> {
    if vm.parity == ParityMode::Off {
        let mind_class = vm.space.heap.get(mind)?.class;
        if let Some(p) = vm.space.prop(mind_class, "MyWillowPawn")
            && vm.defs.is_skipped_or_inherited(&vm.space, mind, p)
        {
            return Err(NotYet::not_read(
                "the spawn's balance step: MyWillowPawn was skipped when decoded",
                RECORD_GAPS,
            )
            .into());
        }
    }
    let Some(pawn) = crate::actors::object(&vm.space, mind, "MyWillowPawn")? else {
        return Ok(());
    };
    let balance = match pending(vm, pawn)? {
        None => return Ok(()),
        Some(Err(why)) => return Err(NotYet::layer_absent(why, FACTORY_LAYER, RECORD_GAPS).into()),
        Some(Ok(b)) => b,
    };
    require_resident(vm, balance, NOT_LOADED)?;
    require_resident(vm, pawn, "the spawn's balance step: a pawn the store has not loaded")?;
    // Check service borrowability before any potential class-code load so `ServiceBorrowed` returns with 0 loads.
    if let Some(s) = vm.service::<PendingBalances>() {
        let _ = s.try_borrow_mut().map_err(|_| borrowed())?;
    }
    let (class, state) = {
        let p = vm.space.heap.get(pawn)?;
        (p.class, p.state)
    };
    let loads_before = vm.class_code_loads();
    let writes_before = vm.space.heap.committed_writes();
    let f = match vm.find_loaded_method(class, "InitializeBalanceDefinitionState", state) {
        Some(found) => found,
        None => match vm.find_method(class, "InitializeBalanceDefinitionState", state) {
            Ok(found) => found,
            Err(VmError::NotYet(n)) if vm.class_code_loads() != loads_before => {
                return Err(n.after_partial_writes().into());
            }
            Err(e) => return Err(e),
        },
    };
    let Some(f) = f else {
        return Err(VmError::Script {
            function: "the spawn's balance step".to_string(),
            message: "the pawn class has no InitializeBalanceDefinitionState".to_string(),
        });
    };
    let args = vec![Value::Object(Some(balance)), Value::Int(-1)];
    if let Err(e) = vm.check_call(f, args.clone()) {
        return match e {
            VmError::NotYet(n) if vm.class_code_loads() != loads_before => {
                Err(n.after_partial_writes().into())
            }
            other => Err(other),
        };
    }
    let mut removed = false;
    if let Some(s) = vm.service::<PendingBalances>() {
        removed = s.try_borrow_mut().map_err(|_| borrowed())?.map.remove(&pawn).is_some();
    }
    match vm.call(f, Some(pawn), args) {
        Ok(_) => Ok(()),
        Err(VmError::NotYet(n))
            if removed
                || vm.class_code_loads() != loads_before
                || vm.space.heap.committed_writes() != writes_before =>
        {
            Err(n.after_partial_writes().into())
        }
        Err(e) => Err(e),
    }
}
