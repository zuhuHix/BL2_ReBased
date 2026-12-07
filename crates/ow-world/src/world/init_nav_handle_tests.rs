//! Synthetic tests for `Controller.InitNavigationHandle` and `WillowMind.InitNavigationHandle`
//! (`docs/verification/NATIVE_HOST_TICK1_PHYSICS_AND_MATINEE.md` section 1, UNVERIFIED in game).
//! AI-assisted (Antigravity / Gemini 4 Neon).

use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::AttributeSystem;
use ow_core::ParityMode;
use ow_core::notyet::Missing;
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::value::Value;
use ow_package::testkit::script::{FunctionSpec, ScriptToy};
use ow_vm::api::{NativePack, Vm};
use ow_vm::error::VmError;

use super::*;
use crate::world::mapload::game_info::WriteMark;

static NEXT: AtomicU32 = AtomicU32::new(1);
const NATIVE: u32 = 0x400 | 0x20000;

fn engine_pkg() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&[
        "Class",
        "Function",
        "ObjectProperty",
        "ClassProperty",
        "IntProperty",
    ]);
    let object = t.class("Object", 0);
    let nav = t.class("NavigationHandle", object);
    t.prop("Int", nav, "TagValue", 0, 0);
    let not_a_handle = t.class("NotAHandle", object);
    t.prop("Int", not_a_handle, "Marker", 0, 0);

    let actor = t.class("Actor", object);
    let controller = t.class("Controller", actor);
    let class_ref = t.import("Class");
    t.prop_tail(
        "Class",
        controller,
        "NavigationHandleClass",
        0,
        &ow_package::testkit::ints(&[class_ref, object]),
    );
    t.prop("Object", controller, "NavigationHandle", 0, nav);
    let spec = FunctionSpec::new(NATIVE, "InitNavigationHandle");
    t.function(controller, "InitNavigationHandle", &[], None, &[], &spec, |_| None);

    let mut p = t.p;
    // Set default TagValue = 42 on Default__NavigationHandle so tests prove CDO initialization.
    let mut cdo_body = vec![0u8; 4];
    cdo_body.extend_from_slice(&p.int_tag("TagValue", 42));
    cdo_body.extend_from_slice(&p.none());
    let mut cdo = ow_package::testkit::Export::new(nav, "Default__NavigationHandle", cdo_body);
    cdo.flags = 0x0000_0200; // RF_ClassDefaultObject
    p.add_export_with(cdo);

    // Default__Controller with NavigationHandleClass = NavigationHandle.
    let mut ctrl_cdo_body = vec![0u8; 4];
    ctrl_cdo_body.extend_from_slice(&p.object_tag("NavigationHandleClass", nav));
    ctrl_cdo_body.extend_from_slice(&p.none());
    let mut ctrl_cdo = ow_package::testkit::Export::new(controller, "Default__Controller", ctrl_cdo_body);
    ctrl_cdo.flags = 0x0000_0200;
    p.add_export_with(ctrl_cdo);

    p.build()
}

fn willow_pkg() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&["Class", "Function", "ObjectProperty", "IntProperty"]);
    let eng_pkg = t.p.add_import("Core", "Package", 0, "Engine");
    let eng_nav = t.p.add_import("Core", "Class", eng_pkg, "NavigationHandle");
    let eng_ctrl = t.p.add_import("Core", "Class", eng_pkg, "Controller");

    let willow_nav = t.class("WillowNavigationHandle", eng_nav);
    t.prop("Int", willow_nav, "WillowTag", 0, 0);

    let mind = t.class("WillowMind", eng_ctrl);
    t.prop("Object", mind, "WillowNav", 0, willow_nav);

    let mut p = t.p;
    let mut wn_body = vec![0u8; 4];
    wn_body.extend_from_slice(&p.int_tag("TagValue", 42));
    wn_body.extend_from_slice(&p.int_tag("WillowTag", 77));
    wn_body.extend_from_slice(&p.none());
    let mut wn_cdo = ow_package::testkit::Export::new(willow_nav, "Default__WillowNavigationHandle", wn_body);
    wn_cdo.flags = 0x0000_0200;
    p.add_export_with(wn_cdo);

    let mut mind_body = vec![0u8; 4];
    mind_body.extend_from_slice(&p.object_tag("NavigationHandleClass", willow_nav));
    mind_body.extend_from_slice(&p.none());
    let mut mind_cdo = ow_package::testkit::Export::new(mind, "Default__WillowMind", mind_body);
    mind_cdo.flags = 0x0000_0200;
    p.add_export_with(mind_cdo);

    p.build()
}

