//! Wave 22 #5 — `ow-combat` Bleed / Gib / UI-Audio / Dialog-Stop `ParityMode::Off` E2E tests.
//!
//! Synthetic fixtures only (`AGENTS.md` rule 9). Verifies:
//! 1. `ParityMode::Reference` remains 100% strict (binds none of these natives, refuses every `Off`-only service).
//! 2. `ParityMode::Off` without opt-in services preserves every existing `NotYet::not_ported` refusal write-free.
//! 3. `ParityMode::Off` with `HeadlessPresentation` (+ `HeadlessDyingScream` for active `DyingScream` and optional
//!    `OffPresentationTelemetry`) completes `Actor.SetHidden`, `WillowPawn.StopSounds`,
//!    `WillowPlayerController.PlayUIAkEvent`, `WillowPlayerPawn.PlayUIAkEvent`,
//!    `WillowPlayerPawn.SetShadowCasting`, `GearboxDialogComponent.StopTalking`, and
//!    `WillowPawn.TryFullBodyGib` cleanly and deterministically (all marked `UNVERIFIED` in game).
//! 4. `OffPresentationTelemetry` is strictly bounded (FIFO drop-oldest at `MAX_PRESENTATION_TELEMETRY_EVENTS`),
//!    tracks dropped counts deterministically, and refuses duplicate registration.
//!
//! AI-assisted (Antigravity / Gemini Helium).

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use ow_attr::AttributeSystem;
use ow_combat::bcyl_tail::{GIB_DYING_SCREAM_NOT_PORTED, TRY_FULL_BODY_GIB};
use ow_combat::bleed_natives::{
    GIB_DYING_SCREAM_HEADLESS_LINE, MAX_PRESENTATION_TELEMETRY_EVENTS, OffPresentationEvent,
    PLAY_UI_AK_EVENT_PAWN, PLAY_UI_AK_EVENT_PC, SET_HIDDEN, SET_HIDDEN_HEADLESS_LINE,
    STOP_SOUNDS, STOP_SOUNDS_HEADLESS_LINE, enable_headless_dying_scream,
    enable_headless_presentation, enable_off_presentation_telemetry,
};
use ow_combat::go_down::{
    SET_SHADOW_CASTING_HEADLESS_LINE, SET_SHADOW_CASTING_REATTACH, STOP_TALKING_HEADLESS_LINE,
};
use ow_combat::hit::{self, CombatState};
use ow_core::{Missing, ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, FuncId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::{StructValue, Value};
use ow_package::testkit::script::{FunctionSpec, ScriptToy};
use ow_vm::api::{FunctionDecl, NativePack, Vm};
use ow_vm::error::VmError;

static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

struct Harness {
    vm: Vm,
    dir: PathBuf,
    // Classes
    object: ClassId,
    world_info: ClassId,
    death_def: ClassId,
    prim_comp: ClassId,
    ak_comp: ClassId,
    ak_event: ClassId,
    non_prim_comp: ClassId,
    willow_ai_pawn: ClassId,
    willow_player_pawn: ClassId,
    willow_pc: ClassId,
    dialog_event_data: ClassId,
    dialog_comp: ClassId,
    // Structs
    ak_playing: StructId,
    comp_data_sid: StructId,
    union_sid: StructId,
    data_set: StructId,
    // Native FuncIds
    f_set_hidden: FuncId,
    f_stop_sounds: FuncId,
    f_play_ui_pc: FuncId,
    f_play_ui_pawn: FuncId,
    f_set_shadow: FuncId,
    f_stop_talking: FuncId,
    f_try_gib: FuncId,
    check_dying_calls: Rc<Cell<u32>>,
}

impl Drop for Harness {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn decl(vm: &mut Vm, name: &str, kind: PropKind) -> PropertyDecl {
    PropertyDecl::new(vm.space.names.intern(name), kind)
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
    let ps: Vec<PropertyDecl> = params
        .iter()
        .map(|(n, k, flags)| PropertyDecl::new(vm.space.names.intern(n), k.clone()).with_flags(*flags))
        .collect();
    let mut d = FunctionDecl::native(ObjectPath::parse(path).unwrap(), path)
        .with_owner(owner)
        .with_params(ps);
    if let Some(r) = ret {
        d = d.with_result(PropertyDecl::new(vm.space.names.intern("ReturnValue"), r));
    }
    vm.declare_function(d).unwrap()
}

fn make(vm: &mut Vm, class: ClassId, name: &str) -> ObjRef {
    vm.space.alloc(class, name, None, Origin::Runtime).unwrap()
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

fn counters(vm: &Vm) -> (u64, u64, u64, u64) {
    (
        vm.space.heap.committed_writes(),
        vm.rng.draws(),
        vm.defs.load_transitions(),
        vm.class_code_loads(),
    )
}

fn build_harness(mode: ParityMode) -> Harness {
    let seq = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("ow-combat-w22-bleed-{}-{seq}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let mut core_toy = ScriptToy::new(&[]);
    core_toy.class("Object", 0);
    let core = core_toy.build();

    let mut wg_toy = ScriptToy::new(&["Object"]);
    let core_pkg = wg_toy.p.add_import("Core", "Package", 0, "Core");
    let obj_imp = wg_toy.p.add_import("Core", "Class", core_pkg, "Object");
    let gi = wg_toy.class("WillowGameInfo", obj_imp);
    wg_toy.function(
        gi,
        "GetSkillManager",
        &[],
        Some(("Object", obj_imp)),
        &[],
        &FunctionSpec::new(0x0000_0400, "GetSkillManager"),
        |_| None,
    );
    let wg = wg_toy.build();

    let defs = DefStore::from_synthetic(
        &dir,
        &[("Core.upk", core.as_slice()), ("WillowGame.upk", wg.as_slice())],
        IdentityPolicy::FirstInScanOrder,
        mode,
    )
    .unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), mode);
    vm.add_service(CombatState::default()).unwrap();

    let object = vm.find_class("Core.Object").unwrap();
    let o = PropKind::Object { class: object };
    let cls_kind = PropKind::Class { meta: object };

    let net_mode_names = ["NM_Standalone", "NM_DedicatedServer", "NM_ListenServer", "NM_Client"]
        .into_iter()
        .map(|n| vm.space.names.intern(n))
        .collect();
    let net_mode_enum = vm.space.classes.define_enum("Engine.WorldInfo.ENetMode", net_mode_names).unwrap();

    let actor_props = vec![
        decl(&mut vm, "bHidden", PropKind::Bool),
        decl(&mut vm, "bNetDirty", PropKind::Bool),
        decl(&mut vm, "bSkipHiddenReplication", PropKind::Bool),
        decl(&mut vm, "Components", PropKind::Array(Box::new(o.clone()))),
        decl(&mut vm, "WorldInfo", o.clone()),
    ];
    let actor = def_class(&mut vm, "Engine.Actor", object, actor_props);

    let wi_props = vec![
        decl(&mut vm, "TimeSeconds", PropKind::Float),
        decl(&mut vm, "NetMode", PropKind::Byte { enum_: Some(net_mode_enum) }),
        decl(&mut vm, "Game", o.clone()),
    ];
    let world_info = def_class(&mut vm, "Engine.WorldInfo", actor, wi_props);

    let ak_event = def_class(&mut vm, "Engine.AkEvent", object, vec![]);
    let ak_comp = def_class(&mut vm, "Engine.AkComponent", object, vec![]);
    let non_prim_comp = def_class(&mut vm, "Engine.ActorComponent", object, vec![]);
    let prim_props = vec![
        decl(&mut vm, "CastShadow", PropKind::Bool),
        decl(&mut vm, "bCastDynamicShadow", PropKind::Bool),
    ];
    let prim_comp = def_class(&mut vm, "Engine.PrimitiveComponent", object, prim_props);

    let ak_playing_fields = vec![
        decl(&mut vm, "SourceComponent", o.clone()),
        decl(&mut vm, "AkPlayingId", PropKind::Int),
    ];
    let ak_playing = vm
        .space
        .classes
        .define_struct("Engine.AkEvent.AkPlayingInfo", None, ak_playing_fields)
        .unwrap();

    let gore_fields = vec![
        decl(&mut vm, "HealthPctDamageThreshold", PropKind::Float),
        decl(&mut vm, "DamageTypeTrigger", o.clone()),
        decl(&mut vm, "DamageSourceTrigger", cls_kind.clone()),
    ];
    let gore_trigger = vm
        .space
        .classes
        .define_struct("WillowGame.BodyHitRegionDefinition.GoreTriggerData", None, gore_fields)
        .unwrap();

    let dd_props = vec![
        decl(&mut vm, "bCensorGibs", PropKind::Bool),
        decl(&mut vm, "BehaviorProviderDefinition", o.clone()),
        decl(&mut vm, "GibTriggers", PropKind::Array(Box::new(PropKind::Struct(gore_trigger)))),
    ];
    let death_def = def_class(&mut vm, "WillowGame.BodyClassDeathDefinition", object, dd_props);

    let cd_fields = vec![decl(&mut vm, "Component", o.clone())];
    let comp_data_sid = vm
        .space
        .classes
        .define_struct("Engine.IInstanceData.ComponentData", None, cd_fields)
        .unwrap();
    let union_fields = vec![
        decl(&mut vm, "BodyCompositionIndex", PropKind::Int),
        decl(&mut vm, "ComponentData", PropKind::Struct(comp_data_sid)),
    ];
    let union_sid = vm
        .space
        .classes
        .define_struct("Engine.IInstanceData.InstanceDataUnion", None, union_fields)
        .unwrap();
    let ds_fields = vec![decl(&mut vm, "Data", PropKind::Array(Box::new(PropKind::Struct(union_sid))))];
    let data_set = vm
        .space
        .classes
        .define_struct("Engine.IInstanceData.InstanceDataSet", None, ds_fields)
        .unwrap();

    let vec_fields = vec![
        decl(&mut vm, "X", PropKind::Float),
        decl(&mut vm, "Y", PropKind::Float),
        decl(&mut vm, "Z", PropKind::Float),
    ];
    let vec_sid = vm.space.classes.define_struct("Core.Object.Vector", None, vec_fields).unwrap();

    let pawn_props = vec![
        decl(&mut vm, "Controller", o.clone()),
        decl(&mut vm, "HealthVar", PropKind::Float),
        decl(&mut vm, "HealthMaxVar", PropKind::Float),
        decl(&mut vm, "DeathTime", PropKind::Float),
        decl(&mut vm, "DyingScream", PropKind::Struct(ak_playing)),
    ];
    let pawn = def_class(&mut vm, "Engine.Pawn", actor, pawn_props);

    let wp_props = vec![
        decl(&mut vm, "bGibbed", PropKind::Bool),
        decl(&mut vm, "bDidServerGibPawn", PropKind::Bool),
        decl(&mut vm, "MyDeathDef", o.clone()),
        decl(&mut vm, "InstanceDataState", PropKind::Struct(data_set)),
    ];
    let willow_pawn = def_class(&mut vm, "WillowGame.WillowPawn", pawn, wp_props);
    let willow_ai_pawn = def_class(&mut vm, "WillowGame.WillowAIPawn", willow_pawn, vec![]);
    let willow_player_pawn = def_class(&mut vm, "WillowGame.WillowPlayerPawn", willow_pawn, vec![]);

    let ctrl_props = vec![decl(&mut vm, "Pawn", o.clone())];
    let controller = def_class(&mut vm, "Engine.Controller", actor, ctrl_props);
    let pc_props = vec![decl(&mut vm, "PlayerStats", o.clone())];
    let willow_pc = def_class(&mut vm, "WillowGame.WillowPlayerController", controller, pc_props);

    let ed_props = vec![
        decl(&mut vm, "LiveTalkAction", o.clone()),
        decl(&mut vm, "LiveTalkActionDataID", PropKind::Int),
        decl(&mut vm, "LastTalker", o.clone()),
    ];
    let dialog_event_data = def_class(&mut vm, "GearboxFramework.GearboxDialogEventData", object, ed_props);
    let dc_props = vec![decl(&mut vm, "EventData", o.clone())];
    let dialog_comp = def_class(&mut vm, "GearboxFramework.GearboxDialogComponent", object, dc_props);

    let f_set_hidden = def_native(&mut vm, SET_HIDDEN, actor, &[("bNewHidden", PropKind::Bool, 0)], None);
    let f_stop_sounds = def_native(&mut vm, STOP_SOUNDS, willow_pawn, &[], None);
    let f_play_ui_pc = def_native(&mut vm, PLAY_UI_AK_EVENT_PC, willow_pc, &[("Event", o.clone(), 0)], None);
    let f_play_ui_pawn = def_native(&mut vm, PLAY_UI_AK_EVENT_PAWN, willow_player_pawn, &[("Event", o.clone(), 0)], None);
    let f_set_shadow = def_native(
        &mut vm,
        "WillowGame.WillowPlayerPawn.SetShadowCasting",
        willow_player_pawn,
        &[("Value", PropKind::Bool, 0)],
        None,
    );
    let f_stop_talking = def_native(
        &mut vm,
        "GearboxFramework.GearboxDialogComponent.StopTalking",
        dialog_comp,
        &[
            ("Tag", PropKind::Name, PropertyDecl::OPTIONAL),
            ("bForce", PropKind::Bool, PropertyDecl::OPTIONAL),
        ],
        None,
    );
    let f_try_gib = def_native(
        &mut vm,
        TRY_FULL_BODY_GIB,
        willow_pawn,
        &[
            ("Damage", PropKind::Float, 0),
            ("InstigatedBy", o.clone(), 0),
            ("DamageType", cls_kind, 0),
            ("DamageTypeDefinition", o, 0),
            ("HitLocation", PropKind::Struct(vec_sid), 0),
            ("Momentum", PropKind::Struct(vec_sid), 0),
        ],
        Some(PropKind::Bool),
    );

    let check_dying_calls = Rc::new(Cell::new(0u32));
    let calls_c = Rc::clone(&check_dying_calls);
    let check_fn = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse("WillowGame.WillowPawn.CheckGoToDyingState").unwrap(),
                "WillowPawn.CheckGoToDyingState()",
            )
            .with_owner(willow_pawn),
        )
        .unwrap();
    vm.declare_method(willow_pawn, "CheckGoToDyingState", None, check_fn).unwrap();
    vm.register_native(
        "WillowPawn.CheckGoToDyingState()",
        Rc::new(move |_| {
            calls_c.set(calls_c.get() + 1);
            Ok(Value::None)
        }),
    )
    .unwrap();

    hit::Pack.register(&mut vm).unwrap();

    Harness {
        vm,
        dir,
        object,
        world_info,
        death_def,
        prim_comp,
        ak_comp,
        ak_event,
        non_prim_comp,
        willow_ai_pawn,
        willow_player_pawn,
        willow_pc,
        dialog_event_data,
        dialog_comp,
        ak_playing,
        comp_data_sid,
        union_sid,
        data_set,
        f_set_hidden,
        f_stop_sounds,
        f_play_ui_pc,
        f_play_ui_pawn,
        f_set_shadow,
        f_stop_talking,
        f_try_gib,
        check_dying_calls,
    }
}

