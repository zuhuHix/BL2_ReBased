//! NATIVE_DOWN_TIMERS.md (The protection timer) and NATIVE_ADD_ATTRIBUTE_MODIFIER.md (combat-world binding) tests on
//! invented classes (AGENTS.md rule 9). AI-assisted (Antigravity / Gemini 4 Neon).

use std::rc::Rc;

use ow_attr::api::{AttrError, EvalCx, ProbeOp, Storage, ValueResolver};
use ow_attr::stack::NumKind;
use ow_attr::AttributeSystem;
use ow_core::notyet::PARTIAL_WRITES_PREFIX;
use ow_core::rand::frand_f32;
use ow_core::{Missing, NotYet, ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_vm::api::{FunctionDecl, Vm};
use ow_world::timers::Timers;

use super::*;

struct Fx {
    vm: Vm,
    pool_ref: StructId,
}

fn decl(vm: &mut Vm, name: &str, kind: PropKind) -> PropertyDecl {
    PropertyDecl::new(vm.space.names.intern(name), kind)
}

fn fx_in(mode: ParityMode) -> Fx {
    let mut vm = Vm::new(ObjectSpace::new(), DefStore::new_empty(), Rc::new(AttributeSystem::standard().unwrap()), mode);
    let object = vm.space.classes.define("Core.Object", None, vec![]).unwrap();
    let o = PropKind::Object { class: object };
    let actor_props = vec![decl(&mut vm, "bStatic", PropKind::Bool), decl(&mut vm, "bDeleteMe", PropKind::Bool)];
    let actor = vm.space.classes.define("Engine.Actor", Some(object), actor_props).unwrap();
    // Pool reference struct and resource pool classes.
    let ref_props = vec![
        decl(&mut vm, "PoolManager", o.clone()),
        decl(&mut vm, "PoolIndexInManager", PropKind::Byte { enum_: None }),
        decl(&mut vm, "PoolGUID", PropKind::Byte { enum_: None }),
        decl(&mut vm, "Data", o.clone()),
    ];
    let pool_ref = vm.space.classes.define_struct("Engine.ResourcePoolReference", None, ref_props).unwrap();
    let mgr_props = vec![decl(&mut vm, "ResourcePools", o.clone()).with_array_dim(16)];
    vm.space.classes.define("Engine.ResourcePoolManager", Some(actor), mgr_props).unwrap();
    let pool_props = vec![
        decl(&mut vm, "PoolGUID", PropKind::Byte { enum_: None }),
        decl(&mut vm, "CurrentValue", PropKind::Float),
        decl(&mut vm, "MaxValue", PropKind::FloatAttribute),
    ];
    vm.space.classes.define("Engine.ResourcePool", Some(object), pool_props).unwrap();
    // Pawns.
    let pawn_props = vec![
        decl(&mut vm, "HealthPool", PropKind::Struct(pool_ref)),
        decl(&mut vm, "HealthVar", PropKind::Float),
        decl(&mut vm, "HealthMaxVar", PropKind::Float),
    ];
    let pawn = vm.space.classes.define("Engine.Pawn", Some(actor), pawn_props).unwrap();
    let willow_pawn = vm.space.classes.define("WillowGame.WillowPawn", Some(pawn), vec![]).unwrap();
    vm.space.classes.define("WillowGame.WillowAIPawn", Some(willow_pawn), vec![]).unwrap();
    let player_props = vec![
        decl(&mut vm, "bIsProtectionTimerActive", PropKind::Bool),
        decl(&mut vm, "MinimumHealthMaintainedByProtectionTimer", PropKind::Float),
    ];
    let player_pawn = vm.space.classes.define("WillowGame.WillowPlayerPawn", Some(willow_pawn), player_props).unwrap();
    let bad_player_props = vec![decl(&mut vm, "bIsProtectionTimerActive", PropKind::Int)];
    vm.space.classes.define("Test.BadActivePlayer", Some(player_pawn), bad_player_props).unwrap();
    let bad_floor_props = vec![decl(&mut vm, "MinimumHealthMaintainedByProtectionTimer", PropKind::Int)];
    vm.space.classes.define("Test.BadFloorPlayer", Some(player_pawn), bad_floor_props).unwrap();
    let arr_pool_props = vec![decl(&mut vm, "HealthPool", PropKind::Struct(pool_ref)).with_array_dim(2)];
    vm.space.classes.define("Test.ArrayHealthPoolPlayer", Some(player_pawn), arr_pool_props).unwrap();
    // Globals.
    let def_props = vec![
        decl(&mut vm, "ProtectionTimerDurationInSeconds", PropKind::Float),
        decl(&mut vm, "ProtectionTimerMaintainedMaxHealthPct", PropKind::Float),
    ];
    vm.space.classes.define("WillowGame.GlobalsDefinition", Some(object), def_props).unwrap();
    let g_props = vec![decl(&mut vm, "TheGlobalsDefinition", o.clone())];
    vm.space.classes.define("WillowGame.WillowGlobals", Some(object), g_props).unwrap();
    let arr_g_props = vec![decl(&mut vm, "TheGlobalsDefinition", o.clone()).with_array_dim(2)];
    vm.space.classes.define("Test.ArrayGlobals", Some(object), arr_g_props).unwrap();
    // AttributeDefinitionBase for AddAttributeModifier binding tests.
    let attr_props = vec![decl(&mut vm, "ValueResolverChain", PropKind::Array(Box::new(o.clone())))];
    let attr_base = vm.space.classes.define("Engine.AttributeDefinitionBase", Some(object), attr_props).unwrap();
    let f = FunctionDecl::native(
        ObjectPath::parse("Engine.AttributeDefinitionBase.AddAttributeModifier").unwrap(),
        ow_inventory::equip::natives::ADD_MODIFIER,
    )
    .with_owner(attr_base)
    .with_params(vec![
        decl(&mut vm, "Context", o.clone()),
        decl(&mut vm, "Modifier", o.clone()),
        decl(&mut vm, "bSuppressNotify", PropKind::Bool),
    ])
    .with_result(decl(&mut vm, "ReturnValue", PropKind::Bool));
    let add_id = vm.declare_function(f).unwrap();
    vm.declare_method(attr_base, "AddAttributeModifier", None, add_id).unwrap();
    // Native ProtectionTimerElapsed declaration on WillowPlayerPawn for timer callback tick tests.
    let elapsed = FunctionDecl::native(
        ObjectPath::parse("WillowGame.WillowPlayerPawn.ProtectionTimerElapsed").unwrap(),
        "WillowPlayerPawn.ProtectionTimerElapsed()",
    )
    .with_owner(player_pawn);
    let elapsed_id = vm.declare_function(elapsed).unwrap();
    vm.declare_method(player_pawn, TIMER_CALLBACK, None, elapsed_id).unwrap();
    Fx { vm, pool_ref }
}

fn fx() -> Fx {
    fx_in(ParityMode::Off)
}

impl Fx {
    fn make(&mut self, path: &str) -> ObjRef {
        let c = self.vm.space.classes.by_path(path).unwrap();
        self.vm.space.alloc(c, "Toy", None, Origin::Runtime).unwrap()
    }
    fn lazy(&mut self, path: &str) -> ObjRef {
        let c = self.vm.space.classes.by_path(path).unwrap();
        self.vm.space.alloc_stand_in(c, "Lazy", Origin::Default { class: c }).unwrap()
    }
    fn set(&mut self, o: ObjRef, name: &str, v: Value) {
        let class = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(class, name).unwrap();
        self.vm.space.write(o, PropAddr::scalar(p), v).unwrap();
    }
    fn set_at(&mut self, o: ObjRef, name: &str, i: u32, v: Value) {
        let class = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(class, name).unwrap();
        self.vm.space.write(o, PropAddr::element(p, i), v).unwrap();
    }
    fn get(&self, o: ObjRef, name: &str) -> Value {
        let class = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(class, name).unwrap();
        self.vm.space.read(o, PropAddr::scalar(p)).unwrap().clone()
    }
    fn marks(&self) -> (u64, u64, u64, u64) {
        let vm = &self.vm;
        (vm.space.heap.committed_writes(), vm.rng.draws(), vm.defs.load_transitions(), vm.class_code_loads())
    }
    /// Installs `WorldQuery` (with a `WillowGlobals` whose `TheGlobalsDefinition` has `duration` and `pct`) and
    /// `Timers`. Returns `(globals, definition)`.
    fn world_with_globals(&mut self, duration: f32, pct: f32) -> (ObjRef, ObjRef) {
        let q = ow_world::query::install(&mut self.vm).unwrap();
        let g = self.make("WillowGame.WillowGlobals");
        let def = self.make("WillowGame.GlobalsDefinition");
        self.set(def, "ProtectionTimerDurationInSeconds", Value::Float(duration));
        self.set(def, "ProtectionTimerMaintainedMaxHealthPct", Value::Float(pct));
        self.set(g, "TheGlobalsDefinition", Value::Object(Some(def)));
        q.borrow_mut().set_globals(g);
        self.vm.add_service(Timers::new()).unwrap();
        (g, def)
    }
    fn invalid_pool_ref(&self) -> Value {
        Value::structure(self.pool_ref, vec![Value::Object(None), Value::Byte(255), Value::Byte(255), Value::Object(None)])
    }
    fn player_with_var_health(&mut self, current: f32, max: f32) -> ObjRef {
        let p = self.make("WillowGame.WillowPlayerPawn");
        let inv = self.invalid_pool_ref();
        self.set(p, "HealthPool", inv);
        self.set(p, "HealthVar", Value::Float(current));
        self.set(p, "HealthMaxVar", Value::Float(max));
        p
    }
}

fn not_read<T: std::fmt::Debug>(r: Result<T, VmError>) -> String {
    match r {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotRead, "{n}");
            n.what.to_string()
        }
        other => panic!("{other:?}"),
    }
}

