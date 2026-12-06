//! Tests of `GenerateUniqueID`, `ComputeMonetaryValue`, `GetCappedCurrencyAmount`, and `GetManufacturer`
//! (`NATIVE_INVENTORY_DEFINITION_GAPS.md` sections 2-3 & 6) on invented classes, objects, and numbers (AGENTS.md rule
//! 9), in both parity modes.

use std::rc::Rc;

use ow_attr::AttributeSystem;
use ow_attr::api::{AttrError, ContextResolver, EvalCx, ValueResolver};
use ow_core::notyet::Missing;
use ow_core::rand::{CrtStream, Rand15};
use ow_core::{ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_package::testkit::ints;
use ow_package::testkit::reflect::{toy_array_of, toy_struct};
use ow_package::testkit::script::ScriptToy;
use ow_vm::api::{FunctionDecl, StubPolicy, Vm};
use ow_vm::error::VmError;

use super::*;

/// A generator that returns the given values in turn.
struct Seq(Vec<u16>, usize);
impl Rand15 for Seq {
    fn rand15(&mut self) -> u16 {
        self.1 += 1;
        self.0[self.1 - 1]
    }
}

const CURRENCIES: [&str; 14] = [
    "CURRENCY_Credits",
    "CURRENCY_Eridium",
    "CURRENCY_SeraphCrystals",
    "CURRENCY_ToyReserved0",
    "CURRENCY_ToyReserved1",
    "CURRENCY_ToyReserved2",
    "CURRENCY_ToyReserved3",
    "CURRENCY_ToyReserved4",
    "CURRENCY_ToyReserved5",
    "CURRENCY_ToyReserved6",
    "CURRENCY_ToyReserved7",
    "CURRENCY_ToyReserved8",
    "CURRENCY_ToyReserved9",
    "CURRENCY_MAX",
];

struct T {
    vm: Vm,
    aid: StructId,
    wdata: StructId,
    idata: StructId,
    object: ClassId,
    definition: ClassId,
    plain_byte_definition: ClassId,
    short_enum_definition: ClassId,
    no_monetary_definition: ClassId,
    bad_currency_definition: ClassId,
    attribute: ClassId,
    base: ClassId,
    engine_weapon: ClassId,
    custom_weapon: ClassId,
    weapon: ClassId,
    dlc_weapon: ClassId,
    item: ClassId,
    dlc_item: ClassId,
    same: ClassId,
    worth: ClassId,
    unread: ClassId,
    next: u32,
}

/// A toy context resolver: the context is the source itself.
struct Same;
impl ContextResolver for Same {
    fn resolve(
        &self,
        _: &AttributeSystem,
        _: ObjRef,
        _: ObjRef,
        source: Option<ObjRef>,
        _: &mut EvalCx<'_>,
    ) -> Result<Option<ObjRef>, AttrError> {
        Ok(source)
    }
}

/// A toy value resolver: 30 on a `WillowInventory` context, a data error on any other, so a test sees which
/// context the evaluation was given.
struct Worth(ClassId);
impl ValueResolver for Worth {
    fn value(
        &self,
        _: &AttributeSystem,
        _: ObjRef,
        context: ObjRef,
        _: f32,
        cx: &mut EvalCx<'_>,
    ) -> Result<f32, AttrError> {
        let space = cx.world.parts().space;
        let class = space.heap.get(context)?.class;
        if space.classes.is_child_of(class, self.0) {
            Ok(30.0)
        } else {
            Err(AttrError::BadData {
                reason: "Worth: the context is not an inventory".into(),
            })
        }
    }
}

fn decl(space: &mut ObjectSpace, name: &str, kind: PropKind) -> PropertyDecl {
    PropertyDecl::new(space.names.intern(name), kind)
}

fn world(mode: ParityMode) -> T {
    let mut space = ObjectSpace::new();
    let object = space.classes.define("Core.Object", None, vec![]).unwrap();
    let obj = PropKind::Object { class: object };
    let st = |space: &mut ObjectSpace, path: &str, fields: Vec<(&str, PropKind)>| {
        let d = fields.into_iter().map(|(n, k)| decl(space, n, k)).collect();
        space.classes.define_struct(path, None, d).unwrap()
    };
    let aid = st(
        &mut space,
        "Engine.AttributeInitializationDefinition.AttributeInitializationData",
        vec![
            ("BaseValueConstant", PropKind::Float),
            ("BaseValueAttribute", obj.clone()),
            ("InitializationDefinition", obj.clone()),
            ("BaseValueScaleConstant", PropKind::Float),
        ],
    );
    let objs = PropKind::Array(Box::new(obj.clone()));
    let chains = vec![
        decl(&mut space, "ContextResolverChain", objs.clone()),
        decl(&mut space, "ValueResolverChain", objs),
    ];
    let attribute = space
        .classes
        .define("Engine.AttributeDefinition", Some(object), chains)
        .unwrap();
    let same = space.classes.define("Test.Same", Some(object), vec![]).unwrap();
    let worth = space.classes.define("Test.Worth", Some(object), vec![]).unwrap();
    let unread = space.classes.define("Test.Unread", Some(object), vec![]).unwrap();
    let names = CURRENCIES.iter().map(|n| space.names.intern(n)).collect();
    let currency = space
        .classes
        .define_enum("Engine.WillowInventoryDefinition.ECurrencyType", names)
        .unwrap();
    let short_names = ["TOY_A", "TOY_B"]
        .iter()
        .map(|n| space.names.intern(n))
        .collect();
    let short_enum = space
        .classes
        .define_enum("Test.ShortCurrencyEnum", short_names)
        .unwrap();

    // Cooked `Engine.WillowInventoryDefinition` base + standard definition class with MonetaryValue & FormOfCurrency.
    let def_root = space
        .classes
        .define(INVENTORY_DEFINITION_BASE, Some(object), vec![])
        .unwrap();
    let d = vec![
        decl(&mut space, "MonetaryValue", PropKind::Struct(aid)),
        decl(
            &mut space,
            "FormOfCurrency",
            PropKind::Byte {
                enum_: Some(currency),
            },
        ),
    ];
    let definition = space
        .classes
        .define("WillowGame.WeaponTypeDefinition", Some(def_root), d)
        .unwrap();
    let d_plain = vec![
        decl(&mut space, "MonetaryValue", PropKind::Struct(aid)),
        decl(&mut space, "FormOfCurrency", PropKind::Byte { enum_: None }),
    ];
    let plain_byte_definition = space
        .classes
        .define("Test.PlainByteCurrencyDef", Some(def_root), d_plain)
        .unwrap();
    let d_short = vec![
        decl(&mut space, "MonetaryValue", PropKind::Struct(aid)),
        decl(
            &mut space,
            "FormOfCurrency",
            PropKind::Byte {
                enum_: Some(short_enum),
            },
        ),
    ];
    let short_enum_definition = space
        .classes
        .define("Test.ShortEnumCurrencyDef", Some(def_root), d_short)
        .unwrap();
    let d_nomon = vec![decl(&mut space, "FormOfCurrency", PropKind::Byte { enum_: None })];
    let no_monetary_definition = space
        .classes
        .define("Test.NoMonetaryDef", Some(def_root), d_nomon)
        .unwrap();
    let d_badcur = vec![
        decl(&mut space, "MonetaryValue", PropKind::Struct(aid)),
        decl(&mut space, "FormOfCurrency", PropKind::Int),
    ];
    let bad_currency_definition = space
        .classes
        .define("Test.BadCurrencyDef", Some(def_root), d_badcur)
        .unwrap();

    let wdata = st(
        &mut space,
        "WillowGame.WillowWeaponTypes.WeaponDefinitionData",
        vec![
            ("WeaponTypeDefinition", obj.clone()),
            ("ManufacturerDefinition", obj.clone()),
        ],
    );
    let idata = st(
        &mut space,
        "WillowGame.WillowItemTypes.ItemDefinitionData",
        vec![
            ("ItemDefinition", obj.clone()),
            ("ManufacturerDefinition", obj.clone()),
        ],
    );
    let base = space
        .classes
        .define(INVENTORY_BASE, Some(object), vec![])
        .unwrap();
    let engine_weapon = space
        .classes
        .define("Engine.Weapon", Some(base), vec![])
        .unwrap();
    let custom_weapon = space
        .classes
        .define("Test.CustomWeapon", Some(engine_weapon), vec![])
        .unwrap();
    let d = vec![decl(&mut space, "DefinitionData", PropKind::Struct(wdata))];
    let weapon = space
        .classes
        .define(WILLOW_WEAPON, Some(engine_weapon), d)
        .unwrap();
    let dlc_weapon = space
        .classes
        .define("Test.DlcWeapon", Some(weapon), vec![])
        .unwrap();
    let d = vec![decl(&mut space, "DefinitionData", PropKind::Struct(idata))];
    let item = space.classes.define(WILLOW_ITEM, Some(base), d).unwrap();
    let equip = space
        .classes
        .define("WillowGame.WillowEquipAbleItem", Some(item), vec![])
        .unwrap();
    let dlc_item = space
        .classes
        .define("Test.DlcItem", Some(equip), vec![])
        .unwrap();

    let attrs = AttributeSystem::new_empty()
        .with_context_resolver("Test.Same", Same)
        .unwrap()
        .with_value_resolver("Test.Worth", Worth(base))
        .unwrap();
    let mut vm = Vm::new(space, DefStore::new_empty(), Rc::new(attrs), mode);
    vm.stub_policy = StubPolicy::refuse_all();
    vm.audit_native_shadows();
    for (path, result) in [
        (GENERATE_UNIQUE_ID, PropKind::Int),
        (COMPUTE_MONETARY_VALUE, PropKind::Int),
        (GET_MANUFACTURER, obj.clone()),
        (GET_INVENTORY_DEFINITION, obj.clone()),
        (GET_INVENTORY_SPACE_REQUIREMENT, PropKind::Int),
    ] {
        let key = format!("WillowInventory.{}()", path.rsplit('.').next().unwrap());
        let mut f = FunctionDecl::native(ObjectPath::parse(path).unwrap(), key).with_owner(base);
        f.result = Some(decl(&mut vm.space, "ReturnValue", result).with_flags(PropertyDecl::RETURN));
        vm.declare_function(f).unwrap();
    }
    let mut cap_f = FunctionDecl::native(
        ObjectPath::parse(GET_CAPPED_CURRENCY_AMOUNT).unwrap(),
        "WillowInventory.GetCappedCurrencyAmount(byte,int)",
    )
    .with_owner(base);
    cap_f.params = vec![
        decl(
            &mut vm.space,
            "FormOfCurrency",
            PropKind::Byte { enum_: Some(currency) },
        )
        .with_flags(PropertyDecl::PARAM),
        decl(&mut vm.space, "Amount", PropKind::Int).with_flags(PropertyDecl::PARAM),
    ];
    cap_f.result =
        Some(decl(&mut vm.space, "ReturnValue", PropKind::Int).with_flags(PropertyDecl::RETURN));
    vm.declare_function(cap_f).unwrap();

    register(&mut vm).unwrap();
    assert!(
        vm.native_shadows().is_empty(),
        "definition::register must incur zero native shadows: {:?}",
        vm.native_shadows()
    );
    T {
        vm,
        aid,
        wdata,
        idata,
        object,
        definition,
        plain_byte_definition,
        short_enum_definition,
        no_monetary_definition,
        bad_currency_definition,
        attribute,
        base,
        engine_weapon,
        custom_weapon,
        weapon,
        dlc_weapon,
        item,
        dlc_item,
        same,
        worth,
        unread,
        next: 0,
    }
}

impl T {
    fn obj(&mut self, class: ClassId) -> ObjRef {
        self.next += 1;
        self.vm
            .space
            .alloc(class, &format!("O{}", self.next), None, Origin::Runtime)
            .unwrap()
    }

    fn set(&mut self, o: ObjRef, name: &str, v: Value) {
        let class = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(class, name).unwrap();
        self.vm.space.write(o, PropAddr::scalar(p), v).unwrap();
    }

    fn definition_of_class(
        &mut self,
        class: ClassId,
        value: f32,
        scale: f32,
        form: u8,
        attribute: bool,
    ) -> ObjRef {
        let d = self.obj(class);
        let a = if attribute {
            Some(self.obj(self.attribute))
        } else {
            None
        };
        let init = Value::structure(
            self.aid,
            vec![
                Value::Float(value),
                Value::Object(a),
                Value::Object(None),
                Value::Float(scale),
            ],
        );
        self.set(d, "MonetaryValue", init);
        self.set(d, "FormOfCurrency", Value::Byte(form));
        d
    }

    fn definition(&mut self, value: f32, scale: f32, form: u8, attribute: bool) -> ObjRef {
        self.definition_of_class(self.definition, value, scale, form, attribute)
    }

    fn attribute_of(&mut self, d: ObjRef) -> ObjRef {
        let class = self.vm.space.heap.get(d).unwrap().class;
        let p = self.vm.space.prop(class, "MonetaryValue").unwrap();
        let v = self.vm.space.read(d, PropAddr::scalar(p)).unwrap();
        match ow_attr::eval::init_data(&self.vm.space, &v).unwrap().base_value_attribute {
            Some(a) => a,
            None => panic!("a definition without an attribute"),
        }
    }

    fn weapon_of(
        &mut self,
        class: ClassId,
        definition: Option<ObjRef>,
        manufacturer: Option<ObjRef>,
    ) -> ObjRef {
        let w = self.obj(class);
        let data = Value::structure(
            self.wdata,
            vec![Value::Object(definition), Value::Object(manufacturer)],
        );
        self.set(w, "DefinitionData", data);
        w
    }

    fn weapon(&mut self, definition: Option<ObjRef>, manufacturer: Option<ObjRef>) -> ObjRef {
        self.weapon_of(self.weapon, definition, manufacturer)
    }

    fn item_of(
        &mut self,
        class: ClassId,
        definition: Option<ObjRef>,
        manufacturer: Option<ObjRef>,
    ) -> ObjRef {
        let i = self.obj(class);
        let data = Value::structure(
            self.idata,
            vec![Value::Object(definition), Value::Object(manufacturer)],
        );
        self.set(i, "DefinitionData", data);
        i
    }

    fn item(&mut self, definition: Option<ObjRef>, manufacturer: Option<ObjRef>) -> ObjRef {
        self.item_of(self.item, definition, manufacturer)
    }

    fn call(&mut self, path: &str, this: ObjRef) -> Result<Value, VmError> {
        let f = self.vm.find_function(path)?;
        Ok(self.vm.call(f, Some(this), vec![])?.ret)
    }

    fn call_args(&mut self, path: &str, this: Option<ObjRef>, args: Vec<Value>) -> Result<Value, VmError> {
        let f = self.vm.find_function(path)?;
        Ok(self.vm.call(f, this, args)?.ret)
    }

    fn value_of(&mut self, value: f32, scale: f32, form: u8) -> Result<Value, VmError> {
        let d = self.definition(value, scale, form, false);
        let w = self.weapon(Some(d), None);
        self.call(COMPUTE_MONETARY_VALUE, w)
    }
}

#[test]
fn the_unique_id_is_two_draws_low_half_first_and_never_zero() {
    assert_eq!(unique_id(&mut Seq(vec![0x1234, 0x0005], 0)), 0x0005_1234);
    assert_eq!(unique_id(&mut Seq(vec![0, 0], 0)), 1, "0 becomes 1");
    assert_eq!(
        unique_id(&mut Seq(vec![0, 1], 0)),
        0x1_0000,
        "only 0 is changed"
    );
    let top = unique_id(&mut Seq(vec![32767, 32767], 0));
    assert_eq!(top, 0x7FFF_7FFF);
    assert_eq!(top & (1 << 15 | 1 << 31), 0, "bits 15 and 31 stay clear");
}

#[test]
fn generate_unique_id_draws_two_from_the_loot_stream_only_in_off() {
    let mut t = world(ParityMode::Off);
    let w = t.weapon(None, None);
    let mut expect = t.vm.rng.crt(ID_STREAM).clone();
    let other = t.vm.rng.crt(CrtStream::AttributeVariance).clone();
    for _ in 0..3 {
        let want = unique_id(&mut expect);
        assert_eq!(t.call(GENERATE_UNIQUE_ID, w).unwrap(), Value::Int(want));
    }
    assert_eq!(*t.vm.rng.crt(ID_STREAM), expect, "two draws a call, from LootPool");
    assert_eq!(*t.vm.rng.crt(CrtStream::AttributeVariance), other, "no other stream moves");
    assert_eq!(ID_STREAM, CrtStream::LootPool);
}

#[test]
fn the_monetary_value_truncates_sse2_and_caps_by_raw_currency_byte() {
    let mut t = world(ParityMode::Off);
    // Finite truncation toward zero and caps across all 13 currency slots + 13..=255.
    assert_eq!(t.value_of(-12.9, 1.0, 0).unwrap(), Value::Int(-12));
    assert_eq!(t.value_of(42.9, 1.0, 0).unwrap(), Value::Int(42));
    assert_eq!(t.value_of(12.9, 2.0, 0).unwrap(), Value::Int(25));
    assert_eq!(t.value_of(-2_147_483_648.0, 1.0, 0).unwrap(), Value::Int(i32::MIN));
    assert_eq!(t.value_of(2_147_483_520.0, 1.0, 0).unwrap(), Value::Int(CREDITS_CAP));
    assert_eq!(t.value_of(600.0, 1.0, 1).unwrap(), Value::Int(ERIDIUM_CAP));
    assert_eq!(t.value_of(499.0, 1.0, 1).unwrap(), Value::Int(499));
    for byte in 2..=12u8 {
        assert_eq!(t.value_of(2000.0, 1.0, byte).unwrap(), Value::Int(OTHER_CAP), "byte {byte}");
    }
    for byte in [13u8, 14, 255] {
        assert_eq!(t.value_of(2000.0, 1.0, byte).unwrap(), Value::Int(0), "byte {byte}");
        assert_eq!(t.value_of(-12.9, 1.0, byte).unwrap(), Value::Int(0), "negative byte {byte}");
    }

    // SSE2 indefinite sentinel (-2,147,483,648) for NaN, +/-Inf, >= 2^31, < -2^31 under bytes 0..=12,
    // and 0 unconditionally under bytes 13..=255.
    for edge in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 2_147_483_648.0, -3.0e9] {
        for byte in [0u8, 1, 2, 12] {
            assert_eq!(
                t.value_of(edge, 1.0, byte).unwrap(),
                Value::Int(i32::MIN),
                "edge={edge} byte={byte}"
            );
        }
        for byte in [13u8, 14, 255] {
            assert_eq!(
                t.value_of(edge, 1.0, byte).unwrap(),
                Value::Int(0),
                "edge={edge} byte={byte}"
            );
        }
    }

    // Works identically with a synthetic short/renamed enum or plain byte (no enum name/length check).
    for cls in [t.plain_byte_definition, t.short_enum_definition] {
        let d0 = t.definition_of_class(cls, 1.0e9, 1.0, 0, false);
        let w0 = t.weapon(Some(d0), None);
        assert_eq!(t.call(COMPUTE_MONETARY_VALUE, w0).unwrap(), Value::Int(CREDITS_CAP));
        let d1 = t.definition_of_class(cls, 600.0, 1.0, 1, false);
        let w1 = t.weapon(Some(d1), None);
        assert_eq!(t.call(COMPUTE_MONETARY_VALUE, w1).unwrap(), Value::Int(ERIDIUM_CAP));
        let d12 = t.definition_of_class(cls, 1500.0, 1.0, 12, false);
        let w12 = t.weapon(Some(d12), None);
        assert_eq!(t.call(COMPUTE_MONETARY_VALUE, w12).unwrap(), Value::Int(OTHER_CAP));
        let d13 = t.definition_of_class(cls, 1500.0, 1.0, 13, false);
        let w13 = t.weapon(Some(d13), None);
        assert_eq!(t.call(COMPUTE_MONETARY_VALUE, w13).unwrap(), Value::Int(0));
    }

    // An item and DLC descendants read their ItemDefinition / WeaponTypeDefinition identically.
    let d = t.definition(42.5, 1.0, 0, false);
    let i = t.item(Some(d), None);
    assert_eq!(t.call(COMPUTE_MONETARY_VALUE, i).unwrap(), Value::Int(42));
    let di = t.item_of(t.dlc_item, Some(d), None);
    assert_eq!(t.call(COMPUTE_MONETARY_VALUE, di).unwrap(), Value::Int(42));
    let dw = t.weapon_of(t.dlc_weapon, Some(d), None);
    assert_eq!(t.call(COMPUTE_MONETARY_VALUE, dw).unwrap(), Value::Int(42));
}

