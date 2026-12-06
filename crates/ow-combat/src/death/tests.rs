//! Tests of the death natives and the world a kill needs, on the invented packages of `crate::run::fixture`
//! (AGENTS.md rule 9).

use ow_core::ParityMode;
use ow_object::value::Value;

use super::*;
use crate::run::tests::{def, fresh, make};

fn native(
    vm: &mut Vm,
    path: &str,
    this: Option<ObjRef>,
    args: Vec<Value>,
) -> Result<Value, VmError> {
    let f = vm.find_function(path)?;
    Ok(vm.call(f, this, args)?.ret)
}

#[test]
fn deaths_give_the_world_a_game_and_a_tracker_once() {
    let (mut run, _dir) = fresh(ParityMode::Off);
    let vm = &mut run.world().vm;
    let world = with_state(vm, |s| s.world).unwrap().unwrap();
    let game = object(vm, world, "Game").unwrap().unwrap();
    assert!(crate::hit::access::is_a(vm, game, "WillowGame.WillowGameInfo").unwrap());
    assert_eq!(get(vm, game, "Role").unwrap(), Some(Value::Byte(3)));
    let gri = object(vm, world, "GRI").unwrap().unwrap();
    assert!(object(vm, gri, "MissionTracker").unwrap().is_some());
    assert!(with_state(vm, |s| s.deaths).unwrap());
    enable_deaths(vm).unwrap();
    assert_eq!(
        object(vm, world, "Game").unwrap(),
        Some(game),
        "a second call changes nothing"
    );
}

#[test]
fn a_pawn_prepared_for_death_gets_a_consumer_handle_from_100_and_walking_physics() {
    let (mut run, _dir) = fresh(ParityMode::Off);
    run.apply("spawn:ToyPawns/Pawn_Toy:4");
    run.apply("spawn:ToyPawns/Pawn_Doomed:4");
    let (one, two) = (run.enemy(0).unwrap().pawn, run.enemy(1).unwrap().pawn);
    let vm = &mut run.world().vm;
    for (pawn, pid) in [(one, 100), (two, 101)] {
        let handle = get(vm, pawn, "ConsumerHandle").unwrap().unwrap();
        assert_eq!(field(vm, &handle, "PID"), Some(Value::Int(pid)));
        assert_eq!(
            get(vm, pawn, "Physics").unwrap(),
            Some(Value::Byte(1)),
            "PHYS_Walking"
        );
    }
    let consumers = with_state(vm, |s| s.consumers.clone()).unwrap();
    assert_eq!(consumers.get(&101), Some(&two));
    let handle = native(
        vm,
        "WillowGame.WillowPawn.GetBehaviorConsumerHandle",
        Some(two),
        Vec::new(),
    );
    // The fixture does not declare GetBehaviorConsumerHandle: the call is refused, nothing is guessed.
    assert!(handle.is_err());
}

#[test]
fn a_pawn_with_a_body_class_gets_its_death_definition() {
    let (mut run, _dir) = fresh(ParityMode::Off);
    let vm = &mut run.world().vm;
    let pawn = make(vm, "WillowGame.WillowArmoredPawn");
    let body = def(vm, "BodyClass_Toy");
    set(vm, pawn, "BodyClass", Value::Object(Some(body))).unwrap();
    prepare_for_death(vm, pawn).unwrap();
    // BodyClass_Toy names no DeathDef: MyDeathDef stays None.
    assert_eq!(object(vm, pawn, "MyDeathDef").unwrap(), None);
}

#[test]
fn the_expression_trees_combine_by_their_operator() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let (mut run, _dir) = fresh(mode);
        let vm = &mut run.world().vm;
        let walking = make(vm, "WillowGame.WillowAIPawn");
        set(vm, walking, "Physics", Value::Byte(1)).unwrap();
        let standing = make(vm, "WillowGame.WillowAIPawn");
        let and = def(vm, "Tree_And");
        let or = def(vm, "Tree_Or");
        let xor = def(vm, "Tree_Xor");
        if mode == ParityMode::Off {
            // Off CompoundExpressionEvaluator.Evaluate is strictly load-free: preload leaf evaluators and their code.
            for leaf in ["Phys_Walking", "Phys_NotNone", "Phys_None"] {
                let _ = def(vm, leaf);
            }
            let _ = vm.find_function("GearboxFramework.PhysicsStateExpressionEvaluator.Evaluate").unwrap();
        }
        let eval = |vm: &mut Vm, tree, pawn| {
            native(
                vm,
                "Engine.ExpressionTree.Evaluate",
                Some(tree),
                vec![Value::Object(Some(pawn))],
            )
        };
        assert_eq!(
            eval(vm, and, walking).unwrap(),
            Value::Bool(true),
            "walking AND not none"
        );
        assert_eq!(eval(vm, and, standing).unwrap(), Value::Bool(false));
        assert_eq!(
            eval(vm, or, standing).unwrap(),
            Value::Bool(true),
            "none OR walking"
        );
        assert_eq!(eval(vm, or, walking).unwrap(), Value::Bool(true));
        match mode {
            ParityMode::Off => assert!(matches!(eval(vm, xor, walking), Err(VmError::NotYet(_)))),
            ParityMode::Reference => {
                assert_eq!(eval(vm, xor, walking).unwrap(), Value::Bool(false));
                assert!(vm.log.iter().any(|l| l == "UNIMPLEMENTED CompoundExpressionEvaluator.Evaluate: operator ceop_xor (not implemented)"));
            }
        }
        let empty = make(vm, "Engine.ExpressionTree");
        assert_eq!(
            eval(vm, empty, walking).unwrap(),
            Value::Bool(true),
            "a tree with no root holds"
        );
    }
}