fn script<T: std::fmt::Debug>(r: Result<T, VmError>) {
    assert!(matches!(r, Err(VmError::Script { .. })), "{r:?}");
}

// --- Read-only getters and elapsed callback -------------------------------------------------------------------------

#[test]
fn getters_read_fields_and_refuse_other_classes_unloaded_and_mistyped() {
    let mut x = fx();
    let player = x.player_with_var_health(100.0, 200.0);
    x.set(player, "bIsProtectionTimerActive", Value::Bool(true));
    x.set(player, "MinimumHealthMaintainedByProtectionTimer", Value::Float(17.5));
    let before = x.marks();
    assert!(is_protection_timer_active(&x.vm, player).unwrap());
    assert_eq!(minimum_health_maintained(&x.vm, player).unwrap(), 17.5);
    assert_eq!(x.marks(), before, "getters write, draw and load nothing");
    // AI pawn: VmError::Script (IProtectionTimer exists only on WillowPlayerPawn, gaps section 1.1).
    let ai = x.make("WillowGame.WillowAIPawn");
    assert!(matches!(is_protection_timer_active(&x.vm, ai), Err(VmError::Script { message, .. }) if message.contains(OTHER_CLASS)));
    assert!(matches!(minimum_health_maintained(&x.vm, ai), Err(VmError::Script { message, .. }) if message.contains(OTHER_CLASS)));
    // Unloaded player pawn: NotRead.
    let cold = x.lazy("WillowGame.WillowPlayerPawn");
    let before_cold = x.marks();
    not_read(is_protection_timer_active(&x.vm, cold));
    not_read(minimum_health_maintained(&x.vm, cold));
    assert_eq!(x.marks(), before_cold);
    // Mistyped fields: VmError::Script.
    let bad_active = x.make("Test.BadActivePlayer");
    script(is_protection_timer_active(&x.vm, bad_active));
    let bad_floor = x.make("Test.BadFloorPlayer");
    script(minimum_health_maintained(&x.vm, bad_floor));
}

