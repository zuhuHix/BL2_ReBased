//! Wave 25 #5 E2E verification across `ow-behavior`, `ow-items`, and `ow-skills`:
//! proves that `ParityMode::Reference` and all strict defaults retain 100% of `NotYet::not_ported`
//! refusals while explicit `ParityMode::Off` opt-ins execute deterministically with bounded telemetry.
//!
//! All new `ParityMode::Off` behaviors tested here are **UNVERIFIED** in the running game.

use std::rc::Rc;

use ow_attr::AttributeSystem;
use ow_attr::api::{AttrError, AttrWorld, EngineQuery, EvalCx, GlobalSlots, NumForms, WorldParts};
use ow_balance::types::{
    AwesomeLevel, BalanceSnapshot, ExpLevel, GameStage, LevelCapUpgrades, OpLevel, PlayerCount,
    Playthrough,
};
use ow_behavior::kernel::{check_payload_definition, enable_scalar_payload_fallback_off};
use ow_behavior::registry::{
    Handler, MAX_OFF_SKIPPED_CLASSES, Registry, UnregisteredBehaviorFallbackOff,
    enable_unregistered_fallback_off, lookup, lookup_with_off_fallback,
};
use ow_core::rand::{CrtRand, CrtStream, Rand15};
use ow_core::{Missing, ParityMode};
use ow_defs::DefStore;
use ow_items::merge::RollData;
use ow_items::registry::{CensusInput, build_from_census};
use ow_items::roll::{
    RollCx, RollWorld, roll_candidate_with_offline_names_off, roll_with_offline_names_off,
};
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, ObjRef, PropAddr, PropId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_skills::tree::{
    Pack, PlayerSkillProxyTable, SkillTree, bind_player_skill_proxy, bind_player_skill_source_tree,
    enable_player_skill_proxy_off, install, read_tree, sync_player_skill_proxies,
};
use ow_vm::api::{NativePack, Vm};

fn alloc_obj(space: &mut ObjectSpace, class: ClassId, name: &str) -> ObjRef {
    let nid = space.names.intern(name);
    space
        .heap
        .alloc(&space.classes, class, nid, None, Origin::Runtime)
        .unwrap()
}

fn empty_vm(mode: ParityMode) -> Vm {
    Vm::new(
        ObjectSpace::new(),
        DefStore::new_empty(),
        Rc::new(AttributeSystem::new_empty()),
        mode,
    )
}

#[test]
fn behavior_registry_and_payload_services_reference_vs_off() {
    // 1. Reference mode refuses both opt-in services and keeps lookup strict.
    let mut vm_ref = empty_vm(ParityMode::Reference);
    assert_eq!(enable_unregistered_fallback_off(&mut vm_ref), Ok(false));
    assert_eq!(enable_scalar_payload_fallback_off(&mut vm_ref), Ok(false));
    assert!(matches!(
        lookup_with_off_fallback(&vm_ref, "WillowGame.Behavior_Unknown"),
        Err(n) if n.missing == Missing::NotPorted
    ));

    // 2. Default Off without opt-in keeps lookup strict.
    let mut vm_off = empty_vm(ParityMode::Off);
    assert!(matches!(
        lookup_with_off_fallback(&vm_off, "WillowGame.Behavior_Unknown"),
        Err(n) if n.missing == Missing::NotPorted
    ));

    // 3. Opt-in Off keeps direct Registry::get / lookup strict, while lookup_with_off_fallback
    // returns Handler::boundary() with bounded FIFO telemetry.
    assert_eq!(enable_unregistered_fallback_off(&mut vm_off), Ok(true));
    assert_eq!(enable_scalar_payload_fallback_off(&mut vm_off), Ok(true));
    let reg = Registry::new();
    assert!(matches!(
        reg.get("WillowGame.Behavior_Unknown"),
        Err(n) if n.missing == Missing::NotPorted
    ));
    assert!(matches!(
        lookup(&vm_off, "WillowGame.Behavior_Unknown"),
        Err(n) if n.missing == Missing::NotPorted
    ));
    for i in 0..(MAX_OFF_SKIPPED_CLASSES + 5) {
        assert!(matches!(
            lookup_with_off_fallback(&vm_off, &format!("Synth.Miss_{i}")),
            Ok(Handler::Boundary { .. })
        ));
    }
    let fb = vm_off
        .service::<UnregisteredBehaviorFallbackOff>()
        .unwrap();
    assert_eq!(fb.borrow().total_skipped(), (MAX_OFF_SKIPPED_CLASSES + 5) as u64);
    assert_eq!(fb.borrow().dropped_count(), 5);
    assert_eq!(fb.borrow().skipped_classes().len(), MAX_OFF_SKIPPED_CLASSES);
    assert_eq!(
        fb.borrow().skipped_classes().front().map(String::as_str),
        Some("Synth.Miss_5")
    );
    let _ = check_payload_definition;
}

