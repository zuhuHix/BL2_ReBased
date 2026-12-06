//! `WorldInfo.AllNavigationPoints` on an invented `Engine.upk` (AGENTS.md rule 9), covering all 7 closed `NotRead`
//! stops from `NATIVE_NAV_POINTS_AND_WEAPON_MATERIAL_GAPS.md` section 1 (decision `2026-12-05-71`; **UNVERIFIED** in
//! the running game). The package has an actor base with `bDeleteMe` and `bPendingDelete`, a `WorldInfo` with
//! `NavigationPointList`, a `NavigationPoint` with `nextNavigationPoint`, two subclasses (`PlayerStart`,
//! `Teleporter`), a plain actor (`Prop`), an export stand-in (`ColdNavPoint` referenced by `ColdHolder`), the native
//! iterator, and one script function on `WorldInfo`:
//!
//! - `Walk()`: `foreach AllNavigationPoints(WalkClass, Cursor) { Seen(Cursor); }`, the shape of `ChoosePlayerStart`'s
//!   loop (a call per yield), with `Seen` a test native that logs its argument.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::AttributeSystem;
use ow_core::notyet::Missing;
use ow_core::{ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_package::testkit::script::{Asm, CPF_OUT, FunctionSpec, Param, ScriptToy};
use ow_vm::api::{NativeCall, StubPolicy, Vm};
use ow_vm::error::VmError;

use crate::actors::Actors;

const NATIVE_ITERATOR: u32 = 0x400 | 0x20000 | 0x4;
const NATIVE: u32 = 0x400 | 0x20000 | 0x1;
const SCRIPT: u32 = 0x1 | 0x2 | 0x20000;
static NEXT: AtomicU32 = AtomicU32::new(0);

fn le(words: &[i32]) -> Vec<u8> {
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

fn package() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&[
        "Class",
        "Function",
        "ScriptStruct",
        "BoolProperty",
        "ObjectProperty",
        "ClassProperty",
    ]);
    let object = t.class("Object", 0);
    let actor = t.class("Actor", object);
    t.prop("Bool", actor, "bDeleteMe", 0, 0);
    t.prop("Bool", actor, "bPendingDelete", 0, 0);
    let nav = t.class("NavigationPoint", actor);
    t.prop("Object", nav, "nextNavigationPoint", 0, nav);
    let ps = t.class("PlayerStart", nav);
    t.class("Teleporter", nav);
    t.class("Prop", actor);
    let wi = t.class("WorldInfo", actor);
    t.prop("Object", wi, "NavigationPointList", 0, nav);
    let cursor = t.prop("Object", wi, "Cursor", 0, nav);
    let class_import = t.import("Class");
    let walk_class = t.prop_tail("Class", wi, "WalkClass", 0, &le(&[class_import, nav]));
    let iterator_ids = t.function(
        wi,
        "AllNavigationPoints",
        &[
            Param::new("Class", "BaseClass"),
            Param { flags: CPF_OUT, type_ref: nav, ..Param::new("Object", "N") },
        ],
        None,
        &[],
        &FunctionSpec::new(NATIVE_ITERATOR, "AllNavigationPoints"),
        |_| None,
    );
    let iterator = iterator_ids.function;
    // `ScriptToy::function` writes one type word; a class parameter carries two (the class import, then the meta
    // class), so the parameter's payload is rewritten in `prop_tail`'s layout.
    let mut payload = le(&[0]);
    payload.extend_from_slice(&t.none);
    payload.extend_from_slice(&le(&[0, 1]));
    payload.extend_from_slice(&0x80u64.to_le_bytes());
    payload.extend_from_slice(&t.none);
    payload.extend_from_slice(&le(&[0, class_import, nav]));
    t.p.set_payload(iterator_ids.get("BaseClass"), payload);
    let seen = t
        .function(
            wi,
            "Seen",
            &[Param { type_ref: nav, ..Param::new("Object", "P") }],
            None,
            &[],
            &FunctionSpec::new(NATIVE, "Seen"),
            |_| None,
        )
        .function;
    t.function(wi, "Walk", &[], None, &[], &FunctionSpec::new(SCRIPT, "Walk"), |_| {
        let mut a = Asm::new();
        a.stmt().raw(&[0x2F]).final_function(iterator, |a| {
            a.instance(walk_class).instance(cursor);
        });
        let end = a.bytes.len();
        a.w(0);
        a.stmt().final_function(seen, |a| {
            a.instance(cursor);
        });
        a.stmt().raw(&[0x31]);
        a.patch(end);
        a.stmt().raw(&[0x30]);
        a.stmt().raw(&[0x04, 0x0B]);
        a.end();
        Some(a)
    });
    // A cold PlayerStart export reachable via ColdHolder so residency tests can hold a real unloaded DefStore handle.
    let holder_cls = t.class("ColdNavHolder", object);
    t.prop("Object", holder_cls, "Point", 0, ps);
    let mut empty = 0i32.to_le_bytes().to_vec();
    empty.extend_from_slice(&t.none);
    let cold_ps = t.p.add_export(ps, "ColdPlayerStart", empty);
    let mut holder_body = 0i32.to_le_bytes().to_vec();
    holder_body.extend(t.p.object_tag("Point", cold_ps));
    holder_body.extend_from_slice(&t.none);
    t.p.add_export(holder_cls, "ColdNavHolderObj", holder_body);
    t.p.build()
}

