//! Phase 2A verification: `PersistentLevel.GameSequences[]` retention, `WorldInfo.GetGameSequence()`,
//! `LevelSequenceBringup` hook, Matinee `SeqVar_*` decoding + non-poisoning diagnostics, and 60-tick live
//! `ParityMode::Off` execution on real installed `Glacial_P`, `SouthernShelf_P`, and `Sanctuary_P` (zero hardcoded
//! coordinates or embedded game payloads; `AGENTS.md` Rule 1 & Rule 9).
//! AI-assisted (Antigravity / Gemini 4 Neon).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use ow_attr::AttributeSystem;
use ow_core::{ObjectPath, PackageName, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_package::testkit::reflect::{toy_array_of, toy_struct};
use ow_package::testkit::script::ScriptToy;
use ow_package::testkit::{Export, PackageBuilder, ints};
use ow_vm::api::{FunctionDecl, Vm};
use ow_world::world::mapload::bringup::{BringUpOptions, RouteMode, bring_up_for_play};
use ow_world::world::mapload::load_map;
use ow_world::world::{SequenceBringupEvent, World, set_level_sequence_bringup};

use ow_host::world::{
    Driver, MatineeBindings, WorldFrame, WorldLink, WorldTick, build_installed, install_physics_with_matinee,
    matinee, play_balance, read_op_variables,
};

fn discover_cooked_dir() -> Option<PathBuf> {
    let candidates = [
        std::env::var_os("OW_GAME_DIR").map(PathBuf::from),
        std::env::var_os("OPENWILLOW_BL2").map(PathBuf::from),
        std::env::var_os("OW_BL2_ROOT").map(PathBuf::from),
        Some(PathBuf::from(
            r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2",
        )),
    ];
    for root in candidates.into_iter().flatten() {
        let cooked = if root
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("CookedPCConsole"))
        {
            root
        } else {
            root.join("WillowGame").join("CookedPCConsole")
        };
        if cooked.join("Glacial_P.upk").is_file() {
            return Some(cooked);
        }
    }
    None
}

fn push_i32(b: &mut Vec<u8>, v: i32) {
    b.extend_from_slice(&v.to_le_bytes());
}

fn push_fstr(b: &mut Vec<u8>, s: &str) {
    if s.is_empty() {
        push_i32(b, 0);
    } else {
        push_i32(b, (s.len() + 1) as i32);
        b.extend_from_slice(s.as_bytes());
        b.push(0);
    }
}