#[test]
fn protection_timer_elapsed_clears_active_only_and_keeps_floor() {
    let mut x = fx();
    let player = x.player_with_var_health(100.0, 200.0);
    x.set(player, "bIsProtectionTimerActive", Value::Bool(true));
    x.set(player, "MinimumHealthMaintainedByProtectionTimer", Value::Float(23.25));
    protection_timer_elapsed(&mut x.vm, player).unwrap();
    assert_eq!(x.get(player, "bIsProtectionTimerActive"), Value::Bool(false));
    assert_eq!(x.get(player, "MinimumHealthMaintainedByProtectionTimer"), Value::Float(23.25));
    // Non-player pawn and unloaded pawn refuse without writing.
    let ai = x.make("WillowGame.WillowAIPawn");
    let cold = x.lazy("WillowGame.WillowPlayerPawn");
    let before = x.marks();
    assert!(matches!(protection_timer_elapsed(&mut x.vm, ai), Err(VmError::Script { message, .. }) if message.contains(OTHER_CLASS)));
    not_read(protection_timer_elapsed(&mut x.vm, cold));
    assert_eq!(x.marks(), before);
    let bad = x.make("Test.BadActivePlayer");
    script(protection_timer_elapsed(&mut x.vm, bad));
}

// --- EnableProtectionTimer ------------------------------------------------------------------------------------------

