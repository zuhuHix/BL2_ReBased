//! `TargetableAttributeValueResolver` on a synthetic world (rule 9: invented objects; the class, field and attribute
//! names are the packages' names, so the resolver meets the shapes it reads).

use ow_core::{Missing, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, ObjRef, PropAddr};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_package::store::PackageStore;

use super::testworld::{Fx, system};
use crate::api::{AttrError, EvalCx};

const CLASS: &str = "WillowGame.TargetableAttributeValueResolver";

/// An attribute named `name` whose one value resolver is a Targetable resolver; the resolver is a subobject of the
/// attribute when `listed_as_subobject` (the installed shape), else a top-level object; the chain lists it either way.
fn attr(fx: &mut Fx, name: &str, listed_as_subobject: bool) -> ObjRef {
    let ctx = fx.no_context();
    let attr = fx.attr(name, vec![ctx], vec![]);
    let c = fx.by_path(CLASS);
    let outer = listed_as_subobject.then_some(attr);
    let r =
        fx.w.space
            .alloc(
                c,
                "TargetableAttributeValueResolver_0",
                outer,
                Origin::Runtime,
            )
            .unwrap();
    let p =
        fx.w.space
            .prop(fx.c.attribute, "ValueResolverChain")
            .unwrap();
    fx.w.space
        .write(
            attr,
            PropAddr::scalar(p),
            Value::array(vec![Value::Object(Some(r))]),
        )
        .unwrap();
    attr
}

fn mode(fx: &mut Fx, mode: ParityMode) {
    fx.w.defs = Some(DefStore::new(
        PackageStore::new_empty(),
        IdentityPolicy::FirstInScanOrder,
        mode,
    ));
}

fn value(fx: &mut Fx, attr: ObjRef, source: ObjRef) -> Result<f32, AttrError> {
    system()
        .value_of(attr, Some(source), None, &mut EvalCx::new(&mut fx.w))
        .map(|v| v.unwrap().value)
}

fn base(fx: &mut Fx, attr: ObjRef, source: ObjRef) -> Result<f32, AttrError> {
    system()
        .base_value_of(attr, Some(source), None, &mut EvalCx::new(&mut fx.w))
        .map(|v| v.unwrap().value)
}

fn missing(e: AttrError) -> Missing {
    match e {
        AttrError::NotYet(n) => n.missing,
        other => panic!("expected NotYet, got {other:?}"),
    }
}

fn text(e: &AttrError) -> String {
    e.to_string()
}

#[test]
fn reference_answers_not_a_champion_for_the_champion_attribute_whatever_the_context() {
    let mut fx = Fx::new();
    mode(&mut fx, ParityMode::Reference);
    let champion = attr(&mut fx, "Targetable_Is_Champion", true);
    let c = fx.c.object;
    let a = fx.w.space.alloc(c, "A", None, Origin::Runtime).ok();
    let sources: Vec<ObjRef> = [a, Some(fx.no_context())].into_iter().flatten().collect();
    for source in sources {
        assert_eq!(value(&mut fx, champion, source).unwrap(), 0.0);
        assert_eq!(base(&mut fx, champion, source).unwrap(), 0.0);
    }
}

#[test]
fn reference_refuses_any_other_attribute_and_an_outer_that_does_not_list_it() {
    let mut fx = Fx::new();
    mode(&mut fx, ParityMode::Reference);
    let source = fx.no_context();
    let other = attr(&mut fx, "Targetable_Is_Something", true);
    let e = value(&mut fx, other, source).unwrap_err();
    assert!(
        text(&e).contains("stands in only Targetable_Is_Champion"),
        "{e}"
    );
    assert!(matches!(missing(e), Missing::NotRead));
    // Named as the champion attribute, but the resolver is not its subobject: not the installed shape.
    let loose = attr(&mut fx, "Targetable_Is_Champion", false);
    let e = value(&mut fx, loose, source).unwrap_err();
    assert!(text(&e).contains("is not an attribute definition"), "{e}");
    assert!(matches!(missing(e), Missing::NotRead));
}