#[test]
fn get_capped_currency_amount_shares_the_13_entry_table() {
    let mut t = world(ParityMode::Off);
    let before = (t.vm.space.heap.committed_writes(), t.vm.rng.draws(), t.vm.defs.load_transitions());
    // Static call with this = None.
    assert_eq!(
        t.call_args(GET_CAPPED_CURRENCY_AMOUNT, None, vec![Value::Byte(0), Value::Int(120_000_000)]).unwrap(),
        Value::Int(CREDITS_CAP)
    );
    assert_eq!(
        t.call_args(GET_CAPPED_CURRENCY_AMOUNT, None, vec![Value::Byte(1), Value::Int(999)]).unwrap(),
        Value::Int(ERIDIUM_CAP)
    );
    assert_eq!(
        t.call_args(GET_CAPPED_CURRENCY_AMOUNT, None, vec![Value::Byte(2), Value::Int(1500)]).unwrap(),
        Value::Int(OTHER_CAP)
    );
    assert_eq!(
        t.call_args(GET_CAPPED_CURRENCY_AMOUNT, None, vec![Value::Byte(12), Value::Int(-50)]).unwrap(),
        Value::Int(-50)
    );
    for b in [13u8, 14, 255] {
        assert_eq!(
            t.call_args(GET_CAPPED_CURRENCY_AMOUNT, None, vec![Value::Byte(b), Value::Int(100)]).unwrap(),
            Value::Int(0)
        );
        assert_eq!(
            t.call_args(GET_CAPPED_CURRENCY_AMOUNT, None, vec![Value::Byte(b), Value::Int(i32::MIN)]).unwrap(),
            Value::Int(0)
        );
    }
    assert_eq!(
        (t.vm.space.heap.committed_writes(), t.vm.rng.draws(), t.vm.defs.load_transitions()),
        before,
        "zero writes, draws, or loads"
    );
}

