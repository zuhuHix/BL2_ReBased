//! Tests of `PrimitiveComponent.SetScale` in Off (lane IMPL-SETSCALE) on invented classes, defined by hand with the
//! note's class and field names, and a small invented package for an unloaded handle (AGENTS.md rule 9).
//! AI-assisted (Claude Code, Opus 5.5).

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::AttributeSystem;
use ow_core::{Missing, ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_package::testkit::script::ScriptToy;
use ow_package::testkit::{Export, ints};
use ow_vm::api::{FunctionDecl, Vm};
use ow_vm::error::VmError;

use super::*;

static NEXT: AtomicU32 = AtomicU32::new(0);
const PATH: &str = "Engine.PrimitiveComponent.SetScale";

/// `ToyScale.upk`: a holder whose `Held` names `Thing_0`, an export the store keeps unloaded until it is loaded.
fn toy_package() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&["Class", "ObjectProperty"]);
    let object = t.class("Object", 0);
    let thing = t.class("Thing", object);
    let holder = t.class("Holder", object);
    t.prop("Object", holder, "Held", 0, object);
    let held = t.p.next_export() + 1;
    let mut payload = ints(&[0]);
    payload.extend(t.p.object_tag("Held", held));
    payload.extend_from_slice(&t.none);
    t.p.add_export_with(Export::new(holder, "Holder_0", payload));
    let mut payload = ints(&[0]);
    payload.extend_from_slice(&t.none);
    t.p.add_export_with(Export::new(thing, "Thing_0", payload));
    t.build()
}

