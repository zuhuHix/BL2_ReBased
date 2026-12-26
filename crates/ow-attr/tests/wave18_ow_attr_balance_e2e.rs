//! Wave 18 #3 synthetic oracle & edge-case tests for `ow-attr` (`ParityMode::Off` vs `ParityMode::Reference`).
//!
//! Synthetic fixtures only (AGENTS.md rule 9). Every test uses invented objects and numbers.
//! Zero `.unwrap()` / `.expect()` / `unsafe` / `panic!`.

use ow_attr::api::{
    AttrError, AttrWorld, EngineQuery, EvalCx, GlobalSlots, InitData, NumForms,
    WorldParts,
};
use ow_attr::math::{BaseValueMode, PowForm};
use ow_attr::stack::{CombineForm, Modifier, ModifierId, ModifierType, NumKind, Stack};
use ow_attr::{AttributeSystem};
use ow_core::ParityMode;
use ow_core::num::RoundingMode;
use ow_core::rand::{CrtStream, Rand15};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_package::store::PackageStore;

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

const NO_CONTEXT: &str = "GearboxFramework.NoContextNeededAttributeContextResolver";

struct FixedRng(u16);

impl Rand15 for FixedRng {
    fn rand15(&mut self) -> u16 {
        self.0 & 0x7FFF
    }
}

struct TestWorld {
    space: ObjectSpace,
    defs: Option<DefStore>,
    globals: ObjRef,
    slots: GlobalSlots,
    rng: FixedRng,
    clock: Option<f32>,
    controllers: Vec<ObjRef>,
    controller_pools: Vec<(ObjRef, ObjRef, Option<ObjRef>)>,
    local_pools: Vec<(ObjRef, Option<ObjRef>)>,
}

impl AttrWorld for TestWorld {
    fn parts(&mut self) -> WorldParts<'_> {
        WorldParts::new(&mut self.space, self.defs.as_mut())
    }
    fn globals(&mut self) -> Result<ObjRef, AttrError> {
        Ok(self.globals)
    }
    fn game_info(&mut self) -> Result<Option<ObjRef>, AttrError> {
        Ok(None)
    }
    fn engine_query(&mut self, q: EngineQuery, source: ObjRef) -> Result<Option<ObjRef>, AttrError> {
        match q {
            EngineQuery::WorldController { index } => {
                Ok(self.controllers.get(index as usize).copied())
            }
            EngineQuery::ControllerPool { resource } => Ok(self
                .controller_pools
                .iter()
                .find(|(c, r, _)| *c == source && *r == resource)
                .and_then(|(_, _, p)| *p)),
            EngineQuery::LocalPlayerPool { resource } => Ok(self
                .local_pools
                .iter()
                .find(|(r, _)| *r == resource)
                .and_then(|(_, p)| *p)),
            _ => Ok(None),
        }
    }
    fn global_slots(&mut self) -> &mut GlobalSlots {
        &mut self.slots
    }
    fn attribute_changed(
        &mut self,
        _owner: ObjRef,
        _value_prop: ow_object::ids::PropId,
        _forms: NumForms,
    ) -> Result<(), AttrError> {
        Ok(())
    }
    fn time_seconds(&mut self) -> Result<Option<f32>, AttrError> {
        Ok(self.clock)
    }
    fn rng(&mut self, _stream: CrtStream) -> Result<&mut dyn Rand15, AttrError> {
        Ok(&mut self.rng)
    }
}

struct Classes {
    attr: ClassId,
    no_ctx: ClassId,
    init_def: ClassId,
    global_res: ClassId,
    constant_res: ClassId,
    simple_math: ClassId,
    constraint: ClassId,
    ammo_weight: ClassId,
    random_res: ClassId,
    controller: ClassId,
    pool: ClassId,
    resource: ClassId,
    aid: StructId,
    formula: StructId,
    variance: StructId,
    range: StructId,
    saved_random: StructId,
}

fn decl(space: &mut ObjectSpace, name: &str, kind: PropKind) -> PropertyDecl {
    PropertyDecl::new(space.names.intern(name), kind)
}

