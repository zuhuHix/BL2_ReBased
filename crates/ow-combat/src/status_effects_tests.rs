//! Synthetic unit tests for `status_effects` (`docs/verification/NATIVE_STATUS_EFFECTS_APPLY_AND_PHASELOCK.md`
//! §§2, 5.1, 6, 8; decision `2026-12-04-17`). Invented classes and values only (AGENTS.md rule 9).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::registry::AttributeSystem;
use ow_core::{Missing, ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, FuncId, ObjRef, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_package::testkit::Export;
use ow_package::testkit::script::{FunctionSpec, ScriptToy};
use ow_vm::api::{FunctionDecl, NativePack, Vm};
use ow_vm::error::VmError;

use super::*;
use crate::hit::access::{get, set};

static NEXT: AtomicU32 = AtomicU32::new(0);
const NATIVE: u32 = 0x400 | 0x20000;
const CPF_OUT_PARM: u64 = 0x0100;
const CPF_OPTIONAL_PARM: u64 = 0x0010;

#[derive(Default)]
struct SpyState {
    apply_calls: Vec<(Option<ObjRef>, Option<ObjRef>, Option<ObjRef>, Option<ObjRef>, bool)>,
    take_damage_calls: Vec<(f32, Option<ObjRef>, Option<ClassId>, Option<ObjRef>, bool)>,
    on_end_calls: usize,
    remove_den_calls: Vec<u8>,
    skill_events: Vec<(u8, Option<ObjRef>, Option<ObjRef>, Option<ObjRef>)>,
    react_primary_calls: Vec<Option<ObjRef>>,
    behavior_calls: usize,
    can_receive: bool,
    is_friendly: bool,
    causer_fire: f32,
    causer_base: f32,
    causer_chance: f32,
    /// When set, TakeDamage writes these into Pipeline.DamageSummary.
    take_damage_shield: f32,
    take_damage_final: f32,
    /// Optional lethal simulation inside TakeDamage: sets bStatusEffectsCleared or bOwnerDied on comp.
    lethal_clear_comp: Option<ObjRef>,
    lethal_die_comp: Option<ObjRef>,
}

struct Fx {
    vm: Vm,
    dir: PathBuf,
    spy: Rc<RefCell<SpyState>>,
    object: ClassId,
    willow_pawn: ClassId,
    wpc: ClassId,
    world_info: ClassId,
    game_info: ClassId,
    skill_mgr: ClassId,
    globals_cls: ClassId,
    status_comp: ClassId,
    emitter_cls: ClassId,
    status_def: ClassId,
    dmg_type_def: ClassId,
    hit_region: ClassId,
    causer_cls: ClassId,
    behavior_cls: ClassId,
    dmg_src_status: ClassId,
    init_data_sid: StructId,
    surf_chance_sid: StructId,
    summary_sid: StructId,
    ase_sid: StructId,
    ongoing_sid: StructId,
    // Native FuncIds
    f_roll: FuncId,
    f_is_affected: FuncId,
    f_is_region_affected: FuncId,
    f_get_emitter: FuncId,
    f_emitter_update: FuncId,
    f_update_body: FuncId,
    f_update_audio: FuncId,
    f_start_sound: FuncId,
    f_stop_sound: FuncId,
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

fn def_class(vm: &mut Vm, path: &str, base: ClassId, props: Vec<PropertyDecl>) -> ClassId {
    vm.space.classes.define(path, Some(base), props).unwrap()
}

fn def_native(
    vm: &mut Vm,
    path: &str,
    owner: ClassId,
    params: &[(&str, PropKind, u64)],
    ret: Option<PropKind>,
) -> FuncId {
    let params = params
        .iter()
        .map(|(n, k, flags)| PropertyDecl::new(vm.space.names.intern(n), k.clone()).with_flags(*flags))
        .collect();
    let d = FunctionDecl::native(ObjectPath::parse(path).unwrap(), path)
        .with_owner(owner)
        .with_params(params);
    let d = match ret {
        Some(k) => d.with_result(PropertyDecl::new(vm.space.names.intern("ReturnValue"), k)),
        None => d,
    };
    vm.declare_function(d).unwrap()
}

fn add_method_native(
    vm: &mut Vm,
    owner: ClassId,
    pkg_class: &str,
    name: &str,
    params: &[(&str, PropKind, u64)],
    ret: Option<PropKind>,
    body: impl Fn(&mut NativeCall<'_>) -> Result<Value, VmError> + 'static,
) -> FuncId {
    let path = format!("{pkg_class}.{name}");
    let id = def_native(vm, &path, owner, params, ret);
    vm.register_native_for(id, Rc::new(body)).unwrap();
    vm.declare_method(owner, name, None, id).unwrap();
    id
}

fn marks_all(vm: &Vm) -> (u64, u64, u64, u64, usize) {
    (
        vm.space.heap.committed_writes(),
        vm.defs.load_transitions(),
        vm.class_code_loads(),
        vm.rng.draws(),
        vm.space.names.len(),
    )
}

#[derive(Clone, Copy)]
enum RegMode {
    None,
    HitPack,
}

fn make_fx(parity: ParityMode, reg_mode: RegMode) -> Fx {
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "ow_status_effects_{}_{n}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    // Minimal synthetic packages with Core.Object, WillowGame.ColdStatusComp (for cold-code refusal tests),
    // and WillowGame.WillowDamagePipeline (for real acquire_pipeline / release_pipeline in DoT tests).
    let core = {
        let mut t = ScriptToy::new(&[]);
        t.class("Object", 0);
        t.build()
    };
    let willow = {
        let mut t = ScriptToy::new(&["Bool", "Object", "Float", "Struct"]);
        let c = t.p.add_import("Core", "Package", 0, "Core");
        let obj = t.p.add_import("Core", "Class", c, "Object");
        let cold_c = t.class("ColdStatusComp", obj);
        t.function(
            cold_c,
            "ApplyStatusEffect",
            &[],
            Some(("Bool", 0)),
            &[],
            &FunctionSpec::new(NATIVE, "ApplyStatusEffect"),
            |_| None,
        );
        let pipe = t.class("WillowDamagePipeline", obj);
        for field in ["DamageTypeDef", "ImpactDefinition", "DirectHitObject"] {
            t.prop("Object", pipe, field, 0, obj);
        }
        t.prop("Bool", pipe, "bCanHitFriendly", 0, 0);
        let mut s_exp = Export::new(t.import("ScriptStruct"), "DamageEventSummary", vec![0u8; 16]);
        s_exp.outer = pipe;
        let summary_ref = t.p.add_export_with(s_exp);
        t.prop("Float", summary_ref, "DamageDealtToShields", 0, 0);
        t.prop("Float", summary_ref, "FinalDamage", 0, 0);
        t.prop("Struct", pipe, "DamageSummary", 0, summary_ref);
        t.build()
    };
    let files = [
        ("Core.upk", core.as_slice()),
        ("WillowGame.upk", willow.as_slice()),
    ];
    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, parity).unwrap();
    let attrs = Rc::new(AttributeSystem::new_empty());
    let mut vm = Vm::new(ObjectSpace::new(), defs, attrs, parity);

    let object = vm.find_class("Core.Object").unwrap();
    let _pipeline_cls = vm.find_class("WillowGame.WillowDamagePipeline").unwrap();
    let o = PropKind::Object { class: object };
    let byte = PropKind::Byte { enum_: None };
    let cls_kind = PropKind::Class { meta: object };

    // Structs
    let v_fields = vec![
        decl(&mut vm, "X", PropKind::Float),
        decl(&mut vm, "Y", PropKind::Float),
        decl(&mut vm, "Z", PropKind::Float),
    ];
    let vector_sid = vm
        .space
        .classes
        .define_struct("Core.Object.Vector", None, v_fields)
        .unwrap();

    let init_fields = vec![
        decl(&mut vm, "BaseValueConstant", PropKind::Float),
        decl(&mut vm, "BaseValueAttribute", o.clone()),
        decl(&mut vm, "InitializationDefinition", o.clone()),
        decl(&mut vm, "BaseValueScaleConstant", PropKind::Float),
    ];
    let init_data_sid = vm
        .space
        .classes
        .define_struct(
            "Engine.AttributeInitializationDefinition.AttributeInitializationData",
            None,
            init_fields,
        )
        .unwrap();

    let surf_fields = vec![
        decl(&mut vm, "SurfaceType", byte.clone()),
        decl(&mut vm, "BaseChance", PropKind::Struct(init_data_sid)),
    ];
    let surf_chance_sid = vm
        .space
        .classes
        .define_struct("WillowGame.StatusEffectDefinition.StatusEffectChanceModifier", None, surf_fields)
        .unwrap();

    let summary_sid = vm
        .space
        .classes
        .struct_by_path("WillowGame.WillowDamagePipeline:DamageEventSummary")
        .or_else(|| {
            vm.space
                .classes
                .struct_by_path("WillowGame.WillowDamagePipeline.DamageEventSummary")
        })
        .unwrap();

    let hit_info_fields = vec![decl(&mut vm, "BoneName", PropKind::Name)];
    let hit_info_sid = vm
        .space
        .classes
        .define_struct("Engine.Actor.TraceHitInfo", None, hit_info_fields)
        .unwrap();

    let ongoing_fields = vec![
        decl(&mut vm, "TotalDamageDealtToHealth", PropKind::Float),
        decl(&mut vm, "TotalDamageDealtToShields", PropKind::Float),
        decl(&mut vm, "Duration", PropKind::Float),
    ];
    let ongoing_sid = vm
        .space
        .classes
        .define_struct("WillowGame.StatusEffectsComponent.OngoingEffectInfo", None, ongoing_fields)
        .unwrap();

    let ase_fields = vec![
        decl(&mut vm, "StatusEffectDefinition", o.clone()),
        decl(&mut vm, "HitRegion", o.clone()),
        decl(&mut vm, "Duration", PropKind::Float),
        decl(&mut vm, "TotalElapsedTime", PropKind::Float),
        decl(&mut vm, "AccumulatedTime", PropKind::Float),
        decl(&mut vm, "DamagePerSecond", PropKind::Float),
        decl(&mut vm, "EventInstigator", o.clone()),
        decl(&mut vm, "DamageCauser", o.clone()),
        decl(&mut vm, "DamageSource", cls_kind.clone()),
        decl(&mut vm, "HitInfo", PropKind::Struct(hit_info_sid)),
        decl(&mut vm, "bIsInfiniteDuration", PropKind::Bool),
        decl(&mut vm, "SpreadTimeInterval", PropKind::Float),
        decl(&mut vm, "AccumulatedSpreadTime", PropKind::Float),
        decl(&mut vm, "OwnerComponent", o.clone()),
    ];
    let ase_sid = vm
        .space
        .classes
        .define_struct("WillowGame.StatusEffectsComponent.ActiveStatusEffect", None, ase_fields)
        .unwrap();

    // Classes
    let actor_props = vec![decl(&mut vm, "WorldInfo", o.clone())];
    let actor = def_class(&mut vm, "Engine.Actor", object, actor_props);

    let pawn_props = vec![
        decl(&mut vm, "Controller", o.clone()),
        decl(&mut vm, "bIsDead", PropKind::Bool),
        decl(&mut vm, "ExpLevel", PropKind::Int),
        decl(&mut vm, "DefaultDamageSurfaceType", byte.clone()),
    ];
    let pawn = def_class(&mut vm, "Engine.Pawn", actor, pawn_props);
    let willow_pawn = def_class(&mut vm, "WillowGame.WillowPawn", pawn, Vec::new());
    let ai_props = vec![decl(&mut vm, "MyWillowMind", o.clone())];
    let willow_ai_pawn = def_class(&mut vm, "WillowGame.WillowAIPawn", willow_pawn, ai_props);

    let ctrl_props = vec![
        decl(&mut vm, "Pawn", o.clone()),
        decl(&mut vm, "ExpLevel", PropKind::Int),
    ];
    let controller = def_class(&mut vm, "Engine.Controller", actor, ctrl_props);

    let wpc_props = vec![
        decl(&mut vm, "InstigatedStatusEffectStatusChanceModifier", PropKind::FloatAttribute),
        decl(&mut vm, "InstigatedIncendiaryStatusChanceModifier", PropKind::FloatAttribute),
        decl(&mut vm, "InstigatedCorrosiveStatusChanceModifier", PropKind::FloatAttribute),
        decl(&mut vm, "InstigatedShockStatusChanceModifier", PropKind::FloatAttribute),
        decl(&mut vm, "InstigatedAmpStatusChanceModifier", PropKind::FloatAttribute),
    ];
    let wpc = def_class(&mut vm, "WillowGame.WillowPlayerController", controller, wpc_props);

    let wi_props = vec![decl(&mut vm, "Game", o.clone())];
    let world_info = def_class(&mut vm, "Engine.WorldInfo", actor, wi_props);

    let gi_props = vec![decl(&mut vm, "GlobalSkillManager", o.clone())];
    let game_info = def_class(&mut vm, "WillowGame.WillowGameInfo", actor, gi_props);

    let sm_props = vec![
        decl(&mut vm, "bAllowSkillActivation", PropKind::Bool),
        decl(&mut vm, "ActiveSkills", PropKind::Array(Box::new(o.clone()))),
    ];
    let skill_mgr = def_class(&mut vm, "WillowGame.SkillEffectManager", object, sm_props);

    let globals_props = vec![decl(&mut vm, "FriendlyStatusEffectChanceModifier", PropKind::Float)];
    let globals_cls = def_class(&mut vm, "WillowGame.GlobalsDefinition", object, globals_props);

    let dmg_src_status = def_class(&mut vm, "WillowGame.WillowDmgSource_StatusEffect", object, Vec::new());

    let kernel_info_fields = vec![
        decl(&mut vm, "bIsInitialRunOfThisBehavior", PropKind::Bool),
        decl(&mut vm, "NextExecutionDelayTime", PropKind::Float),
    ];
    let kernel_info_sid = vm
        .space
        .classes
        .define_struct("Engine.BehaviorKernelInfo", None, kernel_info_fields)
        .unwrap();
    let event_data_sid = vm
        .space
        .classes
        .define_struct("Engine.BehaviorEventData", None, Vec::new())
        .unwrap();

    // BehaviorBase + synthetic behavior subclass
    let beh_base = def_class(&mut vm, "Engine.BehaviorBase", object, Vec::new());
    let behavior_cls = def_class(&mut vm, "WillowGame.TestDurationEndBehavior", beh_base, Vec::new());

    let dmg_type_def = def_class(&mut vm, "WillowGame.WillowDamageTypeDefinition", object, Vec::new());

    let def_props = vec![
        decl(&mut vm, "StatusEffectType", byte.clone()),
        decl(&mut vm, "bDoesDamageOverTime", PropKind::Bool),
        decl(&mut vm, "bCanSpread", PropKind::Bool),
        decl(&mut vm, "DamageTypeDefinition", o.clone()),
        decl(
            &mut vm,
            "DamageSurfaceChanceModifiers",
            PropKind::Array(Box::new(PropKind::Struct(surf_chance_sid))),
        ),
        decl(&mut vm, "TargetStatusEffectChanceModifier", PropKind::Struct(init_data_sid)),
        decl(&mut vm, "OnDurationEnd", PropKind::Array(Box::new(o.clone()))),
    ];
    let status_def = def_class(&mut vm, "WillowGame.StatusEffectDefinition", object, def_props);

    let hr_props = vec![
        decl(&mut vm, "DefaultDamageSurfaceType", byte.clone()),
        decl(&mut vm, "PhysicalMaterial", o.clone()),
        decl(&mut vm, "RegionBoneNames", PropKind::Array(Box::new(PropKind::Name))),
        decl(&mut vm, "StatusEffectResistanceOverride", o.clone()),
        decl(&mut vm, "StatusEffectBaseChanceOverride", PropKind::Struct(init_data_sid)),
    ];
    let hit_region = def_class(&mut vm, "WillowGame.BodyHitRegionDefinition", object, hr_props);

    let causer_cls = def_class(&mut vm, "WillowGame.TestDamageCauser", object, Vec::new());
    let emitter_cls = def_class(&mut vm, "WillowGame.StatusEffectReplicatedEmitter", actor, Vec::new());

    let sc_props = vec![
        decl(&mut vm, "bEnabled", PropKind::Bool),
        decl(&mut vm, "bOwnerDied", PropKind::Bool),
        decl(&mut vm, "bCanApplyStatusEffects", PropKind::Bool),
        decl(&mut vm, "bStatusEffectsCleared", PropKind::Bool),
        decl(&mut vm, "bUpdateAudio", PropKind::Bool),
        decl(&mut vm, "bAlwaysApplyStatusEffects", PropKind::Bool),
        decl(&mut vm, "Owner", o.clone()),
        decl(&mut vm, "OwnerTarget", o.clone()),
        decl(&mut vm, "LastPrimaryStatusEffect", o.clone()),
        decl(&mut vm, "ActiveStatusEffects", PropKind::Array(Box::new(PropKind::Struct(ase_sid)))),
        decl(&mut vm, "OngoingEffects", PropKind::Array(Box::new(PropKind::Struct(ongoing_sid)))),
        decl(&mut vm, "ActiveEmitters", PropKind::Array(Box::new(o.clone()))),
    ];
    let status_comp = def_class(&mut vm, "WillowGame.StatusEffectsComponent", object, sc_props);

    // Declare the 9 native functions this module binds.
    let f_roll = def_native(
        &mut vm,
        ROLL_CHANCE_FOR_STATUS_EFFECT,
        status_comp,
        &[
            ("InstigatedBy", o.clone(), 0),
            ("HitLocation", PropKind::Struct(vector_sid), 0),
            ("Momentum", PropKind::Struct(vector_sid), 0),
            ("DamageType", cls_kind.clone(), 0),
            ("StatusEffectDefinition", o.clone(), 0),
            ("DamageSummary", PropKind::Struct(summary_sid), 0),
            ("HitInfo", PropKind::Struct(hit_info_sid), 0),
            ("DamageCauser", o.clone(), 0),
            ("HitRegion", o.clone(), 0),
            ("ChanceModifier", PropKind::Float, CPF_OPTIONAL_PARM),
        ],
        None,
    );
    let f_is_affected = def_native(
        &mut vm,
        IS_AFFECTED_WITH_STATUS_EFFECT_TYPE,
        status_comp,
        &[("Type", byte.clone(), 0)],
        Some(PropKind::Bool),
    );
    let f_is_region_affected = def_native(
        &mut vm,
        IS_REGION_AFFECTED_WITH_STATUS_EFFECT,
        status_comp,
        &[
            ("Region", o.clone(), 0),
            ("StatusEffect", o.clone(), 0),
            ("AffectedIndex", PropKind::Int, CPF_OUT_PARM | CPF_OPTIONAL_PARM),
        ],
        Some(PropKind::Bool),
    );
    let f_get_emitter = def_native(
        &mut vm,
        GET_EMITTER_FOR_SOCKET_REGION,
        status_comp,
        &[
            ("HitRegion", o.clone(), 0),
            ("SocketName", PropKind::Name, 0),
            ("bCreateNew", PropKind::Bool, CPF_OPTIONAL_PARM),
        ],
        Some(o.clone()),
    );
    let f_emitter_update = def_native(
        &mut vm,
        EMITTER_UPDATE_EFFECT,
        emitter_cls,
        &[("Type", byte.clone(), 0), ("bEnabled", PropKind::Bool, 0)],
        None,
    );
    let f_update_body = def_native(&mut vm, UPDATE_BODY_CONSUMPTION_PERCENT, status_comp, &[], None);
    let f_update_audio = def_native(&mut vm, UPDATE_AUDIO, status_comp, &[], None);
    let f_start_sound = def_native(
        &mut vm,
        START_EFFECT_SOUND,
        status_comp,
        &[("StatusEffectType", byte.clone(), 0)],
        None,
    );
    let f_stop_sound = def_native(
        &mut vm,
        STOP_EFFECT_SOUND,
        status_comp,
        &[
            ("StatusEffectType", byte.clone(), 0),
            ("bCleanly", PropKind::Bool, CPF_OPTIONAL_PARM),
        ],
        None,
    );

    // Register UpdateAudio as method on status_comp so tick_status_effects finds it via find_loaded_method.
    vm.declare_method(status_comp, "UpdateAudio", None, f_update_audio).unwrap();

    // Register through hit::Pack alone when requested.
    if matches!(reg_mode, RegMode::HitPack) {
        crate::hit::Pack.register(&mut vm).unwrap();
    }

    let spy = Rc::new(RefCell::new(SpyState {
        can_receive: true,
        is_friendly: false,
        causer_fire: 1.0,
        causer_base: 1.0,
        causer_chance: 1.0,
        take_damage_shield: 0.0,
        take_damage_final: 0.0,
        ..SpyState::default()
    }));

    // Spy methods for callbacks invoked by RollChanceForStatusEffect and tick_status_effects.
    {
        let s = spy.clone();
        add_method_native(
            &mut vm,
            status_comp,
            "WillowGame.StatusEffectsComponent",
            "ApplyStatusEffect",
            &[
                ("InstigatedBy", o.clone(), 0),
                ("StatusEffectDefinition", o.clone(), 0),
                ("DamageCauser", o.clone(), 0),
                ("HitRegion", o.clone(), 0),
                ("bIsFromSpreading", PropKind::Bool, 0),
            ],
            None,
            move |c| {
                let inst = match c.arg(0)? { Value::Object(r) => *r, _ => None };
                let def = match c.arg(1)? { Value::Object(r) => *r, _ => None };
                let causer = match c.arg(2)? { Value::Object(r) => *r, _ => None };
                let hr = match c.arg(3)? { Value::Object(r) => *r, _ => None };
                let spread = match c.arg(4)? { Value::Bool(b) => *b, _ => true };
                s.borrow_mut().apply_calls.push((inst, def, causer, hr, spread));
                Ok(Value::None)
            },
        );
    }
    {
        let s = spy.clone();
        add_method_native(
            &mut vm,
            status_comp,
            "WillowGame.StatusEffectsComponent",
            "OnStatusEffectEnd",
            &[("Effect", PropKind::Struct(ase_sid), 0)],
            None,
            move |c| {
                s.borrow_mut().on_end_calls += 1;
                if let Some(me) = c.this {
                    set(c.vm, me, "bUpdateAudio", Value::Bool(true))?;
                }
                Ok(Value::None)
            },
        );
    }
    {
        let s = spy.clone();
        add_method_native(
            &mut vm,
            status_comp,
            "WillowGame.StatusEffectsComponent",
            "RemoveDenStat",
            &[("EffectType", byte.clone(), 0)],
            None,
            move |c| {
                if let Value::Byte(ty) = c.arg(0)? {
                    s.borrow_mut().remove_den_calls.push(*ty);
                }
                Ok(Value::None)
            },
        );
    }
    {
        let s = spy.clone();
        add_method_native(
            &mut vm,
            willow_pawn,
            "WillowGame.WillowPawn",
            "CanReceiveStatusEffects",
            &[],
            Some(PropKind::Bool),
            move |_| Ok(Value::Bool(s.borrow().can_receive)),
        );
    }
    {
        let s = spy.clone();
        add_method_native(
            &mut vm,
            willow_pawn,
            "WillowGame.WillowPawn",
            "IsFriendly",
            &[("Other", o.clone(), 0)],
            Some(PropKind::Bool),
            move |_| Ok(Value::Bool(s.borrow().is_friendly)),
        );
    }
    {
        let s = spy.clone();
        add_method_native(
            &mut vm,
            willow_pawn,
            "WillowGame.WillowPawn",
            "ReactToPrimaryStatusEffect",
            &[("NewPrimary", o.clone(), 0)],
            None,
            move |c| {
                let p = match c.arg(0)? { Value::Object(r) => *r, _ => None };
                s.borrow_mut().react_primary_calls.push(p);
                Ok(Value::None)
            },
        );
    }
    {
        let s = spy.clone();
        add_method_native(
            &mut vm,
            willow_pawn,
            "WillowGame.WillowPawn",
            "TakeDamage",
            &[
                ("Damage", PropKind::Float, 0),
                ("InstigatedBy", o.clone(), 0),
                ("DamageType", cls_kind.clone(), 0),
                ("HitInfo", PropKind::Struct(hit_info_sid), 0),
                ("DamageCauser", o.clone(), 0),
                ("Pipeline", o.clone(), 0),
            ],
            None,
            move |c| {
                let dmg = match c.arg(0)? { Value::Float(f) => *f, _ => 0.0 };
                let inst = match c.arg(1)? { Value::Object(r) => *r, _ => None };
                let src = match c.arg(2)? { Value::Class(cl) => *cl, _ => None };
                let pipe = match c.arg(5)? { Value::Object(r) => *r, _ => None };
                let (sh, fin, clear_c, die_c) = {
                    let st = s.borrow();
                    (st.take_damage_shield, st.take_damage_final, st.lethal_clear_comp, st.lethal_die_comp)
                };
                // Check bCanApplyStatusEffects on comp if lethal_clear_comp or via a stored comp reference?
                // We observe bCanApplyStatusEffects directly on any component attached to spy if needed,
                // or read `bCanApplyStatusEffects` via a test hook below.
                let mut observed_can_apply = true;
                if let Some(comp) = clear_c.or(die_c)
                    && let Some(Value::Bool(b)) = get(c.vm, comp, "bCanApplyStatusEffects")?
                {
                    observed_can_apply = b;
                }
                if let Some(pipe_obj) = pipe {
                    let mut sum = c.vm.space.classes.zero_value(&PropKind::Struct(summary_sid));
                    let (idx_sh, _) = struct_field_decl(c.vm, summary_sid, "DamageDealtToShields", "test")?;
                    let (idx_fin, _) = struct_field_decl(c.vm, summary_sid, "FinalDamage", "test")?;
                    set_struct_field(&mut sum, idx_sh, Value::Float(sh), "test")?;
                    set_struct_field(&mut sum, idx_fin, Value::Float(fin), "test")?;
                    set(c.vm, pipe_obj, "DamageSummary", sum)?;
                }
                s.borrow_mut().take_damage_calls.push((dmg, inst, src, pipe, observed_can_apply));
                if let Some(comp) = clear_c {
                    set(c.vm, comp, "bStatusEffectsCleared", Value::Bool(true))?;
                    set(c.vm, comp, "ActiveStatusEffects", Value::array(Vec::new()))?;
                }
                if let Some(comp) = die_c {
                    set(c.vm, comp, "bOwnerDied", Value::Bool(true))?;
                }
                Ok(Value::None)
            },
        );
    }
    {
        let s = spy.clone();
        add_method_native(
            &mut vm,
            causer_cls,
            "WillowGame.TestDamageCauser",
            "GetFireIntervalChanceModifier",
            &[],
            Some(PropKind::Float),
            move |_| Ok(Value::Float(s.borrow().causer_fire)),
        );
    }
    {
        let s = spy.clone();
        add_method_native(
            &mut vm,
            causer_cls,
            "WillowGame.TestDamageCauser",
            "GetStatusEffectBaseChanceModifier",
            &[("Def", o.clone(), 0)],
            Some(PropKind::Float),
            move |_| Ok(Value::Float(s.borrow().causer_base)),
        );
    }
    {
        let s = spy.clone();
        add_method_native(
            &mut vm,
            causer_cls,
            "WillowGame.TestDamageCauser",
            "GetStatusEffectChanceModifier",
            &[("Def", o.clone(), 0)],
            Some(PropKind::Float),
            move |_| Ok(Value::Float(s.borrow().causer_chance)),
        );
    }
    {
        let s = spy.clone();
        add_method_native(
            &mut vm,
            skill_mgr,
            "WillowGame.SkillEffectManager",
            "NotifySkillEvent",
            &[
                ("EventType", byte.clone(), 0),
                ("EventInstigator", o.clone(), 0),
                ("EventRecipient", o.clone(), 0),
                ("DamageSource", cls_kind.clone(), CPF_OPTIONAL_PARM),
                ("Pipeline", o.clone(), CPF_OPTIONAL_PARM),
                ("ContextObject", o.clone(), CPF_OPTIONAL_PARM),
            ],
            None,
            move |c| {
                let ev = match c.arg(0)? { Value::Byte(b) => *b, _ => 0 };
                let inst = match c.arg(1)? { Value::Object(r) => *r, _ => None };
                let rec = match c.arg(2)? { Value::Object(r) => *r, _ => None };
                let def = match c.arg(5)? { Value::Object(r) => *r, _ => None };
                s.borrow_mut().skill_events.push((ev, inst, rec, def));
                Ok(Value::None)
            },
        );
    }
    {
        let s = spy.clone();
        add_method_native(
            &mut vm,
            behavior_cls,
            "WillowGame.TestDurationEndBehavior",
            "ApplyBehavior",
            &[
                ("SelfObject", o.clone(), 0),
                ("KernelInfo", PropKind::Struct(kernel_info_sid), CPF_OUT_PARM),
                ("MyInstigatorObject", o.clone(), 0),
                ("OtherEventParticipantObject", o.clone(), 0),
                ("EventData", PropKind::Struct(event_data_sid), 0),
            ],
            None,
            move |_| {
                s.borrow_mut().behavior_calls += 1;
                Ok(Value::None)
            },
        );
    }

        let _ = (&actor, &pawn, &willow_ai_pawn, &controller, &vector_sid, &hit_info_sid);
    Fx {
        vm,
        dir,
        spy,
        object,
        willow_pawn,
        wpc,
        world_info,
        game_info,
        skill_mgr,
        globals_cls,
        status_comp,
        emitter_cls,
        status_def,
        dmg_type_def,
        hit_region,
        causer_cls,
        behavior_cls,
        dmg_src_status,
        init_data_sid,
        surf_chance_sid,
        summary_sid,
        ase_sid,
        ongoing_sid,
        f_roll,
        f_is_affected,
        f_is_region_affected,
        f_get_emitter,
        f_emitter_update,
        f_update_body,
        f_update_audio,
        f_start_sound,
        f_stop_sound,
    }
}

fn init_const(vm: &Vm, init_sid: StructId, base: f32, scale: f32) -> Value {
    let mut v = vm.space.classes.zero_value(&PropKind::Struct(init_sid));
    set_struct_field(&mut v, 0, Value::Float(base), "test").unwrap();
    set_struct_field(&mut v, 3, Value::Float(scale), "test").unwrap();
    v
}

fn surf_entry(vm: &Vm, surf_sid: StructId, init_sid: StructId, surface: u8, base_chance: f32) -> Value {
    let mut v = vm.space.classes.zero_value(&PropKind::Struct(surf_sid));
    set_struct_field(&mut v, 0, Value::Byte(surface), "test").unwrap();
    set_struct_field(&mut v, 1, init_const(vm, init_sid, base_chance, 1.0), "test").unwrap();
    v
}

fn alloc_ongoing_zeros(vm: &Vm, ongoing_sid: StructId) -> Value {
    let zero = vm.space.classes.zero_value(&PropKind::Struct(ongoing_sid));
    Value::array(vec![zero; ONGOING_EFFECT_SLOTS])
}

fn make_comp(x: &mut Fx, owner: Option<ObjRef>, target: Option<ObjRef>) -> ObjRef {
    let comp = x.vm.space.alloc(x.status_comp, "Comp", None, Origin::Runtime).unwrap();
    set(&mut x.vm, comp, "bEnabled", Value::Bool(true)).unwrap();
    set(&mut x.vm, comp, "bOwnerDied", Value::Bool(false)).unwrap();
    set(&mut x.vm, comp, "bCanApplyStatusEffects", Value::Bool(true)).unwrap();
    set(&mut x.vm, comp, "bStatusEffectsCleared", Value::Bool(false)).unwrap();
    set(&mut x.vm, comp, "bUpdateAudio", Value::Bool(false)).unwrap();
    set(&mut x.vm, comp, "Owner", Value::Object(owner)).unwrap();
    set(&mut x.vm, comp, "OwnerTarget", Value::Object(target)).unwrap();
    let ongoing = alloc_ongoing_zeros(&x.vm, x.ongoing_sid);
    set(&mut x.vm, comp, "OngoingEffects", ongoing).unwrap();
    comp
}

fn make_def(
    x: &mut Fx,
    name: &str,
    ty: u8,
    does_dot: bool,
    dmg_type: Option<ObjRef>,
    surfaces: &[(u8, f32)],
    target_mod: f32,
) -> ObjRef {
    let d = x.vm.space.alloc(x.status_def, name, None, Origin::Runtime).unwrap();
    set(&mut x.vm, d, "StatusEffectType", Value::Byte(ty)).unwrap();
    set(&mut x.vm, d, "bDoesDamageOverTime", Value::Bool(does_dot)).unwrap();
    set(&mut x.vm, d, "DamageTypeDefinition", Value::Object(dmg_type)).unwrap();
    let rows: Vec<Value> = surfaces
        .iter()
        .map(|&(s, c)| surf_entry(&x.vm, x.surf_chance_sid, x.init_data_sid, s, c))
        .collect();
    set(&mut x.vm, d, "DamageSurfaceChanceModifiers", Value::array(rows)).unwrap();
    let tm = init_const(&x.vm, x.init_data_sid, target_mod, 1.0);
    set(&mut x.vm, d, "TargetStatusEffectChanceModifier", tm).unwrap();
    d
}

fn make_ase(
    x: &Fx,
    comp: ObjRef,
    def: Option<ObjRef>,
    region: Option<ObjRef>,
    duration: f32,
    elapsed: f32,
    accum: f32,
    dps: f32,
    instigator: Option<ObjRef>,
) -> Value {
    let mut v = x.vm.space.classes.zero_value(&PropKind::Struct(x.ase_sid));
    set_struct_field(&mut v, 0, Value::Object(def), "test").unwrap();
    set_struct_field(&mut v, 1, Value::Object(region), "test").unwrap();
    set_struct_field(&mut v, 2, Value::Float(duration), "test").unwrap();
    set_struct_field(&mut v, 3, Value::Float(elapsed), "test").unwrap();
    set_struct_field(&mut v, 4, Value::Float(accum), "test").unwrap();
    set_struct_field(&mut v, 5, Value::Float(dps), "test").unwrap();
    set_struct_field(&mut v, 6, Value::Object(instigator), "test").unwrap();
    set_struct_field(&mut v, 8, Value::Class(Some(x.dmg_src_status)), "test").unwrap();
    set_struct_field(&mut v, 13, Value::Object(Some(comp)), "test").unwrap();
    v
}

fn make_wpc(x: &mut Fx, name: &str) -> ObjRef {
    let c = x.vm.space.alloc(x.wpc, name, None, Origin::Runtime).unwrap();
    for field in [
        "InstigatedStatusEffectStatusChanceModifier",
        "InstigatedIncendiaryStatusChanceModifier",
        "InstigatedCorrosiveStatusChanceModifier",
        "InstigatedShockStatusChanceModifier",
        "InstigatedAmpStatusChanceModifier",
    ] {
        set(&mut x.vm, c, field, Value::Float(1.0)).unwrap();
    }
    c
}

fn read_ongoing_slot(vm: &Vm, comp: ObjRef, ty: usize) -> (f32, f32, f32) {
    let (_, _, items) = read_struct_array(vm, comp, "OngoingEffects", "test").unwrap();
    let (_, h) = struct_float(vm, &items[ty], "TotalDamageDealtToHealth", "test").unwrap();
    let (_, s) = struct_float(vm, &items[ty], "TotalDamageDealtToShields", "test").unwrap();
    let (_, d) = struct_float(vm, &items[ty], "Duration", "test").unwrap();
    (h, s, d)
}

// ===============================================================================================================
// 1. hit::Pack-alone wiring & ParityMode::Reference unchanged
// ===============================================================================================================

#[test]
fn pack_alone_binds_all_nine_in_off_and_leaves_reference_unbound() {
    let off = make_fx(ParityMode::Off, RegMode::HitPack);
    for (path, id) in [
        (ROLL_CHANCE_FOR_STATUS_EFFECT, off.f_roll),
        (IS_AFFECTED_WITH_STATUS_EFFECT_TYPE, off.f_is_affected),
        (IS_REGION_AFFECTED_WITH_STATUS_EFFECT, off.f_is_region_affected),
        (GET_EMITTER_FOR_SOCKET_REGION, off.f_get_emitter),
        (EMITTER_UPDATE_EFFECT, off.f_emitter_update),
        (UPDATE_BODY_CONSUMPTION_PERCENT, off.f_update_body),
        (UPDATE_AUDIO, off.f_update_audio),
        (START_EFFECT_SOUND, off.f_start_sound),
        (STOP_EFFECT_SOUND, off.f_stop_sound),
    ] {
        assert!(off.vm.is_bound(id), "{path} must be bound by hit::Pack in Off");
    }

    let mut rf = make_fx(ParityMode::Reference, RegMode::HitPack);
    for (path, id) in [
        (ROLL_CHANCE_FOR_STATUS_EFFECT, rf.f_roll),
        (IS_AFFECTED_WITH_STATUS_EFFECT_TYPE, rf.f_is_affected),
        (IS_REGION_AFFECTED_WITH_STATUS_EFFECT, rf.f_is_region_affected),
        (GET_EMITTER_FOR_SOCKET_REGION, rf.f_get_emitter),
        (EMITTER_UPDATE_EFFECT, rf.f_emitter_update),
        (UPDATE_BODY_CONSUMPTION_PERCENT, rf.f_update_body),
        (UPDATE_AUDIO, rf.f_update_audio),
        (START_EFFECT_SOUND, rf.f_start_sound),
        (STOP_EFFECT_SOUND, rf.f_stop_sound),
    ] {
        assert!(!rf.vm.is_bound(id), "{path} must stay unbound in ParityMode::Reference");
    }

    // Opt-in headless presentation refuses in Reference.
    assert!(matches!(
        enable_headless_status_effect_presentation(&mut rf.vm),
        Err(VmError::Registration { .. })
    ));

    // tick_status_effects refuses in Reference with zero writes/loads/draws/names.
    let comp = make_comp(&mut rf, None, None);
    let m0 = marks_all(&rf.vm);
    let err = tick_status_effects(&mut rf.vm, comp, 0.1).unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotPorted), "{err:?}");
    assert_eq!(marks_all(&rf.vm), m0);
}

