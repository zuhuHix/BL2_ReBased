//! Synthetic tests for `BehaviorKernel` allocators, `ProcessDeathList` drain, LIFO `PID` reuse, `Providers`
//! refcounting/free list, `ObjectVariables` free list, `ProviderRemovalList`, `watched_pid`, and
//! `BeginNondeterministicProviderRegistration` (#833 section 4, UNVERIFIED in the running game).

use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;

use ow_core::{NotYet, ParityMode};
use ow_object::ids::PropAddr;
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::{StructValue, Value};
use ow_vm::api::{Arg, FunctionDecl, NativeCall, NativePack};
use ow_vm::error::VmError;

use super::super::{
    BEGIN_NONDETERMINISTIC, EVENT_FROM_SCRIPT, FORCE_UNREGISTER, INITIALIZE_PROVIDER, INVALID_PID,
    Owner, Pack, REGISTER_CONSUMER, add_dynamic_behavior, add_provider_dynamic_behavior,
    alloc_object_variable, alloc_provider_object_variable, dynamic_behaviors_of, is_nondeterministic,
    object_variable_at, object_variable_free_list, owner_of, process_of, provider_free_list,
    provider_slot_of, provider_slot_of_def, queue_provider_removal, set_sequence_owner_cleanup,
    set_watched_pid, tick, watched_pid, with_provider,
};
use super::{DELAYED, FAILING, PROVIDER, toy};

/// Same-tick Register -> ForceUnregister -> Register (no tick in between): the released PID waits in
/// `ProcessDeathList` (state `Owner::Released`), so the second Register gets a fresh PID, and the caller's handle
/// becomes `-1`.
#[test]
fn same_tick_unregister_does_not_reuse_pid() {
    let mut t = toy(ParityMode::Off);
    Pack.register(&mut t.vm).unwrap();
    let s0 = t.object(t.bare, "Skill_0");
    let s1 = t.object(t.bare, "Skill_1");

    let h0 = t.call(REGISTER_CONSUMER, None, vec![Value::Object(Some(s0))]).unwrap();
    let pid0 = t.pid_of(&h0);
    assert_eq!(owner_of(&t.vm, pid0).unwrap(), Some(Owner::Kernel));

    let (_, after) = t.call_by_ref(FORCE_UNREGISTER, h0).unwrap();
    assert_eq!(t.pid_of(&after), INVALID_PID);
    assert_eq!(owner_of(&t.vm, pid0).unwrap(), Some(Owner::Released));

    // No tick yet -> must NOT reuse pid0.
    let h1 = t.call(REGISTER_CONSUMER, None, vec![Value::Object(Some(s1))]).unwrap();
    let pid1 = t.pid_of(&h1);
    assert_ne!(pid1, pid0);
    assert_eq!(pid1, pid0 + 1);
    assert_eq!(owner_of(&t.vm, pid0).unwrap(), Some(Owner::Released));
    assert_eq!(owner_of(&t.vm, pid1).unwrap(), Some(Owner::Kernel));
}

/// Cross-tick Register -> ForceUnregister -> tick -> Register: `tick` drains `ProcessDeathList` onto LIFO `free_pids`,
/// so the next Register reuses the released PID.
#[test]
fn cross_tick_unregister_reuses_pid() {
    let mut t = toy(ParityMode::Off);
    Pack.register(&mut t.vm).unwrap();
    let s0 = t.object(t.bare, "Skill_0");
    let s1 = t.object(t.bare, "Skill_1");

    let h0 = t.call(REGISTER_CONSUMER, None, vec![Value::Object(Some(s0))]).unwrap();
    let pid0 = t.pid_of(&h0);
    let (_, after) = t.call_by_ref(FORCE_UNREGISTER, h0).unwrap();
    assert_eq!(t.pid_of(&after), INVALID_PID);
    assert_eq!(owner_of(&t.vm, pid0).unwrap(), Some(Owner::Released));

    tick(&mut t.vm, 0.016).unwrap();
    assert_eq!(owner_of(&t.vm, pid0).unwrap(), None, "drained to free list");

    let h1 = t.call(REGISTER_CONSUMER, None, vec![Value::Object(Some(s1))]).unwrap();
    assert_eq!(t.pid_of(&h1), pid0, "reused released PID after kernel tick");
    assert_eq!(process_of(&t.vm, s1).unwrap(), Some(pid0));
}