#[test]
fn null_definition_base_classes_and_ordering_and_schema_preflight() {
    let mut t = world(ParityMode::Off);
    // Engine.WillowInventory, Engine.Weapon, Test.CustomWeapon, and weapon/item with null definition all return 0
    // with zero writes, draws, or loads.
    let base = t.obj(t.base);
    let ew = t.obj(t.engine_weapon);
    let cw = t.obj(t.custom_weapon);
    let w_null = t.weapon(None, None);
    let i_null = t.item(None, None);
    for inv in [base, ew, cw, w_null, i_null] {
        let before = (t.vm.space.heap.committed_writes(), t.vm.rng.draws(), t.vm.defs.load_transitions());
        assert_eq!(t.call(COMPUTE_MONETARY_VALUE, inv).unwrap(), Value::Int(0));
        assert_eq!(
            (t.vm.space.heap.committed_writes(), t.vm.rng.draws(), t.vm.defs.load_transitions()),
            before
        );
    }

    // Ordering: an unread attribute resolver inside MonetaryValue still propagates NotYet even when FormOfCurrency == 13.
    let d = t.definition(5.0, 1.0, 13, true);
    let a = t.attribute_of(d);
    let unread = t.obj(t.unread);
    t.set(a, "ContextResolverChain", Value::array(vec![Value::Object(Some(unread))]));
    let w = t.weapon(Some(d), None);
    match t.call(COMPUTE_MONETARY_VALUE, w) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert!(n.to_string().contains("context resolver class Test.Unread"), "{n}");
        }
        other => panic!("expected evaluator NotYet even under CURRENCY_MAX, got {other:?}"),
    }

    // Schema preflight: non-WillowInventoryDefinition, missing MonetaryValue, or non-byte FormOfCurrency fail with a
    // data error (VmError::Script, NOT NotRead).
    let non_def = t.obj(t.object);
    let w_non_def = t.weapon(Some(non_def), None);
    assert!(matches!(t.call(COMPUTE_MONETARY_VALUE, w_non_def), Err(VmError::Script { .. })));

    let no_mon = t.obj(t.no_monetary_definition);
    let w_no_mon = t.weapon(Some(no_mon), None);
    assert!(matches!(t.call(COMPUTE_MONETARY_VALUE, w_no_mon), Err(VmError::Script { .. })));

    let bad_cur = t.obj(t.bad_currency_definition);
    let w_bad_cur = t.weapon(Some(bad_cur), None);
    assert!(matches!(t.call(COMPUTE_MONETARY_VALUE, w_bad_cur), Err(VmError::Script { .. })));

    // Non-WillowInventory receiver -> data error.
    let non_inv = t.obj(t.object);
    assert!(matches!(t.call(COMPUTE_MONETARY_VALUE, non_inv), Err(VmError::Script { .. })));
    assert!(matches!(t.call(GET_MANUFACTURER, non_inv), Err(VmError::Script { .. })));
}

