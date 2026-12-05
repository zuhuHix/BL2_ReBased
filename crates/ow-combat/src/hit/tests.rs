//! Tests of the hit chain's natives and helpers on the invented packages of `crate::run::fixture` (AGENTS.md rule 9).
//! The natives are declared there with the signatures the records give, so every call goes through the key the
//! loader derives; the expected values are the rules worked by hand.

use ow_core::ParityMode;
use ow_object::value::Value;

use super::*;
use crate::run::tests::{def, fresh, make};

/// Calls the native at `path` on `this` with `args`.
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
fn bind_skips_a_missing_function_and_leaves_a_lower_packs_key_to_it() {
    let (mut run, _dir) = fresh(ParityMode::Off);
    let vm = &mut run.world().vm;
    bind_fn(vm, "WillowGame.NoSuchClass.Nothing", |_| Ok(Value::None)).unwrap();
    // W5-POOLS bound SetHealth first: binding it again is left to that pack, not an error.
    bind_fn(vm, "Engine.Pawn.SetHealth", |_| Ok(Value::None)).unwrap();
    let pawn = make(vm, "WillowGame.WillowAIPawn");
    native(
        vm,
        "Engine.Pawn.SetHealth",
        Some(pawn),
        vec![Value::Float(7.0)],
    )
    .unwrap();
    assert_eq!(get(vm, pawn, "HealthVar").unwrap(), Some(Value::Float(7.0)));
}

