//! Tests of `GetInventoryDefinition` and `GetManufacturer` class-hierarchy dispatch
//! (`NATIVE_INVENTORY_DEFINITION_GAPS.md` sections 2 & 6(1)) on invented classes and objects (AGENTS.md rule 9), in
//! both parity modes.

use std::rc::Rc;

use ow_attr::AttributeSystem;
use ow_core::{ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_vm::api::{FunctionDecl, StubPolicy, Vm};
use ow_vm::error::VmError;

use super::*;

struct W {
    vm: Vm,
    /// `WeaponTypeDefinition`, `ItemDefinition`, and both (item field first).
    wdata: StructId,
    idata: StructId,
    both: StructId,
    definition: ClassId,
    next: u32,
}

fn decl(space: &mut ObjectSpace, name: &str, kind: PropKind) -> PropertyDecl {
    PropertyDecl::new(space.names.intern(name), kind)
}

fn world(mode: ParityMode) -> W {
    world_spelled(mode, INVENTORY_BASE, WILLOW_WEAPON)
}

fn world_spelled(mode: ParityMode, base_path: &str, weapon_path: &str) -> W {
    let mut space = ObjectSpace::new();
    let object = space.classes.define("Core.Object", None, vec![]).unwrap();
    let obj = PropKind::Object { class: object };
    let st = |space: &mut ObjectSpace, path: &str, fields: &[&str]| {
        let d = fields.iter().map(|n| decl(space, n, obj.clone())).collect();
        space.classes.define_struct(path, None, d).unwrap()
    };
    let wdata = st(
        &mut space,
        "WillowGame.WillowWeaponTypes.WeaponDefinitionData",
        &["WeaponTypeDefinition", "ManufacturerDefinition"],
    );
    let idata = st(
        &mut space,
        "WillowGame.WillowItemTypes.ItemDefinitionData",
        &["ItemDefinition", "ManufacturerDefinition"],
    );
    let both = st(
        &mut space,
        "Test.BothDefinitionData",
        &["ItemDefinition", "WeaponTypeDefinition", "ManufacturerDefinition"],
    );
    let definition = space
        .classes
        .define(INVENTORY_DEFINITION_BASE, Some(object), vec![])
        .unwrap();
    let class = |space: &mut ObjectSpace, path: &str, parent: ClassId, data: Option<StructId>| {
        let d = data
            .map(|s| vec![decl(space, "DefinitionData", PropKind::Struct(s))])
            .unwrap_or_default();
        space.classes.define(path, Some(parent), d).unwrap()
    };
    let base = class(&mut space, base_path, object, None);
    let weapon_base = class(&mut space, "Engine.Weapon", base, None);
    class(&mut space, "Test.CustomWeapon", weapon_base, None);
    let weapon = class(&mut space, weapon_path, weapon_base, Some(wdata));
    // A class with the same leaf name in another package, extending Engine.Weapon (not WillowGame.WillowWeapon).
    class(&mut space, "Test.WillowWeapon", weapon_base, Some(wdata));
    class(&mut space, "WillowGame.WillowTurretWeapon", weapon, None);
    class(&mut space, "Test.DlcWeapon", weapon, None);
    // A weapon subclass whose struct declares both fields (overrides DefinitionData).
    class(&mut space, "WillowGame.WillowBuzzaxeWeapon", weapon, Some(both));
    // A synthetic broken WillowWeapon subclass (on an alternate world without DefinitionData) is tested separately.
    let item = class(&mut space, WILLOW_ITEM, base, Some(idata));
    let equip = class(&mut space, "WillowGame.WillowEquipAbleItem", item, None);
    class(&mut space, "WillowGame.WillowShield", equip, None);
    class(&mut space, "Test.DlcItem", equip, None);
    class(&mut space, "Test.OtherInventory", base, None);
    // Non-inventory class.
    class(&mut space, "Test.NotAnInventory", object, None);

    // Malformed layouts on WillowItem subclasses: DefinitionData not a struct, fixed-array DefinitionData,
    // selected field not an object, fixed-array selected field, interface-typed selected field, missing field.
    let d = vec![decl(&mut space, "DefinitionData", PropKind::Int)];
    space.classes.define("WillowGame.WillowArtifact", Some(item), d).unwrap();
    let ints = vec![decl(&mut space, "ItemDefinition", PropKind::Int)];
    let ints = space.classes.define_struct("Test.IntDefinitionData", None, ints).unwrap();
    class(&mut space, "WillowGame.WillowClassMod", item, Some(ints));
    let d = vec![decl(&mut space, "DefinitionData", PropKind::Struct(idata)).with_array_dim(2)];
    space.classes.define("WillowGame.WillowGrenadeMod", Some(item), d).unwrap();
    let f = vec![decl(&mut space, "ItemDefinition", obj.clone()).with_array_dim(2)];
    let arrays = space.classes.define_struct("Test.ArrayDefinitionData", None, f).unwrap();
    class(&mut space, "WillowGame.WillowUsableItem", item, Some(arrays));
    let f = vec![decl(&mut space, "ItemDefinition", PropKind::Interface { class: object })];
    let iface = space.classes.define_struct("Test.InterfaceDefinitionData", None, f).unwrap();
    class(&mut space, "WillowGame.WillowUsableCustomizationItem", item, Some(iface));
    // WillowItem subclass whose DefinitionData lacks ItemDefinition -> data error (not NotRead).
    class(&mut space, "WillowGame.WillowMissionItem", item, Some(wdata));

    let mut vm = Vm::new(space, DefStore::new_empty(), Rc::new(AttributeSystem::new_empty()), mode);
    vm.stub_policy = StubPolicy::refuse_all();
    for (path, key) in [
        (GET_INVENTORY_DEFINITION, "WillowInventory.GetInventoryDefinition()"),
        (GET_MANUFACTURER, "WillowInventory.GetManufacturer()"),
    ] {
        let mut f = FunctionDecl::native(ObjectPath::parse(path).unwrap(), key).with_owner(base);
        f.result = Some(decl(&mut vm.space, "ReturnValue", obj.clone()).with_flags(PropertyDecl::RETURN));
        vm.declare_function(f).unwrap();
    }
    register(&mut vm).unwrap();
    W { vm, wdata, idata, both, definition, next: 0 }
}

impl W {
    fn obj(&mut self, path: &str) -> ObjRef {
        let class = self.vm.space.classes.by_path(path).unwrap();
        self.next += 1;
        self.vm.space.alloc(class, &format!("O{}", self.next), None, Origin::Runtime).unwrap()
    }

    fn def(&mut self) -> ObjRef {
        let class = self.definition;
        self.next += 1;
        self.vm.space.alloc(class, &format!("D{}", self.next), None, Origin::Runtime).unwrap()
    }

    fn inventory(&mut self, path: &str, ty: StructId, fields: &[Option<ObjRef>]) -> ObjRef {
        let o = self.obj(path);
        let class = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(class, "DefinitionData").unwrap();
        let v = Value::structure(ty, fields.iter().map(|f| Value::Object(*f)).collect());
        self.vm.space.write(o, PropAddr::scalar(p), v).unwrap();
        o
    }

    fn call_path(&mut self, path: &str, this: ObjRef) -> Result<Value, VmError> {
        let f = self.vm.find_function(path)?;
        Ok(self.vm.call(f, Some(this), vec![])?.ret)
    }

    fn call(&mut self, this: ObjRef) -> Result<Value, VmError> {
        self.call_path(GET_INVENTORY_DEFINITION, this)
    }
}

#[test]
fn it_binds_under_engine_willow_inventory() {
    assert_eq!(GET_INVENTORY_DEFINITION, "Engine.WillowInventory.GetInventoryDefinition");
    assert_eq!(INVENTORY_DEFINITION_BASE, "Engine.WillowInventoryDefinition");
    assert_eq!(READ_WEAPON_CLASSES.len() + READ_ITEM_CLASSES.len(), 13);
}

#[test]
fn weapon_and_item_hierarchies_including_dlc_descendants_answer_definition_and_manufacturer() {
    let mut w = world(ParityMode::Off);
    let (d, m, wdata, idata) = (w.def(), w.def(), w.wdata, w.idata);
    for path in ["WillowGame.WillowWeapon", "WillowGame.WillowTurretWeapon", "Test.DlcWeapon"] {
        let g = w.inventory(path, wdata, &[Some(d), Some(m)]);
        assert_eq!(w.call(g).unwrap(), Value::Object(Some(d)), "{path}");
        assert_eq!(w.call_path(GET_MANUFACTURER, g).unwrap(), Value::Object(Some(m)), "{path}");
        let g_none = w.inventory(path, wdata, &[None, None]);
        assert_eq!(w.call(g_none).unwrap(), Value::Object(None), "{path}");
        assert_eq!(w.call_path(GET_MANUFACTURER, g_none).unwrap(), Value::Object(None), "{path}");
    }
    for path in [
        "WillowGame.WillowItem",
        "WillowGame.WillowEquipAbleItem",
        "WillowGame.WillowShield",
        "Test.DlcItem",
    ] {
        let i = w.inventory(path, idata, &[Some(d), Some(m)]);
        assert_eq!(w.call(i).unwrap(), Value::Object(Some(d)), "{path}");
        assert_eq!(w.call_path(GET_MANUFACTURER, i).unwrap(), Value::Object(Some(m)), "{path}");
        let i_none = w.inventory(path, idata, &[None, None]);
        assert_eq!(w.call(i_none).unwrap(), Value::Object(None), "{path}");
        assert_eq!(w.call_path(GET_MANUFACTURER, i_none).unwrap(), Value::Object(None), "{path}");
    }
}

#[test]
fn the_field_is_chosen_by_class_not_by_which_is_set() {
    let mut w = world(ParityMode::Off);
    let (d, both) = (w.def(), w.both);
    let g = w.inventory("WillowGame.WillowBuzzaxeWeapon", both, &[Some(d), None, None]);
    assert_eq!(w.call(g).unwrap(), Value::Object(None));
    let g = w.inventory("WillowGame.WillowBuzzaxeWeapon", both, &[None, Some(d), None]);
    assert_eq!(w.call(g).unwrap(), Value::Object(Some(d)));
}

#[test]
fn base_engine_weapon_and_non_weapon_non_item_descendants_answer_none_quietly() {
    let mut w = world(ParityMode::Off);
    for path in [INVENTORY_BASE, "Engine.Weapon", "Test.CustomWeapon", "Test.OtherInventory"] {
        let o = w.obj(path);
        let before = (w.vm.space.heap.committed_writes(), w.vm.rng.draws());
        assert_eq!(w.call(o).unwrap(), Value::Object(None), "{path}");
        assert_eq!(w.call_path(GET_MANUFACTURER, o).unwrap(), Value::Object(None), "{path}");
        assert_eq!((w.vm.space.heap.committed_writes(), w.vm.rng.draws()), before, "{path}");
        assert!(w.vm.log.is_empty(), "{path}: no diagnostic: {:?}", w.vm.log);
    }
    // Slotless stand-in on base / Engine.Weapon is never dereferenced and returns None cleanly.
    let ew_cls = w.vm.space.classes.by_path("Engine.Weapon").unwrap();
    let lazy_ew = w
        .vm
        .space
        .alloc_stand_in(ew_cls, "LazyEngineWeapon", Origin::Default { class: ew_cls })
        .unwrap();
    assert_eq!(w.call(lazy_ew).unwrap(), Value::Object(None));
    assert_eq!(w.call_path(GET_MANUFACTURER, lazy_ew).unwrap(), Value::Object(None));
}

#[test]
fn non_inventory_and_missing_or_malformed_layouts_are_data_errors() {
    let mut w = world(ParityMode::Off);
    // Receiver outside Engine.WillowInventory -> data error (not NotRead).
    let bad_recv = w.obj("Test.NotAnInventory");
    assert!(matches!(w.call(bad_recv), Err(VmError::Script { .. })));
    assert!(matches!(w.call_path(GET_MANUFACTURER, bad_recv), Err(VmError::Script { .. })));

    // Missing DefinitionData field on a WillowItem subclass -> data error (not NotRead).
    let wdata = w.wdata;
    let o = w.inventory("WillowGame.WillowMissionItem", wdata, &[None, None]);
    assert!(matches!(w.call(o), Err(VmError::Script { message, .. }) if message.contains("ItemDefinition")));

    // Declared but malformed layouts on WillowItem subclasses -> data error.
    for (path, said, ends) in [
        ("WillowGame.WillowArtifact", "DefinitionData is declared as Int", " x 1, not one struct"),
        ("WillowGame.WillowGrenadeMod", "DefinitionData is declared as Struct(", " x 2, not one struct"),
        ("WillowGame.WillowClassMod", "DefinitionData.ItemDefinition is declared as Int", " x 1, not one object reference"),
        ("WillowGame.WillowUsableItem", "DefinitionData.ItemDefinition is declared as Object {", " x 2, not one object reference"),
        (
            "WillowGame.WillowUsableCustomizationItem",
            "DefinitionData.ItemDefinition is declared as Interface {",
            " x 1, not one object reference",
        ),
    ] {
        let o = w.obj(path);
        match w.call(o) {
            Err(VmError::Script { function, message }) => {
                assert!(function.contains("GetInventoryDefinition"), "{path}: {function}");
                assert!(message.starts_with(said) && message.ends_with(ends), "{path}: {message}");
            }
            other => panic!("{path}: expected a data error, got {other:?}"),
        }
    }

    // A WillowWeapon declared with no DefinitionData at all -> data error (not NotRead).
    let mut space = ObjectSpace::new();
    let object = space.classes.define("Core.Object", None, vec![]).unwrap();
    let base = space.classes.define(INVENTORY_BASE, Some(object), vec![]).unwrap();
    let weap = space.classes.define(WILLOW_WEAPON, Some(base), vec![]).unwrap();
    let o = space.alloc(weap, "BrokenWeapon", None, Origin::Runtime).unwrap();
    let vm = Vm::new(space, DefStore::new_empty(), Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    assert!(matches!(inventory_definition_of(&vm, o), Err(VmError::Script { .. })));
    assert!(matches!(manufacturer_of(&vm, o), Err(VmError::Script { .. })));
}

#[test]
fn registration_skips_only_a_confirmed_absence() {
    let mut vm = Vm::new(
        ObjectSpace::new(),
        DefStore::new_empty(),
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    register(&mut vm).unwrap();
    let dir = std::env::temp_dir().join(format!("ow-inventory-definition-{}", std::process::id()));
    let defs = DefStore::from_synthetic(
        &dir,
        &[("Engine.upk", &[1u8, 2, 3, 4]), ("WillowGame.upk", &[1u8, 2, 3, 4])],
        ow_defs::identity::IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let path = GENERATE_UNIQUE_ID;
    let direct = format!("{:?}", vm.find_function(path).unwrap_err());
    let got = register(&mut vm);
    let _ = std::fs::remove_dir_all(&dir);
    match got {
        Err(e) => assert_eq!(format!("{e:?}"), direct, "the lookup's own error, unchanged"),
        Ok(()) => panic!("a failed package load was skipped as an absence ({direct})"),
    }
}

#[test]
fn an_equivalent_spelling_matches_and_another_package_falls_back_to_base() {
    let mut w = world_spelled(ParityMode::Off, "engine:WillowInventory", "willowgame.WILLOWWEAPON");
    let (d, wdata) = (w.def(), w.wdata);
    let g = w.inventory("WillowGame.WillowWeapon", wdata, &[Some(d), None]);
    assert_eq!(w.call(g).unwrap(), Value::Object(Some(d)));
    let o = w.obj(INVENTORY_BASE);
    assert_eq!(w.call(o).unwrap(), Value::Object(None));
    // Test.WillowWeapon extends Engine.Weapon (not WillowGame.WillowWeapon), so it takes the base null rule.
    let g = w.inventory("Test.WillowWeapon", wdata, &[Some(d), None]);
    assert_eq!(w.call(g).unwrap(), Value::Object(None));
}

#[test]
fn reference_leaves_it_unbound() {
    let mut w = world(ParityMode::Reference);
    let wdata = w.wdata;
    let g = w.inventory("WillowGame.WillowWeapon", wdata, &[None, None]);
    match w.call(g) {
        Err(VmError::UnboundNative(key)) => assert_eq!(key, "WillowInventory.GetInventoryDefinition()"),
        other => panic!("expected UnboundNative, got {other:?}"),
    }
}

#[test]
fn mistyped_definition_data_struct_is_rejected_write_free() {
    let mut w = world(ParityMode::Off);
    let obj_cls = w.vm.space.classes.by_path("Core.Object").unwrap();
    let mut bad_field = PropertyDecl::new(
        w.vm.space.names.intern("WeaponTypeDefinition"),
        PropKind::Object { class: obj_cls },
    );
    bad_field.array_dim = 2;
    let wrong_struct = w
        .vm
        .space
        .classes
        .define_struct("Test.WrongDefData", None, vec![bad_field])
        .unwrap();
    let d = w.def();
    let wdata = w.wdata;
    let g = w.inventory("WillowGame.WillowWeapon", wdata, &[Some(d), None]);
    let cls = w.vm.space.heap.get(g).unwrap().class;
    let p = w.vm.space.prop(cls, "DefinitionData").unwrap();
    // Inject a mistyped struct value whose StructId differs from the declared DefinitionData struct.
    *w.vm.space.slot_mut(g, PropAddr::scalar(p)).unwrap() = Value::Struct(Rc::new(ow_object::value::StructValue {
        ty: wrong_struct,
        fields: vec![Value::Object(Some(d))],
    }));
    let before = w.vm.space.heap.committed_writes();
    match inventory_definition_of(&w.vm, g) {
        Err(VmError::Script { message, .. }) => assert!(message.contains("DefinitionData"), "{message}"),
        other => panic!("expected VmError::Script for mistyped DefinitionData struct, got {other:?}"),
    }
    assert_eq!(w.vm.space.heap.committed_writes(), before, "mistyped struct refusal must be write-free");
}
