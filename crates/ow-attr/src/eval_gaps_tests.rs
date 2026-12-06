//! Synthetic tests for `NATIVE_ATTR_EVAL_GAPS.md` (decision 2026-12-05-66, **UNVERIFIED** in the running game).
//!
//! Covers all 13 closed `NotRead` sites in `crates/ow-attr/src/eval.rs`:
//! 1. `None` entries in `ValueResolverChain` skipped on reads, `preflight_read`, `preflight_read_resident`, and
//!    `preflight_set_base_value` / `walk_set_base_value` (read attributes skip `None`; `set` destinations still break
//!    at the first `None` to match `effects.rs::set_base_in`).
//! 2. `Engine.AttributeDefinitionMultiContext.ResolveContexts` + `Engine.AttributeMultiContextResolver` /
//!    `Engine.WeaponAttributeMultiContextResolver` (including absent resolver skipping `ContextResolverChain`, base
//!    no-op running `ContextResolverChain`, `Controller.Pawn` vs `MyWillowPawn`, `Pawn.Weapon` + conditional
//!    `OffHandWeapon`, non-controller/non-pawn, `BadData` on invalid resolver or wrong property declarations,
//!    `NotPorted` on unloaded/slotless/incomplete/capped chains, `SetBaseValue` + preflight + walk).
//! 3. Single-value read rejection (`BadData`) for `AttributeDefinitionMultiContext`.
//! 4. Residency reclassifications (`NotPorted` for `load_free_refusal`, `slotless_refusal` with store, `resident`,
//!    and `PREFLIGHT_UNLOADED`; `LayerAbsent` without store) + `ParityMode::Reference` invariance.

use std::sync::atomic::{AtomicUsize, Ordering};