fn unloaded_extra_pkg() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&["Class"]);
    let eng_pkg = t.p.add_import("Core", "Package", 0, "Engine");
    let eng_nav = t.p.add_import("Core", "Class", eng_pkg, "NavigationHandle");
    t.class("UnloadedNavHandle", eng_nav);
    t.p.build()
}

struct Fx {
    vm: Vm,
    dir: std::path::PathBuf,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn make_fx(mode: ParityMode) -> Fx {
    let dir = std::env::temp_dir().join(format!(
        "ow-init-nav-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let eng = engine_pkg();
    let wil = willow_pkg();
    let ext = unloaded_extra_pkg();
    let files: [(&str, &[u8]); 3] = [
        ("Engine.upk", &eng),
        ("WillowGame.upk", &wil),
        ("ExtraNav.upk", &ext),
    ];
    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, mode).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), mode);
    crate::world::Pack.register(&mut vm).unwrap();
    // Pre-load Engine and WillowGame classes; leave ExtraNav unloaded.
    let _ = vm.find_class("Engine.Controller").unwrap();
    let _ = vm.find_class("Engine.NavigationHandle").unwrap();
    let _ = vm.find_class("Engine.NotAHandle").unwrap();
    let _ = vm.find_class("WillowGame.WillowMind").unwrap();
    let _ = vm.find_class("WillowGame.WillowNavigationHandle").unwrap();
    Fx { vm, dir }
}

fn read_prop(vm: &Vm, o: ObjRef, name: &str) -> Value {
    let c = vm.space.heap.get(o).unwrap().class;
    let p = vm.space.prop(c, name).unwrap();
    vm.space.read(o, PropAddr::scalar(p)).unwrap().clone()
}

fn write_prop(vm: &mut Vm, o: ObjRef, name: &str, v: Value) {
    let c = vm.space.heap.get(o).unwrap().class;
    let p = vm.space.prop(c, name).unwrap();
    vm.space.write(o, PropAddr::scalar(p), v).unwrap();
}

#[test]
fn controller_init_navigation_handle_constructs_with_outer_and_replaces_existing() {
    let mut fx = make_fx(ParityMode::Off);
    let ctrl_cls = fx.vm.find_class("Engine.Controller").unwrap();
    let ctrl = ow_vm::interp::instantiate_from_defaults(&mut fx.vm, ctrl_cls).unwrap();
    let f = fx.vm.find_method(ctrl_cls, "InitNavigationHandle", None).unwrap().unwrap();

    fx.vm.call(f, Some(ctrl), Vec::new()).unwrap();
    let Value::Object(Some(h1)) = read_prop(&fx.vm, ctrl, "NavigationHandle") else {
        panic!("expected NavigationHandle to be constructed");
    };
    assert_eq!(fx.vm.space.heap.get(h1).unwrap().outer, Some(ctrl), "Outer must be self");
    assert_eq!(read_prop(&fx.vm, h1, "TagValue"), Value::Int(42), "initialized from CDO defaults");

    // Calling InitNavigationHandle a second time constructs a fresh handle and overwrites NavigationHandle.
    fx.vm.call(f, Some(ctrl), Vec::new()).unwrap();
    let Value::Object(Some(h2)) = read_prop(&fx.vm, ctrl, "NavigationHandle") else {
        panic!("expected second NavigationHandle");
    };
    assert_ne!(h1, h2, "second call must allocate a fresh handle, not reuse");
    assert_eq!(fx.vm.space.heap.get(h2).unwrap().outer, Some(ctrl));
}

