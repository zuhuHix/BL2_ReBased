//! Clean-room synthetic tests for `ShouldDamageSourcePenetrateShields`, `ShieldResourcePool` primed-state hook,
//! `WillowPawn`/`WillowAIPawn.OnShieldDepleted`, and stage 10 `ShieldVar` fallback (AGENTS.md rule 9: invented classes
//! and values). AI-assisted (Antigravity / Gemini 4 Neon).

use std::rc::Rc;

use ow_attr::AttributeSystem;
use ow_core::{Missing, ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_vm::api::{FunctionDecl, Vm};
use ow_vm::error::VmError;
use ow_world::actors::Actors;

use crate::combat_music::enable_threat_model_no_op;
use crate::recent_damage::{
    HUD_FEEDBACK, TRACKER_STRUCT, enable_headless_recent_damage_hud_no_op,
};
use crate::shield_stage::{check_commit, commit_shield, plan_shield};

use super::*;

struct Fx {
    vm: Vm,
    pool_ref_ty: StructId,
    init_ty: StructId,
    tracker_ty: StructId,
    bullet_cls: ClassId,
    sub_bullet_cls: ClassId,
    melee_cls: ClassId,
    pipe: ObjRef,
    primed_calls: Rc<std::cell::RefCell<Vec<(ObjRef, bool)>>>,
    watch_recent_victim: Rc<std::cell::RefCell<Option<ObjRef>>>,
    observed_recent_at_primed: Rc<std::cell::RefCell<Vec<Value>>>,
}

fn decl(vm: &mut Vm, name: &str, kind: PropKind) -> PropertyDecl {
    PropertyDecl::new(vm.space.names.intern(name), kind)
}

fn fx_in(mode: ParityMode) -> Fx {
    let mut vm = Vm::new(
        ObjectSpace::new(),
        DefStore::new_empty(),
        Rc::new(AttributeSystem::new_empty()),
        mode,
    );
    crate::hit::register_pawn_natives(&mut vm).unwrap();
    let obj = vm.space.classes.define("Core.Object", None, vec![]).unwrap();
    let o = PropKind::Object { class: obj };
    let byte = PropKind::Byte { enum_: None };

    let actor = vm.space.classes.define("Engine.Actor", Some(obj), vec![]).unwrap();
    let wi_props = vec![
        decl(&mut vm, "TimeSeconds", PropKind::Float),
        decl(&mut vm, "Game", o.clone()),
    ];
    vm.space.classes.define("Engine.WorldInfo", Some(actor), wi_props).unwrap();
    let game_props = vec![
        decl(&mut vm, "GlobalSkillManager", o.clone()),
        decl(&mut vm, "GlobalCombatMusicManager", o.clone()),
    ];
    vm.space.classes.define("WillowGame.WillowGameInfo", Some(actor), game_props).unwrap();

    let def_data_ty = vm
        .space
        .classes
        .define_struct("WillowGame.SkillEffectManager.DeferredSkillActivationData", None, vec![])
        .unwrap();
    let sm_props = vec![
        decl(&mut vm, "ActiveSkills", PropKind::Array(Box::new(o.clone()))),
        decl(
            &mut vm,
            "DeferredSkillActivationList",
            PropKind::Array(Box::new(PropKind::Struct(def_data_ty))),
        ),
        decl(&mut vm, "bAllowSkillActivation", PropKind::Bool),
    ];
    vm.space.classes.define("WillowGame.SkillEffectManager", Some(obj), sm_props).unwrap();
    let sk_props = vec![
        decl(&mut vm, "SkillInstigator", o.clone()),
        decl(&mut vm, "Definition", o.clone()),
    ];
    vm.space.classes.define("WillowGame.Skill", Some(obj), sk_props).unwrap();
    vm.space.classes.define("WillowGame.SkillDefinition", Some(obj), vec![]).unwrap();

    let cmp_props = vec![
        decl(&mut vm, "TimeBetweenShieldDownThreats", PropKind::Float),
        decl(&mut vm, "ThreatFromShieldDown", PropKind::Float),
    ];
    vm.space.classes.define("WillowGame.CombatMusicParams", Some(obj), cmp_props).unwrap();
    let cmm_props = vec![
        decl(&mut vm, "CombatMusicParams", o.clone()),
        decl(&mut vm, "LastTimeAddedShieldDownThreat", PropKind::Float),
    ];
    vm.space.classes.define("WillowGame.CombatMusicManager", Some(obj), cmm_props).unwrap();

    let ctrl_props = vec![
        decl(&mut vm, "Pawn", o.clone()),
        decl(&mut vm, "bIsPlayer", PropKind::Bool),
    ];
    let ctrl = vm.space.classes.define("Engine.Controller", Some(actor), ctrl_props).unwrap();
    let wpc_props = vec![decl(&mut vm, "PercentChanceInstigatedBulletDmgIgnoresShields", PropKind::Float)];
    vm.space.classes.define("WillowGame.WillowPlayerController", Some(ctrl), wpc_props).unwrap();
    let mind_props = vec![decl(&mut vm, "MyWillowPawn", o.clone())];
    vm.space.classes.define("WillowGame.WillowMind", Some(ctrl), mind_props).unwrap();

    // Damage sources.
    let dmg_src = vm.space.classes.define("WillowGame.WillowDamageSource", Some(obj), vec![]).unwrap();
    let bullet_cls = vm.space.classes.define("WillowGame.WillowDmgSource_Bullet", Some(dmg_src), vec![]).unwrap();
    let sub_bullet_cls = vm.space.classes.define("Test.SubBulletSource", Some(bullet_cls), vec![]).unwrap();
    let melee_cls = vm.space.classes.define("WillowGame.WillowDmgSource_Melee", Some(dmg_src), vec![]).unwrap();

    // Pools.
    let ref_props = vec![
        decl(&mut vm, "PoolManager", o.clone()),
        decl(&mut vm, "PoolIndexInManager", byte.clone()),
        decl(&mut vm, "PoolGUID", byte.clone()),
        decl(&mut vm, "Data", o.clone()),
    ];
    let pool_ref_ty = vm.space.classes.define_struct("Engine.Actor.ResourcePoolReference", None, ref_props).unwrap();
    let mut slots = decl(&mut vm, "ResourcePools", o.clone());
    slots.array_dim = 16;
    vm.space.classes.define("Engine.ResourcePoolManager", Some(obj), vec![slots]).unwrap();
    let res_props = vec![decl(&mut vm, "bIntegerOnlyUpdates", PropKind::Bool)];
    vm.space.classes.define("Engine.ResourceDefinition", Some(obj), res_props).unwrap();
    let pdef_props = vec![decl(&mut vm, "Resource", o.clone())];
    vm.space.classes.define("Engine.ResourcePoolDefinition", Some(obj), pdef_props).unwrap();
    let mut pool_props = vec![
        decl(&mut vm, "PoolGUID", byte.clone()),
        decl(&mut vm, "bIsAuthoritative", PropKind::Bool),
        decl(&mut vm, "bHasPoolBeenFullSinceLastBeingDepleted", PropKind::Bool),
        decl(&mut vm, "Definition", o.clone()),
        decl(&mut vm, "AssociatedProvider", o.clone()),
    ];
    for f in ["CurrentValue", "MaxValue", "MinValue", "PoolIdleDelayStartTime", "RateRemainder"] {
        pool_props.push(decl(&mut vm, f, PropKind::Float));
    }
    let pool_cls = vm.space.classes.define("Engine.ResourcePool", Some(obj), pool_props).unwrap();
    vm.space.classes.define("WillowGame.ShieldResourcePool", Some(pool_cls), vec![]).unwrap();

    // Shield item + definition + ShieldPrimedStateChanged callback.
    let sdef_props = vec![decl(&mut vm, "ShieldPrimeMechanism", byte.clone())];
    vm.space.classes.define("WillowGame.ShieldDefinition", Some(obj), sdef_props).unwrap();
    let sh_props = vec![
        decl(&mut vm, "ShieldDef", o.clone()),
        decl(&mut vm, "bPrimed", PropKind::Bool),
    ];
    let sh_cls = vm.space.classes.define("WillowGame.WillowShield", Some(obj), sh_props).unwrap();
    let primed_calls = Rc::new(std::cell::RefCell::new(Vec::new()));
    let primed_rec = primed_calls.clone();
    let watch_recent_victim: Rc<std::cell::RefCell<Option<ObjRef>>> = Rc::new(std::cell::RefCell::new(None));
    let watch_ref = watch_recent_victim.clone();
    let observed_recent_at_primed = Rc::new(std::cell::RefCell::new(Vec::new()));
    let obs_rec = observed_recent_at_primed.clone();
    let sp_fn = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse("WillowGame.WillowShield.ShieldPrimedStateChanged").unwrap(),
                "WillowShield.ShieldPrimedStateChanged()",
            )
            .with_owner(sh_cls),
        )
        .unwrap();
    vm.declare_method(sh_cls, "ShieldPrimedStateChanged", None, sp_fn).unwrap();
    vm.register_native_for(
        sp_fn,
        Rc::new(move |c| {
            let me = c.this.unwrap();
            let cls = c.vm.space.heap.get(me)?.class;
            let p = c.vm.space.prop(cls, "bPrimed").unwrap();
            let Value::Bool(b) = c.vm.space.read(me, PropAddr::scalar(p))? else { panic!() };
            primed_rec.borrow_mut().push((me, *b));
            if let Some(v) = *watch_ref.borrow() {
                let vc = c.vm.space.heap.get(v)?.class;
                let rp = c.vm.space.prop(vc, "RecentDamage").unwrap();
                obs_rec.borrow_mut().push(c.vm.space.read(v, PropAddr::scalar(rp))?.clone());
            }
            Ok(Value::None)
        }),
    )
    .unwrap();

    // RecentDamageTracker + DamageTypeDefinition.
    let tr_props = vec![
        decl(&mut vm, "TotalDamage", PropKind::Float),
        decl(&mut vm, "HealthDamage", PropKind::Float),
        decl(&mut vm, "ShieldDamage", PropKind::Float),
    ];
    let tracker_ty = vm.space.classes.define_struct(TRACKER_STRUCT, None, tr_props).unwrap();
    let init_props = vec![
        decl(&mut vm, "BaseValueConstant", PropKind::Float),
        decl(&mut vm, "BaseValueAttribute", o.clone()),
        decl(&mut vm, "InitializationDefinition", o.clone()),
        decl(&mut vm, "BaseValueScaleConstant", PropKind::Float),
    ];
    let init_ty = vm.space.classes.define_struct("GearboxFramework.AttributeInitializationData", None, init_props).unwrap();
    let dt_props = vec![decl(&mut vm, "CharacterDamageTypeModifierAttribute", o.clone())];
    let dt_cls = vm.space.classes.define("Engine.DamageTypeDefinition", Some(obj), dt_props).unwrap();
    let wdt_props = vec![
        decl(&mut vm, "ShieldDamageModifier", PropKind::Struct(init_ty)),
        decl(&mut vm, "DamageType", byte.clone()),
    ];
    vm.space
        .classes
        .define("WillowGame.WillowDamageTypeDefinition", Some(dt_cls), wdt_props)
        .unwrap();
    let pipe_props = vec![decl(&mut vm, "ResistDamageReductionThreshold", PropKind::Float)];
    let pipe_cls = vm
        .space
        .classes
        .define("WillowGame.WillowDamagePipeline", Some(obj), pipe_props)
        .unwrap();
    let pipe = vm.space.alloc(pipe_cls, "Pipe", None, Origin::Runtime).unwrap();
    let thresh_prop = vm.space.prop(pipe_cls, "ResistDamageReductionThreshold").unwrap();
    vm.space
        .write(pipe, PropAddr::scalar(thresh_prop), Value::Float(0.8))
        .unwrap();

    // BodyClassDefinition + SpecialMoveComponent + Pawns.
    let bc_props = vec![
        decl(&mut vm, "bVehicleBlockingActor", PropKind::Bool),
        decl(&mut vm, "AnimationParentBody", o.clone()),
        decl(&mut vm, "LostShieldAnim", o.clone()),
        decl(&mut vm, "LostShieldDamageTriggers", PropKind::Array(Box::new(byte.clone()))),
    ];
    vm.space.classes.define("WillowGame.BodyClassDefinition", Some(obj), bc_props).unwrap();
    vm.space.classes.define("WillowGame.SpecialMoveComponent", Some(obj), vec![]).unwrap();
    vm.space.classes.define("WillowGame.SpecialMoveDefinition", Some(obj), vec![]).unwrap();

    let pawn_props = vec![
        decl(&mut vm, "Controller", o.clone()),
        decl(&mut vm, "DrivenVehicle", o.clone()),
        decl(&mut vm, "RecentDamage", PropKind::Struct(tracker_ty)),
    ];
    let pawn_cls = vm.space.classes.define("Engine.Pawn", Some(actor), pawn_props).unwrap();
    let mut equipped = decl(&mut vm, "EquippedItems", o.clone());
    equipped.array_dim = 4;
    let wp_props = vec![
        decl(&mut vm, "ShieldArmor", PropKind::Struct(pool_ref_ty)),
        decl(&mut vm, "ShieldVar", PropKind::Int),
        decl(&mut vm, "ShieldMaxVar", PropKind::Int),
        decl(&mut vm, "BodyClass", o.clone()),
        decl(&mut vm, "bCloaked", byte.clone()),
        equipped,
    ];
    let wp_cls = vm.space.classes.define("WillowGame.WillowPawn", Some(pawn_cls), wp_props).unwrap();
    vm.space.classes.define("WillowGame.WillowPlayerPawn", Some(wp_cls), vec![]).unwrap();
    let ai_props = vec![
        decl(&mut vm, "SMComponent", o.clone()),
        decl(&mut vm, "PlayerMaster", o.clone()),
    ];
    vm.space.classes.define("WillowGame.WillowAIPawn", Some(wp_cls), ai_props).unwrap();

    // Declare native functions so register() can bind them.
    let pen_params = vec![
        decl(&mut vm, "DamageSource", PropKind::Class { meta: obj }),
        decl(&mut vm, "DamageInstigator", o.clone()),
    ];
    let pen_decl = FunctionDecl::native(
        ObjectPath::parse(SHOULD_PENETRATE_KEY).unwrap(),
        SHOULD_PENETRATE_KEY,
    )
    .with_owner(dmg_src)
    .with_params(pen_params)
    .with_result(decl(&mut vm, "ReturnValue", PropKind::Bool));
    vm.declare_function(pen_decl).unwrap();
    for (owner_path, key) in [
        ("WillowGame.WillowPawn", ON_SHIELD_DEPLETED_KEYS[0]),
        ("WillowGame.WillowPlayerPawn", ON_SHIELD_DEPLETED_KEYS[1]),
        ("WillowGame.WillowAIPawn", ON_SHIELD_DEPLETED_KEYS[2]),
    ] {
        let owner = vm.space.classes.by_path(owner_path).unwrap();
        let params = vec![
            decl(&mut vm, "DamageInstigator", o.clone()),
            decl(&mut vm, "DamageType", byte.clone()),
        ];
        let f = FunctionDecl::native(ObjectPath::parse(key).unwrap(), key)
            .with_owner(owner)
            .with_params(params);
        vm.declare_function(f).unwrap();
    }

    Fx {
        vm,
        pool_ref_ty,
        init_ty,
        tracker_ty,
        bullet_cls,
        sub_bullet_cls,
        melee_cls,
        pipe,
        primed_calls,
        watch_recent_victim,
        observed_recent_at_primed,
    }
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
        let c = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(c, name).unwrap();
        self.vm.space.write(o, PropAddr::scalar(p), v).unwrap();
    }
    fn get(&self, o: ObjRef, name: &str) -> Value {
        let c = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(c, name).unwrap();
        self.vm.space.read(o, PropAddr::scalar(p)).unwrap().clone()
    }
    fn set_elem(&mut self, o: ObjRef, name: &str, idx: u32, v: Value) {
        let c = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(c, name).unwrap();
        self.vm.space.write(o, PropAddr::element(p, idx), v).unwrap();
    }
    fn make_dt(&mut self, factor: f32, dt_byte: u8) -> ObjRef {
        let dt = self.make("WillowGame.WillowDamageTypeDefinition");
        let v = Value::structure(
            self.init_ty,
            vec![Value::Float(factor), Value::Object(None), Value::Object(None), Value::Float(1.0)],
        );
        self.set(dt, "ShieldDamageModifier", v);
        self.set(dt, "DamageType", Value::Byte(dt_byte));
        dt
    }
    fn tracker(&self, total: f32, health: f32, shield: f32) -> Value {
        Value::structure(self.tracker_ty, vec![Value::Float(total), Value::Float(health), Value::Float(shield)])
    }
    fn wire_pool(&mut self, victim: ObjRef, pool_class: &str, current: f32, max: f32) -> (ObjRef, ObjRef) {
        let mgr = self.make("Engine.ResourcePoolManager");
        let pool = self.make(pool_class);
        self.set(pool, "PoolGUID", Value::Byte(7));
        self.set(pool, "bIsAuthoritative", Value::Bool(true));
        self.set(pool, "CurrentValue", Value::Float(current));
        self.set(pool, "MaxValue", Value::Float(max));
        self.set(pool, "MinValue", Value::Float(0.0));
        self.set_elem(mgr, "ResourcePools", 0, Value::Object(Some(pool)));
        let r = ow_world::pools::PoolRef::new(Some(mgr), 0, 7, None);
        let rv = ow_world::pools::ref_value(&self.vm.space, self.pool_ref_ty, r).unwrap();
        self.set(victim, "ShieldArmor", rv);
        (mgr, pool)
    }
    fn marks(&self) -> (u64, u64, u64) {
        (self.vm.space.heap.committed_writes(), self.vm.rng.draws(), self.vm.defs.load_transitions())
    }
}