#[test]
fn enable_protection_timer_arms_flag_timer_and_random_floor_then_expires_on_tick() {
    let mut x = fx();
    x.world_with_globals(2.0, 0.1);
    register(&mut x.vm).unwrap();
    let player = x.player_with_var_health(300.0, 500.0);
    // Predict the exact single MSVC rand15 draw from PROTECTION_STREAM.
    let mut peek = x.vm.rng.crt(PROTECTION_STREAM).clone();
    let expected_floor = 1.0 + frand_f32(&mut peek) * ((500.0f32 * 0.1).max(1.0) - 1.0);
    let draws_before = x.vm.rng.draws();
    enable_protection_timer(&mut x.vm, player).unwrap();
    assert_eq!(x.vm.rng.draws(), draws_before + 1, "one CrtRand draw");
    assert!(is_protection_timer_active(&x.vm, player).unwrap());
    let floor = minimum_health_maintained(&x.vm, player).unwrap();
    assert_eq!(floor, expected_floor);
    assert!((1.0..=50.0).contains(&floor), "floor in [1, 50]: {floor}");
    // One-shot timer armed for 2.0 s calling ProtectionTimerElapsed.
    let timers = ow_world::timers::timers_of(&x.vm).unwrap();
    let entries = timers.borrow().of(player).to_vec();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].rate, 2.0);
    assert!(!entries[0].looping);
    assert_eq!(x.vm.space.names.text(entries[0].func), TIMER_CALLBACK);
    assert_eq!(entries[0].object, player);
    // Calling EnableProtectionTimer again while active does nothing (no draw, no new floor).
    let before_rearm = x.marks();
    enable_protection_timer(&mut x.vm, player).unwrap();
    assert_eq!(x.marks(), before_rearm);
    // Tick 1.0 s: still active. Tick another 1.1 s (> 2.0 s): ProtectionTimerElapsed runs, clears flag, keeps floor.
    ow_world::timers::update_pass(&mut x.vm, player, 1.0).unwrap();
    assert!(is_protection_timer_active(&x.vm, player).unwrap());
    ow_world::timers::update_pass(&mut x.vm, player, 1.1).unwrap();
    assert!(!is_protection_timer_active(&x.vm, player).unwrap());
    assert_eq!(minimum_health_maintained(&x.vm, player).unwrap(), floor);
}

#[test]
fn enable_protection_timer_caps_floor_at_current_health_and_clamps_small_max_to_one() {
    let mut x = fx();
    x.world_with_globals(2.0, 0.1);
    // Max health 5.0 -> 5.0 * 0.1 = 0.5 clamps to 1.0, floor is 1.0 when current >= 1.0.
    let small = x.player_with_var_health(4.0, 5.0);
    enable_protection_timer(&mut x.vm, small).unwrap();
    assert_eq!(minimum_health_maintained(&x.vm, small).unwrap(), 1.0);
    // Current health 0.5 < 1.0 -> floor capped at current health 0.5.
    let tiny = x.player_with_var_health(0.5, 5.0);
    enable_protection_timer(&mut x.vm, tiny).unwrap();
    assert_eq!(minimum_health_maintained(&x.vm, tiny).unwrap(), 0.5);
    // Health read from a resolved HealthPool resource pool.
    let pooled = x.player_with_var_health(999.0, 999.0);
    let mgr = x.make("Engine.ResourcePoolManager");
    let pool = x.make("Engine.ResourcePool");
    x.set(pool, "PoolGUID", Value::Byte(4));
    x.set(pool, "CurrentValue", Value::Float(0.25));
    x.set(pool, "MaxValue", Value::Float(500.0));
    x.set_at(mgr, "ResourcePools", 1, Value::Object(Some(pool)));
    let href = Value::structure(x.pool_ref, vec![Value::Object(Some(mgr)), Value::Byte(1), Value::Byte(4), Value::Object(None)]);
    x.set(pooled, "HealthPool", href);
    enable_protection_timer(&mut x.vm, pooled).unwrap();
    assert_eq!(minimum_health_maintained(&x.vm, pooled).unwrap(), 0.25, "capped by pool CurrentValue");
    // Static player pawn: sets flag and floor, schedules no timer.
    let stat = x.player_with_var_health(4.0, 5.0);
    x.set(stat, "bStatic", Value::Bool(true));
    enable_protection_timer(&mut x.vm, stat).unwrap();
    assert!(is_protection_timer_active(&x.vm, stat).unwrap());
    let timers = ow_world::timers::timers_of(&x.vm).unwrap();
    assert!(timers.borrow().of(stat).is_empty(), "bStatic ignores SetTimer");
}

