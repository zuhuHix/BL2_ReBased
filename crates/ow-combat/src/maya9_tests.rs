//! `ApplyFlagInitializationData` over a store-decoded source array (lane MAYA9-SKIPPED-FLAG-LAYERABSENT;
//! NATIVE_MAYA9_AND_AFTER.md section 3.3 and test 8's third case). An invented `GearboxFramework.upk` (AGENTS.md rule
//! 9): a toy character class whose `DesignerFlagStartingValues` is an array of a struct, with three exports, one the
//! store skips (its tag says two elements and holds garbage), one decoded empty and one decoded with one entry. The
//! native is called as script calls it, its `const out` argument aliasing the export's property
//! ([`Arg::aliasing_property`]). Every call leaves #518's counters, `class_code_loads` and the name table unchanged.
//! AI-assisted (Claude Code).

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::registry::AttributeSystem;
use ow_core::{Missing, ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{FuncId, ObjRef, PropAddr};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_package::testkit::ints;
use ow_package::testkit::reflect::{toy_array_of, toy_struct};
use ow_package::testkit::script::ScriptToy;
use ow_vm::api::{Arg, FunctionDecl, NativeCall, Vm};
use ow_vm::error::VmError;

use super::*;

static NEXT: AtomicU32 = AtomicU32::new(0);
const FIELD: &str = "DesignerFlagStartingValues";

fn package() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&["Class", "ScriptStruct", "ArrayProperty", "StructProperty", "IntProperty"]);
    let object = t.class("Object", 0);
    let char_class = t.class("ToyCharClass", object);
    let entry = toy_struct(&mut t, char_class, "FlagInitData", None);
    t.prop("Int", entry, "ToyValue", 0, 0);
    toy_array_of(&mut t, char_class, FIELD, "Struct", entry);
    t.class("FlagDefinition", object);
    let none = t.none;
    // Skipped: the tag says two elements and holds four bytes.
    let mut p = ints(&[0]);
    p.extend(t.p.array_tag(FIELD, 2, &ints(&[5])));
    p.extend_from_slice(&none);
    let skipped = t.p.add_export(char_class, "Skipped_0", p);
    // Cooked child inheriting from Skipped_0 without overriding the skipped property.
    let mut p = ints(&[0]);
    p.extend_from_slice(&none);
    t.p.add_export_with(ow_package::testkit::Export {
        archetype: skipped,
        ..ow_package::testkit::Export::new(char_class, "SkippedChild_0", p)
    });
    // Decoded empty.
    let mut p = ints(&[0]);
    p.extend(t.p.array_tag(FIELD, 0, &[]));
    p.extend_from_slice(&none);
    t.p.add_export(char_class, "Empty_0", p);
    // Decoded with one entry (an invented value).
    let mut body = t.p.int_tag("ToyValue", 7);
    body.extend_from_slice(&none);
    let mut p = ints(&[0]);
    p.extend(t.p.array_tag(FIELD, 1, &body));
    p.extend_from_slice(&none);
    t.p.add_export(char_class, "One_0", p);
    t.p.build()
}