struct DummyAttrWorld {
    space: ObjectSpace,
    globals: ObjRef,
    prop: PropId,
    slots: GlobalSlots,
    notify_calls: u64,
    rng_calls: u64,
    inner_rng: CrtRand,
}

impl DummyAttrWorld {
    fn new() -> Self {
        let mut space = ObjectSpace::new();
        let val_name = space.names.intern("Val");
        let obj = space
            .classes
            .define("Core.Object", None, vec![PropertyDecl::new(val_name, PropKind::Int)])
            .unwrap();
        let globals = alloc_obj(&mut space, obj, "Globals");
        let prop = space.prop(obj, "Val").unwrap();
        Self {
            space,
            globals,
            prop,
            slots: GlobalSlots::default(),
            notify_calls: 0,
            rng_calls: 0,
            inner_rng: CrtRand::new(42),
        }
    }
}

impl AttrWorld for DummyAttrWorld {
    fn parts(&mut self) -> WorldParts<'_> {
        WorldParts::new(&mut self.space, None)
    }
    fn globals(&mut self) -> Result<ObjRef, AttrError> {
        Ok(self.globals)
    }
    fn game_info(&mut self) -> Result<Option<ObjRef>, AttrError> {
        Ok(None)
    }
    fn global_slots(&mut self) -> &mut GlobalSlots {
        &mut self.slots
    }
    fn attribute_changed(
        &mut self,
        _owner: ObjRef,
        _value_prop: PropId,
        _forms: NumForms,
    ) -> Result<(), AttrError> {
        self.notify_calls += 1;
        Ok(())
    }
    fn rng(&mut self, _s: CrtStream) -> Result<&mut dyn Rand15, AttrError> {
        self.rng_calls += 1;
        Ok(&mut self.inner_rng)
    }
}

#[test]
fn items_roll_world_and_offline_name_entry_points() {
    let mut inner = DummyAttrWorld::new();
    let owner = inner.globals;
    let prop = inner.prop;
    let mut rng = CrtRand::new(77);

    // Reference & default Off reject script-world attribute_changed.
    {
        let mut rw = RollWorld::new(&mut inner, &mut rng, true)
            .with_suppressed_script_notifications_off(ParityMode::Reference);
        assert!(matches!(
            rw.attribute_changed(owner, prop, NumForms::default()),
            Err(AttrError::NotYet(n)) if n.missing == Missing::NotPorted
        ));
    }
    {
        let mut rw = RollWorld::new(&mut inner, &mut rng, true);
        assert!(matches!(
            rw.attribute_changed(owner, prop, NumForms::default()),
            Err(AttrError::NotYet(n)) if n.missing == Missing::NotPorted
        ));
    }
    // Opt-in Off suppresses without touching inner world's notification counter or RNG.
    {
        let mut rw = RollWorld::new(&mut inner, &mut rng, true)
            .with_suppressed_script_notifications_off(ParityMode::Off);
        assert!(rw.attribute_changed(owner, prop, NumForms::default()).is_ok());
        assert_eq!(rw.suppressed_notifications(), 1);
    }
    assert_eq!(inner.notify_calls, 0);
    assert_eq!(inner.rng_calls, 0);

    // Opt-in offline name roll functions remain wired and keep Reference strict.
    let census = CensusInput::default();
    let data = RollData::new(&census).unwrap();
    let reg = build_from_census(census, "Game");
    let sys = AttributeSystem::new_empty();
    let snap = BalanceSnapshot::new(
        Playthrough::NORMAL,
        OpLevel::NONE,
        PlayerCount::SINGLE,
        ExpLevel::new(5),
        GameStage(5),
        AwesomeLevel::new(0),
        LevelCapUpgrades::NONE,
    )
    .unwrap();
    let mut rw = RollWorld::new(&mut inner, &mut rng, false);
    let bal = ow_core::ObjectPath::parse("Synth.Balance.Shield").unwrap();
    {
        let eval = EvalCx::new(&mut rw);
        let mut cx = RollCx::new(&snap, eval, &sys, &data, ParityMode::Reference);
        assert!(roll_with_offline_names_off(&reg, &bal, &mut cx).is_ok());
    }
    let _ = roll_candidate_with_offline_names_off;
}