#[test]
fn enable_protection_timer_noop_on_ai_or_missing_globals_and_preflight_writes_nothing() {
    let mut x = fx();
    // Non-player WillowPawn (including WillowAIPawn): no-op.
    let wp = x.make("WillowGame.WillowPawn");
    let ai = x.make("WillowGame.WillowAIPawn");
    let plain = x.make("Engine.Pawn");
    let before = x.marks();
    enable_protection_timer(&mut x.vm, wp).unwrap();
    enable_protection_timer(&mut x.vm, ai).unwrap();
    assert!(matches!(enable_protection_timer(&mut x.vm, plain), Err(VmError::Script { message, .. }) if message.contains(ENABLE_OTHER_CLASS)));
    assert_eq!(x.marks(), before);
    // Player pawn with no WorldQuery / globals: no-op.
    let player = x.player_with_var_health(100.0, 200.0);
    let before_p = x.marks();
    enable_protection_timer(&mut x.vm, player).unwrap();
    assert_eq!(x.marks(), before_p);
    // WorldQuery with globals whose TheGlobalsDefinition is None: no-op.
    let q = ow_world::query::install(&mut x.vm).unwrap();
    let g = x.make("WillowGame.WillowGlobals");
    q.borrow_mut().set_globals(g);
    let before_none = x.marks();
    enable_protection_timer(&mut x.vm, player).unwrap();
    assert_eq!(x.marks(), before_none);
    // Unloaded globals definition: NotRead, nothing written or drawn.
    let cold_def = x.lazy("WillowGame.GlobalsDefinition");
    x.set(g, "TheGlobalsDefinition", Value::Object(Some(cold_def)));
    let before_cold = x.marks();
    not_read(enable_protection_timer(&mut x.vm, player));
    assert_eq!(x.marks(), before_cold);
    // Loaded definition, but missing Timers service -> LayerAbsent, nothing written or drawn.
    let def = x.make("WillowGame.GlobalsDefinition");
    x.set(def, "ProtectionTimerDurationInSeconds", Value::Float(2.0));
    x.set(def, "ProtectionTimerMaintainedMaxHealthPct", Value::Float(0.1));
    x.set(g, "TheGlobalsDefinition", Value::Object(Some(def)));
    let before_timers = x.marks();
    match enable_protection_timer(&mut x.vm, player) {
        Err(VmError::NotYet(n)) => assert!(matches!(n.missing, Missing::LayerAbsent(_)), "{n}"),
        other => panic!("expected LayerAbsent, got {other:?}"),
    }
    assert_eq!(x.marks(), before_timers, "flag and RNG untouched without Timers");
    // Non-finite durations -> VmError::Script, write-free. Non-positive finite durations (0.0 and -1.0) arm unmodified
    // (gaps section 1.2, UNVERIFIED in game): 0.0 is removed without firing on next tick (flag stays true); -1.0 fires
    // ProtectionTimerElapsed once on next tick (flag clears).
    x.vm.add_service(Timers::new()).unwrap();
    register(&mut x.vm).unwrap();
    for bad_dur in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        x.set(def, "ProtectionTimerDurationInSeconds", Value::Float(bad_dur));
        let before_dur = x.marks();
        script(enable_protection_timer(&mut x.vm, player));
        assert_eq!(x.marks(), before_dur, "non-finite duration {bad_dur} must not write or draw");
        assert!(!is_protection_timer_active(&x.vm, player).unwrap());
    }
    let p_zero = x.player_with_var_health(100.0, 200.0);
    x.set(def, "ProtectionTimerDurationInSeconds", Value::Float(0.0));
    enable_protection_timer(&mut x.vm, p_zero).unwrap();
    assert!(is_protection_timer_active(&x.vm, p_zero).unwrap());
    assert_eq!(ow_world::timers::timers_of(&x.vm).unwrap().borrow().of(p_zero)[0].rate, 0.0);
    ow_world::timers::update_pass(&mut x.vm, p_zero, 0.1).unwrap();
    assert!(ow_world::timers::timers_of(&x.vm).unwrap().borrow().of(p_zero).is_empty(), "rate-0 timer removed");
    assert!(is_protection_timer_active(&x.vm, p_zero).unwrap(), "rate-0 timer never fired elapsed");

    let p_neg = x.player_with_var_health(100.0, 200.0);
    x.set(def, "ProtectionTimerDurationInSeconds", Value::Float(-1.0));
    enable_protection_timer(&mut x.vm, p_neg).unwrap();
    assert!(is_protection_timer_active(&x.vm, p_neg).unwrap());
    assert_eq!(ow_world::timers::timers_of(&x.vm).unwrap().borrow().of(p_neg)[0].rate, -1.0);
    ow_world::timers::update_pass(&mut x.vm, p_neg, 0.1).unwrap();
    assert!(!is_protection_timer_active(&x.vm, p_neg).unwrap(), "negative-rate one-shot fired elapsed on next tick");
    assert!(ow_world::timers::timers_of(&x.vm).unwrap().borrow().of(p_neg).is_empty());
    // Fixed-array HealthPool (array_dim > 1) -> VmError::Script, flag, timer list, and counters unchanged.
    x.set(def, "ProtectionTimerDurationInSeconds", Value::Float(2.0));
    let arr_pool_player = x.make("Test.ArrayHealthPoolPlayer");
    let before_arr_pool = x.marks();
    script(enable_protection_timer(&mut x.vm, arr_pool_player));
    assert_eq!(x.marks(), before_arr_pool);
    assert!(!is_protection_timer_active(&x.vm, arr_pool_player).unwrap());
    assert!(ow_world::timers::timers_of(&x.vm).unwrap().borrow().of(arr_pool_player).is_empty());
    // Fixed-array TheGlobalsDefinition (array_dim > 1) -> VmError::Script, flag, timer list, and counters unchanged.
    let arr_g = x.make("Test.ArrayGlobals");
    x.set_at(arr_g, "TheGlobalsDefinition", 0, Value::Object(Some(def)));
    q.borrow_mut().set_globals(arr_g);
    let before_arr_g = x.marks();
    script(enable_protection_timer(&mut x.vm, player));
    assert_eq!(x.marks(), before_arr_g);
    assert!(!is_protection_timer_active(&x.vm, player).unwrap());
    assert!(ow_world::timers::timers_of(&x.vm).unwrap().borrow().of(player).is_empty());
    q.borrow_mut().set_globals(g);
    // Static pawn (`bStatic == true`) succeeds even when `Timers` is already mutably borrowed, without touching Timers.
    {
        let static_player = x.player_with_var_health(100.0, 200.0);
        x.set(static_player, "bStatic", Value::Bool(true));
        let timers_rc = ow_world::timers::timers_of(&x.vm).unwrap();
        let held = timers_rc.borrow_mut();
        enable_protection_timer(&mut x.vm, static_player).unwrap();
        drop(held);
        assert!(is_protection_timer_active(&x.vm, static_player).unwrap());
        assert!(timers_rc.borrow().of(static_player).is_empty());
    }
    // NaN pct -> Script error, nothing written or drawn.
    x.set(def, "ProtectionTimerDurationInSeconds", Value::Float(2.0));
    x.set(def, "ProtectionTimerMaintainedMaxHealthPct", Value::Float(f32::NAN));
    let before_nan = x.marks();
    script(enable_protection_timer(&mut x.vm, player));
    assert_eq!(x.marks(), before_nan);
    // Overflowing max_health * pct -> Script error, nothing written or drawn.
    x.set(def, "ProtectionTimerMaintainedMaxHealthPct", Value::Float(2.0));
    x.set(player, "HealthMaxVar", Value::Float(f32::MAX));
    let before_ovf = x.marks();
    script(enable_protection_timer(&mut x.vm, player));
    assert_eq!(x.marks(), before_ovf);
    x.set(player, "HealthMaxVar", Value::Float(200.0));
    // Unloaded HealthPool manager -> NotRead, nothing written or drawn.
    x.set(def, "ProtectionTimerMaintainedMaxHealthPct", Value::Float(0.1));
    let cold_mgr = x.lazy("Engine.ResourcePoolManager");
    let href = Value::structure(x.pool_ref, vec![Value::Object(Some(cold_mgr)), Value::Byte(0), Value::Byte(1), Value::Object(None)]);
    x.set(player, "HealthPool", href);
    let before_mgr = x.marks();
    not_read(enable_protection_timer(&mut x.vm, player));
    assert_eq!(x.marks(), before_mgr);

    // Cold wrong-class handles: class ancestry is checked before residency (no-op for cold WillowPawn/WillowAIPawn on
    // EnableProtectionTimer; VmError::Script for cold non-WillowPawn on EnableProtectionTimer and for cold non-player
    // receivers on the other three entry points; cold WillowPlayerPawn still returns NotRead).
    let cold_wp = x.lazy("WillowGame.WillowPawn");
    let cold_ai = x.lazy("WillowGame.WillowAIPawn");
    let cold_plain = x.lazy("Engine.Pawn");
    let cold_player = x.lazy("WillowGame.WillowPlayerPawn");
    let before_cold_cls = x.marks();
    enable_protection_timer(&mut x.vm, cold_wp).unwrap();
    enable_protection_timer(&mut x.vm, cold_ai).unwrap();
    assert!(matches!(
        enable_protection_timer(&mut x.vm, cold_plain),
        Err(VmError::Script { message, .. }) if message.contains(ENABLE_OTHER_CLASS)
    ));
    not_read(enable_protection_timer(&mut x.vm, cold_player));
    for wrong in [cold_ai, cold_plain] {
        assert!(matches!(
            is_protection_timer_active(&x.vm, wrong),
            Err(VmError::Script { message, .. }) if message.contains(OTHER_CLASS)
        ));
        assert!(matches!(
            minimum_health_maintained(&x.vm, wrong),
            Err(VmError::Script { message, .. }) if message.contains(OTHER_CLASS)
        ));
        assert!(matches!(
            protection_timer_elapsed(&mut x.vm, wrong),
            Err(VmError::Script { message, .. }) if message.contains(OTHER_CLASS)
        ));
    }
    assert_eq!(x.marks(), before_cold_cls, "cold class checks must not write, draw, or load");
}

