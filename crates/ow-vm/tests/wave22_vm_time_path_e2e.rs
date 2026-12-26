//! Wave 22 synthetic E2E test suite for `ow-vm` `World.TimeSeconds`, `Object.PathName`,
//! `interface_read_only`, `AttrWorld` preflight/residency boundaries, and `census` `NotPorted`
//! refusals across both `ParityMode::Off` and `ParityMode::Reference`.
//!
//! All packages, classes, objects, functions, and values are synthetic (`AGENTS.md` rule 9).

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use ow_attr::AttributeSystem;
use ow_attr::api::{AttrError, AttrWorld};
use ow_core::{Missing, NotYet, ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, FuncId, ObjRef, PropAddr};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_package::testkit::script::{Asm, FunctionSpec, Param, ScriptToy};
use ow_vm::api::{FunctionDecl, InterfaceAsking, NativeCall, Vm, WorldTimeQuery};
use ow_vm::census::{CensusOptions, native_census};
use ow_vm::error::VmError;
use ow_vm::natives_core;
use ow_vm::path_name::path_name;

static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

fn temp_dir(label: &str) -> PathBuf {
    let n = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "ow-vm-wave22-{label}-{}-{n}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn empty_vm(mode: ParityMode) -> (Vm, ClassId, ClassId, ClassId) {
    let mut space = ObjectSpace::new();
    let object = space.classes.define("Core.Object", None, vec![]).unwrap();
    let package = space
        .classes
        .define("Core.Package", Some(object), vec![])
        .unwrap();
    let world_cls = space
        .classes
        .define("Engine.WorldInfo", Some(object), vec![])
        .unwrap();
    let vm = Vm::new(
        space,
        DefStore::new_empty(),
        Rc::new(AttributeSystem::new_empty()),
        mode,
    );
    (vm, object, package, world_cls)
}

fn world_vm_with_prop(mode: ParityMode, prop: Option<(&str, PropKind, i32)>) -> (Vm, ObjRef) {
    let mut space = ObjectSpace::new();
    let object = space.classes.define("Core.Object", None, vec![]).unwrap();
    let props = prop
        .map(|(n, kind, dim)| {
            let mut decl = PropertyDecl::new(space.names.intern(n), kind);
            decl.array_dim = dim;
            decl
        })
        .into_iter()
        .collect();
    let world_cls = space
        .classes
        .define("Engine.WorldInfo", Some(object), props)
        .unwrap();
    let world = space
        .alloc(world_cls, "TheWorld", None, Origin::Runtime)
        .unwrap();
    struct HeldWorld(ObjRef);
    let mut vm = Vm::new(
        space,
        DefStore::new_empty(),
        Rc::new(AttributeSystem::new_empty()),
        mode,
    );
    vm.add_service(HeldWorld(world)).unwrap();
    vm.add_service(WorldTimeQuery(|vm| {
        let held = vm.service::<HeldWorld>().unwrap();
        let w = held.borrow().0;
        Ok(Some(w))
    }))
    .unwrap();
    (vm, world)
}

fn declare_path_name(vm: &mut Vm, object_class: ClassId) -> FuncId {
    let arg = vm.space.names.intern("CheckObject");
    let ret = vm.space.names.intern("ReturnValue");
    let decl = FunctionDecl::native(
        ObjectPath::parse("Core.Object.PathName").unwrap(),
        "Object.PathName(object)",
    )
    .with_params(vec![
        PropertyDecl::new(arg, PropKind::Object { class: object_class })
            .with_flags(PropertyDecl::PARAM),
    ])
    .with_result(PropertyDecl::new(ret, PropKind::Str).with_flags(PropertyDecl::RETURN));
    vm.declare_function(decl).unwrap()
}

// ----------------------------------------------------------------------------- World.TimeSeconds

#[test]
fn world_time_seconds_missing_query_and_explicit_absence_match_both_modes() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let (mut vm, _, _, _) = empty_vm(mode);
        // Without WorldTimeQuery service: LayerAbsent in both modes (required by ow-combat tests).
        match vm.world_time_seconds() {
            Err(VmError::NotYet(n)) => {
                assert!(matches!(n.missing, Missing::LayerAbsent(_)), "{mode:?}: {:?}", n.missing)
            }
            other => panic!("{mode:?}: expected LayerAbsent, got {other:?}"),
        }
        // Explicitly absent world: 0.0 in both modes.
        vm.add_service(WorldTimeQuery(|_| Ok(None))).unwrap();
        assert_eq!(vm.world_time_seconds().unwrap(), 0.0, "{mode:?}");
    }
}

