//! NATIVE_RECENT_DAMAGE_AND_LINK14_BLEED.md (#827) section 7 (`RecordRecentDamage` and shield-stage tracking,
//! items 1 to 6) on invented classes (AGENTS.md rule 9). AI-assisted (Antigravity / Gemini 4 Neon).

use std::rc::Rc;

use ow_attr::AttributeSystem;
use ow_core::{Missing, ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, FuncId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_vm::api::{FunctionDecl, Vm};
use ow_vm::error::VmError;

use super::*;
use crate::shield_stage::{commit_shield, plan_shield};

struct Fx {
    vm: Vm,
    tracker: StructId,
    other_struct: StructId,
    pool_ref: StructId,
    init_data: StructId,
    bullet_src: ClassId,
    melee_src: ClassId,
    record_fn: FuncId,
    adjust_fn: FuncId,
}

fn decl(vm: &mut Vm, name: &str, kind: PropKind) -> PropertyDecl {
    PropertyDecl::new(vm.space.names.intern(name), kind)
}

fn out_decl(vm: &mut Vm, name: &str, kind: PropKind) -> PropertyDecl {
    let mut d = decl(vm, name, kind);
    d.flags |= PropertyDecl::OUT;
    d
}

fn opt_decl(vm: &mut Vm, name: &str, kind: PropKind) -> PropertyDecl {
    let mut d = decl(vm, name, kind);
    d.flags |= PropertyDecl::OPTIONAL;
    d
}

fn fx_in(mode: ParityMode) -> Fx {
    let mut vm = Vm::new(ObjectSpace::new(), DefStore::new_empty(), Rc::new(AttributeSystem::new_empty()), mode);
    vm.add_service(crate::hit::CombatState::default()).unwrap();
    let object = vm.space.classes.define("Core.Object", None, vec![]).unwrap();
    let o = PropKind::Object { class: object };
    let byte = PropKind::Byte { enum_: None };
    let actor = vm.space.classes.define("Engine.Actor", Some(object), vec![]).unwrap();

    // Controllers.
    let ctrl_props = vec![decl(&mut vm, "bIsPlayer", PropKind::Bool), decl(&mut vm, "Pawn", o.clone())];
    let controller = vm.space.classes.define("Engine.Controller", Some(actor), ctrl_props).unwrap();
    let player_ctrl = vm.space.classes.define("Engine.PlayerController", Some(controller), vec![]).unwrap();
    let wpc_props = vec![decl(&mut vm, "PercentChanceInstigatedBulletDmgIgnoresShields", PropKind::Float)];
    let wpc = vm.space.classes.define("WillowGame.WillowPlayerController", Some(player_ctrl), wpc_props).unwrap();
    let _ = wpc;
    let ai_ctrl = vm.space.classes.define("Engine.AIController", Some(controller), vec![]).unwrap();
    let mind_props = vec![decl(&mut vm, "MyWillowPawn", o.clone())];
    vm.space.classes.define("WillowGame.WillowMind", Some(ai_ctrl), mind_props).unwrap();
    vm.space.classes.define("Test.BadMind", Some(ai_ctrl), vec![]).unwrap();

    // RecentDamageTracker + malformed variants.
    let tracker_props = vec![
        decl(&mut vm, "TotalDamage", PropKind::Float),
        decl(&mut vm, "HealthDamage", PropKind::Float),
        decl(&mut vm, "ShieldDamage", PropKind::Float),
    ];
    let tracker = vm.space.classes.define_struct(TRACKER_STRUCT, None, tracker_props).unwrap();
    let other_props = vec![
        decl(&mut vm, "TotalDamage", PropKind::Float),
        decl(&mut vm, "HealthDamage", PropKind::Float),
        decl(&mut vm, "ShieldDamage", PropKind::Float),
    ];
    let other_struct = vm.space.classes.define_struct("Test.OtherTracker", None, other_props).unwrap();

    // Pool reference, pool manager, pool.
    let ref_props = vec![
        decl(&mut vm, "PoolManager", o.clone()),
        decl(&mut vm, "PoolIndexInManager", byte.clone()),
        decl(&mut vm, "PoolGUID", byte.clone()),
        decl(&mut vm, "Data", o.clone()),
    ];
    let pool_ref = vm.space.classes.define_struct("Engine.ResourcePoolReference", None, ref_props).unwrap();
    let mgr_props = vec![decl(&mut vm, "ResourcePools", o.clone()).with_array_dim(16)];
    vm.space.classes.define("Engine.ResourcePoolManager", Some(actor), mgr_props).unwrap();
    let mut pool_props = vec![decl(&mut vm, "PoolGUID", byte.clone()), decl(&mut vm, "bIsAuthoritative", PropKind::Bool)];
    for f in ["CurrentValue", "MaxValue", "MinValue", "PoolIdleDelayStartTime", "RateRemainder"] {
        pool_props.push(decl(&mut vm, f, PropKind::Float));
    }
    pool_props.push(decl(&mut vm, "Definition", o.clone()));
    vm.space.classes.define("Engine.ResourcePool", Some(object), pool_props).unwrap();
    let rdef_props = vec![decl(&mut vm, "bIntegerOnlyUpdates", PropKind::Bool)];
    vm.space.classes.define("Engine.ResourceDefinition", Some(object), rdef_props).unwrap();
    let pdef_props = vec![decl(&mut vm, "Resource", o.clone())];
    vm.space.classes.define("Engine.ResourcePoolDefinition", Some(object), pdef_props).unwrap();

    // Pawns (plus BodyClass / HitRegion for end-to-end AdjustDamage stage 11).
    let resp_props = vec![decl(&mut vm, "DamageModifierPercent", PropKind::Float)];
    let resp_struct = vm.space.classes.define_struct("WillowGame.HitRegionImpactResponse", None, resp_props).unwrap();
    let region_props = vec![
        decl(&mut vm, "DefaultDamageSurfaceType", byte.clone()),
        decl(&mut vm, "DefaultImpactResponse", PropKind::Struct(resp_struct)),
        decl(&mut vm, "bTrackDamage", PropKind::Bool),
    ];
    vm.space.classes.define("WillowGame.HitRegionDefinition", Some(object), region_props).unwrap();
    let body_props = vec![decl(&mut vm, "DefaultHitRegion", o.clone())];
    vm.space.classes.define("WillowGame.BodyClassDefinition", Some(object), body_props).unwrap();
    let pawn_props = vec![
        decl(&mut vm, "Controller", o.clone()),
        decl(&mut vm, "HealthPool", PropKind::Struct(pool_ref)),
        decl(&mut vm, "HealthVar", PropKind::Float),
        decl(&mut vm, "HealthMaxVar", PropKind::Float),
        decl(&mut vm, "ShieldArmor", PropKind::Struct(pool_ref)),
        decl(&mut vm, "ShieldVar", PropKind::Int),
        decl(&mut vm, "RecentDamage", PropKind::Struct(tracker)),
    ];
    let pawn = vm.space.classes.define("Engine.Pawn", Some(actor), pawn_props).unwrap();
    let willow_pawn_props = vec![
        decl(&mut vm, "BodyClass", o.clone()),
        decl(&mut vm, "IntrinsicArmor", PropKind::Float),
        decl(&mut vm, "PlayerAvertDeathChance", PropKind::Float),
    ];
    let willow_pawn = vm.space.classes.define("WillowGame.WillowPawn", Some(pawn), willow_pawn_props).unwrap();
    let ai_pawn_props = vec![decl(&mut vm, "PlayerMaster", o.clone())];
    vm.space.classes.define("WillowGame.WillowAIPawn", Some(willow_pawn), ai_pawn_props).unwrap();
    let player_pawn_props = vec![
        decl(&mut vm, "bIsProtectionTimerActive", PropKind::Bool),
        decl(&mut vm, "MinimumHealthMaintainedByProtectionTimer", PropKind::Float),
    ];
    vm.space.classes.define("WillowGame.WillowPlayerPawn", Some(willow_pawn), player_pawn_props).unwrap();
    // Malformed RecentDamage pawn variants.
    let wrong_struct_props = vec![decl(&mut vm, "RecentDamage", PropKind::Struct(other_struct))];
    vm.space.classes.define("Test.WrongTrackerPawn", Some(willow_pawn), wrong_struct_props).unwrap();
    let arr_recent_props = vec![decl(&mut vm, "RecentDamage", PropKind::Struct(tracker)).with_array_dim(2)];
    vm.space.classes.define("Test.ArrayTrackerPawn", Some(willow_pawn), arr_recent_props).unwrap();

    // DamageTypeDefinition + AttributeInitializationData.
    let init_props = vec![
        decl(&mut vm, "BaseValueConstant", PropKind::Float),
        decl(&mut vm, "BaseValueAttribute", o.clone()),
        decl(&mut vm, "InitializationDefinition", o.clone()),
        decl(&mut vm, "BaseValueScaleConstant", PropKind::Float),
    ];
    let init_data = vm
        .space
        .classes
        .define_struct("GearboxFramework.AttributeInitializationData", None, init_props)
        .unwrap();
    let dt_props = vec![
        decl(&mut vm, "FleshDamageModifier", PropKind::Struct(init_data)),
        decl(&mut vm, "CharacterDamageTypeModifierAttribute", o.clone()),
    ];
    let dt_cls = vm.space.classes.define("Engine.DamageTypeDefinition", Some(object), dt_props).unwrap();
    let wdt_props = vec![
        decl(&mut vm, "ShieldDamageModifier", PropKind::Struct(init_data)),
        decl(&mut vm, "DamageType", byte.clone()),
    ];
    vm.space.classes.define("WillowGame.WillowDamageTypeDefinition", Some(dt_cls), wdt_props).unwrap();
    let gdef_props = vec![decl(&mut vm, "GlobalAIDamageScale", PropKind::Struct(init_data))];
    vm.space.classes.define("WillowGame.GlobalsDefinition", Some(object), gdef_props).unwrap();

    // Damage sources.
    let dmg_src = vm.space.classes.define("Engine.DamageSource", Some(object), vec![]).unwrap();
    let bullet_src = vm.space.classes.define("WillowGame.WillowDmgSource_Bullet", Some(dmg_src), vec![]).unwrap();
    let melee_src = vm.space.classes.define("WillowGame.WillowDmgSource_Melee", Some(dmg_src), vec![]).unwrap();

    // DamageEventSummary & WillowDamagePipeline.
    let sum_props = vec![
        decl(&mut vm, crate::damage::TAG_LISTS[0], byte.clone()).with_array_dim(8),
        decl(&mut vm, crate::damage::TAG_LISTS[1], byte).with_array_dim(8),
        decl(&mut vm, "InitialDamage", PropKind::Float),
        decl(&mut vm, "PreviousHealth", PropKind::Float),
        decl(&mut vm, "bWasMaxHealth", PropKind::Bool),
        decl(&mut vm, "bWasInjured", PropKind::Bool),
        decl(&mut vm, "ShieldReduction", PropKind::Float),
        decl(&mut vm, "DamageDealtToShields", PropKind::Float),
        decl(&mut vm, "DamageSeverityPercent", PropKind::Float),
        decl(&mut vm, "HitRegionCapReduction", PropKind::Float),
        decl(&mut vm, "ProtectionTimerReduction", PropKind::Float),
        decl(&mut vm, "FinalDamage", PropKind::Float),
    ];
    let sum_struct = vm.space.classes.define_struct("WillowGame.DamageEventSummary", None, sum_props).unwrap();
    let pipe_props = vec![
        decl(&mut vm, "DamageSummary", PropKind::Struct(sum_struct)),
        decl(&mut vm, "DamageTypeDef", o.clone()),
        decl(&mut vm, "ResistDamageReductionThreshold", PropKind::Float),
    ];
    let pipe_cls = vm.space.classes.define("WillowGame.WillowDamagePipeline", Some(object), pipe_props).unwrap();

    // RecordRecentDamage native declaration.
    let rec_decl = FunctionDecl::native(
        ObjectPath::parse(RECORD_RECENT_DAMAGE).unwrap(),
        "DamageTypeDefinition.RecordRecentDamage(out RecentDamageTracker,float,object,object,bool)",
    )
    .with_owner(dt_cls)
    .with_params(vec![
        out_decl(&mut vm, "RecentDamage", PropKind::Struct(tracker)),
        decl(&mut vm, "Damage", PropKind::Float),
        decl(&mut vm, "DamageInstigator", o.clone()),
        decl(&mut vm, "DamageTypeDefinition", o.clone()),
        opt_decl(&mut vm, "bWasShieldDamage", PropKind::Bool),
    ]);
    let record_fn = vm.declare_function(rec_decl).unwrap();
    vm.declare_method(dt_cls, "RecordRecentDamage", None, record_fn).unwrap();

    // AdjustDamage native declaration.
    let adj_decl = FunctionDecl::native(
        ObjectPath::parse("WillowGame.WillowDamagePipeline.AdjustDamage").unwrap(),
        "WillowDamagePipeline.AdjustDamage",
    )
    .with_owner(pipe_cls)
    .with_params(vec![
        out_decl(&mut vm, "IncomingDamage", PropKind::Float),
        out_decl(&mut vm, "DamageSeverityPercent", PropKind::Float),
        decl(&mut vm, "DamagedActor", o.clone()),
        decl(&mut vm, "DamageInstigator", o.clone()),
        decl(&mut vm, "HitLocation", PropKind::Float),
        decl(&mut vm, "DamageSource", PropKind::Class { meta: object }),
    ])
    .with_result(decl(&mut vm, "ReturnValue", PropKind::Struct(sum_struct)));
    let adjust_fn = vm.declare_function(adj_decl).unwrap();
    vm.declare_method(pipe_cls, "AdjustDamage", None, adjust_fn).unwrap();
    vm.register_native("WillowDamagePipeline.AdjustDamage", Rc::new(crate::damage::adjust_damage)).unwrap();

    Fx { vm, tracker, other_struct, pool_ref, init_data, bullet_src, melee_src, record_fn, adjust_fn }
}

fn fx() -> Fx {
    let mut x = fx_in(ParityMode::Off);
    register(&mut x.vm).unwrap();
    x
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
    fn tracker_val(&self, total: f32, health: f32, shield: f32) -> Value {
        Value::structure(self.tracker, vec![Value::Float(total), Value::Float(health), Value::Float(shield)])
    }
    fn shielded_victim(&mut self, cur: f32, max: f32) -> (ObjRef, ObjRef, ObjRef) {
        let mgr = self.make("Engine.ResourcePoolManager");
        let pool = self.make("Engine.ResourcePool");
        self.set(pool, "PoolGUID", Value::Byte(3));
        self.set(pool, "bIsAuthoritative", Value::Bool(true));
        self.set(pool, "CurrentValue", Value::Float(cur));
        self.set(pool, "MaxValue", Value::Float(max));
        self.set_at(mgr, "ResourcePools", 0, Value::Object(Some(pool)));
        let victim = self.make("WillowGame.WillowPawn");
        let inv = Value::structure(
            self.pool_ref,
            vec![Value::Object(None), Value::Byte(255), Value::Byte(255), Value::Object(None)],
        );
        self.set(victim, "HealthPool", inv);
        self.set(victim, "HealthVar", Value::Float(100.0));
        self.set(victim, "HealthMaxVar", Value::Float(100.0));
        let sref = Value::structure(
            self.pool_ref,
            vec![Value::Object(Some(mgr)), Value::Byte(0), Value::Byte(3), Value::Object(None)],
        );
        self.set(victim, "ShieldArmor", sref);
        let init = self.tracker_val(5.0, 2.0, 3.0);
        self.set(victim, "RecentDamage", init);
        (victim, mgr, pool)
    }
    fn damage_type(&mut self, shield_mult: f32) -> ObjRef {
        let dt = self.make("WillowGame.WillowDamageTypeDefinition");
        let init = Value::structure(
            self.init_data,
            vec![Value::Float(shield_mult), Value::Object(None), Value::Object(None), Value::Float(1.0)],
        );
        self.set(dt, "ShieldDamageModifier", init.clone());
        self.set(dt, "FleshDamageModifier", init);
        dt
    }
    fn base_damage_type(&mut self) -> ObjRef {
        let dt = self.make("Engine.DamageTypeDefinition");
        let init = Value::structure(
            self.init_data,
            vec![Value::Float(1.0), Value::Object(None), Value::Object(None), Value::Float(1.0)],
        );
        self.set(dt, "FleshDamageModifier", init);
        dt
    }
    fn pipeline_with_threshold(&mut self, threshold: f32) -> ObjRef {
        let pipe = self.make("WillowGame.WillowDamagePipeline");
        self.set(pipe, "ResistDamageReductionThreshold", Value::Float(threshold));
        pipe
    }
}

fn script<T: std::fmt::Debug>(r: Result<T, VmError>) {
    assert!(matches!(r, Err(VmError::Script { .. })), "expected VmError::Script, got {r:?}");
}

fn not_read<T: std::fmt::Debug>(r: Result<T, VmError>) -> String {
    match r {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotRead, "{n}");
            n.what.to_string()
        }
        other => panic!("expected NotRead, got {other:?}"),
    }
}