use ow_core::{Missing, ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::Origin;
use ow_object::ids::{ClassId, ObjRef, PropAddr};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_package::testkit::script::ScriptToy;

use crate::api::{AttrError, ContextResolver, EvalCx, InitData};
use crate::eval::{PREFLIGHT_UNLOADED, load_free};
use crate::registry::AttributeSystem;
use crate::value_resolvers::testworld::{Fx, system};

/// A minimal context resolver returning `source` as-is (so multi-context tests can pass any intermediate).
struct IdentityContext;

impl ContextResolver for IdentityContext {
    fn resolve(
        &self,
        _sys: &AttributeSystem,
        _resolver: ObjRef,
        _attr: ObjRef,
        source: Option<ObjRef>,
        _cx: &mut EvalCx<'_>,
    ) -> Result<Option<ObjRef>, AttrError> {
        Ok(source)
    }
}

fn objs(v: &[Option<ObjRef>]) -> Value {
    Value::array(v.iter().copied().map(Value::Object).collect())
}

fn get_prop(fx: &Fx, obj: ObjRef, name: &str) -> Value {
    let class = fx.w.space.heap.get(obj).unwrap().class;
    let p = fx.w.space.prop(class, name).unwrap();
    fx.w.space.read(obj, PropAddr::scalar(p)).unwrap().clone()
}

fn is_bad_data(e: &AttrError, needle: &str) -> bool {
    matches!(e, AttrError::BadData { reason } if reason.contains(needle))
}

fn not_yet_missing(e: AttrError) -> (Missing, String) {
    match e {
        AttrError::NotYet(n) => (n.missing, n.what.into_owned()),
        other => panic!("expected NotYet, got {other:?}"),
    }
}

/// Extends `Fx` with the multi-context resolver hierarchy, `Engine.Controller`, `WillowGame.WillowMind`,
/// `Engine.Pawn`, and `Test.IdentityContextResolver`.
struct MultiClasses {
    identity: ClassId,
    mcr_base: ClassId,
    mcr_custom: ClassId,
    mcr_weapon: ClassId,
    mcr_weapon_sub: ClassId,
    controller: ClassId,
    willow_mind: ClassId,
    pawn: ClassId,
    pawn_no_offhand: ClassId,
    other_actor: ClassId,
}

fn install_multi_classes(fx: &mut Fx) -> MultiClasses {
    let object = fx.c.object;
    let obj_k = PropKind::Object { class: object };
    let plain_obj = |fx: &mut Fx, name: &str| PropertyDecl::new(fx.w.space.names.intern(name), obj_k.clone());

    let identity = fx.w.space.classes.define("Test.IdentityContextResolver", Some(object), vec![]).unwrap();
    let mcr_base = fx.w.space.classes.define("Engine.AttributeMultiContextResolver", Some(object), vec![]).unwrap();
    let mcr_custom = fx.w.space.classes.define("Test.CustomMultiContextResolver", Some(mcr_base), vec![]).unwrap();
    let mcr_weapon = fx
        .w
        .space
        .classes
        .define("Engine.WeaponAttributeMultiContextResolver", Some(mcr_base), vec![])
        .unwrap();
    let mcr_weapon_sub = fx
        .w
        .space
        .classes
        .define("Test.SubWeaponMultiContextResolver", Some(mcr_weapon), vec![])
        .unwrap();

    let pawn_decl = vec![plain_obj(fx, "Pawn")];
    let controller = fx.w.space.classes.define("Engine.Controller", Some(object), pawn_decl).unwrap();
    let mind_decl = vec![plain_obj(fx, "MyWillowPawn")];
    let willow_mind = fx.w.space.classes.define("WillowGame.WillowMind", Some(controller), mind_decl).unwrap();

    let pawn_decls = vec![plain_obj(fx, "Weapon"), plain_obj(fx, "OffHandWeapon")];
    let pawn = fx.w.space.classes.define("Engine.Pawn", Some(object), pawn_decls).unwrap();
    // A pawn subclass in a separate hierarchy? No, Engine.Pawn already has OffHandWeapon; for proving OffHandWeapon
    // is NOT read when Weapon is None, we can declare a pawn class whose OffHandWeapon has a wrong PropKind (Int)!
    let bad_offhand = vec![PropertyDecl::new(fx.w.space.names.intern("OffHandWeapon"), PropKind::Int)];
    let pawn_no_offhand = fx
        .w
        .space
        .classes
        .define("Test.BadOffHandPawn", Some(pawn), bad_offhand)
        .unwrap();
    let other_actor = fx.w.space.classes.define("Test.OtherActor", Some(object), vec![]).unwrap();

    MultiClasses {
        identity,
        mcr_base,
        mcr_custom,
        mcr_weapon,
        mcr_weapon_sub,
        controller,
        willow_mind,
        pawn,
        pawn_no_offhand,
        other_actor,
    }
}

fn multi_system() -> AttributeSystem {
    system()
        .with_context_resolver("Test.IdentityContextResolver", IdentityContext)
        .unwrap()
}

fn temp_dir(tag: &str) -> std::path::PathBuf {
    static SEQ: AtomicUsize = AtomicUsize::new(0);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("ow-attr-eval-gaps-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

// ===============================================================================================================
// 1. None entries in ValueResolverChain on reads (NATIVE_ATTR_EVAL_GAPS.md section 1 & 5.1)
// ===============================================================================================================

#[test]
fn none_entries_in_value_resolver_chain_are_skipped_across_all_read_paths() {
    let mut fx = Fx::new();
    let ctx = fx.no_context();
    let r1 = fx.constant(10.0);
    let five = fx.k(5.0);
    // SimpleMath Add = 0
    let r2 = fx.math(0, five, None);
    let sys = system();

    let cases: [(&str, Vec<Option<ObjRef>>, f32); 4] = [
        ("OnlyNone", vec![None], 0.0),
        ("NoneThenR1", vec![None, Some(r1)], 10.0),
        ("R1NoneR2", vec![Some(r1), None, Some(r2)], 15.0),
        ("R1ThenNone", vec![Some(r1), None], 10.0),
    ];

    for (name, chain, expected) in cases {
        let attr = fx.obj(
            fx.c.attribute,
            name,
            vec![
                ("ContextResolverChain", objs(&[Some(ctx)])),
                ("ValueResolverChain", objs(&chain)),
            ],
        );
        let mut cx = EvalCx::new(&mut fx.w);
        assert_eq!(sys.preflight_read(attr, &mut cx), Ok(()), "{name} preflight_read");
        assert_eq!(sys.preflight_read_resident(attr, &mut cx), Ok(()), "{name} preflight_read_resident");
        let v = sys.value_of(attr, None, None, &mut cx).unwrap().unwrap();
        assert_eq!(v.value, expected, "{name} value_of");
        let bv = sys.base_value_of(attr, None, None, &mut cx).unwrap().unwrap();
        assert_eq!(bv.value, expected, "{name} base_value_of");
        assert_eq!(sys.value_from_context(attr, Some(v.context), &mut cx).unwrap(), expected, "{name} value_from_context");
        assert_eq!(
            sys.base_value_from_context(attr, Some(v.context), &mut cx).unwrap(),
            expected,
            "{name} base_value_from_context"
        );
    }

    // An unregistered resolver AFTER None is still caught by preflights and reads (None does not break).
    let unread = fx.obj(fx.c.unread, "UnreadPastNone", vec![]);
    let bad = fx.obj(
        fx.c.attribute,
        "NoneThenUnread",
        vec![
            ("ContextResolverChain", objs(&[Some(ctx)])),
            ("ValueResolverChain", objs(&[None, Some(unread)])),
        ],
    );
    let mut cx = EvalCx::new(&mut fx.w);
    assert_eq!(not_yet_missing(sys.preflight_read(bad, &mut cx).unwrap_err()).0, Missing::NotRead);
    assert_eq!(not_yet_missing(sys.preflight_read_resident(bad, &mut cx).unwrap_err()).0, Missing::NotRead);
    assert_eq!(not_yet_missing(sys.value_of(bad, None, None, &mut cx).unwrap_err()).0, Missing::NotRead);
}

#[test]
fn set_base_value_preflight_and_walk_skip_none_on_read_and_break_on_set_dest() {
    let mut fx = Fx::new();
    let ctx = fx.no_context();
    let r1 = fx.constant(10.0);
    let five = fx.k(5.0);
    let r2 = fx.math(0, five, None);
    let unread = fx.obj(fx.c.unread, "UnreadAfterNone", vec![]);
    let sys = system();

    // Destination with [R1, None, Unread]: set == true stops at first None, so Unread is NOT visited or checked.
    let dest = fx.obj(
        fx.c.attribute,
        "DestBreaksAtNone",
        vec![
            ("ContextResolverChain", objs(&[Some(ctx)])),
            ("ValueResolverChain", objs(&[Some(r1), None, Some(unread)])),
        ],
    );
    // Read attribute (BaseValueAttribute) with [R1, None, R2]: set == false skips None and visits R2!
    let read_attr = fx.obj(
        fx.c.attribute,
        "ReadSkipsNone",
        vec![
            ("ContextResolverChain", objs(&[Some(ctx)])),
            ("ValueResolverChain", objs(&[Some(r1), None, Some(r2)])),
        ],
    );
    let data = InitData {
        base_value_constant: 0.0,
        base_value_attribute: Some(read_attr),
        initialization_definition: None,
        base_value_scale_constant: 1.0,
    };

    let mut visited = Vec::new();
    sys.walk_set_base_value(Some(dest), &data, &mut EvalCx::new(&mut fx.w), &mut |_, o| {
        visited.push(o);
        Ok(true)
    })
    .unwrap();
    // dest -> ctx -> r1 (stops before unread), then read_attr -> ctx -> r1 -> r2 (skips None!).
    assert_eq!(visited, vec![dest, ctx, r1, read_attr, ctx, r1, r2]);
    let (res, count) = sys.preflight_set_base_value_counted(dest, &data, &mut EvalCx::new(&mut fx.w));
    assert_eq!(res, Ok(()));
    assert_eq!(count, visited.len(), "preflight and walk visit the exact same objects");

    // Read attribute with [R1, None, Unread]: preflight MUST see Unread past None and refuse it.
    let read_bad = fx.obj(
        fx.c.attribute,
        "ReadUnreadPastNone",
        vec![
            ("ContextResolverChain", objs(&[Some(ctx)])),
            ("ValueResolverChain", objs(&[Some(r1), None, Some(unread)])),
        ],
    );
    let bad_data = InitData {
        base_value_constant: 0.0,
        base_value_attribute: Some(read_bad),
        initialization_definition: None,
        base_value_scale_constant: 1.0,
    };
    let e = sys
        .preflight_set_base_value(dest, &bad_data, &mut EvalCx::new(&mut fx.w))
        .unwrap_err();
    assert_eq!(not_yet_missing(e).0, Missing::NotRead);
}

// ===============================================================================================================
// 2. AttributeDefinitionMultiContext.ResolveContexts + AttributeMultiContextResolver (sections 2 & 5.2)
// ===============================================================================================================

#[test]
fn multi_context_absent_resolver_returns_empty_without_running_context_chain() {
    let mut fx = Fx::new();
    let _mc = install_multi_classes(&mut fx);
    let sys = multi_system();
    let unread_ctx = fx.obj(fx.c.unread, "UnreadCtx", vec![]);
    let r1 = fx.constant(1.0);
    let attr = fx.obj(
        fx.c.multi,
        "MultiNoResolver",
        vec![
            ("MultiContextResolver", Value::Object(None)),
            ("ContextResolverChain", objs(&[Some(unread_ctx)])),
            ("ValueResolverChain", objs(&[Some(r1)])),
        ],
    );
    // Absent MultiContextResolver skips ContextResolverChain completely (even though it contains an unregistered class).
    assert_eq!(
        sys.resolve_contexts(attr, None, &mut EvalCx::new(&mut fx.w)).unwrap(),
        Vec::<ObjRef>::new()
    );
    // SetBaseValue preflight and walk also skip ContextResolverChain when MultiContextResolver is absent.
    let data = InitData::constant(2.0);
    let mut visited = Vec::new();
    sys.walk_set_base_value(Some(attr), &data, &mut EvalCx::new(&mut fx.w), &mut |_, o| {
        visited.push(o);
        Ok(true)
    })
    .unwrap();
    assert_eq!(visited, vec![attr, r1], "ContextResolverChain skipped when MultiContextResolver is None");
    let (res, count) = sys.preflight_set_base_value_counted(attr, &data, &mut EvalCx::new(&mut fx.w));
    assert_eq!(res, Ok(()));
    assert_eq!(count, visited.len());
}

#[test]
fn multi_context_base_noop_runs_context_chain_then_returns_empty() {
    let mut fx = Fx::new();
    let mc = install_multi_classes(&mut fx);
    let sys = multi_system();
    let id_ctx = fx.obj(mc.identity, "IdCtx", vec![]);
    let unread_ctx = fx.obj(fx.c.unread, "UnreadCtx", vec![]);
    let base_mcr = fx.obj(mc.mcr_base, "BaseMCR", vec![]);
    let custom_mcr = fx.obj(mc.mcr_custom, "CustomMCR", vec![]);
    let pawn = fx.obj(mc.pawn, "Pawn", vec![]);

    // Base AttributeMultiContextResolver runs ContextResolverChain (proving it refuses unread_ctx).
    let attr_refuses = fx.obj(
        fx.c.multi,
        "MultiBaseRefuses",
        vec![
            ("MultiContextResolver", Value::Object(Some(base_mcr))),
            ("ContextResolverChain", objs(&[Some(unread_ctx)])),
            ("ValueResolverChain", objs(&[])),
        ],
    );
    let e = sys.resolve_contexts(attr_refuses, Some(pawn), &mut EvalCx::new(&mut fx.w)).unwrap_err();
    assert_eq!(not_yet_missing(e).0, Missing::NotRead);

    // Base and non-weapon custom subclass return empty even with a valid intermediate pawn.
    for (label, mcr) in [("Base", base_mcr), ("Custom", custom_mcr)] {
        let attr = fx.obj(
            fx.c.multi,
            label,
            vec![
                ("MultiContextResolver", Value::Object(Some(mcr))),
                ("ContextResolverChain", objs(&[Some(id_ctx)])),
                ("ValueResolverChain", objs(&[])),
            ],
        );
        assert_eq!(
            sys.resolve_contexts(attr, Some(pawn), &mut EvalCx::new(&mut fx.w)).unwrap(),
            Vec::<ObjRef>::new(),
            "{label}"
        );
    }
}

#[test]
fn weapon_multi_context_resolver_covers_controller_pawn_dual_wield_and_fallbacks() {
    let mut fx = Fx::new();
    let mc = install_multi_classes(&mut fx);
    let sys = multi_system();
    let id_ctx = fx.obj(mc.identity, "IdCtx", vec![]);
    let w_mcr = fx.obj(mc.mcr_weapon, "WeaponMCR", vec![]);
    let w_sub_mcr = fx.obj(mc.mcr_weapon_sub, "SubWeaponMCR", vec![]);

    let gun_main = fx.weapon(None, None);
    let gun_off = fx.weapon(None, None);
    let gun_other = fx.weapon(None, None);

    // Dual-wielding pawn with both Weapon and OffHandWeapon.
    let pawn_dual = fx.obj(
        mc.pawn,
        "PawnDual",
        vec![
            ("Weapon", Value::Object(Some(gun_main))),
            ("OffHandWeapon", Value::Object(Some(gun_off))),
        ],
    );
    // Single-wielding pawn with Weapon only.
    let pawn_single = fx.obj(
        mc.pawn,
        "PawnSingle",
        vec![("Weapon", Value::Object(Some(gun_main))), ("OffHandWeapon", Value::Object(None))],
    );
    // Pawn with Weapon absent and OffHandWeapon set -> empty (and BadOffHandPawn proves OffHandWeapon is not read!).
    let pawn_only_offhand = fx.obj(
        mc.pawn,
        "PawnOnlyOffHand",
        vec![("Weapon", Value::Object(None)), ("OffHandWeapon", Value::Object(Some(gun_off)))],
    );
    let pawn_bad_offhand_when_no_weapon = fx.obj(
        mc.pawn_no_offhand,
        "PawnNoWeaponBadOffHand",
        vec![("Weapon", Value::Object(None))],
    );
    let pawn_other = fx.obj(
        mc.pawn,
        "PawnOther",
        vec![("Weapon", Value::Object(Some(gun_other))), ("OffHandWeapon", Value::Object(None))],
    );

    // Controller -> dual-wielding pawn.
    let ctrl_dual = fx.obj(mc.controller, "CtrlDual", vec![("Pawn", Value::Object(Some(pawn_dual)))]);
    // Controller with no Pawn -> empty.
    let ctrl_empty = fx.obj(mc.controller, "CtrlEmpty", vec![("Pawn", Value::Object(None))]);
    // WillowMind subclass with Controller.Pawn != MyWillowPawn -> reads Controller.Pawn only!
    let mind_both = fx.obj(
        mc.willow_mind,
        "MindBoth",
        vec![
            ("Pawn", Value::Object(Some(pawn_dual))),
            ("MyWillowPawn", Value::Object(Some(pawn_other))),
        ],
    );
    // WillowMind with Controller.Pawn = None and MyWillowPawn = Some(pawn_other) -> empty!
    let mind_only_my_willow = fx.obj(
        mc.willow_mind,
        "MindOnlyMyWillow",
        vec![
            ("Pawn", Value::Object(None)),
            ("MyWillowPawn", Value::Object(Some(pawn_other))),
        ],
    );
    // Non-Controller / non-Pawn actor -> empty.
    let other_actor = fx.obj(mc.other_actor, "OtherActor", vec![]);

    for (label, mcr) in [("WeaponMCR", w_mcr), ("SubWeaponMCR", w_sub_mcr)] {
        let attr = fx.obj(
            fx.c.multi,
            label,
            vec![
                ("MultiContextResolver", Value::Object(Some(mcr))),
                ("ContextResolverChain", objs(&[Some(id_ctx)])),
                ("ValueResolverChain", objs(&[])),
            ],
        );
        let mut cx = EvalCx::new(&mut fx.w);
        assert_eq!(sys.resolve_contexts(attr, Some(ctrl_dual), &mut cx).unwrap(), vec![gun_main, gun_off]);
        assert_eq!(sys.resolve_contexts(attr, Some(pawn_dual), &mut cx).unwrap(), vec![gun_main, gun_off]);
        assert_eq!(sys.resolve_contexts(attr, Some(pawn_single), &mut cx).unwrap(), vec![gun_main]);
        assert_eq!(sys.resolve_contexts(attr, Some(pawn_only_offhand), &mut cx).unwrap(), Vec::<ObjRef>::new());
        assert_eq!(
            sys.resolve_contexts(attr, Some(pawn_bad_offhand_when_no_weapon), &mut cx).unwrap(),
            Vec::<ObjRef>::new(),
            "OffHandWeapon must not be read when Weapon is absent"
        );
        assert_eq!(sys.resolve_contexts(attr, Some(ctrl_empty), &mut cx).unwrap(), Vec::<ObjRef>::new());
        assert_eq!(sys.resolve_contexts(attr, Some(mind_both), &mut cx).unwrap(), vec![gun_main, gun_off]);
        assert_eq!(sys.resolve_contexts(attr, Some(mind_only_my_willow), &mut cx).unwrap(), Vec::<ObjRef>::new());
        assert_eq!(sys.resolve_contexts(attr, Some(other_actor), &mut cx).unwrap(), Vec::<ObjRef>::new());
        assert_eq!(sys.resolve_contexts(attr, None, &mut cx).unwrap(), Vec::<ObjRef>::new());
    }

    // Strict residency-only-on-dereference: an unloaded/slotless OtherActor is never checked for residency,
    // and an unloaded/slotless Weapon returned by a resident Pawn is never dereferenced or loaded.
    fx.w.defs = Some(DefStore::new_empty());
    let slotless_other = fx
        .w
        .space
        .alloc_stand_in(mc.other_actor, "SlotlessOther", Origin::Resource { package: 0, index: 99 })
        .unwrap();
    let slotless_gun = fx
        .w
        .space
        .alloc_stand_in(fx.c.weapon, "SlotlessWeapon", Origin::Resource { package: 0, index: 100 })
        .unwrap();
    let pawn_holding_slotless_gun = fx.obj(
        mc.pawn,
        "PawnHoldingSlotlessGun",
        vec![("Weapon", Value::Object(Some(slotless_gun))), ("OffHandWeapon", Value::Object(None))],
    );
    let attr = fx.obj(
        fx.c.multi,
        "MultiResidencyOnDeref",
        vec![
            ("MultiContextResolver", Value::Object(Some(w_mcr))),
            ("ContextResolverChain", objs(&[Some(id_ctx)])),
            ("ValueResolverChain", objs(&[])),
        ],
    );
    let loads = fx.w.defs.as_ref().unwrap().load_transitions();
    let mut cx = EvalCx::new(&mut fx.w);
    assert_eq!(sys.resolve_contexts(attr, Some(slotless_other), &mut cx).unwrap(), Vec::<ObjRef>::new());
    assert_eq!(sys.resolve_contexts(attr, Some(pawn_holding_slotless_gun), &mut cx).unwrap(), vec![slotless_gun]);
    assert_eq!(fx.w.defs.as_ref().unwrap().load_transitions(), loads);
}

#[test]
fn multi_context_bad_data_and_incomplete_or_capped_class_chains() {
    let mut fx = Fx::new();
    let mc = install_multi_classes(&mut fx);
    let sys = multi_system();
    let id_ctx = fx.obj(mc.identity, "IdCtx", vec![]);
    let w_mcr = fx.obj(mc.mcr_weapon, "WeaponMCR", vec![]);

    // 1. MultiContextResolver pointing to a non-AttributeMultiContextResolver class -> BadData.
    let not_mcr = fx.obj(mc.other_actor, "NotAMCR", vec![]);
    let attr_bad_mcr = fx.obj(
        fx.c.multi,
        "MultiBadMCR",
        vec![
            ("MultiContextResolver", Value::Object(Some(not_mcr))),
            ("ContextResolverChain", objs(&[Some(id_ctx)])),
            ("ValueResolverChain", objs(&[])),
        ],
    );
    assert!(is_bad_data(
        &sys.resolve_contexts(attr_bad_mcr, None, &mut EvalCx::new(&mut fx.w)).unwrap_err(),
        "AttributeMultiContextResolver"
    ));
    assert!(is_bad_data(
        &sys.preflight_set_base_value(attr_bad_mcr, &InitData::constant(1.0), &mut EvalCx::new(&mut fx.w))
            .unwrap_err(),
        "AttributeMultiContextResolver"
    ));

    // 2. MultiContextResolver with fixed-array (array_dim == 2) or non-object PropKind -> BadData.
    let multi_arr_cls = fx
        .w
        .space
        .classes
        .define(
            "Test.MultiArrayProp",
            Some(fx.c.multi),
            vec![
                PropertyDecl::new(
                    fx.w.space.names.intern("MultiContextResolver"),
                    PropKind::Object { class: fx.c.object },
                )
                .with_array_dim(2),
            ],
        )
        .unwrap();
    let attr_arr = fx.obj(multi_arr_cls, "MultiArr", vec![]);
    assert!(is_bad_data(
        &sys.resolve_contexts(attr_arr, None, &mut EvalCx::new(&mut fx.w)).unwrap_err(),
        "scalar object property"
    ));

    // 3. Pawn with Weapon set and bad OffHandWeapon (PropKind::Int) -> BadData when Weapon is set.
    let gun = fx.weapon(None, None);
    let pawn_bad_off = fx.obj(mc.pawn_no_offhand, "PawnBadOff", vec![("Weapon", Value::Object(Some(gun)))]);
    let attr_weapon = fx.obj(
        fx.c.multi,
        "MultiWeapon",
        vec![
            ("MultiContextResolver", Value::Object(Some(w_mcr))),
            ("ContextResolverChain", objs(&[Some(id_ctx)])),
            ("ValueResolverChain", objs(&[])),
        ],
    );
    assert!(is_bad_data(
        &sys.resolve_contexts(attr_weapon, Some(pawn_bad_off), &mut EvalCx::new(&mut fx.w)).unwrap_err(),
        "scalar object property"
    ));

    // 4. Incomplete class chain (stops short of Core.Object with super_class == None) -> NotPorted.
    let orphan_cls = fx.w.space.classes.define("Test.OrphanImportOnly", None, vec![]).unwrap();
    let orphan = fx.obj(orphan_cls, "Orphan", vec![]);
    let attr_orphan_mcr = fx.obj(
        fx.c.multi,
        "MultiOrphanMCR",
        vec![
            ("ContextResolverChain", objs(&[Some(id_ctx)])),
            ("ValueResolverChain", objs(&[])),
        ],
    );
    // Write the non-Core.Object orphan directly into the slot (as an unresolved import-only stand-in can land there).
    let p_mcr = fx.w.space.prop(fx.c.multi, "MultiContextResolver").unwrap();
    *fx.w.space.slot_mut(attr_orphan_mcr, PropAddr::scalar(p_mcr)).unwrap() = Value::Object(Some(orphan));
    assert_eq!(
        not_yet_missing(sys.resolve_contexts(attr_orphan_mcr, None, &mut EvalCx::new(&mut fx.w)).unwrap_err()).0,
        Missing::NotPorted
    );
    assert_eq!(
        not_yet_missing(
            sys.preflight_set_base_value(attr_orphan_mcr, &InitData::constant(1.0), &mut EvalCx::new(&mut fx.w))
                .unwrap_err()
        )
        .0,
        Missing::NotPorted
    );
    assert_eq!(
        not_yet_missing(sys.resolve_contexts(attr_weapon, Some(orphan), &mut EvalCx::new(&mut fx.w)).unwrap_err()).0,
        Missing::NotPorted
    );

    // 5. Class chain exceeding 256 steps -> NotPorted (for both MultiContextResolver and intermediate).
    let mut deep = fx.c.object;
    for i in 0..260 {
        let name = format!("Test.Deep_{i}");
        deep = fx.w.space.classes.define(&name, Some(deep), vec![]).unwrap();
    }
    let deep_obj = fx.obj(deep, "DeepObj", vec![]);
    let attr_deep_mcr = fx.obj(
        fx.c.multi,
        "MultiDeepMCR",
        vec![
            ("MultiContextResolver", Value::Object(Some(deep_obj))),
            ("ContextResolverChain", objs(&[Some(id_ctx)])),
            ("ValueResolverChain", objs(&[])),
        ],
    );
    assert_eq!(
        not_yet_missing(sys.resolve_contexts(attr_deep_mcr, None, &mut EvalCx::new(&mut fx.w)).unwrap_err()).0,
        Missing::NotPorted
    );
    assert_eq!(
        not_yet_missing(sys.resolve_contexts(attr_weapon, Some(deep_obj), &mut EvalCx::new(&mut fx.w)).unwrap_err()).0,
        Missing::NotPorted
    );
}

#[test]
fn multi_context_set_base_updates_both_weapons_and_single_value_reads_are_bad_data() {
    let mut fx = Fx::new();
    let mc = install_multi_classes(&mut fx);
    let sys = multi_system();
    let id_ctx = fx.obj(mc.identity, "IdCtx", vec![]);
    let w_mcr = fx.obj(mc.mcr_weapon, "WeaponMCR", vec![]);
    let prop_res = fx.property_resolver("InstantHitDamage");

    let gun_main = fx.weapon(None, None);
    let gun_off = fx.weapon(None, None);
    let pawn = fx.obj(
        mc.pawn,
        "Gunzerker",
        vec![
            ("Weapon", Value::Object(Some(gun_main))),
            ("OffHandWeapon", Value::Object(Some(gun_off))),
        ],
    );
    let ctrl = fx.obj(mc.controller, "Ctrl", vec![("Pawn", Value::Object(Some(pawn)))]);

    let multi_dest = fx.obj(
        fx.c.multi,
        "MultiWeaponDamage",
        vec![
            ("MultiContextResolver", Value::Object(Some(w_mcr))),
            ("ContextResolverChain", objs(&[Some(id_ctx)])),
            ("ValueResolverChain", objs(&[Some(prop_res)])),
        ],
    );

    // Preflight and walk for SetBaseValue with multi-context destination visit dest, w_mcr, id_ctx, prop_res.
    let data = InitData::constant(42.0);
    let mut visited = Vec::new();
    sys.walk_set_base_value(Some(multi_dest), &data, &mut EvalCx::new(&mut fx.w), &mut |_, o| {
        visited.push(o);
        Ok(true)
    })
    .unwrap();
    assert_eq!(visited, vec![multi_dest, w_mcr, id_ctx, prop_res]);
    let (res, count) = sys.preflight_set_base_value_counted(multi_dest, &data, &mut EvalCx::new(&mut fx.w));
    assert_eq!(res, Ok(()));
    assert_eq!(count, visited.len());

    // set_base applies 42.0 to BOTH Weapon and OffHandWeapon!
    assert!(sys.set_base(multi_dest, Some(ctrl), 42.0, false, &mut EvalCx::new(&mut fx.w)).unwrap());
    assert_eq!(get_prop(&fx, gun_main, "InstantHitDamage"), Value::Float(42.0));
    assert_eq!(get_prop(&fx, gun_off, "InstantHitDamage"), Value::Float(42.0));

    // Using multi_dest as a read BaseValueAttribute inside SetBaseValue preflight is BadData (not NotRead).
    let plain_dest = fx.attr("PlainDest", vec![id_ctx], vec![prop_res]);
    let read_multi_data = InitData {
        base_value_constant: 0.0,
        base_value_attribute: Some(multi_dest),
        initialization_definition: None,
        base_value_scale_constant: 1.0,
    };
    assert!(is_bad_data(
        &sys.preflight_set_base_value(plain_dest, &read_multi_data, &mut EvalCx::new(&mut fx.w))
            .unwrap_err(),
        "AttributeDefinitionMultiContext"
    ));
    // walk_set_base_value visits multi_dest (for preload) and returns Ok without visiting its chains.
    let mut read_walk = Vec::new();
    sys.walk_set_base_value(None, &read_multi_data, &mut EvalCx::new(&mut fx.w), &mut |_, o| {
        read_walk.push(o);
        Ok(true)
    })
    .unwrap();
    assert_eq!(read_walk, vec![multi_dest]);
}

// ===============================================================================================================
// 3. Unloaded handles, residency reclassifications (NotPorted), and ParityMode::Reference invariance (sections 3-4)
// ===============================================================================================================

fn build_cold_handles_packages() -> (Vec<u8>, Vec<u8>) {
    let mut core_toy = ScriptToy::with_imports(&["Class"]);
    core_toy.class("Object", 0);
    let core_bytes = core_toy.build();

    let mut t = ScriptToy::with_imports(&["Class", "ObjectProperty", "ArrayProperty"]);
    let core_pkg = t.p.add_import("Core", "Package", 0, "Core");
    let object = t.p.add_import("Core", "Class", core_pkg, "Object");
    let mcr_base = t.class("AttributeMultiContextResolver", object);
    let mcr_weapon = t.class("WeaponAttributeMultiContextResolver", mcr_base);
    let controller = t.class("Controller", object);
    let pawn = t.class("Pawn", object);
    t.prop("Object", controller, "Pawn", 0, pawn);
    t.prop("Object", pawn, "Weapon", 0, object);
    t.prop("Object", pawn, "OffHandWeapon", 0, object);
    let holder_class = t.class("ColdHolder", object);
    t.prop("Object", holder_class, "MCR", 0, mcr_weapon);
    t.prop("Object", holder_class, "Ctrl", 0, controller);
    t.prop("Object", holder_class, "PawnObj", 0, pawn);

    let mut empty = 0i32.to_le_bytes().to_vec();
    empty.extend_from_slice(&t.none);
    let cold_mcr = t.p.add_export(mcr_weapon, "ColdWeaponMCR", empty.clone());
    let cold_ctrl = t.p.add_export(controller, "ColdController", empty.clone());
    let cold_pawn = t.p.add_export(pawn, "ColdPawn", empty);

    let mut holder = 0i32.to_le_bytes().to_vec();
    holder.extend(t.p.object_tag("MCR", cold_mcr));
    holder.extend(t.p.object_tag("Ctrl", cold_ctrl));
    holder.extend(t.p.object_tag("PawnObj", cold_pawn));
    holder.extend_from_slice(&t.none);
    t.p.add_export(holder_class, "ColdHolderObj", holder);
    (core_bytes, t.build())
}

#[test]
fn unloaded_multi_context_resolver_and_contexts_refuse_as_not_ported_and_reference_loads_nothing() {
    use crate::api::{AttrWorld, GlobalSlots, NumForms, WorldParts};
    use ow_core::rand::{CrtStream, Rand15};
    use ow_object::heap::ObjectSpace;
    use ow_object::ids::PropId;

    struct StoreWorld {
        space: ObjectSpace,
        defs: DefStore,
        slots: GlobalSlots,
    }
    impl AttrWorld for StoreWorld {
        fn parts(&mut self) -> WorldParts<'_> {
            WorldParts::new(&mut self.space, Some(&mut self.defs))
        }
        fn globals(&mut self) -> Result<ObjRef, AttrError> {
            Err(ow_core::NotYet::layer_absent("globals", "test", "test").into())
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
            Err(ow_core::NotYet::layer_absent("rng", "test", "test").into())
        }
    }

    let (core_bytes, engine_bytes) = build_cold_handles_packages();
    let dir = temp_dir("cold-multi");

    for mode in [ParityMode::Off, ParityMode::Reference] {
        let mut space = ObjectSpace::new();
        let mut defs = DefStore::from_synthetic(
            &dir,
            &[("Core.upk", core_bytes.as_slice()), ("Engine.upk", engine_bytes.as_slice())],
            IdentityPolicy::FirstInScanOrder,
            mode,
        )
        .unwrap();

        let path = ObjectPath::parse("Engine.ColdHolderObj").unwrap();
        let holder = defs.find(&mut space, &path).unwrap().unwrap();
        let read_obj = |space: &ObjectSpace, field: &str| {
            let class = space.heap.get(holder).unwrap().class;
            let p = space.prop(class, field).unwrap();
            match space.read(holder, PropAddr::scalar(p)).unwrap() {
                Value::Object(Some(o)) => *o,
                other => panic!("{field}: {other:?}"),
            }
        };
        let cold_mcr = read_obj(&space, "MCR");
        let cold_ctrl = read_obj(&space, "Ctrl");
        let cold_pawn = read_obj(&space, "PawnObj");

        assert!(defs.is_unloaded(&space, cold_mcr));
        assert!(defs.is_unloaded(&space, cold_ctrl));
        assert!(defs.is_unloaded(&space, cold_pawn));

        let object = space.classes.by_path("Core.Object").unwrap();
        let obj_k = PropKind::Object { class: object };
        let objs_k = PropKind::Array(Box::new(obj_k.clone()));
        let base_decls = vec![
            PropertyDecl::new(space.names.intern("ContextResolverChain"), objs_k.clone()),
            PropertyDecl::new(space.names.intern("ValueResolverChain"), objs_k),
        ];
        let attr_base = space.classes.define("Engine.AttributeDefinitionBase", Some(object), base_decls).unwrap();
        let attr_cls = space.classes.define("Engine.AttributeDefinition", Some(attr_base), vec![]).unwrap();
        let multi_decls = vec![PropertyDecl::new(space.names.intern("MultiContextResolver"), obj_k)];
        let multi_cls = space
            .classes
            .define("Engine.AttributeDefinitionMultiContext", Some(attr_base), multi_decls)
            .unwrap();
        let identity = space.classes.define("Test.IdentityContextResolver", Some(object), vec![]).unwrap();

        let id_ctx = space.alloc(identity, "IdCtx", None, Origin::Runtime).unwrap();
        let attr = space.alloc(multi_cls, "MultiWithColdMCR", None, Origin::Runtime).unwrap();
        let set_on = |space: &mut ObjectSpace, obj: ObjRef, name: &str, v: Value| {
            let c = space.heap.get(obj).unwrap().class;
            let p = space.prop(c, name).unwrap();
            space.write(obj, PropAddr::scalar(p), v).unwrap();
        };
        set_on(&mut space, attr, "MultiContextResolver", Value::Object(Some(cold_mcr)));
        set_on(&mut space, attr, "ContextResolverChain", objs(&[Some(id_ctx)]));
        set_on(&mut space, attr, "ValueResolverChain", objs(&[]));

        let plain_cold_res = space.alloc(attr_cls, "PlainWithColdEntry", None, Origin::Runtime).unwrap();
        set_on(&mut space, plain_cold_res, "ContextResolverChain", objs(&[Some(cold_ctrl)]));
        set_on(&mut space, plain_cold_res, "ValueResolverChain", objs(&[]));

        let mut world = StoreWorld { space, defs, slots: GlobalSlots::default() };
        let sys = multi_system();

        // 1. preflight_set_base_value refuses cold_mcr with NotPorted (PREFLIGHT_UNLOADED) and zero loads.
        let before_loads = world.defs.load_transitions();
        let (m, what) = not_yet_missing(
            sys.preflight_set_base_value(attr, &InitData::constant(1.0), &mut EvalCx::new(&mut world))
                .unwrap_err(),
        );
        assert_eq!(m, Missing::NotPorted, "{mode:?}: {what}");
        assert!(what.starts_with(PREFLIGHT_UNLOADED), "{what}");
        assert_eq!(world.defs.load_transitions(), before_loads);

        // 2. load_free refuses cold_mcr in Off (NotPorted, zero loads); Reference does not load in load_entry.
        if mode == ParityMode::Off {
            let (m, what) = not_yet_missing(load_free("TestUnit", || {
                sys.resolve_contexts(attr, None, &mut EvalCx::new(&mut world))
            })
            .unwrap_err());
            assert_eq!(m, Missing::NotPorted);
            assert!(what.contains("is an unloaded handle (a load is a write)"), "{what}");
            assert_eq!(world.defs.load_transitions(), before_loads);

            // Outside load_free in Off: loading cold_mcr then hitting cold_ctrl is prefixed with PARTIAL_WRITES!
            let (m, what) = not_yet_missing(
                sys.resolve_contexts(attr, Some(cold_ctrl), &mut EvalCx::new(&mut world)).unwrap_err(),
            );
            assert_eq!(m, Missing::NotPorted);
            assert!(
                what.starts_with(crate::eval::PARTIAL_WRITES),
                "expected partial-writes prefix after cold_mcr load, got: {what}"
            );
            assert!(!world.defs.is_unloaded(&world.space, cold_mcr));
            assert!(world.defs.load_transitions() > before_loads);
            // With cold_mcr now resident, None intermediate returns empty with zero further loads.
            let after_mcr_load = world.defs.load_transitions();
            assert_eq!(
                sys.resolve_contexts(attr, None, &mut EvalCx::new(&mut world)).unwrap(),
                Vec::<ObjRef>::new()
            );
            assert_eq!(world.defs.load_transitions(), after_mcr_load);
        } else {
            // ParityMode::Reference: load_entry loads NOTHING, cold_mcr stays unloaded!
            assert_eq!(
                sys.resolve_contexts(attr, None, &mut EvalCx::new(&mut world)).unwrap(),
                Vec::<ObjRef>::new()
            );
            assert!(world.defs.is_unloaded(&world.space, cold_mcr));
            assert_eq!(world.defs.load_transitions(), before_loads);
        }

        // 3. Unloaded Controller and unloaded Pawn intermediate refuse as NotPorted without loading.
        let loads_now = world.defs.load_transitions();
        for (label, cold_ctx) in [("Controller", cold_ctrl), ("Pawn", cold_pawn)] {
            let (m, what) = not_yet_missing(
                sys.resolve_contexts(attr, Some(cold_ctx), &mut EvalCx::new(&mut world)).unwrap_err(),
            );
            assert_eq!(m, Missing::NotPorted, "{mode:?} {label}: {what}");
            assert!(what.contains("is not loaded (a load is a write)"), "{what}");
            assert!(world.defs.is_unloaded(&world.space, cold_ctx));
        }
        assert_eq!(world.defs.load_transitions(), loads_now, "zero loads on cold contexts");

        // 4. preflight_read_resident on an unloaded plain attribute refuses as NotPorted with zero loads.
        let (m, what) = not_yet_missing(
            sys.preflight_read_resident(plain_cold_res, &mut EvalCx::new(&mut world)).unwrap_err(),
        );
        assert_eq!(m, Missing::NotPorted, "{mode:?}: {what}");
        assert!(what.contains("is not loaded (a load is a write)"), "{what}");
        assert_eq!(world.defs.load_transitions(), loads_now);
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn reference_mode_keeps_designer_attribute_base_value_stand_in() {
    let mut fx = Fx::new();
    let designer_cls = fx
        .w
        .space
        .classes
        .define(
            "WillowGame.DesignerAttributeDefinition",
            Some(fx.c.attribute),
            vec![PropertyDecl::new(
                fx.w.space.names.intern("BaseValue"),
                PropKind::Struct(fx.c.aid),
            )],
        )
        .unwrap();
    let ctx = fx.no_context();
    let chain_val = fx.constant(99.0);
    let base_val = fx.k(7.0);
    let designer = fx.obj(
        designer_cls,
        "DesignerAttr",
        vec![
            ("ContextResolverChain", objs(&[Some(ctx)])),
            ("ValueResolverChain", objs(&[Some(chain_val)])),
            ("BaseValue", base_val),
        ],
    );
    let sys = system();

    // ParityMode::Reference uses the DesignerAttributeDefinition BaseValue stand-in (7.0).
    fx.w.defs = Some(DefStore::new(
        ow_package::PackageStore::new_empty(),
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Reference,
    ));
    assert_eq!(
        sys.value_of(designer, None, None, &mut EvalCx::new(&mut fx.w))
            .unwrap()
            .unwrap()
            .value,
        7.0
    );

    // ParityMode::Off evaluates ValueResolverChain (99.0).
    fx.w.defs = Some(DefStore::new_empty());
    assert_eq!(
        sys.value_of(designer, None, None, &mut EvalCx::new(&mut fx.w))
            .unwrap()
            .unwrap()
            .value,
        99.0
    );
}

#[test]
fn slotless_controller_and_pawn_refuse_as_not_ported_with_store_and_layer_absent_without() {
    for with_store in [false, true] {
        let mut fx = Fx::new();
        let mc = install_multi_classes(&mut fx);
        let sys = multi_system();
        if with_store {
            fx.w.defs = Some(DefStore::new_empty());
        }
        let id_ctx = fx.obj(mc.identity, "IdCtx", vec![]);
        let w_mcr = fx.obj(mc.mcr_weapon, "WeaponMCR", vec![]);
        let attr = fx.obj(
            fx.c.multi,
            "MultiSlotlessCheck",
            vec![
                ("MultiContextResolver", Value::Object(Some(w_mcr))),
                ("ContextResolverChain", objs(&[Some(id_ctx)])),
                ("ValueResolverChain", objs(&[])),
            ],
        );
        let slotless_ctrl = fx
            .w
            .space
            .alloc_stand_in(mc.controller, "SlotlessCtrl", Origin::Resource { package: 0, index: 11 })
            .unwrap();
        let slotless_pawn = fx
            .w
            .space
            .alloc_stand_in(mc.pawn, "SlotlessPawn", Origin::Resource { package: 0, index: 12 })
            .unwrap();
        let expected = if with_store { Missing::NotPorted } else { Missing::LayerAbsent("ow-defs") };
        for (label, obj) in [("Controller", slotless_ctrl), ("Pawn", slotless_pawn)] {
            let (m, what) = not_yet_missing(
                sys.resolve_contexts(attr, Some(obj), &mut EvalCx::new(&mut fx.w)).unwrap_err(),
            );
            assert_eq!(m, expected, "with_store={with_store} {label}: {what}");
        }
    }
}

/// Direct and inherited skipped `MultiContextResolver`, `Controller.Pawn`, `Pawn.Weapon`, and `Pawn.OffHandWeapon`
/// properties (`DefStore::is_skipped_or_inherited`) refuse write-free with `NotYet { NotRead }` in `ParityMode::Off`,
/// while `ParityMode::Reference` remains untouched.
#[test]
fn skipped_direct_and_inherited_multi_context_props_refuse_not_read_in_off() {
    use ow_object::heap::ObjectSpace;
    use ow_package::testkit::reflect::Declarations;
    use ow_package::testkit::{Export, PackageBuilder};

    let mut d = Declarations::new(&["Array", "Object"]);
    let object = d.cls("Object", 0);
    d.default_object(object, "Object");
    let core = d.build();

    let mut e = Declarations::new(&["Array", "Object"]);
    let obj_imp = e.cls("Object", 0);
    e.default_object(obj_imp, "Object");
    let attr_base = e.cls("AttributeDefinitionBase", obj_imp);
    e.array_of(attr_base, "ContextResolverChain", "Object", obj_imp);
    e.array_of(attr_base, "ValueResolverChain", "Object", obj_imp);
    e.default_object(attr_base, "AttributeDefinitionBase");
    let multi = e.cls("AttributeDefinitionMultiContext", attr_base);
    e.prop("Object", multi, "MultiContextResolver", obj_imp);
    e.default_object(multi, "AttributeDefinitionMultiContext");
    let mcr = e.cls("AttributeMultiContextResolver", obj_imp);
    e.default_object(mcr, "AttributeMultiContextResolver");
    let wmcr = e.cls("WeaponAttributeMultiContextResolver", mcr);
    e.default_object(wmcr, "WeaponAttributeMultiContextResolver");
    let ctrl = e.cls("Controller", obj_imp);
    e.prop("Object", ctrl, "Pawn", obj_imp);
    e.default_object(ctrl, "Controller");
    let pawn = e.cls("Pawn", obj_imp);
    e.prop("Object", pawn, "Weapon", obj_imp);
    e.prop("Object", pawn, "OffHandWeapon", obj_imp);
    e.default_object(pawn, "Pawn");
    let id_ctx = e.cls("IdentityCtx", obj_imp);
    e.default_object(id_ctx, "IdentityCtx");
    let engine = e.build();

    let mut p = PackageBuilder::new_empty();
    let pkg_engine = p.add_import("Core", "Package", 0, "Engine");
    let cls_multi = p.add_import("Core", "Class", pkg_engine, "AttributeDefinitionMultiContext");
    let cls_ctrl = p.add_import("Core", "Class", pkg_engine, "Controller");
    let cls_pawn = p.add_import("Core", "Class", pkg_engine, "Pawn");
    let none = p.none();

    let mut m_arch_body = 0i32.to_le_bytes().to_vec();
    m_arch_body.extend(p.tag("MultiContextResolver", "IntProperty", &[0u8; 8]));
    m_arch_body.extend_from_slice(&none);
    let m_arch = p.add_export(cls_multi, "Multi_DirectSkip", m_arch_body);
    let mut m_child_body = 0i32.to_le_bytes().to_vec();
    m_child_body.extend_from_slice(&none);
    let mut m_child = Export::new(cls_multi, "Multi_InheritedSkip", m_child_body);
    m_child.archetype = m_arch;
    p.add_export_with(m_child);

    let mut c_arch_body = 0i32.to_le_bytes().to_vec();
    c_arch_body.extend(p.tag("Pawn", "IntProperty", &[0u8; 8]));
    c_arch_body.extend_from_slice(&none);
    let c_arch = p.add_export(cls_ctrl, "Ctrl_DirectSkip", c_arch_body);
    let mut c_child_body = 0i32.to_le_bytes().to_vec();
    c_child_body.extend_from_slice(&none);
    let mut c_child = Export::new(cls_ctrl, "Ctrl_InheritedSkip", c_child_body);
    c_child.archetype = c_arch;
    p.add_export_with(c_child);

    let mut p_arch_body = 0i32.to_le_bytes().to_vec();
    p_arch_body.extend(p.tag("Weapon", "IntProperty", &[0u8; 8]));
    p_arch_body.extend_from_slice(&none);
    let p_arch = p.add_export(cls_pawn, "Pawn_DirectSkip", p_arch_body);
    let mut p_child_body = 0i32.to_le_bytes().to_vec();
    p_child_body.extend_from_slice(&none);
    let mut p_child = Export::new(cls_pawn, "Pawn_InheritedSkip", p_child_body);
    p_child.archetype = p_arch;
    p.add_export_with(p_child);
    let gd = p.build();

    let sys = multi_system().with_context_resolver("Engine.IdentityCtx", IdentityContext).unwrap();
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let dir = std::env::temp_dir().join(format!("ow-attr-eval-skip-multi-{mode:?}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut defs = DefStore::from_synthetic(
            &dir,
            &[("Core.upk", core.as_slice()), ("Engine.upk", engine.as_slice()), ("GD_SkipMulti.upk", gd.as_slice())],
            IdentityPolicy::FirstInScanOrder,
            mode,
        )
        .unwrap();
        let mut space = ObjectSpace::new();
        let load = |defs: &mut DefStore, space: &mut ObjectSpace, path: &str| {
            let h = defs.find(space, &ow_core::ObjectPath::parse(path).unwrap()).unwrap().unwrap();
            defs.load(space, h).unwrap()
        };
        let multi_direct = load(&mut defs, &mut space, "GD_SkipMulti.Multi_DirectSkip");
        let multi_inherited = load(&mut defs, &mut space, "GD_SkipMulti.Multi_InheritedSkip");
        let ctrl_direct = load(&mut defs, &mut space, "GD_SkipMulti.Ctrl_DirectSkip");
        let ctrl_inherited = load(&mut defs, &mut space, "GD_SkipMulti.Ctrl_InheritedSkip");
        let pawn_direct = load(&mut defs, &mut space, "GD_SkipMulti.Pawn_DirectSkip");
        let pawn_inherited = load(&mut defs, &mut space, "GD_SkipMulti.Pawn_InheritedSkip");

        let id_cls = defs.class_id(&mut space, "Engine.IdentityCtx").unwrap();
        let wmcr_cls = defs.class_id(&mut space, "Engine.WeaponAttributeMultiContextResolver").unwrap();
        let multi_cls = defs.class_id(&mut space, "Engine.AttributeDefinitionMultiContext").unwrap();
        let id_obj = space.alloc(id_cls, "Id", None, Origin::Runtime).unwrap();
        let wmcr_obj = space.alloc(wmcr_cls, "WMCR", None, Origin::Runtime).unwrap();
        let good_multi = space.alloc(multi_cls, "GoodMulti", None, Origin::Runtime).unwrap();
        let p_mcr = space.prop(multi_cls, "MultiContextResolver").unwrap();
        let p_cc = space.prop(multi_cls, "ContextResolverChain").unwrap();
        space.write(good_multi, PropAddr::scalar(p_mcr), Value::Object(Some(wmcr_obj))).unwrap();
        space.write(good_multi, PropAddr::scalar(p_cc), objs(&[Some(id_obj)])).unwrap();

        let mut fx = Fx::new();
        fx.w.space = space;
        fx.w.defs = Some(defs);

        for (label, attr, src) in [
            ("multi direct", multi_direct, None),
            ("multi inherited", multi_inherited, None),
            ("ctrl direct", good_multi, Some(ctrl_direct)),
            ("ctrl inherited", good_multi, Some(ctrl_inherited)),
            ("pawn direct", good_multi, Some(pawn_direct)),
            ("pawn inherited", good_multi, Some(pawn_inherited)),
        ] {
            let w0 = fx.w.space.heap.committed_writes();
            let res = sys.resolve_contexts(attr, src, &mut EvalCx::new(&mut fx.w));
            if mode == ParityMode::Off {
                let err = res.unwrap_err();
                assert!(
                    matches!(err, AttrError::NotYet(ref n) if n.missing == Missing::NotRead && !ow_core::notyet::is_partial_writes(&n.what)),
                    "{label}: {err:?}"
                );
            } else {
                assert_eq!(res.unwrap(), Vec::<ObjRef>::new(), "Reference {label} untouched");
            }
            assert_eq!(fx.w.space.heap.committed_writes(), w0, "{mode:?} {label}: 0 writes");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