fn not_read<T: std::fmt::Debug>(r: Result<T, VmError>) -> String {
    match r {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotRead, "expected NotRead, got {n:?}");
            n.what.to_string()
        }
        other => panic!("expected NotYet(NotRead), got {other:?}"),
    }
}

fn not_ported<T: std::fmt::Debug>(r: Result<T, VmError>) -> String {
    match r {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotPorted, "expected NotPorted, got {n:?}");
            n.what.to_string()
        }
        other => panic!("expected NotYet(NotPorted), got {other:?}"),
    }
}

// --- 1. Shield penetration (#831, section 2) ------------------------------------------------------------------------

#[test]
fn shield_penetration_gates_bypass_and_fractional_refusal() {
    let mut x = fx_in(ParityMode::Off);
    let ctrl = x.make("Engine.Controller");
    let mind = x.make("WillowGame.WillowMind");
    let wpc = x.make("WillowGame.WillowPlayerController");
    let cold_wpc = x.lazy("WillowGame.WillowPlayerController");

    // Non-WillowPlayerController, None instigator, None source, non-bullet source -> false, zero RNG/writes.
    let before = x.marks();
    assert!(!should_penetrate_shields(&x.vm, Some(x.bullet_cls), None).unwrap());
    assert!(!should_penetrate_shields(&x.vm, Some(x.bullet_cls), Some(ctrl)).unwrap());
    assert!(!should_penetrate_shields(&x.vm, Some(x.bullet_cls), Some(mind)).unwrap());
    assert!(!should_penetrate_shields(&x.vm, None, Some(wpc)).unwrap());
    assert!(!should_penetrate_shields(&x.vm, Some(x.melee_cls), Some(wpc)).unwrap());
    // Chance <= 0.001 (default 0.0, exact 0.001, negative) -> false, zero RNG/writes.
    for c in [0.0f32, 0.001, -1.0] {
        x.set(wpc, "PercentChanceInstigatedBulletDmgIgnoresShields", Value::Float(c));
        assert!(!should_penetrate_shields(&x.vm, Some(x.bullet_cls), Some(wpc)).unwrap());
        assert!(!should_penetrate_shields(&x.vm, Some(x.sub_bullet_cls), Some(wpc)).unwrap());
    }
    assert_eq!(x.marks().1, before.1, "zero RNG draws on <= 0.001");

    // Chance >= 100.0 -> true deterministically, zero RNG.
    x.set(wpc, "PercentChanceInstigatedBulletDmgIgnoresShields", Value::Float(100.0));
    assert!(should_penetrate_shields(&x.vm, Some(x.bullet_cls), Some(wpc)).unwrap());
    assert!(should_penetrate_shields(&x.vm, Some(x.sub_bullet_cls), Some(wpc)).unwrap());
    assert_eq!(x.marks().1, before.1);

    // 0.001 < chance < 100.0 -> typed NotPorted before any write or RNG draw.
    for c in [0.002f32, 25.0, 99.9] {
        x.set(wpc, "PercentChanceInstigatedBulletDmgIgnoresShields", Value::Float(c));
        let m = x.marks();
        assert_eq!(not_ported(should_penetrate_shields(&x.vm, Some(x.bullet_cls), Some(wpc))), PENETRATION_ROLL);
        assert_eq!(x.marks(), m);
    }

    // Cold instigator -> NotRead; non-finite chance -> VmError::Script.
    not_read(should_penetrate_shields(&x.vm, Some(x.bullet_cls), Some(cold_wpc)));
    x.set(wpc, "PercentChanceInstigatedBulletDmgIgnoresShields", Value::Float(f32::NAN));
    assert!(matches!(
        should_penetrate_shields(&x.vm, Some(x.bullet_cls), Some(wpc)),
        Err(VmError::Script { .. })
    ));

    // Stage 10 penetration bypass (chance = 100.0): skips absorption, RecentDamage, NotifyRecentDamage, OnShieldDepleted,
    // keeps IncomingDamage unchanged, and STILL calls SetShieldStrength(S_before) + ShieldResourcePool primed hook!
    let victim = x.make("WillowGame.WillowPlayerPawn");
    let (_, pool) = x.wire_pool(victim, "WillowGame.ShieldResourcePool", 50.0, 100.0);
    let pdef = x.make("Engine.ResourcePoolDefinition");
    let v_ctrl = x.make("Engine.Controller");
    let shield_item = x.make("WillowGame.WillowShield");
    let sdef = x.make("WillowGame.ShieldDefinition");
    x.set(sdef, "ShieldPrimeMechanism", Value::Byte(4)); // SPM_AlwaysPrimed -> bPrimed false -> true
    x.set(shield_item, "ShieldDef", Value::Object(Some(sdef)));
    x.set(shield_item, "bPrimed", Value::Bool(false));
    x.set(v_ctrl, "Pawn", Value::Object(Some(victim)));
    x.set_elem(victim, "EquippedItems", 0, Value::Object(Some(shield_item)));
    x.set(pool, "Definition", Value::Object(Some(pdef)));
    x.set(pool, "AssociatedProvider", Value::Object(Some(v_ctrl)));
    x.set(victim, "RecentDamage", x.tracker(1.0, 1.0, 0.0));
    let dt = x.make_dt(1.0, 2);
    // Note: HeadlessRecentDamageHudNoOp is intentionally OFF — penetration skips NotifyRecentDamage so no HUD refusal!
    x.set(wpc, "PercentChanceInstigatedBulletDmgIgnoresShields", Value::Float(100.0));
    let plan = plan_shield(&mut x.vm, Some(x.pipe), victim, Some(wpc), true, Some(x.bullet_cls), Some(dt), 75.0)
        .unwrap()
        .unwrap();
    assert_eq!((plan.absorbed, plan.carry, plan.new_value, plan.write_pool), (0.0, 75.0, 50.0, true));
    assert!(plan.severity_percent.is_none());
    assert!(plan.recent_damage.is_none());
    assert!(plan.depleted.is_none());
    check_commit(&x.vm, &plan).unwrap();
    commit_shield(&mut x.vm, &plan).unwrap();
    assert_eq!(x.get(pool, "CurrentValue"), Value::Float(50.0));
    assert_eq!(x.get(victim, "RecentDamage"), x.tracker(1.0, 1.0, 0.0));
    assert_eq!(x.get(shield_item, "bPrimed"), Value::Bool(true));
    assert_eq!(*x.primed_calls.borrow(), vec![(shield_item, true)]);
}

