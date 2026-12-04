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
use crate::shield_stage::{SHIELD_PENETRATION, commit_shield, plan_shield};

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
    let ctrl_props = vec![decl(&mut vm, "Pawn", o.clone())];
    let controller = vm.space.classes.define("Engine.Controller", Some(actor), ctrl_props).unwrap();
    let player_ctrl = vm.space.classes.define("Engine.PlayerController", Some(controller), vec![]).unwrap();
    let wpc = vm.space.classes.define("WillowGame.WillowPlayerController", Some(player_ctrl), vec![]).unwrap();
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
        decl(&mut vm, "ShieldDamageModifier", PropKind::Struct(init_data)),
        decl(&mut vm, "FleshDamageModifier", PropKind::Struct(init_data)),
        decl(&mut vm, "CharacterDamageTypeModifierAttribute", o.clone()),
    ];
    let dt_cls = vm.space.classes.define("Engine.DamageTypeDefinition", Some(object), dt_props).unwrap();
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
        let dt = self.make("Engine.DamageTypeDefinition");
        let init = Value::structure(
            self.init_data,
            vec![Value::Float(shield_mult), Value::Object(None), Value::Object(None), Value::Float(1.0)],
        );
        self.set(dt, "ShieldDamageModifier", init.clone());
        self.set(dt, "FleshDamageModifier", init);
        dt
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

        // 2. Fixed-array out property (`array_dim == 2`) -> VmError::Script, zero writes.
        let f_arr = vm.find_function("Engine.DamageTypeDefinition.CallArray").unwrap();
        let before_arr = vm.space.heap.committed_writes();
        script(vm.call(f_arr, Some(host), vec![]));
        assert_eq!(vm.space.heap.committed_writes(), before_arr);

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
    let pipe = x.make("WillowGame.WillowDamagePipeline");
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
}