struct Fx {
    vm: Vm,
    dir: PathBuf,
    native: FuncId,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn fx() -> Fx {
    let dir = std::env::temp_dir().join(format!("ow-combat-maya9-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    let bytes = package();
    let defs =
        DefStore::from_synthetic(&dir, &[("GearboxFramework.upk", &bytes)], IdentityPolicy::FirstInScanOrder, ParityMode::Off)
            .unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let class = vm.find_class("GearboxFramework.ToyCharClass").unwrap();
    let object = vm.find_class("GearboxFramework.Object").unwrap();
    let field = vm.space.prop(class, FIELD).unwrap();
    let kind = vm.space.classes.decl(field).unwrap().kind.clone();
    let p = |vm: &mut Vm, n: &str, k: PropKind, f: u64| PropertyDecl::new(vm.space.names.intern(n), k).with_flags(f);
    // The declared signature: `const out` FlagsToSet (the installed flags), then the context object.
    let params = vec![
        p(&mut vm, "FlagsToSet", kind, PropertyDecl::PARAM | PropertyDecl::OUT),
        p(&mut vm, "ContextSource", PropKind::Object { class: object }, PropertyDecl::PARAM),
    ];
    let native = vm
        .declare_function(
            FunctionDecl::native(ObjectPath::parse(APPLY_FLAG_INITIALIZATION).unwrap(), APPLY_FLAG_INITIALIZATION)
                .with_static(true)
                .with_params(params),
        )
        .unwrap();
    Fx { vm, dir, native }
}

impl Fx {
    fn export(&mut self, name: &str) -> ObjRef {
        let path = ObjectPath::parse(&format!("GearboxFramework.{name}")).unwrap();
        let o = self.vm.defs.find(&mut self.vm.space, &path).unwrap().unwrap();
        self.vm.defs.ensure_loaded(&mut self.vm.space, o).unwrap();
        o
    }

    fn marks(&self) -> (u64, u64, u64, u64, usize) {
        let vm = &self.vm;
        (
            vm.space.heap.committed_writes(),
            vm.rng.draws(),
            vm.defs.load_transitions(),
            vm.class_code_loads(),
            vm.space.names.len(),
        )
    }

    /// The native with its first argument aliasing `owner`'s array (as script passes it), or by value when
    /// `owner` is `None` (`value` then the array).
    fn call(&mut self, owner: Option<ObjRef>, value: Value) -> Result<Value, VmError> {
        let class = self.vm.find_class("GearboxFramework.Object").unwrap();
        let context = self.vm.space.alloc(class, "Context", None, Origin::Runtime).unwrap();
        let first = match owner {
            Some(o) => {
                let c = self.vm.space.heap.get(o).unwrap().class;
                let at = PropAddr::scalar(self.vm.space.prop(c, FIELD).unwrap());
                let v = self.vm.space.read(o, at).unwrap().clone();
                Arg::aliasing_property(o, at, v)
            }
            None => Arg::new(value, true, true),
        };
        let args = vec![first, Arg::new(Value::Object(Some(context)), false, true)];
        let before = self.marks();
        let f = self.native;
        let r = apply_flag_initialization(&mut NativeCall::new(&mut self.vm, f, None, args));
        assert_eq!(self.marks(), before, "nothing written, drawn, loaded or interned");
        r
    }
}

/// The note's test 8, third case: a source array the store skipped (direct, cooked-archetype-inherited, or
/// runtime-archetype-inherited) is `LayerAbsent`, not an empty array.
#[test]
fn a_skipped_source_array_is_layer_absent() {
    let mut x = fx();
    let skipped = x.export("Skipped_0");
    let cooked_child = x.export("SkippedChild_0");
    let class = x.vm.space.heap.get(skipped).unwrap().class;
    let prop = x.vm.space.prop(class, FIELD).unwrap();
    let runtime_child = x.vm.space.alloc(class, "RuntimeChild", None, Origin::Runtime).unwrap();
    x.vm.space.heap.get_mut(runtime_child).unwrap().archetype = Some(skipped);
    assert!(x.vm.defs.is_skipped(&x.vm.space, skipped, prop), "the store marked it");
    assert!(x.vm.defs.is_skipped_or_inherited(&x.vm.space, cooked_child, prop), "cooked child inherits skip");
    for (label, owner) in [
        ("direct", skipped),
        ("cooked archetype", cooked_child),
        ("runtime archetype", runtime_child),
    ] {
        match x.call(Some(owner), Value::None) {
            Err(VmError::NotYet(n)) => {
                assert!(matches!(n.missing, Missing::LayerAbsent(_)), "{label}: {n}");
                assert_eq!(n.what.as_ref(), FLAG_SKIPPED, "{label}");
            }
            other => panic!("{label}: {other:?}"),
        }
    }
}

/// A decoded source array answers: empty, nothing; one entry with missing `FlagToSet` field refuses with
/// `VmError::Script` write-free. And an argument that aliases no property (a call from the host) is answered by its
/// value.
#[test]
fn a_decoded_source_array_answers_as_before() {
    let mut x = fx();
    let empty = x.export("Empty_0");
    assert_eq!(x.call(Some(empty), Value::None).unwrap(), Value::None, "decoded empty");
    let one = x.export("One_0");
    let class = x.vm.space.heap.get(one).unwrap().class;
    let at = PropAddr::scalar(x.vm.space.prop(class, FIELD).unwrap());
    assert_eq!(x.vm.space.read(one, at).unwrap().elements().map(<[Value]>::len), Some(1), "one entry decoded");
    match x.call(Some(one), Value::None) {
        Err(VmError::Script { message, .. }) => assert!(message.contains("FlagToSet"), "{message}"),
        other => panic!("expected VmError::Script for malformed struct, got {other:?}"),
    }
    assert_eq!(x.call(None, Value::array(vec![])).unwrap(), Value::None, "by value, empty");
}

// ---------------------------------------------------------------------------------------------------------------
// §3.1 FlagDefinition.ApplyFlagInitializationData & §3.2 BalanceModifierDefinition.ApplyPlayThroughBasedPlayerAttributeEffects
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn apply_flag_initialization_registers_rule_engine_sets_flag_and_ignores_probability_true() {
    let mut sys = AttributeSystem::standard().unwrap();
    // Register a trivial identity context resolver for synthetic tests.
    struct SelfCtx;
    impl ow_attr::api::ContextResolver for SelfCtx {
        fn resolve(
            &self,
            _sys: &AttributeSystem,
            _resolver: ObjRef,
            _attr: ObjRef,
            source: Option<ObjRef>,
            _cx: &mut EvalCx<'_>,
        ) -> Result<Option<ObjRef>, ow_attr::api::AttrError> {
            Ok(source)
        }
    }
    sys = sys.with_context_resolver("Test.SelfContextResolver", SelfCtx).unwrap();

    let mut vm = Vm::new(ObjectSpace::new(), DefStore::new_empty(), Rc::new(sys), ParityMode::Off);
    let obj = vm.space.classes.define("Core.Object", None, vec![]).unwrap();
    let o_kind = PropKind::Object { class: obj };
    let d = |names: &mut ow_object::names::NameTable, n: &str, k: PropKind| PropertyDecl::new(names.intern(n), k);

    // Core.Object.Flag & RuleEngine.DynamicFlagInstanceData.
    let fflag_st = vm
        .space
        .classes
        .define_struct(
            "Core.Object.Flag",
            None,
            vec![
                d(&mut vm.space.names, "Value", PropKind::Byte { enum_: None }),
                d(&mut vm.space.names, "Raised", PropKind::Byte { enum_: None }),
                d(&mut vm.space.names, "Lowered", PropKind::Byte { enum_: None }),
                d(&mut vm.space.names, "RaisedTime", PropKind::Float),
                d(&mut vm.space.names, "LoweredTime", PropKind::Float),
                d(&mut vm.space.names, "Duration", PropKind::Float),
            ],
        )
        .unwrap();
    let dyn_entry_st = vm
        .space
        .classes
        .define_struct(
            "GearboxFramework.RuleEngine.DynamicFlagInstanceData",
            None,
            vec![
                d(&mut vm.space.names, "DynamicFlag", PropKind::Struct(fflag_st)),
                d(&mut vm.space.names, "LastEvaluationTime", PropKind::Float),
            ],
        )
        .unwrap();
    let init_st = vm
        .space
        .classes
        .define_struct(
            "Engine.AttributeInitializationDefinition.AttributeInitializationData",
            None,
            vec![
                d(&mut vm.space.names, "BaseValueConstant", PropKind::Float),
                d(&mut vm.space.names, "BaseValueAttribute", o_kind.clone()),
                d(&mut vm.space.names, "InitializationDefinition", o_kind.clone()),
                d(&mut vm.space.names, "BaseValueScaleConstant", PropKind::Float),
            ],
        )
        .unwrap();
    let flag_init_st = vm
        .space
        .classes
        .define_struct(
            "GearboxFramework.FlagDefinition.FlagDefinitionInitialization",
            None,
            vec![
                d(&mut vm.space.names, "FlagToSet", o_kind.clone()),
                d(&mut vm.space.names, "ChanceTrue", PropKind::Struct(init_st)),
                d(&mut vm.space.names, "ProbabilityTrue", PropKind::Float),
                d(&mut vm.space.names, "Duration", PropKind::Struct(init_st)),
            ],
        )
        .unwrap();

    let self_ctx_cls = vm.space.classes.define("Test.SelfContextResolver", Some(obj), vec![]).unwrap();
    let base_res_cls = vm.space.classes.define(FLAG_RESOLVER_BASE, Some(obj), vec![]).unwrap();
    let re_res_cls = vm.space.classes.define(FLAG_RESOLVER_RULE_ENGINE, Some(base_res_cls), vec![]).unwrap();
    let mult_res_cls = vm.space.classes.define(FLAG_RESOLVER_MULTIPLE, Some(base_res_cls), vec![]).unwrap();
    let prop_res_cls = vm
        .space
        .classes
        .define(
            FLAG_RESOLVER_OBJECT_PROP,
            Some(base_res_cls),
            vec![d(&mut vm.space.names, "PropertyName", PropKind::Str)],
        )
        .unwrap();

    let flag_def_cls = vm
        .space
        .classes
        .define(
            "GearboxFramework.FlagDefinition",
            Some(obj),
            vec![
                d(&mut vm.space.names, "ContextResolverChain", PropKind::Array(Box::new(o_kind.clone()))),
                d(&mut vm.space.names, "ValueResolver", o_kind.clone()),
            ],
        )
        .unwrap();
    let re_cls = vm
        .space
        .classes
        .define(
            RULE_ENGINE,
            Some(obj),
            vec![
                d(&mut vm.space.names, "DynamicFlagDefinitions", PropKind::Array(Box::new(o_kind.clone()))),
                d(&mut vm.space.names, "DynamicFlags", PropKind::Array(Box::new(PropKind::Struct(dyn_entry_st)))),
                d(&mut vm.space.names, "DirectFlag", PropKind::Struct(fflag_st)),
            ],
        )
        .unwrap();
    let wi_cls = vm
        .space
        .classes
        .define("Engine.WorldInfo", Some(obj), vec![d(&mut vm.space.names, "TimeSeconds", PropKind::Float)])
        .unwrap();

    let actors = vm.add_service(ow_world::actors::Actors::new(obj)).unwrap();
    let wi = vm.space.alloc(wi_cls, "WI", None, Origin::Runtime).unwrap();
    let p_ts = vm.space.prop(wi_cls, "TimeSeconds").unwrap();
    vm.space.write(wi, PropAddr::scalar(p_ts), Value::Float(42.5)).unwrap();
    actors.borrow_mut().place_world_info(wi).unwrap();

    let params = vec![
        d(&mut vm.space.names, "FlagsToSet", PropKind::Array(Box::new(PropKind::Struct(flag_init_st))))
            .with_flags(PropertyDecl::PARAM | PropertyDecl::OUT),
        d(&mut vm.space.names, "ContextSource", o_kind.clone()).with_flags(PropertyDecl::PARAM),
    ];
    let f = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse(APPLY_FLAG_INITIALIZATION).unwrap(),
                APPLY_FLAG_INITIALIZATION,
            )
            .with_static(true)
            .with_params(params),
        )
        .unwrap();
    register(&mut vm).unwrap();

    let mk_init = |val: f32| {
        Value::structure(
            init_st,
            vec![Value::Float(val), Value::Object(None), Value::Object(None), Value::Float(1.0)],
        )
    };
    let mk_flag_def = |vm: &mut Vm, name: &str, resolver: ObjRef, ctx_r: ObjRef| {
        let fd = vm.space.alloc(flag_def_cls, name, None, Origin::Runtime).unwrap();
        let pc = vm.space.prop(flag_def_cls, "ContextResolverChain").unwrap();
        let pv = vm.space.prop(flag_def_cls, "ValueResolver").unwrap();
        vm.space.write(fd, PropAddr::scalar(pc), Value::array(vec![Value::Object(Some(ctx_r))])).unwrap();
        vm.space.write(fd, PropAddr::scalar(pv), Value::Object(Some(resolver))).unwrap();
        fd
    };

    let ctx_r = vm.space.alloc(self_ctx_cls, "SelfCtx", None, Origin::Runtime).unwrap();
    let re = vm.space.alloc(re_cls, "RE", None, Origin::Runtime).unwrap();
    let re_res = vm.space.alloc(re_res_cls, "ReRes", None, Origin::Runtime).unwrap();
    let mult_res = vm.space.alloc(mult_res_cls, "MultRes", None, Origin::Runtime).unwrap();
    let prop_res = vm.space.alloc(prop_res_cls, "PropRes", None, Origin::Runtime).unwrap();
    let p_pn = vm.space.prop(prop_res_cls, "PropertyName").unwrap();
    vm.space.write(prop_res, PropAddr::scalar(p_pn), Value::string("DirectFlag")).unwrap();

    // 1. Flag A: ChanceTrue = 1.0, Duration = 0.0 -> SetValue(true) on RuleEngine (auto-registered).
    let flag_a = mk_flag_def(&mut vm, "FlagA", re_res, ctx_r);
    // 2. Flag B: ChanceTrue = 1.0, Duration = 5.0 -> SetValueWithDuration(5.0) on RuleEngine.
    let flag_b = mk_flag_def(&mut vm, "FlagB", re_res, ctx_r);
    // 3. Flag C: ChanceTrue = -1.0 (always fails since roll >= 0.0), ProbabilityTrue = 1.0 (IGNORED!), Duration = 9.0 -> SetValue(false).
    let flag_c = mk_flag_def(&mut vm, "FlagC", re_res, ctx_r);
    // 4. Flag D: MultipleFlagValueResolver -> setup & setter no-op.
    let flag_d = mk_flag_def(&mut vm, "FlagD", mult_res, ctx_r);
    // 5. Flag E: ObjectPropertyFlagValueResolver -> writes DirectFlag on RE with Duration = 3.0.
    let flag_e = mk_flag_def(&mut vm, "FlagE", prop_res, ctx_r);

    let entries = Value::array(vec![
        Value::structure(flag_init_st, vec![Value::Object(Some(flag_a)), mk_init(1.0), Value::Float(0.0), mk_init(0.0)]),
        Value::structure(flag_init_st, vec![Value::Object(Some(flag_b)), mk_init(1.0), Value::Float(0.0), mk_init(5.0)]),
        Value::structure(flag_init_st, vec![Value::Object(Some(flag_c)), mk_init(-1.0), Value::Float(1.0), mk_init(9.0)]),
        Value::structure(flag_init_st, vec![Value::Object(Some(flag_d)), mk_init(1.0), Value::Float(0.0), mk_init(0.0)]),
        Value::structure(flag_init_st, vec![Value::Object(Some(flag_e)), mk_init(1.0), Value::Float(0.0), mk_init(3.0)]),
    ]);

    let draws_before = vm.rng.draws();
    vm.call(f, None, vec![entries, Value::Object(Some(re))]).unwrap();
    assert_eq!(vm.rng.draws(), draws_before + 5, "one CRT rand15 draw per active entry");

    // Verify RuleEngine registered FlagA, FlagB, FlagC in order (not FlagD/FlagE).
    let p_defs = vm.space.prop(re_cls, "DynamicFlagDefinitions").unwrap();
    let p_flags = vm.space.prop(re_cls, "DynamicFlags").unwrap();
    let defs = vm.space.read(re, PropAddr::scalar(p_defs)).unwrap().elements().unwrap();
    assert_eq!(defs, &[Value::Object(Some(flag_a)), Value::Object(Some(flag_b)), Value::Object(Some(flag_c))]);
    let flags = vm.space.read(re, PropAddr::scalar(p_flags)).unwrap().elements().unwrap();
    let read_ff = |entry: &Value| {
        let df = entry.as_struct().unwrap().fields[0].as_struct().unwrap();
        (
            df.fields[0].clone(),
            df.fields[1].clone(),
            df.fields[2].clone(),
            df.fields[3].clone(),
            df.fields[4].clone(),
            df.fields[5].clone(),
        )
    };
    // FlagA: 0 -> 1, Raised=1, Lowered=0, RaisedTime=42.5, LoweredTime=0.0, Duration=0.0
    assert_eq!(
        read_ff(&flags[0]),
        (Value::Byte(1), Value::Byte(1), Value::Byte(0), Value::Float(42.5), Value::Float(0.0), Value::Float(0.0))
    );
    // FlagB: 0 -> 1 with Duration=5.0
    assert_eq!(
        read_ff(&flags[1]),
        (Value::Byte(1), Value::Byte(1), Value::Byte(0), Value::Float(42.5), Value::Float(0.0), Value::Float(5.0))
    );
    // FlagC: ChanceTrue=-1.0 ignored ProbabilityTrue=1.0 -> stays 0, Duration=0.0
    assert_eq!(
        read_ff(&flags[2]),
        (Value::Byte(0), Value::Byte(0), Value::Byte(0), Value::Float(0.0), Value::Float(0.0), Value::Float(0.0))
    );
    // DirectFlag on RE updated by ObjectPropertyFlagValueResolver with Duration=3.0
    let p_df = vm.space.prop(re_cls, "DirectFlag").unwrap();
    let direct = vm.space.read(re, PropAddr::scalar(p_df)).unwrap().as_struct().unwrap();
    assert_eq!(direct.fields[0], Value::Byte(1));
    assert_eq!(direct.fields[5], Value::Float(3.0));
}

#[test]
fn apply_playthrough_effects_scans_backwards_clamps_effective_level_and_applies_effects() {
    use ow_balance::types::{
        AwesomeLevel, BalanceSnapshot, ExpLevel, GameStage, LevelCapUpgrades, OpLevel, PlayerCount, Playthrough,
    };
    use ow_world::world::BalanceState;

    let mut sys = AttributeSystem::standard().unwrap();
    struct SelfCtx;
    impl ow_attr::api::ContextResolver for SelfCtx {
        fn resolve(
            &self,
            _sys: &AttributeSystem,
            _resolver: ObjRef,
            _attr: ObjRef,
            source: Option<ObjRef>,
            _cx: &mut EvalCx<'_>,
        ) -> Result<Option<ObjRef>, ow_attr::api::AttrError> {
            Ok(source)
        }
    }
    sys = sys.with_context_resolver("Test.SelfCtx", SelfCtx).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), DefStore::new_empty(), Rc::new(sys), ParityMode::Off);

    let obj = vm.space.classes.define("Core.Object", None, vec![]).unwrap();
    let o_kind = PropKind::Object { class: obj };
    let d = |names: &mut ow_object::names::NameTable, n: &str, k: PropKind| PropertyDecl::new(names.intern(n), k);

    let init_st = vm
        .space
        .classes
        .define_struct(
            "Engine.AttributeInitializationDefinition.AttributeInitializationData",
            None,
            vec![
                d(&mut vm.space.names, "BaseValueConstant", PropKind::Float),
                d(&mut vm.space.names, "BaseValueAttribute", o_kind.clone()),
                d(&mut vm.space.names, "InitializationDefinition", o_kind.clone()),
                d(&mut vm.space.names, "BaseValueScaleConstant", PropKind::Float),
            ],
        )
        .unwrap();
    let eff_st = vm
        .space
        .classes
        .define_struct(
            "Engine.AttributeEffect.AttributeEffectData",
            None,
            vec![
                d(&mut vm.space.names, "AttributeToModify", o_kind.clone()),
                d(&mut vm.space.names, "ModifierType", PropKind::Byte { enum_: None }),
                d(&mut vm.space.names, "BaseModifierValue", PropKind::Struct(init_st)),
            ],
        )
        .unwrap();
    let bm_entry_st = vm
        .space
        .classes
        .define_struct(
            "WillowGame.BalanceModifierDefinition.BalanceModification",
            None,
            vec![
                d(&mut vm.space.names, "MinEffectiveLevel", PropKind::Byte { enum_: None }),
                d(&mut vm.space.names, "AttributeEffectsForPlayers", PropKind::Array(Box::new(PropKind::Struct(eff_st)))),
            ],
        )
        .unwrap();

    let self_ctx_cls = vm.space.classes.define("Test.SelfCtx", Some(obj), vec![]).unwrap();
    let prop_val_res_cls = vm
        .space
        .classes
        .define(
            "Engine.ObjectPropertyAttributeValueResolver",
            Some(obj),
            vec![d(&mut vm.space.names, "PropertyName", PropKind::Name)],
        )
        .unwrap();
    let attr_def_cls = vm
        .space
        .classes
        .define(
            "Engine.AttributeDefinition",
            Some(obj),
            vec![
                d(&mut vm.space.names, "ContextResolverChain", PropKind::Array(Box::new(o_kind.clone()))),
                d(&mut vm.space.names, "ValueResolverChain", PropKind::Array(Box::new(o_kind.clone()))),
            ],
        )
        .unwrap();
    let attr_mod_cls = vm
        .space
        .classes
        .define(
            "Core.AttributeModifier",
            Some(obj),
            vec![
                d(&mut vm.space.names, "Type", PropKind::Byte { enum_: None }),
                d(&mut vm.space.names, "Value", PropKind::Float),
            ],
        )
        .unwrap();
    let _ = attr_mod_cls;
    let target_cls = vm
        .space
        .classes
        .define(
            "Test.PlayerTarget",
            Some(obj),
            vec![
                d(&mut vm.space.names, "TestStat", PropKind::FloatAttribute)
                    .with_flags(PropertyDecl::PLAIN_ATTRIBUTE),
                d(&mut vm.space.names, "TestStatBaseValue", PropKind::Float),
                d(&mut vm.space.names, "TestStatModifierStack", PropKind::Array(Box::new(o_kind.clone()))),
            ],
        )
        .unwrap();
    let wi_cls = vm
        .space
        .classes
        .define("Engine.WorldInfo", Some(obj), vec![d(&mut vm.space.names, "GRI", o_kind.clone())])
        .unwrap();
    let gri_cls = vm
        .space
        .classes
        .define(
            WILLOW_GRI,
            Some(obj),
            vec![
                d(&mut vm.space.names, "CurrentPlaythrough", PropKind::Int),
                d(&mut vm.space.names, "OverpowerLevelModifier", PropKind::Int),
                d(&mut vm.space.names, "PRIArray", PropKind::Array(Box::new(o_kind.clone()))),
            ],
        )
        .unwrap();
    let pri_cls = vm
        .space
        .classes
        .define(WILLOW_PRI, Some(obj), vec![d(&mut vm.space.names, "ExpLevel", PropKind::Int)])
        .unwrap();
    let wg_cls = vm
        .space
        .classes
        .define(
            "WillowGame.WillowGlobals",
            Some(obj),
            vec![d(&mut vm.space.names, "PlayThroughBasedBalanceModifiers", PropKind::Array(Box::new(o_kind.clone())))],
        )
        .unwrap();
    let bm_cls = vm
        .space
        .classes
        .define(
            "WillowGame.BalanceModifierDefinition",
            Some(obj),
            vec![d(&mut vm.space.names, "BalanceModifiers", PropKind::Array(Box::new(PropKind::Struct(bm_entry_st))))],
        )
        .unwrap();

    let params = vec![d(&mut vm.space.names, "TargetObject", o_kind.clone()).with_flags(PropertyDecl::PARAM)];
    let f = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse(APPLY_PLAYTHROUGH_EFFECTS).unwrap(),
                APPLY_PLAYTHROUGH_EFFECTS,
            )
            .with_static(true)
            .with_params(params),
        )
        .unwrap();
    register(&mut vm).unwrap();

    // Wire WorldInfo, GRI, WillowGlobals, BalanceState (all 3 level-cap packs -> cap 80 + OP up to 10).
    let actors = vm.add_service(ow_world::actors::Actors::new(obj)).unwrap();
    let wi = vm.space.alloc(wi_cls, "WI", None, Origin::Runtime).unwrap();
    let gri = vm.space.alloc(gri_cls, "GRI", None, Origin::Runtime).unwrap();
    let p_gri = vm.space.prop(wi_cls, "GRI").unwrap();
    vm.space.write(wi, PropAddr::scalar(p_gri), Value::Object(Some(gri))).unwrap();
    actors.borrow_mut().place_world_info(wi).unwrap();

    let wg = vm.space.alloc(wg_cls, "WG", None, Origin::Runtime).unwrap();
    let q = ow_world::query::install(&mut vm).unwrap();
    q.borrow_mut().set_globals(wg);

    let snap = BalanceSnapshot::new(
        Playthrough::UVHM,
        OpLevel::NONE,
        PlayerCount::SINGLE,
        ExpLevel::new(72),
        GameStage(72),
        AwesomeLevel::new(0),
        LevelCapUpgrades::ALL,
    )
    .unwrap();
    vm.add_service(BalanceState::new(snap)).unwrap();

    // Build attribute pointing at Target.TestStat.
    let ctx_r = vm.space.alloc(self_ctx_cls, "CtxR", None, Origin::Runtime).unwrap();
    let val_r = vm.space.alloc(prop_val_res_cls, "ValR", None, Origin::Runtime).unwrap();
    let p_pn = vm.space.prop(prop_val_res_cls, "PropertyName").unwrap();
    let stat_name = vm.space.names.intern("TestStat");
    vm.space.write(val_r, PropAddr::scalar(p_pn), Value::Name(stat_name)).unwrap();
    let attr = vm.space.alloc(attr_def_cls, "Att_TestStat", None, Origin::Runtime).unwrap();
    let p_cr = vm.space.prop(attr_def_cls, "ContextResolverChain").unwrap();
    let p_vr = vm.space.prop(attr_def_cls, "ValueResolverChain").unwrap();
    vm.space.write(attr, PropAddr::scalar(p_cr), Value::array(vec![Value::Object(Some(ctx_r))])).unwrap();
    vm.space.write(attr, PropAddr::scalar(p_vr), Value::array(vec![Value::Object(Some(val_r))])).unwrap();

    let mk_bm_row = |min_lvl: u8, bonus: f32| {
        let init_v = Value::structure(
            init_st,
            vec![Value::Float(bonus), Value::Object(None), Value::Object(None), Value::Float(1.0)],
        );
        // ModifierType 2 = PostAdd.
        let eff = Value::structure(eff_st, vec![Value::Object(Some(attr)), Value::Byte(2), init_v]);
        Value::structure(bm_entry_st, vec![Value::Byte(min_lvl), Value::array(vec![eff])])
    };

    let bm_uvhm = vm.space.alloc(bm_cls, "BM_UVHM", None, Origin::Runtime).unwrap();
    let p_bms = vm.space.prop(bm_cls, "BalanceModifiers").unwrap();
    // Unsorted / duplicate thresholds to prove backwards scan stops at LAST matching entry.
    vm.space
        .write(
            bm_uvhm,
            PropAddr::scalar(p_bms),
            Value::array(vec![
                mk_bm_row(50, 10.0),
                mk_bm_row(72, 20.0),
                mk_bm_row(72, 25.0),
                mk_bm_row(80, 30.0),
                mk_bm_row(88, 40.0),
            ]),
        )
        .unwrap();
    let p_ptmods = vm.space.prop(wg_cls, "PlayThroughBasedBalanceModifiers").unwrap();
    vm.space
        .write(
            wg,
            PropAddr::scalar(p_ptmods),
            Value::array(vec![Value::Object(None), Value::Object(None), Value::Object(Some(bm_uvhm))]),
        )
        .unwrap();

    let pri = vm.space.alloc(pri_cls, "PRI", None, Origin::Runtime).unwrap();
    // Unloaded/slotless non-WillowPlayerReplicationInfo entry in PRIArray must be skipped before residency check.
    let other_pri_cls = vm
        .space
        .classes
        .define("Engine.PlayerReplicationInfo", Some(obj), vec![d(&mut vm.space.names, "Dummy", PropKind::Int)])
        .unwrap();
    let unloaded_other_pri = vm.space.alloc(other_pri_cls, "OtherPRI", None, Origin::Runtime).unwrap();
    vm.space.heap.get_mut(unloaded_other_pri).unwrap().slots.clear();
    let p_pri_arr = vm.space.prop(gri_cls, "PRIArray").unwrap();
    vm.space
        .write(
            gri,
            PropAddr::scalar(p_pri_arr),
            Value::array(vec![Value::Object(Some(unloaded_other_pri)), Value::Object(Some(pri))]),
        )
        .unwrap();
    let p_pt = vm.space.prop(gri_cls, "CurrentPlaythrough").unwrap();
    let p_op = vm.space.prop(gri_cls, "OverpowerLevelModifier").unwrap();
    let p_exp = vm.space.prop(pri_cls, "ExpLevel").unwrap();
    vm.space.write(gri, PropAddr::scalar(p_pt), Value::Int(2)).unwrap();

    let p_stat = vm.space.prop(target_cls, "TestStat").unwrap();
    let p_base = vm.space.prop(target_cls, "TestStatBaseValue").unwrap();

    for (exp_lvl, op_lvl, want_bonus) in [(50, 0, 10.0_f32), (72, 0, 25.0_f32), (80, 0, 30.0_f32), (80, 8, 40.0_f32)] {
        let target = vm.space.alloc(target_cls, "Target", None, Origin::Runtime).unwrap();
        vm.space.write(target, PropAddr::scalar(p_stat), Value::Float(100.0)).unwrap();
        vm.space.write(target, PropAddr::scalar(p_base), Value::Float(100.0)).unwrap();
        vm.space.write(pri, PropAddr::scalar(p_exp), Value::Int(exp_lvl)).unwrap();
        vm.space.write(gri, PropAddr::scalar(p_op), Value::Int(op_lvl)).unwrap();

        vm.call(f, None, vec![Value::Object(Some(target))]).unwrap();
        assert_eq!(
            vm.space.read(target, PropAddr::scalar(p_stat)).unwrap(),
            &Value::Float(100.0 + want_bonus),
            "exp={exp_lvl} op={op_lvl}"
        );
    }
}