// --- Tests 1 and 2: RecordRecentDamage health vs shield updates -----------------------------------------------------

#[test]
fn record_recent_damage_updates_health_or_shield_and_ignores_objects() {
    let mut x = fx();
    let dt = x.make("Engine.DamageTypeDefinition");
    let cold_inst = x.lazy("Engine.Controller");
    let cold_dt = x.lazy("Engine.DamageTypeDefinition");

    // Test 1: bWasShieldDamage false -> TotalDamage and HealthDamage rise, ShieldDamage unchanged.
    let t0 = x.tracker_val(10.0, 4.0, 6.0);
    let before = x.marks();
    let out = x
        .vm
        .call(
            x.record_fn,
            Some(dt),
            vec![t0.clone(), Value::Float(2.5), Value::Object(Some(cold_inst)), Value::Object(Some(cold_dt)), Value::Bool(false)],
        )
        .unwrap();
    assert_eq!(out.ret, Value::None);
    assert_eq!(out.outs[0], x.tracker_val(12.5, 6.5, 6.0));
    assert_eq!(x.marks(), before, "ignored arguments are never loaded");

    // Test 1b: bWasShieldDamage omitted (< 5 args) -> defaults to false.
    let out_omitted = x
        .vm
        .call(x.record_fn, Some(dt), vec![t0.clone(), Value::Float(3.0), Value::Object(None), Value::Object(None)])
        .unwrap();
    assert_eq!(out_omitted.outs[0], x.tracker_val(13.0, 7.0, 6.0));

    // Test 2: bWasShieldDamage true -> TotalDamage and ShieldDamage rise, HealthDamage unchanged.
    let out_shield = x
        .vm
        .call(
            x.record_fn,
            Some(dt),
            vec![t0, Value::Float(5.0), Value::Object(None), Value::Object(None), Value::Bool(true)],
        )
        .unwrap();
    assert_eq!(out_shield.outs[0], x.tracker_val(15.0, 4.0, 11.0));
}