// --- 2. ShieldResourcePool primed-state hook across all 7 EShieldPrimeMechanism values ------------------------------

#[test]
fn shield_primed_hook_covers_all_seven_mechanisms_and_fires_only_on_change() {
    let mut x = fx_in(ParityMode::Off);
    let victim = x.make("WillowGame.WillowPlayerPawn");
    let (_, pool) = x.wire_pool(victim, "WillowGame.ShieldResourcePool", 100.0, 100.0);
    let pdef = x.make("Engine.ResourcePoolDefinition");
    let ctrl = x.make("Engine.Controller");
    let shield_item = x.make("WillowGame.WillowShield");
    let sdef = x.make("WillowGame.ShieldDefinition");
    x.set(shield_item, "ShieldDef", Value::Object(Some(sdef)));
    x.set(ctrl, "Pawn", Value::Object(Some(victim)));
    x.set_elem(victim, "EquippedItems", 0, Value::Object(Some(shield_item)));
    x.set(pool, "Definition", Value::Object(Some(pdef)));
    x.set(pool, "AssociatedProvider", Value::Object(Some(ctrl)));

    // (mechanism, new_val, been_full, expected_primed)
    let cases = [
        (0u8, 100.0f32, true, false),  // SPM_NoPrime
        (1, 100.0, false, true),       // SPM_PrimeOnFull (at max)
        (1, 50.0, true, false),        // SPM_PrimeOnFull (below max)
        (2, 0.0, true, true),          // SPM_PrimeOnEmptyAfterFullRecharge (at min)
        (2, 50.0, false, true),        // SPM_PrimeOnEmptyAfterFullRecharge (!full)
        (2, 50.0, true, false),        // SPM_PrimeOnEmptyAfterFullRecharge (above min & full)
        (3, 0.0, false, true),         // SPM_PrimeOnEmpty (at min)
        (3, 1.0, true, false),         // SPM_PrimeOnEmpty (above min)
        (4, 0.0, false, true),         // SPM_AlwaysPrimed
        (5, 10.0, false, true),        // SPM_PrimedWhenNotEmpty (above min)
        (5, 0.0, true, false),         // SPM_PrimedWhenNotEmpty (at min)
        (6, 10.0, true, true),         // SPM_PrimedWhenNotEmptyAfterFullRecharge (above min & full)
        (6, 10.0, false, false),       // SPM_PrimedWhenNotEmptyAfterFullRecharge (!full)
        (6, 0.0, true, false),         // SPM_PrimedWhenNotEmptyAfterFullRecharge (at min)
        (7, 100.0, true, false),       // unknown -> false
    ];
    for (mech, new_val, full, want) in cases {
        x.set(sdef, "ShieldPrimeMechanism", Value::Byte(mech));
        x.set(pool, "bHasPoolBeenFullSinceLastBeingDepleted", Value::Bool(full));
        // When starting at `want`: no change -> Ok(None), no event fired.
        x.set(shield_item, "bPrimed", Value::Bool(want));
        assert!(plan_shield_primed(&x.vm, pool, new_val).unwrap().is_none(), "mech={mech} unchanged");
        // When starting at `!want`: toggles and fires ShieldPrimedStateChanged.
        x.set(shield_item, "bPrimed", Value::Bool(!want));
        x.primed_calls.borrow_mut().clear();
        let pw = plan_shield_primed(&x.vm, pool, new_val).unwrap().expect("expected toggle");
        assert_eq!(pw.primed, want, "mech={mech} new={new_val} full={full}");
        commit_shield_primed(&mut x.vm, &pw).unwrap();
        assert_eq!(x.get(shield_item, "bPrimed"), Value::Bool(want));
        assert_eq!(*x.primed_calls.borrow(), vec![(shield_item, want)]);
    }

    // ShieldDef == None -> clean no-op (#829 section 3.1).
    x.set(shield_item, "ShieldDef", Value::Object(None));
    assert!(plan_shield_primed(&x.vm, pool, 0.0).unwrap().is_none());
}