fn make_struct(
    space: &ObjectSpace,
    ty: StructId,
    entries: Vec<(&str, Value)>,
) -> TestResult<Value> {
    let mut v = space.classes.struct_defaults(ty)?;
    let layout = space
        .classes
        .struct_layout(ty)
        .ok_or("missing struct layout")?;
    let mut pairs = Vec::with_capacity(entries.len());
    for (name, value) in entries {
        let nid = space.names.find(name).ok_or_else(|| format!("missing name {name}"))?;
        let (idx, _) = layout
            .field(nid)
            .ok_or_else(|| format!("missing field {name}"))?;
        pairs.push((idx as usize, value));
    }
    let sv = v.struct_mut().ok_or("struct_defaults did not return struct")?;
    for (idx, value) in pairs {
        let slot = sv.fields.get_mut(idx).ok_or("missing struct field slot")?;
        *slot = value;
    }
    Ok(v)
}

fn alloc_obj(
    space: &mut ObjectSpace,
    class: ClassId,
    name: &str,
    entries: Vec<(&str, Value)>,
) -> TestResult<ObjRef> {
    let obj = space.alloc(class, name, None, Origin::Runtime)?;
    for (prop_name, value) in entries {
        let prop = space
            .prop(class, prop_name)
            .ok_or_else(|| format!("missing prop {prop_name}"))?;
        space.write(obj, PropAddr::scalar(prop), value)?;
    }
    Ok(obj)
}

