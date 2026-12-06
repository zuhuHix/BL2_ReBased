//! Synthetic fixture tests for `reset_ai` (`docs/verification/NATIVE_RESET_AI_AND_SHIELD_DEPLETED.md` §5,
//! `WillowGameInfo.ResetAI` items 1–7 and `StatusEffectsComponent.ClearDenStats` items 1–7).
//! Invented classes and values only (AGENTS.md rule 9).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::registry::AttributeSystem;
use ow_core::{Missing, ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, FuncId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_package::testkit::reflect::{CLASS_INTERFACE, DEFAULT_CLASS_FLAGS, Declarations, PropSpec};
use ow_package::testkit::script::{FunctionSpec, Param, ScriptToy};
use ow_vm::api::{FunctionDecl, Vm};
use ow_vm::error::VmError;
use ow_world::actors::Actors;
use ow_world::pools::{POOL_SLOTS, PoolRef, ref_value};

use super::*;
use crate::hit::access::{get, set};

static NEXT: AtomicU32 = AtomicU32::new(0);
const NATIVE: u32 = 0x400 | 0x20000;

fn temp_dir(tag: &str) -> PathBuf {
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "ow_reset_ai_{tag}_{}_{n}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Builds minimal synthetic packages for UE3 interface-table lookup (`WillowGame.IHealable`)
/// and event dispatch (`PopulationAspect.DenStatRemoved`), sharing `Core.Object` as the common root.
fn build_synthetic_packages() -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    // 1. `Core.upk`: common root `Core.Object`.
    let core_bytes = {
        let mut d = Declarations::new(&[]);
        d.real_class("Object", 0, 0, DEFAULT_CLASS_FLAGS, &[], None);
        d.build()
    };

    // 2. `WillowGame.upk`: synthetic package class exports with `IHealable` interface tables on
    //    `WillowPawn` (inherited by `WillowPlayerPawn` and `WillowAIPawn`) and `WillowVehicle`,
    //    and NO `IHealable` on `NonHealableActor`.
    let willow_bytes = {
        let mut d = Declarations::new(&["Object", "Struct", "Byte", "Int", "ScriptStruct"]);
        let core_pkg = d.p.add_import("Core", "Package", 0, "Core");
        let obj = d.p.add_import("Core", "Class", core_pkg, "Object");

        let pool_ref = d.struct_("ResourcePoolReference", None);
        d.prop("Object", pool_ref, "PoolManager", obj);
        d.prop("Byte", pool_ref, "PoolIndexInManager", 0);
        d.prop("Byte", pool_ref, "PoolGUID", 0);
        d.prop("Object", pool_ref, "Data", obj);

        let consumer_handle = d.struct_("BehaviorConsumerHandle", None);
        d.prop("Int", consumer_handle, "PID", 0);

        let actor = d.real_class("Actor", obj, obj, DEFAULT_CLASS_FLAGS, &[], None);
        let ihealable = d.real_class(
            "IHealable",
            obj,
            obj,
            DEFAULT_CLASS_FLAGS | CLASS_INTERFACE,
            &[],
            None,
        );
        let willow_pawn = d.real_class(
            "WillowPawn",
            actor,
            obj,
            DEFAULT_CLASS_FLAGS,
            &[ihealable],
            None,
        );
        d.prop("Object", willow_pawn, "Controller", obj);
        d.prop("Object", willow_pawn, "DrivenVehicle", obj);
        d.prop("Struct", willow_pawn, "HealthPool", pool_ref);
        d.prop("Struct", willow_pawn, "ShieldArmor", pool_ref);
        d.prop("Object", willow_pawn, "MyHitRegionHelper", obj);
        d.prop("Object", willow_pawn, "StatusEffectComp", obj);
        d.prop("Object", willow_pawn, "BodyClass", obj);
        d.prop("Struct", willow_pawn, "ConsumerHandle", consumer_handle);
        let mut eq_spec = PropSpec::new("Object", willow_pawn, "EquippedItems");
        eq_spec.dim = 4;
        eq_spec.type_ref = obj;
        d.prop_with(&eq_spec);

        let _willow_player_pawn = d.real_class(
            "WillowPlayerPawn",
            willow_pawn,
            obj,
            DEFAULT_CLASS_FLAGS,
            &[],
            None,
        );
        let willow_ai_pawn = d.real_class(
            "WillowAIPawn",
            willow_pawn,
            obj,
            DEFAULT_CLASS_FLAGS,
            &[],
            None,
        );
        d.prop("Object", willow_ai_pawn, "MyWillowMind", obj);
        d.prop("Byte", willow_ai_pawn, "bInjured", 0);

        let willow_vehicle = d.real_class(
            "WillowVehicle",
            actor,
            obj,
            DEFAULT_CLASS_FLAGS,
            &[ihealable],
            None,
        );
        d.prop("Int", willow_vehicle, "Tag", 0);

        let non_healable = d.real_class(
            "NonHealableActor",
            actor,
            obj,
            DEFAULT_CLASS_FLAGS,
            &[],
            None,
        );
        d.prop("Int", non_healable, "Tag", 0);

        d.build()
    };

    // 3. `TestAspectPkg.upk`: synthetic `PopulationAspect` subclasses deriving from `Core.Object`,
    //    with `DenStatRemoved(Pawn)` event (recording, stopping, and quiet with no event).
    let aspect_bytes = {
        let mut toy = ScriptToy::new(&["Object", "Int"]);
        let core_pkg = toy.p.add_import("Core", "Package", 0, "Core");
        let obj_t = toy.p.add_import("Core", "Class", core_pkg, "Object");
        let pawn_param = Param {
            kind: "Object".to_owned(),
            name: "Pawn".to_owned(),
            flags: 0,
            type_ref: obj_t,
        };

        let aspect_rec = toy.class("TestRecordingAspect", obj_t);
        toy.prop("Int", aspect_rec, "Marker", 0, 0);
        toy.function(
            aspect_rec,
            "DenStatRemoved",
            std::slice::from_ref(&pawn_param),
            None,
            &[],
            &FunctionSpec::new(NATIVE, "DenStatRemoved"),
            |_| None,
        );

        let aspect_stop = toy.class("TestStoppingAspect", obj_t);
        toy.prop("Int", aspect_stop, "Marker", 0, 0);
        toy.function(
            aspect_stop,
            "DenStatRemoved",
            std::slice::from_ref(&pawn_param),
            None,
            &[],
            &FunctionSpec::new(NATIVE, "DenStatRemoved"),
            |_| None,
        );

        let aspect_quiet = toy.class("TestQuietAspect", obj_t);
        toy.prop("Int", aspect_quiet, "Marker", 0, 0);

        let aspect_unbound = toy.class("TestUnboundAspect", obj_t);
        toy.prop("Int", aspect_unbound, "Marker", 0, 0);
        toy.function(
            aspect_unbound,
            "DenStatRemoved",
            std::slice::from_ref(&pawn_param),
            None,
            &[],
            &FunctionSpec::new(NATIVE, "DenStatRemoved"),
            |_| None,
        );

        let aspect_zero_param = toy.class("TestZeroParamAspect", obj_t);
        toy.prop("Int", aspect_zero_param, "Marker", 0, 0);
        toy.function(
            aspect_zero_param,
            "DenStatRemoved",
            &[],
            None,
            &[],
            &FunctionSpec::new(NATIVE, "DenStatRemoved"),
            |_| None,
        );

        let aspect_mutating = toy.class("TestMutatingAspect", obj_t);
        toy.prop("Int", aspect_mutating, "Marker", 0, 0);
        toy.function(
            aspect_mutating,
            "DenStatRemoved",
            std::slice::from_ref(&pawn_param),
            None,
            &[],
            &FunctionSpec::new(NATIVE, "DenStatRemoved"),
            |_| None,
        );

        toy.build()
    };

    (core_bytes, willow_bytes, aspect_bytes)
}

struct Fx {
    vm: Vm,
    dir: PathBuf,
    object: ClassId,
    actor: ClassId,
    world_info: ClassId,
    targetable_list_cls: ClassId,
    game_info: ClassId,
    willow_mind: ClassId,
    ai_class_def: ClassId,
    ai_component: ClassId,
    ai_def: ClassId,
    behavior_provider: ClassId,
    body_class_def: ClassId,
    hit_region_helper: ClassId,
    pool_manager: ClassId,
    resource_def: ClassId,
    pool_def: ClassId,
    health_pool: ClassId,
    shield_pool: ClassId,
    unknown_pool: ClassId,
    willow_shield: ClassId,
    shield_def: ClassId,
    willow_player_pawn: ClassId,
    willow_ai_pawn: ClassId,
    willow_vehicle: ClassId,
    non_healable_actor: ClassId,
    status_comp: ClassId,
    status_effect_def: ClassId,
    pop_opp: ClassId,
    pop_den: ClassId,
    aspect_recording: ClassId,
    aspect_stopping: ClassId,
    aspect_quiet: ClassId,
    aspect_unbound: ClassId,
    aspect_zero_param: ClassId,
    aspect_mutating: ClassId,
    aspect_calls: Rc<RefCell<Vec<(ObjRef, Option<ObjRef>)>>>,
    /// Optional mutation applied by `TestMutatingAspect.DenStatRemoved`:
    /// `(den_to_match, new_tracked_stat, den_for_new_aspect, replacement_aspect)`.
    aspect_mutations: Rc<RefCell<Vec<(ObjRef, Option<u8>, Option<ObjRef>)>>>,
    /// Optional one-shot callback invoked by `TestMutatingAspect.DenStatRemoved`.
    aspect_hook: Rc<RefCell<Option<Box<dyn FnMut(&mut Vm)>>>>,
    // Structs
    pool_ref_sid: StructId,
    hit_region_sid: StructId,
    active_effect_sid: StructId,
    user_data_sid: StructId,
    event_data_sid: StructId,
    seq_sid: StructId,
    // Functions
    f_reset_ai: FuncId,
    f_wp_life: FuncId,
    f_ai_life: FuncId,
    f_wp_shields: FuncId,
    f_wp_remove_status: FuncId,
    f_ai_remove_status: FuncId,
    f_clear_den_stats: FuncId,
    f_sc_remove_den_stat: FuncId,
    f_ai_remove_den_stat: FuncId,
    f_translate: FuncId,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn decl(vm: &mut Vm, name: &str, kind: PropKind) -> PropertyDecl {
    PropertyDecl::new(vm.space.names.intern(name), kind)
}

fn decl_arr(vm: &mut Vm, name: &str, kind: PropKind, dim: i32) -> PropertyDecl {
    PropertyDecl::new(vm.space.names.intern(name), kind).with_array_dim(dim)
}

fn def_class(vm: &mut Vm, path: &str, super_c: ClassId, props: Vec<PropertyDecl>) -> ClassId {
    vm.space.classes.define(path, Some(super_c), props).unwrap()
}

fn def_native(
    vm: &mut Vm,
    path: &str,
    owner: ClassId,
    params: &[(&str, PropKind, u64)],
    result: Option<PropKind>,
) -> FuncId {
    let params = params
        .iter()
        .map(|(n, k, flags)| PropertyDecl::new(vm.space.names.intern(n), k.clone()).with_flags(*flags))
        .collect();
    let d = FunctionDecl::native(ObjectPath::parse(path).unwrap(), path)
        .with_owner(owner)
        .with_params(params);
    let d = match result {
        Some(k) => d.with_result(PropertyDecl::new(vm.space.names.intern("ReturnValue"), k)),
        None => d,
    };
    vm.declare_function(d).unwrap()
}

fn make(vm: &mut Vm, class: ClassId, name: &str) -> ObjRef {
    vm.space.alloc(class, name, None, Origin::Runtime).unwrap()
}

fn stand_in(vm: &mut Vm, class: ClassId, name: &str) -> ObjRef {
    vm.space
        .alloc_stand_in(class, name, Origin::Default { class })
        .unwrap()
}

fn counters(vm: &Vm) -> ow_world::pools::Counters {
    ow_world::pools::Counters::read(vm)
}

fn fx(mode: ParityMode) -> Fx {
    fx_with(mode, register)
}

fn fx_with(mode: ParityMode, reg: fn(&mut Vm) -> Result<(), VmError>) -> Fx {
    let dir = temp_dir("fx");
    let (core_bytes, willow_bytes, aspect_bytes) = build_synthetic_packages();
    let files = [
        ("Core.upk", core_bytes.as_slice()),
        ("WillowGame.upk", willow_bytes.as_slice()),
        ("TestAspectPkg.upk", aspect_bytes.as_slice()),
    ];
    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, mode).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), mode);

    // Load synthetic package interface-table classes from `Core.upk` and `WillowGame.upk` first.
    let pkg_object = vm.find_class("Core.Object").unwrap();
    let ihealable = vm.find_class("WillowGame.IHealable").unwrap();
    let pkg_actor = vm.find_class("WillowGame.Actor").unwrap();
    let pkg_wp = vm.find_class("WillowGame.WillowPawn").unwrap();
    let pkg_wpp = vm.find_class("WillowGame.WillowPlayerPawn").unwrap();
    let pkg_wai = vm.find_class("WillowGame.WillowAIPawn").unwrap();
    let pkg_veh = vm.find_class("WillowGame.WillowVehicle").unwrap();
    let pkg_non_heal = vm.find_class("WillowGame.NonHealableActor").unwrap();
    for c in [pkg_wp, pkg_wpp, pkg_wai, pkg_veh, pkg_non_heal] {
        let _ = vm.resolve_interface_tables(c);
    }

    // Load aspect classes from `TestAspectPkg.upk` and bind test event callbacks.
    let aspect_recording = vm.find_class("TestAspectPkg.TestRecordingAspect").unwrap();
    let aspect_stopping = vm.find_class("TestAspectPkg.TestStoppingAspect").unwrap();
    let aspect_quiet = vm.find_class("TestAspectPkg.TestQuietAspect").unwrap();
    let aspect_unbound = vm.find_class("TestAspectPkg.TestUnboundAspect").unwrap();
    let aspect_zero_param = vm.find_class("TestAspectPkg.TestZeroParamAspect").unwrap();
    let aspect_mutating = vm.find_class("TestAspectPkg.TestMutatingAspect").unwrap();
    let _ = vm
        .find_method(aspect_unbound, "DenStatRemoved", None)
        .unwrap()
        .expect("TestUnboundAspect.DenStatRemoved");
    let aspect_calls: Rc<RefCell<Vec<(ObjRef, Option<ObjRef>)>>> = Rc::new(RefCell::new(Vec::new()));
    let aspect_mutations: Rc<RefCell<Vec<(ObjRef, Option<u8>, Option<ObjRef>)>>> =
        Rc::new(RefCell::new(Vec::new()));
    let aspect_hook: Rc<RefCell<Option<Box<dyn FnMut(&mut Vm)>>>> = Rc::new(RefCell::new(None));
    {
        let calls = aspect_calls.clone();
        let _ = vm
            .find_method(aspect_recording, "DenStatRemoved", None)
            .unwrap()
            .expect("TestRecordingAspect.DenStatRemoved");
        bind_fn(
            &mut vm,
            "TestAspectPkg.TestRecordingAspect.DenStatRemoved",
            move |c| {
                let me = c.this.unwrap();
                let pawn = match c.arg(0)? {
                    Value::Object(o) => *o,
                    _ => None,
                };
                calls.borrow_mut().push((me, pawn));
                Ok(Value::None)
            },
        )
        .unwrap();
        let _ = vm
            .find_method(aspect_stopping, "DenStatRemoved", None)
            .unwrap()
            .expect("TestStoppingAspect.DenStatRemoved");
        bind_fn(
            &mut vm,
            "TestAspectPkg.TestStoppingAspect.DenStatRemoved",
            |_| Err(NotYet::not_ported("synthetic aspect stop", RECORD).into()),
        )
        .unwrap();
        let _ = vm
            .find_method(aspect_zero_param, "DenStatRemoved", None)
            .unwrap()
            .expect("TestZeroParamAspect.DenStatRemoved");
        bind_fn(
            &mut vm,
            "TestAspectPkg.TestZeroParamAspect.DenStatRemoved",
            |_| Ok(Value::None),
        )
        .unwrap();
        let muts = aspect_mutations.clone();
        let hook_m = aspect_hook.clone();
        let calls_m = aspect_calls.clone();
        let _ = vm
            .find_method(aspect_mutating, "DenStatRemoved", None)
            .unwrap()
            .expect("TestMutatingAspect.DenStatRemoved");
        bind_fn(
            &mut vm,
            "TestAspectPkg.TestMutatingAspect.DenStatRemoved",
            move |c| {
                let me = c.this.unwrap();
                let pawn = match c.arg(0)? {
                    Value::Object(o) => *o,
                    _ => None,
                };
                calls_m.borrow_mut().push((me, pawn));
                let ops: Vec<_> = muts.borrow_mut().drain(..).collect();
                for (den, new_stat, new_aspect) in ops {
                    if let Some(st) = new_stat {
                        set(c.vm, den, "TrackedStat", Value::Byte(st))?;
                    }
                    if let Some(asp) = new_aspect {
                        set(c.vm, den, "Aspect", Value::Object(Some(asp)))?;
                    }
                }
                let cb = hook_m.borrow_mut().take();
                if let Some(mut f) = cb {
                    f(c.vm);
                }
                Ok(Value::None)
            },
        )
        .unwrap();
    }

    let obj_kind = PropKind::Object { class: pkg_object };

    // Struct definitions (`ResourcePoolReference` and `BehaviorConsumerHandle` already decoded from `WillowGame.upk`)
    let pool_ref_sid = vm
        .space
        .classes
        .struct_by_path("WillowGame.ResourcePoolReference")
        .unwrap();

    let hr_fields = vec![decl(&mut vm, "Damage", PropKind::Float)];
    let hit_region_sid = vm
        .space
        .classes
        .define_struct("WillowGame.HitRegionHelper.HitRegionDamageEntry", None, hr_fields)
        .unwrap();

    let ongoing_fields = vec![decl(&mut vm, "Kind", PropKind::Int)];
    let ongoing_sid = vm
        .space
        .classes
        .define_struct("WillowGame.StatusEffectsComponent.OngoingEffectInfo", None, ongoing_fields)
        .unwrap();

    let active_fields = vec![decl(&mut vm, "StatusEffectDefinition", obj_kind.clone())];
    let active_effect_sid = vm
        .space
        .classes
        .define_struct("WillowGame.StatusEffectsComponent.ActiveStatusEffectData", None, active_fields)
        .unwrap();

    let ud_fields = vec![decl(&mut vm, "EventName", PropKind::Name)];
    let user_data_sid = vm
        .space
        .classes
        .define_struct("GearboxFramework.BehaviorEventDataUser", None, ud_fields)
        .unwrap();

    let ev_fields = vec![decl(&mut vm, "UserData", PropKind::Struct(user_data_sid))];
    let event_data_sid = vm
        .space
        .classes
        .define_struct("GearboxFramework.BehaviorEventData2", None, ev_fields)
        .unwrap();

    let seq_fields = vec![decl(
        &mut vm,
        "EventData2",
        PropKind::Array(Box::new(PropKind::Struct(event_data_sid))),
    )];
    let seq_sid = vm
        .space
        .classes
        .define_struct("GearboxFramework.BehaviorSequenceData", None, seq_fields)
        .unwrap();

    // Supporting classes
    let world_info_props = vec![
        decl(&mut vm, "TimeSeconds", PropKind::Float),
        decl(&mut vm, "Game", obj_kind.clone()),
    ];
    let world_info = def_class(&mut vm, "Engine.WorldInfo", pkg_actor, world_info_props);

    let tl_props = vec![decl(
        &mut vm,
        "FullTargetableList",
        PropKind::Array(Box::new(PropKind::Interface { class: ihealable })),
    )];
    let targetable_list_cls = def_class(&mut vm, "Engine.TargetableList", pkg_object, tl_props);

    let gi_props = vec![
        decl(&mut vm, "bBossesRegenHealthOnReset", PropKind::Bool),
        decl(&mut vm, "GlobalSkillManager", obj_kind.clone()),
    ];
    let game_info = def_class(&mut vm, "WillowGame.WillowGameInfo", pkg_actor, gi_props);

    let ctrl_props = vec![
        decl(&mut vm, "Pawn", obj_kind.clone()),
        decl(&mut vm, "WorldInfo", obj_kind.clone()),
    ];
    let controller = def_class(&mut vm, "Engine.Controller", pkg_actor, ctrl_props);

    let mind_props = vec![
        decl(&mut vm, "AIClass", obj_kind.clone()),
        decl(&mut vm, "AIComponent", obj_kind.clone()),
        decl(&mut vm, "PopulationOpportunityIndex", PropKind::Int),
    ];
    let willow_mind = def_class(&mut vm, "WillowGame.WillowMind", controller, mind_props);

    let aiclass_props = vec![decl(&mut vm, "bBoss", PropKind::Bool)];
    let ai_class_def = def_class(&mut vm, "WillowGame.AIClassDefinition", pkg_object, aiclass_props);

    let aicomp_props = vec![decl(&mut vm, "AIDef", obj_kind.clone())];
    let ai_component = def_class(&mut vm, "GearboxFramework.AIComponent", pkg_object, aicomp_props);

    let aidef_props = vec![
        decl(&mut vm, "bHealOnReset", PropKind::Bool),
        decl(&mut vm, "BehaviorProviderDefinition", obj_kind.clone()),
        decl(&mut vm, "AIBehaviorProviderDefinition", obj_kind.clone()),
    ];
    let ai_def = def_class(&mut vm, "GearboxFramework.AIDefinition", pkg_object, aidef_props);

    let bp_props = vec![decl(
        &mut vm,
        "BehaviorSequences",
        PropKind::Array(Box::new(PropKind::Struct(seq_sid))),
    )];
    let behavior_provider = def_class(
        &mut vm,
        "GearboxFramework.BehaviorProviderDefinition",
        pkg_object,
        bp_props,
    );

    let body_props = vec![decl(&mut vm, "bHideEmptyShieldBar", PropKind::Bool)];
    let body_class_def = def_class(&mut vm, "WillowGame.BodyClassDefinition", pkg_object, body_props);

    let hr_props = vec![decl(
        &mut vm,
        "HitRegionDamageList",
        PropKind::Array(Box::new(PropKind::Struct(hit_region_sid))),
    )];
    let hit_region_helper = def_class(&mut vm, "WillowGame.HitRegionHelper", pkg_object, hr_props);

    let pm_props = vec![decl_arr(&mut vm, "ResourcePools", obj_kind.clone(), i32::from(POOL_SLOTS))];
    let pool_manager = def_class(&mut vm, "Engine.ResourcePoolManager", pkg_object, pm_props);

    let rdef_props = vec![decl(&mut vm, "bIntegerOnlyUpdates", PropKind::Bool)];
    let resource_def = def_class(&mut vm, "Engine.ResourceDefinition", pkg_object, rdef_props);
    let pdef_props = vec![decl(&mut vm, "Resource", obj_kind.clone())];
    let pool_def = def_class(&mut vm, "Engine.ResourcePoolDefinition", pkg_object, pdef_props);

    let rp_props = vec![
        decl(&mut vm, "PoolGUID", PropKind::Byte { enum_: None }),
        decl(&mut vm, "bIsAuthoritative", PropKind::Bool),
        decl(&mut vm, "Definition", obj_kind.clone()),
        decl(&mut vm, "MinValue", PropKind::Float),
        decl(&mut vm, "MaxValue", PropKind::Float),
        decl(&mut vm, "CurrentValue", PropKind::Float),
        decl(&mut vm, "RateRemainder", PropKind::Float),
        decl(&mut vm, "PoolIdleDelayStartTime", PropKind::Float),
        decl(&mut vm, "bHasPoolBeenFullSinceLastBeingDepleted", PropKind::Bool),
        decl(&mut vm, "AssociatedProvider", obj_kind.clone()),
    ];
    let resource_pool = def_class(&mut vm, "Engine.ResourcePool", pkg_object, rp_props);
    let health_pool = def_class(&mut vm, "WillowGame.HealthResourcePool", resource_pool, vec![]);
    let shield_pool = def_class(&mut vm, "WillowGame.ShieldResourcePool", resource_pool, vec![]);
    let unknown_pool = def_class(&mut vm, "Test.UnknownResourcePool", resource_pool, vec![]);

    let sdef_props = vec![decl(&mut vm, "ShieldPrimeMechanism", PropKind::Byte { enum_: None })];
    let shield_def = def_class(&mut vm, "WillowGame.ShieldDefinition", pkg_object, sdef_props);

    let ws_props = vec![
        decl(&mut vm, "bPrimed", PropKind::Bool),
        decl(&mut vm, "ShieldDef", obj_kind.clone()),
    ];
    let willow_shield = def_class(&mut vm, "WillowGame.WillowShield", pkg_object, ws_props);

    // Use the synthetic package `WillowGame.upk` classes directly so instances have `IHealable` interface tables.
    let willow_player_pawn = pkg_wpp;
    let willow_ai_pawn = pkg_wai;
    let willow_vehicle = pkg_veh;
    let non_healable_actor = pkg_non_heal;

    let sc_props = vec![
        decl(&mut vm, "Owner", obj_kind.clone()),
        decl(&mut vm, "ActiveEmitters", PropKind::Array(Box::new(PropKind::Int))),
        decl(&mut vm, "ActiveEffectSounds", PropKind::Array(Box::new(PropKind::Int))),
        decl(
            &mut vm,
            "ActiveStatusEffects",
            PropKind::Array(Box::new(PropKind::Struct(active_effect_sid))),
        ),
        decl(
            &mut vm,
            "OngoingEffects",
            PropKind::Array(Box::new(PropKind::Struct(ongoing_sid))),
        ),
        decl(&mut vm, "bStatusEffectsCleared", PropKind::Bool),
        decl(&mut vm, "LastPrimaryStatusEffect", obj_kind.clone()),
    ];
    let status_comp = def_class(&mut vm, "WillowGame.StatusEffectsComponent", pkg_object, sc_props);

    let sed_props = vec![decl(&mut vm, "StatusEffectType", PropKind::Byte { enum_: None })];
    let status_effect_def = def_class(&mut vm, "WillowGame.StatusEffectDefinition", pkg_object, sed_props);

    let opp_props = vec![
        decl(&mut vm, "Aspect", obj_kind.clone()),
        decl(&mut vm, "Aspects", PropKind::Array(Box::new(obj_kind.clone()))),
    ];
    let pop_opp = def_class(&mut vm, "GearboxFramework.PopulationOpportunity", pkg_object, opp_props);

    let den_props = vec![
        decl(&mut vm, "SharedThreatDens", PropKind::Array(Box::new(obj_kind))),
        decl(&mut vm, "TrackedStat", PropKind::Byte { enum_: None }),
        decl(&mut vm, "StatValue", PropKind::Int),
    ];
    let pop_den = def_class(&mut vm, "WillowGame.PopulationOpportunityDen", pop_opp, den_props);

    // Declare natives
    let f_reset_ai = def_native(&mut vm, RESET_AI, game_info, &[], None);
    let f_wp_life = def_native(&mut vm, WILLOW_PAWN_FULLY_REPLENISH_LIFE, pkg_wp, &[], None);
    let f_ai_life = def_native(&mut vm, WILLOW_AI_PAWN_FULLY_REPLENISH_LIFE, pkg_wai, &[], None);
    let f_wp_shields = def_native(&mut vm, WILLOW_PAWN_FULLY_REPLENISH_SHIELDS, pkg_wp, &[], None);
    let f_wp_remove_status = def_native(&mut vm, WILLOW_PAWN_REMOVE_ALL_STATUS_EFFECTS, pkg_wp, &[], None);
    let f_ai_remove_status = def_native(&mut vm, WILLOW_AI_PAWN_REMOVE_ALL_STATUS_EFFECTS, pkg_wai, &[], None);
    let f_clear_den_stats = def_native(&mut vm, CLEAR_DEN_STATS, status_comp, &[], None);
    let f_sc_remove_den_stat = def_native(
        &mut vm,
        STATUS_COMP_REMOVE_DEN_STAT,
        status_comp,
        &[("Type", PropKind::Byte { enum_: None }, 0)],
        None,
    );
    let f_ai_remove_den_stat = def_native(
        &mut vm,
        AI_PAWN_REMOVE_DEN_STAT,
        pkg_wai,
        &[("Stat", PropKind::Byte { enum_: None }, 0)],
        None,
    );
    let f_translate = def_native(
        &mut vm,
        TRANSLATE_TO_DEN_STAT,
        pkg_wai,
        &[("Type", PropKind::Byte { enum_: None }, 0)],
        Some(PropKind::Byte { enum_: None }),
    );

    reg(&mut vm).unwrap();

    Fx {
        vm,
        dir,
        object: pkg_object,
        actor: pkg_actor,
        world_info,
        targetable_list_cls,
        game_info,
        willow_mind,
        ai_class_def,
        ai_component,
        ai_def,
        behavior_provider,
        body_class_def,
        hit_region_helper,
        pool_manager,
        resource_def,
        pool_def,
        health_pool,
        shield_pool,
        unknown_pool,
        willow_shield,
        shield_def,
        willow_player_pawn,
        willow_ai_pawn,
        willow_vehicle,
        non_healable_actor,
        status_comp,
        status_effect_def,
        pop_opp,
        pop_den,
        aspect_recording,
        aspect_stopping,
        aspect_quiet,
        aspect_unbound,
        aspect_zero_param,
        aspect_mutating,
        aspect_calls,
        aspect_mutations,
        aspect_hook,
        pool_ref_sid,
        hit_region_sid,
        active_effect_sid,
        user_data_sid,
        event_data_sid,
        seq_sid,
        f_reset_ai,
        f_wp_life,
        f_ai_life,
        f_wp_shields,
        f_wp_remove_status,
        f_ai_remove_status,
        f_clear_den_stats,
        f_sc_remove_den_stat,
        f_ai_remove_den_stat,
        f_translate,
    }
}