/// Builds a synthetic `Engine.upk` with `Actor`, `WorldInfo`, `Pawn`, `Sequence`, `SeqAct_Interp`,
/// `SeqVar_Object`, `SeqVar_ObjectList`, `SeqVar_Named`, `SeqVar_Player`, `SeqVar_External`, and `InterpTrackFaceFX`.
fn synthetic_engine_pkg() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&[
        "Class",
        "Function",
        "State",
        "ScriptStruct",
        "Enum",
        "IntProperty",
        "FloatProperty",
        "BoolProperty",
        "NameProperty",
        "ByteProperty",
        "ObjectProperty",
        "ClassProperty",
        "ArrayProperty",
        "StructProperty",
        "StrProperty",
    ]);
    let object = t.class("Object", 0);
    let vector = toy_struct(&mut t, object, "Vector", None);
    for f in ["X", "Y", "Z"] {
        t.prop("Float", vector, f, 0, 0);
    }
    let rotator = toy_struct(&mut t, object, "Rotator", None);
    for f in ["Pitch", "Yaw", "Roll"] {
        t.prop("Int", rotator, f, 0, 0);
    }
    let actor = t.class("Actor", object);
    let mut payload = ints(&[0]);
    payload.extend_from_slice(&t.none);
    let values = ["PHYS_None", "PHYS_Walking", "PHYS_Falling", "PHYS_Rotating", "PHYS_Interpolating"];
    payload.extend(ints(&[0, values.len() as i32]));
    for v in values {
        let bytes = t.p.fname(v, 0);
        payload.extend_from_slice(&bytes);
    }
    let mut e = Export::new(t.import("Enum"), "EPhysics", payload);
    e.outer = actor;
    let physics = t.p.add_export_with(e);
    for b in [
        "bDeleteMe",
        "bPendingDelete",
        "bStatic",
        "bNoDelete",
        "bScriptInitialized",
        "bRouteBeginPlayEvenIfStatic",
        "bExchangedRoles",
        "bLoadIfPhysXLevel0",
        "bLoadIfPhysXLevel1",
        "bLoadIfPhysXLevel2",
        "bHidden",
        "bCollideWorld",
        "bShouldBaseAtStartup",
    ] {
        t.prop("Bool", actor, b, 0, 0);
    }
    for b in ["Role", "RemoteRole", "TickGroup", "CollisionType"] {
        t.prop("Byte", actor, b, 0, 0);
    }
    t.prop("Byte", actor, "Physics", 0, physics);
    for f in ["LifeSpan", "LastRenderTime"] {
        t.prop("Float", actor, f, 0, 0);
    }
    t.prop("Object", actor, "Base", 0, actor);
    toy_array_of(&mut t, actor, "Touching", "Object", actor);
    t.prop("Struct", actor, "Location", 0, vector);
    t.prop("Struct", actor, "Rotation", 0, rotator);

    let game_info = t.class("GameInfo", actor);
    let world_info = t.class("WorldInfo", actor);
    for f in ["TimeSeconds", "RealTimeSeconds", "AudioTimeSeconds", "TimeDilation", "DeltaSeconds"] {
        t.prop("Float", world_info, f, 0, 0);
    }
    for b in ["bBegunPlay", "bStartup"] {
        t.prop("Bool", world_info, b, 0, 0);
    }
    t.prop("Byte", world_info, "NetMode", 0, 0);
    t.prop("Object", world_info, "Game", 0, game_info);
    toy_array_of(&mut t, world_info, "StreamingLevels", "Object", object);

    let link = toy_struct(&mut t, object, "SeqVarLink", None);
    t.prop_tail("Str", link, "LinkDesc", 0, &[]);
    toy_array_of(&mut t, link, "LinkedVariables", "Object", object);

    let input_link = toy_struct(&mut t, object, "SeqOpOutputInputLink", None);
    let seq_obj = t.class("SequenceObject", object);
    t.prop("Name", seq_obj, "ObjName", 0, 0);
    let seq_op = t.class("SequenceOp", seq_obj);
    t.prop("Object", input_link, "LinkedOp", 0, seq_op);
    let output_link = toy_struct(&mut t, object, "SeqOpOutputLink", None);
    toy_array_of(&mut t, output_link, "Links", "Struct", input_link);
    t.prop_tail("Str", output_link, "LinkDesc", 0, &[]);
    toy_array_of(&mut t, seq_op, "OutputLinks", "Struct", output_link);
    toy_array_of(&mut t, seq_op, "VariableLinks", "Struct", link);

    let seq = t.class("Sequence", seq_op);
    toy_array_of(&mut t, seq, "SequenceObjects", "Object", seq_obj);

    let seq_action = t.class("SequenceAction", seq_op);
    let interp = t.class("SeqAct_Interp", seq_action);
    for b in ["bIsPlaying", "bIsSkipped", "bInterpForPathBuilding"] {
        t.prop("Bool", interp, b, 0, 0);
    }
    t.prop("Float", interp, "PlayRate", 0, 0);

    let seq_var = t.class("SequenceVariable", seq_obj);
    t.prop("Name", seq_var, "VarName", 0, 0);
    let var_obj = t.class("SeqVar_Object", seq_var);
    t.prop("Object", var_obj, "ObjValue", 0, object);
    let var_list = t.class("SeqVar_ObjectList", var_obj);
    toy_array_of(&mut t, var_list, "ObjList", "Object", object);
    t.class("SeqVar_ObjectVolume", var_list);
    t.class("SeqVar_Player", var_obj);
    let var_named = t.class("SeqVar_Named", seq_var);
    t.prop("Name", var_named, "FindVarName", 0, 0);
    let var_ext = t.class("SeqVar_External", seq_var);
    t.prop_tail("Str", var_ext, "VariableLabel", 0, &[]);
    t.class("SeqVar_Float", seq_var);

    t.class("Pawn", actor);
    t.class("WillowSpectatorPoint", actor);
    t.class("World", object);
    t.class("Level", object);
    t.p.build()
}