// --- Combat-world AddAttributeModifier binding & Reference mode -----------------------------------------------------

#[test]
fn bind_add_modifier_works_in_off_and_keeps_refusal_prefix_by_counters() {
    let mut x = fx();
    bind_add_modifier(&mut x.vm).unwrap();
    let f = x.vm.find_function("Engine.AttributeDefinitionBase.AddAttributeModifier").unwrap();
    assert!(x.vm.is_bound(f));
    let def = x.make("Engine.AttributeDefinitionBase");
    let ctx = x.make("Core.Object");
    // None modifier -> false, zero writes.
    let before = x.marks();
    let res = x.vm.call(f, Some(def), vec![Value::Object(Some(ctx)), Value::Object(None), Value::Bool(false)]).unwrap();
    assert_eq!(res.ret, Value::Bool(false));
    assert_eq!(x.marks(), before);
    // Empty ValueResolverChain -> false, zero writes.
    let modifier = x.make("Core.Object");
    let before_empty = x.marks();
    let res = x.vm.call(f, Some(def), vec![Value::Object(Some(ctx)), Value::Object(Some(modifier)), Value::Bool(false)]).unwrap();
    assert_eq!(res.ret, Value::Bool(false));
    assert_eq!(x.marks(), before_empty);
    // Calling bind_add_modifier a second time keeps the first binding (first-wins).
    bind_add_modifier(&mut x.vm).unwrap();
    // Unregistered resolver class in ValueResolverChain -> NotPorted, no partial-writes prefix, zero writes.
    let unknown_resolver = x.make("Core.Object");
    x.set(def, "ValueResolverChain", Value::array(vec![Value::Object(Some(unknown_resolver))]));
    let before_refusal = x.marks();
    match x.vm.call(f, Some(def), vec![Value::Object(Some(ctx)), Value::Object(Some(modifier)), Value::Bool(false)]) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotPorted);
            assert!(!n.what.starts_with(PARTIAL_WRITES_PREFIX), "no partial-writes prefix when nothing wrote: {n}");
        }
        other => panic!("expected NotPorted, got {other:?}"),
    }
    assert_eq!(x.marks(), before_refusal);
    // Non-object Context -> VmError::Script, zero writes.
    script(x.vm.call(f, Some(def), vec![Value::Int(7), Value::Object(Some(modifier)), Value::Bool(false)]));
    assert_eq!(x.marks(), before_refusal);
}