fn attach_pool(
    x: &mut Fx,
    mgr: ObjRef,
    slot: u8,
    guid: u8,
    pool_class: ClassId,
    name: &str,
    min: f32,
    max: f32,
    cur: f32,
    authoritative: bool,
) -> (ObjRef, Value) {
    let pool = make(&mut x.vm, pool_class, name);
    set(&mut x.vm, pool, "PoolGUID", Value::Byte(guid)).unwrap();
    set(&mut x.vm, pool, "bIsAuthoritative", Value::Bool(authoritative)).unwrap();
    set(&mut x.vm, pool, "MinValue", Value::Float(min)).unwrap();
    set(&mut x.vm, pool, "MaxValue", Value::Float(max)).unwrap();
    set(&mut x.vm, pool, "CurrentValue", Value::Float(cur)).unwrap();
    let p_pools = x.vm.space.prop(x.pool_manager, "ResourcePools").unwrap();
    x.vm.space
        .write(mgr, PropAddr::element(p_pools, u32::from(slot)), Value::Object(Some(pool)))
        .unwrap();
    let r = ref_value(&x.vm.space, x.pool_ref_sid, PoolRef::new(Some(mgr), slot, guid, Some(pool))).unwrap();
    (pool, r)
}

fn make_provider_with_event(x: &mut Fx, name: &str, event_name: &str) -> ObjRef {
    let prov = make(&mut x.vm, x.behavior_provider, name);
    let en = x.vm.space.names.intern(event_name);
    let ud = Value::structure(x.user_data_sid, vec![Value::Name(en)]);
    let ev = Value::structure(x.event_data_sid, vec![ud]);
    let seq = Value::structure(x.seq_sid, vec![Value::array(vec![ev])]);
    set(&mut x.vm, prov, "BehaviorSequences", Value::array(vec![seq])).unwrap();
    prov
}