// --- Test 3: malformed RecordRecentDamage inputs, declarations, overflow, fixed arrays, check_out -------------------

#[test]
fn record_recent_damage_rejects_malformed_inputs_and_declarations() {
    let mut x = fx();
    let dt = x.make("Engine.DamageTypeDefinition");
    let valid = x.tracker_val(1.0, 0.5, 0.5);

    // Wrong struct type.
    let wrong = Value::structure(x.other_struct, vec![Value::Float(1.0), Value::Float(0.5), Value::Float(0.5)]);
    script(x.vm.call(x.record_fn, Some(dt), vec![wrong, Value::Float(1.0), Value::Object(None), Value::Object(None)]));

    // Non-finite Damage, stored tracker field, or float overflow.
    for bad_dmg in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        script(x.vm.call(x.record_fn, Some(dt), vec![valid.clone(), Value::Float(bad_dmg), Value::Object(None), Value::Object(None)]));
    }
    let nan_stored = x.tracker_val(f32::NAN, 0.0, 0.0);
    script(x.vm.call(x.record_fn, Some(dt), vec![nan_stored, Value::Float(1.0), Value::Object(None), Value::Object(None)]));
    let max_stored = x.tracker_val(f32::MAX, 0.0, 0.0);
    script(x.vm.call(x.record_fn, Some(dt), vec![max_stored, Value::Float(f32::MAX), Value::Object(None), Value::Object(None)]));
    let shield_ovf = x.tracker_val(0.0, 0.0, f32::MAX);
    script(x.vm.call(
        x.record_fn,
        Some(dt),
        vec![shield_ovf, Value::Float(f32::MAX), Value::Object(None), Value::Object(None), Value::Bool(true)],
    ));

    // Wrong arg 1 (not float) or arg 4 (not bool when supplied).
    script(x.vm.call(x.record_fn, Some(dt), vec![valid.clone(), Value::Int(5), Value::Object(None), Value::Object(None)]));
    script(x.vm.call(
        x.record_fn,
        Some(dt),
        vec![valid.clone(), Value::Float(5.0), Value::Object(None), Value::Object(None), Value::Int(1)],
    ));

    // Non-out parameter declaration -> check_out rejects, mapped to VmError::Script.
    let object = x.vm.space.classes.by_path("Core.Object").unwrap();
    let o = PropKind::Object { class: object };
    let dt_cls = x.vm.space.classes.by_path("Engine.DamageTypeDefinition").unwrap();
    let non_out = FunctionDecl::native(
        ObjectPath::parse("Engine.DamageTypeDefinition.NonOutRecord").unwrap(),
        "Test.NonOutRecord",
    )
    .with_owner(dt_cls)
    .with_params(vec![
        decl(&mut x.vm, "RecentDamage", PropKind::Struct(x.tracker)),
        decl(&mut x.vm, "Damage", PropKind::Float),
        decl(&mut x.vm, "DamageInstigator", o.clone()),
        decl(&mut x.vm, "DamageTypeDefinition", o),
    ]);
    let non_out_fn = x.vm.declare_function(non_out).unwrap();
    x.vm.register_native_for(non_out_fn, Rc::new(record_recent_damage_off)).unwrap();
    script(x.vm.call(non_out_fn, Some(dt), vec![valid.clone(), Value::Float(1.0), Value::Object(None), Value::Object(None)]));

    // Missing ShieldDamage field, mistyped TotalDamage (Int), and fixed-array tracker field (array_dim > 1) in isolated VMs.
    for case in ["missing_shield", "int_total", "array_field"] {
        let mut vm = Vm::new(ObjectSpace::new(), DefStore::new_empty(), Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
        let props = match case {
            "missing_shield" => vec![decl(&mut vm, "TotalDamage", PropKind::Float), decl(&mut vm, "HealthDamage", PropKind::Float)],
            "int_total" => vec![
                decl(&mut vm, "TotalDamage", PropKind::Int),
                decl(&mut vm, "HealthDamage", PropKind::Float),
                decl(&mut vm, "ShieldDamage", PropKind::Float),
            ],
            _ => vec![
                decl(&mut vm, "TotalDamage", PropKind::Float).with_array_dim(2),
                decl(&mut vm, "HealthDamage", PropKind::Float),
                decl(&mut vm, "ShieldDamage", PropKind::Float),
            ],
        };
        let ty = vm.space.classes.define_struct(TRACKER_STRUCT, None, props).unwrap();
        let val = vm.space.classes.zero_value(&PropKind::Struct(ty));
        script(validate_and_update_tracker(&vm, &val, 1.0, false, WHAT_RECORD));
    }

    // Aliased fixed-array destination property (`array_dim == 2`) AND malformed out storage failing `check_out` via
    // real UnrealScript bytecode -> VmError::Script, destination untouched.
    {
        use crate::run::fixture::{P, SCRIPT, Toy};
        use ow_defs::identity::IdentityPolicy;
        use ow_package::testkit::script::{Asm, CPF_OPT, CPF_OUT, ScriptToy};
        const EX_RETURN: u8 = 0x04;
        const EX_NOTHING: u8 = 0x0B;
        const EX_ARRAY_ELEMENT: u8 = 0x1A;
        const EX_END_OF_SCRIPT: u8 = 0x53;
        let mut e = Toy { t: ScriptToy::new(&["Float", "Bool", "Object", "Struct", "Int"]), root: 0 };
        let obj = e.cls("Object", 0);
        e.root = obj;
        let dt_cls = e.cls("DamageTypeDefinition", obj);
        let tracker_s = e.strukt(dt_cls, "RecentDamageTracker");
        for n in ["TotalDamage", "HealthDamage", "ShieldDamage"] {
            e.prop("Float", tracker_s, n, 0, 0);
        }
        let rec_exp = e.native(
            dt_cls,
            "RecordRecentDamage",
            &[
                P("Struct", "RecentDamage", CPF_OUT, tracker_s),
                P("Float", "Damage", 0, 0),
                P("Object", "DamageInstigator", 0, 0),
                P("Object", "DamageTypeDefinition", 0, 0),
                P("Bool", "bWasShieldDamage", CPF_OPT, 0),
            ],
            None,
        );
        let scalar_prop = e.prop("Struct", dt_cls, "ScalarTracker", 0, tracker_s);
        let arr_prop = e.prop_dim("Struct", dt_cls, "ArrayTrackers", 2, tracker_s);
        let wrong_prop = e.prop("Int", dt_cls, "BadOutSlot", 0, 0);
        // Nested struct holder (`Holder.ScalarTracker` vs `Holder.Trackers[0]`, review r1 of #834, finding 6).
        let holder_s = e.strukt(dt_cls, "TrackerHolder");
        let holder_scalar = e.prop("Struct", holder_s, "ScalarTracker", 0, tracker_s);
        let holder_trackers = e.prop_dim("Struct", holder_s, "Trackers", 2, tracker_s);
        let holder_prop = e.prop("Struct", dt_cls, "Holder", 0, holder_s);
        for (fname, target_prop, is_elem) in
            [("CallScalar", scalar_prop, false), ("CallArray", arr_prop, true), ("CallWrong", wrong_prop, false)]
        {
            e.function(dt_cls, fname, &[], None, SCRIPT, |_| {
                let mut a = Asm::new();
                a.stmt().final_function(rec_exp, |a| {
                    if is_elem {
                        a.raw(&[EX_ARRAY_ELEMENT]).int_const(0).instance(target_prop);
                    } else {
                        a.instance(target_prop);
                    }
                    a.float_const(5.0);
                    a.raw(&[EX_NOTHING, EX_NOTHING, EX_NOTHING]);
                });
                a.stmt().raw(&[EX_RETURN, EX_NOTHING]);
                a.raw(&[EX_END_OF_SCRIPT]);
                Some(a)
            });
        }
        e.function(dt_cls, "CallNestedScalar", &[], None, SCRIPT, |_| {
            let mut a = Asm::new();
            a.stmt().final_function(rec_exp, |a| {
                a.struct_member(holder_scalar, holder_s, |a| {
                    a.instance(holder_prop);
                });
                a.float_const(5.0);
                a.raw(&[EX_NOTHING, EX_NOTHING, EX_NOTHING]);
            });
            a.stmt().raw(&[EX_RETURN, EX_NOTHING]);
            a.raw(&[EX_END_OF_SCRIPT]);
            Some(a)
        });
        e.function(dt_cls, "CallNestedArray", &[], None, SCRIPT, |_| {
            let mut a = Asm::new();
            a.stmt().final_function(rec_exp, |a| {
                a.raw(&[EX_ARRAY_ELEMENT]).int_const(0).struct_member(holder_trackers, holder_s, |a| {
                    a.instance(holder_prop);
                });
                a.float_const(5.0);
                a.raw(&[EX_NOTHING, EX_NOTHING, EX_NOTHING]);
            });
            a.stmt().raw(&[EX_RETURN, EX_NOTHING]);
            a.raw(&[EX_END_OF_SCRIPT]);
            Some(a)
        });
        let bytes = e.t.p.build();
        let dir = std::env::temp_dir().join(format!("ow-recent-dmg-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let defs = DefStore::from_synthetic(&dir, &[("Engine.upk", bytes.as_slice())], IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
        let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
        register(&mut vm).unwrap();
        let cls = vm.find_class("Engine.DamageTypeDefinition").unwrap();
        let host = vm.space.alloc(cls, "Host", None, Origin::Runtime).unwrap();
        let ty = vm.space.classes.struct_by_path(TRACKER_STRUCT).unwrap();
        let mut init = vm.space.classes.zero_value(&PropKind::Struct(ty));
        for (n, v) in [("TotalDamage", 1.0), ("HealthDamage", 0.5), ("ShieldDamage", 0.5)] {
            assert!(crate::hit::access::set_field(&vm, &mut init, n, Value::Float(v)));
        }
        let sp = vm.space.prop(cls, "ScalarTracker").unwrap();
        vm.space.write(host, PropAddr::scalar(sp), init.clone()).unwrap();
        let ap = vm.space.prop(cls, "ArrayTrackers").unwrap();
        vm.space.write(host, PropAddr::element(ap, 0), init.clone()).unwrap();
        let hp = vm.space.prop(cls, "Holder").unwrap();
        let holder_ty = vm.space.classes.struct_by_path("Engine.DamageTypeDefinition.TrackerHolder").unwrap();
        let holder_val = Value::structure(holder_ty, vec![init.clone(), init.clone(), init.clone()]);
        vm.space.write(host, PropAddr::scalar(hp), holder_val).unwrap();
        // Corrupt BadOutSlot (declared Int) to hold a tracker struct so read succeeds but `check_out` fails `check_write_in`.
        let wp_name = vm.space.names.find("BadOutSlot").unwrap();
        let wp_slot = vm
            .space
            .classes
            .layout(cls)
            .own_decls()
            .find_map(|(s, d)| (d.name == wp_name).then_some(s as usize))
            .unwrap();
        vm.space.heap.get_mut(host).unwrap().slots[wp_slot] = init;

        // 1. Scalar out property succeeds through alias.
        let f_ok = vm.find_function("Engine.DamageTypeDefinition.CallScalar").unwrap();
        vm.call(f_ok, Some(host), vec![]).unwrap();
        let after = vm.space.read(host, PropAddr::scalar(sp)).unwrap().clone();
        assert_eq!(crate::hit::access::field(&vm, &after, "TotalDamage"), Some(Value::Float(6.0)));
        assert_eq!(crate::hit::access::field(&vm, &after, "HealthDamage"), Some(Value::Float(5.5)));
        assert_eq!(crate::hit::access::field(&vm, &after, "ShieldDamage"), Some(Value::Float(0.5)));

        // 2. Top-level fixed-array out property (`array_dim == 2`) -> VmError::Script, zero writes.
        let f_arr = vm.find_function("Engine.DamageTypeDefinition.CallArray").unwrap();
        let before_arr = vm.space.heap.committed_writes();
        script(vm.call(f_arr, Some(host), vec![]));
        assert_eq!(vm.space.heap.committed_writes(), before_arr);

        // 2b. Nested scalar field (`Holder.ScalarTracker`, `Place::In` with `array_dim == 1`) succeeds through alias.
        let f_nested_ok = vm.find_function("Engine.DamageTypeDefinition.CallNestedScalar").unwrap();
        vm.call(f_nested_ok, Some(host), vec![]).unwrap();
        let after_holder = vm.space.read(host, PropAddr::scalar(hp)).unwrap().clone();
        let nested_scalar = crate::hit::access::field(&vm, &after_holder, "ScalarTracker").unwrap();
        assert_eq!(crate::hit::access::field(&vm, &nested_scalar, "TotalDamage"), Some(Value::Float(6.0)));
        assert_eq!(crate::hit::access::field(&vm, &nested_scalar, "HealthDamage"), Some(Value::Float(5.5)));

        // 2c. Nested fixed-array field (`Holder.Trackers[0]`, `Place::In` with `array_dim == 2`) -> VmError::Script, zero writes!
        let f_nested_arr = vm.find_function("Engine.DamageTypeDefinition.CallNestedArray").unwrap();
        let before_nested = vm.space.heap.committed_writes();
        script(vm.call(f_nested_arr, Some(host), vec![]));
        assert_eq!(vm.space.heap.committed_writes(), before_nested);

        // 3. Malformed out storage failing `check_out` -> VmError::Script, zero writes.
        let f_bad = vm.find_function("Engine.DamageTypeDefinition.CallWrong").unwrap();
        let before_bad = vm.space.heap.committed_writes();
        script(vm.call(f_bad, Some(host), vec![]));
        assert_eq!(vm.space.heap.committed_writes(), before_bad);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

// --- Tests 4 and 5: shield-stage AdjustDamage tracking, preflight guards, HUD toggle & shield penetration -----------

#[test]
fn shield_stage_updates_recent_damage_and_severity_on_ai_hit() {
    let mut x = fx();
    // Install GlobalsDefinition with GlobalAIDamageScale = 1.0 for stage 1.
    let gdef = x.make("WillowGame.GlobalsDefinition");
    let one_init = Value::structure(
        x.init_data,
        vec![Value::Float(1.0), Value::Object(None), Value::Object(None), Value::Float(1.0)],
    );
    x.set(gdef, "GlobalAIDamageScale", one_init);
    x.vm.service::<crate::hit::CombatState>().unwrap().borrow_mut().globals = Some(gdef);

    let (victim, _mgr, pool) = x.shielded_victim(100.0, 200.0);
    // Attach a non-tracking flesh hit region for stage 11.
    let region = x.make("WillowGame.HitRegionDefinition");
    x.set(region, "DefaultDamageSurfaceType", Value::Byte(1));
    let resp_ty = x.vm.space.classes.struct_by_path("WillowGame.HitRegionImpactResponse").unwrap();
    x.set(region, "DefaultImpactResponse", Value::structure(resp_ty, vec![Value::Float(1.0)]));
    let body = x.make("WillowGame.BodyClassDefinition");
    x.set(body, "DefaultHitRegion", Value::Object(Some(region)));
    x.set(victim, "BodyClass", Value::Object(Some(body)));

    let dt = x.damage_type(1.0);
    let ai_pawn = x.make("WillowGame.WillowAIPawn");
    let mind = x.make("WillowGame.WillowMind");
    x.set(mind, "MyWillowPawn", Value::Object(Some(ai_pawn)));
    let pipe = x.pipeline_with_threshold(0.8);
    x.set(pipe, "DamageTypeDef", Value::Object(Some(dt)));

    // Positive non-depleting shield hit (20 of 100, max 200) from AI WillowMind with no PlayerMaster:
    // updates RecentDamage (Total 5 -> 25, Shield 3 -> 23, Health stays 2), pool 100 -> 80, DamageSeverityPercent = 0.1.
    let res = x
        .vm
        .call(
            x.adjust_fn,
            Some(pipe),
            vec![
                Value::Float(20.0),
                Value::Float(0.0),
                Value::Object(Some(victim)),
                Value::Object(Some(mind)),
                Value::Float(0.0),
                Value::Class(None),
            ],
        )
        .unwrap();
    assert_eq!(x.get(pool, "CurrentValue"), Value::Float(80.0));
    assert_eq!(x.get(victim, "RecentDamage"), x.tracker_val(25.0, 2.0, 23.0));
    assert_eq!(crate::hit::access::field(&x.vm, &res.ret, "DamageDealtToShields"), Some(Value::Float(20.0)));
    assert_eq!(crate::hit::access::field(&x.vm, &res.ret, "DamageSeverityPercent"), Some(Value::Float(0.1)));
    assert_eq!(crate::hit::access::field(&x.vm, &res.ret, "FinalDamage"), Some(Value::Float(0.0)));

    // Review r1/r2 of #834: base `Engine.DamageTypeDefinition` (no `ShieldDamageModifier`, not
    // `WillowGame.WillowDamageTypeDefinition`) absorbs shield with factor 1.0 and computes severity, but produces
    // `WillowDamageTypeDef == None` so `RecentDamage` is untouched.
    let base_dt = x.base_damage_type();
    x.set(pipe, "DamageTypeDef", Value::Object(Some(base_dt)));
    let res_base = x
        .vm
        .call(
            x.adjust_fn,
            Some(pipe),
            vec![
                Value::Float(10.0),
                Value::Float(0.0),
                Value::Object(Some(victim)),
                Value::Object(Some(mind)),
                Value::Float(0.0),
                Value::Class(None),
            ],
        )
        .unwrap();
    assert_eq!(x.get(pool, "CurrentValue"), Value::Float(70.0));
    assert_eq!(x.get(victim, "RecentDamage"), x.tracker_val(25.0, 2.0, 23.0), "base DamageTypeDefinition skips RecentDamage");
    assert_eq!(crate::hit::access::field(&x.vm, &res_base.ret, "DamageSeverityPercent"), Some(Value::Float(0.05)));
}

#[test]
fn shield_stage_preflight_guards_hud_toggle_and_penetration_refusal() {
    let mut x = fx();
    let (victim, _mgr, pool) = x.shielded_victim(100.0, 100.0);
    let pipe = x.pipeline_with_threshold(0.8);
    let dt = x.damage_type(1.0);
    let mind = x.make("WillowGame.WillowMind");
    let ai_pawn = x.make("WillowGame.WillowAIPawn");
    x.set(mind, "MyWillowPawn", Value::Object(Some(ai_pawn)));
    let wpc = x.make("WillowGame.WillowPlayerController");
    let plain_ctrl = x.make("Engine.Controller");

    // 1. WillowDamageTypeDef None -> RecentDamage untouched (pool absorbs, recent_damage is None).
    let plan = plan_shield(&mut x.vm, Some(pipe), victim, Some(plain_ctrl), false, None, None, 20.0).unwrap().unwrap();
    assert!(plan.recent_damage.is_none());
    assert_eq!(plan.severity_percent, Some(0.2));
    commit_shield(&mut x.vm, &plan).unwrap();
    assert_eq!(x.get(victim, "RecentDamage"), x.tracker_val(5.0, 2.0, 3.0));
    x.set(pool, "CurrentValue", Value::Float(100.0));

    // 2. Unloaded DamagedPawn or unloaded WillowMind DamageInstigator -> NotRead, zero writes.
    let cold_pawn = x.lazy("WillowGame.WillowPawn");
    let cold_mind = x.lazy("WillowGame.WillowMind");
    let before = x.marks();
    not_read(plan_shield(&mut x.vm, Some(pipe), cold_pawn, Some(mind), false, None, Some(dt), 10.0));
    not_read(plan_shield(&mut x.vm, Some(pipe), victim, Some(cold_mind), false, None, Some(dt), 10.0));
    assert_eq!(x.marks(), before);

    // 3. WillowPlayerController instigator (non-bullet source):
    //    - headless HUD setting OFF -> LayerAbsent(HUD_LAYER, HUD_FEEDBACK, RECORD_GAPS), zero writes;
    //    - headless HUD setting ON -> commits shield + RecentDamage and logs HEADLESS_NOTIFY_LINE;
    //    - fractional bullet penetration chance refuses with NotPorted(PENETRATION_ROLL) even with headless HUD ON!
    let before_wpc = x.marks();
    match plan_shield(&mut x.vm, Some(pipe), victim, Some(wpc), true, Some(x.melee_src), Some(dt), 10.0) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::LayerAbsent(HUD_LAYER));
            assert_eq!(n.what.as_ref(), HUD_FEEDBACK);
            assert_eq!(n.record, RECORD_GAPS);
        }
        other => panic!("expected HUD LayerAbsent, got {other:?}"),
    }
    assert_eq!(x.marks(), before_wpc);
    // Also via WillowMind whose WillowAIPawn.PlayerMaster is a WillowPlayerController.
    x.set(ai_pawn, "PlayerMaster", Value::Object(Some(wpc)));
    let before_mind_master = x.marks();
    match plan_shield(&mut x.vm, Some(pipe), victim, Some(mind), false, Some(x.melee_src), Some(dt), 10.0) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::LayerAbsent(HUD_LAYER));
            assert_eq!(n.what.as_ref(), HUD_FEEDBACK);
            assert_eq!(n.record, RECORD_GAPS);
        }
        other => panic!("expected HUD LayerAbsent via WillowMind, got {other:?}"),
    }
    assert_eq!(x.marks(), before_mind_master);

    enable_headless_recent_damage_hud_no_op(&mut x.vm).unwrap();
    // Fractional penetration chance (0.001 < 25.0 < 100.0) still refuses with NotPorted(PENETRATION_ROLL) even with
    // headless HUD on; chance == 0.0 passes penetration cleanly and absorbs!
    x.set(wpc, "PercentChanceInstigatedBulletDmgIgnoresShields", Value::Float(25.0));
    let before_pen = x.marks();
    match plan_shield(&mut x.vm, Some(pipe), victim, Some(wpc), true, Some(x.bullet_src), Some(dt), 10.0) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotPorted);
            assert_eq!(n.what.as_ref(), crate::shield_depleted::PENETRATION_ROLL);
        }
        other => panic!("expected NotPorted(PENETRATION_ROLL), got {other:?}"),
    }
    assert_eq!(x.marks(), before_pen);
    x.set(wpc, "PercentChanceInstigatedBulletDmgIgnoresShields", Value::Float(0.0));
    let plan_bullet0 = plan_shield(&mut x.vm, Some(pipe), victim, Some(wpc), true, Some(x.bullet_src), Some(dt), 10.0).unwrap().unwrap();
    assert_eq!(plan_bullet0.absorbed, 10.0);
    // Non-bullet source from player instigator succeeds under headless HUD and logs HEADLESS_NOTIFY_LINE.
    let log_before = x.vm.log.len();
    let plan_wpc = plan_shield(&mut x.vm, Some(pipe), victim, Some(wpc), true, Some(x.melee_src), Some(dt), 10.0).unwrap().unwrap();
    assert_eq!((plan_wpc.resist_notify, plan_wpc.absorb_notify), (NotifyAction::None, NotifyAction::HeadlessHudNoOp));
    commit_shield(&mut x.vm, &plan_wpc).unwrap();
    assert_eq!(&x.vm.log[log_before..], &[HEADLESS_NOTIFY_LINE]);
    assert_eq!(x.get(victim, "RecentDamage"), x.tracker_val(15.0, 2.0, 13.0));
    x.set(pool, "CurrentValue", Value::Float(100.0));
    x.set(victim, "RecentDamage", x.tracker_val(5.0, 2.0, 3.0));

    // 4. Malformed RecentDamage (wrong struct, fixed array), overflow, invalid max_shield -> VmError::Script, zero writes.
    for bad_max in [0.0f32, -10.0, f32::NAN, f32::INFINITY] {
        x.set(pool, "MaxValue", Value::Float(bad_max));
        let b = x.marks();
        script(plan_shield(&mut x.vm, Some(pipe), victim, Some(plain_ctrl), false, None, Some(dt), 10.0));
        assert_eq!(x.marks(), b, "max_shield {bad_max} wrote nothing");
    }
    x.set(pool, "MaxValue", Value::Float(100.0));

    // Overflowing RecentDamage sum on non-depleting hit (`f32::MAX` + `1e38` -> inf) -> VmError::Script, zero writes.
    x.set(victim, "RecentDamage", x.tracker_val(f32::MAX, 0.0, 0.0));
    x.set(pool, "CurrentValue", Value::Float(f32::MAX));
    x.set(pool, "MaxValue", Value::Float(f32::MAX));
    let b_ovf2 = x.marks();
    script(plan_shield(&mut x.vm, Some(pipe), victim, Some(plain_ctrl), false, None, Some(dt), 1.0e38));
    assert_eq!(x.marks(), b_ovf2);
    x.set(pool, "CurrentValue", Value::Float(100.0));
    x.set(pool, "MaxValue", Value::Float(100.0));

    // Wrong struct type and fixed-array RecentDamage on pawn -> VmError::Script, zero writes.
    for bad_cls in ["Test.WrongTrackerPawn", "Test.ArrayTrackerPawn"] {
        let bad_v = x.make(bad_cls);
        let sref = x.get(victim, "ShieldArmor");
        x.set(bad_v, "ShieldArmor", sref);
        let b = x.marks();
        script(plan_shield(&mut x.vm, Some(pipe), bad_v, Some(plain_ctrl), false, None, Some(dt), 10.0));
        assert_eq!(x.marks(), b);
    }
}

