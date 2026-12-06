//! NATIVE_DIALOG_TEMPLATE_AND_LOOT_GAMESTAGE.md (#833) section 2.2 tests for
//! `GetGameStageForSpawnedInventory` and `SetGameStageForSpawnedInventory` across `WillowPawn`,
//! `WillowPlayerPawn`, and `WillowAIPawn` on invented classes (AGENTS.md rule 9).
//! AI-assisted (Antigravity / Gemini 4 Neon).

use std::rc::Rc;

use ow_attr::AttributeSystem;
use ow_core::{Missing, ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{FuncId, ObjRef, PropAddr};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_vm::api::{FunctionDecl, Vm};
use ow_vm::error::VmError;
use ow_world::actors::Actors;

use super::*;

struct Fx {
    vm: Vm,
    get_fn: FuncId,
    set_fn: FuncId,
}

fn decl(vm: &mut Vm, name: &str, kind: PropKind) -> PropertyDecl {
    PropertyDecl::new(vm.space.names.intern(name), kind)
}

fn fx_in(mode: ParityMode) -> Fx {
    let mut vm = Vm::new(ObjectSpace::new(), DefStore::new_empty(), Rc::new(AttributeSystem::new_empty()), mode);
    let object = vm.space.classes.define("Core.Object", None, vec![]).unwrap();
    let o = PropKind::Object { class: object };
    let actor = vm.space.classes.define("Engine.Actor", Some(object), vec![]).unwrap();

    // WorldInfo & GRI & Controllers & PRI & Vehicle.
    let wi_props = vec![decl(&mut vm, "GRI", o.clone())];
    vm.space.classes.define("Engine.WorldInfo", Some(actor), wi_props).unwrap();
    let gri_props = vec![
        decl(&mut vm, "CurrentPlaythrough", PropKind::Int),
        decl(&mut vm, "OverpowerLevelModifier", PropKind::Int),
    ];
    vm.space.classes.define(WILLOW_GRI, Some(actor), gri_props).unwrap();
    let pri_base = vm.space.classes.define("Engine.PlayerReplicationInfo", Some(actor), vec![]).unwrap();
    let wpri_props = vec![decl(&mut vm, "ExpLevel", PropKind::Int)];
    vm.space.classes.define(WILLOW_PRI, Some(pri_base), wpri_props).unwrap();
    let ctrl = vm.space.classes.define("Engine.Controller", Some(actor), vec![]).unwrap();
    vm.space.classes.define(WILLOW_PLAYER_CONTROLLER, Some(ctrl), vec![]).unwrap();

    // Pawns.
    let pawn_props = vec![
        decl(&mut vm, "Controller", o.clone()),
        decl(&mut vm, "PlayerReplicationInfo", o.clone()),
        decl(&mut vm, "DrivenVehicle", o.clone()),
    ];
    let pawn = vm.space.classes.define("Engine.Pawn", Some(actor), pawn_props).unwrap();
    let wp_props = vec![decl(&mut vm, "GameStage", PropKind::Int)];
    let willow_pawn = vm.space.classes.define(WILLOW_PAWN, Some(pawn), wp_props).unwrap();
    vm.space.classes.define(WILLOW_PLAYER_PAWN, Some(willow_pawn), vec![]).unwrap();
    let ai_props = vec![decl(&mut vm, "GameStageForSpawnedInventory", PropKind::Int)];
    vm.space.classes.define(WILLOW_AI_PAWN, Some(willow_pawn), ai_props).unwrap();

    // Malformed variants.
    let bad_ai = vec![decl(&mut vm, "GameStageForSpawnedInventory", PropKind::Int).with_array_dim(2)];
    vm.space.classes.define("Test.ArrayStageAI", Some(willow_pawn), bad_ai).unwrap();
    let bad_ai_sub = vec![decl(&mut vm, "GameStageForSpawnedInventory", PropKind::Float)];
    let ai_cls = vm.space.classes.by_path(WILLOW_AI_PAWN).unwrap();
    vm.space.classes.define("Test.FloatStageAI", Some(ai_cls), bad_ai_sub).unwrap();
    let bad_wp = vec![decl(&mut vm, "GameStage", PropKind::Int).with_array_dim(2)];
    vm.space.classes.define("Test.ArrayStagePawn", Some(willow_pawn), bad_wp).unwrap();

    let get_decl = FunctionDecl::native(
        ObjectPath::parse(GET_KEYS[0]).unwrap(),
        "WillowPawn.GetGameStageForSpawnedInventory()",
    )
    .with_owner(willow_pawn)
    .with_result(decl(&mut vm, "ReturnValue", PropKind::Int));
    let get_fn = vm.declare_function(get_decl).unwrap();
    vm.declare_method(willow_pawn, "GetGameStageForSpawnedInventory", None, get_fn).unwrap();

    let set_decl = FunctionDecl::native(
        ObjectPath::parse(SET_KEYS[0]).unwrap(),
        "WillowPawn.SetGameStageForSpawnedInventory(int)",
    )
    .with_owner(willow_pawn)
    .with_params(vec![decl(&mut vm, "NewGameStage", PropKind::Int)]);
    let set_fn = vm.declare_function(set_decl).unwrap();
    vm.declare_method(willow_pawn, "SetGameStageForSpawnedInventory", None, set_fn).unwrap();

    Fx { vm, get_fn, set_fn }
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
    fn get(&self, o: ObjRef, name: &str) -> Value {
        let class = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(class, name).unwrap();
        self.vm.space.read(o, PropAddr::scalar(p)).unwrap().clone()
    }
    fn marks(&self) -> (u64, u64, u64, u64) {
        let vm = &self.vm;
        (vm.space.heap.committed_writes(), vm.rng.draws(), vm.defs.load_transitions(), vm.class_code_loads())
    }
}

fn script<T: std::fmt::Debug>(r: Result<T, VmError>) {
    assert!(matches!(r, Err(VmError::Script { .. })), "expected VmError::Script, got {r:?}");
}

fn layer_absent_defs<T: std::fmt::Debug>(r: Result<T, VmError>) -> String {
    match r {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::LayerAbsent("ow-defs"), "{n}");
            n.what.to_string()
        }
        other => panic!("expected LayerAbsent(\"ow-defs\"), got {other:?}"),
    }
}

