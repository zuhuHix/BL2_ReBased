//! Synthetic tests for `BehaviorKernel` allocators, `ProcessDeathList` drain, LIFO `PID` reuse, `Providers`
//! refcounting/free list, `ObjectVariables` free list, `ProviderRemovalList`, `watched_pid`, and
//! `BeginNondeterministicProviderRegistration` (#833 section 4, UNVERIFIED in the running game).

use ow_core::ParityMode;
use ow_object::value::Value;
use ow_vm::api::NativePack;
use ow_vm::error::VmError;

use super::super::{
    BEGIN_NONDETERMINISTIC, EVENT_FROM_SCRIPT, FORCE_UNREGISTER, INITIALIZE_PROVIDER, INVALID_PID,
    Owner, Pack, REGISTER_CONSUMER, add_dynamic_behavior, alloc_object_variable, is_nondeterministic,
    object_variable_at, object_variable_free_list, owner_of, process_of, provider_free_list,
    provider_slot_of, queue_provider_removal, set_watched_pid, tick, watched_pid, with_provider,
};
use super::{DELAYED, PROVIDER, toy};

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