/// The Off rule (`NATIVE_TARGETABLE_RESOLVER.md` section 5 + `NATIVE_TARGETABLE_RESOLVER_GAPS.md` sections 1–5).
/// Invented classes on the packages' paths covering all 37 `ITargetable` and 9 `BaseBalanceDefinition` partitions.
struct Off {
    fx: Fx,
    champion: ObjRef,
    resolver: ObjRef,
}

impl Off {
    fn new(store: bool) -> Off {
        let mut fx = Fx::new();
        if store {
            mode(&mut fx, ParityMode::Off);
        }
        let champion = attr(&mut fx, "Targetable_Is_Champion", true);
        let resolver = {
            let p = fx.w.space.prop(fx.c.attribute, "ValueResolverChain").unwrap();
            let chain = fx.w.space.read(champion, PropAddr::scalar(p)).unwrap();
            let Value::Object(Some(r)) = chain.elements().unwrap()[0] else { panic!("no resolver") };
            r
        };
        let object = fx.c.object;
        let space = &mut fx.w.space;
        let define = |space: &mut ObjectSpace, path: &str, sup: ClassId, props: Vec<(&str, PropKind)>, native: bool| {
            let decls = props.into_iter().map(|(n, k)| PropertyDecl::new(space.names.intern(n), k)).collect();
            let c = space.classes.define(path, Some(sup), decls).unwrap();
            if native {
                space.classes.mark_native(c).unwrap();
            }
            c
        };
        let bdd = PropertyDecl::new(space.names.intern("BalanceDefinition"), PropKind::Object { class: object });
        let state = space.classes.define_struct("WillowGame.WillowAIPawn.BalanceDefinitionState", None, vec![bdd]).unwrap();
        let actor = define(space, "Engine.Actor", object, vec![], false);
        let pawn = define(space, "Engine.Pawn", actor, vec![("BalanceDefinitionState", PropKind::Struct(state))], true);
        let gbx_pawn = define(space, "GearboxFramework.GearboxPawn", pawn, vec![], true);
        let willow = define(space, "WillowGame.WillowPawn", gbx_pawn, vec![], true);
        define(space, "WillowGame.WillowPlayerPawn", willow, vec![], true);
        let ai = define(space, "WillowGame.WillowAIPawn", willow, vec![], true);
        define(space, "WillowGame.WillowAICranePawn", ai, vec![], true);
        define(space, "WillowGame.DeployableTurretActor", ai, vec![], true);
        define(space, "Toy.ToyAIPawn", ai, vec![], false);

        let veh_base = define(space, "WillowGame.WillowVehicleBase", pawn, vec![], true);
        define(space, "WillowGame.WillowWeaponPawn", veh_base, vec![], true);
        let veh = define(space, "WillowGame.WillowVehicle", veh_base, vec![], true);
        define(space, "WillowGame.WillowVehicle_WheeledVehicle", veh, vec![], true);
        define(space, "WillowGame.WillowVehicle_Turret", veh, vec![], false);

        let proj = define(space, "WillowGame.WillowProjectile", actor, vec![], true);
        define(space, "WillowGame.WillowServerSideProjectile", proj, vec![], true);
        let io = define(space, "WillowGame.WillowInteractiveObject", actor, vec![], true);
        define(space, "WillowGame.WillowVendingMachine", io, vec![], true);
        let controller = define(space, "Engine.Controller", actor, vec![], true);
        define(space, "WillowGame.WillowMind", controller, vec![], true);

        let base = define(space, "Engine.BaseBalanceDefinition", object, vec![("ToyField", PropKind::Bool)], true);
        define(space, "WillowGame.AIPawnBalanceDefinition", base, vec![("Champion", PropKind::Bool)], true);
        define(space, "WillowGame.VehicleBalanceDefinition", base, vec![("Champion", PropKind::Bool)], true);
        define(space, "WillowGame.InteractiveObjectBalanceDefinition", base, vec![], true);
        let inv_bal = define(space, "WillowGame.InventoryBalanceDefinition", base, vec![], true);
        define(space, "WillowGame.ItemBalanceDefinition", inv_bal, vec![], true);
        define(space, "WillowGame.ClassModBalanceDefinition", inv_bal, vec![], true);
        let wep_bal = define(space, "WillowGame.WeaponBalanceDefinition", inv_bal, vec![], true);
        define(space, "WillowGame.MissionWeaponBalanceDefinition", wep_bal, vec![], true);
        define(space, "WillowGame.GameBalanceDefinition", object, vec![], true);
        Off { fx, champion, resolver }
    }