/// Regression: if `Expression1` rewires `Expression2` back to the enclosing `CompoundExpressionEvaluator` (or an
/// enclosing `ExpressionTree`), all-native evaluation refuses with a typed cycle error instead of overflowing the
/// stack, and restores its active-evaluator guard cleanly on unwind.
#[test]
fn compound_expression_cycle_rewired_by_first_child_is_refused_without_overflow() {
    use ow_core::ObjectPath;
    use ow_object::heap::Origin;
    use ow_vm::api::FunctionDecl;

    let (mut run, _dir) = fresh(ParityMode::Off);
    let vm = &mut run.world().vm;
    let pawn = make(vm, "WillowGame.WillowAIPawn");

    // 1. Direct self-cycle: `cmp.Expression1` rewires `cmp.Expression2 = cmp`.
    let cmp = make(vm, "GearboxFramework.CompoundExpressionEvaluator");
    let eval_base = vm
        .space
        .classes
        .get_layout(vm.space.heap.get(cmp).unwrap().class)
        .unwrap()
        .super_class();
    set(vm, cmp, "Operator", Value::Byte(0)).unwrap(); // CEOP_And
    let rew_cls = vm
        .space
        .classes
        .define("Toy.RewireSelfEvaluator", eval_base, vec![])
        .unwrap();
    let cmp_eval_fn = vm
        .find_function("GearboxFramework.CompoundExpressionEvaluator.Evaluate")
        .unwrap();
    let eval_params = vm.function(cmp_eval_fn).unwrap().params.clone();
    let mut rew_decl = FunctionDecl::native(
        ObjectPath::parse("Toy.RewireSelfEvaluator.Evaluate").unwrap(),
        "Toy.RewireSelfEvaluator.Evaluate(object)",
    );
    rew_decl.params = eval_params.clone();
    let rew_fn = vm.declare_function(rew_decl).unwrap();
    vm.declare_method(rew_cls, "Evaluate", None, rew_fn).unwrap();
    vm.register_native_for(
        rew_fn,
        Rc::new(move |c| {
            set(c.vm, cmp, "Expression2", Value::Object(Some(cmp)))?;
            Ok(Value::Bool(true))
        }),
    )
    .unwrap();
    let rewirer = vm.space.alloc(rew_cls, "RewireSelf", None, Origin::Runtime).unwrap();
    set(vm, cmp, "Expression1", Value::Object(Some(rewirer))).unwrap();

    let err = native(
        vm,
        "GearboxFramework.CompoundExpressionEvaluator.Evaluate",
        Some(cmp),
        vec![Value::Object(Some(pawn))],
    )
    .unwrap_err();
    assert!(
        matches!(&err, VmError::Script { message, .. } if message.contains("expression cycle")),
        "expected cycle error on direct self-rewire, got {err:?}"
    );

    // 2. Cross-node cycle: `tree.RootChild = cmp2`, `cmp2.Expression1` rewires `cmp2.Expression2 = tree`.
    let tree = make(vm, "Engine.ExpressionTree");
    let cmp2 = make(vm, "GearboxFramework.CompoundExpressionEvaluator");
    set(vm, cmp2, "Operator", Value::Byte(0)).unwrap();
    set(vm, tree, "RootChild", Value::Object(Some(cmp2))).unwrap();
    let rew2_cls = vm
        .space
        .classes
        .define("Toy.RewireTreeEvaluator", eval_base, vec![])
        .unwrap();
    let mut rew2_decl = FunctionDecl::native(
        ObjectPath::parse("Toy.RewireTreeEvaluator.Evaluate").unwrap(),
        "Toy.RewireTreeEvaluator.Evaluate(object)",
    );
    rew2_decl.params = eval_params;
    let rew2_fn = vm.declare_function(rew2_decl).unwrap();
    vm.declare_method(rew2_cls, "Evaluate", None, rew2_fn).unwrap();
    vm.register_native_for(
        rew2_fn,
        Rc::new(move |c| {
            set(c.vm, cmp2, "Expression2", Value::Object(Some(tree)))?;
            Ok(Value::Bool(true))
        }),
    )
    .unwrap();
    let rewirer2 = vm.space.alloc(rew2_cls, "RewireTree", None, Origin::Runtime).unwrap();
    set(vm, cmp2, "Expression1", Value::Object(Some(rewirer2))).unwrap();

    let err = native(
        vm,
        "Engine.ExpressionTree.Evaluate",
        Some(tree),
        vec![Value::Object(Some(pawn))],
    )
    .unwrap_err();
    assert!(
        matches!(&err, VmError::Script { message, .. } if message.contains("expression cycle")),
        "expected cycle error on enclosing-tree rewire, got {err:?}"
    );

    // Active-evaluator guard was cleanly unwound: an empty tree still evaluates cleanly afterwards.
    let empty = make(vm, "Engine.ExpressionTree");
    assert_eq!(
        native(
            vm,
            "Engine.ExpressionTree.Evaluate",
            Some(empty),
            vec![Value::Object(Some(pawn))],
        )
        .unwrap(),
        Value::Bool(true)
    );
}