fn make_active_effect(x: &mut Fx, def: Option<ObjRef>) -> Value {
    Value::structure(x.active_effect_sid, vec![Value::Object(def)])
}

/// Helper: creates a fully-wired damaged AI pawn ready for `ResetAI`.
struct DamagedAi {
    pawn: ObjRef,
    mind: ObjRef,
    ai_comp: ObjRef,
    ai_def: ObjRef,
    hp: ObjRef,
    sp: ObjRef,
    hr: ObjRef,
    sc: ObjRef,
}

fn make_damaged_ai(x: &mut Fx, tag: &str, is_boss: bool, heal_on_reset: bool, hide_shield: bool) -> DamagedAi {
    let pawn = make(&mut x.vm, x.willow_ai_pawn, &format!("AI_{tag}"));
    let mind = make(&mut x.vm, x.willow_mind, &format!("Mind_{tag}"));
    let ai_class = make(&mut x.vm, x.ai_class_def, &format!("AIClass_{tag}"));
    let ai_comp = make(&mut x.vm, x.ai_component, &format!("AIComp_{tag}"));
    let ai_def = make(&mut x.vm, x.ai_def, &format!("AIDef_{tag}"));
    let body = make(&mut x.vm, x.body_class_def, &format!("Body_{tag}"));
    let hr = make(&mut x.vm, x.hit_region_helper, &format!("HR_{tag}"));
    let sc = make(&mut x.vm, x.status_comp, &format!("SC_{tag}"));
    let mgr = make(&mut x.vm, x.pool_manager, &format!("PM_{tag}"));

    let hp_cls = x.health_pool;
    let sp_cls = x.shield_pool;
    let (hp, hp_ref) = attach_pool(x, mgr, 0, 1, hp_cls, &format!("HP_{tag}"), 0.0, 100.0, 20.0, true);
    let (sp, sp_ref) = attach_pool(x, mgr, 1, 2, sp_cls, &format!("SP_{tag}"), 0.0, 50.0, 5.0, true);

    set(&mut x.vm, ai_class, "bBoss", Value::Bool(is_boss)).unwrap();
    set(&mut x.vm, ai_def, "bHealOnReset", Value::Bool(heal_on_reset)).unwrap();
    set(&mut x.vm, ai_comp, "AIDef", Value::Object(Some(ai_def))).unwrap();
    set(&mut x.vm, mind, "AIClass", Value::Object(Some(ai_class))).unwrap();
    set(&mut x.vm, mind, "AIComponent", Value::Object(Some(ai_comp))).unwrap();
    set(&mut x.vm, mind, "Pawn", Value::Object(Some(pawn))).unwrap();
    set(&mut x.vm, body, "bHideEmptyShieldBar", Value::Bool(hide_shield)).unwrap();
    let hr_entry = Value::structure(x.hit_region_sid, vec![Value::Float(42.0)]);
    set(&mut x.vm, hr, "HitRegionDamageList", Value::array(vec![hr_entry])).unwrap();

    set(&mut x.vm, pawn, "Controller", Value::Object(Some(mind))).unwrap();
    set(&mut x.vm, pawn, "MyWillowMind", Value::Object(Some(mind))).unwrap();
    set(&mut x.vm, pawn, "HealthPool", hp_ref).unwrap();
    set(&mut x.vm, pawn, "ShieldArmor", sp_ref).unwrap();
    set(&mut x.vm, pawn, "MyHitRegionHelper", Value::Object(Some(hr))).unwrap();
    set(&mut x.vm, pawn, "StatusEffectComp", Value::Object(Some(sc))).unwrap();
    set(&mut x.vm, pawn, "BodyClass", Value::Object(Some(body))).unwrap();
    set(&mut x.vm, pawn, "bInjured", Value::Byte(1)).unwrap();

    DamagedAi {
        pawn,
        mind,
        ai_comp,
        ai_def,
        hp,
        sp,
        hr,
        sc,
    }
}

// ===============================================================================================================
// ResetAI tests (§5 items 1–7)
// ===============================================================================================================

/// §5 ResetAI item 1: absent/empty TargetableList (never scanning Actors::list()) and mistyped bBossesRegenHealthOnReset.
#[test]
fn reset_ai_empty_or_absent_targetable_list_and_mistyped_boss_flag() {
    let mut x = fx(ParityMode::Off);
    let gi = make(&mut x.vm, x.game_info, "GI");
    let wi = make(&mut x.vm, x.world_info, "WI");
    let ai = make_damaged_ai(&mut x, "LiveOnly", false, true, false);

    // Place AI in Actors::list() only (NOT in TargetableList) to prove ResetAI never scans live actors.
    let mut actors = Actors::new(x.actor);
    actors.place_world_info(wi).unwrap();
    actors.place(ai.pawn).unwrap();
    x.vm.add_service(actors).unwrap();

    // No TargetableList service -> no-op, 0 writes.
    let before = counters(&x.vm);
    x.vm.call(x.f_reset_ai, Some(gi), vec![]).unwrap();
    assert_eq!(counters(&x.vm), before);
    assert_eq!(get(&mut x.vm, ai.hp, "CurrentValue").unwrap(), Some(Value::Float(20.0)));

    // Empty TargetableList service -> no-op, 0 writes.
    let tl = targetable_list(&mut x.vm).unwrap();
    let before = counters(&x.vm);
    x.vm.call(x.f_reset_ai, Some(gi), vec![]).unwrap();
    assert_eq!(counters(&x.vm), before);

    // Empty live Engine.TargetableList object -> no-op, 0 writes.
    let tl_obj = make(&mut x.vm, x.targetable_list_cls, "TL");
    tl.borrow_mut().set_object(Some(tl_obj));
    let before = counters(&x.vm);
    x.vm.call(x.f_reset_ai, Some(gi), vec![]).unwrap();
    assert_eq!(counters(&x.vm), before);

    // Non-IHealable and None entries only -> skipped cleanly, 0 writes.
    let non_heal = make(&mut x.vm, x.non_healable_actor, "Prop");
    set(
        &mut x.vm,
        tl_obj,
        "FullTargetableList",
        Value::array(vec![Value::Interface(None), Value::Interface(Some(non_heal))]),
    )
    .unwrap();
    let before = counters(&x.vm);
    x.vm.call(x.f_reset_ai, Some(gi), vec![]).unwrap();
    assert_eq!(counters(&x.vm), before);

    // Unloaded TargetableList object -> typed NotRead, 0 writes.
    let unloaded_tl = stand_in(&mut x.vm, x.targetable_list_cls, "UnloadedTL");
    tl.borrow_mut().set_object(Some(unloaded_tl));
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_reset_ai, Some(gi), vec![]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert_eq!(counters(&x.vm), before);

    // Mistyped bBossesRegenHealthOnReset (Int) and fixed array (array_dim == 2) -> VmError::Script even on empty list.
    tl.borrow_mut().set_object(None);
    let p_int = decl(&mut x.vm, "bBossesRegenHealthOnReset", PropKind::Int);
    let bad_gi_int = def_class(&mut x.vm, "TestGame.BadGiInt", x.actor, vec![p_int]);
    let p_dim = decl_arr(&mut x.vm, "bBossesRegenHealthOnReset", PropKind::Bool, 2);
    let bad_gi_dim = def_class(&mut x.vm, "TestGame.BadGiDim", x.actor, vec![p_dim]);
    let gi_int = make(&mut x.vm, bad_gi_int, "GiInt");
    let gi_dim = make(&mut x.vm, bad_gi_dim, "GiDim");
    assert!(matches!(
        x.vm.call(x.f_reset_ai, Some(gi_int), vec![]),
        Err(VmError::Script { .. })
    ));
    assert!(matches!(
        x.vm.call(x.f_reset_ai, Some(gi_dim), vec![]),
        Err(VmError::Script { .. })
    ));
}

/// §5 ResetAI item 2: full per-entry reset of non-boss WillowAIPawn (via live TargetableList object)
/// plus non-AI WillowPlayerPawn.
#[test]
fn reset_ai_resets_non_boss_ai_and_player_pawn_completely() {
    let mut x = fx(ParityMode::Off);
    let gi = make(&mut x.vm, x.game_info, "GI");
    let wi = make(&mut x.vm, x.world_info, "WI");
    set(&mut x.vm, wi, "TimeSeconds", Value::Float(12.5)).unwrap();
    let mut actors = Actors::new(x.actor);
    actors.place_world_info(wi).unwrap();
    x.vm.add_service(actors).unwrap();

    let ai = make_damaged_ai(&mut x, "Bullymong", false, true, false);
    // Attach a provider with an unrelated event ("OnSpawn") to prove non-OnReset providers pass cleanly.
    let prov = make_provider_with_event(&mut x, "ProvSpawnOnly", "OnSpawn");
    set(&mut x.vm, ai.ai_def, "AIBehaviorProviderDefinition", Value::Object(Some(prov))).unwrap();

    // Also include a damaged WillowPlayerPawn (IHealable, non-AI).
    let player = make(&mut x.vm, x.willow_player_pawn, "Maya");
    let pmgr = make(&mut x.vm, x.pool_manager, "PlayerPM");
    let hp_cls = x.health_pool;
    let sp_cls = x.shield_pool;
    let (p_hp, p_hp_ref) = attach_pool(&mut x, pmgr, 0, 1, hp_cls, "PHP", 0.0, 200.0, 40.0, true);
    let (p_sp, p_sp_ref) = attach_pool(&mut x, pmgr, 1, 2, sp_cls, "PSP", 0.0, 80.0, 10.0, true);
    let p_hr = make(&mut x.vm, x.hit_region_helper, "PHR");
    set(
        &mut x.vm,
        p_hr,
        "HitRegionDamageList",
        Value::array(vec![Value::structure(x.hit_region_sid, vec![Value::Float(9.0)])]),
    )
    .unwrap();
    let p_sc = make(&mut x.vm, x.status_comp, "PSC");
    set(&mut x.vm, player, "HealthPool", p_hp_ref).unwrap();
    set(&mut x.vm, player, "ShieldArmor", p_sp_ref).unwrap();
    set(&mut x.vm, player, "MyHitRegionHelper", Value::Object(Some(p_hr))).unwrap();
    set(&mut x.vm, player, "StatusEffectComp", Value::Object(Some(p_sc))).unwrap();

    // Attach via live Engine.TargetableList object.
    let tl_obj = make(&mut x.vm, x.targetable_list_cls, "TL");
    set(
        &mut x.vm,
        tl_obj,
        "FullTargetableList",
        Value::array(vec![
            Value::Interface(Some(ai.pawn)),
            Value::Interface(Some(player)),
        ]),
    )
    .unwrap();
    targetable_list(&mut x.vm).unwrap().borrow_mut().set_object(Some(tl_obj));

    x.vm.call(x.f_reset_ai, Some(gi), vec![]).unwrap();

    // AI fully replenished
    assert_eq!(get(&mut x.vm, ai.hp, "CurrentValue").unwrap(), Some(Value::Float(100.0)));
    assert_eq!(get(&mut x.vm, ai.hp, "PoolIdleDelayStartTime").unwrap(), Some(Value::Float(12.5)));
    assert_eq!(get(&mut x.vm, ai.sp, "CurrentValue").unwrap(), Some(Value::Float(50.0)));
    assert_eq!(get(&mut x.vm, ai.hr, "HitRegionDamageList").unwrap(), Some(Value::array(vec![])));
    assert_eq!(get(&mut x.vm, ai.pawn, "bInjured").unwrap(), Some(Value::Byte(0)));
    assert_eq!(get(&mut x.vm, ai.sc, "bStatusEffectsCleared").unwrap(), Some(Value::Bool(true)));
    let ongoing = get(&mut x.vm, ai.sc, "OngoingEffects").unwrap().unwrap();
    assert_eq!(ongoing.elements().unwrap().len(), crate::bleed_natives::ONGOING_EFFECT_SLOTS);

    // Player pawn fully replenished
    assert_eq!(get(&mut x.vm, p_hp, "CurrentValue").unwrap(), Some(Value::Float(200.0)));
    assert_eq!(get(&mut x.vm, p_sp, "CurrentValue").unwrap(), Some(Value::Float(80.0)));
    assert_eq!(get(&mut x.vm, p_hr, "HitRegionDamageList").unwrap(), Some(Value::array(vec![])));
    assert_eq!(get(&mut x.vm, p_sc, "bStatusEffectsCleared").unwrap(), Some(Value::Bool(true)));
}

