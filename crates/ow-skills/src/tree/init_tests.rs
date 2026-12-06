//! `InitPlayerSkillTree` on an invented `WillowGame.upk` (AGENTS.md rule 9; decision 2026-11-19-88). Expected answers
//! are written by hand from NATIVE_INIT_PLAYER_SKILL_TREE.md section 5. AI-assisted (Claude Code).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::AttributeSystem;
use ow_attr::api::{AttrError, EngineQuery, WorldParts};
use ow_core::Missing;
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::ObjectSpace;
use ow_package::testkit::script::{FunctionSpec, Param, ScriptToy};
use ow_vm::api::WorldHooks;

use super::*;

const NATIVE: u32 = 0x400 | 0x20000;
static NEXT: AtomicU32 = AtomicU32::new(0);

/// `WillowGame.upk`: the controller (with `PlayerSkillTree`, `PlayerClass` and the native), the tree class, the player
/// class definition (with `SkillTreePath`, unless `no_path`), the globals and the pawn data manager. `odd_tree`
/// declares `PlayerSkillTree` as a string instead (P1's data error); `tree_of_manager` declares it as an object of the
/// manager's class (a field the tree class cannot be assigned to). `ToyHolder`'s `Target` names `ToyClass`, a player
/// class definition that stays an unloaded store handle when the holder is loaded.
fn package(odd_tree: bool, no_path: bool, tree_of_manager: bool) -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&[
        "Class",
        "Function",
        "ObjectProperty",
        "StrProperty",
        "ByteProperty",
        "BoolProperty",
        "IntProperty",
        "FloatProperty",
        "NameProperty",
        "DelegateProperty",
    ]);
    let object = t.class("Object", 0);
    let tree = t.class("PlayerSkillTree", object);
    let class_def = t.class("PlayerClassDefinition", object);
    if !no_path {
        t.prop("Str", class_def, "SkillTreePath", 0, 0);
    }
    let controller = t.class("WillowPlayerController", object);
    let manager = t.class("WillowPlayerPawnDataManager", object);
    if odd_tree {
        t.prop("Str", controller, "PlayerSkillTree", 0, 0);
    } else if tree_of_manager {
        t.prop("Object", controller, "PlayerSkillTree", 0, manager);
    } else {
        t.prop("Object", controller, "PlayerSkillTree", 0, tree);
    }
    t.prop("Object", controller, "PlayerClass", 0, class_def);
    t.prop("Byte", controller, "Role", 0, 0);
    t.prop("Bool", controller, "bPendingDelete", 0, 0);
    t.prop("Delegate", controller, "__OnSkillTreeReset__Delegate", 0, 0);
    let spec = FunctionSpec::new(NATIVE, "InitPlayerSkillTree");
    t.function(controller, "InitPlayerSkillTree", &[], None, &[], &spec, |_| None);
    let reset_spec = FunctionSpec::new(NATIVE, "ResetSkillTree");
    t.function(
        controller,
        "ResetSkillTree",
        &[
            Param { kind: "Bool".into(), name: "bIgnoreProficiencies".into(), flags: 0, type_ref: 0 },
            Param { kind: "Bool".into(), name: "bIsCharacterLoad".into(), flags: 0, type_ref: 0 },
        ],
        Some(("Int", 0)),
        &[],
        &reset_spec,
        |_| None,
    );
    let on_reset_spec = FunctionSpec::new(NATIVE, "OnResetCallback");
    t.function(
        controller,
        "OnResetCallback",
        &[Param { kind: "Int".into(), name: "Refund".into(), flags: 0, type_ref: 0 }],
        None,
        &[],
        &on_reset_spec,
        |_| None,
    );
    let upd_spec = FunctionSpec::new(NATIVE, "UpdateSkillsAfterTreeReset");
    t.function(controller, "UpdateSkillsAfterTreeReset", &[], None, &[], &upd_spec, |_| None);
    let cli_spec = FunctionSpec::new(NATIVE, "ClientResetSkillTree");
    t.function(
        controller,
        "ClientResetSkillTree",
        &[Param { kind: "Bool".into(), name: "bIgnoreProficiencies".into(), flags: 0, type_ref: 0 }],
        None,
        &[],
        &cli_spec,
        |_| None,
    );
    let stream_spec = FunctionSpec::new(NATIVE, "RunStreamingDataEvent");
    t.function(
        controller,
        "RunStreamingDataEvent",
        &[
            Param { kind: "Name".into(), name: "EventName".into(), flags: 0, type_ref: 0 },
            Param { kind: "Object".into(), name: "EventInstigator".into(), flags: 0, type_ref: object },
            Param { kind: "Object".into(), name: "OtherEventParticipantObject".into(), flags: 0, type_ref: object },
            Param { kind: "Int".into(), name: "IntParam".into(), flags: 0, type_ref: 0 },
            Param { kind: "Float".into(), name: "FloatParam".into(), flags: 0, type_ref: 0 },
        ],
        None,
        &[],
        &stream_spec,
        |_| None,
    );
    // COLD-CLASS-AUDIT: subclasses no fixture call warms.
    t.class("ToyColdController", controller);
    t.class("ToyColdClassDefinition", class_def);
    // Non-controller listener class (e.g. SkillTreeGFxObject) for P2/ResetSkillTree preflight tests.
    t.class("ToyNonControllerListener", object);
    let globals = t.class("WillowGlobals", object);
    t.prop("Object", globals, "ThePlayerPawnDataManager", 0, manager);
    let holder = t.class("Holder", object);
    t.prop("Object", holder, "Target", 0, class_def);
    let mut d = 0i32.to_le_bytes().to_vec();
    d.extend_from_slice(&t.none);
    let toy_class = t.p.add_export(class_def, "ToyClass", d);
    let mut h = 0i32.to_le_bytes().to_vec();
    h.extend(t.p.object_tag("Target", toy_class));
    h.extend_from_slice(&t.none);
    t.p.add_export(holder, "ToyHolder", h);
    t.p.build()
}

/// Toy world hooks: only the globals object (or none, for P4's world `NotYet`).
struct GlobalsOnly(Option<ObjRef>);
impl WorldHooks for GlobalsOnly {
    fn globals(&mut self, _: WorldParts<'_>) -> Result<ObjRef, AttrError> {
        self.0.ok_or_else(|| {
            AttrError::NotYet(ow_core::NotYet::layer_absent("the toy world's globals", "a globals object", "toy"))
        })
    }
    fn game_info(&mut self, _: WorldParts<'_>) -> Result<ObjRef, AttrError> {
        Err(AttrError::BadData { reason: "no game info".into() })
    }
    fn engine_query(&mut self, _: EngineQuery, _: ObjRef, _: WorldParts<'_>) -> Result<Option<ObjRef>, AttrError> {
        Err(AttrError::BadData { reason: "no engine query".into() })
    }
}

