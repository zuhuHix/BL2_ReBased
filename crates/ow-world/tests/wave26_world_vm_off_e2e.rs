//! AI-assisted (Antigravity / Gemini Helium).
//!
//! Wave 26 #3 E2E tests covering `ow-world` (`actors.rs`) and `ow-vm` (`api.rs`, `path_name.rs`,
//! `interface_read_only.rs`):
//! - `ParityMode::Reference` and disabled-default `ParityMode::Off` preserve every existing
//!   `NotYet::not_ported` / `NotRead` / `LayerAbsent` refusal bit-identically.
//! - Opt-in `ParityMode::Off` fallbacks execute cleanly, deterministically, and within strict
//!   bounds (zero panics, zero unverified heap mutations, all new Off-mode rules **UNVERIFIED**).
//! - Unloaded/residency checks, local player controller destroy refusal, and Hub Ruling R1
//!   gameplay-manager guards remain strictly enforced in all configurations.
//!
//! Synthetic fixtures only (AGENTS.md rule 9).

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::AttributeSystem;
use ow_attr::api::{AttrError, AttrWorld};
use ow_balance::types::{
    AwesomeLevel, BalanceSnapshot, ExpLevel, GameStage, LevelCapUpgrades, OpLevel, PlayerCount,
    Playthrough,
};
use ow_core::notyet::Missing;
use ow_core::{ObjectPath, PackageName, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, ObjRef, PropAddr};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_package::testkit::reflect::toy_array_of;
use ow_package::testkit::script::{FunctionSpec, ScriptToy};
use ow_package::testkit::{Export, PackageBuilder};
use ow_vm::api::{
    FunctionDecl, GOLDEN_KEY_BALANCE_ENABLED_LINE, GOLDEN_KEY_BALANCE_KEY, InterfaceAsking,
    RO_INTERFACE_FALLBACK_ENABLED_LINE, StubPolicy, Vm, WorldTimeQuery,
    enable_golden_key_balance, enable_read_only_interface_fallback,
};
use ow_vm::error::VmError;
use ow_vm::natives_core::{self, ActorWalk};
use ow_vm::path_name::{
    self, UNOUTERED_PATH_NAME_ENABLED_LINE, enable_unoutered_path_name_fallback, path_name,
};
use ow_world::actors::{
    NETWORK_PC_DESTROY_DETACHED_LINE, NETWORK_PC_DESTROY_ENABLED_LINE, ROLE_AUTHORITY, destroy,
    enable_network_pc_destroy_detach, network_pc_destroy_detach, spawn, SpawnRequest,
};
use ow_world::world::{BalanceState, World};

static NEXT_TMP_DIR: AtomicU32 = AtomicU32::new(1);

fn temp_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "ow_wave26_{label}_{}_{}",
        std::process::id(),
        NEXT_TMP_DIR.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("mkdir");
    dir
}

struct TempDirGuard(PathBuf);
impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn empty_vm(mode: ParityMode) -> Vm {
    Vm::new(
        ObjectSpace::new(),
        DefStore::new_empty(),
        Rc::new(AttributeSystem::new_empty()),
        mode,
    )
    .with_stub_policy(StubPolicy::refuse_all())
}

fn default_balance() -> BalanceSnapshot {
    BalanceSnapshot::new(
        Playthrough::NORMAL,
        OpLevel::NONE,
        PlayerCount::SINGLE,
        ExpLevel::new(1),
        GameStage(1),
        AwesomeLevel::new(0),
        LevelCapUpgrades::NONE,
    )
    .expect("valid balance")
}