fn setup(mode: ParityMode, seed_rand: u16) -> TestResult<(AttributeSystem, TestWorld, Classes)> {
    let mut space = ObjectSpace::new();
    let object = space.classes.define("Core.Object", None, vec![])?;
    let ctx_base = space
        .classes
        .define("Engine.AttributeContextResolver", Some(object), vec![])?;
    let val_base = space
        .classes
        .define("Engine.AttributeValueResolver", Some(object), vec![])?;
    let no_ctx = space.classes.define(NO_CONTEXT, Some(ctx_base), vec![])?;

    let d_chain = |s: &mut ObjectSpace, n: &str, cls: ClassId| {
        decl(s, n, PropKind::Array(Box::new(PropKind::Object { class: cls })))
    };
    let attr_decls = vec![
        d_chain(&mut space, "ContextResolverChain", ctx_base),
        d_chain(&mut space, "ValueResolverChain", val_base),
    ];
    let attr = space
        .classes
        .define("Engine.AttributeDefinition", Some(object), attr_decls)?;

    let aid_stub = space
        .classes
        .declare_struct("Engine.AttributeInitializationDefinition.AttributeInitializationData")?;
    let init_def_cls = space
        .classes
        .declare("Engine.AttributeInitializationDefinition")?;
    let aid_fields = vec![
        decl(&mut space, "BaseValueConstant", PropKind::Float),
        decl(&mut space, "BaseValueAttribute", PropKind::Object { class: attr }),
        decl(&mut space, "InitializationDefinition", PropKind::Object { class: init_def_cls }),
        decl(&mut space, "BaseValueScaleConstant", PropKind::Float),
    ];
    let aid = space.classes.define_struct(
        "Engine.AttributeInitializationDefinition.AttributeInitializationData",
        None,
        aid_fields,
    )?;
    let _ = aid_stub;

    let formula_fields = vec![
        decl(&mut space, "bEnabled", PropKind::Bool),
        decl(&mut space, "Multiplier", PropKind::Struct(aid)),
        decl(&mut space, "Level", PropKind::Struct(aid)),
        decl(&mut space, "Power", PropKind::Struct(aid)),
        decl(&mut space, "Offset", PropKind::Struct(aid)),
    ];
    let formula = space.classes.define_struct(
        "Engine.AttributeInitializationDefinition.ValueFormula",
        None,
        formula_fields,
    )?;

    let cond_entry = space.classes.define_struct(
        "Engine.AttributeInitializationDefinition.ConditionalInitEntry",
        None,
        vec![],
    )?;
    let cond_fields = vec![
        decl(&mut space, "bEnabled", PropKind::Bool),
        decl(
            &mut space,
            "ConditionalExpressionList",
            PropKind::Array(Box::new(PropKind::Struct(cond_entry))),
        ),
        decl(&mut space, "DefaultBaseValue", PropKind::Struct(aid)),
    ];
    let conditional = space.classes.define_struct(
        "Engine.AttributeInitializationDefinition.ConditionalInit",
        None,
        cond_fields,
    )?;

    let variance_fields = vec![
        decl(&mut space, "bEnabled", PropKind::Bool),
        decl(&mut space, "LowerBound", PropKind::Struct(aid)),
        decl(&mut space, "UpperBound", PropKind::Struct(aid)),
        decl(&mut space, "bUseIntegerRandomization", PropKind::Bool),
    ];
    let variance = space.classes.define_struct(
        "Engine.AttributeInitializationDefinition.RandomVariance",
        None,
        variance_fields,
    )?;

    let range_fields = vec![
        decl(&mut space, "bEnableMinValueRestriction", PropKind::Bool),
        decl(&mut space, "MinValue", PropKind::Struct(aid)),
        decl(&mut space, "bEnableMaxValueRestriction", PropKind::Bool),
        decl(&mut space, "MaxValue", PropKind::Struct(aid)),
    ];
    let range = space.classes.define_struct(
        "Engine.AttributeInitializationDefinition.RangeRestriction",
        None,
        range_fields,
    )?;

    let init_decls = vec![
        decl(&mut space, "ValueFormula", PropKind::Struct(formula)),
        decl(&mut space, "ConditionalInitialization", PropKind::Struct(conditional)),
        decl(&mut space, "RandomVariance", PropKind::Struct(variance)),
        decl(&mut space, "RangeRestriction", PropKind::Struct(range)),
        decl(&mut space, "BaseValueMode", PropKind::Byte { enum_: None }),
        decl(&mut space, "RoundingMode", PropKind::Byte { enum_: None }),
    ];
    space.classes.define("Engine.AttributeInitializationDefinition", Some(object), init_decls)?;

    let global_decls = vec![decl(&mut space, "GlobalAttribute", PropKind::Byte { enum_: None })];
    let global_res = space
        .classes
        .define("WillowGame.GlobalAttributeValueResolver", Some(val_base), global_decls)?;
    let const_decls = vec![decl(&mut space, "ConstantValue", PropKind::Float)];
    let constant_res = space.classes.define(
        "GearboxFramework.ConstantAttributeValueResolver",
        Some(val_base),
        const_decls,
    )?;
    let sm_decls = vec![
        decl(&mut space, "Arg1Option", PropKind::Byte { enum_: None }),
        decl(&mut space, "Operand", PropKind::Byte { enum_: None }),
        decl(&mut space, "Arg1Attribute", PropKind::Struct(aid)),
        decl(&mut space, "Argument", PropKind::Struct(aid)),
    ];
    let simple_math = space.classes.define(
        "GearboxFramework.SimpleMathValueResolver",
        Some(val_base),
        sm_decls,
    )?;
    let cr_decls = vec![decl(&mut space, "Constraints", PropKind::Struct(range))];
    let constraint = space.classes.define(
        "GearboxFramework.ConstraintAttributeValueResolver",
        Some(val_base),
        cr_decls,
    )?;
    let resource = space.classes.define("Test.Resource", Some(object), vec![])?;
    let controller = space.classes.define("Test.Controller", Some(object), vec![])?;
    let pool_decls = vec![
        decl(&mut space, "MaxValue", PropKind::Float),
        decl(&mut space, "MinValue", PropKind::Float),
        decl(&mut space, "CurrentValue", PropKind::Float),
        decl(&mut space, "bCreatedAndNotModified", PropKind::Bool),
    ];
    let pool = space.classes.define("Test.Pool", Some(object), pool_decls)?;
    let ammo_decls = vec![
        decl(&mut space, "Resource", PropKind::Object { class: resource }),
        decl(&mut space, "ResourceThreshold", PropKind::Struct(aid)),
        decl(&mut space, "AboveThresholdWeight", PropKind::Struct(aid)),
        decl(&mut space, "MinBelowThresholdWeight", PropKind::Struct(aid)),
        decl(&mut space, "MaxBelowThresholdWeight", PropKind::Struct(aid)),
        decl(&mut space, "NoPoolWeight", PropKind::Struct(aid)),
    ];
    let ammo_weight = space.classes.define(
        "WillowGame.AmmoDropWeightAttributeValueResolver",
        Some(val_base),
        ammo_decls,
    )?;
    let saved_fields = vec![
        decl(&mut space, "ContextName", PropKind::Name),
        decl(&mut space, "SavedValue", PropKind::Float),
        decl(&mut space, "ExpirationTime", PropKind::Float),
    ];
    let saved_random = space.classes.define_struct(
        "GearboxFramework.RandomAttributeValueResolver.SavedRandomValue",
        None,
        saved_fields,
    )?;
    let rand_decls = vec![
        decl(&mut space, "LowerBound", PropKind::Struct(aid)),
        decl(&mut space, "UpperBound", PropKind::Struct(aid)),
        decl(&mut space, "bUseIntegerRandomization", PropKind::Bool),
        decl(&mut space, "ValueLifetime", PropKind::Struct(aid)),
        decl(
            &mut space,
            "SavedRandomValues",
            PropKind::Array(Box::new(PropKind::Struct(saved_random))),
        ),
    ];
    let random_res = space.classes.define(
        "GearboxFramework.RandomAttributeValueResolver",
        Some(val_base),
        rand_decls,
    )?;

    let globals = alloc_obj(&mut space, object, "Globals_0", vec![])?;
    let defs = Some(DefStore::new(
        PackageStore::new_empty(),
        IdentityPolicy::FirstInScanOrder,
        mode,
    ));
    let sys = AttributeSystem::standard()?;
    let world = TestWorld {
        space,
        defs,
        globals,
        slots: GlobalSlots::default(),
        rng: FixedRng(seed_rand),
        clock: Some(10.0),
        controllers: Vec::new(),
        controller_pools: Vec::new(),
        local_pools: Vec::new(),
    };
    let classes = Classes {
        attr,
        no_ctx,
        init_def: init_def_cls,
        global_res,
        constant_res,
        simple_math,
        constraint,
        ammo_weight,
        random_res,
        controller,
        pool,
        resource,
        aid,
        formula,
        variance,
        range,
        saved_random,
    };
    Ok((sys, world, classes))
}