#[test]
fn shield_stage_preflight_guards_hud_toggle_and_penetration_refusal() {
    let mut x = fx();
    let (victim, _mgr, pool) = x.shielded_victim(100.0, 100.0);
    let dt = x.damage_type(1.0);
    let mind = x.make("WillowGame.WillowMind");
    let ai_pawn = x.make("WillowGame.WillowAIPawn");
    x.set(mind, "MyWillowPawn", Value::Object(Some(ai_pawn)));
    let wpc = x.make("WillowGame.WillowPlayerController");
    let plain_ctrl = x.make("Engine.Controller");

    // 1. WillowDamageTypeDef None -> RecentDamage untouched (pool absorbs, recent_damage is None).
    let plan = plan_shield(&mut x.vm, victim, Some(plain_ctrl), false, None, None, 20.0).unwrap().unwrap();
    assert!(plan.recent_damage.is_none());
    assert_eq!(plan.severity_percent, Some(0.2));
    commit_shield(&mut x.vm, &plan).unwrap();
    assert_eq!(x.get(victim, "RecentDamage"), x.tracker_val(5.0, 2.0, 3.0));
    x.set(pool, "CurrentValue", Value::Float(100.0));

    // 2. Unloaded DamagedPawn or unloaded DamageInstigator -> NotRead, zero writes.
    let cold_pawn = x.lazy("WillowGame.WillowPawn");
    let cold_ctrl = x.lazy("Engine.Controller");
    let before = x.marks();
    not_read(plan_shield(&mut x.vm, cold_pawn, Some(mind), false, None, Some(dt), 10.0));
    not_read(plan_shield(&mut x.vm, victim, Some(cold_ctrl), false, None, Some(dt), 10.0));
    assert_eq!(x.marks(), before);

    // 3. WillowPlayerController instigator (non-bullet source):
    //    - headless HUD setting OFF -> NotRead(HUD_FEEDBACK), zero writes;
    //    - headless HUD setting ON -> commits shield + RecentDamage and logs HEADLESS_NOTIFY_LINE;
    //    - bullet source STILL refuses with NotRead(SHIELD_PENETRATION) even when headless HUD setting is ON!
    let before_wpc = x.marks();
    assert_eq!(
        not_read(plan_shield(&mut x.vm, victim, Some(wpc), true, Some(x.melee_src), Some(dt), 10.0)),
        HUD_FEEDBACK
    );
    assert_eq!(x.marks(), before_wpc);
    // Also via WillowMind whose WillowAIPawn.PlayerMaster is a WillowPlayerController.
    x.set(ai_pawn, "PlayerMaster", Value::Object(Some(wpc)));
    let before_mind_master = x.marks();
    assert_eq!(
        not_read(plan_shield(&mut x.vm, victim, Some(mind), false, Some(x.melee_src), Some(dt), 10.0)),
        HUD_FEEDBACK
    );
    assert_eq!(x.marks(), before_mind_master);

    enable_headless_recent_damage_hud_no_op(&mut x.vm).unwrap();
    // Bullet source from player instigator MUST still refuse at SHIELD_PENETRATION even with headless HUD on.
    let before_pen = x.marks();
    assert_eq!(
        not_read(plan_shield(&mut x.vm, victim, Some(wpc), true, Some(x.bullet_src), Some(dt), 10.0)),
        SHIELD_PENETRATION
    );
    assert_eq!(x.marks(), before_pen);
    // Non-bullet source from player instigator succeeds under headless HUD and logs HEADLESS_NOTIFY_LINE.
    let log_before = x.vm.log.len();
    let plan_wpc = plan_shield(&mut x.vm, victim, Some(wpc), true, Some(x.melee_src), Some(dt), 10.0).unwrap().unwrap();
    assert_eq!(plan_wpc.notify_action, NotifyAction::HeadlessHudNoOp);
    commit_shield(&mut x.vm, &plan_wpc).unwrap();
    assert!(x.vm.log[log_before..].iter().any(|l| l == HEADLESS_NOTIFY_LINE));
    assert_eq!(x.get(victim, "RecentDamage"), x.tracker_val(15.0, 2.0, 13.0));
    x.set(pool, "CurrentValue", Value::Float(100.0));
    x.set(victim, "RecentDamage", x.tracker_val(5.0, 2.0, 3.0));

    // 4. Malformed RecentDamage (wrong struct, fixed array), overflow, invalid max_shield -> VmError::Script, zero writes.
    for bad_max in [0.0f32, -10.0, f32::NAN, f32::INFINITY] {
        x.set(pool, "MaxValue", Value::Float(bad_max));
        let b = x.marks();
        script(plan_shield(&mut x.vm, victim, Some(plain_ctrl), false, None, Some(dt), 10.0));
        assert_eq!(x.marks(), b, "max_shield {bad_max} wrote nothing");
    }
    x.set(pool, "MaxValue", Value::Float(100.0));

    // Overflowing RecentDamage sum on non-depleting hit (`f32::MAX` + `1e38` -> inf) -> VmError::Script, zero writes.
    x.set(victim, "RecentDamage", x.tracker_val(f32::MAX, 0.0, 0.0));
    x.set(pool, "CurrentValue", Value::Float(f32::MAX));
    x.set(pool, "MaxValue", Value::Float(f32::MAX));
    let b_ovf2 = x.marks();
    script(plan_shield(&mut x.vm, victim, Some(plain_ctrl), false, None, Some(dt), 1.0e38));
    assert_eq!(x.marks(), b_ovf2);
    x.set(pool, "CurrentValue", Value::Float(100.0));
    x.set(pool, "MaxValue", Value::Float(100.0));

    // Wrong struct type and fixed-array RecentDamage on pawn -> VmError::Script, zero writes.
    for bad_cls in ["Test.WrongTrackerPawn", "Test.ArrayTrackerPawn"] {
        let bad_v = x.make(bad_cls);
        let sref = x.get(victim, "ShieldArmor");
        x.set(bad_v, "ShieldArmor", sref);
        let b = x.marks();
        script(plan_shield(&mut x.vm, bad_v, Some(plain_ctrl), false, None, Some(dt), 10.0));
        assert_eq!(x.marks(), b);
    }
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
}
