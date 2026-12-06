//! The inventory resolvers' Off rules over synthetic `WillowGame` hierarchies (AGENTS.md rule 9: invented objects;
//! only the class and field names are the game's, as the resolver looks them up). Started by lane
//! IMPL-INVENTORY-CONTEXT (decision 2026-11-19-67) and closed by lane IMPL-ATTR-RESOLVER-GAPS from
//! NATIVE_ATTR_RESOLVER_GAPS.md section 2. A child of the context-resolver tests, so it walks chains through their
//! scene.

use ow_core::ParityMode;
use ow_defs::identity::IdentityPolicy;
use ow_object::ids::PropAddr;
use ow_object::layout::PropertyDecl;
use ow_package::testkit::reflect::{CLASS_INTERFACE, ClassBodySpec, Declarations, class_body};

use super::*;

const EQUIPPED: &str = "WillowGame.EquippedInventoryAttributeContextResolver";
const INVENTORY: &str = "WillowGame.InventoryAttributeContextResolver";

/// An invented `WillowGame.upk`: a base class; `WillowEquipAbleItem` and `TestEquipChild` below it; `TestPlain`
/// naming nothing.
fn willow_package(with_interface: bool) -> Vec<u8> {
    let mut d = Declarations::with_imports(&["Class", "Function", "StructProperty"]);
    let base_body = class_body(&mut d.p, &ClassBodySpec::new(0, 1, 2));
    let base = d.p.add_export(0, "TestBase", base_body);
    d.default_object(base, "TestBase");
    let item = d.real_class("WillowEquipAbleItem", base, base, 2, &[], None);
    d.real_class("TestEquipChild", item, base, 2, &[], None);
    if with_interface {
        let iface = d.real_class("IBodyPawn", base, base, 2 | CLASS_INTERFACE, &[], None);
        let other_iface = d.real_class("IOtherToy", base, base, 2 | CLASS_INTERFACE, &[], None);
        let pawn = d.real_class("TestBodyPawn", base, base, 2, &[iface], None);
        d.real_class("TestBodyPawnChild", pawn, base, 2, &[], None);
        d.real_class("TestBodyPawnTwoIfaces", base, base, 2, &[iface, other_iface], None);
    }
    d.real_class("TestPlain", base, base, 2, &[], None);
    d.build()
}