struct Fx {
    vm: Vm,
    wi: ObjRef,
    seen: Rc<RefCell<Vec<ObjRef>>>,
    dir: PathBuf,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn fixture_with_actors(mode: ParityMode, with_actors: bool) -> Fx {
    let dir = std::env::temp_dir().join(format!(
        "ow-world-navpoints-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let bytes = package();
    let defs =
        DefStore::from_synthetic(&dir, &[("Engine.upk", &bytes)], IdentityPolicy::FirstInScanOrder, mode).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), mode)
        .with_stub_policy(StubPolicy::refuse_all());
    let seen = Rc::new(RefCell::new(Vec::new()));
    let sink = seen.clone();
    vm.register_native(
        "WorldInfo.Seen(object)",
        Rc::new(move |c: &mut NativeCall<'_>| {
            match c.arg(0)? {
                Value::Object(Some(o)) => sink.borrow_mut().push(*o),
                other => panic!("Seen got {other:?}"),
            }
            Ok(Value::None)
        }),
    )
    .unwrap();
    let actor = vm.find_class("Engine.Actor").unwrap();
    let wi_class = vm.find_class("Engine.WorldInfo").unwrap();
    let wi = vm.space.alloc(wi_class, "ToyWorldInfo", None, Origin::Runtime).unwrap();
    if with_actors {
        let actors = vm.add_service(Actors::new(actor)).unwrap();
        actors.borrow_mut().place_world_info(wi).unwrap();
    }
    if mode == ParityMode::Off {
        super::register(&mut vm).unwrap();
    }
    Fx { vm, wi, seen, dir }
}

fn fixture_in(mode: ParityMode) -> Fx {
    fixture_with_actors(mode, true)
}

fn fixture() -> Fx {
    fixture_in(ParityMode::Off)
}

impl Fx {
    /// A placed actor of `class`.
    fn point(&mut self, class: &str, name: &str) -> ObjRef {
        let o = self.unplaced(class, name);
        self.vm.service::<Actors>().unwrap().borrow_mut().place(o).unwrap();
        o
    }