/// Multi-death LIFO: unregister PID A then PID B, run one kernel tick (`ProcessDeathList` drains head-to-tail onto
/// LIFO `free_pids`), then two Register calls return B then A.
#[test]
fn multi_death_drains_into_lifo_reuse_order() {
    let mut t = toy(ParityMode::Off);
    Pack.register(&mut t.vm).unwrap();
    let a = t.object(t.bare, "Skill_A");
    let b = t.object(t.bare, "Skill_B");
    let c = t.object(t.bare, "Skill_C");
    let d = t.object(t.bare, "Skill_D");

    let ha = t.call(REGISTER_CONSUMER, None, vec![Value::Object(Some(a))]).unwrap();
    let hb = t.call(REGISTER_CONSUMER, None, vec![Value::Object(Some(b))]).unwrap();
    let (pid_a, pid_b) = (t.pid_of(&ha), t.pid_of(&hb));
    assert_ne!(pid_a, pid_b);

    // Unregister A then B before one tick.
    t.call_by_ref(FORCE_UNREGISTER, ha).unwrap();
    t.call_by_ref(FORCE_UNREGISTER, hb).unwrap();
    tick(&mut t.vm, 0.016).unwrap();

    // LIFO: B (drained last) pops first, then A.
    let hc = t.call(REGISTER_CONSUMER, None, vec![Value::Object(Some(c))]).unwrap();
    let hd = t.call(REGISTER_CONSUMER, None, vec![Value::Object(Some(d))]).unwrap();
    assert_eq!(t.pid_of(&hc), pid_b, "last drained PID reused first (LIFO)");
    assert_eq!(t.pid_of(&hd), pid_a, "earlier drained PID reused second");
}

/// Shared provider refcount and `ProvidersIndexFreeList`: two consumers initialize the same provider (`RefCount == 2`);
/// unregistering the first leaves `RefCount == 1` (slot stays allocated); unregistering the second drops `RefCount` to
/// 0 and pushes the index onto `ProvidersIndexFreeList`; a third consumer reuses that slot.
#[test]
fn shared_provider_refcount_and_free_list_reuse() {
    let mut t = toy(ParityMode::Off);
    Pack.register(&mut t.vm).unwrap();
    let def_a = Value::Object(Some(t.definition("TestBpd", PROVIDER)));
    let def_b = Value::Object(Some(t.definition("TestDelay", DELAYED)));

    let c1 = t.object(t.bare, "Skill_1");
    let c2 = t.object(t.bare, "Skill_2");
    let c3 = t.object(t.bare, "Skill_3");

    let h1 = t.call(REGISTER_CONSUMER, None, vec![Value::Object(Some(c1))]).unwrap();
    let h2 = t.call(REGISTER_CONSUMER, None, vec![Value::Object(Some(c2))]).unwrap();

    t.call(INITIALIZE_PROVIDER, None, vec![h1.clone(), def_a.clone()]).unwrap();
    let (slot_a, rc1) = provider_slot_of(&t.vm, PROVIDER).unwrap().expect("allocated");
    assert_eq!(rc1, 1);

    // Second consumer shares the same provider slot (`RefCount == 2`).
    t.call(INITIALIZE_PROVIDER, None, vec![h2.clone(), def_a.clone()]).unwrap();
    assert_eq!(provider_slot_of(&t.vm, PROVIDER).unwrap(), Some((slot_a, 2)));
    assert!(provider_free_list(&t.vm).unwrap().is_empty());

    // Unregistering first consumer drops RefCount to 1; slot stays allocated.
    t.call_by_ref(FORCE_UNREGISTER, h1).unwrap();
    assert_eq!(provider_slot_of(&t.vm, PROVIDER).unwrap(), Some((slot_a, 1)));
    assert!(provider_free_list(&t.vm).unwrap().is_empty());

    // Unregistering second consumer drops RefCount to 0 and returns `slot_a` to free list.
    t.call_by_ref(FORCE_UNREGISTER, h2).unwrap();
    assert_eq!(provider_slot_of(&t.vm, PROVIDER).unwrap(), None);
    assert_eq!(provider_free_list(&t.vm).unwrap(), vec![slot_a]);

    // Third consumer initializing a different provider reuses `slot_a` from `ProvidersIndexFreeList`.
    let h3 = t.call(REGISTER_CONSUMER, None, vec![Value::Object(Some(c3))]).unwrap();
    t.call(INITIALIZE_PROVIDER, None, vec![h3, def_b]).unwrap();
    assert_eq!(provider_slot_of(&t.vm, DELAYED).unwrap(), Some((slot_a, 1)));
    assert!(provider_free_list(&t.vm).unwrap().is_empty());
}