#[test]
fn register_is_keep_existing_first_wins() {
    let sentinel = Rc::new(RefCell::new(false));
    let s2 = sentinel.clone();
    let mut x = make_fx(ParityMode::Off, RegMode::None);
    x.vm
        .register_native_for(
            x.f_is_affected,
            Rc::new(move |_| {
                *s2.borrow_mut() = true;
                Ok(Value::Bool(true))
            }),
        )
        .unwrap();
    // Now run hit::Pack; keep-existing must preserve our pre-bound native.
    crate::hit::Pack.register(&mut x.vm).unwrap();
    let comp = make_comp(&mut x, None, None);
    let ret = x.vm.call(x.f_is_affected, Some(comp), vec![Value::Byte(1)]).unwrap().ret;
    assert_eq!(ret, Value::Bool(true));
    assert!(*sentinel.borrow());
}

// ===============================================================================================================
// 2. Query helpers (§2.2): IsAffectedWithStatusEffectType & IsRegionAffectedWithStatusEffect
// ===============================================================================================================

#[test]
fn query_helpers_scan_and_out_affected_index_rules() {
    let mut x = make_fx(ParityMode::Off, RegMode::HitPack);
    let comp = make_comp(&mut x, None, None);
    let ignite = make_def(&mut x, "DefIgnite", 1, true, None, &[], 1.0);
    let shock = make_def(&mut x, "DefShock", 3, true, None, &[], 1.0);
    let reg_a = x.vm.space.alloc(x.hit_region, "RegA", None, Origin::Runtime).unwrap();
    let reg_b = x.vm.space.alloc(x.hit_region, "RegB", None, Origin::Runtime).unwrap();

    // Empty list -> both false, zero writes/loads/draws/names.
    let m0 = marks_all(&x.vm);
    assert_eq!(
        x.vm.call(x.f_is_affected, Some(comp), vec![Value::Byte(1)]).unwrap().ret,
        Value::Bool(false)
    );
    let res = x
        .vm
        .call(
            x.f_is_region_affected,
            Some(comp),
            vec![Value::Object(Some(reg_a)), Value::Object(Some(ignite)), Value::Int(-77)],
        )
        .unwrap();
    assert_eq!(res.ret, Value::Bool(false));
    assert_eq!(res.outs.get(2), Some(&Value::Int(-77)), "AffectedIndex must not be written on miss");
    assert_eq!(marks_all(&x.vm), m0);

    // Populate [None def, shock @ reg_a, ignite @ reg_b].
    let e0 = make_ase(&x, comp, None, Some(reg_a), 5.0, 0.0, 0.0, 10.0, None);
    let e1 = make_ase(&x, comp, Some(shock), Some(reg_a), 5.0, 0.0, 0.0, 10.0, None);
    let e2 = make_ase(&x, comp, Some(ignite), Some(reg_b), 5.0, 0.0, 0.0, 10.0, None);
    set(&mut x.vm, comp, "ActiveStatusEffects", Value::array(vec![e0, e1, e2])).unwrap();

    let m1 = marks_all(&x.vm);
    assert_eq!(
        x.vm.call(x.f_is_affected, Some(comp), vec![Value::Byte(1)]).unwrap().ret,
        Value::Bool(true)
    );
    assert_eq!(
        x.vm.call(x.f_is_affected, Some(comp), vec![Value::Byte(2)]).unwrap().ret,
        Value::Bool(false)
    );
    assert_eq!(marks_all(&x.vm), m1);

    // StatusEffect == None -> false immediately, AffectedIndex untouched.
    let r_none = x
        .vm
        .call(
            x.f_is_region_affected,
            Some(comp),
            vec![Value::Object(Some(reg_b)), Value::Object(None), Value::Int(-77)],
        )
        .unwrap();
    assert_eq!(r_none.ret, Value::Bool(false));
    assert_eq!(r_none.outs.get(2), Some(&Value::Int(-77)));

    // Matching type + wrong region -> false, AffectedIndex untouched.
    let r_miss = x
        .vm
        .call(
            x.f_is_region_affected,
            Some(comp),
            vec![Value::Object(Some(reg_a)), Value::Object(Some(ignite)), Value::Int(-77)],
        )
        .unwrap();
    assert_eq!(r_miss.ret, Value::Bool(false));
    assert_eq!(r_miss.outs.get(2), Some(&Value::Int(-77)));

    // Matching type + matching region -> true, writes zero-based index 2 to out AffectedIndex.
    let r_hit = x
        .vm
        .call(
            x.f_is_region_affected,
            Some(comp),
            vec![Value::Object(Some(reg_b)), Value::Object(Some(ignite)), Value::Int(-77)],
        )
        .unwrap();
    assert_eq!(r_hit.ret, Value::Bool(true));
    assert_eq!(r_hit.outs.get(2), Some(&Value::Int(2)));

    // Optional AffectedIndex omitted (2 arguments) -> returns true cleanly.
    let r_no_out = x
        .vm
        .call(
            x.f_is_region_affected,
            Some(comp),
            vec![Value::Object(Some(reg_a)), Value::Object(Some(shock))],
        )
        .unwrap();
    assert_eq!(r_no_out.ret, Value::Bool(true));
}

// ===============================================================================================================
// 3. Refusals: cold/non-resident, array_dim != 1, non-finite floats, zero side effects
// ===============================================================================================================