/// §5 ResetAI item 3: BodyClass.bHideEmptyShieldBar = true skips shield replenish while still resetting life & bInjured.
#[test]
fn reset_ai_hide_empty_shield_bar_skips_shield_replenish() {
    let mut x = fx(ParityMode::Off);
    let gi = make(&mut x.vm, x.game_info, "GI");
    let ai = make_damaged_ai(&mut x, "NoShieldBar", false, true, true);
    targetable_list(&mut x.vm).unwrap().borrow_mut().register(ai.pawn);

    x.vm.call(x.f_reset_ai, Some(gi), vec![]).unwrap();

    assert_eq!(get(&mut x.vm, ai.hp, "CurrentValue").unwrap(), Some(Value::Float(100.0)));
    assert_eq!(get(&mut x.vm, ai.pawn, "bInjured").unwrap(), Some(Value::Byte(0)));
    assert_eq!(get(&mut x.vm, ai.sp, "CurrentValue").unwrap(), Some(Value::Float(5.0)));
}

/// §5 ResetAI item 4: boss gate (`bBossesRegenHealthOnReset` false skips boss completely including OnReset; true resets).
#[test]
fn reset_ai_boss_gate_respects_b_bosses_regen_health_on_reset() {
    let mut x = fx(ParityMode::Off);
    let gi = make(&mut x.vm, x.game_info, "GI");
    let boss = make_damaged_ai(&mut x, "Boss", true, true, false);
    // Attach an OnReset provider to prove boss skip skips BOTH heal and OnReset when flag is false.
    let on_reset_prov = make_provider_with_event(&mut x, "BossOnReset", "OnReset");
    set(
        &mut x.vm,
        boss.ai_def,
        "BehaviorProviderDefinition",
        Value::Object(Some(on_reset_prov)),
    )
    .unwrap();
    targetable_list(&mut x.vm).unwrap().borrow_mut().register(boss.pawn);

    // bBossesRegenHealthOnReset = false -> skipped completely, 0 writes, no OnReset refusal.
    set(&mut x.vm, gi, "bBossesRegenHealthOnReset", Value::Bool(false)).unwrap();
    let before = counters(&x.vm);
    x.vm.call(x.f_reset_ai, Some(gi), vec![]).unwrap();
    assert_eq!(counters(&x.vm), before);
    assert_eq!(get(&mut x.vm, boss.hp, "CurrentValue").unwrap(), Some(Value::Float(20.0)));
    assert_eq!(get(&mut x.vm, boss.pawn, "bInjured").unwrap(), Some(Value::Byte(1)));

    // bBossesRegenHealthOnReset = true -> boss enters reset, hitting OnReset NotPorted before any write.
    set(&mut x.vm, gi, "bBossesRegenHealthOnReset", Value::Bool(true)).unwrap();
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_reset_ai, Some(gi), vec![]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
    ));
    assert_eq!(counters(&x.vm), before);

    // Clear the OnReset provider -> boss resets normally when bBossesRegenHealthOnReset = true.
    set(&mut x.vm, boss.ai_def, "BehaviorProviderDefinition", Value::Object(None)).unwrap();
    x.vm.call(x.f_reset_ai, Some(gi), vec![]).unwrap();
    assert_eq!(get(&mut x.vm, boss.hp, "CurrentValue").unwrap(), Some(Value::Float(100.0)));
    assert_eq!(get(&mut x.vm, boss.sp, "CurrentValue").unwrap(), Some(Value::Float(50.0)));
    assert_eq!(get(&mut x.vm, boss.pawn, "bInjured").unwrap(), Some(Value::Byte(0)));
}

/// §5 ResetAI item 5: `AIDef.bHealOnReset = false` skips healing while `AIDef.OnReset` still runs.
#[test]
fn reset_ai_heal_on_reset_false_skips_heal_but_still_checks_on_reset() {
    let mut x = fx(ParityMode::Off);
    let gi = make(&mut x.vm, x.game_info, "GI");
    let ai = make_damaged_ai(&mut x, "NoHeal", false, false, false);
    targetable_list(&mut x.vm).unwrap().borrow_mut().register(ai.pawn);

    // Without OnReset sequences -> no heal, 0 writes.
    let before = counters(&x.vm);
    x.vm.call(x.f_reset_ai, Some(gi), vec![]).unwrap();
    assert_eq!(counters(&x.vm), before);
    assert_eq!(get(&mut x.vm, ai.hp, "CurrentValue").unwrap(), Some(Value::Float(20.0)));
    assert_eq!(get(&mut x.vm, ai.sp, "CurrentValue").unwrap(), Some(Value::Float(5.0)));
    assert_eq!(get(&mut x.vm, ai.pawn, "bInjured").unwrap(), Some(Value::Byte(1)));
    assert_eq!(get(&mut x.vm, ai.sc, "bStatusEffectsCleared").unwrap(), Some(Value::Bool(false)));

    // With an OnReset sequence -> still reaches AIDef.OnReset preflight refusal (NotPorted), 0 writes.
    let prov = make_provider_with_event(&mut x, "OnResetProv", "OnReset");
    set(&mut x.vm, ai.ai_def, "BehaviorProviderDefinition", Value::Object(Some(prov))).unwrap();
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_reset_ai, Some(gi), vec![]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
    ));
    assert_eq!(counters(&x.vm), before);
}

/// ShieldResourcePool primed-state mapping (`0..=6`) and preflight `NotPorted` on toggle before any write.
#[test]
fn shield_primed_mechanism_table_and_reset_ai_preflight_toggle_refusal() {
    // Pure mapping across all 7 EShieldPrimeMechanism values + unknown byte.
    assert!(!compute_shield_primed(0, 50.0, 0.0, 50.0, true));
    assert!(compute_shield_primed(1, 50.0, 0.0, 50.0, false));
    assert!(!compute_shield_primed(1, 49.0, 0.0, 50.0, true));
    assert!(compute_shield_primed(2, 0.0, 0.0, 50.0, true));
    assert!(compute_shield_primed(2, 25.0, 0.0, 50.0, false));
    assert!(!compute_shield_primed(2, 25.0, 0.0, 50.0, true));
    assert!(compute_shield_primed(3, 0.0, 0.0, 50.0, false));
    assert!(!compute_shield_primed(3, 1.0, 0.0, 50.0, false));
    assert!(compute_shield_primed(4, 0.0, 0.0, 50.0, false));
    assert!(compute_shield_primed(5, 1.0, 0.0, 50.0, false));
    assert!(!compute_shield_primed(5, 0.0, 0.0, 50.0, true));
    assert!(compute_shield_primed(6, 1.0, 0.0, 50.0, true));
    assert!(!compute_shield_primed(6, 1.0, 0.0, 50.0, false));
    assert!(!compute_shield_primed(99, 50.0, 0.0, 50.0, true));

    let mut x = fx(ParityMode::Off);
    let gi = make(&mut x.vm, x.game_info, "GI");
    let first = make_damaged_ai(&mut x, "First", false, true, false);
    let second = make_damaged_ai(&mut x, "SecondShield", false, true, false);

    // Equip a WillowShield on `second` with SPM_PrimeOnFull (1) and bPrimed = false.
    let shield = make(&mut x.vm, x.willow_shield, "AmpShield");
    let sdef = make(&mut x.vm, x.shield_def, "AmpDef");
    set(&mut x.vm, sdef, "ShieldPrimeMechanism", Value::Byte(1)).unwrap();
    set(&mut x.vm, shield, "bPrimed", Value::Bool(false)).unwrap();
    set(&mut x.vm, shield, "ShieldDef", Value::Object(Some(sdef))).unwrap();
    set(&mut x.vm, second.sp, "AssociatedProvider", Value::Object(Some(second.mind))).unwrap();
    let p_eq = x.vm.space.prop(x.willow_ai_pawn, "EquippedItems").unwrap();
    x.vm.space
        .write(second.pawn, PropAddr::element(p_eq, 0), Value::Object(Some(shield)))
        .unwrap();

    let tl = targetable_list(&mut x.vm).unwrap();
    tl.borrow_mut().register(first.pawn);
    tl.borrow_mut().register(second.pawn);

    // 1. With `Definition == None` on the shield pool, ShieldResourcePool.OnValueChanged skips priming (no toggle
    //    refusal) and refills both pawns cleanly (r1 finding 2).
    x.vm.call(x.f_reset_ai, Some(gi), vec![]).unwrap();
    assert_eq!(get(&mut x.vm, first.hp, "CurrentValue").unwrap(), Some(Value::Float(100.0)));
    assert_eq!(get(&mut x.vm, second.sp, "CurrentValue").unwrap(), Some(Value::Float(50.0)));

    // Reset damage & attach a non-None Definition on `second.sp` -> now refill toggles bPrimed and refuses in preflight
    // BEFORE touching `first`!
    set(&mut x.vm, first.hp, "CurrentValue", Value::Float(20.0)).unwrap();
    set(&mut x.vm, second.sp, "CurrentValue", Value::Float(5.0)).unwrap();
    let res = make(&mut x.vm, x.resource_def, "ShieldResource");
    let pdef = make(&mut x.vm, x.pool_def, "ShieldPoolDef");
    set(&mut x.vm, pdef, "Resource", Value::Object(Some(res))).unwrap();
    set(&mut x.vm, second.sp, "Definition", Value::Object(Some(pdef))).unwrap();

    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_reset_ai, Some(gi), vec![]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
    ));
    assert_eq!(counters(&x.vm), before);
    assert_eq!(get(&mut x.vm, first.hp, "CurrentValue").unwrap(), Some(Value::Float(20.0)));

    // 2. With `bIntegerOnlyUpdates = true` and a fractional `MaxValue = 50.5`, the stored `CurrentValue` truncates to
    //    `50.0` while effective `MaxValue` remains `50.5`, so `SPM_PrimeOnFull` (`50.0 == 50.5`) stays `false` (no
    //    toggle -> commits cleanly, recording `RateRemainder = 0.5`; r1 finding 2).
    set(&mut x.vm, res, "bIntegerOnlyUpdates", Value::Bool(true)).unwrap();
    set(&mut x.vm, second.sp, "MaxValue", Value::Float(50.5)).unwrap();
    x.vm.call(x.f_reset_ai, Some(gi), vec![]).unwrap();
    assert_eq!(get(&mut x.vm, second.sp, "CurrentValue").unwrap(), Some(Value::Float(50.0)));
    assert_eq!(get(&mut x.vm, second.sp, "RateRemainder").unwrap(), Some(Value::Float(0.5)));

    // 3. With non-fractional `MaxValue = 50.0` and `bPrimed` already `true` (no toggle), ResetAI commits cleanly.
    set(&mut x.vm, res, "bIntegerOnlyUpdates", Value::Bool(false)).unwrap();
    set(&mut x.vm, second.sp, "MaxValue", Value::Float(50.0)).unwrap();
    set(&mut x.vm, second.sp, "CurrentValue", Value::Float(5.0)).unwrap();
    set(&mut x.vm, first.hp, "CurrentValue", Value::Float(20.0)).unwrap();
    set(&mut x.vm, shield, "bPrimed", Value::Bool(true)).unwrap();
    x.vm.call(x.f_reset_ai, Some(gi), vec![]).unwrap();
    assert_eq!(get(&mut x.vm, first.hp, "CurrentValue").unwrap(), Some(Value::Float(100.0)));
    assert_eq!(get(&mut x.vm, second.sp, "CurrentValue").unwrap(), Some(Value::Float(50.0)));
}

/// §5 ResetAI item 6: every preflight refusal fires BEFORE any write (including leaving a prior valid entry untouched).
#[test]
fn reset_ai_preflight_refusals_leave_prior_entries_untouched() {
    let mut x = fx(ParityMode::Off);
    let gi = make(&mut x.vm, x.game_info, "GI");
    let good = make_damaged_ai(&mut x, "Good", false, true, false);
    let tl = targetable_list(&mut x.vm).unwrap();

    // 1. Unloaded entry -> NotRead, 0 writes.
    let unloaded_ai = stand_in(&mut x.vm, x.willow_ai_pawn, "UnloadedAI");
    tl.borrow_mut().clear();
    tl.borrow_mut().register(good.pawn);
    tl.borrow_mut().register(unloaded_ai);
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_reset_ai, Some(gi), vec![]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert_eq!(counters(&x.vm), before);

    // 2. Non-WillowPawn IHealable (WillowVehicle) -> NotRead, 0 writes.
    let veh = make(&mut x.vm, x.willow_vehicle, "Runner");
    tl.borrow_mut().clear();
    tl.borrow_mut().register(good.pawn);
    tl.borrow_mut().register(veh);
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_reset_ai, Some(gi), vec![]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert_eq!(counters(&x.vm), before);

    // 3. Unloaded MyWillowMind -> NotRead, 0 writes.
    let bad_mind_ai = make_damaged_ai(&mut x, "BadMind", false, true, false);
    let unloaded_mind = stand_in(&mut x.vm, x.willow_mind, "UnloadedMind");
    set(&mut x.vm, bad_mind_ai.pawn, "Controller", Value::Object(None)).unwrap();
    set(&mut x.vm, bad_mind_ai.pawn, "MyWillowMind", Value::Object(Some(unloaded_mind))).unwrap();
    tl.borrow_mut().clear();
    tl.borrow_mut().register(good.pawn);
    tl.borrow_mut().register(bad_mind_ai.pawn);
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_reset_ai, Some(gi), vec![]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert_eq!(counters(&x.vm), before);

    // 4. Unloaded AIDef -> NotRead, 0 writes.
    let bad_def_ai = make_damaged_ai(&mut x, "BadDef", false, true, false);
    let unloaded_def = stand_in(&mut x.vm, x.ai_def, "UnloadedDef");
    set(&mut x.vm, bad_def_ai.ai_comp, "AIDef", Value::Object(Some(unloaded_def))).unwrap();
    tl.borrow_mut().clear();
    tl.borrow_mut().register(good.pawn);
    tl.borrow_mut().register(bad_def_ai.pawn);
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_reset_ai, Some(gi), vec![]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert_eq!(counters(&x.vm), before);

    // 5. Non-None DrivenVehicle -> NotRead, 0 writes.
    let veh_ai = make_damaged_ai(&mut x, "Driver", false, true, false);
    set(&mut x.vm, veh_ai.pawn, "DrivenVehicle", Value::Object(Some(veh))).unwrap();
    tl.borrow_mut().clear();
    tl.borrow_mut().register(good.pawn);
    tl.borrow_mut().register(veh_ai.pawn);
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_reset_ai, Some(gi), vec![]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert_eq!(counters(&x.vm), before);

    // 6. Non-empty ActiveEmitters on StatusEffectComp -> NotRead, 0 writes (hub ruling 2026-12-04-13).
    let status_ai = make_damaged_ai(&mut x, "Burning", false, true, false);
    set(&mut x.vm, status_ai.sc, "ActiveEmitters", Value::array(vec![Value::Int(1)])).unwrap();
    tl.borrow_mut().clear();
    tl.borrow_mut().register(good.pawn);
    tl.borrow_mut().register(status_ai.pawn);
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_reset_ai, Some(gi), vec![]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert_eq!(counters(&x.vm), before);

    // 7. Non-finite MaxValue -> VmError::Script, 0 writes.
    let nan_ai = make_damaged_ai(&mut x, "NaN", false, true, false);
    set(&mut x.vm, nan_ai.hp, "MaxValue", Value::Float(f32::NAN)).unwrap();
    tl.borrow_mut().clear();
    tl.borrow_mut().register(good.pawn);
    tl.borrow_mut().register(nan_ai.pawn);
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_reset_ai, Some(gi), vec![]),
        Err(VmError::Script { .. })
    ));
    assert_eq!(counters(&x.vm), before);

    // 8. Unknown pool class hook (Test.UnknownResourcePool) -> NotRead, 0 writes.
    let unk_ai = make_damaged_ai(&mut x, "UnkPool", false, true, false);
    let pm = make(&mut x.vm, x.pool_manager, "UnkPM");
    let unk_cls = x.unknown_pool;
    let (_, unk_ref) = attach_pool(&mut x, pm, 0, 1, unk_cls, "XP", 0.0, 100.0, 10.0, true);
    set(&mut x.vm, unk_ai.pawn, "HealthPool", unk_ref).unwrap();
    tl.borrow_mut().clear();
    tl.borrow_mut().register(good.pawn);
    tl.borrow_mut().register(unk_ai.pawn);
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_reset_ai, Some(gi), vec![]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert_eq!(counters(&x.vm), before);

    // Confirm `good` was never touched by any of the 8 refusals.
    assert_eq!(get(&mut x.vm, good.hp, "CurrentValue").unwrap(), Some(Value::Float(20.0)));
    assert_eq!(get(&mut x.vm, good.pawn, "bInjured").unwrap(), Some(Value::Byte(1)));
}