/// Object variable cleanup (`ObjectVariables` + `ObjectVariablesIndexFreeList`), `watched_pid` reset,
/// `ProviderRemovalList` drop on unregister vs drain on tick, and dynamic behaviors.
#[test]
fn unregister_sweep_frees_object_variables_watched_pid_and_pending_removals() {
    let mut t = toy(ParityMode::Off);
    Pack.register(&mut t.vm).unwrap();
    let def_a = Value::Object(Some(t.definition("TestBpd", PROVIDER)));
    let c1 = t.object(t.bare, "Skill_1");
    let c2 = t.object(t.bare, "Skill_2");
    let target = t.object(t.bare, "Target_0");
    let dyn_beh = t.object(t.bare, "Dyn_0");

    let h1 = t.call(REGISTER_CONSUMER, None, vec![Value::Object(Some(c1))]).unwrap();
    let pid1 = t.pid_of(&h1);
    t.call(INITIALIZE_PROVIDER, None, vec![h1.clone(), def_a.clone()]).unwrap();
    let (slot_a, _) = provider_slot_of(&t.vm, PROVIDER).unwrap().unwrap();

    // Allocate both a non-None and a None object variable slot on pid1.
    let v0 = alloc_object_variable(&mut t.vm, pid1, Some(target)).unwrap().unwrap();
    let v1 = alloc_object_variable(&mut t.vm, pid1, None).unwrap().unwrap();
    assert_eq!(object_variable_at(&t.vm, v0).unwrap(), Some(Some(target)));
    assert_eq!(object_variable_at(&t.vm, v1).unwrap(), Some(None));
    assert!(add_dynamic_behavior(&mut t.vm, pid1, dyn_beh).unwrap());

    // Watch pid1 and queue a pending provider removal.
    set_watched_pid(&mut t.vm, pid1).unwrap();
    assert_eq!(watched_pid(&t.vm).unwrap(), pid1);
    assert!(queue_provider_removal(&mut t.vm, pid1, slot_a).unwrap());

    // ForceUnregister clears watched_pid, frees object variables immediately, drops pending removal, releases provider.
    t.call_by_ref(FORCE_UNREGISTER, h1).unwrap();
    assert_eq!(watched_pid(&t.vm).unwrap(), INVALID_PID, "watched_pid reset to -1");
    assert_eq!(object_variable_at(&t.vm, v0).unwrap(), None);
    assert_eq!(object_variable_at(&t.vm, v1).unwrap(), None);
    assert_eq!(object_variable_free_list(&t.vm).unwrap(), vec![v0, v1]);
    assert_eq!(provider_slot_of(&t.vm, PROVIDER).unwrap(), None);

    // Next consumer reuses object variable slots from `ObjectVariablesIndexFreeList` (LIFO).
    let h2 = t.call(REGISTER_CONSUMER, None, vec![Value::Object(Some(c2))]).unwrap();
    let pid2 = t.pid_of(&h2);
    let reused = alloc_object_variable(&mut t.vm, pid2, Some(target)).unwrap().unwrap();
    assert_eq!(reused, v1);

    // Pending ProviderRemovalList drains cleanly on `tick` for a live consumer.
    t.call(INITIALIZE_PROVIDER, None, vec![h2, def_a]).unwrap();
    let (slot_b, rc_b) = provider_slot_of(&t.vm, PROVIDER).unwrap().unwrap();
    assert_eq!(rc_b, 1);
    assert!(queue_provider_removal(&mut t.vm, pid2, slot_b).unwrap());
    tick(&mut t.vm, 0.016).unwrap();
    assert!(with_provider(&mut t.vm, pid2, PROVIDER, |_, _| ()).unwrap().is_none());
    assert_eq!(provider_slot_of(&t.vm, PROVIDER).unwrap(), None);
}

/// `BeginNondeterministicProviderRegistration` on a registered PID, `-1`, and unknown PID: returns with handle
/// unchanged and zero gameplay side effects.
#[test]
fn begin_nondeterministic_preserves_handle_for_registered_invalid_and_unknown_pids() {
    let mut t = toy(ParityMode::Off);
    Pack.register(&mut t.vm).unwrap();
    let s = t.object(t.bare, "Skill_0");
    let h = t.call(REGISTER_CONSUMER, None, vec![Value::Object(Some(s))]).unwrap();
    let pid = t.pid_of(&h);
    assert!(!is_nondeterministic(&t.vm, pid).unwrap());

    let before = t.marks();
    let (ret, after) = t.call_by_ref(BEGIN_NONDETERMINISTIC, h.clone()).unwrap();
    assert_eq!(ret, Value::None);
    assert_eq!(t.pid_of(&after), pid, "handle PID unchanged");
    assert_eq!(t.marks(), before, "no heap/load/RNG writes");
    assert!(is_nondeterministic(&t.vm, pid).unwrap(), "recorded on live consumer");

    // `-1` and unknown PID: clean no-op, handle unchanged.
    for other_pid in [INVALID_PID, 999] {
        let oh = t.handle(other_pid);
        let (ret, after) = t.call_by_ref(BEGIN_NONDETERMINISTIC, oh).unwrap();
        assert_eq!(ret, Value::None);
        assert_eq!(t.pid_of(&after), other_pid);
        assert!(!is_nondeterministic(&t.vm, other_pid).unwrap());
    }
}