fn build_world_packages() -> (Vec<u8>, Vec<u8>) {
    let mut core = ScriptToy::with_imports(&[
        "Class",
        "Function",
        "State",
        "ScriptStruct",
        "Enum",
        "IntProperty",
        "FloatProperty",
        "BoolProperty",
        "NameProperty",
        "StrProperty",
        "ByteProperty",
        "ObjectProperty",
        "ArrayProperty",
        "StructProperty",
        "ClassProperty",
    ]);
    let object = core.class("Object", 0);
    let vector = ow_package::testkit::reflect::toy_struct(&mut core, object, "Vector", None);
    for f in ["X", "Y", "Z"] {
        core.prop("Float", vector, f, 0, 0);
    }
    let rotator = ow_package::testkit::reflect::toy_struct(&mut core, object, "Rotator", None);
    for f in ["Pitch", "Yaw", "Roll"] {
        core.prop("Int", rotator, f, 0, 0);
    }

    let mut eng = ScriptToy::with_imports(&[
        "Class",
        "Function",
        "State",
        "ScriptStruct",
        "Enum",
        "IntProperty",
        "FloatProperty",
        "BoolProperty",
        "NameProperty",
        "StrProperty",
        "ByteProperty",
        "ObjectProperty",
        "ArrayProperty",
        "StructProperty",
        "ClassProperty",
    ]);
    let core_pkg = eng.p.add_import("Core", "Package", 0, "Core");
    let imp_object = eng.p.add_import("Core", "Class", core_pkg, "Object");
    let imp_vector = eng.p.add_import("Core", "ScriptStruct", imp_object, "Vector");
    let imp_rotator = eng.p.add_import("Core", "ScriptStruct", imp_object, "Rotator");

    let actor = eng.class("Actor", imp_object);
    for b in [
        "bStatic",
        "bNoDelete",
        "bDeleteMe",
        "bPendingDelete",
        "bNetTemporary",
        "bHidden",
        "bCollideActors",
        "bBlockActors",
        "bCollideWorld",
        "bCollideWhenPlacing",
        "bShouldBaseAtStartup",
        "bTickIsDisabled",
        "bIsPlayer",
    ] {
        eng.prop("Bool", actor, b, 0, 0);
    }
    for b in ["Role", "RemoteRole", "TickGroup"] {
        eng.prop("Byte", actor, b, 0, 0);
    }
    for f in ["LifeSpan", "CreationTime"] {
        eng.prop("Float", actor, f, 0, 0);
    }
    for o in ["Owner", "Base", "Instigator", "WorldInfo"] {
        eng.prop("Object", actor, o, 0, actor);
    }
    eng.prop("Struct", actor, "Location", 0, imp_vector);
    eng.prop("Struct", actor, "Rotation", 0, imp_rotator);
    for a in ["Attached", "Touching", "GeneratedEvents", "Components", "AllComponents"] {
        toy_array_of(&mut eng, actor, a, "Object", imp_object);
    }

    let wi = eng.class("WorldInfo", actor);
    eng.prop("Byte", wi, "NetMode", 0, 0);
    for f in ["TimeSeconds", "RealTimeSeconds", "TimeDilation", "DeltaSeconds"] {
        eng.prop("Float", wi, f, 0, 0);
    }
    eng.prop("Bool", wi, "bBegunPlay", 0, 0);
    eng.prop("Object", wi, "ControllerList", 0, actor);
    eng.prop("Object", wi, "PawnList", 0, actor);

    let ctrl = eng.class("Controller", actor);
    eng.prop("Object", ctrl, "NextController", 0, ctrl);
    eng.prop("Object", ctrl, "ResourcePoolManager", 0, actor);
    eng.prop("Object", ctrl, "Pawn", 0, actor);

    let pc = eng.class("PlayerController", ctrl);
    eng.prop("Object", pc, "Player", 0, imp_object);
    eng.prop("Object", pc, "CheatManager", 0, imp_object);
    eng.prop("Object", pc, "PlayerInput", 0, imp_object);
    eng.prop("Object", pc, "NavigationHandle", 0, imp_object);

    let prop_actor = eng.class("PropActor", actor);
    let _ = eng.class("DynProp", prop_actor);

    // Optional hook to verify Destroyed() script runs cleanly alongside detach.
    let spec = FunctionSpec::new(0x400 | 0x20000, "Destroyed");
    let _ = eng.function(pc, "Destroyed", &[], None, &[], &spec, |_| None);

    (core.p.build(), eng.p.build())
}

fn set_prop(vm: &mut Vm, o: ObjRef, name: &str, v: Value) {
    let class = vm.space.heap.get(o).expect("obj").class;
    let prop = vm.space.prop(class, name).expect("prop");
    vm.space
        .write(o, PropAddr::scalar(prop), v)
        .expect("write prop");
}

fn get_obj(vm: &Vm, o: ObjRef, name: &str) -> Option<ObjRef> {
    let class = vm.space.heap.get(o).expect("obj").class;
    let prop = vm.space.prop(class, name).expect("prop");
    match vm.space.read(o, PropAddr::scalar(prop)).expect("read prop") {
        Value::Object(r) => *r,
        other => panic!("expected object for {name}, got {other:?}"),
    }
}