    fn unplaced(&mut self, class: &str, name: &str) -> ObjRef {
        let c = self.vm.find_class(&format!("Engine.{class}")).unwrap();
        self.vm.space.alloc(c, name, None, Origin::Runtime).unwrap()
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

    /// `NavigationPointList` = the first of `chain`, each linked to the next.
    fn link(&mut self, chain: &[ObjRef]) {
        let wi = self.wi;
        self.set(wi, "NavigationPointList", Value::Object(chain.first().copied()));
        for pair in chain.windows(2) {
            self.set(pair[0], "nextNavigationPoint", Value::Object(Some(pair[1])));
        }
        if let Some(&last) = chain.last()
            && !self.vm.defs.is_unloaded(&self.vm.space, last)
            && !self.vm.space.heap.get(last).unwrap().slots.is_empty()
        {
            self.set(last, "nextNavigationPoint", Value::Object(None));
        }
    }

    /// `Walk()` over `class` (`None`: a None `WalkClass`); the points the body saw.
    fn walk(&mut self, class: Option<&str>) -> Result<Vec<ObjRef>, VmError> {
        let c = class.map(|c| self.vm.find_class(&format!("Engine.{c}")).unwrap());
        let wi = self.wi;
        self.set(wi, "WalkClass", Value::Class(c));
        self.seen.borrow_mut().clear();
        let f = self.vm.find_function("Engine.WorldInfo.Walk")?;
        self.vm.call(f, Some(wi), vec![])?;
        Ok(self.seen.borrow().clone())
    }
}

fn expect_script(r: Result<Vec<ObjRef>, VmError>, needle: &str) {
    match r {
        Err(VmError::Script { message, .. }) => {
            assert!(message.contains(needle), "expected script error containing {needle:?}, got {message:?}");
        }
        other => panic!("expected VmError::Script containing {needle:?}, got {other:?}"),
    }
}

fn expect_not_ported(r: Result<Vec<ObjRef>, VmError>, needle: &str) {
    match r {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotPorted, "{n:?}");
            assert!(n.what.contains(needle), "expected NotPorted containing {needle:?}, got {:?}", n.what);
            assert_eq!(n.record, super::GAPS_RECORD);
        }
        other => panic!("expected NotYet(NotPorted) containing {needle:?}, got {other:?}"),
    }
}

/// The declaration's own key is the one bound, with zero native shadows.
#[test]
fn the_toy_declaration_carries_the_installed_key() {
    let mut x = fixture();
    let f = x.vm.find_function("Engine.WorldInfo.AllNavigationPoints").unwrap();
    assert_eq!(x.vm.function(f).unwrap().native_key.as_deref(), Some(super::KEY));
    assert_eq!(x.vm.native_shadows().len(), 0);
}

/// List order, not placement order, and the subclass filter: the base class yields every point, `PlayerStart` only
/// the player starts, `Teleporter` only the teleporter, and an unrelated class yields nothing.
#[test]
fn the_walk_follows_the_list_and_keeps_the_class_and_its_subclasses() {
    let mut x = fixture();
    let a = x.point("PlayerStart", "StartA");
    let t = x.point("Teleporter", "Tele");
    let n = x.point("NavigationPoint", "Plain");
    let b = x.point("PlayerStart", "StartB");
    x.point("Prop", "NotAPoint");
    x.link(&[b, n, t, a]);
    assert_eq!(x.walk(Some("NavigationPoint")).unwrap(), vec![b, n, t, a]);
    assert_eq!(x.walk(Some("PlayerStart")).unwrap(), vec![b, a]);
    assert_eq!(x.walk(Some("Teleporter")).unwrap(), vec![t]);
}

/// `BaseClass == None` takes the unfiltered fast path and yields every `NavigationPointList` entry in order
/// (`NONE_BASE` retired; NATIVE_NAV_POINTS_AND_WEAPON_MATERIAL_GAPS.md section 1.2).
#[test]
fn a_none_base_class_yields_every_navigation_point_in_order() {
    let mut x = fixture();
    let a = x.point("PlayerStart", "StartA");
    let t = x.point("Teleporter", "Tele");
    let n = x.point("NavigationPoint", "Plain");
    // Empty list with BaseClass == None yields nothing and clears the cursor.
    let wi = x.wi;
    x.set(wi, "Cursor", Value::Object(Some(t)));
    assert_eq!(x.walk(None).unwrap(), Vec::<ObjRef>::new());
    assert_eq!(x.get(wi, "Cursor"), Value::Object(None));
    // Populated list yields every entry in list order regardless of subclass.
    x.link(&[t, n, a]);
    assert_eq!(x.walk(None).unwrap(), vec![t, n, a]);
}