/// Preflight hygiene (#833 §4.4): a malformed handle argument to `ForceUnregisterBehaviorConsumer` fails with
/// `VmError::Script` before mutating kernel state.
#[test]
fn force_unregister_preflights_malformed_handle_without_mutating_kernel() {
    let mut t = toy(ParityMode::Off);
    Pack.register(&mut t.vm).unwrap();
    let s = t.object(t.bare, "Skill_0");
    let h = t.call(REGISTER_CONSUMER, None, vec![Value::Object(Some(s))]).unwrap();
    let pid = t.pid_of(&h);

    let f = t.vm.find_function(FORCE_UNREGISTER).unwrap();
    let err = t.vm.call(f, None, vec![Value::Int(pid)]).unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "{err:?}");
    assert_eq!(owner_of(&t.vm, pid).unwrap(), Some(Owner::Kernel), "kernel untouched");
}

/// `tick` advances active parked threads on surviving consumers while dropping dead consumers before ticking.
#[test]
fn kernel_tick_drains_deaths_then_ticks_surviving_threads() {
    let mut t = toy(ParityMode::Off);
    Pack.register(&mut t.vm).unwrap();
    let def_delay = Value::Object(Some(t.definition("TestDelay", DELAYED)));
    let go = t.name("Go");

    let c1 = t.object(t.bare, "Skill_Dead");
    let c2 = t.object(t.bare, "Skill_Live");
    let h1 = t.call(REGISTER_CONSUMER, None, vec![Value::Object(Some(c1))]).unwrap();
    let h2 = t.call(REGISTER_CONSUMER, None, vec![Value::Object(Some(c2))]).unwrap();
    let pid1 = t.pid_of(&h1);
    t.call(INITIALIZE_PROVIDER, None, vec![h1.clone(), def_delay.clone()]).unwrap();
    t.call(INITIALIZE_PROVIDER, None, vec![h2.clone(), def_delay.clone()]).unwrap();
    t.call(EVENT_FROM_SCRIPT, None, vec![h1.clone(), def_delay.clone(), go.clone()]).unwrap();
    t.call(EVENT_FROM_SCRIPT, None, vec![h2, def_delay, go]).unwrap();

    t.call_by_ref(FORCE_UNREGISTER, h1).unwrap();
    tick(&mut t.vm, 2.0).unwrap();

    assert_eq!(owner_of(&t.vm, pid1).unwrap(), None, "dead PID drained on tick");
    assert_eq!(t.seen(), ["Go D consumer=Skill_Live"], "only surviving consumer ticked");
}

/// `ParityMode::Reference` remains completely unchanged: none of the Off-only consumer lifecycle natives are bound.
#[test]
fn reference_mode_leaves_allocator_natives_unbound() {
    let mut t = toy(ParityMode::Reference);
    Pack.register(&mut t.vm).unwrap();
    assert!(!t.vm.has_native(REGISTER_CONSUMER));
    assert!(!t.vm.has_native(FORCE_UNREGISTER));
    assert!(!t.vm.has_native(BEGIN_NONDETERMINISTIC));
}