    fn make(&mut self, path: &str) -> ObjRef {
        let c = self.fx.by_path(path);
        self.fx.w.space.alloc(c, "Toy", None, Origin::Runtime).unwrap()
    }

    fn lazy(&mut self, path: &str) -> ObjRef {
        let c = self.fx.by_path(path);
        self.fx.w.space.alloc_stand_in(c, "Lazy", Origin::Default { class: c }).unwrap()
    }

    /// A pawn or vehicle (of `class`) on `balance`.
    fn with_balance(&mut self, class: &str, balance: Option<ObjRef>) -> ObjRef {
        let pawn = self.make(class);
        let space = &mut self.fx.w.space;
        let st = space.classes.struct_by_path("WillowGame.WillowAIPawn.BalanceDefinitionState").unwrap();
        let p = space.prop(space.heap.get(pawn).unwrap().class, "BalanceDefinitionState").unwrap();
        *space.slot_mut(pawn, PropAddr::scalar(p)).unwrap() = Value::structure(st, vec![Value::Object(balance)]);
        pawn
    }

    fn balance(&mut self, path: &str, champion: Option<bool>) -> ObjRef {
        let b = self.make(path);
        if let Some(c) = champion {
            let space = &mut self.fx.w.space;
            let p = space.prop(space.heap.get(b).unwrap().class, "Champion").unwrap();
            *space.slot_mut(b, PropAddr::scalar(p)).unwrap() = Value::Bool(c);
        }
        b
    }

    fn set_value(&mut self, v: u8) {
        let space = &mut self.fx.w.space;
        let p = space.prop(space.heap.get(self.resolver).unwrap().class, "ValueToResolve").unwrap();
        *space.slot_mut(self.resolver, PropAddr::scalar(p)).unwrap() = Value::Byte(v);
    }

    fn marks(&self) -> (u64, u64, usize) {
        let w = &self.fx.w;
        (w.space.heap.committed_writes(), w.defs.as_ref().map_or(0, |d| d.load_transitions()), w.space.names.len())
    }

    /// The value and the base value through the system (they must agree), with nothing written, loaded or interned.
    fn ask(&mut self, context: ObjRef) -> Result<f32, AttrError> {
        let before = self.marks();
        let v = value(&mut self.fx, self.champion, context);
        let b = base(&mut self.fx, self.champion, context);
        assert_eq!(self.marks(), before, "nothing written, loaded or interned");
        match (&v, &b) {
            (Ok(x), Ok(y)) => assert_eq!(x, y, "the base value equals the value"),
            (Err(x), Err(y)) => assert_eq!(text(x), text(y), "the base value refuses as the value"),
            _ => panic!("value {v:?} and base {b:?} differ"),
        }
        v
    }

    fn refused(&mut self, context: ObjRef) -> String {
        let e = self.ask(context).unwrap_err();
        let AttrError::NotYet(n) = &e else { panic!("{e:?}") };
        assert_eq!((n.missing.clone(), n.record), (Missing::NotPorted, super::targetable::RECORD_GAPS), "{e}");
        n.what.to_string()
    }
}