struct Fx {
    vm: Vm,
    dir: PathBuf,
    controller: ObjRef,
    globals: ObjRef,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn fx_with(mode: ParityMode, odd_tree: bool, with_globals: bool) -> Fx {
    fx_full(mode, odd_tree, with_globals, false)
}

fn fx_full(mode: ParityMode, odd_tree: bool, with_globals: bool, no_path: bool) -> Fx {
    fx_all(mode, odd_tree, with_globals, no_path, false)
}

fn fx_all(mode: ParityMode, odd_tree: bool, with_globals: bool, no_path: bool, tree_of_manager: bool) -> Fx {
    let dir = std::env::temp_dir().join(format!(
        "ow-skills-init-tree-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let bytes = package(odd_tree, no_path, tree_of_manager);
    let defs = DefStore::from_synthetic(&dir, &[("WillowGame.upk", &bytes)], IdentityPolicy::FirstInScanOrder, mode).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), mode);
    let class = vm.find_class("WillowGame.WillowGlobals").unwrap();
    let globals = ow_vm::interp::instantiate_from_defaults(&mut vm, class).unwrap();
    let hooks = GlobalsOnly(with_globals.then_some(globals));
    vm.set_world_hooks(Rc::new(RefCell::new(hooks))).unwrap();
    let class = vm.find_class("WillowGame.WillowPlayerController").unwrap();
    let controller = ow_vm::interp::instantiate_from_defaults(&mut vm, class).unwrap();
    vm.audit_native_shadows();
    Pack.register(&mut vm).unwrap();
    assert!(vm.native_shadows().is_empty());
    Fx { vm, dir, controller, globals }
}

fn fx() -> Fx {
    fx_with(ParityMode::Off, false, true)
}

impl Fx {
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

    fn make(&mut self, class: &str) -> ObjRef {
        let c = self.vm.find_class(class).unwrap();
        ow_vm::interp::instantiate_from_defaults(&mut self.vm, c).unwrap()
    }

    /// A manager in the globals and a player class whose `SkillTreePath` is `path`.
    fn ready(&mut self, path: &str) -> (ObjRef, ObjRef) {
        let manager = self.make("WillowGame.WillowPlayerPawnDataManager");
        let g = self.globals;
        self.set(g, "ThePlayerPawnDataManager", Value::Object(Some(manager)));
        let class = self.make("WillowGame.PlayerClassDefinition");
        self.set(class, "SkillTreePath", Value::Str(path.into()));
        let c = self.controller;
        self.set(c, "PlayerClass", Value::Object(Some(class)));
        (manager, class)
    }

    fn call(&mut self) -> Result<Value, VmError> {
        let f = self.vm.find_function(PATH)?;
        Ok(self.vm.call(f, Some(self.controller), Vec::new())?.ret)
    }

    fn requests(&mut self) -> Vec<SkillTreeRequest> {
        pending(&mut self.vm).unwrap().borrow().requests.clone()
    }

    fn tree(&self) -> Option<ObjRef> {
        match self.get(self.controller, "PlayerSkillTree") {
            Value::Object(o) => o,
            other => panic!("{other:?}"),
        }
    }