/// Review r1 (#844) Finding 2: `ow_behavior::kernel::natives::Pack` hooks `tick` into `ow_world::world::World::tick`
/// in `ParityMode::Off`, so advancing a real `World` drains `ProcessDeathList` (enabling PID reuse) and ticks delayed
/// behavior threads automatically without manual `natives::tick` calls.
#[test]
fn world_tick_automatically_drains_deaths_and_ticks_delayed_threads() {
    use ow_balance::types::{
        AwesomeLevel, BalanceSnapshot, ExpLevel, GameStage, LevelCapUpgrades, OpLevel, PlayerCount,
        Playthrough,
    };
    use ow_world::world::{BalanceState, World};

    let mut t = toy(ParityMode::Off);
    // Define minimal Engine.Actor so World::new succeeds.
    t.vm.space.classes.define("Engine.Actor", None, vec![]).unwrap();
    let snap = BalanceSnapshot::new(
        Playthrough::NORMAL,
        OpLevel::NONE,
        PlayerCount::SINGLE,
        ExpLevel::new(8),
        GameStage(8),
        AwesomeLevel::new(0),
        LevelCapUpgrades::NONE,
    )
    .unwrap();
    let dummy_vm = || {
        ow_vm::api::Vm::new(
            ow_object::heap::ObjectSpace::new(),
            ow_defs::DefStore::new_empty(),
            Rc::new(ow_attr::AttributeSystem::new_empty()),
            ParityMode::Off,
        )
    };
    let mut world = World::new(
        std::mem::replace(&mut t.vm, dummy_vm()),
        BalanceState::new(snap),
        &[&Pack],
    )
    .unwrap();
    std::mem::swap(&mut t.vm, &mut world.vm);
    // Create test objects and register/unregister consumers while `t` holds the live VM.
    let def_delay = Value::Object(Some(t.definition("TestDelay", DELAYED)));
    let go = t.name("Go");
    let c1 = t.object(t.bare, "Skill_Dead");
    let c2 = t.object(t.bare, "Skill_Live");
    let c3 = t.object(t.bare, "Skill_Reused");

    let h1 = t.call(REGISTER_CONSUMER, None, vec![Value::Object(Some(c1))]).unwrap();
    let h2 = t.call(REGISTER_CONSUMER, None, vec![Value::Object(Some(c2))]).unwrap();
    let pid1 = t.pid_of(&h1);
    t.call(INITIALIZE_PROVIDER, None, vec![h1.clone(), def_delay.clone()]).unwrap();
    t.call(INITIALIZE_PROVIDER, None, vec![h2.clone(), def_delay.clone()]).unwrap();
    t.call(EVENT_FROM_SCRIPT, None, vec![h1.clone(), def_delay.clone(), go.clone()]).unwrap();
    t.call(EVENT_FROM_SCRIPT, None, vec![h2, def_delay, go]).unwrap();
    t.call_by_ref(FORCE_UNREGISTER, h1).unwrap();
    assert_eq!(owner_of(&t.vm, pid1).unwrap(), Some(Owner::Released));

    // Advance via production `World::tick` (NOT manual `natives::tick`).
    std::mem::swap(&mut t.vm, &mut world.vm);
    world.tick(2.0).unwrap();
    std::mem::swap(&mut t.vm, &mut world.vm);

    assert_eq!(owner_of(&t.vm, pid1).unwrap(), None, "World::tick drained ProcessDeathList");
    assert_eq!(t.seen(), ["Go D consumer=Skill_Live"], "World::tick ran delayed behavior thread");
    let h3 = t.call(REGISTER_CONSUMER, None, vec![Value::Object(Some(c3))]).unwrap();
    assert_eq!(t.pid_of(&h3), pid1, "reused drained PID after World::tick");
}

/// Review r1 (#844) Finding 3: pass-1 rollback neither double-decrements a shared provider slot when an enable
/// callback unregisters its own consumer and then errors, nor leaks a placeholder/refcount when pass 1 panics.
#[test]
fn pass_one_rollback_handles_self_unregister_error_and_panic_unwind() {
    use crate::provider::BehaviorError;
    use crate::registry::{Handler, Registry};

    // 1. Consumer 1 & Consumer 2 share FAILING def (`WillowGame.Behavior_ToyDifferent`); Consumer 2's pass-1 callback
    //    unregisters itself and errors -> shared slot refcount MUST stay 1 (NOT double-decremented to 0!).
    let mut t = toy(ParityMode::Off);
    Pack.register(&mut t.vm).unwrap();
    let def_obj = t.definition("TestFail", FAILING);
    let def_val = Value::Object(Some(def_obj));
    let c1 = t.object(t.bare, "C1");
    let c2 = t.object(t.bare, "C2");
    let h1 = t.call(REGISTER_CONSUMER, None, vec![Value::Object(Some(c1))]).unwrap();
    let h2 = t.call(REGISTER_CONSUMER, None, vec![Value::Object(Some(c2))]).unwrap();

    // Consumer 1 registers cleanly (`fail` is false by default).
    t.call(INITIALIZE_PROVIDER, None, vec![h1, def_val.clone()]).unwrap();
    let (slot, rc) = provider_slot_of_def(&t.vm, def_obj).unwrap().unwrap();
    assert_eq!(rc, 1);

    // Replace Behavior_ToyDifferent handler for Consumer 2 so it unregisters Consumer 2 and then fails.
    let stored_h2 = Rc::new(RefCell::new(Some(h2.clone())));
    let h2_ref = Rc::clone(&stored_h2);
    t.vm.service::<Registry>().unwrap().borrow_mut().set(
        "WillowGame.Behavior_ToyDifferent",
        Handler::run(move |vm, _, _, _| {
            if let Some(h) = h2_ref.borrow_mut().take() {
                let f = vm.find_function(FORCE_UNREGISTER).unwrap();
                vm.call(f, None, vec![h]).map_err(BehaviorError::Vm)?;
            }
            Err(BehaviorError::Data("fail after self-unregister".to_string()))
        }),
    );
    let err = t.call(INITIALIZE_PROVIDER, None, vec![h2, def_val.clone()]);
    assert!(err.is_err());
    assert_eq!(
        provider_slot_of_def(&t.vm, def_obj).unwrap(),
        Some((slot, 1)),
        "shared provider refcount must stay 1 (no double release)"
    );
    assert!(provider_free_list(&t.vm).unwrap().is_empty());

    // 2. Consumer 3 panics inside pass-1 -> unwind guard removes placeholder and decrements shared refcount back to 1.
    let c3 = t.object(t.bare, "C3");
    let h3 = t.call(REGISTER_CONSUMER, None, vec![Value::Object(Some(c3))]).unwrap();
    let pid3 = t.pid_of(&h3);
    t.vm.service::<Registry>().unwrap().borrow_mut().set(
        "WillowGame.Behavior_ToyDifferent",
        Handler::run(|_, _, _, _| panic!("synthetic pass-1 panic")),
    );
    let panicked = catch_unwind(AssertUnwindSafe(|| {
        let _ = t.call(INITIALIZE_PROVIDER, None, vec![h3, def_val]);
    }));
    assert!(panicked.is_err(), "expected panic unwind");
    assert_eq!(
        provider_slot_of_def(&t.vm, def_obj).unwrap(),
        Some((slot, 1)),
        "panic unwind must release acquired refcount"
    );
    assert!(
        with_provider(&mut t.vm, pid3, FAILING, |_, _| ()).unwrap().is_none(),
        "panic unwind must remove placeholder binding"
    );
}

