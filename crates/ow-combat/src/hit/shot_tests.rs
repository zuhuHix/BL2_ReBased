//! Synthetic unit tests for `crate::hit::shot` Off closures from
//! `docs/verification/NATIVE_GUN_SHOTS_AND_DIALOG_GROUP.md` (PR #845, decision `2026-12-04-23`).
//! Every package, class, and value is invented (AGENTS.md rule 9). AI-assisted (Antigravity / Gemini 4 Neon).

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::registry::AttributeSystem;
use ow_core::{Missing, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::class_body::CLASS_INTERFACE;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::value::Value;
use ow_package::testkit::ints;
use ow_package::testkit::reflect::{ClassBodySpec, class_body, toy_array_of, toy_struct};
use ow_package::testkit::script::{FunctionSpec, Param, ScriptToy};
use ow_vm::api::{NativeCall, NativePack, Vm};
use ow_vm::error::VmError;

use super::*;
use crate::hit::bind_fn;

static NEXT: AtomicU32 = AtomicU32::new(0);
const NATIVE_FLAGS: u32 = 0x400 | 0x20000;
const CPF_OUT: u64 = 0x100;

fn add_real_class(
    t: &mut ScriptToy,
    name: &str,
    super_ref: i32,
    within: i32,
    flags: u32,
    interfaces: &[i32],
) -> i32 {
    let class_ref = t.p.next_export();
    let default_ref = class_ref + 1;
    let mut spec = ClassBodySpec::new(super_ref, within, default_ref);
    spec.flags = flags;
    spec.interfaces = interfaces.iter().map(|&i| (i, 0)).collect();
    let body = class_body(&mut t.p, &spec);
    let mut exp = ow_package::testkit::Export::new(0, name, body);
    exp.super_ = super_ref;
    let actual = t.p.add_export_with(exp);
    assert_eq!(actual, class_ref);
    let mut def_body = ints(&[0]);
    def_body.extend_from_slice(&t.none);
    let def_actual = t.p.add_export(class_ref, &format!("Default__{name}"), def_body);
    assert_eq!(def_actual, default_ref);
    class_ref
}

fn core_pkg() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&["Class", "ByteProperty", "FloatProperty"]);
    let engine = t.p.add_import("Core", "Package", 0, "Engine");
    let object = t.p.add_import("Core", "Class", engine, "Object");
    let modifier = t.class("AttributeModifier", object);
    t.prop("Byte", modifier, "Type", 0, 0);
    t.prop("Float", modifier, "Value", 0, 0);
    t.p.build()
}

fn engine_pkg() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&[
        "Class",
        "Function",
        "BoolProperty",
        "ByteProperty",
        "IntProperty",
        "FloatProperty",
        "NameProperty",
        "ObjectProperty",
        "ClassProperty",
        "ArrayProperty",
        "StructProperty",
        "ScriptStruct",
    ]);
    let object = add_real_class(&mut t, "Object", 0, 1, 2, &[]);

    let info = toy_struct(&mut t, object, "BehaviorKernelInfo", None);
    t.prop("Bool", info, "bIsInitialRunOfThisBehavior", 0, 0);
    t.prop("Float", info, "NextExecutionDelayTime", 0, 0);

    let hit_info = toy_struct(&mut t, object, "TraceHitInfo", None);
    t.prop("Byte", hit_info, "ToySurfaceHint", 0, 0);

    let impact_struct = toy_struct(&mut t, object, "ImpactInfo", None);
    t.prop("Object", impact_struct, "HitActor", 0, object);
    t.prop("Struct", impact_struct, "HitInfo", 0, hit_info);

    let param_union = toy_struct(&mut t, object, "BehaviorParameterUnion", None);
    t.prop("Name", param_union, "ParameterName", 0, 0);
    t.prop("Struct", param_union, "ImpactInfoData", 0, impact_struct);

    let event_data = toy_struct(&mut t, object, "BehaviorParameters", None);
    toy_array_of(&mut t, event_data, "Parameters", "Struct", param_union);

    // Actor/Controller/Pawn hierarchy with decoded class bodies (IDamageSurface lives in WillowGame.upk).
    let actor = add_real_class(&mut t, "Actor", object, object, 2, &[]);
    let controller = add_real_class(&mut t, "Controller", actor, object, 2, &[]);
    t.prop("Bool", controller, "bIsPlayer", 0, 0);

    let pawn = add_real_class(&mut t, "Pawn", actor, object, 2, &[]);
    t.prop("Object", pawn, "Controller", 0, controller);

    add_real_class(&mut t, "ToyPlainActor", actor, object, 2, &[]);

    // BehaviorBase with RunBehaviors native (exported in the package with real Array<Object> out param).
    let bbase = add_real_class(&mut t, "BehaviorBase", object, object, 2, &[]);
    let with_ref = |kind: &str, name: &str, flags: u64, type_ref: i32| Param { flags, type_ref, ..Param::new(kind, name) };
    // Build RunBehaviors function export with Array<Object> Behaviors out param.
    {
        let fn_idx = t.p.next_export();
        let inner_idx = fn_idx + 6;
        let rb_fn = t.function(
            bbase,
            "RunBehaviors",
            &[
                with_ref("Array", "Behaviors", CPF_OUT, inner_idx),
                with_ref("Object", "SelfObject", 0, object),
                with_ref("Object", "MyInstigatorObject", 0, object),
                with_ref("Object", "OtherEventParticipantObject", 0, object),
                with_ref("Struct", "EventData", 0, event_data),
            ],
            None,
            &[],
            &FunctionSpec::new(NATIVE_FLAGS, "RunBehaviors"),
            |_| None,
        );
        let actual_inner = t.prop("Object", rb_fn.children[0].1, "Behaviors", 0, bbase);
        assert_eq!(actual_inner, inner_idx);
    }

    let apply_params = [
        with_ref("Object", "SelfObject", 0, object),
        with_ref("Struct", "KernelInfo", CPF_OUT, info),
        with_ref("Object", "MyInstigatorObject", 0, object),
        with_ref("Object", "OtherEventParticipantObject", 0, object),
        with_ref("Struct", "EventData", 0, event_data),
    ];
    let toy_beh = add_real_class(&mut t, "ToyImpactBehavior", bbase, object, 2, &[]);
    t.prop("Int", toy_beh, "Tag", 0, 0);
    t.function(
        toy_beh,
        "ApplyBehavior",
        &apply_params,
        None,
        &[],
        &FunctionSpec::new(NATIVE_FLAGS, "ApplyBehavior"),
        |_| None,
    );

    let unbound_beh = add_real_class(&mut t, "ToyUnboundBehavior", bbase, object, 2, &[]);
    t.function(
        unbound_beh,
        "ApplyBehavior",
        &apply_params,
        None,
        &[],
        &FunctionSpec::new(NATIVE_FLAGS, "ApplyBehavior"),
        |_| None,
    );

    t.p.build()
}

fn willow_pkg() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&[
        "Class",
        "Function",
        "BoolProperty",
        "ByteProperty",
        "IntProperty",
        "FloatProperty",
        "ObjectProperty",
        "ClassProperty",
        "ArrayProperty",
        "StructProperty",
        "ScriptStruct",
    ]);
    let engine = t.p.add_import("Core", "Package", 0, "Engine");
    let object = t.p.add_import("Core", "Class", engine, "Object");
    let actor = t.p.add_import("Core", "Class", engine, "Actor");
    let pawn = t.p.add_import("Core", "Class", engine, "Pawn");
    let bbase = t.p.add_import("Core", "Class", engine, "BehaviorBase");
    let hit_info = t.p.add_import("Core", "ScriptStruct", object, "TraceHitInfo");
    let kernel_info = t.p.add_import("Core", "ScriptStruct", object, "BehaviorKernelInfo");
    let event_data = t.p.add_import("Core", "ScriptStruct", object, "BehaviorParameters");

    let idamage = add_real_class(&mut t, "IDamageSurface", object, object, 2 | CLASS_INTERFACE, &[]);
    let surf_actor = add_real_class(&mut t, "ToySurfaceActor", actor, object, 2, &[idamage]);
    let surf_params = [Param { type_ref: hit_info, ..Param::new("Struct", "HitInfo") }];
    t.function(
        surf_actor,
        "GetDamageSurfaceTypeFromHit",
        &surf_params,
        Some(("Byte", 0)),
        &[],
        &FunctionSpec::new(NATIVE_FLAGS, "GetDamageSurfaceTypeFromHit"),
        |_| None,
    );

    let with_ref = |kind: &str, name: &str, flags: u64, type_ref: i32| Param { flags, type_ref, ..Param::new(kind, name) };
    let apply_params = [
        with_ref("Object", "SelfObject", 0, object),
        with_ref("Struct", "KernelInfo", CPF_OUT, kernel_info),
        with_ref("Object", "MyInstigatorObject", 0, object),
        with_ref("Object", "OtherEventParticipantObject", 0, object),
        with_ref("Struct", "EventData", 0, event_data),
    ];
    let explode = add_real_class(&mut t, "Behavior_Explode", bbase, object, 2, &[]);
    t.prop("Object", explode, "Definition", 0, object);
    t.function(
        explode,
        "ApplyBehavior",
        &apply_params,
        None,
        &[],
        &FunctionSpec::new(NATIVE_FLAGS, "ApplyBehavior"),
        |_| None,
    );

    let wpawn = t.class("WillowPawn", pawn);
    t.class("WillowPlayerPawn", wpawn);
    t.class("WillowAIPawn", wpawn);
    t.class("WillowDmgSource_Bullet", object);
    t.class("DamageTypeDefinition", object);
    t.class("ImpactDefinition", object);
    t.class("ExplosionDefinition", object);

    let inv_mgr = t.class("WillowInventoryManager", object);
    t.prop("Bool", inv_mgr, "bInfiniteAmmo", 0, 0);

    let fmode = t.class("FiringModeDefinition", object);
    let bullet_resp = toy_struct(&mut t, fmode, "BulletImpactEventData", None);
    t.prop("Byte", bullet_resp, "DamageSurfaceType", 0, 0);
    t.prop("Bool", bullet_resp, "bDisableRegularBulletDamage", 0, 0);
    toy_array_of(&mut t, bullet_resp, "Behaviors", "Object", object);
    t.prop("Byte", fmode, "FireType", 0, 0);
    t.prop("Object", fmode, "DamageTypeDefinition", 0, object);
    t.prop("Bool", fmode, "bSuppressImpactEffects", 0, 0);
    t.prop("Object", fmode, "ExplosionOverrideDefinition", 0, object);
    toy_array_of(&mut t, fmode, "ImpactResponses", "Struct", bullet_resp);
    toy_array_of(&mut t, fmode, "OnAnyImpact", "Object", object);

    let weapon = t.class("WillowWeapon", object);
    t.prop("Byte", weapon, "CurrentFireMode", 0, 0);
    t.prop("Int", weapon, "ProjectilesPerShot", 0, 0);
    t.prop("Float", weapon, "InstantHitDamage", 0, 0);
    t.prop("Float", weapon, "InstantHitDamageBaseValue", 0, 0);
    toy_array_of(&mut t, weapon, "InstantHitDamageModifierStack", "Object", object);
    t.prop("Int", weapon, "ShotCost", 0, 0);
    t.prop("Int", weapon, "StoredAmmo", 0, 0);
    t.prop("Object", weapon, "InvManager", 0, inv_mgr);
    // InstantHitDamageTypes: array of Class.
    {
        let idx = t.p.next_export();
        t.prop("Array", weapon, "InstantHitDamageTypes", 0, idx + 1);
        t.prop_tail("Class", idx, "InstantHitDamageTypes", 0, &ints(&[object, object]));
    }
    toy_array_of(&mut t, weapon, "InstantHitDamageTypeDefinitions", "Object", object);
    toy_array_of(&mut t, weapon, "InstantHitImpactDefinitions", "Object", object);
    t.function(
        weapon,
        "AddAmmo",
        &[Param::new("Int", "Amount")],
        None,
        &[],
        &FunctionSpec::new(NATIVE_FLAGS, "AddAmmo"),
        |_| None,
    );

    t.p.build()
}