/// Standalone IHealable natives, Off harness_register_targetable logging, and Reference completely unchanged (§5 item 7).
#[test]
fn standalone_healable_natives_harness_registration_and_reference_unchanged() {
    let mut x = fx(ParityMode::Off);
    let ai = make_damaged_ai(&mut x, "Solo", false, true, false);

    // Harness registration in Off: idempotent, logs once.
    harness_register_targetable(&mut x.vm, ai.pawn).unwrap();
    harness_register_targetable(&mut x.vm, ai.pawn).unwrap();
    let expected_line = targetable_register_line(&x.vm, ai.pawn);
    assert_eq!(x.vm.log.iter().filter(|l| **l == expected_line).count(), 1);
    assert_eq!(targetable_list(&mut x.vm).unwrap().borrow().entries(), &[Some(ai.pawn)]);

    // Standalone IHealable calls.
    x.vm.call(x.f_ai_life, Some(ai.pawn), vec![]).unwrap();
    assert_eq!(get(&mut x.vm, ai.hp, "CurrentValue").unwrap(), Some(Value::Float(100.0)));
    assert_eq!(get(&mut x.vm, ai.pawn, "bInjured").unwrap(), Some(Value::Byte(0)));
    assert_eq!(get(&mut x.vm, ai.hr, "HitRegionDamageList").unwrap(), Some(Value::array(vec![])));

    x.vm.call(x.f_wp_shields, Some(ai.pawn), vec![]).unwrap();
    assert_eq!(get(&mut x.vm, ai.sp, "CurrentValue").unwrap(), Some(Value::Float(50.0)));

    x.vm.call(x.f_ai_remove_status, Some(ai.pawn), vec![]).unwrap();
    assert_eq!(get(&mut x.vm, ai.sc, "bStatusEffectsCleared").unwrap(), Some(Value::Bool(true)));

    // Reference mode: binds none of the 10 natives, and harness_register_targetable is a no-op with no log.
    let mut r = fx(ParityMode::Reference);
    for f in [
        r.f_reset_ai,
        r.f_wp_life,
        r.f_ai_life,
        r.f_wp_shields,
        r.f_wp_remove_status,
        r.f_ai_remove_status,
        r.f_clear_den_stats,
        r.f_sc_remove_den_stat,
        r.f_ai_remove_den_stat,
        r.f_translate,
    ] {
        assert!(!r.vm.is_bound(f));
    }
    let ref_ai = make(&mut r.vm, r.willow_ai_pawn, "RefAI");
    harness_register_targetable(&mut r.vm, ref_ai).unwrap();
    assert!(r.vm.service::<TargetableList>().is_none());
    assert!(r.vm.log.is_empty());
}

// ===============================================================================================================
// ClearDenStats / RemoveDenStat / TranslateToDenStat tests (§5 items 1–7)
// ===============================================================================================================

/// §5 ClearDenStats items 1–3: empty ActiveStatusEffects, non-WillowAIPawn Owner, missing mind / master / den.
#[test]
fn clear_den_stats_empty_non_ai_owner_and_unresolved_den_are_noops() {
    let mut x = fx(ParityMode::Off);
    let sc = make(&mut x.vm, x.status_comp, "SC");
    let fire = make(&mut x.vm, x.status_effect_def, "Fire");
    set(&mut x.vm, fire, "StatusEffectType", Value::Byte(1)).unwrap();

    // 1. Empty ActiveStatusEffects -> no-op, 0 writes.
    let before = counters(&x.vm);
    x.vm.call(x.f_clear_den_stats, Some(sc), vec![]).unwrap();
    assert_eq!(counters(&x.vm), before);

    // 2. Non-empty ActiveStatusEffects on WillowPlayerPawn (non-WillowAIPawn Owner) -> no-op, 0 writes.
    let player = make(&mut x.vm, x.willow_player_pawn, "Maya");
    let active = make_active_effect(&mut x, Some(fire));
    set(&mut x.vm, sc, "ActiveStatusEffects", Value::array(vec![active])).unwrap();
    set(&mut x.vm, sc, "Owner", Value::Object(Some(player))).unwrap();
    let before = counters(&x.vm);
    x.vm.call(x.f_clear_den_stats, Some(sc), vec![]).unwrap();
    assert_eq!(counters(&x.vm), before);

    // 3a. WillowAIPawn with MyWillowMind == None -> no-op, 0 writes.
    let ai = make(&mut x.vm, x.willow_ai_pawn, "AI");
    set(&mut x.vm, sc, "Owner", Value::Object(Some(ai))).unwrap();
    let before = counters(&x.vm);
    x.vm.call(x.f_clear_den_stats, Some(sc), vec![]).unwrap();
    assert_eq!(counters(&x.vm), before);

    // 3b. WillowAIPawn with mind, but no PopulationMaster installed -> no-op, 0 writes.
    let mind = make(&mut x.vm, x.willow_mind, "Mind");
    set(&mut x.vm, mind, "PopulationOpportunityIndex", Value::Int(7)).unwrap();
    set(&mut x.vm, ai, "MyWillowMind", Value::Object(Some(mind))).unwrap();
    let before = counters(&x.vm);
    x.vm.call(x.f_clear_den_stats, Some(sc), vec![]).unwrap();
    assert_eq!(counters(&x.vm), before);

    // 3c. PopulationMaster installed, index points to non-den PopulationOpportunity -> no-op, 0 writes.
    let opp = make(&mut x.vm, x.pop_opp, "PlainOpp");
    population_master(&mut x.vm).unwrap().borrow_mut().set_opportunity(7, opp);
    let before = counters(&x.vm);
    x.vm.call(x.f_clear_den_stats, Some(sc), vec![]).unwrap();
    assert_eq!(counters(&x.vm), before);
}

/// §5 ClearDenStats item 4: duplicate type dedup, one-hop SharedThreatDens, 2nd-hop untouched, self & mutual cycle safe.
#[test]
fn clear_den_stats_deduplicates_types_and_propagates_strictly_one_hop() {
    let mut x = fx(ParityMode::Off);
    let sc = make(&mut x.vm, x.status_comp, "SC");
    let ai = make(&mut x.vm, x.willow_ai_pawn, "AI");
    let mind = make(&mut x.vm, x.willow_mind, "Mind");
    set(&mut x.vm, mind, "PopulationOpportunityIndex", Value::Int(1)).unwrap();
    set(&mut x.vm, ai, "MyWillowMind", Value::Object(Some(mind))).unwrap();
    set(&mut x.vm, sc, "Owner", Value::Object(Some(ai))).unwrap();

    let fire = make(&mut x.vm, x.status_effect_def, "Fire");
    set(&mut x.vm, fire, "StatusEffectType", Value::Byte(1)).unwrap(); // Ignite -> DenStat_OnFire (2)
    let corr = make(&mut x.vm, x.status_effect_def, "Corrosive");
    set(&mut x.vm, corr, "StatusEffectType", Value::Byte(2)).unwrap(); // Corrosive -> DenStat_Corrosive (3)

    // Two Ignite entries + one None entry + one Corrosive entry.
    let e1 = make_active_effect(&mut x, Some(fire));
    let e2 = make_active_effect(&mut x, Some(fire));
    let e_none = make_active_effect(&mut x, None);
    let e3 = make_active_effect(&mut x, Some(corr));
    set(&mut x.vm, sc, "ActiveStatusEffects", Value::array(vec![e1, e2, e_none, e3])).unwrap();

    let primary = make(&mut x.vm, x.pop_den, "PrimaryDen");
    let shared_1 = make(&mut x.vm, x.pop_den, "Shared1");
    let shared_2 = make(&mut x.vm, x.pop_den, "Shared2Hop");
    let shared_corr = make(&mut x.vm, x.pop_den, "SharedCorrosive");

    set(&mut x.vm, primary, "TrackedStat", Value::Byte(2)).unwrap();
    set(&mut x.vm, primary, "StatValue", Value::Int(3)).unwrap();
    set(&mut x.vm, shared_1, "TrackedStat", Value::Byte(2)).unwrap();
    set(&mut x.vm, shared_1, "StatValue", Value::Int(5)).unwrap();
    set(&mut x.vm, shared_2, "TrackedStat", Value::Byte(2)).unwrap();
    set(&mut x.vm, shared_2, "StatValue", Value::Int(7)).unwrap();
    set(&mut x.vm, shared_corr, "TrackedStat", Value::Byte(3)).unwrap();
    set(&mut x.vm, shared_corr, "StatValue", Value::Int(4)).unwrap();

    // primary -> [primary (self), shared_1, None, shared_corr]; shared_1 -> [primary (mutual cycle), shared_2 (2nd hop)]
    set(
        &mut x.vm,
        primary,
        "SharedThreatDens",
        Value::array(vec![
            Value::Object(Some(primary)),
            Value::Object(Some(shared_1)),
            Value::Object(None),
            Value::Object(Some(shared_corr)),
        ]),
    )
    .unwrap();
    set(
        &mut x.vm,
        shared_1,
        "SharedThreatDens",
        Value::array(vec![Value::Object(Some(primary)), Value::Object(Some(shared_2))]),
    )
    .unwrap();

    population_master(&mut x.vm)
        .unwrap()
        .borrow_mut()
        .set_opportunity(1, primary);

    x.vm.call(x.f_clear_den_stats, Some(sc), vec![]).unwrap();

    assert_eq!(get(&mut x.vm, primary, "StatValue").unwrap(), Some(Value::Int(2)));
    assert_eq!(get(&mut x.vm, shared_1, "StatValue").unwrap(), Some(Value::Int(4)));
    assert_eq!(get(&mut x.vm, shared_2, "StatValue").unwrap(), Some(Value::Int(7)));
    assert_eq!(get(&mut x.vm, shared_corr, "StatValue").unwrap(), Some(Value::Int(3)));
}

/// §5 ClearDenStats item 5: `STATUS_EFFECT_Unknown` (0) translates to `DenStat_None` (0) and never decrements `TrackedStat == 0`.
#[test]
fn clear_den_stats_skips_status_effect_unknown_even_when_den_tracks_zero() {
    let mut x = fx(ParityMode::Off);
    let sc = make(&mut x.vm, x.status_comp, "SC");
    let ai = make(&mut x.vm, x.willow_ai_pawn, "AI");
    let mind = make(&mut x.vm, x.willow_mind, "Mind");
    set(&mut x.vm, mind, "PopulationOpportunityIndex", Value::Int(0)).unwrap();
    set(&mut x.vm, ai, "MyWillowMind", Value::Object(Some(mind))).unwrap();
    set(&mut x.vm, sc, "Owner", Value::Object(Some(ai))).unwrap();

    let unknown = make(&mut x.vm, x.status_effect_def, "Unknown");
    set(&mut x.vm, unknown, "StatusEffectType", Value::Byte(0)).unwrap();
    let e = make_active_effect(&mut x, Some(unknown));
    set(&mut x.vm, sc, "ActiveStatusEffects", Value::array(vec![e])).unwrap();

    let den = make(&mut x.vm, x.pop_den, "ZeroDen");
    set(&mut x.vm, den, "TrackedStat", Value::Byte(0)).unwrap();
    set(&mut x.vm, den, "StatValue", Value::Int(3)).unwrap();
    population_master(&mut x.vm).unwrap().borrow_mut().set_opportunity(0, den);

    let before = counters(&x.vm);
    x.vm.call(x.f_clear_den_stats, Some(sc), vec![]).unwrap();
    assert_eq!(counters(&x.vm), before);
    assert_eq!(get(&mut x.vm, den, "StatValue").unwrap(), Some(Value::Int(3)));
}