/// Review r1 (#844) Finding 4: `Providers` allocator keys on `ProviderDef` `ObjRef` identity (two distinct definitions
/// with identical stock paths receive distinct slots), and provider removal invokes sequence-owner cleanup and frees
/// only the removed provider's object variables and dynamic behaviors.
#[test]
fn provider_def_identity_and_provider_specific_removal_cleanup() {
    let mut t = toy(ParityMode::Off);
    Pack.register(&mut t.vm).unwrap();

    // 1. Direct proof that `Providers` slot allocation keys on `ProviderDef` ObjRef identity, NOT stock path string:
    //    two distinct ObjRefs sharing the identical stock path string `PROVIDER` MUST allocate two distinct slots.
    let def_a = t.definition("TestBpd", PROVIDER);
    let def_b_same_path = t.object(t.bare, "RuntimeDefSamePath");
    assert_ne!(def_a, def_b_same_path);
    let def_c = t.definition("TestDelay", DELAYED);

    let c1 = t.object(t.bare, "C1");
    let target = t.object(t.bare, "Target");
    let dyn_a = t.object(t.bare, "DynA");
    let dyn_c = t.object(t.bare, "DynC");

    let h1 = t.call(REGISTER_CONSUMER, None, vec![Value::Object(Some(c1))]).unwrap();
    let pid1 = t.pid_of(&h1);

    t.call(INITIALIZE_PROVIDER, None, vec![h1.clone(), Value::Object(Some(def_a))]).unwrap();
    let (slot_a, rc_a) = provider_slot_of_def(&t.vm, def_a).unwrap().unwrap();
    assert_eq!(rc_a, 1);
    {
        let k = t.vm.service::<super::super::Kernel>().unwrap();
        let slot_b = super::super::acquire_provider_slot(&mut k.borrow_mut(), PROVIDER, def_b_same_path);
        assert_ne!(slot_a, slot_b, "distinct ProviderDef ObjRefs must not collide on path string");
    }
    assert_eq!(provider_slot_of_def(&t.vm, def_a).unwrap(), Some((slot_a, 1)));
    assert_eq!(provider_slot_of_def(&t.vm, def_b_same_path).unwrap().map(|(_, rc)| rc), Some(1));

    // Attach second provider `def_c` to consumer 1, with sequence-owner cleanup + provider-specific vars/behaviors.
    t.call(INITIALIZE_PROVIDER, None, vec![h1.clone(), Value::Object(Some(def_c))]).unwrap();
    let (slot_c, _) = provider_slot_of_def(&t.vm, def_c).unwrap().unwrap();

    let notified: Rc<RefCell<Vec<(i32, ow_object::ids::ObjRef, String)>>> = Rc::new(RefCell::new(Vec::new()));
    let n1 = Rc::clone(&notified);
    set_sequence_owner_cleanup(
        &mut t.vm,
        def_a,
        Rc::new(move |_, pid, def, seq| {
            n1.borrow_mut().push((pid, def, seq.to_string()));
            Ok(())
        }),
    )
    .unwrap();
    let n2 = Rc::clone(&notified);
    set_sequence_owner_cleanup(
        &mut t.vm,
        def_c,
        Rc::new(move |_, pid, def, seq| {
            n2.borrow_mut().push((pid, def, seq.to_string()));
            Ok(())
        }),
    )
    .unwrap();

    let var_a = alloc_provider_object_variable(&mut t.vm, pid1, slot_a, Some(target))
        .unwrap()
        .unwrap();
    let var_c = alloc_provider_object_variable(&mut t.vm, pid1, slot_c, Some(target))
        .unwrap()
        .unwrap();
    assert!(add_provider_dynamic_behavior(&mut t.vm, pid1, slot_a, dyn_a).unwrap());
    assert!(add_provider_dynamic_behavior(&mut t.vm, pid1, slot_c, dyn_c).unwrap());

    // Queue removal of `slot_a` on pid1 and tick -> invokes def_a's sequence-owner cleanup, frees ONLY var_a and
    // dyn_a, and leaves def_c's var_c and dyn_c intact!
    assert!(queue_provider_removal(&mut t.vm, pid1, slot_a).unwrap());
    tick(&mut t.vm, 0.016).unwrap();

    assert_eq!(provider_slot_of_def(&t.vm, def_a).unwrap(), None);
    assert_eq!(provider_slot_of_def(&t.vm, def_c).unwrap(), Some((slot_c, 1)));
    assert_eq!(object_variable_at(&t.vm, var_a).unwrap(), None, "removed provider var freed");
    assert_eq!(object_variable_at(&t.vm, var_c).unwrap(), Some(Some(target)), "other provider var kept");
    assert_eq!(dynamic_behaviors_of(&t.vm, pid1).unwrap(), vec![dyn_c]);
    assert!(
        notified.borrow().iter().any(|(p, d, _)| *p == pid1 && *d == def_a),
        "sequence-owner cleanup invoked for def_a: {:?}",
        notified.borrow()
    );
    assert!(
        !notified.borrow().iter().any(|(_, d, _)| *d == def_c),
        "def_c cleanup must not run yet"
    );

    // ForceUnregister on pid1 invokes def_c's sequence-owner cleanup and frees var_c & dyn_c.
    t.call_by_ref(FORCE_UNREGISTER, h1).unwrap();
    assert_eq!(object_variable_at(&t.vm, var_c).unwrap(), None);
    assert!(notified.borrow().iter().any(|(p, d, _)| *p == pid1 && *d == def_c));
}