#[test]
fn refusals_on_cold_objects_static_arrays_and_non_finite_floats_leave_zero_side_effects() {
    let mut x = make_fx(ParityMode::Off, RegMode::HitPack);
    let pawn = x.vm.space.alloc(x.willow_pawn, "Pawn", None, Origin::Runtime).unwrap();
    let comp = make_comp(&mut x, Some(pawn), Some(pawn));
    let dt = x.vm.space.alloc(x.dmg_type_def, "DmgStatus", None, Origin::Runtime).unwrap();
    let ignite = make_def(&mut x, "DefIgnite", 1, true, Some(dt), &[(1, 100.0)], 1.0);
    let reg = x.vm.space.alloc(x.hit_region, "Reg", None, Origin::Runtime).unwrap();
    set(&mut x.vm, reg, "DefaultDamageSurfaceType", Value::Byte(1)).unwrap();

    // 3a. Cold / slotless receiver -> NotRead, zero writes/loads/draws/names.
    let slotless = x.vm.space.alloc(x.status_comp, "Slotless", None, Origin::Runtime).unwrap();
    x.vm.space.heap.get_mut(slotless).unwrap().slots.clear();
    let m0 = marks_all(&x.vm);
    let err = x.vm.call(x.f_is_affected, Some(slotless), vec![Value::Byte(1)]).unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{err:?}");
    assert_eq!(marks_all(&x.vm), m0);

    let err_tick = tick_status_effects(&mut x.vm, slotless, 0.1).unwrap_err();
    assert!(matches!(err_tick, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{err_tick:?}");
    assert_eq!(marks_all(&x.vm), m0);

    // 3b. Cold class method (ApplyStatusEffect in WillowGame.upk never loaded) -> NotRead, zero RNG draws!
    let cold_cls = {
        let (code, store) = x.vm.defs.code_mut();
        let key = code.find_class(store, "WillowGame.ColdStatusComp").unwrap();
        code.define_layout(store, &mut x.vm.space.names, &mut x.vm.space.classes, key)
            .unwrap()
    };
    assert_eq!(x.vm.find_loaded_method(cold_cls, "ApplyStatusEffect", None), None);
    let cold_sub_props = vec![
        decl(&mut x.vm, "bEnabled", PropKind::Bool),
        decl(&mut x.vm, "bOwnerDied", PropKind::Bool),
        decl(&mut x.vm, "bCanApplyStatusEffects", PropKind::Bool),
        decl(&mut x.vm, "Owner", PropKind::Object { class: x.object }),
    ];
    let cold_sub = def_class(&mut x.vm, "WillowGame.ColdStatusCompSub", cold_cls, cold_sub_props);
    let cold_inst = x.vm.space.alloc(cold_sub, "ColdInst", None, Origin::Runtime).unwrap();
    set(&mut x.vm, cold_inst, "bEnabled", Value::Bool(true)).unwrap();
    set(&mut x.vm, cold_inst, "bOwnerDied", Value::Bool(false)).unwrap();
    set(&mut x.vm, cold_inst, "bCanApplyStatusEffects", Value::Bool(true)).unwrap();
    set(&mut x.vm, cold_inst, "Owner", Value::Object(Some(pawn))).unwrap();
    let m1 = marks_all(&x.vm);
    let err_cold = x
        .vm
        .call(
            x.f_roll,
            Some(cold_inst),
            vec![
                Value::Object(None),
                Value::None,
                Value::None,
                Value::None,
                Value::Object(Some(ignite)),
                Value::None,
                Value::None,
                Value::Object(None),
                Value::Object(Some(reg)),
                Value::Float(1.0),
            ],
        )
        .unwrap_err();
    assert!(matches!(err_cold, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{err_cold:?}");
    assert_eq!(marks_all(&x.vm), m1, "cold ApplyStatusEffect must refuse with zero RNG draws/loads/writes");

    // 3c. Static array declaration (`array_dim != 1`) -> VmError::Script, zero writes/loads/draws/names.
    let bad_props = vec![
        decl_arr(&mut x.vm, "bEnabled", PropKind::Bool, 2),
        decl(&mut x.vm, "bOwnerDied", PropKind::Bool),
        decl(&mut x.vm, "bCanApplyStatusEffects", PropKind::Bool),
        decl(&mut x.vm, "bStatusEffectsCleared", PropKind::Bool),
        decl(&mut x.vm, "bUpdateAudio", PropKind::Bool),
        decl(&mut x.vm, "Owner", PropKind::Object { class: x.object }),
        decl(&mut x.vm, "LastPrimaryStatusEffect", PropKind::Object { class: x.object }),
        decl(&mut x.vm, "ActiveStatusEffects", PropKind::Array(Box::new(PropKind::Struct(x.ase_sid)))),
        decl(&mut x.vm, "OngoingEffects", PropKind::Array(Box::new(PropKind::Struct(x.ongoing_sid)))),
    ];
    let bad_comp_cls = def_class(&mut x.vm, "WillowGame.BadArrayDimComp", x.status_comp, bad_props);
    let bad_comp = x.vm.space.alloc(bad_comp_cls, "BadComp", None, Origin::Runtime).unwrap();
    let m2 = marks_all(&x.vm);
    let err_dim = tick_status_effects(&mut x.vm, bad_comp, 0.1).unwrap_err();
    assert!(matches!(err_dim, VmError::Script { .. }), "{err_dim:?}");
    assert_eq!(marks_all(&x.vm), m2);

    // 3d. Non-finite floats (NaN, +Inf, negative DeltaTime) -> VmError::Script, zero side effects.
    let m3 = marks_all(&x.vm);
    for bad_dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -0.05] {
        let err = tick_status_effects(&mut x.vm, comp, bad_dt).unwrap_err();
        assert!(matches!(err, VmError::Script { .. }), "dt={bad_dt}: {err:?}");
    }
    for bad_mod in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let err = x
            .vm
            .call(
                x.f_roll,
                Some(comp),
                vec![
                    Value::Object(None),
                    Value::None,
                    Value::None,
                    Value::None,
                    Value::Object(Some(ignite)),
                    Value::None,
                    Value::None,
                    Value::Object(None),
                    Value::Object(Some(reg)),
                    Value::Float(bad_mod),
                ],
            )
            .unwrap_err();
        assert!(matches!(err, VmError::Script { .. }), "mod={bad_mod}: {err:?}");
    }
    assert_eq!(marks_all(&x.vm), m3);

    // 3e. OngoingEffects length < 7 -> VmError::Script, zero writes.
    set(&mut x.vm, comp, "OngoingEffects", Value::array(Vec::new())).unwrap();
    let m4 = marks_all(&x.vm);
    let err_short = tick_status_effects(&mut x.vm, comp, 0.1).unwrap_err();
    assert!(matches!(err_short, VmError::Script { .. }), "{err_short:?}");
    assert_eq!(marks_all(&x.vm), m4);
    let ongoing = alloc_ongoing_zeros(&x.vm, x.ongoing_sid);
    set(&mut x.vm, comp, "OngoingEffects", ongoing).unwrap();

    // 3f. Active spreading (`StatusEffectDefinition.bCanSpread && SpreadTimeInterval > 0.0001`) -> NotRead before any write.
    let mut spread_entry = make_ase(&x, comp, Some(ignite), Some(reg), 5.0, 0.0, 0.0, 10.0, None);
    set(&mut x.vm, ignite, "bCanSpread", Value::Bool(true)).unwrap();
    set_struct_field(&mut spread_entry, 11, Value::Float(1.0), "test").unwrap();
    set(&mut x.vm, comp, "ActiveStatusEffects", Value::array(vec![spread_entry])).unwrap();
    let m5 = marks_all(&x.vm);
    let err_spread = tick_status_effects(&mut x.vm, comp, 0.1).unwrap_err();
    assert!(matches!(err_spread, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{err_spread:?}");
    assert_eq!(marks_all(&x.vm), m5);
    set(&mut x.vm, ignite, "bCanSpread", Value::Bool(false)).unwrap();

    // 3g. Non-empty ActiveEmitters on expiring entry -> NotRead before any write.
    let exp_entry = make_ase(&x, comp, Some(ignite), Some(reg), 0.1, 0.0, 0.0, 0.0, None);
    let em = x.vm.space.alloc(x.emitter_cls, "Em", None, Origin::Runtime).unwrap();
    set(&mut x.vm, comp, "ActiveStatusEffects", Value::array(vec![exp_entry])).unwrap();
    set(&mut x.vm, comp, "ActiveEmitters", Value::array(vec![Value::Object(Some(em))])).unwrap();
    let m6 = marks_all(&x.vm);
    let err_em = tick_status_effects(&mut x.vm, comp, 0.2).unwrap_err();
    assert!(matches!(err_em, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{err_em:?}");
    assert_eq!(marks_all(&x.vm), m6);
}

// ===============================================================================================================
// 4. RollChanceForStatusEffect gates, factors, shield/region overrides, level NotRead, dispatch
// ===============================================================================================================

#[test]
fn roll_chance_gates_and_multiplicative_factors() {
    let mut x = make_fx(ParityMode::Off, RegMode::HitPack);
    let pawn = x.vm.space.alloc(x.willow_pawn, "Victim", None, Origin::Runtime).unwrap();
    let inst_pawn = x.vm.space.alloc(x.willow_pawn, "ShooterPawn", None, Origin::Runtime).unwrap();
    let wpc = make_wpc(&mut x, "ShooterWPC");
    set(&mut x.vm, wpc, "Pawn", Value::Object(Some(inst_pawn))).unwrap();
    set(&mut x.vm, pawn, "ExpLevel", Value::Int(10)).unwrap();
    set(&mut x.vm, inst_pawn, "ExpLevel", Value::Int(10)).unwrap();
    set(&mut x.vm, wpc, "ExpLevel", Value::Int(10)).unwrap();

    let comp = make_comp(&mut x, Some(pawn), Some(pawn));
    let reg = x.vm.space.alloc(x.hit_region, "FleshReg", None, Origin::Runtime).unwrap();
    set(&mut x.vm, reg, "DefaultDamageSurfaceType", Value::Byte(1)).unwrap(); // Flesh
    let causer = x.vm.space.alloc(x.causer_cls, "Gun", None, Origin::Runtime).unwrap();

    // Flesh=100%, Shield=0% so we can deterministically test shield override vs flesh!
    let ignite = make_def(&mut x, "DefIgnite", 1, true, None, &[(1, 100.0), (3, 0.0)], 1.0);

    let call_roll = |x: &mut Fx,
                     inst: Option<ObjRef>,
                     def: Option<ObjRef>,
                     shield_dmg: f32,
                     causer: Option<ObjRef>,
                     hr: Option<ObjRef>,
                     extra: Option<f32>| {
        let mut sum = x.vm.space.classes.zero_value(&PropKind::Struct(x.summary_sid));
        let (idx_sh, _) = struct_field_decl(&x.vm, x.summary_sid, "DamageDealtToShields", "test").unwrap();
        set_struct_field(&mut sum, idx_sh, Value::Float(shield_dmg), "test").unwrap();
        let mut args = vec![
            Value::Object(inst),
            Value::None,
            Value::None,
            Value::None,
            Value::Object(def),
            sum,
            Value::None,
            Value::Object(causer),
            Value::Object(hr),
        ];
        if let Some(m) = extra {
            args.push(Value::Float(m));
        }
        x.vm.call(x.f_roll, Some(comp), args)
    };

    // Gate 1: !bEnabled -> 0 draws, 0 applies.
    set(&mut x.vm, comp, "bEnabled", Value::Bool(false)).unwrap();
    let d0 = x.vm.rng.draws();
    call_roll(&mut x, Some(wpc), Some(ignite), 0.0, Some(causer), Some(reg), None).unwrap();
    assert_eq!(x.vm.rng.draws(), d0);
    assert!(x.spy.borrow().apply_calls.is_empty());
    set(&mut x.vm, comp, "bEnabled", Value::Bool(true)).unwrap();

    // Gate 2: bOwnerDied -> 0 draws, 0 applies.
    set(&mut x.vm, comp, "bOwnerDied", Value::Bool(true)).unwrap();
    call_roll(&mut x, Some(wpc), Some(ignite), 0.0, Some(causer), Some(reg), None).unwrap();
    assert_eq!(x.vm.rng.draws(), d0);
    set(&mut x.vm, comp, "bOwnerDied", Value::Bool(false)).unwrap();

    // Gate 3: !bCanApplyStatusEffects -> 0 draws, 0 applies.
    set(&mut x.vm, comp, "bCanApplyStatusEffects", Value::Bool(false)).unwrap();
    call_roll(&mut x, Some(wpc), Some(ignite), 0.0, Some(causer), Some(reg), None).unwrap();
    assert_eq!(x.vm.rng.draws(), d0);
    set(&mut x.vm, comp, "bCanApplyStatusEffects", Value::Bool(true)).unwrap();

    // Gate 4: StatusEffectDefinition == None -> 0 draws.
    call_roll(&mut x, Some(wpc), None, 0.0, Some(causer), Some(reg), None).unwrap();
    assert_eq!(x.vm.rng.draws(), d0);

    // Gate 5: OwnerTarget.CanReceiveStatusEffects == false -> 0 draws.
    x.spy.borrow_mut().can_receive = false;
    call_roll(&mut x, Some(wpc), Some(ignite), 0.0, Some(causer), Some(reg), None).unwrap();
    assert_eq!(x.vm.rng.draws(), d0);
    x.spy.borrow_mut().can_receive = true;

    // Shield surface override: DamageDealtToShields > 0 picks surface 3 (0% chance) -> 0 draws, 0 applies!
    call_roll(&mut x, Some(wpc), Some(ignite), 12.0, Some(causer), Some(reg), None).unwrap();
    assert_eq!(x.vm.rng.draws(), d0);
    assert!(x.spy.borrow().apply_calls.is_empty());

    // HitRegion resistance override: overrides even 0% shield surface to 100% -> 1 draw, applies with bIsFromSpreading=false!
    set(&mut x.vm, reg, "StatusEffectResistanceOverride", Value::Object(Some(ignite))).unwrap();
    let ov_init = init_const(&x.vm, x.init_data_sid, 100.0, 1.0);
    set(&mut x.vm, reg, "StatusEffectBaseChanceOverride", ov_init).unwrap();
    call_roll(&mut x, Some(wpc), Some(ignite), 12.0, Some(causer), Some(reg), None).unwrap();
    assert_eq!(x.vm.rng.draws(), d0 + 1);
    assert_eq!(x.spy.borrow().apply_calls.len(), 1);
    assert_eq!(
        x.spy.borrow().apply_calls[0],
        (Some(wpc), Some(ignite), Some(causer), Some(reg), false)
    );
    set(&mut x.vm, reg, "StatusEffectResistanceOverride", Value::Object(None)).unwrap();

    // Friendly scale: zero friendly multiplier blocks proc (0 draws)!
    let globals = x.vm.space.alloc(x.globals_cls, "Globals", None, Origin::Runtime).unwrap();
    set(&mut x.vm, globals, "FriendlyStatusEffectChanceModifier", Value::Float(0.0)).unwrap();
    crate::hit::with_state(&x.vm, |s| s.globals = Some(globals)).unwrap();
    x.spy.borrow_mut().is_friendly = true;
    let d1 = x.vm.rng.draws();
    call_roll(&mut x, Some(wpc), Some(ignite), 0.0, Some(causer), Some(reg), None).unwrap();
    assert_eq!(x.vm.rng.draws(), d1, "Friendly scale 0.0 drops chance to 0 -> no RNG draw");
    x.spy.borrow_mut().is_friendly = false;

    // Multiplicative factors: base 50% * causer_fire(0.5) * causer_base(2.0) * causer_chance(2.0)
    // * inst_global(0.5) * inst_incendiary(2.0) * caller_mod(1.0) = 100% -> guaranteed proc!
    let ignite_50 = make_def(&mut x, "DefIgnite50", 1, true, None, &[(1, 50.0)], 1.0);
    {
        let mut st = x.spy.borrow_mut();
        st.causer_fire = 0.5;
        st.causer_base = 2.0;
        st.causer_chance = 2.0;
        st.apply_calls.clear();
    }
    set(&mut x.vm, wpc, "InstigatedStatusEffectStatusChanceModifier", Value::Float(0.5)).unwrap();
    set(&mut x.vm, wpc, "InstigatedIncendiaryStatusChanceModifier", Value::Float(2.0)).unwrap();
    let d2 = x.vm.rng.draws();
    call_roll(&mut x, Some(wpc), Some(ignite_50), 0.0, Some(causer), Some(reg), Some(1.0)).unwrap();
    assert_eq!(x.vm.rng.draws(), d2 + 1);
    assert_eq!(x.spy.borrow().apply_calls.len(), 1);

    // Caller ChanceModifier = 0.0 -> 0 draws, no apply.
    let d3 = x.vm.rng.draws();
    call_roll(&mut x, Some(wpc), Some(ignite_50), 0.0, Some(causer), Some(reg), Some(0.0)).unwrap();
    assert_eq!(x.vm.rng.draws(), d3);
    assert_eq!(x.spy.borrow().apply_calls.len(), 1);

    // Unequal levels -> NotRead with 0 RNG draws!
    set(&mut x.vm, pawn, "ExpLevel", Value::Int(15)).unwrap();
    let m_lvl = marks_all(&x.vm);
    let err_lvl = call_roll(&mut x, Some(wpc), Some(ignite_50), 0.0, Some(causer), Some(reg), Some(1.0)).unwrap_err();
    assert!(matches!(err_lvl, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{err_lvl:?}");
    assert_eq!(marks_all(&x.vm), m_lvl);
    set(&mut x.vm, pawn, "ExpLevel", Value::Int(10)).unwrap();

    // Debug guaranteed-proc flag bypasses 0% chance and draws 0 RNG.
    set(&mut x.vm, comp, "bAlwaysApplyStatusEffects", Value::Bool(true)).unwrap();
    let d4 = x.vm.rng.draws();
    call_roll(&mut x, Some(wpc), Some(ignite_50), 0.0, Some(causer), Some(reg), Some(0.0)).unwrap();
    assert_eq!(x.vm.rng.draws(), d4, "guaranteed flag bypasses FRand");
    assert_eq!(x.spy.borrow().apply_calls.len(), 2);
}

// ===============================================================================================================
// 5. Full §6 StatusEffectsComponent.Tick matrix
// ===============================================================================================================

#[test]
fn tick_once_per_type_ongoing_duration_and_dot_033_cadence_and_final_partial_and_event_41() {
    let mut x = make_fx(ParityMode::Off, RegMode::HitPack);
    enable_headless_status_effect_presentation(&mut x.vm).unwrap();

    // Set up WorldInfo -> Game -> GlobalSkillManager -> OwnerWPC -> OwnerPawn.
    let mgr = x.vm.space.alloc(x.skill_mgr, "SkillMgr", None, Origin::Runtime).unwrap();
    let gi = x.vm.space.alloc(x.game_info, "GameInfo", None, Origin::Runtime).unwrap();
    set(&mut x.vm, gi, "GlobalSkillManager", Value::Object(Some(mgr))).unwrap();
    let wi = x.vm.space.alloc(x.world_info, "WorldInfo", None, Origin::Runtime).unwrap();
    set(&mut x.vm, wi, "Game", Value::Object(Some(gi))).unwrap();

    let owner_wpc = make_wpc(&mut x, "OwnerWPC");
    set(&mut x.vm, owner_wpc, "WorldInfo", Value::Object(Some(wi))).unwrap();
    let pawn = x.vm.space.alloc(x.willow_pawn, "PlayerPawn", None, Origin::Runtime).unwrap();
    set(&mut x.vm, pawn, "Controller", Value::Object(Some(owner_wpc))).unwrap();
    set(&mut x.vm, owner_wpc, "Pawn", Value::Object(Some(pawn))).unwrap();

    let comp = make_comp(&mut x, Some(pawn), Some(pawn));
    let dt_status = x.vm.space.alloc(x.dmg_type_def, "DmgType_Incendiary_Status", None, Origin::Runtime).unwrap();
    let beh_end = x.vm.space.alloc(x.behavior_cls, "OnEndBeh", None, Origin::Runtime).unwrap();

    let ignite = make_def(&mut x, "DefIgnite", 1, true, Some(dt_status), &[(1, 30.0)], 1.0);
    set(&mut x.vm, ignite, "OnDurationEnd", Value::array(vec![Value::Object(Some(beh_end))])).unwrap();
    let shock = make_def(&mut x, "DefShock", 3, false, None, &[(1, 20.0)], 1.0);

    let reg_a = x.vm.space.alloc(x.hit_region, "RegA", None, Origin::Runtime).unwrap();
    let reg_b = x.vm.space.alloc(x.hit_region, "RegB", None, Origin::Runtime).unwrap();

    // Two active Ignite entries (type 1, DPS 100, durations 0.50 & 0.80) + one non-DoT Shock (type 3, dur 2.0).
    let e0 = make_ase(&x, comp, Some(ignite), Some(reg_a), 0.50, 0.0, 0.0, 100.0, Some(owner_wpc));
    let e1 = make_ase(&x, comp, Some(ignite), Some(reg_b), 0.80, 0.0, 0.0, 100.0, Some(owner_wpc));
    let e2 = make_ase(&x, comp, Some(shock), Some(reg_a), 2.00, 0.0, 0.0, 0.0, Some(owner_wpc));
    set(&mut x.vm, comp, "ActiveStatusEffects", Value::array(vec![e0, e1, e2])).unwrap();

    // Also attach a watcher to verify bCanApplyStatusEffects is false DURING TakeDamage.
    // We can check via a custom TakeDamage wrapper or by checking spy.take_damage_calls[..].4!
    // For non-lethal ticks, let's check via reading bCanApplyStatusEffects using a second TakeDamage check:
    // Actually our spy reads comp when lethal_clear_comp/lethal_die_comp is None? Let's test bCanApplyStatusEffects
    // explicitly in a dedicated assertion below, and set damage summary outputs here:
    {
        let mut st = x.spy.borrow_mut();
        st.take_damage_shield = 12.5;
        st.take_damage_final = 27.5;
    }

    // Tick 1: dt = 0.20 (below 0.33 -> NO DoT yet; OngoingEffects[1].Duration increments ONCE by 0.20, NOT 0.40!).
    tick_status_effects(&mut x.vm, comp, 0.20).unwrap();
    assert!(x.spy.borrow().take_damage_calls.is_empty());
    let (h1, s1, d1) = read_ongoing_slot(&x.vm, comp, 1);
    let (_, _, d3) = read_ongoing_slot(&x.vm, comp, 3);
    assert!((d1 - 0.20).abs() < 1e-5 && h1 == 0.0 && s1 == 0.0);
    assert!((d3 - 0.20).abs() < 1e-5);
    // Tail entry is Shock -> LastPrimaryStatusEffect updated to Shock and ReactToPrimaryStatusEffect called once.
    assert_eq!(get(&mut x.vm, comp, "LastPrimaryStatusEffect").unwrap(), Some(Value::Object(Some(shock))));
    assert_eq!(x.spy.borrow().react_primary_calls, vec![Some(shock)]);

    // Tick 2: dt = 0.20 -> AccumulatedTime = 0.40 > 0.33 on BOTH Ignite entries -> 2 DoT TakeDamage calls of 40.0 each!
    tick_status_effects(&mut x.vm, comp, 0.20).unwrap();
    assert_eq!(x.spy.borrow().take_damage_calls.len(), 2);
    for &(dmg, inst, src, _, _) in &x.spy.borrow().take_damage_calls {
        assert!((dmg - 40.0).abs() < 1e-3);
        assert_eq!(inst, Some(owner_wpc));
        assert_eq!(src, Some(x.dmg_src_status));
    }
    // bCanApplyStatusEffects restored to true afterwards!
    assert_eq!(get(&mut x.vm, comp, "bCanApplyStatusEffects").unwrap(), Some(Value::Bool(true)));
    // OngoingEffects[1] accumulated 2 * 12.5 shields = 25.0 and 2 * 27.5 health = 55.0, duration = 0.40.
    let (h1, s1, d1) = read_ongoing_slot(&x.vm, comp, 1);
    assert!((h1 - 55.0).abs() < 1e-4);
    assert!((s1 - 25.0).abs() < 1e-4);
    assert!((d1 - 0.40).abs() < 1e-4);
    // Each Ignite entry had 0.33 subtracted from AccumulatedTime (0.40 - 0.33 = 0.07).
    let (_, _, act_after_t2) = read_struct_array(&x.vm, comp, "ActiveStatusEffects", "test").unwrap();
    let (_, acc0) = struct_float(&x.vm, &act_after_t2[0], "AccumulatedTime", "test").unwrap();
    assert!((acc0 - 0.07).abs() < 1e-4);
    // LastPrimaryStatusEffect unchanged -> ReactToPrimaryStatusEffect NOT called again!
    assert_eq!(x.spy.borrow().react_primary_calls, vec![Some(shock)]);

    // Tick 3: dt = 0.20 -> entry 0 (duration 0.50, elapsed 0.40) clamps step_dt = 0.10, fires final partial tick
    // for (0.07 + 0.10) * 100 = 17.0, runs OnStatusEffectEnd + OnDurationEnd behavior, removes entry 0;
    // entry 1 (duration 0.80, elapsed 0.60, accum 0.27 <= 0.33) survives -> NO RemoveDenStat / NO skill event 41 yet!
    x.spy.borrow_mut().take_damage_calls.clear();
    tick_status_effects(&mut x.vm, comp, 0.20).unwrap();
    assert_eq!(x.spy.borrow().take_damage_calls.len(), 1);
    assert!((x.spy.borrow().take_damage_calls[0].0 - 17.0).abs() < 1e-2);
    assert_eq!(x.spy.borrow().on_end_calls, 1);
    assert_eq!(x.spy.borrow().behavior_calls, 1);
    assert!(x.spy.borrow().remove_den_calls.is_empty(), "entry 1 still has type 1");
    assert!(x.spy.borrow().skill_events.is_empty(), "event 41 must NOT fire until last of type expires");
    // OnStatusEffectEnd set bUpdateAudio = true, and step 6 ran UpdateAudio clearing bUpdateAudio = false!
    assert_eq!(get(&mut x.vm, comp, "bUpdateAudio").unwrap(), Some(Value::Bool(false)));
    assert!(x.vm.log.iter().any(|l| l == UPDATE_AUDIO_HEADLESS_LINE));

    // Tick 4: dt = 0.25 -> entry 1 (duration 0.80, elapsed 0.60) clamps step_dt = 0.20, fires final partial tick
    // for (0.27 + 0.20) * 100 = 47.0, expires -> now LAST of type 1! RemoveDenStat(1) AND NotifySkillEvent(41,
    // OwnerWPC, OwnerWPC, None, None, ignite) fire!
    x.spy.borrow_mut().take_damage_calls.clear();
    tick_status_effects(&mut x.vm, comp, 0.25).unwrap();
    assert_eq!(x.spy.borrow().take_damage_calls.len(), 1);
    assert!((x.spy.borrow().take_damage_calls[0].0 - 47.0).abs() < 1e-2);
    assert_eq!(x.spy.borrow().on_end_calls, 2);
    assert_eq!(x.spy.borrow().behavior_calls, 2);
    assert_eq!(x.spy.borrow().remove_den_calls, vec![1]);
    assert_eq!(
        x.spy.borrow().skill_events,
        vec![(SKILL_EVENT_STATUS_EFFECT_TYPE_END, Some(owner_wpc), Some(owner_wpc), Some(ignite))],
        "natural expiration must pass OwnerWPC as BOTH EventInstigator and EventRecipient"
    );

    // Tick 5: expire Shock (last remaining entry) -> LastPrimaryStatusEffect becomes None!
    tick_status_effects(&mut x.vm, comp, 2.0).unwrap();
    assert_eq!(get(&mut x.vm, comp, "LastPrimaryStatusEffect").unwrap(), Some(Value::Object(None)));
    assert_eq!(x.spy.borrow().react_primary_calls, vec![Some(shock), None]);
    assert_eq!(x.spy.borrow().remove_den_calls, vec![1, 3]);
    assert_eq!(x.spy.borrow().skill_events.len(), 2);
    assert_eq!(x.spy.borrow().skill_events[1], (41, Some(owner_wpc), Some(owner_wpc), Some(shock)));
}

#[test]
fn tick_lethal_dot_returns_immediately_skipping_remaining_entries_step5_and_step6() {
    let mut x = make_fx(ParityMode::Off, RegMode::HitPack);
    enable_headless_status_effect_presentation(&mut x.vm).unwrap();

    let pawn = x.vm.space.alloc(x.willow_pawn, "Pawn", None, Origin::Runtime).unwrap();
    let comp = make_comp(&mut x, Some(pawn), Some(pawn));
    let dt = x.vm.space.alloc(x.dmg_type_def, "DmgStatus", None, Origin::Runtime).unwrap();
    let ignite = make_def(&mut x, "DefIgnite", 1, true, Some(dt), &[(1, 30.0)], 1.0);
    let shock = make_def(&mut x, "DefShock", 3, true, Some(dt), &[(1, 30.0)], 1.0);

    // Pre-set LastPrimaryStatusEffect = shock and bUpdateAudio = true so we can prove BOTH step 5 & step 6 are skipped!
    set(&mut x.vm, comp, "LastPrimaryStatusEffect", Value::Object(Some(shock))).unwrap();
    set(&mut x.vm, comp, "bUpdateAudio", Value::Bool(true)).unwrap();

    let e0 = make_ase(&x, comp, Some(ignite), None, 5.0, 0.0, 0.30, 100.0, None);
    let e1 = make_ase(&x, comp, Some(shock), None, 5.0, 0.0, 0.30, 100.0, None);
    set(&mut x.vm, comp, "ActiveStatusEffects", Value::array(vec![e0, e1])).unwrap();

    // Lethal DoT on entry 0 simulates ClearAllStatusEffects: sets bStatusEffectsCleared=true & clears array.
    x.spy.borrow_mut().lethal_clear_comp = Some(comp);
    x.vm.log.clear();

    tick_status_effects(&mut x.vm, comp, 0.10).unwrap();

    // Only entry 0's TakeDamage ran, and bCanApplyStatusEffects was false during it and restored to true after.
    assert_eq!(x.spy.borrow().take_damage_calls.len(), 1);
    assert!(!x.spy.borrow().take_damage_calls[0].4, "bCanApplyStatusEffects must be false during DoT TakeDamage");
    assert_eq!(get(&mut x.vm, comp, "bCanApplyStatusEffects").unwrap(), Some(Value::Bool(true)));
    // LOW-4 (commit 672bce4): step 5 (LastPrimaryStatusEffect) and step 6 (UpdateAudio) were BOTH skipped!
    assert_eq!(get(&mut x.vm, comp, "LastPrimaryStatusEffect").unwrap(), Some(Value::Object(Some(shock))));
    assert!(x.spy.borrow().react_primary_calls.is_empty(), "step 5 ReactToPrimaryStatusEffect must be skipped");
    assert_eq!(get(&mut x.vm, comp, "bUpdateAudio").unwrap(), Some(Value::Bool(true)), "step 6 UpdateAudio must be skipped");
    assert!(!x.vm.log.iter().any(|l| l == UPDATE_AUDIO_HEADLESS_LINE));

    // Also test bOwnerDied = true during TakeDamage on entry 0 -> entry 1 is untouched and steps 5/6 skipped.
    let comp2 = make_comp(&mut x, Some(pawn), Some(pawn));
    set(&mut x.vm, comp2, "LastPrimaryStatusEffect", Value::Object(Some(ignite))).unwrap();
    set(&mut x.vm, comp2, "bUpdateAudio", Value::Bool(true)).unwrap();
    let e0b = make_ase(&x, comp2, Some(ignite), None, 5.0, 0.0, 0.30, 100.0, None);
    let e1b = make_ase(&x, comp2, Some(shock), None, 5.0, 0.0, 0.30, 100.0, None);
    set(&mut x.vm, comp2, "ActiveStatusEffects", Value::array(vec![e0b, e1b])).unwrap();
    {
        let mut st = x.spy.borrow_mut();
        st.take_damage_calls.clear();
        st.lethal_clear_comp = None;
        st.lethal_die_comp = Some(comp2);
    }

    tick_status_effects(&mut x.vm, comp2, 0.10).unwrap();
    assert_eq!(x.spy.borrow().take_damage_calls.len(), 1);
    let (_, _, rem_entries) = read_struct_array(&x.vm, comp2, "ActiveStatusEffects", "test").unwrap();
    let (_, e1_elapsed) = struct_float(&x.vm, &rem_entries[1], "TotalElapsedTime", "test").unwrap();
    assert_eq!(e1_elapsed, 0.0, "entry 1 must not be ticked after lethal abort on entry 0");
    assert_eq!(get(&mut x.vm, comp2, "LastPrimaryStatusEffect").unwrap(), Some(Value::Object(Some(ignite))));
    assert!(x.spy.borrow().react_primary_calls.is_empty());
    assert_eq!(get(&mut x.vm, comp2, "bUpdateAudio").unwrap(), Some(Value::Bool(true)));
}

#[test]
fn tick_last_primary_tail_priority_and_entry_gate_noop() {
    let mut x = make_fx(ParityMode::Off, RegMode::HitPack);
    let pawn = x.vm.space.alloc(x.willow_pawn, "Pawn", None, Origin::Runtime).unwrap();
    let comp = make_comp(&mut x, Some(pawn), Some(pawn));
    let def_a = make_def(&mut x, "DefA", 1, false, None, &[], 1.0);
    let def_b = make_def(&mut x, "DefB", 4, false, None, &[], 1.0);

    // Entry gate: !bEnabled -> 0 writes.
    let e_a = make_ase(&x, comp, Some(def_a), None, 5.0, 0.0, 0.0, 0.0, None);
    let e_b = make_ase(&x, comp, Some(def_b), None, 0.5, 0.0, 0.0, 0.0, None);
    set(&mut x.vm, comp, "ActiveStatusEffects", Value::array(vec![e_a, e_b])).unwrap();
    set(&mut x.vm, comp, "bEnabled", Value::Bool(false)).unwrap();
    let m0 = marks_all(&x.vm);
    tick_status_effects(&mut x.vm, comp, 0.2).unwrap();
    assert_eq!(marks_all(&x.vm), m0);

    // Enable -> tail is def_b -> LastPrimaryStatusEffect becomes def_b.
    set(&mut x.vm, comp, "bEnabled", Value::Bool(true)).unwrap();
    tick_status_effects(&mut x.vm, comp, 0.2).unwrap();
    assert_eq!(get(&mut x.vm, comp, "LastPrimaryStatusEffect").unwrap(), Some(Value::Object(Some(def_b))));
    assert_eq!(x.spy.borrow().react_primary_calls, vec![Some(def_b)]);

    // Expire tail def_b -> remaining tail is def_a -> LastPrimaryStatusEffect becomes def_a.
    enable_headless_status_effect_presentation(&mut x.vm).unwrap();
    tick_status_effects(&mut x.vm, comp, 0.5).unwrap();
    assert_eq!(get(&mut x.vm, comp, "LastPrimaryStatusEffect").unwrap(), Some(Value::Object(Some(def_a))));
    assert_eq!(x.spy.borrow().react_primary_calls, vec![Some(def_b), Some(def_a)]);
}

// ===============================================================================================================
// 6. Hub Ruling 1 presentation stand-ins (opt-in vs default NotPorted)
// ===============================================================================================================

#[test]
fn hub_ruling_1_presentation_standins_refuse_by_default_and_log_when_opted_in() {
    let mut x = make_fx(ParityMode::Off, RegMode::HitPack);
    let comp = make_comp(&mut x, None, None);
    let em = x.vm.space.alloc(x.emitter_cls, "Em", None, Origin::Runtime).unwrap();
    set(&mut x.vm, comp, "bUpdateAudio", Value::Bool(true)).unwrap();

    // Default OFF: all 6 refuse typed NotPorted with zero writes/loads/draws/names!
    let sock = x.vm.space.names.intern("HeadSocket");
    let m0 = marks_all(&x.vm);
    for (func, recv, args) in [
        (x.f_get_emitter, comp, vec![Value::Object(None), Value::Name(sock), Value::Bool(true)]),
        (x.f_emitter_update, em, vec![Value::Byte(1), Value::Bool(true)]),
        (x.f_update_body, comp, Vec::new()),
        (x.f_update_audio, comp, Vec::new()),
        (x.f_start_sound, comp, vec![Value::Byte(1)]),
        (x.f_stop_sound, comp, vec![Value::Byte(1), Value::Bool(false)]),
    ] {
        let err = x.vm.call(func, Some(recv), args).unwrap_err();
        assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotPorted), "{err:?}");
    }
    assert_eq!(marks_all(&x.vm), m0);
    assert_eq!(get(&mut x.vm, comp, "bUpdateAudio").unwrap(), Some(Value::Bool(true)));

    // Enable via HeadlessStatusEffectPresentation (and double-enable refuses).
    enable_headless_status_effect_presentation(&mut x.vm).unwrap();
    assert!(x.vm.log.iter().any(|l| l == HEADLESS_STATUS_EFFECT_PRESENTATION_INPUT));
    assert!(matches!(
        enable_headless_status_effect_presentation(&mut x.vm),
        Err(VmError::Registration { .. })
    ));

    // All 6 succeed and log harness input; UpdateAudio still clears bUpdateAudio = false.
    assert_eq!(
        x.vm.call(x.f_get_emitter, Some(comp), vec![Value::Object(None), Value::Name(sock), Value::Bool(true)]).unwrap().ret,
        Value::Object(None)
    );
    x.vm.call(x.f_emitter_update, Some(em), vec![Value::Byte(1), Value::Bool(true)]).unwrap();
    x.vm.call(x.f_update_body, Some(comp), Vec::new()).unwrap();
    x.vm.call(x.f_update_audio, Some(comp), Vec::new()).unwrap();
    x.vm.call(x.f_start_sound, Some(comp), vec![Value::Byte(1)]).unwrap();
    x.vm.call(x.f_stop_sound, Some(comp), vec![Value::Byte(1), Value::Bool(false)]).unwrap();

    assert_eq!(get(&mut x.vm, comp, "bUpdateAudio").unwrap(), Some(Value::Bool(false)));
    for expected in [
        GET_EMITTER_HEADLESS_LINE,
        EMITTER_UPDATE_EFFECT_HEADLESS_LINE,
        UPDATE_BODY_CONSUMPTION_HEADLESS_LINE,
        UPDATE_AUDIO_HEADLESS_LINE,
        START_EFFECT_SOUND_HEADLESS_LINE,
        STOP_EFFECT_SOUND_HEADLESS_LINE,
    ] {
        assert!(x.vm.log.iter().any(|l| l == expected), "missing log line: {expected}");
    }

    // Also verify `bleed_natives::enable_headless_presentation` unlocks these stand-ins (Hub Ruling 1 extends 2026-12-04-05).
    let mut x2 = make_fx(ParityMode::Off, RegMode::HitPack);
    let comp2 = make_comp(&mut x2, None, None);
    set(&mut x2.vm, comp2, "bUpdateAudio", Value::Bool(true)).unwrap();
    crate::bleed_natives::enable_headless_presentation(&mut x2.vm).unwrap();
    x2.vm.call(x2.f_update_audio, Some(comp2), Vec::new()).unwrap();
    assert_eq!(get(&mut x2.vm, comp2, "bUpdateAudio").unwrap(), Some(Value::Bool(false)));
}

#[test]
fn tick_infinite_duration_and_per_element_chance_modifiers_and_preflight_vs_partial_writes() {
    use ow_core::notyet::PARTIAL_WRITES_PREFIX;

    let mut x = make_fx(ParityMode::Off, RegMode::HitPack);
    let pawn = x.vm.space.alloc(x.willow_pawn, "Pawn", None, Origin::Runtime).unwrap();
    let wpc = make_wpc(&mut x, "WPC");
    let comp = make_comp(&mut x, Some(pawn), Some(pawn));
    let dt = x.vm.space.alloc(x.dmg_type_def, "DmgStatus", None, Origin::Runtime).unwrap();
    let reg = x.vm.space.alloc(x.hit_region, "Reg", None, Origin::Runtime).unwrap();
    set(&mut x.vm, reg, "DefaultDamageSurfaceType", Value::Byte(1)).unwrap();

    // 1. Infinite-duration effect: accumulates OngoingEffects.Duration and TotalElapsedTime, NEVER ticks DoT or expires.
    let inf_def = make_def(&mut x, "DefInf", 2, true, Some(dt), &[(1, 100.0)], 1.0);
    let mut inf_entry = make_ase(&x, comp, Some(inf_def), Some(reg), 0.1, 0.0, 0.0, 50.0, Some(wpc));
    set_struct_field(&mut inf_entry, 10, Value::Bool(true), "test").unwrap(); // bIsInfiniteDuration = true
    set(&mut x.vm, comp, "ActiveStatusEffects", Value::array(vec![inf_entry])).unwrap();

    tick_status_effects(&mut x.vm, comp, 1.0).unwrap();
    assert!(x.spy.borrow().take_damage_calls.is_empty(), "infinite duration must not deal DoT");
    let (_, _, active) = read_struct_array(&x.vm, comp, "ActiveStatusEffects", "test").unwrap();
    assert_eq!(active.len(), 1, "infinite duration must not expire");
    let (_, elapsed) = struct_float(&x.vm, &active[0], "TotalElapsedTime", "test").unwrap();
    assert!((elapsed - 1.0).abs() < 1e-4);
    let (_, _, d2) = read_ongoing_slot(&x.vm, comp, 2);
    assert!((d2 - 1.0).abs() < 1e-4);

    // 2. Per-element chance modifiers: Corrosive (2), Shock (3), Amp (4) set to 0.0 block proc with 0 RNG draws.
    for (ty, field) in [
        (2u8, "InstigatedCorrosiveStatusChanceModifier"),
        (3u8, "InstigatedShockStatusChanceModifier"),
        (4u8, "InstigatedAmpStatusChanceModifier"),
    ] {
        let def = make_def(&mut x, &format!("DefElem{ty}"), ty, false, None, &[(1, 100.0)], 1.0);
        set(&mut x.vm, wpc, field, Value::Float(0.0)).unwrap();
        let d0 = x.vm.rng.draws();
        x.vm
            .call(
                x.f_roll,
                Some(comp),
                vec![
                    Value::Object(Some(wpc)),
                    Value::None,
                    Value::None,
                    Value::None,
                    Value::Object(Some(def)),
                    Value::None,
                    Value::None,
                    Value::Object(None),
                    Value::Object(Some(reg)),
                    Value::Float(1.0),
                ],
            )
            .unwrap();
        assert_eq!(x.vm.rng.draws(), d0, "{field}=0 must skip RNG draw");
        set(&mut x.vm, wpc, field, Value::Float(1.0)).unwrap();
    }

    // 3. Unsupported OwnerTarget (declares no ReactToPrimaryStatusEffect) when primary changes -> NotRead, 0 writes, NO partial-writes prefix!
    let plain_target = x.vm.space.alloc(x.object, "PlainTarget", None, Origin::Runtime).unwrap();
    let comp_bad_t = make_comp(&mut x, Some(pawn), Some(plain_target));
    let e_change = make_ase(&x, comp_bad_t, Some(inf_def), Some(reg), 5.0, 0.0, 0.0, 0.0, None);
    set(&mut x.vm, comp_bad_t, "ActiveStatusEffects", Value::array(vec![e_change])).unwrap();
    let m0 = marks_all(&x.vm);
    let err_react = tick_status_effects(&mut x.vm, comp_bad_t, 0.1).unwrap_err();
    match err_react {
        VmError::NotYet(ref n) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert!(!n.what.starts_with(PARTIAL_WRITES_PREFIX), "preflight refusal must not carry prefix: {n}");
        }
        other => panic!("expected NotRead, got {other:?}"),
    }
    assert_eq!(marks_all(&x.vm), m0);

    // 4. bUpdateAudio = true with headless presentation OFF -> NotPorted in preflight (0 writes, NO prefix!).
    let comp_audio = make_comp(&mut x, Some(pawn), Some(pawn));
    set(&mut x.vm, comp_audio, "bUpdateAudio", Value::Bool(true)).unwrap();
    let m1 = marks_all(&x.vm);
    let err_audio = tick_status_effects(&mut x.vm, comp_audio, 0.1).unwrap_err();
    match err_audio {
        VmError::NotYet(ref n) => {
            assert_eq!(n.missing, Missing::NotPorted);
            assert!(!n.what.starts_with(PARTIAL_WRITES_PREFIX), "preflight refusal must not carry prefix: {n}");
        }
        other => panic!("expected NotPorted, got {other:?}"),
    }
    assert_eq!(marks_all(&x.vm), m1);

    // 5. Expiring entry whose OnDurationEnd behavior has an incomplete kernel-info record (no NextExecutionDelayTime)
    //    refuses write-free in preflight, preserving full VM state (no elapsed/removal writes, NO PARTIAL_WRITES_PREFIX).
    let bad_kinfo_field = decl(&mut x.vm, "bIsInitialRunOfThisBehavior", PropKind::Bool);
    let bad_kinfo_sid = x
        .vm
        .space
        .classes
        .define_struct("Engine.BadKernelInfo", None, vec![bad_kinfo_field])
        .unwrap();
    let bad_ev_sid = x
        .vm
        .space
        .classes
        .define_struct("Engine.BadEventData", None, Vec::new())
        .unwrap();
    let bad_beh_cls = def_class(&mut x.vm, "WillowGame.BadDurationEndBehavior", x.object, Vec::new());
    add_method_native(
        &mut x.vm,
        bad_beh_cls,
        "WillowGame.BadDurationEndBehavior",
        "ApplyBehavior",
        &[
            ("SelfObject", PropKind::Object { class: x.object }, 0),
            ("KernelInfo", PropKind::Struct(bad_kinfo_sid), CPF_OUT_PARM),
            ("Instigator", PropKind::Object { class: x.object }, 0),
            ("Other", PropKind::Object { class: x.object }, 0),
            ("EventData", PropKind::Struct(bad_ev_sid), 0),
        ],
        None,
        |_| Ok(Value::None),
    );
    let bad_beh = x.vm.space.alloc(bad_beh_cls, "BadBeh", None, Origin::Runtime).unwrap();
    let comp_bad_beh = make_comp(&mut x, Some(pawn), Some(pawn));
    let def_bad_beh = make_def(&mut x, "DefBadBeh", 4, false, None, &[], 1.0);
    set(&mut x.vm, def_bad_beh, "OnDurationEnd", Value::array(vec![Value::Object(Some(bad_beh))])).unwrap();
    let e_bad_beh = make_ase(&x, comp_bad_beh, Some(def_bad_beh), Some(reg), 0.1, 0.0, 0.0, 0.0, None);
    set(&mut x.vm, comp_bad_beh, "ActiveStatusEffects", Value::array(vec![e_bad_beh.clone()])).unwrap();
    let m_beh = marks_all(&x.vm);
    let err_beh = tick_status_effects(&mut x.vm, comp_bad_beh, 0.2).unwrap_err();
    match err_beh {
        VmError::NotYet(ref n) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert!(
                !n.what.starts_with(PARTIAL_WRITES_PREFIX),
                "expiration behavior preflight refusal must not carry PARTIAL_WRITES_PREFIX: {n}"
            );
        }
        other => panic!("expected NotRead, got {other:?}"),
    }
    assert_eq!(marks_all(&x.vm), m_beh, "refusal must preserve full VM state");
    assert_eq!(
        get(&mut x.vm, comp_bad_beh, "ActiveStatusEffects").unwrap(),
        Some(Value::array(vec![e_bad_beh]))
    );

    // 6. Expiring entry with bUpdateAudio=false initially + OnStatusEffectEnd + headless presentation OFF
    //    must refuse NotPorted in PREFLIGHT (0 writes, NO partial-writes prefix)!
    let comp_exp_audio = make_comp(&mut x, Some(pawn), Some(pawn));
    let non_dot = make_def(&mut x, "DefNonDot", 4, false, None, &[], 1.0);
    let e_exp = make_ase(&x, comp_exp_audio, Some(non_dot), Some(reg), 0.1, 0.0, 0.0, 0.0, None);
    set(&mut x.vm, comp_exp_audio, "ActiveStatusEffects", Value::array(vec![e_exp])).unwrap();
    set(&mut x.vm, comp_exp_audio, "bUpdateAudio", Value::Bool(false)).unwrap();
    let m_exp = marks_all(&x.vm);
    let err_exp = tick_status_effects(&mut x.vm, comp_exp_audio, 0.2).unwrap_err();
    match err_exp {
        VmError::NotYet(ref n) => {
            assert_eq!(n.missing, Missing::NotPorted);
            assert!(
                !n.what.starts_with(PARTIAL_WRITES_PREFIX),
                "expiring UpdateAudio preflight refusal must not carry prefix: {n}"
            );
        }
        other => panic!("expected NotPorted, got {other:?}"),
    }
    assert_eq!(marks_all(&x.vm), m_exp);
}

#[test]
fn cooked_script_presentation_functions_override_in_off_and_stay_bytecode_in_reference() {
    use ow_package::testkit::script::{Asm, CPF_OPT, Param};

    const SCRIPT: u32 = 0x1 | 0x2 | 0x20000;
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "ow_status_effects_script_ov_{}_{n}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let core = {
        let mut t = ScriptToy::new(&[]);
        t.class("Object", 0);
        t.build()
    };
    let willow = {
        let mut t = ScriptToy::new(&["Bool", "Byte", "Name", "Object"]);
        let c = t.p.add_import("Core", "Package", 0, "Core");
        let obj = t.p.add_import("Core", "Class", c, "Object");
        let comp = t.class("StatusEffectsComponent", obj);
        t.prop("Bool", comp, "bUpdateAudio", 0, 0);
        t.function(
            comp,
            "GetEmitterForSocketRegion",
            &[
                Param { type_ref: obj, ..Param::new("Object", "HitRegion") },
                Param::new("Name", "SocketName"),
                Param { flags: CPF_OPT, ..Param::new("Bool", "bCreateNew") },
            ],
            Some(("Object", obj)),
            &[],
            &FunctionSpec::new(SCRIPT, "GetEmitterForSocketRegion"),
            |_| {
                let mut a = Asm::new();
                a.stmt().return_nothing();
                a.end();
                Some(a)
            },
        );
        t.function(
            comp,
            "UpdateAudio",
            &[],
            None,
            &[],
            &FunctionSpec::new(SCRIPT, "UpdateAudio"),
            |_| {
                let mut a = Asm::new();
                a.stmt().return_nothing();
                a.end();
                Some(a)
            },
        );
        let emitter = t.class("StatusEffectReplicatedEmitter", obj);
        t.function(
            emitter,
            "UpdateEffect",
            &[Param::new("Byte", "Type"), Param::new("Bool", "bEnabled")],
            None,
            &[],
            &FunctionSpec::new(SCRIPT, "UpdateEffect"),
            |_| {
                let mut a = Asm::new();
                a.stmt().return_nothing();
                a.end();
                Some(a)
            },
        );
        t.build()
    };

    let files = [("Core.upk", core.as_slice()), ("WillowGame.upk", willow.as_slice())];

    // 1. ParityMode::Off: hit::Pack overrides all 3 cooked script functions via override_script.
    let defs_off =
        DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm_off = Vm::new(ObjectSpace::new(), defs_off, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    crate::hit::Pack.register(&mut vm_off).unwrap();
    let comp_cls = vm_off.find_class("WillowGame.StatusEffectsComponent").unwrap();
    let em_cls = vm_off.find_class("WillowGame.StatusEffectReplicatedEmitter").unwrap();
    let comp = vm_off.space.alloc(comp_cls, "Comp", None, Origin::Runtime).unwrap();
    let em = vm_off.space.alloc(em_cls, "Em", None, Origin::Runtime).unwrap();
    set(&mut vm_off, comp, "bUpdateAudio", Value::Bool(true)).unwrap();
    let f_get = vm_off.find_function(GET_EMITTER_FOR_SOCKET_REGION).unwrap();
    let f_upd = vm_off.find_function(EMITTER_UPDATE_EFFECT).unwrap();
    let f_aud = vm_off.find_function(UPDATE_AUDIO).unwrap();
    let sock = vm_off.space.names.intern("Sock");

    // Default Off -> all 3 refuse NotPorted with zero writes!
    let m0 = marks_all(&vm_off);
    assert!(matches!(
        vm_off.call(f_get, Some(comp), vec![Value::Object(None), Value::Name(sock), Value::Bool(true)]),
        Err(VmError::NotYet(ref n)) if n.missing == Missing::NotPorted
    ));
    assert!(matches!(
        vm_off.call(f_upd, Some(em), vec![Value::Byte(1), Value::Bool(true)]),
        Err(VmError::NotYet(ref n)) if n.missing == Missing::NotPorted
    ));
    assert!(matches!(
        vm_off.call(f_aud, Some(comp), Vec::new()),
        Err(VmError::NotYet(ref n)) if n.missing == Missing::NotPorted
    ));
    assert_eq!(marks_all(&vm_off), m0);

    // Opt in -> all 3 succeed and log; UpdateAudio clears bUpdateAudio = false.
    enable_headless_status_effect_presentation(&mut vm_off).unwrap();
    assert_eq!(
        vm_off
            .call(f_get, Some(comp), vec![Value::Object(None), Value::Name(sock), Value::Bool(true)])
            .unwrap()
            .ret,
        Value::Object(None)
    );
    vm_off.call(f_upd, Some(em), vec![Value::Byte(1), Value::Bool(true)]).unwrap();
    vm_off.call(f_aud, Some(comp), Vec::new()).unwrap();
    assert_eq!(get(&mut vm_off, comp, "bUpdateAudio").unwrap(), Some(Value::Bool(false)));
    assert!(vm_off.log.iter().any(|l| l == GET_EMITTER_HEADLESS_LINE));
    assert!(vm_off.log.iter().any(|l| l == EMITTER_UPDATE_EFFECT_HEADLESS_LINE));
    assert!(vm_off.log.iter().any(|l| l == UPDATE_AUDIO_HEADLESS_LINE));

    // 2. ParityMode::Reference: hit::Pack does NOT override any of the 3 script functions; their bytecode runs!
    let defs_ref =
        DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, ParityMode::Reference).unwrap();
    let mut vm_ref = Vm::new(
        ObjectSpace::new(),
        defs_ref,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Reference,
    );
    crate::hit::Pack.register(&mut vm_ref).unwrap();
    let comp_cls_r = vm_ref.find_class("WillowGame.StatusEffectsComponent").unwrap();
    let em_cls_r = vm_ref.find_class("WillowGame.StatusEffectReplicatedEmitter").unwrap();
    let comp_r = vm_ref.space.alloc(comp_cls_r, "Comp", None, Origin::Runtime).unwrap();
    let em_r = vm_ref.space.alloc(em_cls_r, "Em", None, Origin::Runtime).unwrap();
    set(&mut vm_ref, comp_r, "bUpdateAudio", Value::Bool(true)).unwrap();
    let f_get_r = vm_ref.find_function(GET_EMITTER_FOR_SOCKET_REGION).unwrap();
    let f_upd_r = vm_ref.find_function(EMITTER_UPDATE_EFFECT).unwrap();
    let f_aud_r = vm_ref.find_function(UPDATE_AUDIO).unwrap();
    let sock_r = vm_ref.space.names.intern("Sock");
    vm_ref
        .call(f_get_r, Some(comp_r), vec![Value::Object(None), Value::Name(sock_r), Value::Bool(true)])
        .unwrap();
    vm_ref.call(f_upd_r, Some(em_r), vec![Value::Byte(1), Value::Bool(true)]).unwrap();
    vm_ref.call(f_aud_r, Some(comp_r), Vec::new()).unwrap();
    assert_eq!(get(&mut vm_ref, comp_r, "bUpdateAudio").unwrap(), Some(Value::Bool(true)));
    assert!(vm_ref.log.is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}

// ===============================================================================================================
// 9. Review r1 -> r2 targeted regressions (Findings 1-7)
// ===============================================================================================================

#[test]
fn dot_preflight_and_cleanup_restore_can_apply_and_release_pipeline_on_every_exit() {
    use ow_core::notyet::PARTIAL_WRITES_PREFIX;

    let mut x = make_fx(ParityMode::Off, RegMode::HitPack);
    enable_headless_status_effect_presentation(&mut x.vm).unwrap();

    let dt_status = x.vm.space.alloc(x.dmg_type_def, "DT_Dot", None, Origin::Runtime).unwrap();
    let ignite = make_def(&mut x, "DefIgnite", 1, true, Some(dt_status), &[(1, 30.0)], 1.0);
    let reg = x.vm.space.alloc(x.hit_region, "Reg", None, Origin::Runtime).unwrap();

    // 1. Runtime TakeDamage error restores bCanApplyStatusEffects=true AND releases acquired pipeline.
    let err_pawn_cls = def_class(&mut x.vm, "WillowGame.ErrDotPawn", x.object, Vec::new());
    add_method_native(
        &mut x.vm,
        err_pawn_cls,
        "WillowGame.ErrDotPawn",
        "TakeDamage",
        &[("Damage", PropKind::Float, 0)],
        None,
        |_| Err(NotYet::not_read("simulated mid-dot failure", RECORD).into()),
    );
    let err_pawn = x.vm.space.alloc(err_pawn_cls, "ErrPawn", None, Origin::Runtime).unwrap();
    let comp_err = make_comp(&mut x, Some(err_pawn), None);
    let e_err = make_ase(&x, comp_err, Some(ignite), Some(reg), 5.0, 0.0, 0.30, 100.0, None);
    set(&mut x.vm, comp_err, "ActiveStatusEffects", Value::array(vec![e_err])).unwrap();
    let e = tick_status_effects(&mut x.vm, comp_err, 0.10).unwrap_err();
    assert!(matches!(e, VmError::NotYet(ref n) if n.what.starts_with(PARTIAL_WRITES_PREFIX)), "{e:?}");
    assert_eq!(
        get(&mut x.vm, comp_err, "bCanApplyStatusEffects").unwrap(),
        Some(Value::Bool(true)),
        "bCanApplyStatusEffects must be restored on TakeDamage error"
    );
    let (_, in_use_after_err) = crate::hit::pipeline_counts(&x.vm).unwrap();
    assert_eq!(in_use_after_err, 0, "pipeline must be released on TakeDamage error");

    // 2. Runtime non-finite DamageSummary.FinalDamage restores bCanApplyStatusEffects AND releases pipeline.
    let nan_pawn_cls = def_class(&mut x.vm, "WillowGame.NanSummaryPawn", x.object, Vec::new());
    let summary_sid = x.summary_sid;
    add_method_native(
        &mut x.vm,
        nan_pawn_cls,
        "WillowGame.NanSummaryPawn",
        "TakeDamage",
        &[
            ("Damage", PropKind::Float, 0),
            ("Pipeline", PropKind::Object { class: x.object }, 0),
        ],
        None,
        move |c| {
            if let Value::Object(Some(pipe)) = c.arg(1)? {
                let mut sum = c.vm.space.classes.zero_value(&PropKind::Struct(summary_sid));
                let (idx_fin, _) = struct_field_decl(c.vm, summary_sid, "FinalDamage", "test")?;
                set_struct_field(&mut sum, idx_fin, Value::Float(f32::NAN), "test")?;
                set(c.vm, *pipe, "DamageSummary", sum)?;
            }
            Ok(Value::None)
        },
    );
    let nan_pawn = x.vm.space.alloc(nan_pawn_cls, "NanPawn", None, Origin::Runtime).unwrap();
    let comp_nan = make_comp(&mut x, Some(nan_pawn), None);
    let e_nan = make_ase(&x, comp_nan, Some(ignite), Some(reg), 5.0, 0.0, 0.30, 100.0, None);
    set(&mut x.vm, comp_nan, "ActiveStatusEffects", Value::array(vec![e_nan])).unwrap();
    let e_nan_res = tick_status_effects(&mut x.vm, comp_nan, 0.10).unwrap_err();
    assert!(matches!(e_nan_res, VmError::Script { .. }), "{e_nan_res:?}");
    assert_eq!(
        get(&mut x.vm, comp_nan, "bCanApplyStatusEffects").unwrap(),
        Some(Value::Bool(true)),
        "bCanApplyStatusEffects must stay true after non-finite DamageSummary"
    );
    let (_, in_use_after_nan) = crate::hit::pipeline_counts(&x.vm).unwrap();
    assert_eq!(in_use_after_nan, 0, "pipeline must be released after non-finite DamageSummary");

    // 3. Synthetic WillowDamagePipeline without loaded package defaults refuses in preflight with 0 writes.
    let mut vm_no_pkg = Vm::new(
        ObjectSpace::new(),
        DefStore::new_empty(),
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let obj = vm_no_pkg.space.classes.define("Core.Object", None, Vec::new()).unwrap();
    let o = PropKind::Object { class: obj };
    let byte = PropKind::Byte { enum_: None };
    let cls_k = PropKind::Class { meta: obj };
    let pipe_props = vec![
        decl(&mut vm_no_pkg, "DamageTypeDef", o.clone()),
        decl(&mut vm_no_pkg, "ImpactDefinition", o.clone()),
        decl(&mut vm_no_pkg, "bCanHitFriendly", PropKind::Bool),
        decl(&mut vm_no_pkg, "DirectHitObject", o.clone()),
    ];
    let _pipe_synth = def_class(&mut vm_no_pkg, "WillowGame.WillowDamagePipeline", obj, pipe_props);
    let ong_fields = vec![
        decl(&mut vm_no_pkg, "TotalDamageDealtToHealth", PropKind::Float),
        decl(&mut vm_no_pkg, "TotalDamageDealtToShields", PropKind::Float),
        decl(&mut vm_no_pkg, "Duration", PropKind::Float),
    ];
    let ong_sid = vm_no_pkg
        .space
        .classes
        .define_struct("WillowGame.StatusEffectsComponent.OngoingEffectInfo", None, ong_fields)
        .unwrap();
    let ase_fields = vec![
        decl(&mut vm_no_pkg, "StatusEffectDefinition", o.clone()),
        decl(&mut vm_no_pkg, "OwnerComponent", o.clone()),
        decl(&mut vm_no_pkg, "HitRegion", o.clone()),
        decl(&mut vm_no_pkg, "Duration", PropKind::Float),
        decl(&mut vm_no_pkg, "TotalElapsedTime", PropKind::Float),
        decl(&mut vm_no_pkg, "AccumulatedTime", PropKind::Float),
        decl(&mut vm_no_pkg, "DamagePerSecond", PropKind::Float),
        decl(&mut vm_no_pkg, "EventInstigator", o.clone()),
        decl(&mut vm_no_pkg, "DamageCauser", o.clone()),
        decl(&mut vm_no_pkg, "DamageSource", cls_k),
        decl(&mut vm_no_pkg, "bIsInfiniteDuration", PropKind::Bool),
        decl(&mut vm_no_pkg, "SpreadTimeInterval", PropKind::Float),
        decl(&mut vm_no_pkg, "AccumulatedSpreadTime", PropKind::Float),
    ];
    let ase_sid = vm_no_pkg
        .space
        .classes
        .define_struct("WillowGame.StatusEffectsComponent.ActiveStatusEffect", None, ase_fields)
        .unwrap();
    let sc_props = vec![
        decl(&mut vm_no_pkg, "bEnabled", PropKind::Bool),
        decl(&mut vm_no_pkg, "bOwnerDied", PropKind::Bool),
        decl(&mut vm_no_pkg, "bCanApplyStatusEffects", PropKind::Bool),
        decl(&mut vm_no_pkg, "bStatusEffectsCleared", PropKind::Bool),
        decl(&mut vm_no_pkg, "bUpdateAudio", PropKind::Bool),
        decl(&mut vm_no_pkg, "Owner", o.clone()),
        decl(&mut vm_no_pkg, "LastPrimaryStatusEffect", o.clone()),
        decl(&mut vm_no_pkg, "ActiveStatusEffects", PropKind::Array(Box::new(PropKind::Struct(ase_sid)))),
        decl(&mut vm_no_pkg, "OngoingEffects", PropKind::Array(Box::new(PropKind::Struct(ong_sid)))),
    ];
    let sc_cls = def_class(&mut vm_no_pkg, "WillowGame.StatusEffectsComponent", obj, sc_props);
    let def_props = vec![
        decl(&mut vm_no_pkg, "StatusEffectType", byte),
        decl(&mut vm_no_pkg, "bDoesDamageOverTime", PropKind::Bool),
        decl(&mut vm_no_pkg, "bCanSpread", PropKind::Bool),
        decl(&mut vm_no_pkg, "DamageTypeDefinition", o.clone()),
        decl(&mut vm_no_pkg, "OnDurationEnd", PropKind::Array(Box::new(o.clone()))),
    ];
    let def_cls = def_class(&mut vm_no_pkg, "WillowGame.StatusEffectDefinition", obj, def_props);
    let pawn_cls = def_class(&mut vm_no_pkg, "WillowGame.WillowPawn", obj, Vec::new());
    add_method_native(&mut vm_no_pkg, pawn_cls, "WillowGame.WillowPawn", "TakeDamage", &[("Damage", PropKind::Float, 0)], None, |_| Ok(Value::None));
    crate::hit::Pack.register(&mut vm_no_pkg).unwrap();
    let p_obj = vm_no_pkg.space.alloc(pawn_cls, "P", None, Origin::Runtime).unwrap();
    let dt_obj = vm_no_pkg.space.alloc(obj, "DT", None, Origin::Runtime).unwrap();
    let d_obj = vm_no_pkg.space.alloc(def_cls, "D", None, Origin::Runtime).unwrap();
    set(&mut vm_no_pkg, d_obj, "StatusEffectType", Value::Byte(1)).unwrap();
    set(&mut vm_no_pkg, d_obj, "bDoesDamageOverTime", Value::Bool(true)).unwrap();
    set(&mut vm_no_pkg, d_obj, "DamageTypeDefinition", Value::Object(Some(dt_obj))).unwrap();
    let c_obj = vm_no_pkg.space.alloc(sc_cls, "C", None, Origin::Runtime).unwrap();
    set(&mut vm_no_pkg, c_obj, "bEnabled", Value::Bool(true)).unwrap();
    set(&mut vm_no_pkg, c_obj, "bCanApplyStatusEffects", Value::Bool(true)).unwrap();
    set(&mut vm_no_pkg, c_obj, "Owner", Value::Object(Some(p_obj))).unwrap();
    let ong = alloc_ongoing_zeros(&vm_no_pkg, ong_sid);
    set(&mut vm_no_pkg, c_obj, "OngoingEffects", ong).unwrap();
    let mut ase = vm_no_pkg.space.classes.zero_value(&PropKind::Struct(ase_sid));
    set_struct_field(&mut ase, 0, Value::Object(Some(d_obj)), "test").unwrap();
    set_struct_field(&mut ase, 1, Value::Object(Some(c_obj)), "test").unwrap();
    set_struct_field(&mut ase, 3, Value::Float(5.0), "test").unwrap();
    set_struct_field(&mut ase, 5, Value::Float(0.30), "test").unwrap();
    set_struct_field(&mut ase, 6, Value::Float(100.0), "test").unwrap();
    set(&mut vm_no_pkg, c_obj, "ActiveStatusEffects", Value::array(vec![ase])).unwrap();
    let m0 = marks_all(&vm_no_pkg);
    let e_pref = tick_status_effects(&mut vm_no_pkg, c_obj, 0.10).unwrap_err();
    assert!(
        matches!(e_pref, VmError::NotYet(ref n) if n.missing == Missing::NotRead && !n.what.starts_with(PARTIAL_WRITES_PREFIX)),
        "{e_pref:?}"
    );
    assert_eq!(marks_all(&vm_no_pkg), m0, "missing pipeline defaults must refuse in preflight with 0 writes");
    assert_eq!(get(&mut vm_no_pkg, c_obj, "bCanApplyStatusEffects").unwrap(), Some(Value::Bool(true)));
}

#[test]
fn expiration_preflight_refuses_matching_skill_event_41_write_free() {
    use ow_core::notyet::PARTIAL_WRITES_PREFIX;

    let mut vm = Vm::new(
        ObjectSpace::new(),
        DefStore::new_empty(),
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let obj = vm.space.classes.define("Core.Object", None, Vec::new()).unwrap();
    let o = PropKind::Object { class: obj };
    let byte = PropKind::Byte { enum_: None };
    let cls_k = PropKind::Class { meta: obj };

    let actor_p = vec![decl(&mut vm, "WorldInfo", o.clone())];
    let actor = def_class(&mut vm, "Engine.Actor", obj, actor_p);
    let pawn_p = vec![decl(&mut vm, "Controller", o.clone())];
    let pawn_cls = def_class(&mut vm, "Engine.Pawn", actor, pawn_p);
    let ctrl_cls = def_class(&mut vm, "Engine.Controller", actor, Vec::new());
    let wpc_cls = def_class(&mut vm, "WillowGame.WillowPlayerController", ctrl_cls, Vec::new());
    let wi_p = vec![decl(&mut vm, "Game", o.clone())];
    let wi_cls = def_class(&mut vm, "Engine.WorldInfo", actor, wi_p);
    let gi_p = vec![decl(&mut vm, "GlobalSkillManager", o.clone())];
    let gi_cls = def_class(&mut vm, "WillowGame.WillowGameInfo", actor, gi_p);

    let def_act_sid = vm
        .space
        .classes
        .define_struct("WillowGame.SkillEffectManager.DeferredSkillActivationData", None, Vec::new())
        .unwrap();
    let skill_p = vec![
        decl(&mut vm, "SkillInstigator", o.clone()),
        decl(&mut vm, "Definition", o.clone()),
    ];
    let skill_cls = def_class(&mut vm, "WillowGame.Skill", obj, skill_p);
    let sm_p = vec![
        decl(&mut vm, "bAllowSkillActivation", PropKind::Bool),
        decl(&mut vm, "ActiveSkills", PropKind::Array(Box::new(o.clone()))),
        decl(
            &mut vm,
            "DeferredSkillActivationList",
            PropKind::Array(Box::new(PropKind::Struct(def_act_sid))),
        ),
    ];
    let sm_cls = def_class(&mut vm, "WillowGame.SkillEffectManager", obj, sm_p);
    let f_notify = def_native(
        &mut vm,
        crate::skill_event::NOTIFY_SKILL_EVENT,
        sm_cls,
        &[
            ("EventType", byte.clone(), 0),
            ("EventInstigator", o.clone(), 0),
            ("EventRecipient", o.clone(), 0),
            ("DamageSource", cls_k.clone(), CPF_OPTIONAL_PARM),
            ("Pipeline", o.clone(), CPF_OPTIONAL_PARM),
            ("ContextObject", o.clone(), CPF_OPTIONAL_PARM),
        ],
        None,
    );
    vm.declare_method(sm_cls, "NotifySkillEvent", None, f_notify).unwrap();

    let ong_fields = vec![
        decl(&mut vm, "TotalDamageDealtToHealth", PropKind::Float),
        decl(&mut vm, "TotalDamageDealtToShields", PropKind::Float),
        decl(&mut vm, "Duration", PropKind::Float),
    ];
    let ong_sid = vm
        .space
        .classes
        .define_struct("WillowGame.StatusEffectsComponent.OngoingEffectInfo", None, ong_fields)
        .unwrap();
    let ase_fields = vec![
        decl(&mut vm, "StatusEffectDefinition", o.clone()),
        decl(&mut vm, "OwnerComponent", o.clone()),
        decl(&mut vm, "HitRegion", o.clone()),
        decl(&mut vm, "Duration", PropKind::Float),
        decl(&mut vm, "TotalElapsedTime", PropKind::Float),
        decl(&mut vm, "AccumulatedTime", PropKind::Float),
        decl(&mut vm, "DamagePerSecond", PropKind::Float),
        decl(&mut vm, "EventInstigator", o.clone()),
        decl(&mut vm, "DamageCauser", o.clone()),
        decl(&mut vm, "DamageSource", cls_k),
        decl(&mut vm, "bIsInfiniteDuration", PropKind::Bool),
        decl(&mut vm, "SpreadTimeInterval", PropKind::Float),
        decl(&mut vm, "AccumulatedSpreadTime", PropKind::Float),
    ];
    let ase_sid = vm
        .space
        .classes
        .define_struct("WillowGame.StatusEffectsComponent.ActiveStatusEffect", None, ase_fields)
        .unwrap();
    let sc_p = vec![
        decl(&mut vm, "bEnabled", PropKind::Bool),
        decl(&mut vm, "bOwnerDied", PropKind::Bool),
        decl(&mut vm, "bCanApplyStatusEffects", PropKind::Bool),
        decl(&mut vm, "bStatusEffectsCleared", PropKind::Bool),
        decl(&mut vm, "bUpdateAudio", PropKind::Bool),
        decl(&mut vm, "Owner", o.clone()),
        decl(&mut vm, "LastPrimaryStatusEffect", o.clone()),
        decl(&mut vm, "ActiveStatusEffects", PropKind::Array(Box::new(PropKind::Struct(ase_sid)))),
        decl(&mut vm, "OngoingEffects", PropKind::Array(Box::new(PropKind::Struct(ong_sid)))),
    ];
    let sc_cls = def_class(&mut vm, "WillowGame.StatusEffectsComponent", obj, sc_p);
    let def_p = vec![
        decl(&mut vm, "StatusEffectType", byte),
        decl(&mut vm, "bDoesDamageOverTime", PropKind::Bool),
        decl(&mut vm, "bCanSpread", PropKind::Bool),
        decl(&mut vm, "DamageTypeDefinition", o.clone()),
        decl(&mut vm, "OnDurationEnd", PropKind::Array(Box::new(o.clone()))),
    ];
    let def_cls = def_class(&mut vm, "WillowGame.StatusEffectDefinition", obj, def_p);

    // Register real hit::Pack (which installs real skill_event::notify_skill_event_native!).
    crate::hit::Pack.register(&mut vm).unwrap();
    enable_headless_status_effect_presentation(&mut vm).unwrap();

    let wi = vm.space.alloc(wi_cls, "WI", None, Origin::Runtime).unwrap();
    let gi = vm.space.alloc(gi_cls, "GI", None, Origin::Runtime).unwrap();
    let sm = vm.space.alloc(sm_cls, "SM", None, Origin::Runtime).unwrap();
    let wpc = vm.space.alloc(wpc_cls, "WPC", None, Origin::Runtime).unwrap();
    let pawn = vm.space.alloc(pawn_cls, "Pawn", None, Origin::Runtime).unwrap();
    let skill_def = vm.space.alloc(obj, "SkillDef", None, Origin::Runtime).unwrap();
    let skill = vm.space.alloc(skill_cls, "ActiveSkill", None, Origin::Runtime).unwrap();
    set(&mut vm, wi, "Game", Value::Object(Some(gi))).unwrap();
    set(&mut vm, gi, "GlobalSkillManager", Value::Object(Some(sm))).unwrap();
    set(&mut vm, wpc, "WorldInfo", Value::Object(Some(wi))).unwrap();
    set(&mut vm, pawn, "Controller", Value::Object(Some(wpc))).unwrap();
    set(&mut vm, skill, "SkillInstigator", Value::Object(Some(wpc))).unwrap();
    set(&mut vm, skill, "Definition", Value::Object(Some(skill_def))).unwrap();
    set(&mut vm, sm, "bAllowSkillActivation", Value::Bool(false)).unwrap();
    set(&mut vm, sm, "ActiveSkills", Value::array(vec![Value::Object(Some(skill))])).unwrap();

    let sdef = vm.space.alloc(def_cls, "DefSlag", None, Origin::Runtime).unwrap();
    set(&mut vm, sdef, "StatusEffectType", Value::Byte(4)).unwrap();
    let comp = vm.space.alloc(sc_cls, "Comp", None, Origin::Runtime).unwrap();
    set(&mut vm, comp, "bEnabled", Value::Bool(true)).unwrap();
    set(&mut vm, comp, "bCanApplyStatusEffects", Value::Bool(true)).unwrap();
    set(&mut vm, comp, "Owner", Value::Object(Some(pawn))).unwrap();
    let ong = alloc_ongoing_zeros(&vm, ong_sid);
    set(&mut vm, comp, "OngoingEffects", ong).unwrap();
    let mut ase = vm.space.classes.zero_value(&PropKind::Struct(ase_sid));
    set_struct_field(&mut ase, 0, Value::Object(Some(sdef)), "test").unwrap();
    set_struct_field(&mut ase, 1, Value::Object(Some(comp)), "test").unwrap();
    set_struct_field(&mut ase, 3, Value::Float(0.1), "test").unwrap();
    set(&mut vm, comp, "ActiveStatusEffects", Value::array(vec![ase.clone()])).unwrap();

    // Matching active skill for OwnerWPC refuses event 41 write-free in preflight!
    let m0 = marks_all(&vm);
    let err = tick_status_effects(&mut vm, comp, 0.2).unwrap_err();
    match err {
        VmError::NotYet(ref n) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert!(
                !n.what.starts_with(PARTIAL_WRITES_PREFIX),
                "skill-event 41 refusal must happen in preflight without PARTIAL_WRITES_PREFIX: {n}"
            );
        }
        other => panic!("expected NotRead, got {other:?}"),
    }
    assert_eq!(marks_all(&vm), m0, "skill-event 41 preflight refusal must leave zero writes");
    assert_eq!(
        get(&mut vm, comp, "ActiveStatusEffects").unwrap(),
        Some(Value::array(vec![ase])),
        "expiring entry must not be removed on refusal"
    );
    assert_eq!(get(&mut vm, sm, "bAllowSkillActivation").unwrap(), Some(Value::Bool(false)));

    // Clearing matching skill allows expiration to succeed and sets bAllowSkillActivation = true.
    set(&mut vm, sm, "ActiveSkills", Value::array(Vec::new())).unwrap();
    tick_status_effects(&mut vm, comp, 0.2).unwrap();
    assert_eq!(get(&mut vm, comp, "ActiveStatusEffects").unwrap(), Some(Value::array(Vec::new())));
    assert_eq!(get(&mut vm, sm, "bAllowSkillActivation").unwrap(), Some(Value::Bool(true)));
}

#[test]
fn roll_preflight_validates_apply_and_attribute_graph_before_queries_or_rng() {
    use ow_package::testkit::script::{Asm, Param};

    let mut x = make_fx(ParityMode::Off, RegMode::HitPack);
    let pawn = x.vm.space.alloc(x.willow_pawn, "Pawn", None, Origin::Runtime).unwrap();
    let causer = x.vm.space.alloc(x.causer_cls, "Causer", None, Origin::Runtime).unwrap();
    let reg = x.vm.space.alloc(x.hit_region, "Reg", None, Origin::Runtime).unwrap();
    set(&mut x.vm, reg, "DefaultDamageSurfaceType", Value::Byte(1)).unwrap();

    // Track query dispatches via a counting pawn & causer.
    let query_calls = Rc::new(RefCell::new(0usize));
    let counting_pawn_cls = def_class(&mut x.vm, "WillowGame.CountingPawn", x.object, Vec::new());
    {
        let qc = query_calls.clone();
        add_method_native(
            &mut x.vm,
            counting_pawn_cls,
            "WillowGame.CountingPawn",
            "CanReceiveStatusEffects",
            &[],
            Some(PropKind::Bool),
            move |_| {
                *qc.borrow_mut() += 1;
                Ok(Value::Bool(true))
            },
        );
    }
    {
        let qc = query_calls.clone();
        add_method_native(
            &mut x.vm,
            counting_pawn_cls,
            "WillowGame.CountingPawn",
            "GetAttributeContextSource",
            &[],
            Some(PropKind::Object { class: x.object }),
            move |c| {
                *qc.borrow_mut() += 1;
                Ok(Value::Object(c.this))
            },
        );
    }
    let counting_causer_cls = def_class(&mut x.vm, "WillowGame.CountingCauser", x.object, Vec::new());
    {
        let qc = query_calls.clone();
        add_method_native(
            &mut x.vm,
            counting_causer_cls,
            "WillowGame.CountingCauser",
            "GetFireIntervalChanceModifier",
            &[],
            Some(PropKind::Float),
            move |_| {
                *qc.borrow_mut() += 1;
                Ok(Value::Float(1.0))
            },
        );
    }
    add_method_native(
        &mut x.vm,
        counting_causer_cls,
        "WillowGame.CountingCauser",
        "GetStatusEffectBaseChanceModifier",
        &[("Def", PropKind::Object { class: x.object }, 0)],
        Some(PropKind::Float),
        |_| Ok(Value::Float(1.0)),
    );
    add_method_native(
        &mut x.vm,
        counting_causer_cls,
        "WillowGame.CountingCauser",
        "GetStatusEffectChanceModifier",
        &[("Def", PropKind::Object { class: x.object }, 0)],
        Some(PropKind::Float),
        |_| Ok(Value::Float(1.0)),
    );
    let c_pawn = x.vm.space.alloc(counting_pawn_cls, "CPawn", None, Origin::Runtime).unwrap();
    let c_causer = x.vm.space.alloc(counting_causer_cls, "CCauser", None, Origin::Runtime).unwrap();
    let ignite = make_def(&mut x, "DefIgnite", 1, false, None, &[(1, 100.0)], 1.0);

    // 1. Cold ApplyStatusEffect refuses BEFORE calling CanReceiveStatusEffects, GetAttributeContextSource,
    //    or DamageCauser methods, and with 0 RNG draws.
    let cold_cls = {
        let (code, store) = x.vm.defs.code_mut();
        let key = code.find_class(store, "WillowGame.ColdStatusComp").unwrap();
        code.define_layout(store, &mut x.vm.space.names, &mut x.vm.space.classes, key)
            .unwrap()
    };
    let cold_sub_p = vec![
        decl(&mut x.vm, "bEnabled", PropKind::Bool),
        decl(&mut x.vm, "bOwnerDied", PropKind::Bool),
        decl(&mut x.vm, "bCanApplyStatusEffects", PropKind::Bool),
        decl(&mut x.vm, "Owner", PropKind::Object { class: x.object }),
        decl(&mut x.vm, "OwnerTarget", PropKind::Object { class: x.object }),
    ];
    let cold_sub = def_class(&mut x.vm, "WillowGame.ColdStatusCompQ", cold_cls, cold_sub_p);
    let cold_inst = x.vm.space.alloc(cold_sub, "ColdQ", None, Origin::Runtime).unwrap();
    set(&mut x.vm, cold_inst, "bEnabled", Value::Bool(true)).unwrap();
    set(&mut x.vm, cold_inst, "bCanApplyStatusEffects", Value::Bool(true)).unwrap();
    set(&mut x.vm, cold_inst, "Owner", Value::Object(Some(c_pawn))).unwrap();
    set(&mut x.vm, cold_inst, "OwnerTarget", Value::Object(Some(c_pawn))).unwrap();
    let m0 = marks_all(&x.vm);
    let err_cold = x
        .vm
        .call(
            x.f_roll,
            Some(cold_inst),
            vec![
                Value::Object(None),
                Value::None,
                Value::None,
                Value::None,
                Value::Object(Some(ignite)),
                Value::None,
                Value::None,
                Value::Object(Some(c_causer)),
                Value::Object(Some(reg)),
                Value::Float(1.0),
            ],
        )
        .unwrap_err();
    assert!(matches!(err_cold, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{err_cold:?}");
    assert_eq!(*query_calls.borrow(), 0, "must not dispatch context or causer queries before ApplyStatusEffect preflight");
    assert_eq!(marks_all(&x.vm), m0);

    // 2. RandomVariance enabled on BaseChance + unloaded attribute on TargetStatusEffectChanceModifier ->
    //    refuses in preflight with 0 query calls and 0 RNG draws!
    let attr_p = vec![
        decl(&mut x.vm, "ContextResolverChain", PropKind::Array(Box::new(PropKind::Object { class: x.object }))),
        decl(&mut x.vm, "ValueResolverChain", PropKind::Array(Box::new(PropKind::Object { class: x.object }))),
    ];
    let attr_cls = def_class(&mut x.vm, "Engine.AttributeDefinition", x.object, attr_p);
    let cold_attr = x.vm.space.alloc(attr_cls, "ColdAttr", None, Origin::Runtime).unwrap();
    x.vm.space.heap.get_mut(cold_attr).unwrap().slots.clear();

    let f_en = decl(&mut x.vm, "bEnabled", PropKind::Bool);
    let f_lo = decl(&mut x.vm, "LowerBound", PropKind::Struct(x.init_data_sid));
    let f_hi = decl(&mut x.vm, "UpperBound", PropKind::Struct(x.init_data_sid));
    let f_int = decl(&mut x.vm, "bUseIntegerRandomization", PropKind::Bool);
    let var_sid = x
        .vm
        .space
        .classes
        .define_struct("Engine.AttributeInitializationDefinition.RandomVarianceData", None, vec![f_en, f_lo, f_hi, f_int])
        .unwrap();
    let f_en2 = decl(&mut x.vm, "bEnabled", PropKind::Bool);
    let form_sid = x
        .vm
        .space
        .classes
        .define_struct("Engine.AttributeInitializationDefinition.FormulaData", None, vec![f_en2])
        .unwrap();
    let f_en3 = decl(&mut x.vm, "bEnabled", PropKind::Bool);
    let cond_sid = x
        .vm
        .space
        .classes
        .define_struct("Engine.AttributeInitializationDefinition.CondData", None, vec![f_en3])
        .unwrap();
    let f_min = decl(&mut x.vm, "bEnableMinValueRestriction", PropKind::Bool);
    let f_max = decl(&mut x.vm, "bEnableMaxValueRestriction", PropKind::Bool);
    let range_sid = x
        .vm
        .space
        .classes
        .define_struct("Engine.AttributeInitializationDefinition.RangeData", None, vec![f_min, f_max])
        .unwrap();
    let init_def_p = vec![
        decl(&mut x.vm, "BaseValueMode", PropKind::Byte { enum_: None }),
        decl(&mut x.vm, "RoundingMode", PropKind::Byte { enum_: None }),
        decl(&mut x.vm, "ValueFormula", PropKind::Struct(form_sid)),
        decl(&mut x.vm, "ConditionalInitialization", PropKind::Struct(cond_sid)),
        decl(&mut x.vm, "RandomVariance", PropKind::Struct(var_sid)),
        decl(&mut x.vm, "RangeRestriction", PropKind::Struct(range_sid)),
    ];
    let init_def_cls = def_class(&mut x.vm, "Engine.AttributeInitializationDefinition", x.object, init_def_p);
    let rand_def = x.vm.space.alloc(init_def_cls, "RandInitDef", None, Origin::Runtime).unwrap();
    let mut var_val = x.vm.space.classes.zero_value(&PropKind::Struct(var_sid));
    set_struct_field(&mut var_val, 0, Value::Bool(true), "test").unwrap();
    set_struct_field(&mut var_val, 1, init_const(&x.vm, x.init_data_sid, 0.0, 1.0), "test").unwrap();
    set_struct_field(&mut var_val, 2, init_const(&x.vm, x.init_data_sid, 10.0, 1.0), "test").unwrap();
    set(&mut x.vm, rand_def, "RandomVariance", var_val).unwrap();

    let def_graph = make_def(&mut x, "DefGraph", 1, false, None, &[], 1.0);
    let mut bc_rand = init_const(&x.vm, x.init_data_sid, 50.0, 1.0);
    set_struct_field(&mut bc_rand, 2, Value::Object(Some(rand_def)), "test").unwrap();
    let mut row = x.vm.space.classes.zero_value(&PropKind::Struct(x.surf_chance_sid));
    set_struct_field(&mut row, 0, Value::Byte(1), "test").unwrap();
    set_struct_field(&mut row, 1, bc_rand, "test").unwrap();
    set(&mut x.vm, def_graph, "DamageSurfaceChanceModifiers", Value::array(vec![row])).unwrap();
    let mut tm_cold = init_const(&x.vm, x.init_data_sid, 1.0, 1.0);
    set_struct_field(&mut tm_cold, 1, Value::Object(Some(cold_attr)), "test").unwrap();
    set(&mut x.vm, def_graph, "TargetStatusEffectChanceModifier", tm_cold).unwrap();

    let comp = make_comp(&mut x, Some(c_pawn), Some(c_pawn));
    let m1 = marks_all(&x.vm);
    let err_graph = x
        .vm
        .call(
            x.f_roll,
            Some(comp),
            vec![
                Value::Object(None),
                Value::None,
                Value::None,
                Value::None,
                Value::Object(Some(def_graph)),
                Value::None,
                Value::None,
                Value::Object(Some(c_causer)),
                Value::Object(Some(reg)),
                Value::Float(1.0),
            ],
        )
        .unwrap_err();
    assert!(matches!(err_graph, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{err_graph:?}");
    assert_eq!(*query_calls.borrow(), 0, "attribute graph preflight must refuse before any query call");
    assert_eq!(marks_all(&x.vm), m1, "attribute graph preflight must draw 0 RNG and write/load nothing");

    // 3. Shipped script ApplyStatusEffect with disabled headless presentation stand-ins refuses NotPorted
    //    BEFORE running script bytecode, appending ActiveStatusEffects, or drawing RNG!
    const SCRIPT: u32 = 0x1 | 0x2 | 0x20000;
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("ow_se_script_apply_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let core = {
        let mut t = ScriptToy::new(&[]);
        t.class("Object", 0);
        t.build()
    };
    let willow = {
        let mut t = ScriptToy::new(&["Bool", "Object", "Byte", "Float", "Struct"]);
        let c = t.p.add_import("Core", "Package", 0, "Core");
        let obj = t.p.add_import("Core", "Class", c, "Object");
        let sc = t.class("StatusEffectsComponent", obj);
        t.prop("Bool", sc, "bEnabled", 0, 0);
        t.prop("Bool", sc, "bOwnerDied", 0, 0);
        t.prop("Bool", sc, "bCanApplyStatusEffects", 0, 0);
        t.prop("Bool", sc, "bUpdateAudio", 0, 0);
        t.prop("Object", sc, "Owner", 0, obj);
        t.function(
            sc,
            "RollChanceForStatusEffect",
            &[
                Param { type_ref: obj, ..Param::new("Object", "InstigatedBy") },
                Param { type_ref: obj, ..Param::new("Object", "HitLocation") },
                Param { type_ref: obj, ..Param::new("Object", "Momentum") },
                Param { type_ref: obj, ..Param::new("Object", "DamageType") },
                Param { type_ref: obj, ..Param::new("Object", "StatusEffectDefinition") },
            ],
            None,
            &[],
            &FunctionSpec::new(NATIVE, "RollChanceForStatusEffect"),
            |_| None,
        );
        t.function(sc, "UpdateAudio", &[], None, &[], &FunctionSpec::new(SCRIPT, "UpdateAudio"), |_| {
            let mut a = Asm::new();
            a.stmt().return_nothing();
            a.end();
            Some(a)
        });
        t.function(
            sc,
            "ApplyStatusEffect",
            &[Param { type_ref: obj, ..Param::new("Object", "StatusEffectDefinition") }],
            None,
            &[],
            &FunctionSpec::new(SCRIPT, "ApplyStatusEffect"),
            |_| {
                let mut a = Asm::new();
                a.stmt().return_nothing();
                a.end();
                Some(a)
            },
        );
        t.build()
    };
    let files = [("Core.upk", core.as_slice()), ("WillowGame.upk", willow.as_slice())];
    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm_s = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let obj_s = vm_s.find_class("Core.Object").unwrap();
    let _sc_s = vm_s.find_class("WillowGame.StatusEffectsComponent").unwrap();
    crate::hit::Pack.register(&mut vm_s).unwrap();
    let init_s_fields = vec![
        decl(&mut vm_s, "BaseValueConstant", PropKind::Float),
        decl(&mut vm_s, "BaseValueAttribute", PropKind::Object { class: obj_s }),
        decl(&mut vm_s, "InitializationDefinition", PropKind::Object { class: obj_s }),
        decl(&mut vm_s, "BaseValueScaleConstant", PropKind::Float),
    ];
    let init_s = vm_s
        .space
        .classes
        .define_struct("Engine.AttributeInitializationDefinition.AttributeInitializationData", None, init_s_fields)
        .unwrap();
    let sc_s_cls = vm_s.find_class("WillowGame.StatusEffectsComponent").unwrap();
    let sc_s = vm_s.space.alloc(sc_s_cls, "SC", None, Origin::Runtime).unwrap();
    let own_s = vm_s.space.alloc(obj_s, "Own", None, Origin::Runtime).unwrap();
    set(&mut vm_s, sc_s, "bEnabled", Value::Bool(true)).unwrap();
    set(&mut vm_s, sc_s, "bCanApplyStatusEffects", Value::Bool(true)).unwrap();
    set(&mut vm_s, sc_s, "Owner", Value::Object(Some(own_s))).unwrap();
    let sd_s_p = vec![
        decl(&mut vm_s, "StatusEffectType", PropKind::Byte { enum_: None }),
        decl(&mut vm_s, "DamageSurfaceChanceModifiers", PropKind::Array(Box::new(PropKind::Struct(init_s)))),
        decl(&mut vm_s, "TargetStatusEffectChanceModifier", PropKind::Struct(init_s)),
    ];
    let sd_s_cls = def_class(&mut vm_s, "WillowGame.StatusEffectDefinition", obj_s, sd_s_p);
    let sd_s = vm_s.space.alloc(sd_s_cls, "SD", None, Origin::Runtime).unwrap();
    let f_roll_s = vm_s.find_function(ROLL_CHANCE_FOR_STATUS_EFFECT).unwrap();
    let ms0 = marks_all(&vm_s);
    let err_pres = vm_s
        .call(
            f_roll_s,
            Some(sc_s),
            vec![
                Value::Object(None),
                Value::None,
                Value::None,
                Value::None,
                Value::Object(Some(sd_s)),
            ],
        )
        .unwrap_err();
    assert!(matches!(err_pres, VmError::NotYet(ref n) if n.missing == Missing::NotPorted), "{err_pres:?}");
    assert_eq!(marks_all(&vm_s), ms0, "disabled presentation stand-ins must refuse script ApplyStatusEffect before RNG/writes");
    let _ = (pawn, causer);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn roll_surface_reuses_material_and_default_region_resolution() {
    let mut x = make_fx(ParityMode::Off, RegMode::HitPack);
    let o = PropKind::Object { class: x.object };
    let byte = PropKind::Byte { enum_: None };

    // Define Engine.PhysicalMaterial, WillowGame.WillowPhysicalMaterialProperty, and pawn body-class hierarchy.
    let mat_prop_p = vec![decl(&mut x.vm, "DamageSurfaceType", byte)];
    let mat_prop_cls = def_class(&mut x.vm, "WillowGame.WillowPhysicalMaterialProperty", x.object, mat_prop_p);
    let phys_mat_p = vec![decl(&mut x.vm, "PhysicalMaterialProperty", o.clone())];
    let phys_mat_cls = def_class(&mut x.vm, "Engine.PhysicalMaterial", x.object, phys_mat_p);
    let body_p = vec![
        decl(&mut x.vm, "HitRegionList", PropKind::Array(Box::new(o.clone()))),
        decl(&mut x.vm, "DefaultHitRegion", o.clone()),
    ];
    let body_cls = def_class(&mut x.vm, "WillowGame.BodyClassDefinition", x.object, body_p);
    let body_pawn_p = vec![
        decl(&mut x.vm, "MyHitRegionHelper", o.clone()),
        decl(&mut x.vm, "BodyClass", o.clone()),
    ];
    let body_pawn_cls = def_class(&mut x.vm, "WillowGame.BodyClassPawn", x.willow_pawn, body_pawn_p);

    // Region has DefaultDamageSurfaceType = 1 (Flesh), but PhysicalMaterialProperty has DamageSurfaceType = 2 (Armor).
    let mat_prop = x.vm.space.alloc(mat_prop_cls, "ArmorMatProp", None, Origin::Runtime).unwrap();
    set(&mut x.vm, mat_prop, "DamageSurfaceType", Value::Byte(2)).unwrap();
    let phys_mat = x.vm.space.alloc(phys_mat_cls, "ArmorPhysMat", None, Origin::Runtime).unwrap();
    set(&mut x.vm, phys_mat, "PhysicalMaterialProperty", Value::Object(Some(mat_prop))).unwrap();

    let reg_head = x.vm.space.alloc(x.hit_region, "RegHead", None, Origin::Runtime).unwrap();
    let head_bone = x.vm.space.names.intern("Head");
    set(&mut x.vm, reg_head, "DefaultDamageSurfaceType", Value::Byte(1)).unwrap();
    set(&mut x.vm, reg_head, "PhysicalMaterial", Value::Object(Some(phys_mat))).unwrap();
    set(&mut x.vm, reg_head, "RegionBoneNames", Value::array(vec![Value::Name(head_bone)])).unwrap();

    let reg_default = x.vm.space.alloc(x.hit_region, "RegDefault", None, Origin::Runtime).unwrap();
    set(&mut x.vm, reg_default, "DefaultDamageSurfaceType", Value::Byte(1)).unwrap();

    let body = x.vm.space.alloc(body_cls, "Body", None, Origin::Runtime).unwrap();
    set(&mut x.vm, body, "HitRegionList", Value::array(vec![Value::Object(Some(reg_head))])).unwrap();
    set(&mut x.vm, body, "DefaultHitRegion", Value::Object(Some(reg_default))).unwrap();
    let helper = x.vm.space.alloc(x.object, "Helper", None, Origin::Runtime).unwrap();
    let pawn = x.vm.space.alloc(body_pawn_cls, "Pawn", None, Origin::Runtime).unwrap();
    set(&mut x.vm, pawn, "MyHitRegionHelper", Value::Object(Some(helper))).unwrap();
    set(&mut x.vm, pawn, "BodyClass", Value::Object(Some(body))).unwrap();

    let comp = make_comp(&mut x, Some(pawn), Some(pawn));
    // 0% on Flesh (1), 100% on Armor (2), 0% on Shield (3).
    let corrosive = make_def(&mut x, "DefCorrosive", 2, false, None, &[(1, 0.0), (2, 100.0), (3, 0.0)], 1.0);

    // 1. Explicit HitRegion with differing PhysicalMaterial (2) vs DefaultDamageSurfaceType (1): material wins!
    x.spy.borrow_mut().apply_calls.clear();
    let d0 = x.vm.rng.draws();
    x.vm.call(
        x.f_roll,
        Some(comp),
        vec![
            Value::Object(None),
            Value::None,
            Value::None,
            Value::None,
            Value::Object(Some(corrosive)),
            Value::None,
            Value::None,
            Value::Object(None),
            Value::Object(Some(reg_head)),
            Value::Float(1.0),
        ],
    )
    .unwrap();
    assert_eq!(x.vm.rng.draws(), d0 + 1, "material surface (Armor=2, 100%) must beat region default (Flesh=1, 0%)");
    assert_eq!(x.spy.borrow().apply_calls.len(), 1);

    // 2. HitRegion = None + HitInfo.BoneName = "Head" -> resolves reg_head -> material surface 2 wins!
    let hit_info_sid = x.vm.space.classes.struct_by_path("Engine.Actor.TraceHitInfo").unwrap();
    let mut hi_head = x.vm.space.classes.zero_value(&PropKind::Struct(hit_info_sid));
    set_struct_field(&mut hi_head, 0, Value::Name(head_bone), "test").unwrap();
    x.spy.borrow_mut().apply_calls.clear();
    let d1 = x.vm.rng.draws();
    x.vm.call(
        x.f_roll,
        Some(comp),
        vec![
            Value::Object(None),
            Value::None,
            Value::None,
            Value::None,
            Value::Object(Some(corrosive)),
            Value::None,
            hi_head.clone(),
            Value::Object(None),
            Value::Object(None),
            Value::Float(1.0),
        ],
    )
    .unwrap();
    assert_eq!(x.vm.rng.draws(), d1 + 1, "HitInfo.BoneName must resolve HitRegionList + physical material");
    assert_eq!(x.spy.borrow().apply_calls.len(), 1);

    // 3. HitRegion = None + unmatched bone -> falls back to DefaultHitRegion (Flesh=1, 0%) -> 0 draws!
    let other_bone = x.vm.space.names.intern("Foot");
    let mut hi_foot = x.vm.space.classes.zero_value(&PropKind::Struct(hit_info_sid));
    set_struct_field(&mut hi_foot, 0, Value::Name(other_bone), "test").unwrap();
    let d2 = x.vm.rng.draws();
    x.vm.call(
        x.f_roll,
        Some(comp),
        vec![
            Value::Object(None),
            Value::None,
            Value::None,
            Value::None,
            Value::Object(Some(corrosive)),
            Value::None,
            hi_foot,
            Value::Object(None),
            Value::Object(None),
            Value::Float(1.0),
        ],
    )
    .unwrap();
    assert_eq!(x.vm.rng.draws(), d2, "unmatched bone must fall back to DefaultHitRegion (Flesh=1, 0%)");

    // 4. DamageDealtToShields > 0.0 still overrides material surface to Shield (3, 0%) -> 0 draws!
    let mut summary = x.vm.space.classes.zero_value(&PropKind::Struct(x.summary_sid));
    let (idx_sh, _) = struct_field_decl(&x.vm, x.summary_sid, "DamageDealtToShields", "test").unwrap();
    set_struct_field(&mut summary, idx_sh, Value::Float(12.0), "test").unwrap();
    let d3 = x.vm.rng.draws();
    x.vm.call(
        x.f_roll,
        Some(comp),
        vec![
            Value::Object(None),
            Value::None,
            Value::None,
            Value::None,
            Value::Object(Some(corrosive)),
            summary,
            hi_head,
            Value::Object(None),
            Value::Object(Some(reg_head)),
            Value::Float(1.0),
        ],
    )
    .unwrap();
    assert_eq!(x.vm.rng.draws(), d3, "DamageDealtToShields > 0 must override to Shield surface (3)");
}

#[test]
fn early_exit_gates_skip_unrelated_cold_and_malformed_data() {
    let mut x = make_fx(ParityMode::Off, RegMode::HitPack);

    // Cold/slotless objects used as unrelated inputs.
    let cold_reg = x.vm.space.alloc(x.hit_region, "ColdReg", None, Origin::Runtime).unwrap();
    x.vm.space.heap.get_mut(cold_reg).unwrap().slots.clear();
    let cold_owner = x.vm.space.alloc(x.willow_pawn, "ColdOwner", None, Origin::Runtime).unwrap();
    x.vm.space.heap.get_mut(cold_owner).unwrap().slots.clear();
    let cold_primary = x.vm.space.alloc(x.status_def, "ColdPrimary", None, Origin::Runtime).unwrap();
    x.vm.space.heap.get_mut(cold_primary).unwrap().slots.clear();

    // 1. IsRegionAffectedWithStatusEffect(cold_region, None, ...) returns false BEFORE inspecting region,
    //    out parameter, or malformed ActiveStatusEffects!
    let comp_q = x.vm.space.alloc(x.status_comp, "CompQ", None, Origin::Runtime).unwrap();
    // Leave OngoingEffects empty (malformed for Tick) and put a broken entry in ActiveStatusEffects (OwnerComponent = None).
    let bad_ase = x.vm.space.classes.zero_value(&PropKind::Struct(x.ase_sid));
    set(&mut x.vm, comp_q, "ActiveStatusEffects", Value::array(vec![bad_ase.clone()])).unwrap();
    let m0 = marks_all(&x.vm);
    let ret = x
        .vm
        .call(
            x.f_is_region_affected,
            Some(comp_q),
            vec![Value::Object(Some(cold_reg)), Value::Object(None), Value::Int(99)],
        )
        .unwrap()
        .ret;
    assert_eq!(ret, Value::Bool(false));
    assert_eq!(marks_all(&x.vm), m0);

    // 2. tick_status_effects with bEnabled = false (and bOwnerDied = true) returns Ok(()) BEFORE reading
    //    cold Owner, cold LastPrimaryStatusEffect, or malformed ActiveStatusEffects/OngoingEffects!
    let comp_t = x.vm.space.alloc(x.status_comp, "CompT", None, Origin::Runtime).unwrap();
    set(&mut x.vm, comp_t, "bEnabled", Value::Bool(false)).unwrap();
    set(&mut x.vm, comp_t, "bOwnerDied", Value::Bool(false)).unwrap();
    set(&mut x.vm, comp_t, "Owner", Value::Object(Some(cold_owner))).unwrap();
    set(&mut x.vm, comp_t, "LastPrimaryStatusEffect", Value::Object(Some(cold_primary))).unwrap();
    set(&mut x.vm, comp_t, "ActiveStatusEffects", Value::array(vec![bad_ase])).unwrap();
    // OngoingEffects left empty (length 0 < 7)!
    let m1 = marks_all(&x.vm);
    tick_status_effects(&mut x.vm, comp_t, 0.25).unwrap();
    assert_eq!(marks_all(&x.vm), m1);

    set(&mut x.vm, comp_t, "bEnabled", Value::Bool(true)).unwrap();
    set(&mut x.vm, comp_t, "bOwnerDied", Value::Bool(true)).unwrap();
    let m2 = marks_all(&x.vm);
    tick_status_effects(&mut x.vm, comp_t, 0.25).unwrap();
    assert_eq!(marks_all(&x.vm), m2);
}

#[test]
fn strict_cooked_schema_ancestry_owner_component_and_seven_slot_bounds() {
    let mut x = make_fx(ParityMode::Off, RegMode::HitPack);
    enable_headless_status_effect_presentation(&mut x.vm).unwrap();

    let pawn = x.vm.space.alloc(x.willow_pawn, "Pawn", None, Origin::Runtime).unwrap();
    let reg = x.vm.space.alloc(x.hit_region, "Reg", None, Origin::Runtime).unwrap();
    set(&mut x.vm, reg, "DefaultDamageSurfaceType", Value::Byte(1)).unwrap();

    // 1. Non-StatusEffectsComponent receiver on tick_status_effects -> load-free VmError::Script.
    let m0 = marks_all(&x.vm);
    let err_anc = tick_status_effects(&mut x.vm, pawn, 0.1).unwrap_err();
    assert!(matches!(err_anc, VmError::Script { .. }), "non-StatusEffectsComponent must fail: {err_anc:?}");
    assert_eq!(marks_all(&x.vm), m0);

    // 2. ActiveStatusEffect.OwnerComponent = None or other component -> VmError::Script on Tick AND queries!
    let comp_a = make_comp(&mut x, Some(pawn), Some(pawn));
    let comp_b = make_comp(&mut x, Some(pawn), Some(pawn));
    let def = make_def(&mut x, "DefIgnite", 1, false, None, &[(1, 100.0)], 1.0);
    let ase_wrong_owner = make_ase(&x, comp_b, Some(def), Some(reg), 5.0, 0.0, 0.0, 0.0, None);
    let mut ase_none_owner = make_ase(&x, comp_a, Some(def), Some(reg), 5.0, 0.0, 0.0, 0.0, None);
    set_struct_field(&mut ase_none_owner, 13, Value::Object(None), "test").unwrap();

    for bad_entry in [ase_wrong_owner, ase_none_owner] {
        set(&mut x.vm, comp_a, "ActiveStatusEffects", Value::array(vec![bad_entry])).unwrap();
        let m = marks_all(&x.vm);
        assert!(matches!(tick_status_effects(&mut x.vm, comp_a, 0.1), Err(VmError::Script { .. })));
        assert!(matches!(
            x.vm.call(x.f_is_affected, Some(comp_a), vec![Value::Byte(1)]),
            Err(VmError::Script { .. })
        ));
        assert_eq!(marks_all(&x.vm), m);
    }

    // 3. StatusEffectType = 7 rejected even when OngoingEffects has 8 slots!
    let def_oob = make_def(&mut x, "DefOob7", 7, false, None, &[(1, 100.0)], 1.0);
    let comp_8 = make_comp(&mut x, Some(pawn), Some(pawn));
    let zero_ong = x.vm.space.classes.zero_value(&PropKind::Struct(x.ongoing_sid));
    set(&mut x.vm, comp_8, "OngoingEffects", Value::array(vec![zero_ong; 8])).unwrap();
    let ase_oob = make_ase(&x, comp_8, Some(def_oob), Some(reg), 5.0, 0.0, 0.0, 0.0, None);
    set(&mut x.vm, comp_8, "ActiveStatusEffects", Value::array(vec![ase_oob])).unwrap();
    let m_oob = marks_all(&x.vm);
    assert!(matches!(tick_status_effects(&mut x.vm, comp_8, 0.1), Err(VmError::Script { .. })));
    assert_eq!(marks_all(&x.vm), m_oob);

    // 4. Reject plain Float / arbitrary struct on TargetStatusEffectChanceModifier, plain Float on
    //    InstigatedStatusEffectStatusChanceModifier, and FloatAttribute on FriendlyStatusEffectChanceModifier.
    let bad_def_float_p = vec![
        decl(&mut x.vm, "StatusEffectType", PropKind::Byte { enum_: None }),
        decl(
            &mut x.vm,
            "DamageSurfaceChanceModifiers",
            PropKind::Array(Box::new(PropKind::Struct(x.surf_chance_sid))),
        ),
        decl(&mut x.vm, "TargetStatusEffectChanceModifier", PropKind::Float),
    ];
    let bad_def_float_cls = def_class(&mut x.vm, "WillowGame.BadFloatChanceDef", x.object, bad_def_float_p);
    let bad_def_float = x.vm.space.alloc(bad_def_float_cls, "BadDefF", None, Origin::Runtime).unwrap();
    set(&mut x.vm, bad_def_float, "StatusEffectType", Value::Byte(1)).unwrap();
    let m_s1 = marks_all(&x.vm);
    assert!(matches!(
        x.vm.call(
            x.f_roll,
            Some(comp_a),
            vec![
                Value::Object(None),
                Value::None,
                Value::None,
                Value::None,
                Value::Object(Some(bad_def_float)),
                Value::None,
                Value::None,
                Value::Object(None),
                Value::Object(Some(reg)),
                Value::Float(1.0),
            ],
        ),
        Err(VmError::Script { .. })
    ));
    assert_eq!(marks_all(&x.vm), m_s1);

    let fake_sid = x
        .vm
        .space
        .classes
        .define_struct("WillowGame.FakeStruct", None, Vec::new())
        .unwrap();
    let bad_def_struct_p = vec![
        decl(&mut x.vm, "StatusEffectType", PropKind::Byte { enum_: None }),
        decl(
            &mut x.vm,
            "DamageSurfaceChanceModifiers",
            PropKind::Array(Box::new(PropKind::Struct(x.surf_chance_sid))),
        ),
        decl(&mut x.vm, "TargetStatusEffectChanceModifier", PropKind::Struct(fake_sid)),
    ];
    let bad_def_struct_cls = def_class(&mut x.vm, "WillowGame.BadStructChanceDef", x.object, bad_def_struct_p);
    let bad_def_struct = x.vm.space.alloc(bad_def_struct_cls, "BadDefS", None, Origin::Runtime).unwrap();
    set(&mut x.vm, bad_def_struct, "StatusEffectType", Value::Byte(1)).unwrap();
    let m_s2 = marks_all(&x.vm);
    assert!(matches!(
        x.vm.call(
            x.f_roll,
            Some(comp_a),
            vec![
                Value::Object(None),
                Value::None,
                Value::None,
                Value::None,
                Value::Object(Some(bad_def_struct)),
                Value::None,
                Value::None,
                Value::Object(None),
                Value::Object(Some(reg)),
                Value::Float(1.0),
            ],
        ),
        Err(VmError::Script { .. })
    ));
    assert_eq!(marks_all(&x.vm), m_s2);

    // InstigatedStatusEffectStatusChanceModifier declared as plain Float (not FloatAttribute) -> VmError::Script.
    let bad_inst_p = vec![decl(&mut x.vm, "InstigatedStatusEffectStatusChanceModifier", PropKind::Float)];
    let bad_inst_cls = def_class(&mut x.vm, "WillowGame.BadFloatInstigator", x.object, bad_inst_p);
    let bad_inst = x.vm.space.alloc(bad_inst_cls, "BadInst", None, Origin::Runtime).unwrap();
    let m_s3 = marks_all(&x.vm);
    assert!(matches!(
        x.vm.call(
            x.f_roll,
            Some(comp_a),
            vec![
                Value::Object(Some(bad_inst)),
                Value::None,
                Value::None,
                Value::None,
                Value::Object(Some(def)),
                Value::None,
                Value::None,
                Value::Object(None),
                Value::Object(Some(reg)),
                Value::Float(1.0),
            ],
        ),
        Err(VmError::Script { .. })
    ));
    assert_eq!(marks_all(&x.vm), m_s3);
}

#[test]
fn tick_invokes_preexisting_update_audio_with_headless_presentation_off() {
    let mut x = make_fx(ParityMode::Off, RegMode::None);
    let audio_calls = Rc::new(RefCell::new(0usize));
    {
        let calls = audio_calls.clone();
        x.vm
            .register_native_for(
                x.f_update_audio,
                Rc::new(move |c| {
                    *calls.borrow_mut() += 1;
                    if let Some(me) = c.this {
                        set(c.vm, me, "bUpdateAudio", Value::Bool(false))?;
                    }
                    Ok(Value::None)
                }),
            )
            .unwrap();
    }
    // Register status_effects AFTER the pre-existing UpdateAudio binding; keep headless presentation OFF!
    register(&mut x.vm).unwrap();
    assert!(!headless_presentation_enabled(&x.vm));

    let pawn = x.vm.space.alloc(x.willow_pawn, "Pawn", None, Origin::Runtime).unwrap();
    let comp = make_comp(&mut x, Some(pawn), Some(pawn));
    set(&mut x.vm, comp, "bUpdateAudio", Value::Bool(true)).unwrap();

    tick_status_effects(&mut x.vm, comp, 0.1).unwrap();
    assert_eq!(*audio_calls.borrow(), 1, "Tick must invoke pre-existing UpdateAudio binding");
    assert_eq!(get(&mut x.vm, comp, "bUpdateAudio").unwrap(), Some(Value::Bool(false)));
}

#[test]
fn hit_pack_off_registration_has_zero_native_shadows() {
    let mut vm = Vm::new(
        ObjectSpace::new(),
        DefStore::new_empty(),
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    vm.audit_native_shadows();
    crate::hit::Pack.register(&mut vm).unwrap();
    let shadows = vm.native_shadows();
    assert!(shadows.is_empty(), "expected zero native shadows, got {shadows:?}");
}

/// Regression: undefined struct parameter kinds in `TakeDamage` or `ApplyBehavior` (`EventData`) must return
/// `VmError::Script` write-free in preflight instead of panicking inside `ClassTable::zero_value`.
#[test]
fn undefined_struct_param_kinds_return_write_free_script_error() {
    let mut x = make_fx(ParityMode::Off, RegMode::HitPack);
    enable_headless_status_effect_presentation(&mut x.vm).unwrap();

    // 1. Expiring OnDurationEnd behavior whose EventData (param 4) is an undefined struct.
    let kinfo_fields = vec![
        decl(&mut x.vm, "bIsInitialRunOfThisBehavior", PropKind::Bool),
        decl(&mut x.vm, "NextExecutionDelayTime", PropKind::Float),
    ];
    let kinfo_sid = x
        .vm
        .space
        .classes
        .define_struct("Engine.GoodKernelInfoForUndefEventTest", None, kinfo_fields)
        .unwrap();
    let undef_ev_sid = x.vm.space.classes.declare_struct("Engine.UndefinedEventData").unwrap();
    let beh_cls = def_class(&mut x.vm, "WillowGame.UndefEventBehavior", x.object, Vec::new());
    add_method_native(
        &mut x.vm,
        beh_cls,
        "WillowGame.UndefEventBehavior",
        "ApplyBehavior",
        &[
            ("SelfObject", PropKind::Object { class: x.object }, 0),
            ("KernelInfo", PropKind::Struct(kinfo_sid), CPF_OUT_PARM),
            ("Instigator", PropKind::Object { class: x.object }, 0),
            ("Other", PropKind::Object { class: x.object }, 0),
            ("EventData", PropKind::Struct(undef_ev_sid), 0),
        ],
        None,
        |_| Ok(Value::None),
    );
    let beh = x.vm.space.alloc(beh_cls, "UndefBeh", None, Origin::Runtime).unwrap();
    let pawn = x.vm.space.alloc(x.willow_pawn, "Pawn", None, Origin::Runtime).unwrap();
    let reg = x.vm.space.alloc(x.hit_region, "Reg", None, Origin::Runtime).unwrap();
    let comp = make_comp(&mut x, Some(pawn), Some(pawn));
    let def = make_def(&mut x, "DefUndefBeh", 4, false, None, &[], 1.0);
    set(&mut x.vm, def, "OnDurationEnd", Value::array(vec![Value::Object(Some(beh))])).unwrap();
    let entry = make_ase(&x, comp, Some(def), Some(reg), 0.1, 0.0, 0.0, 0.0, None);
    set(&mut x.vm, comp, "ActiveStatusEffects", Value::array(vec![entry])).unwrap();

    let m0 = marks_all(&x.vm);
    let err = tick_status_effects(&mut x.vm, comp, 0.2).unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "expected Script error for undefined EventData, got {err:?}");
    assert_eq!(marks_all(&x.vm), m0, "zero writes on undefined EventData struct");

    // 2. DoT TakeDamage with an undefined trailing struct parameter -> VmError::Script, zero writes.
    let undef_td_sid = x.vm.space.classes.declare_struct("Engine.UndefinedTakeDamageExtra").unwrap();
    let td_pawn_cls = def_class(&mut x.vm, "WillowGame.UndefTakeDamagePawn", x.object, Vec::new());
    add_method_native(
        &mut x.vm,
        td_pawn_cls,
        "WillowGame.UndefTakeDamagePawn",
        "TakeDamage",
        &[
            ("Damage", PropKind::Float, 0),
            ("Extra", PropKind::Struct(undef_td_sid), 0),
        ],
        None,
        |_| Ok(Value::None),
    );
    let td_pawn = x.vm.space.alloc(td_pawn_cls, "TDPawn", None, Origin::Runtime).unwrap();
    let dt = x.vm.space.alloc(x.dmg_type_def, "DT_UndefTD", None, Origin::Runtime).unwrap();
    let ignite = make_def(&mut x, "DefUndefTD", 1, true, Some(dt), &[(1, 30.0)], 1.0);
    let comp2 = make_comp(&mut x, Some(td_pawn), None);
    let e2 = make_ase(&x, comp2, Some(ignite), Some(reg), 5.0, 0.0, 0.30, 100.0, None);
    set(&mut x.vm, comp2, "ActiveStatusEffects", Value::array(vec![e2])).unwrap();

    let m1 = marks_all(&x.vm);
    let err2 = tick_status_effects(&mut x.vm, comp2, 0.10).unwrap_err();
    assert!(matches!(err2, VmError::Script { .. }), "expected Script error for undefined TakeDamage param, got {err2:?}");
    assert_eq!(marks_all(&x.vm), m1, "zero writes on undefined TakeDamage param");
}

/// Pre-Sol audit regression: expiring a status effect on a pawn whose `Controller` is a cold non-`WillowPlayerController`
/// (e.g. an AI `Controller`) checks class ancestry before residency and completes without spurious `NotRead`.
#[test]
fn tick_expiration_skips_cold_non_player_controller_without_not_read() {
    let mut x = make_fx(ParityMode::Off, RegMode::HitPack);
    enable_headless_status_effect_presentation(&mut x.vm).unwrap();

    let ctrl_cls = x.vm.space.classes.by_path("Engine.Controller").unwrap();
    let ai_ctrl = x.vm.space.alloc(ctrl_cls, "ColdAICtrl", None, Origin::Runtime).unwrap();
    x.vm.space.heap.get_mut(ai_ctrl).unwrap().slots.clear();
    assert!(x.vm.space.classes.get_layout(ctrl_cls).unwrap().slot_count() > 0);
    let pawn = x.vm.space.alloc(x.willow_pawn, "AIPawn", None, Origin::Runtime).unwrap();
    set(&mut x.vm, pawn, "Controller", Value::Object(Some(ai_ctrl))).unwrap();

    let reg = x.vm.space.alloc(x.hit_region, "Reg", None, Origin::Runtime).unwrap();
    let comp = make_comp(&mut x, Some(pawn), None);
    let def = make_def(&mut x, "DefExpireAI", 1, false, None, &[], 1.0);
    let entry = make_ase(&x, comp, Some(def), Some(reg), 0.1, 0.0, 0.0, 0.0, None);
    set(&mut x.vm, comp, "ActiveStatusEffects", Value::array(vec![entry])).unwrap();

    tick_status_effects(&mut x.vm, comp, 0.2).unwrap();
    assert_eq!(get(&mut x.vm, comp, "ActiveStatusEffects").unwrap(), Some(Value::array(vec![])));
}

/// Proactive pre-Sol hardening regressions:
/// 1. Direct AND inherited skipped-decode property tags (`DefStore::is_skipped_or_inherited`) refuse write-free
///    with typed `NotRead` instead of silently reading defaults, while a valid whole-slot child override succeeds.
/// 2. Missing behavior kernel (`ow_behavior::kernel::natives::Pack` not registered) with an expiring
///    `OnDurationEnd` behavior refuses write-free in `tick_status_effects` preflight (`LayerAbsent`, 0 writes).
/// 3. Wrong-class unloaded receiver passed to `tick_status_effects` checks class ancestry BEFORE residency
///    (returning `VmError::Script`, not `NotRead`, with 0 writes and 0 loads).
/// 4. Overtime active entry (`TotalElapsedTime > Duration`) clamps `step_dt` to `>= 0.0` instead of shrinking
///    elapsed/accumulated time.
#[test]
fn pre_sol_hardening_skipped_tags_missing_kernel_ancestry_order_and_overtime_clamp() {
    use ow_package::testkit::reflect::Declarations;
    use ow_package::testkit::Export;

    // --- 1. Direct & inherited skipped-decode tags (`DefStore::is_skipped_or_inherited`) ---
    let skip_dir = std::env::temp_dir().join(format!(
        "ow_status_effects_skip_{}_{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&skip_dir);
    std::fs::create_dir_all(&skip_dir).unwrap();
    let core_pkg = {
        let mut d = Declarations::new(&[]);
        let obj = d.cls("Object", 0);
        d.default_object(obj, "Object");
        d.build()
    };
    let skip_pkg = {
        let mut d = Declarations::new(&["Byte"]);
        let core_imp = d.p.add_import("Core", "Package", 0, "Core");
        let obj_imp = d.p.add_import("Core", "Class", core_imp, "Object");
        let def_cls = d.cls("SkipStatusDef", obj_imp);
        d.prop("Byte", def_cls, "StatusEffectType", 0);
        d.default_object(def_cls, "SkipStatusDef");
        let none = d.none;

        let mut arch_body = 0i32.to_le_bytes().to_vec();
        // Tag type mismatch (`IntProperty` for declared `ByteProperty`) causes DefStore to skip `StatusEffectType`.
        arch_body.extend(d.p.tag("StatusEffectType", "IntProperty", &1i32.to_le_bytes()));
        arch_body.extend_from_slice(&none);
        let arch_idx = d.p.add_export(def_cls, "ArchSkippedDef", arch_body);

        let mut child_inh_body = 0i32.to_le_bytes().to_vec();
        child_inh_body.extend_from_slice(&none);
        let mut child_inh = Export::new(def_cls, "ChildInheritedDef", child_inh_body);
        child_inh.archetype = arch_idx;
        d.p.add_export_with(child_inh);

        let mut child_ovr_body = 0i32.to_le_bytes().to_vec();
        child_ovr_body.extend(d.p.byte_tag("StatusEffectType", 1));
        child_ovr_body.extend_from_slice(&none);
        let mut child_ovr = Export::new(def_cls, "ChildCleanDef", child_ovr_body);
        child_ovr.archetype = arch_idx;
        d.p.add_export_with(child_ovr);

        d.build()
    };
    std::fs::write(skip_dir.join("Core.upk"), core_pkg).unwrap();
    std::fs::write(skip_dir.join("GD_SkipStatus.upk"), skip_pkg).unwrap();

    let defs_skip = DefStore::open(skip_dir.clone(), IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm_skip = Vm::new(
        ObjectSpace::new(),
        defs_skip,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let direct_def = vm_skip
        .defs
        .find(&mut vm_skip.space, &ObjectPath::parse("GD_SkipStatus.ArchSkippedDef").unwrap())
        .unwrap()
        .unwrap();
    let inherited_def = vm_skip
        .defs
        .find(&mut vm_skip.space, &ObjectPath::parse("GD_SkipStatus.ChildInheritedDef").unwrap())
        .unwrap()
        .unwrap();
    let clean_def = vm_skip
        .defs
        .find(&mut vm_skip.space, &ObjectPath::parse("GD_SkipStatus.ChildCleanDef").unwrap())
        .unwrap()
        .unwrap();
    let skip_cls = vm_skip.space.heap.get(direct_def).unwrap().class;
    let p_status_type = vm_skip.space.prop(skip_cls, "StatusEffectType").unwrap();

    assert!(vm_skip.defs.is_skipped(&vm_skip.space, direct_def, p_status_type));
    assert!(!vm_skip.defs.is_skipped(&vm_skip.space, inherited_def, p_status_type));
    assert!(vm_skip.defs.is_skipped_or_inherited(&vm_skip.space, inherited_def, p_status_type));
    assert!(!vm_skip.defs.is_skipped_or_inherited(&vm_skip.space, clean_def, p_status_type));

    let obj_cls = vm_skip.space.classes.by_path("Core.Object").unwrap();
    let ase_fields = vec![
        decl(&mut vm_skip, "OwnerComponent", PropKind::Object { class: obj_cls }),
        decl(&mut vm_skip, "StatusEffectDefinition", PropKind::Object { class: obj_cls }),
        decl(&mut vm_skip, "HitRegion", PropKind::Object { class: obj_cls }),
    ];
    let ase_sid = vm_skip
        .space
        .classes
        .define_struct("WillowGame.StatusEffectsComponent.ActiveStatusEffect", None, ase_fields)
        .unwrap();
    let comp_props = vec![decl(
        &mut vm_skip,
        "ActiveStatusEffects",
        PropKind::Array(Box::new(PropKind::Struct(ase_sid))),
    )];
    let comp_cls = def_class(&mut vm_skip, "WillowGame.StatusEffectsComponent", obj_cls, comp_props);
    let f_reg_decl = FunctionDecl::native(
        ObjectPath::parse(IS_REGION_AFFECTED_WITH_STATUS_EFFECT).unwrap(),
        "StatusEffectsComponent.IsRegionAffectedWithStatusEffect(Object,Object,Int)",
    )
    .with_owner(comp_cls)
    .with_params(vec![
        decl(&mut vm_skip, "Region", PropKind::Object { class: obj_cls }),
        decl(&mut vm_skip, "StatusEffect", PropKind::Object { class: obj_cls }),
        decl(&mut vm_skip, "AffectedIndex", PropKind::Int),
    ]);
    let f_reg = vm_skip.declare_function(f_reg_decl).unwrap();
    vm_skip.declare_method(comp_cls, "IsRegionAffectedWithStatusEffect", None, f_reg).unwrap();
    register(&mut vm_skip).unwrap();
    let comp = vm_skip.space.alloc(comp_cls, "SkipComp", None, Origin::Runtime).unwrap();

    // Direct skipped tag -> NotRead ("was skipped when decoded"), zero writes.
    let m0 = marks_all(&vm_skip);
    assert!(matches!(
        vm_skip.call(f_reg, Some(comp), vec![Value::Object(None), Value::Object(Some(direct_def))]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead && n.what.contains("was skipped when decoded")
    ));
    assert_eq!(marks_all(&vm_skip), m0);

    // Inherited skipped tag -> NotRead ("was skipped when decoded"), zero writes.
    assert!(matches!(
        vm_skip.call(f_reg, Some(comp), vec![Value::Object(None), Value::Object(Some(inherited_def))]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead && n.what.contains("was skipped when decoded")
    ));
    assert_eq!(marks_all(&vm_skip), m0);

    // Valid whole-slot child override -> succeeds cleanly!
    assert_eq!(
        vm_skip
            .call(f_reg, Some(comp), vec![Value::Object(None), Value::Object(Some(clean_def))])
            .unwrap()
            .ret,
        Value::Bool(false)
    );
    let _ = std::fs::remove_dir_all(&skip_dir);

    // --- 2. Missing behavior kernel preflight in `tick_status_effects` ---
    let mut x2 = make_fx(ParityMode::Off, RegMode::None);
    register(&mut x2.vm).unwrap();
    enable_headless_status_effect_presentation(&mut x2.vm).unwrap();
    // Note: `RegMode::None` + `register` does NOT register `ow_behavior::kernel::natives::Pack`.
    assert!(x2.vm.service::<ow_behavior::kernel::natives::Kernel>().is_none());
    let beh_cls = def_class(&mut x2.vm, "WillowGame.NoKernelBeh", x2.object, Vec::new());
    let kinfo_fields = vec![
        decl(&mut x2.vm, "bIsInitialRunOfThisBehavior", PropKind::Bool),
        decl(&mut x2.vm, "NextExecutionDelayTime", PropKind::Float),
    ];
    let kinfo_sid = x2
        .vm
        .space
        .classes
        .define_struct("Engine.NoKernelInfo", None, kinfo_fields)
        .unwrap();
    let ev_fields = vec![decl(&mut x2.vm, "V", PropKind::Int)];
    let ev_sid = x2
        .vm
        .space
        .classes
        .define_struct("Engine.NoKernelEv", None, ev_fields)
        .unwrap();
    add_method_native(
        &mut x2.vm,
        beh_cls,
        "WillowGame.NoKernelBeh",
        "ApplyBehavior",
        &[
            ("SelfObject", PropKind::Object { class: x2.object }, 0),
            ("KernelInfo", PropKind::Struct(kinfo_sid), 0),
            ("Instigator", PropKind::Object { class: x2.object }, 0),
            ("Other", PropKind::Object { class: x2.object }, 0),
            ("EventData", PropKind::Struct(ev_sid), 0),
        ],
        None,
        |_| Ok(Value::None),
    );
    let beh = x2.vm.space.alloc(beh_cls, "NoKernelBehObj", None, Origin::Runtime).unwrap();
    let pawn2 = x2.vm.space.alloc(x2.willow_pawn, "PawnNoKern", None, Origin::Runtime).unwrap();
    let reg2 = x2.vm.space.alloc(x2.hit_region, "RegNoKern", None, Origin::Runtime).unwrap();
    let comp2 = make_comp(&mut x2, Some(pawn2), None);
    let def2 = make_def(&mut x2, "DefNoKern", 1, false, None, &[], 1.0);
    set(&mut x2.vm, def2, "OnDurationEnd", Value::array(vec![Value::Object(Some(beh))])).unwrap();
    let entry2 = make_ase(&x2, comp2, Some(def2), Some(reg2), 0.1, 0.0, 0.0, 0.0, None);
    set(&mut x2.vm, comp2, "ActiveStatusEffects", Value::array(vec![entry2])).unwrap();

    let m2 = marks_all(&x2.vm);
    assert!(matches!(
        tick_status_effects(&mut x2.vm, comp2, 0.2),
        Err(VmError::NotYet(n)) if matches!(n.missing, Missing::LayerAbsent(_))
    ));
    assert_eq!(marks_all(&x2.vm), m2, "missing behavior kernel must refuse write-free");

    // --- 3. Wrong-class unloaded receiver in `tick_status_effects` checks ancestry BEFORE residency ---
    let cold_wrong = x2.vm.space.alloc(x2.willow_pawn, "ColdWrongClass", None, Origin::Runtime).unwrap();
    x2.vm.space.heap.get_mut(cold_wrong).unwrap().slots.clear();
    let m3 = marks_all(&x2.vm);
    assert!(matches!(
        tick_status_effects(&mut x2.vm, cold_wrong, 0.1),
        Err(VmError::Script { .. })
    ));
    assert_eq!(marks_all(&x2.vm), m3, "wrong-class unloaded receiver must fail Script with 0 writes/loads");

    // --- 4. Overtime entry (`TotalElapsedTime > Duration`) clamps `step_dt` to >= 0.0 ---
    let comp3 = make_comp(&mut x2, Some(pawn2), None);
    let def3 = make_def(&mut x2, "DefOvertime", 1, false, None, &[], 1.0);
    let overtime_entry = make_ase(&x2, comp3, Some(def3), Some(reg2), 1.0, 1.5, 0.2, 0.0, None);
    set(&mut x2.vm, comp3, "ActiveStatusEffects", Value::array(vec![overtime_entry])).unwrap();
    tick_status_effects(&mut x2.vm, comp3, 0.1).unwrap();
    assert_eq!(get(&mut x2.vm, comp3, "ActiveStatusEffects").unwrap(), Some(Value::array(vec![])));
}