#[test]
fn an_output_link_is_appended_to_the_running_behaviors_list() {
    let (mut run, _dir) = fresh(ParityMode::Off);
    let vm = &mut run.world().vm;
    let f = vm
        .find_function("GearboxFramework.BehaviorKernel.ActivateBehaviorOutputLink")
        .unwrap();
    // No running behavior: nothing kept (the next run starts empty).
    vm.call(f, None, vec![Value::Object(None), Value::Int(4)])
        .unwrap();
    // The links go to the behavior kernel pack's shared collector, which this crate's pack registers.
    let ((), ids) = ow_behavior::kernel::natives::collect(vm, |vm| {
        for id in [2, 0, 2] {
            vm.call(f, None, vec![Value::Object(None), Value::Int(id)])
                .unwrap();
        }
    })
    .unwrap();
    assert_eq!(ids, vec![2, 0, 2], "call order, duplicates kept");
}

#[test]
fn the_tracker_native_logs_the_killed_stat_and_needs_no_objective() {
    // This integration path uses the C++ Willow hold stand-in; Off refuses its unread virtuals.

    let (text, failed) = crate::run::tests::run_steps(
        ParityMode::Reference,
        &[
            "spawn:ToyPawns/Pawn_Doomed:4",
            "player:8",
            "hit:0:10::Bullet",
        ],
    );
    assert!(!failed, "{text}");
    assert!(
        text.contains(
            "NotifyPawnDied killed_stat= (no objective is registered with the VM tracker for it)"
        ),
        "{text}"
    );
    assert!(text.contains("\"stubs\":{}"), "{text}");
}

/// Lane IMPL-LINK1-TAIL-SETTERS (NATIVE_LINK1_TAIL_SETTERS.md 2.D): with deaths enabled, the death registration's
/// presentation no-ops skip `SetRBChannel` in Off (ow-world's rule binds the key instead); Reference keeps the no-op.
#[test]
fn set_rb_channel_is_the_no_op_in_reference_only() {
    use ow_object::layout::PropertyDecl;
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let (mut run, _dir) = fresh(mode);
        let vm = &mut run.world().vm;
        let class = vm.space.classes.define("Engine.PrimitiveComponent", None, vec![]).unwrap();
        let channel = PropertyDecl::new(vm.space.names.intern("Channel"), ow_object::layout::PropKind::Byte { enum_: None })
            .with_flags(PropertyDecl::PARAM);
        let path = ow_core::ObjectPath::parse(SET_RB_CHANNEL_PATH).unwrap();
        let decl = ow_vm::api::FunctionDecl::native(path, "PrimitiveComponent.SetRBChannel(byte)")
            .with_owner(class)
            .with_params(vec![channel]);
        let f = vm.declare_function(decl).unwrap();
        bind_presentation_no_ops(vm).unwrap();
        let c = vm.space.alloc(class, "Comp", None, ow_object::heap::Origin::Runtime).unwrap();
        let out = vm.call(f, Some(c), vec![Value::Byte(1)]);
        match mode {
            // ow-world's rule (the world pack bound its key): this bare toy class declares no RBChannel.
            ParityMode::Off => match out {
                Err(VmError::Script { message, .. }) => assert!(message.contains("RBChannel"), "{message}"),
                other => panic!("Off: expected ow-world's rule, got {other:?}"),
            },
            _ => assert_eq!(out.unwrap().ret, Value::None, "Reference keeps the no-op"),
        }
    }
}