/// Review r1 (#844) Finding 7: `RegisterBehaviorConsumer` rejects an omitted argument (`!c.has(0)`), and
/// `ForceUnregisterBehaviorConsumer` rejects a foreign struct that merely happens to have a `PID` field or a
/// non-scalar `PID` declaration before mutating kernel state.
#[test]
fn register_consumer_requires_arg_and_force_unregister_validates_canonical_handle_struct() {
    let mut t = toy(ParityMode::Off);
    Pack.register(&mut t.vm).unwrap();

    // 1. Omitted Consumer argument to RegisterBehaviorConsumer -> VmError::Script, no PID allocated.
    let f_reg = t.vm.find_function(REGISTER_CONSUMER).unwrap();
    let err = t.vm.call(f_reg, None, vec![]).unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "{err:?}");
    assert_eq!(owner_of(&t.vm, 0).unwrap(), None);

    // Register a real consumer at PID 0.
    let s = t.object(t.bare, "Skill_0");
    let h = t.call(REGISTER_CONSUMER, None, vec![Value::Object(Some(s))]).unwrap();
    let pid = t.pid_of(&h);

    // 2. Foreign struct with a `PID: Int` field -> rejected with VmError::Script, consumer stays live.
    let pid_decl = PropertyDecl::new(t.vm.space.names.intern("PID"), PropKind::Int);
    let foreign_ty = t
        .vm
        .space
        .classes
        .define_struct("ToyKernel.ForeignHandle", None, vec![pid_decl])
        .unwrap();
    let foreign_val = Value::Struct(Rc::new(StructValue {
        ty: foreign_ty,
        fields: vec![Value::Int(pid)],
    }));
    let f_unreg = t.vm.find_function(FORCE_UNREGISTER).unwrap();
    let err = t.vm.call(f_unreg, None, vec![foreign_val]).unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "{err:?}");
    assert_eq!(owner_of(&t.vm, pid).unwrap(), Some(Owner::Kernel), "foreign handle must not unregister");

    // 3. Struct whose PID field is a fixed array (`array_dim == 2`) -> rejected with VmError::Script.
    let arr_pid_decl = PropertyDecl::new(t.vm.space.names.intern("PID"), PropKind::Int).with_array_dim(2);
    let bad_handle_ty = t
        .vm
        .space
        .classes
        .define_struct("ToyKernel.BadPidHandle", None, vec![arr_pid_decl])
        .unwrap();
    let bad_param = PropertyDecl::new(t.vm.space.names.intern("Handle"), PropKind::Struct(bad_handle_ty))
        .with_flags(PropertyDecl::OUT);
    let bad_unreg_decl = FunctionDecl::native(
        ow_core::ObjectPath::parse("ToyKernel.BadUnreg").unwrap(),
        "ToyKernel.BadUnreg",
    )
    .with_params(vec![bad_param]);
    let bad_unreg_fn = t.vm.declare_function(bad_unreg_decl).unwrap();
    t.vm.register_native_for(bad_unreg_fn, Rc::new(super::super::force_unregister))
        .unwrap();
    let bad_handle_val = Value::Struct(Rc::new(StructValue {
        ty: bad_handle_ty,
        fields: vec![Value::Int(pid), Value::Int(0)],
    }));
    let err = t.vm.call(bad_unreg_fn, None, vec![bad_handle_val]).unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "{err:?}");
    assert_eq!(owner_of(&t.vm, pid).unwrap(), Some(Owner::Kernel));
}