struct ShotFx {
    vm: Vm,
    dir: PathBuf,
}

impl Drop for ShotFx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl ShotFx {
    fn new(mode: ParityMode) -> Self {
        Self::new_with_surface(mode, true)
    }

    fn new_with_surface(mode: ParityMode, bind_default_surface: bool) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "ow-combat-shot-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let (c, e, w) = (core_pkg(), engine_pkg(), willow_pkg());
        let defs = DefStore::from_synthetic(
            &dir,
            &[("Core.upk", &c), ("Engine.upk", &e), ("WillowGame.upk", &w)],
            IdentityPolicy::FirstInScanOrder,
            mode,
        )
        .unwrap();
        let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), mode);
        ow_behavior::kernel::natives::Pack.register(&mut vm).unwrap();
        // Preload classes and resolve interface tables for ToySurfaceActor/ToyPlainActor so tests stay load-free.
        for path in [
            "Core.AttributeModifier",
            "Engine.Actor",
            "Engine.Controller",
            "Engine.Pawn",
            "Engine.ToyPlainActor",
            "Engine.BehaviorBase",
            "Engine.ToyImpactBehavior",
            "Engine.ToyUnboundBehavior",
            "WillowGame.IDamageSurface",
            "WillowGame.ToySurfaceActor",
            "WillowGame.Behavior_Explode",
            "WillowGame.WillowPawn",
            "WillowGame.WillowPlayerPawn",
            "WillowGame.WillowAIPawn",
            "WillowGame.WillowDmgSource_Bullet",
            "WillowGame.DamageTypeDefinition",
            "WillowGame.ImpactDefinition",
            "WillowGame.ExplosionDefinition",
            "WillowGame.WillowInventoryManager",
            "WillowGame.FiringModeDefinition",
            "WillowGame.WillowWeapon",
        ] {
            let _ = vm.find_class(path).unwrap();
        }
        // Load function code for BehaviorBase, behaviors, ToySurfaceActor, and WillowWeapon so preflight stays load-free.
        for fn_path in [
            "Engine.BehaviorBase.RunBehaviors",
            "Engine.ToyImpactBehavior.ApplyBehavior",
            "WillowGame.Behavior_Explode.ApplyBehavior",
            "Engine.ToyUnboundBehavior.ApplyBehavior",
            "WillowGame.ToySurfaceActor.GetDamageSurfaceTypeFromHit",
            "WillowGame.WillowWeapon.AddAmmo",
        ] {
            let _ = vm.find_function(fn_path).unwrap();
        }
        if bind_default_surface {
            let surf_fn = vm.find_function("WillowGame.ToySurfaceActor.GetDamageSurfaceTypeFromHit").unwrap();
            vm.register_native_for(
                surf_fn,
                Rc::new(|c: &mut NativeCall<'_>| {
                    let info = c.arg(0)?;
                    let b = super::super::access::field(c.vm, info, "ToySurfaceHint")
                        .and_then(|v| match v {
                            Value::Byte(b) => Some(b),
                            _ => None,
                        })
                        .unwrap_or(0);
                    Ok(Value::Byte(b))
                }),
            )
            .unwrap();
        }

        let iface = vm.find_class("WillowGame.IDamageSurface").unwrap();
        for cls in ["WillowGame.ToySurfaceActor", "Engine.ToyPlainActor"] {
            let c = vm.find_class(cls).unwrap();
            let _ = vm.implements_checked(c, iface).unwrap();
        }
        // Bind AddAmmo native to adjust StoredAmmo.
        let add_ammo = vm.find_function("WillowGame.WillowWeapon.AddAmmo").unwrap();
        vm.register_native_for(
            add_ammo,
            Rc::new(|c: &mut NativeCall<'_>| {
                let w = c.this.unwrap();
                let Value::Int(delta) = c.arg(0)? else { panic!("expected int") };
                let delta = *delta;
                let cur = match super::super::access::get(c.vm, w, "StoredAmmo")? {
                    Some(Value::Int(n)) => n,
                    _ => 0,
                };
                super::super::access::set(c.vm, w, "StoredAmmo", Value::Int(cur + delta))?;
                Ok(Value::None)
            }),
        )
        .unwrap();
        Self { vm, dir }
    }

    fn make(&mut self, path: &str) -> ObjRef {
        let c = self.vm.find_class(path).unwrap();
        self.vm.space.alloc(c, "ToyObj", None, Origin::Runtime).unwrap()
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

    fn modifier(&mut self, kind: u8, val: f32) -> ObjRef {
        let m = self.make("Core.AttributeModifier");
        self.set(m, "Type", Value::Byte(kind));
        self.set(m, "Value", Value::Float(val));
        m
    }

    fn weapon(&mut self, projectiles: i32, base: f32, full: f32, mods: &[ObjRef], shot_cost: i32, ammo: i32) -> ObjRef {
        let w = self.make("WillowGame.WillowWeapon");
        let dmg_cls = self.vm.find_class("WillowGame.WillowDmgSource_Bullet").unwrap();
        let dt = self.make("WillowGame.DamageTypeDefinition");
        let imp = self.make("WillowGame.ImpactDefinition");
        self.set(w, "CurrentFireMode", Value::Byte(0));
        self.set(w, "ProjectilesPerShot", Value::Int(projectiles));
        self.set(w, "InstantHitDamageBaseValue", Value::Float(base));
        self.set(w, "InstantHitDamage", Value::Float(full));
        self.set(
            w,
            "InstantHitDamageModifierStack",
            Value::array(mods.iter().map(|&m| Value::Object(Some(m))).collect()),
        );
        self.set(w, "ShotCost", Value::Int(shot_cost));
        self.set(w, "StoredAmmo", Value::Int(ammo));
        self.set(w, "InstantHitDamageTypes", Value::array(vec![Value::Class(Some(dmg_cls))]));
        self.set(w, "InstantHitDamageTypeDefinitions", Value::array(vec![Value::Object(Some(dt))]));
        self.set(w, "InstantHitImpactDefinitions", Value::array(vec![Value::Object(Some(imp))]));
        w
    }

    fn firing_mode_obj(&mut self, fire_type: u8, own_dt: Option<ObjRef>) -> ObjRef {
        let m = self.make("WillowGame.FiringModeDefinition");
        self.set(m, "FireType", Value::Byte(fire_type));
        self.set(m, "DamageTypeDefinition", Value::Object(own_dt));
        m
    }

    fn impact_response_val(&self, surface: u8, disable_regular: bool, behaviors: Vec<ObjRef>) -> Value {
        let ty = self
            .vm
            .space
            .classes
            .struct_by_path("WillowGame.FiringModeDefinition.BulletImpactEventData")
            .unwrap();
        let mut v = self.vm.space.classes.struct_defaults(ty).unwrap();
        assert!(super::super::access::set_field(&self.vm, &mut v, "DamageSurfaceType", Value::Byte(surface)));
        assert!(super::super::access::set_field(&self.vm, &mut v, "bDisableRegularBulletDamage", Value::Bool(disable_regular)));
        assert!(super::super::access::set_field(
            &self.vm,
            &mut v,
            "Behaviors",
            Value::array(behaviors.into_iter().map(|b| Value::Object(Some(b))).collect()),
        ));
        v
    }

    fn hit_info_val(&self, surface_hint: u8) -> Value {
        let ty = self.vm.space.classes.struct_by_path("Engine.Object.TraceHitInfo").unwrap();
        let mut v = self.vm.space.classes.struct_defaults(ty).unwrap();
        assert!(super::super::access::set_field(&self.vm, &mut v, "ToySurfaceHint", Value::Byte(surface_hint)));
        v
    }

    fn impact_val(&self, hit_actor: Option<ObjRef>, hit_info: Value) -> Value {
        let ty = self.vm.space.classes.struct_by_path("Engine.Object.ImpactInfo").unwrap();
        let mut v = self.vm.space.classes.struct_defaults(ty).unwrap();
        assert!(super::super::access::set_field(&self.vm, &mut v, "HitActor", Value::Object(hit_actor)));
        assert!(super::super::access::set_field(&self.vm, &mut v, "HitInfo", hit_info));
        v
    }

    fn counters(&self) -> (u64, u64, u64) {
        (
            self.vm.space.heap.committed_writes(),
            self.vm.defs.load_transitions() + self.vm.class_code_loads(),
            self.vm.rng.draws(),
        )
    }
}