fn aid_const(space: &ObjectSpace, c: &Classes, value: f32) -> TestResult<Value> {
    make_struct(
        space,
        c.aid,
        vec![
            ("BaseValueConstant", Value::Float(value)),
            ("BaseValueScaleConstant", Value::Float(1.0)),
        ],
    )
}

fn aid_def(space: &ObjectSpace, c: &Classes, base: f32, def: ObjRef, scale: f32) -> TestResult<Value> {
    make_struct(
        space,
        c.aid,
        vec![
            ("BaseValueConstant", Value::Float(base)),
            ("InitializationDefinition", Value::Object(Some(def))),
            ("BaseValueScaleConstant", Value::Float(scale)),
        ],
    )
}

fn make_attr(
    space: &mut ObjectSpace,
    c: &Classes,
    name: &str,
    resolvers: &[ObjRef],
) -> TestResult<ObjRef> {
    let ctx = alloc_obj(space, c.no_ctx, &format!("{name}_Ctx"), vec![])?;
    let val_entries = resolvers.iter().map(|&r| Value::Object(Some(r))).collect();
    alloc_obj(
        space,
        c.attr,
        name,
        vec![
            ("ContextResolverChain", Value::array(vec![Value::Object(Some(ctx))])),
            ("ValueResolverChain", Value::array(val_entries)),
        ],
    )
}