#[test]
fn world_time_seconds_propagates_query_error_and_reports_borrowed_service() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let (mut vm, _, _, _) = empty_vm(mode);
        vm.add_service(WorldTimeQuery(|_| {
            Err(NotYet::not_ported("synthetic missing WorldInfo", "wave22").into())
        }))
        .unwrap();
        match vm.world_time_seconds() {
            Err(VmError::NotYet(n)) => {
                assert_eq!(n.missing, Missing::NotPorted, "{mode:?}");
                assert_eq!(n.what, "synthetic missing WorldInfo");
            }
            other => panic!("{mode:?}: expected NotPorted propagation, got {other:?}"),
        }

        // Borrowed service guard.
        let cell = vm.service::<WorldTimeQuery>().unwrap();
        let _guard = cell.borrow_mut();
        assert!(matches!(
            vm.world_time_seconds(),
            Err(VmError::ServiceBorrowed("WorldTimeQuery"))
        ));
    }
}

#[test]
fn world_time_seconds_stored_scalar_float_and_non_finite_guards() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let (mut vm, world) = world_vm_with_prop(mode, Some(("TimeSeconds", PropKind::Float, 1)));
        let class = vm.space.heap.get(world).unwrap().class;
        let prop = vm.space.prop(class, "TimeSeconds").unwrap();

        for val in [0.0_f32, -0.0_f32, 12.75_f32, 3600.5_f32] {
            vm.space
                .write(world, PropAddr::scalar(prop), Value::Float(val))
                .unwrap();
            let got = vm.world_time_seconds().unwrap();
            assert_eq!(got.to_bits(), val.to_bits(), "{mode:?} val={val}");
        }

        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            vm.space
                .write(world, PropAddr::scalar(prop), Value::Float(bad))
                .unwrap();
            match mode {
                ParityMode::Off => match vm.world_time_seconds() {
                    Err(VmError::Script { function, message }) => {
                        assert_eq!(function, "World.TimeSeconds");
                        assert!(message.contains("not finite"), "{message}");
                    }
                    other => panic!("Off non-finite {bad}: expected Script error, got {other:?}"),
                },
                ParityMode::Reference => {
                    let got = vm.world_time_seconds().unwrap();
                    if bad.is_nan() {
                        assert!(got.is_nan());
                    } else {
                        assert_eq!(got.to_bits(), bad.to_bits());
                    }
                }
            }
        }
    }
}

#[test]
fn world_time_seconds_missing_non_float_or_array_falls_back_in_off_and_refuses_in_reference() {
    // 1. Missing TimeSeconds property.
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let (mut vm, _world) = world_vm_with_prop(mode, None);
        match mode {
            ParityMode::Off => {
                assert_eq!(vm.world_time_seconds().unwrap(), 0.0);
                vm.clock.advance(1.25);
                vm.clock.advance(2.0);
                assert_eq!(vm.world_time_seconds().unwrap(), 3.25);
            }
            ParityMode::Reference => {
                vm.clock.advance(1.25);
                match vm.world_time_seconds() {
                    Err(VmError::NotYet(n)) => {
                        assert_eq!(n.missing, Missing::NotPorted);
                        assert_eq!(n.what, "the represented World's float TimeSeconds");
                    }
                    other => panic!("Reference missing prop: {other:?}"),
                }
            }
        }
    }

    // 2. Non-float TimeSeconds property (Int).
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let (mut vm, world) = world_vm_with_prop(mode, Some(("TimeSeconds", PropKind::Int, 1)));
        let class = vm.space.heap.get(world).unwrap().class;
        let prop = vm.space.prop(class, "TimeSeconds").unwrap();
        vm.space
            .write(world, PropAddr::scalar(prop), Value::Int(99))
            .unwrap();
        vm.clock.advance(4.5);
        match mode {
            ParityMode::Off => assert_eq!(vm.world_time_seconds().unwrap(), 4.5),
            ParityMode::Reference => match vm.world_time_seconds() {
                Err(VmError::NotYet(n)) => assert_eq!(n.missing, Missing::NotPorted),
                other => panic!("Reference non-float prop: {other:?}"),
            },
        }
    }

    // 3. Static-array TimeSeconds property (array_dim == 2).
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let (mut vm, world) = world_vm_with_prop(mode, Some(("TimeSeconds", PropKind::Float, 2)));
        let class = vm.space.heap.get(world).unwrap().class;
        let prop = vm.space.prop(class, "TimeSeconds").unwrap();
        vm.space
            .write(world, PropAddr { prop, index: 0 }, Value::Float(77.0))
            .unwrap();
        vm.clock.advance(2.25);
        match mode {
            ParityMode::Off => assert_eq!(vm.world_time_seconds().unwrap(), 2.25),
            ParityMode::Reference => assert_eq!(vm.world_time_seconds().unwrap(), 77.0),
        }
    }
}