// --- 3. Stage 10 depletion + OnShieldDepleted (#829, section 3 + hub ruling 2026-12-04-07) --------------------------

#[test]
fn stage10_depletion_order_skill_events_combat_music_cloak_and_ai_anim() {
    let mut x = fx_in(ParityMode::Off);
    let actor_cls = x.vm.space.classes.by_path("Engine.Actor").unwrap();
    let actors = x.vm.add_service(Actors::new(actor_cls)).unwrap();
    let wi = x.make("Engine.WorldInfo");
    let game = x.make("WillowGame.WillowGameInfo");
    let sm = x.make("WillowGame.SkillEffectManager");
    let cmm = x.make("WillowGame.CombatMusicManager");
    let cmp = x.make("WillowGame.CombatMusicParams");
    actors.borrow_mut().place_world_info(wi).unwrap();
    x.set(wi, "Game", Value::Object(Some(game)));
    x.set(wi, "TimeSeconds", Value::Float(10.0));
    x.set(game, "GlobalSkillManager", Value::Object(Some(sm)));
    x.set(game, "GlobalCombatMusicManager", Value::Object(Some(cmm)));
    x.set(cmm, "CombatMusicParams", Value::Object(Some(cmp)));
    x.set(cmm, "LastTimeAddedShieldDownThreat", Value::Float(1.0));
    x.set(cmp, "TimeBetweenShieldDownThreats", Value::Float(5.0));
    x.set(cmp, "ThreatFromShieldDown", Value::Float(25.0));

    let player = x.make("WillowGame.WillowPlayerPawn");
    let pctrl = x.make("WillowGame.WillowPlayerController");
    x.set(pctrl, "bIsPlayer", Value::Bool(true));
    x.set(pctrl, "Pawn", Value::Object(Some(player)));
    x.set(player, "Controller", Value::Object(Some(pctrl)));
    let (_, pool) = x.wire_pool(player, "WillowGame.ShieldResourcePool", 40.0, 100.0);
    x.set(pool, "bHasPoolBeenFullSinceLastBeingDepleted", Value::Bool(true));
    let pdef = x.make("Engine.ResourcePoolDefinition");
    let shield_item = x.make("WillowGame.WillowShield");
    let sdef = x.make("WillowGame.ShieldDefinition");
    x.set(sdef, "ShieldPrimeMechanism", Value::Byte(3)); // SPM_PrimeOnEmpty: false -> true at 0
    x.set(shield_item, "ShieldDef", Value::Object(Some(sdef)));
    x.set(shield_item, "bPrimed", Value::Bool(false));
    x.set_elem(player, "EquippedItems", 0, Value::Object(Some(shield_item)));
    x.set(pool, "Definition", Value::Object(Some(pdef)));
    x.set(pool, "AssociatedProvider", Value::Object(Some(pctrl)));

    let ai_ctrl = x.make("Engine.Controller");
    let dt = x.make_dt(1.0, 3);

    // A. Cooldown elapsed (10 - 1 >= 5) with ThreatModelNoOp OFF -> refuses BEFORE ANY stage-10 write!
    let before = x.marks();
    assert_eq!(
        not_read(plan_shield(&mut x.vm, Some(x.pipe), player, Some(ai_ctrl), false, None, Some(dt), 60.0)),
        SHIELD_DOWN_THREAT
    );
    assert_eq!(x.marks(), before);
    assert_eq!(x.get(pool, "CurrentValue"), Value::Float(40.0));
    assert_eq!(x.get(shield_item, "bPrimed"), Value::Bool(false));
    assert_eq!(x.get(sm, "bAllowSkillActivation"), Value::Bool(false));
    assert_eq!(x.get(cmm, "LastTimeAddedShieldDownThreat"), Value::Float(1.0));

    // B. Active skill matching player's controller (with Definition set) -> refuses NotPorted BEFORE ANY write,
    //    even with ThreatModelNoOp ON; None entry in ActiveSkills -> VmError::Script; matching instigator with
    //    Definition == None passes cleanly!
    enable_threat_model_no_op(&mut x.vm).unwrap();
    let sk = x.make("WillowGame.Skill");
    let sk_def = x.make("WillowGame.SkillDefinition");
    x.set(sk, "SkillInstigator", Value::Object(Some(pctrl)));
    x.set(sk, "Definition", Value::Object(Some(sk_def)));
    x.set(sm, "ActiveSkills", Value::Array(Rc::new(vec![Value::Object(Some(sk))])));
    let before_sk = x.marks();
    assert_eq!(
        not_ported(plan_shield(&mut x.vm, Some(x.pipe), player, Some(ai_ctrl), false, None, Some(dt), 60.0)),
        ACTIVE_SKILL_EVENT
    );
    assert_eq!(x.marks(), before_sk);

    // None entry in ActiveSkills -> VmError::Script, zero writes.
    x.set(sm, "ActiveSkills", Value::Array(Rc::new(vec![Value::Object(None)])));
    assert!(matches!(
        plan_shield(&mut x.vm, Some(x.pipe), player, Some(ai_ctrl), false, None, Some(dt), 60.0),
        Err(VmError::Script { .. })
    ));

    // Matching instigator with Definition == None passes; non-matching instigator with Definition set also passes!
    x.set(sk, "Definition", Value::Object(None));
    x.set(sm, "ActiveSkills", Value::Array(Rc::new(vec![Value::Object(Some(sk))])));
    assert!(plan_shield(&mut x.vm, Some(x.pipe), player, Some(ai_ctrl), false, None, Some(dt), 60.0).unwrap().is_some());
    x.set(sk, "Definition", Value::Object(Some(sk_def)));
    x.set(sk, "SkillInstigator", Value::Object(Some(ai_ctrl)));
    let log_before = x.vm.log.len();
    let plan = plan_shield(&mut x.vm, Some(x.pipe), player, Some(ai_ctrl), false, None, Some(dt), 60.0)
        .unwrap()
        .unwrap();
    assert_eq!((plan.absorbed, plan.new_value, plan.carry), (40.0, 0.0, 20.0));
    assert!(plan.depleted.as_ref().unwrap().notified_after_full);
    check_commit(&x.vm, &plan).unwrap();
    commit_shield(&mut x.vm, &plan).unwrap();
    assert_eq!(x.get(pool, "CurrentValue"), Value::Float(0.0));
    assert_eq!(x.get(shield_item, "bPrimed"), Value::Bool(true));
    assert_eq!(*x.primed_calls.borrow(), vec![(shield_item, true)]);
    assert_eq!(x.get(player, "RecentDamage"), x.tracker(40.0, 0.0, 40.0));
    assert_eq!(x.get(sm, "bAllowSkillActivation"), Value::Bool(true));
    assert_eq!(x.get(cmm, "LastTimeAddedShieldDownThreat"), Value::Float(10.0));
    assert!(x.vm.log[log_before..].iter().any(|l| l == SHIELD_DOWN_THREAT_LINE));

    // C. Within cooldown (12 - 10 < 5): combat_music_write is None (no threat write, no extra log line).
    x.set(pool, "CurrentValue", Value::Float(20.0));
    x.set(wi, "TimeSeconds", Value::Float(12.0));
    let plan_cd = plan_shield(&mut x.vm, Some(x.pipe), player, Some(ai_ctrl), false, None, Some(dt), 20.0)
        .unwrap()
        .unwrap();
    assert!(plan_cd.depleted.as_ref().unwrap().combat_music_write.is_none());

    // D. Cloak active (bCloaked != 0 with non-None BodyClass) -> NotRead(UNCLOAK_ACTIVE).
    let bc = x.make("WillowGame.BodyClassDefinition");
    x.set(player, "BodyClass", Value::Object(Some(bc)));
    x.set(player, "bCloaked", Value::Byte(1));
    assert_eq!(
        not_read(plan_shield(&mut x.vm, Some(x.pipe), player, Some(ai_ctrl), false, None, Some(dt), 20.0)),
        UNCLOAK_ACTIVE
    );
    x.set(player, "bCloaked", Value::Byte(0));

    // E. WillowAIPawn: bVehicleBlockingActor refuses; AnimationParentBody walk finds LostShieldAnim and checks
    //    LostShieldDamageTriggers; non-matching damage type passes cleanly.
    let ai = x.make("WillowGame.WillowAIPawn");
    let (_, ai_pool) = x.wire_pool(ai, "Engine.ResourcePool", 30.0, 30.0);
    let child_bc = x.make("WillowGame.BodyClassDefinition");
    let parent_bc = x.make("WillowGame.BodyClassDefinition");
    let smc = x.make("WillowGame.SpecialMoveComponent");
    let anim = x.make("WillowGame.SpecialMoveDefinition");
    x.set(ai, "BodyClass", Value::Object(Some(child_bc)));
    x.set(ai, "SMComponent", Value::Object(Some(smc)));
    x.set(child_bc, "AnimationParentBody", Value::Object(Some(parent_bc)));
    x.set(parent_bc, "LostShieldAnim", Value::Object(Some(anim)));
    x.set(parent_bc, "LostShieldDamageTriggers", Value::Array(Rc::new(vec![Value::Byte(3)])));
    // bVehicleBlockingActor true -> UNCLOAK_ACTIVE.
    x.set(child_bc, "bVehicleBlockingActor", Value::Bool(true));
    assert_eq!(
        not_read(plan_shield(&mut x.vm, Some(x.pipe), ai, Some(ai_ctrl), false, None, Some(dt), 30.0)),
        UNCLOAK_ACTIVE
    );
    x.set(child_bc, "bVehicleBlockingActor", Value::Bool(false));
    // DamageType 3 is in parent's LostShieldDamageTriggers -> NotPorted(LOST_SHIELD_ANIM).
    assert_eq!(
        not_ported(plan_shield(&mut x.vm, Some(x.pipe), ai, Some(ai_ctrl), false, None, Some(dt), 30.0)),
        LOST_SHIELD_ANIM
    );
    // DamageType 5 is NOT in parent's LostShieldDamageTriggers -> passes cleanly!
    let dt5 = x.make_dt(1.0, 5);
    let ai_plan = plan_shield(&mut x.vm, Some(x.pipe), ai, Some(ai_ctrl), false, None, Some(dt5), 30.0)
        .unwrap()
        .unwrap();
    commit_shield(&mut x.vm, &ai_plan).unwrap();
    assert_eq!(x.get(ai_pool, "CurrentValue"), Value::Float(0.0));
}

