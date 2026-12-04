//! NATIVE_LINKS_3_4_TAIL.md section 11, test 5a (stage 15), and stage 10's plan (review r1 of #822), on invented
//! classes (AGENTS.md rule 9: the class and field names are the packages'; every value is invented). Stage 10 is also
//! tested through the combat run (`run/tests.rs`). AI-assisted (Claude Code).

use std::rc::Rc;

use ow_attr::AttributeSystem;
use ow_core::{Missing, ParityMode};
use ow_defs::DefStore;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_vm::api::Vm;
use ow_vm::error::VmError;

use super::*;

fn decl(vm: &mut Vm, name: &str, kind: PropKind) -> PropertyDecl {
    PropertyDecl::new(vm.space.names.intern(name), kind)
}

fn make(vm: &mut Vm, path: &str) -> ObjRef {
    let c = vm.space.classes.by_path(path).unwrap();
    vm.space.alloc(c, "Toy", None, Origin::Runtime).unwrap()
}

fn set(vm: &mut Vm, o: ObjRef, name: &str, v: Value) {
    let class = vm.space.heap.get(o).unwrap().class;
    let p = vm.space.prop(class, name).unwrap();
    vm.space.write(o, PropAddr::scalar(p), v).unwrap();
}

/// A world with globals and a definition (threshold 0.5), and a player pawn; answers (vm, globals, definition, pawn).
fn world() -> (Vm, ObjRef, ObjRef, ObjRef) {
    let mut vm = Vm::new(ObjectSpace::new(), DefStore::new_empty(), Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let object = vm.space.classes.define("Core.Object", None, vec![]).unwrap();
    let o = PropKind::Object { class: object };
    let actor = vm.space.classes.define("Engine.Actor", Some(object), vec![]).unwrap();
    let props = vec![
        decl(&mut vm, "bIsProtectionTimerActive", PropKind::Bool),
        decl(&mut vm, "MinimumHealthMaintainedByProtectionTimer", PropKind::Float),
    ];
    vm.space.classes.define("WillowGame.WillowPlayerPawn", Some(actor), props).unwrap();
    let mut props = Vec::new();
    for f in ["ProtectionTimerThreshold", "ProtectionTimerMaintainedMaxHealthPct", "ProtectionTimerDurationInSeconds"] {
        props.push(decl(&mut vm, f, PropKind::Float));
    }
    vm.space.classes.define("WillowGame.GlobalsDefinition", Some(object), props).unwrap();
    let props = vec![decl(&mut vm, "TheGlobalsDefinition", o)];
    vm.space.classes.define("WillowGame.WillowGlobals", Some(object), props).unwrap();
    let globals = make(&mut vm, "WillowGame.WillowGlobals");
    let definition = make(&mut vm, "WillowGame.GlobalsDefinition");
    set(&mut vm, definition, "ProtectionTimerThreshold", Value::Float(0.5));
    set(&mut vm, globals, "TheGlobalsDefinition", Value::Object(Some(definition)));
    let q = ow_world::query::install(&mut vm).unwrap();
    q.borrow_mut().set_globals(globals);
    let pawn = make(&mut vm, "WillowGame.WillowPlayerPawn");
    (vm, globals, definition, pawn)
}

#[test]
fn the_protection_timer_s_start_refuses_and_an_active_timer_keeps_the_floor() {
    let (mut vm, globals, _, pawn) = world();
    // Health 100 of 200: a 10 hit stays above half: nothing.
    assert_eq!(protection(&vm, pawn, 10.0, 150.0, 200.0).unwrap(), 10.0);
    // A hit that would take health below half with the timer off: the start's NotRead, nothing written.
    let before = vm.space.heap.committed_writes();
    match protection(&vm, pawn, 60.0, 150.0, 200.0) {
        Err(VmError::NotYet(n)) => assert_eq!((n.missing, n.what.as_ref()), (Missing::NotRead, TIMER_START)),
        other => panic!("{other:?}"),
    }
    assert_eq!(vm.space.heap.committed_writes(), before);
    // Active, with a floor of 20: health cannot go below it.
    set(&mut vm, pawn, "bIsProtectionTimerActive", Value::Bool(true));
    set(&mut vm, pawn, "MinimumHealthMaintainedByProtectionTimer", Value::Float(20.0));
    assert_eq!(protection(&vm, pawn, 60.0, 50.0, 200.0).unwrap(), 30.0);
    assert_eq!(protection(&vm, pawn, 10.0, 50.0, 200.0).unwrap(), 10.0);
    // Not a player pawn: unchanged.
    let other = make(&mut vm, "Engine.Actor");
    assert_eq!(protection(&vm, other, 60.0, 50.0, 200.0).unwrap(), 60.0);
    // No globals definition: NotRead.
    set(&mut vm, globals, "TheGlobalsDefinition", Value::Object(None));
    assert!(matches!(protection(&vm, pawn, 10.0, 150.0, 200.0), Err(VmError::NotYet(_))));
}

/// Stage 10's world (review r1 of #822): a pool manager with one shield pool in slot 0 (GUID 3, shield 100), a victim
/// whose `ShieldArmor` names it, and a damage type whose `ShieldDamageModifier` is `constant` × 1.
struct Shield {
    vm: Vm,
    victim: ObjRef,
    manager: ObjRef,
    pool: ObjRef,
    damage_type: ObjRef,
    reference: ow_object::ids::StructId,
    init: ow_object::ids::StructId,
}

fn shield_world(constant: f32) -> Shield {
    let mut vm = Vm::new(ObjectSpace::new(), DefStore::new_empty(), Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let object = vm.space.classes.define("Core.Object", None, vec![]).unwrap();
    let o = PropKind::Object { class: object };
    let byte = PropKind::Byte { enum_: None };
    let actor = vm.space.classes.define("Engine.Actor", Some(object), vec![]).unwrap();
    let props = vec![
        decl(&mut vm, "PoolManager", o.clone()),
        decl(&mut vm, "PoolIndexInManager", byte.clone()),
        decl(&mut vm, "PoolGUID", byte.clone()),
        decl(&mut vm, "Data", o.clone()),
    ];
    let reference = vm.space.classes.define_struct("Engine.Actor.ResourcePoolReference", None, props).unwrap();
    let mut slots = decl(&mut vm, "ResourcePools", o.clone());
    slots.array_dim = 16;
    vm.space.classes.define("Engine.ResourcePoolManager", Some(object), vec![slots]).unwrap();
    let mut props = vec![decl(&mut vm, "PoolGUID", byte), decl(&mut vm, "bIsAuthoritative", PropKind::Bool)];
    for f in ["CurrentValue", "MaxValue", "MinValue", "PoolIdleDelayStartTime", "RateRemainder"] {
        props.push(decl(&mut vm, f, PropKind::Float));
    }
    props.push(decl(&mut vm, "Definition", o.clone()));
    let pool_class = vm.space.classes.define("Engine.ResourcePool", Some(object), props).unwrap();
    vm.space.classes.define("Test.OddPool", Some(pool_class), vec![]).unwrap();
    let props = vec![decl(&mut vm, "Resource", o.clone())];
    vm.space.classes.define("Engine.ResourcePoolDefinition", Some(object), props).unwrap();
    let props = vec![
        decl(&mut vm, "ShieldArmor", PropKind::Struct(reference)),
        decl(&mut vm, "ShieldVar", PropKind::Int),
    ];
    vm.space.classes.define("WillowGame.WillowPawn", Some(actor), props).unwrap();
    let props = vec![
        decl(&mut vm, "BaseValueConstant", PropKind::Float),
        decl(&mut vm, "BaseValueAttribute", o.clone()),
        decl(&mut vm, "InitializationDefinition", o.clone()),
        decl(&mut vm, "BaseValueScaleConstant", PropKind::Float),
    ];
    let init = vm.space.classes.define_struct("GearboxFramework.AttributeInitializationData", None, props).unwrap();
    let props = vec![
        decl(&mut vm, "ShieldDamageModifier", PropKind::Struct(init)),
        decl(&mut vm, "CharacterDamageTypeModifierAttribute", o),
    ];
    vm.space.classes.define("Engine.DamageTypeDefinition", Some(object), props).unwrap();
    let (victim, manager, pool, damage_type) = (
        make(&mut vm, "WillowGame.WillowPawn"),
        make(&mut vm, "Engine.ResourcePoolManager"),
        make(&mut vm, "Engine.ResourcePool"),
        make(&mut vm, "Engine.DamageTypeDefinition"),
    );
    let mut x = Shield { vm, victim, manager, pool, damage_type, reference, init };
    x.slot(pool);
    set(&mut x.vm, pool, "PoolGUID", Value::Byte(3));
    set(&mut x.vm, pool, "CurrentValue", Value::Float(100.0));
    set(&mut x.vm, pool, "MaxValue", Value::Float(100.0));
    x.names(Some(manager), 3);
    x.factor(constant, None);
    x
}

impl Shield {
    fn slot(&mut self, pool: ObjRef) {
        let class = self.vm.space.heap.get(self.manager).unwrap().class;
        let p = self.vm.space.prop(class, "ResourcePools").unwrap();
        self.vm.space.write(self.manager, PropAddr::element(p, 0), Value::Object(Some(pool))).unwrap();
    }
    /// `ShieldArmor` naming slot 0 of `manager` with `guid`.
    fn names(&mut self, manager: Option<ObjRef>, guid: u8) {
        let r = ow_world::pools::PoolRef::new(manager, 0, guid, None);
        let v = ow_world::pools::ref_value(&self.vm.space, self.reference, r).unwrap();
        set(&mut self.vm, self.victim, "ShieldArmor", v);
    }
    fn factor(&mut self, constant: f32, attribute: Option<ObjRef>) {
        let v = Value::structure(
            self.init,
            vec![Value::Float(constant), Value::Object(attribute), Value::Object(None), Value::Float(1.0)],
        );
        set(&mut self.vm, self.damage_type, "ShieldDamageModifier", v);
    }
    fn plan(&mut self, damage: f32) -> Result<Option<ShieldPlan>, VmError> {
        let (victim, t) = (self.victim, self.damage_type);
        plan_shield(&mut self.vm, victim, false, Some(t), damage)
    }
    fn marks(&self) -> (u64, u64, u64) {
        (self.vm.space.heap.committed_writes(), self.vm.rng.draws(), self.vm.defs.load_transitions())
    }
}

fn not_read<T: std::fmt::Debug>(r: Result<T, VmError>) -> String {
    match r {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotRead);
            n.what.to_string()
        }
        other => panic!("{other:?}"),
    }
}