// 1. WillowAIPawn & WillowVehicle subtrees delegate to their balance's Champion.
#[test]
fn off_ai_pawns_and_vehicles_answer_their_balance_champion() {
    for store in [true, false] {
        let mut x = Off::new(store);
        for (champion, want) in [(true, 1.0), (false, 0.0)] {
            let ai_bal = x.balance("WillowGame.AIPawnBalanceDefinition", Some(champion));
            for class in [
                "WillowGame.WillowAIPawn",
                "WillowGame.WillowAICranePawn",
                "WillowGame.DeployableTurretActor",
                "Toy.ToyAIPawn",
            ] {
                let pawn = x.with_balance(class, Some(ai_bal));
                assert_eq!(x.ask(pawn).unwrap(), want, "{class} champion {champion}");
            }
            let veh_bal = x.balance("WillowGame.VehicleBalanceDefinition", Some(champion));
            for class in [
                "WillowGame.WillowVehicle",
                "WillowGame.WillowVehicle_WheeledVehicle",
                "WillowGame.WillowVehicle_Turret",
            ] {
                let veh = x.with_balance(class, Some(veh_bal));
                assert_eq!(x.ask(veh).unwrap(), want, "{class} champion {champion}");
            }
        }
        for class in ["WillowGame.WillowAIPawn", "WillowGame.WillowVehicle"] {
            let o = x.with_balance(class, None);
            assert_eq!(x.ask(o).unwrap(), 0.0, "{class} no balance");
        }
    }
}

// 2. All unconditional-false ITargetable partitions (never reading BalanceDefinitionState) + non-targetable + None.
#[test]
fn off_non_balance_targetables_mind_and_no_context_answer_zero() {
    let mut x = Off::new(true);
    for class in [
        "Engine.Pawn",
        "GearboxFramework.GearboxPawn",
        "WillowGame.WillowPawn",
        "WillowGame.WillowPlayerPawn",
        "WillowGame.WillowVehicleBase",
        "WillowGame.WillowWeaponPawn",
        "WillowGame.WillowInteractiveObject",
        "WillowGame.WillowVendingMachine",
        "WillowGame.WillowProjectile",
        "WillowGame.WillowServerSideProjectile",
        "WillowGame.WillowMind",
    ] {
        let o = x.make(class);
        assert_eq!(x.ask(o).unwrap(), 0.0, "{class}");
    }
    let before = x.marks();
    let mut cx = EvalCx::new(&mut x.fx.w);
    assert_eq!(super::targetable::read_off(&mut cx, x.resolver, None).unwrap(), 0.0, "no context");
    assert_eq!(x.marks(), before);
}

// 3. ValueToResolve != 0 answers 0.0 without inspecting context.
#[test]
fn off_a_value_to_resolve_other_than_is_champion_answers_zero() {
    let mut x = Off::new(true);
    let b = x.balance("WillowGame.AIPawnBalanceDefinition", Some(true));
    let pawn = x.with_balance("WillowGame.WillowAIPawn", Some(b));
    assert_eq!(x.ask(pawn).unwrap(), 1.0);
    x.set_value(1);
    assert_eq!(x.ask(pawn).unwrap(), 0.0, "TARGETABLE_MAX");
}