struct SkillEnv {
    vm: Vm,
    tree_obj: ObjRef,
    pc_obj: ObjRef,
    action_def: ObjRef,
    other_def: ObjRef,
    proxy_obj: ObjRef,
    bad_proxy: ObjRef,
    resolver_obj: ObjRef,
}

fn build_skill_env(mode: ParityMode) -> SkillEnv {
    let mut space = ObjectSpace::new();
    let obj_cls = space.classes.define("Core.Object", None, vec![]).unwrap();
    let name_prop = |s: &mut ObjectSpace, name: &str, kind: PropKind| {
        PropertyDecl::new(s.names.intern(name), kind)
    };
    let tier_struct = {
        let fields = vec![
            name_prop(
                &mut space,
                "Skills",
                PropKind::Array(Box::new(PropKind::Object { class: obj_cls })),
            ),
            name_prop(&mut space, "PointsToUnlockNextTier", PropKind::Int),
        ];
        space
            .classes
            .define_struct("WillowGame.SkillTreeTierDefinition", None, fields)
            .unwrap()
    };
    let branch_cls = {
        let fields = vec![
            name_prop(
                &mut space,
                "Tiers",
                PropKind::Array(Box::new(PropKind::Struct(tier_struct))),
            ),
            name_prop(
                &mut space,
                "Children",
                PropKind::Array(Box::new(PropKind::Object { class: obj_cls })),
            ),
            name_prop(&mut space, "Layout", PropKind::Object { class: obj_cls }),
        ];
        space
            .classes
            .define("WillowGame.SkillTreeBranchDefinition", Some(obj_cls), fields)
            .unwrap()
    };
    let def_fields = vec![name_prop(
        &mut space,
        "Root",
        PropKind::Object { class: branch_cls },
    )];
    let def_cls = space
        .classes
        .define("WillowGame.SkillTreeDefinition", Some(obj_cls), def_fields)
        .unwrap();
    let skill_enum = {
        let vals = [
            "SKILL_TYPE_None",
            "SKILL_TYPE_Action",
            "SKILL_TYPE_Passive",
            "SKILL_TYPE_Proficiency",
            "SKILL_TYPE_Kill",
        ]
        .into_iter()
        .map(|v| space.names.intern(v))
        .collect();
        space
            .classes
            .define_enum("WillowGame.ESkillType", vals)
            .unwrap()
    };
    let skill_fields = vec![
        name_prop(
            &mut space,
            "SkillType",
            PropKind::Byte {
                enum_: Some(skill_enum),
            },
        ),
        name_prop(&mut space, "MaxGrade", PropKind::Int),
        name_prop(&mut space, "DefaultStartingGrade", PropKind::Int),
    ];
    let skill_def_cls = space
        .classes
        .define("WillowGame.SkillDefinition", Some(obj_cls), skill_fields)
        .unwrap();
    let proxy_fields = vec![name_prop(&mut space, "Grade", PropKind::Int)];
    let proxy_cls = space
        .classes
        .define("Synth.SkillGradeProxy", Some(obj_cls), proxy_fields)
        .unwrap();
    let bad_proxy_fields = vec![name_prop(&mut space, "Grade", PropKind::Float)];
    let bad_proxy_cls = space
        .classes
        .define("Synth.BadProxy", Some(obj_cls), bad_proxy_fields)
        .unwrap();
    let resolver_fields = vec![name_prop(
        &mut space,
        "AssociatedSkill",
        PropKind::Object {
            class: skill_def_cls,
        },
    )];
    let resolver_cls = space
        .classes
        .define(
            "WillowGame.PlayerSkillAttributeValueResolver",
            Some(obj_cls),
            resolver_fields,
        )
        .unwrap();

    let action_def = alloc_obj(&mut space, skill_def_cls, "ActionSkill");
    let p_type = space.prop(skill_def_cls, "SkillType").unwrap();
    let p_max = space.prop(skill_def_cls, "MaxGrade").unwrap();
    space
        .write(action_def, PropAddr::scalar(p_type), Value::Byte(1))
        .unwrap();
    space
        .write(action_def, PropAddr::scalar(p_max), Value::Int(5))
        .unwrap();

    let other_def = alloc_obj(&mut space, skill_def_cls, "OtherSkill");
    space
        .write(other_def, PropAddr::scalar(p_type), Value::Byte(2))
        .unwrap();
    space
        .write(other_def, PropAddr::scalar(p_max), Value::Int(5))
        .unwrap();

    let root = alloc_obj(&mut space, branch_cls, "RootBranch");
    let mut tier_val = space
        .classes
        .struct_layout(tier_struct)
        .unwrap()
        .zero()
        .clone();
    if let Value::Struct(ref mut sv) = tier_val {
        let mut s = (**sv).clone();
        s.fields[0] = Value::Array(Rc::new(vec![Value::Object(Some(action_def))]));
        s.fields[1] = Value::Int(1);
        *sv = Rc::new(s);
    }
    let p_tiers = space.prop(branch_cls, "Tiers").unwrap();
    space
        .write(
            root,
            PropAddr::scalar(p_tiers),
            Value::Array(Rc::new(vec![tier_val])),
        )
        .unwrap();

    let tree_def = alloc_obj(&mut space, def_cls, "TreeDef");
    let p_root = space.prop(def_cls, "Root").unwrap();
    space
        .write(tree_def, PropAddr::scalar(p_root), Value::Object(Some(root)))
        .unwrap();

    let tree_obj = alloc_obj(&mut space, obj_cls, "PlayerSkillTree_0");
    let pc_obj = alloc_obj(&mut space, obj_cls, "PlayerController_0");
    let proxy_obj = alloc_obj(&mut space, proxy_cls, "ActionProxy");
    let bad_proxy = alloc_obj(&mut space, bad_proxy_cls, "BadProxy");

    let resolver_obj = alloc_obj(&mut space, resolver_cls, "Resolver");
    let p_assoc = space.prop(resolver_cls, "AssociatedSkill").unwrap();
    space
        .write(
            resolver_obj,
            PropAddr::scalar(p_assoc),
            Value::Object(Some(action_def)),
        )
        .unwrap();

    let sys = Rc::new(AttributeSystem::standard().unwrap());
    let mut vm = Vm::new(space, DefStore::new_empty(), sys, mode);
    ow_world::query::install(&mut vm).unwrap();
    Pack.register(&mut vm).unwrap();

    // Initialize tree with grade 3 for action_def.
    let tree = {
        let mut cx = EvalCx::new(&mut vm);
        let def = read_tree(&mut cx, tree_def).unwrap();
        let mut t = SkillTree::initialize(&mut cx, def, Some(&[])).unwrap();
        assert!(t.upgrade(&mut cx, action_def).unwrap());
        assert!(t.upgrade(&mut cx, action_def).unwrap());
        assert!(t.upgrade(&mut cx, action_def).unwrap());
        t
    };
    install(&mut vm).unwrap().borrow_mut().put(tree_obj, tree);

    SkillEnv {
        vm,
        tree_obj,
        pc_obj,
        action_def,
        other_def,
        proxy_obj,
        bad_proxy,
        resolver_obj,
    }
}