#[test]
fn attr_world_time_seconds_tracks_vm_clock_in_both_modes() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let (mut vm, _, _, _) = empty_vm(mode);
        assert_eq!(AttrWorld::time_seconds(&mut vm), Ok(Some(0.0)));
        vm.clock.advance(0.5);
        vm.clock.advance(1.75);
        assert_eq!(AttrWorld::time_seconds(&mut vm), Ok(Some(2.25)));
    }
}

// ----------------------------------------------------------------------------- Object.PathName

#[test]
fn object_path_name_none_returns_string_in_off_and_refuses_in_reference() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let (mut vm, object, package, _world) = empty_vm(mode);
        natives_core::register(&mut vm).unwrap();
        let f = declare_path_name(&mut vm, object);
        let before_none_writes = vm.space.heap.committed_writes();

        for none_val in [Value::Object(None), Value::Interface(None), Value::None] {
            match mode {
                ParityMode::Off => {
                    let r = vm.call(f, None, vec![none_val.clone()]).unwrap();
                    assert_eq!(r.ret, Value::Str("None".into()), "{none_val:?}");
                }
                ParityMode::Reference => match vm.call(f, None, vec![none_val.clone()]) {
                    Err(VmError::NotYet(n)) => {
                        assert_eq!(n.missing, Missing::NotPorted, "{none_val:?}");
                        assert_eq!(n.what, "Object.PathName of None");
                    }
                    other => panic!("Reference {none_val:?}: expected NotPorted, got {other:?}"),
                },
            }
        }

        // Wrong kind produces typed VmError::Script in both modes.
        assert!(matches!(
            vm.call(f, None, vec![Value::Int(7)]),
            Err(VmError::Script { function, .. }) if function == "Object.PathName"
        ));
        assert_eq!(vm.space.heap.committed_writes(), before_none_writes);

        // Nested subobject chain works identically in both modes.
        let pkg = vm.space.alloc(package, "Pkg", None, Origin::Runtime).unwrap();
        let obj = vm
            .space
            .alloc(object, "Actor_0", Some(pkg), Origin::Runtime)
            .unwrap();
        let sub = vm
            .space
            .alloc(object, "Comp_0", Some(obj), Origin::Runtime)
            .unwrap();
        let loose = vm
            .space
            .alloc(object, "Loose", None, Origin::Runtime)
            .unwrap();
        let bare_cls = vm
            .space
            .classes
            .define("BareClass", None, vec![])
            .unwrap();
        let bare_cdo = vm
            .space
            .alloc(
                bare_cls,
                "Default__BareClass",
                None,
                Origin::Default { class: bare_cls },
            )
            .unwrap();
        let before_chain_writes = vm.space.heap.committed_writes();

        let r_sub = vm.call(f, None, vec![Value::Object(Some(sub))]).unwrap();
        assert_eq!(r_sub.ret, Value::Str("Pkg.Actor_0:Comp_0".into()));

        // Outerless runtime object and unpackaged CDO remain NotPorted in both modes.
        assert!(matches!(
            path_name(&vm, loose),
            Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
        ));
        assert!(matches!(
            path_name(&vm, bare_cdo),
            Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
        ));

        // No heap writes performed by any PathName call.
        assert_eq!(vm.space.heap.committed_writes(), before_chain_writes);
    }
}

// ----------------------------------------------------------------------------- Bytecode E2E

