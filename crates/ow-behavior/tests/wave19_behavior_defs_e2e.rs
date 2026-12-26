//! Wave 19 #2 synthetic E2E tests for `ow-behavior` and `ow-defs` `ParityMode::Off` defensive guards
//! and strict `ParityMode::Reference` preservation. AI-assisted (Antigravity / Gemini Helium).
//!
//! Synthetic fixtures only (no game files, no real-game payload).

use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::registry::AttributeSystem;
use ow_behavior::kernel::{natives, starts_now};
use ow_core::{Missing, ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_defs::overlay::{Overlay, OverlayKind, PatchValue, PropertyPath};
use ow_defs::store::DefError;
use ow_object::heap::ObjectSpace;
use ow_object::ids::PropAddr;
use ow_object::value::Value;
use ow_package::testkit::reflect::Declarations;
use ow_package::testkit::{Export, PackageBuilder, ints};
use ow_vm::api::{NativePack, Vm};

static NEXT_DIR: AtomicU32 = AtomicU32::new(0);

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "ow-w19-bd-{tag}-{}-{}",
        std::process::id(),
        NEXT_DIR.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn off_mode_kernel_natives_tick_rejects_bad_delta_atomically() {
    let mut space = ObjectSpace::new();
    let _base = space
        .classes
        .define("Core.Object", None, Vec::new())
        .expect("define Core.Object");
    let mut vm = Vm::new(
        space,
        DefStore::new_empty(),
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    natives::Pack
        .register(&mut vm)
        .expect("register kernel natives");
    let pid = natives::allocate(&mut vm, "wave19_test", 0).expect("allocate pid");
    assert!(pid >= 0);

    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -0.5] {
        let err = natives::tick(&mut vm, bad).expect_err("bad delta must fail in Off");
        assert!(
            err.to_string().contains("invalid behavior tick delta"),
            "unexpected error: {err}"
        );
    }
    natives::tick(&mut vm, 0.0).expect("zero delta succeeds");
    natives::tick(&mut vm, 0.25).expect("positive finite delta succeeds");
}

#[test]
fn reference_mode_kernel_natives_tick_remains_unchanged_for_finite_deltas() {
    let space = ObjectSpace::new();
    let mut vm = Vm::new(
        space,
        DefStore::new_empty(),
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Reference,
    );
    natives::Pack
        .register(&mut vm)
        .expect("register kernel natives");
    assert!(starts_now(f64::NAN));
    assert!(starts_now(0.0));
    assert!(starts_now(-1.0));
    assert!(!starts_now(0.1));
}

fn core_package() -> Vec<u8> {
    let mut d = Declarations::new(&[]);
    let object = d.cls("Object", 0);
    d.cls("Package", object);
    d.build()
}

fn test_code_package() -> Vec<u8> {
    let mut d = Declarations::new(&["Int"]);
    let core = d.p.add_import("Core", "Package", 0, "Core");
    let object = d.p.add_import("Core", "Class", core, "Object");
    let item = d.cls("MyItem", object);
    d.prop("Int", item, "Power", 0);
    d.build()
}

fn build_archetype_data_package(chain_len: usize, self_cycle: bool) -> Vec<u8> {
    let mut p = PackageBuilder::new_empty();
    let code = p.add_import("Core", "Package", 0, "TestCode");
    let item_cls = p.add_import("Core", "Class", code, "MyItem");

    if self_cycle {
        let none = p.none();
        let mut body = ints(&[0]);
        body.extend(p.int_tag("Power", 42));
        body.extend_from_slice(&none);
        let mut e = Export::new(item_cls, "Item_Self", body);
        e.archetype = 1;
        let idx = p.add_export_with(e);
        assert_eq!(idx, 1);
    } else {
        let mut prev = 0;
        for i in 0..chain_len {
            let none = p.none();
            let mut body = ints(&[0]);
            body.extend(p.int_tag("Power", (i + 1) as i32));
            body.extend_from_slice(&none);
            let mut e = Export::new(item_cls, &format!("Item_{i}"), body);
            e.archetype = prev;
            prev = p.add_export_with(e);
        }
    }
    p.build()
}

#[test]
fn ow_defs_archetype_self_cycle_and_depth_guard_off_vs_reference() {
    let core = core_package();
    let code = test_code_package();

    // 1. Self-archetype cycle: refused in Off, ignored (loads normally) in Reference.
    let self_data = build_archetype_data_package(1, true);
    let cycle_dir = temp_dir("self-cycle");
    let files: Vec<(&str, &[u8])> = vec![
        ("Core.upk", &core),
        ("TestCode.upk", &code),
        ("TestData.upk", &self_data),
    ];

    let mut off_space = ObjectSpace::new();
    let mut off_store = DefStore::from_synthetic(
        &cycle_dir,
        &files,
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .expect("off store");
    let self_path = ObjectPath::parse("TestData.Item_Self").expect("self path");
    let err = off_store
        .find(&mut off_space, &self_path)
        .expect_err("self-archetype must fail in Off");
    match err {
        DefError::NotYet(n) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert!(n.what.contains("cycle"), "unexpected error: {}", n.what);
        }
        other => panic!("expected NotYet cycle error, got {other:?}"),
    }

    let mut ref_space = ObjectSpace::new();
    let mut ref_store = DefStore::from_synthetic(
        &cycle_dir,
        &files,
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Reference,
    )
    .expect("ref store");
    let loaded = ref_store
        .find(&mut ref_space, &self_path)
        .expect("ref load succeeds")
        .expect("ref export exists");
    let cls = ref_space.heap.get(loaded).expect("heap get").class;
    let power = ref_space.prop(cls, "Power").expect("Power prop");
    assert_eq!(
        ref_space.read(loaded, PropAddr::scalar(power)).expect("read"),
        &Value::Int(42)
    );
    let _ = std::fs::remove_dir_all(&cycle_dir);

    // 2. Archetype chain deeper than 16: refused in Off, ignored (loads normally) in Reference.
    let deep_data = build_archetype_data_package(18, false);
    let deep_dir = temp_dir("deep-chain");
    let deep_files: Vec<(&str, &[u8])> = vec![
        ("Core.upk", &core),
        ("TestCode.upk", &code),
        ("TestData.upk", &deep_data),
    ];

    let mut deep_off_space = ObjectSpace::new();
    let mut deep_off_store = DefStore::from_synthetic(
        &deep_dir,
        &deep_files,
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .expect("deep off store");
    let deep_path = ObjectPath::parse("TestData.Item_17").expect("deep path");
    let err = deep_off_store
        .find(&mut deep_off_space, &deep_path)
        .expect_err("chain > 16 must fail in Off");
    match err {
        DefError::NotYet(n) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert!(
                n.what.contains("more than 16 archetypes deep"),
                "unexpected error: {}",
                n.what
            );
        }
        other => panic!("expected NotYet depth error, got {other:?}"),
    }

    let mut deep_ref_space = ObjectSpace::new();
    let mut deep_ref_store = DefStore::from_synthetic(
        &deep_dir,
        &deep_files,
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Reference,
    )
    .expect("deep ref store");
    let ref_deep = deep_ref_store
        .find(&mut deep_ref_space, &deep_path)
        .expect("ref deep load succeeds")
        .expect("ref deep export exists");
    let cls = deep_ref_space.heap.get(ref_deep).expect("heap get").class;
    let power = deep_ref_space.prop(cls, "Power").expect("Power prop");
    assert_eq!(
        deep_ref_space
            .read(ref_deep, PropAddr::scalar(power))
            .expect("read"),
        &Value::Int(18)
    );
    let _ = std::fs::remove_dir_all(&deep_dir);
}

#[test]
fn ow_defs_overlay_escape_and_depth_guards() {
    let err = Overlay::from_live_capture("bad-u", r#"{"A.B": {"properties": {"S": "\u12"}}}"#)
        .expect_err("truncated \\u must fail");
    assert!(matches!(err, DefError::OverlaySyntax { .. }));

    let nested = format!(
        r#"{{"A.B": {{"properties": {{"X": {}{}}}}}}}"#,
        "[".repeat(140),
        "]".repeat(140)
    );
    let err = Overlay::from_live_capture("deep", &nested).expect_err("deep JSON must fail");
    assert!(matches!(err, DefError::OverlaySyntax { .. }));

    let ok = Overlay::from_text("ok", OverlayKind::Test, "TestData.Obj Sub[2].Val = Infinity\n")
        .expect("valid text overlay");
    assert_eq!(ok.patches.len(), 1);
    assert_eq!(
        ok.patches[0].object,
        ObjectPath::parse("TestData.Obj").expect("path")
    );
    assert_eq!(
        ok.patches[0].value,
        PatchValue::Number("Infinity".to_string())
    );
    assert_eq!(
        PropertyPath::parse(&ok.patches[0].property)
            .expect("prop path")
            .segments
            .len(),
        2
    );
}