/// Builds a synthetic map package whose `PersistentLevel` tail contains `GameSequences[1] = [Main_Sequence]`.
fn synthetic_map_with_game_sequence() -> Vec<u8> {
    let mut p = PackageBuilder::new_empty();
    p.names(["None"]);
    let engine = p.add_import("Core", "Package", 0, "Engine");
    let cls = |p: &mut PackageBuilder, name: &str| p.add_import("Core", "Class", engine, name);
    let (world, level, wi, spec, seq) = (
        cls(&mut p, "World"),
        cls(&mut p, "Level"),
        cls(&mut p, "WorldInfo"),
        cls(&mut p, "WillowSpectatorPoint"),
        cls(&mut p, "Sequence"),
    );
    let add = |p: &mut PackageBuilder, class: i32, name: &str, outer: i32, prefix: usize, tags: Vec<Vec<u8>>, tail: Vec<u8>| {
        let mut body = vec![0u8; prefix];
        for t in tags {
            body.extend_from_slice(&t);
        }
        body.extend_from_slice(&p.none());
        body.extend(tail);
        let mut export = Export::new(class, name, body);
        export.outer = outer;
        p.add_export_with(export)
    };
    assert_eq!(add(&mut p, world, "TheWorld", 0, 4, Vec::new(), Vec::new()), 1);

    // Full prefix through GameSequences[1] = [5] (Main_Sequence).
    let mut tail = Vec::new();
    push_i32(&mut tail, 2); // Actors.Owner = PersistentLevel
    push_i32(&mut tail, 2); // Actors.Count = 2
    push_i32(&mut tail, 3); // WorldInfo_0
    push_i32(&mut tail, 4); // WillowSpectatorPoint_0
    push_fstr(&mut tail, "unreal"); // URL.Protocol
    push_fstr(&mut tail, ""); // URL.Host
    push_fstr(&mut tail, "ToyMap"); // URL.Map
    push_fstr(&mut tail, ""); // URL.Portal
    push_i32(&mut tail, 0); // URL.Options.Count
    push_i32(&mut tail, 7777); // URL.Port
    push_i32(&mut tail, 1); // URL.Valid
    push_i32(&mut tail, 0); // Model
    push_i32(&mut tail, 0); // ModelComponents.Count
    push_i32(&mut tail, 1); // GameSequences.Count
    push_i32(&mut tail, 5); // Main_Sequence export index
    assert_eq!(add(&mut p, level, "PersistentLevel", 1, 4, Vec::new(), tail), 2);

    let role = p.byte_tag("Role", 3);
    let wi_tags = vec![
        role.clone(),
        p.float_tag("TimeDilation", 1.0),
        p.bool_tag("bLoadIfPhysXLevel0", true),
    ];
    assert_eq!(add(&mut p, wi, "WorldInfo_0", 2, 26, wi_tags, Vec::new()), 3);

    let spec_tags = vec![
        role,
        p.enum_tag("Physics", "EPhysics", "PHYS_Interpolating"),
        p.bool_tag("bLoadIfPhysXLevel0", true),
    ];
    assert_eq!(add(&mut p, spec, "WillowSpectatorPoint_0", 2, 26, spec_tags, Vec::new()), 4);
    assert_eq!(add(&mut p, seq, "Main_Sequence", 2, 4, Vec::new(), Vec::new()), 5);
    p.build()
}