#[test]
fn controller_init_navigation_handle_none_class_preserves_existing_handle() {
    let mut fx = make_fx(ParityMode::Off);
    let ctrl_cls = fx.vm.find_class("Engine.Controller").unwrap();
    let ctrl = ow_vm::interp::instantiate_from_defaults(&mut fx.vm, ctrl_cls).unwrap();
    let f = fx.vm.find_method(ctrl_cls, "InitNavigationHandle", None).unwrap().unwrap();

    fx.vm.call(f, Some(ctrl), Vec::new()).unwrap();
    let Value::Object(Some(existing)) = read_prop(&fx.vm, ctrl, "NavigationHandle") else {
        panic!("expected existing handle");
    };

    write_prop(&mut fx.vm, ctrl, "NavigationHandleClass", Value::Class(None));
    let mark = WriteMark::now(&fx.vm);
    fx.vm.call(f, Some(ctrl), Vec::new()).unwrap();
    assert!(mark.still(&fx.vm), "NavigationHandleClass == None on Controller must write nothing");
    assert_eq!(read_prop(&fx.vm, ctrl, "NavigationHandle"), Value::Object(Some(existing)));
}

#[test]
fn controller_init_navigation_handle_non_handle_class_constructs_and_casts_to_none() {
    let mut fx = make_fx(ParityMode::Off);
    let ctrl_cls = fx.vm.find_class("Engine.Controller").unwrap();
    let not_handle_cls = fx.vm.find_class("Engine.NotAHandle").unwrap();
    let ctrl = ow_vm::interp::instantiate_from_defaults(&mut fx.vm, ctrl_cls).unwrap();
    let f = fx.vm.find_method(ctrl_cls, "InitNavigationHandle", None).unwrap().unwrap();

    // First give it a valid handle so we verify None overwrites it.
    fx.vm.call(f, Some(ctrl), Vec::new()).unwrap();
    assert!(matches!(read_prop(&fx.vm, ctrl, "NavigationHandle"), Value::Object(Some(_))));

    write_prop(&mut fx.vm, ctrl, "NavigationHandleClass", Value::Class(Some(not_handle_cls)));
    let before_objs = fx.vm.space.heap.len();
    fx.vm.call(f, Some(ctrl), Vec::new()).unwrap();
    assert!(fx.vm.space.heap.len() > before_objs, "object must still be constructed before cast");
    assert_eq!(read_prop(&fx.vm, ctrl, "NavigationHandle"), Value::Object(None));
}

