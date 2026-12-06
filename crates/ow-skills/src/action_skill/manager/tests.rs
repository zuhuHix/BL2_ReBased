//! Tests of the skill manager natives on two invented packages (AGENTS.md rule 9): `Engine` (the actor fields the
//! world's spawn reads, `WorldInfo`) and `WillowGame` (`WillowGameInfo`, `SkillEffectManager`, `Skill`, a
//! controller), the second importing the first. The natives are reached through the VM by their function paths, as
//! the installed script reaches them.

use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::AttributeSystem;
use ow_balance::types::{
    AwesomeLevel, BalanceSnapshot, ExpLevel, GameStage, LevelCapUpgrades, OpLevel, PlayerCount,
    Playthrough,
};
use ow_combat::hit::access::get;
use ow_core::notyet::Missing;
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::ObjectSpace;
use ow_package::testkit::reflect::{toy_array_of, toy_struct};
use ow_package::testkit::script::{Asm, FunctionSpec, Param, ScriptToy};
use ow_vm::api::StubPolicy;
use ow_world::world::{BalanceState, World};

use super::*;

const NATIVE: u32 = 0x400 | 0x20000;
static NEXT: AtomicU32 = AtomicU32::new(0);

const IMPORTS: [&str; 10] = [
    "Class",
    "Function",
    "ScriptStruct",
    "IntProperty",
    "FloatProperty",
    "BoolProperty",
    "ByteProperty",
    "ObjectProperty",
    "ArrayProperty",
    "StructProperty",
];

/// `Engine`: `Object` with `Vector` and `Rotator`, `Actor` with the fields the spawn reads and writes, `WorldInfo`.
fn engine() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&IMPORTS);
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
    for b in [
        "bStatic",
        "bNoDelete",
        "bDeleteMe",
        "bPendingDelete",
        "bCollideWorld",
        "bCollideWhenPlacing",
        "bCollideActors",
        "bShouldBaseAtStartup",
    ] {
        t.prop("Bool", actor, b, 0, 0);
    }
    t.prop("Byte", actor, "Role", 0, 0);
    t.prop("Float", actor, "CreationTime", 0, 0);
    for o in ["Owner", "Base", "Instigator", "WorldInfo"] {
        t.prop("Object", actor, o, 0, actor);
    }
    t.prop("Struct", actor, "Location", 0, vector);
    // The spawn's component update (lane IMPL-SPAWN-COMPONENT-ATTACH) reads both arrays.
    for a in ["Components", "AllComponents"] {
        ow_package::testkit::reflect::toy_array_of(&mut t, actor, a, "Object", object);
    }
    t.prop("Struct", actor, "Rotation", 0, rotator);
    let world = t.class("WorldInfo", actor);
    t.prop("Float", world, "TimeSeconds", 0, 0);
    t.prop("Byte", world, "NetMode", 0, 0);
    t.build()
}