#[test]
fn get_manufacturer_follows_class_hierarchy_across_base_weapon_and_item_trees() {
    let mut t = world(ParityMode::Off);
    let m = t.obj(t.definition);
    let w = t.weapon(None, Some(m));
    assert_eq!(t.call(GET_MANUFACTURER, w).unwrap(), Value::Object(Some(m)));
    let dw = t.weapon_of(t.dlc_weapon, None, Some(m));
    assert_eq!(t.call(GET_MANUFACTURER, dw).unwrap(), Value::Object(Some(m)));
    let i = t.item(None, Some(m));
    assert_eq!(t.call(GET_MANUFACTURER, i).unwrap(), Value::Object(Some(m)));
    let di = t.item_of(t.dlc_item, None, Some(m));
    assert_eq!(t.call(GET_MANUFACTURER, di).unwrap(), Value::Object(Some(m)));
    let none = t.item(None, None);
    assert_eq!(t.call(GET_MANUFACTURER, none).unwrap(), Value::Object(None));

    // Engine.WillowInventory, Engine.Weapon, and Test.CustomWeapon return None with zero writes/draws and empty log.
    for cls in [t.base, t.engine_weapon, t.custom_weapon] {
        let o = t.obj(cls);
        let before = (t.vm.space.heap.committed_writes(), t.vm.rng.draws());
        assert_eq!(t.call(GET_MANUFACTURER, o).unwrap(), Value::Object(None));
        assert_eq!((t.vm.space.heap.committed_writes(), t.vm.rng.draws()), before);
        assert!(t.vm.log.is_empty());
    }
}