/// Review r1 of #834 (findings 2, 3, 4, 5):
/// - Resist feedback compares against `WillowDamagePipeline.ResistDamageReductionThreshold` independently of positive
///   absorption, emitting resist-then-absorption log lines in order; base `Engine.DamageTypeDefinition` skips both
///   resist feedback and `RecentDamage`.
/// - Actual shield delta `S_before - S_after` governs `RecentDamage`, `DamageSeverityPercent`, and absorption notify
///   (rounding back to `S_before`, `MinValue` clamping, and `bIntegerOnlyUpdates` truncation).
/// - Missing or fixed-array `DamageSeverityPercent` on `DamageEventSummary` fails before pool and tracker commit.
#[test]
fn shield_stage_resist_threshold_order_actual_delta_and_severity_schema() {
    let mut x = fx();
    enable_headless_recent_damage_hud_no_op(&mut x.vm).unwrap();
    let (victim, _mgr, pool) = x.shielded_victim(100.0, 100.0);
    let wpc = x.make("WillowGame.WillowPlayerController");
    let pipe = x.pipeline_with_threshold(0.8);

    // 1. Resisted with 0 absorption (factor 0.0 < threshold 0.8): emits ONLY resist log line.
    let dt_zero = x.damage_type(0.0);
    let log0 = x.vm.log.len();
    let plan0 = plan_shield(&mut x.vm, Some(pipe), victim, Some(wpc), true, Some(x.melee_src), Some(dt_zero), 20.0)
        .unwrap()
        .unwrap();
    assert_eq!((plan0.dealt, plan0.resist_notify, plan0.absorb_notify), (0.0, NotifyAction::HeadlessHudNoOp, NotifyAction::None));
    commit_shield(&mut x.vm, &plan0).unwrap();
    assert_eq!(&x.vm.log[log0..], &[HEADLESS_RESIST_NOTIFY_LINE]);

    // 2. Resisted with positive absorption (factor 0.5 < threshold 0.8, dealt 10.0 > 0): emits resist THEN absorption!
    let dt_half = x.damage_type(0.5);
    let log1 = x.vm.log.len();
    let plan1 = plan_shield(&mut x.vm, Some(pipe), victim, Some(wpc), true, Some(x.melee_src), Some(dt_half), 20.0)
        .unwrap()
        .unwrap();
    assert_eq!(
        (plan1.dealt, plan1.resist_notify, plan1.absorb_notify),
        (10.0, NotifyAction::HeadlessHudNoOp, NotifyAction::HeadlessHudNoOp)
    );
    commit_shield(&mut x.vm, &plan1).unwrap();
    assert_eq!(&x.vm.log[log1..], &[HEADLESS_RESIST_NOTIFY_LINE, HEADLESS_NOTIFY_LINE]);
    assert_eq!(x.get(pool, "CurrentValue"), Value::Float(90.0));
    assert_eq!(x.get(victim, "RecentDamage"), x.tracker_val(15.0, 2.0, 13.0));

    // 3. Non-resisted (factor 0.8 >= threshold 0.8, even though < 1.0!): emits ONLY absorption log line.
    let dt_eq = x.damage_type(0.8);
    let log2 = x.vm.log.len();
    let plan2 = plan_shield(&mut x.vm, Some(pipe), victim, Some(wpc), true, Some(x.melee_src), Some(dt_eq), 20.0)
        .unwrap()
        .unwrap();
    assert_eq!((plan2.resist_notify, plan2.absorb_notify), (NotifyAction::None, NotifyAction::HeadlessHudNoOp));
    commit_shield(&mut x.vm, &plan2).unwrap();
    assert_eq!(&x.vm.log[log2..], &[HEADLESS_NOTIFY_LINE]);

    // 4. Review r2 of #834: base `Engine.DamageTypeDefinition` (no `ShieldDamageModifier` declared) uses factor 1.0,
    // absorbs 20.0, and skips both resist notify (even with threshold 2.0 > 1.0) and `RecentDamage`.
    x.set(pool, "CurrentValue", Value::Float(100.0));
    x.set(victim, "RecentDamage", x.tracker_val(5.0, 2.0, 3.0));
    x.set(pipe, "ResistDamageReductionThreshold", Value::Float(2.0));
    let base_dt = x.base_damage_type();
    let log3 = x.vm.log.len();
    let plan_base = plan_shield(&mut x.vm, Some(pipe), victim, Some(wpc), true, Some(x.melee_src), Some(base_dt), 20.0)
        .unwrap()
        .unwrap();
    assert_eq!((plan_base.absorbed, plan_base.dealt, plan_base.carry), (20.0, 20.0, 0.0));
    assert!(plan_base.recent_damage.is_none());
    assert_eq!((plan_base.resist_notify, plan_base.absorb_notify), (NotifyAction::None, NotifyAction::HeadlessHudNoOp));
    commit_shield(&mut x.vm, &plan_base).unwrap();
    assert_eq!(&x.vm.log[log3..], &[HEADLESS_NOTIFY_LINE]);
    assert_eq!(x.get(pool, "CurrentValue"), Value::Float(80.0));
    assert_eq!(x.get(victim, "RecentDamage"), x.tracker_val(5.0, 2.0, 3.0));
    x.set(pipe, "ResistDamageReductionThreshold", Value::Float(0.8));

    // 5. Actual shield delta `S_before - S_after` (finding 4):
    // 5a. Floating-point rounding back to `S_before`: 1e8 - 1.0 == 1e8 in f32 -> dealt == 0.0 -> no severity/RecentDamage/notify.
    x.set(pool, "CurrentValue", Value::Float(1.0e8));
    x.set(pool, "MaxValue", Value::Float(1.0e8));
    x.set(pool, "MinValue", Value::Float(0.0));
    let dt_one = x.damage_type(1.0);
    let plan_round = plan_shield(&mut x.vm, Some(pipe), victim, Some(wpc), true, Some(x.melee_src), Some(dt_one), 1.0)
        .unwrap()
        .unwrap();
    assert_eq!(plan_round.dealt, 0.0);
    assert_eq!(plan_round.severity_percent, None);
    assert!(plan_round.recent_damage.is_none());
    assert_eq!(plan_round.absorb_notify, NotifyAction::None);

    // 5b. `MinValue` clamping: shield 50, MinValue 20, MaxValue 100, damage 40 -> stored 20, actual delta 30 (not 40)!
    x.set(victim, "RecentDamage", x.tracker_val(5.0, 2.0, 3.0));
    x.set(pool, "CurrentValue", Value::Float(50.0));
    x.set(pool, "MinValue", Value::Float(20.0));
    x.set(pool, "MaxValue", Value::Float(100.0));
    let plan_clamp = plan_shield(&mut x.vm, Some(pipe), victim, Some(wpc), true, Some(x.melee_src), Some(dt_one), 40.0)
        .unwrap()
        .unwrap();
    assert_eq!(plan_clamp.absorbed, 40.0);
    assert_eq!(plan_clamp.dealt, 30.0);
    assert_eq!(plan_clamp.severity_percent, Some(0.3));
    commit_shield(&mut x.vm, &plan_clamp).unwrap();
    assert_eq!(x.get(pool, "CurrentValue"), Value::Float(20.0));
    assert_eq!(x.get(victim, "RecentDamage"), x.tracker_val(35.0, 2.0, 33.0));

    // 5c. `bIntegerOnlyUpdates` truncation: shield 100, MinValue 0, MaxValue 100, damage 10.6 -> trunc(89.4)=89 -> delta 11!
    let rdef = x.make("Engine.ResourceDefinition");
    x.set(rdef, "bIntegerOnlyUpdates", Value::Bool(true));
    let pdef = x.make("Engine.ResourcePoolDefinition");
    x.set(pdef, "Resource", Value::Object(Some(rdef)));
    x.set(pool, "Definition", Value::Object(Some(pdef)));
    x.set(pool, "CurrentValue", Value::Float(100.0));
    x.set(pool, "MinValue", Value::Float(0.0));
    x.set(victim, "RecentDamage", x.tracker_val(5.0, 2.0, 3.0));
    let plan_trunc = plan_shield(&mut x.vm, Some(pipe), victim, Some(wpc), true, Some(x.melee_src), Some(dt_one), 10.6)
        .unwrap()
        .unwrap();
    assert_eq!(plan_trunc.dealt, 11.0);
    assert_eq!(plan_trunc.severity_percent, Some(0.11));
    commit_shield(&mut x.vm, &plan_trunc).unwrap();
    assert_eq!(x.get(pool, "CurrentValue"), Value::Float(89.0));
    assert_eq!(x.get(victim, "RecentDamage"), x.tracker_val(16.0, 2.0, 14.0));
    x.set(pool, "Definition", Value::Object(None));

    // 6. Missing or fixed-array `DamageSeverityPercent` on `DamageEventSummary` fails before pool/tracker commit (finding 5).
    let object = x.vm.space.classes.by_path("Core.Object").unwrap();
    let o = PropKind::Object { class: object };
    let byte = PropKind::Byte { enum_: None };
    let gdef = x.make("WillowGame.GlobalsDefinition");
    let one_init = Value::structure(
        x.init_data,
        vec![Value::Float(1.0), Value::Object(None), Value::Object(None), Value::Float(1.0)],
    );
    x.set(gdef, "GlobalAIDamageScale", one_init);
    x.vm.service::<crate::hit::CombatState>().unwrap().borrow_mut().globals = Some(gdef);
    let region = x.make("WillowGame.HitRegionDefinition");
    x.set(region, "DefaultDamageSurfaceType", Value::Byte(1));
    let resp_ty = x.vm.space.classes.struct_by_path("WillowGame.HitRegionImpactResponse").unwrap();
    x.set(region, "DefaultImpactResponse", Value::structure(resp_ty, vec![Value::Float(1.0)]));
    let body = x.make("WillowGame.BodyClassDefinition");
    x.set(body, "DefaultHitRegion", Value::Object(Some(region)));
    x.set(victim, "BodyClass", Value::Object(Some(body)));
    let plain_ctrl = x.make("Engine.Controller");

    for (tag, severity_dim) in [("MissingSev", None), ("ArraySev", Some(2i32))] {
        let mut sfields = vec![
            decl(&mut x.vm, crate::damage::TAG_LISTS[0], byte.clone()).with_array_dim(8),
            decl(&mut x.vm, crate::damage::TAG_LISTS[1], byte.clone()).with_array_dim(8),
            decl(&mut x.vm, "InitialDamage", PropKind::Float),
            decl(&mut x.vm, "PreviousHealth", PropKind::Float),
            decl(&mut x.vm, "ShieldReduction", PropKind::Float),
            decl(&mut x.vm, "DamageDealtToShields", PropKind::Float),
            decl(&mut x.vm, "HitRegionCapReduction", PropKind::Float),
            decl(&mut x.vm, "ProtectionTimerReduction", PropKind::Float),
            decl(&mut x.vm, "FinalDamage", PropKind::Float),
        ];
        if let Some(dim) = severity_dim {
            sfields.push(decl(&mut x.vm, "DamageSeverityPercent", PropKind::Float).with_array_dim(dim));
        }
        let s_ty = x.vm.space.classes.define_struct(&format!("Test.{tag}.DamageEventSummary"), None, sfields).unwrap();
        let p_props = vec![
            decl(&mut x.vm, "DamageSummary", PropKind::Struct(s_ty)),
            decl(&mut x.vm, "DamageTypeDef", o.clone()),
            decl(&mut x.vm, "ResistDamageReductionThreshold", PropKind::Float),
        ];
        let p_cls = x.vm.space.classes.define(&format!("Test.{tag}Pipeline"), Some(object), p_props).unwrap();
        let bad_pipe = x.vm.space.alloc(p_cls, tag, None, Origin::Runtime).unwrap();
        x.set(bad_pipe, "DamageTypeDef", Value::Object(Some(dt_one)));
        x.set(pool, "CurrentValue", Value::Float(100.0));
        x.set(victim, "RecentDamage", x.tracker_val(5.0, 2.0, 3.0));
        let err = x
            .vm
            .call(
                x.adjust_fn,
                Some(bad_pipe),
                vec![
                    Value::Float(20.0),
                    Value::Float(0.0),
                    Value::Object(Some(victim)),
                    Value::Object(Some(plain_ctrl)),
                    Value::Float(0.0),
                    Value::Class(None),
                ],
            )
            .unwrap_err();
        assert!(
            matches!(&err, VmError::Script { message, .. } if message.contains("DamageSeverityPercent")),
            "{tag}: expected DamageSeverityPercent script error, got {err:?}"
        );
        assert_eq!(x.get(pool, "CurrentValue"), Value::Float(100.0), "{tag}: shield pool untouched");
        assert_eq!(x.get(victim, "RecentDamage"), x.tracker_val(5.0, 2.0, 3.0), "{tag}: RecentDamage untouched");
    }

    // 7. Review r2 of #834: `WillowDamagePipeline.ResistDamageReductionThreshold` rejects fixed arrays, non-float
    // declarations, and non-finite values with `VmError::Script` and zero writes.
    x.set(pool, "CurrentValue", Value::Float(100.0));
    x.set(victim, "RecentDamage", x.tracker_val(5.0, 2.0, 3.0));
    for (tag, thresh_decl) in [
        ("ArrayThresh", decl(&mut x.vm, "ResistDamageReductionThreshold", PropKind::Float).with_array_dim(2)),
        ("IntThresh", decl(&mut x.vm, "ResistDamageReductionThreshold", PropKind::Int)),
    ] {
        let p_cls = x
            .vm
            .space
            .classes
            .define(&format!("Test.{tag}Pipeline"), Some(object), vec![thresh_decl])
            .unwrap();
        let bad_pipe = x.vm.space.alloc(p_cls, tag, None, Origin::Runtime).unwrap();
        let before = x.marks();
        let err = plan_shield(&mut x.vm, Some(bad_pipe), victim, Some(wpc), true, Some(x.melee_src), Some(dt_one), 10.0)
            .unwrap_err();
        assert!(
            matches!(&err, VmError::Script { message, .. } if message.contains("ResistDamageReductionThreshold")),
            "{tag}: expected ResistDamageReductionThreshold script error, got {err:?}"
        );
        assert_eq!(x.marks(), before, "{tag}: zero writes");
    }
    for bad_thresh in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        x.set(pipe, "ResistDamageReductionThreshold", Value::Float(bad_thresh));
        let before = x.marks();
        let err = plan_shield(&mut x.vm, Some(pipe), victim, Some(wpc), true, Some(x.melee_src), Some(dt_one), 10.0)
            .unwrap_err();
        assert!(
            matches!(&err, VmError::Script { message, .. } if message.contains("ResistDamageReductionThreshold")),
            "threshold {bad_thresh}: expected ResistDamageReductionThreshold script error, got {err:?}"
        );
        assert_eq!(x.marks(), before, "threshold {bad_thresh}: zero writes");
    }
}