/// §5 ClearDenStats item 6a: `PopulationAspect.DenStatRemoved(Pawn)` fires in exact order on shared + primary
/// `Aspect` and `Aspects`, and a mid-commit `NotYet` carries the partial-writes mark.
#[test]
fn clear_den_stats_dispatches_den_stat_removed_on_aspects_and_marks_partial_writes() {
    let mut x = fx(ParityMode::Off);
    let sc = make(&mut x.vm, x.status_comp, "SC");
    let ai = make(&mut x.vm, x.willow_ai_pawn, "AI");
    let mind = make(&mut x.vm, x.willow_mind, "Mind");
    set(&mut x.vm, mind, "PopulationOpportunityIndex", Value::Int(2)).unwrap();
    set(&mut x.vm, ai, "MyWillowMind", Value::Object(Some(mind))).unwrap();
    set(&mut x.vm, sc, "Owner", Value::Object(Some(ai))).unwrap();

    let shock = make(&mut x.vm, x.status_effect_def, "Shock");
    set(&mut x.vm, shock, "StatusEffectType", Value::Byte(3)).unwrap(); // Shock -> DenStat_Shocked (4)
    let e = make_active_effect(&mut x, Some(shock));
    set(&mut x.vm, sc, "ActiveStatusEffects", Value::array(vec![e])).unwrap();

    let primary = make(&mut x.vm, x.pop_den, "PrimaryDen");
    let shared = make(&mut x.vm, x.pop_den, "SharedDen");
    let a_primary_single = make(&mut x.vm, x.aspect_recording, "AspPrimarySingle");
    let a_primary_list = make(&mut x.vm, x.aspect_recording, "AspPrimaryList");
    let a_quiet = make(&mut x.vm, x.aspect_quiet, "AspQuiet");
    let a_shared = make(&mut x.vm, x.aspect_recording, "AspShared");

    set(&mut x.vm, primary, "TrackedStat", Value::Byte(4)).unwrap();
    set(&mut x.vm, primary, "StatValue", Value::Int(2)).unwrap();
    set(&mut x.vm, primary, "Aspect", Value::Object(Some(a_primary_single))).unwrap();
    set(
        &mut x.vm,
        primary,
        "Aspects",
        Value::array(vec![
            Value::Object(Some(a_primary_list)),
            Value::Object(None),
            Value::Object(Some(a_quiet)),
        ]),
    )
    .unwrap();
    set(
        &mut x.vm,
        primary,
        "SharedThreatDens",
        Value::array(vec![Value::Object(Some(shared))]),
    )
    .unwrap();

    set(&mut x.vm, shared, "TrackedStat", Value::Byte(4)).unwrap();
    set(&mut x.vm, shared, "StatValue", Value::Int(6)).unwrap();
    set(&mut x.vm, shared, "Aspect", Value::Object(Some(a_shared))).unwrap();

    population_master(&mut x.vm)
        .unwrap()
        .borrow_mut()
        .set_opportunity(2, primary);

    x.vm.call(x.f_clear_den_stats, Some(sc), vec![]).unwrap();

    assert_eq!(get(&mut x.vm, primary, "StatValue").unwrap(), Some(Value::Int(1)));
    assert_eq!(get(&mut x.vm, shared, "StatValue").unwrap(), Some(Value::Int(5)));
    assert_eq!(
        *x.aspect_calls.borrow(),
        vec![
            (a_shared, Some(ai)),
            (a_primary_single, Some(ai)),
            (a_primary_list, Some(ai)),
        ]
    );

    // Put a stopping aspect on `primary` -> StatValue decrements first, then `DenStatRemoved` returns NotYet ->
    // escaping NotYet must carry "stopped after partial writes" with its kind preserved!
    let a_stop = make(&mut x.vm, x.aspect_stopping, "AspStop");
    set(&mut x.vm, primary, "Aspect", Value::Object(Some(a_stop))).unwrap();
    set(&mut x.vm, primary, "Aspects", Value::array(vec![])).unwrap();
    let err = x.vm.call(x.f_clear_den_stats, Some(sc), vec![]).unwrap_err();
    match err {
        VmError::NotYet(n) => {
            assert_eq!(n.missing, Missing::NotPorted);
            assert!(
                n.what.starts_with("stopped after partial writes"),
                "expected partial-writes prefix, got: {}",
                n.what
            );
        }
        other => panic!("expected NotYet after partial writes, got: {other:?}"),
    }
    assert_eq!(get(&mut x.vm, primary, "StatValue").unwrap(), Some(Value::Int(0)));
}

/// §5 ClearDenStats item 6b: preflight refusals (unloaded objects, mistyped/fixed-array fields, i32::MIN underflow)
/// all fire with 0 writes.
#[test]
fn clear_den_stats_preflight_refusals_and_underflow_leave_heap_untouched() {
    let mut x = fx(ParityMode::Off);
    let sc = make(&mut x.vm, x.status_comp, "SC");
    let ai = make(&mut x.vm, x.willow_ai_pawn, "AI");
    let mind = make(&mut x.vm, x.willow_mind, "Mind");
    let fire = make(&mut x.vm, x.status_effect_def, "Fire");
    set(&mut x.vm, fire, "StatusEffectType", Value::Byte(1)).unwrap();
    set(&mut x.vm, mind, "PopulationOpportunityIndex", Value::Int(3)).unwrap();
    set(&mut x.vm, ai, "MyWillowMind", Value::Object(Some(mind))).unwrap();
    set(&mut x.vm, sc, "Owner", Value::Object(Some(ai))).unwrap();

    let primary = make(&mut x.vm, x.pop_den, "Primary");
    let shared = make(&mut x.vm, x.pop_den, "Shared");
    set(&mut x.vm, primary, "TrackedStat", Value::Byte(2)).unwrap();
    set(&mut x.vm, primary, "StatValue", Value::Int(5)).unwrap();
    set(&mut x.vm, shared, "TrackedStat", Value::Byte(2)).unwrap();
    set(&mut x.vm, shared, "StatValue", Value::Int(5)).unwrap();
    population_master(&mut x.vm)
        .unwrap()
        .borrow_mut()
        .set_opportunity(3, primary);

    // 1. Unloaded StatusEffectDefinition -> NotRead, 0 writes.
    let unloaded_def = stand_in(&mut x.vm, x.status_effect_def, "UnloadedDef");
    let e_unloaded = make_active_effect(&mut x, Some(unloaded_def));
    set(&mut x.vm, sc, "ActiveStatusEffects", Value::array(vec![e_unloaded])).unwrap();
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_clear_den_stats, Some(sc), vec![]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert_eq!(counters(&x.vm), before);

    // Restore valid active effect.
    let e_fire = make_active_effect(&mut x, Some(fire));
    set(&mut x.vm, sc, "ActiveStatusEffects", Value::array(vec![e_fire])).unwrap();

    // 2. Unloaded shared den -> NotRead, 0 writes.
    let unloaded_den = stand_in(&mut x.vm, x.pop_den, "UnloadedDen");
    set(
        &mut x.vm,
        primary,
        "SharedThreatDens",
        Value::array(vec![Value::Object(Some(shared)), Value::Object(Some(unloaded_den))]),
    )
    .unwrap();
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_clear_den_stats, Some(sc), vec![]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert_eq!(counters(&x.vm), before);

    // 3. Unloaded Aspect -> NotRead, 0 writes.
    let unloaded_asp = stand_in(&mut x.vm, x.aspect_quiet, "UnloadedAsp");
    set(
        &mut x.vm,
        primary,
        "SharedThreatDens",
        Value::array(vec![Value::Object(Some(shared))]),
    )
    .unwrap();
    set(&mut x.vm, primary, "Aspect", Value::Object(Some(unloaded_asp))).unwrap();
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_clear_den_stats, Some(sc), vec![]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert_eq!(counters(&x.vm), before);
    set(&mut x.vm, primary, "Aspect", Value::Object(None)).unwrap();

    // 4. i32::MIN underflow on primary den -> VmError::Script, 0 writes (shared den stays 5!).
    set(&mut x.vm, primary, "StatValue", Value::Int(i32::MIN)).unwrap();
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_clear_den_stats, Some(sc), vec![]),
        Err(VmError::Script { .. })
    ));
    assert_eq!(counters(&x.vm), before);
    assert_eq!(get(&mut x.vm, shared, "StatValue").unwrap(), Some(Value::Int(5)));

    // 5. Mistyped / fixed-array (array_dim == 2) Owner -> VmError::Script, 0 writes.
    let obj_kind = PropKind::Object { class: x.object };
    let p_owner = decl_arr(&mut x.vm, "Owner", obj_kind, 2);
    let p_active = decl(
        &mut x.vm,
        "ActiveStatusEffects",
        PropKind::Array(Box::new(PropKind::Struct(x.active_effect_sid))),
    );
    let bad_sc_cls = def_class(&mut x.vm, "TestGame.BadStatusComp", x.object, vec![p_owner, p_active]);
    let bad_sc = make(&mut x.vm, bad_sc_cls, "BadSC");
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_clear_den_stats, Some(bad_sc), vec![]),
        Err(VmError::Script { .. })
    ));
    assert_eq!(counters(&x.vm), before);
}

/// Standalone `WillowAIPawn.TranslateToDenStat`, `StatusEffectsComponent.RemoveDenStat`, and `WillowAIPawn.RemoveDenStat`.
#[test]
fn standalone_translate_and_remove_den_stat_work() {
    let mut x = fx(ParityMode::Off);
    let ai = make(&mut x.vm, x.willow_ai_pawn, "AI");
    let mind = make(&mut x.vm, x.willow_mind, "Mind");
    let sc = make(&mut x.vm, x.status_comp, "SC");
    set(&mut x.vm, mind, "PopulationOpportunityIndex", Value::Int(9)).unwrap();
    set(&mut x.vm, ai, "MyWillowMind", Value::Object(Some(mind))).unwrap();
    set(&mut x.vm, sc, "Owner", Value::Object(Some(ai))).unwrap();

    // TranslateToDenStat mapping across 0..=8.
    let expected = [0u8, 2, 3, 4, 5, 6, 7, 0, 0];
    for (input, want) in expected.iter().enumerate() {
        let got = x
            .vm
            .call(x.f_translate, Some(ai), vec![Value::Byte(input as u8)])
            .unwrap();
        assert_eq!(got.ret, Value::Byte(*want));
    }

    let den = make(&mut x.vm, x.pop_den, "Den");
    set(&mut x.vm, den, "TrackedStat", Value::Byte(5)).unwrap(); // DenStat_Slagged
    set(&mut x.vm, den, "StatValue", Value::Int(4)).unwrap();
    population_master(&mut x.vm).unwrap().borrow_mut().set_opportunity(9, den);

    // StatusEffectsComponent.RemoveDenStat(4 [STATUS_EFFECT_Amp]) -> translates to 5 -> decrements 4 -> 3.
    x.vm.call(x.f_sc_remove_den_stat, Some(sc), vec![Value::Byte(4)])
        .unwrap();
    assert_eq!(get(&mut x.vm, den, "StatValue").unwrap(), Some(Value::Int(3)));

    // WillowAIPawn.RemoveDenStat(5 [DenStat_Slagged]) -> decrements 3 -> 2.
    x.vm.call(x.f_ai_remove_den_stat, Some(ai), vec![Value::Byte(5)])
        .unwrap();
    assert_eq!(get(&mut x.vm, den, "StatValue").unwrap(), Some(Value::Int(2)));
}