    /// The live `PlayerSkillTree` objects.
    fn objects(&mut self) -> usize {
        let c = self.vm.find_class(TREE_CLASS).unwrap();
        self.vm.space.heap.live(&self.vm.space.classes, c).count()
    }
}

/// The slice minimum: a new tree, outer the controller, in `PlayerSkillTree`; one pending request with all seven
/// arguments for a dotted path; nothing delivered.
#[test]
fn a_new_tree_and_one_pending_request_for_a_dotted_path() {
    let mut x = fx();
    let (manager, _) = x.ready("GD_Siren_Skills.SkillTree");
    x.call().unwrap();
    let tree = x.tree().expect("a tree");
    let o = x.vm.space.heap.get(tree).unwrap();
    assert_eq!(o.outer, Some(x.controller), "outer the controller");
    assert_eq!(Some(o.class), x.vm.space.classes.by_path(TREE_CLASS));
    let c = x.controller;
    assert_eq!(
        x.requests(),
        [SkillTreeRequest {
            path: "GD_Siren_Skills.SkillTree".into(),
            player_context: c,
            payload: None,
            instigator: c,
            int_param: 0,
            float_param: 0.0,
            event: EVENT.into(),
            manager,
        }]
    );
}

/// The four request cases in Off (A1, A2): a dotless path, the empty string included, records nothing; no manager or
/// no player class makes no request. The tree is made in every case.
#[test]
fn no_request_without_a_dot_a_manager_or_a_player_class() {
    for path in ["NoDotHere", ""] {
        let mut x = fx();
        x.ready(path);
        x.call().unwrap();
        assert!(x.tree().is_some(), "{path:?}: the tree is made");
        assert!(x.requests().is_empty(), "{path:?}: nothing recorded");
    }
    let mut x = fx();
    x.ready("A.B");
    let g = x.globals;
    x.set(g, "ThePlayerPawnDataManager", Value::Object(None));
    x.call().unwrap();
    assert!(x.tree().is_some() && x.requests().is_empty(), "no manager: no request");
    let mut x = fx();
    x.ready("A.B");
    let c = x.controller;
    x.set(c, "PlayerClass", Value::Object(None));
    x.call().unwrap();
    assert!(x.tree().is_some() && x.requests().is_empty(), "no player class: no request");
}

/// P2 (NATIVE_MAYA_SKILL_TREE_GAPS.md §2.1 & §2.5): an existing tree skips allocation, globals/player-class reads,
/// and streaming requests, and resets the existing tree in place via `ResetSkillTree(false, false)`.
#[test]
fn an_existing_tree_resets_without_allocating_or_queuing() {
    let mut x = fx();
    x.ready("A.B");
    let old = x.make(TREE_CLASS);
    let c = x.controller;
    x.set(c, "PlayerSkillTree", Value::Object(Some(old)));
    let before = x.objects();
    x.call().unwrap();
    assert_eq!(x.tree(), Some(old), "existing tree kept");
    assert_eq!(x.objects(), before, "no new tree allocated");
    assert!(x.requests().is_empty(), "no streaming request queued");
}

/// P4: a world without globals answers its own `NotYet` (layer absent), unchanged, before any write.
#[test]
fn a_world_without_globals_answers_its_own_not_yet_before_any_write() {
    let mut x = fx_with(ParityMode::Off, false, false);
    let before = x.objects();
    let VmError::NotYet(n) = x.call().unwrap_err() else { panic!("a NotYet") };
    assert!(matches!(n.missing, Missing::LayerAbsent(_)), "{n}");
    assert!(!n.what.contains(PARTIAL_WRITES), "{n}");
    assert_eq!(x.tree(), None);
    assert_eq!(x.objects(), before);
}

/// P1: `PlayerSkillTree` declared as something other than an object property is a data error, before any write.
#[test]
fn a_tree_field_of_another_kind_is_a_data_error() {
    let mut x = fx_with(ParityMode::Off, true, true);
    let before = x.objects();
    let e = x.call().unwrap_err();
    assert!(matches!(e, VmError::Script { .. }), "{e:?}");
    assert_eq!(x.objects(), before);
}

/// A `NotYet` after a write gets the prefix once and keeps its kind and record; other errors pass unchanged.
#[test]
fn a_not_yet_after_a_write_is_marked_once() {
    let n = after_write(ow_core::NotYet::not_read("Toy.Thing", "TOY.md").into());
    let VmError::NotYet(n) = n else { panic!() };
    assert_eq!(n.what, format!("{PARTIAL_WRITES}: Toy.Thing"));
    assert_eq!((n.missing, n.record), (Missing::NotRead, "TOY.md"));
    let VmError::NotYet(again) = after_write(VmError::NotYet(n)) else { panic!() };
    assert_eq!(again.what.matches(PARTIAL_WRITES).count(), 1);
    let other = after_write(bad("toy"));
    assert!(matches!(other, VmError::Script { .. }));
}

/// Reference binds neither `InitPlayerSkillTree` nor `ResetSkillTree` (architecture R3).
#[test]
fn reference_binds_nothing() {
    let mut x = fx_with(ParityMode::Reference, false, true);
    for path in [PATH, RESET_PATH] {
        let id = x.vm.find_function(path).unwrap();
        let f = x.vm.function(id).unwrap();
        let key = f.native_key.clone().unwrap();
        assert!(!x.vm.has_native(&key), "{path} must stay unbound in Reference");
    }
    let mut o = fx();
    for path in [PATH, RESET_PATH] {
        let id = o.vm.find_function(path).unwrap();
        let f = o.vm.function(id).unwrap();
        let key = f.native_key.clone().unwrap();
        assert!(o.vm.has_native(&key), "{path} must be bound in Off");
    }
}

/// P5b is read only for a request (the note at 094415f3): a player class whose class declares no `SkillTreePath` is
/// not read without a manager (no request, the tree made), and is a data error before any write with one.
#[test]
fn the_skill_tree_path_is_read_only_for_a_request() {
    let mut x = fx_full(ParityMode::Off, false, true, true);
    let class = x.make("WillowGame.PlayerClassDefinition");
    let c = x.controller;
    x.set(c, "PlayerClass", Value::Object(Some(class)));
    x.call().unwrap();
    assert!(x.tree().is_some() && x.requests().is_empty(), "no manager: SkillTreePath is not read");
    let mut x = fx_full(ParityMode::Off, false, true, true);
    let manager = x.make("WillowGame.WillowPlayerPawnDataManager");
    let g = x.globals;
    x.set(g, "ThePlayerPawnDataManager", Value::Object(Some(manager)));
    let class = x.make("WillowGame.PlayerClassDefinition");
    let c = x.controller;
    x.set(c, "PlayerClass", Value::Object(Some(class)));
    let before = x.objects();
    let e = x.call().unwrap_err();
    assert!(matches!(e, VmError::Script { .. }), "{e:?}");
    assert_eq!(x.objects(), before, "refused before the tree is allocated");
    assert_eq!(x.tree(), None);
}

/// An unloaded player class (review r1 of #475): P5b's read would need a load, a write, so it is a named `NotYet`
/// before any write, and the handle stays unloaded.
#[test]
fn an_unloaded_player_class_is_a_not_yet_before_any_write() {
    let mut x = fx();
    x.ready("A.B");
    let path = ow_core::ObjectPath::parse("WillowGame.ToyHolder").unwrap();
    let holder = x.vm.defs.find(&mut x.vm.space, &path).unwrap().unwrap();
    let Value::Object(Some(handle)) = x.get(holder, "Target") else { panic!() };
    assert!(x.vm.defs.is_unloaded(&x.vm.space, handle));
    let c = x.controller;
    x.set(c, "PlayerClass", Value::Object(Some(handle)));
    let before = x.objects();
    let VmError::NotYet(n) = x.call().unwrap_err() else { panic!("a NotYet") };
    assert!(n.what.contains("the player class") && n.what.contains("is not loaded"), "{n}");
    assert!(!n.what.starts_with(PARTIAL_WRITES), "{n}");
    assert!(x.vm.defs.is_unloaded(&x.vm.space, handle), "nothing loaded");
    assert_eq!((x.objects(), x.tree()), (before, None));
    assert!(x.requests().is_empty());
}

/// A tree field whose declared class cannot hold the tree (review r1 of #475): the heap's typed `WrongClass` error
/// after P3 and before W1, so no tree is allocated.
#[test]
fn a_tree_field_of_an_incompatible_class_is_refused_before_the_tree_is_made() {
    let mut x = fx_all(ParityMode::Off, false, true, false, true);
    let before = x.objects();
    let e = x.call().unwrap_err();
    assert!(matches!(e, VmError::Heap(ow_object::heap::HeapError::WrongClass { .. })), "{e:?}");
    assert_eq!(x.objects(), before, "no tree allocated");
}

/// A borrowed request queue (review r1 of #475): refused before W1, so a retry once the borrow is gone makes the tree
/// and queues the request.
#[test]
fn a_borrowed_queue_is_refused_before_the_tree_is_made() {
    let mut x = fx();
    x.ready("A.B");
    let queue = pending(&mut x.vm).unwrap();
    let before = x.objects();
    {
        let _held = queue.borrow();
        let e = x.call().unwrap_err();
        assert!(matches!(e, VmError::ServiceBorrowed(_)), "{e:?}");
        assert_eq!((x.objects(), x.tree()), (before, None), "nothing made");
    }
    x.call().unwrap();
    assert!(x.tree().is_some());
    assert_eq!(x.requests().len(), 1, "the retry queues the request");
}

/// P3 answers setup's own result (review r2 of #475): a lookup that failed at setup is returned as it was, and no
/// second lookup runs in the preflight.
#[test]
fn p3_answers_the_setup_lookup_error_unchanged() {
    let mut x = fx();
    x.ready("A.B");
    let original = VmError::Script { function: "toy-setup".into(), message: "the toy lookup failed".into() };
    let s = x.vm.service::<TreeClassSetup>().unwrap();
    s.borrow_mut().0 = Err(original.clone());
    let before = x.objects();
    assert_eq!(x.call().unwrap_err(), original);
    assert_eq!((x.objects(), x.tree()), (before, None), "nothing made");
}

/// P4 comes before P5a (review r2 of #475): with no globals, the world's own `NotYet` comes out first, whatever the
/// player class holds.
#[test]
fn no_globals_comes_out_before_the_player_class_is_read() {
    let mut x = fx_with(ParityMode::Off, false, false);
    let class = x.make("WillowGame.PlayerClassDefinition");
    let c = x.controller;
    x.set(c, "PlayerClass", Value::Object(Some(class)));
    let VmError::NotYet(n) = x.call().unwrap_err() else { panic!("a NotYet") };
    assert!(matches!(n.missing, Missing::LayerAbsent(_)), "{n}");
    assert_eq!(n.what, "the toy world's globals", "the world's NotYet, unchanged");
}

/// COLD-CLASS-AUDIT (lane COLD-CLASS-AUDIT-SKILLS): `InitPlayerSkillTree` on a cold controller whose existing tree
/// has a non-controller listener refuses write-free in preflight without loading any class code, leaving all five
/// #518 counters unchanged.
#[test]
fn a_cold_controller_loads_no_code() {
    let mut x = fx();
    x.ready("A.B");
    let cold = |x: &mut Fx, class: &str| {
        let vm = &mut x.vm;
        let (code, store) = vm.defs.code_mut();
        let key = code.find_class(store, class).unwrap();
        let c = code.define_layout(store, &mut vm.space.names, &mut vm.space.classes, key).unwrap();
        assert!(!vm.class_code_loaded(c), "{class} starts cold");
        vm.space.alloc(c, "Cold", None, ow_object::heap::Origin::Runtime).unwrap()
    };
    let controller = cold(&mut x, "WillowGame.ToyColdController");
    let class = cold(&mut x, "WillowGame.ToyColdClassDefinition");
    x.set(class, "SkillTreePath", Value::Str("A.B".into()));
    x.set(controller, "PlayerClass", Value::Object(Some(class)));
    let old = x.make(TREE_CLASS);
    x.set(controller, "PlayerSkillTree", Value::Object(Some(old)));
    let gfx = x.make("WillowGame.ToyNonControllerListener");
    install_listeners(&mut x.vm).unwrap().borrow_mut().register(old, gfx);
    let marks = |vm: &Vm| (vm.class_code_loads(), vm.space.heap.committed_writes(), vm.rng.draws(), vm.defs.load_transitions(), vm.space.names.len());
    let before = marks(&x.vm);
    let f = x.vm.find_function(PATH).unwrap();
    let r = x.vm.call(f, Some(controller), Vec::new());
    assert!(
        matches!(&r, Err(VmError::NotYet(n)) if n.missing == Missing::NotRead && n.what.contains("non-WillowPlayerController")),
        "{r:?}"
    );
    assert_eq!(marks(&x.vm), before, "no code load, write, draw, store load or name");
}

// ---------------------------------------------------------------------------------------------------------------
// Cluster 2 tests (NATIVE_MAYA_SKILL_TREE_GAPS.md §§2, 6.2)
// ---------------------------------------------------------------------------------------------------------------

/// Helper: binds a native callback onto an already-declared package method on `WillowPlayerController`.
fn attach_hook(
    vm: &mut Vm,
    path: &str,
    body: impl Fn(&mut NativeCall<'_>) -> Result<Value, VmError> + 'static,
) {
    ow_combat::hit::bind(vm, path, Rc::new(body)).unwrap();
}

/// Builds a small initialized `SkillTree` with one root action skill (max 1), one child branch skill (max 5), and
/// one proficiency skill (max 5), and stores it on `tree_obj` in `Trees`.
fn seed_initialized_tree(vm: &mut Vm, tree_obj: ObjRef) -> (ObjRef, ObjRef, ObjRef) {
    let mut t_fx = crate::skills::fixture::Fx::new();
    let ts = t_fx.tree_classes();
    let action = t_fx.skill("Pkg.Action", "Act", "SKILL_TYPE_Action", 1);
    let child = t_fx.skill("Pkg.Child", "Ch", "SKILL_TYPE_Passive", 5);
    let prof = t_fx.skill("Pkg.Prof", "Pr", "SKILL_TYPE_Proficiency", 5);
    let tree_def = t_fx.obj("WillowGame.SkillTreeDefinition", "Pkg.Tree");
    let root = t_fx.obj("WillowGame.SkillTreeBranchDefinition", "Pkg.Root");
    let br = t_fx.obj("WillowGame.SkillTreeBranchDefinition", "Pkg.Br");
    t_fx.set(tree_def, "Root", Value::Object(Some(root)));
    let r_tiers = t_fx.array(vec![t_fx.tier(&ts, &[action], 1)]);
    t_fx.set(root, "Tiers", r_tiers);
    let kids = t_fx.objects(&[br]);
    t_fx.set(root, "Children", kids);
    let b_tiers = t_fx.array(vec![t_fx.tier(&ts, &[child], 5)]);
    t_fx.set(br, "Tiers", b_tiers);
    let mut cx = t_fx.cx();
    let def = crate::tree::read_tree(&mut cx, tree_def).unwrap();
    let mut st = crate::tree::SkillTree::initialize(&mut cx, def, Some(&[prof])).unwrap();
    assert!(st.upgrade(&mut cx, action).unwrap());
    assert!(st.upgrade(&mut cx, child).unwrap());
    assert!(st.upgrade(&mut cx, child).unwrap());
    assert!(st.upgrade(&mut cx, prof).unwrap());
    assert_eq!(st.points_spent().unwrap(), 3);
    install(vm).unwrap().borrow_mut().put(tree_obj, st);
    (action, child, prof)
}

#[test]
fn p2_and_reset_skill_tree_notify_listeners_and_respect_role_and_character_load() {
    let mut x = fx();
    let log: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));

