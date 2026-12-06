//! Synthetic oracle tests for the Off closures of `AttributeSlotEffectAttributeValueResolver`,
//! `ResourcePoolStateAttributeValueResolver`, `ObjectPropertyAttributeValueResolver`, and
//! `ReadOnlyObjectPropertyAttributeValueResolver` (`NATIVE_ATTR_RESOLVER_GAPS.md` sections 3, 4, 7, and 8; AGENTS.md
//! rule 9: invented objects and values only; UNVERIFIED in the running game).

use ow_core::{Missing, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, NameId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_package::store::PackageStore;

use super::testworld::{Fx, system};
use crate::api::{AttrError, EvalCx};

fn set_mode(fx: &mut Fx, mode: ParityMode) {
    fx.w.defs = Some(DefStore::new(
        PackageStore::new_empty(),
        IdentityPolicy::FirstInScanOrder,
        mode,
    ));
}

fn marks(fx: &Fx) -> (u64, u64, usize) {
    (
        fx.w.space.heap.committed_writes(),
        fx.w.defs.as_ref().map_or(0, |d| d.load_transitions()),
        fx.w.space.names.len(),
    )
}

fn read_both(fx: &mut Fx, attr: ObjRef, source: ObjRef) -> Result<f32, AttrError> {
    let sys = system();
    let before = marks(fx);
    let v = sys
        .value_of(attr, Some(source), None, &mut EvalCx::new(&mut fx.w))
        .map(|a| a.unwrap().value);
    let b = sys
        .base_value_of(attr, Some(source), None, &mut EvalCx::new(&mut fx.w))
        .map(|a| a.unwrap().value);
    assert_eq!(marks(fx), before, "nothing written, loaded, or interned");
    match (&v, &b) {
        (Ok(x), Ok(y)) => assert_eq!(x, y, "base_value must equal value"),
        (Err(x), Err(y)) => assert_eq!(x.to_string(), y.to_string(), "base_value must refuse identically"),
        _ => panic!("value {v:?} and base_value {b:?} diverged"),
    }
    v
}

fn assert_not_read(e: AttrError, needle: &str) {
    match e {
        AttrError::NotYet(n) => {
            assert_eq!(n.missing, Missing::NotRead, "{n}");
            assert!(n.what.contains(needle), "expected {needle:?} in {:?}", n.what);
        }
        other => panic!("expected NotYet {{ NotRead }}, got {other:?}"),
    }
}

fn assert_bad_data(e: AttrError, needle: &str) {
    match e {
        AttrError::BadData { reason } => {
            assert!(reason.contains(needle), "expected {needle:?} in {reason:?}");
        }
        other => panic!("expected BadData, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Gap 2: AttributeSlotEffectAttributeValueResolver (NATIVE_ATTR_RESOLVER_GAPS.md sections 3 & 8.2)
// ---------------------------------------------------------------------------------------------------------------

struct SlotFx {
    fx: Fx,
    slot_struct: StructId,
    weapon_def_data: StructId,
    item_def_data: StructId,
    inv_def_class: ClassId,
    willow_inv: ClassId,
    engine_weapon: ClassId,
    willow_weapon: ClassId,
    class_mod: ClassId,
    unknown_inv: ClassId,
}

impl SlotFx {
    fn new() -> Self {
        let mut fx = Fx::new_with_item_classes("Toy.UnusedItem", "Toy.UnusedWeapon");
        set_mode(&mut fx, ParityMode::Off);
        let object = fx.c.object;
        let space = &mut fx.w.space;
        let d = |space: &mut ObjectSpace, n: &str, k: PropKind| PropertyDecl::new(space.names.intern(n), k);
        let slot_fields = vec![
            d(space, "SlotName", PropKind::Name),
            d(space, "bActivated", PropKind::Bool),
            d(space, "EffectGrade", PropKind::Int),
            d(space, "ComputedModifierValue", PropKind::Float),
        ];
        let slot_struct = space
            .classes
            .define_struct("WillowGame.AttributeSlotData", None, slot_fields)
            .unwrap();
        let wdd_fields = vec![d(space, "WeaponTypeDefinition", PropKind::Object { class: object })];
        let weapon_def_data = space
            .classes
            .define_struct("WillowGame.ToyWeaponDefData", None, wdd_fields)
            .unwrap();
        let idd_fields = vec![d(space, "ItemDefinition", PropKind::Object { class: object })];
        let item_def_data = space
            .classes
            .define_struct("WillowGame.ToyItemDefData", None, idd_fields)
            .unwrap();
        let inv_def_props = vec![d(space, "AttributeSlotMaxActivated", PropKind::Int)];
        let inv_def_class = space
            .classes
            .define("WillowGame.InventoryDefinition", Some(object), inv_def_props)
            .unwrap();
        let slots_decl = PropertyDecl::new(
            space.names.intern("AttributeSlots"),
            PropKind::Struct(slot_struct),
        )
        .with_array_dim(19);
        let willow_inv = space
            .classes
            .define("Engine.WillowInventory", Some(object), vec![slots_decl])
            .unwrap();
        let engine_weapon = space
            .classes
            .define("Engine.Weapon", Some(willow_inv), vec![])
            .unwrap();
        let ww_props = vec![d(space, "DefinitionData", PropKind::Struct(weapon_def_data))];
        let willow_weapon = space
            .classes
            .define("WillowGame.WillowWeapon", Some(engine_weapon), ww_props)
            .unwrap();
        let wi_props = vec![d(space, "DefinitionData", PropKind::Struct(item_def_data))];
        let willow_item = space
            .classes
            .define("WillowGame.WillowItem", Some(willow_inv), wi_props)
            .unwrap();
        let class_mod = space
            .classes
            .define("WillowGame.WillowClassMod", Some(willow_item), vec![])
            .unwrap();
        let unknown_inv = space
            .classes
            .define("Toy.UnknownInventorySub", Some(willow_inv), vec![])
            .unwrap();
        // Pre-intern slot names used in assertions so marks() verifies zero interning during evaluation.
        for n in ["Skill1", "Skill2", "Missing", "BadFloat"] {
            space.names.intern(n);
        }
        Self {
            fx,
            slot_struct,
            weapon_def_data,
            item_def_data,
            inv_def_class,
            willow_inv,
            engine_weapon,
            willow_weapon,
            class_mod,
            unknown_inv,
        }
    }

    fn make_def(&mut self, max_activated: i32) -> ObjRef {
        let def = self
            .fx
            .w
            .space
            .alloc(self.inv_def_class, "InvDef", None, Origin::Runtime)
            .unwrap();
        let p = self.fx.w.space.prop(self.inv_def_class, "AttributeSlotMaxActivated").unwrap();
        self.fx
            .w
            .space
            .write(def, PropAddr::scalar(p), Value::Int(max_activated))
            .unwrap();
        def
    }

    fn make_weapon(&mut self, def: Option<ObjRef>) -> ObjRef {
        let obj = self
            .fx
            .w
            .space
            .alloc(self.willow_weapon, "Gun", None, Origin::Runtime)
            .unwrap();
        let p = self.fx.w.space.prop(self.willow_weapon, "DefinitionData").unwrap();
        self.fx
            .w
            .space
            .write(obj, PropAddr::scalar(p), Value::structure(self.weapon_def_data, vec![Value::Object(def)]))
            .unwrap();
        obj
    }

    fn make_class_mod(&mut self, def: Option<ObjRef>) -> ObjRef {
        let obj = self
            .fx
            .w
            .space
            .alloc(self.class_mod, "COM", None, Origin::Runtime)
            .unwrap();
        let p = self.fx.w.space.prop(self.class_mod, "DefinitionData").unwrap();
        self.fx
            .w
            .space
            .write(obj, PropAddr::scalar(p), Value::structure(self.item_def_data, vec![Value::Object(def)]))
            .unwrap();
        obj
    }

    fn set_slot(&mut self, item: ObjRef, index: u32, name: &str, active: bool, grade: i32, computed: f32) {
        let class = self.fx.w.space.heap.get(item).unwrap().class;
        let p = self.fx.w.space.prop(class, "AttributeSlots").unwrap();
        let name_id = self.fx.w.space.names.intern(name);
        let val = Value::structure(
            self.slot_struct,
            vec![
                Value::Name(name_id),
                Value::Bool(active),
                Value::Int(grade),
                Value::Float(computed),
            ],
        );
        self.fx
            .w
            .space
            .write(item, PropAddr::element(p, index), val)
            .unwrap();
    }

    fn slot_attr(&mut self, slot_name: NameId, slot_prop: u8) -> (ObjRef, ObjRef) {
        let c = self.fx.by_path("WillowGame.AttributeSlotEffectAttributeValueResolver");
        let r = self.fx.obj(
            c,
            "SlotResolver",
            vec![
                ("SlotName", Value::Name(slot_name)),
                ("SlotProperty", Value::Byte(slot_prop)),
            ],
        );
        let ctx = self.fx.no_context();
        let attr = self.fx.attr("SlotAttr", vec![ctx], vec![r]);
        (attr, r)
    }
}

#[test]
fn attribute_slot_effect_off_resolves_weapons_items_limits_and_r1() {
    let mut s = SlotFx::new();
    let skill1 = s.fx.w.space.names.find("Skill1").unwrap();
    let skill2 = s.fx.w.space.names.find("Skill2").unwrap();
    let missing = s.fx.w.space.names.find("Missing").unwrap();

    // Weapon with AttributeSlotMaxActivated = 2:
    // slot 0: Skill1 inactive (skipped); slot 1: Skill1 active (-3, 0.45); slot 2: Skill2 active (beyond max_slots=2, ignored).
    let def2 = s.make_def(2);
    let gun = s.make_weapon(Some(def2));
    s.set_slot(gun, 0, "Skill1", false, 99, 9.9);
    s.set_slot(gun, 1, "Skill1", true, -3, 0.45);
    s.set_slot(gun, 2, "Skill2", true, 5, 1.25);

    let (a_grade, _) = s.slot_attr(skill1, 0);
    let (a_val, _) = s.slot_attr(skill1, 1);
    let (a_past, _) = s.slot_attr(skill2, 0);
    let (a_miss, _) = s.slot_attr(missing, 0);
    let (a_none, _) = s.slot_attr(NameId::NONE, 0);
    let (a_oob, _) = s.slot_attr(skill1, 2);

    assert_eq!(read_both(&mut s.fx, a_grade, gun).unwrap(), -3.0);
    assert_eq!(read_both(&mut s.fx, a_val, gun).unwrap(), 0.45);
    assert_eq!(read_both(&mut s.fx, a_past, gun).unwrap(), 0.0, "slot >= max_slots ignored");
    assert_eq!(read_both(&mut s.fx, a_miss, gun).unwrap(), 0.0);
    assert_eq!(read_both(&mut s.fx, a_none, gun).unwrap(), 0.0, "NAME_None -> 0.0");
    // Hub ruling R1: SlotProperty >= 2 returns Ok(0.0) in Off.
    assert_eq!(read_both(&mut s.fx, a_oob, gun).unwrap(), 0.0, "R1: SlotProperty 2 -> 0.0");

    // ClassMod with AttributeSlotMaxActivated == 0 and == 25 (both fall back to 19; slot 18 reached).
    for raw_max in [0, 25] {
        let def = s.make_def(raw_max);
        let com = s.make_class_mod(Some(def));
        s.set_slot(com, 18, "Skill2", true, 6, 0.35);
        assert_eq!(read_both(&mut s.fx, a_past, com).unwrap(), 6.0, "raw_max {raw_max}");
    }

    // Definition == None -> 0.0; bare Engine.WillowInventory and Engine.Weapon -> 0.0; non-WillowInventory -> 0.0.
    let no_def_gun = s.make_weapon(None);
    assert_eq!(read_both(&mut s.fx, a_grade, no_def_gun).unwrap(), 0.0);
    let bare_inv = s.fx.w.space.alloc(s.willow_inv, "BareInv", None, Origin::Runtime).unwrap();
    let bare_wpn = s.fx.w.space.alloc(s.engine_weapon, "BareWpn", None, Origin::Runtime).unwrap();
    let plain = s.fx.w.space.alloc(s.fx.c.object, "Plain", None, Origin::Runtime).unwrap();
    assert_eq!(read_both(&mut s.fx, a_grade, bare_inv).unwrap(), 0.0);
    assert_eq!(read_both(&mut s.fx, a_grade, bare_wpn).unwrap(), 0.0);
    assert_eq!(read_both(&mut s.fx, a_grade, plain).unwrap(), 0.0);

    // Writes return false (storage() == Ok(None)).
    let sys = system();
    assert_eq!(
        sys.set_base(a_grade, Some(gun), 10.0, false, &mut EvalCx::new(&mut s.fx.w)).unwrap(),
        false
    );
}

#[test]
fn attribute_slot_effect_off_refusals_and_reference_unchanged() {
    let mut s = SlotFx::new();
    let skill1 = s.fx.w.space.names.find("Skill1").unwrap();
    let (a_grade, r_grade) = s.slot_attr(skill1, 0);
    let (a_val, _) = s.slot_attr(skill1, 1);

    // Unloaded context and unloaded definition -> NotRead, zero loads.
    let lazy_gun = s
        .fx
        .w
        .space
        .alloc_stand_in(s.willow_weapon, "LazyGun", Origin::Default { class: s.willow_weapon })
        .unwrap();
    assert_not_read(read_both(&mut s.fx, a_grade, lazy_gun).unwrap_err(), "is not loaded");

    // Unloaded bare Engine.WillowInventory / Engine.Weapon never dereference slots -> 0.0 without loading.
    let lazy_bare_inv = s
        .fx
        .w
        .space
        .alloc_stand_in(s.willow_inv, "LazyBareInv", Origin::Default { class: s.willow_inv })
        .unwrap();
    let lazy_bare_wpn = s
        .fx
        .w
        .space
        .alloc_stand_in(s.engine_weapon, "LazyBareWpn", Origin::Default { class: s.engine_weapon })
        .unwrap();
    assert_eq!(read_both(&mut s.fx, a_grade, lazy_bare_inv).unwrap(), 0.0);
    assert_eq!(read_both(&mut s.fx, a_grade, lazy_bare_wpn).unwrap(), 0.0);

    let lazy_def = s
        .fx
        .w
        .space
        .alloc_stand_in(s.inv_def_class, "LazyDef", Origin::Default { class: s.inv_def_class })
        .unwrap();
    let gun_lazy_def = s.make_weapon(Some(lazy_def));
    assert_not_read(read_both(&mut s.fx, a_grade, gun_lazy_def).unwrap_err(), "is not loaded");

    // Unloaded resolver called directly -> NotRead, zero loads.
    s.fx.w.space.heap.get_mut(r_grade).unwrap().slots.clear();
    let def = s.make_def(5);
    let gun = s.make_weapon(Some(def));
    let before = marks(&s.fx);
    let sys = system();
    let res = sys.value_resolver(&s.fx.w.space, r_grade).unwrap();
    assert_not_read(
        res.value(&sys, r_grade, gun, 0.0, &mut EvalCx::new(&mut s.fx.w)).unwrap_err(),
        "is not loaded",
    );
    assert_eq!(marks(&s.fx), before);

    // Unknown WillowInventory subclass -> NotRead.
    let odd = s.fx.w.space.alloc(s.unknown_inv, "Odd", None, Origin::Runtime).unwrap();
    let (a_grade2, _) = s.slot_attr(skill1, 0);
    assert_not_read(read_both(&mut s.fx, a_grade2, odd).unwrap_err(), "GetInventoryDefinition");

    // Non-finite ComputedModifierValue -> BadData.
    s.set_slot(gun, 0, "Skill1", true, 1, f32::NAN);
    assert_bad_data(read_both(&mut s.fx, a_val, gun).unwrap_err(), "not finite");

    // Non-scalar SlotProperty declaration (array_dim == 2) -> BadData.
    let mut bad_fx = Fx::new();
    set_mode(&mut bad_fx, ParityMode::Off);
    let bad_decls = vec![
        PropertyDecl::new(bad_fx.w.space.names.intern("SlotName"), PropKind::Name),
        PropertyDecl::new(
            bad_fx.w.space.names.intern("SlotProperty"),
            PropKind::Byte { enum_: None },
        )
        .with_array_dim(2),
    ];
    let bad_c = bad_fx
        .w
        .space
        .classes
        .define("Toy.BadSlotResolver", Some(bad_fx.c.object), bad_decls)
        .unwrap();
    let bad_r = bad_fx.w.space.alloc(bad_c, "BadR", None, Origin::Runtime).unwrap();
    let target = bad_fx.no_context();
    let sys = system();
    let resolver_impl = super::attribute_slot_effect::AttributeSlotEffect;
    use crate::api::ValueResolver;
    assert_bad_data(
        resolver_impl
            .value(&sys, bad_r, target, 0.0, &mut EvalCx::new(&mut bad_fx.w))
            .unwrap_err(),
        "array_dim == 2",
    );

    // ParityMode::Reference remains byte-for-byte unchanged (NotRead on 0/1, BadData on 2).
    set_mode(&mut s.fx, ParityMode::Reference);
    let (a_ref_oob, _) = s.slot_attr(skill1, 2);
    assert_not_read(read_both(&mut s.fx, a_grade2, gun).unwrap_err(), "IAttributeSlotEffectProvider");
    assert_bad_data(read_both(&mut s.fx, a_ref_oob, gun).unwrap_err(), "SlotProperty 2");
}

// ---------------------------------------------------------------------------------------------------------------
// Gap 3: ResourcePoolStateAttributeValueResolver (NATIVE_ATTR_RESOLVER_GAPS.md sections 4 & 8.3)
// ---------------------------------------------------------------------------------------------------------------

struct PoolFx {
    fx: Fx,
    res_class: ClassId,
    pool_def_class: ClassId,
    pool_class: ClassId,
    ammo_pool_class: ClassId,
    shield_pool_class: ClassId,
}

impl PoolFx {
    fn new() -> Self {
        let mut fx = Fx::new();
        set_mode(&mut fx, ParityMode::Off);
        let object = fx.c.object;
        let space = &mut fx.w.space;
        let d = |space: &mut ObjectSpace, n: &str, k: PropKind| PropertyDecl::new(space.names.intern(n), k);
        let res_props = vec![d(space, "bIntegerOnlyUpdates", PropKind::Bool)];
        let res_class = space
            .classes
            .define("Engine.ResourceDefinition", Some(object), res_props)
            .unwrap();
        let pool_def_props = vec![d(space, "Resource", PropKind::Object { class: res_class })];
        let pool_def_class = space
            .classes
            .define("Engine.ResourcePoolDefinition", Some(object), pool_def_props)
            .unwrap();
        let pool_props = vec![
            d(space, "MaxValue", PropKind::FloatAttribute),
            d(space, "MinValue", PropKind::FloatAttribute),
            d(space, "CurrentValue", PropKind::FloatAttribute),
            d(space, "IsRegenerating", PropKind::Int),
            d(space, "Definition", PropKind::Object { class: pool_def_class }),
        ];
        let pool_class = space
            .classes
            .define("Engine.ResourcePool", Some(object), pool_props)
            .unwrap();
        let ammo_pool_class = space
            .classes
            .define("WillowGame.AmmoResourcePool", Some(pool_class), vec![])
            .unwrap();
        let shield_pool_class = space
            .classes
            .define("WillowGame.ShieldResourcePool", Some(pool_class), vec![])
            .unwrap();
        Self {
            fx,
            res_class,
            pool_def_class,
            pool_class,
            ammo_pool_class,
            shield_pool_class,
        }
    }

    fn make_pool(
        &mut self,
        class: ClassId,
        min: f32,
        cur: f32,
        max: f32,
        regen: i32,
        int_only: bool,
    ) -> (ObjRef, ObjRef, ObjRef) {
        let res = self.fx.w.space.alloc(self.res_class, "ResDef", None, Origin::Runtime).unwrap();
        let p = self.fx.w.space.prop(self.res_class, "bIntegerOnlyUpdates").unwrap();
        self.fx.w.space.write(res, PropAddr::scalar(p), Value::Bool(int_only)).unwrap();

        let def = self.fx.w.space.alloc(self.pool_def_class, "PoolDef", None, Origin::Runtime).unwrap();
        let p = self.fx.w.space.prop(self.pool_def_class, "Resource").unwrap();
        self.fx.w.space.write(def, PropAddr::scalar(p), Value::Object(Some(res))).unwrap();

        let pool = self.fx.w.space.alloc(class, "Pool", None, Origin::Runtime).unwrap();
        for (name, val) in [
            ("MinValue", Value::Float(min)),
            ("CurrentValue", Value::Float(cur)),
            ("MaxValue", Value::Float(max)),
            ("IsRegenerating", Value::Int(regen)),
            ("Definition", Value::Object(Some(def))),
        ] {
            let p = self.fx.w.space.prop(class, name).unwrap();
            self.fx.w.space.write(pool, PropAddr::scalar(p), val).unwrap();
        }
        (pool, def, res)
    }

    fn pool_attr(&mut self, state: u8) -> (ObjRef, ObjRef) {
        let c = self.fx.by_path("WillowGame.ResourcePoolStateAttributeValueResolver");
        let r = self.fx.obj(c, "PoolStateResolver", vec![("PoolState", Value::Byte(state))]);
        let ctx = self.fx.no_context();
        let attr = self.fx.attr("PoolStateAttr", vec![ctx], vec![r]);
        (attr, r)
    }
}

#[test]
fn resource_pool_state_off_matches_exact_conditions_and_r1() {
    let mut p = PoolFx::new();
    let (a_dep, _) = p.pool_attr(0);
    let (a_fill, _) = p.pool_attr(1);
    let (a_reg, _) = p.pool_attr(2);
    let (a_oob, _) = p.pool_attr(3);

    // RPS_Depleted (0): exact min, within 0.00009, just past 0.0001 (note 0.0001_f32 rounds down to
    // 9.999999747e-5 in f64, so 0.0001001_f32 is the first representable step above 0.0001_f64), zero-span, NaN.
    let (pool_eq, _, _) = p.make_pool(p.shield_pool_class, 0.0, 0.0, 100.0, 0, false);
    assert_eq!(read_both(&mut p.fx, a_dep, pool_eq).unwrap(), 1.0);
    let (pool_near, _, _) = p.make_pool(p.shield_pool_class, 0.0, 0.00009, 100.0, 0, false);
    assert_eq!(read_both(&mut p.fx, a_dep, pool_near).unwrap(), 1.0);
    let (pool_edge, _, _) = p.make_pool(p.shield_pool_class, 0.0, 0.0001001, 100.0, 0, false);
    assert_eq!(read_both(&mut p.fx, a_dep, pool_edge).unwrap(), 0.0);
    let (pool_zero_span, _, _) = p.make_pool(p.shield_pool_class, 0.0, 0.0, 0.0, 0, false);
    assert_eq!(read_both(&mut p.fx, a_dep, pool_zero_span).unwrap(), 0.0, "zero-span is not depleted");
    let (pool_nan, _, _) = p.make_pool(p.shield_pool_class, 0.0, f32::NAN, 100.0, 0, false);
    assert_eq!(read_both(&mut p.fx, a_dep, pool_nan).unwrap(), 0.0, "NaN -> 0.0");

    // RPS_Filled (1): bIntegerOnlyUpdates = false vs true, boundary 0.00009 vs 0.0001, NaN.
    let (p_frac_full, _, _) = p.make_pool(p.ammo_pool_class, 0.0, 10.7, 10.7, 0, false);
    assert_eq!(read_both(&mut p.fx, a_fill, p_frac_full).unwrap(), 1.0);
    let (p_frac_short, _, _) = p.make_pool(p.ammo_pool_class, 0.0, 10.0, 10.7, 0, false);
    assert_eq!(read_both(&mut p.fx, a_fill, p_frac_short).unwrap(), 0.0);
    let (p_int_full, _, _) = p.make_pool(p.ammo_pool_class, 0.0, 10.0, 10.7, 0, true);
    assert_eq!(read_both(&mut p.fx, a_fill, p_int_full).unwrap(), 1.0, "integer-only truncates 10.7 -> 10.0");
    let (p_int_over, _, _) = p.make_pool(p.ammo_pool_class, 0.0, 10.7, 10.7, 0, true);
    assert_eq!(read_both(&mut p.fx, a_fill, p_int_over).unwrap(), 0.0);
    let (p_fill_near, _, _) = p.make_pool(p.pool_class, 0.0, 10.0 - 0.00009, 10.0, 0, false);
    assert_eq!(read_both(&mut p.fx, a_fill, p_fill_near).unwrap(), 1.0);
    let (p_fill_edge, _, _) = p.make_pool(p.pool_class, 0.0, 10.0 - 0.0002, 10.0, 0, false);
    assert_eq!(read_both(&mut p.fx, a_fill, p_fill_edge).unwrap(), 0.0);
    let (p_fill_nan, _, _) = p.make_pool(p.pool_class, 0.0, 10.0, f32::NAN, 0, true);
    assert_eq!(read_both(&mut p.fx, a_fill, p_fill_nan).unwrap(), 0.0, "MaxValue NaN with int_only -> 0.0");

    // RPS_Regenerating (2): IsRegenerating != 0 (1, -1, 2) vs 0.
    for (regen, want) in [(0, 0.0), (1, 1.0), (-1, 1.0), (2, 1.0)] {
        let (pool, _, _) = p.make_pool(p.shield_pool_class, 0.0, 50.0, 100.0, regen, false);
        assert_eq!(read_both(&mut p.fx, a_reg, pool).unwrap(), want, "IsRegenerating {regen}");
    }

    // Non-ResourcePool context -> 0.0; Hub ruling R1 PoolState >= 3 -> 0.0; writes -> false.
    let plain = p.fx.w.space.alloc(p.fx.c.object, "Plain", None, Origin::Runtime).unwrap();
    assert_eq!(read_both(&mut p.fx, a_dep, plain).unwrap(), 0.0);
    assert_eq!(read_both(&mut p.fx, a_oob, pool_eq).unwrap(), 0.0, "R1: PoolState 3 -> 0.0");
    let sys = system();
    assert_eq!(
        sys.set_base(a_fill, Some(pool_eq), 1.0, false, &mut EvalCx::new(&mut p.fx.w)).unwrap(),
        false
    );
}

#[test]
fn resource_pool_state_off_refusals_and_reference_unchanged() {
    let mut p = PoolFx::new();
    let (a_fill, _) = p.pool_attr(1);
    let (a_oob, _) = p.pool_attr(3);

    // Unloaded pool, unloaded Definition, unloaded Resource -> NotRead, zero loads.
    let lazy_pool = p
        .fx
        .w
        .space
        .alloc_stand_in(p.pool_class, "LazyPool", Origin::Default { class: p.pool_class })
        .unwrap();
    assert_not_read(read_both(&mut p.fx, a_fill, lazy_pool).unwrap_err(), "is not loaded");

    let (pool, def, _) = p.make_pool(p.pool_class, 0.0, 10.0, 10.0, 0, false);
    let lazy_def = p
        .fx
        .w
        .space
        .alloc_stand_in(p.pool_def_class, "LazyDef", Origin::Default { class: p.pool_def_class })
        .unwrap();
    let dp = p.fx.w.space.prop(p.pool_class, "Definition").unwrap();
    p.fx.w.space.write(pool, PropAddr::scalar(dp), Value::Object(Some(lazy_def))).unwrap();
    assert_not_read(read_both(&mut p.fx, a_fill, pool).unwrap_err(), "is not loaded");

    // Definition == None -> BadData.
    p.fx.w.space.write(pool, PropAddr::scalar(dp), Value::Object(None)).unwrap();
    assert_bad_data(read_both(&mut p.fx, a_fill, pool).unwrap_err(), "Definition is None");

    // Resource == None -> BadData; unloaded Resource -> NotRead.
    p.fx.w.space.write(pool, PropAddr::scalar(dp), Value::Object(Some(def))).unwrap();
    let rp = p.fx.w.space.prop(p.pool_def_class, "Resource").unwrap();
    p.fx.w.space.write(def, PropAddr::scalar(rp), Value::Object(None)).unwrap();
    assert_bad_data(read_both(&mut p.fx, a_fill, pool).unwrap_err(), "Resource is None");

    let lazy_res = p
        .fx
        .w
        .space
        .alloc_stand_in(p.res_class, "LazyRes", Origin::Default { class: p.res_class })
        .unwrap();
    p.fx.w.space.write(def, PropAddr::scalar(rp), Value::Object(Some(lazy_res))).unwrap();
    assert_not_read(read_both(&mut p.fx, a_fill, pool).unwrap_err(), "is not loaded");

    // Reference mode remains unchanged (NotRead on 0..=2, BadData on >= 3).
    set_mode(&mut p.fx, ParityMode::Reference);
    assert_not_read(read_both(&mut p.fx, a_fill, pool).unwrap_err(), "RPS_Filled");
    assert_bad_data(read_both(&mut p.fx, a_oob, pool).unwrap_err(), "PoolState 3");
}

// ---------------------------------------------------------------------------------------------------------------
// Gap 6: ObjectProperty & ReadOnlyObjectProperty (NATIVE_ATTR_RESOLVER_GAPS.md sections 7 & 8.6)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn object_property_and_read_only_off_and_reference_invariance() {
    let mut fx = Fx::new();
    set_mode(&mut fx, ParityMode::Off);
    let space = &mut fx.w.space;
    let object = fx.c.object;
    let d = |space: &mut ObjectSpace, n: &str, k: PropKind| PropertyDecl::new(space.names.intern(n), k);
    let base_props = vec![
        d(space, "PlainFloat", PropKind::Float),
        d(space, "PlainInt", PropKind::Int),
        d(space, "PlainByte", PropKind::Byte { enum_: None }),
        d(space, "PlainBool", PropKind::Bool),
        d(space, "PlainObj", PropKind::Object { class: object }),
    ];
    let base_c = space
        .classes
        .define("Toy.BasePropHolder", Some(object), base_props)
        .unwrap();
    let child_c = space.classes.define("Toy.ChildPropHolder", Some(base_c), vec![]).unwrap();
    let holder = space.alloc(child_c, "Holder", None, Origin::Runtime).unwrap();
    for (name, val) in [
        ("PlainFloat", Value::Float(3.5)),
        ("PlainInt", Value::Int(-7)),
        ("PlainByte", Value::Byte(12)),
        ("PlainBool", Value::Bool(true)),
        ("PlainObj", Value::Object(Some(holder))),
    ] {
        let p = space.prop(child_c, name).unwrap();
        space.write(holder, PropAddr::scalar(p), val).unwrap();
    }
    let gun = fx.weapon(None, None);
    let dmg_prop = fx.w.space.prop(fx.c.weapon, "InstantHitDamage").unwrap();
    let dmg_base = fx.w.space.classes.decl(dmg_prop).unwrap().attr.unwrap().base;
    fx.w.space.write(gun, PropAddr::scalar(dmg_prop), Value::Float(25.0)).unwrap();
    fx.w.space.write(gun, PropAddr::scalar(dmg_base), Value::Float(10.0)).unwrap();

    let ro_class = fx.by_path("Engine.ReadOnlyObjectPropertyAttributeValueResolver");
    let make_ro = |fx: &mut Fx, prop: &str| {
        let n = fx.w.space.names.intern(prop);
        let r = fx.obj(ro_class, "RO", vec![("PropertyName", Value::Name(n))]);
        let ctx = fx.no_context();
        (fx.attr("ROAttr", vec![ctx], vec![r]), r)
    };

    // ReadOnlyObjectProperty reads plain Float/Int/Byte (including inherited) directly, returns 0.0 for Bool/Obj/missing/NAME_None.
    let (a_f, _) = make_ro(&mut fx, "PlainFloat");
    let (a_i, _) = make_ro(&mut fx, "PlainInt");
    let (a_b, _) = make_ro(&mut fx, "PlainByte");
    let (a_bool, _) = make_ro(&mut fx, "PlainBool");
    let (a_obj, _) = make_ro(&mut fx, "PlainObj");
    let (a_miss, _) = make_ro(&mut fx, "NoSuchField");
    let (a_none, _) = make_ro(&mut fx, "None");
    assert_eq!(read_both(&mut fx, a_f, holder).unwrap(), 3.5);
    assert_eq!(read_both(&mut fx, a_i, holder).unwrap(), -7.0);
    assert_eq!(read_both(&mut fx, a_b, holder).unwrap(), 12.0);
    assert_eq!(read_both(&mut fx, a_bool, holder).unwrap(), 0.0);
    assert_eq!(read_both(&mut fx, a_obj, holder).unwrap(), 0.0);
    assert_eq!(read_both(&mut fx, a_miss, holder).unwrap(), 0.0);
    assert_eq!(read_both(&mut fx, a_none, holder).unwrap(), 0.0);

    // ReadOnlyObjectProperty on a stack attribute: both value and base_value read the current value (25.0, not 10.0), writes return false.
    let (a_stack, r_stack) = make_ro(&mut fx, "InstantHitDamage");
    assert_eq!(read_both(&mut fx, a_stack, gun).unwrap(), 25.0);
    let sys = system();
    assert_eq!(
        sys.set_base(a_stack, Some(gun), 99.0, false, &mut EvalCx::new(&mut fx.w)).unwrap(),
        false
    );

    // ObjectProperty on plain non-attribute or missing property -> 0.0 (value & base), storage -> Ok(None).
    let op_plain = fx.property_attr("OPPlain", holder, "PlainFloat");
    let op_miss = fx.property_attr("OPMiss", holder, "NoSuchField");
    assert_eq!(read_both(&mut fx, op_plain, holder).unwrap(), 0.0);
    assert_eq!(read_both(&mut fx, op_miss, holder).unwrap(), 0.0);
    let r_miss = fx.property_resolver("NoSuchField");
    assert_eq!(
        sys.value_resolver(&fx.w.space, r_miss)
            .unwrap()
            .storage(&sys, r_miss, holder, &mut EvalCx::new(&mut fx.w))
            .unwrap(),
        None
    );

    // Missing property on an engine-native stand-in class stays NotRead in both ObjectProperty and ReadOnlyObjectProperty.
    let stand_in_c = fx
        .w
        .space
        .classes
        .define("Engine.UnknownNativePropHolder", Some(fx.c.object), vec![])
        .unwrap();
    fx.w.space.classes.mark_native(stand_in_c).unwrap();
    let stand_in = fx.w.space.alloc(stand_in_c, "SI", None, Origin::Runtime).unwrap();
    assert_not_read(read_both(&mut fx, a_miss, stand_in).unwrap_err(), "native stand-in");
    let op_si = fx.property_attr("OPSI", stand_in, "NoSuchField");
    assert_not_read(read_both(&mut fx, op_si, stand_in).unwrap_err(), "native stand-in");

    // Non-finite float on ReadOnlyObjectProperty -> BadData.
    let pf = fx.w.space.prop(child_c, "PlainFloat").unwrap();
    fx.w.space.write(holder, PropAddr::scalar(pf), Value::Float(f32::INFINITY)).unwrap();
    assert_bad_data(read_both(&mut fx, a_f, holder).unwrap_err(), "non-finite");

    // Unloaded context on ReadOnlyObjectProperty: numeric property -> NotRead (zero loads), while missing or
    // non-numeric property (never dereferencing slots) -> 0.0 (zero loads). Same for ObjectProperty on missing/plain.
    let lazy_holder = fx
        .w
        .space
        .alloc_stand_in(child_c, "LazyHolder", Origin::Default { class: child_c })
        .unwrap();
    assert_not_read(read_both(&mut fx, a_i, lazy_holder).unwrap_err(), "is not loaded");
    assert_eq!(read_both(&mut fx, a_bool, lazy_holder).unwrap(), 0.0);
    assert_eq!(read_both(&mut fx, a_miss, lazy_holder).unwrap(), 0.0);
    let op_lazy_plain = fx.property_attr("OPLazyPlain", lazy_holder, "PlainFloat");
    let op_lazy_miss = fx.property_attr("OPLazyMiss", lazy_holder, "NoSuchField");
    assert_eq!(read_both(&mut fx, op_lazy_plain, lazy_holder).unwrap(), 0.0);
    assert_eq!(read_both(&mut fx, op_lazy_miss, lazy_holder).unwrap(), 0.0);

    // ParityMode::Reference: ReadOnlyObjectProperty refuses with unregistered-class NotRead (availability, value, base, storage).
    set_mode(&mut fx, ParityMode::Reference);
    let ro_res = sys.value_resolver(&fx.w.space, r_stack).unwrap();
    assert_not_read(
        ro_res.availability(&fx.w.space, r_stack, ParityMode::Reference).unwrap_err(),
        "value resolver class Engine.ReadOnlyObjectPropertyAttributeValueResolver",
    );
    assert_not_read(
        read_both(&mut fx, a_stack, gun).unwrap_err(),
        "value resolver class Engine.ReadOnlyObjectPropertyAttributeValueResolver",
    );
    assert_not_read(
        ro_res.storage(&sys, r_stack, gun, &mut EvalCx::new(&mut fx.w)).unwrap_err(),
        "value resolver class Engine.ReadOnlyObjectPropertyAttributeValueResolver",
    );
}

#[test]
fn off_resolvers_refuse_direct_and_inherited_skipped_properties_write_free() {
    use crate::api::{AttrError, AttrWorld, EvalCx, GlobalSlots, NumForms, WorldParts};
    use ow_core::{ObjectPath, ParityMode};
    use ow_core::rand::{CrtRand, CrtStream, Rand15};
    use ow_defs::DefStore;
    use ow_defs::identity::IdentityPolicy;
    use ow_object::heap::ObjectSpace;
    use ow_object::ids::{ObjRef, PropId};
    use ow_package::testkit::Export;
    use ow_package::testkit::script::ScriptToy;

    struct SkipWorld {
        space: ObjectSpace,
        defs: DefStore,
        slots: GlobalSlots,
        rng: CrtRand,
    }

    impl AttrWorld for SkipWorld {
        fn parts(&mut self) -> WorldParts<'_> {
            WorldParts::new(&mut self.space, Some(&mut self.defs))
        }
        fn globals(&mut self) -> Result<ObjRef, AttrError> {
            Err(AttrError::BadData {
                reason: "no globals in test".into(),
            })
        }
        fn game_info(&mut self) -> Result<Option<ObjRef>, AttrError> {
            Ok(None)
        }
        fn global_slots(&mut self) -> &mut GlobalSlots {
            &mut self.slots
        }
        fn attribute_changed(&mut self, _: ObjRef, _: PropId, _: NumForms) -> Result<(), AttrError> {
            Ok(())
        }
        fn rng(&mut self, _: CrtStream) -> Result<&mut dyn Rand15, AttrError> {
            Ok(&mut self.rng)
        }
    }

    let mut t = ScriptToy::with_imports(&["Class", "FloatProperty", "IntProperty", "NameProperty", "ByteProperty"]);
    let object = t.class("Object", 0);
    let ro_cls = t.class("ReadOnlyObjectPropertyAttributeValueResolver", object);
    t.prop("Name", ro_cls, "PropertyName", 0, 0);
    let holder_cls = t.class("ToyPropHolder", object);
    t.prop("Float", holder_cls, "PlainFloat", 0, 0);

    // Resolver targeting `PlainFloat`.
    let mut res_body = 0i32.to_le_bytes().to_vec();
    res_body.extend(t.p.name_tag("PropertyName", "PlainFloat"));
    res_body.extend_from_slice(&t.none);
    t.p.add_export_with(Export::new(ro_cls, "RoResolver", res_body));

    // Direct + archetype-inherited skipped `PlainFloat` on `ToyPropHolder`.
    let mut skip_body = 0i32.to_le_bytes().to_vec();
    skip_body.extend(t.p.int_tag("PlainFloat", 1));
    skip_body.extend_from_slice(&t.none);
    let skip_idx = t.p.add_export_with(Export::new(holder_cls, "SkippedHolder", skip_body));

    let mut child_body = 0i32.to_le_bytes().to_vec();
    child_body.extend_from_slice(&t.none);
    let mut child_exp = Export::new(holder_cls, "ChildSkippedHolder", child_body);
    child_exp.archetype = skip_idx;
    t.p.add_export_with(child_exp);

    let pkg = t.build();
    let dir = std::env::temp_dir().join(format!("ow_attr_skip_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut defs = DefStore::from_synthetic(
        &dir,
        &[("Engine.upk", pkg.as_slice())],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut space = ObjectSpace::new();
    let resolver = defs
        .find(&mut space, &ObjectPath::parse("Engine.RoResolver").unwrap())
        .unwrap()
        .unwrap();
    let direct = defs
        .find(&mut space, &ObjectPath::parse("Engine.SkippedHolder").unwrap())
        .unwrap()
        .unwrap();
    let child = defs
        .find(&mut space, &ObjectPath::parse("Engine.ChildSkippedHolder").unwrap())
        .unwrap()
        .unwrap();

    let mut w = SkipWorld {
        space,
        defs,
        slots: GlobalSlots::default(),
        rng: CrtRand::new(1),
    };
    let sys = crate::AttributeSystem::standard().unwrap();
    let ro = sys.value_resolver(&w.space, resolver).unwrap();
    for ctx in [direct, child] {
        let writes_before = w.space.heap.committed_writes();
        let err = ro
            .value(&sys, resolver, ctx, 0.0, &mut EvalCx::new(&mut w))
            .unwrap_err();
        assert_not_read(err, "skipped property PlainFloat");
        assert_eq!(w.space.heap.committed_writes(), writes_before);
    }
    let _ = std::fs::remove_dir_all(&dir);
}