// 4. All other BaseBalanceDefinition subclasses answer 0.0; non-BaseBalanceDefinition and bad Champion -> BadData.
#[test]
fn off_other_base_balances_answer_zero_and_non_balance_or_bad_champion_is_bad_data() {
    let mut x = Off::new(true);
    for bal_class in [
        "Engine.BaseBalanceDefinition",
        "WillowGame.InteractiveObjectBalanceDefinition",
        "WillowGame.InventoryBalanceDefinition",
        "WillowGame.ItemBalanceDefinition",
        "WillowGame.ClassModBalanceDefinition",
        "WillowGame.WeaponBalanceDefinition",
        "WillowGame.MissionWeaponBalanceDefinition",
    ] {
        let bal = x.balance(bal_class, None);
        let pawn = x.with_balance("WillowGame.WillowAIPawn", Some(bal));
        assert_eq!(x.ask(pawn).unwrap(), 0.0, "{bal_class}");
    }
    // Non-BaseBalanceDefinition object in BalanceDefinition -> BadData.
    let non_bal = x.make("WillowGame.GameBalanceDefinition");
    let pawn = x.with_balance("WillowGame.WillowAIPawn", Some(non_bal));
    assert!(matches!(x.ask(pawn), Err(AttrError::BadData { .. })), "non-BaseBalanceDefinition must be BadData");

    // Non-scalar Champion (array_dim > 1) -> BadData.
    let mut fx2 = Fx::new();
    mode(&mut fx2, ParityMode::Off);
    let champ_attr = attr(&mut fx2, "Targetable_Is_Champion", true);
    let obj = fx2.c.object;
    let sp = &mut fx2.w.space;
    let bdd = PropertyDecl::new(sp.names.intern("BalanceDefinition"), PropKind::Object { class: obj });
    let st = sp.classes.define_struct("Toy.BalState", None, vec![bdd]).unwrap();
    let pawn_cls = sp
        .classes
        .define("Engine.Pawn", Some(obj), vec![PropertyDecl::new(sp.names.intern("BalanceDefinitionState"), PropKind::Struct(st))])
        .unwrap();
    let ai_cls = sp.classes.define("WillowGame.WillowAIPawn", Some(pawn_cls), vec![]).unwrap();
    let base_cls = sp.classes.define("Engine.BaseBalanceDefinition", Some(obj), vec![]).unwrap();
    let bad_bal_cls = sp
        .classes
        .define(
            "WillowGame.AIPawnBalanceDefinition",
            Some(base_cls),
            vec![PropertyDecl::new(sp.names.intern("Champion"), PropKind::Bool).with_array_dim(2)],
        )
        .unwrap();
    let bal_obj = sp.alloc(bad_bal_cls, "BadBal", None, Origin::Runtime).unwrap();
    let ai_obj = sp.alloc(ai_cls, "AI", None, Origin::Runtime).unwrap();
    let p = sp.prop(ai_cls, "BalanceDefinitionState").unwrap();
    *sp.slot_mut(ai_obj, PropAddr::scalar(p)).unwrap() = Value::structure(st, vec![Value::Object(Some(bal_obj))]);
    assert!(matches!(value(&mut fx2, champ_attr, ai_obj), Err(AttrError::BadData { .. })));
}

// 5. Lazy / unloaded resolver, context, balance -> NotPorted with zero loads.
#[test]
fn off_lazy_objects_are_not_ported_with_zero_loads() {
    let mut x = Off::new(true);
    let lazy_balance = x.lazy("WillowGame.AIPawnBalanceDefinition");
    let pawn = x.with_balance("WillowGame.WillowAIPawn", Some(lazy_balance));
    assert_eq!(x.refused(pawn), super::targetable::BALANCE_NOT_LOADED);
    let lazy_pawn = x.lazy("WillowGame.WillowAIPawn");
    assert_eq!(x.refused(lazy_pawn), super::targetable::CONTEXT_NOT_LOADED);
    // Ancestry precedes residency: unloaded AlwaysFalse context or balance returns 0.0 without failing residency.
    let lazy_player = x.lazy("WillowGame.WillowPlayerPawn");
    assert_eq!(x.ask(lazy_player).unwrap(), 0.0);
    let lazy_io_bal = x.lazy("WillowGame.InteractiveObjectBalanceDefinition");
    let ai_with_lazy_io_bal = x.with_balance("WillowGame.WillowAIPawn", Some(lazy_io_bal));
    assert_eq!(x.ask(ai_with_lazy_io_bal).unwrap(), 0.0);

    // Unloaded resolver (step 0): NotPorted, zero loads.
    let player = x.make("WillowGame.WillowPlayerPawn");
    let class = x.fx.w.space.heap.get(x.resolver).unwrap().class;
    x.fx.w.space.heap.get_mut(x.resolver).unwrap().slots.clear();
    assert!(x.fx.w.space.classes.get_layout(class).unwrap().slot_count() > 0);
    let before = x.marks();
    let mut cx = EvalCx::new(&mut x.fx.w);
    let e = super::targetable::read_off(&mut cx, x.resolver, Some(player)).unwrap_err();
    let AttrError::NotYet(n) = &e else { panic!("{e:?}") };
    assert_eq!(
        (n.missing.clone(), n.what.as_ref()),
        (Missing::NotPorted, super::targetable::RESOLVER_NOT_LOADED)
    );
    assert_eq!(x.marks(), before, "nothing loaded");
}