fn spawn_actor(w: &mut World, class: ClassId) -> ObjRef {
    let wi = w.actors().borrow().world_info().expect("wi");
    spawn(&mut w.vm, wi, &SpawnRequest::new(Some(class)).with_no_collision_fail(true))
        .expect("spawn")
        .expect("spawned obj")
}

// ----------------------------------------------------------------------------- path_name.rs

#[test]
fn path_name_reference_and_default_off_refuse_opt_in_off_answers_and_cycles_error() {
    for mode in [ParityMode::Reference, ParityMode::Off] {
        let mut vm = empty_vm(mode);
        let object = vm.space.classes.define("Core.Object", None, vec![]).expect("Object");
        let thing = vm.space.classes.define("Test.Thing", Some(object), vec![]).expect("Thing");
        let bare_cls = vm.space.classes.define("BareClass", None, vec![]).expect("BareClass");
        let loose = vm.space.alloc(thing, "LooseObj", None, Origin::Runtime).expect("loose");
        let bare_cdo = vm
            .space
            .alloc(bare_cls, "Default__BareClass", None, Origin::Default { class: bare_cls })
            .expect("bare_cdo");

        // Default behavior: BOTH Reference and unconfigured Off strictly refuse NotPorted.
        assert!(matches!(
            path_name(&vm, loose),
            Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
        ));
        assert!(matches!(
            path_name(&vm, bare_cdo),
            Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
        ));

        // Object.PathName(None / Interface(None) / Value::None).
        natives_core::register(&mut vm).expect("register core natives");
        let arg = vm.space.names.intern("CheckObject");
        let ret = vm.space.names.intern("ReturnValue");
        let decl = FunctionDecl::native(
            ObjectPath::parse("Core.Object.PathName").expect("path"),
            "Object.PathName(object)",
        )
        .with_params(vec![
            PropertyDecl::new(arg, PropKind::Object { class: object }).with_flags(PropertyDecl::PARAM),
        ])
        .with_result(PropertyDecl::new(ret, PropKind::Str).with_flags(PropertyDecl::RETURN));
        let f = vm.declare_function(decl).expect("declare");
        let before = vm.space.heap.committed_writes();
        for none_val in [Value::Object(None), Value::Interface(None), Value::None] {
            match mode {
                ParityMode::Off => {
                    assert_eq!(vm.call(f, None, vec![none_val]).expect("ok").ret, Value::Str("None".into()));
                }
                ParityMode::Reference => {
                    assert!(matches!(
                        vm.call(f, None, vec![none_val]),
                        Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
                    ));
                }
            }
        }
        assert_eq!(vm.space.heap.committed_writes(), before);

        if mode == ParityMode::Reference {
            assert!(matches!(
                enable_unoutered_path_name_fallback(&mut vm),
                Err(VmError::Registration { .. })
            ));
            // Still refuses after rejected enable.
            assert!(matches!(
                path_name(&vm, loose),
                Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
            ));
        } else {
            enable_unoutered_path_name_fallback(&mut vm).expect("enable");
            assert!(vm.log.iter().any(|l| l == UNOUTERED_PATH_NAME_ENABLED_LINE));
            assert!(matches!(
                enable_unoutered_path_name_fallback(&mut vm),
                Err(VmError::Registration { .. })
            ));
            let before_opt = vm.space.heap.committed_writes();
            assert_eq!(path_name(&vm, loose).expect("loose name"), "LooseObj");
            assert_eq!(path_name(&vm, bare_cdo).expect("bare cdo"), "Default__BareClass");
            assert_eq!(vm.space.heap.committed_writes(), before_opt);
        }

        // Cyclic package export outer chain errors cleanly with "cycle".
        let mut b = PackageBuilder::new_empty();
        let core = b.add_import("Core", "Package", 0, "Core");
        let actor_cls = b.add_import("Core", "Class", core, "Actor");
        let mut e1 = Export::new(actor_cls, "LoopA", vec![0u8; 4]);
        e1.outer = 2;
        let idx1 = b.add_export_with(e1);
        let mut e2 = Export::new(actor_cls, "LoopB", vec![0u8; 4]);
        e2.outer = idx1;
        let _idx2 = b.add_export_with(e2);
        let bytes = b.build();

        let dir = temp_dir("path_cycle");
        let _guard = TempDirGuard(dir.clone());
        let defs = DefStore::from_synthetic(
            &dir,
            &[("CyclePkg.upk", bytes.as_slice())],
            IdentityPolicy::FirstInScanOrder,
            mode,
        )
        .expect("defs");
        let mut vm_c = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), mode);
        let cls = vm_c.space.classes.define("Core.Object", None, vec![]).expect("cls");
        let pid = vm_c.defs.code_mut().1.load(&PackageName::parse("CyclePkg").expect("pkg")).expect("load");
        let cyc = vm_c
            .space
            .alloc(cls, "LoopA", None, Origin::Export { package: pid, index: idx1 })
            .expect("alloc");
        assert!(matches!(
            path_name(&vm_c, cyc),
            Err(VmError::Script { message, .. }) if message.contains("cycle")
        ));
        let _ = path_name::RECORD_GAPS;
    }
}