/// No list and no placed point: nothing is yielded, and a second walk leaves the heap unchanged.
#[test]
fn an_empty_list_in_a_level_without_points_yields_nothing() {
    let mut x = fixture();
    x.point("Prop", "NotAPoint");
    assert_eq!(x.walk(Some("PlayerStart")).unwrap(), Vec::<ObjRef>::new());
    let before = format!("{:?}", x.vm.space.heap);
    assert_eq!(x.walk(Some("PlayerStart")).unwrap(), Vec::<ObjRef>::new());
    assert_eq!(format!("{:?}", x.vm.space.heap), before, "nothing written");
    let sentinel = x.unplaced("Teleporter", "Sentinel");
    let wi = x.wi;
    x.set(wi, "Cursor", Value::Object(Some(sentinel)));
    assert_eq!(x.walk(Some("PlayerStart")).unwrap(), Vec::<ObjRef>::new());
    assert_eq!(x.get(wi, "Cursor"), Value::Object(None), "an empty walk clears the cursor");
}

/// `AllNavigationPoints` does not consult `Actors`: placed points outside `NavigationPointList` are ignored
/// (`UNREACHED` removed), unplaced points linked in `NavigationPointList` are yielded (`UNPLACED` removed), and the
/// iterator succeeds even when no `Actors` service is registered.
#[test]
fn actors_membership_is_not_consulted_for_placed_or_unplaced_points() {
    let mut x = fixture();
    let placed_unlinked = x.point("PlayerStart", "PlacedUnlinked");
    let placed_linked = x.point("PlayerStart", "PlacedLinked");
    let unplaced_linked = x.unplaced("Teleporter", "UnplacedLinked");
    // Empty list with a placed point: yields nothing (no UNREACHED refusal).
    assert_eq!(x.walk(Some("PlayerStart")).unwrap(), Vec::<ObjRef>::new());
    // Partial list missing `placed_unlinked` and including `unplaced_linked`: yields exactly the linked entries.
    x.link(&[placed_linked, unplaced_linked]);
    assert_eq!(x.walk(Some("PlayerStart")).unwrap(), vec![placed_linked]);
    assert_eq!(x.walk(None).unwrap(), vec![placed_linked, unplaced_linked]);
    let _ = placed_unlinked;

    // Works with no `Actors` service registered at all.
    let mut no_actors = fixture_with_actors(ParityMode::Off, false);
    let p1 = no_actors.unplaced("PlayerStart", "P1");
    let p2 = no_actors.unplaced("Teleporter", "P2");
    no_actors.link(&[p1, p2]);
    assert_eq!(no_actors.walk(None).unwrap(), vec![p1, p2]);
    assert_eq!(no_actors.walk(Some("PlayerStart")).unwrap(), vec![p1]);
}

/// `bDeleteMe`, `bPendingDelete`, and heap `destroyed` entries still linked in `NavigationPointList` are never
/// refused (`DELETED` removed; NATIVE_NAV_POINTS_AND_WEAPON_MATERIAL_GAPS.md section 1.2): `navigation_points` keeps
/// all four, and `Walk()` yields `bDeleteMe` and `bPendingDelete` entries (the VM's `IteratorNext` filters objects
/// whose heap `destroyed` bit is set).
#[test]
fn deleted_pending_delete_and_destroyed_entries_are_not_refused() {
    let mut x = fixture();
    let a = x.point("PlayerStart", "Live");
    let b = x.point("PlayerStart", "DeleteMe");
    let c = x.point("PlayerStart", "PendingDelete");
    let d = x.point("PlayerStart", "HeapDestroyed");
    x.link(&[a, b, c, d]);
    x.set(b, "bDeleteMe", Value::Bool(true));
    x.set(c, "bPendingDelete", Value::Bool(true));
    x.vm.space.heap.destroy(d).unwrap();
    let wi = x.wi;
    let walked: Vec<ObjRef> = super::navigation_points(&x.vm.space, wi, &[])
        .unwrap()
        .into_iter()
        .map(|(o, _)| o)
        .collect();
    assert_eq!(walked, vec![a, b, c, d]);
    assert_eq!(x.walk(Some("PlayerStart")).unwrap(), vec![a, b, c]);
    assert_eq!(x.walk(None).unwrap(), vec![a, b, c]);
}

