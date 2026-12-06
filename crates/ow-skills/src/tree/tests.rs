//! Tests of the tree rules and natives on an invented tree (AGENTS.md rule 9): a root branch holding the action skill
//! (one tier of 1 point) with two children, `A` (three tiers of 5, 5 and 1 points, a layout) and `B` (one tier of four
//! skills, no layout).

use std::rc::Rc;

use ow_attr::AttributeSystem;
use ow_core::ParityMode;
use ow_core::notyet::Missing;
use ow_defs::DefStore;
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_vm::api::{FunctionDecl, Vm};

use super::oracle::*;
use super::*;
use crate::skills::fixture::Fx;

struct T {
    fx: Fx,
    ts: crate::skills::fixture::TreeStructs,
    tree: ObjRef,
    action: ObjRef,
    a: [ObjRef; 4],
    b: [ObjRef; 4],
    branch_a: ObjRef,
    branch_b: ObjRef,
}

fn build() -> T {
    let mut fx = Fx::new();
    let ts = fx.tree_classes();
    let action = fx.skill("Pkg.Action", "Act", "SKILL_TYPE_Action", 1);
    fx.set(action, "bSubjectToGradeRules", Value::Bool(true));
    let a = [0, 1, 2, 3].map(|i| fx.skill(&format!("Pkg.A{i}"), "a", "SKILL_TYPE_Passive", 5));
    let b = [0, 1, 2, 3].map(|i| fx.skill(&format!("Pkg.B{i}"), "b", "SKILL_TYPE_Kill", 5));
    let tree = fx.obj("WillowGame.SkillTreeDefinition", "Pkg.Tree");
    let root = fx.obj("WillowGame.SkillTreeBranchDefinition", "Pkg.Root");
    let branch_a = fx.obj("WillowGame.SkillTreeBranchDefinition", "Pkg.BranchA");
    let branch_b = fx.obj("WillowGame.SkillTreeBranchDefinition", "Pkg.BranchB");
    let layout = fx.obj("WillowGame.SkillTreeBranchLayoutDefinition", "Pkg.LayoutA");
    fx.set(tree, "Root", Value::Object(Some(root)));
    let tiers = fx.array(vec![fx.tier(&ts, &[action], 1)]);
    fx.set(root, "Tiers", tiers);
    let children = fx.objects(&[branch_a, branch_b]);
    fx.set(root, "Children", children);
    let tiers = fx.array(vec![
        fx.tier(&ts, &[a[0], a[1]], 5),
        fx.tier(&ts, &[a[2]], 5),
        fx.tier(&ts, &[a[3]], 1),
    ]);
    fx.set(branch_a, "Tiers", tiers);
    fx.set(branch_a, "Layout", Value::Object(Some(layout)));
    let rows = fx.array(vec![
        fx.row(&ts, [true, false, true]),
        fx.row(&ts, [false, true, false]),
        fx.row(&ts, [false, true, false]),
    ]);
    fx.set(layout, "Tiers", rows);
    let tiers = fx.array(vec![fx.tier(&ts, &b, 5)]);
    fx.set(branch_b, "Tiers", tiers);
    T {
        fx,
        ts,
        tree,
        action,
        a,
        b,
        branch_a,
        branch_b,
    }
}

fn initialized(t: &mut T) -> SkillTree {
    let mut cx = t.fx.cx();
    let def = read_tree(&mut cx, t.tree).unwrap();
    SkillTree::initialize(&mut cx, def, Some(&[])).unwrap()
}

#[test]
fn the_tree_is_read_with_cumulative_requirements_and_cells() {
    let mut t = build();
    let mut cx = t.fx.cx();
    let def = read_tree(&mut cx, t.tree).unwrap();
    assert_eq!(def.branches.len(), 3);
    assert_eq!(def.branches[0].children, vec![1, 2]);
    let a = &def.branches[1];
    assert_eq!(a.parent, Some(0));
    assert_eq!(
        a.tiers.iter().map(|x| x.cumulative).collect::<Vec<_>>(),
        vec![0, 5, 10]
    );
    assert_eq!(a.unlock_total, 11);
    assert_eq!(
        a.tiers.iter().map(|x| x.cells).collect::<Vec<_>>(),
        vec![2, 1, 1],
        "occupied cells of the layout"
    );
    assert_eq!(
        def.branches[2].tiers[0].cells, DEFAULT_CELLS,
        "no layout: 3 cells"
    );
}

#[test]
fn initialize_unlocks_only_the_roots_first_tier_and_records_the_action_skill() {
    let mut t = build();
    let tree = initialized(&mut t);
    assert_eq!(
        tree.unlocked,
        vec![vec![true], vec![false, false, false], vec![false]]
    );
    assert_eq!(tree.action_skill, Some(t.action));
    assert_eq!(tree.points_spent().unwrap(), 0);
}

#[test]
fn spending_the_action_point_opens_every_child_and_tiers_open_by_cumulative_points() {
    let mut t = build();
    let mut tree = initialized(&mut t);
    assert!(
        !tree.upgrade(&mut t.fx.cx(), t.a[0]).unwrap(),
        "a locked tier refuses"
    );
    assert!(tree.upgrade(&mut t.fx.cx(), t.action).unwrap());
    assert!(tree.unlocked[1][0]);
    assert!(tree.unlocked[2][0]);
    assert!(!tree.upgrade(&mut t.fx.cx(), t.action).unwrap(), "maxed");
    for _ in 0..4 {
        assert!(tree.upgrade(&mut t.fx.cx(), t.a[0]).unwrap());
    }
    assert!(!tree.unlocked[1][1], "4 points: tier 2 needs 5");
    assert!(tree.upgrade(&mut t.fx.cx(), t.a[1]).unwrap());
    assert!(tree.unlocked[1][1], "5 points open the second tier");
    assert!(
        !tree.upgrade(&mut t.fx.cx(), t.a[3]).unwrap(),
        "the third tier stays locked"
    );
}

#[test]
fn at_most_one_tier_opens_per_grade_change() {
    let mut t = build();
    let mut tree = initialized(&mut t);
    tree.upgrade(&mut t.fx.cx(), t.action).unwrap();
    // One grade change of 10 points makes both higher tiers due; one opens per call.
    let i = tree
        .skills
        .iter()
        .position(|s| s.definition == t.a[0])
        .unwrap();
    tree.skills[i].max_grade = 10;
    assert!(tree.set_grade(&mut t.fx.cx(), t.a[0], 10).unwrap());
    assert_eq!(tree.unlocked[1], vec![true, true, false]);
    assert!(tree.set_grade(&mut t.fx.cx(), t.a[1], 1).unwrap());
    assert_eq!(
        tree.unlocked[1],
        vec![true, true, true],
        "the next call opens the next due tier"
    );
    assert!(tree.set_grade(&mut t.fx.cx(), t.a[0], 0).unwrap());
    assert_eq!(
        tree.unlocked[1],
        vec![true, true, true],
        "a decrease never re-locks"
    );
}

#[test]
fn set_grade_clamps_skips_the_tier_check_and_answers_whether_it_changed() {
    let mut t = build();
    let mut tree = initialized(&mut t);
    assert!(
        tree.set_grade(&mut t.fx.cx(), t.a[3], 99).unwrap(),
        "no tier check on the load path"
    );
    assert_eq!(tree.grade(&mut t.fx.cx(), t.a[3]).unwrap(), Some(5));
    assert!(
        !tree.set_grade(&mut t.fx.cx(), t.a[3], 7).unwrap(),
        "unchanged after the clamp"
    );
    assert!(tree.set_grade(&mut t.fx.cx(), t.a[3], -3).unwrap());
    assert_eq!(tree.grade(&mut t.fx.cx(), t.a[3]).unwrap(), Some(0));
    let other = t.fx.skill("Pkg.Other", "o", "SKILL_TYPE_Passive", 1);
    assert!(
        !tree.set_grade(&mut t.fx.cx(), other, 1).unwrap(),
        "not in this tree"
    );
    assert!(!tree.upgrade(&mut t.fx.cx(), other).unwrap());
}

#[test]
fn reset_refunds_before_minus_after_and_restores_default_grades() {
    let mut t = build();
    t.fx.set(t.b[0], "DefaultStartingGrade", Value::Int(1));
    let mut tree = initialized(&mut t);
    assert_eq!(
        tree.grade(&mut t.fx.cx(), t.b[0]).unwrap(),
        Some(1),
        "initialize resets to DefaultStartingGrade"
    );
    tree.upgrade(&mut t.fx.cx(), t.action).unwrap();
    tree.upgrade(&mut t.fx.cx(), t.b[1]).unwrap();
    tree.upgrade(&mut t.fx.cx(), t.b[1]).unwrap();
    assert_eq!(tree.points_spent().unwrap(), 4);
    assert_eq!(
        tree.reset(false).unwrap(),
        3,
        "4 before, 1 after (the default grade)"
    );
    assert_eq!(
        tree.unlocked,
        vec![vec![true], vec![false, false, false], vec![false]]
    );
}

#[test]
fn tier_and_branch_points_and_max_points_apply_the_layout_cell_cap() {
    let mut t = build();
    let mut tree = initialized(&mut t);
    for (i, s) in t.b.iter().enumerate() {
        tree.set_grade(&mut t.fx.cx(), *s, i32::try_from(i).unwrap() + 1)
            .unwrap();
    }
    assert_eq!(
        tree.tier_state(t.branch_b, 0).unwrap().unwrap().points,
        1 + 2 + 3,
        "three cells without a layout"
    );
    let branch = tree.branch_state(t.branch_b).unwrap().unwrap();
    assert_eq!(branch.points, 1 + 2 + 3, "branch points sum layout-capped tiers");
    assert_eq!(branch.max_points, 15, "branch max points sum layout-capped tiers (3 * 5)");
    assert!(!branch.unlocked);
    assert_eq!(tree.tier_state(t.branch_a, 7).unwrap(), None);
    let state = tree.skill_state(&mut t.fx.cx(), t.b[3]).unwrap().unwrap();
    assert_eq!(
        (state.branch, state.tier, state.grade, state.unlocked),
        (Some(2), 0, 4, false)
    );
}

#[test]
fn has_trained_a_skill_of_type_needs_a_grade_and_an_unlocked_tier() {
    let mut t = build();
    let mut tree = initialized(&mut t);
    tree.set_grade(&mut t.fx.cx(), t.b[0], 2).unwrap();
    assert!(
        !tree.unlocked[2][0],
        "the load path does not open a child's first tier"
    );
    assert!(
        !tree.has_trained_of_type(SkillType::Kill).unwrap(),
        "its tier is locked"
    );
    tree.upgrade(&mut t.fx.cx(), t.action).unwrap();
    assert!(tree.has_trained_of_type(SkillType::Kill).unwrap());
    assert!(tree.has_trained_of_type(SkillType::Action).unwrap());
    assert!(!tree.has_trained_of_type(SkillType::Passive).unwrap());
}

#[test]
fn a_proficiency_outside_every_tier_is_always_unlocked_and_skips_branch_points() {
    let mut t = build();
    let p = t.fx.skill("Pkg.Prof", "p", "SKILL_TYPE_Proficiency", 5);
    let mut cx = t.fx.cx();
    let def = read_tree(&mut cx, t.tree).unwrap();
    let mut tree = SkillTree::initialize(&mut cx, def, Some(&[p])).unwrap();
    assert!(!tree.has_trained_of_type(SkillType::Proficiency).unwrap());
    assert!(tree.upgrade(&mut t.fx.cx(), p).unwrap(), "proficiency is always unlocked");
    assert!(tree.has_trained_of_type(SkillType::Proficiency).unwrap());
    assert_eq!(
        tree.skill_state(&mut t.fx.cx(), p).unwrap(),
        Some(SkillStateData {
            definition: p,
            branch: None,
            tier: 0,
            grade: 1,
            unlocked: true,
        })
    );
    assert!(
        tree.set_grade(&mut t.fx.cx(), p, 2).unwrap(),
        "the load path sets it"
    );
    assert_eq!(
        tree.points_spent().unwrap(),
        0,
        "proficiencies are not spent points"
    );
    assert_eq!(tree.reset(true).unwrap(), 0);
    assert_eq!(
        tree.grade(&mut t.fx.cx(), p).unwrap(),
        Some(2),
        "kept when ignoring proficiencies"
    );
    assert_eq!(tree.reset(false).unwrap(), 0);
    assert_eq!(
        tree.grade(&mut t.fx.cx(), p).unwrap(),
        Some(0),
        "cleared when not ignoring proficiencies"
    );
}

#[test]
fn the_ui_check_and_the_server_spend_in_their_order() {
    let mut t = build();
    let mut tree = initialized(&mut t);
    let other = t.fx.skill("Pkg.Other", "o", "SKILL_TYPE_Passive", 1);
    assert_eq!(
        can_upgrade(&mut t.fx.cx(), &tree, other, 10, 3).unwrap(),
        UpgradeFailure::DataIssue
    );
    assert_eq!(
        can_upgrade(&mut t.fx.cx(), &tree, t.action, 4, 3).unwrap(),
        UpgradeFailure::SkillLocked,
        "below level 5"
    );
    assert_eq!(
        can_upgrade(&mut t.fx.cx(), &tree, t.a[0], 10, 3).unwrap(),
        UpgradeFailure::SkillLocked,
        "a locked tier"
    );
    assert_eq!(
        can_upgrade(&mut t.fx.cx(), &tree, t.action, 5, 0).unwrap(),
        UpgradeFailure::NoSkillPoints
    );
    assert_eq!(
        can_upgrade(&mut t.fx.cx(), &tree, t.action, 5, 1).unwrap(),
        UpgradeFailure::NoFailure
    );
    let mut points = 1;
    assert_eq!(
        server_upgrade(&mut t.fx.cx(), &mut tree, t.action, &mut points).unwrap(),
        Some(1)
    );
    assert_eq!(points, 0);
    assert_eq!(
        can_upgrade(&mut t.fx.cx(), &tree, t.action, 5, 1).unwrap(),
        UpgradeFailure::SkillMaxed
    );
    assert_eq!(
        server_upgrade(&mut t.fx.cx(), &mut tree, t.a[0], &mut points).unwrap(),
        None,
        "no point"
    );
    assert_eq!(tree.grade(&mut t.fx.cx(), t.a[0]).unwrap(), Some(0));
    let mut points = 2;
    assert_eq!(
        server_upgrade(&mut t.fx.cx(), &mut tree, t.a[3], &mut points).unwrap(),
        None,
        "a locked tier costs nothing"
    );
    assert_eq!(points, 2);
    assert_eq!(upgrade_cost(SkillType::Proficiency), 0);
    assert_eq!(upgrade_cost(SkillType::Kill), 1);
}

#[test]
fn a_branch_reached_twice_is_refused() {
    let mut t = build();
    let root = t.fx.at("Pkg.Root");
    let children = t.fx.objects(&[t.branch_a, root]);
    t.fx.set(t.branch_a, "Children", children);
    let mut cx = t.fx.cx();
    assert!(matches!(
        read_tree(&mut cx, t.tree),
        Err(SkillError::BadData { .. })
    ));
}

// ---------------------------------------------------------------------------------------------------------------
// The natives
// ---------------------------------------------------------------------------------------------------------------

fn declare(
    vm: &mut Vm,
    path: &str,
    params: Vec<PropKind>,
    result: Option<PropKind>,
) -> ow_object::ids::FuncId {
    declare_with_flags(
        vm,
        path,
        params.into_iter().map(|k| (k, PropertyDecl::PARAM)).collect(),
        result,
    )
}

fn declare_with_flags(
    vm: &mut Vm,
    path: &str,
    params: Vec<(PropKind, u64)>,
    result: Option<PropKind>,
) -> ow_object::ids::FuncId {
    let class = vm.find_class("WillowGame.PlayerSkillTree").unwrap();
    let leaf = path.rsplit('.').next().unwrap();
    let key = format!("PlayerSkillTree.{leaf}(invented)");
    let params = params
        .into_iter()
        .enumerate()
        .map(|(i, (k, flags))| {
            PropertyDecl::new(vm.space.names.intern(&format!("P{i}")), k).with_flags(flags)
        })
        .collect();
    let mut decl = FunctionDecl::native(ow_core::ObjectPath::parse(path).unwrap(), key)
        .with_owner(class)
        .with_params(params);
    if let Some(r) = result {
        decl = decl.with_result(PropertyDecl::new(vm.space.names.intern("ReturnValue"), r));
    }
    vm.declare_function(decl).unwrap()
}

struct GlobalsHook(ObjRef);
impl ow_vm::api::WorldHooks for GlobalsHook {
    fn globals(&mut self, _: ow_attr::api::WorldParts<'_>) -> Result<ObjRef, ow_attr::api::AttrError> {
        Ok(self.0)
    }
    fn game_info(&mut self, _: ow_attr::api::WorldParts<'_>) -> Result<ObjRef, ow_attr::api::AttrError> {
        Err(ow_attr::api::AttrError::BadData { reason: "no game info".into() })
    }
    fn engine_query(
        &mut self,
        _: ow_attr::api::EngineQuery,
        _: ObjRef,
        _: ow_attr::api::WorldParts<'_>,
    ) -> Result<Option<ObjRef>, ow_attr::api::AttrError> {
        Err(ow_attr::api::AttrError::BadData { reason: "no engine query".into() })
    }
}

/// Defines `WillowGame.WillowGlobals` (`TheGlobalsDefinition`) and `WillowGame.GlobalsDefinition`
/// (`WeaponProficiencySkills`) on `vm` and installs a `WorldHooks` returning an instance holding `proficiencies`.
fn attach_globals(vm: &mut Vm, proficiencies: Option<&[ObjRef]>) -> (ObjRef, Option<ObjRef>) {
    let object = vm.find_class("Core.Object").unwrap();
    let gd_class = vm.space.classes.by_path("WillowGame.GlobalsDefinition").unwrap_or_else(|| {
        let arr = PropertyDecl::new(
            vm.space.names.intern("WeaponProficiencySkills"),
            PropKind::Array(Box::new(PropKind::Object { class: object })),
        );
        vm.space
            .classes
            .define("WillowGame.GlobalsDefinition", Some(object), vec![arr])
            .unwrap()
    });
    let wg_class = vm.space.classes.by_path("WillowGame.WillowGlobals").unwrap_or_else(|| {
        let p = PropertyDecl::new(
            vm.space.names.intern("TheGlobalsDefinition"),
            PropKind::Object { class: object },
        );
        vm.space
            .classes
            .define("WillowGame.WillowGlobals", Some(object), vec![p])
            .unwrap()
    });
    let gdef = proficiencies.map(|list| {
        let obj = vm.instantiate(gd_class, "GlobalsDef_0").unwrap();
        let p = vm.space.prop(gd_class, "WeaponProficiencySkills").unwrap();
        let vals = list.iter().copied().map(|o| Value::Object(Some(o))).collect();
        vm.space.write(obj, PropAddr::scalar(p), Value::array(vals)).unwrap();
        obj
    });
    let globals = vm.instantiate(wg_class, "WillowGlobals_0").unwrap();
    let p = vm.space.prop(wg_class, "TheGlobalsDefinition").unwrap();
    vm.space
        .write(globals, PropAddr::scalar(p), Value::Object(gdef))
        .unwrap();
    vm.set_world_hooks(Rc::new(RefCell::new(GlobalsHook(globals))))
        .unwrap();
    (globals, gdef)
}

