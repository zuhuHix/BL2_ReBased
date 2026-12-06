//! `BalancedActorAttributeContextResolver` over a synthetic `Engine.upk` (AGENTS.md rule 9: invented classes; only
//! the interface's name, `IBalancedActor`, is the engine's, as the resolver looks it up). Lane FIX-ATTR-CONTEXTS,
//! decision 2026-11-16-49. A child of the context-resolver tests, so it walks chains through their scene.

use ow_core::ParityMode;
use ow_defs::identity::IdentityPolicy;
use ow_package::testkit::reflect::{CLASS_INTERFACE, ClassBodySpec, Declarations, class_body};

use super::*;

const RESOLVER: &str = "Engine.BalancedActorAttributeContextResolver";

/// An invented `Engine.upk`: a base class; `IBalancedActor` and `IBalancedActorChild` (derived from it), both
/// interfaces, when `with_interface`; `TestBalanced` naming `IBalancedActor` in its table, `TestBalancedChild`
/// inheriting it, `TestChildImplementer` naming the derived interface only, and `TestPlain` naming nothing.
fn engine_package(with_interface: bool) -> Vec<u8> {
    let mut d = Declarations::with_imports(&["Class", "Function", "StructProperty"]);
    let base_body = class_body(&mut d.p, &ClassBodySpec::new(0, 1, 2));
    let base = d.p.add_export(0, "TestBase", base_body);
    d.default_object(base, "TestBase");
    if with_interface {
        let iface = d.real_class("IBalancedActor", base, base, 2 | CLASS_INTERFACE, &[], None);
        let child = d.real_class(
            "IBalancedActorChild",
            iface,
            base,
            2 | CLASS_INTERFACE,
            &[],
            None,
        );
        let balanced = d.real_class("TestBalanced", base, base, 2, &[iface], None);
        d.real_class("TestBalancedChild", balanced, base, 2, &[], None);
        d.real_class("TestChildImplementer", base, base, 2, &[child], None);
    }
    d.real_class("TestPlain", base, base, 2, &[], None);
    d.build()
}