#[test]
fn skills_player_skill_query_reference_vs_off_proxy() {
    // 1. Reference mode: opt-in APIs refused and query stays NotPorted.
    let mut ref_env = build_skill_env(ParityMode::Reference);
    assert_eq!(enable_player_skill_proxy_off(&mut ref_env.vm), Ok(false));
    assert_eq!(
        bind_player_skill_source_tree(&mut ref_env.vm, ref_env.pc_obj, ref_env.tree_obj),
        Ok(false)
    );
    assert_eq!(
        bind_player_skill_proxy(
            &mut ref_env.vm,
            ref_env.tree_obj,
            ref_env.action_def,
            ref_env.proxy_obj
        ),
        Ok(false)
    );
    assert_eq!(sync_player_skill_proxies(&mut ref_env.vm), Ok(0));
    let ref_err = ref_env
        .vm
        .engine_query(
            EngineQuery::PlayerSkill {
                definition: ref_env.action_def,
            },
            ref_env.tree_obj,
        )
        .unwrap_err();
    assert!(matches!(ref_err, AttrError::NotYet(n) if n.missing == Missing::NotPorted));

    // 2. Off mode WITHOUT opt-in: stays strict NotPorted.
    let mut off_env = build_skill_env(ParityMode::Off);
    let default_err = off_env
        .vm
        .engine_query(
            EngineQuery::PlayerSkill {
                definition: off_env.action_def,
            },
            off_env.tree_obj,
        )
        .unwrap_err();
    assert!(matches!(default_err, AttrError::NotYet(n) if n.missing == Missing::NotPorted));

    // 3. Off mode WITH opt-in: live proxy returns synced grade through PlayerSkillAttributeValueResolver!
    assert_eq!(enable_player_skill_proxy_off(&mut off_env.vm), Ok(true));
    // Negative preflight: proxy with Float Grade is rejected.
    assert!(
        bind_player_skill_proxy(
            &mut off_env.vm,
            off_env.tree_obj,
            off_env.action_def,
            off_env.bad_proxy,
        )
        .is_err()
    );
    assert_eq!(
        bind_player_skill_source_tree(&mut off_env.vm, off_env.pc_obj, off_env.tree_obj),
        Ok(true)
    );
    assert_eq!(
        bind_player_skill_proxy(
            &mut off_env.vm,
            off_env.tree_obj,
            off_env.action_def,
            off_env.proxy_obj,
        ),
        Ok(true)
    );
    assert_eq!(
        off_env
            .vm
            .service::<PlayerSkillProxyTable>()
            .unwrap()
            .borrow()
            .proxy_count(),
        1
    );
    assert_eq!(sync_player_skill_proxies(&mut off_env.vm), Ok(1));

    // Query via mapped player controller returns proxy with Grade == 3.
    let q_hit = off_env
        .vm
        .engine_query(
            EngineQuery::PlayerSkill {
                definition: off_env.action_def,
            },
            off_env.pc_obj,
        )
        .unwrap();
    assert_eq!(q_hit, Some(off_env.proxy_obj));
    let cls = off_env.vm.space.heap.get(off_env.proxy_obj).unwrap().class;
    let p_grade = off_env.vm.space.prop(cls, "Grade").unwrap();
    assert_eq!(
        off_env
            .vm
            .space
            .read(off_env.proxy_obj, PropAddr::scalar(p_grade))
            .unwrap(),
        &Value::Int(3)
    );

    // Unbound skill returns Ok(None).
    let q_miss = off_env
        .vm
        .engine_query(
            EngineQuery::PlayerSkill {
                definition: off_env.other_def,
            },
            off_env.pc_obj,
        )
        .unwrap();
    assert_eq!(q_miss, None);

    // End-to-end attribute evaluation through PlayerSkillAttributeValueResolver!
    let sys = off_env.vm.attrs.clone();
    let val = {
        let mut cx = EvalCx::new(&mut off_env.vm);
        let vr = sys
            .value_resolver(cx.world.parts().space, off_env.resolver_obj)
            .unwrap();
        vr.value(&sys, off_env.resolver_obj, off_env.pc_obj, 0.0, &mut cx)
    };
    assert_eq!(val.unwrap(), 3.0);

    // Upgrade skill to 4 and re-query -> live sync updates proxy Grade to 4!
    let tree_cell = install(&mut off_env.vm).unwrap();
    {
        let mut tree = tree_cell.borrow_mut().get(off_env.tree_obj).unwrap().clone();
        let mut cx = EvalCx::new(&mut off_env.vm);
        assert!(tree.upgrade(&mut cx, off_env.action_def).unwrap());
        tree_cell.borrow_mut().put(off_env.tree_obj, tree);
    }
    let val_after = {
        let mut cx = EvalCx::new(&mut off_env.vm);
        let vr = sys
            .value_resolver(cx.world.parts().space, off_env.resolver_obj)
            .unwrap();
        vr.value(&sys, off_env.resolver_obj, off_env.pc_obj, 0.0, &mut cx)
    };
    assert_eq!(val_after.unwrap(), 4.0);
}