fn shadow_state(h: &Harness, entries: &[(i32, Option<ObjRef>)]) -> Value {
    let rows = entries
        .iter()
        .map(|&(idx, comp)| {
            Value::structure(
                h.union_sid,
                vec![Value::Int(idx), Value::structure(h.comp_data_sid, vec![Value::Object(comp)])],
            )
        })
        .collect();
    Value::structure(h.data_set, vec![Value::array(rows)])
}

fn scream_val(h: &Harness, src: Option<ObjRef>, id: i32) -> Value {
    Value::Struct(Rc::new(StructValue {
        ty: h.ak_playing,
        fields: vec![Value::Object(src), Value::Int(id)],
    }))
}

#[test]
fn reference_mode_remains_strict_and_binds_nothing() {
    let mut h = build_harness(ParityMode::Reference);
    assert!(!h.vm.is_bound(h.f_set_hidden));
    // `death.rs` intentionally keeps its pre-existing Reference-mode no-op for `WillowPawn.StopSounds`.
    // Calling it must stay a silent no-op with zero heap writes and zero logs.
    assert!(h.vm.is_bound(h.f_stop_sounds));
    let pawn = make(&mut h.vm, h.willow_player_pawn, "RefPawn");
    let ak = make(&mut h.vm, h.ak_comp, "RefAk");
    set(&mut h.vm, pawn, "Components", Value::array(vec![Value::Object(Some(ak))]));
    let before = counters(&h.vm);
    let log_len = h.vm.log.len();
    assert_eq!(h.vm.call(h.f_stop_sounds, Some(pawn), vec![]).unwrap().ret, Value::None);
    assert_eq!(counters(&h.vm), before);
    assert_eq!(h.vm.log.len(), log_len);

    assert!(!h.vm.is_bound(h.f_play_ui_pc));
    assert!(!h.vm.is_bound(h.f_play_ui_pawn));
    assert!(!h.vm.is_bound(h.f_set_shadow));
    assert!(!h.vm.is_bound(h.f_stop_talking));
    assert!(!h.vm.is_bound(h.f_try_gib));

    assert!(matches!(enable_headless_presentation(&mut h.vm), Err(VmError::Registration { .. })));
    assert!(matches!(enable_headless_dying_scream(&mut h.vm), Err(VmError::Registration { .. })));
    assert!(matches!(enable_off_presentation_telemetry(&mut h.vm), Err(VmError::Registration { .. })));
}