#[test]
fn the_pipeline_pool_reuses_a_released_entry_and_fills_the_four_fields() {
    let (mut run, _dir) = fresh(ParityMode::Off);
    let vm = &mut run.world().vm;
    let actor = make(vm, "Engine.Actor");
    let t = make(vm, "WillowGame.DamageTypeDefinition");
    let args = vec![
        Value::Object(Some(t)),
        Value::Object(None),
        Value::Bool(true),
        Value::Object(Some(actor)),
    ];
    let first = object_of(
        &native(
            vm,
            "Engine.Actor.GetDamagePipeline",
            Some(actor),
            args.clone(),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(
        get(vm, first, "DamageTypeDef").unwrap(),
        Some(Value::Object(Some(t)))
    );
    assert_eq!(
        get(vm, first, "bCanHitFriendly").unwrap(),
        Some(Value::Bool(true))
    );
    assert_eq!(
        get(vm, first, "DirectHitObject").unwrap(),
        Some(Value::Object(Some(actor)))
    );
    let read = native(
        vm,
        "Engine.Actor.GetPipelineDamageType",
        Some(actor),
        vec![Value::Object(Some(first))],
    )
    .unwrap();
    assert_eq!(read, Value::Object(Some(t)));
    native(
        vm,
        "Engine.Actor.GetDamagePipeline",
        Some(actor),
        Vec::new(),
    )
    .unwrap();
    assert_eq!(pipeline_counts(vm).unwrap(), (2, 2));
    native(
        vm,
        "Engine.Actor.ReleaseDamagePipeline",
        Some(actor),
        vec![Value::Object(Some(first))],
    )
    .unwrap();
    assert_eq!(pipeline_counts(vm).unwrap(), (2, 1));
    // A fresh object from the class defaults goes into the freed entry: the pool does not grow.
    let again = object_of(
        &native(
            vm,
            "Engine.Actor.GetDamagePipeline",
            Some(actor),
            Vec::new(),
        )
        .unwrap(),
    )
    .unwrap();
    assert_ne!(again, first);
    assert_eq!(
        get(vm, again, "bCanHitFriendly").unwrap(),
        Some(Value::Bool(false))
    );
    assert_eq!(pipeline_counts(vm).unwrap(), (2, 2));
    let events = with_state(vm, |s| s.events.clone()).unwrap();
    assert_eq!(
        events.iter().filter(|e| *e == "GetDamagePipeline").count(),
        3
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| *e == "ReleaseDamagePipeline")
            .count(),
        1
    );
}

#[test]
fn damage_proceeds_with_authority_and_health_or_an_injurable_pawn() {
    let (mut run, _dir) = fresh(ParityMode::Off);
    let vm = &mut run.world().vm;
    let pawn = make(vm, "WillowGame.WillowAIPawn");
    let check = |vm: &mut Vm| {
        native(
            vm,
            "Engine.Pawn.PawnCheckTakeDamagePreconditions",
            Some(pawn),
            Vec::new(),
        )
        .unwrap()
    };
    // Role 0: aborts (true) whatever the health.
    set(vm, pawn, "HealthVar", Value::Float(5.0)).unwrap();
    assert_eq!(check(vm), Value::Bool(true));
    set(vm, pawn, "Role", Value::Byte(3)).unwrap();
    assert_eq!(check(vm), Value::Bool(false));
    set(vm, pawn, "HealthVar", Value::Float(0.0)).unwrap();
    assert_eq!(check(vm), Value::Bool(true));
    set(vm, pawn, "bCanBeInjured", Value::Bool(true)).unwrap();
    assert_eq!(check(vm), Value::Bool(false));
}

#[test]
fn take_damage_inner_stores_the_damage_and_the_tracker_adds_to_its_parts() {
    let (mut run, _dir) = fresh(ParityMode::Off);
    let vm = &mut run.world().vm;
    let pawn = make(vm, "WillowGame.WillowAIPawn");
    native(
        vm,
        "Engine.Actor.ActorTakeDamageInner",
        Some(pawn),
        vec![Value::Float(12.5)],
    )
    .unwrap();
    assert_eq!(
        get(vm, pawn, "MostRecentDamageTaken").unwrap(),
        Some(Value::Float(12.5))
    );
    let t = make(vm, "WillowGame.DamageTypeDefinition");
    let ty = vm
        .space
        .classes
        .struct_by_path("Engine.DamageTypeDefinition.RecentDamageTracker")
        .unwrap();
    let mut tracker = vm.space.classes.struct_defaults(ty).unwrap();
    for (name, v) in [
        ("TotalDamage", 1.0),
        ("HealthDamage", 2.0),
        ("ShieldDamage", 3.0),
    ] {
        assert!(set_field(vm, &mut tracker, name, Value::Float(v)));
    }
    let f = vm
        .find_function("Engine.DamageTypeDefinition.RecordRecentDamage")
        .unwrap();
    let out = vm
        .call(
            f,
            Some(t),
            vec![
                tracker,
                Value::Float(4.0),
                Value::Object(None),
                Value::Object(None),
                Value::Bool(true),
            ],
        )
        .unwrap();
    let written = &out.outs[0];
    assert_eq!(field(vm, written, "TotalDamage"), Some(Value::Float(5.0)));
    assert_eq!(field(vm, written, "HealthDamage"), Some(Value::Float(2.0)));
    assert_eq!(field(vm, written, "ShieldDamage"), Some(Value::Float(7.0)));
}

/// The combat pack's own opinion rule, which answers `GetOpinion` and `IsFriendly` in Reference only since lane
/// IMPL-IS-FRIENDLY (decision 2026-11-19-60; Off has NATIVE_IS_FRIENDLY.md's rules, tested in `hit::opinion`). So this
/// runs in Reference.
#[test]
fn the_opinion_follows_the_four_steps() {
    let (mut run, _dir) = fresh(ParityMode::Reference);
    let vm = &mut run.world().vm;
    let pawn_with = |vm: &mut Vm, allegiance: Option<&str>| {
        let p = make(vm, "WillowGame.WillowAIPawn");
        let a = allegiance.map(|path| def(vm, path));
        set(vm, p, "Allegiance", Value::Object(a)).unwrap();
        p
    };
    let a = pawn_with(vm, Some("Allegiance_A"));
    let a2 = pawn_with(vm, Some("Allegiance_A"));
    let b = pawn_with(vm, Some("Allegiance_B"));
    let c = pawn_with(vm, Some("Allegiance_C"));
    let d = pawn_with(vm, Some("Allegiance_D"));
    let none = pawn_with(vm, None);
    assert_eq!(
        opinion(vm, a, Some(a2)).unwrap(),
        2,
        "the same allegiance: A's SelfOpinion"
    );
    assert_eq!(
        opinion(vm, a, Some(b)).unwrap(),
        0,
        "A's MyOpinions entry for B"
    );
    assert_eq!(
        opinion(vm, a, Some(d)).unwrap(),
        2,
        "D's OtherOpinions entry for A"
    );
    assert_eq!(
        opinion(vm, a, Some(c)).unwrap(),
        0,
        "C forces its ForcedOtherOpinion on all others"
    );
    assert_eq!(
        opinion(vm, b, Some(d)).unwrap(),
        2,
        "else B's own DefaultOpinion"
    );
    assert_eq!(
        opinion(vm, none, Some(a)).unwrap(),
        1,
        "no allegiance of its own: Neutral"
    );
    assert_eq!(
        opinion(vm, a, Some(none)).unwrap(),
        1,
        "the other has none: Neutral"
    );
    assert_eq!(opinion(vm, a, None).unwrap(), 1);
    // A controller answers through its pawn.
    let mind = make(vm, "WillowGame.WillowMind");
    set(vm, mind, "Pawn", Value::Object(Some(b))).unwrap();
    assert_eq!(opinion(vm, a, Some(mind)).unwrap(), 0);
    // The natives compare the opinion with the enum.
    assert_eq!(
        native(
            vm,
            "Engine.Pawn.IsEnemy",
            Some(a),
            vec![Value::Object(Some(b))]
        )
        .unwrap(),
        Value::Bool(true)
    );
    assert_eq!(
        native(
            vm,
            "Engine.Pawn.IsFriendly",
            Some(a),
            vec![Value::Object(Some(a2))]
        )
        .unwrap(),
        Value::Bool(true)
    );
    assert_eq!(
        native(
            vm,
            "Engine.Pawn.IsNeutral",
            Some(none),
            vec![Value::Object(Some(a))]
        )
        .unwrap(),
        Value::Bool(true)
    );
    assert_eq!(
        native(
            vm,
            "Engine.Pawn.GetOpinion",
            Some(a),
            vec![Value::Object(Some(b))]
        )
        .unwrap(),
        Value::Byte(0)
    );
}

#[test]
fn the_hit_region_is_the_bones_region_else_the_default() {
    let (mut run, _dir) = fresh(ParityMode::Off);
    let vm = &mut run.world().vm;
    let pawn = make(vm, "WillowGame.WillowArmoredPawn");
    assert_eq!(
        hit_region(vm, pawn, &Value::None).unwrap(),
        None,
        "no body class: no region"
    );
    let body = def(vm, "BodyClass_Toy");
    set(vm, pawn, "BodyClass", Value::Object(Some(body))).unwrap();
    let ty = vm
        .space
        .classes
        .struct_by_path("WillowGame.WillowPawn.TraceHitInfo")
        .unwrap();
    let info = |vm: &mut Vm, bone: &str| {
        let mut v = vm.space.classes.struct_defaults(ty).unwrap();
        let name = Value::Name(vm.space.names.intern(bone));
        assert!(set_field(vm, &mut v, "BoneName", name));
        v
    };
    let head = def(vm, "Region_Head");
    let default = def(vm, "Region_Body");
    let by_head = info(vm, "head");
    assert_eq!(
        hit_region(vm, pawn, &by_head).unwrap(),
        Some(head),
        "bone names compare in any case"
    );
    let by_spine = info(vm, "Spine");
    assert_eq!(hit_region(vm, pawn, &by_spine).unwrap(), Some(default));
    let none = info(vm, "None");
    assert_eq!(hit_region(vm, pawn, &none).unwrap(), Some(default));
    let notes = with_state(vm, |s| s.events.clone()).unwrap();
    assert_eq!(
        notes
            .iter()
            .filter(|e| e.starts_with("note: hit region: the hit names no bone"))
            .count(),
        1,
        "said once"
    );
    let by_name = info(vm, "Head");
    let native_region = native(
        vm,
        "WillowGame.WillowPawn.GetHitRegionForTakenDamage",
        Some(pawn),
        vec![Value::Object(None), by_name],
    )
    .unwrap();
    assert_eq!(native_region, Value::Object(Some(head)));
}

#[test]
fn the_level_of_each_kind_of_actor() {
    let (mut run, _dir) = fresh(ParityMode::Off);
    run.apply("spawn:ToyPawns/Pawn_Toy:6");
    run.apply("player:9");
    let enemy = run.enemy(0).unwrap();
    let player = run.player(0).unwrap();
    let vm = &mut run.world().vm;
    assert_eq!(level_of(vm, Some(enemy.pawn)).unwrap(), 6);
    assert_eq!(
        level_of(vm, Some(enemy.mind)).unwrap(),
        6,
        "a mind answers with its pawn's level"
    );
    assert_eq!(level_of(vm, Some(player.controller)).unwrap(), 9);
    assert_eq!(
        level_of(vm, Some(player.pawn)).unwrap(),
        9,
        "a player pawn answers through its controller"
    );
    assert_eq!(level_of(vm, None).unwrap(), 0);
}

#[test]
fn a_player_joins_the_party_list_of_the_game_replication_info() {
    let (mut run, _dir) = fresh(ParityMode::Off);
    run.apply("player:3");
    run.apply("player:5");
    let vm = &mut run.world().vm;
    let world = with_state(vm, |s| s.world).unwrap().unwrap();
    let gri = object(vm, world, "GRI").unwrap().unwrap();
    let list = access::array(vm, gri, "PRIArray").unwrap();
    assert_eq!(list.len(), 2);
    let info = object_of(&list[1]).unwrap();
    assert_eq!(get(vm, info, "ExpLevel").unwrap(), Some(Value::Int(5)));
    let owner = object(vm, info, "Owner").unwrap().unwrap();
    assert!(is_player_controller(vm, Some(owner)).unwrap());
    assert_eq!(with_state(vm, |s| s.players.len()).unwrap(), 2);
}

/// Reference: the C++ stand-in (a list of reasons, any hold).
#[test]
fn a_pawn_stays_demigod_until_every_hold_is_released() {
    let (mut run, _dir) = fresh(ParityMode::Reference);
    run.apply("spawn:ToyPawns/Pawn_Toy:4");
    let pawn = run.enemy(0).unwrap().pawn;
    assert!(!demigod(&mut run.world().vm, pawn).unwrap());
    run.apply("hold:0:Safe");
    run.apply("hold:0:Other");
    run.apply("release:0:Safe");
    assert!(demigod(&mut run.world().vm, pawn).unwrap());
    run.apply("release:0:Safe");
    assert!(
        demigod(&mut run.world().vm, pawn).unwrap(),
        "a reason released twice releases nothing more"
    );
    run.apply("release:0:Other");
    assert!(!demigod(&mut run.world().vm, pawn).unwrap());
    assert!(!run.failed(), "{:?}", run.errors());
}

/// Off reads the Willow component's demigod list (decision 2026-11-19-43: `WillowAIComponent` keeps the kind's base
/// routine; the rule itself is tested in `crate::holds::tests`). On this fixture that is a typed error: the toy AIComponent declares no DemigodHolds (the combat fixture is pinned against the C++ digests); since decision 2026-11-19-43 Off reads the Willow component's demigod list, so it stops there.
#[test]
fn off_reads_the_willow_components_demigod_list() {
    let (mut run, _dir) = fresh(ParityMode::Off);
    run.apply("spawn:ToyPawns/Pawn_Toy:4");
    for step in ["hold:0:Safe", "release:0:Safe"] {
        run.apply(step);
    }
    assert_eq!(run.errors().len(), 2, "{:?}", run.errors());
    assert!(run.errors().iter().all(|e| e.contains("AIComponent has no DemigodHolds array")), "{:?}", run.errors());
}

#[test]
fn the_mind_demigod_flag_is_its_own() {
    let (mut run, _dir) = fresh(ParityMode::Off);
    let vm = &mut run.world().vm;
    let mind = make(vm, "WillowGame.WillowMind");
    let flag = |vm: &mut Vm| with_state(vm, |s| s.mind_demigod.get(&mind).copied()).unwrap();
    assert_eq!(flag(vm), None);
    with_state(vm, |s| s.mind_demigod.insert(mind, true)).unwrap();
    assert_eq!(flag(vm), Some(true));
}

#[test]
fn a_melee_definition_and_a_thrown_rock_deliver_from_their_data() {
    let (mut run, _dir) = fresh(ParityMode::Off);
    let vm = &mut run.world().vm;
    let melee = instantiate_copy(vm, "ToyPawns", "Melee_Toy")
        .unwrap()
        .unwrap();
    let d = delivery_of(vm, melee, None).unwrap();
    assert_eq!(d.what, "Melee_Toy");
    assert_eq!(evaluate_for(vm, &d.damage, None).unwrap(), 60.0);
    let source = vm.find_class("WillowGame.WillowDmgSource_Melee").unwrap();
    assert_eq!(d.source, Some(source));
    assert_eq!(path_of(vm, d.damage_type), "DamageType_Toy");
    let throw = instantiate_copy(vm, "ToyPawns", "Throw_Toy")
        .unwrap()
        .unwrap();
    let cause = instantiate_copy(vm, "ToyPawns", "Cause_Toy")
        .unwrap()
        .unwrap();
    let d = delivery_of(vm, throw, Some(cause)).unwrap();
    assert_eq!(d.what, "Throw_Toy + Cause_Toy");
    assert_eq!(
        evaluate_for(vm, &d.damage, None).unwrap(),
        30.0,
        "10 x (1.5 x 2.0)"
    );
    let grenade = vm.find_class("WillowGame.WillowDmgSource_Grenade").unwrap();
    assert_eq!(d.source, Some(grenade));
    let refused = |r: Result<Delivery, VmError>| access::error_text(&r.unwrap_err());
    assert_eq!(
        refused(delivery_of(vm, throw, None)),
        "combat swing: a thrown projectile needs the projectile's Behavior_CauseDamage (the second definition)"
    );
    let pawn = instantiate_copy(vm, "ToyPawns", "Pawn_Toy")
        .unwrap()
        .unwrap();
    assert_eq!(
        refused(delivery_of(vm, pawn, None)),
        "combat swing: Pawn_Toy is neither a MeleeDefinition nor a Behavior_AIThrowProjectileAtTarget"
    );
}

#[test]
fn an_archetype_copy_is_a_new_object_with_the_exports_values() {
    let (mut run, _dir) = fresh(ParityMode::Off);
    let vm = &mut run.world().vm;
    let one = instantiate_copy(vm, "ToyPawns", "Pawn_Toy")
        .unwrap()
        .unwrap();
    let two = instantiate_copy(vm, "ToyPawns", "Pawn_Toy")
        .unwrap()
        .unwrap();
    assert_ne!(one, two);
    assert_eq!(get(vm, one, "HealthVar").unwrap(), Some(Value::Float(11.0)));
    set(vm, one, "HealthVar", Value::Float(1.0)).unwrap();
    assert_eq!(
        get(vm, two, "HealthVar").unwrap(),
        Some(Value::Float(11.0)),
        "the copies do not share values"
    );
    // The AI class reference is relinked to the store's definition.
    let class = object(vm, one, "AIClass").unwrap().unwrap();
    assert_eq!(class, def(vm, "AIClass_Toy"));
    assert_eq!(
        instantiate_copy(vm, "ToyPawns", "NoSuchExport").unwrap(),
        None
    );
}

#[test]
fn not_implemented_and_an_undeclared_attribute_follow_the_parity_mode() {
    let (mut run, _dir) = fresh(ParityMode::Off);
    let vm = &mut run.world().vm;
    let mind = make(vm, "WillowGame.WillowMind");
    assert!(matches!(
        not_implemented(vm, "a thing", RECORD),
        Err(VmError::NotYet(_))
    ));
    assert!(matches!(
        attribute(vm, mind, "NoSuchAttribute", 1.0),
        Err(VmError::NotYet(_))
    ));
    let (mut run, _dir) = fresh(ParityMode::Reference);
    let vm = &mut run.world().vm;
    let mind = make(vm, "WillowGame.WillowMind");
    not_implemented(vm, "a thing", RECORD).unwrap();
    assert!(
        vm.log
            .contains(&"UNIMPLEMENTED a thing (not implemented)".to_string())
    );
    assert_eq!(attribute(vm, mind, "NoSuchAttribute", 2.0).unwrap(), 2.0);
    assert_eq!(attribute(vm, mind, "NoSuchAttribute", 2.0).unwrap(), 2.0);
    let notes = with_state(vm, |s| s.events.clone()).unwrap();
    assert_eq!(
        notes,
        vec![
            "note: WillowMind.NoSuchAttribute is not a property of the VM object (read as 2)"
                .to_string()
        ]
    );
}

#[test]
fn a_hit_runs_the_installed_take_damage_and_releases_its_pipeline() {
    // This integration path uses the C++ Willow hold stand-in; Off refuses its unread virtuals.

    let (mut run, _dir) = fresh(ParityMode::Reference);
    run.apply("spawn:ToyPawns/Pawn_Toy:4");
    run.apply("player:8");
    let (pawn, controller) = (
        run.enemy(0).unwrap().pawn,
        run.player(0).unwrap().controller,
    );
    let vm = &mut run.world().vm;
    let bullet = vm.find_class("WillowGame.WillowDmgSource_Bullet").unwrap();
    let r = hit(vm, pawn, Some(controller), 10.0, "", Some(bullet)).unwrap();
    assert_eq!(
        (r.health_before, r.health_after, r.arriving),
        (40.5, 0.0, 10.0)
    );
    assert_eq!(
        r.events[0],
        "TakeDamage damage=10 type= source=WillowDmgSource_Bullet"
    );
    assert_eq!(r.order[0], "WillowGame.WillowAIPawn.TakeDamage");
    assert!(r.order.contains(&"Engine.Pawn.NotifyTakeHit".to_string()));
    assert_eq!(
        pipeline_counts(vm).unwrap().1,
        0,
        "the hit's pipeline is released"
    );
    assert!(
        vm.census.is_none() && vm.trace.is_none(),
        "the outer census and trace are restored"
    );
    let missing = hit(vm, pawn, Some(controller), 1.0, "NoSuchType", None).unwrap_err();
    assert_eq!(
        access::error_text(&missing),
        "combat hit: no such stock object NoSuchType"
    );
}

#[test]
fn an_unresolved_archetype_reference_is_refused_in_off_mode_and_kept_in_reference_mode() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let (mut run, _dir) = fresh(mode);
        let vm = &mut run.world().vm;
        // A stand-in for ToyPawns' import of the package Core: the store holds no definition at that path.
        let package = {
            let (_, store) = vm.defs.code_mut();
            store
                .load(&ow_core::PackageName::parse("ToyPawns").unwrap())
                .unwrap()
        };
        let class = vm.find_class("Engine.Actor").unwrap();
        let origin = ow_object::heap::Origin::Resource { package, index: -1 };
        let stand_in = vm.space.alloc_stand_in(class, "Core", origin).unwrap();
        let value = Value::Object(Some(stand_in));
        match (mode, relink_value(vm, &value, 0)) {
            (ParityMode::Off, Err(e)) => {
                assert!(
                    access::error_text(&e).contains("the archetype's reference Core"),
                    "{e}"
                )
            }
            (ParityMode::Reference, Ok(v)) => assert_eq!(v, value),
            (m, other) => panic!("{m:?}: {other:?}"),
        }
        // Past the nesting bound.
        match (mode, relink_value(vm, &Value::Int(1), RELINK_DEPTH + 1)) {
            (ParityMode::Off, Err(e)) => {
                assert!(access::error_text(&e).contains("nests deeper"), "{e}")
            }
            (ParityMode::Reference, Ok(v)) => assert_eq!(v, Value::Int(1)),
            (m, other) => panic!("{m:?}: {other:?}"),
        }
    }
}