#[test]
fn level_scaled_weapon_damage_and_shield_capacity_oracle() -> TestResult {
    let (sys, mut world, c) = setup(ParityMode::Off, 0)?;

    // Global slot 0 supplies item level; formula computes 15.0 * (1.13 ^ level + 0.0) clamped >= 15.0.
    let slot_res = alloc_obj(
        &mut world.space,
        c.global_res,
        "LevelSlot",
        vec![("GlobalAttribute", Value::Byte(0))],
    )?;
    let level_attr = make_attr(&mut world.space, &c, "ItemLevel", &[slot_res])?;
    let level_aid = make_struct(
        &world.space,
        c.aid,
        vec![
            ("BaseValueAttribute", Value::Object(Some(level_attr))),
            ("BaseValueScaleConstant", Value::Float(1.0)),
        ],
    )?;
    let mult_aid = aid_const(&world.space, &c, 15.0)?;
    let base_aid = aid_const(&world.space, &c, 1.13)?;
    let zero_aid = aid_const(&world.space, &c, 0.0)?;
    let min_aid = aid_const(&world.space, &c, 15.0)?;
    let formula = make_struct(
        &world.space,
        c.formula,
        vec![
            ("bEnabled", Value::Bool(true)),
            ("Multiplier", mult_aid),
            ("Level", base_aid),
            ("Power", level_aid),
            ("Offset", zero_aid),
        ],
    )?;
    let range = make_struct(
        &world.space,
        c.range,
        vec![
            ("bEnableMinValueRestriction", Value::Bool(true)),
            ("MinValue", min_aid),
        ],
    )?;
    let dmg_def = alloc_obj(
        &mut world.space,
        c.init_def,
        "ScaledDamageDef",
        vec![
            ("ValueFormula", formula),
            ("BaseValueMode", Value::Byte(BaseValueMode::Sets as u8)),
            ("RoundingMode", Value::Byte(RoundingMode::HalfUp as u8)),
            ("RangeRestriction", range),
        ],
    )?;

    let dmg_init = InitData {
        base_value_constant: 0.0,
        base_value_attribute: None,
        initialization_definition: Some(dmg_def),
        base_value_scale_constant: 1.0,
    };

    for (level, pow_form) in [
        (1.0f32, PowForm::DoubleThenSingle),
        (10.0, PowForm::Single),
        (25.0, PowForm::DoubleThenSingle),
        (50.0, PowForm::Single),
    ] {
        world.slots.set(0, level)?;
        let mut cx = EvalCx::new(&mut world);
        cx.forms.pow = pow_form;
        let got = sys.evaluate_init(&dmg_init, None, None, &mut cx)?;
        let raw = match pow_form {
            PowForm::Single => 15.0f32 * ow_core::num::pow_f32(1.13, level),
            PowForm::DoubleThenSingle => {
                15.0f32 * (ow_core::num::f32r(ow_core::num::pow_f64(f64::from(1.13f32), f64::from(level))) as f32)
            }
            _ => return Err("unexpected PowForm".into()),
        };
        let expected = ow_core::num::round_mode(raw.max(15.0), RoundingMode::HalfUp);
        assert!((got - expected).abs() <= 1.0, "level={level} got={got} expected={expected}");
    }

    // Apply skill modifier stack (PreAdd +5, Scale +0.25, Scale -0.10, PostAdd +2) over scaled base.
    let mut stack = Stack::new();
    stack.add(Modifier { kind: ModifierType::PreAdd, value: 5.0, id: ModifierId(1) });
    stack.add(Modifier { kind: ModifierType::Scale, value: 0.25, id: ModifierId(2) });
    stack.add(Modifier { kind: ModifierType::Scale, value: -0.10, id: ModifierId(3) });
    stack.add(Modifier { kind: ModifierType::PostAdd, value: 2.0, id: ModifierId(4) });
    let expected_wg = ((100.0f64 + 5.0) * (1.25 / 1.10) + 2.0) as f32;
    assert_eq!(
        stack.combine(100.0, CombineForm::WeaponGen, NumKind::Float).to_f32(),
        expected_wg
    );
    let expected_vm = (100.0f32 + 5.0) * (1.25f32 / 1.10f32) + 2.0;
    assert_eq!(
        stack.combine(100.0, CombineForm::Vm5F, NumKind::Float).to_f32(),
        expected_vm
    );
    Ok(())
}