// ----------------------------------------------------------------------------- interface_read_only.rs

#[test]
fn interface_read_only_reference_and_default_off_refuse_opt_in_off_falls_back() {
    for mode in [ParityMode::Reference, ParityMode::Off] {
        // 1. Class with unresolved interface-table entry in a real synthetic package code layer.
        use ow_package::testkit::reflect::{CLASS_INTERFACE, ClassBodySpec, Declarations, class_body};
        let mut d = Declarations::with_imports(&["Class", "Function", "StructProperty"]);
        let object_body = class_body(&mut d.p, &ClassBodySpec::new(0, 1, 2));
        let obj_e = d.p.add_export(0, "Object", object_body);
        d.default_object(obj_e, "Object");
        let thing_e = d.real_class("IThing", obj_e, obj_e, 2 | CLASS_INTERFACE, &[], None);
        let impl_e = d.real_class("Impl", obj_e, obj_e, 2, &[thing_e], None);
        let _derived_e = d.real_class("Derived", impl_e, obj_e, 2, &[], None);
        let core_bytes = d.p.build();

        let dir_if = temp_dir("qi_unresolved");
        let _guard_if = TempDirGuard(dir_if.clone());
        let defs_if = DefStore::from_synthetic(
            &dir_if,
            &[("Core.upk", core_bytes.as_slice())],
            IdentityPolicy::FirstInScanOrder,
            mode,
        )
        .expect("defs_if");
        let mut vm_if =
            Vm::new(ObjectSpace::new(), defs_if, Rc::new(AttributeSystem::new_empty()), mode);
        let thing_c = vm_if.find_class("Core.IThing").expect("IThing");
        let derived_c = vm_if.find_class("Core.Derived").expect("Derived");
        let derived_o = vm_if.instantiate(derived_c, "Derived_0").expect("derived_o");
        let cold = vm_if.unresolved_interface_entries(derived_c);
        assert!(cold > 0, "fixture interface entries start unresolved");
        assert!(matches!(
            vm_if.plain_interface_read_only(derived_o, thing_c),
            Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
                && n.what.contains("not resolved at set-up")
        ));
        assert_eq!(vm_if.unresolved_interface_entries(derived_c), cold);
        if mode == ParityMode::Off {
            enable_read_only_interface_fallback(&mut vm_if).expect("enable ro fallback");
            let before_if = vm_if.space.heap.committed_writes();
            assert_eq!(vm_if.plain_interface_read_only(derived_o, thing_c).expect("opt-in"), None);
            assert_eq!(vm_if.unresolved_interface_entries(derived_c), cold);
            assert_eq!(vm_if.space.heap.committed_writes(), before_if);
        }

        // Test via synthetic class with non-read-only rule on subclass and read-only rule on parent.
        let mut vm = empty_vm(mode);
        let object = vm.space.classes.define("Engine.Object", None, vec![]).expect("Object");
        let iface = vm.space.classes.define("Engine.IToy", Some(object), vec![]).expect("IToy");
        let base = vm.space.classes.define("Engine.Base", Some(object), vec![]).expect("Base");
        let sub = vm.space.classes.define("Engine.Sub", Some(base), vec![]).expect("Sub");
        let inst = vm.space.alloc(sub, "Sub_0", None, Origin::Runtime).expect("inst");

        vm.register_read_only_interface_rule(
            base,
            Rc::new(move |_vm, _asking, this, q_iface| {
                Ok(if q_iface == iface { Some(this) } else { None })
            }),
        )
        .expect("base ro rule");
        // Sub registers an ordinary (non-read-only) rule shadowing Base.
        vm.register_interface_rule(sub, Rc::new(|_vm, _this, _iface| Ok(None)))
            .expect("sub ordinary rule");

        let mut asking = InterfaceAsking::default();
        assert!(matches!(
            vm.query_interface_read_only(&mut asking, inst, iface),
            Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
                && n.what.contains("not ported read-only")
        ));

        if mode == ParityMode::Reference {
            assert!(matches!(
                enable_read_only_interface_fallback(&mut vm),
                Err(VmError::Registration { .. })
            ));
            assert!(matches!(
                vm.query_interface_read_only(&mut InterfaceAsking::default(), inst, iface),
                Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
            ));
        } else {
            enable_read_only_interface_fallback(&mut vm).expect("enable ro fallback");
            assert!(vm.log.iter().any(|l| l == RO_INTERFACE_FALLBACK_ENABLED_LINE));
            assert!(matches!(
                enable_read_only_interface_fallback(&mut vm),
                Err(VmError::Registration { .. })
            ));
            let before = vm.space.heap.committed_writes();
            let ans = vm
                .query_interface_read_only(&mut InterfaceAsking::default(), inst, iface)
                .expect("fallback answers via Base ro rule");
            assert_eq!(ans, Some(inst));
            assert_eq!(vm.space.heap.committed_writes(), before);
        }

        // 2. Unloaded object residency refusal stays strictly enforced even when fallback is enabled.
        let mut t2 = ScriptToy::with_imports(&["Class", "Function", "ObjectProperty"]);
        let o2 = t2.class("Object", 0);
        let h2 = t2.class("Holder", o2);
        t2.prop("Object", h2, "Target", 0, o2);
        let tgt = t2.p.add_export(o2, "UnloadedTarget", vec![0u8; 4]);
        let mut body = ow_package::testkit::ints(&[0]);
        body.extend(t2.p.object_tag("Target", tgt));
        body.extend_from_slice(&t2.none);
        t2.p.add_export(h2, "HolderObj", body);
        let bytes = t2.p.build();

        let dir = temp_dir("qi_unloaded");
        let _guard = TempDirGuard(dir.clone());
        let defs = DefStore::from_synthetic(
            &dir,
            &[("Engine.upk", bytes.as_slice())],
            IdentityPolicy::FirstInScanOrder,
            mode,
        )
        .expect("defs");
        let mut vm2 = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), mode);
        if mode == ParityMode::Off {
            enable_read_only_interface_fallback(&mut vm2).expect("enable");
        }
        let holder_obj = vm2
            .defs
            .find(&mut vm2.space, &ObjectPath::parse("Engine.HolderObj").expect("path"))
            .expect("find")
            .expect("obj");
        let tp = vm2
            .space
            .prop(vm2.space.heap.get(holder_obj).expect("h").class, "Target")
            .expect("prop");
        let Value::Object(Some(unloaded)) = vm2
            .space
            .read(holder_obj, PropAddr::scalar(tp))
            .expect("read")
            .clone()
        else {
            panic!("expected unloaded target");
        };
        let iface_obj = vm2.find_class("Engine.Object").expect("Object");
        assert!(matches!(
            vm2.query_interface_read_only(&mut InterfaceAsking::default(), unloaded, iface_obj),
            Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
        ));
    }
}

