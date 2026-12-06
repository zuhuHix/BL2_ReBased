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

fn get(vm: &Vm, o: ObjRef, name: &str) -> Value {
    let class = vm.space.heap.get(o).unwrap().class;
    let p = vm.space.prop(class, name).unwrap();
    vm.space.read(o, PropAddr::scalar(p)).unwrap().clone()
}

/// A world with globals and a definition (threshold 0.5, pct 0.1, duration 2.0), a `Timers` service, and a player pawn;
/// answers (vm, globals, definition, pawn).
fn world() -> (Vm, ObjRef, ObjRef, ObjRef) {
    let mut vm = Vm::new(ObjectSpace::new(), DefStore::new_empty(), Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let object = vm.space.classes.define("Core.Object", None, vec![]).unwrap();
    let o = PropKind::Object { class: object };
    let actor_props = vec![decl(&mut vm, "bStatic", PropKind::Bool)];
    let actor = vm.space.classes.define("Engine.Actor", Some(object), actor_props).unwrap();
    let wpawn = vm.space.classes.define("WillowGame.WillowPawn", Some(actor), vec![]).unwrap();
    let iprot = vm.space.classes.define("WillowGame.IProtectionTimer", Some(wpawn), vec![]).unwrap();
    let props = vec![
        decl(&mut vm, "bIsProtectionTimerActive", PropKind::Bool),
        decl(&mut vm, "MinimumHealthMaintainedByProtectionTimer", PropKind::Float),
    ];
    vm.space.classes.define("WillowGame.WillowPlayerPawn", Some(iprot), props).unwrap();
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
    set(&mut vm, definition, "ProtectionTimerMaintainedMaxHealthPct", Value::Float(0.1));
    set(&mut vm, definition, "ProtectionTimerDurationInSeconds", Value::Float(2.0));
    set(&mut vm, globals, "TheGlobalsDefinition", Value::Object(Some(definition)));
    let q = ow_world::query::install(&mut vm).unwrap();
    q.borrow_mut().set_globals(globals);
    let _ = vm.add_service(ow_world::timers::Timers::new()).unwrap();
    let pawn = make(&mut vm, "WillowGame.WillowPlayerPawn");
    (vm, globals, definition, pawn)
}

#[test]
fn the_protection_timer_s_start_arms_and_an_active_timer_keeps_the_floor() {
    let (mut vm, globals, definition, pawn) = world();
    // Health 150 of 200: a 10 hit stays above half (100): nothing written or drawn.
    let before = (vm.space.heap.committed_writes(), vm.rng.draws());
    assert_eq!(protection(&mut vm, pawn, 10.0, 150.0, 200.0).unwrap(), 10.0);
    assert_eq!((vm.space.heap.committed_writes(), vm.rng.draws()), before);

    // Non-finite duration with timer off and hit below threshold: refuses with VmError::Script without writing or drawing.
    set(&mut vm, definition, "ProtectionTimerDurationInSeconds", Value::Float(f32::NAN));
    let before = (vm.space.heap.committed_writes(), vm.rng.draws());
    assert!(matches!(protection(&mut vm, pawn, 60.0, 150.0, 200.0), Err(VmError::Script { .. })));
    assert_eq!((vm.space.heap.committed_writes(), vm.rng.draws()), before);

    // Zero duration (0.0) arms unmodified (gaps section 1.2, UNVERIFIED in game), then reset for positive-duration test.
    let pawn_zero = make(&mut vm, "WillowGame.WillowPlayerPawn");
    set(&mut vm, definition, "ProtectionTimerDurationInSeconds", Value::Float(0.0));
    let _ = protection(&mut vm, pawn_zero, 60.0, 150.0, 200.0).unwrap();
    assert_eq!(get(&vm, pawn_zero, "bIsProtectionTimerActive"), Value::Bool(true));
    let cb0 = vm.space.names.intern(crate::protection_timer::TIMER_CALLBACK);
    assert_eq!(ow_world::timers::timers_of(&vm).unwrap().borrow().rate(pawn_zero, cb0, pawn_zero), 0.0);

    // Positive duration (2.0), pct 0.1, max 200 -> floor in [1, 20]:
    // Hit 148 from 150 (remaining 2 < threshold 100) arms timer, draws CrtStream::StatusEffect, and clamps to floor.
    set(&mut vm, definition, "ProtectionTimerDurationInSeconds", Value::Float(2.0));
    let mut peek = vm.rng.crt(crate::protection_timer::PROTECTION_STREAM).clone();
    let expected_floor = 1.0 + ow_core::rand::frand_f32(&mut peek) * (20.0 - 1.0);
    let expected_clamped = if 150.0 - 148.0 < expected_floor { 150.0 - expected_floor } else { 148.0 };
    let draws_before = vm.rng.draws();
    let out = protection(&mut vm, pawn, 148.0, 150.0, 200.0).unwrap();
    assert_eq!(out, expected_clamped);
    assert_eq!(vm.rng.draws(), draws_before + 1);
    assert_eq!(get(&vm, pawn, "bIsProtectionTimerActive"), Value::Bool(true));
    assert_eq!(get(&vm, pawn, "MinimumHealthMaintainedByProtectionTimer"), Value::Float(expected_floor));
    let cb = vm.space.names.intern(crate::protection_timer::TIMER_CALLBACK);
    let timers = ow_world::timers::timers_of(&vm).unwrap();
    assert_eq!(timers.borrow().rate(pawn, cb, pawn), 2.0);
    assert!(timers.borrow().is_active(pawn, cb, pawn));

    // A triggering hit whose remaining health stays above the drawn floor arms the timer without reducing damage.
    let pawn2 = make(&mut vm, "WillowGame.WillowPlayerPawn");
    let expected_floor2 = 1.0 + ow_core::rand::frand_f32(&mut peek) * (20.0 - 1.0);
    let out2 = protection(&mut vm, pawn2, 60.0, 150.0, 200.0).unwrap();
    assert_eq!(out2, 60.0);
    assert_eq!(get(&vm, pawn2, "bIsProtectionTimerActive"), Value::Bool(true));
    assert_eq!(get(&vm, pawn2, "MinimumHealthMaintainedByProtectionTimer"), Value::Float(expected_floor2));

    // Active, with a floor of 20: health cannot go below it; no RNG draw.
    set(&mut vm, pawn, "bIsProtectionTimerActive", Value::Bool(true));
    set(&mut vm, pawn, "MinimumHealthMaintainedByProtectionTimer", Value::Float(20.0));
    let draws_before = vm.rng.draws();
    assert_eq!(protection(&mut vm, pawn, 60.0, 50.0, 200.0).unwrap(), 30.0);
    assert_eq!(protection(&mut vm, pawn, 10.0, 50.0, 200.0).unwrap(), 10.0);
    assert_eq!(vm.rng.draws(), draws_before);

    // Static player pawn arms without needing a timer slot (bStatic skips SetTimer).
    let static_pawn = make(&mut vm, "WillowGame.WillowPlayerPawn");
    set(&mut vm, static_pawn, "bStatic", Value::Bool(true));
    let _ = protection(&mut vm, static_pawn, 148.0, 150.0, 200.0).unwrap();
    assert_eq!(get(&vm, static_pawn, "bIsProtectionTimerActive"), Value::Bool(true));
    assert!(!timers.borrow().is_active(static_pawn, cb, static_pawn));

    // Not a WillowPawn / no IProtectionTimer: unchanged.
    let other = make(&mut vm, "Engine.Actor");
    assert_eq!(protection(&mut vm, other, 60.0, 50.0, 200.0).unwrap(), 60.0);
    // Review r2 of #837 (finding 3): an already-active timer clamps without reading GlobalsDefinition!
    set(&mut vm, globals, "TheGlobalsDefinition", Value::Object(None));
    assert_eq!(protection(&mut vm, pawn, 60.0, 50.0, 200.0).unwrap(), 30.0);
    // With timer inactive and no globals definition: NotRead.
    set(&mut vm, pawn, "bIsProtectionTimerActive", Value::Bool(false));
    assert!(matches!(protection(&mut vm, pawn, 10.0, 150.0, 200.0), Err(VmError::NotYet(_))));
}

/// End-to-end `AdjustDamage` stage 15: AI hit on a `WillowPlayerPawn` arms `EnableProtectionTimer`, clamps damage,
/// records `ProtectionTimerReduction` and `FinalDamage`, keeps the floor on a second hit, and expires via
/// `ow_world::timers::update_pass`. Also verifies preflight atomicity before RNG draw and Reference unchanged.
#[test]
fn adjust_damage_stage15_arms_protection_timer_clamps_and_expires() {
    fn setup(parity: ParityMode) -> (Vm, ow_object::ids::FuncId, ObjRef, ObjRef, ObjRef, ObjRef, ow_object::ids::ClassId) {
        let mut vm = Vm::new(ObjectSpace::new(), DefStore::new_empty(), Rc::new(AttributeSystem::new_empty()), parity);
        vm.add_service(crate::hit::CombatState::default()).unwrap();
        let obj = vm.space.classes.define("Core.Object", None, vec![]).unwrap();
        let o = PropKind::Object { class: obj };
        let byte = PropKind::Byte { enum_: None };
        let actor_props = vec![decl(&mut vm, "bStatic", PropKind::Bool)];
        let actor = vm.space.classes.define("Engine.Actor", Some(obj), actor_props).unwrap();
        let ctrl_props = vec![decl(&mut vm, "bIsPlayer", PropKind::Bool), decl(&mut vm, "Pawn", o.clone())];
        let ctrl = vm.space.classes.define("Engine.Controller", Some(actor), ctrl_props).unwrap();
        let pctrl_props = vec![decl(&mut vm, "ReceivedAmplifyDamageModifier", PropKind::Float)];
        let pctrl = vm.space.classes.define("Engine.PlayerController", Some(ctrl), pctrl_props).unwrap();
        let ai_cls = vm.space.classes.define("Engine.AIController", Some(ctrl), vec![]).unwrap();
        let pawn_props = vec![
            decl(&mut vm, "Controller", o.clone()),
            decl(&mut vm, "HealthVar", PropKind::Float),
            decl(&mut vm, "HealthMaxVar", PropKind::Float),
        ];
        let pawn_cls = vm.space.classes.define("Engine.Pawn", Some(actor), pawn_props).unwrap();
        vm.space.classes.define("Engine.Vehicle", Some(pawn_cls), vec![]).unwrap();
        let reg_props = vec![
            decl(&mut vm, "bTrackDamage", PropKind::Bool),
            decl(&mut vm, "DefaultDamageSurfaceType", byte.clone()),
        ];
        let reg_cls = vm.space.classes.define("WillowGame.BodyHitRegionDefinition", Some(obj), reg_props).unwrap();
        let body_props = vec![decl(&mut vm, "DefaultHitRegion", o.clone())];
        let body_cls = vm.space.classes.define("WillowGame.BodyClassDefinition", Some(obj), body_props).unwrap();
        let ref_props = vec![
            decl(&mut vm, "PoolManager", o.clone()),
            decl(&mut vm, "PoolIndexInManager", byte.clone()),
            decl(&mut vm, "PoolGUID", byte.clone()),
            decl(&mut vm, "Data", o.clone()),
        ];
        let ref_ty = vm.space.classes.define_struct("Engine.Actor.ResourcePoolReference", None, ref_props).unwrap();
        let wpawn_props = vec![
            decl(&mut vm, "BodyClass", o.clone()),
            decl(&mut vm, "ShieldArmor", PropKind::Struct(ref_ty)),
            decl(&mut vm, "ShieldVar", PropKind::Int),
            decl(&mut vm, "IntrinsicArmor", PropKind::Float),
            decl(&mut vm, "PlayerAvertDeathChance", PropKind::Float),
        ];
        let wpawn = vm.space.classes.define("WillowGame.WillowPawn", Some(pawn_cls), wpawn_props).unwrap();
        let iprot = vm.space.classes.define("WillowGame.IProtectionTimer", Some(wpawn), vec![]).unwrap();
        let wplayer_props = vec![
            decl(&mut vm, "bIsProtectionTimerActive", PropKind::Bool),
            decl(&mut vm, "MinimumHealthMaintainedByProtectionTimer", PropKind::Float),
        ];
        let wplayer = vm.space.classes.define("WillowGame.WillowPlayerPawn", Some(iprot), wplayer_props).unwrap();
        let init_props = vec![
            decl(&mut vm, "BaseValueConstant", PropKind::Float),
            decl(&mut vm, "BaseValueAttribute", o.clone()),
            decl(&mut vm, "InitializationDefinition", o.clone()),
            decl(&mut vm, "BaseValueScaleConstant", PropKind::Float),
        ];
        let init_ty = vm.space.classes.define_struct("GearboxFramework.AttributeInitializationData", None, init_props).unwrap();
        let gdef_props = vec![
            decl(&mut vm, "ProtectionTimerThreshold", PropKind::Float),
            decl(&mut vm, "ProtectionTimerMaintainedMaxHealthPct", PropKind::Float),
            decl(&mut vm, "ProtectionTimerDurationInSeconds", PropKind::Float),
            decl(&mut vm, "GlobalAIDamageScale", PropKind::Struct(init_ty)),
        ];
        let gdef_cls = vm.space.classes.define("WillowGame.GlobalsDefinition", Some(obj), gdef_props).unwrap();
        let ghold_props = vec![decl(&mut vm, "TheGlobalsDefinition", o.clone())];
        let ghold_cls = vm.space.classes.define("WillowGame.WillowGlobals", Some(obj), ghold_props).unwrap();
        let dt_props = vec![
            decl(&mut vm, "FleshDamageModifier", PropKind::Struct(init_ty)),
            decl(&mut vm, "CharacterDamageTypeModifierAttribute", o.clone()),
        ];
        let dt_cls = vm.space.classes.define("Engine.DamageTypeDefinition", Some(obj), dt_props).unwrap();
        let mut sum_props = Vec::new();
        for list in ["DamageTakenSkillEventsTriggered", "DamageDealtSkillEventsTriggered"] {
            let mut d = decl(&mut vm, list, byte.clone());
            d.array_dim = 8;
            sum_props.push(d);
        }
        for f in [
            "InitialDamage",
            "PreviousHealth",
            "ShieldReduction",
            "DamageDealtToShields",
            "HitRegionCapReduction",
            "ProtectionTimerReduction",
            "FinalDamage",
        ] {
            sum_props.push(decl(&mut vm, f, PropKind::Float));
        }
        let sum_ty = vm.space.classes.define_struct("WillowGame.DamageEventSummary", None, sum_props).unwrap();
        let pipe_props = vec![
            decl(&mut vm, "DamageTypeDef", o.clone()),
            decl(&mut vm, "ImpactDefinition", o.clone()),
            decl(&mut vm, "DamageSummary", PropKind::Struct(sum_ty)),
        ];
        let pipe_cls = vm.space.classes.define("WillowGame.WillowDamagePipeline", Some(obj), pipe_props).unwrap();

        let gh_decl = ow_vm::api::FunctionDecl::native(ow_core::ObjectPath::parse("Engine.Pawn.GetHealth").unwrap(), "Pawn.GetHealth()")
            .with_owner(pawn_cls)
            .with_result(decl(&mut vm, "ReturnValue", PropKind::Float));
        let gh = vm.declare_function(gh_decl).unwrap();
        vm.declare_method(pawn_cls, "GetHealth", None, gh).unwrap();
        vm.register_native_for(
            gh,
            Rc::new(|c| {
                let me = c.this.unwrap();
                let class = c.vm.space.heap.get(me)?.class;
                let p = c.vm.space.prop(class, "HealthVar").unwrap();
                Ok(c.vm.space.read(me, PropAddr::scalar(p))?.clone())
            }),
        )
        .unwrap();
        let gmh_decl = ow_vm::api::FunctionDecl::native(ow_core::ObjectPath::parse("Engine.Pawn.GetMaxHealth").unwrap(), "Pawn.GetMaxHealth()")
            .with_owner(pawn_cls)
            .with_result(decl(&mut vm, "ReturnValue", PropKind::Float));
        let gmh = vm.declare_function(gmh_decl).unwrap();
        vm.declare_method(pawn_cls, "GetMaxHealth", None, gmh).unwrap();
        vm.register_native_for(
            gmh,
            Rc::new(|c| {
                let me = c.this.unwrap();
                let class = c.vm.space.heap.get(me)?.class;
                let p = c.vm.space.prop(class, "HealthMaxVar").unwrap();
                Ok(c.vm.space.read(me, PropAddr::scalar(p))?.clone())
            }),
        )
        .unwrap();
        let elapsed_decl = ow_vm::api::FunctionDecl::native(
            ow_core::ObjectPath::parse("WillowGame.WillowPlayerPawn.ProtectionTimerElapsed").unwrap(),
            "WillowPlayerPawn.ProtectionTimerElapsed()",
        )
        .with_owner(wplayer);
        let elapsed = vm.declare_function(elapsed_decl).unwrap();
        vm.declare_method(wplayer, "ProtectionTimerElapsed", None, elapsed).unwrap();
        vm.register_native_for(
            elapsed,
            Rc::new(|c| {
                crate::protection_timer::protection_timer_elapsed(c.vm, c.this.unwrap())?;
                Ok(Value::None)
            }),
        )
        .unwrap();
        let adj_params = vec![
            decl(&mut vm, "IncomingDamage", PropKind::Float),
            decl(&mut vm, "DamageSeverityPercent", PropKind::Float),
            decl(&mut vm, "DamagedActor", o.clone()),
            decl(&mut vm, "DamageInstigator", o.clone()),
            decl(&mut vm, "HitLocation", PropKind::Float),
            decl(&mut vm, "DamageSource", PropKind::Class { meta: obj }),
            decl(&mut vm, "HitMomentum", PropKind::Float),
            decl(&mut vm, "HitInfo", PropKind::Float),
        ];
        let adj_decl = ow_vm::api::FunctionDecl::native(
            ow_core::ObjectPath::parse("WillowGame.WillowDamagePipeline.AdjustDamage").unwrap(),
            "WillowDamagePipeline.AdjustDamage(float,float,object,object,float,class,float,float)",
        )
        .with_owner(pipe_cls)
        .with_params(adj_params)
        .with_result(decl(&mut vm, "ReturnValue", PropKind::Struct(sum_ty)));
        let adj = vm.declare_function(adj_decl).unwrap();
        vm.register_native_for(adj, Rc::new(crate::damage::adjust_damage)).unwrap();

        let gdef = vm.space.alloc(gdef_cls, "GDef", None, Origin::Runtime).unwrap();
        set(&mut vm, gdef, "ProtectionTimerThreshold", Value::Float(0.5));
        set(&mut vm, gdef, "ProtectionTimerMaintainedMaxHealthPct", Value::Float(0.2));
        set(&mut vm, gdef, "ProtectionTimerDurationInSeconds", Value::Float(2.0));
        let one_init = Value::structure(init_ty, vec![Value::Float(1.0), Value::Object(None), Value::Object(None), Value::Float(1.0)]);
        set(&mut vm, gdef, "GlobalAIDamageScale", one_init.clone());
        let ghold = vm.space.alloc(ghold_cls, "GHold", None, Origin::Runtime).unwrap();
        set(&mut vm, ghold, "TheGlobalsDefinition", Value::Object(Some(gdef)));
        ow_world::query::install(&mut vm).unwrap().borrow_mut().set_globals(ghold);
        let _ = crate::hit::with_state(&vm, |s| s.globals = Some(gdef));
        let _ = vm.add_service(ow_world::timers::Timers::new()).unwrap();

        let player = vm.space.alloc(wplayer, "Player", None, Origin::Runtime).unwrap();
        let pc = vm.space.alloc(pctrl, "PC", None, Origin::Runtime).unwrap();
        set(&mut vm, pc, "bIsPlayer", Value::Bool(true));
        set(&mut vm, pc, "ReceivedAmplifyDamageModifier", Value::Float(1.0));
        set(&mut vm, player, "Controller", Value::Object(Some(pc)));
        set(&mut vm, player, "HealthVar", Value::Float(60.0));
        set(&mut vm, player, "HealthMaxVar", Value::Float(100.0));
        let reg = vm.space.alloc(reg_cls, "Region", None, Origin::Runtime).unwrap();
        set(&mut vm, reg, "DefaultDamageSurfaceType", Value::Byte(1));
        let body = vm.space.alloc(body_cls, "Body", None, Origin::Runtime).unwrap();
        set(&mut vm, body, "DefaultHitRegion", Value::Object(Some(reg)));
        set(&mut vm, player, "BodyClass", Value::Object(Some(body)));
        let dt = vm.space.alloc(dt_cls, "DT", None, Origin::Runtime).unwrap();
        set(&mut vm, dt, "FleshDamageModifier", one_init);
        let pipe = vm.space.alloc(pipe_cls, "Pipe", None, Origin::Runtime).unwrap();
        set(&mut vm, pipe, "DamageTypeDef", Value::Object(Some(dt)));
        let ai = vm.space.alloc(ai_cls, "AI", None, Origin::Runtime).unwrap();
        (vm, adj, pipe, player, ai, dt, obj)
    }

    let (mut vm, adj, pipe, player, ai, dt, obj) = setup(ParityMode::Off);
    // Review r1 of #837, item 2: missing `FinalDamage` and fixed-array `FinalDamage[2]` fail `check_stage_fields`
    // (`VmError::Script`) BEFORE `reset_summary`, stage 15 arming, or any RNG draw!
    let byte = PropKind::Byte { enum_: None };
    let o = PropKind::Object { class: obj };
    for (suffix, fd_mode) in [("MissingFd", 0u8), ("ArrayFd", 1), ("IntFd", 2)] {
        let mut bad_props = Vec::new();
        for list in ["DamageTakenSkillEventsTriggered", "DamageDealtSkillEventsTriggered"] {
            let mut d = decl(&mut vm, list, byte.clone());
            d.array_dim = 8;
            bad_props.push(d);
        }
        for f in ["ShieldReduction", "DamageDealtToShields", "HitRegionCapReduction", "ProtectionTimerReduction"] {
            bad_props.push(decl(&mut vm, f, PropKind::Float));
        }
        match fd_mode {
            0 => {}
            1 => {
                let mut d = decl(&mut vm, "FinalDamage", PropKind::Float);
                d.array_dim = 2;
                bad_props.push(d);
            }
            _ => bad_props.push(decl(&mut vm, "FinalDamage", PropKind::Int)),
        }
        let bad_ty = vm.space.classes.define_struct(&format!("WillowGame.{suffix}.DamageEventSummary"), None, bad_props).unwrap();
        let bad_pipe_props = vec![
            decl(&mut vm, "DamageTypeDef", o.clone()),
            decl(&mut vm, "ImpactDefinition", o.clone()),
            decl(&mut vm, "DamageSummary", PropKind::Struct(bad_ty)),
        ];
        let bad_pipe_cls = vm.space.classes.define(&format!("WillowGame.{suffix}Pipeline"), Some(obj), bad_pipe_props).unwrap();
        let bad_pipe = vm.space.alloc(bad_pipe_cls, suffix, None, Origin::Runtime).unwrap();
        set(&mut vm, bad_pipe, "DamageTypeDef", Value::Object(Some(dt)));
        let before = (vm.space.heap.committed_writes(), vm.rng.draws());
        let err = vm
            .call(
                adj,
                Some(bad_pipe),
                vec![
                    Value::Float(55.0),
                    Value::Float(0.0),
                    Value::Object(Some(player)),
                    Value::Object(Some(ai)),
                    Value::Float(0.0),
                    Value::Class(None),
                    Value::Float(0.0),
                    Value::Float(0.0),
                ],
            )
            .unwrap_err();
        assert!(matches!(err, VmError::Script { ref message, .. } if message.contains("FinalDamage")), "{suffix}: {err:?}");
        assert_eq!((vm.space.heap.committed_writes(), vm.rng.draws()), before, "{suffix} wrote or drew");
        assert_eq!(get(&vm, player, "bIsProtectionTimerActive"), Value::Bool(false));
    }
    let draws_before = vm.rng.draws();
    let cb = vm.space.names.intern(crate::protection_timer::TIMER_CALLBACK);
    assert!(!ow_world::timers::timers_of(&vm).unwrap().borrow().is_active(player, cb, player));

    // Entry guards (review r1 of #837): bIsPlayer == true and AI driving an Engine.Vehicle both bypass stage 15!
    let veh = make(&mut vm, "Engine.Vehicle");
    set(&mut vm, ai, "Pawn", Value::Object(Some(veh)));
    let out_veh = vm
        .call(
            adj,
            Some(pipe),
            vec![
                Value::Float(55.0),
                Value::Float(0.0),
                Value::Object(Some(player)),
                Value::Object(Some(ai)),
                Value::Float(0.0),
                Value::Class(None),
                Value::Float(0.0),
                Value::Float(0.0),
            ],
        )
        .unwrap();
    assert_eq!(vm.rng.draws(), draws_before, "vehicle AI bypasses stage 15");
    assert_eq!(get(&vm, player, "bIsProtectionTimerActive"), Value::Bool(false));
    let sv = out_veh.ret.as_struct().unwrap();
    let layout = vm.space.classes.struct_layout(sv.ty).unwrap();
    let red_idx = layout.field(vm.space.names.find("ProtectionTimerReduction").unwrap()).unwrap().0 as usize;
    let fd_idx = layout.field(vm.space.names.find("FinalDamage").unwrap()).unwrap().0 as usize;
    assert_eq!(sv.fields[red_idx], Value::Float(0.0));
    assert_eq!(sv.fields[fd_idx], Value::Float(55.0));
    set(&mut vm, ai, "Pawn", Value::Object(None));

    // Player instigator (bIsPlayer == true) bypasses stage 15.
    let p_inst = make(&mut vm, "Engine.Controller");
    set(&mut vm, p_inst, "bIsPlayer", Value::Bool(true));
    let out_pl = vm
        .call(
            adj,
            Some(pipe),
            vec![
                Value::Float(55.0),
                Value::Float(0.0),
                Value::Object(Some(player)),
                Value::Object(Some(p_inst)),
                Value::Float(0.0),
                Value::Class(None),
                Value::Float(0.0),
                Value::Float(0.0),
            ],
        )
        .unwrap();
    assert_eq!(vm.rng.draws(), draws_before, "player instigator bypasses stage 15");
    assert_eq!(get(&vm, player, "bIsProtectionTimerActive"), Value::Bool(false));
    assert_eq!(out_pl.ret.as_struct().unwrap().fields[fd_idx], Value::Float(55.0));

    // Now the valid pipeline: hit 59 from health 60 / max 100 (cutoff 50 > 1, pre-hit 60 >= 50, post-hit 1 < 50;
    // pct 0.2 -> floor in [1, 20]).
    let mut peek = vm.rng.crt(crate::protection_timer::PROTECTION_STREAM).clone();
    let expected_floor = 1.0 + ow_core::rand::frand_f32(&mut peek) * (20.0 - 1.0);
    let expected_clamped = 59.0f32.min(60.0 - expected_floor).max(0.0);
    let expected_reduction = 59.0 - expected_clamped;
    let out = vm
        .call(
            adj,
            Some(pipe),
            vec![
                Value::Float(59.0),
                Value::Float(0.0),
                Value::Object(Some(player)),
                Value::Object(Some(ai)),
                Value::Float(0.0),
                Value::Class(None),
                Value::Float(0.0),
                Value::Float(0.0),
            ],
        )
        .unwrap();
    assert_eq!(vm.rng.draws(), draws_before + 1);
    assert_eq!(get(&vm, player, "bIsProtectionTimerActive"), Value::Bool(true));
    assert_eq!(get(&vm, player, "MinimumHealthMaintainedByProtectionTimer"), Value::Float(expected_floor));
    assert!(ow_world::timers::timers_of(&vm).unwrap().borrow().is_active(player, cb, player));
    let s = out.ret.as_struct().expect("expected DamageEventSummary struct");
    assert_eq!(s.fields[red_idx], Value::Float(expected_reduction));
    assert_eq!(s.fields[fd_idx], Value::Float(expected_clamped));

    // Second hit while active clamps to the exact same floor with no RNG draw; hit at health <= floor clamps to 0.0.
    set(&mut vm, player, "HealthVar", Value::Float(expected_floor + 5.0));
    let draws_after_first = vm.rng.draws();
    let out2 = vm
        .call(
            adj,
            Some(pipe),
            vec![
                Value::Float(25.0),
                Value::Float(0.0),
                Value::Object(Some(player)),
                Value::Object(Some(ai)),
                Value::Float(0.0),
                Value::Class(None),
                Value::Float(0.0),
                Value::Float(0.0),
            ],
        )
        .unwrap();
    assert_eq!(vm.rng.draws(), draws_after_first);
    let s2 = out2.ret.as_struct().unwrap();
    assert_eq!(s2.fields[fd_idx], Value::Float(5.0));
    assert_eq!(s2.fields[red_idx], Value::Float(20.0));
    set(&mut vm, player, "HealthVar", Value::Float(expected_floor));
    let out_zero = vm
        .call(
            adj,
            Some(pipe),
            vec![
                Value::Float(25.0),
                Value::Float(0.0),
                Value::Object(Some(player)),
                Value::Object(Some(ai)),
                Value::Float(0.0),
                Value::Class(None),
                Value::Float(0.0),
                Value::Float(0.0),
            ],
        )
        .unwrap();
    assert_eq!(out_zero.ret.as_struct().unwrap().fields[fd_idx], Value::Float(0.0));
    assert_eq!(out_zero.ret.as_struct().unwrap().fields[red_idx], Value::Float(25.0));

    // Advancing timers past 2.0 s fires ProtectionTimerElapsed, clearing bIsProtectionTimerActive while keeping floor.
    ow_world::timers::update_pass(&mut vm, player, 2.0).unwrap();
    assert_eq!(get(&vm, player, "bIsProtectionTimerActive"), Value::Bool(true));
    ow_world::timers::update_pass(&mut vm, player, 0.1).unwrap();
    assert_eq!(get(&vm, player, "bIsProtectionTimerActive"), Value::Bool(false));
    assert_eq!(get(&vm, player, "MinimumHealthMaintainedByProtectionTimer"), Value::Float(expected_floor));

    // Review r1 of #837 (HIGH): next lethal AI hit after expiry at health == expected_floor (< cutoff 50) MUST NOT
    // re-arm the protection timer and MUST deal full lethal damage!
    let draws_post_expiry = vm.rng.draws();
    let out_lethal = vm
        .call(
            adj,
            Some(pipe),
            vec![
                Value::Float(50.0),
                Value::Float(0.0),
                Value::Object(Some(player)),
                Value::Object(Some(ai)),
                Value::Float(0.0),
                Value::Class(None),
                Value::Float(0.0),
                Value::Float(0.0),
            ],
        )
        .unwrap();
    assert_eq!(vm.rng.draws(), draws_post_expiry, "post-expiry hit below cutoff does NOT re-arm or draw RNG");
    assert_eq!(get(&vm, player, "bIsProtectionTimerActive"), Value::Bool(false));
    assert!(!ow_world::timers::timers_of(&vm).unwrap().borrow().is_active(player, cb, player));
    assert_eq!(out_lethal.ret.as_struct().unwrap().fields[fd_idx], Value::Float(50.0));
    assert_eq!(out_lethal.ret.as_struct().unwrap().fields[red_idx], Value::Float(0.0));

    // ParityMode::Reference is unchanged: does not arm the timer, draws no RNG, does not clamp, and logs the note.
    let (mut ref_vm, ref_adj, ref_pipe, ref_player, ref_ai, _, _) = setup(ParityMode::Reference);
    let ref_draws = ref_vm.rng.draws();
    let ref_out = ref_vm
        .call(
            ref_adj,
            Some(ref_pipe),
            vec![
                Value::Float(55.0),
                Value::Float(0.0),
                Value::Object(Some(ref_player)),
                Value::Object(Some(ref_ai)),
                Value::Float(0.0),
                Value::Class(None),
                Value::Float(0.0),
                Value::Float(0.0),
            ],
        )
        .unwrap();
    assert_eq!(ref_vm.rng.draws(), ref_draws);
    assert_eq!(get(&ref_vm, ref_player, "bIsProtectionTimerActive"), Value::Bool(false));
    assert_eq!(get(&ref_vm, ref_player, "MinimumHealthMaintainedByProtectionTimer"), Value::Float(0.0));
    let ref_s = ref_out.ret.as_struct().unwrap();
    assert_eq!(ref_s.fields[fd_idx], Value::Float(55.0));
    assert_eq!(ref_s.fields[red_idx], Value::Float(0.0));
}

/// Review r1 of #837 (items 1 and 3): stage 15 exact arming boundaries (`cutoff <= 1.0`, `health == cutoff`,
/// `health < cutoff`, `health - working == cutoff`) and strict scalar (`array_dim == 1`) checks on all 5 fields.
#[test]
fn stage15_arming_boundaries_and_fixed_array_declarations() {
    let (mut vm, globals, _, pawn) = world();
    // cutoff = 2.0 * 0.5 = 1.0 (NOT > 1.0): must NOT arm.
    let before = (vm.space.heap.committed_writes(), vm.rng.draws());
    assert_eq!(protection(&mut vm, pawn, 1.5, 2.0, 2.0).unwrap(), 1.5);
    assert_eq!((vm.space.heap.committed_writes(), vm.rng.draws()), before);
    assert_eq!(get(&vm, pawn, "bIsProtectionTimerActive"), Value::Bool(false));

    // Pre-hit health < cutoff (99.0 < 100.0): must NOT arm.
    assert_eq!(protection(&mut vm, pawn, 90.0, 99.0, 200.0).unwrap(), 90.0);
    assert_eq!((vm.space.heap.committed_writes(), vm.rng.draws()), before);

    // Exact post-hit boundary: health - damage == cutoff (150 - 50 == 100, NOT < 100): must NOT arm.
    assert_eq!(protection(&mut vm, pawn, 50.0, 150.0, 200.0).unwrap(), 50.0);
    assert_eq!((vm.space.heap.committed_writes(), vm.rng.draws()), before);

    // Exact pre-hit boundary: health == cutoff (100.0 >= 100.0) with damage > 0 (post-hit 99.0 < 100.0): DOES arm!
    let _ = protection(&mut vm, pawn, 1.0, 100.0, 200.0).unwrap();
    assert_eq!(get(&vm, pawn, "bIsProtectionTimerActive"), Value::Bool(true));

    // Review r2 of #837 (finding 2): extended-precision `cutoff > 1.0` boundary!
    // `(1 + f32::EPSILON) * (1 - f32::EPSILON / 2)` exceeds 1.0 in f64 (`1 + 2^-24 - 2^-47`) while rounding to 1.0 in
    // f32, so `cutoff_f64 > 1.0` is true and `cutoff_f32 == 1.0`: pre-hit health 1.0 >= 1.0, post-hit 0.5 < 1.0 ARMS!
    let (mut bvm, _, bdef, bpawn) = world();
    let max_h = 1.0_f32 + f32::EPSILON;
    let thresh = 1.0_f32 - f32::EPSILON / 2.0;
    assert_eq!(max_h * thresh, 1.0_f32, "f32 product rounds to 1.0");
    assert!(f64::from(max_h) * f64::from(thresh) > 1.0_f64, "extended-precision product exceeds 1.0");
    set(&mut bvm, bdef, "ProtectionTimerThreshold", Value::Float(thresh));
    let _ = protection(&mut bvm, bpawn, 0.5, 1.0, max_h).unwrap();
    assert_eq!(get(&bvm, bpawn, "bIsProtectionTimerActive"), Value::Bool(true));

    // Review r2 of #837 (finding 3): already-active timer clamps without touching GlobalsDefinition or arming fields
    // (missing/cold definition AND malformed duration/threshold still clamp cleanly).
    let (mut avm, aglobals, adef, apawn) = world();
    set(&mut avm, apawn, "bIsProtectionTimerActive", Value::Bool(true));
    set(&mut avm, apawn, "MinimumHealthMaintainedByProtectionTimer", Value::Float(15.0));
    set(&mut avm, adef, "ProtectionTimerDurationInSeconds", Value::Float(f32::NAN));
    set(&mut avm, adef, "ProtectionTimerThreshold", Value::Float(f32::NAN));
    assert_eq!(protection(&mut avm, apawn, 50.0, 40.0, 200.0).unwrap(), 25.0);
    set(&mut avm, aglobals, "TheGlobalsDefinition", Value::Object(None));
    assert_eq!(protection(&mut avm, apawn, 50.0, 40.0, 200.0).unwrap(), 25.0);

    // Strict scalar checks (array_dim == 2 rejected as VmError::Script on all 3 definition fields and both pawn fields).
    set(&mut vm, pawn, "bIsProtectionTimerActive", Value::Bool(false));
    let object = vm.space.classes.by_path("Core.Object").unwrap();
    let actor = vm.space.classes.by_path("Engine.Actor").unwrap();
    for bad_field in [
        "ProtectionTimerThreshold",
        "ProtectionTimerMaintainedMaxHealthPct",
        "ProtectionTimerDurationInSeconds",
    ] {
        let mut props = Vec::new();
        for f in [
            "ProtectionTimerThreshold",
            "ProtectionTimerMaintainedMaxHealthPct",
            "ProtectionTimerDurationInSeconds",
        ] {
            let mut d = decl(&mut vm, f, PropKind::Float);
            if f == bad_field {
                d.array_dim = 2;
            }
            props.push(d);
        }
        let cname = format!("Test.ArrDef_{bad_field}");
        vm.space.classes.define(&cname, Some(object), props).unwrap();
        let bad_def = make(&mut vm, &cname);
        if bad_field != "ProtectionTimerThreshold" {
            set(&mut vm, bad_def, "ProtectionTimerThreshold", Value::Float(0.5));
        }
        set(&mut vm, globals, "TheGlobalsDefinition", Value::Object(Some(bad_def)));
        assert!(matches!(protection(&mut vm, pawn, 60.0, 150.0, 200.0), Err(VmError::Script { .. })), "{bad_field}");
    }

    // Fixed-array pawn fields (`bIsProtectionTimerActive[2]` and `MinimumHealthMaintainedByProtectionTimer[2]`).
    let (mut vm, _, _, _) = world();
    let wp = vm.space.classes.by_path("WillowGame.WillowPlayerPawn").unwrap();
    let mut arr_active = decl(&mut vm, "bIsProtectionTimerActive", PropKind::Bool);
    arr_active.array_dim = 2;
    vm.space.classes.define("Test.ArrActivePawn", Some(wp), vec![arr_active]).unwrap();
    let p_act = make(&mut vm, "Test.ArrActivePawn");
    assert!(matches!(protection(&mut vm, p_act, 10.0, 150.0, 200.0), Err(VmError::Script { .. })));

    let mut arr_floor = decl(&mut vm, "MinimumHealthMaintainedByProtectionTimer", PropKind::Float);
    arr_floor.array_dim = 2;
    vm.space.classes.define("Test.ArrFloorPawn", Some(wp), vec![arr_floor]).unwrap();
    let p_fl = make(&mut vm, "Test.ArrFloorPawn");
    set(&mut vm, p_fl, "bIsProtectionTimerActive", Value::Bool(true));
    assert!(matches!(protection(&mut vm, p_fl, 10.0, 150.0, 200.0), Err(VmError::Script { .. })));
    let _ = actor;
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
    vm.space.classes.define("WillowGame.ShieldResourcePool", Some(pool_class), vec![]).unwrap();
    let props = vec![decl(&mut vm, "Resource", o.clone())];
    vm.space.classes.define("Engine.ResourcePoolDefinition", Some(object), props).unwrap();
    let tracker_props = vec![
        decl(&mut vm, "TotalDamage", PropKind::Float),
        decl(&mut vm, "HealthDamage", PropKind::Float),
        decl(&mut vm, "ShieldDamage", PropKind::Float),
    ];
    let tracker = vm.space.classes.define_struct("Engine.DamageTypeDefinition.RecentDamageTracker", None, tracker_props).unwrap();
    let props = vec![
        decl(&mut vm, "ShieldArmor", PropKind::Struct(reference)),
        decl(&mut vm, "ShieldVar", PropKind::Int),
        decl(&mut vm, "ShieldMaxVar", PropKind::Int),
        decl(&mut vm, "BodyClass", o.clone()),
        decl(&mut vm, "bCloaked", PropKind::Byte { enum_: None }),
        decl(&mut vm, "RecentDamage", PropKind::Struct(tracker)),
    ];
    vm.space.classes.define("WillowGame.WillowPawn", Some(actor), props).unwrap();
    let props = vec![
        decl(&mut vm, "BaseValueConstant", PropKind::Float),
        decl(&mut vm, "BaseValueAttribute", o.clone()),
        decl(&mut vm, "InitializationDefinition", o.clone()),
        decl(&mut vm, "BaseValueScaleConstant", PropKind::Float),
    ];
    let init = vm.space.classes.define_struct("GearboxFramework.AttributeInitializationData", None, props).unwrap();
    let props = vec![decl(&mut vm, "CharacterDamageTypeModifierAttribute", o)];
    let dt_cls = vm.space.classes.define("Engine.DamageTypeDefinition", Some(object), props).unwrap();
    let wdt_props = vec![
        decl(&mut vm, "ShieldDamageModifier", PropKind::Struct(init)),
        decl(&mut vm, "DamageType", PropKind::Byte { enum_: None }),
    ];
    vm.space.classes.define("WillowGame.WillowDamageTypeDefinition", Some(dt_cls), wdt_props).unwrap();
    let (victim, manager, pool, damage_type) = (
        make(&mut vm, "WillowGame.WillowPawn"),
        make(&mut vm, "Engine.ResourcePoolManager"),
        make(&mut vm, "Engine.ResourcePool"),
        make(&mut vm, "WillowGame.WillowDamageTypeDefinition"),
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
        plan_shield(&mut self.vm, None, victim, None, false, None, Some(t), damage)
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
    // A constant factor of 1: the shield absorbs 10 of 100 (non-depleting), plans RecentDamage and severity_percent,
    // and commits both the pool (when authoritative) and RecentDamage (NATIVE_RECENT_DAMAGE_AND_LINK14_BLEED.md §3.2).
    x.factor(1.0, None);
    let pool_ref_id = x.pool;
    set(&mut x.vm, pool_ref_id, "bIsAuthoritative", Value::Bool(true));
    let plan = x.plan(10.0).unwrap().unwrap();
    assert_eq!((plan.absorbed, plan.carry, plan.new_value, plan.severity_percent), (10.0, 0.0, 90.0, Some(0.1)));
    assert!(plan.recent_damage.is_some());
    commit_shield(&mut x.vm, &plan).unwrap();
    let p_class = x.vm.space.heap.get(x.pool).unwrap().class;
    let cur_prop = x.vm.space.prop(p_class, "CurrentValue").unwrap();
    assert_eq!(x.vm.space.read(x.pool, PropAddr::scalar(cur_prop)).unwrap(), &Value::Float(90.0));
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
    let plan = x.plan(10.0).unwrap().unwrap();
    assert_eq!((plan.absorbed, plan.new_value), (10.0, 90.0), "a known pool class, no definition: the checks pass");
    // Non-shield pool subclasses have empty hooks (`NATIVE_RESOURCE_POOL_GAPS.md` section 1.1) and pass preflight.
    let odd = make(&mut x.vm, "Test.OddPool");
    for (f, v) in [
        ("PoolGUID", Value::Byte(3)),
        ("CurrentValue", Value::Float(100.0)),
        ("MaxValue", Value::Float(100.0)),
        ("bIsAuthoritative", Value::Bool(true)),
    ] {
        set(&mut x.vm, odd, f, v);
    }
    x.slot(odd);
    assert!(x.plan(10.0).unwrap().is_some(), "non-shield subclass hook is a no-op");
    // ShieldResourcePool without ResetIdleTimerOff installed refuses in preflight before any write.
    let shield = make(&mut x.vm, "WillowGame.ShieldResourcePool");
    for (f, v) in [
        ("PoolGUID", Value::Byte(3)),
        ("CurrentValue", Value::Float(100.0)),
        ("MaxValue", Value::Float(100.0)),
        ("bIsAuthoritative", Value::Bool(true)),
    ] {
        set(&mut x.vm, shield, f, v);
    }
    x.slot(shield);
    let before = x.marks();
    assert!(not_read(x.plan(10.0)).contains("Off handler not installed"));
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

/// Review r1 of #822, item 4 + #833 section 3: a reference that names no pool falls back to `ShieldVar`: 0 is nothing,
/// positive uses `ShieldVar`/`ShieldMaxVar` without writing `ShieldVar`, non-positive `ShieldMaxVar` refuses when
/// `absorbed > 0`, and wrong declared kind is a data error.
#[test]
fn a_shield_held_in_shield_var_falls_back() {
    let mut x = shield_world(1.0);
    x.names(None, 255);
    assert!(x.plan(10.0).unwrap().is_none());
    let victim = x.victim;
    set(&mut x.vm, victim, "ShieldVar", Value::Int(5));
    // ShieldMaxVar defaults to 0 -> non-positive max refuses with SHIELD_VAR_NON_POSITIVE_MAX before any write.
    let before = x.marks();
    assert_eq!(not_read(x.plan(10.0)), crate::shield_depleted::SHIELD_VAR_NON_POSITIVE_MAX);
    assert_eq!(x.marks(), before);
    set(&mut x.vm, victim, "ShieldMaxVar", Value::Int(10));
    let plan = x.plan(10.0).unwrap().unwrap();
    assert!(plan.pool.is_none());
    assert_eq!((plan.absorbed, plan.new_value, plan.carry), (5.0, 0.0, 5.0));
    assert_eq!(plan.severity_percent, Some(0.5));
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
    let plan_cold = x.plan(3.0).unwrap().unwrap();
    assert!(plan_cold.pool.is_none());
    assert_eq!((plan_cold.absorbed, plan_cold.new_value, plan_cold.carry), (3.0, 2.0, 0.0));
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
    assert!(matches!(protection(&mut vm, pawn, 10.0, 150.0, 200.0), Err(VmError::Script { .. })));
    // Non-finite damage or threshold in stage 15: a data error (review r1 of #822, item 5).
    let (mut vm, _, def, pawn) = world();
    assert!(matches!(protection(&mut vm, pawn, f32::NAN, 150.0, 200.0), Err(VmError::Script { .. })));
    set(&mut vm, def, "ProtectionTimerThreshold", Value::Float(f32::INFINITY));
    assert!(matches!(protection(&mut vm, pawn, 10.0, 150.0, 200.0), Err(VmError::Script { .. })));
}

/// Review r2 of #837 (finding 1): stage 15 requires BOTH a resolved `WillowGame.IProtectionTimer` interface
/// (`Vm::implements_read_only`, load-free) AND a `WillowGame.WillowPawn` (`DamagedWillowPawn`).
#[test]
fn stage15_requires_resolved_iprotection_timer_and_willow_pawn() {
    use std::sync::atomic::{AtomicU32, Ordering};
    use ow_core::PackageName;
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::reflect::{ClassBodySpec, class_body};
    use ow_package::testkit::script::ScriptToy;
    use ow_package::testkit::{Export, ints};

    static SEQ: AtomicU32 = AtomicU32::new(0);
    const INTERFACE: u32 = 2 | 0x4000;

    fn real_class(t: &mut ScriptToy, name: &str, super_ref: i32, within: i32, flags: u32, table: &[i32]) -> i32 {
        let at = t.p.next_export();
        let spec = ClassBodySpec {
            flags,
            interfaces: table.iter().map(|&c| (c, 0)).collect(),
            ..ClassBodySpec::new(super_ref, within, at + 1)
        };
        let body = class_body(&mut t.p, &spec);
        let mut export = Export::new(0, name, body);
        export.super_ = super_ref;
        assert_eq!(t.p.add_export_with(export), at);
        let mut default = ints(&[0]);
        default.extend_from_slice(&t.none);
        t.p.add_export_with(Export::new(at, &format!("Default__{name}"), default));
        at
    }

    fn build_pkg(tag: &str, player_has_iface: bool) -> (Vm, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "ow-combat-stage15-iface-{tag}-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let mut t = ScriptToy::with_imports(&["Class", "BoolProperty", "FloatProperty", "ObjectProperty"]);
        let object = real_class(&mut t, "Object", 0, 1, 2, &[]);
        let actor = real_class(&mut t, "Actor", object, object, 2, &[]);
        t.prop("Bool", actor, "bStatic", 0, 0);
        let iprot = real_class(&mut t, "IProtectionTimer", object, object, INTERFACE, &[]);
        let wpawn = real_class(&mut t, "WillowPawn", actor, object, 2, &[]);
        let wplayer_ifaces: &[i32] = if player_has_iface { &[iprot] } else { &[] };
        let wplayer = real_class(&mut t, "WillowPlayerPawn", wpawn, object, 2, wplayer_ifaces);
        t.prop("Bool", wplayer, "bIsProtectionTimerActive", 0, 0);
        t.prop("Float", wplayer, "MinimumHealthMaintainedByProtectionTimer", 0, 0);
        let non_pawn = real_class(&mut t, "NonPawnProtector", actor, object, 2, &[iprot]);
        t.prop("Bool", non_pawn, "bIsProtectionTimerActive", 0, 0);
        t.prop("Float", non_pawn, "MinimumHealthMaintainedByProtectionTimer", 0, 0);
        let wpawn_prot = real_class(&mut t, "WillowPawnProtector", wpawn, object, 2, &[iprot]);
        t.prop("Bool", wpawn_prot, "bIsProtectionTimerActive", 0, 0);
        t.prop("Float", wpawn_prot, "MinimumHealthMaintainedByProtectionTimer", 0, 0);
        let gdef = real_class(&mut t, "GlobalsDefinition", object, object, 2, &[]);
        for f in ["ProtectionTimerThreshold", "ProtectionTimerMaintainedMaxHealthPct", "ProtectionTimerDurationInSeconds"] {
            t.prop("Float", gdef, f, 0, 0);
        }
        let ghold = real_class(&mut t, "WillowGlobals", object, object, 2, &[]);
        t.prop("Object", ghold, "TheGlobalsDefinition", 0, object);
        let bytes = t.build();
        let defs = DefStore::from_synthetic(&dir, &[("WillowGame.upk", bytes.as_slice())], IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
        let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
        vm.defs.code_mut().1.load(&PackageName::parse("WillowGame").unwrap()).unwrap();
        let ghold_cls = vm.find_class("WillowGame.WillowGlobals").unwrap();
        let gdef_cls = vm.find_class("WillowGame.GlobalsDefinition").unwrap();
        let globals = vm.space.alloc(ghold_cls, "Globals", None, Origin::Runtime).unwrap();
        let def = vm.space.alloc(gdef_cls, "Def", None, Origin::Runtime).unwrap();
        set(&mut vm, def, "ProtectionTimerThreshold", Value::Float(0.5));
        set(&mut vm, def, "ProtectionTimerMaintainedMaxHealthPct", Value::Float(0.1));
        set(&mut vm, def, "ProtectionTimerDurationInSeconds", Value::Float(2.0));
        set(&mut vm, globals, "TheGlobalsDefinition", Value::Object(Some(def)));
        ow_world::query::install(&mut vm).unwrap().borrow_mut().set_globals(globals);
        let _ = vm.add_service(ow_world::timers::Timers::new()).unwrap();
        (vm, dir)
    }

    // 1. Package where WillowPlayerPawn lists IProtectionTimer: cold refuses NotRead without loading; resolved arms!
    let (mut vm, dir1) = build_pkg("with", true);
    let wplayer_cls = vm.find_class("WillowGame.WillowPlayerPawn").unwrap();
    let non_pawn_cls = vm.find_class("WillowGame.NonPawnProtector").unwrap();
    let wpawn_prot_cls = vm.find_class("WillowGame.WillowPawnProtector").unwrap();
    let player = vm.space.alloc(wplayer_cls, "Player", None, Origin::Runtime).unwrap();
    let non_pawn = vm.space.alloc(non_pawn_cls, "NonPawn", None, Origin::Runtime).unwrap();
    let wpawn_prot = vm.space.alloc(wpawn_prot_cls, "WPawnProt", None, Origin::Runtime).unwrap();

    let before = (vm.space.heap.committed_writes(), vm.defs.load_transitions(), vm.class_code_loads());
    match protection(&mut vm, player, 148.0, 150.0, 200.0) {
        Err(VmError::NotYet(n)) => {
            assert_eq!((n.missing, n.what.as_ref()), (Missing::NotRead, PROTECTION_INTERFACE_UNRESOLVED));
        }
        other => panic!("expected cold interface NotRead, got {other:?}"),
    }
    assert_eq!((vm.space.heap.committed_writes(), vm.defs.load_transitions(), vm.class_code_loads()), before);

    // Resolve player pawn interface tables at set-up: logs harness input and allows stage 15 to arm.
    let resolved = resolve_player_pawn_tables(&mut vm).unwrap();
    assert_eq!(resolved, 1);
    assert!(vm.log.iter().any(|l| l.starts_with(PLAYER_PAWN_TABLES_INPUT)));
    let _ = protection(&mut vm, player, 148.0, 150.0, 200.0).unwrap();
    assert_eq!(get(&vm, player, "bIsProtectionTimerActive"), Value::Bool(true));

    // Non-WillowPawn implementing IProtectionTimer: skips stage 15 cleanly (DamagedWillowPawn == None).
    vm.resolve_interface_tables(non_pawn_cls);
    let before = (vm.space.heap.committed_writes(), vm.rng.draws());
    assert_eq!(protection(&mut vm, non_pawn, 148.0, 150.0, 200.0).unwrap(), 148.0);
    assert_eq!((vm.space.heap.committed_writes(), vm.rng.draws()), before);

    // Non-WillowPlayerPawn WillowPawn implementing IProtectionTimer: refuses with VmError::Script naming OTHER_CLASS
    // (gaps section 1.1: IProtectionTimer exists only on WillowPlayerPawn).
    vm.resolve_interface_tables(wpawn_prot_cls);
    let before = (vm.space.heap.committed_writes(), vm.rng.draws());
    match protection(&mut vm, wpawn_prot, 148.0, 150.0, 200.0) {
        Err(VmError::Script { message, .. }) => {
            assert!(message.contains(crate::protection_timer::OTHER_CLASS), "{message}");
        }
        other => panic!("expected OTHER_CLASS Script error for non-player WillowPawn, got {other:?}"),
    }
    assert_eq!((vm.space.heap.committed_writes(), vm.rng.draws()), before);
    let _ = std::fs::remove_dir_all(&dir1);

    // 2. Package where WillowPlayerPawn does NOT list IProtectionTimer: skips stage 15 cleanly!
    let (mut vm2, dir2) = build_pkg("without", false);
    let wplayer2_cls = vm2.find_class("WillowGame.WillowPlayerPawn").unwrap();
    let _ = resolve_player_pawn_tables(&mut vm2).unwrap();
    let player2 = vm2.space.alloc(wplayer2_cls, "Player2", None, Origin::Runtime).unwrap();
    let before = (vm2.space.heap.committed_writes(), vm2.rng.draws());
    assert_eq!(protection(&mut vm2, player2, 148.0, 150.0, 200.0).unwrap(), 148.0);
    assert_eq!((vm2.space.heap.committed_writes(), vm2.rng.draws()), before);
    assert_eq!(get(&vm2, player2, "bIsProtectionTimerActive"), Value::Bool(false));
    let _ = std::fs::remove_dir_all(&dir2);
}