/// Gaps section 2.1-2.2 (UNVERIFIED in game): exhaustive `Controller.NotifyRecentDamage` dispatch across
/// `Engine.PlayerController` (no-op), multi-hop `WillowMind -> WillowMind -> WillowPlayerController`, cyclic
/// `PlayerMaster` (`VmError::Script`), non-`Controller` (`VmError::Script`), and `LayerAbsent(HUD_LAYER)` vs
/// `HeadlessHudNoOp`.
#[test]
fn notify_recent_damage_dispatch_covers_player_controller_chained_mind_cycles_and_non_controllers() {
    let mut x = fx();
    let plain_pc = x.make("Engine.PlayerController");
    let wpc = x.make("WillowGame.WillowPlayerController");
    let non_ctrl = x.make("Engine.DamageTypeDefinition");

    // 1. Plain Engine.PlayerController (outside WillowPlayerController): native no-op.
    assert_eq!(plan_notify_recent_damage(&x.vm, Some(plain_pc), "NotifyTest").unwrap(), NotifyAction::None);

    // 2. Non-Controller direct instigator: VmError::Script.
    script(plan_notify_recent_damage(&x.vm, Some(non_ctrl), "NotifyTest"));

    // 3. WillowMind -> WillowAIPawn -> PlayerMaster = Engine.PlayerController: native no-op.
    let ai1 = x.make("WillowGame.WillowAIPawn");
    let mind1 = x.make("WillowGame.WillowMind");
    x.set(mind1, "MyWillowPawn", Value::Object(Some(ai1)));
    x.set(ai1, "PlayerMaster", Value::Object(Some(plain_pc)));
    assert_eq!(plan_notify_recent_damage(&x.vm, Some(mind1), "NotifyTest").unwrap(), NotifyAction::None);

    // 4. WillowMind -> WillowAIPawn -> PlayerMaster = non-Controller: VmError::Script.
    x.set(ai1, "PlayerMaster", Value::Object(Some(non_ctrl)));
    script(plan_notify_recent_damage(&x.vm, Some(mind1), "NotifyTest"));

    // 5. Multi-hop WillowMind -> WillowMind -> WillowPlayerController: LayerAbsent when headless off, HeadlessHudNoOp when on.
    let ai2 = x.make("WillowGame.WillowAIPawn");
    let mind2 = x.make("WillowGame.WillowMind");
    x.set(mind2, "MyWillowPawn", Value::Object(Some(ai2)));
    x.set(ai1, "PlayerMaster", Value::Object(Some(mind2)));
    x.set(ai2, "PlayerMaster", Value::Object(Some(wpc)));
    match plan_notify_recent_damage(&x.vm, Some(mind1), "NotifyTest") {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::LayerAbsent(HUD_LAYER));
            assert_eq!(n.what.as_ref(), HUD_FEEDBACK);
            assert_eq!(n.record, RECORD_GAPS);
        }
        other => panic!("expected LayerAbsent, got {other:?}"),
    }
    enable_headless_recent_damage_hud_no_op(&mut x.vm).unwrap();
    assert_eq!(plan_notify_recent_damage(&x.vm, Some(mind1), "NotifyTest").unwrap(), NotifyAction::HeadlessHudNoOp);

    // 6. Cyclic WillowMind -> WillowMind -> WillowMind: VmError::Script (no infinite loop).
    x.set(ai2, "PlayerMaster", Value::Object(Some(mind1)));
    script(plan_notify_recent_damage(&x.vm, Some(mind1), "NotifyTest"));

    // 7. Class ancestry is checked before residency: cold wrong-class handles must not be masked by NotRead.
    let cold_non_ctrl = x.lazy("Engine.DamageTypeDefinition");
    let cold_plain_ctrl = x.lazy("Engine.Controller");
    let cold_mind = x.lazy("WillowGame.WillowMind");
    let cold_non_ai_pawn = x.lazy("WillowGame.WillowPawn");
    let cold_ai_pawn = x.lazy("WillowGame.WillowAIPawn");
    let ai_cold_master = x.make("WillowGame.WillowAIPawn");
    let mind_cold_master = x.make("WillowGame.WillowMind");
    x.set(mind_cold_master, "MyWillowPawn", Value::Object(Some(ai_cold_master)));
    x.set(ai_cold_master, "PlayerMaster", Value::Object(Some(cold_non_ctrl)));
    let mind_cold_non_ai = x.make("WillowGame.WillowMind");
    x.set(mind_cold_non_ai, "MyWillowPawn", Value::Object(Some(cold_non_ai_pawn)));
    let mind_cold_ai = x.make("WillowGame.WillowMind");
    x.set(mind_cold_ai, "MyWillowPawn", Value::Object(Some(cold_ai_pawn)));
    let before_cold = x.marks();
    script(plan_notify_recent_damage(&x.vm, Some(cold_non_ctrl), "NotifyTest"));
    assert_eq!(plan_notify_recent_damage(&x.vm, Some(cold_plain_ctrl), "NotifyTest").unwrap(), NotifyAction::None);
    not_read(plan_notify_recent_damage(&x.vm, Some(cold_mind), "NotifyTest"));
    script(plan_notify_recent_damage(&x.vm, Some(mind_cold_master), "NotifyTest"));
    assert_eq!(plan_notify_recent_damage(&x.vm, Some(mind_cold_non_ai), "NotifyTest").unwrap(), NotifyAction::None);
    not_read(plan_notify_recent_damage(&x.vm, Some(mind_cold_ai), "NotifyTest"));
    assert_eq!(x.marks(), before_cold, "cold class checks must not write or load");
}