#[test]
fn ammo_drop_weight_off_skips_nan_and_non_finite_pools() -> TestResult {
    let (sys, mut world, c) = setup(ParityMode::Off, 0)?;
    let res = alloc_obj(&mut world.space, c.resource, "AmmoRes", vec![])?;
    let ctrl = alloc_obj(&mut world.space, c.controller, "Ctrl_0", vec![])?;
    let threshold = aid_const(&world.space, &c, 0.5)?;
    let above = aid_const(&world.space, &c, 0.05)?;
    let low = aid_const(&world.space, &c, 0.1)?;
    let high = aid_const(&world.space, &c, 0.4)?;
    let no_pool = aid_const(&world.space, &c, 0.8)?;
    let r = alloc_obj(
        &mut world.space,
        c.ammo_weight,
        "AmmoWeightRes",
        vec![
            ("Resource", Value::Object(Some(res))),
            ("ResourceThreshold", threshold),
            ("AboveThresholdWeight", above),
            ("MinBelowThresholdWeight", low),
            ("MaxBelowThresholdWeight", high),
            ("NoPoolWeight", no_pool),
        ],
    )?;
    let attr = make_attr(&mut world.space, &c, "AmmoDropWeight", &[r])?;
    let src = alloc_obj(&mut world.space, c.pool, "Src", vec![])?;

    // Every malformed/non-finite pool is counted yet contributes 0 (never turning NaN into 1.0 via f32::min).
    for (label, max_v, min_v, cur_v) in [
        ("nan_current", 100.0, 0.0, f32::NAN),
        ("nan_max", f32::NAN, 0.0, 10.0),
        ("nan_min", 100.0, f32::NAN, 10.0),
        ("inf_current", 100.0, 0.0, f32::INFINITY),
        ("overflow_range", f32::MAX, -f32::MAX, 10.0),
    ] {
        let p = alloc_obj(
            &mut world.space,
            c.pool,
            label,
            vec![
                ("MaxValue", Value::Float(max_v)),
                ("MinValue", Value::Float(min_v)),
                ("CurrentValue", Value::Float(cur_v)),
                ("bCreatedAndNotModified", Value::Bool(false)),
            ],
        )?;
        world.controllers = vec![ctrl];
        world.controller_pools = vec![(ctrl, res, Some(p))];
        let got = sys
            .value_of(attr, Some(src), None, &mut EvalCx::new(&mut world))?
            .ok_or("missing attr value")?
            .value;
        assert_eq!(got, 0.05, "{label} must return AboveThresholdWeight instead of bogus weight");
    }

    // Valid pool alongside a NaN pool sums only the valid pool (f = (50 - 25) / 50 = 0.5).
    let nan_pool = alloc_obj(
        &mut world.space,
        c.pool,
        "NanPool",
        vec![
            ("MaxValue", Value::Float(100.0)),
            ("MinValue", Value::Float(0.0)),
            ("CurrentValue", Value::Float(f32::NAN)),
            ("bCreatedAndNotModified", Value::Bool(false)),
        ],
    )?;
    let valid_pool = alloc_obj(
        &mut world.space,
        c.pool,
        "ValidPool",
        vec![
            ("MaxValue", Value::Float(100.0)),
            ("MinValue", Value::Float(0.0)),
            ("CurrentValue", Value::Float(25.0)),
            ("bCreatedAndNotModified", Value::Bool(false)),
        ],
    )?;
    let ctrl2 = alloc_obj(&mut world.space, c.controller, "Ctrl_1", vec![])?;
    world.controllers = vec![ctrl, ctrl2];
    world.controller_pools = vec![(ctrl, res, Some(nan_pool)), (ctrl2, res, Some(valid_pool))];
    let got = sys
        .value_of(attr, Some(src), None, &mut EvalCx::new(&mut world))?
        .ok_or("missing attr value")?
        .value;
    assert_eq!(got, 0.1f32 + (0.4f32 - 0.1f32) * 0.5f32);
    Ok(())
}