/// `WillowGame`: `WillowGameInfo` (`GlobalSkillManager`, native `GetSkillManager()`), `SkillEffectManager`
/// (`ActiveSkills`, native `DeactivateAllSkillsForInstigator(Controller)`), `Skill` (`SkillInstigator`) and
/// `ToyController`.
fn willow_game() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&IMPORTS);
    let engine = t.p.add_import("Core", "Package", 0, "Engine");
    let object = t.p.add_import("Core", "Class", engine, "Object");
    let actor = t.p.add_import("Core", "Class", engine, "Actor");
    let controller = t.class("ToyController", actor);
    let skill = t.class("Skill", object);
    t.prop("Object", skill, "SkillInstigator", 0, controller);
    let b_deactivated = t.prop("Bool", skill, "bDeactivated", 0, 0);
    // UnrealScript `function Deactivate() { bDeactivated = true; }`.
    t.function(
        skill,
        "Deactivate",
        &[],
        None,
        &[],
        &FunctionSpec::new(0x0002_0000, "Deactivate"),
        |_| {
            let mut a = Asm::new();
            a.stmt().raw(&[0x14, 0x01]).reference(b_deactivated).raw(&[0x27]);
            a.stmt().raw(&[0x04, 0x0B]).raw(&[0x53]);
            Some(a)
        },
    );
    let hook_skill = t.class("ToyHookSkill", skill);
    t.function(
        hook_skill,
        "Deactivate",
        &[],
        None,
        &[],
        &FunctionSpec::new(NATIVE, "Deactivate"),
        |_| None,
    );
    let manager = t.class("SkillEffectManager", actor);
    toy_array_of(&mut t, manager, "ActiveSkills", "Object", skill);
    t.function(
        manager,
        "DeactivateAllSkillsForInstigator",
        &[Param {
            type_ref: controller,
            ..Param::new("Object", "Instigator")
        }],
        None,
        &[],
        &FunctionSpec::new(NATIVE, "DeactivateAllSkillsForInstigator"),
        |_| None,
    );
    let game = t.class("WillowGameInfo", actor);
    t.prop("Object", game, "GlobalSkillManager", 0, manager);
    t.function(
        game,
        "GetSkillManager",
        &[],
        Some(("Object", manager)),
        &[],
        &FunctionSpec::new(NATIVE, "GetSkillManager"),
        |_| None,
    );
    // COLD-CLASS-AUDIT: subclasses no fixture call warms.
    t.class("ToyColdGameInfo", game);
    t.class("ToyColdManager", manager);
    t.class("ToyColdSkill", skill);
    // Direct + inherited skipped-property exports for `is_skipped_or_inherited` tests.
    let mut skip_mgr = 0i32.to_le_bytes().to_vec();
    skip_mgr.extend(t.p.int_tag("ActiveSkills", 1));
    skip_mgr.extend_from_slice(&t.none);
    let skip_mgr_idx = t
        .p
        .add_export_with(ow_package::testkit::Export::new(manager, "SkippedManager", skip_mgr));
    let mut child_mgr_body = 0i32.to_le_bytes().to_vec();
    child_mgr_body.extend_from_slice(&t.none);
    let mut child_mgr = ow_package::testkit::Export::new(manager, "ChildSkippedManager", child_mgr_body);
    child_mgr.archetype = skip_mgr_idx;
    t.p.add_export_with(child_mgr);

    let mut skip_skill = 0i32.to_le_bytes().to_vec();
    skip_skill.extend(t.p.int_tag("SkillInstigator", 1));
    skip_skill.extend_from_slice(&t.none);
    let skip_skill_idx = t
        .p
        .add_export_with(ow_package::testkit::Export::new(skill, "SkippedSkill", skip_skill));
    let mut child_skill_body = 0i32.to_le_bytes().to_vec();
    child_skill_body.extend_from_slice(&t.none);
    let mut child_skill = ow_package::testkit::Export::new(skill, "ChildSkippedSkill", child_skill_body);
    child_skill.archetype = skip_skill_idx;
    t.p.add_export_with(child_skill);
    t.build()
}