/// The scene with a store over [`willow_package`] in `mode`, in a fresh temporary folder (removed by the caller).
fn scene_with_store(mode: ParityMode, with_interface: bool, tag: &str) -> (Scene, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("ow-attr-inventory-{}-{tag}-{mode:?}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let package = willow_package(with_interface);
    let defs = DefStore::from_synthetic(
        &dir,
        &[("WillowGame.upk", package.as_slice())],
        IdentityPolicy::FirstInScanOrder,
        mode,
    )
    .unwrap();
    let mut s = scene();
    s.w.defs = Some(defs);
    (s, dir)
}

/// An object of the store's class `WillowGame.<name>`.
fn package_object(s: &mut Scene, name: &str) -> ObjRef {
    let class =
        s.w.defs.as_mut().unwrap().class_id(&mut s.w.space, &format!("WillowGame.{name}")).unwrap();
    s.w.obj(class, name)
}

/// The equipped resolver at `location`.
fn equipped(s: &mut Scene, location: u8) -> ObjRef {
    let props = vec![("EquipmentLocation", PropKind::Byte { enum_: None })];
    let r = registered(s, EQUIPPED, props);
    s.w.set(r, "EquipmentLocation", Value::Byte(location));
    r
}

/// The text of a `NotYet { NotRead }`, or a panic.
fn not_read_text(e: Result<Option<ObjRef>, AttrError>) -> String {
    match e {
        Err(AttrError::NotYet(n)) if n.missing == Missing::NotRead => n.what.into_owned(),
        other => panic!("expected NotYet {{ NotRead }}, got {other:?}"),
    }
}

/// A fresh scene carrying the cooked `IBodyPawn` hierarchies (`WillowPawn` with 4-slot `EquippedItems`,
/// `WillowPlayerPawn`, `WillowAIPawn`, `WillowAICranePawn`, `DeployableTurretActor`, `WillowVehicleBase` with
/// `Driver`, `WillowVehicle`, `WillowWeaponPawn`) plus `WillowEquipAbleItem` and non-`IBodyPawn` actors.
struct BodyPawnScene {
    sys: AttributeSystem,
    w: World,
    object: ClassId,
    r: ObjRef,
    player_pawn: ObjRef,
    ai_pawn: ObjRef,
    turret: ObjRef,
    vehicle: ObjRef,
    weapon_pawn: ObjRef,
    equip_item: ObjRef,
    weapon: ObjRef,
    bare_pawn: ObjRef,
    controller: ObjRef,
    mind: ObjRef,
    shield: ObjRef,
    grenade: ObjRef,
    class_mod: ObjRef,
    artifact: ObjRef,
    vehicle_class: ClassId,
    player_class: ClassId,
}

fn body_pawn_scene() -> BodyPawnScene {
    let mut space = ObjectSpace::new();
    let object = space.classes.define("Core.Object", None, vec![]).unwrap();
    let actor = space.classes.define("Engine.Actor", Some(object), vec![]).unwrap();
    let pawn = space.classes.define("Engine.Pawn", Some(actor), vec![]).unwrap();
    let equipped_decl = PropertyDecl::new(
        space.names.intern("EquippedItems"),
        PropKind::Object { class: object },
    )
    .with_array_dim(4);
    let willow_pawn = space
        .classes
        .define("WillowGame.WillowPawn", Some(pawn), vec![equipped_decl])
        .unwrap();
    let player_class = space
        .classes
        .define("WillowGame.WillowPlayerPawn", Some(willow_pawn), vec![])
        .unwrap();
    let ai_class = space
        .classes
        .define("WillowGame.WillowAIPawn", Some(willow_pawn), vec![])
        .unwrap();
    let turret_class = space
        .classes
        .define("WillowGame.DeployableTurretActor", Some(ai_class), vec![])
        .unwrap();
    let driver_decl = PropertyDecl::new(
        space.names.intern("Driver"),
        PropKind::Object { class: pawn },
    );
    let vehicle_base = space
        .classes
        .define("WillowGame.WillowVehicleBase", Some(pawn), vec![driver_decl])
        .unwrap();
    let vehicle_class = space
        .classes
        .define("WillowGame.WillowVehicle", Some(vehicle_base), vec![])
        .unwrap();
    let weapon_pawn_class = space
        .classes
        .define("WillowGame.WillowWeaponPawn", Some(vehicle_base), vec![])
        .unwrap();
    let equip_item_class = space
        .classes
        .define("WillowGame.WillowEquipAbleItem", Some(actor), vec![])
        .unwrap();
    let weapon_class = space
        .classes
        .define("WillowGame.WillowWeapon", Some(actor), vec![])
        .unwrap();
    let controller_class = space
        .classes
        .define("WillowGame.WillowPlayerController", Some(actor), vec![])
        .unwrap();
    let mind_class = space
        .classes
        .define("WillowGame.WillowMind", Some(actor), vec![])
        .unwrap();
    let chain_kind = PropKind::Array(Box::new(PropKind::Object { class: object }));
    let def_props = vec![
        PropertyDecl::new(space.names.intern("ContextResolverChain"), chain_kind.clone()),
        PropertyDecl::new(space.names.intern("ValueResolverChain"), chain_kind),
    ];
    let attribute = space
        .classes
        .define("Test.AttributeDefinition", Some(object), def_props)
        .unwrap();
    let loc_decl = PropertyDecl::new(
        space.names.intern("EquipmentLocation"),
        PropKind::Byte { enum_: None },
    );
    let r_class = space
        .classes
        .define(EQUIPPED, Some(object), vec![loc_decl])
        .unwrap();
    let globals = space.alloc(object, "Globals", None, Origin::Runtime).unwrap();
    let attr = space.alloc(attribute, "Attr", None, Origin::Runtime).unwrap();
    let mut w = World {
        space,
        defs: None,
        globals: Some(globals),
        attr,
        game_info: None,
        queries: Vec::new(),
        slots: GlobalSlots::default(),
        scripts: Vec::new(),
        script_calls: Vec::new(),
    };

    let r = w.obj(r_class, "EquippedResolver");
    let shield = w.obj(equip_item_class, "Shield");
    let grenade = w.obj(equip_item_class, "Grenade");
    let class_mod = w.obj(equip_item_class, "ClassMod");
    let artifact = w.obj(equip_item_class, "Artifact");
    let player_pawn = w.obj(player_class, "Maya");
    let ai_pawn = w.obj(ai_class, "Bandit");
    let turret = w.obj(turret_class, "Turret");
    let vehicle = w.obj(vehicle_class, "Runner");
    let weapon_pawn = w.obj(weapon_pawn_class, "TurretSeat");
    let equip_item = w.obj(equip_item_class, "LoneShield");
    let weapon = w.obj(weapon_class, "Pistol");
    let bare_pawn = w.obj(pawn, "BarePawn");
    let controller = w.obj(controller_class, "PC");
    let mind = w.obj(mind_class, "Mind");

    let eq_prop = w.space.prop(player_class, "EquippedItems").unwrap();
    for (i, item) in [shield, grenade, class_mod, artifact].into_iter().enumerate() {
        w.space
            .write(player_pawn, PropAddr::element(eq_prop, i as u32), Value::Object(Some(item)))
            .unwrap();
    }
    w.space
        .write(ai_pawn, PropAddr::element(eq_prop, 0), Value::Object(Some(shield)))
        .unwrap();
    w.space
        .write(turret, PropAddr::element(eq_prop, 2), Value::Object(Some(class_mod)))
        .unwrap();

    BodyPawnScene {
        sys: AttributeSystem::standard().unwrap(),
        w,
        object,
        r,
        player_pawn,
        ai_pawn,
        turret,
        vehicle,
        weapon_pawn,
        equip_item,
        weapon,
        bare_pawn,
        controller,
        mind,
        shield,
        grenade,
        class_mod,
        artifact,
        vehicle_class,
        player_class,
    }
}

/// Section 2: a None source is None; an equipable item (or below) is itself, at any location, even one past the
/// slots (the item path reads no slot); a non-`IBodyPawn` class is None.
#[test]
fn off_equipped_answers_an_item_itself_and_none_without_the_interface() {
    let (mut s, dir) = scene_with_store(ParityMode::Off, true, "equipped-item");
    let item = package_object(&mut s, "WillowEquipAbleItem");
    let child = package_object(&mut s, "TestEquipChild");
    let plain = package_object(&mut s, "TestPlain");
    let r = equipped(&mut s, 0);
    for location in [0, 3, 9] {
        s.w.set(r, "EquipmentLocation", Value::Byte(location));
        for o in [item, child] {
            assert_eq!(walk(&s.sys, &[Some(r)], Some(o), &mut s.w), Ok(Some(o)), "{location}");
        }
        assert_eq!(walk(&s.sys, &[Some(r)], Some(plain), &mut s.w), Ok(None));
        assert_eq!(walk(&s.sys, &[Some(r)], None, &mut s.w), Ok(None));
    }
    // No query is asked in Off: the queries table is empty and the answers above are the rule's.
    assert!(s.w.queries.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Section 2: a store whose packages hold no `WillowPawn` or `WillowVehicleBase` has no implementer, so a non-item
/// source is None.
#[test]
fn off_equipped_without_the_interface_class_is_none() {
    let (mut s, dir) = scene_with_store(ParityMode::Off, false, "equipped-noiface");
    let plain = package_object(&mut s, "TestPlain");
    let r = equipped(&mut s, 1);
    assert_eq!(walk(&s.sys, &[Some(r)], Some(plain), &mut s.w), Ok(None));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Section 2: `WillowPlayerPawn`, `WillowAIPawn`, and `DeployableTurretActor` resolve via `GetAWillowPawn()` to their
/// own `EquippedItems[location]` for `0..=3`, `None` for empty slots, and `BadData` for `location >= 4`.
#[test]
fn off_equipped_reads_willow_pawn_slots_and_rejects_out_of_range_location() {
    let mut bp = body_pawn_scene();
    for (loc, want) in [
        (0u8, Some(bp.shield)),
        (1, Some(bp.grenade)),
        (2, Some(bp.class_mod)),
        (3, Some(bp.artifact)),
    ] {
        bp.w.set(bp.r, "EquipmentLocation", Value::Byte(loc));
        assert_eq!(walk(&bp.sys, &[Some(bp.r)], Some(bp.player_pawn), &mut bp.w), Ok(want));
    }
    bp.w.set(bp.r, "EquipmentLocation", Value::Byte(0));
    assert_eq!(walk(&bp.sys, &[Some(bp.r)], Some(bp.ai_pawn), &mut bp.w), Ok(Some(bp.shield)));
    bp.w.set(bp.r, "EquipmentLocation", Value::Byte(1));
    assert_eq!(walk(&bp.sys, &[Some(bp.r)], Some(bp.ai_pawn), &mut bp.w), Ok(None));
    bp.w.set(bp.r, "EquipmentLocation", Value::Byte(2));
    assert_eq!(walk(&bp.sys, &[Some(bp.r)], Some(bp.turret), &mut bp.w), Ok(Some(bp.class_mod)));
    // EquipAbleItem ignores EquipmentLocation even when >= 4.
    bp.w.set(bp.r, "EquipmentLocation", Value::Byte(4));
    assert_eq!(walk(&bp.sys, &[Some(bp.r)], Some(bp.equip_item), &mut bp.w), Ok(Some(bp.equip_item)));
    // Pawn with EquipmentLocation >= 4 is BadData.
    match walk(&bp.sys, &[Some(bp.r)], Some(bp.player_pawn), &mut bp.w) {
        Err(AttrError::BadData { reason }) => assert!(reason.contains("EquipmentLocation 4"), "{reason}"),
        other => panic!("expected BadData, got {other:?}"),
    }
    // Non-IBodyPawn sources return None.
    bp.w.set(bp.r, "EquipmentLocation", Value::Byte(0));
    for other in [bp.weapon, bp.controller, bp.mind] {
        assert_eq!(walk(&bp.sys, &[Some(bp.r)], Some(other), &mut bp.w), Ok(None));
    }
}

/// Section 2: `WillowVehicle` and `WillowWeaponPawn` forward `GetAWillowPawn()` through `Driver`; `Driver == None` or
/// non-`IBodyPawn` returns `Ok(None)`; a driver cycle returns `BadData`; unloaded vehicle, driver, or pawn returns
/// `NotRead` without loading.
#[test]
fn off_equipped_forwards_vehicles_guards_cycles_and_refuses_unloaded() {
    let mut bp = body_pawn_scene();
    bp.w.set(bp.r, "EquipmentLocation", Value::Byte(2));
    // Driver = None -> Ok(None).
    assert_eq!(walk(&bp.sys, &[Some(bp.r)], Some(bp.vehicle), &mut bp.w), Ok(None));
    // Driver = WillowPlayerPawn -> forwards to player's EquippedItems[2].
    bp.w.set(bp.vehicle, "Driver", Value::Object(Some(bp.player_pawn)));
    assert_eq!(walk(&bp.sys, &[Some(bp.r)], Some(bp.vehicle), &mut bp.w), Ok(Some(bp.class_mod)));
    // Nested WillowWeaponPawn -> WillowVehicle -> WillowPlayerPawn.
    bp.w.set(bp.weapon_pawn, "Driver", Value::Object(Some(bp.vehicle)));
    assert_eq!(walk(&bp.sys, &[Some(bp.r)], Some(bp.weapon_pawn), &mut bp.w), Ok(Some(bp.class_mod)));
    // Driver = non-IBodyPawn (Engine.Pawn has no native IBodyPawn table) -> Ok(None).
    bp.w.set(bp.vehicle, "Driver", Value::Object(Some(bp.bare_pawn)));
    assert_eq!(walk(&bp.sys, &[Some(bp.r)], Some(bp.vehicle), &mut bp.w), Ok(None));
    // Driver cycle (vehicle -> weapon_pawn -> vehicle) -> BadData.
    bp.w.set(bp.vehicle, "Driver", Value::Object(Some(bp.weapon_pawn)));
    match walk(&bp.sys, &[Some(bp.r)], Some(bp.vehicle), &mut bp.w) {
        Err(AttrError::BadData { reason }) => assert!(reason.contains("cycled"), "{reason}"),
        other => panic!("expected BadData on cycle, got {other:?}"),
    }
    // Unloaded vehicle, driver, and pawn each refuse with NotRead without loading.
    let lazy_vehicle = bp
        .w
        .space
        .alloc_stand_in(bp.vehicle_class, "LazyVehicle", Origin::Default { class: bp.vehicle_class })
        .unwrap();
    let text = not_read_text(walk(&bp.sys, &[Some(bp.r)], Some(lazy_vehicle), &mut bp.w));
    assert!(text.contains("is not loaded"), "{text}");

    let lazy_pawn = bp
        .w
        .space
        .alloc_stand_in(bp.player_class, "LazyPawn", Origin::Default { class: bp.player_class })
        .unwrap();
    let text = not_read_text(walk(&bp.sys, &[Some(bp.r)], Some(lazy_pawn), &mut bp.w));
    assert!(text.contains("is not loaded"), "{text}");

    bp.w.set(bp.vehicle, "Driver", Value::Object(Some(lazy_pawn)));
    let text = not_read_text(walk(&bp.sys, &[Some(bp.r)], Some(bp.vehicle), &mut bp.w));
    assert!(text.contains("vehicle driver") && text.contains("is not loaded"), "{text}");

    // Unloaded non-IBodyPawn Driver is never dereferenced -> Ok(None) without loading.
    let bare_pawn_class = bp.w.space.heap.get(bp.bare_pawn).unwrap().class;
    let lazy_non_body = bp
        .w
        .space
        .alloc_stand_in(bare_pawn_class, "LazyNonBody", Origin::Default { class: bare_pawn_class })
        .unwrap();
    bp.w.set(bp.vehicle, "Driver", Value::Object(Some(lazy_non_body)));
    assert_eq!(walk(&bp.sys, &[Some(bp.r)], Some(bp.vehicle), &mut bp.w), Ok(None));
}

/// Section 2: an ancestry running through an engine-native stand-in cannot prove non-`IBodyPawn` and returns
/// `NotYet { NotRead }`. A corrupt `EquipmentLocation` (`array_dim != 1`) returns `BadData`.
#[test]
fn off_equipped_refuses_native_stand_in_and_non_scalar_location() {
    let mut bp = body_pawn_scene();
    let stand_in = bp
        .w
        .space
        .classes
        .define("Engine.UnknownNativeBody", Some(bp.object), vec![])
        .unwrap();
    bp.w.space.classes.mark_native(stand_in).unwrap();
    let odd = bp.w.obj(stand_in, "Odd");
    let text = not_read_text(walk(&bp.sys, &[Some(bp.r)], Some(odd), &mut bp.w));
    assert!(text.contains("native stand-in"), "{text}");

    // Non-scalar EquipmentLocation declaration (array_dim == 2) -> BadData.
    let mut s = scene();
    let bad_loc = PropertyDecl::new(
        s.w.space.names.intern("EquipmentLocation"),
        PropKind::Byte { enum_: None },
    )
    .with_array_dim(2);
    let rc = s.w.space.classes.define(EQUIPPED, Some(s.c.object), vec![bad_loc]).unwrap();
    let r = s.w.obj(rc, "BadResolver");
    let player = s.player;
    match walk(&s.sys, &[Some(r)], Some(player), &mut s.w) {
        Err(AttrError::BadData { reason }) => assert!(reason.contains("array_dim == 2"), "{reason}"),
        other => panic!("expected BadData, got {other:?}"),
    }
}

/// Reference keeps the engine query, as before the lane.
#[test]
fn reference_equipped_asks_the_engine_query() {
    let mut s = scene();
    s.w.defs = Some(reference_store());
    let r = equipped(&mut s, 3);
    let item = s.w.obj(s.c.actor, "ClassMod");
    let player = s.player;
    s.w.queries.push(((EngineQuery::EquippedInventory { location: 3 }, player), item));
    assert_eq!(walk(&s.sys, &[Some(r)], Some(player), &mut s.w), Ok(Some(item)));
}

/// Section 2: the inventory resolver is script, so Off runs the class's script through the world, a None source
/// included (the script decides what None gives). Reference keeps the previous answers and runs no script.
#[test]
fn the_inventory_resolver_runs_its_script_in_off_only() {
    let mut s = scene();
    let r = registered(&mut s, INVENTORY, vec![]);
    let (pc, gun) = (s.pc, s.gun);
    let attr = s.w.attr;
    s.w.scripts.push(((r, pc), Some(gun)));
    assert_eq!(walk(&s.sys, &[Some(r)], Some(pc), &mut s.w), Ok(Some(gun)));
    assert_eq!(s.w.script_calls, vec![(r, attr, Some(pc))]);
    // A None source is the script's too (this world runs none for it).
    assert_eq!(missing(walk(&s.sys, &[Some(r)], None, &mut s.w)), Missing::LayerAbsent("ow-vm"));
    assert_eq!(s.w.script_calls.len(), 2);
    // Reference: NotYet for a source, None for a None source, no script.
    s.w.defs = Some(reference_store());
    s.w.script_calls.clear();
    let text = not_read_text(walk(&s.sys, &[Some(r)], Some(pc), &mut s.w));
    assert!(text.contains("equipped-only flag"), "{text}");
    assert_eq!(walk(&s.sys, &[Some(r)], None, &mut s.w), Ok(None));
    assert!(s.w.script_calls.is_empty());
}

#[test]
fn the_interface_and_item_paths_are_the_ones_read_from_the_packages() {
    assert_eq!(BODY_PAWN_INTERFACE, "WillowGame.IBodyPawn");
    assert_eq!(EQUIP_ABLE_ITEM, "WillowGame.WillowEquipAbleItem");
}

/// Regression: inside a `load_free` scope, `EquippedInventory`'s §2.4 ancestry check (`WillowPawn` /
/// `WillowVehicleBase`) must NOT touch or lazily resolve uncached interface-table entries on non-`IBodyPawn` classes
/// (`TestBodyPawn`, `TestBodyPawnTwoIfaces`): both answer `Ok(None)` with 0 `load_transitions` and leave uncached
/// interface-table entries unresolved.
#[test]
fn load_free_equipped_does_not_resolve_uncached_interface_entries() {
    let (mut s, dir) = scene_with_store(ParityMode::Off, true, "load-free-uncached");
    let _iface_obj = package_object(&mut s, "IBodyPawn");
    let pawn = package_object(&mut s, "TestBodyPawn");
    let two_ifaces = package_object(&mut s, "TestBodyPawnTwoIfaces");
    let r = equipped(&mut s, 0);
    let pawn_cls = s.w.space.heap.get(pawn).unwrap().class;
    let two_cls = s.w.space.heap.get(two_ifaces).unwrap().class;
    let iface_cls = s.w.space.classes.by_path(BODY_PAWN_INTERFACE).unwrap();
    let (pawn_k, two_k, iface_k) = {
        let code = s.w.defs.as_ref().unwrap().code();
        (
            code.key_of(pawn_cls).unwrap(),
            code.key_of(two_cls).unwrap(),
            code.key_of(iface_cls).unwrap(),
        )
    };
    assert!(
        s.w.defs
            .as_ref()
            .unwrap()
            .code()
            .implements_resolved_chain(pawn_k, iface_k)
            .is_err(),
        "TestBodyPawn interface table must start unresolved"
    );

    let loads_before = s.w.defs.as_ref().unwrap().load_transitions();
    let res = crate::eval::load_free("test", || walk(&s.sys, &[Some(r)], Some(pawn), &mut s.w));
    assert_eq!(res, Ok(None));
    assert_eq!(s.w.defs.as_ref().unwrap().load_transitions(), loads_before);
    assert!(
        s.w.defs
            .as_ref()
            .unwrap()
            .code()
            .implements_resolved_chain(pawn_k, iface_k)
            .is_err(),
        "load_free walk must leave uncached interface-table entry unresolved"
    );

    // Partial interface cache on a non-WillowPawn class also leaves entry 1 unresolved with 0 loads.
    {
        let (code, store) = s.w.defs.as_mut().unwrap().code_mut();
        assert!(code.implements(store, two_k, iface_k));
        assert_eq!(code.unresolved_interfaces(two_k), 1);
    }
    let loads_before2 = s.w.defs.as_ref().unwrap().load_transitions();
    let res_two = crate::eval::load_free("test", || walk(&s.sys, &[Some(r)], Some(two_ifaces), &mut s.w));
    assert_eq!(res_two, Ok(None));
    assert_eq!(s.w.defs.as_ref().unwrap().load_transitions(), loads_before2);
    assert_eq!(
        s.w.defs.as_ref().unwrap().code().unresolved_interfaces(two_k),
        1,
        "load_free walk must leave entry 1 unresolved"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