#[test]
fn reference_leaves_all_natives_unbound() {
    let mut t = world(ParityMode::Reference);
    let w = t.weapon(None, None);
    let before = t.vm.rng.crt(ID_STREAM).clone();
    for path in [
        GENERATE_UNIQUE_ID,
        COMPUTE_MONETARY_VALUE,
        GET_MANUFACTURER,
        GET_INVENTORY_DEFINITION,
        GET_INVENTORY_SPACE_REQUIREMENT,
    ] {
        match t.call(path, w) {
            Err(VmError::UnboundNative(key)) => assert!(key.starts_with("WillowInventory."), "{key}"),
            other => panic!("{path}: expected UnboundNative, got {other:?}"),
        }
    }
    match t.call_args(GET_CAPPED_CURRENCY_AMOUNT, None, vec![Value::Byte(0), Value::Int(10)]) {
        Err(VmError::UnboundNative(key)) => assert!(key.starts_with("WillowInventory."), "{key}"),
        other => panic!("GetCappedCurrencyAmount: expected UnboundNative, got {other:?}"),
    }
    assert_eq!(*t.vm.rng.crt(ID_STREAM), before, "nothing drawn");
}

#[test]
fn an_attribute_value_is_evaluated_with_the_inventory_as_context() {
    let mut t = world(ParityMode::Off);
    let d = t.definition(5.0, 2.0, 0, true);
    let a = t.attribute_of(d);
    let (same, worth) = (t.obj(t.same), t.obj(t.worth));
    t.set(a, "ContextResolverChain", Value::array(vec![Value::Object(Some(same))]));
    t.set(a, "ValueResolverChain", Value::array(vec![Value::Object(Some(worth))]));
    let w = t.weapon(Some(d), None);
    assert_eq!(t.call(COMPUTE_MONETARY_VALUE, w).unwrap(), Value::Int(60), "30 x 2 on the weapon");
    let i = t.item(Some(d), None);
    assert_eq!(t.call(COMPUTE_MONETARY_VALUE, i).unwrap(), Value::Int(60), "and on an item");
    // Empty context chain resolves no context: constant stays base (5 x 2).
    let d = t.definition(5.0, 2.0, 0, true);
    let w = t.weapon(Some(d), None);
    assert_eq!(t.call(COMPUTE_MONETARY_VALUE, w).unwrap(), Value::Int(10));
}