#[test]
fn multi_pellet_player_splits_bonus_damage_while_ai_and_hitscan_keep_full_damage() {
    let mut x = ShotFx::new(ParityMode::Off);
    let player = x.make("WillowGame.WillowPlayerPawn");
    let ai = x.make("WillowGame.WillowAIPawn");
    let ai_ctrl = x.make("Engine.Controller");
    x.set(ai_ctrl, "bIsPlayer", Value::Bool(false));
    x.set(ai, "Controller", Value::Object(Some(ai_ctrl)));

    let bullet_mode = x.firing_mode_obj(0, None);
    let hitscan_mode = x.firing_mode_obj(3, None);

    // (a) Player 6-pellet shotgun with pre_add=0, post_add=0, scale=+0.5 (S=1.5):
    // base=100 -> full InstantHitDamage=150 -> per-pellet = 150.0.
    let scale_pos = x.modifier(0, 0.5);
    let w_no_bonus = x.weapon(6, 100.0, 150.0, &[scale_pos], 2, 20);
    let before = x.counters();
    let batch = plan_shot(&mut x.vm, w_no_bonus, Some(bullet_mode), Some(player)).unwrap().unwrap();
    assert_eq!(batch.pellets, 6);
    assert!((batch.shot.damage - 150.0).abs() < 1e-9, "got {}", batch.shot.damage);
    assert_eq!(x.counters(), before, "read-only and load-free");

    // (b) Player 6-pellet shotgun with post_add=60 (Amp bonus), base=100, S=1.0 -> 100 + 60/6 = 110 per pellet.
    let amp = x.modifier(2, 60.0);
    let w_amp = x.weapon(6, 100.0, 160.0, &[amp], 2, 20);
    let batch = plan_shot(&mut x.vm, w_amp, Some(bullet_mode), Some(player)).unwrap().unwrap();
    assert_eq!(batch.pellets, 6);
    assert!((batch.shot.damage - 110.0).abs() < 1e-9, "Amp split: got {}", batch.shot.damage);

    // Also test pre_add + scale_pos + scale_neg + post_add:
    // base=80, scale_pos=0.5, scale_neg=-0.25 => S = 1.5 / 1.25 = 1.2; pre_add=30, post_add=24, pellets=6:
    // per_pellet = (30 * 1.2 + 24) / 6 + 80 * 1.2 = 60 / 6 + 96 = 106.0.
    let m_spos = x.modifier(0, 0.5);
    let m_sneg = x.modifier(0, -0.25);
    let m_pre = x.modifier(1, 30.0);
    let m_post = x.modifier(2, 24.0);
    let w_all = x.weapon(6, 80.0, 156.0, &[m_spos, m_sneg, m_pre, m_post], 1, 10);
    let batch = plan_shot(&mut x.vm, w_all, Some(bullet_mode), Some(player)).unwrap().unwrap();
    assert!((batch.shot.damage - 106.0).abs() < 1e-9, "full formula: got {}", batch.shot.damage);

    // (c) AI 6-pellet shotgun with post_add=60 keeps full InstantHitDamage (160.0).
    let batch = plan_shot(&mut x.vm, w_amp, Some(bullet_mode), Some(ai)).unwrap().unwrap();
    assert_eq!(batch.pellets, 6);
    assert!((batch.shot.damage - 160.0).abs() < 1e-9, "AI full damage: got {}", batch.shot.damage);

    // Non-WillowPlayerPawn whose Controller.bIsPlayer == true splits bonus damage.
    x.set(ai_ctrl, "bIsPlayer", Value::Bool(true));
    assert!(is_player_pawn(&x.vm, Some(ai)).unwrap());
    let batch = plan_shot(&mut x.vm, w_amp, Some(bullet_mode), Some(ai)).unwrap().unwrap();
    assert!((batch.shot.damage - 110.0).abs() < 1e-9);

    // (d) HitScan multi-pellet by player keeps full InstantHitDamage (160.0).
    let batch = plan_shot(&mut x.vm, w_amp, Some(hitscan_mode), Some(player)).unwrap().unwrap();
    assert_eq!(batch.pellets, 6);
    assert!((batch.shot.damage - 160.0).abs() < 1e-9, "HitScan full damage: got {}", batch.shot.damage);

    // (e) Single-pellet Bullet by player keeps full InstantHitDamage.
    let w_single = x.weapon(1, 100.0, 160.0, &[amp], 1, 10);
    let batch = plan_shot(&mut x.vm, w_single, Some(bullet_mode), Some(player)).unwrap().unwrap();
    assert_eq!(batch.pellets, 1);
    assert!((batch.shot.damage - 160.0).abs() < 1e-9);
}

#[test]
fn consume_ammo_deducts_shot_cost_once_for_multi_pellet_and_no_firing_mode() {
    let mut x = ShotFx::new(ParityMode::Off);
    let player = x.make("WillowGame.WillowPlayerPawn");
    let bullet_mode = x.firing_mode_obj(0, None);
    let w = x.weapon(6, 50.0, 50.0, &[], 2, 12);

    // 6-pellet shot deducts ShotCost=2 once (12 -> 10).
    let fired = fire_shot_with_ammo(&mut x.vm, w, Some(bullet_mode), Some(player)).unwrap();
    assert_eq!(fired.ammo_spent, 2);
    assert_eq!(fired.batch.unwrap().pellets, 6);
    assert_eq!(x.get(w, "StoredAmmo"), Value::Int(10));

    // No firing mode still deducts ShotCost=2 once (10 -> 8) and produces zero hits (batch == None).
    let fired_none = fire_shot_with_ammo(&mut x.vm, w, None, Some(player)).unwrap();
    assert_eq!(fired_none.ammo_spent, 2);
    assert!(fired_none.batch.is_none(), "no firing mode produces zero pellets");
    assert_eq!(x.get(w, "StoredAmmo"), Value::Int(8));

    // Infinite ammo deducts 0 with zero writes.
    let mgr = x.make("WillowGame.WillowInventoryManager");
    x.set(mgr, "bInfiniteAmmo", Value::Bool(true));
    x.set(w, "InvManager", Value::Object(Some(mgr)));
    let before = x.counters();
    let fired_inf = fire_shot_with_ammo(&mut x.vm, w, Some(bullet_mode), Some(player)).unwrap();
    assert_eq!(fired_inf.ammo_spent, 0);
    assert_eq!(x.counters(), before, "bInfiniteAmmo writes nothing");
    assert_eq!(x.get(w, "StoredAmmo"), Value::Int(8));
}

#[test]
fn firing_mode_damage_type_is_pure_override_with_fallback_to_index_zero() {
    let mut x = ShotFx::new(ParityMode::Off);
    let dt_y = x.make("WillowGame.DamageTypeDefinition");
    let dt_z = x.make("WillowGame.DamageTypeDefinition");
    let dt_x = x.make("WillowGame.DamageTypeDefinition");
    let w = x.weapon(1, 20.0, 20.0, &[], 1, 10);
    x.set(w, "InstantHitDamageTypeDefinitions", Value::array(vec![Value::Object(Some(dt_y)), Value::Object(Some(dt_z))]));
    let mode_override = x.firing_mode_obj(0, Some(dt_x));
    let mode_none = x.firing_mode_obj(0, None);

    let w_empty = x.weapon(1, 20.0, 20.0, &[], 1, 10);
    x.set(w_empty, "InstantHitDamageTypeDefinitions", Value::array(vec![]));

    let before = x.counters();
    assert_eq!(damage_type_for_firing_mode(&x.vm, w, Some(mode_override)).unwrap(), Some(dt_x));
    assert_eq!(damage_type_for_firing_mode(&x.vm, w, Some(mode_none)).unwrap(), Some(dt_y));
    assert_eq!(damage_type_for_firing_mode(&x.vm, w, None).unwrap(), Some(dt_y));
    // Empty weapon array with mode.DamageTypeDefinition == None returns None.
    assert_eq!(damage_type_for_firing_mode(&x.vm, w_empty, Some(mode_none)).unwrap(), None);
    assert_eq!(damage_type_for_firing_mode(&x.vm, w_empty, Some(mode_override)).unwrap(), Some(dt_x));
    assert_eq!(x.counters(), before, "strictly read-only and load-free");
}