/// Review r1 of #822, item 1: the slot's pool must be resident before its `PoolGUID` is read; the factor is read as a
/// constant and an attribute in it refuses; nothing is written, drawn or loaded on any refusal.
#[test]
fn the_shield_plan_reads_resident_objects_and_a_constant_factor_only() {
    let mut x = shield_world(1.0);
    // A slot pool not built (a stand-in short of its slots): NotRead naming it.
    let class = x.vm.space.classes.by_path("Engine.ResourcePool").unwrap();
    let lazy = x.vm.space.alloc_stand_in(class, "Lazy", Origin::Default { class }).unwrap();
    x.slot(lazy);
    let before = x.marks();
    assert!(not_read(x.plan(10.0)).contains("an object the store has not loaded"));
    assert_eq!(x.marks(), before);
    let pool = x.pool;
    x.slot(pool);
    // A GUID that does not match: no pool, ShieldVar 0: the stage does not apply.
    let manager = x.manager;
    x.names(Some(manager), 4);
    assert!(x.plan(10.0).unwrap().is_none());
    x.names(Some(manager), 3);
    // An attribute in the factor: NotRead before anything is evaluated.
    let attribute = make(&mut x.vm, "Core.Object");
    x.factor(1.0, Some(attribute));
    let before = x.marks();
    assert_eq!(not_read(x.plan(10.0)), SHIELD_FACTOR);
    assert_eq!(x.marks(), before);
    // A constant factor of 0: nothing absorbed, the damage is not carried (the note's rule), and the commit writes
    // nothing (item 2).
    x.factor(0.0, None);
    let plan = x.plan(10.0).unwrap().unwrap();
    assert_eq!((plan.absorbed, plan.carry, plan.new_value), (0.0, 0.0, 100.0));
    let before = x.marks();
    commit_shield(&mut x.vm, &plan).unwrap();
    assert_eq!(x.marks(), before, "a zero-factor hit writes nothing");
    // A constant factor of 1: the shield absorbs, so the pool write is checked, then the tracker refuses.
    x.factor(1.0, None);
    assert_eq!(not_read(x.plan(10.0)), TRACKER);
}