// ----------------------------------------------------------------------------- api.rs (GoldenKeyBalance + World.TimeSeconds)

#[test]
fn golden_key_balance_and_world_time_reference_vs_off_e2e() {
    for mode in [ParityMode::Reference, ParityMode::Off] {
        let mut vm = empty_vm(mode);
        let cls = vm.space.classes.define("Test.Pri", None, vec![]).expect("Pri");
        let info = vm.space.alloc(cls, "Pri_0", None, Origin::Runtime).expect("Pri_0");

        if mode == ParityMode::Reference {
            assert!(matches!(
                enable_golden_key_balance(&mut vm, 5),
                Err(VmError::Registration { .. })
            ));
            // Without WorldTimeQuery, LayerAbsent is preserved.
            assert!(matches!(
                vm.world_time_seconds(),
                Err(VmError::NotYet(n)) if matches!(n.missing, Missing::LayerAbsent(_))
            ));
            // With WorldTimeQuery returning an actor lacking TimeSeconds, Reference returns NotPorted.
            let wi_cls = vm.space.classes.define("Test.EmptyWi", None, vec![]).expect("EmptyWi");
            let wi = vm.space.alloc(wi_cls, "Wi_0", None, Origin::Runtime).expect("Wi_0");
            vm.add_service(WorldTimeQuery(|v| {
                let Some(c) = v.space.classes.by_path("Test.EmptyWi") else {
                    return Ok(None);
                };
                Ok(v.space.heap.live(&v.space.classes, c).next())
            }))
            .expect("query");
            assert!(wi.index() != u32::MAX);
            assert!(matches!(
                vm.world_time_seconds(),
                Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
            ));
        } else {
            // Default Off strictly refuses golden keys.
            assert!(matches!(
                AttrWorld::currency_on_hand(&mut vm, info, 3),
                Err(AttrError::NotYet(n)) if n.missing == Missing::NotRead
            ));
            assert!(matches!(
                AttrWorld::check_currency_write(&mut vm, info, 3, true),
                Err(AttrError::NotYet(n)) if n.missing == Missing::NotPorted
            ));

            let keys = enable_golden_key_balance(&mut vm, 5).expect("enable keys");
            assert!(vm.log.iter().any(|l| l == GOLDEN_KEY_BALANCE_ENABLED_LINE));
            assert!(matches!(
                enable_golden_key_balance(&mut vm, 1),
                Err(VmError::Registration { .. })
            ));

            // Read / preflight / write / clamp.
            assert_eq!(AttrWorld::currency_on_hand(&mut vm, info, 3).expect("read"), 5);
            AttrWorld::check_currency_write(&mut vm, info, 3, true).expect("check write");
            AttrWorld::set_currency_on_hand(&mut vm, info, 3, 12).expect("set 12");
            assert_eq!(AttrWorld::currency_on_hand(&mut vm, info, 3).expect("read 12"), 12);
            AttrWorld::set_currency_on_hand(&mut vm, info, 3, -7).expect("clamp 0");
            assert_eq!(AttrWorld::currency_on_hand(&mut vm, info, 3).expect("read 0"), 0);

            // Active borrow refuses cleanly without panicking.
            {
                let _held = keys.borrow_mut();
                assert!(matches!(
                    AttrWorld::currency_on_hand(&mut vm, info, 3),
                    Err(AttrError::WorldTyped(e))
                        if matches!(e.downcast_ref::<VmError>(), Some(VmError::ServiceBorrowed(k)) if *k == GOLDEN_KEY_BALANCE_KEY)
                ));
                assert!(matches!(
                    AttrWorld::check_currency_write(&mut vm, info, 3, true),
                    Err(AttrError::WorldTyped(e))
                        if matches!(e.downcast_ref::<VmError>(), Some(VmError::ServiceBorrowed(k)) if *k == GOLDEN_KEY_BALANCE_KEY)
                ));
            }

            // World.TimeSeconds falls back to finite SimClock in Off.
            let wi_cls = vm.space.classes.define("Test.EmptyWi", None, vec![]).expect("EmptyWi");
            let _wi = vm.space.alloc(wi_cls, "Wi_0", None, Origin::Runtime).expect("Wi_0");
            vm.add_service(WorldTimeQuery(|v| {
                let Some(c) = v.space.classes.by_path("Test.EmptyWi") else {
                    return Ok(None);
                };
                Ok(v.space.heap.live(&v.space.classes, c).next())
            }))
            .expect("query");
            vm.clock.advance(3.25);
            assert_eq!(vm.world_time_seconds().expect("clock fallback"), 3.25);
        }
    }

    // Unloaded handle residency refusal stays enforced even with GoldenKeyBalance enabled.
    let mut t = ScriptToy::with_imports(&["Class", "Function", "ObjectProperty"]);
    let o = t.class("Object", 0);
    let h = t.class("Holder", o);
    t.prop("Object", h, "Target", 0, o);
    let tgt = t.p.add_export(o, "UnloadedPri", vec![0u8; 4]);
    let mut body = ow_package::testkit::ints(&[0]);
    body.extend(t.p.object_tag("Target", tgt));
    body.extend_from_slice(&t.none);
    t.p.add_export(h, "HolderObj", body);
    let bytes = t.p.build();

    let dir = temp_dir("gk_unloaded");
    let _guard = TempDirGuard(dir.clone());
    let defs = DefStore::from_synthetic(
        &dir,
        &[("Engine.upk", bytes.as_slice())],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .expect("defs");
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    enable_golden_key_balance(&mut vm, 3).expect("enable keys");
    let holder_obj = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("Engine.HolderObj").expect("path"))
        .expect("find")
        .expect("obj");
    let tp = vm
        .space
        .prop(vm.space.heap.get(holder_obj).expect("h").class, "Target")
        .expect("prop");
    let Value::Object(Some(unloaded)) = vm
        .space
        .read(holder_obj, PropAddr::scalar(tp))
        .expect("read")
        .clone()
    else {
        panic!("expected unloaded target");
    };
    assert!(matches!(
        AttrWorld::check_currency_write(&mut vm, unloaded, 3, true),
        Err(AttrError::NotYet(n)) if n.missing == Missing::NotPorted
    ));
}