#[test]
fn impact_responses_surface_lookup_disable_regular_damage_and_run_behaviors_with_explode_override() {
    let mut x = ShotFx::new(ParityMode::Off);
    let player = x.make("WillowGame.WillowPlayerPawn");
    let w = x.weapon(1, 40.0, 40.0, &[], 1, 10);
    let dt_override = x.make("WillowGame.DamageTypeDefinition");
    let explosion_def = x.make("WillowGame.ExplosionDefinition");
    let explosion_override = x.make("WillowGame.ExplosionDefinition");
    let mode = x.firing_mode_obj(0, Some(dt_override));

    let plain_actor = x.make("Engine.ToyPlainActor");
    let surf_actor = x.make("WillowGame.ToySurfaceActor");

    // Trace record of ApplyBehavior invocations: (kind, seen_def, seen_impact_param_name, seen_hit_actor).
    let log: Rc<RefCell<Vec<(String, Option<ObjRef>, Option<String>, Option<ObjRef>)>>> =
        Rc::new(RefCell::new(Vec::new()));
    let read_impact_param = |vm: &Vm, ev: &Value| -> (Option<String>, Option<ObjRef>) {
        let Some(Value::Array(items)) = super::super::access::field(vm, ev, "Parameters") else {
            return (None, None);
        };
        let Some(entry) = items.last() else { return (None, None) };
        let name = super::super::access::field(vm, entry, "ParameterName").and_then(|v| match v {
            Value::Name(id) => Some(vm.space.names.text(id).into_owned()),
            _ => None,
        });
        let hit_actor = super::super::access::field(vm, entry, "ImpactInfoData").and_then(|imp| {
            super::super::access::field(vm, &imp, "HitActor").and_then(|v| match v {
                Value::Object(o) => o,
                _ => None,
            })
        });
        (name, hit_actor)
    };
    let log_beh = log.clone();
    let f_toy = x.vm.find_function("Engine.ToyImpactBehavior.ApplyBehavior").unwrap();
    x.vm.register_native_for(
        f_toy,
        Rc::new(move |c: &mut NativeCall<'_>| {
            let ev = c.arg(4)?;
            let (var_name, hit_actor) = read_impact_param(c.vm, ev);
            log_beh.borrow_mut().push(("ToyImpactBehavior".to_string(), None, var_name, hit_actor));
            Ok(Value::None)
        }),
    )
    .unwrap();
    let log_exp = log.clone();
    let fail_explode = Rc::new(std::cell::Cell::new(false));
    let fail_exp_flag = fail_explode.clone();
    let f_exp = x.vm.find_function("WillowGame.Behavior_Explode.ApplyBehavior").unwrap();
    x.vm.register_native_for(
        f_exp,
        Rc::new(move |c: &mut NativeCall<'_>| {
            let b = c.this.unwrap();
            if fail_exp_flag.get() {
                // Mutate a property before failing so partial writes are observed.
                super::super::access::set(c.vm, b, "Definition", Value::Object(None))?;
                return Err(NotYet::not_read("invented mid-behavior stop", RECORD_GUN_SHOTS).into());
            }
            let seen_def = super::super::access::object(c.vm, b, "Definition")?;
            let ev = c.arg(4)?;
            let (var_name, hit_actor) = read_impact_param(c.vm, ev);
            log_exp.borrow_mut().push(("Behavior_Explode".to_string(), seen_def, var_name, hit_actor));
            Ok(Value::None)
        }),
    )
    .unwrap();

    let explode_beh = x.make("WillowGame.Behavior_Explode");
    x.set(explode_beh, "Definition", Value::Object(Some(explosion_def)));
    let resp_beh = x.make("Engine.ToyImpactBehavior");

    // ImpactResponses: surface 4 disables regular bullet damage and runs resp_beh.
    let r4 = x.impact_response_val(4, true, vec![resp_beh]);
    x.set(mode, "ImpactResponses", Value::array(vec![r4]));

    // (a) Non-matching surface (plain_actor -> surface 0, empty OnAnyImpact): TakeDamage runs normally with override DT.
    let planned_shot = plan_shot(&mut x.vm, w, Some(mode), Some(player)).unwrap().unwrap().shot;
    let mut took_damage = None;
    let impact_plain = ImpactRecord::new(Some(plain_actor), None, None);
    let out = process_instant_hit_bullet(
        &mut x.vm,
        w,
        Some(mode),
        Some(&planned_shot),
        &impact_plain,
        Some(w),
        Some(player),
        Some(plain_actor),
        None,
        |_vm, s| {
            took_damage = Some(*s);
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(out.surface, 0);
    assert_eq!(out.response_index, None);
    assert!(out.regular_damage_applied);
    assert_eq!(out.behavior_batches_run, 0);
    assert_eq!(took_damage.unwrap().damage_type, Some(dt_override));
    assert!(log.borrow().is_empty());

    // (b) & (c) Matching surface (surf_actor with hint=4) + non-empty OnAnyImpact([explode_beh]) with
    // ExplosionOverrideDefinition == None: skips TakeDamage, runs OnAnyImpact THEN ImpactResponses[0].Behaviors,
    // packing BehaviorParameters.Parameters with ParameterName == "ImpactData" and ImpactInfoData.HitActor == surf_actor,
    // without clobbering Behavior_Explode.Definition.
    x.set(mode, "OnAnyImpact", Value::array(vec![Value::Object(Some(explode_beh))]));
    let hi = x.hit_info_val(4);
    let imp_val = x.impact_val(Some(surf_actor), hi.clone());
    let impact_surf = ImpactRecord::new(Some(surf_actor), Some(hi), Some(imp_val));
    let mut called_td = false;
    let out = process_instant_hit_bullet(
        &mut x.vm,
        w,
        Some(mode),
        Some(&planned_shot),
        &impact_surf,
        Some(w),
        Some(player),
        Some(surf_actor),
        None,
        |_vm, _s| {
            called_td = true;
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(out.surface, 4);
    assert_eq!(out.response_index, Some(0));
    assert!(!out.regular_damage_applied);
    assert!(!called_td, "bDisableRegularBulletDamage skipped TakeDamage");
    assert_eq!(out.behavior_batches_run, 2);
    assert_eq!(x.get(explode_beh, "Definition"), Value::Object(Some(explosion_def)));
    let recorded = log.borrow().clone();
    assert_eq!(recorded.len(), 2);
    assert_eq!(
        recorded[0],
        ("Behavior_Explode".to_string(), Some(explosion_def), Some(IMPACT_DATA_VAR_NAME.to_string()), Some(surf_actor))
    );
    assert_eq!(
        recorded[1],
        ("ToyImpactBehavior".to_string(), None, Some(IMPACT_DATA_VAR_NAME.to_string()), Some(surf_actor))
    );

    // (c2) Non-None FiringModeDefinition.ExplosionOverrideDefinition on a batch containing WillowGame.Behavior_Explode
    // refuses write-free in preflight with NotRead (cooked Behavior_Explode has no ExplosionOverrideDefinition property).
    x.set(mode, "ExplosionOverrideDefinition", Value::Object(Some(explosion_override)));
    let before = x.counters();
    let mut td_ran_ov = false;
    let err = process_instant_hit_bullet(
        &mut x.vm,
        w,
        Some(mode),
        Some(&planned_shot),
        &impact_plain,
        Some(w),
        Some(player),
        Some(plain_actor),
        None,
        |_vm, _s| {
            td_ran_ov = true;
            Ok(())
        },
    )
    .unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{err}");
    assert!(!td_ran_ov, "preflight refused before TakeDamage");
    assert_eq!(x.counters(), before, "zero writes before NotRead refusal");
    assert_eq!(x.get(explode_beh, "Definition"), Value::Object(Some(explosion_def)));
    x.set(mode, "ExplosionOverrideDefinition", Value::Object(None));

    // (d) Unbound behavior refuses in preflight BEFORE calling TakeDamage.
    let unbound = x.make("Engine.ToyUnboundBehavior");
    x.set(mode, "OnAnyImpact", Value::array(vec![Value::Object(Some(explode_beh)), Value::Object(Some(unbound))]));
    let before = x.counters();
    let mut td_ran = false;
    let err = process_instant_hit_bullet(
        &mut x.vm,
        w,
        Some(mode),
        Some(&planned_shot),
        &impact_plain,
        Some(w),
        Some(player),
        Some(plain_actor),
        None,
        |_vm, _s| {
            td_ran = true;
            Ok(())
        },
    )
    .unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotPorted), "{err}");
    assert!(!td_ran, "preflight refused before TakeDamage");
    assert_eq!(x.counters(), before, "zero writes before refusal");

    // (e) IDamageSurface actor with absent HitInfo refuses with NotRead and zero writes;
    // residency is required only on IDamageSurface actors (plain non-IDamageSurface stand-in returns SURFACE_DEFAULT).
    let before = x.counters();
    let err = damage_surface_type_from_impact(&mut x.vm, Some(surf_actor), None).unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{err}");
    assert_eq!(x.counters(), before, "zero writes on absent HitInfo");

    let plain_cls = x.vm.space.heap.get(plain_actor).unwrap().class;
    let lazy_plain = x
        .vm
        .space
        .alloc_stand_in(plain_cls, "LazyPlain", ow_object::heap::Origin::Default { class: plain_cls })
        .unwrap();
    let before = x.counters();
    assert_eq!(
        damage_surface_type_from_impact(&mut x.vm, Some(lazy_plain), None).unwrap(),
        SURFACE_DEFAULT
    );
    assert_eq!(x.counters(), before, "zero writes on non-IDamageSurface stand-in");

    let surf_cls = x.vm.space.heap.get(surf_actor).unwrap().class;
    let lazy_surf = x
        .vm
        .space
        .alloc_stand_in(surf_cls, "LazySurf", ow_object::heap::Origin::Default { class: surf_cls })
        .unwrap();
    // Ensure surf_cls has at least one slot or clear slots on a live object with fields if needed; check via stand-in when slot_count > 0.
    let before = x.counters();
    if x.vm.space.classes.get_layout(surf_cls).is_some_and(|l| l.slot_count() > 0) {
        let err = damage_surface_type_from_impact(&mut x.vm, Some(lazy_surf), None).unwrap_err();
        assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{err}");
        assert_eq!(x.counters(), before, "zero writes on IDamageSurface stand-in");
    }

    // (f) Runtime error inside Behavior_Explode after mutating state marks partial writes.
    fail_explode.set(true);
    x.set(mode, "OnAnyImpact", Value::array(vec![Value::Object(Some(explode_beh))]));
    let err = run_behaviors_for_impact(
        &mut x.vm,
        mode,
        None,
        &impact_plain,
        Some(w),
        Some(player),
        Some(plain_actor),
        None,
    )
    .unwrap_err();
    assert!(err.to_string().contains("stopped after partial writes: "), "{err}");
}

#[test]
fn non_finite_floats_are_script_errors_and_reference_mode_remains_unchanged() {
    let mut x = ShotFx::new(ParityMode::Off);
    let player = x.make("WillowGame.WillowPlayerPawn");
    let mode = x.firing_mode_obj(0, None);
    let bad_mod = x.modifier(2, f32::NAN);
    let w_nan_mod = x.weapon(6, 50.0, 50.0, &[bad_mod], 1, 10);
    assert!(matches!(
        plan_shot(&mut x.vm, w_nan_mod, Some(mode), Some(player)),
        Err(VmError::Script { .. })
    ));
    let w_inf_dmg = x.weapon(1, 50.0, f32::INFINITY, &[], 1, 10);
    assert!(matches!(
        plan_shot(&mut x.vm, w_inf_dmg, Some(mode), Some(player)),
        Err(VmError::Script { .. })
    ));

    // Reference invariance: old NotRead refusals remain intact, Off-only helpers refuse in Reference.
    let mut r = ShotFx::new(ParityMode::Reference);
    let r_player = r.make("WillowGame.WillowPlayerPawn");
    let r_dt = r.make("WillowGame.DamageTypeDefinition");
    let r_mode_dt = r.firing_mode_obj(0, Some(r_dt));
    let r_mode = r.firing_mode_obj(0, None);
    let r_w_multi = r.weapon(6, 50.0, 50.0, &[], 1, 10);
    let r_w_one = r.weapon(1, 50.0, 50.0, &[], 1, 10);
    assert!(matches!(
        plan_shot(&mut r.vm, r_w_multi, Some(r_mode), Some(r_player)),
        Err(VmError::NotYet(ref n)) if n.missing == Missing::NotRead
    ));
    assert!(matches!(
        plan_shot(&mut r.vm, r_w_one, None, Some(r_player)),
        Err(VmError::NotYet(ref n)) if n.missing == Missing::NotRead
    ));
    assert!(matches!(
        plan_shot(&mut r.vm, r_w_one, Some(r_mode_dt), Some(r_player)),
        Err(VmError::NotYet(ref n)) if n.missing == Missing::NotRead
    ));
    assert!(matches!(
        fire_shot_with_ammo(&mut r.vm, r_w_one, Some(r_mode), Some(r_player)),
        Err(VmError::NotYet(ref n)) if n.missing == Missing::NotRead
    ));
    assert!(matches!(
        consume_shot_ammo(&mut r.vm, r_w_one),
        Err(VmError::NotYet(ref n)) if n.missing == Missing::NotRead
    ));
}

/// Fleet hardening: forward-declared (undefined) struct parameters on `ApplyBehavior` (param 1 or param 4)
/// return `VmError::Script` write-free instead of panicking inside `ClassTable::zero_value`.
#[test]
fn run_behaviors_for_impact_rejects_undefined_apply_behavior_struct_params_write_free() {
    use ow_object::heap::Origin;
    use ow_object::layout::{PropKind, PropertyDecl};

    let mut x = ShotFx::new(ParityMode::Off);
    let bbase_cls = x.vm.find_class("Engine.BehaviorBase").unwrap();
    let obj_cls = x.vm.find_class("Engine.Object").unwrap();
    let forward_sid = x
        .vm
        .space
        .classes
        .declare_struct("Toy.ForwardApplyBehaviorStruct")
        .unwrap();
    let ok_sid = x
        .vm
        .space
        .classes
        .define_struct("Toy.OkApplyBehaviorStruct", None, vec![])
        .unwrap();

    for (tag, k1, k4) in [
        ("Param1Forward", PropKind::Struct(forward_sid), PropKind::Struct(ok_sid)),
        ("Param4Forward", PropKind::Struct(ok_sid), PropKind::Struct(forward_sid)),
    ] {
        let beh_cls = x
            .vm
            .space
            .classes
            .define(&format!("Toy.{tag}Behavior"), Some(bbase_cls), vec![])
            .unwrap();
        let mk_p = |vm: &mut Vm, n: &str, k: PropKind| {
            PropertyDecl::new(vm.space.names.intern(n), k).with_flags(PropertyDecl::PARAM)
        };
        let params = vec![
            mk_p(&mut x.vm, "SelfObject", PropKind::Object { class: obj_cls }),
            mk_p(&mut x.vm, "Record", k1),
            mk_p(&mut x.vm, "Instigator", PropKind::Object { class: obj_cls }),
            mk_p(&mut x.vm, "Other", PropKind::Object { class: obj_cls }),
            mk_p(&mut x.vm, "EventData", k4),
        ];
        let f = x
            .vm
            .declare_function(
                ow_vm::api::FunctionDecl::native(
                    ow_core::ObjectPath::parse(&format!("Toy.{tag}Behavior.ApplyBehavior")).unwrap(),
                    format!("{tag}Behavior.ApplyBehavior"),
                )
                .with_owner(beh_cls)
                .with_params(params),
            )
            .unwrap();
        x.vm.declare_method(beh_cls, "ApplyBehavior", None, f).unwrap();
        x.vm.register_native_for(f, Rc::new(|_| Ok(Value::None))).unwrap();

        let beh = x.vm.space.alloc(beh_cls, &format!("Beh_{tag}"), None, Origin::Runtime).unwrap();
        let mode = x.firing_mode_obj(0, None);
        x.set(mode, "OnAnyImpact", Value::array(vec![Value::Object(Some(beh))]));
        let player = x.make("WillowGame.WillowPlayerPawn");
        let plain_actor = x.make("Engine.ToyPlainActor");
        let w = x.weapon(1, 50.0, 50.0, &[], 1, 10);
        let impact = ImpactRecord::new(Some(plain_actor), None, None);

        let before = x.counters();
        let err = run_behaviors_for_impact(
            &mut x.vm,
            mode,
            None,
            &impact,
            Some(w),
            Some(player),
            Some(plain_actor),
            None,
        )
        .unwrap_err();
        assert!(
            matches!(err, VmError::Script { ref message, .. } if message.contains("not defined")),
            "{tag}: expected VmError::Script for undefined struct param, got {err:?}"
        );
        assert_eq!(x.counters(), before, "{tag}: zero writes on preflight refusal");
    }
}

#[test]
fn is_player_pawn_checks_ancestry_before_residency_and_preflights_run_behaviors_call() {
    use ow_object::heap::Origin;

    let mut x = ShotFx::new(ParityMode::Off);
    // 1. Slotless WillowPlayerPawn returns Ok(true) without requiring residency; slotless non-Pawn returns
    //    VmError::Script (not NotRead); slotless non-player Pawn still requires residency to read Controller.
    let wp_cls = x.vm.find_class("WillowGame.WillowPlayerPawn").unwrap();
    let actor_cls = x.vm.find_class("Engine.ToyPlainActor").unwrap();
    let ai_cls = x.vm.find_class("WillowGame.WillowAIPawn").unwrap();

    let slotless_player = x
        .vm
        .space
        .alloc_stand_in(wp_cls, "SlotlessPlayer", Origin::Default { class: wp_cls })
        .unwrap();
    assert!(is_player_pawn(&x.vm, Some(slotless_player)).unwrap());

    let slotless_actor = x
        .vm
        .space
        .alloc_stand_in(actor_cls, "SlotlessActor", Origin::Default { class: actor_cls })
        .unwrap();
    let err_non_pawn = is_player_pawn(&x.vm, Some(slotless_actor)).unwrap_err();
    assert!(
        matches!(err_non_pawn, VmError::Script { .. }),
        "slotless non-Pawn must fail with Script (not NotRead), got {err_non_pawn:?}"
    );

    let slotless_ai = x
        .vm
        .space
        .alloc_stand_in(ai_cls, "SlotlessAI", Origin::Default { class: ai_cls })
        .unwrap();
    let err_ai = is_player_pawn(&x.vm, Some(slotless_ai)).unwrap_err();
    assert!(
        matches!(err_ai, VmError::NotYet(ref n) if n.missing == Missing::NotRead),
        "slotless AI pawn must refuse NotRead before reading Controller, got {err_ai:?}"
    );

    // 2. Active-stack cycle guard in `check_struct_defined` refuses cyclic visits without stack overflow.
    let ok_sid = x
        .vm
        .space
        .classes
        .define_struct("Toy.CycleGuardTarget", None, vec![])
        .unwrap();
    let err_cyc = check_struct_defined(&x.vm.space.classes, ok_sid, &mut vec![ok_sid]).unwrap_err();
    assert!(err_cyc.contains("cyclic"), "expected cyclic struct error, got {err_cyc}");

    // 3. `preflight_impact_behaviors` runs `Vm::check_call` on `Engine.BehaviorBase.RunBehaviors` for every batch
    //    BEFORE `TakeDamage` runs: a non-`BehaviorBase` object in `OnAnyImpact` (whose slot is `Array<Object>` while
    //    `RunBehaviors` expects `Array<BehaviorBase>`) fails `check_call` with 0 writes and 0 TakeDamage.
    let mode = x.firing_mode_obj(0, None);
    let player = x.make("WillowGame.WillowPlayerPawn");
    let plain_actor = x.make("Engine.ToyPlainActor");
    x.set(mode, "OnAnyImpact", Value::array(vec![Value::Object(Some(plain_actor))]));
    let w = x.weapon(1, 50.0, 50.0, &[], 1, 10);
    let planned_shot = plan_shot(&mut x.vm, w, Some(mode), Some(player)).unwrap().unwrap().shot;
    let impact = ImpactRecord::new(Some(plain_actor), None, None);

    let before = x.counters();
    let mut td_ran = false;
    let err = process_instant_hit_bullet(
        &mut x.vm,
        w,
        Some(mode),
        Some(&planned_shot),
        &impact,
        Some(w),
        Some(player),
        Some(plain_actor),
        None,
        |_, _| {
            td_ran = true;
            Ok(())
        },
    )
    .unwrap_err();
    assert!(matches!(err, VmError::Heap(_) | VmError::Script { .. }), "expected RunBehaviors check_call refusal, got {err:?}");
    assert!(!td_ran, "RunBehaviors check_call must refuse BEFORE TakeDamage runs");
    assert_eq!(x.counters(), before, "zero writes before RunBehaviors check_call refusal");
}

#[test]
fn off_skipped_shot_and_pool_properties_refuse_write_free_with_not_read() {
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::Export;
    use ow_package::testkit::reflect::Declarations;

    let dir = std::env::temp_dir().join(format!("ow-combat-shot-pool-skipped-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let pkg = {
        let mut d = Declarations::new(&["Object", "Int", "Float", "Bool", "Byte", "Array"]);
        let object = d.cls("Object", 0);
        let weapon = d.cls("WillowWeapon", object);
        d.prop("Int", weapon, "ProjectilesPerShot", 0);
        d.prop("Float", weapon, "InstantHitDamage", 0);
        d.prop("Float", weapon, "InstantHitDamageBaseValue", 0);
        d.array_of(weapon, "InstantHitDamageModifierStack", "Object", object);
        d.array_of(weapon, "InstantHitDamageTypeDefinitions", "Object", object);
        let mode = d.cls("FiringModeDefinition", object);
        d.prop("Object", mode, "DamageTypeDefinition", object);
        let pawn = d.cls("WillowAIPawn", object);
        d.prop("Byte", pawn, "Role", 0);
        d.prop("Object", pawn, "PerchProjectile", object);
        d.prop("Bool", pawn, "bPerchAttached", 0);

        // Weapon CDO with skipped-decode InstantHitDamage (BoolProperty vs FloatProperty) + inherited child + clean override.
        let mut bad_w = 0i32.to_le_bytes().to_vec();
        bad_w.extend_from_slice(&d.p.bool_tag("InstantHitDamage", true));
        bad_w.extend_from_slice(&d.none);
        let bad_w_id = d.p.add_export(weapon, "Default__WillowWeapon", bad_w);

        let mut inh_w = 0i32.to_le_bytes().to_vec();
        inh_w.extend_from_slice(&d.none);
        let mut inh_w_exp = Export::new(weapon, "Weapon_Inherited", inh_w);
        inh_w_exp.archetype = bad_w_id;
        d.p.add_export_with(inh_w_exp);

        let mut clean_w = 0i32.to_le_bytes().to_vec();
        clean_w.extend_from_slice(&d.p.tag("InstantHitDamage", "FloatProperty", &25.0f32.to_le_bytes()));
        clean_w.extend_from_slice(&d.none);
        let mut clean_w_exp = Export::new(weapon, "Weapon_Clean", clean_w);
        clean_w_exp.archetype = bad_w_id;
        d.p.add_export_with(clean_w_exp);

        // WillowAIPawn CDO with skipped-decode Role (IntProperty vs ByteProperty) + inherited child.
        let mut bad_p = 0i32.to_le_bytes().to_vec();
        bad_p.extend_from_slice(&d.p.tag("Role", "IntProperty", &3i32.to_le_bytes()));
        bad_p.extend_from_slice(&d.none);
        let bad_p_id = d.p.add_export(pawn, "Default__WillowAIPawn", bad_p);

        let mut inh_p = 0i32.to_le_bytes().to_vec();
        inh_p.extend_from_slice(&d.none);
        let mut inh_p_exp = Export::new(pawn, "Pawn_Inherited", inh_p);
        inh_p_exp.archetype = bad_p_id;
        d.p.add_export_with(inh_p_exp);

        d.p.build()
    };
    let defs = DefStore::from_synthetic(
        &dir,
        &[("WillowGame.upk", pkg.as_slice())],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let w_cdo = vm
        .defs
        .find(&mut vm.space, &ow_core::ObjectPath::parse("WillowGame.Default__WillowWeapon").unwrap())
        .unwrap()
        .unwrap();
    let w_inh = vm
        .defs
        .find(&mut vm.space, &ow_core::ObjectPath::parse("WillowGame.Weapon_Inherited").unwrap())
        .unwrap()
        .unwrap();
    let w_clean = vm
        .defs
        .find(&mut vm.space, &ow_core::ObjectPath::parse("WillowGame.Weapon_Clean").unwrap())
        .unwrap()
        .unwrap();
    let p_inh = vm
        .defs
        .find(&mut vm.space, &ow_core::ObjectPath::parse("WillowGame.Pawn_Inherited").unwrap())
        .unwrap()
        .unwrap();

    let err_cdo = pellet_damage(&vm, w_cdo, 0, 1, None).unwrap_err();
    assert!(matches!(&err_cdo, VmError::NotYet(n) if n.missing == Missing::NotRead), "{err_cdo:?}");
    let err_inh = pellet_damage(&vm, w_inh, 0, 1, None).unwrap_err();
    assert!(matches!(&err_inh, VmError::NotYet(n) if n.missing == Missing::NotRead), "{err_inh:?}");
    assert_eq!(pellet_damage(&vm, w_clean, 0, 1, None).unwrap(), 25.0);

    let err_perch = crate::hit::pools::drop_combat_perch(&mut vm, p_inh).unwrap_err();
    assert!(matches!(&err_perch, VmError::NotYet(n) if n.missing == Missing::NotRead), "{err_perch:?}");

    drop(vm);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Sol r1 finding 1: `fire_instant_shot` runs the pellet loop, draws spread when `Spread > 0`, returns 0 pellets on
/// `mode == None`, and for `HitScan` (`fire_type == 3`) traces BEFORE reading `InstantHitDamage` (so a missed pellet
/// never reads `InstantHitDamage`, and a hit pellet reads full `InstantHitDamage` after trace).
#[test]
fn sol_r1_finding1_fire_instant_shot_pellet_loop_spread_and_hitscan_trace_before_damage() {
    let mut x = ShotFx::new(ParityMode::Off);
    let player = x.make("WillowGame.WillowPlayerPawn");
    let target = x.make("Engine.ToyPlainActor");
    let bullet_mode = x.firing_mode_obj(0, None);
    let hitscan_mode = x.firing_mode_obj(3, None);

    // Add optional `Spread` scalar float on ToyWeapon to verify spread RNG draws.
    let w_cls = x.vm.find_class("WillowGame.WillowWeapon").unwrap();
    let _ = x.vm.space.classes.define(
        "WillowGame.ToySpreadWeapon",
        Some(w_cls),
        vec![ow_object::layout::PropertyDecl::new(
            x.vm.space.names.intern("Spread"),
            ow_object::layout::PropKind::Float,
        )],
    );
    let sw_cls = x.vm.space.classes.by_path("WillowGame.ToySpreadWeapon").unwrap();
    let sw = x.vm.space.alloc(sw_cls, "ToySpreadW", None, Origin::Runtime).unwrap();
    let dmg_cls = x.vm.find_class("WillowGame.WillowDmgSource_Bullet").unwrap();
    x.set(sw, "ProjectilesPerShot", Value::Int(3));
    x.set(sw, "InstantHitDamage", Value::Float(100.0));
    x.set(sw, "InstantHitDamageBaseValue", Value::Float(100.0));
    x.set(sw, "InstantHitDamageTypes", Value::array(vec![Value::Class(Some(dmg_cls))]));
    x.set(sw, "Spread", Value::Float(0.05));

    // 1. Multi-pellet Bullet with Spread > 0: 3 pellets -> 6 spread RNG draws, 3 hits.
    let rng_before = x.vm.rng.draws();
    let mut seen_pellets = Vec::new();
    let fired = fire_instant_shot(
        &mut x.vm,
        sw,
        Some(bullet_mode),
        Some(player),
        Some(sw),
        Some(player),
        None,
        |_vm, _| Ok(Some(ImpactRecord::new(Some(target), None, None))),
        |_vm, idx, s| {
            seen_pellets.push((idx, s.damage));
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(fired.pellets_fired, 3);
    assert_eq!(fired.spread_draws, 6);
    assert_eq!(x.vm.rng.draws() - rng_before, 6);
    assert_eq!(seen_pellets, vec![(0, 100.0), (1, 100.0), (2, 100.0)]);

    // 2. Absent firing mode -> 0 pellets, 0 spread draws, 0 hits.
    let rng_before2 = x.vm.rng.draws();
    let fired_none = fire_instant_shot(
        &mut x.vm,
        sw,
        None,
        Some(player),
        Some(sw),
        Some(player),
        None,
        |_vm, _| panic!("trace must not run when mode is None"),
        |_vm, _, _| panic!("take_damage must not run when mode is None"),
    )
    .unwrap();
    assert_eq!(fired_none.pellets_fired, 0);
    assert_eq!(fired_none.spread_draws, 0);
    assert_eq!(x.vm.rng.draws(), rng_before2);

    // 3. HitScan trace-before-damage ordering: pellet 0 misses (even with InstantHitDamage = NaN -> no error!),
    //    pellet 1 traces FIRST and sets InstantHitDamage = 77.0 inside trace -> pellet 1 deals 77.0!
    let w_hs = x.weapon(2, 10.0, f32::NAN, &[], 1, 10);
    let order: RefCell<Vec<String>> = RefCell::new(Vec::new());
    let fired_hs = fire_instant_shot(
        &mut x.vm,
        w_hs,
        Some(hitscan_mode),
        Some(player),
        Some(w_hs),
        Some(player),
        None,
        |vm, idx| {
            order.borrow_mut().push(format!("trace:{idx}"));
            if idx == 0 {
                Ok(None) // miss: InstantHitDamage (NaN!) is NEVER read!
            } else {
                // Mutate InstantHitDamage during trace to prove damage is read AFTER trace!
                let cls = vm.space.heap.get(w_hs).unwrap().class;
                let p = vm.space.prop(cls, "InstantHitDamage").unwrap();
                vm.space.write(w_hs, PropAddr::scalar(p), Value::Float(77.0)).unwrap();
                Ok(Some(ImpactRecord::new(Some(target), None, None)))
            }
        },
        |_vm, idx, s| {
            order.borrow_mut().push(format!("damage:{idx}:{}", s.damage));
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(fired_hs.pellets_fired, 2);
    assert_eq!(fired_hs.outcomes.len(), 1);
    assert_eq!(*order.borrow(), vec!["trace:0", "trace:1", "damage:1:77"]);
}

/// Sol r2 finding 1: ALL pellet traces complete BEFORE the first damage / impact call runs, for both `HitScan`
/// (`fire_type == 3`) and `Bullet` (`fire_type == 0`), so damage or impact behaviors from pellet 0 cannot change what
/// pellet 1's trace observes.
#[test]
fn sol_r2_finding1_all_pellet_traces_complete_before_first_damage_call() {
    let mut x = ShotFx::new(ParityMode::Off);
    let player = x.make("WillowGame.WillowPlayerPawn");
    let target = x.make("Engine.ToyPlainActor");
    let hitscan_mode = x.firing_mode_obj(3, None);
    let bullet_mode = x.firing_mode_obj(0, None);

    // 1. Two-hit HitScan: BOTH trace:0 and trace:1 execute before damage:0 or damage:1, and trace:1 does NOT see
    //    mutations written by damage:0.
    let w_hs = x.weapon(2, 10.0, 77.0, &[], 1, 10);
    let order_hs: RefCell<Vec<String>> = RefCell::new(Vec::new());
    let damaged_yet = Cell::new(false);
    let fired_hs = fire_instant_shot(
        &mut x.vm,
        w_hs,
        Some(hitscan_mode),
        Some(player),
        Some(w_hs),
        Some(player),
        None,
        |_vm, idx| {
            assert!(!damaged_yet.get(), "trace:{idx} must run BEFORE any damage call");
            order_hs.borrow_mut().push(format!("trace:{idx}"));
            Ok(Some(ImpactRecord::new(Some(target), None, None)))
        },
        |_vm, idx, s| {
            damaged_yet.set(true);
            order_hs.borrow_mut().push(format!("damage:{idx}:{}", s.damage));
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(fired_hs.pellets_fired, 2);
    assert_eq!(fired_hs.outcomes.len(), 2);
    assert_eq!(*order_hs.borrow(), vec!["trace:0", "trace:1", "damage:0:77", "damage:1:77"]);

    // 2. Two-hit Bullet: BOTH traces also complete before damage:0 and damage:1.
    let w_b = x.weapon(2, 100.0, 100.0, &[], 1, 10);
    let order_b: RefCell<Vec<String>> = RefCell::new(Vec::new());
    let fired_b = fire_instant_shot(
        &mut x.vm,
        w_b,
        Some(bullet_mode),
        Some(player),
        Some(w_b),
        Some(player),
        None,
        |_vm, idx| {
            order_b.borrow_mut().push(format!("trace:{idx}"));
            Ok(Some(ImpactRecord::new(Some(target), None, None)))
        },
        |_vm, idx, s| {
            order_b.borrow_mut().push(format!("damage:{idx}:{}", s.damage));
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(fired_b.pellets_fired, 2);
    assert_eq!(fired_b.outcomes.len(), 2);
    assert_eq!(*order_b.borrow(), vec!["trace:0", "trace:1", "damage:0:100", "damage:1:100"]);
}

/// Sol r3 finding 1: oversized `ProjectilesPerShot` (e.g. `MAX_PELLETS_PER_SHOT + 1` or `i32::MAX`) is refused with a
/// typed error BEFORE allocating the trace vector, drawing spread RNG, or running any trace/damage callbacks.
#[test]
fn sol_r3_finding1_oversized_pellet_count_refused_before_alloc_or_trace() {
    let mut x = ShotFx::new(ParityMode::Off);
    let player = x.make("WillowGame.WillowPlayerPawn");
    let bullet_mode = x.firing_mode_obj(0, None);

    for bad_pellets in [MAX_PELLETS_PER_SHOT + 1, i32::MAX] {
        let w = x.weapon(bad_pellets, 100.0, 100.0, &[], 1, 10);
        let before = x.counters();
        let err = fire_instant_shot(
            &mut x.vm,
            w,
            Some(bullet_mode),
            Some(player),
            Some(w),
            Some(player),
            None,
            |_vm, _| panic!("trace_pellet must not run when ProjectilesPerShot exceeds budget"),
            |_vm, _, _| panic!("take_damage must not run when ProjectilesPerShot exceeds budget"),
        )
        .unwrap_err();
        match err {
            VmError::Script { function, message } => {
                assert_eq!(function, "WillowWeapon.InstantFire");
                assert!(message.contains("exceeds host pellet budget"), "{message}");
            }
            other => panic!("expected typed Script budget error for {bad_pellets} pellets, got {other:?}"),
        }
        assert_eq!(x.counters(), before, "budget refusal must write, load, and draw nothing");
    }
}

/// Sol r1 finding 2: mid-flight removal of an amp modifier (or mutation of `InstantHitDamage`) does NOT alter the
/// damage of already-fired pellets!
#[test]
fn sol_r1_finding2_mid_flight_amp_removal_preserves_fired_pellet_damage() {
    let mut x = ShotFx::new(ParityMode::Off);
    let player = x.make("WillowGame.WillowPlayerPawn");
    let target = x.make("Engine.ToyPlainActor");
    let bullet_mode = x.firing_mode_obj(0, None);
    // Player 4-pellet shotgun: base 100, PostAdd +200 amp -> 100 + 200/4 = 150 per pellet.
    let amp = x.modifier(2, 200.0);
    let w = x.weapon(4, 100.0, 300.0, &[amp], 1, 10);

    // 1. Direct `plan_shot` -> remove amp mid-flight -> `process_instant_hit_bullet` still applies 150.0!
    let fired_batch = plan_shot(&mut x.vm, w, Some(bullet_mode), Some(player)).unwrap().unwrap();
    assert!((fired_batch.shot.damage - 150.0).abs() < 1e-6);

    x.set(w, "InstantHitDamageModifierStack", Value::array(Vec::new()));
    x.set(w, "InstantHitDamage", Value::Float(100.0));
    let mut applied_direct = 0.0;
    process_instant_hit_bullet(
        &mut x.vm,
        w,
        Some(bullet_mode),
        Some(&fired_batch.shot),
        &ImpactRecord::new(Some(target), None, None),
        Some(w),
        Some(player),
        Some(target),
        None,
        |_vm, s| {
            applied_direct = s.damage;
            Ok(())
        },
    )
    .unwrap();
    assert!(
        (applied_direct - 150.0).abs() < 1e-6,
        "mid-flight amp removal must NOT alter fired pellet damage, got {applied_direct}"
    );

    // 2. Across pellets in `fire_instant_shot`: removing amp during pellet 0's TakeDamage preserves 150.0 on pellets 1..3!
    let amp2 = x.modifier(2, 200.0);
    let w2 = x.weapon(4, 100.0, 300.0, &[amp2], 1, 10);
    let mut pellet_damages = Vec::new();
    fire_instant_shot(
        &mut x.vm,
        w2,
        Some(bullet_mode),
        Some(player),
        Some(w2),
        Some(player),
        None,
        |_vm, _| Ok(Some(ImpactRecord::new(Some(target), None, None))),
        |vm, idx, s| {
            pellet_damages.push(s.damage);
            if idx == 0 {
                let cls = vm.space.heap.get(w2).unwrap().class;
                let p_stack = vm.space.prop(cls, "InstantHitDamageModifierStack").unwrap();
                let p_dmg = vm.space.prop(cls, "InstantHitDamage").unwrap();
                vm.space.write(w2, PropAddr::scalar(p_stack), Value::array(Vec::new())).unwrap();
                vm.space.write(w2, PropAddr::scalar(p_dmg), Value::Float(100.0)).unwrap();
            }
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(pellet_damages, vec![150.0, 150.0, 150.0, 150.0]);
}

/// Sol r1 finding 3:
/// (a) Explosion-override check refuses write-free BEFORE an `IDamageSurface` callback runs;
/// (b) Missing `BehaviorKernel` refuses write-free BEFORE `IDamageSurface` and BEFORE `TakeDamage`;
/// (c) `TakeDamage` shrinking `mode.ImpactResponses` does NOT break prepared behavior dispatch;
/// (d) `GetDamageSurfaceTypeFromHit` mutating `mode.ImpactResponses` is observed cleanly on live re-read.
#[test]
fn sol_r1_finding3_impact_preflight_explosion_override_missing_kernel_and_stale_index() {
    use std::cell::Cell;

    let mut x = ShotFx::new_with_surface(ParityMode::Off, false);
    let player = x.make("WillowGame.WillowPlayerPawn");
    let surf_actor = x.make("WillowGame.ToySurfaceActor");
    let plain_actor = x.make("Engine.ToyPlainActor");
    let explode_beh = x.make("WillowGame.Behavior_Explode");
    let resp_beh = x.make("Engine.ToyImpactBehavior");
    let explosion_ov = x.make("WillowGame.ExplosionDefinition");
    let mode = x.firing_mode_obj(0, None);
    let w = x.weapon(1, 50.0, 50.0, &[], 1, 10);
    let planned = plan_shot(&mut x.vm, w, Some(mode), Some(player)).unwrap().unwrap().shot;

    let surface_calls = Rc::new(Cell::new(0u32));
    let surface_mutates_responses = Rc::new(Cell::new(false));
    let beh_calls = Rc::new(Cell::new(0u32));
    {
        let sc = surface_calls.clone();
        let mut_r = surface_mutates_responses.clone();
        let m_ref = mode;
        let rb = resp_beh;
        let r_sid = x.vm.space.classes.struct_by_path("WillowGame.FiringModeDefinition.BulletImpactEventData").unwrap();
        let r_layout = x.vm.space.classes.struct_layout(r_sid).unwrap().clone();
        let f_surf = r_layout.field(x.vm.space.names.find("DamageSurfaceType").unwrap()).unwrap().0 as usize;
        let f_dis = r_layout.field(x.vm.space.names.find("bDisableRegularBulletDamage").unwrap()).unwrap().0 as usize;
        let f_beh = r_layout.field(x.vm.space.names.find("Behaviors").unwrap()).unwrap().0 as usize;
        let zero_r = r_layout.zero().clone();
        let surf_fn = x
            .vm
            .find_function("WillowGame.ToySurfaceActor.GetDamageSurfaceTypeFromHit")
            .unwrap();
        x.vm.register_native_for(
            surf_fn,
            Rc::new(move |c: &mut ow_vm::api::NativeCall<'_>| {
                sc.set(sc.get() + 1);
                let _ = ow_core::rand::frand_f32(c.vm.rng.crt(ow_core::rand::CrtStream::FiringSpread));
                if mut_r.get() {
                    let mut row = zero_r.clone();
                    if let Some(sv) = row.struct_mut() {
                        sv.fields[f_surf] = Value::Byte(4);
                        sv.fields[f_dis] = Value::Bool(true);
                        sv.fields[f_beh] = Value::array(vec![Value::Object(Some(rb))]);
                    }
                    let cls = c.vm.space.heap.get(m_ref)?.class;
                    let p = c.vm.space.prop(cls, "ImpactResponses").unwrap();
                    c.vm.space.write(m_ref, PropAddr::scalar(p), Value::array(vec![row]))?;
                }
                Ok(Value::Byte(4))
            }),
        )
        .unwrap();
    }
    for path in ["Engine.ToyImpactBehavior.ApplyBehavior", "WillowGame.Behavior_Explode.ApplyBehavior"] {
        let bc = beh_calls.clone();
        let f = x.vm.find_function(path).unwrap();
        x.vm.register_native_for(
            f,
            Rc::new(move |_c: &mut ow_vm::api::NativeCall<'_>| {
                bc.set(bc.get() + 1);
                Ok(Value::None)
            }),
        )
        .unwrap();
    }

    let hi = x.hit_info_val(4);
    let imp_val = x.impact_val(Some(surf_actor), hi.clone());
    let impact_surf = ImpactRecord::new(Some(surf_actor), Some(hi), Some(imp_val));

    // (a) ExplosionOverrideDefinition != None with Behavior_Explode in ImpactResponses[0]: refuses write-free BEFORE
    //     GetDamageSurfaceTypeFromHit runs (0 surface calls, 0 writes, 0 RNG draws)!
    let r4_exp = x.impact_response_val(4, false, vec![explode_beh]);
    x.set(mode, "ImpactResponses", Value::array(vec![r4_exp]));
    x.set(mode, "ExplosionOverrideDefinition", Value::Object(Some(explosion_ov)));
    let before = x.counters();
    let err_ov = process_instant_hit_bullet(
        &mut x.vm,
        w,
        Some(mode),
        Some(&planned),
        &impact_surf,
        Some(w),
        Some(player),
        Some(surf_actor),
        None,
        |_, _| panic!("TakeDamage must not run"),
    )
    .unwrap_err();
    assert!(matches!(err_ov, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{err_ov:?}");
    assert_eq!(surface_calls.get(), 0, "surface callback must NOT run before explosion-override check");
    assert_eq!(x.counters(), before, "zero writes/loads/RNG draws on explosion-override refusal");
    x.set(mode, "ExplosionOverrideDefinition", Value::Object(None));

    // (c) TakeDamage shrinks mode.ImpactResponses to []: prepared batches still run cleanly without stale-index error!
    let r0_ok = x.impact_response_val(0, false, vec![resp_beh]);
    x.set(mode, "ImpactResponses", Value::array(vec![r0_ok]));
    beh_calls.set(0);
    let out_shrink = process_instant_hit_bullet(
        &mut x.vm,
        w,
        Some(mode),
        Some(&planned),
        &ImpactRecord::new(Some(plain_actor), None, None),
        Some(w),
        Some(player),
        Some(plain_actor),
        None,
        |vm, _s| {
            // Mutate/clear mode.ImpactResponses during TakeDamage!
            let cls = vm.space.heap.get(mode).unwrap().class;
            let p = vm.space.prop(cls, "ImpactResponses").unwrap();
            vm.space.write(mode, PropAddr::scalar(p), Value::array(Vec::new())).unwrap();
            Ok(())
        },
    )
    .unwrap();
    assert!(out_shrink.regular_damage_applied);
    assert_eq!(out_shrink.behavior_batches_run, 1);
    assert_eq!(beh_calls.get(), 1, "prepared impact behavior batch must dispatch even if TakeDamage shrank ImpactResponses");

    // (d) Surface callback mutates mode.ImpactResponses from [] to [surface 4, disable_regular=true, resp_beh]:
    //     re-reading live ImpactResponses skips TakeDamage and runs resp_beh!
    x.set(mode, "ImpactResponses", Value::array(Vec::new()));
    surface_mutates_responses.set(true);
    beh_calls.set(0);
    let mut td_ran_d = false;
    let out_mut = process_instant_hit_bullet(
        &mut x.vm,
        w,
        Some(mode),
        Some(&planned),
        &impact_surf,
        Some(w),
        Some(player),
        Some(surf_actor),
        None,
        |_, _| {
            td_ran_d = true;
            Ok(())
        },
    )
    .unwrap();
    assert!(!td_ran_d, "live mutated ImpactResponses disabling regular damage must skip TakeDamage");
    assert_eq!(out_mut.response_index, Some(0));
    assert_eq!(out_mut.behavior_batches_run, 1);
    assert_eq!(beh_calls.get(), 1);

    // (b) Missing BehaviorKernel service: refuses write-free BEFORE surface callback and BEFORE TakeDamage!
    let dir2 = std::env::temp_dir().join(format!("ow-combat-shot-nokernel-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir2);
    let defs2 = DefStore::from_synthetic(
        &dir2,
        &[("Core.upk", &core_pkg()), ("Engine.upk", &engine_pkg()), ("WillowGame.upk", &willow_pkg())],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut vm2 = Vm::new(ObjectSpace::new(), defs2, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    // Bind RunBehaviors directly WITHOUT installing ow_behavior::kernel::natives::Pack (no BehaviorKernel service!).
    for path in [
        "Core.AttributeModifier",
        "Engine.BehaviorBase",
        "Engine.ToyImpactBehavior",
        "Engine.ToyPlainActor",
        "WillowGame.WillowWeapon",
        "WillowGame.FiringModeDefinition",
        "WillowGame.WillowDmgSource_Bullet",
        "WillowGame.WillowPlayerPawn",
    ] {
        vm2.find_class(path).unwrap();
    }
    vm2.find_function("Engine.BehaviorBase.RunBehaviors").unwrap();
    vm2.find_function("Engine.ToyImpactBehavior.ApplyBehavior").unwrap();
    bind_fn(&mut vm2, "Engine.BehaviorBase.RunBehaviors", |_| Ok(Value::None)).unwrap();
    bind_fn(&mut vm2, "Engine.ToyImpactBehavior.ApplyBehavior", |_| Ok(Value::None)).unwrap();
    let m2_cls = vm2.find_class("WillowGame.FiringModeDefinition").unwrap();
    let m2 = ow_vm::interp::instantiate_from_defaults(&mut vm2, m2_cls).unwrap();
    let b2_cls = vm2.find_class("Engine.ToyImpactBehavior").unwrap();
    let b2 = ow_vm::interp::instantiate_from_defaults(&mut vm2, b2_cls).unwrap();
    let p_any = vm2.space.prop(m2_cls, "OnAnyImpact").unwrap();
    vm2.space.write(m2, PropAddr::scalar(p_any), Value::array(vec![Value::Object(Some(b2))])).unwrap();
    let a2_cls = vm2.find_class("Engine.ToyPlainActor").unwrap();
    let a2 = ow_vm::interp::instantiate_from_defaults(&mut vm2, a2_cls).unwrap();
    let w2_cls = vm2.find_class("WillowGame.WillowWeapon").unwrap();
    let w2 = ow_vm::interp::instantiate_from_defaults(&mut vm2, w2_cls).unwrap();
    let d2_cls = vm2.find_class("WillowGame.WillowDmgSource_Bullet").unwrap();
    let s2 = Shot {
        damage: 10.0,
        source: d2_cls,
        damage_type: None,
        parts: ShotParts::new(None, Some(w2)),
        fire_type: 0,
    };
    let w_before = vm2.space.heap.committed_writes();
    let mut td_ran_nk = false;
    let err_nk = process_instant_hit_bullet(
        &mut vm2,
        w2,
        Some(m2),
        Some(&s2),
        &ImpactRecord::new(Some(a2), None, None),
        Some(w2),
        None,
        Some(a2),
        None,
        |_, _| {
            td_ran_nk = true;
            Ok(())
        },
    )
    .unwrap_err();
    assert!(
        matches!(err_nk, VmError::NotYet(ref n) if matches!(n.missing, Missing::LayerAbsent(_))),
        "missing BehaviorKernel must refuse write-free with LayerAbsent, got {err_nk:?}"
    );
    assert!(!td_ran_nk, "missing BehaviorKernel must refuse BEFORE TakeDamage");
    assert_eq!(vm2.space.heap.committed_writes(), w_before);
    drop(vm2);
    let _ = std::fs::remove_dir_all(&dir2);
}

/// Sol r1 finding 6: untaken branches must NOT refuse valid shots:
/// (a) Valid `FiringModeDef.DamageTypeDefinition` succeeds even when `weapon.InstantHitDamageTypeDefinitions` was
///     decode-skipped;
/// (b) `InvManager.bInfiniteAmmo == true` succeeds with 0 writes even when `weapon.ShotCost` was decode-skipped.
#[test]
fn sol_r1_finding6_untaken_branches_skip_fallback_array_and_shot_cost() {
    let dir = std::env::temp_dir().join(format!("ow-combat-shot-untaken-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let wg = {
        let mut t = ScriptToy::with_imports(&[
            "Class",
            "ObjectProperty",
            "BoolProperty",
            "IntProperty",
            "ArrayProperty",
        ]);
        let obj = t.class("Object", 0);
        let dt_c = t.class("DamageTypeDefinition", obj);
        let fm_c = t.class("FiringModeDefinition", obj);
        t.prop("Object", fm_c, "DamageTypeDefinition", 0, dt_c);
        let inv_c = t.class("InventoryManager", obj);
        t.prop("Bool", inv_c, "bInfiniteAmmo", 0, 0);
        let w_c = t.class("WillowWeapon", obj);
        toy_array_of(&mut t, w_c, "InstantHitDamageTypeDefinitions", "Object", dt_c);
        t.prop("Int", w_c, "ShotCost", 0, 0);
        t.prop("Object", w_c, "InvManager", 0, inv_c);

        // Export a weapon with BOTH `InstantHitDamageTypeDefinitions` and `ShotCost` decode-skipped!
        let mut bad_w = ints(&[0]);
        bad_w.extend_from_slice(&t.p.str_tag("InstantHitDamageTypeDefinitions", "corrupt"));
        bad_w.extend_from_slice(&t.p.str_tag("ShotCost", "corrupt"));
        bad_w.extend_from_slice(&t.none);
        t.p.add_export(w_c, "Weapon_SkippedUntaken", bad_w);
        t.build()
    };
    let defs = DefStore::from_synthetic(&dir, &[("WillowGame.upk", &wg)], IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let dt_c = vm.find_class("WillowGame.DamageTypeDefinition").unwrap();
    let fm_c = vm.find_class("WillowGame.FiringModeDefinition").unwrap();
    let inv_c = vm.find_class("WillowGame.InventoryManager").unwrap();
    let w_c = vm.find_class("WillowGame.WillowWeapon").unwrap();
    let dt = ow_vm::interp::instantiate_from_defaults(&mut vm, dt_c).unwrap();
    let fm = ow_vm::interp::instantiate_from_defaults(&mut vm, fm_c).unwrap();
    let inv = ow_vm::interp::instantiate_from_defaults(&mut vm, inv_c).unwrap();
    let w = vm
        .defs
        .find(&mut vm.space, &ow_core::ObjectPath::parse("WillowGame.Weapon_SkippedUntaken").unwrap())
        .unwrap()
        .unwrap();

    let p_dt = vm.space.prop(fm_c, "DamageTypeDefinition").unwrap();
    vm.space.write(fm, PropAddr::scalar(p_dt), Value::Object(Some(dt))).unwrap();
    let p_inf = vm.space.prop(inv_c, "bInfiniteAmmo").unwrap();
    vm.space.write(inv, PropAddr::scalar(p_inf), Value::Bool(true)).unwrap();
    let p_inv = vm.space.prop(w_c, "InvManager").unwrap();
    vm.space.write(w, PropAddr::scalar(p_inv), Value::Object(Some(inv))).unwrap();

    // (a) Taken firing-mode override returns `Some(dt)` without failing on skipped InstantHitDamageTypeDefinitions!
    assert_eq!(damage_type_for_firing_mode(&vm, w, Some(fm)).unwrap(), Some(dt));
    // Fallback branch (mode == None) DOES still refuse skipped InstantHitDamageTypeDefinitions!
    let err_fb = damage_type_for_firing_mode(&vm, w, None).unwrap_err();
    assert!(matches!(err_fb, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{err_fb:?}");

    // (b) Infinite ammo returns Ok(0) without failing on skipped ShotCost!
    let before_writes = vm.space.heap.committed_writes();
    assert_eq!(consume_shot_ammo(&mut vm, w).unwrap(), 0);
    assert_eq!(vm.space.heap.committed_writes(), before_writes);
    // Finite ammo DOES still refuse skipped ShotCost!
    vm.space.write(inv, PropAddr::scalar(p_inf), Value::Bool(false)).unwrap();
    let err_cost = consume_shot_ammo(&mut vm, w).unwrap_err();
    assert!(matches!(err_cost, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{err_cost:?}");

    drop(vm);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Sol r1 finding 7: residency diagnostics in `hit/shot.rs` never panic on a foreign/out-of-range `NameId`.
#[test]
fn sol_r1_finding7_shot_residency_diagnostic_handles_foreign_name_id() {
    let mut x = ShotFx::new(ParityMode::Off);
    let w_cls = x.vm.find_class("WillowGame.WillowWeapon").unwrap();
    let stand_in = x
        .vm
        .space
        .alloc_stand_in(w_cls, "StandInW", ow_object::heap::Origin::Resource { package: 0, index: -1 })
        .unwrap();
    let mut foreign = ow_object::names::NameTable::new();
    let mut foreign_id = ow_object::ids::NameId::NONE;
    for i in 0..=x.vm.space.names.len() + 4 {
        foreign_id = foreign.intern(&format!("ForeignShotX{i}X"));
    }
    assert!(x.vm.space.names.get(foreign_id).is_none());
    x.vm.space.heap.get_mut(stand_in).unwrap().name = foreign_id;
    let err = check_resident(&x.vm, stand_in, "test_foreign_name").unwrap_err();
    assert!(
        matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("unknown")),
        "expected safe NotRead diagnostic without panic, got {err:?}"
    );
}