struct Fx {
    world: World,
    game: ObjRef,
    dir: std::path::PathBuf,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A world over the two packages in `mode`, with the pack registered, a game info of `Role` `role`, and (with
/// `world_info`) a placed `WorldInfo`.
fn fx(mode: ParityMode, role: u8, world_info: bool) -> Fx {
    let dir = std::env::temp_dir().join(format!(
        "ow-skill-manager-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let (e, w) = (engine(), willow_game());
    let defs = DefStore::from_synthetic(
        &dir,
        &[("Engine.upk", e.as_slice()), ("WillowGame.upk", w.as_slice())],
        IdentityPolicy::FirstInScanOrder,
        mode,
    )
    .unwrap();
    let vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        mode,
    )
    .with_stub_policy(StubPolicy::refuse_all());
    let snapshot = BalanceSnapshot::new(
        Playthrough::NORMAL,
        OpLevel::NONE,
        PlayerCount::SINGLE,
        ExpLevel::new(1),
        GameStage(1),
        AwesomeLevel::new(0),
        LevelCapUpgrades::ALL,
    )
    .unwrap();
    let mut world = World::new(vm, BalanceState::new(snapshot), &[&Pack]).unwrap();
    if world_info {
        let wi = make(&mut world.vm, "Engine.WorldInfo");
        world.actors().borrow_mut().place_world_info(wi).unwrap();
    }
    let game = make(&mut world.vm, "WillowGame.WillowGameInfo");
    set_required(&mut world.vm, game, "Role", Value::Byte(role), "test").unwrap();
    // An invented game info location, so the spawn's explicit (0, 0, 0) is told apart from the spawner's.
    let mut at = get(&mut world.vm, game, "Location").unwrap().unwrap();
    assert!(ow_combat::hit::access::set_field(&world.vm, &mut at, "X", Value::Float(12.5)));
    set_required(&mut world.vm, game, "Location", at, "test").unwrap();
    Fx { world, game, dir }
}

fn make(vm: &mut Vm, class: &str) -> ObjRef {
    let c = vm.find_class(class).unwrap();
    ow_vm::interp::instantiate_from_defaults(vm, c).unwrap()
}

impl Fx {
    fn vm(&mut self) -> &mut Vm {
        &mut self.world.vm
    }

    fn call(&mut self, path: &str, this: ObjRef, args: Vec<Value>) -> Result<Value, VmError> {
        let f = self.vm().find_function(path)?;
        Ok(self.vm().call(f, Some(this), args)?.ret)
    }

    fn get_manager(&mut self) -> Result<Option<ObjRef>, VmError> {
        let game = self.game;
        match self.call(NATIVE_PATHS[0], game, Vec::new())? {
            Value::Object(o) => Ok(o),
            other => panic!("GetSkillManager answered {other:?}"),
        }
    }

    fn value(&mut self, o: ObjRef, name: &str) -> Value {
        get(self.vm(), o, name).unwrap().unwrap()
    }

    fn actor_count(&mut self) -> usize {
        self.world.actors().borrow().list().len()
    }
}

fn not_yet(r: Result<impl std::fmt::Debug, VmError>) -> NotYet {
    match r {
        Err(VmError::NotYet(n)) => n,
        other => panic!("expected NotYet, got {other:?}"),
    }
}

#[test]
fn the_first_call_spawns_the_manager_owned_by_the_game_info_and_later_calls_return_it() {
    let mut x = fx(ParityMode::Off, 3, true);
    let before = x.actor_count();
    let m = x.get_manager().unwrap().expect("a manager");
    assert_eq!(x.actor_count(), before + 1, "spawned into the level list");
    let class = x.vm().space.heap.get(m).unwrap().class;
    assert_eq!(class, x.vm().find_class("WillowGame.SkillEffectManager").unwrap());
    let game = x.game;
    assert_eq!(x.value(m, "Owner"), Value::Object(Some(game)));
    assert_eq!(x.value(game, "GlobalSkillManager"), Value::Object(Some(m)));
    // At (0, 0, 0), not at the game info's invented location.
    let at = x.value(m, "Location");
    assert_eq!(ow_combat::hit::access::field(x.vm(), &at, "X"), Some(Value::Float(0.0)));
    assert_eq!(x.value(m, "ActiveSkills").elements().map(<[Value]>::len), Some(0));

    let again = x.get_manager().unwrap();
    assert_eq!(again, Some(m), "the same manager");
    assert_eq!(x.actor_count(), before + 1, "nothing more is spawned");
}

#[test]
fn a_stored_manager_is_returned_as_it_is_without_a_spawn() {
    let mut x = fx(ParityMode::Off, 3, true);
    let stored = make(x.vm(), "WillowGame.SkillEffectManager");
    // Marked destroyed: the native does not check.
    x.vm().space.heap.get_mut(stored).unwrap().destroyed = true;
    let game = x.game;
    set_required(x.vm(), game, "GlobalSkillManager", Value::Object(Some(stored)), "test").unwrap();
    let before = x.actor_count();
    assert_eq!(x.get_manager().unwrap(), Some(stored));
    assert_eq!(x.actor_count(), before);
}

#[test]
fn a_game_info_that_is_not_the_authority_answers_none_and_spawns_nothing() {
    for role in [0, 1, 2, 4] {
        let mut x = fx(ParityMode::Off, role, true);
        let before = x.actor_count();
        assert_eq!(x.get_manager().unwrap(), None, "Role {role}");
        assert_eq!(x.actor_count(), before);
        let game = x.game;
        assert_eq!(x.value(game, "GlobalSkillManager"), Value::Object(None));
    }
}

#[test]
fn a_world_that_cannot_spawn_answers_not_yet_not_none() {
    let mut x = fx(ParityMode::Off, 3, false);
    let n = not_yet(x.get_manager());
    assert!(matches!(n.missing, Missing::LayerAbsent(_)), "{n:?}");
    let game = x.game;
    assert_eq!(x.value(game, "GlobalSkillManager"), Value::Object(None), "nothing stored");
}

#[test]
fn deactivate_all_is_a_no_op_without_a_skill_of_the_instigator() {
    let mut x = fx(ParityMode::Off, 3, true);
    let m = x.get_manager().unwrap().unwrap();
    let pc = make(x.vm(), "WillowGame.ToyController");
    let path = NATIVE_PATHS[1];
    // The fresh manager: no active skills.
    assert_eq!(x.call(path, m, vec![Value::Object(Some(pc))]).unwrap(), Value::None);
    // An empty entry and another controller's skill.
    let other = make(x.vm(), "WillowGame.ToyController");
    let theirs = make(x.vm(), "WillowGame.Skill");
    set_required(x.vm(), theirs, "SkillInstigator", Value::Object(Some(other)), "test").unwrap();
    let list = Value::array(vec![Value::Object(None), Value::Object(Some(theirs))]);
    set_required(x.vm(), m, "ActiveSkills", list, "test").unwrap();
    assert_eq!(x.call(path, m, vec![Value::Object(Some(pc))]).unwrap(), Value::None);
}

#[test]
fn deactivate_all_calls_deactivate_on_matching_instigator_and_none_match() {
    let mut x = fx(ParityMode::Off, 3, true);
    let m = x.get_manager().unwrap().unwrap();
    let pc = make(x.vm(), "WillowGame.ToyController");
    let other = make(x.vm(), "WillowGame.ToyController");
    let mine = make(x.vm(), "WillowGame.Skill");
    let theirs = make(x.vm(), "WillowGame.Skill");
    let unowned = make(x.vm(), "WillowGame.Skill");
    set_required(x.vm(), mine, "SkillInstigator", Value::Object(Some(pc)), "test").unwrap();
    set_required(x.vm(), theirs, "SkillInstigator", Value::Object(Some(other)), "test").unwrap();
    let list = Value::array(vec![
        Value::Object(None),
        Value::Object(Some(mine)),
        Value::Object(Some(theirs)),
        Value::Object(Some(unowned)),
    ]);
    set_required(x.vm(), m, "ActiveSkills", list, "test").unwrap();

    // Matching `Some(pc)` deactivates only `mine`.
    assert_eq!(x.call(NATIVE_PATHS[1], m, vec![Value::Object(Some(pc))]).unwrap(), Value::None);
    assert_eq!(x.value(mine, "bDeactivated"), Value::Bool(true));
    assert_eq!(x.value(theirs, "bDeactivated"), Value::Bool(false));
    assert_eq!(x.value(unowned, "bDeactivated"), Value::Bool(false));

    // Matching `None` deactivates `unowned` (`None == None`).
    assert_eq!(x.call(NATIVE_PATHS[1], m, vec![Value::Object(None)]).unwrap(), Value::None);
    assert_eq!(x.value(unowned, "bDeactivated"), Value::Bool(true));
    assert_eq!(x.value(theirs, "bDeactivated"), Value::Bool(false));
}

#[test]
fn deactivate_all_live_index_matches_native_on_synchronous_removal() {
    use std::cell::RefCell;

    let mut x = fx(ParityMode::Off, 3, true);
    let m = x.get_manager().unwrap().unwrap();
    let pc = make(x.vm(), "WillowGame.ToyController");
    let s0 = make(x.vm(), "WillowGame.ToyHookSkill");
    let s1 = make(x.vm(), "WillowGame.ToyHookSkill");
    let s2 = make(x.vm(), "WillowGame.ToyHookSkill");
    for s in [s0, s1, s2] {
        set_required(x.vm(), s, "SkillInstigator", Value::Object(Some(pc)), "test").unwrap();
    }
    set_required(
        x.vm(),
        m,
        "ActiveSkills",
        Value::array(vec![Value::Object(Some(s0)), Value::Object(Some(s1)), Value::Object(Some(s2))]),
        "test",
    )
    .unwrap();
    let log: Rc<RefCell<Vec<ObjRef>>> = Rc::new(RefCell::new(Vec::new()));
    let log_cb = Rc::clone(&log);
    bind(
        x.vm(),
        "WillowGame.ToyHookSkill.Deactivate",
        Rc::new(move |c: &mut NativeCall<'_>| {
            let me = c.this.expect("skill receiver");
            log_cb.borrow_mut().push(me);
            if me == s0 {
                // Synchronously remove s0 from manager.ActiveSkills -> [s1, s2].
                set_required(
                    c.vm,
                    m,
                    "ActiveSkills",
                    Value::array(vec![Value::Object(Some(s1)), Value::Object(Some(s2))]),
                    "test",
                )?;
            }
            Ok(Value::None)
        }),
    )
    .unwrap();

    assert_eq!(x.call(NATIVE_PATHS[1], m, vec![Value::Object(Some(pc))]).unwrap(), Value::None);
    // Live-index loop: i=0 runs s0 (compacts list to [s1, s2]), i=1 runs s2 (s1 shifted to 0 is skipped).
    assert_eq!(*log.borrow(), vec![s0, s2]);
}

#[test]
fn deactivate_all_marks_after_partial_writes_only_after_mutation() {
    let mut x = fx(ParityMode::Off, 3, true);
    let m = x.get_manager().unwrap().unwrap();
    let pc = make(x.vm(), "WillowGame.ToyController");
    let first = make(x.vm(), "WillowGame.Skill");
    let second = make(x.vm(), "WillowGame.ToyHookSkill");
    set_required(x.vm(), first, "SkillInstigator", Value::Object(Some(pc)), "test").unwrap();
    set_required(x.vm(), second, "SkillInstigator", Value::Object(Some(pc)), "test").unwrap();
    set_required(
        x.vm(),
        m,
        "ActiveSkills",
        Value::array(vec![Value::Object(Some(first)), Value::Object(Some(second))]),
        "test",
    )
    .unwrap();
    bind(
        x.vm(),
        "WillowGame.ToyHookSkill.Deactivate",
        Rc::new(|_| Err(NotYet::layer_absent("hook refusal", "test", RECORD).into())),
    )
    .unwrap();

    let n = not_yet(x.call(NATIVE_PATHS[1], m, vec![Value::Object(Some(pc))]));
    assert!(ow_core::notyet::is_partial_writes(&n.to_string()), "{n}");
    assert_eq!(x.value(first, "bDeactivated"), Value::Bool(true));
}

#[test]
fn under_reference_both_natives_stay_unbound() {
    let mut x = fx(ParityMode::Reference, 3, true);
    let before = x.actor_count();
    let got = x.get_manager();
    assert!(
        matches!(got, Err(VmError::UnboundNative { .. })),
        "the stub policy answers it: {got:?}"
    );
    assert_eq!(x.actor_count(), before, "nothing spawned");
    let m = make(x.vm(), "WillowGame.SkillEffectManager");
    let got = x.call(NATIVE_PATHS[1], m, vec![Value::Object(None)]);
    assert!(matches!(got, Err(VmError::UnboundNative { .. })), "{got:?}");
}

/// COLD-CLASS-AUDIT (lane COLD-CLASS-AUDIT-SKILLS): an object of `class` with its layout defined and its code not loaded.
fn cold(vm: &mut Vm, class: &str) -> ObjRef {
    let (code, store) = vm.defs.code_mut();
    let key = code.find_class(store, class).unwrap();
    let c = code.define_layout(store, &mut vm.space.names, &mut vm.space.classes, key).unwrap();
    assert!(!vm.class_code_loaded(c), "{class} starts cold");
    vm.space.alloc(c, "Cold", None, ow_object::heap::Origin::Runtime).unwrap()
}

/// The code loads, #518's three counters and the name table's length.
fn cold_marks(vm: &Vm) -> (u64, u64, u64, u64, usize) {
    (vm.class_code_loads(), vm.space.heap.committed_writes(), vm.rng.draws(), vm.defs.load_transitions(), vm.space.names.len())
}

/// COLD-CLASS-AUDIT: `GetSkillManager` on a cold game info in a world that cannot spawn: the `LayerAbsent` refusal
/// loads no class code and writes nothing. It covers the game info's class only: the spawn target's class
/// (`SkillEffectManager`) is already warm, because binding `DeactivateAllSkillsForInstigator` loads it (review r1 of
/// #690, item 3).
#[test]
fn a_cold_game_info_s_spawn_refusal_loads_no_code() {
    let mut x = fx(ParityMode::Off, 3, false);
    let game = cold(x.vm(), "WillowGame.ToyColdGameInfo");
    set_required(x.vm(), game, "Role", Value::Byte(3), "test").unwrap();
    let before = cold_marks(&x.world.vm);
    let r = x.call(NATIVE_PATHS[0], game, Vec::new());
    assert!(matches!(&r, Err(VmError::NotYet(n)) if matches!(n.missing, Missing::LayerAbsent(_))), "{r:?}");
    assert_eq!(cold_marks(&x.world.vm), before, "no code load, write, draw, store load or name");
}

/// COLD-CLASS-AUDIT: `DeactivateAllSkillsForInstigator` on a cold manager holding a cold skill of *another* instigator
/// or an unloaded stand-in loads no class code and writes nothing; a matching cold skill loads and runs `Deactivate()`.
#[test]
fn a_cold_manager_s_deactivate_refusal_loads_no_code() {
    let mut x = fx(ParityMode::Off, 3, true);
    let pc = make(x.vm(), "WillowGame.ToyController");
    let other = make(x.vm(), "WillowGame.ToyController");
    let m = cold(x.vm(), "WillowGame.ToyColdManager");
    let theirs = cold(x.vm(), "WillowGame.ToyColdSkill");
    set_required(x.vm(), theirs, "SkillInstigator", Value::Object(Some(other)), "test").unwrap();
    set_required(x.vm(), m, "ActiveSkills", Value::array(vec![Value::Object(Some(theirs))]), "test").unwrap();
    let before = cold_marks(&x.world.vm);
    assert_eq!(x.call(NATIVE_PATHS[1], m, vec![Value::Object(Some(pc))]).unwrap(), Value::None);
    assert_eq!(cold_marks(&x.world.vm), before, "non-matching cold skill: no code load or write");

    // Unloaded stand-in skill refuses write-free as LayerAbsent("ow-defs") with no code loads or partial-writes prefix.
    let skill_cls = x.vm().space.heap.get(theirs).unwrap().class;
    let stand_in = x.vm().space.alloc_stand_in(skill_cls, "LazySkill", ow_object::heap::Origin::Default { class: skill_cls }).unwrap();
    set_required(x.vm(), m, "ActiveSkills", Value::array(vec![Value::Object(Some(stand_in))]), "test").unwrap();
    let before = cold_marks(&x.world.vm);
    let n = not_yet(x.call(NATIVE_PATHS[1], m, vec![Value::Object(Some(pc))]));
    assert!(matches!(n.missing, Missing::LayerAbsent("ow-defs")), "{n}");
    assert!(!ow_core::notyet::is_partial_writes(&n.to_string()), "{n}");
    assert_eq!(cold_marks(&x.world.vm), before, "unloaded stand-in refusal: no code load or write");

    // Matching cold skill loads and executes inherited `Skill.Deactivate()`.
    set_required(x.vm(), theirs, "SkillInstigator", Value::Object(Some(pc)), "test").unwrap();
    set_required(x.vm(), m, "ActiveSkills", Value::array(vec![Value::Object(Some(theirs))]), "test").unwrap();
    assert_eq!(x.call(NATIVE_PATHS[1], m, vec![Value::Object(Some(pc))]).unwrap(), Value::None);
    assert_eq!(x.value(theirs, "bDeactivated"), Value::Bool(true));

    // A skill whose `SkillInstigator` is a static array (`array_dim > 1`) fails with `VmError::Script` and zero writes.
    let base_skill = x.vm().find_class("WillowGame.Skill").unwrap();
    let pc_cls = x.vm().find_class("WillowGame.ToyController").unwrap();
    let arr_inst = ow_object::layout::PropertyDecl::new(
        x.vm().space.names.intern("SkillInstigator"),
        ow_object::layout::PropKind::Object { class: pc_cls },
    )
    .with_array_dim(2);
    let bad_skill_cls = x
        .vm()
        .space
        .classes
        .define("WillowGame.ToyArrayInstigatorSkill", Some(base_skill), vec![arr_inst])
        .unwrap();
    let bad_skill = x
        .vm()
        .space
        .alloc(bad_skill_cls, "BadSkill", None, ow_object::heap::Origin::Runtime)
        .unwrap();
    set_required(x.vm(), m, "ActiveSkills", Value::array(vec![Value::Object(Some(bad_skill))]), "test").unwrap();
    let before = cold_marks(&x.world.vm);
    assert!(
        matches!(
            x.call(NATIVE_PATHS[1], m, vec![Value::Object(Some(pc))]),
            Err(VmError::Script { .. })
        ),
        "static-array SkillInstigator must fail with VmError::Script"
    );
    assert_eq!(cold_marks(&x.world.vm), before, "no writes or code loads on bad SkillInstigator");
}

#[test]
fn deactivate_all_refuses_direct_and_inherited_skipped_properties_write_free() {
    use ow_core::ObjectPath;

    let mut x = fx(ParityMode::Off, 3, true);
    let pc = make(x.vm(), "WillowGame.ToyController");
    let skip_mgr = {
        let vm = x.vm();
        vm.defs
            .find(&mut vm.space, &ObjectPath::parse("WillowGame.SkippedManager").unwrap())
            .unwrap()
            .unwrap()
    };
    let child_mgr = {
        let vm = x.vm();
        vm.defs
            .find(&mut vm.space, &ObjectPath::parse("WillowGame.ChildSkippedManager").unwrap())
            .unwrap()
            .unwrap()
    };
    for m in [skip_mgr, child_mgr] {
        let before = cold_marks(&x.world.vm);
        let n = not_yet(x.call(NATIVE_PATHS[1], m, vec![Value::Object(Some(pc))]));
        assert_eq!(n.missing, Missing::NotRead, "{n}");
        assert!(!ow_core::notyet::is_partial_writes(&n.to_string()), "{n}");
        assert_eq!(cold_marks(&x.world.vm), before, "skipped ActiveSkills must be write-free");
    }

    let clean_mgr = x.get_manager().unwrap().unwrap();
    let skip_skill = {
        let vm = x.vm();
        vm.defs
            .find(&mut vm.space, &ObjectPath::parse("WillowGame.SkippedSkill").unwrap())
            .unwrap()
            .unwrap()
    };
    let child_skill = {
        let vm = x.vm();
        vm.defs
            .find(&mut vm.space, &ObjectPath::parse("WillowGame.ChildSkippedSkill").unwrap())
            .unwrap()
            .unwrap()
    };
    for s in [skip_skill, child_skill] {
        set_required(x.vm(), clean_mgr, "ActiveSkills", Value::array(vec![Value::Object(Some(s))]), "test").unwrap();
        let before = cold_marks(&x.world.vm);
        let n = not_yet(x.call(NATIVE_PATHS[1], clean_mgr, vec![Value::Object(Some(pc))]));
        assert_eq!(n.missing, Missing::NotRead, "{n}");
        assert!(!ow_core::notyet::is_partial_writes(&n.to_string()), "{n}");
        assert_eq!(cold_marks(&x.world.vm), before, "skipped SkillInstigator must be write-free");
    }
}