    let log_del = log.clone();
    attach_hook(
        &mut x.vm,
        "WillowGame.WillowPlayerController.OnResetCallback",
        move |c| {
            let who = c.this.unwrap();
            let refund = match c.arg(0)? { Value::Int(v) => *v, _ => -1 };
            log_del.borrow_mut().push(format!("delegate:{who:?}:{refund}"));
            Ok(Value::None)
        },
    );
    let log_upd = log.clone();
    attach_hook(
        &mut x.vm,
        "WillowGame.WillowPlayerController.UpdateSkillsAfterTreeReset",
        move |c| {
            let who = c.this.unwrap();
            log_upd.borrow_mut().push(format!("update:{who:?}"));
            Ok(Value::None)
        },
    );
    let log_cli = log.clone();
    attach_hook(
        &mut x.vm,
        "WillowGame.WillowPlayerController.ClientResetSkillTree",
        move |c| {
            let b = match c.arg(0)? { Value::Bool(v) => *v, _ => false };
            log_cli.borrow_mut().push(format!("client:{b}"));
            Ok(Value::None)
        },
    );

    let c1 = x.controller;
    let c2 = x.make(CONTROLLER_CLASS);
    let tree_obj = x.make(TREE_CLASS);
    x.set(c1, "PlayerSkillTree", Value::Object(Some(tree_obj)));
    x.set(c1, "Role", Value::Byte(ROLE_AUTHORITY));
    let del_fn = x.vm.space.names.intern("OnResetCallback");
    x.set(
        c1,
        "__OnSkillTreeReset__Delegate",
        Value::Delegate(Some(DelegateValue { object: Some(c1), function: del_fn })),
    );
    // Register c1 twice (deduplicated) and c2 once; c2 has pending-kill target so its delegate is skipped.
    let dead_target = x.make(CONTROLLER_CLASS);
    x.set(dead_target, "bPendingDelete", Value::Bool(true));
    x.set(
        c2,
        "__OnSkillTreeReset__Delegate",
        Value::Delegate(Some(DelegateValue { object: Some(dead_target), function: del_fn })),
    );
    {
        let svc = install_listeners(&mut x.vm).unwrap();
        let mut guard = svc.borrow_mut();
        guard.register(tree_obj, c1);
        guard.register(tree_obj, c1);
        guard.register(tree_obj, c2);
    }