#[test]
fn from_context_delegates_directly_to_inner_value_resolver_and_preflights_inner_chains() {
    let mut sys = AttributeSystem::standard().unwrap();
    struct SelfCtx;
    impl ow_attr::api::ContextResolver for SelfCtx {
        fn resolve(
            &self,
            _sys: &AttributeSystem,
            _resolver: ObjRef,
            _attr: ObjRef,
            source: Option<ObjRef>,
            _cx: &mut EvalCx<'_>,
        ) -> Result<Option<ObjRef>, ow_attr::api::AttrError> {
            Ok(source)
        }
    }
    struct NullCtx;
    impl ow_attr::api::ContextResolver for NullCtx {
        fn resolve(
            &self,
            _sys: &AttributeSystem,
            _resolver: ObjRef,
            _attr: ObjRef,
            _source: Option<ObjRef>,
            _cx: &mut EvalCx<'_>,
        ) -> Result<Option<ObjRef>, ow_attr::api::AttrError> {
            Ok(None)
        }
    }
    sys = sys
        .with_context_resolver("Test.SelfContextResolver", SelfCtx)
        .unwrap()
        .with_context_resolver("Test.NullContextResolver", NullCtx)
        .unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), DefStore::new_empty(), Rc::new(sys), ParityMode::Off);

    let obj = vm.space.classes.define("Core.Object", None, vec![]).unwrap();
    let o_kind = PropKind::Object { class: obj };
    let d = |names: &mut ow_object::names::NameTable, n: &str, k: PropKind| PropertyDecl::new(names.intern(n), k);

    let init_st = vm
        .space
        .classes
        .define_struct(
            "Engine.AttributeInitializationDefinition.AttributeInitializationData",
            None,
            vec![
                d(&mut vm.space.names, "BaseValueConstant", PropKind::Float),
                d(&mut vm.space.names, "BaseValueAttribute", o_kind.clone()),
                d(&mut vm.space.names, "InitializationDefinition", o_kind.clone()),
                d(&mut vm.space.names, "BaseValueScaleConstant", PropKind::Float),
            ],
        )
        .unwrap();
    let fflag_st = vm
        .space
        .classes
        .define_struct(
            "Core.Object.Flag",
            None,
            vec![
                d(&mut vm.space.names, "Value", PropKind::Byte { enum_: None }),
                d(&mut vm.space.names, "Raised", PropKind::Byte { enum_: None }),
                d(&mut vm.space.names, "Lowered", PropKind::Byte { enum_: None }),
                d(&mut vm.space.names, "RaisedTime", PropKind::Float),
                d(&mut vm.space.names, "LoweredTime", PropKind::Float),
                d(&mut vm.space.names, "Duration", PropKind::Float),
            ],
        )
        .unwrap();
    let flag_init_st = vm
        .space
        .classes
        .define_struct(
            "GearboxFramework.FlagDefinition.FlagDefinitionInitialization",
            None,
            vec![
                d(&mut vm.space.names, "FlagToSet", o_kind.clone()),
                d(&mut vm.space.names, "ChanceTrue", PropKind::Struct(init_st)),
                d(&mut vm.space.names, "ProbabilityTrue", PropKind::Float),
                d(&mut vm.space.names, "Duration", PropKind::Struct(init_st)),
            ],
        )
        .unwrap();

    let self_ctx_cls = vm.space.classes.define("Test.SelfContextResolver", Some(obj), vec![]).unwrap();
    let null_ctx_cls = vm.space.classes.define("Test.NullContextResolver", Some(obj), vec![]).unwrap();
    let base_res_cls = vm.space.classes.define(FLAG_RESOLVER_BASE, Some(obj), vec![]).unwrap();
    let re_res_cls = vm.space.classes.define(FLAG_RESOLVER_RULE_ENGINE, Some(base_res_cls), vec![]).unwrap();
    let fn_res_cls = vm.space.classes.define(FLAG_RESOLVER_OBJECT_FUNC, Some(base_res_cls), vec![]).unwrap();
    let unk_res_cls = vm.space.classes.define("Test.UnknownFlagValueResolver", Some(base_res_cls), vec![]).unwrap();
    let prop_res_cls = vm
        .space
        .classes
        .define(
            FLAG_RESOLVER_OBJECT_PROP,
            Some(base_res_cls),
            vec![d(&mut vm.space.names, "PropertyName", PropKind::Str)],
        )
        .unwrap();
    let from_ctx_cls = vm
        .space
        .classes
        .define(
            FLAG_RESOLVER_FROM_CONTEXT,
            Some(base_res_cls),
            vec![
                d(&mut vm.space.names, "InnerFlag", o_kind.clone()),
                d(&mut vm.space.names, "ContextResolverChain", PropKind::Array(Box::new(o_kind.clone()))),
            ],
        )
        .unwrap();
    let flag_def_cls = vm
        .space
        .classes
        .define(
            "GearboxFramework.FlagDefinition",
            Some(obj),
            vec![
                d(&mut vm.space.names, "ContextResolverChain", PropKind::Array(Box::new(o_kind.clone()))),
                d(&mut vm.space.names, "ValueResolver", o_kind.clone()),
            ],
        )
        .unwrap();
    let re_cls = vm
        .space
        .classes
        .define(
            RULE_ENGINE,
            Some(obj),
            vec![
                d(&mut vm.space.names, "DynamicFlagDefinitions", PropKind::Array(Box::new(o_kind.clone()))),
                d(&mut vm.space.names, "DynamicFlags", PropKind::Array(Box::new(PropKind::Struct(fflag_st)))),
                d(&mut vm.space.names, "EmptyChainFlag", PropKind::Struct(fflag_st)),
                d(&mut vm.space.names, "NoDoubleResolveFlag", PropKind::Struct(fflag_st)),
            ],
        )
        .unwrap();

    let params = vec![
        d(&mut vm.space.names, "FlagsToSet", PropKind::Array(Box::new(PropKind::Struct(flag_init_st))))
            .with_flags(PropertyDecl::PARAM | PropertyDecl::OUT),
        d(&mut vm.space.names, "ContextSource", o_kind.clone()).with_flags(PropertyDecl::PARAM),
    ];
    let f = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse(APPLY_FLAG_INITIALIZATION).unwrap(),
                APPLY_FLAG_INITIALIZATION,
            )
            .with_static(true)
            .with_params(params),
        )
        .unwrap();
    register(&mut vm).unwrap();

    let mk_init = |val: f32| {
        Value::structure(
            init_st,
            vec![Value::Float(val), Value::Object(None), Value::Object(None), Value::Float(1.0)],
        )
    };
    let mk_entry = |flag: ObjRef| {
        Value::structure(
            flag_init_st,
            vec![Value::Object(Some(flag)), mk_init(1.0), Value::Float(0.0), mk_init(4.0)],
        )
    };
    let mk_flag = |vm: &mut Vm, name: &str, resolver: ObjRef, chain: Vec<ObjRef>| {
        let fd = vm.space.alloc(flag_def_cls, name, None, Origin::Runtime).unwrap();
        let pc = vm.space.prop(flag_def_cls, "ContextResolverChain").unwrap();
        let pv = vm.space.prop(flag_def_cls, "ValueResolver").unwrap();
        vm.space
            .write(fd, PropAddr::scalar(pc), Value::array(chain.into_iter().map(|o| Value::Object(Some(o))).collect()))
            .unwrap();
        vm.space.write(fd, PropAddr::scalar(pv), Value::Object(Some(resolver))).unwrap();
        fd
    };
    let mk_from_ctx = |vm: &mut Vm, name: &str, inner_flag: ObjRef, chain: Vec<ObjRef>| {
        let fc = vm.space.alloc(from_ctx_cls, name, None, Origin::Runtime).unwrap();
        let pi = vm.space.prop(from_ctx_cls, "InnerFlag").unwrap();
        let pc = vm.space.prop(from_ctx_cls, "ContextResolverChain").unwrap();
        vm.space.write(fc, PropAddr::scalar(pi), Value::Object(Some(inner_flag))).unwrap();
        vm.space
            .write(fc, PropAddr::scalar(pc), Value::array(chain.into_iter().map(|o| Value::Object(Some(o))).collect()))
            .unwrap();
        fc
    };

    let self_ctx = vm.space.alloc(self_ctx_cls, "SelfCtx", None, Origin::Runtime).unwrap();
    let null_ctx = vm.space.alloc(null_ctx_cls, "NullCtx", None, Origin::Runtime).unwrap();
    let re = vm.space.alloc(re_cls, "RE", None, Origin::Runtime).unwrap();

    // 1a. InnerFlag with EMPTY ContextResolverChain must still write via InnerFlag.ValueResolver.
    let prop_res_empty = vm.space.alloc(prop_res_cls, "PropResEmpty", None, Origin::Runtime).unwrap();
    let p_pn = vm.space.prop(prop_res_cls, "PropertyName").unwrap();
    vm.space.write(prop_res_empty, PropAddr::scalar(p_pn), Value::string("EmptyChainFlag")).unwrap();
    let inner_empty = mk_flag(&mut vm, "InnerEmpty", prop_res_empty, vec![]);
    let fc_empty = mk_from_ctx(&mut vm, "FcEmpty", inner_empty, vec![self_ctx]);
    let outer_empty = mk_flag(&mut vm, "OuterEmpty", fc_empty, vec![self_ctx]);

    // 1b. InnerFlag whose own ContextResolverChain returns None must NOT be re-run (no double context resolution).
    let prop_res_nodbl = vm.space.alloc(prop_res_cls, "PropResNoDbl", None, Origin::Runtime).unwrap();
    vm.space
        .write(prop_res_nodbl, PropAddr::scalar(p_pn), Value::string("NoDoubleResolveFlag"))
        .unwrap();
    let inner_nodbl = mk_flag(&mut vm, "InnerNoDbl", prop_res_nodbl, vec![null_ctx]);
    let fc_nodbl = mk_from_ctx(&mut vm, "FcNoDbl", inner_nodbl, vec![self_ctx]);
    let outer_nodbl = mk_flag(&mut vm, "OuterNoDbl", fc_nodbl, vec![self_ctx]);

    vm.call(f, None, vec![Value::array(vec![mk_entry(outer_empty), mk_entry(outer_nodbl)]), Value::Object(Some(re))])
        .unwrap();
    for field_name in ["EmptyChainFlag", "NoDoubleResolveFlag"] {
        let p = vm.space.prop(re_cls, field_name).unwrap();
        let st = vm.space.read(re, PropAddr::scalar(p)).unwrap().as_struct().unwrap();
        assert_eq!(st.fields[0], Value::Byte(1), "{field_name} must be raised via FromContext");
        assert_eq!(st.fields[5], Value::Float(4.0), "{field_name} duration must be written via FromContext");
    }

    // 2. Zero-effects preflight: entry 0 is a valid RuleEngine flag, entry 1 is FromContext -> invalid inner resolver.
    // Every refusal must happen BEFORE entry 0 registers on RuleEngine or draws RNG.
    let re_res = vm.space.alloc(re_res_cls, "ReRes", None, Origin::Runtime).unwrap();
    let flag_ok = mk_flag(&mut vm, "FlagOk", re_res, vec![self_ctx]);

    let fn_res = vm.space.alloc(fn_res_cls, "FnRes", None, Origin::Runtime).unwrap();
    let inner_fn = mk_flag(&mut vm, "InnerFn", fn_res, vec![]);
    let fc_fn = mk_from_ctx(&mut vm, "FcFn", inner_fn, vec![]);
    let outer_fn = mk_flag(&mut vm, "OuterFn", fc_fn, vec![self_ctx]);

    let unk_res = vm.space.alloc(unk_res_cls, "UnkRes", None, Origin::Runtime).unwrap();
    let inner_unk = mk_flag(&mut vm, "InnerUnk", unk_res, vec![]);
    let fc_unk = mk_from_ctx(&mut vm, "FcUnk", inner_unk, vec![]);
    let outer_unk = mk_flag(&mut vm, "OuterUnk", fc_unk, vec![self_ctx]);

    let cycle_a = vm.space.alloc(flag_def_cls, "CycleA", None, Origin::Runtime).unwrap();
    let cycle_b = vm.space.alloc(flag_def_cls, "CycleB", None, Origin::Runtime).unwrap();
    let fc_to_b = mk_from_ctx(&mut vm, "FcToB", cycle_b, vec![]);
    let fc_to_a = mk_from_ctx(&mut vm, "FcToA", cycle_a, vec![]);
    let pc_fd = vm.space.prop(flag_def_cls, "ContextResolverChain").unwrap();
    let pv_fd = vm.space.prop(flag_def_cls, "ValueResolver").unwrap();
    vm.space.write(cycle_a, PropAddr::scalar(pc_fd), Value::array(vec![Value::Object(Some(self_ctx))])).unwrap();
    vm.space.write(cycle_a, PropAddr::scalar(pv_fd), Value::Object(Some(fc_to_b))).unwrap();
    vm.space.write(cycle_b, PropAddr::scalar(pv_fd), Value::Object(Some(fc_to_a))).unwrap();

    let unloaded_inner = vm.space.alloc(flag_def_cls, "UnloadedInner", None, Origin::Runtime).unwrap();
    vm.space.heap.get_mut(unloaded_inner).unwrap().slots.clear();
    let fc_unloaded = mk_from_ctx(&mut vm, "FcUnloaded", unloaded_inner, vec![]);
    let outer_unloaded = mk_flag(&mut vm, "OuterUnloaded", fc_unloaded, vec![self_ctx]);

    let p_defs = vm.space.prop(re_cls, "DynamicFlagDefinitions").unwrap();
    for (label, bad_flag, check) in [
        ("ObjectFunction", outer_fn, (|e: &VmError| matches!(e, VmError::NotYet(n) if n.missing == ow_core::Missing::NotPorted && !n.what.contains("partial writes"))) as fn(&VmError) -> bool),
        ("UnknownSubclass", outer_unk, |e| matches!(e, VmError::NotYet(n) if n.missing == ow_core::Missing::NotPorted && !n.what.contains("partial writes"))),
        ("Cycle", cycle_a, |e| matches!(e, VmError::Script { message, .. } if message.contains("cyclic"))),
        ("UnloadedInner", outer_unloaded, |e| matches!(e, VmError::NotYet(n) if n.missing == ow_core::Missing::LayerAbsent("ow-defs") && !n.what.contains("partial writes"))),
    ] {
        let draws_before = vm.rng.draws();
        let writes_before = vm.space.heap.committed_writes();
        let err = vm
            .call(f, None, vec![Value::array(vec![mk_entry(flag_ok), mk_entry(bad_flag)]), Value::Object(Some(re))])
            .unwrap_err();
        assert!(check(&err), "{label}: unexpected error {err:?}");
        assert_eq!(vm.rng.draws(), draws_before, "{label}: 0 RNG draws before preflight refusal");
        assert_eq!(vm.space.heap.committed_writes(), writes_before, "{label}: 0 heap writes before preflight refusal");
        assert!(
            vm.space.read(re, PropAddr::scalar(p_defs)).unwrap().elements().unwrap().is_empty(),
            "{label}: entry 0 must not register on RuleEngine"
        );
    }
}