// --- Test 6: Reference unchanged ------------------------------------------------------------------------------------

#[test]
fn reference_binds_nothing_and_refuses_headless_setting() {
    let mut x = fx_in(ParityMode::Reference);
    register(&mut x.vm).unwrap();
    assert!(!x.vm.is_bound(x.record_fn));
    assert!(matches!(
        enable_headless_recent_damage_hud_no_op(&mut x.vm),
        Err(VmError::Registration { .. })
    ));
    // Review r1 of #834 (finding 7): exercise the production `hit.rs` (`crate::hit::Pack`) Reference binding directly.
    use ow_vm::api::NativePack;
    crate::hit::Pack.register(&mut x.vm).unwrap();
    assert!(x.vm.is_bound(x.record_fn));
    let dt = x.make("Engine.DamageTypeDefinition");
    let t0 = x.tracker_val(10.0, 4.0, 6.0);
    let out_h = x
        .vm
        .call(x.record_fn, Some(dt), vec![t0.clone(), Value::Float(2.5), Value::Object(None), Value::Object(None), Value::Bool(false)])
        .unwrap();
    assert_eq!(out_h.outs[0], x.tracker_val(12.5, 6.5, 6.0));
    let out_s = x
        .vm
        .call(x.record_fn, Some(dt), vec![t0, Value::Float(5.0), Value::Object(None), Value::Object(None), Value::Bool(true)])
        .unwrap();
    assert_eq!(out_s.outs[0], x.tracker_val(15.0, 4.0, 11.0));
    let events = x.vm.service::<crate::hit::CombatState>().unwrap().borrow().events.clone();
    assert!(events.iter().any(|n| n == "RecordRecentDamage damage=2.5"), "{events:?}");
    assert!(events.iter().any(|n| n == "RecordRecentDamage damage=5"), "{events:?}");
}