// 6. Off writes return no storage (false no-op, zero writes/loads/RNG); Reference keeps NotPorted.
#[test]
fn writes_are_noop_in_off_and_not_ported_in_reference() {
    // Reference: storage refuses with NotPorted.
    {
        let mut fx = Fx::new();
        mode(&mut fx, ParityMode::Reference);
        let champion = attr(&mut fx, "Targetable_Is_Champion", true);
        let source = fx.no_context();
        let sys = system();
        let resolver = {
            let p = fx.w.space.prop(fx.c.attribute, "ValueResolverChain").unwrap();
            let chain = fx.w.space.read(champion, PropAddr::scalar(p)).unwrap();
            let Value::Object(Some(r)) = chain.elements().unwrap()[0] else { panic!("no resolver") };
            r
        };
        let r = sys.value_resolver(&fx.w.space, resolver).unwrap();
        let e = r.storage(&sys, resolver, source, &mut EvalCx::new(&mut fx.w)).unwrap_err();
        assert!(text(&e).contains("the C++ has no write"), "{e}");
        assert!(matches!(missing(e), Missing::NotPorted));
    }
    // Off: storage returns Ok(None), and add_modifier / remove_modifier / set_base_value return false/no-op.
    {
        let mut x = Off::new(true);
        let pawn = x.make("WillowGame.WillowPlayerPawn");
        let sys = system();
        let modifier = x.fx.constant(9.0);
        let before = x.marks();
        let res = sys.value_resolver(&x.fx.w.space, x.resolver).unwrap();
        assert_eq!(res.storage(&sys, x.resolver, pawn, &mut EvalCx::new(&mut x.fx.w)).unwrap(), None);
        let added = sys
            .add_modifier(x.champion, Some(pawn), modifier, false, &mut EvalCx::new(&mut x.fx.w))
            .unwrap();
        assert!(!added.succeeded(), "add_modifier is no-op in Off: {added:?}");
        let removed = sys
            .remove_modifier(x.champion, Some(pawn), modifier, false, &mut EvalCx::new(&mut x.fx.w))
            .unwrap();
        assert!(!removed.succeeded(), "remove_modifier is no-op in Off: {removed:?}");
        assert_eq!(
            sys.set_base(x.champion, Some(pawn), 1.0, false, &mut EvalCx::new(&mut x.fx.w)),
            Ok(false),
            "set_base is no-op in Off"
        );
        assert_eq!(x.marks(), before, "zero writes, loads, or interns");
    }
}

// 7. Incomplete / missing / capped class-table hierarchies on both context and balance -> NotPorted.
#[test]
fn off_incomplete_or_capped_class_chains_are_not_ported() {
    let mut x = Off::new(true);
    // Import-only context ancestry.
    let stand_in = x.fx.w.space.classes.define("Toy.ImportOnly", None, vec![]).unwrap();
    let below = x.fx.w.space.classes.define("Toy.BelowImportOnly", Some(stand_in), vec![]).unwrap();
    let o = x.fx.w.space.alloc(below, "Toy", None, Origin::Runtime).unwrap();
    let what = x.refused(o);
    assert!(what.contains("Toy.ImportOnly, whose super class is not known"), "{what}");

    // Import-only balance ancestry.
    let bal_stand_in = x.fx.w.space.classes.define("Toy.ImportOnlyBal", None, vec![]).unwrap();
    let bal_obj = x.fx.w.space.alloc(bal_stand_in, "Bal", None, Origin::Runtime).unwrap();
    let pawn = x.with_balance("WillowGame.WillowAIPawn", Some(bal_obj));
    let what = x.refused(pawn);
    assert!(what.contains("Toy.ImportOnlyBal, whose super class is not known"), "{what}");

    // Missing class layout.
    let missing_cls = ClassId::new(1_000_000);
    assert!(x.fx.w.space.classes.get_layout(missing_cls).is_none());
    let e = super::targetable::targetable(&x.fx.w.space, missing_cls).unwrap_err();
    let AttrError::NotYet(n) = &e else { panic!("{e:?}") };
    assert_eq!(n.missing, Missing::NotPorted);
    assert!(n.what.contains("a class with no layout"), "{e}");

    // Chain past 256-class cap (context and balance).
    let mut class = x.fx.w.space.classes.by_path("Core.Object").unwrap();
    for i in 0..257 {
        class = x.fx.w.space.classes.define(&format!("Toy.Deep{i}"), Some(class), vec![]).unwrap();
    }
    let e = super::targetable::targetable(&x.fx.w.space, class).unwrap_err();
    let AttrError::NotYet(n) = &e else { panic!("{e:?}") };
    assert_eq!(n.missing, Missing::NotPorted);
    assert!(n.what.contains("longer than 256 classes"), "{e}");

    let deep_bal = x.fx.w.space.alloc(class, "DeepBal", None, Origin::Runtime).unwrap();
    let pawn = x.with_balance("WillowGame.WillowAIPawn", Some(deep_bal));
    let what = x.refused(pawn);
    assert!(what.contains("longer than 256 classes"), "{what}");

    // Undefined class stub -> NotYet(NotRead).
    let stub_cls = x.fx.w.space.classes.declare("Toy.UndefinedStub").unwrap();
    let e = super::targetable::targetable(&x.fx.w.space, stub_cls).unwrap_err();
    assert!(matches!(e, AttrError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("not defined")));
}