#[test]
fn synthetic_game_sequences_get_game_sequence_and_bringup_hook() {
    let dir = std::env::temp_dir().join(format!("ow-host-phase2a-gs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let eng = synthetic_engine_pkg();
    let map = synthetic_map_with_game_sequence();
    let files: [(&str, &[u8]); 2] = [("Engine.upk", &eng), ("ToyGS_P.upk", &map)];
    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let mut world = World::new(vm, play_balance().unwrap(), &[]).unwrap();
    ow_world::world::player_login::register(&mut world.vm).unwrap();

    let report = load_map(&mut world, &PackageName::parse("ToyGS_P").unwrap()).unwrap();
    let _ = std::fs::remove_dir_all(&dir);

    assert_eq!(world.game_sequences().len(), 1);
    assert_eq!(report.game_sequences, world.game_sequences());
    let primary = world.primary_game_sequence().expect("Main_Sequence discovered");
    let primary_name = world.vm.space.names.text(world.vm.space.heap.get(primary).unwrap().name);
    assert_eq!(primary_name, "Main_Sequence");

    // Wire and call Engine.WorldInfo.GetGameSequence() and Engine.WorldInfo.NotifyMatchStarted().
    let wi_cls = world.vm.find_class("Engine.WorldInfo").unwrap();
    let f_get_seq = world
        .vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse("Engine.WorldInfo.GetGameSequence").unwrap(),
                ow_world::world::player_login::GET_GAME_SEQUENCE_KEY,
            )
            .with_owner(wi_cls),
        )
        .unwrap();
    let p_s = world.vm.space.names.intern("bStartup");
    let p_b = world.vm.space.names.intern("bBegin");
    let p_l = world.vm.space.names.intern("bLoaded");
    let f_notify = world
        .vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse("Engine.WorldInfo.NotifyMatchStarted").unwrap(),
                ow_world::world::player_login::NOTIFY_MATCH_STARTED_KEY,
            )
            .with_owner(wi_cls)
            .with_params(vec![
                PropertyDecl::new(p_s, PropKind::Bool),
                PropertyDecl::new(p_b, PropKind::Bool),
                PropertyDecl::new(p_l, PropKind::Bool),
            ]),
        )
        .unwrap();

    let wi = report.world_info;
    let got = world.vm.call(f_get_seq, Some(wi), vec![]).unwrap().ret;
    assert_eq!(got, Value::Object(Some(primary)));

    let observed: Rc<RefCell<Vec<(Vec<ObjRef>, SequenceBringupEvent)>>> = Rc::new(RefCell::new(Vec::new()));
    let obs_cb = Rc::clone(&observed);
    set_level_sequence_bringup(
        &mut world.vm,
        Rc::new(move |_vm, seqs, ev| {
            obs_cb.borrow_mut().push((seqs.to_vec(), ev));
            Ok(())
        }),
    )
    .unwrap();

    let bu = bring_up_for_play(&mut world, BringUpOptions { reset_time: true, mode: RouteMode::EveryActor }).unwrap();
    assert!(bu.failures.is_empty(), "{:?}", bu.failures);
    world
        .vm
        .call(f_notify, Some(wi), vec![Value::Bool(true), Value::Bool(false), Value::Bool(true)])
        .unwrap();

    let events = observed.borrow();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0], (vec![primary], SequenceBringupEvent::BeginPlay));
    assert_eq!(
        events[1],
        (
            vec![primary],
            SequenceBringupEvent::MatchStarted {
                activate_level_startup: true,
                activate_level_beginning: false,
                activate_level_loaded: true,
            }
        )
    );
}