    // 1. P2 via InitPlayerSkillTree() with Role == 3: resets tree (bIgnoreProficiencies=false), notifies c1 then c2,
    //    calls ClientResetSkillTree(false), queues nothing, allocates nothing.
    let (_action, _child, prof) = seed_initialized_tree(&mut x.vm, tree_obj);
    let before_objs = x.objects();
    x.call().unwrap();
    assert_eq!(x.objects(), before_objs);
    assert!(x.requests().is_empty());
    assert_eq!(
        *log.borrow(),
        vec![
            format!("delegate:{c1:?}:3"),
            format!("update:{c1:?}"),
            format!("update:{c2:?}"),
            "client:false".to_string(),
        ]
    );
    {
        let trees = install(&mut x.vm).unwrap();
        let st = trees.borrow();
        let tree = st.get(tree_obj).unwrap();
        assert_eq!(tree.points_spent().unwrap(), 0);
        assert_eq!(tree.unlocked(0, 0), Some(true));
        assert_eq!(tree.unlocked(1, 0), Some(false));
        assert_eq!(
            tree.skills().iter().find(|s| s.definition == prof).unwrap().grade,
            0,
            "bIgnoreProficiencies=false clears proficiencies"
        );
    }

    // 2. Standalone ResetSkillTree(true, true): preserves proficiency grades, returns refund, suppresses ClientResetSkillTree.
    log.borrow_mut().clear();
    install_listeners(&mut x.vm).unwrap().borrow_mut().unregister(tree_obj, c2);
    let (_action, _child, prof2) = seed_initialized_tree(&mut x.vm, tree_obj);
    let reset_fn = x.vm.find_function(RESET_PATH).unwrap();
    let res = x
        .vm
        .call(reset_fn, Some(c1), vec![Value::Bool(true), Value::Bool(true)])
        .unwrap();
    assert_eq!(res.ret, Value::Int(3));
    assert_eq!(
        *log.borrow(),
        vec![format!("delegate:{c1:?}:3"), format!("update:{c1:?}")],
        "bIsCharacterLoad=true suppresses ClientResetSkillTree"
    );
    {
        let trees = install(&mut x.vm).unwrap();
        let st = trees.borrow();
        let tree = st.get(tree_obj).unwrap();
        assert_eq!(
            tree.skills().iter().find(|s| s.definition == prof2).unwrap().grade,
            1,
            "bIgnoreProficiencies=true preserves proficiencies"
        );
    }

    // 3. Role < 3 suppresses ClientResetSkillTree even when bIsCharacterLoad == false.
    log.borrow_mut().clear();
    x.set(c1, "Role", Value::Byte(1));
    seed_initialized_tree(&mut x.vm, tree_obj);
    let res = x
        .vm
        .call(reset_fn, Some(c1), vec![Value::Bool(false), Value::Bool(false)])
        .unwrap();
    assert_eq!(res.ret, Value::Int(3));
    assert_eq!(
        *log.borrow(),
        vec![format!("delegate:{c1:?}:3"), format!("update:{c1:?}")],
        "Role < 3 never calls ClientResetSkillTree"
    );

    // 4. PlayerSkillTree == None returns 0 and still dispatches ClientResetSkillTree when Role == 3.
    log.borrow_mut().clear();
    x.set(c1, "Role", Value::Byte(ROLE_AUTHORITY));
    x.set(c1, "PlayerSkillTree", Value::Object(None));
    let res = x
        .vm
        .call(reset_fn, Some(c1), vec![Value::Bool(true), Value::Bool(false)])
        .unwrap();
    assert_eq!(res.ret, Value::Int(0));
    assert_eq!(*log.borrow(), vec!["client:true".to_string()]);
}