/// Cyclic lists, dangling handles, and non-`NavigationPoint` entries fail with `VmError::Script` before the body runs
/// or the cursor is modified (`LOOP`, dangling `UNPLACED`, `NOT_A_POINT` retired).
#[test]
fn cyclic_dangling_and_non_navigation_point_entries_are_script_errors() {
    let mut x = fixture();
    let a = x.point("PlayerStart", "StartA");
    let b = x.point("Teleporter", "Tele");
    let sentinel = x.unplaced("Teleporter", "Sentinel");
    let wi = x.wi;

    // 1. Two-node cycle.
    x.link(&[a, b]);
    x.set(b, "nextNavigationPoint", Value::Object(Some(a)));
    x.set(wi, "Cursor", Value::Object(Some(sentinel)));
    expect_script(x.walk(Some("PlayerStart")), "cyclic");
    assert!(x.seen.borrow().is_empty(), "the body never ran");
    assert_eq!(x.get(wi, "Cursor"), Value::Object(Some(sentinel)), "the cursor keeps the sentinel");

    // 2. Self-loop.
    x.link(&[a]);
    x.set(a, "nextNavigationPoint", Value::Object(Some(a)));
    expect_script(x.walk(None), "cyclic");
    assert!(x.seen.borrow().is_empty());

    // 3. Dangling (freed) handle planted in `nextNavigationPoint` (free first since `Heap::free` clears live refs).
    let freed = x.unplaced("PlayerStart", "Freed");
    x.vm.space.heap.free(freed).unwrap();
    x.link(&[a]);
    let a_cls = x.vm.space.heap.get(a).unwrap().class;
    let p_next = x.vm.space.prop(a_cls, "nextNavigationPoint").unwrap();
    *x.vm.space.slot_mut(a, PropAddr::scalar(p_next)).unwrap() = Value::Object(Some(freed));
    x.set(wi, "Cursor", Value::Object(Some(sentinel)));
    expect_script(x.walk(Some("PlayerStart")), "dangling");
    assert!(x.seen.borrow().is_empty());
    assert_eq!(x.get(wi, "Cursor"), Value::Object(Some(sentinel)));

    // 4. Non-NavigationPoint planted past the class check in `nextNavigationPoint`.
    let prop = x.point("Prop", "NotAPoint");
    x.link(&[a]);
    let class = x.vm.space.heap.get(a).unwrap().class;
    let p = x.vm.space.prop(class, "nextNavigationPoint").unwrap();
    *x.vm.space.slot_mut(a, PropAddr::scalar(p)).unwrap() = Value::Object(Some(prop));
    x.set(wi, "Cursor", Value::Object(Some(sentinel)));
    expect_script(x.walk(Some("PlayerStart")), "non-NavigationPoint");
    assert!(x.seen.borrow().is_empty());
    assert_eq!(x.get(wi, "Cursor"), Value::Object(Some(sentinel)));
}

/// Non-scalar (`array_dim != 1`) or non-object `NavigationPointList` / `nextNavigationPoint` declarations are rejected
/// as `VmError::Script`.
#[test]
fn non_scalar_or_non_object_list_fields_are_script_errors() {
    let mut space = ObjectSpace::new();
    let obj = space.classes.define("Core.Object", None, vec![]).unwrap();
    let obj_k = PropKind::Object { class: obj };
    let nav = space
        .classes
        .define(
            "Engine.NavigationPoint",
            Some(obj),
            vec![PropertyDecl::new(space.names.intern("nextNavigationPoint"), obj_k.clone()).with_array_dim(2)],
        )
        .unwrap();
    let wi_cls = space
        .classes
        .define(
            "Engine.WorldInfo",
            Some(obj),
            vec![PropertyDecl::new(space.names.intern("NavigationPointList"), obj_k)],
        )
        .unwrap();
    let wi = space.alloc(wi_cls, "WI", None, Origin::Runtime).unwrap();
    let p = space.alloc(nav, "NavArr", None, Origin::Runtime).unwrap();
    let list_p = space.prop(wi_cls, "NavigationPointList").unwrap();
    space.write(wi, PropAddr::scalar(list_p), Value::Object(Some(p))).unwrap();
    let err = super::navigation_points(&space, wi, &[]).unwrap_err();
    assert!(
        matches!(err, VmError::Script { ref message, .. } if message.contains("scalar object property")),
        "{err:?}"
    );
}