/// `NATIVE_RESOLVE_CONTEXT.md` §3 (`FlagDefinition.ResolveContext`): a `None` answer from a resolver in
/// `FlagToSet.ContextResolverChain` stops the chain while keeping the context so far (`current`), so
/// `ApplyFlagInitialization` applies the flag rather than skipping the entry.
#[test]
fn flag_context_resolver_none_keeps_context_so_far_and_applies_flag() {
    use std::cell::Cell;

    let mut sys = AttributeSystem::standard().unwrap();
    struct NullCtx;
    impl ow_attr::api::ContextResolver for NullCtx {
        fn resolve(
            &self,
            _sys: &AttributeSystem,
            _resolver: ObjRef,
            _attr: ObjRef,
            _source: Option<ObjRef>,
            _cx: &mut EvalCx<'_>,
        ) -> Result<Option<ObjRef>, ow_attr::api::AttrError> {
            Ok(None)
        }
    }
    struct RedirectCtx(Rc<Cell<Option<ObjRef>>>);
    impl ow_attr::api::ContextResolver for RedirectCtx {
        fn resolve(
            &self,
            _sys: &AttributeSystem,
            _resolver: ObjRef,
            _attr: ObjRef,
            _source: Option<ObjRef>,
            _cx: &mut EvalCx<'_>,
        ) -> Result<Option<ObjRef>, ow_attr::api::AttrError> {
            Ok(self.0.get())
        }
    }
    struct ShouldNotRunCtx;
    impl ow_attr::api::ContextResolver for ShouldNotRunCtx {
        fn resolve(
            &self,
            _sys: &AttributeSystem,
            _resolver: ObjRef,
            _attr: ObjRef,
            _source: Option<ObjRef>,
            _cx: &mut EvalCx<'_>,
        ) -> Result<Option<ObjRef>, ow_attr::api::AttrError> {
            panic!("resolver after None in FlagDefinition.ContextResolverChain must not run");
        }
    }
    let target = Rc::new(Cell::new(None));
    sys = sys
        .with_context_resolver("Test.NullContextResolver", NullCtx)
        .unwrap()
        .with_context_resolver("Test.RedirectContextResolver", RedirectCtx(target.clone()))
        .unwrap()
        .with_context_resolver("Test.ShouldNotRunContextResolver", ShouldNotRunCtx)
        .unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), DefStore::new_empty(), Rc::new(sys), ParityMode::Off);

    let obj = vm.space.classes.define("Core.Object", None, vec![]).unwrap();
    let o_kind = PropKind::Object { class: obj };
    let d = |names: &mut ow_object::names::NameTable, n: &str, k: PropKind| PropertyDecl::new(names.intern(n), k);

    let init_st = vm
        .space
        .classes
        .define_struct(
            "Engine.AttributeInitializationDefinition.AttributeInitializationData",
            None,
            vec![
                d(&mut vm.space.names, "BaseValueConstant", PropKind::Float),
                d(&mut vm.space.names, "BaseValueAttribute", o_kind.clone()),
                d(&mut vm.space.names, "InitializationDefinition", o_kind.clone()),
                d(&mut vm.space.names, "BaseValueScaleConstant", PropKind::Float),
            ],
        )
        .unwrap();
    let fflag_st = vm
        .space
        .classes
        .define_struct(
            "Core.Object.Flag",
            None,
            vec![
                d(&mut vm.space.names, "Value", PropKind::Byte { enum_: None }),
                d(&mut vm.space.names, "Raised", PropKind::Byte { enum_: None }),
                d(&mut vm.space.names, "Lowered", PropKind::Byte { enum_: None }),
                d(&mut vm.space.names, "RaisedTime", PropKind::Float),
                d(&mut vm.space.names, "LoweredTime", PropKind::Float),
                d(&mut vm.space.names, "Duration", PropKind::Float),
            ],
        )
        .unwrap();
    let flag_init_st = vm
        .space
        .classes
        .define_struct(
            "GearboxFramework.FlagDefinition.FlagDefinitionInitialization",
            None,
            vec![
                d(&mut vm.space.names, "FlagToSet", o_kind.clone()),
                d(&mut vm.space.names, "ChanceTrue", PropKind::Struct(init_st)),
                d(&mut vm.space.names, "ProbabilityTrue", PropKind::Float),
                d(&mut vm.space.names, "Duration", PropKind::Struct(init_st)),
            ],
        )
        .unwrap();

    let null_ctx_cls = vm.space.classes.define("Test.NullContextResolver", Some(obj), vec![]).unwrap();
    let redir_ctx_cls = vm.space.classes.define("Test.RedirectContextResolver", Some(obj), vec![]).unwrap();
    let stop_ctx_cls = vm.space.classes.define("Test.ShouldNotRunContextResolver", Some(obj), vec![]).unwrap();
    let base_res_cls = vm.space.classes.define(FLAG_RESOLVER_BASE, Some(obj), vec![]).unwrap();
    let re_res_cls = vm.space.classes.define(FLAG_RESOLVER_RULE_ENGINE, Some(base_res_cls), vec![]).unwrap();
    let flag_def_cls = vm
        .space
        .classes
        .define(
            "GearboxFramework.FlagDefinition",
            Some(obj),
            vec![
                d(&mut vm.space.names, "ContextResolverChain", PropKind::Array(Box::new(o_kind.clone()))),
                d(&mut vm.space.names, "ValueResolver", o_kind.clone()),
            ],
        )
        .unwrap();
    let re_cls = vm
        .space
        .classes
        .define(
            RULE_ENGINE,
            Some(obj),
            vec![
                d(&mut vm.space.names, "DynamicFlagDefinitions", PropKind::Array(Box::new(o_kind.clone()))),
                d(&mut vm.space.names, "DynamicFlags", PropKind::Array(Box::new(PropKind::Struct(fflag_st)))),
            ],
        )
        .unwrap();

    let params = vec![
        d(&mut vm.space.names, "FlagsToSet", PropKind::Array(Box::new(PropKind::Struct(flag_init_st))))
            .with_flags(PropertyDecl::PARAM | PropertyDecl::OUT),
        d(&mut vm.space.names, "ContextSource", o_kind.clone()).with_flags(PropertyDecl::PARAM),
    ];
    let f = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse(APPLY_FLAG_INITIALIZATION).unwrap(),
                APPLY_FLAG_INITIALIZATION,
            )
            .with_static(true)
            .with_params(params),
        )
        .unwrap();
    register(&mut vm).unwrap();

    let mk_init = |val: f32| {
        Value::structure(
            init_st,
            vec![Value::Float(val), Value::Object(None), Value::Object(None), Value::Float(1.0)],
        )
    };
    let mk_entry = |flag: ObjRef, dur: f32| {
        Value::structure(
            flag_init_st,
            vec![Value::Object(Some(flag)), mk_init(1.0), Value::Float(0.0), mk_init(dur)],
        )
    };
    let mk_flag = |vm: &mut Vm, name: &str, resolver: ObjRef, chain: Vec<ObjRef>| {
        let fd = vm.space.alloc(flag_def_cls, name, None, Origin::Runtime).unwrap();
        let pc = vm.space.prop(flag_def_cls, "ContextResolverChain").unwrap();
        let pv = vm.space.prop(flag_def_cls, "ValueResolver").unwrap();
        vm.space
            .write(fd, PropAddr::scalar(pc), Value::array(chain.into_iter().map(|o| Value::Object(Some(o))).collect()))
            .unwrap();
        vm.space.write(fd, PropAddr::scalar(pv), Value::Object(Some(resolver))).unwrap();
        fd
    };

    let null_ctx = vm.space.alloc(null_ctx_cls, "NullCtx", None, Origin::Runtime).unwrap();
    let redir_ctx = vm.space.alloc(redir_ctx_cls, "RedirCtx", None, Origin::Runtime).unwrap();
    let stop_ctx = vm.space.alloc(stop_ctx_cls, "StopCtx", None, Origin::Runtime).unwrap();
    let re_res = vm.space.alloc(re_res_cls, "ReRes", None, Origin::Runtime).unwrap();
    let re = vm.space.alloc(re_cls, "RE", None, Origin::Runtime).unwrap();
    let other_source = vm.space.alloc(obj, "OtherSource", None, Origin::Runtime).unwrap();
    target.set(Some(re));

    // 1. Single NullContextResolver keeps ContextSource (`re`) and applies the flag + draws RNG.
    let flag_direct = mk_flag(&mut vm, "FlagNullKeepsSource", re_res, vec![null_ctx]);
    let draws_before = vm.rng.draws();
    vm.call(f, None, vec![Value::array(vec![mk_entry(flag_direct, 5.0)]), Value::Object(Some(re))])
        .unwrap();
    assert_eq!(vm.rng.draws(), draws_before + 1, "RNG draw must run when NullCtx keeps ContextSource");

    // 2. [RedirectCtx -> re, NullCtx -> None, ShouldNotRunCtx] keeps `re` (context so far) and stops the chain.
    let flag_chained = mk_flag(&mut vm, "FlagNullStopsAfterRedirect", re_res, vec![redir_ctx, null_ctx, stop_ctx]);
    vm.call(f, None, vec![Value::array(vec![mk_entry(flag_chained, 9.0)]), Value::Object(Some(other_source))])
        .unwrap();

    let p_defs = vm.space.prop(re_cls, "DynamicFlagDefinitions").unwrap();
    let p_flags = vm.space.prop(re_cls, "DynamicFlags").unwrap();
    let defs = vm.space.read(re, PropAddr::scalar(p_defs)).unwrap().elements().unwrap().to_vec();
    let flags = vm.space.read(re, PropAddr::scalar(p_flags)).unwrap().elements().unwrap().to_vec();
    assert_eq!(defs, vec![Value::Object(Some(flag_direct)), Value::Object(Some(flag_chained))]);
    assert_eq!(flags[0].as_struct().unwrap().fields[0], Value::Byte(1));
    assert_eq!(flags[0].as_struct().unwrap().fields[5], Value::Float(5.0));
    assert_eq!(flags[1].as_struct().unwrap().fields[0], Value::Byte(1));
    assert_eq!(flags[1].as_struct().unwrap().fields[5], Value::Float(9.0));
}