#[test]
fn the_tree_natives_build_change_and_read_the_objects_tree() {
    let mut t = build();
    let space = std::mem::take(&mut t.fx.w.space);
    let mut vm = Vm::new(
        space,
        DefStore::new_empty(),
        Rc::new(AttributeSystem::standard().unwrap()),
        ParityMode::Off,
    );
    attach_globals(&mut vm, Some(&[]));
    let object = vm.find_class("Core.Object").unwrap();
    let obj = PropKind::Object { class: object };
    let [k_init, k_up, k_set, k_spent, k_action, k_trained] = NATIVE_PATHS;
    let init = declare(&mut vm, k_init, vec![obj.clone()], None);
    let up = declare(&mut vm, k_up, vec![obj.clone()], Some(PropKind::Bool));
    let set = declare(
        &mut vm,
        k_set,
        vec![obj.clone(), PropKind::Int],
        Some(PropKind::Bool),
    );
    let spent = declare(&mut vm, k_spent, vec![], Some(PropKind::Int));
    let action = declare(&mut vm, k_action, vec![], Some(obj.clone()));
    let trained = declare(
        &mut vm,
        k_trained,
        vec![PropKind::Byte { enum_: None }],
        Some(PropKind::Bool),
    );
    vm.audit_native_shadows();
    Pack.register(&mut vm).unwrap();
    assert!(vm.native_shadows().is_empty());
    let class = vm.find_class("WillowGame.PlayerSkillTree").unwrap();
    let tree_obj = vm.instantiate(class, "PlayerSkillTree_0").unwrap();
    // Uninitialized tree in Off returns false / 0 cleanly without error (NATIVE_MAYA_SKILL_TREE_GAPS.md §1.2–§1.3).
    assert_eq!(
        vm.call(up, Some(tree_obj), vec![Value::Object(Some(t.action))])
            .unwrap()
            .ret,
        Value::Bool(false)
    );
    assert_eq!(
        vm.call(set, Some(tree_obj), vec![Value::Object(Some(t.action)), Value::Int(1)])
            .unwrap()
            .ret,
        Value::Bool(false)
    );
    assert_eq!(
        vm.call(spent, Some(tree_obj), vec![]).unwrap().ret,
        Value::Int(0)
    );
    assert_eq!(
        vm.call(trained, Some(tree_obj), vec![Value::Byte(1)]).unwrap().ret,
        Value::Bool(false)
    );
    vm.call(init, Some(tree_obj), vec![Value::Object(Some(t.tree))])
        .unwrap();
    assert_eq!(
        vm.call(action, Some(tree_obj), vec![]).unwrap().ret,
        Value::Object(Some(t.action))
    );
    assert_eq!(
        vm.call(up, Some(tree_obj), vec![Value::Object(Some(t.a[0]))])
            .unwrap()
            .ret,
        Value::Bool(false)
    );
    assert_eq!(
        vm.call(up, Some(tree_obj), vec![Value::Object(Some(t.action))])
            .unwrap()
            .ret,
        Value::Bool(true)
    );
    assert_eq!(
        vm.call(
            set,
            Some(tree_obj),
            vec![Value::Object(Some(t.b[0])), Value::Int(3)]
        )
        .unwrap()
        .ret,
        Value::Bool(true)
    );
    assert_eq!(
        vm.call(spent, Some(tree_obj), vec![]).unwrap().ret,
        Value::Int(4)
    );
    assert_eq!(
        vm.call(trained, Some(tree_obj), vec![Value::Byte(3)])
            .unwrap()
            .ret,
        Value::Bool(true)
    );
    assert!(
        vm.call(trained, Some(tree_obj), vec![Value::Byte(9)])
            .is_err(),
        "outside ESkillType"
    );
    // A second Initialize leaves the tree as it is.
    vm.call(init, Some(tree_obj), vec![Value::Object(Some(t.tree))])
        .unwrap();
    assert_eq!(
        vm.call(spent, Some(tree_obj), vec![]).unwrap().ret,
        Value::Int(4)
    );
}

/// On a world's query service, the player-skill engine query answers `NotYet { NotPorted }` naming the contract gap
/// (a grade is not an object the resolver can read), not the "layer absent" of a world without this pack, and never a
/// guessed grade.
#[test]
fn the_player_skill_query_names_the_contract_gap() {
    use ow_attr::api::{AttrError, AttrWorld, EngineQuery};
    let mut t = build();
    let space = std::mem::take(&mut t.fx.w.space);
    let mut vm = Vm::new(
        space,
        DefStore::new_empty(),
        Rc::new(AttributeSystem::standard().unwrap()),
        ParityMode::Off,
    );
    ow_world::query::install(&mut vm).unwrap();
    let q = EngineQuery::PlayerSkill {
        definition: t.action,
    };
    let before = vm.engine_query(q, t.action).unwrap_err();
    assert!(
        matches!(before, AttrError::NotYet(ref n) if matches!(n.missing, Missing::LayerAbsent(_))),
        "{before:?}"
    );
    Pack.register(&mut vm).unwrap();
    let e = vm.engine_query(q, t.action).unwrap_err();
    assert!(
        matches!(e, AttrError::NotYet(ref n) if n.missing == Missing::NotPorted),
        "{e:?}"
    );
    Pack.register(&mut vm).unwrap();
}

/// Review r1 of PR #342, item 2: a tree built without the globals' proficiencies (the native's case) answers `NotYet`
/// for the Proficiency type and for an unknown proficiency, so a saved grade is not dropped silently; an unknown skill
/// of another type is still "not in this tree".
#[test]
fn a_tree_without_its_proficiencies_is_not_yet_for_them() {
    let mut t = build();
    let p = t.fx.skill("Pkg.Prof", "p", "SKILL_TYPE_Proficiency", 5);
    let other = t.fx.skill("Pkg.Other", "o", "SKILL_TYPE_Passive", 1);
    let mut cx = t.fx.cx();
    let def = read_tree(&mut cx, t.tree).unwrap();
    let mut tree = SkillTree::initialize(&mut cx, def, None).unwrap();
    let not_read = |r: Result<bool, SkillError>| matches!(r, Err(SkillError::NotYet(ref n)) if n.missing == Missing::NotRead);
    assert!(not_read(tree.has_trained_of_type(SkillType::Proficiency)));
    assert!(not_read(tree.set_grade(&mut cx, p, 3)));
    assert!(not_read(tree.upgrade(&mut cx, p)));
    assert!(!tree.set_grade(&mut cx, other, 1).unwrap());
    assert!(!tree.upgrade(&mut cx, other).unwrap());
    assert!(!tree.has_trained_of_type(SkillType::Kill).unwrap());
    // Review r2 of PR #342, item 3: the readers and the oracles too.
    assert!(matches!(
        tree.skill_state(&mut cx, p),
        Err(SkillError::NotYet(_))
    ));
    assert!(matches!(tree.grade(&mut cx, p), Err(SkillError::NotYet(_))));
    assert!(matches!(
        can_upgrade(&mut cx, &tree, p, 10, 3),
        Err(SkillError::NotYet(_))
    ));
    let mut points = 3;
    assert!(matches!(
        server_upgrade(&mut cx, &mut tree, p, &mut points),
        Err(SkillError::NotYet(_))
    ));
    assert_eq!(points, 3);
    assert_eq!(tree.skill_state(&mut cx, other).unwrap(), None);
    assert_eq!(tree.grade(&mut cx, other).unwrap(), None);
    assert_eq!(
        can_upgrade(&mut cx, &tree, other, 10, 3).unwrap(),
        UpgradeFailure::DataIssue
    );
}

/// Review r1 of PR #342, item 8: a `DefaultStartingGrade` outside `0..=MaxGrade` is refused (no clamp), and an
/// unknown branch is bad data, not a panic.
#[test]
fn a_bad_default_grade_and_an_unknown_branch_are_refused() {
    let mut t = build();
    t.fx.set(t.b[0], "DefaultStartingGrade", Value::Int(9));
    let mut cx = t.fx.cx();
    let def = read_tree(&mut cx, t.tree).unwrap();
    assert!(matches!(
        SkillTree::initialize(&mut cx, def, Some(&[])),
        Err(SkillError::BadData { .. })
    ));
    let mut t = build();
    let mut tree = initialized(&mut t);
    assert!(matches!(
        tree.run_unlock(99),
        Err(SkillError::BadData { .. })
    ));
    assert_eq!(tree.unlocked(99, 0), None);
    assert_eq!(tree.unlocked(0, 0), Some(true));
}

#[test]
fn current_proficiency_skill_returns_first_trained_proficiency_or_refuses_when_unread() {
    let mut t = build();
    let p1 = t.fx.skill("Pkg.Prof1", "P1", "SKILL_TYPE_Proficiency", 5);
    let p2 = t.fx.skill("Pkg.Prof2", "P2", "SKILL_TYPE_Proficiency", 5);
    let mut cx = t.fx.cx();
    let def = read_tree(&mut cx, t.tree).unwrap();
    let unread_tree = SkillTree::initialize(&mut cx, def.clone(), None).unwrap();
    assert!(matches!(
        unread_tree.current_proficiency_skill(),
        Err(SkillError::NotYet(ref n)) if n.missing == Missing::NotRead
    ));
    let mut tree = SkillTree::initialize(&mut cx, def, Some(&[p1, p2])).unwrap();
    assert_eq!(tree.current_proficiency_skill().unwrap(), None);
    tree.set_grade(&mut cx, p2, 2).unwrap();
    assert_eq!(tree.current_proficiency_skill().unwrap(), Some(p2));
    tree.set_grade(&mut cx, p1, 1).unwrap();
    assert_eq!(tree.current_proficiency_skill().unwrap(), Some(p1), "first in tree order wins");
}