/// Off-only `prepare_for_death` preloads unloaded `BodyClass.AnimationParentBody` ancestors and logs one
/// `harness input: set-up preload:` line per unloaded parent; `ParityMode::Reference` is unchanged.
#[test]
fn prepare_for_death_preloads_animation_parent_body_chain_in_off_only() {
    use std::sync::atomic::{AtomicU32, Ordering};
    use ow_attr::AttributeSystem;
    use ow_defs::DefStore;
    use ow_defs::identity::IdentityPolicy;
    use ow_object::heap::ObjectSpace;
    use ow_package::testkit::ints;
    use ow_package::testkit::script::ScriptToy;

    static NEXT: AtomicU32 = AtomicU32::new(0);

    let mut eng = ScriptToy::with_imports(&["Class", "ObjectProperty"]);
    let obj = eng.class("Object", 0);
    let actor = eng.class("Actor", obj);
    let pawn_cls = eng.class("Pawn", actor);
    let body_cls = eng.class("BodyClassDefinition", obj);
    eng.prop("Object", body_cls, "AnimationParentBody", 0, body_cls);
    eng.prop("Object", pawn_cls, "BodyClass", 0, body_cls);
    let eng_bytes = eng.p.build();

    let mut defs_toy = ScriptToy::with_imports(&["Class"]);
    let eng_pkg = defs_toy.p.add_import("Core", "Package", 0, "Engine");
    let body_imp = defs_toy.p.add_import("Core", "Class", eng_pkg, "BodyClassDefinition");
    let mut root_body = ints(&[0]);
    root_body.extend_from_slice(&defs_toy.none);
    let root_exp = defs_toy.p.add_export(body_imp, "Body_Root", root_body);
    let mut mid_body = ints(&[0]);
    mid_body.extend(defs_toy.p.tag("AnimationParentBody", "ObjectProperty", &ints(&[root_exp])));
    mid_body.extend_from_slice(&defs_toy.none);
    let mid_exp = defs_toy.p.add_export(body_imp, "Body_Mid", mid_body);
    let mut child_body = ints(&[0]);
    child_body.extend(defs_toy.p.tag("AnimationParentBody", "ObjectProperty", &ints(&[mid_exp])));
    child_body.extend_from_slice(&defs_toy.none);
    defs_toy.p.add_export(body_imp, "Body_Child", child_body);
    let defs_bytes = defs_toy.p.build();

    for mode in [ParityMode::Off, ParityMode::Reference] {
        let dir = std::env::temp_dir().join(format!(
            "ow-combat-body-preload-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let files: [(&str, &[u8]); 2] = [("Engine.upk", &eng_bytes), ("GD_ToyBodies.upk", &defs_bytes)];
        let store = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, mode).unwrap();
        let mut vm = Vm::new(ObjectSpace::new(), store, Rc::new(AttributeSystem::new_empty()), mode);
        vm.add_service(crate::hit::CombatState::default()).unwrap();
        let pawn_id = vm.find_class("Engine.Pawn").unwrap();
        let pawn = vm
            .space
            .alloc(pawn_id, "ToyPawn", None, ow_object::heap::Origin::Runtime)
            .unwrap();
        let child_path = ow_core::ObjectPath::parse("GD_ToyBodies.Body_Child").unwrap();
        let child = vm.defs.find(&mut vm.space, &child_path).unwrap().unwrap();
        let mid_before = object(&mut vm, child, "AnimationParentBody").unwrap().unwrap();
        assert!(vm.defs.is_unloaded(&vm.space, mid_before), "Body_Mid starts unloaded");
        set(&mut vm, pawn, "BodyClass", Value::Object(Some(child))).unwrap();

        let log_before = vm.log.len();
        prepare_for_death(&mut vm, pawn).unwrap();

        let preload_lines: Vec<String> = vm.log[log_before..]
            .iter()
            .filter(|l| l.starts_with("harness input: set-up preload: AnimationParentBody "))
            .cloned()
            .collect();
        match mode {
            ParityMode::Off => {
                assert!(!vm.defs.is_unloaded(&vm.space, mid_before), "Off: Body_Mid preloaded");
                let root = object(&mut vm, mid_before, "AnimationParentBody").unwrap().unwrap();
                assert!(!vm.defs.is_unloaded(&vm.space, root), "Off: Body_Root preloaded");
                assert_eq!(preload_lines.len(), 2, "logged both unloaded parents: {preload_lines:?}");
            }
            ParityMode::Reference => {
                assert!(vm.defs.is_unloaded(&vm.space, mid_before), "Reference: Body_Mid stays unloaded");
                assert!(preload_lines.is_empty(), "Reference logs no preload line: {preload_lines:?}");
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Sol r1 P2 (`death.rs:207` / `hit.rs:1478`): a failed `AnimationParentBody` preload during `adopt` must run BEFORE
/// `MyWillowMind` / `ControllerList` adoption writes so the pawn stays unadopted and a retry does not falsely succeed.
#[test]
fn failed_animation_parent_body_preload_leaves_pawn_unadopted_for_retry() {
    use std::sync::atomic::{AtomicU32, Ordering};
    use ow_attr::AttributeSystem;
    use ow_defs::DefStore;
    use ow_defs::identity::IdentityPolicy;
    use ow_object::heap::ObjectSpace;
    use ow_package::testkit::ints;
    use ow_package::testkit::script::ScriptToy;

    static NEXT: AtomicU32 = AtomicU32::new(0);

    let mut eng = ScriptToy::with_imports(&["Class", "ByteProperty", "IntProperty", "ObjectProperty"]);
    let obj = eng.class("Object", 0);
    let actor = eng.class("Actor", obj);
    eng.prop("Byte", actor, "Role", 0, 0);
    eng.prop("Object", actor, "WorldInfo", 0, obj);
    let wi = eng.class("WorldInfo", actor);
    eng.prop("Object", wi, "ControllerList", 0, obj);
    let ctrl = eng.class("Controller", actor);
    eng.prop("Object", ctrl, "NextController", 0, ctrl);
    eng.prop("Object", ctrl, "Pawn", 0, obj);
    let pawn_cls = eng.class("Pawn", actor);
    eng.prop("Object", pawn_cls, "Controller", 0, ctrl);
    eng.prop("Int", pawn_cls, "ExpLevel", 0, 0);
    eng.prop("Int", pawn_cls, "GameStage", 0, 0);
    let body_cls = eng.class("BodyClassDefinition", obj);
    eng.prop("Object", body_cls, "AnimationParentBody", 0, body_cls);
    let ai_cls = eng.class("AIClassDefinition", obj);
    eng.prop("Object", ai_cls, "HealthPoolDefinition", 0, obj);
    eng.prop("Object", pawn_cls, "BodyClass", 0, body_cls);
    eng.prop("Object", pawn_cls, "AIClass", 0, ai_cls);
    eng.prop("Object", pawn_cls, "MyWillowMind", 0, ctrl);
    let eng_bytes = eng.p.build();

    let mut wg = ScriptToy::with_imports(&["Class", "ObjectProperty"]);
    let eng_pkg = wg.p.add_import("Core", "Package", 0, "Engine");
    let ctrl_imp = wg.p.add_import("Core", "Class", eng_pkg, "Controller");
    let ai_imp = wg.p.add_import("Core", "Class", eng_pkg, "AIClassDefinition");
    let pawn_imp = wg.p.add_import("Core", "Class", eng_pkg, "Pawn");
    let mind = wg.class("WillowMind", ctrl_imp);
    wg.prop("Object", mind, "AIClass", 0, ai_imp);
    wg.prop("Object", mind, "MyWillowPawn", 0, pawn_imp);
    wg.prop("Object", mind, "CharacterClass", 0, ai_imp);
    let wg_bytes = wg.p.build();

    let mut defs_toy = ScriptToy::with_imports(&["Class"]);
    let eng_pkg = defs_toy.p.add_import("Core", "Package", 0, "Engine");
    let body_imp = defs_toy.p.add_import("Core", "Class", eng_pkg, "BodyClassDefinition");
    let ai_imp = defs_toy.p.add_import("Core", "Class", eng_pkg, "AIClassDefinition");
    let obj_imp = defs_toy.p.add_import("Core", "Class", eng_pkg, "Object");
    let hp_exp = {
        let mut b = ints(&[0]);
        b.extend_from_slice(&defs_toy.none);
        defs_toy.p.add_export(obj_imp, "HP_Def", b)
    };
    {
        let mut b = ints(&[0]);
        b.extend(defs_toy.p.tag("HealthPoolDefinition", "ObjectProperty", &ints(&[hp_exp])));
        b.extend_from_slice(&defs_toy.none);
        defs_toy.p.add_export(ai_imp, "ToyAIClass", b);
    }
    // Truncated/corrupt payload on Body_BrokenParent so `loaded(vm, parent)` fails during preload.
    let broken_parent_exp = defs_toy.p.add_export(body_imp, "Body_BrokenParent", vec![0xFF, 0xFF]);
    {
        let mut child_body = ints(&[0]);
        child_body.extend(defs_toy.p.tag("AnimationParentBody", "ObjectProperty", &ints(&[broken_parent_exp])));
        child_body.extend_from_slice(&defs_toy.none);
        defs_toy.p.add_export(body_imp, "Body_Child", child_body);
    }
    let defs_bytes = defs_toy.p.build();

    let dir = std::env::temp_dir().join(format!(
        "ow-combat-adopt-broken-body-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let files: [(&str, &[u8]); 3] = [
        ("Engine.upk", &eng_bytes),
        ("WillowGame.upk", &wg_bytes),
        ("GD_ToyBrokenBody.upk", &defs_bytes),
    ];
    let store = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), store, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let actor_id = vm.find_class("Engine.Actor").unwrap();
    let wi_id = vm.find_class("Engine.WorldInfo").unwrap();
    let pawn_id = vm.find_class("Engine.Pawn").unwrap();
    let wi_obj = vm.space.alloc(wi_id, "WI", None, ow_object::heap::Origin::Runtime).unwrap();
    let actors = vm.add_service(ow_world::actors::Actors::new(actor_id)).unwrap();
    actors.borrow_mut().place_world_info(wi_obj).unwrap();
    vm.add_service(crate::hit::CombatState::default()).unwrap();
    with_state(&vm, |s| {
        s.world = Some(wi_obj);
        s.deaths = true;
    })
    .unwrap();

    let pawn = vm.space.alloc(pawn_id, "ToyPawn", None, ow_object::heap::Origin::Runtime).unwrap();
    let ai_class = vm
        .defs
        .find(&mut vm.space, &ow_core::ObjectPath::parse("GD_ToyBrokenBody.ToyAIClass").unwrap())
        .unwrap()
        .unwrap();
    let child_body = vm
        .defs
        .find(&mut vm.space, &ow_core::ObjectPath::parse("GD_ToyBrokenBody.Body_Child").unwrap())
        .unwrap()
        .unwrap();
    set(&mut vm, pawn, "AIClass", Value::Object(Some(ai_class))).unwrap();
    set(&mut vm, pawn, "BodyClass", Value::Object(Some(child_body))).unwrap();

    // First adopt must fail on the broken AnimationParentBody preload and leave pawn unadopted.
    let err1 = crate::hit::adopt(&mut vm, pawn, 5, 5).unwrap_err();
    assert!(object(&mut vm, pawn, "MyWillowMind").unwrap().is_none(), "pawn must stay unadopted after preload failure: {err1:?}");
    assert!(object(&mut vm, pawn, "Controller").unwrap().is_none(), "pawn.Controller must stay None");
    assert!(object(&mut vm, wi_obj, "ControllerList").unwrap().is_none(), "ControllerList must stay empty");

    // Retrying adopt must NOT falsely succeed via a stale MyWillowMind.
    assert!(crate::hit::adopt(&mut vm, pawn, 5, 5).is_err(), "retry after failed preload must still fail");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Sol r2 P3 (`hit.rs:1481`): in `ParityMode::Reference`, `hit::adopt` must preserve the `origin/main` write order
/// (`Role`, `WorldInfo`, `ExpLevel`, `GameStage` written before checking `AIClass`), while `ParityMode::Off` validates
/// `AIClass` before writing those fields.
#[test]
fn adopt_reference_mode_preserves_pre_aiclass_writes_on_missing_aiclass() {
    use std::sync::atomic::{AtomicU32, Ordering};

    use ow_attr::AttributeSystem;
    use ow_defs::identity::IdentityPolicy;
    use ow_defs::store::DefStore;
    use ow_object::heap::ObjectSpace;
    use ow_object::layout::{PropKind, PropertyDecl};

    static NEXT_REF: AtomicU32 = AtomicU32::new(0);

    for mode in [ParityMode::Reference, ParityMode::Off] {
        let dir = std::env::temp_dir().join(format!(
            "ow-combat-adopt-ref-order-{mode:?}-{}-{}",
            std::process::id(),
            NEXT_REF.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let store = DefStore::from_synthetic(&dir, &[], IdentityPolicy::FirstInScanOrder, mode).unwrap();
        let mut vm = Vm::new(ObjectSpace::new(), store, Rc::new(AttributeSystem::new_empty()), mode);

        let obj_cls = vm.space.classes.define("Core.Object", None, vec![]).unwrap();
        let obj_k = PropKind::Object { class: obj_cls };
        let decl = |names: &mut ow_object::names::NameTable, name: &str, kind: PropKind| {
            PropertyDecl::new(names.intern(name), kind)
        };
        let wi_cls = vm.space.classes.define("Engine.WorldInfo", Some(obj_cls), vec![]).unwrap();
        let pawn_cls = vm
            .space
            .classes
            .define(
                "WillowGame.WillowPawn",
                Some(obj_cls),
                vec![
                    decl(&mut vm.space.names, "MyWillowMind", obj_k.clone()),
                    decl(&mut vm.space.names, "Role", PropKind::Byte { enum_: None }),
                    decl(&mut vm.space.names, "WorldInfo", obj_k.clone()),
                    decl(&mut vm.space.names, "ExpLevel", PropKind::Int),
                    decl(&mut vm.space.names, "GameStage", PropKind::Int),
                    decl(&mut vm.space.names, "AIClass", obj_k),
                ],
            )
            .unwrap();
        let wi = vm.space.alloc(wi_cls, "WI", None, ow_object::heap::Origin::Runtime).unwrap();
        let pawn = vm.space.alloc(pawn_cls, "Pawn_NoAIClass", None, ow_object::heap::Origin::Runtime).unwrap();
        vm.add_service(crate::hit::CombatState::default()).unwrap();
        with_state(&vm, |s| {
            s.authority = 3;
            s.world = Some(wi);
        })
        .unwrap();

        let err = crate::hit::adopt(&mut vm, pawn, 7, 9).unwrap_err();
        assert!(format!("{err}").contains("no AI class"), "{mode:?}: {err}");

        let role = crate::hit::access::get(&mut vm, pawn, "Role").unwrap().unwrap();
        let world_info = crate::hit::access::get(&mut vm, pawn, "WorldInfo").unwrap().unwrap();
        let exp = crate::hit::access::get(&mut vm, pawn, "ExpLevel").unwrap().unwrap();
        let stage = crate::hit::access::get(&mut vm, pawn, "GameStage").unwrap().unwrap();
        if mode == ParityMode::Reference {
            assert_eq!(role, Value::Byte(3), "Reference: Role written before AIClass check");
            assert_eq!(world_info, Value::Object(Some(wi)), "Reference: WorldInfo written before AIClass check");
            assert_eq!(exp, Value::Int(7), "Reference: ExpLevel written before AIClass check");
            assert_eq!(stage, Value::Int(9), "Reference: GameStage written before AIClass check");
        } else {
            assert_eq!(role, Value::Byte(0), "Off: Role untouched when AIClass is missing");
            assert_eq!(world_info, Value::Object(None), "Off: WorldInfo untouched when AIClass is missing");
            assert_eq!(exp, Value::Int(0), "Off: ExpLevel untouched when AIClass is missing");
            assert_eq!(stage, Value::Int(0), "Off: GameStage untouched when AIClass is missing");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Sol r1 finding 8 (#859): `CompoundExpressionEvaluator.Evaluate` reads `Expression2` lazily ONLY when not
/// short-circuited:
/// - `Or` with `Expression1 == None` (true) returns `Ok(true)` without failing on a decode-skipped `Expression2`.
/// - `And` with `Expression1` returning `false` returns `Ok(false)` without failing on a decode-skipped `Expression2`.
/// - `And` with `Expression1` returning `true` and mutating `evaluator.Expression2` observes the updated `Expression2`.
#[test]
fn sol_r1_finding8_compound_short_circuit_skips_expr2_and_sees_expr1_mutation() {
    use ow_attr::AttributeSystem;
    use ow_defs::DefStore;
    use ow_defs::identity::IdentityPolicy;
    use ow_object::heap::ObjectSpace;
    use ow_object::ids::PropAddr;
    use ow_object::layout::{PropKind, PropertyDecl};
    use ow_object::value::Value;
    use ow_package::testkit::ints;
    use ow_package::testkit::script::ScriptToy;
    use ow_vm::api::{FunctionDecl, NativeCall, Vm};
    use std::rc::Rc;

    let dir = std::env::temp_dir().join(format!("ow_combat_compound_lazy_expr2_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);

    let pkg_bytes = {
        let mut t = ScriptToy::with_imports(&["Class", "ObjectProperty", "ByteProperty", "IntProperty"]);
        let obj_c = t.class("Object", 0);
        let cmp_c = t.class("CompoundExpressionEvaluator", obj_c);
        t.prop("Object", cmp_c, "Expression1", 0, obj_c);
        t.prop("Object", cmp_c, "Expression2", 0, obj_c);
        t.prop("Byte", cmp_c, "Operator", 0, 0);

        // Export with malformed (8-byte IntProperty) Expression2 tag -> decode-skipped!
        let mut body = ints(&[0]);
        body.extend(t.p.tag("Expression2", "IntProperty", &ints(&[1, 2])));
        body.extend_from_slice(&t.none);
        t.p.add_export(cmp_c, "Cmp_SkipExpr2", body);
        t.build()
    };

    let defs = DefStore::from_synthetic(
        &dir,
        &[("GearboxFramework.upk", pkg_bytes.as_slice())],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::standard().unwrap()),
        ParityMode::Off,
    );

    let cmp_path = ow_core::ObjectPath::parse("GearboxFramework.Cmp_SkipExpr2").unwrap();
    let cmp_skip = vm.defs.find(&mut vm.space, &cmp_path).unwrap().unwrap();
    vm.defs.ensure_loaded(&mut vm.space, cmp_skip).unwrap();

    let obj_c = vm.find_class("GearboxFramework.Object").unwrap();
    let cmp_c = vm.find_class("GearboxFramework.CompoundExpressionEvaluator").unwrap();
    let p_e1 = vm.space.prop(cmp_c, "Expression1").unwrap();
    let p_e2 = vm.space.prop(cmp_c, "Expression2").unwrap();
    let p_op = vm.space.prop(cmp_c, "Operator").unwrap();

    // 1. Or (0) with Expression1 == None (true): short-circuits and returns Ok(true) despite skipped Expression2!
    vm.space.write(cmp_skip, PropAddr::scalar(p_op), Value::Byte(0)).unwrap();
    vm.space.write(cmp_skip, PropAddr::scalar(p_e1), Value::Object(None)).unwrap();
    assert!(crate::death::evaluate_compound_expression_off(&mut vm, cmp_skip, None).unwrap());

    // 2. And (1) with Expression1 returning false: short-circuits and returns Ok(false) despite skipped Expression2!
    let ev_false_c = vm.space.classes.define("Test.FalseEval", Some(obj_c), vec![]).unwrap();
    let n_ctx = vm.space.names.intern("Context");
    let n_ret = vm.space.names.intern("ReturnValue");
    let f_false = vm
        .declare_function(
            FunctionDecl::native(
                ow_core::ObjectPath::parse("Test.FalseEval.Evaluate").unwrap(),
                "Test.FalseEval.Evaluate",
            )
            .with_owner(ev_false_c)
            .with_params(vec![PropertyDecl::new(n_ctx, PropKind::Object { class: obj_c })])
            .with_result(PropertyDecl::new(n_ret, PropKind::Bool).with_flags(PropertyDecl::PARAM | PropertyDecl::RETURN)),
        )
        .unwrap();
    vm.declare_method(ev_false_c, "Evaluate", None, f_false).unwrap();
    vm.register_native("Test.FalseEval.Evaluate", Rc::new(|_| Ok(Value::Bool(false)))).unwrap();
    let ev_false = vm.instantiate(ev_false_c, "EvFalse").unwrap();

    vm.space.write(cmp_skip, PropAddr::scalar(p_op), Value::Byte(1)).unwrap();
    vm.space.write(cmp_skip, PropAddr::scalar(p_e1), Value::Object(Some(ev_false))).unwrap();
    assert!(!crate::death::evaluate_compound_expression_off(&mut vm, cmp_skip, None).unwrap());

    // 3. And (1) with Expression1 returning true and mutating evaluator.Expression2 to ev_false -> returns false!
    let cmp_mut = vm.instantiate(cmp_c, "CmpMut").unwrap();
    let ev_mut_c = vm.space.classes.define("Test.MutEval", Some(obj_c), vec![]).unwrap();
    let f_mut = vm
        .declare_function(
            FunctionDecl::native(
                ow_core::ObjectPath::parse("Test.MutEval.Evaluate").unwrap(),
                "Test.MutEval.Evaluate",
            )
            .with_owner(ev_mut_c)
            .with_params(vec![PropertyDecl::new(n_ctx, PropKind::Object { class: obj_c })])
            .with_result(PropertyDecl::new(n_ret, PropKind::Bool).with_flags(PropertyDecl::PARAM | PropertyDecl::RETURN)),
        )
        .unwrap();
    vm.declare_method(ev_mut_c, "Evaluate", None, f_mut).unwrap();
    vm.register_native(
        "Test.MutEval.Evaluate",
        Rc::new(move |c: &mut NativeCall<'_>| {
            c.vm.space.write(cmp_mut, PropAddr::scalar(p_e2), Value::Object(Some(ev_false)))?;
            Ok(Value::Bool(true))
        }),
    )
    .unwrap();
    let ev_mut = vm.instantiate(ev_mut_c, "EvMut").unwrap();
    vm.space.write(cmp_mut, PropAddr::scalar(p_op), Value::Byte(1)).unwrap();
    vm.space.write(cmp_mut, PropAddr::scalar(p_e1), Value::Object(Some(ev_mut))).unwrap();
    vm.space.write(cmp_mut, PropAddr::scalar(p_e2), Value::Object(None)).unwrap();
    assert!(
        !crate::death::evaluate_compound_expression_off(&mut vm, cmp_mut, None).unwrap(),
        "non-short-circuited And must read Expression2 lazily after Expression1 mutates it"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// Shared `NotifyPawnDiedRoute` composes `ow-combat::death::register` and `route_notify_pawn_died` with zero native
/// shadows, routes Off calls to the mission handler, rejects duplicate mission handlers strictly, and leaves
/// `ParityMode::Reference` on the combat placeholder.
#[test]
fn route_notify_pawn_died_composes_without_shadows_and_preserves_reference() {
    use std::cell::Cell;
    use std::rc::Rc;

    // 1. Combat registered first (via `fresh`), then mission routes in Off mode -> zero shadows, calls mission handler.
    let (mut run, _dir) = fresh(ParityMode::Off);
    let vm = &mut run.world().vm;
    vm.audit_native_shadows();
    let hits = Rc::new(Cell::new(0u32));
    let h = hits.clone();
    route_notify_pawn_died(
        vm,
        Rc::new(move |_| {
            h.set(h.get() + 1);
            Ok(Value::None)
        }),
    )
    .unwrap();
    assert!(vm.native_shadows().is_empty(), "zero shadows when routing after death::register");
    // Duplicate mission registration refuses strictly with Registration.
    assert!(matches!(
        route_notify_pawn_died(vm, Rc::new(|_| Ok(Value::None))),
        Err(VmError::Registration { .. })
    ));
    let f = vm.find_function(NOTIFY_PAWN_DIED_PATH).unwrap();
    let tracker_cls = vm.find_class("WillowGame.MissionTracker").unwrap();
    let tracker = vm
        .space
        .alloc(tracker_cls, "T", None, ow_object::heap::Origin::Runtime)
        .unwrap();
    vm.call(f, Some(tracker), vec![Value::Object(None)]).unwrap();
    assert_eq!(hits.get(), 1, "Off dispatches to routed mission handler");

    // 2. Reference mode ignores `route_notify_pawn_died` and stays on the combat placeholder.
    let (mut ref_run, _ref_dir) = fresh(ParityMode::Reference);
    let ref_vm = &mut ref_run.world().vm;
    let ref_hits = Rc::new(Cell::new(0u32));
    let rh = ref_hits.clone();
    route_notify_pawn_died(
        ref_vm,
        Rc::new(move |_| {
            rh.set(rh.get() + 1);
            Ok(Value::None)
        }),
    )
    .unwrap();
    let rf = ref_vm.find_function(NOTIFY_PAWN_DIED_PATH).unwrap();
    let rcls = ref_vm.find_class("WillowGame.MissionTracker").unwrap();
    let rtrk = ref_vm
        .space
        .alloc(rcls, "RT", None, ow_object::heap::Origin::Runtime)
        .unwrap();
    ref_vm.call(rf, Some(rtrk), vec![Value::Object(None)]).unwrap();
    assert_eq!(ref_hits.get(), 0, "Reference stays on the combat placeholder");
}

/// Sol r2 Finding 6: if `vm.register_native_for` fails because another native already owns
/// `WillowGame.MissionTracker.NotifyPawnDied`, `route_notify_pawn_died` must NOT retain `mission_handler` so a retry
/// does not falsely report a duplicate mission handler.
#[test]
fn route_notify_pawn_died_does_not_retain_handler_on_registration_failure() {
    use std::rc::Rc;

    let space = ow_object::heap::ObjectSpace::new();
    let store = ow_defs::store::DefStore::new_empty();
    let mut vm = ow_vm::api::Vm::new(
        space,
        store,
        Rc::new(ow_attr::AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let obj_cls = vm.space.classes.define("Core.Object", None, vec![]).unwrap();
    let trk_cls = vm
        .space
        .classes
        .define("WillowGame.MissionTracker", Some(obj_cls), vec![])
        .unwrap();
    let path = ow_core::ObjectPath::parse(NOTIFY_PAWN_DIED_PATH).unwrap();
    let decl = ow_vm::api::FunctionDecl::native(path, "MissionTracker.NotifyPawnDied()")
        .with_owner(trk_cls);
    let fid = vm.declare_function(decl).unwrap();
    // Pre-bind an unrelated native directly on the VM so `route_notify_pawn_died`'s `register_native_for` fails.
    vm.register_native_for(fid, Rc::new(|_| Ok(Value::None))).unwrap();

    for attempt in 1..=2 {
        match route_notify_pawn_died(&mut vm, Rc::new(|_| Ok(Value::None))) {
            Err(VmError::Registration { reason, .. }) => {
                assert!(
                    !reason.contains("duplicate mission"),
                    "attempt {attempt}: handler must not be retained after failed registration (got: {reason})"
                );
            }
            other => panic!("attempt {attempt}: expected existing-owner Registration error, got {other:?}"),
        }
    }
}