#[test]
fn ai_pawn_clamps_below_two_to_one_and_reads_back() {
    let mut x = fx();
    let ai = x.make(WILLOW_AI_PAWN);
    for (input, want) in [(-5, 1), (0, 1), (1, 1), (2, 2), (15, 15)] {
        x.vm.call(x.set_fn, Some(ai), vec![Value::Int(input)]).unwrap();
        assert_eq!(x.get(ai, "GameStageForSpawnedInventory"), Value::Int(want));
        assert_eq!(x.vm.call(x.get_fn, Some(ai), vec![]).unwrap().ret, Value::Int(want));
    }
}

#[test]
fn base_and_player_pawn_setter_is_no_op_and_getter_handles_playthrough_and_uvhm() {
    let mut x = fx();
    let wp = x.make(WILLOW_PAWN);
    let pp = x.make(WILLOW_PLAYER_PAWN);
    x.set(wp, "GameStage", Value::Int(8));
    x.set(pp, "GameStage", Value::Int(12));

    // SetGameStageForSpawnedInventory on WillowPawn and WillowPlayerPawn writes nothing.
    let before = x.marks();
    x.vm.call(x.set_fn, Some(wp), vec![Value::Int(42)]).unwrap();
    x.vm.call(x.set_fn, Some(pp), vec![Value::Int(42)]).unwrap();
    assert_eq!(x.marks(), before);
    assert_eq!(x.vm.call(x.get_fn, Some(wp), vec![]).unwrap().ret, Value::Int(8));
    // No WorldInfo -> player pawn returns GameStage.
    assert_eq!(x.vm.call(x.get_fn, Some(pp), vec![]).unwrap().ret, Value::Int(12));

    // Install Actors with WorldInfo + WillowGameReplicationInfo.
    let actor_cls = x.vm.space.classes.by_path("Engine.Actor").unwrap();
    let actors = x.vm.add_service(Actors::new(actor_cls)).unwrap();
    let wi = x.make("Engine.WorldInfo");
    let gri = x.make(WILLOW_GRI);
    let wpc = x.make(WILLOW_PLAYER_CONTROLLER);
    let non_player = x.make("Engine.Controller");
    actors.borrow_mut().place_world_info(wi).unwrap();
    x.set(wi, "GRI", Value::Object(Some(gri)));
    x.set(pp, "Controller", Value::Object(Some(wpc)));

    // Playthrough 0, 1, and i32::MAX (signed overflow of +1 -> i32::MIN <= 2) return GameStage.
    for pt in [0, 1, i32::MAX] {
        x.set(gri, "CurrentPlaythrough", Value::Int(pt));
        let before = x.marks();
        assert_eq!(x.vm.call(x.get_fn, Some(pp), vec![]).unwrap().ret, Value::Int(12), "pt={pt}");
        assert_eq!(x.marks(), before);
    }

    // Playthrough 2 (UVHM) with resident WillowPlayerController:
    // - Missing PRI -> GetExpLevel() == 0 != 80 -> falls back to GameStage (12).
    x.set(gri, "CurrentPlaythrough", Value::Int(2));
    let before = x.marks();
    assert_eq!(x.vm.call(x.get_fn, Some(pp), vec![]).unwrap().ret, Value::Int(12));
    assert_eq!(x.marks(), before);

    // - Non-Willow PRI -> GetExpLevel() == 0 != 80 -> falls back to GameStage (12).
    let plain_pri = x.make("Engine.PlayerReplicationInfo");
    x.set(pp, "PlayerReplicationInfo", Value::Object(Some(plain_pri)));
    assert_eq!(x.vm.call(x.get_fn, Some(pp), vec![]).unwrap().ret, Value::Int(12));

    // - WillowPlayerReplicationInfo at level 79 -> falls back to GameStage (12).
    let wpri = x.make(WILLOW_PRI);
    x.set(wpri, "ExpLevel", Value::Int(79));
    x.set(pp, "PlayerReplicationInfo", Value::Object(Some(wpri)));
    assert_eq!(x.vm.call(x.get_fn, Some(pp), vec![]).unwrap().ret, Value::Int(12));

    // - WillowPlayerReplicationInfo at level 80 -> returns 80 + GRI.OverpowerLevelModifier (unclamped).
    x.set(wpri, "ExpLevel", Value::Int(80));
    for (op, want) in [(0, 80), (8, 88), (10, 90), (-2, 78)] {
        x.set(gri, "OverpowerLevelModifier", Value::Int(op));
        let before = x.marks();
        assert_eq!(x.vm.call(x.get_fn, Some(pp), vec![]).unwrap().ret, Value::Int(want), "op={op}");
        assert_eq!(x.marks(), before);
    }

    // - DrivenVehicle.PlayerReplicationInfo fallback when pawn.PlayerReplicationInfo is None.
    let vehicle = x.make("Engine.Pawn");
    x.set(pp, "PlayerReplicationInfo", Value::Object(None));
    x.set(pp, "DrivenVehicle", Value::Object(Some(vehicle)));
    x.set(vehicle, "PlayerReplicationInfo", Value::Object(Some(wpri)));
    x.set(gri, "OverpowerLevelModifier", Value::Int(6));
    assert_eq!(x.vm.call(x.get_fn, Some(pp), vec![]).unwrap().ret, Value::Int(86));

    // Playthrough 2 with non-player controller -> falls back to GameStage.
    x.set(pp, "Controller", Value::Object(Some(non_player)));
    assert_eq!(x.vm.call(x.get_fn, Some(pp), vec![]).unwrap().ret, Value::Int(12));
}