struct Fx {
    vm: Vm,
    dir: PathBuf,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn fx() -> Fx {
    let mut s = ObjectSpace::new();
    let object = s.classes.define("Core.Object", None, vec![]).unwrap();
    let d = |s: &mut ObjectSpace, n: &str, k: PropKind| PropertyDecl::new(s.names.intern(n), k);
    let flags = |s: &mut ObjectSpace| {
        vec![d(s, "bStatic", PropKind::Bool), d(s, "bTickIsDisabled", PropKind::Bool), d(s, "bDeleteMe", PropKind::Bool)]
    };
    let decls = flags(&mut s);
    let actor = s.classes.define("Engine.Actor", Some(object), decls).unwrap();
    // An owner class that declares bDeleteMe as an int.
    let decls = vec![d(&mut s, "bStatic", PropKind::Bool), d(&mut s, "bTickIsDisabled", PropKind::Bool), d(&mut s, "bDeleteMe", PropKind::Int)];
    s.classes.define("Toy.IntDeleteActor", Some(object), decls).unwrap();
    s.classes.define("Toy.BareActor", Some(object), vec![]).unwrap();
    let component = |s: &mut ObjectSpace, scale: PropKind| {
        vec![
            d(s, "Owner", PropKind::Object { class: actor }),
            d(s, "bAttached", PropKind::Bool),
            d(s, "bNeedsUpdateTransform", PropKind::Bool),
            d(s, "Scale", scale),
        ]
    };
    let decls = component(&mut s, PropKind::Float);
    let primitive = s.classes.define("Engine.PrimitiveComponent", Some(object), decls).unwrap();
    let decls = component(&mut s, PropKind::Int);
    s.classes.define("Toy.IntScaleComponent", Some(object), decls).unwrap();
    s.classes.define("Toy.BareComponent", Some(object), vec![]).unwrap();
    let params = vec![d(&mut s, "NewScale", PropKind::Float).with_flags(PropertyDecl::PARAM)];
    let dir = std::env::temp_dir().join(format!("ow-world-scale-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    let package = toy_package();
    let defs = DefStore::from_synthetic(&dir, &[("ToyScale.upk", package.as_slice())], IdentityPolicy::FirstInScanOrder, ParityMode::Off)
        .unwrap();
    let mut vm = Vm::new(s, defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let f = FunctionDecl::native(ObjectPath::parse(PATH).unwrap(), SET_SCALE).with_owner(primitive).with_params(params);
    vm.declare_function(f).unwrap();
    register(&mut vm).unwrap();
    Fx { vm, dir }
}

/// #518's counters and the name table's size: heap committed writes, generator draws, definition-store load
/// transitions and interned names.
fn marks(vm: &Vm) -> (u64, u64, u64, usize) {
    (vm.space.heap.committed_writes(), vm.rng.draws(), (vm.defs.load_transitions() + vm.class_code_loads()), vm.space.names.len())
}

impl Fx {
    fn obj(&mut self, path: &str, name: &str) -> ObjRef {
        let c = self.vm.space.classes.by_path(path).unwrap();
        self.vm.space.alloc(c, name, None, Origin::Runtime).unwrap()
    }

    fn set(&mut self, o: ObjRef, field: &str, v: Value) {
        let class = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(class, field).unwrap();
        *self.vm.space.slot_mut(o, PropAddr::scalar(p)).unwrap() = v;
    }

    fn get(&self, o: ObjRef, field: &str) -> Value {
        let class = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(class, field).unwrap();
        self.vm.space.read(o, PropAddr::scalar(p)).unwrap().clone()
    }

    /// A primitive component with `Scale` 1, the given owner and `bAttached`.
    fn component(&mut self, owner: Option<ObjRef>, attached: bool) -> ObjRef {
        let c = self.obj("Engine.PrimitiveComponent", "Prim");
        self.set(c, "Scale", Value::Float(1.0));
        self.set(c, "Owner", Value::Object(owner));
        self.set(c, "bAttached", Value::Bool(attached));
        c
    }

    /// An actor with the given `bStatic`, `bTickIsDisabled` and `bDeleteMe`.
    fn actor(&mut self, stat: bool, tick: bool, delete: bool) -> ObjRef {
        let a = self.obj("Engine.Actor", "Act");
        self.set(a, "bStatic", Value::Bool(stat));
        self.set(a, "bTickIsDisabled", Value::Bool(tick));
        self.set(a, "bDeleteMe", Value::Bool(delete));
        a
    }

    /// The toy package's unloaded `Thing_0` handle.
    fn unloaded(&mut self) -> ObjRef {
        let path = ObjectPath::parse("ToyScale.Holder_0").unwrap();
        let holder = self.vm.defs.find(&mut self.vm.space, &path).unwrap().unwrap();
        let Value::Object(Some(o)) = self.get(holder, "Held") else { panic!("a held object") };
        assert!(self.vm.defs.is_unloaded(&self.vm.space, o));
        o
    }

    fn call_raw(&mut self, c: Option<ObjRef>, args: Vec<Value>) -> Result<Value, VmError> {
        let f = self.vm.find_function(PATH).unwrap();
        self.vm.call(f, c, args).map(|r| r.ret)
    }

    /// The native on `c`. A refusal or a no-change call moves none of the marks.
    fn call(&mut self, c: ObjRef, args: Vec<Value>) -> Result<Value, VmError> {
        let before = marks(&self.vm);
        let r = self.call_raw(Some(c), args);
        assert_eq!(marks(&self.vm), before, "no write, draw, load or name: {r:?}");
        r
    }

    /// The native on `c` when it writes: exactly the two writes, and nothing else moves.
    fn call_writing(&mut self, c: ObjRef, scale: f32) {
        let (w, d, l, n) = marks(&self.vm);
        assert_eq!(self.call_raw(Some(c), vec![Value::Float(scale)]).unwrap(), Value::None);
        assert_eq!(marks(&self.vm), (w + 2, d, l, n), "two writes, nothing drawn, loaded or named");
    }
}

fn not_yet(r: Result<Value, VmError>, expected_missing: Missing, words: &str) {
    match r {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, expected_missing, "{n}");
            assert!(n.what.contains(words), "{n}");
            assert_eq!(n.record, RECORD_GAPS, "{n}");
            assert!(!n.what.starts_with("stopped after partial writes: "), "{n}");
        }
        other => panic!("expected NotYet {expected_missing:?}, got {other:?}"),
    }
}

fn script_error(r: Result<Value, VmError>, words: &str) {
    match r {
        Err(VmError::Script { message, .. }) => assert!(message.contains(words), "{message}"),
        other => panic!("expected Script, got {other:?}"),
    }
}

/// The same scale does nothing, whatever the transform update would have needed.
#[test]
fn the_same_scale_does_nothing() {
    let mut x = fx();
    let attached = x.component(None, true);
    assert_eq!(x.call(attached, vec![Value::Float(1.0)]).unwrap(), Value::None);
    let fixed = x.actor(true, false, false);
    let owned = x.component(Some(fixed), false);
    x.call(owned, vec![Value::Float(1.0)]).unwrap();
    for c in [attached, owned] {
        assert_eq!(x.get(c, "bNeedsUpdateTransform"), Value::Bool(false), "the flag stays clear");
    }
}

/// A change with no update to ask for writes `Scale`, then sets `bNeedsUpdateTransform`.
#[test]
fn a_change_writes_the_scale_and_the_flag() {
    let mut x = fx();
    let loose = x.component(None, false);
    x.call_writing(loose, 2.5);
    assert_eq!(x.get(loose, "Scale"), Value::Float(2.5));
    assert_eq!(x.get(loose, "bNeedsUpdateTransform"), Value::Bool(true));
    // Owners that ask nothing: a ticking dynamic actor, and fixed actors being deleted.
    for (stat, tick, delete) in [(false, false, false), (true, false, true), (false, true, true)] {
        let a = x.actor(stat, tick, delete);
        let c = x.component(Some(a), true);
        x.call_writing(c, 0.5);
        assert_eq!(x.get(c, "Scale"), Value::Float(0.5), "owner {stat} {tick} {delete}");
        assert_eq!(x.get(c, "bNeedsUpdateTransform"), Value::Bool(true));
    }
    // A NaN is a change (an ordinary float inequality), even against a NaN.
    let nan = x.component(None, false);
    x.set(nan, "Scale", Value::Float(f32::NAN));
    x.call_writing(nan, f32::NAN);
}

/// The unported transform updates and an unloaded owner refuse before either write.
#[test]
fn an_unported_update_or_unloaded_owner_refuses_before_any_write() {
    let mut x = fx();
    let attached = x.component(None, true);
    not_yet(x.call(attached, vec![Value::Float(2.0)]), Missing::NotPorted, OWN_UPDATE);
    let mut refused = vec![attached];
    for (stat, tick) in [(true, false), (false, true), (true, true)] {
        let a = x.actor(stat, tick, false);
        let c = x.component(Some(a), false);
        not_yet(x.call(c, vec![Value::Float(2.0)]), Missing::NotPorted, OWNER_UPDATE);
        refused.push(c);
    }
    let lazy = x.unloaded();
    let c = x.component(Some(lazy), false);
    not_yet(x.call(c, vec![Value::Float(2.0)]), Missing::LayerAbsent(RESIDENCY_LAYER), UNLOADED_OWNER);
    assert!(x.vm.defs.is_unloaded(&x.vm.space, lazy), "the owner is not loaded");
    // The same scale with an unloaded owner reads no flag of it, and does nothing.
    x.call(c, vec![Value::Float(1.0)]).unwrap();
    refused.push(c);
    for c in refused {
        assert_eq!(x.get(c, "Scale"), Value::Float(1.0), "unchanged");
        assert_eq!(x.get(c, "bNeedsUpdateTransform"), Value::Bool(false), "unchanged");
    }
}

/// Exact Owner object-flag skip predicate (§5.1) and empty-Components skip (§5.3):
/// a static owner that is a CDO (`Origin::Default`), pending-kill (`destroyed`), or a plain actor with no non-None
/// `Components` skips `ForceUpdateComponents(false)` and commits `Scale` + `bNeedsUpdateTransform = true`.
#[test]
fn static_owner_cdo_pending_kill_and_empty_components_skip_force_update() {
    let mut x = fx();
    let actor_cls = x.vm.space.classes.by_path("Engine.Actor").unwrap();
    // 1. CDO owner (RF_ClassDefaultObject): skips ForceUpdateComponents.
    let cdo = x.vm.space.alloc(actor_cls, "Default__Actor", None, Origin::Default { class: actor_cls }).unwrap();
    x.set(cdo, "bStatic", Value::Bool(true));
    let c_cdo = x.component(Some(cdo), true);
    x.call_writing(c_cdo, 3.0);
    assert_eq!(x.get(c_cdo, "Scale"), Value::Float(3.0));
    assert_eq!(x.get(c_cdo, "bNeedsUpdateTransform"), Value::Bool(true));

    // 2. Pending-kill owner (RF_PendingKill / destroyed): skips ForceUpdateComponents.
    let dead = x.actor(true, false, false);
    x.vm.space.heap.destroy(dead).unwrap();
    let c_dead = x.component(Some(dead), true);
    x.call_writing(c_dead, 4.0);
    assert_eq!(x.get(c_dead, "Scale"), Value::Float(4.0));
    assert_eq!(x.get(c_dead, "bNeedsUpdateTransform"), Value::Bool(true));

    // 3. Plain actor subclass declaring Components: empty / all-None skips; non-None entry still refuses NotPorted.
    let comp_cls = x.vm.space.classes.by_path("Engine.PrimitiveComponent").unwrap();
    let comps_prop = PropertyDecl::new(
        x.vm.space.names.intern("Components"),
        PropKind::Array(Box::new(PropKind::Object { class: comp_cls })),
    );
    let with_comps = x
        .vm
        .space
        .classes
        .define("Toy.ActorWithComponents", Some(actor_cls), vec![comps_prop])
        .unwrap();
    let empty_owner = x.vm.space.alloc(with_comps, "EmptyOwner", None, Origin::Runtime).unwrap();
    x.set(empty_owner, "bStatic", Value::Bool(true));
    x.set(empty_owner, "Components", Value::array(vec![Value::Object(None)]));
    let c_empty = x.component(Some(empty_owner), false);
    x.call_writing(c_empty, 5.0);
    assert_eq!(x.get(c_empty, "Scale"), Value::Float(5.0));

    let populated_owner = x.vm.space.alloc(with_comps, "PopOwner", None, Origin::Runtime).unwrap();
    x.set(populated_owner, "bStatic", Value::Bool(true));
    let c_pop = x.component(Some(populated_owner), false);
    x.set(populated_owner, "Components", Value::array(vec![Value::Object(Some(c_pop))]));
    not_yet(x.call(c_pop, vec![Value::Float(6.0)]), Missing::NotPorted, OWNER_UPDATE);
}

/// The receiver, its residency, the argument and the declarations.
#[test]
fn the_receiver_and_the_shapes() {
    let mut x = fx();
    let before = marks(&x.vm);
    script_error(x.call_raw(None, vec![Value::Float(2.0)]), "no component");
    assert_eq!(marks(&x.vm), before);
    let lazy = x.unloaded();
    not_yet(
        x.call(lazy, vec![Value::Float(2.0)]),
        Missing::LayerAbsent(RESIDENCY_LAYER),
        "the component is an unloaded handle",
    );
    let c = x.component(None, false);
    script_error(x.call(c, vec![Value::Int(2)]), "NewScale holds");
    let bare = x.obj("Toy.BareComponent", "Bare");
    script_error(x.call(bare, vec![Value::Float(2.0)]), "declares no Scale");
    let int = x.obj("Toy.IntScaleComponent", "Int");
    script_error(x.call(int, vec![Value::Float(2.0)]), "Scale is not declared as the native reads it");
    // Static-array Scale (`array_dim != 1`) is refused write-free as Script.
    let object = x.vm.space.classes.by_path("Core.Object").unwrap();
    let mut static_scale = PropertyDecl::new(x.vm.space.names.intern("Scale"), PropKind::Float);
    static_scale.array_dim = 2;
    let static_cls = x
        .vm
        .space
        .classes
        .define("Toy.StaticScaleComponent", Some(object), vec![static_scale])
        .unwrap();
    let sc = x.vm.space.alloc(static_cls, "StaticScale", None, Origin::Runtime).unwrap();
    script_error(x.call(sc, vec![Value::Float(2.0)]), "Scale is not declared as the native reads it");
    // The owner's declarations are checked even when the scale does not change.
    for (class, words) in [("Toy.BareActor", "declares no bStatic"), ("Toy.IntDeleteActor", "bDeleteMe is not declared")] {
        let a = x.obj(class, "Odd");
        let c = x.component(Some(a), false);
        script_error(x.call(c, vec![Value::Float(1.0)]), words);
        script_error(x.call(c, vec![Value::Float(2.0)]), words);
        assert_eq!(x.get(c, "Scale"), Value::Float(1.0), "unchanged");
    }
}

/// Pre-Sol hardening (PR #983): direct and inherited skipped-decode tags (`DefStore::is_skipped_or_inherited`) on
/// `Scale` refuse write-free with typed `NotRead` in `primitive_scale::plan` (while a clean child override succeeds).
#[test]
fn pre_sol_hardening_skipped_scale_tag_refuses_not_read() {
    use std::sync::atomic::{AtomicU32, Ordering};
    use ow_package::testkit::Export;
    use ow_package::testkit::reflect::Declarations;

    static SKIP_N: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "ow_prim_scale_skip_{}_{}",
        std::process::id(),
        SKIP_N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let core_pkg = {
        let mut d = Declarations::new(&[]);
        let obj = d.cls("Object", 0);
        d.default_object(obj, "Object");
        d.build()
    };
    let eng_pkg = {
        let mut d = Declarations::new(&["Bool", "Float", "Object"]);
        let core_imp = d.p.add_import("Core", "Package", 0, "Core");
        let obj_imp = d.p.add_import("Core", "Class", core_imp, "Object");
        let prim = d.cls("PrimitiveComponent", obj_imp);
        d.prop("Float", prim, "Scale", 0);
        d.prop("Bool", prim, "bNeedsUpdateTransform", 0);
        d.prop("Bool", prim, "bAttached", 0);
        d.prop("Object", prim, "Owner", obj_imp);
        d.default_object(prim, "PrimitiveComponent");
        let none = d.none;

        let mut arch_body = 0i32.to_le_bytes().to_vec();
        // Type mismatch (`IntProperty` for declared `FloatProperty`) causes DefStore to skip Scale.
        arch_body.extend(d.p.tag("Scale", "IntProperty", &1i32.to_le_bytes()));
        arch_body.extend_from_slice(&none);
        let arch_idx = d.p.add_export(prim, "ArchSkippedPrim", arch_body);

        let mut inh_body = 0i32.to_le_bytes().to_vec();
        inh_body.extend_from_slice(&none);
        let mut inh = Export::new(prim, "ChildInheritedPrim", inh_body);
        inh.archetype = arch_idx;
        d.p.add_export_with(inh);

        let mut clean_body = 0i32.to_le_bytes().to_vec();
        clean_body.extend(d.p.float_tag("Scale", 1.0));
        clean_body.extend_from_slice(&none);
        let mut clean = Export::new(prim, "ChildCleanPrim", clean_body);
        clean.archetype = arch_idx;
        d.p.add_export_with(clean);

        d.build()
    };
    std::fs::write(dir.join("Core.upk"), core_pkg).unwrap();
    std::fs::write(dir.join("Engine.upk"), eng_pkg).unwrap();

    let defs = DefStore::open(dir.clone(), IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let direct = vm.defs.find(&mut vm.space, &ObjectPath::parse("Engine.ArchSkippedPrim").unwrap()).unwrap().unwrap();
    let inherited = vm.defs.find(&mut vm.space, &ObjectPath::parse("Engine.ChildInheritedPrim").unwrap()).unwrap().unwrap();
    let clean = vm.defs.find(&mut vm.space, &ObjectPath::parse("Engine.ChildCleanPrim").unwrap()).unwrap().unwrap();

    for (label, obj) in [("direct skipped", direct), ("inherited skipped", inherited)] {
        match plan(&vm, obj, 2.0) {
            Err(VmError::NotYet(n)) => {
                assert_eq!(n.missing, Missing::NotRead, "{label}: {n:?}");
                assert!(n.what.contains("Scale"), "{label}: {n:?}");
            }
            other => panic!("{label}: expected NotRead, got {other:?}"),
        }
    }
    assert!(plan(&vm, clean, 1.0).unwrap().is_none(), "clean child override equal scale is a no-op");

    let _ = std::fs::remove_dir_all(&dir);
}