struct PlainScoreResolver;
impl ValueResolver for PlainScoreResolver {
    fn value(&self, _: &AttributeSystem, _: ObjRef, _: ObjRef, _: f32, _: &mut EvalCx<'_>) -> Result<f32, AttrError> {
        Ok(0.0)
    }
    fn probe_storage(&self, _: &AttributeSystem, _: ObjRef, _: ObjRef, _: ProbeOp, _: &mut EvalCx<'_>) -> Result<(), AttrError> {
        Ok(())
    }
    fn storage(&self, _: &AttributeSystem, _: ObjRef, context: ObjRef, cx: &mut EvalCx<'_>) -> Result<Option<Storage>, AttrError> {
        let space = cx.world.parts().space;
        let class = space.heap.get(context)?.class;
        let prop = space.prop(class, "Score").unwrap();
        Ok(Some(Storage::Plain { owner: context, prop, kind: NumKind::Float }))
    }
}

struct LateNotPortedResolver;
impl ValueResolver for LateNotPortedResolver {
    fn value(&self, _: &AttributeSystem, _: ObjRef, _: ObjRef, _: f32, _: &mut EvalCx<'_>) -> Result<f32, AttrError> {
        Ok(0.0)
    }
    fn probe_storage(&self, _: &AttributeSystem, _: ObjRef, _: ObjRef, _: ProbeOp, _: &mut EvalCx<'_>) -> Result<(), AttrError> {
        Ok(())
    }
    fn storage(&self, _: &AttributeSystem, _: ObjRef, _: ObjRef, _: &mut EvalCx<'_>) -> Result<Option<Storage>, AttrError> {
        Err(AttrError::NotYet(NotYet::not_ported("later resolver stop", "TEST_RECORD")))
    }
}