#[test]
fn unloaded_objects_and_malformed_declarations_refuse_without_writing() {
    let mut x = fx();
    let cold_ai = x.lazy(WILLOW_AI_PAWN);
    let before = x.marks();
    layer_absent_defs(x.vm.call(x.get_fn, Some(cold_ai), vec![]));
    layer_absent_defs(x.vm.call(x.set_fn, Some(cold_ai), vec![Value::Int(5)]));
    assert_eq!(x.marks(), before);

    // Non-WillowPawn receiver, mistyped fields, fixed arrays, bad arg 0 -> VmError::Script.
    let actor = x.make("Engine.Actor");
    script(x.vm.call(x.get_fn, Some(actor), vec![]));
    script(x.vm.call(x.set_fn, Some(actor), vec![Value::Int(5)]));

    let float_ai = x.make("Test.FloatStageAI");
    let before = x.marks();
    script(x.vm.call(x.get_fn, Some(float_ai), vec![]));
    script(x.vm.call(x.set_fn, Some(float_ai), vec![Value::Int(5)]));
    assert_eq!(x.marks(), before);

    let arr_wp = x.make("Test.ArrayStagePawn");
    script(x.vm.call(x.get_fn, Some(arr_wp), vec![]));

    let ai = x.make(WILLOW_AI_PAWN);
    script(x.vm.call(x.set_fn, Some(ai), vec![Value::Float(5.0)]));
}

#[test]
fn reference_binds_nothing() {
    let mut x = fx_in(ParityMode::Reference);
    register(&mut x.vm).unwrap();
    assert!(!x.vm.is_bound(x.get_fn));
    assert!(!x.vm.is_bound(x.set_fn));
}