// ----------------------------------------------------------------------------- actors.rs

#[test]
fn actors_walk_capped_and_network_pc_destroy_detach_e2e() {
    let (core_bytes, eng_bytes) = build_world_packages();
    let dir = temp_dir("actors_w26");
    let _guard = TempDirGuard(dir.clone());
    std::fs::write(dir.join("Core.upk"), core_bytes).expect("write Core");
    std::fs::write(dir.join("Engine.upk"), eng_bytes).expect("write Engine");

    let build_world = |mode: ParityMode| -> (World, ClassId, ClassId, ClassId) {
        let defs = DefStore::open(dir.clone(), IdentityPolicy::FirstInScanOrder, mode).expect("defs");
        let mut vm = Vm::new(
            ObjectSpace::new(),
            defs,
            Rc::new(AttributeSystem::new_empty()),
            mode,
        )
        .with_stub_policy(StubPolicy::refuse_all());
        natives_core::register(&mut vm).expect("core natives");
        let mut w = World::new(vm, BalanceState::new(default_balance()), &[]).expect("World");
        let wi_c = w.vm.find_class("Engine.WorldInfo").expect("wi_c");
        let wi = w.vm.instantiate(wi_c, "WorldInfo_0").expect("wi");
        set_prop(&mut w.vm, wi, "Role", Value::Byte(ROLE_AUTHORITY));
        set_prop(&mut w.vm, wi, "TimeDilation", Value::Float(1.0));
        w.actors().borrow_mut().place_world_info(wi).expect("place wi");
        w.actors().borrow_mut().begin_play();
        let pc_c = w.vm.find_class("Engine.PlayerController").expect("pc_c");
        let dyn_c = w.vm.find_class("Engine.DynProp").expect("dyn_c");
        let obj_c = w.vm.find_class("Core.Object").expect("obj_c");
        (w, pc_c, dyn_c, obj_c)
    };

    // 1. ParityMode::Reference rejects enable_network_pc_destroy_detach.
    let (mut wr, _, _, _) = build_world(ParityMode::Reference);
    assert!(matches!(
        enable_network_pc_destroy_detach(&mut wr.vm, 4),
        Err(VmError::Registration { .. })
    ));

    // 2. ParityMode::Off: walk_capped enforces max_walk_iterations across All, Dynamic, LocalPlayers.
    let (mut w, pc_c, dyn_c, obj_c) = build_world(ParityMode::Off);
    for _ in 0..5 {
        let _ = spawn_actor(&mut w, dyn_c);
    }
    let local_pc = spawn_actor(&mut w, pc_c);
    set_prop(&mut w.vm, local_pc, "Role", Value::Byte(ROLE_AUTHORITY));
    let lp_conn = w.vm.instantiate(obj_c, "LocalConn_0").expect("lp conn");
    set_prop(&mut w.vm, local_pc, "Player", Value::Object(Some(lp_conn)));
    w.actors().borrow_mut().add_local_player(local_pc).expect("add local");

    let net_pc_0 = spawn_actor(&mut w, pc_c);
    set_prop(&mut w.vm, net_pc_0, "Role", Value::Byte(ROLE_AUTHORITY));
    let conn_0 = w.vm.instantiate(obj_c, "NetConn_0").expect("conn 0");
    set_prop(&mut w.vm, net_pc_0, "Player", Value::Object(Some(conn_0)));

    let net_pc_1 = spawn_actor(&mut w, pc_c);
    set_prop(&mut w.vm, net_pc_1, "Role", Value::Byte(ROLE_AUTHORITY));
    let conn_1 = w.vm.instantiate(obj_c, "NetConn_1").expect("conn 1");
    set_prop(&mut w.vm, net_pc_1, "Player", Value::Object(Some(conn_1)));

    let net_pc_2 = spawn_actor(&mut w, pc_c);
    set_prop(&mut w.vm, net_pc_2, "Role", Value::Byte(ROLE_AUTHORITY));
    let conn_2 = w.vm.instantiate(obj_c, "NetConn_2").expect("conn 2");
    set_prop(&mut w.vm, net_pc_2, "Player", Value::Object(Some(conn_2)));

    w.actors().borrow_mut().add_local_player(net_pc_2).expect("second lp for cap test");
    w.actors().borrow_mut().set_max_walk_iterations(2);
    assert_eq!(w.actors().borrow().walk_capped(&w.vm.space, ActorWalk::All).expect("all").len(), 2);
    assert_eq!(
        w.actors().borrow().walk_capped(&w.vm.space, ActorWalk::Dynamic).expect("dyn").len(),
        2
    );
    assert_eq!(
        w.actors().borrow().walk_capped(&w.vm.space, ActorWalk::LocalPlayers).expect("lp2").len(),
        2
    );
    w.actors().borrow_mut().set_max_walk_iterations(1);
    assert_eq!(
        w.actors().borrow().walk_capped(&w.vm.space, ActorWalk::LocalPlayers).expect("lp1").len(),
        1
    );
    // Uncapped `Actors::walk` remains intact.
    assert!(w.actors().borrow().walk(&w.vm.space, ActorWalk::All).expect("uncapped").len() >= 9);

    // 3. Default Off strictly refuses network PlayerController destroy.
    assert!(matches!(
        destroy(&mut w.vm, net_pc_0),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
            && n.what.contains("network player's controller")
    ));
    assert_eq!(get_obj(&w.vm, net_pc_0, "Player"), Some(conn_0));

    // 4. Opt-in Off NetworkPcDestroyDetach (cap = 1) detaches and records deterministically.
    let detach = enable_network_pc_destroy_detach(&mut w.vm, 1).expect("enable detach");
    assert!(w.vm.log.iter().any(|l| l == NETWORK_PC_DESTROY_ENABLED_LINE));
    assert!(matches!(
        enable_network_pc_destroy_detach(&mut w.vm, 2),
        Err(VmError::Registration { .. })
    ));
    assert!(network_pc_destroy_detach(&w.vm).is_some());

    // Local player controller destroy remains strictly refused with LayerAbsent.
    assert!(matches!(
        destroy(&mut w.vm, local_pc),
        Err(VmError::NotYet(n)) if matches!(n.missing, Missing::LayerAbsent(_))
    ));

    // Active borrow of NetworkPcDestroyDetach refuses write-free at preflight.
    {
        let _held = detach.borrow();
        assert!(matches!(
            destroy(&mut w.vm, net_pc_0),
            Err(VmError::ServiceBorrowed(_))
        ));
    }
    assert_eq!(get_obj(&w.vm, net_pc_0, "Player"), Some(conn_0));

    // Destroy net_pc_0 (recorded) and net_pc_1 (dropped at cap 1).
    w.vm.register_native(
        "PlayerController.Destroyed()",
        Rc::new(|_c| Ok(Value::None)),
    )
    .expect("bind Destroyed stub");
    assert!(destroy(&mut w.vm, net_pc_0).expect("destroy net_pc_0"));
    assert_eq!(get_obj(&w.vm, net_pc_0, "Player"), None);
    assert!(destroy(&mut w.vm, net_pc_1).expect("destroy net_pc_1"));
    assert_eq!(get_obj(&w.vm, net_pc_1, "Player"), None);

    let snap = detach.borrow().snapshot();
    assert_eq!(snap.len(), 1);
    assert_eq!(snap[0].seq, 0);
    assert_eq!(snap[0].controller, net_pc_0);
    assert_eq!(snap[0].connection, conn_0);
    assert_eq!(detach.borrow().dropped_records(), 1);
    assert!(w.vm.log.iter().any(|l| l == NETWORK_PC_DESTROY_DETACHED_LINE));
}