#[test]
fn monetary_value_marks_partial_writes_when_not_yet_follows_hydration() {
    let imports: &[&str] = &[
        "Class",
        "ScriptStruct",
        "FloatProperty",
        "ByteProperty",
        "ObjectProperty",
        "StructProperty",
        "ArrayProperty",
    ];
    let engine_pkg = {
        let mut t = ScriptToy::with_imports(imports);
        let object = t.class("Object", 0);
        let init_struct = toy_struct(&mut t, object, "AttributeInitializationData", None);
        t.prop("Float", init_struct, "BaseValueConstant", 0, 0);
        t.prop("Object", init_struct, "BaseValueAttribute", 0, object);
        t.prop("Object", init_struct, "InitializationDefinition", 0, object);
        t.prop("Float", init_struct, "BaseValueScaleConstant", 0, 0);

        let attr_cls = t.class("AttributeDefinition", object);
        toy_array_of(&mut t, attr_cls, "ContextResolverChain", "Object", object);
        toy_array_of(&mut t, attr_cls, "ValueResolverChain", "Object", object);
        t.class("UnregisteredCtxResolver", object);

        let inv_base = t.class("WillowInventory", object);
        let weapon_base = t.class("Weapon", inv_base);
        let def_base = t.class("WillowInventoryDefinition", object);
        t.prop("Struct", def_base, "MonetaryValue", 0, init_struct);
        t.prop("Byte", def_base, "FormOfCurrency", 0, 0);

        let _ = weapon_base;
        t.build()
    };
    let willow_pkg = {
        let mut t = ScriptToy::with_imports(imports);
        let engine = t.p.add_import("Core", "Package", 0, "Engine");
        let object = t.p.add_import("Core", "Class", engine, "Object");
        let weapon_base = t.p.add_import("Core", "Class", engine, "Weapon");
        let def_base = t.p.add_import("Core", "Class", engine, "WillowInventoryDefinition");
        let attr_cls = t.p.add_import("Core", "Class", engine, "AttributeDefinition");
        let bad_ctx_cls = t.p.add_import("Core", "Class", engine, "UnregisteredCtxResolver");

        let willow_weapon = t.class("WillowWeapon", weapon_base);
        let wdata = toy_struct(&mut t, willow_weapon, "WeaponDefinitionData", None);
        t.prop("Object", wdata, "WeaponTypeDefinition", 0, def_base);
        t.prop("Object", wdata, "ManufacturerDefinition", 0, object);
        t.prop("Struct", willow_weapon, "DefinitionData", 0, wdata);

        let wtype_cls = t.class("WeaponTypeDefinition", def_base);

        // Build an attribute whose ContextResolverChain holds an unregistered context resolver so
        // `evaluate_init` fails with `NotYet { NotRead }` inside `resolve_context` BEFORE `fold`.
        let mut r_payload = ints(&[0]);
        r_payload.extend_from_slice(&t.none);
        let bad_ctx_exp = t.p.add_export(bad_ctx_cls, "BadCtx", r_payload);

        let mut a_payload = ints(&[0]);
        a_payload.extend(t.p.array_tag("ContextResolverChain", 1, &bad_ctx_exp.to_le_bytes()));
        a_payload.extend_from_slice(&t.none);
        let attr_exp = t.p.add_export(attr_cls, "BadAttr", a_payload);

        let mut mv_body = Vec::new();
        mv_body.extend(t.p.float_tag("BaseValueConstant", 10.0));
        mv_body.extend(t.p.object_tag("BaseValueAttribute", attr_exp));
        mv_body.extend(t.p.float_tag("BaseValueScaleConstant", 1.0));
        mv_body.extend_from_slice(&t.none);

        let mut d_payload = ints(&[0]);
        d_payload.extend(t.p.struct_tag("MonetaryValue", "AttributeInitializationData", &mv_body));
        d_payload.extend(t.p.byte_tag("FormOfCurrency", 0));
        d_payload.extend_from_slice(&t.none);
        let def_exp = t.p.add_export(wtype_cls, "CookedBadMoneyDef", d_payload);

        let holder = t.class("ToyMoneyHolder", object);
        t.prop("Object", holder, "Def", 0, def_base);
        let mut h = ints(&[0]);
        h.extend(t.p.object_tag("Def", def_exp));
        h.extend_from_slice(&t.none);
        t.p.add_export(holder, "HolderObj", h);

        t.build()
    };

    let dir = std::env::temp_dir().join(format!(
        "ow-inv-def-money-partial-{}",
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

    let holder = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("WillowGame.HolderObj").unwrap())
        .unwrap()
        .unwrap();
    let def_obj = {
        let cls = vm.space.heap.get(holder).unwrap().class;
        let p = vm.space.prop(cls, "Def").unwrap();
        match vm.space.read(holder, PropAddr::scalar(p)).unwrap() {
            Value::Object(Some(o)) => *o,
            other => panic!("Def: {other:?}"),
        }
    };
    assert!(vm.defs.is_unloaded(&vm.space, def_obj));

    let weapon_cls = vm.find_class("WillowGame.WillowWeapon").unwrap();
    let weapon = vm
        .space
        .alloc(weapon_cls, "Wep", None, Origin::Runtime)
        .unwrap();
    let p_data = vm.space.prop(weapon_cls, "DefinitionData").unwrap();
    let mut data_val = vm.space.read(weapon, PropAddr::scalar(p_data)).unwrap().clone();
    let wdata_ty = data_val.as_struct().unwrap().ty;
    let wtype_field = vm
        .space
        .classes
        .struct_layout(wdata_ty)
        .unwrap()
        .field(vm.space.names.find("WeaponTypeDefinition").unwrap())
        .unwrap()
        .0;
    data_val.struct_mut().unwrap().fields[wtype_field as usize] = Value::Object(Some(def_obj));
    vm.space.write(weapon, PropAddr::scalar(p_data), data_val).unwrap();

    // First call: hydrates `def_obj` (load_transitions moves), then fails in `resolve_context` before `fold` ->
    // `NotYet` MUST carry `after_partial_writes`.
    match monetary_value_of(&mut vm, weapon) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotRead, "{n}");
            assert!(
                ow_core::notyet::is_partial_writes(&n.what),
                "expected partial-writes mark after hydrating definition, got: {n}"
            );
        }
        other => panic!("expected NotYet after partial writes, got {other:?}"),
    }
    assert!(!vm.defs.is_unloaded(&vm.space, def_obj), "definition was hydrated");

    // Second call: `def_obj` (and its attribute/resolver) are now already resident; zero writes/loads occur ->
    // `NotYet` MUST stay unmarked.
    let before = write_marks(&vm);
    match monetary_value_of(&mut vm, weapon) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotRead, "{n}");
            assert_eq!(write_marks(&vm), before, "no writes on already-resident retry");
            assert!(
                !ow_core::notyet::is_partial_writes(&n.what),
                "already-resident NotYet with zero writes must stay unmarked, got: {n}"
            );
        }
        other => panic!("expected unmarked NotYet on resident retry, got {other:?}"),
    }

    let _ = std::fs::remove_dir_all(&dir);
}