#[test]
fn random_resolver_off_guards_nan_lifetime_clock_and_extreme_bounds() -> TestResult {
    // 1. NaN lifetime bypasses cache without pinning a NaN expiration entry.
    let (sys, mut world, c) = setup(ParityMode::Off, 0)?;
    let low = aid_const(&world.space, &c, 2.0)?;
    let high = aid_const(&world.space, &c, 10.0)?;
    let nan_life = aid_const(&world.space, &c, f32::NAN)?;
    let r = alloc_obj(
        &mut world.space,
        c.random_res,
        "RandNanLife",
        vec![
            ("LowerBound", low),
            ("UpperBound", high),
            ("bUseIntegerRandomization", Value::Bool(false)),
            ("ValueLifetime", nan_life),
        ],
    )?;
    let attr = make_attr(&mut world.space, &c, "RandAttr", &[r])?;
    let ctx = alloc_obj(&mut world.space, c.controller, "CtxA", vec![])?;
    let v = sys
        .value_of(attr, Some(ctx), None, &mut EvalCx::new(&mut world))?
        .ok_or("missing value")?
        .value;
    assert_eq!(v, 2.0);
    let saved_prop = world.space.prop(c.random_res, "SavedRandomValues").ok_or("missing prop")?;
    let saved = world.space.read(r, PropAddr::scalar(saved_prop))?;
    assert_eq!(saved.elements().map_or(usize::MAX, |e| e.len()), 0);

    // 2. NaN clock also bypasses caching.
    let life = aid_const(&world.space, &c, 5.0)?;
    let low_c = aid_const(&world.space, &c, 1.0)?;
    let high_c = aid_const(&world.space, &c, 3.0)?;
    let r_clock = alloc_obj(
        &mut world.space,
        c.random_res,
        "RandNanClock",
        vec![
            ("LowerBound", low_c),
            ("UpperBound", high_c),
            ("bUseIntegerRandomization", Value::Bool(false)),
            ("ValueLifetime", life),
        ],
    )?;
    let attr_clock = make_attr(&mut world.space, &c, "RandClockAttr", &[r_clock])?;
    world.clock = Some(f32::NAN);
    let v = sys
        .value_of(attr_clock, Some(ctx), None, &mut EvalCx::new(&mut world))?
        .ok_or("missing value")?
        .value;
    assert_eq!(v, 1.0);
    let saved = world.space.read(r_clock, PropAddr::scalar(saved_prop))?;
    assert_eq!(saved.elements().map_or(usize::MAX, |e| e.len()), 0);

    // 3. Pre-existing NaN expiration entry is evicted; +inf sentinel is preserved.
    world.clock = Some(10.0);
    let ctx_name = world.space.heap.get(ctx)?.name;
    let poisoned = make_struct(
        &world.space,
        c.saved_random,
        vec![
            ("ContextName", Value::Name(ctx_name)),
            ("SavedValue", Value::Float(99.0)),
            ("ExpirationTime", Value::Float(f32::NAN)),
        ],
    )?;
    let inf_entry = make_struct(
        &world.space,
        c.saved_random,
        vec![
            ("ContextName", Value::Name(ctx_name)),
            ("SavedValue", Value::Float(42.0)),
            ("ExpirationTime", Value::Float(f32::INFINITY)),
        ],
    )?;
    world.space.write(r_clock, PropAddr::scalar(saved_prop), Value::array(vec![poisoned, inf_entry]))?;
    let v = sys
        .value_of(attr_clock, Some(ctx), None, &mut EvalCx::new(&mut world))?
        .ok_or("missing value")?
        .value;
    assert_eq!(v, 42.0, "NaN entry evicted, +inf sentinel returned");
    let saved = world.space.read(r_clock, PropAddr::scalar(saved_prop))?;
    assert_eq!(saved.elements().map_or(usize::MAX, |e| e.len()), 1);

    // 4. Extreme finite bounds (-f32::MAX..f32::MAX) with r == 0 stay finite in Off.
    let low_e = aid_const(&world.space, &c, -f32::MAX)?;
    let high_e = aid_const(&world.space, &c, f32::MAX)?;
    let life_e = aid_const(&world.space, &c, 0.0)?;
    let r_ext = alloc_obj(
        &mut world.space,
        c.random_res,
        "RandExtreme",
        vec![
            ("LowerBound", low_e),
            ("UpperBound", high_e),
            ("bUseIntegerRandomization", Value::Bool(false)),
            ("ValueLifetime", life_e),
        ],
    )?;
    let attr_ext = make_attr(&mut world.space, &c, "RandExtremeAttr", &[r_ext])?;
    let v = sys
        .value_of(attr_ext, Some(ctx), None, &mut EvalCx::new(&mut world))?
        .ok_or("missing value")?
        .value;
    assert_eq!(v, -f32::MAX);

    // 5. evaluate_init RandomVariance extreme finite bounds: Off stays finite, Reference keeps NaN.
    for (mode, expect_nan) in [(ParityMode::Off, false), (ParityMode::Reference, true)] {
        let (sys, mut w, cl) = setup(mode, 0)?;
        let variance = make_struct(
            &w.space,
            cl.variance,
            vec![
                ("bEnabled", Value::Bool(true)),
                ("LowerBound", aid_const(&w.space, &cl, -f32::MAX)?),
                ("UpperBound", aid_const(&w.space, &cl, f32::MAX)?),
                ("bUseIntegerRandomization", Value::Bool(false)),
            ],
        )?;
        let def = alloc_obj(&mut w.space, cl.init_def, "VarDef", vec![("RandomVariance", variance)])?;
        let data = InitData {
            base_value_constant: 0.0,
            base_value_attribute: None,
            initialization_definition: Some(def),
            base_value_scale_constant: 1.0,
        };
        let got = sys.evaluate_init(&data, None, None, &mut EvalCx::new(&mut w))?;
        assert_eq!(got.is_nan(), expect_nan, "mode={mode:?} got={got}");
    }
    Ok(())
}