#[test]
fn off_mode_without_opt_in_preserves_not_ported_refusals_write_free() {
    let mut h = build_harness(ParityMode::Off);
    let world = make(&mut h.vm, h.world_info, "WI");
    let dd = make(&mut h.vm, h.death_def, "DD");
    let ak = make(&mut h.vm, h.ak_comp, "Ak");
    let prim_zero = make(&mut h.vm, h.prim_comp, "Prim0");
    let prim_body = make(&mut h.vm, h.prim_comp, "Prim1");
    set(&mut h.vm, prim_body, "CastShadow", Value::Bool(true));
    set(&mut h.vm, prim_body, "bCastDynamicShadow", Value::Bool(true));
    let cold_event = h
        .vm
        .space
        .alloc_stand_in(h.ak_event, "ColdUiAk", Origin::Default { class: h.ak_event })
        .unwrap();

    let wpc = make(&mut h.vm, h.willow_pc, "WPC");
    let player = make(&mut h.vm, h.willow_player_pawn, "Maya");
    set(&mut h.vm, player, "Controller", Value::Object(Some(wpc)));
    set(&mut h.vm, player, "Components", Value::array(vec![Value::Object(Some(ak))]));
    let state = shadow_state(&h, &[(0, Some(prim_zero)), (1, Some(prim_body))]);
    set(&mut h.vm, player, "InstanceDataState", state);

    let dialog = make(&mut h.vm, h.dialog_comp, "Dialog");
    let ev_data = make(&mut h.vm, h.dialog_event_data, "EvData");
    let live_act = make(&mut h.vm, h.object, "LiveAct");
    set(&mut h.vm, ev_data, "LiveTalkAction", Value::Object(Some(live_act)));
    set(&mut h.vm, dialog, "EventData", Value::Object(Some(ev_data)));

    let ai = make(&mut h.vm, h.willow_ai_pawn, "Psycho");
    set(&mut h.vm, ai, "WorldInfo", Value::Object(Some(world)));
    set(&mut h.vm, ai, "MyDeathDef", Value::Object(Some(dd)));
    set(&mut h.vm, ai, "bDidServerGibPawn", Value::Bool(true));
    set(&mut h.vm, ai, "Components", Value::array(vec![Value::Object(Some(ak))]));
    let active_scream = scream_val(&h, Some(ak), 77);
    set(&mut h.vm, ai, "DyingScream", active_scream);

    let none_name = h.vm.space.names.intern("None");
    let before = counters(&h.vm);
    let log_len = h.vm.log.len();

    assert!(matches!(
        h.vm.call(h.f_set_hidden, Some(player), vec![Value::Bool(true)]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
    ));
    assert!(matches!(
        h.vm.call(h.f_stop_sounds, Some(player), vec![]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
    ));
    assert!(matches!(
        h.vm.call(h.f_play_ui_pc, Some(wpc), vec![Value::Object(Some(cold_event))]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
    ));
    assert!(matches!(
        h.vm.call(h.f_play_ui_pawn, Some(player), vec![Value::Object(Some(cold_event))]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
    ));
    assert!(matches!(
        h.vm.call(h.f_set_shadow, Some(player), vec![Value::Bool(false)]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted && n.what == SET_SHADOW_CASTING_REATTACH
    ));
    assert!(matches!(
        h.vm.call(h.f_stop_talking, Some(dialog), vec![Value::Name(none_name), Value::Bool(false)]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
    ));
    assert!(matches!(
        h.vm.call(h.f_stop_talking, Some(dialog), vec![Value::Name(none_name), Value::Bool(true)]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
    ));
    assert!(matches!(
        h.vm.call(
            h.f_try_gib,
            Some(ai),
            vec![
                Value::Float(50.0),
                Value::Object(None),
                Value::Class(None),
                Value::Object(None),
            ],
        ),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
    ));
    assert_eq!(counters(&h.vm), before, "all Off refusals without opt-in must remain write-free and load-free");
    assert_eq!(h.vm.log.len(), log_len);

    // HeadlessPresentation alone still refuses active DyingScream (preserving decision 2026-12-04-05 boundary).
    enable_headless_presentation(&mut h.vm).unwrap();
    let before = counters(&h.vm);
    assert!(matches!(
        h.vm.call(
            h.f_try_gib,
            Some(ai),
            vec![
                Value::Float(50.0),
                Value::Object(None),
                Value::Class(None),
                Value::Object(None),
            ],
        ),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted && n.what.as_ref() == GIB_DYING_SCREAM_NOT_PORTED
    ));
    assert_eq!(counters(&h.vm), before);
}

#[test]
fn off_mode_completes_all_bleed_gib_audio_and_dialog_stop_paths_with_telemetry() {
    let mut h = build_harness(ParityMode::Off);
    enable_headless_presentation(&mut h.vm).unwrap();
    enable_headless_dying_scream(&mut h.vm).unwrap();
    let telemetry = enable_off_presentation_telemetry(&mut h.vm).unwrap();

    // Duplicate registration refuses cleanly.
    assert!(matches!(enable_headless_presentation(&mut h.vm), Err(VmError::Registration { .. })));
    assert!(matches!(enable_headless_dying_scream(&mut h.vm), Err(VmError::Registration { .. })));
    assert!(matches!(enable_off_presentation_telemetry(&mut h.vm), Err(VmError::Registration { .. })));

    let world = make(&mut h.vm, h.world_info, "WI");
    set(&mut h.vm, world, "NetMode", Value::Byte(0)); // NM_Standalone
    let dd = make(&mut h.vm, h.death_def, "DD");
    let ak = make(&mut h.vm, h.ak_comp, "Ak");
    let prim_zero = make(&mut h.vm, h.prim_comp, "Prim0");
    let prim_body = make(&mut h.vm, h.prim_comp, "Prim1");
    let non_prim = make(&mut h.vm, h.non_prim_comp, "OtherComp");
    set(&mut h.vm, prim_zero, "CastShadow", Value::Bool(true));
    set(&mut h.vm, prim_zero, "bCastDynamicShadow", Value::Bool(true));
    set(&mut h.vm, prim_body, "CastShadow", Value::Bool(true));
    set(&mut h.vm, prim_body, "bCastDynamicShadow", Value::Bool(true));

    let cold_event = h
        .vm
        .space
        .alloc_stand_in(h.ak_event, "ColdUiAk", Origin::Default { class: h.ak_event })
        .unwrap();
    let wpc = make(&mut h.vm, h.willow_pc, "WPC");
    let player = make(&mut h.vm, h.willow_player_pawn, "Maya");
    set(&mut h.vm, player, "Controller", Value::Object(Some(wpc)));
    set(&mut h.vm, player, "Components", Value::array(vec![Value::Object(Some(ak))]));
    let state = shadow_state(&h, &[(0, Some(prim_zero)), (1, Some(prim_body)), (2, Some(non_prim))]);
    set(&mut h.vm, player, "InstanceDataState", state);

    let dialog = make(&mut h.vm, h.dialog_comp, "Dialog");
    let ev_data = make(&mut h.vm, h.dialog_event_data, "EvData");
    let live_act = make(&mut h.vm, h.object, "LiveAct");
    set(&mut h.vm, ev_data, "LiveTalkAction", Value::Object(Some(live_act)));
    set(&mut h.vm, ev_data, "LiveTalkActionDataID", Value::Int(12));
    set(&mut h.vm, ev_data, "LastTalker", Value::Object(Some(player)));
    set(&mut h.vm, dialog, "EventData", Value::Object(Some(ev_data)));

    let ai = make(&mut h.vm, h.willow_ai_pawn, "Bandit");
    set(&mut h.vm, ai, "WorldInfo", Value::Object(Some(world)));
    set(&mut h.vm, ai, "MyDeathDef", Value::Object(Some(dd)));
    set(&mut h.vm, ai, "bDidServerGibPawn", Value::Bool(true));
    set(&mut h.vm, ai, "Components", Value::array(vec![Value::Object(Some(ak))]));
    let active_scream = scream_val(&h, Some(ak), 99);
    set(&mut h.vm, ai, "DyingScream", active_scream);

    let none_name = h.vm.space.names.intern("None");
    let loads_before = h.vm.defs.load_transitions();
    let log_start = h.vm.log.len();

    // 1. Actor.SetHidden(true)
    h.vm.call(h.f_set_hidden, Some(player), vec![Value::Bool(true)]).unwrap();
    assert_eq!(get(&h.vm, player, "bHidden"), Value::Bool(true));
    assert_eq!(get(&h.vm, player, "bNetDirty"), Value::Bool(true));

    // 2. WillowPawn.StopSounds()
    h.vm.call(h.f_stop_sounds, Some(player), vec![]).unwrap();

    // 3. PlayUIAkEvent (PC and Pawn, never loading AkEvent)
    h.vm.call(h.f_play_ui_pc, Some(wpc), vec![Value::Object(Some(cold_event))]).unwrap();
    h.vm.call(h.f_play_ui_pawn, Some(player), vec![Value::Object(Some(cold_event))]).unwrap();
    assert_eq!(h.vm.defs.load_transitions(), loads_before);

    // 4. SetShadowCasting(false) updates BodyCompositionIndex != 0 PrimitiveComponents only
    h.vm.call(h.f_set_shadow, Some(player), vec![Value::Bool(false)]).unwrap();
    assert_eq!(get(&h.vm, prim_body, "CastShadow"), Value::Bool(false));
    assert_eq!(get(&h.vm, prim_body, "bCastDynamicShadow"), Value::Bool(false));
    assert_eq!(get(&h.vm, prim_zero, "CastShadow"), Value::Bool(true));
    assert_eq!(get(&h.vm, prim_zero, "bCastDynamicShadow"), Value::Bool(true));

    // 5. StopTalking clears live line fields and component EventData
    h.vm.call(h.f_stop_talking, Some(dialog), vec![Value::Name(none_name), Value::Bool(false)]).unwrap();
    assert_eq!(get(&h.vm, ev_data, "LiveTalkAction"), Value::Object(None));
    assert_eq!(get(&h.vm, ev_data, "LiveTalkActionDataID"), Value::Int(0));
    assert_eq!(get(&h.vm, ev_data, "LastTalker"), Value::Object(None));
    assert_eq!(get(&h.vm, dialog, "EventData"), Value::Object(None));

    // 6. StopTalking(bForce=true) without a live line succeeds and preserves inactive EventData
    set(&mut h.vm, dialog, "EventData", Value::Object(Some(ev_data)));
    h.vm.call(h.f_stop_talking, Some(dialog), vec![Value::Name(none_name), Value::Bool(true)]).unwrap();
    assert_eq!(get(&h.vm, dialog, "EventData"), Value::Object(Some(ev_data)));

    // 7. TryFullBodyGib on dead AI pawn with non-empty Components AND active DyingScream
    let gibbed = h
        .vm
        .call(
            h.f_try_gib,
            Some(ai),
            vec![
                Value::Float(100.0),
                Value::Object(Some(wpc)),
                Value::Class(None),
                Value::Object(None),
            ],
        )
        .unwrap()
        .ret;
    assert_eq!(gibbed, Value::Bool(true));
    assert_eq!(get(&h.vm, ai, "bGibbed"), Value::Bool(true));
    assert_eq!(get(&h.vm, ai, "bHidden"), Value::Bool(true));
    assert_eq!(get(&h.vm, ai, "bNetDirty"), Value::Bool(true));
    assert_eq!(get(&h.vm, ai, "bDidServerGibPawn"), Value::Bool(true));
    assert_eq!(get(&h.vm, ai, "bSkipHiddenReplication"), Value::Bool(true));
    assert_eq!(get(&h.vm, ai, "DyingScream"), scream_val(&h, None, 0));
    assert_eq!(h.check_dying_calls.get(), 1);

    // Calling TryFullBodyGib a second time is an exact early-exit no-op.
    let writes_after_gib = h.vm.space.heap.committed_writes();
    let tel_len = telemetry.borrow().len();
    let gibbed_again = h
        .vm
        .call(
            h.f_try_gib,
            Some(ai),
            vec![
                Value::Float(100.0),
                Value::Object(Some(wpc)),
                Value::Class(None),
                Value::Object(None),
            ],
        )
        .unwrap()
        .ret;
    assert_eq!(gibbed_again, Value::Bool(true));
    assert_eq!(h.vm.space.heap.committed_writes(), writes_after_gib);
    assert_eq!(telemetry.borrow().len(), tel_len);

    // Verify exact harness log lines and deterministic telemetry sequence.
    assert_eq!(
        &h.vm.log[log_start..],
        &[
            SET_HIDDEN_HEADLESS_LINE.to_string(),
            STOP_SOUNDS_HEADLESS_LINE.to_string(),
            ow_combat::bleed_natives::PLAY_UI_AK_EVENT_HEADLESS_LINE.to_string(),
            ow_combat::bleed_natives::PLAY_UI_AK_EVENT_HEADLESS_LINE.to_string(),
            SET_SHADOW_CASTING_HEADLESS_LINE.to_string(),
            STOP_TALKING_HEADLESS_LINE.to_string(),
            STOP_TALKING_HEADLESS_LINE.to_string(),
            SET_HIDDEN_HEADLESS_LINE.to_string(),
            GIB_DYING_SCREAM_HEADLESS_LINE.to_string(),
        ]
    );
    assert_eq!(
        telemetry.borrow().snapshot(),
        vec![
            OffPresentationEvent::SetHidden { actor: player, hidden: true },
            OffPresentationEvent::StopSounds { pawn: player },
            OffPresentationEvent::PlayUiAkEvent { event: Some(cold_event) },
            OffPresentationEvent::PlayUiAkEvent { event: Some(cold_event) },
            OffPresentationEvent::SetShadowCasting { pawn: player, cast_shadows: false, component_count: 1 },
            OffPresentationEvent::StopTalking { component: dialog, forced: false, had_live_line: true },
            OffPresentationEvent::StopTalking { component: dialog, forced: true, had_live_line: false },
            OffPresentationEvent::SetHidden { actor: ai, hidden: true },
            OffPresentationEvent::DyingScreamStopped {
                pawn: ai,
                source_component: Some(ak),
                ak_playing_id: 99,
            },
        ]
    );
}

#[test]
fn off_presentation_telemetry_is_strictly_bounded_fifo() {
    let mut h = build_harness(ParityMode::Off);
    enable_headless_presentation(&mut h.vm).unwrap();
    let telemetry = enable_off_presentation_telemetry(&mut h.vm).unwrap();

    let wpc = make(&mut h.vm, h.willow_pc, "WPC");
    let total = MAX_PRESENTATION_TELEMETRY_EVENTS + 14;
    let mut events = Vec::with_capacity(total);
    for i in 0..total {
        let ev = make(&mut h.vm, h.ak_event, &format!("UiEv_{i}"));
        events.push(ev);
        h.vm.call(h.f_play_ui_pc, Some(wpc), vec![Value::Object(Some(ev))]).unwrap();
    }

    let snap = telemetry.borrow().snapshot();
    assert_eq!(telemetry.borrow().len(), MAX_PRESENTATION_TELEMETRY_EVENTS);
    assert_eq!(telemetry.borrow().dropped(), 14);
    assert_eq!(snap.len(), MAX_PRESENTATION_TELEMETRY_EVENTS);
    assert_eq!(snap.first(), Some(&OffPresentationEvent::PlayUiAkEvent { event: Some(events[14]) }));
    assert_eq!(snap.last(), Some(&OffPresentationEvent::PlayUiAkEvent { event: Some(events[total - 1]) }));

    telemetry.borrow_mut().clear();
    assert!(telemetry.borrow().is_empty());
    assert_eq!(telemetry.borrow().dropped(), 0);
}