/// Lane IMPL-COMBAT-AWARENESS-WIRING: `adopt` preloads `AIClass.AIDef` (and its behavior providers) while leaving
/// `AIComponent.AIDef == None` (per `NATIVE_AI_CLEAR_STATE.md` §1.6: shared cooked `AIDef` is never bound onto
/// `AIComponent.AIDef` at spawn), and binds `AIComponent.MyWillowMind` + `AIComponent.TargetingDef` with logged
/// `harness input:` lines in `ParityMode::Off`, while leaving `ParityMode::Reference` completely untouched.
#[test]
fn adopt_preloads_ai_def_and_binds_targeting_def_in_off_only() {
    use std::sync::atomic::{AtomicU32, Ordering};
    use ow_attr::AttributeSystem;
    use ow_defs::DefStore;
    use ow_defs::identity::IdentityPolicy;
    use ow_object::heap::ObjectSpace;
    use ow_package::testkit::ints;
    use ow_package::testkit::script::{Asm, FunctionSpec, Param, ScriptToy};

    static NEXT: AtomicU32 = AtomicU32::new(0);
    const SCRIPT: u32 = 0x1 | 0x2 | 0x20000;
    let empty_script = |t: &mut ScriptToy, owner: i32, name: &str, params: &[Param]| {
        t.function(owner, name, params, None, &[], &FunctionSpec::new(SCRIPT, name), |_| {
            let mut a = Asm::new();
            a.stmt().return_nothing();
            a.end();
            Some(a)
        });
    };

    let mut w = ScriptToy::with_imports(&["Class", "Function", "ObjectProperty", "ByteProperty", "IntProperty"]);
    let obj = w.class("Object", 0);
    let actor = w.class("Actor", obj);
    w.prop("Byte", actor, "Role", 0, 0);
    w.prop("Object", actor, "WorldInfo", 0, obj);
    let pawn_cls = w.class("WillowAIPawn", actor);
    w.prop("Int", pawn_cls, "ExpLevel", 0, 0);
    w.prop("Int", pawn_cls, "GameStage", 0, 0);
    w.prop("Object", pawn_cls, "AIClass", 0, obj);
    w.prop("Object", pawn_cls, "Controller", 0, obj);
    w.prop("Object", pawn_cls, "MyWillowMind", 0, obj);
    let pool_params = [
        Param { type_ref: obj, ..Param::new("Object", "Def") },
        Param { type_ref: obj, ..Param::new("Object", "Mgr") },
    ];
    empty_script(&mut w, pawn_cls, "SetHealthResourcePoolDefinition", &pool_params);
    let mind_cls = w.class("WillowMind", actor);
    w.prop("Object", mind_cls, "AIClass", 0, obj);
    w.prop("Object", mind_cls, "Pawn", 0, obj);
    w.prop("Object", mind_cls, "AIComponent", 0, obj);
    w.prop("Object", mind_cls, "MyWillowPawn", 0, obj);
    w.prop("Object", mind_cls, "CharacterClass", 0, obj);
    w.prop("Object", mind_cls, "ResourcePoolManager", 0, obj);
    empty_script(&mut w, mind_cls, "InitializeCharacterClass", &[]);
    let comp_cls = w.class("WillowAIComponent", obj);
    w.prop("Object", comp_cls, "MyWillowMind", 0, obj);
    w.prop("Object", comp_cls, "AIDef", 0, obj);
    w.prop("Object", comp_cls, "TargetingDef", 0, obj);
    let ai_class_def = w.class("AIClassDefinition", obj);
    w.prop("Object", ai_class_def, "HealthPoolDefinition", 0, obj);
    w.prop("Object", ai_class_def, "AIDef", 0, obj);
    let ai_def_cls = w.class("WillowAIDefinition", obj);
    w.prop("Object", ai_def_cls, "TargetingDef", 0, obj);
    w.prop("Object", ai_def_cls, "BehaviorProviderDefinition", 0, obj);
    w.prop("Object", ai_def_cls, "AIBehaviorProviderDefinition", 0, obj);
    let targeting_cls = w.class("TargetingDefinition", obj);
    let provider_cls = w.class("AIBehaviorProviderDefinition", obj);
    let hp_def_cls = w.class("ResourcePoolDefinition", obj);
    let _ = (targeting_cls, provider_cls, hp_def_cls);
    let wg_bytes = w.p.build();

    let mut d = ScriptToy::with_imports(&["Class"]);
    let wg_pkg = d.p.add_import("Core", "Package", 0, "WillowGame");
    let ai_class_imp = d.p.add_import("Core", "Class", wg_pkg, "AIClassDefinition");
    let ai_def_imp = d.p.add_import("Core", "Class", wg_pkg, "WillowAIDefinition");
    let tgt_imp = d.p.add_import("Core", "Class", wg_pkg, "TargetingDefinition");
    let prov_imp = d.p.add_import("Core", "Class", wg_pkg, "AIBehaviorProviderDefinition");
    let hp_imp = d.p.add_import("Core", "Class", wg_pkg, "ResourcePoolDefinition");
    let mut empty = ints(&[0]);
    empty.extend_from_slice(&d.none);
    let hp_exp = d.p.add_export(hp_imp, "HP_Toy", empty.clone());
    let tgt_exp = d.p.add_export(tgt_imp, "Targeting_Toy", empty.clone());
    let prov_exp = d.p.add_export(prov_imp, "BehaviorProvider_Toy", empty.clone());
    let ai_prov_exp = d.p.add_export(prov_imp, "AIBehaviorProvider_Toy", empty);
    let mut aidef_body = ints(&[0]);
    aidef_body.extend(d.p.tag("TargetingDef", "ObjectProperty", &ints(&[tgt_exp])));
    aidef_body.extend(d.p.tag("BehaviorProviderDefinition", "ObjectProperty", &ints(&[prov_exp])));
    aidef_body.extend(d.p.tag(
        "AIBehaviorProviderDefinition",
        "ObjectProperty",
        &ints(&[ai_prov_exp]),
    ));
    aidef_body.extend_from_slice(&d.none);
    let aidef_exp = d.p.add_export(ai_def_imp, "AIDef_Toy", aidef_body);
    let mut cls_body = ints(&[0]);
    cls_body.extend(d.p.tag("HealthPoolDefinition", "ObjectProperty", &ints(&[hp_exp])));
    cls_body.extend(d.p.tag("AIDef", "ObjectProperty", &ints(&[aidef_exp])));
    cls_body.extend_from_slice(&d.none);
    d.p.add_export(ai_class_imp, "CharClass_Toy", cls_body);
    let defs_bytes = d.p.build();

    for mode in [ParityMode::Off, ParityMode::Reference] {
        let dir = std::env::temp_dir().join(format!(
            "ow-combat-adopt-aidef-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let files: [(&str, &[u8]); 2] = [("WillowGame.upk", &wg_bytes), ("GD_ToyAI.upk", &defs_bytes)];
        let store = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, mode).unwrap();
        let mut vm = Vm::new(ObjectSpace::new(), store, Rc::new(AttributeSystem::new_empty()), mode);
        vm.add_service(CombatState::default()).unwrap();
        let pawn_id = vm.find_class("WillowGame.WillowAIPawn").unwrap();
        let pawn = vm
            .space
            .alloc(pawn_id, "ToyAI", None, ow_object::heap::Origin::Runtime)
            .unwrap();
        let ai_cls_path = ow_core::ObjectPath::parse("GD_ToyAI.CharClass_Toy").unwrap();
        let ai_cls_obj = vm.defs.find(&mut vm.space, &ai_cls_path).unwrap().unwrap();
        access::set(&mut vm, pawn, "AIClass", Value::Object(Some(ai_cls_obj))).unwrap();

        let enemy = adopt(&mut vm, pawn, 4, 4).unwrap();
        let comp = access::object(&mut vm, enemy.mind, "AIComponent").unwrap().unwrap();
        let back_mind = access::object(&mut vm, comp, "MyWillowMind").unwrap();
        let aidef = access::object(&mut vm, comp, "AIDef").unwrap();
        let targeting = access::object(&mut vm, comp, "TargetingDef").unwrap();
        let raw_obj = |vm: &Vm, o: ObjRef, name: &str| -> Option<ObjRef> {
            let cls = vm.space.heap.get(o).unwrap().class;
            let p = vm.space.prop(cls, name).unwrap();
            match vm.space.read(o, ow_object::ids::PropAddr::scalar(p)).unwrap() {
                Value::Object(r) => *r,
                _ => None,
            }
        };
        match mode {
            ParityMode::Off => {
                assert_eq!(
                    back_mind,
                    Some(enemy.mind),
                    "Off adopt binds AIComponent.MyWillowMind reverse link for GetThreatLevel"
                );
                assert_eq!(
                    aidef, None,
                    "Off adopt leaves AIComponent.AIDef None (shared cooked asset is not bound at spawn, NATIVE_AI_CLEAR_STATE.md §1.6)"
                );
                let raw_aidef = raw_obj(&vm, ai_cls_obj, "AIDef").expect("AIClass.AIDef handle");
                let targeting = targeting.expect("Off binds AIComponent.TargetingDef");
                let prov = raw_obj(&vm, raw_aidef, "BehaviorProviderDefinition")
                    .expect("AIDef.BehaviorProviderDefinition set");
                let ai_prov = raw_obj(&vm, raw_aidef, "AIBehaviorProviderDefinition")
                    .expect("AIDef.AIBehaviorProviderDefinition set");
                assert!(!vm.defs.is_unloaded(&vm.space, raw_aidef), "AIClass.AIDef preloaded in Off");
                assert!(!vm.defs.is_unloaded(&vm.space, targeting), "TargetingDef loaded");
                assert!(
                    !vm.defs.is_unloaded(&vm.space, prov),
                    "BehaviorProviderDefinition preloaded in Off"
                );
                assert!(
                    !vm.defs.is_unloaded(&vm.space, ai_prov),
                    "AIBehaviorProviderDefinition preloaded in Off"
                );
                assert!(
                    vm.log.iter().any(|l| l.contains("adopt preloaded AIClass.AIDef")),
                    "logs AIClass.AIDef preload: {:?}",
                    vm.log
                );
                assert!(
                    vm.log.iter().any(|l| l.contains("adopt bound AIComponent.TargetingDef")),
                    "logs TargetingDef binding: {:?}",
                    vm.log
                );
                assert!(
                    vm.log
                        .iter()
                        .any(|l| l.contains("adopt preloaded AIDef.BehaviorProviderDefinition")),
                    "logs BehaviorProviderDefinition preload: {:?}",
                    vm.log
                );
                assert!(
                    vm.log
                        .iter()
                        .any(|l| l.contains("adopt preloaded AIDef.AIBehaviorProviderDefinition")),
                    "logs AIBehaviorProviderDefinition preload: {:?}",
                    vm.log
                );
            }
            ParityMode::Reference => {
                assert_eq!(back_mind, None, "Reference leaves AIComponent.MyWillowMind None");
                assert_eq!(aidef, None, "Reference leaves AIComponent.AIDef None");
                assert_eq!(targeting, None, "Reference leaves AIComponent.TargetingDef None");
                let raw_aidef = raw_obj(&vm, ai_cls_obj, "AIDef").expect("AIClass.AIDef handle");
                assert!(
                    vm.defs.is_unloaded(&vm.space, raw_aidef),
                    "Reference leaves AIDef (and its providers) unloaded"
                );
                assert!(!vm.log.iter().any(|l| l.contains("adopt bound AIComponent.")));
                assert!(!vm.log.iter().any(|l| l.contains("adopt preloaded AIClass.AIDef")));
                assert!(!vm.log.iter().any(|l| l.contains("adopt preloaded AIDef.")));
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// PR #909 r1 MED 6: optional Off definition loads (`AIClass.AIDef` / `TargetingDef` / providers) run BEFORE
/// `harness_join_controller`, so a failed definition load never leaves an orphan controller in `WorldInfo.ControllerList`.
#[test]
fn adopt_off_failed_aidef_load_does_not_leave_orphan_controller() {
    use std::sync::atomic::{AtomicU32, Ordering};
    use ow_attr::registry::AttributeSystem;
    use ow_core::ObjectPath;
    use ow_defs::DefStore;
    use ow_defs::identity::IdentityPolicy;
    use ow_object::heap::{ObjectSpace, Origin};
    use ow_package::testkit::ints;
    use ow_package::testkit::script::{Asm, FunctionSpec, Param, ScriptToy};
    use ow_world::actors::Actors;

    static NEXT: AtomicU32 = AtomicU32::new(0);
    const SCRIPT: u32 = 0x1 | 0x2 | 0x20000;
    let empty_script = |t: &mut ScriptToy, owner: i32, name: &str, params: &[Param]| {
        t.function(owner, name, params, None, &[], &FunctionSpec::new(SCRIPT, name), |_| {
            let mut a = Asm::new();
            a.stmt().return_nothing();
            a.end();
            Some(a)
        });
    };

    let mut w = ScriptToy::with_imports(&["Class", "Function", "ObjectProperty", "ByteProperty", "IntProperty", "BoolProperty"]);
    let obj = w.class("Object", 0);
    let actor = w.class("Actor", obj);
    w.prop("Byte", actor, "Role", 0, 0);
    w.prop("Object", actor, "WorldInfo", 0, obj);
    w.prop("Bool", actor, "bDeleteMe", 0, 0);
    let wi_cls = w.class("WorldInfo", actor);
    w.prop("Object", wi_cls, "ControllerList", 0, obj);
    let pawn_cls = w.class("WillowAIPawn", actor);
    w.prop("Int", pawn_cls, "ExpLevel", 0, 0);
    w.prop("Int", pawn_cls, "GameStage", 0, 0);
    w.prop("Object", pawn_cls, "AIClass", 0, obj);
    w.prop("Object", pawn_cls, "Controller", 0, obj);
    w.prop("Object", pawn_cls, "MyWillowMind", 0, obj);
    let mind_cls = w.class("WillowMind", actor);
    w.prop("Object", mind_cls, "NextController", 0, obj);
    w.prop("Object", mind_cls, "AIClass", 0, obj);
    w.prop("Object", mind_cls, "Pawn", 0, obj);
    w.prop("Object", mind_cls, "AIComponent", 0, obj);
    w.prop("Object", mind_cls, "MyWillowPawn", 0, obj);
    w.prop("Object", mind_cls, "CharacterClass", 0, obj);
    empty_script(&mut w, mind_cls, "InitializeCharacterClass", &[]);
    let comp_cls = w.class("WillowAIComponent", obj);
    w.prop("Object", comp_cls, "MyWillowMind", 0, obj);
    w.prop("Object", comp_cls, "AIDef", 0, obj);
    let ai_class_def = w.class("AIClassDefinition", obj);
    w.prop("Object", ai_class_def, "HealthPoolDefinition", 0, obj);
    w.prop("Object", ai_class_def, "AIDef", 0, obj);
    let ai_def_cls = w.class("WillowAIDefinition", obj);
    let hp_def_cls = w.class("ResourcePoolDefinition", obj);

    let none = w.none;
    let mut empty = ints(&[0]);
    empty.extend_from_slice(&none);
    let hp_exp = w.p.add_export(hp_def_cls, "HP_0", empty.clone());
    let good_aidef_exp = w.p.add_export(ai_def_cls, "AIDef_Good", empty);
    // Cut short without the None terminator so `DefStore::ensure_loaded` fails when `adopt` loads it.
    let broken_aidef_exp = w.p.add_export(ai_def_cls, "AIDef_Broken", ints(&[0]));
    let mut broken_cls_bytes = ints(&[0]);
    broken_cls_bytes.extend(w.p.object_tag("HealthPoolDefinition", hp_exp));
    broken_cls_bytes.extend(w.p.object_tag("AIDef", broken_aidef_exp));
    broken_cls_bytes.extend_from_slice(&none);
    w.p.add_export(ai_class_def, "BrokenAIClass", broken_cls_bytes);
    let mut good_cls_bytes = ints(&[0]);
    good_cls_bytes.extend(w.p.object_tag("HealthPoolDefinition", hp_exp));
    good_cls_bytes.extend(w.p.object_tag("AIDef", good_aidef_exp));
    good_cls_bytes.extend_from_slice(&none);
    w.p.add_export(ai_class_def, "GoodAIClass", good_cls_bytes);
    let wg_bytes = w.p.build();

    let dir = std::env::temp_dir().join(format!(
        "ow-combat-adopt-orphan-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let files: [(&str, &[u8]); 1] = [("WillowGame.upk", &wg_bytes)];
    let store = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), store, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let actor_id = vm.find_class("WillowGame.Actor").unwrap();
    let wi_id = vm.find_class("WillowGame.WorldInfo").unwrap();
    let world_info = vm.space.alloc(wi_id, "WorldInfo_0", None, Origin::Runtime).unwrap();
    let actors = vm.add_service(Actors::new(actor_id)).unwrap();
    actors.borrow_mut().place_world_info(world_info).unwrap();
    let cs = vm.add_service(CombatState::default()).unwrap();
    cs.borrow_mut().world = Some(world_info);

    let pawn_id = vm.find_class("WillowGame.WillowAIPawn").unwrap();
    let broken_pawn = vm.space.alloc(pawn_id, "ToyAI_Broken", None, Origin::Runtime).unwrap();
    let broken_cls = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("WillowGame.BrokenAIClass").unwrap())
        .unwrap()
        .unwrap();
    access::set(&mut vm, broken_pawn, "AIClass", Value::Object(Some(broken_cls))).unwrap();

    let err = adopt(&mut vm, broken_pawn, 4, 4).unwrap_err();
    assert!(
        matches!(err, VmError::Def(_)),
        "expected failed AIDef load error, got {err:?}"
    );
    assert_eq!(
        access::object(&mut vm, world_info, "ControllerList").unwrap(),
        None,
        "failed AIDef load must not leave an orphan WillowMind in WorldInfo.ControllerList"
    );

    // Control: a valid AIDef joins WorldInfo.ControllerList in this exact fixture.
    let good_pawn = vm.space.alloc(pawn_id, "ToyAI_Good", None, Origin::Runtime).unwrap();
    let good_cls = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("WillowGame.GoodAIClass").unwrap())
        .unwrap()
        .unwrap();
    access::set(&mut vm, good_pawn, "AIClass", Value::Object(Some(good_cls))).unwrap();
    let enemy = adopt(&mut vm, good_pawn, 4, 4).unwrap();
    assert_eq!(
        access::object(&mut vm, world_info, "ControllerList").unwrap(),
        Some(enemy.mind),
        "valid AIDef must join WorldInfo.ControllerList"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// PR #909 r2 MED 4: if `WillowAIComponent.MyWillowMind` or `WillowAIComponent.TargetingDef` has a destination slot
/// that rejects the value, `adopt` must fail via `Heap::check_write_in` BEFORE joining `WorldInfo.ControllerList`
/// so no orphan `WillowMind` is left in `ControllerList`.
#[test]
fn adopt_rejected_component_binding_does_not_leave_orphan_controller() {
    use std::sync::atomic::{AtomicU32, Ordering};
    use ow_attr::registry::AttributeSystem;
    use ow_core::ObjectPath;
    use ow_defs::DefStore;
    use ow_defs::identity::IdentityPolicy;
    use ow_object::heap::{ObjectSpace, Origin};
    use ow_package::testkit::ints;
    use ow_package::testkit::script::{Asm, FunctionSpec, Param, ScriptToy};
    use ow_world::actors::Actors;

    static NEXT: AtomicU32 = AtomicU32::new(0);
    const SCRIPT: u32 = 0x1 | 0x2 | 0x20000;
    let empty_script = |t: &mut ScriptToy, owner: i32, name: &str, params: &[Param]| {
        t.function(owner, name, params, None, &[], &FunctionSpec::new(SCRIPT, name), |_| {
            let mut a = Asm::new();
            a.stmt().return_nothing();
            a.end();
            Some(a)
        });
    };

    for bad_field in ["MyWillowMind", "TargetingDef"] {
        let mut w = ScriptToy::with_imports(&["Class", "Function", "ObjectProperty", "ByteProperty", "IntProperty", "BoolProperty"]);
        let obj = w.class("Object", 0);
        let actor = w.class("Actor", obj);
        w.prop("Byte", actor, "Role", 0, 0);
        w.prop("Object", actor, "WorldInfo", 0, obj);
        w.prop("Bool", actor, "bDeleteMe", 0, 0);
        let wi_cls = w.class("WorldInfo", actor);
        w.prop("Object", wi_cls, "ControllerList", 0, obj);
        let pawn_cls = w.class("WillowAIPawn", actor);
        w.prop("Int", pawn_cls, "ExpLevel", 0, 0);
        w.prop("Int", pawn_cls, "GameStage", 0, 0);
        w.prop("Object", pawn_cls, "AIClass", 0, obj);
        w.prop("Object", pawn_cls, "Controller", 0, obj);
        w.prop("Object", pawn_cls, "MyWillowMind", 0, obj);
        let mind_cls = w.class("WillowMind", actor);
        w.prop("Object", mind_cls, "NextController", 0, obj);
        w.prop("Object", mind_cls, "AIClass", 0, obj);
        w.prop("Object", mind_cls, "Pawn", 0, obj);
        w.prop("Object", mind_cls, "AIComponent", 0, obj);
        w.prop("Object", mind_cls, "MyWillowPawn", 0, obj);
        w.prop("Object", mind_cls, "CharacterClass", 0, obj);
        empty_script(&mut w, mind_cls, "InitializeCharacterClass", &[]);
        let comp_cls = w.class("WillowAIComponent", obj);
        if bad_field == "MyWillowMind" {
            // Wrong kind (Int) so MyWillowMind rejects Value::Object(Some(mind)).
            w.prop("Int", comp_cls, "MyWillowMind", 0, 0);
            w.prop("Object", comp_cls, "TargetingDef", 0, obj);
        } else {
            w.prop("Object", comp_cls, "MyWillowMind", 0, obj);
            // Wrong kind (Int) so TargetingDef rejects Value::Object(Some(targeting)).
            w.prop("Int", comp_cls, "TargetingDef", 0, 0);
        }
        w.prop("Object", comp_cls, "AIDef", 0, obj);
        let ai_class_def = w.class("AIClassDefinition", obj);
        w.prop("Object", ai_class_def, "HealthPoolDefinition", 0, obj);
        w.prop("Object", ai_class_def, "AIDef", 0, obj);
        let ai_def_cls = w.class("WillowAIDefinition", obj);
        w.prop("Object", ai_def_cls, "TargetingDef", 0, obj);
        let targeting_cls = w.class("AITargetingDefinition", obj);
        let hp_def_cls = w.class("ResourcePoolDefinition", obj);

        let none = w.none;
        let mut empty = ints(&[0]);
        empty.extend_from_slice(&none);
        let hp_exp = w.p.add_export(hp_def_cls, "HP_0", empty.clone());
        let tgt_exp = w.p.add_export(targeting_cls, "Tgt_0", empty);
        let mut aidef_bytes = ints(&[0]);
        aidef_bytes.extend(w.p.object_tag("TargetingDef", tgt_exp));
        aidef_bytes.extend_from_slice(&none);
        let aidef_exp = w.p.add_export(ai_def_cls, "AIDef_0", aidef_bytes);
        let mut cls_bytes = ints(&[0]);
        cls_bytes.extend(w.p.object_tag("HealthPoolDefinition", hp_exp));
        cls_bytes.extend(w.p.object_tag("AIDef", aidef_exp));
        cls_bytes.extend_from_slice(&none);
        w.p.add_export(ai_class_def, "GoodAIClass", cls_bytes);
        let wg_bytes = w.p.build();

        let dir = std::env::temp_dir().join(format!(
            "ow-combat-adopt-slot-{}-{}-{}",
            bad_field,
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let files: [(&str, &[u8]); 1] = [("WillowGame.upk", &wg_bytes)];
        let store = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
        let mut vm = Vm::new(ObjectSpace::new(), store, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
        let actor_id = vm.find_class("WillowGame.Actor").unwrap();
        let wi_id = vm.find_class("WillowGame.WorldInfo").unwrap();
        let world_info = vm.space.alloc(wi_id, "WorldInfo_0", None, Origin::Runtime).unwrap();
        let actors = vm.add_service(Actors::new(actor_id)).unwrap();
        actors.borrow_mut().place_world_info(world_info).unwrap();
        let cs = vm.add_service(CombatState::default()).unwrap();
        cs.borrow_mut().world = Some(world_info);

        let pawn_id = vm.find_class("WillowGame.WillowAIPawn").unwrap();
        let pawn = vm.space.alloc(pawn_id, "ToyAI_BadSlot", None, Origin::Runtime).unwrap();
        let good_cls = vm
            .defs
            .find(&mut vm.space, &ObjectPath::parse("WillowGame.GoodAIClass").unwrap())
            .unwrap()
            .unwrap();
        access::set(&mut vm, pawn, "AIClass", Value::Object(Some(good_cls))).unwrap();

        let err = adopt(&mut vm, pawn, 4, 4).unwrap_err();
        assert!(
            matches!(err, VmError::Heap(_)),
            "{bad_field}: expected rejected destination slot Heap error, got {err:?}"
        );
        assert_eq!(
            access::object(&mut vm, world_info, "ControllerList").unwrap(),
            None,
            "{bad_field}: rejected component assignment must not leave an orphan WillowMind in ControllerList"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