#[test]
fn simple_math_divide_epsilon_and_constraint_nan_modes() -> TestResult {
    for (divisor, expected) in [
        (0.0f32, 0.0f32),
        (-0.0, 0.0),
        (1e-9, 0.0),
        (-1e-9, 0.0),
        (1e-8, 10.0 / 1e-8),
        (f32::INFINITY, 0.0),
    ] {
        let (sys, mut world, c) = setup(ParityMode::Off, 0)?;
        let k = alloc_obj(
            &mut world.space,
            c.constant_res,
            "BaseTen",
            vec![("ConstantValue", Value::Float(10.0))],
        )?;
        let arg = aid_const(&world.space, &c, divisor)?;
        let sm = alloc_obj(
            &mut world.space,
            c.simple_math,
            "Div",
            vec![
                ("Arg1Option", Value::Byte(0)),
                ("Operand", Value::Byte(3)),
                ("Argument", arg),
            ],
        )?;
        let attr = make_attr(&mut world.space, &c, "DivAttr", &[k, sm])?;
        let got = sys
            .value_of(attr, None, None, &mut EvalCx::new(&mut world))?
            .ok_or("missing value")?
            .value;
        assert_eq!(got, expected, "divisor={divisor}");
    }

    // Constraint: Off preserves NaN, Reference clamps NaN.
    for (mode, expect_nan) in [(ParityMode::Off, true), (ParityMode::Reference, false)] {
        let (sys, mut world, c) = setup(mode, 0)?;
        let k = alloc_obj(
            &mut world.space,
            c.constant_res,
            "NaNBase",
            vec![("ConstantValue", Value::Float(f32::NAN))],
        )?;
        let range = make_struct(
            &world.space,
            c.range,
            vec![
                ("bEnableMinValueRestriction", Value::Bool(true)),
                ("MinValue", aid_const(&world.space, &c, 2.0)?),
                ("bEnableMaxValueRestriction", Value::Bool(true)),
                ("MaxValue", aid_const(&world.space, &c, 8.0)?),
            ],
        )?;
        let cr = alloc_obj(&mut world.space, c.constraint, "Clamp", vec![("Constraints", range)])?;
        let attr = make_attr(&mut world.space, &c, "Clamped", &[k, cr])?;
        let got = sys
            .value_of(attr, None, None, &mut EvalCx::new(&mut world))?
            .ok_or("missing value")?
            .value;
        assert_eq!(got.is_nan(), expect_nan, "mode={mode:?} got={got}");
    }
    Ok(())
}

#[test]
fn cycle_and_depth_guards_refuse_without_overflow() -> TestResult {
    // 1. Direct self-referential InitializationDefinition cycle.
    let (sys, mut world, c) = setup(ParityMode::Off, 0)?;
    let def = alloc_obj(&mut world.space, c.init_def, "CycleDef", vec![])?;
    let self_aid = aid_def(&world.space, &c, 0.0, def, 1.0)?;
    let formula = make_struct(
        &world.space,
        c.formula,
        vec![
            ("bEnabled", Value::Bool(true)),
            ("Multiplier", aid_const(&world.space, &c, 1.0)?),
            ("Level", self_aid),
            ("Power", aid_const(&world.space, &c, 1.0)?),
            ("Offset", aid_const(&world.space, &c, 0.0)?),
        ],
    )?;
    let prop = world.space.prop(c.init_def, "ValueFormula").ok_or("missing ValueFormula")?;
    world.space.write(def, PropAddr::scalar(prop), formula)?;
    let data = InitData {
        base_value_constant: 0.0,
        base_value_attribute: None,
        initialization_definition: Some(def),
        base_value_scale_constant: 1.0,
    };
    let err = sys.evaluate_init(&data, None, None, &mut EvalCx::new(&mut world));
    assert!(matches!(err, Err(AttrError::BadData { .. })), "expected cycle BadData, got {err:?}");

    // 2. Acyclic chain deeper than MAX_DEPTH (64).
    let (sys, mut world, c) = setup(ParityMode::Off, 0)?;
    let mut prev: Option<ObjRef> = None;
    for i in 0..70 {
        let level_term = match prev {
            Some(p) => aid_def(&world.space, &c, 0.0, p, 1.0)?,
            None => aid_const(&world.space, &c, 1.0)?,
        };
        let formula = make_struct(
            &world.space,
            c.formula,
            vec![
                ("bEnabled", Value::Bool(true)),
                ("Multiplier", aid_const(&world.space, &c, 1.0)?),
                ("Level", level_term),
                ("Power", aid_const(&world.space, &c, 1.0)?),
                ("Offset", aid_const(&world.space, &c, 0.0)?),
            ],
        )?;
        let d = alloc_obj(
            &mut world.space,
            c.init_def,
            &format!("Chain_{i}"),
            vec![("ValueFormula", formula)],
        )?;
        prev = Some(d);
    }
    let data = InitData {
        base_value_constant: 0.0,
        base_value_attribute: None,
        initialization_definition: prev,
        base_value_scale_constant: 1.0,
    };
    let err = sys.evaluate_init(&data, None, None, &mut EvalCx::new(&mut world));
    assert!(matches!(err, Err(AttrError::BadData { .. })), "expected depth BadData, got {err:?}");
    Ok(())
}