#[test]
fn skipped_properties_and_ancestry_before_residency_are_hardened() {
    use std::sync::atomic::{AtomicU32, Ordering};
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::{Export, ints};
    use ow_package::testkit::script::ScriptToy;

    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "ow-combat-loot-gamestage-skip-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);

    let mut t = ScriptToy::with_imports(&["Class", "IntProperty"]);
    let object = t.class("Object", 0);
    let pawn = t.class("WillowPawn", object);
    t.prop("Int", pawn, "GameStage", 0, 0);
    let ai_pawn = t.class("WillowAIPawn", pawn);
    t.prop("Int", ai_pawn, "GameStageForSpawnedInventory", 0, 0);
    let none = t.none;
    let mut bad_p = ints(&[0]);
    bad_p.extend(t.p.tag("GameStageForSpawnedInventory", "DelegateProperty", &[0; 12]));
    bad_p.extend_from_slice(&none);
    let direct_exp = t.p.add_export(ai_pawn, "SkippedAI_0", bad_p);
    let mut child_p = ints(&[0]);
    child_p.extend_from_slice(&none);
    t.p.add_export_with(Export {
        archetype: direct_exp,
        ..Export::new(ai_pawn, "SkippedAIChild_0", child_p)
    });
    let bytes = t.p.build();

    let defs = DefStore::from_synthetic(&dir, &[("WillowGame.upk", &bytes)], IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let direct = vm.defs.find(&mut vm.space, &ObjectPath::parse("WillowGame.SkippedAI_0").unwrap()).unwrap().unwrap();
    vm.defs.ensure_loaded(&mut vm.space, direct).unwrap();
    let cooked_child = vm.defs.find(&mut vm.space, &ObjectPath::parse("WillowGame.SkippedAIChild_0").unwrap()).unwrap().unwrap();
    vm.defs.ensure_loaded(&mut vm.space, cooked_child).unwrap();
    let ai_cls = vm.space.heap.get(direct).unwrap().class;
    let runtime_child = vm.space.alloc(ai_cls, "RuntimeAIChild", None, Origin::Runtime).unwrap();
    vm.space.heap.get_mut(runtime_child).unwrap().archetype = Some(direct);

    for (label, obj) in [
        ("direct", direct),
        ("cooked archetype", cooked_child),
        ("runtime archetype", runtime_child),
    ] {
        let before = (vm.space.heap.committed_writes(), vm.rng.draws(), vm.defs.load_transitions(), vm.class_code_loads());
        let err = get_game_stage_for_spawned_inventory(&vm, obj).unwrap_err();
        assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{label}: got {err:?}");
        assert_eq!(
            (vm.space.heap.committed_writes(), vm.rng.draws(), vm.defs.load_transitions(), vm.class_code_loads()),
            before,
            "{label}: write-free"
        );
    }

    // Ancestry before residency + undefined class-stub refusal on non-Willow objects.
    let mut x = fx();
    let actor_cls = x.vm.space.classes.by_path("Engine.Actor").unwrap();
    let actors = x.vm.add_service(Actors::new(actor_cls)).unwrap();
    let wi = x.make("Engine.WorldInfo");
    let non_willow_gri = x.lazy("Engine.Actor");
    let non_player_ctrl = x.lazy("Engine.Controller");
    let non_willow_pri = x.lazy("Engine.PlayerReplicationInfo");
    let pp = x.make(WILLOW_PLAYER_PAWN);
    x.set(pp, "GameStage", Value::Int(19));
    actors.borrow_mut().place_world_info(wi).unwrap();
    x.set(wi, "GRI", Value::Object(Some(non_willow_gri)));
    assert_eq!(get_game_stage_for_spawned_inventory(&x.vm, pp).unwrap(), 19, "unloaded non-Willow GRI falls back cleanly");

    let gri = x.make(WILLOW_GRI);
    x.set(wi, "GRI", Value::Object(Some(gri)));
    x.set(gri, "CurrentPlaythrough", Value::Int(2));
    x.set(pp, "Controller", Value::Object(Some(non_player_ctrl)));
    assert_eq!(get_game_stage_for_spawned_inventory(&x.vm, pp).unwrap(), 19, "unloaded non-player controller falls back cleanly");

    let wpc = x.make(WILLOW_PLAYER_CONTROLLER);
    x.set(pp, "Controller", Value::Object(Some(wpc)));
    x.set(pp, "PlayerReplicationInfo", Value::Object(Some(non_willow_pri)));
    assert_eq!(get_game_stage_for_spawned_inventory(&x.vm, pp).unwrap(), 19, "unloaded non-Willow PRI returns exp 0 cleanly");

    let stub_cls = x.vm.space.classes.declare("Test.UndefinedPawnStub").unwrap();
    let stub_obj = x.make("Engine.Actor");
    x.vm.space.heap.get_mut(stub_obj).unwrap().class = stub_cls;
    layer_absent_defs(get_game_stage_for_spawned_inventory(&x.vm, stub_obj));

    let _ = std::fs::remove_dir_all(&dir);
}