// --- 4. Stage 10 ShieldVar fallback (#833, section 3) ---------------------------------------------------------------

#[test]
fn shield_var_fallback_absorbs_tracks_depletes_and_never_writes_shield_var() {
    let mut x = fx_in(ParityMode::Off);
    let victim = x.make("WillowGame.WillowPlayerPawn");
    let wpc = x.make("WillowGame.WillowPlayerController");
    let dt = x.make_dt(1.0, 1);
    // No valid pool and ShieldVar <= 0 -> Ok(None).
    x.set(victim, "ShieldVar", Value::Int(0));
    assert!(plan_shield(&mut x.vm, Some(x.pipe), victim, None, false, None, Some(dt), 10.0).unwrap().is_none());

    // ShieldVar = 50, ShieldMaxVar = 100, non-depleting hit 20 -> absorbs 20, carry 0, severity 0.2, ShieldVar unchanged!
    x.set(victim, "ShieldVar", Value::Int(50));
    x.set(victim, "ShieldMaxVar", Value::Int(100));
    let plan = plan_shield(&mut x.vm, Some(x.pipe), victim, None, false, None, Some(dt), 20.0)
        .unwrap()
        .unwrap();
    assert!(plan.pool.is_none());
    assert!(!plan.write_pool);
    assert_eq!((plan.absorbed, plan.new_value, plan.carry), (20.0, 30.0, 0.0));
    assert_eq!(plan.severity_percent, Some(0.2));
    assert!(plan.depleted.is_none());
    check_commit(&x.vm, &plan).unwrap();
    commit_shield(&mut x.vm, &plan).unwrap();
    assert_eq!(x.get(victim, "ShieldVar"), Value::Int(50), "SetShieldStrength never writes ShieldVar");
    assert_eq!(x.get(victim, "RecentDamage"), x.tracker(20.0, 0.0, 20.0));

    // ShieldDamageModifier == 0 (absorbed == 0): no pool write, no tracker write, ShieldMaxVar not needed.
    x.set(victim, "ShieldMaxVar", Value::Int(0));
    let zero_dt = x.make_dt(0.0, 1);
    let plan0 = plan_shield(&mut x.vm, Some(x.pipe), victim, None, false, None, Some(zero_dt), 20.0)
        .unwrap()
        .unwrap();
    assert_eq!((plan0.absorbed, plan0.carry), (0.0, 0.0));
    let before0 = x.marks();
    commit_shield(&mut x.vm, &plan0).unwrap();
    assert_eq!(x.marks(), before0);

    // ShieldVar > 0 with ShieldMaxVar <= 0 and absorbed > 0 -> NotRead before any write.
    let before_bad = x.marks();
    assert_eq!(
        not_read(plan_shield(&mut x.vm, Some(x.pipe), victim, None, false, None, Some(dt), 20.0)),
        SHIELD_VAR_NON_POSITIVE_MAX
    );
    assert_eq!(x.marks(), before_bad);

    // Depleting ShieldVar hit (60 against ShieldVar 50, ShieldMaxVar 100): skips ShieldArmor-gated skill/music block
    // (even with GlobalSkillManager None!), runs cloak check, keeps ShieldVar unchanged, updates RecentDamage!
    let actor_cls = x.vm.space.classes.by_path("Engine.Actor").unwrap();
    let actors = x.vm.add_service(Actors::new(actor_cls)).unwrap();
    let wi = x.make("Engine.WorldInfo");
    let game = x.make("WillowGame.WillowGameInfo");
    actors.borrow_mut().place_world_info(wi).unwrap();
    x.set(wi, "Game", Value::Object(Some(game)));
    x.set(victim, "ShieldMaxVar", Value::Int(100));
    // Verify NotifyRecentDamage still applies for a WillowPlayerController instigator.
    assert_eq!(
        not_read(plan_shield(&mut x.vm, Some(x.pipe), victim, Some(wpc), true, Some(x.melee_cls), Some(dt), 60.0)),
        HUD_FEEDBACK
    );
    enable_headless_recent_damage_hud_no_op(&mut x.vm).unwrap();
    let plan_dep = plan_shield(&mut x.vm, Some(x.pipe), victim, Some(wpc), true, Some(x.melee_cls), Some(dt), 60.0)
        .unwrap()
        .unwrap();
    assert_eq!((plan_dep.absorbed, plan_dep.new_value, plan_dep.carry), (50.0, 0.0, 10.0));
    assert!(plan_dep.depleted.as_ref().unwrap().skill_manager_write.is_none());
    commit_shield(&mut x.vm, &plan_dep).unwrap();
    assert_eq!(x.get(victim, "ShieldVar"), Value::Int(50));
    assert_eq!(x.get(victim, "RecentDamage"), x.tracker(70.0, 0.0, 70.0));
}