/// Review r1 of #822, item 2: with anything absorbed, the pool write's needs are checked in the plan, before the
/// callbacks: an unknown pool class's hook and a resource definition not built refuse; nothing is written.
#[test]
fn the_pool_write_is_checked_before_anything_is_written() {
    let mut x = shield_world(1.0);
    let pool = x.pool;
    set(&mut x.vm, pool, "bIsAuthoritative", Value::Bool(true));
    let class = x.vm.space.classes.by_path("Engine.ResourcePoolDefinition").unwrap();
    let lazy = x.vm.space.alloc_stand_in(class, "Lazy", Origin::Default { class }).unwrap();
    set(&mut x.vm, pool, "Definition", Value::Object(Some(lazy)));
    let before = x.marks();
    assert!(not_read(x.plan(10.0)).contains("an object the store has not loaded"));
    assert_eq!(x.marks(), before);
    set(&mut x.vm, pool, "Definition", Value::Object(None));
    assert_eq!(not_read(x.plan(10.0)), TRACKER, "a known pool class, no definition: the checks pass");
    // A pool of a class the hook rule does not know: its hook's NotRead.
    let odd = make(&mut x.vm, "Test.OddPool");
    for (f, v) in [("PoolGUID", Value::Byte(3)), ("CurrentValue", Value::Float(100.0)), ("bIsAuthoritative", Value::Bool(true))] {
        set(&mut x.vm, odd, f, v);
    }
    x.slot(odd);
    let before = x.marks();
    assert!(not_read(x.plan(10.0)).contains("hook of pool class OddPool"));
    assert_eq!(x.marks(), before);
    // Review r2 of #822, item 3: non-finite pool slots (`MaxValue`, `PoolIdleDelayStartTime`) refuse in preflight.
    x.slot(pool);
    set(&mut x.vm, pool, "MaxValue", Value::Float(f32::INFINITY));
    let before = x.marks();
    assert!(matches!(x.plan(10.0), Err(VmError::Script { .. })), "infinite MaxValue");
    assert_eq!(x.marks(), before);
    set(&mut x.vm, pool, "MaxValue", Value::Float(100.0));
    set(&mut x.vm, pool, "PoolIdleDelayStartTime", Value::Float(f32::NAN));
    let before = x.marks();
    assert!(matches!(x.plan(10.0), Err(VmError::Script { .. })), "NaN PoolIdleDelayStartTime");
    assert_eq!(x.marks(), before);
}