/// Unresolved interface table on a TargetableList entry refuses in preflight with typed `NotRead` (0 loads, 0 writes).
#[test]
fn reset_ai_refuses_unresolved_interface_table_without_loading() {
    let dir = temp_dir("unres_iface");
    let (core_bytes, willow_bytes, aspect_bytes) = build_synthetic_packages();
    let files = [
        ("Core.upk", core_bytes.as_slice()),
        ("WillowGame.upk", willow_bytes.as_slice()),
        ("TestAspectPkg.upk", aspect_bytes.as_slice()),
    ];
    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );

    // Load IHealable and WillowAIPawn, but intentionally do NOT call `resolve_interface_tables`.
    let _ihealable = vm.find_class("WillowGame.IHealable").unwrap();
    let pkg_actor = vm.find_class("WillowGame.Actor").unwrap();
    let pkg_wai = vm.find_class("WillowGame.WillowAIPawn").unwrap();
    let p_boss = decl(&mut vm, "bBossesRegenHealthOnReset", PropKind::Bool);
    let gi_cls = def_class(&mut vm, "WillowGame.WillowGameInfo", pkg_actor, vec![p_boss]);
    let f_reset = def_native(&mut vm, RESET_AI, gi_cls, &[], None);
    register(&mut vm).unwrap();

    let gi = make(&mut vm, gi_cls, "GI");
    let ai = make(&mut vm, pkg_wai, "UnresolvedAI");
    targetable_list(&mut vm).unwrap().borrow_mut().register(ai);

    let before = counters(&vm);
    assert!(matches!(
        vm.call(f_reset, Some(gi), vec![]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert_eq!(counters(&vm), before);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Production registration (`go_down::register`, without calling `reset_ai::register` directly) wires BOTH
/// `WillowGameInfo.ResetAI` and `StatusEffectsComponent.ClearDenStats` without shadowing from `links5_13_14` or
/// `bleed_natives`, and `EventData2` fixed-array `EventName` (`array_dim != 1`) is rejected as `VmError::Script`.
#[test]
fn go_down_register_wires_reset_ai_and_clear_den_stats_without_shadow() {
    let mut x = fx_with(ParityMode::Off, crate::go_down::register);

    // 1. `StatusEffectsComponent.ClearDenStats` through `go_down::register` decrements a live den on non-empty
    //    `ActiveStatusEffects` (proving `links5_13_14` does not shadow `reset_ai`).
    let ai = make(&mut x.vm, x.willow_ai_pawn, "ProdAI");
    let mind = make(&mut x.vm, x.willow_mind, "ProdMind");
    let sc = make(&mut x.vm, x.status_comp, "ProdSC");
    let ignite = make(&mut x.vm, x.status_effect_def, "ProdIgnite");
    set(&mut x.vm, ignite, "StatusEffectType", Value::Byte(1)).unwrap(); // STATUS_EFFECT_Ignite -> DenStat_OnFire (2)
    set(&mut x.vm, mind, "PopulationOpportunityIndex", Value::Int(11)).unwrap();
    set(&mut x.vm, ai, "MyWillowMind", Value::Object(Some(mind))).unwrap();
    set(&mut x.vm, sc, "Owner", Value::Object(Some(ai))).unwrap();
    let eff_row = make_active_effect(&mut x, Some(ignite));
    set(&mut x.vm, sc, "ActiveStatusEffects", Value::array(vec![eff_row])).unwrap();

    let den = make(&mut x.vm, x.pop_den, "ProdDen");
    set(&mut x.vm, den, "TrackedStat", Value::Byte(2)).unwrap(); // DenStat_OnFire
    set(&mut x.vm, den, "StatValue", Value::Int(3)).unwrap();
    population_master(&mut x.vm).unwrap().borrow_mut().set_opportunity(11, den);

    x.vm.call(x.f_clear_den_stats, Some(sc), vec![]).unwrap();
    assert_eq!(get(&mut x.vm, den, "StatValue").unwrap(), Some(Value::Int(2)));

    // 2. `WillowGameInfo.ResetAI` through `go_down::register` resets a damaged AI pawn.
    let d2 = make_damaged_ai(&mut x, "ProdResetAI", false, true, false);
    let gi = make(&mut x.vm, x.game_info, "ProdGI");
    targetable_list(&mut x.vm).unwrap().borrow_mut().register(d2.pawn);
    x.vm.call(x.f_reset_ai, Some(gi), vec![]).unwrap();
    assert_eq!(get(&mut x.vm, d2.hp, "CurrentValue").unwrap(), Some(Value::Float(100.0)));
    assert_eq!(get(&mut x.vm, d2.pawn, "bInjured").unwrap(), Some(Value::Byte(0)));

    // 3. Fixed-array `EventName` (`array_dim == 2`) in `BehaviorSequences.EventData2` refuses with `VmError::Script`.
    let bad_ev_prop = decl_arr(&mut x.vm, "EventName", PropKind::Name, 2);
    let bad_ev_sid = x
        .vm
        .space
        .classes
        .define_struct("Test.BadEventData", None, vec![bad_ev_prop])
        .unwrap();
    let bad_seq_prop = decl(
        &mut x.vm,
        "EventData2",
        PropKind::Array(Box::new(PropKind::Struct(bad_ev_sid))),
    );
    let bad_seq_sid = x
        .vm
        .space
        .classes
        .define_struct("Test.BadSeq", None, vec![bad_seq_prop])
        .unwrap();
    let bad_prov_prop = decl(
        &mut x.vm,
        "BehaviorSequences",
        PropKind::Array(Box::new(PropKind::Struct(bad_seq_sid))),
    );
    let bad_prov_cls = def_class(&mut x.vm, "Test.BadEventProvider", x.object, vec![bad_prov_prop]);
    let bad_prov = make(&mut x.vm, bad_prov_cls, "BadProv");
    let ev_val = x.vm.space.classes.struct_defaults(bad_ev_sid).unwrap();
    let mut seq_val = x.vm.space.classes.struct_defaults(bad_seq_sid).unwrap();
    if let Some(sv) = seq_val.struct_mut() {
        sv.fields[0] = Value::array(vec![ev_val]);
    }
    set(&mut x.vm, bad_prov, "BehaviorSequences", Value::array(vec![seq_val])).unwrap();
    let err = provider_has_on_reset(&x.vm, bad_prov, "test").unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "expected Script error, got {err:?}");
}

/// Review r1 (#836, finding 1): resource pools declaring `MinValue`, `MaxValue`, and `CurrentValue` as
/// `PropKind::FloatAttribute` (the cooked `ResourcePool` layout) heal cleanly in `ResetAI`, `FullyReplenishLife`, and
/// `FullyReplenishShields`.
#[test]
fn float_attribute_resource_pools_heal_cleanly() {
    let mut x = fx(ParityMode::Off);
    let obj_kind = PropKind::Object { class: x.object };
    let attr_pool_props = vec![
        decl(&mut x.vm, "PoolGUID", PropKind::Byte { enum_: None }),
        decl(&mut x.vm, "bIsAuthoritative", PropKind::Bool),
        decl(&mut x.vm, "Definition", obj_kind.clone()),
        decl(&mut x.vm, "MinValue", PropKind::FloatAttribute),
        decl(&mut x.vm, "MaxValue", PropKind::FloatAttribute),
        decl(&mut x.vm, "CurrentValue", PropKind::FloatAttribute),
        decl(&mut x.vm, "PoolIdleDelayStartTime", PropKind::Float),
        decl(&mut x.vm, "bHasPoolBeenFullSinceLastBeingDepleted", PropKind::Bool),
        decl(&mut x.vm, "AssociatedProvider", obj_kind),
    ];
    let attr_base = def_class(&mut x.vm, "Test.AttrPoolBase", x.object, attr_pool_props);
    let attr_hp_cls = def_class(&mut x.vm, "Test.HealthResourcePool", attr_base, vec![]);
    let attr_sp_cls = def_class(&mut x.vm, "Test.ShieldResourcePool", attr_base, vec![]);

    let ai = make_damaged_ai(&mut x, "AttrAI", false, true, false);
    let mgr = make(&mut x.vm, x.pool_manager, "AttrPM");
    let (hp_attr, hp_ref) = attach_pool(&mut x, mgr, 0, 11, attr_hp_cls, "AttrHP", 0.0, 125.0, 35.0, true);
    let (sp_attr, sp_ref) = attach_pool(&mut x, mgr, 1, 12, attr_sp_cls, "AttrSP", 0.0, 80.0, 15.0, true);
    set(&mut x.vm, ai.pawn, "HealthPool", hp_ref).unwrap();
    set(&mut x.vm, ai.pawn, "ShieldArmor", sp_ref).unwrap();

    // Standalone FullyReplenishLife + FullyReplenishShields work on FloatAttribute pools.
    x.vm.call(x.f_ai_life, Some(ai.pawn), vec![]).unwrap();
    x.vm.call(x.f_wp_shields, Some(ai.pawn), vec![]).unwrap();
    assert_eq!(get(&mut x.vm, hp_attr, "CurrentValue").unwrap(), Some(Value::Float(125.0)));
    assert_eq!(get(&mut x.vm, sp_attr, "CurrentValue").unwrap(), Some(Value::Float(80.0)));

    // ResetAI also refills FloatAttribute pools cleanly.
    set(&mut x.vm, hp_attr, "CurrentValue", Value::Float(10.0)).unwrap();
    set(&mut x.vm, sp_attr, "CurrentValue", Value::Float(5.0)).unwrap();
    let gi = make(&mut x.vm, x.game_info, "AttrGI");
    targetable_list(&mut x.vm).unwrap().borrow_mut().register(ai.pawn);
    x.vm.call(x.f_reset_ai, Some(gi), vec![]).unwrap();
    assert_eq!(get(&mut x.vm, hp_attr, "CurrentValue").unwrap(), Some(Value::Float(125.0)));
    assert_eq!(get(&mut x.vm, sp_attr, "CurrentValue").unwrap(), Some(Value::Float(80.0)));
}

/// Review r1 (#836, findings 3 & 4):
/// - A loaded-but-unbound `DenStatRemoved` event on a matching den's aspect refuses in preflight with `NotPorted` and
///   zero writes (`Counters::read` unchanged, `StatValue` untouched).
/// - A malformed `SharedThreatDens` declaration on a distinct first-hop shared den refuses in preflight with
///   `VmError::Script` and leaves all den counts untouched.
#[test]
fn clear_den_stats_unbound_event_and_malformed_first_hop_shared_dens_refuse_write_free() {
    let mut x = fx(ParityMode::Off);
    let ai = make(&mut x.vm, x.willow_ai_pawn, "DenAI");
    let mind = make(&mut x.vm, x.willow_mind, "DenMind");
    let sc = make(&mut x.vm, x.status_comp, "DenSC");
    let ignite = make(&mut x.vm, x.status_effect_def, "Ignite");
    set(&mut x.vm, ignite, "StatusEffectType", Value::Byte(1)).unwrap(); // DenStat_OnFire (2)
    set(&mut x.vm, mind, "PopulationOpportunityIndex", Value::Int(5)).unwrap();
    set(&mut x.vm, ai, "MyWillowMind", Value::Object(Some(mind))).unwrap();
    set(&mut x.vm, sc, "Owner", Value::Object(Some(ai))).unwrap();
    let eff_row = make_active_effect(&mut x, Some(ignite));
    set(&mut x.vm, sc, "ActiveStatusEffects", Value::array(vec![eff_row])).unwrap();

    // 1. Loaded-but-unbound `DenStatRemoved` on primary den's aspect -> NotPorted BEFORE any write.
    let primary = make(&mut x.vm, x.pop_den, "PrimaryDen");
    let shared = make(&mut x.vm, x.pop_den, "SharedDen");
    let unbound_aspect = make(&mut x.vm, x.aspect_unbound, "UnboundAspect");
    set(&mut x.vm, shared, "TrackedStat", Value::Byte(2)).unwrap();
    set(&mut x.vm, shared, "StatValue", Value::Int(4)).unwrap();
    set(&mut x.vm, primary, "TrackedStat", Value::Byte(2)).unwrap();
    set(&mut x.vm, primary, "StatValue", Value::Int(6)).unwrap();
    set(&mut x.vm, primary, "Aspect", Value::Object(Some(unbound_aspect))).unwrap();
    set(&mut x.vm, primary, "SharedThreatDens", Value::array(vec![Value::Object(Some(shared))])).unwrap();
    population_master(&mut x.vm).unwrap().borrow_mut().set_opportunity(5, primary);

    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_clear_den_stats, Some(sc), vec![]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
    ));
    assert_eq!(counters(&x.vm), before, "unbound aspect refused with zero writes/loads");
    assert_eq!(get(&mut x.vm, shared, "StatValue").unwrap(), Some(Value::Int(4)));
    assert_eq!(get(&mut x.vm, primary, "StatValue").unwrap(), Some(Value::Int(6)));

    // 2. Malformed `SharedThreatDens` declaration (scalar int instead of array<object>) on a first-hop den ->
    //    VmError::Script BEFORE any write, leaving all counts untouched.
    set(&mut x.vm, primary, "Aspect", Value::Object(None)).unwrap();
    let bad_shared_props = vec![decl(&mut x.vm, "SharedThreatDens", PropKind::Int)];
    let bad_den_cls = def_class(&mut x.vm, "Test.BadFirstHopDen", x.pop_den, bad_shared_props);
    let bad_shared = make(&mut x.vm, bad_den_cls, "BadSharedDen");
    set(&mut x.vm, bad_shared, "TrackedStat", Value::Byte(2)).unwrap();
    set(&mut x.vm, bad_shared, "StatValue", Value::Int(9)).unwrap();
    set(
        &mut x.vm,
        primary,
        "SharedThreatDens",
        Value::array(vec![Value::Object(Some(shared)), Value::Object(Some(bad_shared))]),
    )
    .unwrap();

    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_clear_den_stats, Some(sc), vec![]),
        Err(VmError::Script { .. })
    ));
    assert_eq!(counters(&x.vm), before, "malformed first-hop SharedThreatDens wrote nothing");
    assert_eq!(get(&mut x.vm, shared, "StatValue").unwrap(), Some(Value::Int(4)));
    assert_eq!(get(&mut x.vm, bad_shared, "StatValue").unwrap(), Some(Value::Int(9)));
    assert_eq!(get(&mut x.vm, primary, "StatValue").unwrap(), Some(Value::Int(6)));
}

/// Review r2 (#836, findings 1 & 2):
/// 1. A loaded, bound `DenStatRemoved` with zero parameters (malformed signature rejecting the pawn argument) is
///    caught in preflight by `Vm::check_call` with unchanged `Counters::read` and untouched den `StatValue`s.
/// 2. Live execution order re-reads later dens' `TrackedStat` and `Aspect` after earlier shared-den callbacks run,
///    so a callback mutating an initially nonmatching den to match and replacing a later den's `Aspect` decrements
///    the newly matching den and invokes the replacement aspects without calling stale targets.
#[test]
fn clear_den_stats_malformed_signature_preflight_and_live_callback_mutations() {
    let mut x = fx(ParityMode::Off);
    let ai = make(&mut x.vm, x.willow_ai_pawn, "DenAI");
    let mind = make(&mut x.vm, x.willow_mind, "DenMind");
    let sc = make(&mut x.vm, x.status_comp, "DenSC");
    let ignite = make(&mut x.vm, x.status_effect_def, "Ignite");
    set(&mut x.vm, ignite, "StatusEffectType", Value::Byte(1)).unwrap(); // DenStat_OnFire (2)
    set(&mut x.vm, mind, "PopulationOpportunityIndex", Value::Int(6)).unwrap();
    set(&mut x.vm, ai, "MyWillowMind", Value::Object(Some(mind))).unwrap();
    set(&mut x.vm, sc, "Owner", Value::Object(Some(ai))).unwrap();
    let eff_row = make_active_effect(&mut x, Some(ignite));
    set(&mut x.vm, sc, "ActiveStatusEffects", Value::array(vec![eff_row])).unwrap();

    // 1. Loaded, bound `DenStatRemoved` with 0 parameters -> rejected in preflight by `Vm::check_call`!
    let primary = make(&mut x.vm, x.pop_den, "PrimaryDen");
    let shared = make(&mut x.vm, x.pop_den, "SharedDen");
    let zero_param_aspect = make(&mut x.vm, x.aspect_zero_param, "ZeroParamAspect");
    set(&mut x.vm, shared, "TrackedStat", Value::Byte(2)).unwrap();
    set(&mut x.vm, shared, "StatValue", Value::Int(4)).unwrap();
    set(&mut x.vm, primary, "TrackedStat", Value::Byte(2)).unwrap();
    set(&mut x.vm, primary, "StatValue", Value::Int(6)).unwrap();
    set(&mut x.vm, primary, "Aspect", Value::Object(Some(zero_param_aspect))).unwrap();
    set(&mut x.vm, primary, "SharedThreatDens", Value::array(vec![Value::Object(Some(shared))])).unwrap();
    population_master(&mut x.vm).unwrap().borrow_mut().set_opportunity(6, primary);

    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_clear_den_stats, Some(sc), vec![]),
        Err(VmError::Script { .. })
    ));
    assert_eq!(counters(&x.vm), before, "malformed 0-param DenStatRemoved must refuse write-free in preflight");
    assert_eq!(get(&mut x.vm, shared, "StatValue").unwrap(), Some(Value::Int(4)));
    assert_eq!(get(&mut x.vm, primary, "StatValue").unwrap(), Some(Value::Int(6)));

    // 2. Shared-den callback mutates a later initially nonmatching den's TrackedStat to match AND replaces
    //    both that den's Aspect and the primary den's Aspect!
    let shared_1 = make(&mut x.vm, x.pop_den, "SharedMutator");
    let shared_2 = make(&mut x.vm, x.pop_den, "SharedLaterNonMatch");
    let primary_2 = make(&mut x.vm, x.pop_den, "PrimaryLive");
    let mut_aspect = make(&mut x.vm, x.aspect_mutating, "MutAspect");
    let stale_aspect = make(&mut x.vm, x.aspect_recording, "StaleAspect");
    let fresh_shared2_aspect = make(&mut x.vm, x.aspect_recording, "FreshShared2Aspect");
    let fresh_primary_aspect = make(&mut x.vm, x.aspect_recording, "FreshPrimaryAspect");

    set(&mut x.vm, shared_1, "TrackedStat", Value::Byte(2)).unwrap();
    set(&mut x.vm, shared_1, "StatValue", Value::Int(5)).unwrap();
    set(&mut x.vm, shared_1, "Aspect", Value::Object(Some(mut_aspect))).unwrap();

    // Initially nonmatching (TrackedStat = 99 != 2) with stale aspect.
    set(&mut x.vm, shared_2, "TrackedStat", Value::Byte(99)).unwrap();
    set(&mut x.vm, shared_2, "StatValue", Value::Int(10)).unwrap();
    set(&mut x.vm, shared_2, "Aspect", Value::Object(Some(stale_aspect))).unwrap();

    // Initially matching primary den with stale aspect that shared_1's callback will replace.
    set(&mut x.vm, primary_2, "TrackedStat", Value::Byte(2)).unwrap();
    set(&mut x.vm, primary_2, "StatValue", Value::Int(7)).unwrap();
    set(&mut x.vm, primary_2, "Aspect", Value::Object(Some(stale_aspect))).unwrap();
    set(
        &mut x.vm,
        primary_2,
        "SharedThreatDens",
        Value::array(vec![Value::Object(Some(shared_1)), Value::Object(Some(shared_2))]),
    )
    .unwrap();
    population_master(&mut x.vm).unwrap().borrow_mut().set_opportunity(6, primary_2);

    x.aspect_calls.borrow_mut().clear();
    *x.aspect_mutations.borrow_mut() = vec![
        (shared_2, Some(2), Some(fresh_shared2_aspect)),
        (primary_2, None, Some(fresh_primary_aspect)),
    ];

    x.vm.call(x.f_clear_den_stats, Some(sc), vec![]).unwrap();
    assert_eq!(get(&mut x.vm, shared_1, "StatValue").unwrap(), Some(Value::Int(4)));
    assert_eq!(
        get(&mut x.vm, shared_2, "StatValue").unwrap(),
        Some(Value::Int(9)),
        "later den mutated to matching TrackedStat by earlier callback must be decremented"
    );
    assert_eq!(get(&mut x.vm, primary_2, "StatValue").unwrap(), Some(Value::Int(6)));
    assert_eq!(
        *x.aspect_calls.borrow(),
        vec![
            (mut_aspect, Some(ai)),
            (fresh_shared2_aspect, Some(ai)),
            (fresh_primary_aspect, Some(ai)),
        ],
        "callbacks must dispatch to live replacement aspects in order, never stale aspects"
    );
}

