//! Tests of `Engine.WillowInventory.GetInventorySpaceRequirement` and
//! `Engine.WillowInventoryDefinition.GetInventorySpaceRequirement` (`NATIVE_INVENTORY_DEFINITION_GAPS.md` sections 4
//! & 6(3)) on invented classes and objects (AGENTS.md rule 9), in both parity modes.

use std::rc::Rc;

use ow_attr::AttributeSystem;
use ow_core::{ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_package::testkit::ints;
use ow_package::testkit::script::ScriptToy;
use ow_vm::api::{FunctionDecl, StubPolicy, Vm};
use ow_vm::error::VmError;

use super::*;

struct W {
    vm: Vm,
    wdata: StructId,
    next: u32,
}

fn decl(space: &mut ObjectSpace, name: &str, kind: PropKind) -> PropertyDecl {
    PropertyDecl::new(space.names.intern(name), kind)
}

fn world(mode: ParityMode) -> W {
    let mut space = ObjectSpace::new();
    let object = space.classes.define("Core.Object", None, vec![]).unwrap();
    let obj = PropKind::Object { class: object };
    let field = decl(&mut space, "WeaponTypeDefinition", obj.clone());
    let wdata = space
        .classes
        .define_struct("WillowGame.WillowWeaponTypes.WeaponDefinitionData", None, vec![field])
        .unwrap();
    let base = space.classes.define(INVENTORY_BASE, Some(object), vec![]).unwrap();
    let weapon_base = space.classes.define("Engine.Weapon", Some(base), vec![]).unwrap();
    let data = decl(&mut space, "DefinitionData", PropKind::Struct(wdata));
    space.classes.define(WILLOW_WEAPON, Some(weapon_base), vec![data]).unwrap();

    // Full cooked `Engine.WillowInventoryDefinition` hierarchy + invented subclasses.
    let def_base = space
        .classes
        .define(INVENTORY_DEFINITION_BASE, Some(object), vec![])
        .unwrap();
    let wtype = space
        .classes
        .define("WillowGame.WeaponTypeDefinition", Some(def_base), vec![])
        .unwrap();
    space
        .classes
        .define("WillowGame.BuzzaxeWeaponTypeDefinition", Some(wtype), vec![])
        .unwrap();
    let item = space
        .classes
        .define("WillowGame.ItemDefinition", Some(def_base), vec![])
        .unwrap();
    let equipable = space
        .classes
        .define("WillowGame.EquipableItemDefinition", Some(item), vec![])
        .unwrap();
    for path in [
        "WillowGame.ArtifactDefinition",
        "WillowGame.ClassModDefinition",
        "WillowGame.CrossDLCClassModDefinition",
        "WillowGame.GrenadeModDefinition",
        "WillowGame.ShieldDefinition",
        "Test.DlcEquipableDefinition",
    ] {
        space.classes.define(path, Some(equipable), vec![]).unwrap();
    }
    let usable_fields = vec![
        decl(&mut space, "bPlayerUseItemOnPickup", PropKind::Bool),
        decl(&mut space, "bAIUseItemOnPickup", PropKind::Bool),
        decl(&mut space, "bUseCoopRange", PropKind::Bool),
    ];
    let usable = space
        .classes
        .define(USABLE_ITEM_DEFINITION, Some(item), usable_fields)
        .unwrap();
    space
        .classes
        .define("WillowGame.UsableCustomizationItemDefinition", Some(usable), vec![])
        .unwrap();
    space
        .classes
        .define("Test.DlcUsableItemDefinition", Some(usable), vec![])
        .unwrap();
    // MissionItemDefinition extends UsableItemDefinition in WillowGame.upk.
    let mission = space
        .classes
        .define(MISSION_ITEM_DEFINITION, Some(usable), vec![])
        .unwrap();
    space
        .classes
        .define("Test.DlcMissionItemDefinition", Some(mission), vec![])
        .unwrap();
    space
        .classes
        .define("Test.NotADefinition", Some(object), vec![])
        .unwrap();

    let mut vm = Vm::new(space, DefStore::new_empty(), Rc::new(AttributeSystem::new_empty()), mode);
    vm.stub_policy = StubPolicy::refuse_all();
    vm.audit_native_shadows();
    for (owner, path, key, kind) in [
        (base, GET_INVENTORY_DEFINITION, "WillowInventory.GetInventoryDefinition()", obj.clone()),
        (base, GET_INVENTORY_SPACE_REQUIREMENT, "WillowInventory.GetInventorySpaceRequirement()", PropKind::Int),
        (
            def_base,
            DEFINITION_GET_INVENTORY_SPACE_REQUIREMENT,
            "WillowInventoryDefinition.GetInventorySpaceRequirement()",
            PropKind::Int,
        ),
    ] {
        let mut f = FunctionDecl::native(ObjectPath::parse(path).unwrap(), key.to_string()).with_owner(owner);
        f.result = Some(decl(&mut vm.space, "ReturnValue", kind).with_flags(PropertyDecl::RETURN));
        vm.declare_function(f).unwrap();
    }
    register(&mut vm).unwrap();
    assert!(
        vm.native_shadows().is_empty(),
        "definition::register must incur zero native shadows: {:?}",
        vm.native_shadows()
    );
    W { vm, wdata, next: 0 }
}

impl W {
    fn obj(&mut self, path: &str) -> ObjRef {
        let class = self.vm.space.classes.by_path(path).unwrap();
        self.next += 1;
        self.vm.space.alloc(class, &format!("O{}", self.next), None, Origin::Runtime).unwrap()
    }

    fn set_bool(&mut self, o: ObjRef, name: &str, v: bool) {
        let class = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(class, name).unwrap();
        self.vm.space.write(o, PropAddr::scalar(p), Value::Bool(v)).unwrap();
    }

    fn weapon_with(&mut self, def_obj: Option<ObjRef>) -> ObjRef {
        let g = self.obj(WILLOW_WEAPON);
        let class = self.vm.space.heap.get(g).unwrap().class;
        let p = self.vm.space.prop(class, "DefinitionData").unwrap();
        let v = Value::structure(self.wdata, vec![Value::Object(def_obj)]);
        self.vm.space.write(g, PropAddr::scalar(p), v).unwrap();
        g
    }

    fn weapon(&mut self, definition: Option<&str>) -> ObjRef {
        let d = definition.map(|p| self.obj(p));
        self.weapon_with(d)
    }

    fn call(&mut self, this: ObjRef) -> Result<Value, VmError> {
        let f = self.vm.find_function(GET_INVENTORY_SPACE_REQUIREMENT)?;
        Ok(self.vm.call(f, Some(this), vec![])?.ret)
    }

    fn call_def(&mut self, this: ObjRef) -> Result<Value, VmError> {
        let f = self.vm.find_function(DEFINITION_GET_INVENTORY_SPACE_REQUIREMENT)?;
        Ok(self.vm.call(f, Some(this), vec![])?.ret)
    }

    /// Asserts zero heap writes, zero RNG draws, and zero definition-store loads.
    fn quiet(&mut self, this: ObjRef) -> Result<Value, VmError> {
        let before = (
            self.vm.space.heap.committed_writes(),
            self.vm.rng.draws(),
            self.vm.defs.load_transitions(),
        );
        let r = self.call(this);
        assert_eq!(
            (
                self.vm.space.heap.committed_writes(),
                self.vm.rng.draws(),
                self.vm.defs.load_transitions(),
            ),
            before,
            "reads only with zero hydration"
        );
        r
    }
}

#[test]
fn null_definition_returns_one_quietly() {
    let mut w = world(ParityMode::Off);
    for inv in [w.obj(INVENTORY_BASE), w.obj("Engine.Weapon"), w.weapon(None)] {
        assert_eq!(w.quiet(inv).unwrap(), Value::Int(1));
    }
}

#[test]
fn mission_item_and_non_usable_definitions_return_zero_or_one_with_zero_hydration() {
    let mut w = world(ParityMode::Off);
    // MissionItemDefinition (and invented subclass) always returns 0 even with both use-on-pickup flags false.
    for path in [MISSION_ITEM_DEFINITION, "Test.DlcMissionItemDefinition"] {
        let d = w.obj(path);
        w.set_bool(d, "bPlayerUseItemOnPickup", false);
        w.set_bool(d, "bAIUseItemOnPickup", false);
        let g = w.weapon_with(Some(d));
        assert_eq!(w.quiet(g).unwrap(), Value::Int(0), "{path}");
        assert_eq!(w.call_def(d).unwrap(), Value::Int(0), "def-side {path}");
    }

    // All other non-UsableItemDefinition classes return 1 with zero hydration or writes.
    for path in [
        INVENTORY_DEFINITION_BASE,
        "WillowGame.WeaponTypeDefinition",
        "WillowGame.BuzzaxeWeaponTypeDefinition",
        "WillowGame.ItemDefinition",
        "WillowGame.EquipableItemDefinition",
        "WillowGame.ArtifactDefinition",
        "WillowGame.ClassModDefinition",
        "WillowGame.CrossDLCClassModDefinition",
        "WillowGame.GrenadeModDefinition",
        "WillowGame.ShieldDefinition",
        "Test.DlcEquipableDefinition",
    ] {
        let d = w.obj(path);
        let g = w.weapon_with(Some(d));
        assert_eq!(w.quiet(g).unwrap(), Value::Int(1), "{path}");
        assert_eq!(w.call_def(d).unwrap(), Value::Int(1), "def-side {path}");
    }

    // Non-WillowInventoryDefinition stored in DefinitionData -> data error.
    let bad_def = w.obj("Test.NotADefinition");
    let g = w.weapon_with(Some(bad_def));
    assert!(matches!(w.quiet(g), Err(VmError::Script { .. })));
    assert!(matches!(w.call_def(bad_def), Err(VmError::Script { .. })));
}

#[test]
fn usable_item_and_customization_follow_two_pickup_flags_ignoring_coop_range() {
    let mut w = world(ParityMode::Off);
    for path in [
        USABLE_ITEM_DEFINITION,
        "WillowGame.UsableCustomizationItemDefinition",
        "Test.DlcUsableItemDefinition",
    ] {
        for (player, ai, coop, want) in [
            (false, false, false, 1),
            (false, false, true, 1),
            (true, false, false, 0),
            (false, true, false, 0),
            (true, true, false, 0),
        ] {
            let d = w.obj(path);
            w.set_bool(d, "bPlayerUseItemOnPickup", player);
            w.set_bool(d, "bAIUseItemOnPickup", ai);
            w.set_bool(d, "bUseCoopRange", coop);
            let g = w.weapon_with(Some(d));
            assert_eq!(
                w.quiet(g).unwrap(),
                Value::Int(want),
                "{path} ({player}, {ai}, coop={coop})"
            );
            assert_eq!(
                w.call_def(d).unwrap(),
                Value::Int(want),
                "def-side {path} ({player}, {ai}, coop={coop})"
            );
        }
    }
}

/// Synthetic `DefStore` test: an unloaded `UsableItemDefinition` is hydrated so cooked `bPlayerUseItemOnPickup = true`
/// yields `0`; an unloaded `MissionItemDefinition` and `ShieldDefinition` are NOT hydrated; and a malformed
/// `UsableItemDefinition` (missing/non-bool flag) fails with a data error BEFORE hydration.
#[test]
fn unloaded_usable_item_hydrates_after_preflight_while_other_classes_skip_hydration() {
    let imports: &[&str] = &[
        "Class",
        "BoolProperty",
        "IntProperty",
        "ObjectProperty",
    ];
    // Package 1: Engine.upk with Core.Object, Engine.WillowInventory, Engine.WillowInventoryDefinition.
    let engine_pkg = {
        let mut t = ScriptToy::with_imports(imports);
        let object = t.class("Object", 0);
        t.class("WillowInventory", object);
        t.class("WillowInventoryDefinition", object);
        t.build()
    };
    // Package 2: WillowGame.upk with UsableItemDefinition, BrokenUsableDef (non-bool flag), MissionItemDefinition,
    // ShieldDefinition, four unloaded definition exports, and a Holder export pointing to all four.
    let willow_pkg = {
        let mut t = ScriptToy::with_imports(imports);
        let engine = t.p.add_import("Core", "Package", 0, "Engine");
        let object = t.p.add_import("Core", "Class", engine, "Object");
        let def_base = t.p.add_import("Core", "Class", engine, "WillowInventoryDefinition");
        let item = t.class("ItemDefinition", def_base);
        let usable = t.class("UsableItemDefinition", item);
        t.prop("Bool", usable, "bPlayerUseItemOnPickup", 0, 0);
        t.prop("Bool", usable, "bAIUseItemOnPickup", 0, 0);
        let mission = t.class("MissionItemDefinition", usable);
        let shield = t.class("ShieldDefinition", item);
        // Subclass shadowing bAIUseItemOnPickup as Int (malformed schema -> data error before hydration).
        let broken = t.class("BrokenUsableDef", usable);
        t.prop("Int", broken, "bAIUseItemOnPickup", 0, 0);

        let mut u_payload = ints(&[0]);
        u_payload.extend(t.p.bool_tag("bPlayerUseItemOnPickup", true));
        u_payload.extend_from_slice(&t.none);
        let vial_exp = t.p.add_export(usable, "CookedHealthVial", u_payload);

        let mut m_payload = ints(&[0]);
        m_payload.extend_from_slice(&t.none);
        let mission_exp = t.p.add_export(mission, "CookedMissionItem", m_payload);

        let mut s_payload = ints(&[0]);
        s_payload.extend_from_slice(&t.none);
        let shield_exp = t.p.add_export(shield, "CookedShield", s_payload);

        let mut b_payload = ints(&[0]);
        b_payload.extend_from_slice(&t.none);
        let broken_exp = t.p.add_export(broken, "CookedBrokenUsable", b_payload);

        let holder = t.class("ToyDefHolder", object);
        for fname in ["Vial", "Mission", "Shield", "Broken"] {
            t.prop("Object", holder, fname, 0, def_base);
        }
        let mut h = ints(&[0]);
        h.extend(t.p.object_tag("Vial", vial_exp));
        h.extend(t.p.object_tag("Mission", mission_exp));
        h.extend(t.p.object_tag("Shield", shield_exp));
        h.extend(t.p.object_tag("Broken", broken_exp));
        h.extend_from_slice(&t.none);
        t.p.add_export(holder, "HolderObj", h);

        t.build()
    };

    let dir = std::env::temp_dir().join(format!(
        "ow-inv-def-space-hydrate-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let defs = DefStore::from_synthetic(
        &dir,
        &[("Engine.upk", &engine_pkg), ("WillowGame.upk", &willow_pkg)],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );

    // Loading HolderObj makes unloaded stand-in handles for all four definition exports.
    let holder = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("WillowGame.HolderObj").unwrap())
        .unwrap()
        .unwrap();
    let read_ref = |vm: &Vm, field: &str| -> ObjRef {
        let cls = vm.space.heap.get(holder).unwrap().class;
        let p = vm.space.prop(cls, field).unwrap();
        match vm.space.read(holder, PropAddr::scalar(p)).unwrap() {
            Value::Object(Some(o)) => *o,
            other => panic!("{field}: {other:?}"),
        }
    };
    let vial = read_ref(&vm, "Vial");
    let m_obj = read_ref(&vm, "Mission");
    let s_obj = read_ref(&vm, "Shield");
    let b_obj = read_ref(&vm, "Broken");
    let loads_before = vm.defs.load_transitions();
    assert!(vm.defs.is_unloaded(&vm.space, vial));
    assert!(vm.defs.is_unloaded(&vm.space, m_obj));
    assert!(vm.defs.is_unloaded(&vm.space, s_obj));
    assert!(vm.defs.is_unloaded(&vm.space, b_obj));

    // 1. MissionItemDefinition & ShieldDefinition: 0 and 1 with ZERO hydration.
    let before = vm.defs.load_transitions();
    assert_eq!(definition_space_requirement_of(&mut vm, m_obj).unwrap(), 0);
    assert_eq!(definition_space_requirement_of(&mut vm, s_obj).unwrap(), 1);
    assert_eq!(vm.defs.load_transitions(), before, "no hydration for MissionItem or Shield");
    assert!(vm.defs.is_unloaded(&vm.space, m_obj));
    assert!(vm.defs.is_unloaded(&vm.space, s_obj));

    // 2. BrokenUsableDef (non-bool bAIUseItemOnPickup): data error BEFORE hydration.
    let before = vm.defs.load_transitions();
    assert!(matches!(
        definition_space_requirement_of(&mut vm, b_obj),
        Err(VmError::Script { .. })
    ));
    assert_eq!(vm.defs.load_transitions(), before, "schema preflight refuses before hydration");
    assert!(vm.defs.is_unloaded(&vm.space, b_obj));

    // 3. Unloaded UsableItemDefinition hydrates and observes cooked bPlayerUseItemOnPickup = true -> 0.
    let before = vm.defs.load_transitions();
    assert_eq!(definition_space_requirement_of(&mut vm, vial).unwrap(), 0);
    assert!(
        vm.defs.load_transitions() > before && vm.defs.load_transitions() > loads_before,
        "unloaded UsableItemDefinition hydrated"
    );
    assert!(!vm.defs.is_unloaded(&vm.space, vial));

    let _ = std::fs::remove_dir_all(&dir);
}

/// Reference binds nothing.
#[test]
fn reference_binds_nothing() {
    let mut w = world(ParityMode::Reference);
    let g = w.weapon(Some("WillowGame.WeaponTypeDefinition"));
    assert!(w.call(g).is_err(), "inventory space requirement unbound under Reference");
    let d = w.obj("WillowGame.WeaponTypeDefinition");
    assert!(w.call_def(d).is_err(), "definition space requirement unbound under Reference");
}