#[test]
fn willow_mind_init_navigation_handle_populates_both_or_clears_willow_nav() {
    let mut fx = make_fx(ParityMode::Off);
    let mind_cls = fx.vm.find_class("WillowGame.WillowMind").unwrap();
    let eng_nav_cls = fx.vm.find_class("Engine.NavigationHandle").unwrap();
    let mind = ow_vm::interp::instantiate_from_defaults(&mut fx.vm, mind_cls).unwrap();
    // Dispatched virtually through Engine.Controller.InitNavigationHandle().
    let f = fx.vm.find_method(mind_cls, "InitNavigationHandle", None).unwrap().unwrap();

    fx.vm.call(f, Some(mind), Vec::new()).unwrap();
    let Value::Object(Some(wn)) = read_prop(&fx.vm, mind, "NavigationHandle") else {
        panic!("expected WillowNavigationHandle");
    };
    assert_eq!(read_prop(&fx.vm, mind, "WillowNav"), Value::Object(Some(wn)));
    assert_eq!(fx.vm.space.heap.get(wn).unwrap().outer, Some(mind));
    assert_eq!(read_prop(&fx.vm, wn, "WillowTag"), Value::Int(77));

    // When NavigationHandleClass == None, existing WillowNavigationHandle is preserved and WillowNav stays set.
    write_prop(&mut fx.vm, mind, "NavigationHandleClass", Value::Class(None));
    write_prop(&mut fx.vm, mind, "WillowNav", Value::Object(None));
    fx.vm.call(f, Some(mind), Vec::new()).unwrap();
    assert_eq!(read_prop(&fx.vm, mind, "NavigationHandle"), Value::Object(Some(wn)));
    assert_eq!(read_prop(&fx.vm, mind, "WillowNav"), Value::Object(Some(wn)));

    // When NavigationHandleClass is plain Engine.NavigationHandle, NavigationHandle is set and WillowNav becomes None.
    write_prop(&mut fx.vm, mind, "NavigationHandleClass", Value::Class(Some(eng_nav_cls)));
    fx.vm.call(f, Some(mind), Vec::new()).unwrap();
    let Value::Object(Some(plain)) = read_prop(&fx.vm, mind, "NavigationHandle") else {
        panic!("expected plain Engine.NavigationHandle");
    };
    assert_ne!(plain, wn);
    assert_eq!(read_prop(&fx.vm, mind, "WillowNav"), Value::Object(None));
}

#[test]
fn init_navigation_handle_refuses_unloaded_package_and_reference_mode_write_free() {
    // 1. Unloaded NavigationHandleClass package: write-free and load-free NotPorted.
    let mut fx = make_fx(ParityMode::Off);
    let ctrl_cls = fx.vm.find_class("Engine.Controller").unwrap();
    let ctrl = ow_vm::interp::instantiate_from_defaults(&mut fx.vm, ctrl_cls).unwrap();
    let unloaded_cls = fx.vm.space.classes.declare("ExtraNav.UnloadedNavHandle").unwrap();
    // Place the unloaded class reference directly into the slot (as package decode does for an unloaded import).
    {
        let p = fx.vm.space.prop(ctrl_cls, "NavigationHandleClass").unwrap();
        let slot = fx.vm.space.classes.resolve(ctrl_cls, PropAddr::scalar(p)).unwrap();
        fx.vm.space.heap.get_mut(ctrl).unwrap().slots[slot] = Value::Class(Some(unloaded_cls));
    }
    let loaded_before = fx.vm.defs.packages().loaded_count();
    let mark = WriteMark::now(&fx.vm);
    let f = fx.vm.find_method(ctrl_cls, "InitNavigationHandle", None).unwrap().unwrap();
    let err = fx.vm.call(f, Some(ctrl), Vec::new()).unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotPorted), "{err:?}");
    assert!(mark.still(&fx.vm), "must refuse write-free");
    assert_eq!(fx.vm.defs.packages().loaded_count(), loaded_before, "zero lazy package loads");

    // 2. ParityMode::Reference: Pack::register binds neither key, and direct exec refuses write-free.
    let mut fx_ref = make_fx(ParityMode::Reference);
    assert!(!fx_ref.vm.is_bound_in(ENGINE_PACKAGE, CONTROLLER_KEY));
    assert!(!fx_ref.vm.is_bound_in(WILLOW_GAME_PACKAGE, WILLOW_MIND_KEY));
    let ctrl_cls_r = fx_ref.vm.find_class("Engine.Controller").unwrap();
    let ctrl_r = ow_vm::interp::instantiate_from_defaults(&mut fx_ref.vm, ctrl_cls_r).unwrap();
    let mark_r = WriteMark::now(&fx_ref.vm);
    let err_r = exec(&mut fx_ref.vm, Some(ctrl_r)).unwrap_err();
    assert!(matches!(err_r, VmError::NotYet(ref n) if n.missing == Missing::NotPorted), "{err_r:?}");
    assert!(mark_r.still(&fx_ref.vm), "Reference refusal must be write-free");
}