/// Direct and inherited skipped properties (`DefStore::is_skipped_or_inherited`) refuse with `NotYet { NotRead }`
/// across `inventory_definition_of`, `monetary_value_of`, and `definition_space_requirement_of`, and undefined
/// receiver/definition class stubs refuse write-free with `NotYet { NotRead }`.
#[test]
fn skipped_direct_and_inherited_props_and_undefined_stubs_refuse_not_read() {
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::reflect::toy_struct;
    use ow_package::testkit::script::ScriptToy;
    use ow_package::testkit::{Export, PackageBuilder};

    let imports = &[
        "Class",
        "ScriptStruct",
        "Enum",
        "StructProperty",
        "ObjectProperty",
        "FloatProperty",
        "ByteProperty",
        "BoolProperty",
        "IntProperty",
    ];
    let eng_bytes = {
        let mut t = ScriptToy::with_imports(imports);
        let object = t.class("Object", 0);
        let init_struct = toy_struct(&mut t, object, "AttributeInitializationData", None);
        t.prop("Float", init_struct, "BaseValueConstant", 0, 0);
        t.prop("Object", init_struct, "BaseValueAttribute", 0, object);
        t.prop("Object", init_struct, "InitializationDefinition", 0, object);
        t.prop("Float", init_struct, "BaseValueScaleConstant", 0, 0);
        let _inv_base = t.class("WillowInventory", object);
        let def_base = t.class("WillowInventoryDefinition", object);
        t.prop("Struct", def_base, "MonetaryValue", 0, init_struct);
        t.prop("Byte", def_base, "FormOfCurrency", 0, 0);
        t.build()
    };
    let willow_bytes = {
        let mut t = ScriptToy::with_imports(imports);
        let engine = t.p.add_import("Core", "Package", 0, "Engine");
        let object = t.p.add_import("Core", "Class", engine, "Object");
        let inv_base = t.p.add_import("Core", "Class", engine, "WillowInventory");
        let def_base = t.p.add_import("Core", "Class", engine, "WillowInventoryDefinition");
        let weapon_cls = t.class("WillowWeapon", inv_base);
        let wdd_ty = toy_struct(&mut t, weapon_cls, "WeaponDefinitionData", None);
        t.prop("Object", wdd_ty, "WeaponTypeDefinition", 0, def_base);
        t.prop("Object", wdd_ty, "ManufacturerDefinition", 0, object);
        t.prop("Struct", weapon_cls, "DefinitionData", 0, wdd_ty);
        let usable_cls = t.class("UsableItemDefinition", def_base);
        t.prop("Bool", usable_cls, "bPlayerUseItemOnPickup", 0, 0);
        t.prop("Bool", usable_cls, "bAIUseItemOnPickup", 0, 0);
        t.build()
    };

    let mut p = PackageBuilder::new_empty();
    let pkg_willow = p.add_import("Core", "Package", 0, "WillowGame");
    let cls_weap = p.add_import("Core", "Class", pkg_willow, "WillowWeapon");
    let cls_usable = p.add_import("Core", "Class", pkg_willow, "UsableItemDefinition");
    let none = p.none();

    // Direct + inherited skipped DefinitionData on WillowWeapon.
    let mut w_arch_body = 0i32.to_le_bytes().to_vec();
    w_arch_body.extend(p.tag("DefinitionData", "IntProperty", &[0u8; 8]));
    w_arch_body.extend_from_slice(&none);
    let w_arch = p.add_export(cls_weap, "Weap_DirectSkip", w_arch_body);
    let mut w_child_body = 0i32.to_le_bytes().to_vec();
    w_child_body.extend_from_slice(&none);
    let mut w_child = Export::new(cls_weap, "Weap_InheritedSkip", w_child_body);
    w_child.archetype = w_arch;
    p.add_export_with(w_child);

    // Direct + inherited skipped bPlayerUseItemOnPickup and FormOfCurrency on UsableItemDefinition.
    let mut u_arch_body = 0i32.to_le_bytes().to_vec();
    u_arch_body.extend(p.tag("bPlayerUseItemOnPickup", "IntProperty", &[0u8; 8]));
    u_arch_body.extend(p.tag("FormOfCurrency", "IntProperty", &[0u8; 8]));
    u_arch_body.extend_from_slice(&none);
    let u_arch = p.add_export(cls_usable, "Usable_DirectSkip", u_arch_body);
    let mut u_child_body = 0i32.to_le_bytes().to_vec();
    u_child_body.extend_from_slice(&none);
    let mut u_child = Export::new(cls_usable, "Usable_InheritedSkip", u_child_body);
    u_child.archetype = u_arch;
    p.add_export_with(u_child);
    let gd_bytes = p.build();

    let dir = std::env::temp_dir().join(format!("ow-inv-def-skip-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let defs = DefStore::from_synthetic(
        &dir,
        &[
            ("Engine.upk", eng_bytes.as_slice()),
            ("WillowGame.upk", willow_bytes.as_slice()),
            ("GD_SkipInvDef.upk", gd_bytes.as_slice()),
        ],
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
    let load = |vm: &mut Vm, path: &str| {
        let h = vm
            .defs
            .find(&mut vm.space, &ow_core::ObjectPath::parse(path).unwrap())
            .unwrap()
            .unwrap();
        vm.defs.load(&mut vm.space, h).unwrap()
    };
    let weap_direct = load(&mut vm, "GD_SkipInvDef.Weap_DirectSkip");
    let weap_inherited = load(&mut vm, "GD_SkipInvDef.Weap_InheritedSkip");
    let usable_direct = load(&mut vm, "GD_SkipInvDef.Usable_DirectSkip");
    let usable_inherited = load(&mut vm, "GD_SkipInvDef.Usable_InheritedSkip");

    for (label, w_obj) in [("direct", weap_direct), ("inherited", weap_inherited)] {
        let m0 = write_marks(&vm);
        let err = inventory_definition_of(&vm, w_obj).unwrap_err();
        assert!(
            matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead && !ow_core::notyet::is_partial_writes(&n.what)),
            "GetInventoryDefinition {label}: {err:?}"
        );
        assert_eq!(write_marks(&vm), m0);
    }

    for (label, u_obj) in [("direct", usable_direct), ("inherited", usable_inherited)] {
        let m0 = write_marks(&vm);
        let err = definition_space_requirement_of(&mut vm, u_obj).unwrap_err();
        assert!(
            matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead && !ow_core::notyet::is_partial_writes(&n.what)),
            "GetInventorySpaceRequirement {label}: {err:?}"
        );
        assert_eq!(write_marks(&vm), m0);
    }

    // Skipped FormOfCurrency on a weapon's definition refuses ComputeMonetaryValue with NotYet { NotRead }.
    let w_cid = vm.find_class("WillowGame.WillowWeapon").unwrap();
    let clean_weap = vm.space.alloc(w_cid, "CleanWeap", None, Origin::Runtime).unwrap();
    let dd_prop = vm.space.prop(w_cid, "DefinitionData").unwrap();
    let mut dd_val = vm.space.read(clean_weap, PropAddr::scalar(dd_prop)).unwrap().clone();
    let dd_ty = dd_val.as_struct().unwrap().ty;
    let wtd_idx = vm
        .space
        .classes
        .struct_layout(dd_ty)
        .unwrap()
        .field(vm.space.names.find("WeaponTypeDefinition").unwrap())
        .unwrap()
        .0 as usize;
    dd_val.struct_mut().unwrap().fields[wtd_idx] = Value::Object(Some(usable_inherited));
    vm.space.write(clean_weap, PropAddr::scalar(dd_prop), dd_val).unwrap();
    let m0 = write_marks(&vm);
    let err = monetary_value_of(&mut vm, clean_weap).unwrap_err();
    assert!(
        matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead && !ow_core::notyet::is_partial_writes(&n.what)),
        "ComputeMonetaryValue inherited skipped FormOfCurrency: {err:?}"
    );
    assert_eq!(write_marks(&vm), m0);

    // Undefined class stubs refuse write-free with NotYet { NotRead }.
    let stub_cls = vm.space.classes.declare("Test.UndefinedInvStub").unwrap();
    let stub_obj = vm.space.alloc(w_cid, "StubObj", None, Origin::Runtime).unwrap();
    vm.space.heap.get_mut(stub_obj).unwrap().class = stub_cls;
    let m0 = write_marks(&vm);
    assert!(matches!(
        inventory_definition_of(&vm, stub_obj).unwrap_err(),
        VmError::NotYet(ref n) if n.missing == Missing::NotRead
    ));
    assert!(matches!(
        definition_space_requirement_of(&mut vm, stub_obj).unwrap_err(),
        VmError::NotYet(ref n) if n.missing == Missing::NotRead
    ));
    assert_eq!(write_marks(&vm), m0);

    let _ = std::fs::remove_dir_all(&dir);
}