// --- 5. Standalone registration & ParityMode::Reference unchanged ---------------------------------------------------

#[test]
fn reference_binds_nothing_and_off_binds_standalone_natives() {
    let mut ref_fx = fx_in(ParityMode::Reference);
    register(&mut ref_fx.vm).unwrap();
    let pen_f = ref_fx.vm.find_function(SHOULD_PENETRATE_KEY).unwrap();
    assert!(!ref_fx.vm.is_bound_unaudited(pen_f));
    for key in ON_SHIELD_DEPLETED_KEYS {
        let f = ref_fx.vm.find_function(key).unwrap();
        assert!(!ref_fx.vm.is_bound_unaudited(f));
    }

    let mut off_fx = fx_in(ParityMode::Off);
    register(&mut off_fx.vm).unwrap();
    let pen_f = off_fx.vm.find_function(SHOULD_PENETRATE_KEY).unwrap();
    let wpc = off_fx.make("WillowGame.WillowPlayerController");
    off_fx.set(wpc, "PercentChanceInstigatedBulletDmgIgnoresShields", Value::Float(100.0));
    let out = off_fx
        .vm
        .call(pen_f, None, vec![Value::Class(Some(off_fx.bullet_cls)), Value::Object(Some(wpc))])
        .unwrap()
        .ret;
    assert_eq!(out, Value::Bool(true));

    // Standalone OnShieldDepleted on non-WillowPawn refuses NotRead; on uncloaked WillowPawn succeeds.
    let dep_f = off_fx.vm.find_function(ON_SHIELD_DEPLETED_KEYS[0]).unwrap();
    let actor = off_fx.make("Engine.Actor");
    assert_eq!(
        not_read(off_fx.vm.call(dep_f, Some(actor), vec![Value::Object(None), Value::Byte(0)])),
        NON_WILLOW_PAWN_DEPLETED
    );
    let pawn = off_fx.make("WillowGame.WillowPlayerPawn");
    off_fx.vm.call(dep_f, Some(pawn), vec![Value::Object(None), Value::Byte(0)]).unwrap();

    // Omitted required args on standalone natives -> VmError::Script; Value::Object(None) for DamageSource -> false.
    assert!(matches!(off_fx.vm.call(pen_f, None, vec![Value::Class(Some(off_fx.bullet_cls))]), Err(VmError::Script { .. })));
    assert!(matches!(off_fx.vm.call(dep_f, Some(pawn), vec![Value::Object(None)]), Err(VmError::Script { .. })));
    assert_eq!(
        off_fx.vm.call(pen_f, None, vec![Value::Object(None), Value::Object(Some(wpc))]).unwrap().ret,
        Value::Bool(false)
    );

    // go_down::register in Reference binds none of the four standalone keys either.
    let mut ref_gd = fx_in(ParityMode::Reference);
    crate::go_down::register(&mut ref_gd.vm).unwrap();
    let gd_pen = ref_gd.vm.find_function(SHOULD_PENETRATE_KEY).unwrap();
    assert!(!ref_gd.vm.is_bound_unaudited(gd_pen));
    for key in ON_SHIELD_DEPLETED_KEYS {
        let f = ref_gd.vm.find_function(key).unwrap();
        assert!(!ref_gd.vm.is_bound_unaudited(f));
    }
}

// --- 6. Pre-review 6-point audit regressions ------------------------------------------------------------------------