#[test]
fn synthetic_seqvar_decoding_and_live_off_vs_reference_spectator_point() {
    let dir = std::env::temp_dir().join(format!("ow-host-phase2a-sv-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let eng = synthetic_engine_pkg();
    let map = synthetic_map_with_game_sequence();
    let files: [(&str, &[u8]); 2] = [("Engine.upk", &eng), ("ToySV_P.upk", &map)];

    // 1. Decode SeqVar_ObjectList, SeqVar_Named, SeqVar_Player cleanly without poisoning MatineeBindings::complete().
    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let mut world = World::new(vm, play_balance().unwrap(), &[]).unwrap();
    let report = load_map(&mut world, &PackageName::parse("ToySV_P").unwrap()).unwrap();
    let seq = report.game_sequences[0];
    let spec = world.actors().borrow().list()[1];

    let alloc = |vm: &mut Vm, class: &str, name: &str, outer: Option<ObjRef>| {
        let c = vm.find_class(class).unwrap();
        vm.space.alloc(c, name, outer, Origin::Runtime).unwrap()
    };
    let set = |vm: &mut Vm, o: ObjRef, prop: &str, v: Value| {
        let c = vm.space.heap.get(o).unwrap().class;
        let p = vm.space.prop(c, prop).unwrap();
        vm.space.write(o, PropAddr::scalar(p), v).unwrap();
    };

    let target_a = alloc(&mut world.vm, "Engine.Actor", "TargetA", None);
    let target_b = alloc(&mut world.vm, "Engine.Actor", "TargetB", None);
    let list_var = alloc(&mut world.vm, "Engine.SeqVar_ObjectList", "ListVar", Some(seq));
    set(
        &mut world.vm,
        list_var,
        "ObjList",
        Value::array(vec![Value::Object(Some(target_a))]),
    );
    let named_backing = alloc(&mut world.vm, "Engine.SeqVar_Object", "BackingVar", Some(seq));
    let backing_name = world.vm.space.names.intern("HeroActor");
    set(&mut world.vm, named_backing, "VarName", Value::Name(backing_name));
    set(&mut world.vm, named_backing, "ObjValue", Value::Object(Some(target_b)));
    set(
        &mut world.vm,
        seq,
        "SequenceObjects",
        Value::array(vec![Value::Object(Some(named_backing))]),
    );
    let named_var = alloc(&mut world.vm, "Engine.SeqVar_Named", "NamedVar", Some(seq));
    set(&mut world.vm, named_var, "FindVarName", Value::Name(backing_name));
    let player_var = alloc(&mut world.vm, "Engine.SeqVar_Player", "PlayerVar", Some(seq));

    let op = alloc(&mut world.vm, "Engine.SeqAct_Interp", "Interp_0", Some(seq));
    let link_ty = world.vm.space.classes.struct_by_path("Engine.Object.SeqVarLink").unwrap();
    let layout = world.vm.space.classes.struct_layout(link_ty).unwrap();
    let (entry, _) = layout.field(world.vm.space.names.find("LinkedVariables").unwrap()).unwrap();
    let Value::Struct(zero) = layout.zero().clone() else { panic!("link struct") };
    let mut fields = zero.fields.clone();
    fields[usize::try_from(entry).unwrap()] = Value::array(vec![
        Value::Object(Some(list_var)),
        Value::Object(Some(named_var)),
        Value::Object(Some(player_var)),
    ]);
    set(&mut world.vm, op, "VariableLinks", Value::array(vec![Value::structure(link_ty, fields)]));

    let mut bindings = MatineeBindings::default();
    read_op_variables(&mut world.vm, op, &mut bindings).unwrap();
    assert!(bindings.complete(), "SeqVar_ObjectList/Named/Player must not poison complete(): {bindings:?}");
    assert!(bindings.bound.contains(&target_a));
    assert!(bindings.bound.contains(&target_b));
    assert!(!bindings.bound.contains(&spec));
    assert_eq!(Driver::of(&bindings, spec), Driver::Unbound);

    // 2. Even if an unrelated unreadable var exists, live-play Off ticks past unbound WillowSpectatorPoint,
    //    while ParityMode::Reference remains strictly NotYet.
    let mut poisoned = bindings.clone();
    poisoned.unreadable = 1;
    poisoned.skipped_unreadable_vars.insert("Custom.UnreadVar".into(), 1);
    assert!(!poisoned.complete());
    let live_rt = Rc::new(RefCell::new(
        matinee::MatineeRuntime::default().with_live_play_diagnostics(true),
    ));
    install_physics_with_matinee(&mut world, poisoned.clone(), live_rt).unwrap();
    world.tick(1.0 / 60.0).expect("live-play Off ticks past unbound WillowSpectatorPoint");

    // Reference mode remains strictly NotYet.
    let defs_ref = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, ParityMode::Reference).unwrap();
    let vm_ref = Vm::new(ObjectSpace::new(), defs_ref, Rc::new(AttributeSystem::new_empty()), ParityMode::Reference);
    let mut world_ref = World::new(vm_ref, play_balance().unwrap(), &[]).unwrap();
    load_map(&mut world_ref, &PackageName::parse("ToySV_P").unwrap()).unwrap();
    let ref_rt = Rc::new(RefCell::new(
        matinee::MatineeRuntime::default().with_live_play_diagnostics(true),
    ));
    install_physics_with_matinee(&mut world_ref, poisoned, ref_rt).unwrap();
    let err = world_ref.tick(1.0 / 60.0).unwrap_err();
    assert!(err.to_string().contains("WillowSpectatorPoint") || err.to_string().contains("Reference"), "{err}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn synthetic_live_play_matinee_and_remote_role_diagnostics() {
    let dir = std::env::temp_dir().join(format!("ow-host-phase2a-diag-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let eng = synthetic_engine_pkg();
    let map = synthetic_map_with_game_sequence();
    let files: [(&str, &[u8]); 2] = [("Engine.upk", &eng), ("ToyDiag_P.upk", &map)];

    // 1. LivePlayTickPolicy unblocks standalone RemoteRole == 2 with structured diagnostics in Off,
    //    while Reference mode refuses enable_live_play_tick_policy.
    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let mut world = World::new(vm, play_balance().unwrap(), &[]).unwrap();
    let report = load_map(&mut world, &PackageName::parse("ToyDiag_P").unwrap()).unwrap();
    let spec = world.actors().borrow().list()[1];
    let spec_cls = world.vm.space.heap.get(spec).unwrap().class;
    let p_rr = world.vm.space.prop(spec_cls, "RemoteRole").unwrap();
    world.vm.space.write(spec, PropAddr::scalar(p_rr), Value::Byte(2)).unwrap();

    let live_rt = Rc::new(RefCell::new(
        matinee::MatineeRuntime::default().with_live_play_diagnostics(true),
    ));
    install_physics_with_matinee(&mut world, MatineeBindings::default(), live_rt).unwrap();

    // Without LivePlayTickPolicy, RemoteRole == 2 still halts strictly (preserving existing unit tests).
    let err = world.tick(1.0 / 60.0).unwrap_err();
    assert!(err.to_string().contains("RemoteRole"), "{err}");

    // With LivePlayTickPolicy enabled in standalone Off, tick completes and records exact diagnostic count.
    ow_world::world::enable_live_play_tick_policy(&mut world.vm).unwrap();
    world.tick(1.0 / 60.0).expect("standalone Off with LivePlayTickPolicy ticks past RemoteRole == 2");
    let diag = ow_world::world::live_play_tick_diagnostics(&world.vm);
    assert_eq!(
        diag.get("Engine.WillowSpectatorPoint:RemoteRole==2(standalone-authoritative)"),
        Some(&1),
        "{diag:?}"
    );

    // 2. SeqVar_External and SeqVar_ObjectVolume decode cleanly in read_op_variables.
    let seq = report.game_sequences[0];
    let alloc = |vm: &mut Vm, class: &str, name: &str, outer: Option<ObjRef>| {
        let c = vm.find_class(class).unwrap();
        vm.space.alloc(c, name, outer, Origin::Runtime).unwrap()
    };
    let set = |vm: &mut Vm, o: ObjRef, prop: &str, v: Value| {
        let c = vm.space.heap.get(o).unwrap().class;
        let p = vm.space.prop(c, prop).unwrap();
        vm.space.write(o, PropAddr::scalar(p), v).unwrap();
    };
    let target_vol = alloc(&mut world.vm, "Engine.Actor", "VolTarget", None);
    let target_ext = alloc(&mut world.vm, "Engine.Actor", "ExtTarget", None);
    let vol_var = alloc(&mut world.vm, "Engine.SeqVar_ObjectVolume", "VolVar", Some(seq));
    set(
        &mut world.vm,
        vol_var,
        "ObjList",
        Value::array(vec![Value::Object(Some(target_vol))]),
    );
    let ext_backing = alloc(&mut world.vm, "Engine.SeqVar_Object", "ExtBacking", None);
    set(&mut world.vm, ext_backing, "ObjValue", Value::Object(Some(target_ext)));
    let link_ty = world.vm.space.classes.struct_by_path("Engine.Object.SeqVarLink").unwrap();
    let make_link = |vm: &Vm, desc: &str, vars: Vec<ObjRef>| {
        let layout = vm.space.classes.struct_layout(link_ty).unwrap();
        let Value::Struct(zero) = layout.zero().clone() else { panic!("link struct") };
        let mut fields = zero.fields.clone();
        let (d_idx, _) = layout.field(vm.space.names.find("LinkDesc").unwrap()).unwrap();
        let (v_idx, _) = layout.field(vm.space.names.find("LinkedVariables").unwrap()).unwrap();
        fields[usize::try_from(d_idx).unwrap()] = Value::Str(desc.into());
        fields[usize::try_from(v_idx).unwrap()] =
            Value::array(vars.into_iter().map(|r| Value::Object(Some(r))).collect());
        Value::structure(link_ty, fields)
    };
    let seq_link = make_link(&world.vm, "PortalActor", vec![ext_backing]);
    set(&mut world.vm, seq, "VariableLinks", Value::array(vec![seq_link]));
    let ext_var = alloc(&mut world.vm, "Engine.SeqVar_External", "ExtVar", Some(seq));
    set(&mut world.vm, ext_var, "VariableLabel", Value::Str("PortalActor".into()));
    let op = alloc(&mut world.vm, "Engine.SeqAct_Interp", "Interp_Ext", Some(seq));
    let op_link = make_link(&world.vm, "Group", vec![vol_var, ext_var]);
    set(&mut world.vm, op, "VariableLinks", Value::array(vec![op_link]));

    let mut bindings = MatineeBindings::default();
    read_op_variables(&mut world.vm, op, &mut bindings).unwrap();
    assert!(bindings.complete(), "{bindings:?}");
    assert!(bindings.bound.contains(&target_vol));
    assert!(bindings.bound.contains(&target_ext));

    // 3. MatineeRuntime live-play diagnostics skips bIsSkipped / bInterpForPathBuilding cleanly without halting.
    let mut rt = matinee::MatineeRuntime::default().with_live_play_diagnostics(true);
    rt.register_op(op, matinee::Start::AtLoad(vec!["Engine.SeqEvent_LevelLoaded".into()]), 0);
    set(&mut world.vm, op, "bIsSkipped", Value::Bool(true));
    rt.activate(&mut world.vm, op, matinee::Input::Play).expect("bIsSkipped skipped cleanly in live-play Off");
    assert_eq!(rt.skipped_diagnostics().get("SeqAct_Interp.bIsSkipped"), Some(&1));

    set(&mut world.vm, op, "bIsSkipped", Value::Bool(false));
    set(&mut world.vm, op, "bInterpForPathBuilding", Value::Bool(true));
    rt.activate(&mut world.vm, op, matinee::Input::Play)
        .expect("bInterpForPathBuilding skipped cleanly in live-play Off");
    assert_eq!(rt.skipped_diagnostics().get("SeqAct_Interp.bInterpForPathBuilding"), Some(&1));

    // Reference mode refuses enable_live_play_tick_policy.
    let defs_ref = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, ParityMode::Reference).unwrap();
    let mut vm_ref = Vm::new(ObjectSpace::new(), defs_ref, Rc::new(AttributeSystem::new_empty()), ParityMode::Reference);
    assert!(ow_world::world::enable_live_play_tick_policy(&mut vm_ref).is_err());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
#[ignore = "reads real installed BL2 maps (Glacial_P, SouthernShelf_P, Sanctuary_P)"]
fn real_maps_tick_60_frames_and_discover_game_sequences() {
    let cooked = discover_cooked_dir().expect(
        "BL2 install not found; set OW_BL2_ROOT / OW_GAME_DIR or install under Steam default path",
    );

    let mut failures = Vec::new();
    for map in ["Glacial_P", "SouthernShelf_P", "Sanctuary_P"] {
        let cooked_for_map = cooked.clone();
        let map_name = map.to_string();
        let spawned = WorldLink::spawn(Box::new(move || {
            build_installed(cooked_for_map, map_name, ParityMode::Off)
        }));
        let (mut link, summary) = match spawned {
            Ok(pair) => pair,
            Err(e) => {
                println!("=== {map} LOAD FAILED: {e} ===");
                failures.push(format!("{map}: build_installed failed: {e}"));
                continue;
            }
        };

        println!("=== {map} LOAD ===");
        println!(
            "{map}: actors={}, levels={}, pawns={}, game_sequences={}, load_time={}ms",
            summary.actors,
            summary.levels.len(),
            summary.pawns.len(),
            summary.game_sequences,
            summary.load_time.as_millis(),
        );
        if summary.game_sequences < 1 {
            failures.push(format!("{map}: expected PersistentLevel.GameSequences[] >= 1, got 0"));
        }

        let dt = 1.0 / 60.0;
        let mut last = WorldFrame::default();
        for _ in 0..60 {
            last = link.tick(dt);
            if last.halted.is_some() {
                break;
            }
        }

        println!(
            "=== {map} 60-TICK REPORT ===\n\
             ticks={}/60 time_seconds={:?} delta_seconds={:?} pawns={} halted={:?}\n{}",
            last.ticks,
            last.time_seconds,
            last.delta_seconds,
            last.pawns.len(),
            last.halted,
            last.diagnostics.summary_text(),
        );

        if last.halted.is_some() || last.ticks != 60 {
            failures.push(format!(
                "{map}: ticks={}/60 halted={:?}",
                last.ticks, last.halted
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "real-map 60-tick verification failures:\n{}",
        failures.join("\n")
    );
}