#[test]
fn bind_add_modifier_prefixes_once_after_partial_writes_and_keeps_kind_and_record() {
    let attrs = AttributeSystem::new_empty()
        .with_value_resolver("Test.PlainScoreResolver", PlainScoreResolver)
        .unwrap()
        .with_value_resolver("Test.LateNotPortedResolver", LateNotPortedResolver)
        .unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), DefStore::new_empty(), Rc::new(attrs), ParityMode::Off);
    let object = vm.space.classes.define("Core.Object", None, vec![]).unwrap();
    let o = PropKind::Object { class: object };
    let ctx_props = vec![decl(&mut vm, "Score", PropKind::Float)];
    let ctx_cls = vm.space.classes.define("Test.ScoreContext", Some(object), ctx_props).unwrap();
    let mod_props = vec![decl(&mut vm, "Type", PropKind::Byte { enum_: None }), decl(&mut vm, "Value", PropKind::Float)];
    let mod_cls = vm.space.classes.define("Core.AttributeModifier", Some(object), mod_props).unwrap();
    let r1_cls = vm.space.classes.define("Test.PlainScoreResolver", Some(object), vec![]).unwrap();
    let r2_cls = vm.space.classes.define("Test.LateNotPortedResolver", Some(object), vec![]).unwrap();
    let attr_props = vec![decl(&mut vm, "ValueResolverChain", PropKind::Array(Box::new(o.clone())))];
    let attr_cls = vm.space.classes.define("Engine.AttributeDefinitionBase", Some(object), attr_props).unwrap();
    let f = FunctionDecl::native(
        ObjectPath::parse("Engine.AttributeDefinitionBase.AddAttributeModifier").unwrap(),
        ow_inventory::equip::natives::ADD_MODIFIER,
    )
    .with_owner(attr_cls)
    .with_params(vec![
        decl(&mut vm, "Context", o.clone()),
        decl(&mut vm, "Modifier", o.clone()),
        decl(&mut vm, "bSuppressNotify", PropKind::Bool),
    ])
    .with_result(decl(&mut vm, "ReturnValue", PropKind::Bool));
    let add_id = vm.declare_function(f).unwrap();
    vm.declare_method(attr_cls, "AddAttributeModifier", None, add_id).unwrap();
    bind_add_modifier(&mut vm).unwrap();

    let ctx = vm.space.alloc(ctx_cls, "Ctx", None, Origin::Runtime).unwrap();
    let score_prop = vm.space.prop(ctx_cls, "Score").unwrap();
    vm.space.write(ctx, PropAddr::scalar(score_prop), Value::Float(10.0)).unwrap();
    let modifier = vm.space.alloc(mod_cls, "Mod", None, Origin::Runtime).unwrap();
    let type_prop = vm.space.prop(mod_cls, "Type").unwrap();
    let val_prop = vm.space.prop(mod_cls, "Value").unwrap();
    vm.space.write(modifier, PropAddr::scalar(type_prop), Value::Byte(1)).unwrap(); // PreAdd (+5)
    vm.space.write(modifier, PropAddr::scalar(val_prop), Value::Float(5.0)).unwrap();
    let r1 = vm.space.alloc(r1_cls, "R1", None, Origin::Runtime).unwrap();
    let r2 = vm.space.alloc(r2_cls, "R2", None, Origin::Runtime).unwrap();
    let def = vm.space.alloc(attr_cls, "Def", None, Origin::Runtime).unwrap();
    let chain_prop = vm.space.prop(attr_cls, "ValueResolverChain").unwrap();
    vm.space
        .write(def, PropAddr::scalar(chain_prop), Value::array(vec![Value::Object(Some(r1)), Value::Object(Some(r2))]))
        .unwrap();

    let writes_before = vm.space.heap.committed_writes();
    match vm.call(add_id, Some(def), vec![Value::Object(Some(ctx)), Value::Object(Some(modifier)), Value::Bool(false)]) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotPorted, "refusal kind preserved: {n}");
            assert_eq!(n.record, "TEST_RECORD", "refusal record preserved: {n}");
            assert_eq!(
                n.what,
                format!("{PARTIAL_WRITES_PREFIX}later resolver stop"),
                "partial-writes prefix appears exactly once: {n}"
            );
        }
        other => panic!("expected NotPorted with partial-writes prefix, got {other:?}"),
    }
    assert!(vm.space.heap.committed_writes() > writes_before, "earlier resolver write was committed");
    assert_eq!(vm.space.read(ctx, PropAddr::scalar(score_prop)).unwrap(), &Value::Float(15.0), "earlier mutation persisted");
}

#[test]
fn reference_binds_nothing() {
    let mut x = fx_in(ParityMode::Reference);
    register(&mut x.vm).unwrap();
    bind_add_modifier(&mut x.vm).unwrap();
    let f_add = x.vm.find_function("Engine.AttributeDefinitionBase.AddAttributeModifier").unwrap();
    let f_elapsed = x.vm.find_function("WillowGame.WillowPlayerPawn.ProtectionTimerElapsed").unwrap();
    assert!(!x.vm.is_bound(f_add));
    assert!(!x.vm.is_bound(f_elapsed));
}