#[test]
fn reset_skill_tree_non_controller_listener_refuses_write_free_and_mid_reset_is_partial_writes() {
    let mut x = fx();
    let c = x.controller;
    let tree_obj = x.make(TREE_CLASS);
    x.set(c, "PlayerSkillTree", Value::Object(Some(tree_obj)));
    seed_initialized_tree(&mut x.vm, tree_obj);
    let gfx = x.make("WillowGame.ToyNonControllerListener");
    install_listeners(&mut x.vm).unwrap().borrow_mut().register(tree_obj, gfx);

    // 1. Preflight refusal: tree grades remain untouched (3 points spent).
    let reset_fn = x.vm.find_function(RESET_PATH).unwrap();
    let err = x
        .vm
        .call(reset_fn, Some(c), vec![Value::Bool(false), Value::Bool(false)])
        .unwrap_err();
    match err {
        VmError::NotYet(n) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert!(n.what.contains("non-WillowPlayerController"), "{n}");
            assert!(!n.what.contains(PARTIAL_WRITES), "preflight is write-free: {n}");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        install(&mut x.vm).unwrap().borrow().get(tree_obj).unwrap().points_spent().unwrap(),
        3,
        "grades unchanged on preflight refusal"
    );

    // 2. Mid-reset registration of a non-controller listener: live re-check raises NotRead with PARTIAL_WRITES!
    {
        let svc = install_listeners(&mut x.vm).unwrap();
        let mut g = svc.borrow_mut();
        g.unregister(tree_obj, gfx);
        g.register(tree_obj, c);
    }
    attach_hook(
        &mut x.vm,
        "WillowGame.WillowPlayerController.UpdateSkillsAfterTreeReset",
        move |call| {
            install_listeners(call.vm)?.borrow_mut().register(tree_obj, gfx);
            Ok(Value::None)
        },
    );
    let err2 = x
        .vm
        .call(reset_fn, Some(c), vec![Value::Bool(false), Value::Bool(false)])
        .unwrap_err();
    match err2 {
        VmError::NotYet(n) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert!(n.what.contains(PARTIAL_WRITES), "mid-reset refusal must mark partial writes: {n}");
            assert!(n.what.contains("non-WillowPlayerController"), "{n}");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn pending_skill_tree_load_delivery_runs_streaming_data_event_and_initializes_tree() {
    let mut x = fx();
    x.ready("GD_Siren_Skills.SkillTree");
    // Step 1: InitPlayerSkillTree allocates tree and queues PendingSkillTreeLoads.
    x.call().unwrap();
    let tree_obj = x.tree().expect("allocated tree");
    assert_eq!(x.requests().len(), 1);

    // Step 2: Synthetic RunStreamingDataEvent mimicking WillowGame.WillowPlayerController.RunStreamingDataEvent:
    //   Initialize(SkillTreeDef) -> RegisterListener(Self) -> SetTimer(0.0001, false, 'NotifyReadyToLoadPendingSavegame').
    let timers: Rc<RefCell<Vec<(f32, bool, String)>>> = Rc::new(RefCell::new(Vec::new()));
    let timers_cb = timers.clone();
    let seen_event: Rc<RefCell<Option<(String, Option<ObjRef>, Option<ObjRef>, i32, f32)>>> =
        Rc::new(RefCell::new(None));
    let seen_cb = seen_event.clone();
    attach_hook(
        &mut x.vm,
        "WillowGame.WillowPlayerController.RunStreamingDataEvent",
        move |c| {
            let me = c.this.unwrap();
            let ev = match c.arg(0)? {
                Value::Name(n) => c.vm.space.names.text(*n).into_owned(),
                other => panic!("expected Name, got {other:?}"),
            };
            let inst = match c.arg(1)? { Value::Object(o) => *o, _ => None };
            let other = match c.arg(2)? { Value::Object(o) => *o, _ => None };
            let ip = match c.arg(3)? { Value::Int(v) => *v, _ => -1 };
            let fp = match c.arg(4)? { Value::Float(v) => *v, _ => -1.0 };
            *seen_cb.borrow_mut() = Some((ev.clone(), inst, other, ip, fp));
            if ev == EVENT {
                let cls = c.vm.space.heap.get(me)?.class;
                let p = c.vm.space.prop(cls, "PlayerSkillTree").unwrap();
                let Value::Object(Some(pst)) = c.vm.space.read(me, PropAddr::scalar(p))?.clone() else {
                    panic!("no PlayerSkillTree");
                };
                // Initialize empty tree (mimicking PlayerSkillTree.Initialize(def)) and register controller as listener.
                let mut cx = EvalCx::new(&mut *c.vm);
                let st = crate::tree::SkillTree::initialize(&mut cx, crate::tree::TreeDef::empty(), Some(&[])).unwrap();
                install(c.vm)?.borrow_mut().put(pst, st);
                install_listeners(c.vm)?.borrow_mut().register(pst, me);
                timers_cb.borrow_mut().push((0.0001, false, "NotifyReadyToLoadPendingSavegame".into()));
            }
            Ok(Value::None)
        },
    );

    let fake_def = x.make("WillowGame.Object");
    let count = deliver_pending_skill_tree_loads(&mut x.vm, |_vm, req| {
        assert_eq!(req.path, "GD_Siren_Skills.SkillTree");
        Ok(Some(fake_def))
    })
    .unwrap();
    assert_eq!(count, 1);
    assert!(x.requests().is_empty(), "FIFO queue drained");
    assert_eq!(
        *seen_event.borrow(),
        Some((EVENT.into(), None, Some(fake_def), 0, 0.0))
    );
    assert!(install(&mut x.vm).unwrap().borrow().get(tree_obj).is_some(), "tree initialized");
    assert_eq!(
        install_listeners(&mut x.vm).unwrap().borrow().snapshot(tree_obj),
        vec![x.controller],
        "controller registered as listener"
    );
    assert_eq!(
        *timers.borrow(),
        vec![(0.0001, false, "NotifyReadyToLoadPendingSavegame".to_string())]
    );
}

#[test]
fn reset_delegate_with_none_object_defaults_to_listener_and_unbound_client_reset_preflights_write_free() {
    let mut x = fx();
    let c = x.controller;
    let tree_obj = x.make(TREE_CLASS);
    x.set(c, "PlayerSkillTree", Value::Object(Some(tree_obj)));
    x.set(c, "Role", Value::Byte(ROLE_AUTHORITY));
    seed_initialized_tree(&mut x.vm, tree_obj);

    // 1. ClientResetSkillTree is declared native and unbound: Role == 3, bIsCharacterLoad == false refuses write-free
    //    before mutating tree grades (NATIVE_MAYA_SKILL_TREE_GAPS.md §2.5).
    let reset_fn = x.vm.find_function(RESET_PATH).unwrap();
    let err = x
        .vm
        .call(reset_fn, Some(c), vec![Value::Bool(false), Value::Bool(false)])
        .unwrap_err();
    assert!(
        matches!(err, VmError::NotYet(ref n) if n.missing == ow_core::Missing::NotPorted),
        "{err:?}"
    );
    assert_eq!(
        install(&mut x.vm).unwrap().borrow().get(tree_obj).unwrap().points_spent().unwrap(),
        3,
        "tree grades untouched when ClientResetSkillTree preflight fails"
    );

    // 2. DelegateValue { object: None, function } defaults target to the listener itself (§2.3 item 1).
    let seen: Rc<RefCell<Vec<(Option<ObjRef>, i32)>>> = Rc::new(RefCell::new(Vec::new()));
    let seen_cb = seen.clone();
    attach_hook(
        &mut x.vm,
        "WillowGame.WillowPlayerController.OnResetCallback",
        move |call| {
            let pts = match call.arg(0)? { Value::Int(i) => *i, _ => -1 };
            seen_cb.borrow_mut().push((call.this, pts));
            Ok(Value::None)
        },
    );
    attach_hook(
        &mut x.vm,
        "WillowGame.WillowPlayerController.UpdateSkillsAfterTreeReset",
        |_| Ok(Value::None),
    );
    attach_hook(
        &mut x.vm,
        "WillowGame.WillowPlayerController.ClientResetSkillTree",
        |_| Ok(Value::None),
    );
    let del_fn = x.vm.space.names.intern("OnResetCallback");
    x.set(
        c,
        "__OnSkillTreeReset__Delegate",
        Value::Delegate(Some(DelegateValue { object: None, function: del_fn })),
    );
    install_listeners(&mut x.vm).unwrap().borrow_mut().register(tree_obj, c);
    let res = x
        .vm
        .call(reset_fn, Some(c), vec![Value::Bool(false), Value::Bool(false)])
        .unwrap();
    assert_eq!(res.ret, Value::Int(3));
    assert_eq!(*seen.borrow(), vec![(Some(c), 3)]);
}

/// Regression: an uncallable `UpdateSkillsAfterTreeReset` or `__OnSkillTreeReset__Delegate` target on a skill tree
/// listener must fail in `preflight_reset` via `Vm::check_call` BEFORE `st.reset(...)` mutates the skill tree or
/// writes any heap state.
#[test]
fn reset_skill_tree_preflights_listener_delegate_and_update_skills_via_check_call() {
    // 1. Uncallable UpdateSkillsAfterTreeReset (unbound native) refuses before tree reset.
    let mut x = fx();
    let c = x.controller;
    let tree_obj = x.make(TREE_CLASS);
    x.set(c, "PlayerSkillTree", Value::Object(Some(tree_obj)));
    x.set(c, "Role", Value::Byte(ROLE_AUTHORITY));
    seed_initialized_tree(&mut x.vm, tree_obj);
    let reset_fn = x.vm.find_function(RESET_PATH).unwrap();
    // Leave UpdateSkillsAfterTreeReset unbound (only attach ClientResetSkillTree).
    attach_hook(
        &mut x.vm,
        "WillowGame.WillowPlayerController.ClientResetSkillTree",
        |_| Ok(Value::None),
    );
    install_listeners(&mut x.vm).unwrap().borrow_mut().register(tree_obj, c);
    let before_writes = x.vm.space.heap.committed_writes();
    let err = x
        .vm
        .call(reset_fn, Some(c), vec![Value::Bool(false), Value::Bool(false)])
        .unwrap_err();
    assert!(
        matches!(err, VmError::UnboundNative { .. } | VmError::NotYet(_)),
        "expected check_call refusal on UpdateSkillsAfterTreeReset, got {err:?}"
    );
    assert_eq!(x.vm.space.heap.committed_writes(), before_writes, "zero writes on UpdateSkillsAfterTreeReset refusal");
    // Verify skill tree grades were NOT reset (still 3 spent points!).
    let spent = install(&mut x.vm).unwrap().borrow().get(tree_obj).unwrap().points_spent().unwrap();
    assert_eq!(spent, 3, "skill tree must stay unmutated after check_call refusal");

    // 2. Uncallable __OnSkillTreeReset__Delegate (unbound native) refuses before tree reset.
    attach_hook(
        &mut x.vm,
        "WillowGame.WillowPlayerController.UpdateSkillsAfterTreeReset",
        |_| Ok(Value::None),
    );
    let del_fn = x.vm.space.names.intern("OnResetCallback");
    x.set(
        c,
        "__OnSkillTreeReset__Delegate",
        Value::Delegate(Some(DelegateValue { object: None, function: del_fn })),
    );
    let before_writes = x.vm.space.heap.committed_writes();
    let err2 = x
        .vm
        .call(reset_fn, Some(c), vec![Value::Bool(false), Value::Bool(false)])
        .unwrap_err();
    assert!(
        matches!(err2, VmError::UnboundNative { .. } | VmError::NotYet(_)),
        "expected check_call refusal on delegate, got {err2:?}"
    );
    assert_eq!(x.vm.space.heap.committed_writes(), before_writes, "zero writes on delegate refusal");
    let spent2 = install(&mut x.vm).unwrap().borrow().get(tree_obj).unwrap().points_spent().unwrap();
    assert_eq!(spent2, 3, "skill tree must stay unmutated after delegate check_call refusal");
}

#[test]
fn static_array_declarations_fail_write_free_across_init_and_preflight() {
    use ow_object::heap::Origin;
    use ow_object::layout::PropertyDecl;
    let mut x = fx();
    let obj_cls = x.vm.find_class("WillowGame.Object").unwrap();

    // 1. Static-array bDeleteMe rejected by is_pending_kill write-free.
    let mut del_decl = PropertyDecl::new(x.vm.space.names.intern("bDeleteMe"), PropKind::Bool);
    del_decl.array_dim = 2;
    let bad_del_cls = x.vm.space.classes.define("Test.StaticDel", Some(obj_cls), vec![del_decl]).unwrap();
    let bad_del = x.vm.space.alloc(bad_del_cls, "BadDel", None, Origin::Runtime).unwrap();
    let before = x.vm.space.heap.committed_writes();
    assert!(matches!(is_pending_kill(&x.vm, bad_del), Err(VmError::Script { .. })));
    assert_eq!(x.vm.space.heap.committed_writes(), before);

    // 2. Static-array __OnSkillTreeReset__Delegate rejected by read_reset_delegate write-free.
    let mut dlg_decl = PropertyDecl::new(
        x.vm.space.names.intern("__OnSkillTreeReset__Delegate"),
        PropKind::Delegate,
    );
    dlg_decl.array_dim = 2;
    let bad_dlg_cls = x.vm.space.classes.define("Test.StaticDlg", Some(obj_cls), vec![dlg_decl]).unwrap();
    let bad_dlg = x.vm.space.alloc(bad_dlg_cls, "BadDlg", None, Origin::Runtime).unwrap();
    let before = x.vm.space.heap.committed_writes();
    assert!(matches!(read_reset_delegate(&x.vm, bad_dlg), Err(VmError::Script { .. })));
    assert_eq!(x.vm.space.heap.committed_writes(), before);

    // 3. Static-array PlayerSkillTree rejected by declared() / init_player_skill_tree write-free.
    let mut pst_decl = PropertyDecl::new(
        x.vm.space.names.intern("PlayerSkillTree"),
        PropKind::Object { class: obj_cls },
    );
    pst_decl.array_dim = 2;
    let bad_ctrl_cls = x.vm.space.classes.define("Test.StaticCtrl", Some(obj_cls), vec![pst_decl]).unwrap();
    let bad_ctrl = x.vm.space.alloc(bad_ctrl_cls, "BadCtrl", None, Origin::Runtime).unwrap();
    let before = x.vm.space.heap.committed_writes();
    assert!(matches!(init_player_skill_tree(&mut x.vm, bad_ctrl), Err(VmError::Script { .. })));
    assert_eq!(x.vm.space.heap.committed_writes(), before);

    // 4. Static-array Root on SkillTreeDefinition rejected by preflight_tree_resident write-free.
    let mut root_decl = PropertyDecl::new(
        x.vm.space.names.intern("Root"),
        PropKind::Object { class: obj_cls },
    );
    root_decl.array_dim = 2;
    let bad_td_cls = x.vm.space.classes.define("Test.StaticTreeDef", Some(obj_cls), vec![root_decl]).unwrap();
    let bad_td = x.vm.space.alloc(bad_td_cls, "BadTD", None, Origin::Runtime).unwrap();
    let before = x.vm.space.heap.committed_writes();
    assert!(crate::tree::preflight_tree_resident(&x.vm, bad_td).is_err());
    assert_eq!(x.vm.space.heap.committed_writes(), before);
}

/// Pre-Sol audit regression:
/// 1. `ResetSkillTree` preflight uses `Vm::check_call` (not `Vm::check_prepared`), so calling `ResetSkillTree` with
///    bound native `ClientResetSkillTree`, `UpdateSkillsAfterTreeReset`, and `__OnSkillTreeReset__Delegate` adds zero
///    `native_shadows()` entries.
/// 2. An unloaded slotless `__OnSkillTreeReset__Delegate` target returns `NotYet { NotRead }` write-free instead of
///    failing with `HeapError::SlotOutOfRange` inside `is_pending_kill`.
#[test]
fn reset_skill_tree_preflight_keeps_zero_shadows_and_refuses_slotless_delegate_target_not_read() {
    let mut x = fx();
    let c = x.controller;
    let tree_obj = x.make(TREE_CLASS);
    x.set(c, "PlayerSkillTree", Value::Object(Some(tree_obj)));
    x.set(c, "Role", Value::Byte(ROLE_AUTHORITY));
    seed_initialized_tree(&mut x.vm, tree_obj);
    install_listeners(&mut x.vm).unwrap().borrow_mut().register(tree_obj, c);

    attach_hook(&mut x.vm, "WillowGame.WillowPlayerController.OnResetCallback", |_| Ok(Value::None));
    attach_hook(&mut x.vm, "WillowGame.WillowPlayerController.UpdateSkillsAfterTreeReset", |_| Ok(Value::None));
    attach_hook(&mut x.vm, "WillowGame.WillowPlayerController.ClientResetSkillTree", |_| Ok(Value::None));
    let del_fn = x.vm.space.names.intern("OnResetCallback");
    x.set(
        c,
        "__OnSkillTreeReset__Delegate",
        Value::Delegate(Some(DelegateValue { object: Some(c), function: del_fn })),
    );

    let reset_fn = x.vm.find_function(RESET_PATH).unwrap();
    let refund = x
        .vm
        .call(reset_fn, Some(c), vec![Value::Bool(false), Value::Bool(false)])
        .unwrap()
        .ret;
    assert_eq!(refund, Value::Int(3));
    assert!(x.vm.native_shadows().is_empty(), "shadows: {:?}", x.vm.native_shadows());

    // Slotless (cold/unloaded) delegate target must refuse with NotRead, not HeapError.
    let cold_target = x.make(CONTROLLER_CLASS);
    x.vm.space.heap.get_mut(cold_target).unwrap().slots.clear();
    x.set(
        c,
        "__OnSkillTreeReset__Delegate",
        Value::Delegate(Some(DelegateValue {
            object: Some(cold_target),
            function: del_fn,
        })),
    );
    let before = x.vm.space.heap.committed_writes();
    let err = x
        .vm
        .call(reset_fn, Some(c), vec![Value::Bool(false), Value::Bool(false)])
        .unwrap_err();
    assert!(
        matches!(err, VmError::NotYet(ref n) if n.missing == ow_core::Missing::NotRead),
        "expected NotRead for slotless delegate target, got {err:?}"
    );
    assert_eq!(x.vm.space.heap.committed_writes(), before);
}

#[test]
fn off_init_reset_and_sm_component_refuse_direct_and_inherited_skipped_props_write_free() {
    use ow_core::{Missing, ObjectPath};
    use ow_defs::DefStore;
    use ow_defs::identity::IdentityPolicy;
    use ow_object::heap::ObjectSpace;
    use ow_package::testkit::reflect::Declarations;
    use ow_package::testkit::{Export, PackageBuilder, ints};

    let core_bytes = {
        let mut d = Declarations::new(&["Int"]);
        let obj = d.cls("Object", 0);
        d.default_object(obj, "Object");
        d.build()
    };
    let wg_bytes = {
        let mut d = Declarations::new(&["Int", "Byte", "Object"]);
        let core_imp = d.p.add_import("Core", "Package", 0, "Core");
        let obj = d.p.add_import("Core", "Class", core_imp, "Object");
        let pst = d.cls("PlayerSkillTree", obj);
        d.default_object(pst, "PlayerSkillTree");
        let wpc = d.cls("WillowPlayerController", obj);
        d.prop("Object", wpc, "PlayerSkillTree", pst);
        d.prop("Byte", wpc, "Role", 0);
        d.prop("Object", wpc, "SMComponent", obj);
        d.default_object(wpc, "WillowPlayerController");
        d.build()
    };
    let defs_bytes = {
        let mut p = PackageBuilder::new_empty();
        p.names(["None", "PlayerSkillTree", "SMComponent", "IntProperty"]);
        let wg = p.add_import("Core", "Package", 0, "WillowGame");
        let wpc_cls = p.add_import("Core", "Class", wg, "WillowPlayerController");
        // Direct skip: PlayerSkillTree and SMComponent declared as Object, tagged as IntProperty.
        let mut direct_body = vec![0u8; 4];
        direct_body.extend(p.tag("PlayerSkillTree", "IntProperty", &ints(&[0])));
        direct_body.extend(p.tag("SMComponent", "IntProperty", &ints(&[0])));
        direct_body.extend(p.none());
        let direct_idx = p.add_export_with(Export::new(wpc_cls, "DirectSkipCtrl", direct_body));
        let mut child_body = vec![0u8; 4];
        child_body.extend(p.none());
        let mut child = Export::new(wpc_cls, "InheritedSkipCtrl", child_body);
        child.archetype = direct_idx;
        p.add_export_with(child);
        p.build()
    };

    for (label, path) in [
        ("direct", "SkipSkills.DirectSkipCtrl"),
        ("inherited", "SkipSkills.InheritedSkipCtrl"),
    ] {
        let dir = std::env::temp_dir().join(format!("ow-skills-skip-{}-{label}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let files: [(&str, &[u8]); 3] = [
            ("Core.upk", &core_bytes),
            ("WillowGame.upk", &wg_bytes),
            ("SkipSkills.upk", &defs_bytes),
        ];
        let store = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
        let mut vm = Vm::new(
            ObjectSpace::new(),
            store,
            Rc::new(ow_attr::AttributeSystem::new_empty()),
            ParityMode::Off,
        );
        setup(&mut vm).unwrap();
        crate::action_skill::register_get_sm_component(&mut vm).unwrap();
        let wpc_cls = vm.find_class("WillowGame.WillowPlayerController").unwrap();
        let sm_fn = vm
            .declare_function(
                ow_vm::api::FunctionDecl::native(
                    ObjectPath::parse("WillowGame.WillowPlayerController.GetSMComponent").unwrap(),
                    crate::action_skill::GET_SM_COMPONENT,
                )
                .with_owner(wpc_cls),
            )
            .unwrap();
        let h = vm.defs.find(&mut vm.space, &ObjectPath::parse(path).unwrap()).unwrap().unwrap();
        let ctrl = vm.defs.load(&mut vm.space, h).unwrap();
        let p_tree = vm.space.prop(wpc_cls, "PlayerSkillTree").unwrap();
        let p_sm = vm.space.prop(wpc_cls, "SMComponent").unwrap();
        assert!(vm.defs.is_skipped_or_inherited(&vm.space, ctrl, p_tree), "{label}");
        assert!(vm.defs.is_skipped_or_inherited(&vm.space, ctrl, p_sm), "{label}");
        if label == "inherited" {
            assert!(!vm.defs.is_skipped(&vm.space, ctrl, p_tree));
            assert!(!vm.defs.is_skipped(&vm.space, ctrl, p_sm));
        }
        let marks = (
            vm.space.heap.committed_writes(),
            vm.defs.load_transitions(),
            vm.class_code_loads(),
        );
        let err1 = init_player_skill_tree(&mut vm, ctrl).unwrap_err();
        assert!(matches!(err1, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{label}: {err1:?}");
        let err2 = reset_skill_tree(&mut vm, ctrl, false, false).unwrap_err();
        assert!(matches!(err2, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{label}: {err2:?}");
        let err3 = vm.call(sm_fn, Some(ctrl), Vec::new()).unwrap_err();
        assert!(matches!(err3, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{label}: {err3:?}");
        assert_eq!(
            (
                vm.space.heap.committed_writes(),
                vm.defs.load_transitions(),
                vm.class_code_loads(),
            ),
            marks
        );
        assert!(vm.native_shadows().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