/// Review r1 of #822, item 4: a reference that names no pool falls back to `ShieldVar`: above 0 is NotRead, 0 is
/// nothing; declared as anything but an int is a data error.
#[test]
fn a_shield_held_in_shield_var_refuses() {
    let mut x = shield_world(1.0);
    x.names(None, 255);
    assert!(x.plan(10.0).unwrap().is_none());
    let victim = x.victim;
    set(&mut x.vm, victim, "ShieldVar", Value::Int(5));
    let before = x.marks();
    assert_eq!(not_read(x.plan(10.0)), SHIELD_VAR);
    assert_eq!(x.marks(), before);
    // Review r2 of #822, item 5: out-of-range index on a cold manager reaches the `ShieldVar` fallback instead of
    // failing manager residency.
    let mgr_cls = x.vm.space.classes.by_path("Engine.ResourcePoolManager").unwrap();
    let cold_mgr = x.vm.space.alloc_stand_in(mgr_cls, "ColdMgr", Origin::Default { class: mgr_cls }).unwrap();
    let bad_idx_ref = ow_world::pools::PoolRef::new(Some(cold_mgr), ow_world::pools::POOL_SLOTS, 3, None);
    let bad_idx_val = ow_world::pools::ref_value(&x.vm.space, x.reference, bad_idx_ref).unwrap();
    set(&mut x.vm, victim, "ShieldArmor", bad_idx_val);
    set(&mut x.vm, victim, "ShieldVar", Value::Int(0));
    assert!(x.plan(10.0).unwrap().is_none(), "out-of-range index on cold manager with ShieldVar 0 -> None");
    set(&mut x.vm, victim, "ShieldVar", Value::Int(5));
    assert_eq!(not_read(x.plan(10.0)), SHIELD_VAR, "out-of-range index on cold manager with ShieldVar > 0 -> SHIELD_VAR");
    let actor = x.vm.space.classes.by_path("Engine.Actor").unwrap();
    let props = vec![
        decl(&mut x.vm, "ShieldArmor", PropKind::Struct(x.reference)),
        decl(&mut x.vm, "ShieldVar", PropKind::Float),
    ];
    x.vm.space.classes.define("Test.FloatShieldPawn", Some(actor), props).unwrap();
    x.victim = make(&mut x.vm, "Test.FloatShieldPawn");
    x.names(None, 255);
    assert!(matches!(x.plan(10.0), Err(VmError::Script { .. })));
}