/// Unloaded `DefStore` handles and short/slotless stand-ins in `NavigationPointList` (or `WorldInfo` itself) refuse
/// with `NotYet { NotPorted }`, loading and writing nothing, before the body runs or the cursor changes.
#[test]
fn unloaded_and_slotless_nodes_refuse_as_not_ported_write_free() {
    let mut x = fixture();
    let a = x.point("PlayerStart", "StartA");
    let sentinel = x.unplaced("Teleporter", "Sentinel");
    let wi = x.wi;

    // 1. Real unloaded DefStore handle from Engine.upk (`ColdPlayerStart`).
    let holder_path = ObjectPath::parse("Engine.ColdNavHolderObj").unwrap();
    let holder = x.vm.defs.find(&mut x.vm.space, &holder_path).unwrap().unwrap();
    let cold_ps = match x.get(holder, "Point") {
        Value::Object(Some(o)) => o,
        other => panic!("Point: {other:?}"),
    };
    assert!(x.vm.defs.is_unloaded(&x.vm.space, cold_ps), "ColdPlayerStart starts unloaded");
    x.link(&[a, cold_ps]);
    x.set(wi, "Cursor", Value::Object(Some(sentinel)));
    let loads_before = x.vm.defs.load_transitions();
    expect_not_ported(x.walk(Some("PlayerStart")), "is not resident");
    assert!(x.seen.borrow().is_empty(), "the body never ran");
    assert_eq!(x.get(wi, "Cursor"), Value::Object(Some(sentinel)), "cursor unchanged");
    assert_eq!(x.vm.defs.load_transitions(), loads_before, "zero loads");
    assert!(x.vm.defs.is_unloaded(&x.vm.space, cold_ps), "handle stays unloaded");

    // 2. Slotless Resource stand-in node.
    let ps_cls = x.vm.find_class("Engine.PlayerStart").unwrap();
    let slotless = x
        .vm
        .space
        .alloc_stand_in(ps_cls, "SlotlessPS", Origin::Resource { package: 0, index: 77 })
        .unwrap();
    x.link(&[a, slotless]);
    x.set(wi, "Cursor", Value::Object(Some(sentinel)));
    expect_not_ported(x.walk(None), "is not resident");
    assert!(x.seen.borrow().is_empty());
    assert_eq!(x.get(wi, "Cursor"), Value::Object(Some(sentinel)));

    // 3. Slotless stand-in WorldInfo receiver.
    let wi_cls = x.vm.find_class("Engine.WorldInfo").unwrap();
    let cold_wi = x
        .vm
        .space
        .alloc_stand_in(wi_cls, "SlotlessWI", Origin::Resource { package: 0, index: 78 })
        .unwrap();
    let err = super::navigation_points(&x.vm.space, cold_wi, &[]).unwrap_err();
    assert!(
        matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotPorted && n.what.contains("WorldInfo")),
        "{err:?}"
    );
}

/// Reference binds nothing: the VM's stub policy answers the declaration.
#[test]
fn reference_leaves_the_iterator_unbound() {
    let mut x = fixture_in(ParityMode::Reference);
    let r = x.walk(Some("PlayerStart"));
    assert!(matches!(&r, Err(VmError::UnboundNative(k)) if k == super::KEY), "the stub policy refuses: {r:?}");
}