#[test]
fn bytecode_e2e_calls_world_time_and_path_name_none() {
    const NATIVE: u32 = 0x400 | 0x20000 | 0x1;
    const SCRIPT: u32 = 0x1 | 0x2 | 0x20000;

    let mut t = ScriptToy::with_imports(&[
        "Class",
        "Function",
        "FloatProperty",
        "ObjectProperty",
        "StrProperty",
    ]);
    let object = t.class("Object", 0);
    let world_cls = t.class("WorldInfo", object);

    let path_name_fn = t.function(
        object,
        "PathName",
        &[{
            let mut p = Param::new("Object", "CheckObject");
            p.type_ref = object;
            p
        }],
        Some(("Str", 0)),
        &[],
        &FunctionSpec::new(NATIVE | 0x2000, "PathName"),
        |_| None,
    );
    let get_time_fn = t.function(
        world_cls,
        "GetTime",
        &[],
        Some(("Float", 0)),
        &[],
        &FunctionSpec::new(NATIVE, "GetTime"),
        |_| None,
    );
    t.function(
        world_cls,
        "ReadPathOfNone",
        &[],
        Some(("Str", 0)),
        &[],
        &FunctionSpec::new(SCRIPT, "ReadPathOfNone"),
        |_| {
            let mut a = Asm::new();
            a.stmt().raw(&[0x04]); // Return
            a.final_function(path_name_fn.function, |a| {
                a.raw(&[0x2A]); // NoObject
            });
            a.end();
            Some(a)
        },
    );
    t.function(
        world_cls,
        "ReadWorldTime",
        &[],
        Some(("Float", 0)),
        &[],
        &FunctionSpec::new(SCRIPT, "ReadWorldTime"),
        |_| {
            let mut a = Asm::new();
            a.stmt().raw(&[0x04]); // Return
            a.final_function(get_time_fn.function, |_| {});
            a.end();
            Some(a)
        },
    );
    let bytes = t.p.build();

    struct TargetWorld(ObjRef);

    for mode in [ParityMode::Off, ParityMode::Reference] {
        let dir = temp_dir("bytecode");
        let defs = DefStore::from_synthetic(
            &dir,
            &[("Core.upk", bytes.as_slice())],
            IdentityPolicy::FirstInScanOrder,
            mode,
        )
        .unwrap();
        let mut vm = Vm::new(
            ObjectSpace::new(),
            defs,
            Rc::new(AttributeSystem::new_empty()),
            mode,
        );
        natives_core::register(&mut vm).unwrap();
        vm.register_native(
            "WorldInfo.GetTime()",
            Rc::new(|c: &mut NativeCall<'_>| Ok(Value::Float(c.vm.world_time_seconds()?))),
        )
        .unwrap();
        let world_class = vm.find_class("Core.WorldInfo").unwrap();
        let world = vm
            .space
            .alloc(world_class, "TheWorld", None, Origin::Runtime)
            .unwrap();
        vm.add_service(TargetWorld(world)).unwrap();
        vm.add_service(WorldTimeQuery(|vm| {
            let w = vm.service::<TargetWorld>().unwrap().borrow().0;
            Ok(Some(w))
        }))
        .unwrap();
        vm.clock.advance(5.5);

        let f_path = vm.find_function("Core.WorldInfo.ReadPathOfNone").unwrap();
        let f_time = vm.find_function("Core.WorldInfo.ReadWorldTime").unwrap();

        match mode {
            ParityMode::Off => {
                assert_eq!(
                    vm.call(f_path, Some(world), vec![]).unwrap().ret,
                    Value::Str("None".into())
                );
                assert_eq!(
                    vm.call(f_time, Some(world), vec![]).unwrap().ret,
                    Value::Float(5.5)
                );
            }
            ParityMode::Reference => {
                assert!(matches!(
                    vm.call(f_path, Some(world), vec![]),
                    Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
                ));
                assert!(matches!(
                    vm.call(f_time, Some(world), vec![]),
                    Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
                ));
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

// ----------------------------------------------------------------------------- api.rs AttrWorld refusals

#[test]
fn attr_world_preflight_and_currency_residency_refusals_hold_in_both_modes() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let (mut vm, object, _, _) = empty_vm(mode);
        let resolver = vm
            .space
            .alloc(object, "Res", None, Origin::Runtime)
            .unwrap();
        let attr = vm
            .space
            .alloc(object, "Attr", None, Origin::Runtime)
            .unwrap();

        // read_only_load_free must refuse script_context without running script.
        let r = ow_attr::eval::read_only_load_free("wave22_preflight", || {
            AttrWorld::script_context(&mut vm, resolver, attr, None)
        });
        assert!(
            matches!(r, Err(AttrError::NotYet(ref n)) if n.missing == Missing::NotPorted),
            "{mode:?}: {r:?}"
        );

        // Defined class lacking GetCurrencyOnHand reports BadData; unloaded stand-in reports NotPorted.
        let bare_cls = vm
            .space
            .classes
            .define("Test.NoCurrencyPri", None, vec![])
            .unwrap();
        let info = vm
            .space
            .alloc(bare_cls, "PRI_0", None, Origin::Runtime)
            .unwrap();
        let r_cur = AttrWorld::check_currency_write(&mut vm, info, 0, true);
        assert!(
            matches!(r_cur, Err(AttrError::BadData { .. })),
            "{mode:?}: {r_cur:?}"
        );

        // Unloaded definition handle refuses check_currency_write and query_interface_read_only with NotPorted.
        let mut t = ScriptToy::with_imports(&["Class", "Function", "ObjectProperty"]);
        let obj_e = t.class("Object", 0);
        let holder_e = t.class("Holder", obj_e);
        t.prop("Object", holder_e, "Target", 0, obj_e);
        let target_e = t.p.add_export(obj_e, "ToyUnloadedPri", vec![0u8; 4]);
        let mut body = ow_package::testkit::ints(&[0]);
        body.extend(t.p.object_tag("Target", target_e));
        body.extend_from_slice(&t.none);
        t.p.add_export(holder_e, "ToyHolderObj", body);
        let bytes = t.p.build();
        let dir = temp_dir("unloaded");
        let defs = DefStore::from_synthetic(
            &dir,
            &[("Engine.upk", bytes.as_slice())],
            IdentityPolicy::FirstInScanOrder,
            mode,
        )
        .unwrap();
        let mut vm2 = Vm::new(
            ObjectSpace::new(),
            defs,
            Rc::new(AttributeSystem::new_empty()),
            mode,
        );
        let holder_obj = vm2
            .defs
            .find(&mut vm2.space, &ObjectPath::parse("Engine.ToyHolderObj").unwrap())
            .unwrap()
            .unwrap();
        let target_prop = vm2
            .space
            .prop(vm2.space.heap.get(holder_obj).unwrap().class, "Target")
            .unwrap();
        let Value::Object(Some(unloaded_obj)) = vm2
            .space
            .read(holder_obj, PropAddr::scalar(target_prop))
            .unwrap()
            .clone()
        else {
            panic!("expected unloaded target object");
        };
        assert!(vm2.defs.is_unloaded(&vm2.space, unloaded_obj));
        let r_unready = AttrWorld::check_currency_write(&mut vm2, unloaded_obj, 0, true);
        assert!(
            matches!(r_unready, Err(AttrError::NotYet(ref n)) if n.missing == Missing::NotPorted),
            "{mode:?}: {r_unready:?}"
        );
        let iface_obj = vm2.find_class("Engine.Object").unwrap();
        let mut asking = InterfaceAsking::default();
        let r_qi = vm2.query_interface_read_only(&mut asking, unloaded_obj, iface_obj);
        assert!(
            matches!(r_qi, Err(VmError::NotYet(ref n)) if n.missing == Missing::NotPorted),
            "{mode:?}: {r_qi:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);

        // Off-only golden keys guard when needs_read is true.
        if mode == ParityMode::Off {
            let r_keys = AttrWorld::check_currency_write(&mut vm, info, 3, true);
            assert!(
                matches!(r_keys, Err(AttrError::NotYet(ref n)) if n.missing == Missing::NotPorted),
                "{r_keys:?}"
            );
        }
    }
}

// ----------------------------------------------------------------------------- interface_read_only.rs

#[test]
fn interface_read_only_preserves_refusals_and_read_only_dispatch() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let (mut vm, object, _, _) = empty_vm(mode);
        let iface = vm
            .space
            .classes
            .define("Engine.IToy", Some(object), vec![])
            .unwrap();
        let sub = vm
            .space
            .classes
            .define("Engine.Sub", Some(object), vec![])
            .unwrap();
        let child_iface = vm
            .space
            .classes
            .define("Engine.ChildToy", Some(iface), vec![])
            .unwrap();
        let plain_obj = vm.space.alloc(sub, "Sub_0", None, Origin::Runtime).unwrap();
        let impl_obj = vm
            .space
            .alloc(child_iface, "Child_0", None, Origin::Runtime)
            .unwrap();

        let before_ro_writes = vm.space.heap.committed_writes();

        // Direct class inheritance matches even with no code layer.
        assert_eq!(
            vm.plain_interface_read_only(impl_obj, iface).unwrap(),
            Some(impl_obj)
        );
        // Non-matching class with empty code layer returns LayerAbsent.
        assert!(matches!(
            vm.plain_interface_read_only(plain_obj, iface),
            Err(VmError::NotYet(n)) if matches!(n.missing, Missing::LayerAbsent(_))
        ));

        // Ordinary-only rule refuses NotPorted without running it.
        let ordinary_ran = Rc::new(Cell::new(false));
        let flag = ordinary_ran.clone();
        vm.register_interface_rule(
            sub,
            Rc::new(move |_, this, _| {
                flag.set(true);
                Ok(Some(this))
            }),
        )
        .unwrap();
        let mut asking = InterfaceAsking::default();
        assert!(matches!(
            vm.query_interface_read_only(&mut asking, plain_obj, iface),
            Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
        ));
        assert!(!ordinary_ran.get(), "ordinary rule must never run read-only");
        assert_eq!(vm.space.heap.committed_writes(), before_ro_writes);

        // Read-only rule runs cleanly, respects re-entrancy guard, and makes no writes.
        let ro_cls = vm
            .space
            .classes
            .define("Engine.ReadOnlyRule", Some(object), vec![])
            .unwrap();
        let ro_obj = vm
            .space
            .alloc(ro_cls, "RO_0", None, Origin::Runtime)
            .unwrap();
        let before_ro_writes = vm.space.heap.committed_writes();
        vm.register_read_only_interface_rule(
            ro_cls,
            Rc::new(move |vm, asking, this, target| vm.query_interface_read_only(asking, this, target)),
        )
        .unwrap();
        let mut asking = InterfaceAsking::default();
        assert_eq!(
            vm.query_interface_read_only(&mut asking, ro_obj, iface).unwrap(),
            None
        );
        assert_eq!(vm.space.heap.committed_writes(), before_ro_writes);
    }
}

// ----------------------------------------------------------------------------- census.rs

#[test]
fn census_preserves_not_ported_refusals_in_both_modes() {
    let mut t = ScriptToy::with_imports(&["Class", "Function", "IntProperty"]);
    let foo = t.class("Foo", 0);
    t.prop("Int", foo, "Count", 0, 0);
    let bytes = t.p.build();

    for mode in [ParityMode::Off, ParityMode::Reference] {
        for (script, expected_what) in [
            (
                "new foo Core.Foo\nset $foo.Count struct:Core.Foo\n",
                "the census value struct:Core.Foo: the struct Core.Foo is not loaded",
            ),
            (
                "new foo Core.Foo\nset $foo.Count f:0x1p3\n",
                "hexadecimal float text in a census value: 0x1p3",
            ),
            (
                "export e Core Foo\n",
                "the census line export Core Foo: one object for an installed export",
            ),
        ] {
            let dir = temp_dir("census");
            let defs = DefStore::from_synthetic(
                &dir,
                &[("Core.upk", bytes.as_slice())],
                IdentityPolicy::FirstInScanOrder,
                mode,
            )
            .unwrap();
            let mut vm = Vm::new(
                ObjectSpace::new(),
                defs,
                Rc::new(AttributeSystem::new_empty()),
                mode,
            );
            let err = native_census(&mut vm, script, &CensusOptions::default()).unwrap_err();
            let n = err.not_yet().unwrap_or_else(|| panic!("{mode:?} {script:?}: {err}"));
            assert_eq!(n.missing, Missing::NotPorted, "{mode:?}");
            assert_eq!(n.what, expected_what, "{mode:?}");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}