/// Review r1 of #822, item 5: a NaN or infinite input or product is a data error, not a comparison.
#[test]
fn a_non_finite_number_in_the_shield_plan_is_a_data_error() {
    let mut x = shield_world(1.0);
    assert!(matches!(x.plan(f32::NAN), Err(VmError::Script { .. })), "a NaN damage");
    x.factor(f32::INFINITY, None);
    assert!(matches!(x.plan(10.0), Err(VmError::Script { .. })), "an infinite factor");
    x.factor(f32::MAX, None);
    assert!(matches!(x.plan(10.0), Err(VmError::Script { .. })), "an overflowing effective damage");
    x.factor(1.0, None);
    let pool = x.pool;
    set(&mut x.vm, pool, "CurrentValue", Value::Float(f32::NAN));
    let before = x.marks();
    assert!(matches!(x.plan(10.0), Err(VmError::Script { .. })), "a NaN shield");
    assert_eq!(x.marks(), before);
}

#[test]
fn a_mistyped_protection_field_is_a_data_error() {
    let (mut vm, globals, _, pawn) = world();
    let object = vm.space.classes.by_path("Core.Object").unwrap();
    let props = vec![decl(&mut vm, "ProtectionTimerThreshold", PropKind::Int)];
    vm.space.classes.define("Test.BadDefinition", Some(object), props).unwrap();
    let bad = make(&mut vm, "Test.BadDefinition");
    set(&mut vm, globals, "TheGlobalsDefinition", Value::Object(Some(bad)));
    assert!(matches!(protection(&vm, pawn, 10.0, 150.0, 200.0), Err(VmError::Script { .. })));
    // Non-finite damage or threshold in stage 15: a data error (review r1 of #822, item 5).
    let (mut vm, _, def, pawn) = world();
    assert!(matches!(protection(&vm, pawn, f32::NAN, 150.0, 200.0), Err(VmError::Script { .. })));
    set(&mut vm, def, "ProtectionTimerThreshold", Value::Float(f32::INFINITY));
    assert!(matches!(protection(&vm, pawn, 10.0, 150.0, 200.0), Err(VmError::Script { .. })));
}