/// Pre-Sol hardening: direct and inherited skipped `NavigationPointList` / `nextNavigationPoint` tags refuse
/// write-free with `NotRead`, ancestry runs before residency, and undefined class stubs refuse with `NotPorted`.
#[test]
fn skipped_list_fields_and_ancestry_before_residency_with_class_stub() {
    use ow_package::testkit::{Export, ints};

    let dir = std::env::temp_dir().join(format!(
        "ow-nav-skip-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);

    let engine = {
        let mut t = ScriptToy::with_imports(&["Class", "ObjectProperty"]);
        let object = t.class("Object", 0);
        let actor = t.class("Actor", object);
        let nav = t.class("NavigationPoint", actor);
        t.prop("Object", nav, "nextNavigationPoint", 0, nav);
        let wi = t.class("WorldInfo", actor);
        t.prop("Object", wi, "NavigationPointList", 0, nav);

        // 1. Direct skip on WorldInfo.NavigationPointList.
        let mut body_wi = ints(&[0]);
        body_wi.extend(t.p.tag("NavigationPointList", "ObjectProperty", &[0x01]));
        body_wi.extend_from_slice(&t.none);
        t.p.add_export(wi, "WI_SkippedList", body_wi);

        // 2. Inherited archetype skip on NavigationPoint.nextNavigationPoint.
        let mut body_nav_base = ints(&[0]);
        body_nav_base.extend(t.p.tag("nextNavigationPoint", "ObjectProperty", &[0x01]));
        body_nav_base.extend_from_slice(&t.none);
        let base_idx = t.p.add_export(nav, "Nav_SkippedNext", body_nav_base);
        let mut body_nav_child = ints(&[0]);
        body_nav_child.extend_from_slice(&t.none);
        let mut exp_child = Export::new(nav, "Nav_InheritedSkippedNext", body_nav_child);
        exp_child.archetype = base_idx;
        t.p.add_export_with(exp_child);

        t.build()
    };

    let defs = DefStore::from_synthetic(
        &dir,
        &[("Engine.upk", engine.as_slice())],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let wi_cls = vm.find_class("Engine.WorldInfo").unwrap();
    let _ = vm.find_class("Engine.NavigationPoint").unwrap();

    let wi_skip = vm.defs.find(&mut vm.space, &ObjectPath::parse("Engine.WI_SkippedList").unwrap()).unwrap().unwrap();
    let nav_inh = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("Engine.Nav_InheritedSkippedNext").unwrap())
        .unwrap()
        .unwrap();

    // 1. Direct skipped NavigationPointList -> NotRead, 0 writes.
    let before1 = vm.space.heap.committed_writes();
    match super::navigation_points_in(&vm.space, Some(&vm.defs), wi_skip) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotRead, "{n:?}");
            assert!(n.what.contains("NavigationPointList"), "{n:?}");
        }
        other => panic!("expected NotRead on skipped NavigationPointList, got {other:?}"),
    }
    assert_eq!(vm.space.heap.committed_writes(), before1);

    // 2. Inherited skipped nextNavigationPoint -> NotRead, 0 writes.
    let wi_clean = vm.instantiate(wi_cls, "WI_Clean").unwrap();
    let p_list = vm.space.prop(wi_cls, "NavigationPointList").unwrap();
    vm.space.write(wi_clean, PropAddr::scalar(p_list), Value::Object(Some(nav_inh))).unwrap();
    let before2 = vm.space.heap.committed_writes();
    match super::navigation_points_in(&vm.space, Some(&vm.defs), wi_clean) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotRead, "{n:?}");
            assert!(n.what.contains("nextNavigationPoint"), "{n:?}");
        }
        other => panic!("expected NotRead on inherited skipped nextNavigationPoint, got {other:?}"),
    }
    assert_eq!(vm.space.heap.committed_writes(), before2);

    // 3. Ancestry before residency (slotless non-NavigationPoint -> Script) & undefined class stub -> NotPorted.
    let mut x = fixture();
    let prop_cls = x.vm.find_class("Engine.Prop").unwrap();
    let slotless_prop = x
        .vm
        .space
        .alloc_stand_in(prop_cls, "SlotlessProp", Origin::Resource { package: 0, index: 88 })
        .unwrap();
    let wi_c = x.vm.space.heap.get(x.wi).unwrap().class;
    let p_l = x.vm.space.prop(wi_c, "NavigationPointList").unwrap();
    *x.vm.space.slot_mut(x.wi, PropAddr::scalar(p_l)).unwrap() = Value::Object(Some(slotless_prop));
    expect_script(x.walk(None), "non-NavigationPoint");

    let stub_cls = x.vm.space.classes.declare("Test.UnloadedNavSub").unwrap();
    x.vm.space.heap.get_mut(slotless_prop).unwrap().class = stub_cls;
    expect_not_ported(x.walk(None), "not loaded");

    let _ = std::fs::remove_dir_all(&dir);
}