// 8. Pre-Sol hardening: direct, inherited, and nested skipped properties refuse with NotYet(NotRead).
#[test]
fn off_skipped_direct_inherited_and_nested_properties_refuse_not_read() {
    use ow_core::ObjectPath;
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::{Export, ints, reflect::Declarations, script::ScriptToy};

    let dir = std::env::temp_dir().join(format!("ow-attr-targetable-skip-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);

    let eng_pkg = {
        let mut d = Declarations::new(&["Object", "Struct", "Bool"]);
        let core = d.p.add_import("Core", "Package", 0, "Core");
        let obj = d.p.add_import("Core", "Class", core, "Object");
        let pawn = d.cls("Pawn", obj);
        let _base_bal = d.cls("BaseBalanceDefinition", obj);
        let bds = d.struct_("BalanceDefinitionState", None);
        d.prop("Object", bds, "BalanceDefinition", obj);
        d.prop("Struct", pawn, "BalanceDefinitionState", bds);
        d.build()
    };
    let willow_pkg = {
        let mut d = Declarations::new(&["Bool", "Byte"]);
        let core = d.p.add_import("Core", "Package", 0, "Core");
        let obj = d.p.add_import("Core", "Class", core, "Object");
        let eng = d.p.add_import("Core", "Package", 0, "Engine");
        let pawn = d.p.add_import("Core", "Class", eng, "Pawn");
        let base_bal = d.p.add_import("Core", "Class", eng, "BaseBalanceDefinition");
        let _ai_pawn = d.cls("WillowAIPawn", pawn);
        let ai_bal = d.cls("AIPawnBalanceDefinition", base_bal);
        d.prop("Bool", ai_bal, "Champion", 0);
        let res = d.cls("TargetableAttributeValueResolver", obj);
        d.prop("Byte", res, "ValueToResolve", 0);
        d.build()
    };
    let data_pkg = {
        let mut t = ScriptToy::with_imports(&["Class"]);
        let wp = t.p.add_import("Core", "Package", 0, "WillowGame");
        let ai_bal_imp = t.p.add_import("Core", "Class", wp, "AIPawnBalanceDefinition");
        let ai_pawn_imp = t.p.add_import("Core", "Class", wp, "WillowAIPawn");
        let res_imp = t.p.add_import("Core", "Class", wp, "TargetableAttributeValueResolver");

        // 1. Direct skip on Champion + child inheriting that skip.
        let mut b_arch_body = ints(&[0]);
        b_arch_body.extend(t.p.tag("Champion", "IntProperty", &[0x01]));
        b_arch_body.extend_from_slice(&t.none);
        let b_arch = t.p.add_export(ai_bal_imp, "Bal_SkippedChamp", b_arch_body);

        let mut b_child_body = ints(&[0]);
        b_child_body.extend_from_slice(&t.none);
        let mut b_child = Export::new(ai_bal_imp, "Bal_InheritsSkippedChamp", b_child_body);
        b_child.archetype = b_arch;
        t.p.add_export_with(b_child);

        // 2. Nested struct skip inside BalanceDefinitionState.
        let mut nested = t.p.tag("BalanceDefinition", "ObjectProperty", &[0x01]);
        nested.extend_from_slice(&t.none);
        let mut p_body = ints(&[0]);
        p_body.extend(t.p.struct_tag("BalanceDefinitionState", "BalanceDefinitionState", &nested));
        p_body.extend_from_slice(&t.none);
        t.p.add_export(ai_pawn_imp, "Pawn_NestedSkippedState", p_body);

        // 3. Direct skip on ValueToResolve.
        let mut r_body = ints(&[0]);
        r_body.extend(t.p.tag("ValueToResolve", "IntProperty", &[0x01]));
        r_body.extend_from_slice(&t.none);
        t.p.add_export(res_imp, "Res_SkippedValue", r_body);

        t.build()
    };

    let core_pkg = {
        let mut d = Declarations::new(&[]);
        d.cls("Object", 0);
        d.build()
    };
    let mut defs = DefStore::from_synthetic(
        &dir,
        &[
            ("Core.upk", core_pkg.as_slice()),
            ("Engine.upk", eng_pkg.as_slice()),
            ("WillowGame.upk", willow_pkg.as_slice()),
            ("GD_TargetableSkip.upk", data_pkg.as_slice()),
        ],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut space = ObjectSpace::new();

    let bal_direct = defs
        .find(&mut space, &ObjectPath::parse("GD_TargetableSkip.Bal_SkippedChamp").unwrap())
        .unwrap()
        .unwrap();
    let bal_inh = defs
        .find(
            &mut space,
            &ObjectPath::parse("GD_TargetableSkip.Bal_InheritsSkippedChamp").unwrap(),
        )
        .unwrap()
        .unwrap();
    let pawn_nested = defs
        .find(
            &mut space,
            &ObjectPath::parse("GD_TargetableSkip.Pawn_NestedSkippedState").unwrap(),
        )
        .unwrap()
        .unwrap();
    let res_skipped = defs
        .find(&mut space, &ObjectPath::parse("GD_TargetableSkip.Res_SkippedValue").unwrap())
        .unwrap()
        .unwrap();

    // Nested struct skip on BalanceDefinitionState -> NotRead!
    let err = super::targetable::is_champion_off(&space, Some(&defs), pawn_nested).unwrap_err();
    assert!(
        matches!(err, AttrError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("skipped")),
        "nested BalanceDefinitionState skip must refuse NotRead, got {err:?}"
    );

    // Direct and inherited Champion skip on AIPawnBalanceDefinition -> NotRead!
    let ai_pawn_c = space.classes.by_path("WillowGame.WillowAIPawn").unwrap();
    let p_bds = space.prop(ai_pawn_c, "BalanceDefinitionState").unwrap();
    let PropKind::Struct(bds_sid) = space.classes.decl(p_bds).unwrap().kind.clone() else {
        panic!("BalanceDefinitionState must be struct");
    };
    for (label, bal) in [("direct Champion skip", bal_direct), ("inherited Champion skip", bal_inh)] {
        let pawn = space.alloc(ai_pawn_c, "TestPawn", None, Origin::Runtime).unwrap();
        *space.slot_mut(pawn, PropAddr::scalar(p_bds)).unwrap() =
            Value::structure(bds_sid, vec![Value::Object(Some(bal))]);
        let err = super::targetable::is_champion_off(&space, Some(&defs), pawn).unwrap_err();
        assert!(
            matches!(err, AttrError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("skipped")),
            "{label}: expected NotRead, got {err:?}"
        );
    }

    // Direct ValueToResolve skip on TargetableAttributeValueResolver -> NotRead!
    let mut fx = Fx::new();
    fx.w.space = space;
    fx.w.defs = Some(defs);
    let mut cx = EvalCx::new(&mut fx.w);
    let err = super::targetable::read_off(&mut cx, res_skipped, None).unwrap_err();
    assert!(
        matches!(err, AttrError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("skipped")),
        "ValueToResolve skip must refuse NotRead, got {err:?}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}