/// The scene with a store over [`engine_package`] in `mode`, in a fresh temporary folder (removed by the caller).
fn scene_with_store(
    mode: ParityMode,
    with_interface: bool,
    tag: &str,
) -> (Scene, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!(
        "ow-attr-balanced-{}-{tag}-{mode:?}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let package = engine_package(with_interface);
    let defs = DefStore::from_synthetic(
        &dir,
        &[("Engine.upk", package.as_slice())],
        IdentityPolicy::FirstInScanOrder,
        mode,
    )
    .unwrap();
    let mut s = scene();
    s.w.defs = Some(defs);
    (s, dir)
}

/// An object of the store's class `Engine.<name>`.
fn package_object(s: &mut Scene, name: &str) -> ObjRef {
    let class =
        s.w.defs
            .as_mut()
            .unwrap()
            .class_id(&mut s.w.space, &format!("Engine.{name}"))
            .unwrap();
    s.w.obj(class, name)
}

#[test]
fn balanced_actor_is_the_source_when_its_class_implements_the_interface_in_both_modes() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let (mut s, dir) = scene_with_store(mode, true, "implements");
        let r = registered(&mut s, RESOLVER, vec![]);
        let balanced = package_object(&mut s, "TestBalanced");
        let inherited = package_object(&mut s, "TestBalancedChild");
        let derived = package_object(&mut s, "TestChildImplementer");
        let plain = package_object(&mut s, "TestPlain");
        three_rules(&mut s, r, balanced, balanced, Some(plain));
        // A super class's table counts, and so does an interface derived from IBalancedActor.
        for o in [inherited, derived] {
            assert_eq!(
                walk(&s.sys, &[Some(r)], Some(o), &mut s.w),
                Ok(Some(o)),
                "{mode:?}"
            );
        }
        // A None source is None, and the chain ends there.
        assert_eq!(walk(&s.sys, &[Some(r)], None, &mut s.w), Ok(None));
        let chain = [Some(r), Some(s.no_context)];
        assert_eq!(walk(&s.sys, &chain, None, &mut s.w), Ok(None));
        // A class with no package export behind it implements nothing (as `Vm::implements` answers).
        let player = s.player;
        assert_eq!(walk(&s.sys, &[Some(r)], Some(player), &mut s.w), Ok(None));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn balanced_actor_without_the_interface_class_has_no_implementer_in_both_modes() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let (mut s, dir) = scene_with_store(mode, false, "nointerface");
        let r = registered(&mut s, RESOLVER, vec![]);
        let plain = package_object(&mut s, "TestPlain");
        assert_eq!(
            walk(&s.sys, &[Some(r)], Some(plain), &mut s.w),
            Ok(None),
            "{mode:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// The no-store case has no mode (a world's mode is its store's); genuine native-only stand-ins and missing-package
/// stand-ins run in both.
#[test]
fn balanced_actor_needs_the_store_and_distinguishes_native_stand_ins() {
    // No store: the interface tables cannot be read.
    let mut s = scene();
    let r = registered(&mut s, RESOLVER, vec![]);
    let player = s.player;
    assert_eq!(
        missing(walk(&s.sys, &[Some(r)], Some(player), &mut s.w)),
        Missing::LayerAbsent("ow-defs")
    );
    assert_eq!(walk(&s.sys, &[Some(r)], None, &mut s.w), Ok(None));
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let (mut s, dir) = scene_with_store(mode, true, "standin");
        let r = registered(&mut s, RESOLVER, vec![]);
        // Genuine native-only stand-in in an indexed package (Engine.upk is present, class not exported): answers None.
        let native =
            s.w.space
                .classes
                .define("Engine.NativeOnlyBalancedThing", None, vec![])
                .unwrap();
        s.w.space.classes.mark_native(native).unwrap();
        let odd = s.w.obj(native, "Odd");
        assert_eq!(
            walk(&s.sys, &[Some(r)], Some(odd), &mut s.w),
            Ok(None),
            "{mode:?}"
        );
        // Stand-in whose package is omitted from the partial synthetic store: LayerAbsent("ow-defs"), not NotRead.
        let missing_pkg_native =
            s.w.space
                .classes
                .define("WillowGame.MissingPkgStandIn", None, vec![])
                .unwrap();
        s.w.space.classes.mark_native(missing_pkg_native).unwrap();
        let odd_missing = s.w.obj(missing_pkg_native, "OddMissing");
        assert_eq!(
            missing(walk(&s.sys, &[Some(r)], Some(odd_missing), &mut s.w)),
            Missing::LayerAbsent("ow-defs"),
            "{mode:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// `BalancedActorAttributeContextResolver` dispatches virtual `Object.QueryInterface(Engine.IBalancedActor)`,
/// delegating from `Controller` -> `Pawn`, `ActorComponent` -> `Owner`, and guarding cycles.
#[test]
fn balanced_actor_delegates_via_query_interface_and_guards_cycles() {
    let dir = std::env::temp_dir().join(format!(
        "ow-attr-balanced-{}-delegate",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let package = engine_package(true);
    let mut defs = DefStore::from_synthetic(
        &dir,
        &[("Engine.upk", package.as_slice())],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut space = ObjectSpace::new();
    let base = defs.class_id(&mut space, "Engine.TestBase").unwrap();
    let balanced_cls = defs.class_id(&mut space, "Engine.TestBalanced").unwrap();
    let plain_cls = defs.class_id(&mut space, "Engine.TestPlain").unwrap();
    let pawn_prop = ow_object::layout::PropertyDecl::new(
        space.names.intern("Pawn"),
        ow_object::layout::PropKind::Object { class: base },
    );
    let pri_prop = ow_object::layout::PropertyDecl::new(
        space.names.intern("PlayerReplicationInfo"),
        ow_object::layout::PropKind::Object { class: base },
    );
    let ctrl_cls = space
        .classes
        .define("Engine.Controller", Some(base), vec![pawn_prop, pri_prop])
        .unwrap();
    let my_pawn_prop_mind = ow_object::layout::PropertyDecl::new(
        space.names.intern("MyWillowPawn"),
        ow_object::layout::PropKind::Object { class: base },
    );
    let mind_cls = space
        .classes
        .define("WillowGame.WillowMind", Some(ctrl_cls), vec![my_pawn_prop_mind])
        .unwrap();
    let my_pawn_prop_wpc = ow_object::layout::PropertyDecl::new(
        space.names.intern("MyWillowPawn"),
        ow_object::layout::PropKind::Object { class: base },
    );
    let wpc_cls = space
        .classes
        .define("WillowGame.WillowPlayerController", Some(ctrl_cls), vec![my_pawn_prop_wpc])
        .unwrap();
    let wpc_sub_cls = space
        .classes
        .define("WillowGame.TestSubPlayerController", Some(wpc_cls), vec![])
        .unwrap();
    let owner_prop = ow_object::layout::PropertyDecl::new(
        space.names.intern("Owner"),
        ow_object::layout::PropKind::Object { class: base },
    );
    let comp_cls = space
        .classes
        .define("Engine.ActorComponent", Some(base), vec![owner_prop])
        .unwrap();
    let ctrl_ref_prop = ow_object::layout::PropertyDecl::new(
        space.names.intern("Controller"),
        ow_object::layout::PropKind::Object { class: base },
    );
    let pawn_cls = space
        .classes
        .define("Engine.Pawn", Some(base), vec![ctrl_ref_prop])
        .unwrap();
    let resolver_cls = space
        .classes
        .define("Engine.BalancedActorAttributeContextResolver", Some(base), vec![])
        .unwrap();

    let balanced_pawn = space.alloc(balanced_cls, "BalancedPawn", None, Origin::Runtime).unwrap();
    let plain = space.alloc(plain_cls, "Plain", None, Origin::Runtime).unwrap();
    let ctrl = space.alloc(ctrl_cls, "Ctrl", None, Origin::Runtime).unwrap();
    let mind = space.alloc(mind_cls, "Mind", None, Origin::Runtime).unwrap();
    let wpc = space.alloc(wpc_cls, "Wpc", None, Origin::Runtime).unwrap();
    let wpc_sub = space.alloc(wpc_sub_cls, "WpcSub", None, Origin::Runtime).unwrap();
    let unloaded_pri = space
        .alloc_stand_in(ctrl_cls, "UnloadedPri", Origin::Resource { package: 0, index: 1 })
        .unwrap();
    let comp = space.alloc(comp_cls, "Comp", None, Origin::Runtime).unwrap();
    let plain_pawn = space.alloc(pawn_cls, "PlainPawn", None, Origin::Runtime).unwrap();
    let r = space.alloc(resolver_cls, "Res", None, Origin::Runtime).unwrap();

    let set = |sp: &mut ObjectSpace, o: ObjRef, name: &str, v: Value| {
        let c = sp.heap.get(o).unwrap().class;
        let p = sp.prop(c, name).unwrap();
        sp.write(o, p.into(), v).unwrap();
    };
    set(&mut space, ctrl, "Pawn", Value::Object(Some(balanced_pawn)));
    set(&mut space, comp, "Owner", Value::Object(Some(balanced_pawn)));

    let chain_prop = ow_object::layout::PropertyDecl::new(
        space.names.intern("ContextResolverChain"),
        ow_object::layout::PropKind::Array(Box::new(ow_object::layout::PropKind::Object { class: base })),
    );
    let attr_cls = space
        .classes
        .define("Test.Attr", Some(base), vec![chain_prop])
        .unwrap();
    let attr = space.alloc(attr_cls, "Attr", None, Origin::Runtime).unwrap();
    let mut w = World {
        space,
        defs: Some(defs),
        globals: None,
        attr,
        game_info: None,
        queries: Vec::new(),
        slots: GlobalSlots::default(),
        scripts: Vec::new(),
        script_calls: Vec::new(),
    };
    let sys = AttributeSystem::standard().unwrap();

    // Controller -> Pawn -> balanced implementer (both mutable resolve and resolve_read_only match).
    assert_eq!(walk(&sys, &[Some(r)], Some(ctrl), &mut w), Ok(Some(balanced_pawn)));
    struct RoWorld<'a>(&'a ObjectSpace, Option<&'a DefStore>);
    impl crate::api::ReadOnlyAttrWorld for RoWorld<'_> {
        fn space(&self) -> &ObjectSpace {
            self.0
        }
        fn defs(&self) -> Option<&DefStore> {
            self.1
        }
        fn globals(&self) -> Result<ObjRef, AttrError> {
            Err(AttrError::World("no globals".into()))
        }
        fn game_info(&self) -> Result<Option<ObjRef>, AttrError> {
            Ok(None)
        }
        fn engine_query(&self, _q: crate::api::EngineQuery, _source: ObjRef) -> Result<Option<ObjRef>, AttrError> {
            Ok(None)
        }
    }
    {
        let ro = RoWorld(&w.space, w.defs.as_ref());
        use crate::api::ContextResolver;
        assert_eq!(
            BalancedActor.resolve_read_only(&sys, r, attr, Some(ctrl), &ro),
            Ok(Some(balanced_pawn)),
            "resolve_read_only must match resolve() on Controller -> Pawn QueryInterface delegation"
        );
        assert_eq!(
            BalancedActor.resolve_read_only(&sys, r, attr, Some(comp), &ro),
            Ok(Some(balanced_pawn)),
            "resolve_read_only must match resolve() on ActorComponent -> Owner QueryInterface delegation"
        );
    }
    // ActorComponent -> Owner -> balanced implementer.
    assert_eq!(walk(&sys, &[Some(r)], Some(comp), &mut w), Ok(Some(balanced_pawn)));

    // Controller with Pawn == None does NOT consult PlayerReplicationInfo (even if PRI implements IBalancedActor
    // or is an unloaded stand-in).
    set(&mut w.space, ctrl, "Pawn", Value::Object(None));
    set(&mut w.space, ctrl, "PlayerReplicationInfo", Value::Object(Some(balanced_pawn)));
    assert_eq!(walk(&sys, &[Some(r)], Some(ctrl), &mut w), Ok(None));
    {
        let ro = RoWorld(&w.space, w.defs.as_ref());
        use crate::api::ContextResolver;
        assert_eq!(BalancedActor.resolve_read_only(&sys, r, attr, Some(ctrl), &ro), Ok(None));
    }
    set(&mut w.space, ctrl, "PlayerReplicationInfo", Value::Object(Some(unloaded_pri)));
    assert_eq!(walk(&sys, &[Some(r)], Some(ctrl), &mut w), Ok(None));
    {
        let ro = RoWorld(&w.space, w.defs.as_ref());
        use crate::api::ContextResolver;
        assert_eq!(BalancedActor.resolve_read_only(&sys, r, attr, Some(ctrl), &ro), Ok(None));
    }

    // Controller with Pawn == Some(plain_pawn) that declines DOES consult PlayerReplicationInfo.
    set(&mut w.space, ctrl, "Pawn", Value::Object(Some(plain_pawn)));
    set(&mut w.space, ctrl, "PlayerReplicationInfo", Value::Object(Some(balanced_pawn)));
    assert_eq!(walk(&sys, &[Some(r)], Some(ctrl), &mut w), Ok(Some(balanced_pawn)));
    {
        let ro = RoWorld(&w.space, w.defs.as_ref());
        use crate::api::ContextResolver;
        assert_eq!(
            BalancedActor.resolve_read_only(&sys, r, attr, Some(ctrl), &ro),
            Ok(Some(balanced_pawn))
        );
    }

    // WillowMind, WillowPlayerController, and subclasses read MyWillowPawn (not Pawn) and apply the same PRI gate.
    for willow_ctrl in [mind, wpc, wpc_sub] {
        // MyWillowPawn == Some(balanced_pawn), Pawn == None -> resolves balanced_pawn.
        set(&mut w.space, willow_ctrl, "Pawn", Value::Object(None));
        set(&mut w.space, willow_ctrl, "MyWillowPawn", Value::Object(Some(balanced_pawn)));
        set(&mut w.space, willow_ctrl, "PlayerReplicationInfo", Value::Object(None));
        assert_eq!(walk(&sys, &[Some(r)], Some(willow_ctrl), &mut w), Ok(Some(balanced_pawn)));
        {
            let ro = RoWorld(&w.space, w.defs.as_ref());
            use crate::api::ContextResolver;
            assert_eq!(
                BalancedActor.resolve_read_only(&sys, r, attr, Some(willow_ctrl), &ro),
                Ok(Some(balanced_pawn))
            );
        }

        // MyWillowPawn == None, Pawn == Some(balanced_pawn), PRI == Some(balanced_pawn) -> Ok(None) (ignores Pawn and PRI).
        set(&mut w.space, willow_ctrl, "Pawn", Value::Object(Some(balanced_pawn)));
        set(&mut w.space, willow_ctrl, "MyWillowPawn", Value::Object(None));
        set(&mut w.space, willow_ctrl, "PlayerReplicationInfo", Value::Object(Some(balanced_pawn)));
        assert_eq!(walk(&sys, &[Some(r)], Some(willow_ctrl), &mut w), Ok(None));
        {
            let ro = RoWorld(&w.space, w.defs.as_ref());
            use crate::api::ContextResolver;
            assert_eq!(BalancedActor.resolve_read_only(&sys, r, attr, Some(willow_ctrl), &ro), Ok(None));
        }

        // MyWillowPawn == Some(plain_pawn) (declines), PRI == Some(balanced_pawn) -> delegates to PRI.
        set(&mut w.space, willow_ctrl, "MyWillowPawn", Value::Object(Some(plain_pawn)));
        assert_eq!(walk(&sys, &[Some(r)], Some(willow_ctrl), &mut w), Ok(Some(balanced_pawn)));
        {
            let ro = RoWorld(&w.space, w.defs.as_ref());
            use crate::api::ContextResolver;
            assert_eq!(
                BalancedActor.resolve_read_only(&sys, r, attr, Some(willow_ctrl), &ro),
                Ok(Some(balanced_pawn))
            );
        }
    }

    // Cyclic Controller <-> Pawn without IBalancedActor terminates cleanly with None.
    set(&mut w.space, ctrl, "Pawn", Value::Object(Some(plain_pawn)));
    set(&mut w.space, ctrl, "PlayerReplicationInfo", Value::Object(Some(plain)));
    set(&mut w.space, plain_pawn, "Controller", Value::Object(Some(ctrl)));
    assert_eq!(walk(&sys, &[Some(r)], Some(ctrl), &mut w), Ok(None));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_interface_path_is_the_one_read_from_the_packages() {
    assert_eq!(BALANCED_ACTOR_INTERFACE, "Engine.IBalancedActor");
}

/// Regression: inside a `load_free` scope, `implements_interface` must NOT call `CodeIndex::implements` (which
/// lazily resolves uncached interface-table entries); an unresolved interface-table entry refuses `NotRead` and
/// stays unresolved afterwards.
#[test]
fn load_free_balanced_actor_refuses_uncached_interface_entry_without_resolving() {
    let (mut s, dir) = scene_with_store(ParityMode::Off, true, "load-free-uncached");
    let r = registered(&mut s, RESOLVER, vec![]);
    let _iface_obj = package_object(&mut s, "IBalancedActor");
    let balanced = package_object(&mut s, "TestBalanced");
    let balanced_cls = s.w.space.heap.get(balanced).unwrap().class;
    let iface_cls = s.w.space.classes.by_path(BALANCED_ACTOR_INTERFACE).unwrap();
    let (balanced_k, iface_k) = {
        let code = s.w.defs.as_ref().unwrap().code();
        (code.key_of(balanced_cls).unwrap(), code.key_of(iface_cls).unwrap())
    };
    assert!(
        s.w.defs
            .as_ref()
            .unwrap()
            .code()
            .implements_resolved_chain(balanced_k, iface_k)
            .is_err(),
        "TestBalanced interface table must start unresolved"
    );

    let loads_before = s.w.defs.as_ref().unwrap().load_transitions();
    let res = crate::eval::load_free("test", || walk(&s.sys, &[Some(r)], Some(balanced), &mut s.w));
    assert_eq!(missing(res), Missing::NotRead);
    assert_eq!(s.w.defs.as_ref().unwrap().load_transitions(), loads_before);
    assert!(
        s.w.defs
            .as_ref()
            .unwrap()
            .code()
            .implements_resolved_chain(balanced_k, iface_k)
            .is_err(),
        "load_free refusal must leave uncached interface-table entry unresolved"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