#[test]
fn audit_regressions_base_dt_depletion_ai_cloak_none_body_foreign_deferred_array_dim_and_commit_order() {
    let mut x = fx_in(ParityMode::Off);
    let actor_cls = x.vm.space.classes.by_path("Engine.Actor").unwrap();
    let obj_cls = x.vm.space.classes.by_path("Core.Object").unwrap();
    let o = PropKind::Object { class: obj_cls };

    // 1. Depleting hit with base `Engine.DamageTypeDefinition` (no `DamageType` field): uses DamageType = 0 cleanly.
    let base_dt = x.make("Engine.DamageTypeDefinition");
    let victim = x.make("WillowGame.WillowPlayerPawn");
    let (_, pool) = x.wire_pool(victim, "Engine.ResourcePool", 20.0, 20.0);
    let plan_base = plan_shield(&mut x.vm, Some(x.pipe), victim, None, false, None, Some(base_dt), 25.0)
        .unwrap()
        .unwrap();
    commit_shield(&mut x.vm, &plan_base).unwrap();
    assert_eq!(x.get(pool, "CurrentValue"), Value::Float(0.0));

    // 2. Cloaked `WillowAIPawn` with `BodyClass == None` still refuses `UNCLOAK_ACTIVE` (AIClass.OnUncloak).
    let ai = x.make("WillowGame.WillowAIPawn");
    x.wire_pool(ai, "Engine.ResourcePool", 15.0, 15.0);
    x.set(ai, "BodyClass", Value::Object(None));
    x.set(ai, "bCloaked", Value::Byte(1));
    let before_ai = x.marks();
    assert_eq!(
        not_read(plan_shield(&mut x.vm, Some(x.pipe), ai, None, false, None, None, 20.0)),
        UNCLOAK_ACTIVE
    );
    assert_eq!(x.marks(), before_ai);

    // 3. `plan_shield_primed` rejects non-finite `new_value` with `VmError::Script`.
    let sh_victim = x.make("WillowGame.WillowPlayerPawn");
    let (_, sh_pool) = x.wire_pool(sh_victim, "WillowGame.ShieldResourcePool", 50.0, 100.0);
    assert!(matches!(plan_shield_primed(&x.vm, sh_pool, f32::NAN), Err(VmError::Script { .. })));
    assert!(matches!(plan_shield_primed(&x.vm, sh_pool, f32::INFINITY), Err(VmError::Script { .. })));

    // 4. Native commit order: `RecentDamage` is written BEFORE `ShieldPrimedStateChanged` runs during `commit_shield`.
    let pdef = x.make("Engine.ResourcePoolDefinition");
    let ctrl = x.make("Engine.Controller");
    let shield_item = x.make("WillowGame.WillowShield");
    let sdef = x.make("WillowGame.ShieldDefinition");
    x.set(sdef, "ShieldPrimeMechanism", Value::Byte(3)); // SPM_PrimeOnEmpty
    x.set(shield_item, "ShieldDef", Value::Object(Some(sdef)));
    x.set(shield_item, "bPrimed", Value::Bool(false));
    x.set(ctrl, "Pawn", Value::Object(Some(sh_victim)));
    x.set_elem(sh_victim, "EquippedItems", 0, Value::Object(Some(shield_item)));
    x.set(sh_pool, "Definition", Value::Object(Some(pdef)));
    x.set(sh_pool, "AssociatedProvider", Value::Object(Some(ctrl)));
    *x.watch_recent_victim.borrow_mut() = Some(sh_victim);
    let dt = x.make_dt(1.0, 2);
    let plan_ord = plan_shield(&mut x.vm, Some(x.pipe), sh_victim, None, false, None, Some(dt), 50.0)
        .unwrap()
        .unwrap();
    commit_shield(&mut x.vm, &plan_ord).unwrap();
    assert_eq!(
        *x.observed_recent_at_primed.borrow(),
        vec![x.tracker(50.0, 0.0, 50.0)],
        "RecentDamage must commit before SetShieldStrength / ShieldPrimedStateChanged"
    );
    *x.watch_recent_victim.borrow_mut() = None;

    // 5. Foreign struct on `DeferredSkillActivationList` (even empty!) -> `VmError::Script` before any write.
    let foreign_ty = x.vm.space.classes.define_struct("Test.DeferredSkillActivationData", None, vec![]).unwrap();
    let bad_sm_props = vec![
        decl(&mut x.vm, "ActiveSkills", PropKind::Array(Box::new(o.clone()))),
        decl(
            &mut x.vm,
            "DeferredSkillActivationList",
            PropKind::Array(Box::new(PropKind::Struct(foreign_ty))),
        ),
        decl(&mut x.vm, "bAllowSkillActivation", PropKind::Bool),
    ];
    x.vm.space.classes.define("Test.ForeignDeferredMgr", Some(obj_cls), bad_sm_props).unwrap();
    let actors = x.vm.add_service(Actors::new(actor_cls)).unwrap();
    let wi = x.make("Engine.WorldInfo");
    let game = x.make("WillowGame.WillowGameInfo");
    let bad_sm = x.make("Test.ForeignDeferredMgr");
    actors.borrow_mut().place_world_info(wi).unwrap();
    x.set(wi, "Game", Value::Object(Some(game)));
    x.set(game, "GlobalSkillManager", Value::Object(Some(bad_sm)));
    let v2 = x.make("WillowGame.WillowPlayerPawn");
    x.wire_pool(v2, "Engine.ResourcePool", 10.0, 10.0);
    let before_for = x.marks();
    assert!(matches!(
        plan_shield(&mut x.vm, Some(x.pipe), v2, None, false, None, None, 10.0),
        Err(VmError::Script { .. })
    ));
    assert_eq!(x.marks(), before_for);

    // 6. Fixed-array (`array_dim > 1`) declarations on `PercentChanceInstigatedBulletDmgIgnoresShields`, `ShieldVar`,
    //    and `ShieldMaxVar` -> `VmError::Script` before any write.
    {
        let mut vm = Vm::new(
            ObjectSpace::new(),
            DefStore::new_empty(),
            Rc::new(AttributeSystem::new_empty()),
            ParityMode::Off,
        );
        let obj = vm.space.classes.define("Core.Object", None, vec![]).unwrap();
        let dmg_src = vm.space.classes.define("WillowGame.WillowDamageSource", Some(obj), vec![]).unwrap();
        let bullet = vm.space.classes.define("WillowGame.WillowDmgSource_Bullet", Some(dmg_src), vec![]).unwrap();
        let bad_wpc_props =
            vec![decl(&mut vm, "PercentChanceInstigatedBulletDmgIgnoresShields", PropKind::Float).with_array_dim(2)];
        let bad_wpc_cls = vm
            .space
            .classes
            .define("WillowGame.WillowPlayerController", Some(obj), bad_wpc_props)
            .unwrap();
        let bad_wpc = vm.space.alloc(bad_wpc_cls, "BadWpc", None, Origin::Runtime).unwrap();
        assert!(matches!(
            should_penetrate_shields(&vm, Some(bullet), Some(bad_wpc)),
            Err(VmError::Script { .. })
        ));
    }
    let bad_pawn_props = vec![
        decl(&mut x.vm, "ShieldArmor", PropKind::Struct(x.pool_ref_ty)),
        decl(&mut x.vm, "ShieldVar", PropKind::Int).with_array_dim(2),
        decl(&mut x.vm, "ShieldMaxVar", PropKind::Int),
    ];
    x.vm.space.classes.define("Test.ArrayShieldVarPawn", Some(actor_cls), bad_pawn_props).unwrap();
    let bad_sv = x.make("Test.ArrayShieldVarPawn");
    let before_sv = x.marks();
    assert!(matches!(
        plan_shield(&mut x.vm, Some(x.pipe), bad_sv, None, false, None, None, 10.0),
        Err(VmError::Script { .. })
    ));
    assert_eq!(x.marks(), before_sv);

    let bad_max_props = vec![
        decl(&mut x.vm, "ShieldArmor", PropKind::Struct(x.pool_ref_ty)),
        decl(&mut x.vm, "ShieldVar", PropKind::Int),
        decl(&mut x.vm, "ShieldMaxVar", PropKind::Int).with_array_dim(2),
    ];
    x.vm.space.classes.define("Test.ArrayShieldMaxPawn", Some(actor_cls), bad_max_props).unwrap();
    let bad_smv = x.make("Test.ArrayShieldMaxPawn");
    x.set(bad_smv, "ShieldVar", Value::Int(10));
    let before_smv = x.marks();
    assert!(matches!(
        plan_shield(&mut x.vm, Some(x.pipe), bad_smv, None, false, None, None, 5.0),
        Err(VmError::Script { .. })
    ));
    assert_eq!(x.marks(), before_smv);
}