/// Review r2 (#844) LOW-2: `ForceUnregisterBehaviorConsumer` writes `INVALID_PID` (`-1`) to the caller's out
/// handle BEFORE invoking sequence-owner cleanup callbacks, and marks any callback `NotYet` with
/// `after_partial_writes()`, so a failing callback never leaves the caller's handle pointing at the old PID.
#[test]
fn force_unregister_invalidates_handle_before_cleanup_and_marks_cleanup_not_yet_partial_writes() {
    let mut t = toy(ParityMode::Off);
    Pack.register(&mut t.vm).unwrap();

    let def = t.definition("TestBpd", PROVIDER);
    let consumer = t.object(t.bare, "Skill_CleanupFail");
    let h = t.call(REGISTER_CONSUMER, None, vec![Value::Object(Some(consumer))]).unwrap();
    let pid = t.pid_of(&h);
    t.call(INITIALIZE_PROVIDER, None, vec![h.clone(), Value::Object(Some(def))]).unwrap();

    // Store the canonical handle in an instance property to exercise real out-alias write-through.
    let handle_ty = h.as_struct().unwrap().ty;
    let obj_cls = t.vm.space.classes.by_path("Core.Object").unwrap();
    let holder_decl = PropertyDecl::new(t.vm.space.names.intern("ConsumerHandle"), PropKind::Struct(handle_ty));
    let holder_cls = t
        .vm
        .space
        .classes
        .define("ToyKernel.HandleHolder", Some(obj_cls), vec![holder_decl])
        .unwrap();
    let holder = t.object(holder_cls, "Holder0");
    let handle_prop = t.vm.space.prop(holder_cls, "ConsumerHandle").unwrap();
    t.vm.space.write(holder, PropAddr::scalar(handle_prop), h.clone()).unwrap();

    let observed_pid_in_cb: Rc<RefCell<Option<i32>>> = Rc::new(RefCell::new(None));
    let obs = Rc::clone(&observed_pid_in_cb);
    set_sequence_owner_cleanup(
        &mut t.vm,
        def,
        Rc::new(move |vm, _, _, _| {
            let cur = vm.space.read(holder, PropAddr::scalar(handle_prop))?;
            let seen_pid = match cur.as_struct().and_then(|s| s.fields.first()) {
                Some(Value::Int(n)) => *n,
                other => panic!("unexpected handle in callback: {other:?}"),
            };
            *obs.borrow_mut() = Some(seen_pid);
            Err(NotYet::not_read("cleanup callback failed", "test").into())
        }),
    )
    .unwrap();

    let f_unreg = t.vm.find_function(FORCE_UNREGISTER).unwrap();
    let mut call = NativeCall::new(
        &mut t.vm,
        f_unreg,
        None,
        vec![Arg::aliasing_property(holder, PropAddr::scalar(handle_prop), h)],
    );
    let err = super::super::force_unregister(&mut call).unwrap_err();
    match err {
        VmError::NotYet(n) => {
            assert_eq!(n.missing, ow_core::notyet::Missing::NotRead);
            assert!(
                ow_core::notyet::is_partial_writes(&n.what),
                "cleanup NotYet must carry after_partial_writes: {n}"
            );
        }
        other => panic!("expected NotYet(NotRead) after partial writes, got {other:?}"),
    }

    assert_eq!(
        *observed_pid_in_cb.borrow(),
        Some(INVALID_PID),
        "caller handle must already hold -1 when cleanup callback runs"
    );
    let after = t.vm.space.read(holder, PropAddr::scalar(handle_prop)).unwrap();
    assert_eq!(
        t.pid_of(after),
        INVALID_PID,
        "caller handle must remain -1 after failing cleanup callback"
    );
    assert_eq!(owner_of(&t.vm, pid).unwrap(), Some(Owner::Released));
}