/// Sol r1 findings 4 & 5 regressions:
/// 1. Bound native `DenStatRemoved` on the shared den-removal path adds zero `vm.native_shadows()` entries and
///    preserves `VmError::StepLimit` from `Vm::check_call` without reclassifying it as `VmError::Script`.
/// 2. `ResetAI` accumulates planned den-stat decrements across ALL pawns sharing a den during preflight so two
///    matching pawns sharing a den at `StatValue == i32::MIN + 1` refuse write-free BEFORE any reset write commits.
#[test]
fn den_stat_removed_keeps_zero_shadows_preserves_step_limit_and_reset_ai_catches_shared_den_underflow() {
    // 1. Finding 4: zero native_shadows() on bound DenStatRemoved + StepLimit preserved verbatim.
    let mut x = fx(ParityMode::Off);
    let ai = make(&mut x.vm, x.willow_ai_pawn, "ShadowAI");
    let mind = make(&mut x.vm, x.willow_mind, "ShadowMind");
    let sc = make(&mut x.vm, x.status_comp, "ShadowSC");
    let fire = make(&mut x.vm, x.status_effect_def, "ShadowFire");
    let den = make(&mut x.vm, x.pop_den, "ShadowDen");
    let aspect = make(&mut x.vm, x.aspect_recording, "ShadowAspect");
    set(&mut x.vm, fire, "StatusEffectType", Value::Byte(1)).unwrap(); // Burn -> EDenStat 2
    let eff_row = make_active_effect(&mut x, Some(fire));
    set(&mut x.vm, mind, "PopulationOpportunityIndex", Value::Int(11)).unwrap();
    set(&mut x.vm, ai, "MyWillowMind", Value::Object(Some(mind))).unwrap();
    set(&mut x.vm, sc, "Owner", Value::Object(Some(ai))).unwrap();
    set(&mut x.vm, sc, "ActiveStatusEffects", Value::array(vec![eff_row.clone()])).unwrap();
    set(&mut x.vm, den, "TrackedStat", Value::Byte(2)).unwrap();
    set(&mut x.vm, den, "StatValue", Value::Int(5)).unwrap();
    set(&mut x.vm, den, "Aspect", Value::Object(Some(aspect))).unwrap();
    population_master(&mut x.vm).unwrap().borrow_mut().set_opportunity(11, den);

    x.vm.audit_native_shadows();
    x.vm.call(x.f_clear_den_stats, Some(sc), vec![]).unwrap();
    assert!(
        x.vm.native_shadows().is_empty(),
        "bound DenStatRemoved preflight/commit must record 0 native shadows: {:?}",
        x.vm.native_shadows()
    );
    assert_eq!(get(&mut x.vm, den, "StatValue").unwrap(), Some(Value::Int(4)));

    let saved_limit = x.vm.limits.step_limit;
    x.vm.limits.step_limit = 1; // 1 step for ClearDenStats; DenStatRemoved check_call hits StepLimit.
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_clear_den_stats, Some(sc), vec![]),
        Err(VmError::StepLimit)
    ));
    assert_eq!(counters(&x.vm), before, "StepLimit refusal must be write-free");
    assert_eq!(get(&mut x.vm, den, "StatValue").unwrap(), Some(Value::Int(4)));
    x.vm.limits.step_limit = saved_limit;

    // 2. Finding 5: two matching pawns sharing a den at `i32::MIN + 1` -> ResetAI refuses write-free in preflight!
    let mut x2 = fx(ParityMode::Off);
    let gi = make(&mut x2.vm, x2.game_info, "GI_Underflow");
    let p1 = make_damaged_ai(&mut x2, "P1", false, true, false);
    let p2 = make_damaged_ai(&mut x2, "P2", false, true, false);
    let shared_den = make(&mut x2.vm, x2.pop_den, "SharedMinDen");
    let burn = make(&mut x2.vm, x2.status_effect_def, "BurnDef");
    set(&mut x2.vm, burn, "StatusEffectType", Value::Byte(1)).unwrap(); // Burn -> EDenStat 2
    let burn_row = make_active_effect(&mut x2, Some(burn));

    set(&mut x2.vm, shared_den, "TrackedStat", Value::Byte(2)).unwrap();
    set(&mut x2.vm, shared_den, "StatValue", Value::Int(i32::MIN + 1)).unwrap();
    population_master(&mut x2.vm)
        .unwrap()
        .borrow_mut()
        .set_opportunity(20, shared_den);

    for p in [&p1, &p2] {
        set(&mut x2.vm, p.mind, "PopulationOpportunityIndex", Value::Int(20)).unwrap();
        set(&mut x2.vm, p.sc, "Owner", Value::Object(Some(p.pawn))).unwrap();
        set(&mut x2.vm, p.sc, "ActiveStatusEffects", Value::array(vec![burn_row.clone()])).unwrap();
    }
    let tl = targetable_list(&mut x2.vm).unwrap();
    tl.borrow_mut().register(p1.pawn);
    tl.borrow_mut().register(p2.pawn);

    let before = counters(&x2.vm);
    assert!(matches!(
        x2.vm.call(x2.f_reset_ai, Some(gi), vec![]),
        Err(VmError::Script { message, .. }) if message.contains("underflow")
    ));
    assert_eq!(counters(&x2.vm), before, "shared-den cumulative underflow must refuse write-free");
    assert_eq!(get(&mut x2.vm, shared_den, "StatValue").unwrap(), Some(Value::Int(i32::MIN + 1)));
    assert_eq!(get(&mut x2.vm, p1.hp, "CurrentValue").unwrap(), Some(Value::Float(20.0)));
    assert_eq!(get(&mut x2.vm, p2.hp, "CurrentValue").unwrap(), Some(Value::Float(20.0)));
    assert_eq!(
        get(&mut x2.vm, p1.sc, "ActiveStatusEffects").unwrap(),
        Some(Value::array(vec![burn_row.clone()]))
    );
    assert_eq!(
        get(&mut x2.vm, p2.sc, "ActiveStatusEffects").unwrap(),
        Some(Value::array(vec![burn_row]))
    );
}

/// Sol r3 finding regression: when `ResetAI` preflights pawn 2 with an initially empty `ActiveStatusEffects`, and
/// pawn 1's callback adds a tracked status effect to pawn 2 before pawn 2 commits, step 3 must still derive live
/// `ClearDenStats` from pawn 2's live `ActiveStatusEffects` and decrement pawn 2's den before step 4 clears the array.
#[test]
fn reset_ai_cleans_live_den_stats_added_to_initially_empty_later_pawn_by_earlier_callback() {
    let mut x = fx(ParityMode::Off);
    let gi = make(&mut x.vm, x.game_info, "GI_CrossPawnDen");
    let p1 = make_damaged_ai(&mut x, "CrossP1", false, true, false);
    let p2 = make_damaged_ai(&mut x, "CrossP2", false, true, false);

    let burn = make(&mut x.vm, x.status_effect_def, "CrossBurn");
    set(&mut x.vm, burn, "StatusEffectType", Value::Byte(1)).unwrap(); // Burn -> EDenStat 2
    let burn_row = make_active_effect(&mut x, Some(burn));

    let den1 = make(&mut x.vm, x.pop_den, "CrossDen1");
    set(&mut x.vm, den1, "TrackedStat", Value::Byte(2)).unwrap();
    set(&mut x.vm, den1, "StatValue", Value::Int(2)).unwrap();
    let den2 = make(&mut x.vm, x.pop_den, "CrossDen2");
    set(&mut x.vm, den2, "TrackedStat", Value::Byte(2)).unwrap();
    set(&mut x.vm, den2, "StatValue", Value::Int(5)).unwrap();

    // Aspect on den1 whose DenStatRemoved callback adds a tracked Burn effect to p2 (initially empty!) and bumps den2
    // from 5 -> 10, so step 3 must decrement den2 from 10 -> 9 before step 4 clears p2's ActiveStatusEffects.
    let mut_aspect = make(&mut x.vm, x.aspect_mutating, "AddAspect");
    set(&mut x.vm, den1, "Aspect", Value::Object(Some(mut_aspect))).unwrap();
    let cb_ran = Rc::new(std::cell::Cell::new(false));
    let cb_ran_clone = cb_ran.clone();
    let p2_sc = p2.sc;
    let row_for_cb = burn_row.clone();
    *x.aspect_hook.borrow_mut() = Some(Box::new(move |vm| {
        cb_ran_clone.set(true);
        set(vm, p2_sc, "ActiveStatusEffects", Value::array(vec![row_for_cb.clone()])).unwrap();
        set(vm, den2, "StatValue", Value::Int(10)).unwrap();
    }));

    population_master(&mut x.vm).unwrap().borrow_mut().set_opportunity(30, den1);
    population_master(&mut x.vm).unwrap().borrow_mut().set_opportunity(31, den2);

    set(&mut x.vm, p1.mind, "PopulationOpportunityIndex", Value::Int(30)).unwrap();
    set(&mut x.vm, p1.sc, "Owner", Value::Object(Some(p1.pawn))).unwrap();
    set(&mut x.vm, p1.sc, "ActiveStatusEffects", Value::array(vec![burn_row])).unwrap();

    // p2 starts with an EMPTY ActiveStatusEffects array.
    set(&mut x.vm, p2.mind, "PopulationOpportunityIndex", Value::Int(31)).unwrap();
    set(&mut x.vm, p2.sc, "Owner", Value::Object(Some(p2.pawn))).unwrap();
    set(&mut x.vm, p2.sc, "ActiveStatusEffects", Value::array(vec![])).unwrap();

    let tl = targetable_list(&mut x.vm).unwrap();
    tl.borrow_mut().register(p1.pawn);
    tl.borrow_mut().register(p2.pawn);

    x.vm.audit_native_shadows();
    x.vm.call(x.f_reset_ai, Some(gi), vec![]).unwrap();
    assert!(cb_ran.get(), "p1 DenStatRemoved callback must have executed");
    assert!(x.vm.native_shadows().is_empty(), "zero native shadows");
    assert_eq!(get(&mut x.vm, den1, "StatValue").unwrap(), Some(Value::Int(1)));
    assert_eq!(
        get(&mut x.vm, den2, "StatValue").unwrap(),
        Some(Value::Int(9)),
        "p2's den stat added by p1's callback must be decremented from 10 to 9 before step 4 clears ActiveStatusEffects"
    );
    assert_eq!(get(&mut x.vm, p2.sc, "ActiveStatusEffects").unwrap(), Some(Value::array(vec![])));
    assert_eq!(get(&mut x.vm, p2.sc, "bStatusEffectsCleared").unwrap(), Some(Value::Bool(true)));

    // Post-callback refusal on p2's newly added effect (unloaded den) must carry PARTIAL_WRITES.
    let mut x2 = fx(ParityMode::Off);
    let gi2 = make(&mut x2.vm, x2.game_info, "GI_CrossPawnPartial");
    let q1 = make_damaged_ai(&mut x2, "CrossQ1", false, true, false);
    let q2 = make_damaged_ai(&mut x2, "CrossQ2", false, true, false);
    let burn2 = make(&mut x2.vm, x2.status_effect_def, "CrossBurn2");
    set(&mut x2.vm, burn2, "StatusEffectType", Value::Byte(1)).unwrap();
    let burn_row2 = make_active_effect(&mut x2, Some(burn2));
    let qden1 = make(&mut x2.vm, x2.pop_den, "CrossQDen1");
    set(&mut x2.vm, qden1, "TrackedStat", Value::Byte(2)).unwrap();
    set(&mut x2.vm, qden1, "StatValue", Value::Int(2)).unwrap();
    let unloaded_qden2 = stand_in(&mut x2.vm, x2.pop_den, "UnloadedQDen2");

    let mut_asp2 = make(&mut x2.vm, x2.aspect_mutating, "AddAspect2");
    set(&mut x2.vm, qden1, "Aspect", Value::Object(Some(mut_asp2))).unwrap();
    let cb2_ran = Rc::new(std::cell::Cell::new(false));
    let cb2_ran_clone = cb2_ran.clone();
    let q2_sc = q2.sc;
    let row_for_cb2 = burn_row2.clone();
    *x2.aspect_hook.borrow_mut() = Some(Box::new(move |vm| {
        cb2_ran_clone.set(true);
        set(vm, q2_sc, "ActiveStatusEffects", Value::array(vec![row_for_cb2.clone()])).unwrap();
    }));
    population_master(&mut x2.vm).unwrap().borrow_mut().set_opportunity(32, qden1);
    population_master(&mut x2.vm).unwrap().borrow_mut().set_opportunity(33, unloaded_qden2);
    set(&mut x2.vm, q1.mind, "PopulationOpportunityIndex", Value::Int(32)).unwrap();
    set(&mut x2.vm, q1.sc, "Owner", Value::Object(Some(q1.pawn))).unwrap();
    set(&mut x2.vm, q1.sc, "ActiveStatusEffects", Value::array(vec![burn_row2])).unwrap();
    set(&mut x2.vm, q2.mind, "PopulationOpportunityIndex", Value::Int(33)).unwrap();
    set(&mut x2.vm, q2.sc, "Owner", Value::Object(Some(q2.pawn))).unwrap();
    set(&mut x2.vm, q2.sc, "ActiveStatusEffects", Value::array(vec![])).unwrap();
    let tl2 = targetable_list(&mut x2.vm).unwrap();
    tl2.borrow_mut().register(q1.pawn);
    tl2.borrow_mut().register(q2.pawn);

    match x2.vm.call(x2.f_reset_ai, Some(gi2), vec![]) {
        Err(VmError::NotYet(n)) => {
            assert!(cb2_ran.get(), "q1 DenStatRemoved callback must have executed");
            assert_eq!(n.missing, Missing::NotRead, "{n}");
            assert!(n.what.starts_with(ow_core::notyet::PARTIAL_WRITES_PREFIX), "expected partial-writes prefix: {n}");
        }
        other => panic!("expected partial NotRead on unloaded live den, got {other:?}"),
    }
}