#[test]
fn pre_sol_residency_on_deref_primed_event_preflight_and_zero_shadows() {
    let mut x = fx_in(ParityMode::Off);
    x.vm.audit_native_shadows();
    crate::go_down::register(&mut x.vm).unwrap();
    assert!(x.vm.native_shadows().is_empty(), "shadows: {:?}", x.vm.native_shadows());

    // 1. plan_shield_primed: non-WillowShield slotless stand-in in EquippedItems[0] exits cleanly as Ok(None) without
    //    requiring residency; unbound ShieldPrimedStateChanged on a real WillowShield refuses NotPorted write-free!
    let victim = x.make("WillowGame.WillowPlayerPawn");
    let (_, pool) = x.wire_pool(victim, "WillowGame.ShieldResourcePool", 50.0, 100.0);
    let pdef = x.make("Engine.ResourcePoolDefinition");
    let ctrl = x.make("Engine.Controller");
    x.set(ctrl, "Pawn", Value::Object(Some(victim)));
    x.set(pool, "Definition", Value::Object(Some(pdef)));
    x.set(pool, "AssociatedProvider", Value::Object(Some(ctrl)));
    let lazy_actor = x.lazy("Engine.Actor");
    x.set_elem(victim, "EquippedItems", 0, Value::Object(Some(lazy_actor)));
    assert!(plan_shield_primed(&x.vm, pool, 0.0).unwrap().is_none());

    // Unbound native ShieldPrimedStateChanged on a WillowShield subclass refuses NotPorted BEFORE any write.
    let sh_cls = x.vm.space.classes.by_path("WillowGame.WillowShield").unwrap();
    let unbound_cls = x
        .vm
        .space
        .classes
        .define("Test.UnboundPrimedShield", Some(sh_cls), vec![])
        .unwrap();
    let fdecl = ow_vm::api::FunctionDecl::native(
        ow_core::ObjectPath::parse("Test.UnboundPrimedShield.ShieldPrimedStateChanged").unwrap(),
        "Test.UnboundPrimedShield.ShieldPrimedStateChanged",
    );
    let fid = x.vm.declare_function(fdecl).unwrap();
    // Create a fresh VM where WillowShield doesn't already have ShieldPrimedStateChanged bound on the parent chain.
    let mut vm2 = Vm::new(
        x.vm.space.clone(),
        DefStore::new_empty(),
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let fid2 = vm2
        .declare_function(ow_vm::api::FunctionDecl::native(
            ow_core::ObjectPath::parse("Test.UnboundPrimedShield.ShieldPrimedStateChanged").unwrap(),
            "Test.UnboundPrimedShield.ShieldPrimedStateChanged",
        ))
        .unwrap();
    vm2.declare_method(unbound_cls, crate::hit::pools::SHIELD_EVENT, None, fid2).unwrap();
    let _ = fid;
    let unb_shield = vm2.space.alloc(unbound_cls, "UnbShield", None, Origin::Runtime).unwrap();
    let sdef_cls = vm2.space.classes.by_path("WillowGame.ShieldDefinition").unwrap();
    let sdef = vm2.space.alloc(sdef_cls, "SDef", None, Origin::Runtime).unwrap();
    let p_mech = vm2.space.prop(sdef_cls, "ShieldPrimeMechanism").unwrap();
    vm2.space.write(sdef, PropAddr::scalar(p_mech), Value::Byte(3)).unwrap();
    let p_sdef = vm2.space.prop(unbound_cls, "ShieldDef").unwrap();
    vm2.space.write(unb_shield, PropAddr::scalar(p_sdef), Value::Object(Some(sdef))).unwrap();
    let p_eq = vm2.space.prop(vm2.space.heap.get(victim).unwrap().class, "EquippedItems").unwrap();
    vm2.space.write(victim, PropAddr::element(p_eq, 0), Value::Object(Some(unb_shield))).unwrap();
    let writes_before = vm2.space.heap.committed_writes();
    not_ported(plan_shield_primed(&vm2, pool, 0.0));
    assert_eq!(vm2.space.heap.committed_writes(), writes_before);

    // 2. plan_on_shield_depleted: non-WillowGameInfo slotless Game and uncloaked WillowPlayerPawn with slotless
    //    BodyClass are not dereferenced and do not trigger spurious NotRead.
    let actor_cls = x.vm.space.classes.by_path("Engine.Actor").unwrap();
    let actors = x.vm.add_service(Actors::new(actor_cls)).unwrap();
    let wi = x.make("Engine.WorldInfo");
    actors.borrow_mut().place_world_info(wi).unwrap();
    let lazy_game = x.lazy("Engine.Actor");
    x.set(wi, "Game", Value::Object(Some(lazy_game)));
    let lazy_body = x.lazy("WillowGame.BodyClassDefinition");
    let uncloaked = x.make("WillowGame.WillowPlayerPawn");
    x.set(uncloaked, "BodyClass", Value::Object(Some(lazy_body)));
    x.set(uncloaked, "bCloaked", Value::Byte(0));
    let (_, p2) = x.wire_pool(uncloaked, "Engine.ResourcePool", 10.0, 10.0);
    let plan = plan_on_shield_depleted(&x.vm, uncloaked, None, 0, Some(p2)).unwrap();
    assert!(plan.skill_manager_write.is_none());
    assert!(plan.combat_music_write.is_none());
}

#[test]
fn plan_shield_primed_preflights_shield_event_via_check_call_write_free() {
    let mut x = fx_in(ParityMode::Off);
    let victim = x.make("WillowGame.WillowPlayerPawn");
    let (_, pool) = x.wire_pool(victim, "WillowGame.ShieldResourcePool", 50.0, 100.0);
    let pdef = x.make("Engine.ResourcePoolDefinition");
    let ctrl = x.make("Engine.Controller");
    x.set(ctrl, "Pawn", Value::Object(Some(victim)));
    x.set(pool, "Definition", Value::Object(Some(pdef)));
    x.set(pool, "AssociatedProvider", Value::Object(Some(ctrl)));

    let sh_cls = x.vm.space.classes.by_path("WillowGame.WillowShield").unwrap();
    let bad_cls = x
        .vm
        .space
        .classes
        .define("Test.ScriptNoBodyPrimedShield", Some(sh_cls), vec![])
        .unwrap();
    let mut vm2 = Vm::new(
        x.vm.space.clone(),
        DefStore::new_empty(),
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let f = vm2
        .declare_function(
            ow_vm::api::FunctionDecl::script(
                ow_core::ObjectPath::parse("Test.ScriptNoBodyPrimedShield.ShieldPrimedStateChanged").unwrap(),
            )
            .with_owner(bad_cls),
        )
        .unwrap();
    vm2.declare_method(bad_cls, crate::hit::pools::SHIELD_EVENT, None, f).unwrap();

    let shield = vm2.space.alloc(bad_cls, "BadShield", None, Origin::Runtime).unwrap();
    let sdef_cls = vm2.space.classes.by_path("WillowGame.ShieldDefinition").unwrap();
    let sdef = vm2.space.alloc(sdef_cls, "SDef", None, Origin::Runtime).unwrap();
    let p_mech = vm2.space.prop(sdef_cls, "ShieldPrimeMechanism").unwrap();
    vm2.space.write(sdef, PropAddr::scalar(p_mech), Value::Byte(3)).unwrap(); // SPM_PrimeOnEmpty
    let p_sdef = vm2.space.prop(bad_cls, "ShieldDef").unwrap();
    vm2.space.write(shield, PropAddr::scalar(p_sdef), Value::Object(Some(sdef))).unwrap();
    let p_primed = vm2.space.prop(bad_cls, "bPrimed").unwrap();
    vm2.space.write(shield, PropAddr::scalar(p_primed), Value::Bool(false)).unwrap();
    let p_eq = vm2.space.prop(vm2.space.heap.get(victim).unwrap().class, "EquippedItems").unwrap();
    vm2.space.write(victim, PropAddr::element(p_eq, 0), Value::Object(Some(shield))).unwrap();

    let before = vm2.space.heap.committed_writes();
    not_ported(plan_shield_primed(&vm2, pool, 0.0));
    assert_eq!(vm2.space.heap.committed_writes(), before, "preflight refusal must be write-free");
    assert_eq!(*vm2.space.read(shield, PropAddr::scalar(p_primed)).unwrap(), Value::Bool(false));
}
