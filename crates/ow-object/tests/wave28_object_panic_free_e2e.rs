//! Wave 28 (`w28-ow-object-safe`) panic-free regression tests for `ow-object`.
//!
//! Synthetic fixtures only (`AGENTS.md` rule 9). Verifies foreign/stale handles, missing slots,
//! foreign/out-of-bounds `ClassKey`s on `CodeIndex`, foreign `NameId`s, and boundary decode inputs
//! return typed errors or safe defaults without panicking.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use ow_object::class_body::{CLASS_INTERFACE, decode_class_body};
use ow_object::decode::{DecodeError, DecodeState, MAX_ARRAY_LENGTH, ValueCx};
use ow_object::heap::{HeapError, ObjectSpace, Origin, Step};
use ow_object::ids::{ClassId, PropAddr, PropId};
use ow_object::layout::{ClassTable, PropKind, PropertyDecl};
use ow_object::names::NameTable;
use ow_object::reflect::{ClassKey, CodeIndex, DeclaredReadOnly, ReflectError};
use ow_object::value::Value;
use ow_package::package::Package;
use ow_package::store::PackageStore;
use ow_package::testkit::reflect::Declarations;

static NEXT_TAG: AtomicUsize = AtomicUsize::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let id = NEXT_TAG.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "ow-object-w28-{}-{id}-{label}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);
        TempDir(dir)
    }

    fn write(&self, name: &str, bytes: &[u8]) {
        std::fs::write(self.0.join(name), bytes).expect("write synthetic package");
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn minimal_store(label: &str) -> (TempDir, PackageStore, CodeIndex, ClassKey) {
    let mut d = Declarations::with_imports(&["Class", "Function", "IntProperty"]);
    let obj = d.real_class("Object", 0, 0, 0, &[], None);
    let _iface = d.real_class("ITest", obj, obj, CLASS_INTERFACE, &[], None);
    let bytes = d.build();
    let dir = TempDir::new(label);
    dir.write("Core.upk", &bytes);
    let mut store = PackageStore::open(dir.0.clone()).expect("open synthetic store");
    let mut code = CodeIndex::new();
    let _core = code.package(&mut store, "Core").expect("load Core");
    let obj_key = code.find_class(&mut store, "Core.Object").expect("Object");
    (dir, store, code, obj_key)
}

fn bigger_store_class_key(label: &str) -> ClassKey {
    let mut d = Declarations::with_imports(&["Class", "Function", "IntProperty"]);
    let mut last = d.real_class("Object", 0, 0, 0, &[], None);
    for i in 0..20 {
        last = d.real_class(&format!("C{i}"), last, last, 0, &[], None);
    }
    let bytes = d.build();
    let dir = TempDir::new(label);
    dir.write("Core.upk", &bytes);
    let mut store = PackageStore::open(dir.0.clone()).expect("open synthetic store");
    let mut code = CodeIndex::new();
    let _core = code.package(&mut store, "Core").expect("load Core");
    let mut key = code.find_class(&mut store, "Core.Object").expect("Object");
    for i in 0..20 {
        key = code
            .find_class(&mut store, &format!("Core.C{i}"))
            .expect("chain class");
    }
    assert!(key.index() >= 20);
    key
}

#[test]
fn foreign_handles_and_missing_slots_never_panic() {
    let mut space = ObjectSpace::new();
    let n_hp = space.names.intern("Health");
    let class = space
        .classes
        .define(
            "Test.Unit",
            None,
            vec![PropertyDecl::new(n_hp, PropKind::Int)],
        )
        .expect("define class");

    // Obtain a foreign ObjRef from another heap at a slot index past `space.heap`.
    let mut other = ObjectSpace::new();
    let other_cls = other
        .classes
        .define("Test.Other", None, vec![])
        .expect("define other");
    let _ = other.alloc(other_cls, "O0", None, Origin::Runtime).expect("o0");
    let _ = other.alloc(other_cls, "O1", None, Origin::Runtime).expect("o1");
    let bogus = other.alloc(other_cls, "O2", None, Origin::Runtime).expect("o2");

    let prop = space.prop(class, "Health").expect("prop");
    let addr = PropAddr::scalar(prop);

    assert!(matches!(space.heap.get(bogus), Err(HeapError::Stale(r)) if r == bogus));
    assert!(matches!(space.heap.get_mut(bogus), Err(HeapError::Stale(r)) if r == bogus));
    assert!(matches!(space.read(bogus, addr), Err(HeapError::Stale(r)) if r == bogus));
    assert!(matches!(
        space.write(bogus, addr, Value::Int(1)),
        Err(HeapError::Stale(r)) if r == bogus
    ));
    assert!(matches!(space.heap.destroy(bogus), Err(HeapError::Stale(r)) if r == bogus));
    assert!(matches!(space.heap.free(bogus), Err(HeapError::Stale(r)) if r == bogus));
    assert!(matches!(space.heap.free_newest(bogus), Err(HeapError::Stale(r)) if r == bogus));
    assert!(matches!(
        space.heap.free_many(&[bogus]),
        Err(HeapError::Stale(r)) if r == bogus
    ));
    assert!(matches!(
        space.alloc(class, "Child", Some(bogus), Origin::Runtime),
        Err(HeapError::Stale(r)) if r == bogus
    ));

    // Stand-in has no property slots.
    let stand_in = space
        .alloc_stand_in(class, "StandIn", Origin::Default { class })
        .expect("stand-in");
    assert!(matches!(
        space.read(stand_in, addr),
        Err(HeapError::SlotMissing { .. })
    ));
    assert!(matches!(
        space.write(stand_in, addr, Value::Int(7)),
        Err(HeapError::SlotMissing { .. })
    ));
    assert!(matches!(
        space.write_in(stand_in, addr, &[Step::Element(0)], Value::Int(7)),
        Err(HeapError::SlotMissing { .. })
    ));

    // Live object with invalid PropAddr / array element step.
    let live = space
        .alloc(class, "Live", None, Origin::Runtime)
        .expect("live");
    let bad_prop = PropAddr::scalar(PropId {
        slot: u32::MAX,
        declared_in: ClassId::new(u32::MAX),
    });
    assert!(space.read(live, bad_prop).is_err());
    assert!(space.write(live, bad_prop, Value::Int(3)).is_err());
    assert!(
        space
            .write_in(live, addr, &[Step::Element(99)], Value::Int(3))
            .is_err()
    );
}

#[test]
fn free_many_duplicate_and_stale_after_free_never_panic() {
    let mut space = ObjectSpace::new();
    let class = space
        .classes
        .define("Test.Empty", None, vec![])
        .expect("define");
    let a = space.alloc(class, "A", None, Origin::Runtime).expect("a");
    assert!(matches!(
        space.heap.free_many(&[a, a]),
        Err(HeapError::FreedTwice(r)) if r == a
    ));
    let _ = space.free(a).expect("free a");
    assert!(matches!(space.free(a), Err(HeapError::Stale(r)) if r == a));
    assert!(matches!(
        space.heap.free_newest(a),
        Err(HeapError::Stale(r)) if r == a
    ));
}

#[test]
fn foreign_class_keys_on_code_index_never_panic() {
    let (_dir, mut store, mut code, valid_obj) = minimal_store("foreign-keys");
    let foreign = bigger_store_class_key("bigger-keys");

    assert_eq!(code.find_method(foreign, "Ping"), None);
    assert!(!code.implements(&mut store, valid_obj, foreign));
    assert!(!code.implements(&mut store, foreign, valid_obj));
    assert_eq!(code.implements_resolved(valid_obj, foreign), None);
    assert_eq!(code.implements_resolved(foreign, valid_obj), None);
    assert_eq!(
        code.implements_resolved_chain(valid_obj, foreign),
        Err(foreign)
    );
    assert_eq!(code.interface_target_missing(foreign), None);
    assert!(code.has_unresolved_super(foreign));
    assert_eq!(
        code.resolved_interface_ancestry_incomplete(foreign),
        Some(foreign)
    );
    assert_eq!(code.resolve_interfaces(&mut store, foreign), 0);
    assert_eq!(code.unresolved_interfaces(foreign), 0);
    assert_eq!(
        code.implements_declared(&mut store, valid_obj, foreign),
        Ok(None)
    );
    assert_eq!(
        code.implements_declared(&mut store, foreign, valid_obj),
        Ok(None)
    );
    assert_eq!(
        code.implements_declared_read_only(valid_obj, foreign),
        Ok(DeclaredReadOnly::Unreadable(foreign))
    );
    assert!(!code.implements_structurally(valid_obj, foreign));
    assert!(!code.functions_only(valid_obj, foreign));

    let mut names = NameTable::new();
    let mut classes = ClassTable::new();
    assert!(matches!(
        code.define_layout(&mut store, &mut names, &mut classes, foreign),
        Err(ReflectError::ClassNotFound(_))
    ));
}

#[test]
fn name_table_get_and_boundary_numbers_never_panic() {
    let mut names = NameTable::new();
    let mut other = NameTable::new();
    let _ = other.intern("A");
    let _ = other.intern("B");
    let foreign_id = other.intern("C");
    assert_eq!(names.get(foreign_id), None);

    let max_valid = names.intern_number("Edge", u32::MAX);
    assert_eq!(names.get(max_valid).as_deref(), Some("Edge_4294967294"));
    let zero_num = names.intern_number("Edge", 0);
    assert_eq!(names.get(zero_num).as_deref(), Some("Edge"));
}

#[test]
fn foreign_class_table_lookups_never_panic() {
    let mut space = ObjectSpace::new();
    let foreign_cls = ClassId::new(u32::MAX);
    let n = space.names.intern("X");
    assert!(!space.classes.is_child_of(foreign_cls, foreign_cls));
    assert_eq!(space.classes.prop(foreign_cls, n), None);
    assert!(space.classes.props(foreign_cls).is_err());
    assert!(space.classes.default_slots(foreign_cls).is_err());
    assert!(space.classes.zero_slots(foreign_cls).is_err());
    assert!(space.classes.get_layout(foreign_cls).is_none());
}

#[test]
fn boundary_class_body_and_array_decode_never_panic() {
    let mut d = Declarations::with_imports(&["Class"]);
    let _obj = d.cls("Object", 0);
    let bytes = d.build();
    let pkg =
        Package::from_bytes(PathBuf::from("Core.upk"), "Core".to_string(), &bytes).expect("parse");
    // Export 1 has a 16-byte zero body (truncated / invalid class body).
    assert!(decode_class_body(&pkg, 1).is_err());
    // Out-of-bounds export indices.
    assert!(decode_class_body(&pkg, 0).is_err());
    assert!(decode_class_body(&pkg, -1).is_err());
    assert!(decode_class_body(&pkg, 999).is_err());

    // Ensure DecodeError / MAX_ARRAY_LENGTH contract compiles cleanly.
    let (_dir, mut store, mut code, _obj_key) = minimal_store("decode-bounds");
    let mut space = ObjectSpace::new();
    let mut state = DecodeState::new();
    let _cx = ValueCx::new(
        &mut store,
        &mut code,
        &mut space,
        &mut state,
        ow_core::ParityMode::Off,
    );
    let _ = (DecodeError::InvalidArrayLength, MAX_ARRAY_LENGTH);
}