/// Edge-case hardening: partially-slotted (short, non-empty) `NavigationPoint` nodes, undefined `Engine.NavigationPoint`
/// / `Engine.WorldInfo` class stubs, and non-resident objects with a foreign `NameId` each refuse cleanly with
/// `NotPorted` (zero writes, no panic, cursor unchanged).
#[test]
fn short_slots_undefined_base_stubs_and_foreign_name_id_refuse_not_ported_without_panic() {
    // 1. Partially-slotted (0 < slots.len() < slot_count) PlayerStart node -> NotPorted, cursor unchanged.
    {
        let mut x = fixture();
        let a = x.point("PlayerStart", "StartA");
        let short_ps = x.point("PlayerStart", "ShortPS");
        let sentinel = x.unplaced("Teleporter", "Sentinel");
        let wi = x.wi;
        let full_len = x.vm.space.heap.get(short_ps).unwrap().slots.len();
        assert!(full_len > 1, "PlayerStart has > 1 slot (bDeleteMe, bPendingDelete, nextNavigationPoint)");
        x.link(&[a, short_ps]);
        x.vm.space.heap.get_mut(short_ps).unwrap().slots.truncate(full_len - 1);
        x.set(wi, "Cursor", Value::Object(Some(sentinel)));
        x.set(wi, "WalkClass", Value::Class(None));
        let f = x.vm.find_function("Engine.WorldInfo.Walk").unwrap();
        let writes_before = x.vm.space.heap.committed_writes();
        let err = x.vm.call(f, Some(wi), vec![]).unwrap_err();
        assert!(
            matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotPorted && n.what.contains("is not resident")),
            "expected NotPorted for short PlayerStart, got {err:?}"
        );
        assert!(x.seen.borrow().is_empty(), "body never ran");
        assert_eq!(x.get(wi, "Cursor"), Value::Object(Some(sentinel)), "cursor unchanged");
        assert_eq!(x.vm.space.heap.committed_writes(), writes_before, "zero writes during Walk()");

        // Foreign/out-of-range NameId on the non-resident node must NOT panic in require_resident.
        let mut other_names = ow_object::names::NameTable::new();
        let mut foreign = ow_object::ids::NameId::NONE;
        for i in 0..=x.vm.space.names.len() + 16 {
            foreign = other_names.intern(&format!("ForeignNav{i}Name"));
        }
        assert!(x.vm.space.names.get(foreign).is_none());
        x.vm.space.heap.get_mut(short_ps).unwrap().name = foreign;
        expect_not_ported(x.walk(None), "is not resident");
    }

    // 2. Undefined `Engine.NavigationPoint` class stub (not defined) -> NotPorted (not Script "declares no ...").
    {
        let mut space = ObjectSpace::new();
        let obj = space.classes.define("Core.Object", None, vec![]).unwrap();
        let nav_stub = space.classes.declare("Engine.NavigationPoint").unwrap();
        let wi_cls = space
            .classes
            .define(
                "Engine.WorldInfo",
                Some(obj),
                vec![PropertyDecl::new(space.names.intern("NavigationPointList"), PropKind::Object { class: obj })],
            )
            .unwrap();
        let wi = space.alloc(wi_cls, "WI", None, Origin::Runtime).unwrap();
        let stub_node = space.alloc(obj, "StubNav", None, Origin::Runtime).unwrap();
        let p_list = space.prop(wi_cls, "NavigationPointList").unwrap();
        space.write(wi, PropAddr::scalar(p_list), Value::Object(Some(stub_node))).unwrap();
        space.heap.get_mut(stub_node).unwrap().class = nav_stub;
        let err = super::navigation_points(&space, wi, &[]).unwrap_err();
        assert!(
            matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotPorted && n.what.contains("not loaded")),
            "expected NotPorted for undefined Engine.NavigationPoint stub, got {err:?}"
        );
    }

    // 3. Undefined `Engine.WorldInfo` class stub receiver -> NotPorted (not Script "declares no NavigationPointList").
    {
        let mut space = ObjectSpace::new();
        let obj = space.classes.define("Core.Object", None, vec![]).unwrap();
        let wi_stub = space.classes.declare("Engine.WorldInfo").unwrap();
        let wi = space.alloc(obj, "StubWI", None, Origin::Runtime).unwrap();
        space.heap.get_mut(wi).unwrap().class = wi_stub;
        let err = super::navigation_points(&space, wi, &[]).unwrap_err();
        assert!(
            matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotPorted && n.what.contains("WorldInfo")),
            "expected NotPorted for undefined Engine.WorldInfo stub, got {err:?}"
        );
    }
}