#[test]
fn current_proficiency_skill_query_routes_through_world_query_engine_query() {
    use ow_attr::api::{AttrError, AttrWorld, EngineQuery};
    use ow_vm::api::NativePack;
    use ow_world::query::{QueryKind, install as install_query};

    let mut t = build();
    let p1 = t.fx.skill("Pkg.Prof1", "P1", "SKILL_TYPE_Proficiency", 5);
    let p2 = t.fx.skill("Pkg.Prof2", "P2", "SKILL_TYPE_Proficiency", 5);
    let def = {
        let mut cx = t.fx.cx();
        read_tree(&mut cx, t.tree).unwrap()
    };
    let unread_tree = {
        let mut cx = t.fx.cx();
        SkillTree::initialize(&mut cx, def.clone(), None).unwrap()
    };
    let mut trained_tree = {
        let mut cx = t.fx.cx();
        SkillTree::initialize(&mut cx, def, Some(&[p1, p2])).unwrap()
    };

    let tree_obj = t.fx.obj("Core.Object", "PlayerSkillTree_0");
    let space = std::mem::take(&mut t.fx.w.space);
    let mut vm = Vm::new(
        space,
        DefStore::new_empty(),
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let q = install_query(&mut vm).unwrap();
    // Before Pack::register -> WorldQuery recognizes the kind and returns LayerAbsent.
    assert!(matches!(
        vm.engine_query(EngineQuery::CurrentProficiencySkillDefinition, tree_obj),
        Err(AttrError::NotYet(ref n)) if matches!(n.missing, Missing::LayerAbsent(_))
    ));

    Pack.register(&mut vm).unwrap();
    assert!(q.borrow().has_handler(QueryKind::CurrentProficiencySkillDefinition));

    // Uninitialized tree -> NotRead.
    assert!(matches!(
        vm.engine_query(EngineQuery::CurrentProficiencySkillDefinition, tree_obj),
        Err(AttrError::NotYet(ref n)) if n.missing == Missing::NotRead
    ));

    // Tree initialized without proficiencies -> NotRead.
    let trees = install(&mut vm).unwrap();
    trees.borrow_mut().put(tree_obj, unread_tree);
    assert!(matches!(
        vm.engine_query(EngineQuery::CurrentProficiencySkillDefinition, tree_obj),
        Err(AttrError::NotYet(ref n)) if n.missing == Missing::NotRead
    ));

    // Tree with proficiencies, none trained -> Ok(None).
    trees.borrow_mut().put(tree_obj, trained_tree.clone());
    assert_eq!(
        vm.engine_query(EngineQuery::CurrentProficiencySkillDefinition, tree_obj)
            .unwrap(),
        None
    );

    // Trained p2 -> Ok(Some(p2)); then trained p1 -> Ok(Some(p1)) (first in tree order wins).
    {
        let mut cx = EvalCx::new(&mut vm);
        trained_tree.set_grade(&mut cx, p2, 2).unwrap();
    }
    trees.borrow_mut().put(tree_obj, trained_tree.clone());
    assert_eq!(
        vm.engine_query(EngineQuery::CurrentProficiencySkillDefinition, tree_obj)
            .unwrap(),
        Some(p2)
    );
    {
        let mut cx = EvalCx::new(&mut vm);
        trained_tree.set_grade(&mut cx, p1, 1).unwrap();
    }
    trees.borrow_mut().put(tree_obj, trained_tree);
    assert_eq!(
        vm.engine_query(EngineQuery::CurrentProficiencySkillDefinition, tree_obj)
            .unwrap(),
        Some(p1)
    );
    // Read-only handler counterpart is also registered and returns the same result without mutating VM state.
    let ro = q
        .borrow()
        .read_only_handler(QueryKind::CurrentProficiencySkillDefinition)
        .expect("register_current_proficiency_skill_query must register a read-only handler");
    assert_eq!(
        ro(EngineQuery::CurrentProficiencySkillDefinition, tree_obj, &vm.space, Some(&vm.defs)).unwrap(),
        Some(p1)
    );
}

#[test]
fn player_skill_tree_initialize_wires_globals_proficiencies_in_off_and_preserves_reference() {
    use ow_attr::api::{AttrError, AttrWorld, EngineQuery};
    use ow_attr::registry::AttributeSystem;
    use ow_core::ParityMode;
    use ow_core::notyet::Missing;
    use ow_defs::DefStore;
    use ow_object::ids::PropAddr;
    use ow_vm::api::{NativePack, Vm};
    use ow_world::query::{QueryKind, install as install_query};

    let build_vm = |mode: ParityMode| {
        let mut t = build();
        let def = t.tree;
        let p1 = t.fx.skill("Pkg.Prof1", "P1", "SKILL_TYPE_Proficiency", 50);
        let p2 = t.fx.skill("Pkg.Prof2", "P2", "SKILL_TYPE_Proficiency", 50);

        let object = t.fx.object;
        let obj_kind = PropKind::Object { class: object };
        let gdef_c = t.fx.define(
            "WillowGame.GlobalsDefinition",
            None,
            vec![("WeaponProficiencySkills", PropKind::Array(Box::new(obj_kind.clone())))],
        );
        let globals_c = t.fx.define(
            "WillowGame.WillowGlobals",
            None,
            vec![("TheGlobalsDefinition", PropKind::Object { class: gdef_c })],
        );
        let gdef = t.fx.obj("WillowGame.GlobalsDefinition", "GD_Globals");
        let globals = t.fx.obj("WillowGame.WillowGlobals", "WillowGlobals_0");
        let tree_obj = t.fx.obj("WillowGame.PlayerSkillTree", "PlayerSkillTree_0");

        let p_profs = t.fx.w.space.prop(gdef_c, "WeaponProficiencySkills").unwrap();
        t.fx.w
            .space
            .write(
                gdef,
                PropAddr::scalar(p_profs),
                Value::array(vec![Value::Object(Some(p1)), Value::Object(Some(p2))]),
            )
            .unwrap();
        let p_the_gd = t.fx.w.space.prop(globals_c, "TheGlobalsDefinition").unwrap();
        t.fx.w
            .space
            .write(globals, PropAddr::scalar(p_the_gd), Value::Object(Some(gdef)))
            .unwrap();

        let space = std::mem::take(&mut t.fx.w.space);
        let mut vm = Vm::new(
            space,
            DefStore::new_empty(),
            Rc::new(AttributeSystem::new_empty()),
            mode,
        );
        let q = install_query(&mut vm).unwrap();
        q.borrow_mut().set_globals(globals);
        let f_init = declare(&mut vm, NATIVE_PATHS[0], vec![obj_kind.clone()], None);
        let f_set_grade = declare(
            &mut vm,
            NATIVE_PATHS[2],
            vec![obj_kind, PropKind::Int],
            Some(PropKind::Bool),
        );
        Pack.register(&mut vm).unwrap();
        (vm, q, tree_obj, def, p1, p2, f_init, f_set_grade)
    };

    // Off: normal PlayerSkillTree.Initialize reads GlobalsDefinition.WeaponProficiencySkills -> CurrentProficiencySkillDefinition works!
    {
        let (mut vm, q, tree_obj, def, p1, p2, f_init, f_set_grade) = build_vm(ParityMode::Off);
        vm.call(f_init, Some(tree_obj), vec![Value::Object(Some(def))]).unwrap();
        assert_eq!(
            vm.engine_query(EngineQuery::CurrentProficiencySkillDefinition, tree_obj)
                .unwrap(),
            None,
            "initialized with proficiencies from GlobalsDefinition, none trained yet -> Ok(None)"
        );

        assert_eq!(
            vm.call(f_set_grade, Some(tree_obj), vec![Value::Object(Some(p2)), Value::Int(2)])
                .unwrap()
                .ret,
            Value::Bool(true)
        );
        assert_eq!(
            vm.engine_query(EngineQuery::CurrentProficiencySkillDefinition, tree_obj)
                .unwrap(),
            Some(p2)
        );

        assert_eq!(
            vm.call(f_set_grade, Some(tree_obj), vec![Value::Object(Some(p1)), Value::Int(1)])
                .unwrap()
                .ret,
            Value::Bool(true)
        );
        assert_eq!(
            vm.engine_query(EngineQuery::CurrentProficiencySkillDefinition, tree_obj)
                .unwrap(),
            Some(p1)
        );
        let ro = q
            .borrow()
            .read_only_handler(QueryKind::CurrentProficiencySkillDefinition)
            .unwrap();
        assert_eq!(
            ro(EngineQuery::CurrentProficiencySkillDefinition, tree_obj, &vm.space, Some(&vm.defs)).unwrap(),
            Some(p1)
        );
    }

    // Reference: PlayerSkillTree.Initialize stays untouched (passes None for proficiencies -> NotRead).
    {
        let (mut vm, _q, tree_obj, def, _p1, _p2, f_init, _f_set_grade) = build_vm(ParityMode::Reference);
        vm.call(f_init, Some(tree_obj), vec![Value::Object(Some(def))]).unwrap();
        assert!(matches!(
            vm.engine_query(EngineQuery::CurrentProficiencySkillDefinition, tree_obj),
            Err(AttrError::NotYet(ref n)) if n.missing == Missing::NotRead
        ));
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Clusters 1 & 3 tests (NATIVE_MAYA_SKILL_TREE_GAPS.md §§1, 3, 6.1, 6.3)
// ---------------------------------------------------------------------------------------------------------------

fn define_state_structs(vm: &mut Vm) -> (StructId, StructId, StructId) {
    let object = vm.find_class("Core.Object").unwrap();
    let obj = PropKind::Object { class: object };
    let skill_st = vm
        .space
        .classes
        .define_struct(
            "WillowGame.PlayerSkillTree.SkillTreeSkillStateData",
            None,
            vec![
                PropertyDecl::new(vm.space.names.intern("SkillDefinition"), obj.clone()),
                PropertyDecl::new(vm.space.names.intern("ParentBranchDefinition"), obj.clone()),
                PropertyDecl::new(vm.space.names.intern("TierNumber"), PropKind::Int),
                PropertyDecl::new(vm.space.names.intern("SkillGrade"), PropKind::Int),
                PropertyDecl::new(vm.space.names.intern("bIsUnlocked"), PropKind::Bool),
            ],
        )
        .unwrap();
    let branch_st = vm
        .space
        .classes
        .define_struct(
            "WillowGame.PlayerSkillTree.SkillTreeBranchStateData",
            None,
            vec![
                PropertyDecl::new(vm.space.names.intern("BranchDefinition"), obj.clone()),
                PropertyDecl::new(vm.space.names.intern("PointsSpentInBranch"), PropKind::Int),
                PropertyDecl::new(vm.space.names.intern("MaxPointsForBranch"), PropKind::Int),
                PropertyDecl::new(vm.space.names.intern("bIsUnlocked"), PropKind::Bool),
            ],
        )
        .unwrap();
    let tier_st = vm
        .space
        .classes
        .define_struct(
            "WillowGame.PlayerSkillTree.SkillTreeTierStateData",
            None,
            vec![
                PropertyDecl::new(vm.space.names.intern("ParentBranchDefinition"), obj),
                PropertyDecl::new(vm.space.names.intern("TierNumber"), PropKind::Int),
                PropertyDecl::new(vm.space.names.intern("PointsSpentInTier"), PropKind::Int),
                PropertyDecl::new(vm.space.names.intern("bIsUnlocked"), PropKind::Bool),
            ],
        )
        .unwrap();
    (skill_st, branch_st, tier_st)
}

struct AllTreeFuncs {
    init: ow_object::ids::FuncId,
    upgrade: ow_object::ids::FuncId,
    set: ow_object::ids::FuncId,
    spent: ow_object::ids::FuncId,
    action: ow_object::ids::FuncId,
    trained: ow_object::ids::FuncId,
    get_skill: ow_object::ids::FuncId,
    get_branch: ow_object::ids::FuncId,
    get_tier: ow_object::ids::FuncId,
    reg_listener: ow_object::ids::FuncId,
    unreg_listener: ow_object::ids::FuncId,
    skill_st: StructId,
    branch_st: StructId,
    tier_st: StructId,
}

fn declare_all_tree_natives(vm: &mut Vm) -> AllTreeFuncs {
    let object = vm.find_class("Core.Object").unwrap();
    let obj = PropKind::Object { class: object };
    let (skill_st, branch_st, tier_st) = define_state_structs(vm);
    let [k_init, k_up, k_set, k_spent, k_action, k_trained] = NATIVE_PATHS;
    let [k_gs, k_gb, k_gt, k_reg, k_unreg] = OFF_NATIVE_PATHS;
    let out_flags = PropertyDecl::PARAM | PropertyDecl::OUT;
    AllTreeFuncs {
        init: declare(vm, k_init, vec![obj.clone()], None),
        upgrade: declare(vm, k_up, vec![obj.clone()], Some(PropKind::Bool)),
        set: declare(vm, k_set, vec![obj.clone(), PropKind::Int], Some(PropKind::Bool)),
        spent: declare(vm, k_spent, vec![], Some(PropKind::Int)),
        action: declare(vm, k_action, vec![], Some(obj.clone())),
        trained: declare(vm, k_trained, vec![PropKind::Byte { enum_: None }], Some(PropKind::Bool)),
        get_skill: declare_with_flags(
            vm,
            k_gs,
            vec![(obj.clone(), PropertyDecl::PARAM), (PropKind::Struct(skill_st), out_flags)],
            Some(PropKind::Bool),
        ),
        get_branch: declare_with_flags(
            vm,
            k_gb,
            vec![(obj.clone(), PropertyDecl::PARAM), (PropKind::Struct(branch_st), out_flags)],
            Some(PropKind::Bool),
        ),
        get_tier: declare_with_flags(
            vm,
            k_gt,
            vec![
                (obj.clone(), PropertyDecl::PARAM),
                (PropKind::Int, PropertyDecl::PARAM),
                (PropKind::Struct(tier_st), out_flags),
            ],
            Some(PropKind::Bool),
        ),
        reg_listener: declare(vm, k_reg, vec![obj.clone()], None),
        unreg_listener: declare(vm, k_unreg, vec![obj], None),
        skill_st,
        branch_st,
        tier_st,
    }
}

#[test]
fn initialize_none_loads_weapon_proficiency_skills_and_duplicate_last_inserted_wins() {
    let mut t = build();
    let prof_a = t.fx.skill("Pkg.ProfA", "pa", "SKILL_TYPE_Proficiency", 5);
    let prof_b = t.fx.skill("Pkg.ProfB", "pb", "SKILL_TYPE_Proficiency", 3);
    let space = std::mem::take(&mut t.fx.w.space);
    let mut vm = Vm::new(
        space,
        DefStore::new_empty(),
        Rc::new(AttributeSystem::standard().unwrap()),
        ParityMode::Off,
    );
    attach_globals(&mut vm, Some(&[prof_a, prof_b]));
    let f = declare_all_tree_natives(&mut vm);
    vm.audit_native_shadows();
    Pack.register(&mut vm).unwrap();
    assert!(vm.native_shadows().is_empty());

    // 1. Initialize(None) loads proficiencies and supports UpgradeSkill / GetSkillState / HasTrainedASkillOfType.
    let tree_cls = vm.find_class("WillowGame.PlayerSkillTree").unwrap();
    let tree_none = vm.instantiate(tree_cls, "TreeNone").unwrap();
    vm.call(f.init, Some(tree_none), vec![Value::Object(None)]).unwrap();
    assert_eq!(vm.call(f.action, Some(tree_none), vec![]).unwrap().ret, Value::Object(None));
    assert_eq!(vm.call(f.spent, Some(tree_none), vec![]).unwrap().ret, Value::Int(0));
    assert_eq!(
        vm.call(f.trained, Some(tree_none), vec![Value::Byte(4)]).unwrap().ret,
        Value::Bool(false)
    );
    assert_eq!(
        vm.call(f.upgrade, Some(tree_none), vec![Value::Object(Some(prof_a))]).unwrap().ret,
        Value::Bool(true)
    );
    assert_eq!(
        vm.call(f.trained, Some(tree_none), vec![Value::Byte(4)]).unwrap().ret,
        Value::Bool(true)
    );
    assert_eq!(vm.call(f.spent, Some(tree_none), vec![]).unwrap().ret, Value::Int(0));
    let zero_st = vm.space.classes.default_value(&PropKind::Struct(f.skill_st)).unwrap();
    let res = vm
        .call(f.get_skill, Some(tree_none), vec![Value::Object(Some(prof_a)), zero_st])
        .unwrap();
    assert_eq!(res.ret, Value::Bool(true));
    assert_eq!(
        res.outs[1],
        Value::structure(
            f.skill_st,
            vec![
                Value::Object(Some(prof_a)),
                Value::Object(None),
                Value::Int(0),
                Value::Int(1),
                Value::Bool(true),
            ]
        )
    );

    // 2. Duplicate SkillDefinition in both tier and WeaponProficiencySkills: last-inserted (proficiency) wins!
    let mut t2 = build();
    let dup = t2.a[0];
    let space2 = std::mem::take(&mut t2.fx.w.space);
    let mut vm2 = Vm::new(
        space2,
        DefStore::new_empty(),
        Rc::new(AttributeSystem::standard().unwrap()),
        ParityMode::Off,
    );
    attach_globals(&mut vm2, Some(&[dup]));
    let f2 = declare_all_tree_natives(&mut vm2);
    Pack.register(&mut vm2).unwrap();
    let tree_cls2 = vm2.find_class("WillowGame.PlayerSkillTree").unwrap();
    let tree_dup = vm2.instantiate(tree_cls2, "TreeDup").unwrap();
    vm2.call(f2.init, Some(tree_dup), vec![Value::Object(Some(t2.tree))]).unwrap();
    // Both entries exist in tree.skills(), while lookup resolves to the last-inserted (tierless) entry.
    let count = install(&mut vm2)
        .unwrap()
        .borrow()
        .get(tree_dup)
        .unwrap()
        .skills()
        .iter()
        .filter(|s| s.definition == dup)
        .count();
    assert_eq!(count, 2, "insertion list preserves both entries");
    // Branch A tier 0 is locked, yet UpgradeSkill(dup) succeeds because last-inserted entry is tierless!
    assert_eq!(
        vm2.call(f2.upgrade, Some(tree_dup), vec![Value::Object(Some(dup))]).unwrap().ret,
        Value::Bool(true)
    );
    let zero_st2 = vm2.space.classes.default_value(&PropKind::Struct(f2.skill_st)).unwrap();
    let res2 = vm2
        .call(f2.get_skill, Some(tree_dup), vec![Value::Object(Some(dup)), zero_st2])
        .unwrap();
    assert_eq!(res2.ret, Value::Bool(true));
    assert_eq!(
        res2.outs[1],
        Value::structure(
            f2.skill_st,
            vec![
                Value::Object(Some(dup)),
                Value::Object(None),
                Value::Int(0),
                Value::Int(1),
                Value::Bool(true),
            ]
        )
    );
}

#[test]
fn upgrade_skill_grade_one_action_and_kill_enforces_outer_player_stats_hook() {
    let mut t = build();
    let prof = t.fx.skill("Pkg.Prof", "p", "SKILL_TYPE_Proficiency", 5);
    let space = std::mem::take(&mut t.fx.w.space);
    let mut vm = Vm::new(
        space,
        DefStore::new_empty(),
        Rc::new(AttributeSystem::standard().unwrap()),
        ParityMode::Off,
    );
    attach_globals(&mut vm, Some(&[prof]));
    let object = vm.find_class("Core.Object").unwrap();
    let wpc_cls = vm
        .space
        .classes
        .define(
            "WillowGame.WillowPlayerController",
            Some(object),
            vec![PropertyDecl::new(
                vm.space.names.intern("PlayerStats"),
                PropKind::Object { class: object },
            )],
        )
        .unwrap();
    let f = declare_all_tree_natives(&mut vm);
    Pack.register(&mut vm).unwrap();

    let wpc = vm.instantiate(wpc_cls, "WPC_0").unwrap();
    let stats_obj = vm.instantiate(object, "Stats_0").unwrap();
    let tree_cls = vm.find_class("WillowGame.PlayerSkillTree").unwrap();
    let tree_obj = vm
        .space
        .alloc(tree_cls, "PST_0", Some(wpc), ow_object::heap::Origin::Runtime)
        .unwrap();
    vm.call(f.init, Some(tree_obj), vec![Value::Object(Some(t.tree))]).unwrap();

    let stats_prop = vm.space.prop(wpc_cls, "PlayerStats").unwrap();
    // 1. With PlayerStats != None: grade 0 -> 1 on Action refuses write-free!
    vm.space
        .write(wpc, PropAddr::scalar(stats_prop), Value::Object(Some(stats_obj)))
        .unwrap();
    let err = vm
        .call(f.upgrade, Some(tree_obj), vec![Value::Object(Some(t.action))])
        .unwrap_err();
    assert!(
        matches!(&err, VmError::NotYet(n) if n.missing == Missing::NotRead && n.what.contains("PlayerStats")),
        "{err:?}"
    );
    assert_eq!(vm.call(f.spent, Some(tree_obj), vec![]).unwrap().ret, Value::Int(0), "write-free");
    // Proficiency grade 0 -> 1 succeeds even with non-None PlayerStats!
    assert_eq!(
        vm.call(f.upgrade, Some(tree_obj), vec![Value::Object(Some(prof))]).unwrap().ret,
        Value::Bool(true)
    );

    // 2. With PlayerStats == None: Action 0 -> 1 succeeds (unlocks branches A and B).
    vm.space
        .write(wpc, PropAddr::scalar(stats_prop), Value::Object(None))
        .unwrap();
    assert_eq!(
        vm.call(f.upgrade, Some(tree_obj), vec![Value::Object(Some(t.action))]).unwrap().ret,
        Value::Bool(true)
    );

    // 3. Re-enable non-None PlayerStats: Passive 0 -> 1 succeeds, Kill 0 -> 1 refuses write-free!
    vm.space
        .write(wpc, PropAddr::scalar(stats_prop), Value::Object(Some(stats_obj)))
        .unwrap();
    assert_eq!(
        vm.call(f.upgrade, Some(tree_obj), vec![Value::Object(Some(t.a[0]))]).unwrap().ret,
        Value::Bool(true),
        "Passive never invokes PlayerStats hook"
    );
    let err_kill = vm
        .call(f.upgrade, Some(tree_obj), vec![Value::Object(Some(t.b[0]))])
        .unwrap_err();
    assert!(
        matches!(&err_kill, VmError::NotYet(n) if n.missing == Missing::NotRead && n.what.contains("PlayerStats")),
        "{err_kill:?}"
    );
    // Grade 1 -> 2 on Kill (after setting grade 1) never invokes PlayerStats hook!
    assert_eq!(
        vm.call(f.set, Some(tree_obj), vec![Value::Object(Some(t.b[0])), Value::Int(1)])
            .unwrap()
            .ret,
        Value::Bool(true)
    );
    assert_eq!(
        vm.call(f.upgrade, Some(tree_obj), vec![Value::Object(Some(t.b[0]))]).unwrap().ret,
        Value::Bool(true),
        "grade 1 -> 2 skips PlayerStats hook"
    );
}

#[test]
fn initialize_preflight_refuses_unloaded_globals_proficiency_and_layout_without_loading() {
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::script::ScriptToy;

    let mut st = ScriptToy::with_imports(&["Class", "ObjectProperty"]);
    let object = st.class("Object", 0);
    let skill_cls = st.class("SkillDefinition", object);
    let layout_cls = st.class("SkillTreeBranchLayoutDefinition", object);
    let gd_cls = st.class("GlobalsDefinition", object);
    let holder_cls = st.class("Holder", object);
    st.prop("Object", holder_cls, "Target", 0, object);

    let mut empty = 0i32.to_le_bytes().to_vec();
    empty.extend_from_slice(&st.none);
    let unloaded_gd = st.p.add_export(gd_cls, "UnloadedGD", empty.clone());
    let unloaded_prof = st.p.add_export(skill_cls, "UnloadedProf", empty.clone());
    let unloaded_layout = st.p.add_export(layout_cls, "UnloadedLayout", empty);

    let mut h1 = 0i32.to_le_bytes().to_vec();
    h1.extend(st.p.object_tag("Target", unloaded_gd));
    h1.extend_from_slice(&st.none);
    st.p.add_export(holder_cls, "HoldGD", h1);

    let mut h2 = 0i32.to_le_bytes().to_vec();
    h2.extend(st.p.object_tag("Target", unloaded_prof));
    h2.extend_from_slice(&st.none);
    st.p.add_export(holder_cls, "HoldProf", h2);

    let mut h3 = 0i32.to_le_bytes().to_vec();
    h3.extend(st.p.object_tag("Target", unloaded_layout));
    h3.extend_from_slice(&st.none);
    st.p.add_export(holder_cls, "HoldLayout", h3);

    let bytes = st.p.build();
    let dir = std::env::temp_dir().join(format!("ow-skills-tree-unloaded-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let defs = DefStore::from_synthetic(&dir, &[("ToyUnloaded.upk", &bytes)], IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(
        ow_object::heap::ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::standard().unwrap()),
        ParityMode::Off,
    );
    let load_target = |vm: &mut Vm, name: &str| -> ObjRef {
        let p = ow_core::ObjectPath::parse(&format!("ToyUnloaded.{name}")).unwrap();
        let h = vm.defs.find(&mut vm.space, &p).unwrap().unwrap();
        let c = vm.space.heap.get(h).unwrap().class;
        let prop = vm.space.prop(c, "Target").unwrap();
        match vm.space.read(h, PropAddr::scalar(prop)).unwrap() {
            Value::Object(Some(o)) => {
                assert!(vm.defs.is_unloaded(&vm.space, *o));
                *o
            }
            other => panic!("{other:?}"),
        }
    };
    let gd_handle = load_target(&mut vm, "HoldGD");
    let prof_handle = load_target(&mut vm, "HoldProf");
    let layout_handle = load_target(&mut vm, "HoldLayout");

    let object_cls = vm.find_class("ToyUnloaded.Object").unwrap();
    let pst_cls = vm
        .space
        .classes
        .define("WillowGame.PlayerSkillTree", Some(object_cls), vec![])
        .unwrap();
    let gd_rt = vm
        .space
        .classes
        .define(
            "WillowGame.GlobalsDefinition",
            Some(object_cls),
            vec![PropertyDecl::new(
                vm.space.names.intern("WeaponProficiencySkills"),
                PropKind::Array(Box::new(PropKind::Object { class: object_cls })),
            )],
        )
        .unwrap();
    let wg_rt = vm
        .space
        .classes
        .define(
            "WillowGame.WillowGlobals",
            Some(object_cls),
            vec![PropertyDecl::new(
                vm.space.names.intern("TheGlobalsDefinition"),
                PropKind::Object { class: object_cls },
            )],
        )
        .unwrap();
    let globals = vm.instantiate(wg_rt, "WG").unwrap();
    let wg_prop = vm.space.prop(wg_rt, "TheGlobalsDefinition").unwrap();
    vm.set_world_hooks(Rc::new(RefCell::new(GlobalsHook(globals))))
        .unwrap();
    let init = declare(&mut vm, NATIVE_PATHS[0], vec![PropKind::Object { class: object_cls }], None);
    Pack.register(&mut vm).unwrap();

    let tree_obj = vm.instantiate(pst_cls, "PST").unwrap();
    // Case A: unloaded GlobalsDefinition
    vm.space
        .write(globals, PropAddr::scalar(wg_prop), Value::Object(Some(gd_handle)))
        .unwrap();
    let before = vm.defs.load_transitions();
    let e = vm.call(init, Some(tree_obj), vec![Value::Object(None)]).unwrap_err();
    assert!(matches!(e, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{e:?}");
    assert_eq!(vm.defs.load_transitions(), before, "zero lazy loads");
    assert!(vm.defs.is_unloaded(&vm.space, gd_handle));
    assert!(install(&mut vm).unwrap().borrow().get(tree_obj).is_none());

    // Case B: unloaded WeaponProficiencySkills entry
    let gdef = vm.instantiate(gd_rt, "GD").unwrap();
    let prof_prop = vm.space.prop(gd_rt, "WeaponProficiencySkills").unwrap();
    vm.space
        .write(gdef, PropAddr::scalar(prof_prop), Value::array(vec![Value::Object(Some(prof_handle))]))
        .unwrap();
    vm.space
        .write(globals, PropAddr::scalar(wg_prop), Value::Object(Some(gdef)))
        .unwrap();
    let before = vm.defs.load_transitions();
    let e = vm.call(init, Some(tree_obj), vec![Value::Object(None)]).unwrap_err();
    assert!(matches!(e, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{e:?}");
    assert_eq!(vm.defs.load_transitions(), before, "zero lazy loads");
    assert!(vm.defs.is_unloaded(&vm.space, prof_handle));
    assert!(install(&mut vm).unwrap().borrow().get(tree_obj).is_none());

    // Case C: unloaded branch Layout
    vm.space
        .write(gdef, PropAddr::scalar(prof_prop), Value::array(vec![]))
        .unwrap();
    let br_rt = vm
        .space
        .classes
        .define(
            "WillowGame.SkillTreeBranchDefinition",
            Some(object_cls),
            vec![PropertyDecl::new(
                vm.space.names.intern("Layout"),
                PropKind::Object { class: object_cls },
            )],
        )
        .unwrap();
    let td_rt = vm
        .space
        .classes
        .define(
            "WillowGame.SkillTreeDefinition",
            Some(object_cls),
            vec![PropertyDecl::new(
                vm.space.names.intern("Root"),
                PropKind::Object { class: object_cls },
            )],
        )
        .unwrap();
    let branch = vm.instantiate(br_rt, "Br").unwrap();
    let layout_prop = vm.space.prop(br_rt, "Layout").unwrap();
    vm.space
        .write(branch, PropAddr::scalar(layout_prop), Value::Object(Some(layout_handle)))
        .unwrap();
    let tree_def = vm.instantiate(td_rt, "TD").unwrap();
    let root_prop = vm.space.prop(td_rt, "Root").unwrap();
    vm.space
        .write(tree_def, PropAddr::scalar(root_prop), Value::Object(Some(branch)))
        .unwrap();
    let before = vm.defs.load_transitions();
    let e = vm.call(init, Some(tree_obj), vec![Value::Object(Some(tree_def))]).unwrap_err();
    assert!(matches!(e, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{e:?}");
    assert_eq!(vm.defs.load_transitions(), before, "zero lazy loads");
    assert!(vm.defs.is_unloaded(&vm.space, layout_handle));
    assert!(install(&mut vm).unwrap().borrow().get(tree_obj).is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn state_natives_untouched_on_miss_and_layout_caps_match_spec() {
    let mut t = build();
    let ts = t.ts;
    let other_skill = t.fx.skill("Pkg.Unknown", "u", "SKILL_TYPE_Passive", 5);
    let other_branch = t.fx.obj("WillowGame.SkillTreeBranchDefinition", "Pkg.UnknownBranch");

    // Helper: set grades of t.b[0..4] = 1, check GetBranchState and GetTierState under 4 layout shapes.
    let layout_2 = t.fx.obj("WillowGame.SkillTreeBranchLayoutDefinition", "Pkg.Layout2");
    let rows_2 = t.fx.array(vec![t.fx.row(&ts, [true, false, true])]);
    t.fx.set(layout_2, "Tiers", rows_2);

    let layout_0 = t.fx.obj("WillowGame.SkillTreeBranchLayoutDefinition", "Pkg.Layout0");
    let rows_0 = t.fx.array(vec![t.fx.row(&ts, [false, false, false])]);
    t.fx.set(layout_0, "Tiers", rows_0);

    let layout_short = t.fx.obj("WillowGame.SkillTreeBranchLayoutDefinition", "Pkg.LayoutShort");
    let rows_short = t.fx.array(vec![]);
    t.fx.set(layout_short, "Tiers", rows_short);

    let space = std::mem::take(&mut t.fx.w.space);
    let mut vm = Vm::new(
        space,
        DefStore::new_empty(),
        Rc::new(AttributeSystem::standard().unwrap()),
        ParityMode::Off,
    );
    attach_globals(&mut vm, Some(&[]));
    let f = declare_all_tree_natives(&mut vm);
    Pack.register(&mut vm).unwrap();

    let tree_cls = vm.find_class("WillowGame.PlayerSkillTree").unwrap();
    let uninit = vm.instantiate(tree_cls, "UninitTree").unwrap();
    let sentinel_skill = Value::structure(
        f.skill_st,
        vec![
            Value::Object(Some(other_skill)),
            Value::Object(Some(other_branch)),
            Value::Int(77),
            Value::Int(88),
            Value::Bool(true),
        ],
    );
    let sentinel_branch = Value::structure(
        f.branch_st,
        vec![
            Value::Object(Some(other_branch)),
            Value::Int(91),
            Value::Int(92),
            Value::Bool(true),
        ],
    );
    let sentinel_tier = Value::structure(
        f.tier_st,
        vec![
            Value::Object(Some(other_branch)),
            Value::Int(93),
            Value::Int(94),
            Value::Bool(true),
        ],
    );

    // 1. Uninitialized tree: all three return false and leave out structs untouched.
    let r = vm
        .call(f.get_skill, Some(uninit), vec![Value::Object(Some(t.action)), sentinel_skill.clone()])
        .unwrap();
    assert_eq!(r.ret, Value::Bool(false));
    assert_eq!(r.outs[1], sentinel_skill, "uninitialized GetSkillState must not touch out");
    let r = vm
        .call(f.get_branch, Some(uninit), vec![Value::Object(Some(t.branch_b)), sentinel_branch.clone()])
        .unwrap();
    assert_eq!(r.ret, Value::Bool(false));
    assert_eq!(r.outs[1], sentinel_branch, "uninitialized GetBranchState must not touch out");
    let r = vm
        .call(
            f.get_tier,
            Some(uninit),
            vec![Value::Object(Some(t.branch_b)), Value::Int(0), sentinel_tier.clone()],
        )
        .unwrap();
    assert_eq!(r.ret, Value::Bool(false));
    assert_eq!(r.outs[2], sentinel_tier, "uninitialized GetTierState must not touch out");

    // 2. Test all 4 layout caps on BranchB (4 skills, grades 1 each, MaxGrade 5 each).
    let br_cls = vm.space.heap.get(t.branch_b).unwrap().class;
    let layout_prop = vm.space.prop(br_cls, "Layout").unwrap();
    for (label, layout_opt, expected_pts, expected_max) in [
        ("Layout == None -> cap 3", None, 3, 15),
        ("Layout 2 occupied -> cap 2", Some(layout_2), 2, 10),
        ("Layout 0 occupied -> non-empty cap 1", Some(layout_0), 1, 5),
        ("Layout shorter than tier -> default cap 3", Some(layout_short), 3, 15),
    ] {
        vm.space
            .write(t.branch_b, PropAddr::scalar(layout_prop), Value::Object(layout_opt))
            .unwrap();
        let tree_obj = vm.instantiate(tree_cls, "TreeCap").unwrap();
        vm.call(f.init, Some(tree_obj), vec![Value::Object(Some(t.tree))]).unwrap();
        for &s in &t.b {
            assert_eq!(
                vm.call(f.set, Some(tree_obj), vec![Value::Object(Some(s)), Value::Int(1)])
                    .unwrap()
                    .ret,
                Value::Bool(true)
            );
        }
        let rb = vm
            .call(f.get_branch, Some(tree_obj), vec![Value::Object(Some(t.branch_b)), sentinel_branch.clone()])
            .unwrap();
        assert_eq!(rb.ret, Value::Bool(true), "{label}");
        assert_eq!(
            rb.outs[1],
            Value::structure(
                f.branch_st,
                vec![
                    Value::Object(Some(t.branch_b)),
                    Value::Int(expected_pts),
                    Value::Int(expected_max),
                    Value::Bool(false),
                ]
            ),
            "{label}"
        );
        let rt = vm
            .call(
                f.get_tier,
                Some(tree_obj),
                vec![Value::Object(Some(t.branch_b)), Value::Int(0), sentinel_tier.clone()],
            )
            .unwrap();
        assert_eq!(rt.ret, Value::Bool(true), "{label}");
        assert_eq!(
            rt.outs[2],
            Value::structure(
                f.tier_st,
                vec![
                    Value::Object(Some(t.branch_b)),
                    Value::Int(0),
                    Value::Int(expected_pts),
                    Value::Bool(false),
                ]
            ),
            "{label}"
        );
    }

    // 3. Initialized tree: unknown/None args & negative tier leave sentinel out untouched;
    //    synthetic ServerUpgradeSkill flow (UpgradeSkill -> GetSkillState) succeeds end-to-end.
    vm.space
        .write(t.branch_b, PropAddr::scalar(layout_prop), Value::Object(None))
        .unwrap();
    let tree_obj = vm.instantiate(tree_cls, "TreeFlow").unwrap();
    vm.call(f.init, Some(tree_obj), vec![Value::Object(Some(t.tree))]).unwrap();
    for miss_skill in [Value::Object(None), Value::Object(Some(other_skill))] {
        let r = vm
            .call(f.get_skill, Some(tree_obj), vec![miss_skill, sentinel_skill.clone()])
            .unwrap();
        assert_eq!(r.ret, Value::Bool(false));
        assert_eq!(r.outs[1], sentinel_skill);
    }
    for miss_branch in [Value::Object(None), Value::Object(Some(other_branch))] {
        let r = vm
            .call(f.get_branch, Some(tree_obj), vec![miss_branch, sentinel_branch.clone()])
            .unwrap();
        assert_eq!(r.ret, Value::Bool(false));
        assert_eq!(r.outs[1], sentinel_branch);
    }
    for bad_tier in [-1, 9] {
        let r = vm
            .call(
                f.get_tier,
                Some(tree_obj),
                vec![Value::Object(Some(t.branch_b)), Value::Int(bad_tier), sentinel_tier.clone()],
            )
            .unwrap();
        assert_eq!(r.ret, Value::Bool(false));
        assert_eq!(r.outs[2], sentinel_tier);
    }
    // Synthetic ServerUpgradeSkill: UpgradeSkill(action) -> GetSkillState(action)
    assert_eq!(
        vm.call(f.upgrade, Some(tree_obj), vec![Value::Object(Some(t.action))]).unwrap().ret,
        Value::Bool(true)
    );
    let r = vm
        .call(f.get_skill, Some(tree_obj), vec![Value::Object(Some(t.action)), sentinel_skill])
        .unwrap();
    assert_eq!(r.ret, Value::Bool(true));
    let root_obj = install(&mut vm).unwrap().borrow().get(tree_obj).unwrap().def().branches[0].object;
    assert_eq!(
        r.outs[1],
        Value::structure(
            f.skill_st,
            vec![
                Value::Object(Some(t.action)),
                Value::Object(Some(root_obj)),
                Value::Int(0),
                Value::Int(1),
                Value::Bool(true),
            ]
        )
    );
}

#[test]
fn reference_mode_leaves_new_tree_natives_unbound_and_initialize_none_legacy() {
    let mut t = build();
    let space = std::mem::take(&mut t.fx.w.space);
    let mut vm = Vm::new(
        space,
        DefStore::new_empty(),
        Rc::new(AttributeSystem::standard().unwrap()),
        ParityMode::Reference,
    );
    let f = declare_all_tree_natives(&mut vm);
    Pack.register(&mut vm).unwrap();
    for id in [f.get_skill, f.get_branch, f.get_tier, f.reg_listener, f.unreg_listener] {
        let key = vm.function(id).unwrap().native_key.clone().unwrap();
        assert!(!vm.has_native(&key), "{key} must stay unbound in Reference");
    }
    let tree_cls = vm.find_class("WillowGame.PlayerSkillTree").unwrap();
    let tree_obj = vm.instantiate(tree_cls, "RefTree").unwrap();
    let e = vm.call(f.init, Some(tree_obj), vec![Value::Object(None)]).unwrap_err();
    assert!(
        matches!(e, VmError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("no definition")),
        "{e:?}"
    );
}

/// Helper: declares `AllSkillsOfType`, `AllSkills`, and `HasTrainedASkillOfType` on `WillowGame.PlayerSkillTree`.
fn declare_query_natives(
    vm: &mut Vm,
) -> (
    ow_object::ids::FuncId,
    ow_object::ids::FuncId,
    ow_object::ids::FuncId,
    ow_object::ids::FuncId,
) {
    let class = vm.find_class("WillowGame.PlayerSkillTree").unwrap();
    let object = vm.find_class("Core.Object").unwrap();
    let obj_kind = PropKind::Object { class: object };
    let byte_kind = PropKind::Byte { enum_: None };

    let p_type = PropertyDecl::new(vm.space.names.intern("SkillType"), byte_kind.clone()).with_flags(PropertyDecl::PARAM);
    let p_out = PropertyDecl::new(vm.space.names.intern("SkillDef"), obj_kind.clone())
        .with_flags(PropertyDecl::PARAM | PropertyDecl::OUT);
    let all_of_type = vm
        .declare_function(
            FunctionDecl::native(
                ow_core::ObjectPath::parse(ALL_SKILLS_OF_TYPE).unwrap(),
                "PlayerSkillTree.AllSkillsOfType(byte,object)",
            )
            .with_owner(class)
            .with_params(vec![p_type, p_out]),
        )
        .unwrap();

    let p_out_all = PropertyDecl::new(vm.space.names.intern("SkillDef"), obj_kind)
        .with_flags(PropertyDecl::PARAM | PropertyDecl::OUT);
    let all_skills = vm
        .declare_function(
            FunctionDecl::native(
                ow_core::ObjectPath::parse(ALL_SKILLS).unwrap(),
                "PlayerSkillTree.AllSkills(object)",
            )
            .with_owner(class)
            .with_params(vec![p_out_all]),
        )
        .unwrap();

    let trained = declare(vm, HAS_TRAINED_OF_TYPE, vec![byte_kind], Some(PropKind::Bool));
    let get_action = declare(vm, GET_ACTION_SKILL, vec![], Some(PropKind::Object { class: object }));
    (all_of_type, all_skills, trained, get_action)
}

/// NATIVE_L3_L5_TAIL.md §3 & NATIVE_ADD_HIT_LOCATION.md §3.1: a freshly allocated, uninitialized `PlayerSkillTree`
/// yields 0 iterations (`OutSkill = None`) for `AllSkillsOfType` and `AllSkills`, returns `false` for
/// `HasTrainedASkillOfType` across all 5 `ESkillType` values including `Proficiency`, and returns `None` for
/// `GetActionSkill` with zero writes and zero loads, while `UpgradeSkill`/etc. still refuse with `NotRead`.
#[test]
fn uninitialized_tree_iterators_and_has_trained_yield_empty_and_false() {
    use ow_vm::api::{Arg, NativeCall, audit_new_vms};

    let mut t = build();
    let space = std::mem::take(&mut t.fx.w.space);
    audit_new_vms(true);
    let mut vm = Vm::new(
        space,
        DefStore::new_empty(),
        Rc::new(AttributeSystem::standard().unwrap()),
        ParityMode::Off,
    );
    audit_new_vms(false);

    let (all_of_type, all_skills, trained, get_action) = declare_query_natives(&mut vm);
    let object = vm.find_class("Core.Object").unwrap();
    let up = declare(
        &mut vm,
        "WillowGame.PlayerSkillTree.UpgradeSkill",
        vec![PropKind::Object { class: object }],
        Some(PropKind::Bool),
    );
    let init_fn = declare(
        &mut vm,
        "WillowGame.PlayerSkillTree.Initialize",
        vec![PropKind::Object { class: object }],
        None,
    );

    // Register BOTH init::Pack (as combat-run does) and tree::Pack: idempotent, zero duplicate iterators, zero shadows.
    init::Pack.register(&mut vm).unwrap();
    Pack.register(&mut vm).unwrap();
    assert!(vm.native_shadows().is_empty(), "shadows: {:?}", vm.native_shadows());

    let class = vm.find_class("WillowGame.PlayerSkillTree").unwrap();
    let tree_obj = vm.instantiate(class, "FreshTree").unwrap();

    let writes_before = vm.space.heap.committed_writes();

    // Every ESkillType 0..=4 including Proficiency (4) yields 0 items and false with 0 heap writes.
    let it_of_type = vm.iterator_for(all_of_type).expect("AllSkillsOfType bound");
    for skill_type in 0u8..=4u8 {
        let mut call = NativeCall::new(
            &mut vm,
            all_of_type,
            Some(tree_obj),
            vec![Arg::new(Value::Byte(skill_type), false, true), Arg::new(Value::None, true, true)],
        );
        let res = it_of_type(&mut call).unwrap();
        assert_eq!(res.out_param, 1);
        assert!(res.items.is_empty(), "skill_type={skill_type}");

        assert_eq!(
            vm.call(trained, Some(tree_obj), vec![Value::Byte(skill_type)]).unwrap().ret,
            Value::Bool(false),
            "skill_type={skill_type}"
        );
    }

    let it_all = vm.iterator_for(all_skills).expect("AllSkills bound");
    let mut call = NativeCall::new(
        &mut vm,
        all_skills,
        Some(tree_obj),
        vec![Arg::new(Value::None, true, true)],
    );
    let res = it_all(&mut call).unwrap();
    assert_eq!(res.out_param, 0);
    assert!(res.items.is_empty());

    // Out-of-bounds SkillType byte -> VmError::Script.
    let mut bad_call = NativeCall::new(
        &mut vm,
        all_of_type,
        Some(tree_obj),
        vec![Arg::new(Value::Byte(5), false, true), Arg::new(Value::None, true, true)],
    );
    assert!(matches!(it_of_type(&mut bad_call), Err(VmError::Script { .. })));
    assert!(matches!(
        vm.call(trained, Some(tree_obj), vec![Value::Byte(5)]),
        Err(VmError::Script { .. })
    ));

    // Uninitialized GetActionSkill returns None with 0 writes and 0 loads (NATIVE_ADD_HIT_LOCATION.md §3.1).
    let loads_before = vm.defs.load_transitions();
    assert_eq!(
        vm.call(get_action, Some(tree_obj), vec![]).unwrap().ret,
        Value::Object(None)
    );
    assert_eq!(vm.defs.load_transitions(), loads_before);

    // Uninitialized UpgradeSkill in Off returns false with 0 writes (NATIVE_MAYA_SKILL_TREE_GAPS.md §1.2 item 2, §1.3).
    assert_eq!(
        vm.call(up, Some(tree_obj), vec![Value::Object(Some(t.action))]).unwrap().ret,
        Value::Bool(false)
    );

    assert_eq!(vm.space.heap.committed_writes(), writes_before, "preflight & empty queries wrote nothing");

    // Once initialized (with globals supplying empty WeaponProficiencySkills): GetActionSkill returns the recorded
    // action skill, AllSkillsOfType yields skills of that type, and Proficiency (4) yields empty with no NotRead.
    attach_globals(&mut vm, Some(&[]));
    vm.call(init_fn, Some(tree_obj), vec![Value::Object(Some(t.tree))]).unwrap();
    assert_eq!(
        vm.call(get_action, Some(tree_obj), vec![]).unwrap().ret,
        Value::Object(Some(t.action))
    );
    let mut call_action = NativeCall::new(
        &mut vm,
        all_of_type,
        Some(tree_obj),
        vec![Arg::new(Value::Byte(1), false, true), Arg::new(Value::None, true, true)],
    );
    let action_items = it_of_type(&mut call_action).unwrap().items;
    assert_eq!(action_items, vec![Value::Object(Some(t.action))]);

    let mut call_prof = NativeCall::new(
        &mut vm,
        all_of_type,
        Some(tree_obj),
        vec![Arg::new(Value::Byte(4), false, true), Arg::new(Value::None, true, true)],
    );
    assert!(it_of_type(&mut call_prof).unwrap().items.is_empty());
}

/// NATIVE_L3_L5_TAIL.md §3: unloaded `PlayerSkillTree` refuses with `NotRead` before writing; in `ParityMode::Reference`,
/// `init::Pack` binds none of these queries, while `tree::Pack` keeps `origin/main`'s Reference bindings for
/// `GetActionSkill` and `HasTrainedASkillOfType` (and leaves `AllSkillsOfType` and `AllSkills` unbound).
#[test]
fn uninitialized_tree_unloaded_not_read_and_reference_unchanged() {
    use ow_vm::api::{Arg, NativeCall};

    let mut t = build();
    let space = std::mem::take(&mut t.fx.w.space);
    let mut vm_ref = Vm::new(
        space.clone(),
        DefStore::new_empty(),
        Rc::new(AttributeSystem::standard().unwrap()),
        ParityMode::Reference,
    );
    let (all_of_type_r, all_skills_r, trained_r, get_action_r) = declare_query_natives(&mut vm_ref);
    init::Pack.register(&mut vm_ref).unwrap();
    assert!(!vm_ref.is_bound(get_action_r), "Reference init::Pack leaves GetActionSkill unbound");
    assert!(!vm_ref.is_bound(trained_r), "Reference init::Pack leaves HasTrainedASkillOfType unbound");
    Pack.register(&mut vm_ref).unwrap();
    assert!(vm_ref.iterator_for(all_of_type_r).is_none(), "Reference leaves AllSkillsOfType unbound");
    assert!(vm_ref.iterator_for(all_skills_r).is_none(), "Reference leaves AllSkills unbound");
    assert!(vm_ref.is_bound(get_action_r), "Reference tree::Pack binds GetActionSkill");
    assert!(vm_ref.is_bound(trained_r), "Reference tree::Pack binds HasTrainedASkillOfType");
    let ref_cls = vm_ref.find_class("WillowGame.PlayerSkillTree").unwrap();
    let ref_tree = vm_ref.instantiate(ref_cls, "RefUninitTree").unwrap();
    assert!(
        matches!(
            vm_ref.call(get_action_r, Some(ref_tree), vec![]),
            Err(VmError::NotYet(ref n)) if n.missing == Missing::NotRead
        ),
        "Reference tree::Pack keeps legacy uninitialized GetActionSkill NotRead"
    );
    assert!(
        matches!(
            vm_ref.call(trained_r, Some(ref_tree), vec![Value::Byte(1)]),
            Err(VmError::NotYet(ref n)) if n.missing == Missing::NotRead
        ),
        "Reference tree::Pack keeps legacy uninitialized HasTrainedASkillOfType NotRead"
    );

    // Reverse registration order (tree::Pack -> init::Pack) in Off: ZERO native shadows!
    let mut vm_rev = Vm::new(
        space.clone(),
        DefStore::new_empty(),
        Rc::new(AttributeSystem::standard().unwrap()),
        ParityMode::Off,
    );
    let _ = declare_query_natives(&mut vm_rev);
    vm_rev.audit_native_shadows();
    Pack.register(&mut vm_rev).unwrap();
    init::Pack.register(&mut vm_rev).unwrap();
    assert!(vm_rev.native_shadows().is_empty(), "reverse shadows: {:?}", vm_rev.native_shadows());

    // Short-slot (unloaded stand-in) receiver in Off -> NotRead.
    let mut vm = Vm::new(
        space,
        DefStore::new_empty(),
        Rc::new(AttributeSystem::standard().unwrap()),
        ParityMode::Off,
    );
    let (all_of_type, all_skills, trained, get_action) = declare_query_natives(&mut vm);
    init::Pack.register(&mut vm).unwrap();
    let class = vm.find_class("WillowGame.PlayerSkillTree").unwrap();
    let unloaded = vm.instantiate(class, "UnloadedTree").unwrap();
    // Simulate a slotless unloaded stand-in by adding a property or using a subclass with slots then truncating.
    let obj_cls = vm.find_class("Core.Object").unwrap();
    let sub_cls = vm
        .space
        .classes
        .define(
            "WillowGame.ToyPlayerSkillTree",
            Some(class),
            vec![PropertyDecl::new(vm.space.names.intern("Extra"), PropKind::Object { class: obj_cls })],
        )
        .unwrap();
    let standin = vm.instantiate(sub_cls, "Standin").unwrap();
    vm.space.heap.get_mut(standin).unwrap().slots.clear();
    let _ = unloaded;

    let it_of_type = vm.iterator_for(all_of_type).unwrap();
    let mut c1 = NativeCall::new(
        &mut vm,
        all_of_type,
        Some(standin),
        vec![Arg::new(Value::Byte(0), false, true), Arg::new(Value::None, true, true)],
    );
    assert!(matches!(it_of_type(&mut c1), Err(VmError::NotYet(ref n)) if n.missing == Missing::NotRead));

    let it_all = vm.iterator_for(all_skills).unwrap();
    let mut c2 = NativeCall::new(&mut vm, all_skills, Some(standin), vec![Arg::new(Value::None, true, true)]);
    assert!(matches!(it_all(&mut c2), Err(VmError::NotYet(ref n)) if n.missing == Missing::NotRead));

    assert!(matches!(
        vm.call(trained, Some(standin), vec![Value::Byte(0)]),
        Err(VmError::NotYet(ref n)) if n.missing == Missing::NotRead
    ));
    assert!(matches!(
        vm.call(get_action, Some(standin), vec![]),
        Err(VmError::NotYet(ref n)) if n.missing == Missing::NotRead
    ));

    // Reflected Skills + FirstSkillTypeIndex[5] bounds check on uninitialized subclass (NATIVE_ADD_HIT_LOCATION.md §3.1).
    let skill_data_st = vm
        .space
        .classes
        .define_struct(
            "WillowGame.PlayerSkillTree.PlayerSkillTreeSkillData",
            None,
            vec![PropertyDecl::new(
                vm.space.names.intern("Definition"),
                PropKind::Object { class: obj_cls },
            )],
        )
        .unwrap();
    let reflected_cls = vm
        .space
        .classes
        .define(
            "WillowGame.ToyReflectedSkillTree",
            Some(class),
            vec![
                PropertyDecl::new(
                    vm.space.names.intern("Skills"),
                    PropKind::Array(Box::new(PropKind::Struct(skill_data_st))),
                ),
                PropertyDecl::new(vm.space.names.intern("FirstSkillTypeIndex"), PropKind::Int).with_array_dim(5),
            ],
        )
        .unwrap();
    let rtree = vm.instantiate(reflected_cls, "ReflectedTree").unwrap();
    let p_skills = vm.space.prop(reflected_cls, "Skills").unwrap();
    let p_idx = vm.space.prop(reflected_cls, "FirstSkillTypeIndex").unwrap();
    // Empty Skills + default FirstSkillTypeIndex[1] == 0 -> null SkillDefinition object reference.
    assert_eq!(vm.call(get_action, Some(rtree), vec![]).unwrap().ret, Value::Object(None));
    // Non-empty Skills + out-of-bounds index (-1) -> null SkillDefinition object reference; in-bounds index (0) -> Skills[0].Definition.
    let entry = Value::structure(skill_data_st, vec![Value::Object(Some(t.action))]);
    vm.space.write(rtree, PropAddr::scalar(p_skills), Value::array(vec![entry])).unwrap();
    vm.space.write(rtree, PropAddr::element(p_idx, 1), Value::Int(-1)).unwrap();
    assert_eq!(vm.call(get_action, Some(rtree), vec![]).unwrap().ret, Value::Object(None));
    vm.space.write(rtree, PropAddr::element(p_idx, 1), Value::Int(0)).unwrap();
    assert_eq!(vm.call(get_action, Some(rtree), vec![]).unwrap().ret, Value::Object(Some(t.action)));

    // NATIVE_L3_L5_TAIL.md §3 & §7.1: `AllSkills` starts at slot 0 with NO `FirstSkillTypeIndex` lookup or
    // validation — succeeds on a synthetic tree declaring empty `Skills` without `FirstSkillTypeIndex`.
    let skills_only_cls = vm
        .space
        .classes
        .define(
            "WillowGame.ToySkillsOnlyTree",
            Some(class),
            vec![PropertyDecl::new(
                vm.space.names.intern("Skills"),
                PropKind::Array(Box::new(PropKind::Struct(skill_data_st))),
            )],
        )
        .unwrap();
    let skills_only = vm.instantiate(skills_only_cls, "SkillsOnlyTree").unwrap();
    let it_all = vm.iterator_for(all_skills).unwrap();
    let mut c_only = NativeCall::new(&mut vm, all_skills, Some(skills_only), vec![Arg::new(Value::None, true, true)]);
    let res_only = it_all(&mut c_only).unwrap();
    assert_eq!(res_only.out_param, 0);
    assert!(res_only.items.is_empty());
}

/// PR #881 r1 finding 6 + #889 (`NATIVE_L3_L5_TAIL.md` §3): `PlayerSkillTree.AllSkillsOfType(byte, out SkillDefinition)`
/// yields 0 iterations on an uninitialized tree, iterates `ow_skills::tree::Trees` after `PlayerSkillTree.Initialize`,
/// enforces the proficiency policy, composes idempotently across `tree::Pack` + `tree::init::Pack` with zero native
/// shadows, and stays unbound in `ParityMode::Reference`.
#[test]
fn all_skills_of_type_iterates_initialized_trees_and_enforces_proficiency_policy() {
    use ow_object::heap::ObjectSpace;
    use ow_object::ids::PropAddr;
    use ow_package::testkit::Export;
    use ow_package::testkit::reflect::{toy_array_of, toy_struct};
    use ow_package::testkit::script::{Asm, CPF_OUT, FunctionSpec, Param, ScriptToy};
    use ow_vm::api::StubPolicy;

    let dir = std::env::temp_dir().join(format!(
        "ow-skills-all-of-type-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let pkg_bytes = {
        let mut s = ScriptToy::new(&["Object", "Bool", "Int", "Float", "Str", "Byte", "Struct", "Array"]);
        let object = s.class("Object", 0);
        let enum_cls = s.p.add_import("Core", "Class", 0, "Enum");
        let make_enum = |s: &mut ScriptToy, owner: i32, name: &str, vals: &[&str]| -> i32 {
            let mut pl = Vec::new();
            pl.extend_from_slice(&0i32.to_le_bytes());
            pl.extend_from_slice(&s.p.fname("None", 0));
            pl.extend_from_slice(&0i32.to_le_bytes());
            pl.extend_from_slice(&i32::try_from(vals.len()).unwrap().to_le_bytes());
            for v in vals {
                pl.extend_from_slice(&s.p.fname(v, 0));
            }
            let mut e = Export::new(enum_cls, name, pl);
            e.outer = owner;
            s.p.add_export_with(e)
        };

        let skill_def = s.class("SkillDefinition", object);
        let st_enum = make_enum(
            &mut s,
            skill_def,
            "ESkillType",
            &[
                "SKILL_TYPE_Passive",
                "SKILL_TYPE_Action",
                "SKILL_TYPE_ActionAugment",
                "SKILL_TYPE_Kill",
                "SKILL_TYPE_Proficiency",
            ],
        );
        let dur_enum = make_enum(
            &mut s,
            skill_def,
            "EEffectDurationType",
            &["DURATION_Infinite", "DURATION_Timed"],
        );
        let eff_struct = toy_struct(&mut s, skill_def, "SkillEffectData", None);
        s.prop("Str", skill_def, "SkillName", 0, 0);
        s.prop("Byte", skill_def, "SkillType", 0, st_enum);
        s.prop("Byte", skill_def, "DurationType", 0, dur_enum);
        s.prop("Int", skill_def, "MaxGrade", 0, 0);
        s.prop("Float", skill_def, "InitialDuration", 0, 0);
        s.prop("Int", skill_def, "DefaultStartingGrade", 0, 0);
        s.prop("Bool", skill_def, "bSubjectToGradeRules", 0, 0);
        s.prop("Bool", skill_def, "bCanBeToggledOff", 0, 0);
        s.prop("Object", skill_def, "ActionSkillArchetype", 0, object);
        toy_array_of(&mut s, skill_def, "SkillEffectDefinitions", "Struct", eff_struct);
        toy_array_of(&mut s, skill_def, "SkillConstraints", "Struct", eff_struct);
        toy_array_of(&mut s, skill_def, "SkillEffectPresentations", "Object", object);

        let branch_def = s.class("SkillTreeBranchDefinition", object);
        let tier_struct = toy_struct(&mut s, branch_def, "SkillTreeTier", None);
        toy_array_of(&mut s, tier_struct, "Skills", "Object", skill_def);
        s.prop("Int", tier_struct, "PointsToUnlockNextTier", 0, 0);
        toy_array_of(&mut s, branch_def, "Tiers", "Struct", tier_struct);
        toy_array_of(&mut s, branch_def, "Children", "Object", branch_def);
        s.prop("Object", branch_def, "Layout", 0, object);

        let tree_def = s.class("SkillTreeDefinition", object);
        s.prop("Object", tree_def, "Root", 0, branch_def);

        let pst = s.class("PlayerSkillTree", object);
        let out_arr = toy_array_of(&mut s, pst, "Collected", "Object", skill_def);
        let cur_field = s.prop("Object", pst, "CurSkill", 0, skill_def);
        let init_params = vec![Param {
            type_ref: tree_def,
            ..Param::new("Object", "SkillTreeDef")
        }];
        s.function(
            pst,
            "Initialize",
            &init_params,
            None,
            &[],
            &FunctionSpec::new(0x400 | 0x20000, "Initialize"),
            |_| None,
        );
        let iter_params = vec![
            Param::new("Byte", "SkillType"),
            Param {
                flags: CPF_OUT,
                type_ref: skill_def,
                ..Param::new("Object", "SkillDef")
            },
        ];
        let iter_ids = s.function(
            pst,
            "AllSkillsOfType",
            &iter_params,
            None,
            &[],
            &FunctionSpec::new(0x400 | 0x20000 | 0x4, "AllSkillsOfType"),
            |_| None,
        );
        let collect_params = vec![Param::new("Byte", "Wanted")];
        s.function(
            pst,
            "CollectByType",
            &collect_params,
            None,
            &[],
            &FunctionSpec::new(0x1 | 0x2 | 0x20000, "CollectByType"),
            |ctx| {
                let p_wanted = ctx.children.iter().find(|(n, _)| n == "Wanted").unwrap().1;
                let mut a = Asm::new();
                a.stmt().raw(&[0x2F]).final_function(iter_ids.function, |a| {
                    a.local(p_wanted).instance(cur_field);
                });
                let end_pos = a.bytes.len();
                a.w(0);
                a.stmt().raw(&[0x55]).instance(out_arr).w(0).instance(cur_field).raw(&[0x16]);
                a.stmt().raw(&[0x31]);
                a.patch(end_pos);
                a.stmt().raw(&[0x30]);
                a.stmt().return_nothing();
                a.end();
                Some(a)
            },
        );
        s.build()
    };
    std::fs::write(dir.join("WillowGame.upk"), pkg_bytes).unwrap();

    // 1. Reference mode binds nothing for AllSkillsOfType.
    {
        let defs_ref = DefStore::open(
            dir.clone(),
            ow_defs::identity::IdentityPolicy::FirstInScanOrder,
            ParityMode::Reference,
        )
        .unwrap();
        let mut vm_ref = Vm::new(
            ObjectSpace::new(),
            defs_ref,
            Rc::new(AttributeSystem::standard().unwrap()),
            ParityMode::Reference,
        );
        Pack.register(&mut vm_ref).unwrap();
        init::Pack.register(&mut vm_ref).unwrap();
        let iter_f = vm_ref.find_function("WillowGame.PlayerSkillTree.AllSkillsOfType").unwrap();
        assert!(vm_ref.iterator_for(iter_f).is_none(), "Reference must leave AllSkillsOfType unbound");
    }

    // 2. Off mode: initialize via `PlayerSkillTree.Initialize`, then iterate with `foreach AllSkillsOfType`!
    let defs = DefStore::open(
        dir,
        ow_defs::identity::IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::standard().unwrap()),
        ParityMode::Off,
    )
    .with_stub_policy(StubPolicy::refuse_all());
    ow_vm::natives_core::register(&mut vm).unwrap();
    // Install engine globals with a resident GlobalsDefinition holding empty WeaponProficiencySkills so Off
    // `PlayerSkillTree.Initialize` reads empty proficiencies cleanly (NATIVE_MAYA_SKILL_TREE_GAPS.md §1.2,
    // NATIVE_WILLOW_GLOBALS.md §6.2).
    let g_cls = vm
        .space
        .classes
        .define("Test.ToyGlobals", None, vec![])
        .unwrap();
    let gd_cls = vm
        .space
        .classes
        .define(
            "WillowGame.GlobalsDefinition",
            Some(g_cls),
            vec![ow_object::layout::PropertyDecl::new(
                vm.space.names.intern("WeaponProficiencySkills"),
                PropKind::Array(Box::new(PropKind::Object { class: g_cls })),
            )],
        )
        .unwrap();
    let g_cls_with_def = vm
        .space
        .classes
        .define(
            "WillowGame.WillowGlobals",
            Some(g_cls),
            vec![ow_object::layout::PropertyDecl::new(
                vm.space.names.intern("TheGlobalsDefinition"),
                PropKind::Object { class: gd_cls },
            )],
        )
        .unwrap();
    let gd_obj = vm.instantiate(gd_cls, "ToyGlobalsDef_0").unwrap();
    let g_obj = vm.instantiate(g_cls_with_def, "ToyGlobals_0").unwrap();
    let p_gd = vm.space.prop(g_cls_with_def, "TheGlobalsDefinition").unwrap();
    vm.space
        .write(g_obj, PropAddr::scalar(p_gd), Value::Object(Some(gd_obj)))
        .unwrap();
    vm.set_world_hooks(Rc::new(RefCell::new(GlobalsHook(g_obj))))
        .unwrap();
    // Both tree::Pack and tree::init::Pack compose cleanly with zero duplicate iterator error.
    Pack.register(&mut vm).unwrap();
    init::Pack.register(&mut vm).unwrap();

    let sd_cls = vm.find_class("WillowGame.SkillDefinition").unwrap();
    let br_cls = vm.find_class("WillowGame.SkillTreeBranchDefinition").unwrap();
    let td_cls = vm.find_class("WillowGame.SkillTreeDefinition").unwrap();
    let pst_cls = vm.find_class("WillowGame.PlayerSkillTree").unwrap();

    let make_skill = |vm: &mut Vm, name: &str, ty: u8| -> ObjRef {
        let o = vm.instantiate(sd_cls, name).unwrap();
        let p_ty = vm.space.prop(sd_cls, "SkillType").unwrap();
        let p_mg = vm.space.prop(sd_cls, "MaxGrade").unwrap();
        vm.space.write(o, PropAddr::scalar(p_ty), Value::Byte(ty)).unwrap();
        vm.space.write(o, PropAddr::scalar(p_mg), Value::Int(5)).unwrap();
        o
    };
    let s_action = make_skill(&mut vm, "ActSkill", 1);
    let s_passive = make_skill(&mut vm, "PassSkill", 0);
    let s_kill1 = make_skill(&mut vm, "KillSkill1", 3);
    let s_kill2 = make_skill(&mut vm, "KillSkill2", 3);

    let root = vm.instantiate(br_cls, "RootBranch").unwrap();
    let p_tiers = vm.space.prop(br_cls, "Tiers").unwrap();
    let PropKind::Array(tier_k) = vm.space.classes.decl(p_tiers).unwrap().kind.clone() else { panic!() };
    let tier0 = vm.space.classes.zero_value(&tier_k);
    let tier_struct = {
        let s = tier0.as_struct().unwrap();
        let mut fields = s.fields.clone();
        let layout = vm.space.classes.struct_layout(s.ty).unwrap();
        let skills_idx = layout.field(vm.space.names.find("Skills").unwrap()).unwrap().0 as usize;
        fields[skills_idx] = Value::array(vec![
            Value::Object(Some(s_action)),
            Value::Object(Some(s_passive)),
            Value::Object(Some(s_kill1)),
            Value::Object(Some(s_kill2)),
        ]);
        Value::Struct(Rc::new(ow_object::value::StructValue { ty: s.ty, fields }))
    };
    vm.space.write(root, PropAddr::scalar(p_tiers), Value::array(vec![tier_struct])).unwrap();
    let tree_def_obj = vm.instantiate(td_cls, "TreeDef").unwrap();
    let p_root = vm.space.prop(td_cls, "Root").unwrap();
    vm.space.write(tree_def_obj, PropAddr::scalar(p_root), Value::Object(Some(root))).unwrap();

    let tree_obj = vm.instantiate(pst_cls, "PST").unwrap();
    let f_init = vm.find_function("WillowGame.PlayerSkillTree.Initialize").unwrap();
    let f_collect = vm.find_function("WillowGame.PlayerSkillTree.CollectByType").unwrap();
    let p_collected = vm.space.prop(pst_cls, "Collected").unwrap();

    // Uninitialized tree yields 0 iterations (NATIVE_L3_L5_TAIL.md §3).
    vm.call(f_collect, Some(tree_obj), vec![Value::Byte(3)]).unwrap();
    assert_eq!(
        vm.space.read(tree_obj, PropAddr::scalar(p_collected)).unwrap().clone(),
        Value::array(vec![])
    );

    // Initialize through `PlayerSkillTree.Initialize` (populates `ow_skills::tree::Trees`)!
    vm.call(f_init, Some(tree_obj), vec![Value::Object(Some(tree_def_obj))]).unwrap();

    // Query Kill (3) via foreach -> yields [s_kill1, s_kill2] in tree order!
    vm.call(f_collect, Some(tree_obj), vec![Value::Byte(3)]).unwrap();
    assert_eq!(
        vm.space.read(tree_obj, PropAddr::scalar(p_collected)).unwrap().clone(),
        Value::array(vec![Value::Object(Some(s_kill1)), Value::Object(Some(s_kill2))])
    );

    // Query Action (1) via foreach -> yields [s_action]!
    vm.space.write(tree_obj, PropAddr::scalar(p_collected), Value::array(vec![])).unwrap();
    vm.call(f_collect, Some(tree_obj), vec![Value::Byte(1)]).unwrap();
    assert_eq!(
        vm.space.read(tree_obj, PropAddr::scalar(p_collected)).unwrap().clone(),
        Value::array(vec![Value::Object(Some(s_action))])
    );

    // Query Proficiency (4) on the Off-initialized tree (proficiencies_read == true, empty list) -> [].
    vm.space.write(tree_obj, PropAddr::scalar(p_collected), Value::array(vec![])).unwrap();
    vm.call(f_collect, Some(tree_obj), vec![Value::Byte(4)]).unwrap();
    assert_eq!(
        vm.space.read(tree_obj, PropAddr::scalar(p_collected)).unwrap().clone(),
        Value::array(vec![])
    );

    // Query Proficiency (4) on a tree built without proficiencies (proficiencies_read == false) -> NotRead!
    let tree_no_prof = vm.instantiate(pst_cls, "PSTNoProf").unwrap();
    let built_no_prof = {
        let mut cx = EvalCx::new(&mut vm);
        let d = read_tree(&mut cx, tree_def_obj).unwrap();
        SkillTree::initialize(&mut cx, d, None).unwrap()
    };
    install(&mut vm).unwrap().borrow_mut().put(tree_no_prof, built_no_prof);
    let err = vm.call(f_collect, Some(tree_no_prof), vec![Value::Byte(4)]).unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{err:?}");

    // Out-of-range ESkillType byte -> Script error.
    let err = vm.call(f_collect, Some(tree_obj), vec![Value::Byte(9)]).unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "{err:?}");
}

#[test]
fn require_resident_refuses_slotless_stand_in_write_free() {
    let t = build();
    let cls = t.fx.w.space.heap.get(t.tree).unwrap().class;
    let mut vm = Vm::new(
        t.fx.w.space,
        DefStore::new_empty(),
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let slotless = vm
        .space
        .alloc_stand_in(cls, "SlotlessTree", ow_object::heap::Origin::Default { class: cls })
        .unwrap();
    let before = vm.space.heap.committed_writes();
    let err = require_resident(&vm, slotless, "test slotless tree").unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{err:?}");
    assert_eq!(vm.space.heap.committed_writes(), before);
}

#[test]
fn preflight_branch_resident_propagates_malformed_tier_skills_field_error() {
    let mut t = build();
    let bad_tier_struct = t
        .fx
        .w
        .space
        .classes
        .define_struct("Test.BadTierStruct", None, vec![])
        .unwrap();
    let bad_branch_cls = t
        .fx
        .w
        .space
        .classes
        .define(
            "Test.BadTierBranch",
            None,
            vec![PropertyDecl::new(
                t.fx.w.space.names.intern("Tiers"),
                PropKind::Array(Box::new(PropKind::Struct(bad_tier_struct))),
            )],
        )
        .unwrap();
    let bad_branch = t
        .fx
        .w
        .space
        .alloc(bad_branch_cls, "BadBranch", None, ow_object::heap::Origin::Runtime)
        .unwrap();
    let tiers_prop = t.fx.w.space.prop(bad_branch_cls, "Tiers").unwrap();
    let bad_tier = t
        .fx
        .w
        .space
        .classes
        .zero_value(&PropKind::Struct(bad_tier_struct));
    t.fx.w
        .space
        .write(bad_branch, ow_object::ids::PropAddr::scalar(tiers_prop), Value::array(vec![bad_tier]))
        .unwrap();
    let vm = Vm::new(
        t.fx.w.space,
        DefStore::new_empty(),
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let before = vm.space.heap.committed_writes();
    let mut visited = Vec::new();
    let err = preflight_branch_resident(&vm, bad_branch, &mut visited, 0).unwrap_err();
    assert!(
        matches!(err, VmError::Attr(ow_attr::api::AttrError::BadData { .. })),
        "expected malformed tier Skills field error to propagate from preflight, got {err:?}"
    );
    assert_eq!(vm.space.heap.committed_writes(), before);
}

#[test]
fn register_query_natives_skips_missing_willowgame_upk_and_propagates_corrupt_upk() {
    use ow_object::heap::ObjectSpace;
    use ow_package::testkit::script::ScriptToy;

    let base = std::env::temp_dir().join(format!(
        "ow-skills-pkg-not-found-{}",
        std::process::id(),
    ));
    let dir_missing = base.join("missing");
    let dir_corrupt = base.join("corrupt");
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&dir_missing).unwrap();
    std::fs::create_dir_all(&dir_corrupt).unwrap();

    // Minimal valid Engine.upk only (no WillowGame.upk).
    let engine_bytes = {
        let mut s = ScriptToy::new(&["Object"]);
        let _ = s.class("Object", 0);
        s.build()
    };
    std::fs::write(dir_missing.join("Engine.upk"), &engine_bytes).unwrap();
    std::fs::write(dir_corrupt.join("Engine.upk"), &engine_bytes).unwrap();
    // Corrupt WillowGame.upk in dir_corrupt (invalid header bytes).
    std::fs::write(dir_corrupt.join("WillowGame.upk"), b"NOT_A_VALID_UPK").unwrap();

    // 1. Missing WillowGame.upk: register_query_natives skips cleanly without failing.
    {
        let defs = DefStore::open(
            dir_missing.clone(),
            ow_defs::identity::IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .unwrap();
        let mut vm = Vm::new(
            ObjectSpace::new(),
            defs,
            Rc::new(AttributeSystem::standard().unwrap()),
            ParityMode::Off,
        );
        register_query_natives(&mut vm).unwrap();
    }

    // 2. Missing WillowGame.upk + manually declared in-memory AllSkillsOfType: still binds it!
    {
        let defs = DefStore::open(
            dir_missing,
            ow_defs::identity::IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .unwrap();
        let mut vm = Vm::new(
            ObjectSpace::new(),
            defs,
            Rc::new(AttributeSystem::standard().unwrap()),
            ParityMode::Off,
        );
        let f_id = vm
            .declare_function(FunctionDecl::native(
                ow_core::ObjectPath::parse(ALL_SKILLS_OF_TYPE).unwrap(),
                "PlayerSkillTree.AllSkillsOfType(byte,object)",
            ))
            .unwrap();
        register_query_natives(&mut vm).unwrap();
        assert!(vm.iterator_for(f_id).is_some(), "manually declared AllSkillsOfType must still bind");
    }

    // 3. Corrupt WillowGame.upk: register_query_natives propagates the package error!
    {
        let defs = DefStore::open(
            dir_corrupt,
            ow_defs::identity::IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .unwrap();
        let mut vm = Vm::new(
            ObjectSpace::new(),
            defs,
            Rc::new(AttributeSystem::standard().unwrap()),
            ParityMode::Off,
        );
        let err = register_query_natives(&mut vm).unwrap_err();
        assert!(
            matches!(err, VmError::Script { .. }),
            "corrupt WillowGame.upk must propagate error, got {err:?}"
        );
    }

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn uninit_get_action_skill_rejects_malformed_definition_field_decl() {
    let mut vm = Vm::new(
        ow_object::heap::ObjectSpace::new(),
        DefStore::new_empty(),
        Rc::new(AttributeSystem::standard().unwrap()),
        ParityMode::Off,
    );
    let obj_cls = vm.space.classes.define("Core.Object", None, vec![]).unwrap();
    let bad_entry_st = vm
        .space
        .classes
        .define_struct(
            "Test.BadSkillEntry",
            None,
            vec![
                PropertyDecl::new(
                    vm.space.names.intern("Definition"),
                    PropKind::Object { class: obj_cls },
                )
                .with_array_dim(2),
            ],
        )
        .unwrap();
    let pst_cls = vm
        .space
        .classes
        .define(
            "WillowGame.PlayerSkillTree",
            Some(obj_cls),
            vec![
                PropertyDecl::new(
                    vm.space.names.intern("Skills"),
                    PropKind::Array(Box::new(PropKind::Struct(bad_entry_st))),
                ),
                PropertyDecl::new(vm.space.names.intern("FirstSkillTypeIndex"), PropKind::Int)
                    .with_array_dim(5),
            ],
        )
        .unwrap();
    let ret_decl = PropertyDecl::new(
        vm.space.names.intern("ReturnValue"),
        PropKind::Object { class: obj_cls },
    )
    .with_flags(PropertyDecl::RETURN);
    let fn_action = vm
        .declare_function(
            FunctionDecl::native(
                ow_core::ObjectPath::parse(GET_ACTION_SKILL).unwrap(),
                "PlayerSkillTree.GetActionSkill()",
            )
            .with_owner(pst_cls)
            .with_result(ret_decl),
        )
        .unwrap();
    register_query_natives(&mut vm).unwrap();

    let tree = vm.instantiate(pst_cls, "BadPST").unwrap();
    let p_skills = vm.space.prop(pst_cls, "Skills").unwrap();
    let p_idx = vm.space.prop(pst_cls, "FirstSkillTypeIndex").unwrap();
    vm.space
        .write(tree, PropAddr::element(p_idx, 1), Value::Int(0))
        .unwrap();
    let entry_val = Value::Struct(Rc::new(ow_object::value::StructValue {
        ty: bad_entry_st,
        fields: vec![Value::Object(None), Value::Object(None)],
    }));
    vm.space
        .write(tree, PropAddr::scalar(p_skills), Value::array(vec![entry_val]))
        .unwrap();

    let w0 = vm.space.heap.committed_writes();
    let err = vm.call(fn_action, Some(tree), vec![]).unwrap_err();
    assert!(
        matches!(err, VmError::Script { .. }),
        "fixed-array Definition must fail with VmError::Script, got {err:?}"
    );
    assert_eq!(vm.space.heap.committed_writes(), w0);
}

/// Sol r4 finding 3: `register_initialize` and `register_has_trained_a_skill_of_type` must NOT install their
/// idempotency markers when the target native was not yet declared on the VM; declaring the natives later and
/// registering `tree::Pack` binds both cleanly with zero `native_shadows()`.
#[test]
fn register_initialize_and_has_trained_defer_markers_until_actually_bound() {
    use ow_core::ObjectPath;
    use ow_object::heap::ObjectSpace;
    use ow_vm::api::{FunctionDecl, NativePack};

    let mut vm = Vm::new(
        ObjectSpace::new(),
        DefStore::new_empty(),
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    vm.audit_native_shadows();

    // 1. Called before WillowGame.PlayerSkillTree natives are declared -> skips without setting markers.
    register_initialize(&mut vm).unwrap();
    register_has_trained_a_skill_of_type(&mut vm).unwrap();

    // 2. Declare WillowGame.PlayerSkillTree.Initialize and HasTrainedASkillOfType later.
    let obj_cls = vm.space.classes.define("Core.Object", None, vec![]).unwrap();
    let pst_cls = vm
        .space
        .classes
        .define("WillowGame.PlayerSkillTree", Some(obj_cls), vec![])
        .unwrap();
    let p_def = PropertyDecl::new(vm.space.names.intern("Definition"), PropKind::Object { class: obj_cls });
    let f_init = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse(NATIVE_PATHS[0]).unwrap(),
                "PlayerSkillTree.Initialize(object)",
            )
            .with_owner(pst_cls)
            .with_params(vec![p_def]),
        )
        .unwrap();
    vm.declare_method(pst_cls, "Initialize", None, f_init).unwrap();

    let p_type = PropertyDecl::new(vm.space.names.intern("SkillType"), PropKind::Byte { enum_: None });
    let r_bool = PropertyDecl::new(vm.space.names.intern("ReturnValue"), PropKind::Bool);
    let f_trained = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse(NATIVE_PATHS[5]).unwrap(),
                "PlayerSkillTree.HasTrainedASkillOfType(byte)",
            )
            .with_owner(pst_cls)
            .with_params(vec![p_type])
            .with_result(r_bool),
        )
        .unwrap();
    vm.declare_method(pst_cls, "HasTrainedASkillOfType", None, f_trained)
        .unwrap();

    assert!(!vm.is_bound_unaudited(f_init));
    assert!(!vm.is_bound_unaudited(f_trained));

    // 3. Registering the full Pack now binds both natives; subsequent calls remain idempotent with 0 shadows.
    Pack.register(&mut vm).unwrap();
    assert!(vm.is_bound_unaudited(f_init), "Initialize must be bound once declared");
    assert!(
        vm.is_bound_unaudited(f_trained),
        "HasTrainedASkillOfType must be bound once declared"
    );
    register_initialize(&mut vm).unwrap();
    register_has_trained_a_skill_of_type(&mut vm).unwrap();
    assert!(
        vm.native_shadows().is_empty(),
        "expected 0 native shadows, got {:?}",
        vm.native_shadows()
    );
}

/// PR #889 Sol r1 finding 5: Registering `init::Pack` (or `register_query_natives`) before `AllSkillsOfType`,
/// `AllSkills`, `HasTrainedASkillOfType`, and `GetActionSkill` are declared must NOT permanently skip declarations
/// arriving later; registering `tree::Pack` afterwards binds every iterator and native with zero `native_shadows()`
/// and zero duplicate-iterator errors.
#[test]
fn sol_r1_register_query_natives_defers_markers_for_iterators_and_action_skill_until_declared() {
    use ow_core::ObjectPath;
    use ow_object::heap::ObjectSpace;
    use ow_vm::api::{FunctionDecl, NativePack};

    let mut vm = Vm::new(
        ObjectSpace::new(),
        DefStore::new_empty(),
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    vm.audit_native_shadows();

    // 1. Register init::Pack + register_query_natives BEFORE WillowGame.PlayerSkillTree functions are declared.
    super::init::Pack.register(&mut vm).unwrap();
    register_query_natives(&mut vm).unwrap();

    // 2. Declare AllSkillsOfType, AllSkills, HasTrainedASkillOfType, GetActionSkill, and Initialize later.
    let obj_cls = vm.space.classes.define("Core.Object", None, vec![]).unwrap();
    let pst_cls = vm
        .space
        .classes
        .define("WillowGame.PlayerSkillTree", Some(obj_cls), vec![])
        .unwrap();
    let p_type = PropertyDecl::new(vm.space.names.intern("SkillType"), PropKind::Byte { enum_: None });
    let p_out = PropertyDecl::new(vm.space.names.intern("SkillDef"), PropKind::Object { class: obj_cls })
        .with_flags(PropertyDecl::OUT);
    let f_of_type = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse(ALL_SKILLS_OF_TYPE).unwrap(),
                ALL_SKILLS_OF_TYPE_KEY,
            )
            .with_owner(pst_cls)
            .with_params(vec![p_type.clone(), p_out.clone()]),
        )
        .unwrap();
    let f_all = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse(ALL_SKILLS).unwrap(),
                ALL_SKILLS_KEY,
            )
            .with_owner(pst_cls)
            .with_params(vec![p_out]),
        )
        .unwrap();
    let r_bool = PropertyDecl::new(vm.space.names.intern("ReturnValue"), PropKind::Bool);
    let r_obj = PropertyDecl::new(
        vm.space.names.intern("ReturnValue"),
        PropKind::Object { class: obj_cls },
    );
    let p_def = PropertyDecl::new(
        vm.space.names.intern("Definition"),
        PropKind::Object { class: obj_cls },
    );
    let f_trained = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse(HAS_TRAINED_OF_TYPE).unwrap(),
                "PlayerSkillTree.HasTrainedASkillOfType(byte)",
            )
            .with_owner(pst_cls)
            .with_params(vec![p_type])
            .with_result(r_bool),
        )
        .unwrap();
    let f_action = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse(GET_ACTION_SKILL).unwrap(),
                "PlayerSkillTree.GetActionSkill()",
            )
            .with_owner(pst_cls)
            .with_result(r_obj),
        )
        .unwrap();
    let f_init = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse(NATIVE_PATHS[0]).unwrap(),
                "PlayerSkillTree.Initialize(object)",
            )
            .with_owner(pst_cls)
            .with_params(vec![p_def]),
        )
        .unwrap();
    for (name, fid) in [
        ("AllSkillsOfType", f_of_type),
        ("AllSkills", f_all),
        ("HasTrainedASkillOfType", f_trained),
        ("GetActionSkill", f_action),
        ("Initialize", f_init),
    ] {
        vm.declare_method(pst_cls, name, None, fid).unwrap();
    }

    // 2b. Canonical iterator keys were bound eagerly by the single earlier init::Pack::register call, so late
    //     declarations with canonical keys resolve immediately WITHOUT a second registration call (Sol r2 Low).
    assert!(
        vm.iterator_for(f_of_type).is_some(),
        "AllSkillsOfType canonical iterator must resolve immediately after a single init::Pack::register"
    );
    assert!(
        vm.iterator_for(f_all).is_some(),
        "AllSkills canonical iterator must resolve immediately after a single init::Pack::register"
    );

    assert!(!vm.is_bound_unaudited(f_trained));
    assert!(!vm.is_bound_unaudited(f_action));
    assert!(!vm.is_bound_unaudited(f_init));

    // 3. Registering tree::Pack now binds the three natives cleanly with 0 duplicate-iterator errors.
    Pack.register(&mut vm).unwrap();
    assert!(vm.is_bound_unaudited(f_trained), "HasTrainedASkillOfType must bind once declared");
    assert!(vm.is_bound_unaudited(f_action), "GetActionSkill must bind once declared");
    assert!(vm.is_bound_unaudited(f_init), "Initialize must bind once declared");
    assert!(vm.iterator_for(f_of_type).is_some());
    assert!(vm.iterator_for(f_all).is_some());

    // 4. Subsequent re-registration of both packs remains idempotent (0 duplicate iterator errors, 0 shadows).
    register_query_natives(&mut vm).unwrap();
    super::init::Pack.register(&mut vm).unwrap();
    assert!(
        vm.native_shadows().is_empty(),
        "expected 0 native shadows, got {:?}",
        vm.native_shadows()
    );
}

/// Helper: synthetic `DefStore` + `Vm` (Off) with `SkillDefinition`, `GlobalsDefinition`, `WillowGlobals`,
/// `PlayerSkillTree`, and synthetic exports covering skipped proficiency fields and cold/unloaded globals.
fn build_proficiency_guard_vm(tag: &str) -> (std::path::PathBuf, Vm, ow_object::ids::FuncId, ObjRef, ObjRef) {
    use ow_core::ObjectPath;
    use ow_defs::identity::IdentityPolicy;
    use ow_object::heap::ObjectSpace;
    use ow_package::testkit::reflect::toy_array_of;
    use ow_package::testkit::script::ScriptToy;
    use ow_package::testkit::{Export, ints};

    let dir = std::env::temp_dir().join(format!("ow_skills_tree_prof_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);

    let engine_pkg = {
        let mut t = ScriptToy::new(&["Object", "Byte", "Bool", "Int", "Float", "Str", "Array", "Struct"]);
        let _obj = t.class("Object", 0);
        t.build()
    };
    let willow_pkg = {
        let mut t = ScriptToy::new(&["Object", "Byte", "Bool", "Int", "Float", "Str", "Array", "Struct"]);
        let eng = t.p.add_import("Core", "Package", 0, "Engine");
        let obj = t.p.add_import("Core", "Class", eng, "Object");

        let skill_def = t.class("SkillDefinition", obj);
        t.prop("Str", skill_def, "SkillName", 0, 0);
        t.prop("Byte", skill_def, "SkillType", 0, 0);
        t.prop("Byte", skill_def, "DurationType", 0, 0);
        t.prop("Int", skill_def, "MaxGrade", 0, 0);
        t.prop("Bool", skill_def, "bSubjectToGradeRules", 0, 0);
        t.prop("Float", skill_def, "InitialDuration", 0, 0);
        t.prop("Int", skill_def, "DefaultStartingGrade", 0, 0);
        t.prop("Bool", skill_def, "bCanBeToggledOff", 0, 0);
        t.prop("Object", skill_def, "ActionSkillArchetype", 0, obj);
        toy_array_of(&mut t, skill_def, "SkillEffectDefinitions", "Object", obj);
        toy_array_of(&mut t, skill_def, "SkillConstraints", "Object", obj);
        toy_array_of(&mut t, skill_def, "SkillEffectPresentations", "Object", obj);

        let branch = t.class("SkillTreeBranchDefinition", obj);
        toy_array_of(&mut t, branch, "Tiers", "Object", obj);
        toy_array_of(&mut t, branch, "Children", "Object", branch);
        t.prop("Object", branch, "Layout", 0, obj);

        let tree_def = t.class("SkillTreeDefinition", obj);
        t.prop("Object", tree_def, "Root", 0, branch);

        let _pst = t.class("PlayerSkillTree", obj);

        let gb_gdef = t.class("GearboxGlobalsDefinition", obj);
        let gdef = t.class("GlobalsDefinition", gb_gdef);
        toy_array_of(&mut t, gdef, "WeaponProficiencySkills", "Object", skill_def);

        let wg = t.class("WillowGlobals", obj);
        t.prop("Object", wg, "TheGlobalsDefinition", 0, gb_gdef);
        t.prop("Str", wg, "DefaultGlobalsDefinitionName", 0, 0);

        t.build()
    };
    let data_pkg = {
        let mut t = ScriptToy::with_imports(&["Class"]);
        let wp = t.p.add_import("Core", "Package", 0, "WillowGame");
        let sdef_imp = t.p.add_import("Core", "Class", wp, "SkillDefinition");
        let gdef_imp = t.p.add_import("Core", "Class", wp, "GlobalsDefinition");
        let wg_imp = t.p.add_import("Core", "Class", wp, "WillowGlobals");

        // 1. Direct skip on SkillType (malformed 1-byte IntProperty on ByteProperty slot).
        let mut b_type = ints(&[0]);
        b_type.extend(t.p.tag("SkillType", "IntProperty", &[0x01]));
        b_type.extend_from_slice(&t.none);
        t.p.add_export(sdef_imp, "Prof_SkippedSkillType", b_type);

        // 2. Direct skip on DefaultStartingGrade (malformed 1-byte IntProperty) + child inheriting that skip.
        let mut b_start = ints(&[0]);
        b_start.extend(t.p.tag("DefaultStartingGrade", "IntProperty", &[0x01]));
        b_start.extend_from_slice(&t.none);
        let arch_start = t.p.add_export(sdef_imp, "Prof_SkippedStart", b_start);

        let mut b_child = ints(&[0]);
        b_child.extend_from_slice(&t.none);
        let mut child = Export::new(sdef_imp, "Prof_InheritedSkippedStart", b_child);
        child.archetype = arch_start;
        t.p.add_export_with(child);

        // 3. Direct skip on MaxGrade.
        let mut b_max = ints(&[0]);
        b_max.extend(t.p.tag("MaxGrade", "IntProperty", &[0x01]));
        b_max.extend_from_slice(&t.none);
        t.p.add_export(sdef_imp, "Prof_SkippedMaxGrade", b_max);

        // 4. Unloaded GlobalsDefinition with a skipped WeaponProficiencySkills array.
        let mut b_gdef = ints(&[0]);
        b_gdef.extend(t.p.tag("WeaponProficiencySkills", "IntProperty", &[0x01]));
        b_gdef.extend_from_slice(&t.none);
        let gdef_exp = t.p.add_export(gdef_imp, "Globals_SkippedProfs", b_gdef);

        // 5. WillowGlobals export whose TheGlobalsDefinition references the unloaded Globals_SkippedProfs export.
        let mut b_wg = ints(&[0]);
        b_wg.extend(t.p.tag("TheGlobalsDefinition", "ObjectProperty", &gdef_exp.to_le_bytes()));
        b_wg.extend_from_slice(&t.none);
        t.p.add_export(wg_imp, "WillowGlobals_WithUnloadedGDef", b_wg);

        t.build()
    };

    let defs = DefStore::from_synthetic(
        &dir,
        &[
            ("Engine.upk", engine_pkg.as_slice()),
            ("WillowGame.upk", willow_pkg.as_slice()),
            ("GD_TreeSkip.upk", data_pkg.as_slice()),
        ],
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
    let obj_c = vm.find_class("Engine.Object").unwrap();
    let pst_c = vm.find_class("WillowGame.PlayerSkillTree").unwrap();
    let tree_def_c = vm.find_class("WillowGame.SkillTreeDefinition").unwrap();
    let branch_c = vm.find_class("WillowGame.SkillTreeBranchDefinition").unwrap();
    let _gdef_c = vm.find_class("WillowGame.GlobalsDefinition").unwrap();
    let _wg_c = vm.find_class("WillowGame.WillowGlobals").unwrap();
    let _sdef_c = vm.find_class("WillowGame.SkillDefinition").unwrap();

    let p_def = PropertyDecl::new(vm.space.names.intern("Definition"), PropKind::Object { class: obj_c })
        .with_flags(PropertyDecl::PARAM);
    let f_init = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse(NATIVE_PATHS[0]).unwrap(),
                "PlayerSkillTree.Initialize(object)",
            )
            .with_owner(pst_c)
            .with_params(vec![p_def]),
        )
        .unwrap();
    Pack.register(&mut vm).unwrap();

    let root = vm.instantiate(branch_c, "RootBranch").unwrap();
    let tree_def = vm.instantiate(tree_def_c, "TreeDef").unwrap();
    let p_root = vm.space.prop(tree_def_c, "Root").unwrap();
    vm.space
        .write(tree_def, PropAddr::scalar(p_root), Value::Object(Some(root)))
        .unwrap();
    let tree_obj = vm.instantiate(pst_c, "PlayerSkillTree_0").unwrap();
    (dir, vm, f_init, tree_obj, tree_def)
}

/// Sol r2 finding 1 (#853): a skipped `SkillType`, `DefaultStartingGrade` (direct or archetype-inherited), or
/// `MaxGrade` on a proficiency `SkillDefinition` refuses with `NotYet { NotRead }` during `PlayerSkillTree.Initialize`
/// in `ParityMode::Off` without publishing the tree or caching tainted fallback values.
#[test]
fn initialize_off_refuses_skipped_proficiency_fields_without_publishing_tree() {
    use ow_core::ObjectPath;
    use ow_world::query::install as install_query;

    let (dir, mut vm, f_init, tree_obj, tree_def) = build_proficiency_guard_vm("skipped_fields");
    let gdef_c = vm.find_class("WillowGame.GlobalsDefinition").unwrap();
    let wg_c = vm.find_class("WillowGame.WillowGlobals").unwrap();
    let gdef = vm.instantiate(gdef_c, "GD_Globals").unwrap();
    let globals = vm.instantiate(wg_c, "WillowGlobals_0").unwrap();
    let p_the_gd = vm.space.prop(wg_c, "TheGlobalsDefinition").unwrap();
    let p_profs = vm.space.prop(gdef_c, "WeaponProficiencySkills").unwrap();
    vm.space
        .write(globals, PropAddr::scalar(p_the_gd), Value::Object(Some(gdef)))
        .unwrap();
    let q = install_query(&mut vm).unwrap();
    q.borrow_mut().set_globals(globals);

    for (path, expected_field) in [
        ("GD_TreeSkip.Prof_SkippedSkillType", "SkillType"),
        ("GD_TreeSkip.Prof_SkippedStart", "DefaultStartingGrade"),
        ("GD_TreeSkip.Prof_InheritedSkippedStart", "DefaultStartingGrade"),
        ("GD_TreeSkip.Prof_SkippedMaxGrade", "MaxGrade"),
    ] {
        let prof = vm
            .defs
            .find(&mut vm.space, &ObjectPath::parse(path).unwrap())
            .unwrap()
            .unwrap();
        vm.space
            .write(gdef, PropAddr::scalar(p_profs), Value::array(vec![Value::Object(Some(prof))]))
            .unwrap();

        let writes_before = vm.space.heap.committed_writes();
        let loads_before = vm.defs.load_transitions();
        let err = vm
            .call(f_init, Some(tree_obj), vec![Value::Object(Some(tree_def))])
            .unwrap_err();
        assert!(
            matches!(
                err,
                VmError::NotYet(ref n)
                    if n.missing == Missing::NotRead
                        && n.what.contains(expected_field)
                        && n.what.contains("skipped")
                        && !n.what.starts_with("stopped after partial writes")
            ),
            "{path}: expected write-free NotRead naming skipped {expected_field}, got {err:?}"
        );
        assert_eq!(vm.space.heap.committed_writes(), writes_before, "{path}: 0 writes on refusal");
        assert_eq!(vm.defs.load_transitions(), loads_before, "{path}: 0 loads on refusal");
        let trees = install(&mut vm).unwrap();
        assert!(
            trees.borrow().get(tree_obj).is_none(),
            "{path}: tree must NOT be published when a proficiency field was skipped"
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}

/// Sol r2 finding 2 (#853): `PlayerSkillTree.Initialize` in `ParityMode::Off` uses the cached, class-checked
/// `WillowGlobals.TheGlobalsDefinition` path (`NATIVE_WILLOW_GLOBALS.md` §6.2) and refuses write-free and load-free
/// when `TheGlobalsDefinition` is unset (even if `DefaultGlobalsDefinitionName` points at an unloaded export), wrong
/// class, unloaded, or holds a skipped `WeaponProficiencySkills`.
#[test]
fn initialize_off_cold_globals_refuses_without_loading_or_writing() {
    use ow_core::ObjectPath;
    use ow_world::query::install as install_query;

    let (dir, mut vm, f_init, tree_obj, tree_def) = build_proficiency_guard_vm("cold_globals");
    let gb_gdef_c = vm.find_class("WillowGame.GearboxGlobalsDefinition").unwrap();
    let wg_c = vm.find_class("WillowGame.WillowGlobals").unwrap();
    let globals = vm.instantiate(wg_c, "WillowGlobals_Cold").unwrap();
    let p_the_gd = vm.space.prop(wg_c, "TheGlobalsDefinition").unwrap();
    let p_def_name = vm.space.prop(wg_c, "DefaultGlobalsDefinitionName").unwrap();
    vm.space
        .write(
            globals,
            PropAddr::scalar(p_def_name),
            Value::Str(Rc::from("GD_TreeSkip.Globals_SkippedProfs")),
        )
        .unwrap();
    let q = install_query(&mut vm).unwrap();
    q.borrow_mut().set_globals(globals);

    // 1. Cold cache (TheGlobalsDefinition == None) with DefaultGlobalsDefinitionName set: refuses first load with 0 loads & 0 writes!
    {
        let writes_before = vm.space.heap.committed_writes();
        let loads_before = vm.defs.load_transitions();
        let err = vm
            .call(f_init, Some(tree_obj), vec![Value::Object(Some(tree_def))])
            .unwrap_err();
        assert!(
            matches!(
                err,
                VmError::NotYet(ref n)
                    if n.missing == Missing::NotRead
                        && n.what.contains("first load")
                        && !n.what.starts_with("stopped after partial writes")
            ),
            "cold TheGlobalsDefinition must refuse first load without loading, got {err:?}"
        );
        assert_eq!(vm.space.heap.committed_writes(), writes_before, "cold cache: 0 writes");
        assert_eq!(vm.defs.load_transitions(), loads_before, "cold cache: 0 loads");
        assert!(install(&mut vm).unwrap().borrow().get(tree_obj).is_none());
    }

    // 2. Non-GlobalsDefinition object stored in TheGlobalsDefinition: refuses first load with 0 loads & 0 writes!
    {
        let wrong = vm.instantiate(gb_gdef_c, "NotAGlobalsDef").unwrap();
        vm.space
            .write(globals, PropAddr::scalar(p_the_gd), Value::Object(Some(wrong)))
            .unwrap();
        let writes_before = vm.space.heap.committed_writes();
        let loads_before = vm.defs.load_transitions();
        let err = vm
            .call(f_init, Some(tree_obj), vec![Value::Object(Some(tree_def))])
            .unwrap_err();
        assert!(
            matches!(
                err,
                VmError::NotYet(ref n)
                    if n.missing == Missing::NotRead
                        && n.what.contains("first load")
                        && !n.what.starts_with("stopped after partial writes")
            ),
            "wrong-class TheGlobalsDefinition must refuse first load without loading, got {err:?}"
        );
        assert_eq!(vm.space.heap.committed_writes(), writes_before, "wrong class: 0 writes");
        assert_eq!(vm.defs.load_transitions(), loads_before, "wrong class: 0 loads");
    }

    // 3. Unloaded DefStore handle in TheGlobalsDefinition: refuses lazy load with 0 loads & 0 writes!
    {
        let wg_unloaded = vm
            .defs
            .find(
                &mut vm.space,
                &ObjectPath::parse("GD_TreeSkip.WillowGlobals_WithUnloadedGDef").unwrap(),
            )
            .unwrap()
            .unwrap();
        let gdef_handle = match vm.space.read(wg_unloaded, PropAddr::scalar(p_the_gd)).unwrap() {
            Value::Object(Some(o)) => *o,
            other => panic!("expected unloaded gdef handle, got {other:?}"),
        };
        assert!(vm.defs.is_unloaded(&vm.space, gdef_handle), "fixture gdef must start unloaded");
        q.borrow_mut().set_globals(wg_unloaded);

        let writes_before = vm.space.heap.committed_writes();
        let loads_before = vm.defs.load_transitions();
        let err = vm
            .call(f_init, Some(tree_obj), vec![Value::Object(Some(tree_def))])
            .unwrap_err();
        assert!(
            matches!(
                err,
                VmError::NotYet(ref n)
                    if n.missing == Missing::NotRead
                        && n.what.contains("lazy load")
                        && !n.what.starts_with("stopped after partial writes")
            ),
            "unloaded TheGlobalsDefinition handle must refuse lazy load without loading, got {err:?}"
        );
        assert_eq!(vm.space.heap.committed_writes(), writes_before, "unloaded handle: 0 writes");
        assert_eq!(vm.defs.load_transitions(), loads_before, "unloaded handle: 0 loads");
        assert!(vm.defs.is_unloaded(&vm.space, gdef_handle), "refusal must leave handle unloaded");

        // 4. Once loaded, a skipped WeaponProficiencySkills also refuses with 0 loads & 0 writes!
        vm.defs.load(&mut vm.space, gdef_handle).unwrap();
        let writes_before = vm.space.heap.committed_writes();
        let loads_before = vm.defs.load_transitions();
        let err = vm
            .call(f_init, Some(tree_obj), vec![Value::Object(Some(tree_def))])
            .unwrap_err();
        assert!(
            matches!(
                err,
                VmError::NotYet(ref n)
                    if n.missing == Missing::NotRead
                        && n.what.contains("WeaponProficiencySkills")
                        && n.what.contains("skipped")
                        && !n.what.starts_with("stopped after partial writes")
            ),
            "skipped WeaponProficiencySkills must refuse write-free/load-free, got {err:?}"
        );
        assert_eq!(vm.space.heap.committed_writes(), writes_before, "skipped profs: 0 writes");
        assert_eq!(vm.defs.load_transitions(), loads_before, "skipped profs: 0 loads");
    }

    let _ = std::fs::remove_dir_all(&dir);
}

/// Hydrogen r1 review finding (#894): `PlayerSkillTree.Initialize` in `ParityMode::Off` reads only
/// `SkillType`, `MaxGrade`, and `DefaultStartingGrade` on each `SkillDefinition` (under `load_free`), so an
/// unloaded `SkillConstraints[*].EvaluatorDefinitions[*]` handle on either a tiered skill or a proficiency
/// succeeds with zero lazy `DefStore` loads and leaves the evaluator definition handle unloaded.
#[test]
fn initialize_off_does_not_load_unloaded_skill_constraint_evaluator_definitions() {
    use ow_core::ObjectPath;
    use ow_defs::identity::IdentityPolicy;
    use ow_object::heap::ObjectSpace;
    use ow_package::testkit::reflect::{toy_array_of, toy_struct};
    use ow_package::testkit::script::ScriptToy;
    use ow_package::testkit::{Export, ints};
    use ow_world::query::install as install_query;

    let dir = std::env::temp_dir().join(format!(
        "ow_skills_tree_unloaded_eval_def_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);

    let engine_pkg = {
        let mut t = ScriptToy::new(&["Object", "Byte", "Bool", "Int", "Float", "Str", "Array", "Struct"]);
        let _obj = t.class("Object", 0);
        t.build()
    };
    let willow_pkg = {
        let mut t = ScriptToy::new(&["Object", "Byte", "Bool", "Int", "Float", "Str", "Array", "Struct"]);
        let eng = t.p.add_import("Core", "Package", 0, "Engine");
        let obj = t.p.add_import("Core", "Class", eng, "Object");
        let enum_cls = t.p.add_import("Core", "Class", 0, "Enum");
        let make_enum = |s: &mut ScriptToy, owner: i32, name: &str, vals: &[&str]| -> i32 {
            let mut pl = Vec::new();
            pl.extend_from_slice(&0i32.to_le_bytes());
            pl.extend_from_slice(&s.p.fname("None", 0));
            pl.extend_from_slice(&0i32.to_le_bytes());
            pl.extend_from_slice(&i32::try_from(vals.len()).unwrap().to_le_bytes());
            for v in vals {
                pl.extend_from_slice(&s.p.fname(v, 0));
            }
            let mut e = Export::new(enum_cls, name, pl);
            e.outer = owner;
            s.p.add_export_with(e)
        };

        let eval_def_cls = t.class("SkillConstraintEvaluatorDefinition", obj);
        t.prop("Object", eval_def_cls, "Evaluator", 0, obj);

        let holder_cls = t.class("EvalHolder", obj);
        t.prop("Object", holder_cls, "Target", 0, eval_def_cls);

        let skill_def = t.class("SkillDefinition", obj);
        let st_enum = make_enum(
            &mut t,
            skill_def,
            "ESkillType",
            &[
                "SKILL_TYPE_Passive",
                "SKILL_TYPE_Action",
                "SKILL_TYPE_ActionAugment",
                "SKILL_TYPE_Kill",
                "SKILL_TYPE_Proficiency",
            ],
        );
        let dur_enum = make_enum(
            &mut t,
            skill_def,
            "EEffectDurationType",
            &["DURATION_Infinite", "DURATION_Timed"],
        );
        let state_enum = make_enum(
            &mut t,
            skill_def,
            "ESkillState",
            &["SKILL_Deactivated", "SKILL_Active", "SKILL_Paused"],
        );
        let eff_struct = toy_struct(&mut t, skill_def, "SkillEffectData", None);
        let constraint_struct = toy_struct(&mut t, skill_def, "SkillConstraintData", None);
        t.prop("Object", constraint_struct, "Evaluator", 0, obj);
        toy_array_of(&mut t, constraint_struct, "EvaluatorDefinitions", "Object", eval_def_cls);
        t.prop("Bool", constraint_struct, "bApplyConstraintOnActivatation", 0, 0);
        t.prop("Bool", constraint_struct, "bApplyConstraintWhileActive", 0, 0);
        t.prop("Bool", constraint_struct, "bApplyConstraintWhilePaused", 0, 0);
        t.prop("Byte", constraint_struct, "OnFailure", 0, state_enum);

        t.prop("Str", skill_def, "SkillName", 0, 0);
        t.prop("Byte", skill_def, "SkillType", 0, st_enum);
        t.prop("Byte", skill_def, "DurationType", 0, dur_enum);
        t.prop("Int", skill_def, "MaxGrade", 0, 0);
        t.prop("Bool", skill_def, "bSubjectToGradeRules", 0, 0);
        t.prop("Float", skill_def, "InitialDuration", 0, 0);
        t.prop("Int", skill_def, "DefaultStartingGrade", 0, 0);
        t.prop("Bool", skill_def, "bCanBeToggledOff", 0, 0);
        t.prop("Object", skill_def, "ActionSkillArchetype", 0, obj);
        toy_array_of(&mut t, skill_def, "SkillEffectDefinitions", "Struct", eff_struct);
        toy_array_of(&mut t, skill_def, "SkillConstraints", "Struct", constraint_struct);
        toy_array_of(&mut t, skill_def, "SkillEffectPresentations", "Object", obj);

        let branch = t.class("SkillTreeBranchDefinition", obj);
        let tier_struct = toy_struct(&mut t, branch, "SkillTreeTier", None);
        toy_array_of(&mut t, tier_struct, "Skills", "Object", skill_def);
        t.prop("Int", tier_struct, "PointsToUnlockNextTier", 0, 0);
        toy_array_of(&mut t, branch, "Tiers", "Struct", tier_struct);
        toy_array_of(&mut t, branch, "Children", "Object", branch);
        t.prop("Object", branch, "Layout", 0, obj);

        let tree_def = t.class("SkillTreeDefinition", obj);
        t.prop("Object", tree_def, "Root", 0, branch);

        let _pst = t.class("PlayerSkillTree", obj);

        let gb_gdef = t.class("GearboxGlobalsDefinition", obj);
        let gdef = t.class("GlobalsDefinition", gb_gdef);
        toy_array_of(&mut t, gdef, "WeaponProficiencySkills", "Object", skill_def);

        let wg = t.class("WillowGlobals", obj);
        t.prop("Object", wg, "TheGlobalsDefinition", 0, gb_gdef);

        t.build()
    };
    let data_pkg = {
        let mut t = ScriptToy::with_imports(&["Class"]);
        let wp = t.p.add_import("Core", "Package", 0, "WillowGame");
        let eval_def_imp = t.p.add_import("Core", "Class", wp, "SkillConstraintEvaluatorDefinition");
        let holder_imp = t.p.add_import("Core", "Class", wp, "EvalHolder");

        let mut empty = ints(&[0]);
        empty.extend_from_slice(&t.none);
        let unloaded_eval_exp = t.p.add_export(eval_def_imp, "UnloadedEvalDef", empty);

        let mut holder = ints(&[0]);
        holder.extend(t.p.object_tag("Target", unloaded_eval_exp));
        holder.extend_from_slice(&t.none);
        t.p.add_export(holder_imp, "Holder", holder);

        t.build()
    };

    let defs = DefStore::from_synthetic(
        &dir,
        &[
            ("Engine.upk", engine_pkg.as_slice()),
            ("WillowGame.upk", willow_pkg.as_slice()),
            ("GD_TreeConstraint.upk", data_pkg.as_slice()),
        ],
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

    let holder = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("GD_TreeConstraint.Holder").unwrap())
        .unwrap()
        .unwrap();
    let holder_c = vm.space.heap.get(holder).unwrap().class;
    let p_target = vm.space.prop(holder_c, "Target").unwrap();
    let unloaded_eval_def = match vm.space.read(holder, PropAddr::scalar(p_target)).unwrap() {
        Value::Object(Some(o)) => *o,
        other => panic!("expected unloaded EvaluatorDefinition handle, got {other:?}"),
    };
    assert!(
        vm.defs.is_unloaded(&vm.space, unloaded_eval_def),
        "EvaluatorDefinition handle must start unloaded"
    );

    let obj_c = vm.find_class("Engine.Object").unwrap();
    let pst_c = vm.find_class("WillowGame.PlayerSkillTree").unwrap();
    let td_c = vm.find_class("WillowGame.SkillTreeDefinition").unwrap();
    let br_c = vm.find_class("WillowGame.SkillTreeBranchDefinition").unwrap();
    let sd_c = vm.find_class("WillowGame.SkillDefinition").unwrap();
    let gd_c = vm.find_class("WillowGame.GlobalsDefinition").unwrap();
    let wg_c = vm.find_class("WillowGame.WillowGlobals").unwrap();

    let p_def = PropertyDecl::new(vm.space.names.intern("Definition"), PropKind::Object { class: obj_c })
        .with_flags(PropertyDecl::PARAM);
    let f_init = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse(NATIVE_PATHS[0]).unwrap(),
                "PlayerSkillTree.Initialize(object)",
            )
            .with_owner(pst_c)
            .with_params(vec![p_def]),
        )
        .unwrap();
    Pack.register(&mut vm).unwrap();

    // Build a SkillConstraintData struct whose EvaluatorDefinitions contains the unloaded DefStore handle.
    let p_constraints = vm.space.prop(sd_c, "SkillConstraints").unwrap();
    let PropKind::Array(constraint_kind) = vm.space.classes.decl(p_constraints).unwrap().kind.clone() else {
        panic!("expected SkillConstraints array");
    };
    let constraint_val = {
        let zero = vm.space.classes.zero_value(&constraint_kind);
        let s = zero.as_struct().unwrap();
        let mut fields = s.fields.clone();
        let layout = vm.space.classes.struct_layout(s.ty).unwrap();
        let eval_defs_idx = layout
            .field(vm.space.names.find("EvaluatorDefinitions").unwrap())
            .unwrap()
            .0 as usize;
        fields[eval_defs_idx] = Value::array(vec![Value::Object(Some(unloaded_eval_def))]);
        Value::Struct(Rc::new(ow_object::value::StructValue { ty: s.ty, fields }))
    };

    let make_skill_with_unloaded_constraint =
        |vm: &mut Vm, name: &str, ty: u8, max_grade: i32, default_grade: i32| -> ObjRef {
            let s = vm.instantiate(sd_c, name).unwrap();
            let p_ty = vm.space.prop(sd_c, "SkillType").unwrap();
            let p_mg = vm.space.prop(sd_c, "MaxGrade").unwrap();
            let p_dg = vm.space.prop(sd_c, "DefaultStartingGrade").unwrap();
            vm.space.write(s, PropAddr::scalar(p_ty), Value::Byte(ty)).unwrap();
            vm.space.write(s, PropAddr::scalar(p_mg), Value::Int(max_grade)).unwrap();
            vm.space.write(s, PropAddr::scalar(p_dg), Value::Int(default_grade)).unwrap();
            vm.space
                .write(s, PropAddr::scalar(p_constraints), Value::array(vec![constraint_val.clone()]))
                .unwrap();
            s
        };
    let tier_skill = make_skill_with_unloaded_constraint(&mut vm, "TierSkill", 0, 5, 1);
    let prof_skill = make_skill_with_unloaded_constraint(&mut vm, "ProfSkill", 4, 3, 0);

    let root = vm.instantiate(br_c, "RootBranch").unwrap();
    let p_tiers = vm.space.prop(br_c, "Tiers").unwrap();
    let PropKind::Array(tier_kind) = vm.space.classes.decl(p_tiers).unwrap().kind.clone() else {
        panic!("expected Tiers array");
    };
    let tier_val = {
        let zero = vm.space.classes.zero_value(&tier_kind);
        let s = zero.as_struct().unwrap();
        let mut fields = s.fields.clone();
        let layout = vm.space.classes.struct_layout(s.ty).unwrap();
        let skills_idx = layout.field(vm.space.names.find("Skills").unwrap()).unwrap().0 as usize;
        fields[skills_idx] = Value::array(vec![Value::Object(Some(tier_skill))]);
        Value::Struct(Rc::new(ow_object::value::StructValue { ty: s.ty, fields }))
    };
    vm.space
        .write(root, PropAddr::scalar(p_tiers), Value::array(vec![tier_val]))
        .unwrap();

    let tree_def = vm.instantiate(td_c, "TreeDef").unwrap();
    let p_root = vm.space.prop(td_c, "Root").unwrap();
    vm.space
        .write(tree_def, PropAddr::scalar(p_root), Value::Object(Some(root)))
        .unwrap();

    let gdef = vm.instantiate(gd_c, "GD_Globals").unwrap();
    let p_profs = vm.space.prop(gd_c, "WeaponProficiencySkills").unwrap();
    vm.space
        .write(gdef, PropAddr::scalar(p_profs), Value::array(vec![Value::Object(Some(prof_skill))]))
        .unwrap();
    let globals = vm.instantiate(wg_c, "WillowGlobals_0").unwrap();
    let p_the_gd = vm.space.prop(wg_c, "TheGlobalsDefinition").unwrap();
    vm.space
        .write(globals, PropAddr::scalar(p_the_gd), Value::Object(Some(gdef)))
        .unwrap();
    let q = install_query(&mut vm).unwrap();
    q.borrow_mut().set_globals(globals);

    let tree_obj = vm.instantiate(pst_c, "PlayerSkillTree_0").unwrap();

    let loads_before = vm.defs.load_transitions();
    let class_loads_before = vm.class_code_loads();
    vm.call(f_init, Some(tree_obj), vec![Value::Object(Some(tree_def))])
        .expect("Initialize must succeed without loading SkillConstraints[*].EvaluatorDefinitions[*]");

    assert_eq!(
        vm.defs.load_transitions(),
        loads_before,
        "Initialize must perform 0 lazy DefStore loads"
    );
    assert_eq!(
        vm.class_code_loads(),
        class_loads_before,
        "Initialize must perform 0 class code loads"
    );
    assert!(
        vm.defs.is_unloaded(&vm.space, unloaded_eval_def),
        "SkillConstraints[*].EvaluatorDefinitions[*] handle must remain unloaded"
    );

    let trees = install(&mut vm).unwrap();
    let guard = trees.borrow();
    let st = guard.get(tree_obj).expect("tree should be initialized");
    assert_eq!(st.skills().len(), 2);
    assert_eq!(st.skills()[0].definition, tier_skill);
    assert_eq!(st.skills()[0].skill_type, SkillType::Passive);
    assert_eq!(st.skills()[0].max_grade, 5);
    assert_eq!(st.skills()[0].grade, 1);
    assert_eq!(st.skills()[0].place, Some((0, 0)));
    assert_eq!(st.skills()[1].definition, prof_skill);
    assert_eq!(st.skills()[1].skill_type, SkillType::Proficiency);
    assert_eq!(st.skills()[1].max_grade, 3);
    assert_eq!(st.skills()[1].grade, 0);
    assert_eq!(st.skills()[1].place, None);
    drop(guard);

    // Confirm the fixture genuinely triggers load_free refusal if read_skill is called directly.
    let err = ow_attr::eval::load_free("test", || {
        let mut cx = EvalCx::new(&mut vm);
        crate::skills::read_skill(&mut cx, tier_skill)
    })
    .unwrap_err();
    assert!(
        matches!(
            err,
            SkillError::NotYet(ref n)
                if n.missing == Missing::NotPorted && n.what.contains("UnloadedEvalDef")
        ),
        "read_skill under load_free must refuse on the unloaded EvaluatorDefinitions handle, got {err:?}"
    );
    assert!(vm.defs.is_unloaded(&vm.space, unloaded_eval_def));

    let _ = std::fs::remove_dir_all(&dir);
}
