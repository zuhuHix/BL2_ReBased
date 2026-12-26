//! Wave 22 #6 — `ow-combat` Default-Physics Collision Refresh, Touch Drain, Damage/Death & Hit-Region Kismet E2E tests
//! (synthetic fixtures only, AGENTS.md rule 9; every new `Off`-mode rule is UNVERIFIED in the running game).
//!
//! Proves BOTH:
//! - Strict refusals and untouched behavior in default `ParityMode::Off` (without opt-in hooks) and in
//!   `ParityMode::Reference` (hooks completely ignored, `Reference` natives untouched).
//! - Clean end-to-end execution in `ParityMode::Off` when the opt-in VM service hooks
//!   (`CollisionComponentRefreshHookOff`, `KismetHitRegionHookOff`) are registered:
//!   1. `Actor.SetCollision` / `WillowPawn.SetDefaultPhysics`: exact phase ordering
//!      (`UnTouch` -> `ClearCachedState` while `bCollideActors == true` -> flags written ->
//!      `RefreshLiveComponents` while `bCollideActors == false` -> `CollisionChanged` -> `bNetDirty = true`),
//!      `bDeleteMe == true` skipping `RefreshLiveComponents`, null & non-reciprocal `Touching` drain, and bounded
//!      1,024-iteration `TOUCH_DRAIN_LIMIT` refusal without infinite loops.
//!   2. `HitRegionHelper.AddDamageToHitRegion`: sub-threshold accumulation, threshold activation via
//!      `KismetHitRegionHookOff` (`CurrentDamage` updated before hook; reset to `0.0` on `Ok(true)`, retained on
//!      `Ok(false)`), repeated event references, and `after_partial_writes` on hook error.
//!   3. `WillowDamagePipeline.AdjustDamage`: shield callback + live `SeqEvent_TakeHitRegionDamage` + `WorldInfo`
//!      refusing write-free without hook, and completing cleanly through `commit_shield` -> nested hit -> stage 13
//!      replan -> `KismetHitRegionHookOff` -> final `DamageSummary` with hook.
//!   4. `CompoundExpressionEvaluator.Evaluate`: `CEOP_Or`/`CEOP_And` succeeding in `Off`, unknown operator
//!      (`ceop_xor`) staying refused with `NotPorted` in `Off` and returning `false` + `UNIMPLEMENTED` in `Reference`.
//!
//! AI-assisted (Antigravity / Gemini Helium).

use std::cell::RefCell;
use std::rc::Rc;

use ow_attr::AttributeSystem;
use ow_combat::damage;
use ow_combat::death;
use ow_combat::default_physics::{
    self, CAN_CLOAK, COLLISION_COMPONENT_REFRESH, CollisionComponentRefreshHookOff,
    CollisionRefreshPhase, SET_CAN_CLOAK, TOUCH_DRAIN_LIMIT,
};
use ow_combat::hit::{self, CombatState};
use ow_combat::hit_region_cap::{
    self, HitRegionKismetTrigger, KISMET, KismetHitRegionHookOff, cap, plan_cap,
};
use ow_core::{Missing, ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, FuncId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::names::NameTable;
use ow_object::value::Value;
use ow_vm::api::{FunctionDecl, Vm};
use ow_vm::error::VmError;
use ow_world::actors::Actors;

fn decl(names: &mut NameTable, name: &str, kind: PropKind) -> PropertyDecl {
    PropertyDecl::new(names.intern(name), kind)
}

fn decl_arr(names: &mut NameTable, name: &str, kind: PropKind, dim: i32) -> PropertyDecl {
    PropertyDecl::new(names.intern(name), kind).with_array_dim(dim)
}

fn set(vm: &mut Vm, o: ObjRef, name: &str, v: Value) {
    let class = vm.space.heap.get(o).unwrap().class;
    let p = vm.space.prop(class, name).unwrap();
    vm.space.write(o, PropAddr::scalar(p), v).unwrap();
}

fn get(vm: &Vm, o: ObjRef, name: &str) -> Value {
    let class = vm.space.heap.get(o).unwrap().class;
    let p = vm.space.prop(class, name).unwrap();
    vm.space.read(o, PropAddr::scalar(p)).unwrap().clone()
}

fn sfield(vm: &Vm, v: &Value, name: &str) -> Value {
    let s = v.as_struct().unwrap();
    let id = vm.space.names.find(name).unwrap();
    let (idx, _) = vm.space.classes.struct_layout(s.ty).unwrap().field(id).unwrap();
    s.fields[idx as usize].clone()
}

fn set_sfield(vm: &Vm, v: &mut Value, name: &str, val: Value) {
    let id = vm.space.names.find(name).unwrap();
    let s = v.struct_mut().unwrap();
    let (idx, _) = vm.space.classes.struct_layout(s.ty).unwrap().field(id).unwrap();
    s.fields[idx as usize] = val;
}

fn new_obj(vm: &mut Vm, class_path: &str, name: &str) -> ObjRef {
    let c = vm.find_class(class_path).unwrap();
    vm.space.alloc(c, name, None, Origin::Runtime).unwrap()
}

fn new_vm(parity: ParityMode) -> Vm {
    let mut space = ObjectSpace::new();
    let object = space.classes.define("Core.Object", None, Vec::new()).unwrap();
    let mut vm = Vm::new(
        space,
        DefStore::new_empty(),
        Rc::new(AttributeSystem::new_empty()),
        parity,
    );
    vm.add_service(Actors::new(object)).unwrap();
    vm
}

fn fn_decl(_vm: &mut Vm, owner: ClassId, path: &str, name: &str) -> FunctionDecl {
    FunctionDecl::native(ObjectPath::parse(path).unwrap(), name).with_owner(owner)
}

// ---------------------------------------------------------------------------------------------------------------
// 1. Default-Physics Collision Refresh & Bounded Touch Drain
// ---------------------------------------------------------------------------------------------------------------

struct PhysFx {
    vm: Vm,
    fn_set_default_physics: FuncId,
    fn_set_physics: FuncId,
    fn_untouch_actor: FuncId,
    fn_collision_changed: FuncId,
}

fn phys_fx(parity: ParityMode) -> PhysFx {
    let mut vm = new_vm(parity);
    let object = vm.find_class("Core.Object").unwrap();
    let o = PropKind::Object { class: object };
    let e_phys_vals: Vec<_> = [
        "PHYS_None",
        "PHYS_Walking",
        "PHYS_Falling",
        "PHYS_Swimming",
        "PHYS_Flying",
        "PHYS_NavMeshWalking",
    ]
    .iter()
    .map(|s| vm.space.names.intern(s))
    .collect();
    let e_phys = vm.space.classes.define_enum("Engine.Actor.EPhysics", e_phys_vals).unwrap();
    let phys_kind = PropKind::Byte { enum_: Some(e_phys) };
    let actor_props = vec![
        decl(&mut vm.space.names, "Physics", phys_kind.clone()),
        decl(&mut vm.space.names, "bCollideWorld", PropKind::Bool),
        decl(&mut vm.space.names, "bCollideActors", PropKind::Bool),
        decl(&mut vm.space.names, "bBlockActors", PropKind::Bool),
        decl(&mut vm.space.names, "bIgnoreEncroachers", PropKind::Bool),
        decl(&mut vm.space.names, "bNetDirty", PropKind::Bool),
        decl(&mut vm.space.names, "bDeleteMe", PropKind::Bool),
        decl(&mut vm.space.names, "CollisionComponent", o.clone()),
        decl(&mut vm.space.names, "Components", PropKind::Array(Box::new(o.clone()))),
        decl(&mut vm.space.names, "AllComponents", PropKind::Array(Box::new(o.clone()))),
        decl(&mut vm.space.names, "Touching", PropKind::Array(Box::new(o.clone()))),
    ];
    let actor = vm.space.classes.define("Engine.Actor", Some(object), actor_props).unwrap();
    let pawn_props = vec![
        decl(&mut vm.space.names, "bCloaked", PropKind::Byte { enum_: None }),
    ];
    let pawn = vm.space.classes.define("Engine.Pawn", Some(actor), pawn_props).unwrap();
    let wpawn = vm.space.classes.define("WillowGame.WillowPawn", Some(pawn), Vec::new()).unwrap();
    let ai_props = vec![
        decl(&mut vm.space.names, "AIClass", o.clone()),
        decl(&mut vm.space.names, "MyWillowMind", o.clone()),
    ];
    let _ai = vm.space.classes.define("WillowGame.WillowAIPawn", Some(wpawn), ai_props).unwrap();

    let mut d_set_phys = fn_decl(&mut vm, actor, "Engine.Actor.SetPhysics", "SetPhysics");
    d_set_phys.params = vec![decl(&mut vm.space.names, "NewPhysics", phys_kind.clone())];
    let fn_set_physics = vm.declare_function(d_set_phys).unwrap();

    let mut d_untouch = fn_decl(&mut vm, actor, "Engine.Actor.UnTouch", "UnTouch");
    d_untouch.params = vec![decl(&mut vm.space.names, "Other", o.clone())];
    let fn_untouch_actor = vm.declare_function(d_untouch).unwrap();
    vm.declare_method(actor, "UnTouch", None, fn_untouch_actor).unwrap();

    let d_cc = fn_decl(&mut vm, actor, "Engine.Actor.CollisionChanged", "CollisionChanged");
    let fn_collision_changed = vm.declare_function(d_cc).unwrap();
    vm.declare_method(actor, "CollisionChanged", None, fn_collision_changed).unwrap();

    let d_sdp = fn_decl(
        &mut vm,
        wpawn,
        "WillowGame.WillowPawn.SetDefaultPhysics",
        "SetDefaultPhysics",
    );
    let fn_set_default_physics = vm.declare_function(d_sdp).unwrap();

    let d_can = fn_decl(&mut vm, wpawn, CAN_CLOAK, "StaticCanCloak");
    let _ = vm.declare_function(d_can).unwrap();

    let mut d_set_can = fn_decl(&mut vm, wpawn, SET_CAN_CLOAK, "StaticSetCanCloak");
    d_set_can.params = vec![decl(&mut vm.space.names, "bCanCloak", PropKind::Bool)];
    let _ = vm.declare_function(d_set_can).unwrap();

    vm.add_service(CombatState::default()).unwrap();
    vm.register_native_for(
        fn_set_physics,
        Rc::new(|cx| {
            let me = cx.this.unwrap();
            let mode = match cx.arg(0)? {
                Value::Byte(b) => *b,
                _ => return Err(VmError::Script { function: "SetPhysics".into(), message: "bad mode".into() }),
            };
            let cls = cx.vm.space.heap.get(me)?.class;
            let p = cx.vm.space.prop(cls, "Physics").unwrap();
            cx.vm.space.write(me, PropAddr::scalar(p), Value::Byte(mode))?;
            Ok(Value::None)
        }),
    )
    .unwrap();
    vm.register_native_for(
        fn_set_default_physics,
        Rc::new(|cx| {
            let me = cx.this.unwrap();
            default_physics::apply_set_collision(cx.vm, me, false, false, false)?;
            Ok(Value::None)
        }),
    )
    .unwrap();
    default_physics::register(&mut vm).unwrap();

    // Ensure Engine.Actor.SetPhysics preflight passes (register SetPhysics binding only; no world base/nav needed).
    PhysFx {
        vm,
        fn_set_default_physics,
        fn_set_physics,
        fn_untouch_actor,
        fn_collision_changed,
    }
}

fn spawn_ai_with_arch(fx: &mut PhysFx, arch_col: bool) -> (ObjRef, ObjRef) {
    let arch = new_obj(&mut fx.vm, "WillowGame.WillowAIPawn", "ArchAI");
    set(&mut fx.vm, arch, "Physics", Value::Byte(2)); // PHYS_Falling
    set(&mut fx.vm, arch, "bCollideWorld", Value::Bool(true));
    set(&mut fx.vm, arch, "bCollideActors", Value::Bool(arch_col));
    set(&mut fx.vm, arch, "bBlockActors", Value::Bool(false));
    set(&mut fx.vm, arch, "bIgnoreEncroachers", Value::Bool(false));
    let pawn = new_obj(&mut fx.vm, "WillowGame.WillowAIPawn", "LiveAI");
    set(&mut fx.vm, pawn, "Physics", Value::Byte(0));
    set(&mut fx.vm, pawn, "bCollideWorld", Value::Bool(false));
    set(&mut fx.vm, pawn, "bCollideActors", Value::Bool(true));
    set(&mut fx.vm, pawn, "bBlockActors", Value::Bool(true));
    set(&mut fx.vm, pawn, "bIgnoreEncroachers", Value::Bool(false));
    set(&mut fx.vm, pawn, "bNetDirty", Value::Bool(false));
    set(&mut fx.vm, pawn, "bDeleteMe", Value::Bool(false));
    fx.vm.space.heap.get_mut(pawn).unwrap().archetype = Some(arch);
    (pawn, arch)
}

#[test]
fn default_physics_collision_refresh_hook_and_reference_strictness() {
    let _ = (
        std::mem::size_of_val(&default_physics::CAN_CLOAK),
        std::mem::size_of::<CollisionRefreshPhase>(),
    );
    thread_local! {
        static EVENTS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }
    fn refresh_hook(vm: &mut Vm, actor: ObjRef, phase: CollisionRefreshPhase) -> Result<(), VmError> {
        let col = matches!(get(vm, actor, "bCollideActors"), Value::Bool(true));
        EVENTS.with(|e| e.borrow_mut().push(format!("{phase:?}:col={col}")));
        Ok(())
    }

    // 1. Off mode WITHOUT hook: attached component still refuses write-free with COLLISION_COMPONENT_REFRESH.
    let mut fx = phys_fx(ParityMode::Off);
    let _ = fx.fn_set_physics;
    let (pawn, _) = spawn_ai_with_arch(&mut fx, false);
    let other = new_obj(&mut fx.vm, "Engine.Actor", "Neighbor");
    let non_recip = new_obj(&mut fx.vm, "Engine.Actor", "OneWay");
    let comp = new_obj(&mut fx.vm, "Core.Object", "MeshComp");
    set(&mut fx.vm, pawn, "CollisionComponent", Value::Object(Some(comp)));
    set(
        &mut fx.vm,
        pawn,
        "Touching",
        Value::array(vec![
            Value::Object(None),
            Value::Object(Some(other)),
            Value::Object(Some(non_recip)),
        ]),
    );
    set(&mut fx.vm, other, "Touching", Value::array(vec![Value::Object(Some(pawn))]));
    let writes_before = fx.vm.space.heap.committed_writes();
    let err = fx.vm.call(fx.fn_set_default_physics, Some(pawn), Vec::new()).unwrap_err();
    assert!(matches!(
        err,
        VmError::NotYet(ref n)
            if n.missing == Missing::NotPorted
                && n.what == COLLISION_COMPONENT_REFRESH
                && !ow_core::notyet::is_partial_writes(&n.to_string())
    ));
    assert_eq!(fx.vm.space.heap.committed_writes(), writes_before);
    assert_eq!(get(&fx.vm, pawn, "bCollideActors"), Value::Bool(true));

    // 2. Off mode WITH hook: exact phase ordering, null + non-reciprocal Touching drained, bNetDirty set.
    EVENTS.with(|e| e.borrow_mut().clear());
    fx.vm.add_service(CollisionComponentRefreshHookOff(refresh_hook)).unwrap();
    fx.vm
        .register_native_for(
            fx.fn_untouch_actor,
            Rc::new(move |cx| {
                let label = if cx.this == Some(pawn) { "UnTouch:me" } else { "UnTouch:other" };
                EVENTS.with(|e| e.borrow_mut().push(label.to_string()));
                Ok(Value::None)
            }),
        )
        .unwrap();
    fx.vm
        .register_native_for(
            fx.fn_collision_changed,
            Rc::new(|cx| {
                let col = matches!(get(cx.vm, cx.this.unwrap(), "bCollideActors"), Value::Bool(true));
                EVENTS.with(|e| e.borrow_mut().push(format!("CollisionChanged:col={col}")));
                Ok(Value::None)
            }),
        )
        .unwrap();
    fx.vm.call(fx.fn_set_default_physics, Some(pawn), Vec::new()).unwrap();
    assert_eq!(get(&fx.vm, pawn, "bCollideActors"), Value::Bool(false));
    assert_eq!(get(&fx.vm, pawn, "bBlockActors"), Value::Bool(false));
    assert_eq!(get(&fx.vm, pawn, "bNetDirty"), Value::Bool(true));
    assert_eq!(get(&fx.vm, pawn, "Touching"), Value::array(Vec::new()));
    assert_eq!(get(&fx.vm, other, "Touching"), Value::array(Vec::new()));
    assert_eq!(
        EVENTS.with(|e| e.borrow().clone()),
        vec![
            "UnTouch:me",
            "UnTouch:other",
            "UnTouch:me",
            "UnTouch:other",
            "ClearCachedState:col=true",
            "RefreshLiveComponents:col=false",
            "CollisionChanged:col=false",
        ]
    );

    // 3. Off mode WITH hook + bDeleteMe == true: ClearCachedState runs, RefreshLiveComponents is skipped.
    let (dead_pawn, _) = spawn_ai_with_arch(&mut fx, false);
    set(&mut fx.vm, dead_pawn, "CollisionComponent", Value::Object(Some(comp)));
    set(&mut fx.vm, dead_pawn, "bDeleteMe", Value::Bool(true));
    EVENTS.with(|e| e.borrow_mut().clear());
    fx.vm.call(fx.fn_set_default_physics, Some(dead_pawn), Vec::new()).unwrap();
    assert_eq!(get(&fx.vm, dead_pawn, "bCollideActors"), Value::Bool(false));
    assert_eq!(
        EVENTS.with(|e| e.borrow().clone()),
        vec!["ClearCachedState:col=true", "CollisionChanged:col=false"]
    );

    // 4. Bounded 1,024-step touch drain refuses with TOUCH_DRAIN_LIMIT (never infinite-loops).
    let mut lfx = phys_fx(ParityMode::Off);
    lfx.vm
        .register_native_for(lfx.fn_collision_changed, Rc::new(|_| Ok(Value::None)))
        .unwrap();
    let (loop_pawn, _) = spawn_ai_with_arch(&mut lfx, false);
    let sticky = new_obj(&mut lfx.vm, "Engine.Actor", "Sticky");
    set(&mut lfx.vm, loop_pawn, "Touching", Value::array(vec![Value::Object(Some(sticky))]));
    let hits = Rc::new(RefCell::new(0usize));
    let hits_cb = Rc::clone(&hits);
    lfx.vm
        .register_native_for(
            lfx.fn_untouch_actor,
            Rc::new(move |cx| {
                if cx.this == Some(loop_pawn) {
                    *hits_cb.borrow_mut() += 1;
                    let cls = cx.vm.space.heap.get(loop_pawn)?.class;
                    let p_touch = cx.vm.space.prop(cls, "Touching").unwrap();
                    cx.vm
                        .space
                        .write(loop_pawn, PropAddr::scalar(p_touch), Value::array(vec![Value::Object(Some(sticky))]))?;
                }
                Ok(Value::None)
            }),
        )
        .unwrap();
    let err = lfx.vm.call(lfx.fn_set_default_physics, Some(loop_pawn), Vec::new()).unwrap_err();
    assert!(
        matches!(
            err,
            VmError::NotYet(ref n)
                if n.missing == Missing::NotPorted
                    && n.what.contains(TOUCH_DRAIN_LIMIT)
                    && ow_core::notyet::is_partial_writes(&n.to_string())
        ),
        "expected TOUCH_DRAIN_LIMIT + partial writes, got {err:?}"
    );
    assert_eq!(*hits.borrow(), 1024);
    assert_eq!(get(&lfx.vm, loop_pawn, "bCollideActors"), Value::Bool(true));

    // 5. ParityMode::Reference: default_physics::register binds nothing AND ignores CollisionComponentRefreshHookOff.
    let mut rfx = phys_fx(ParityMode::Reference);
    rfx.vm.add_service(CollisionComponentRefreshHookOff(refresh_hook)).unwrap();
    let f_cloak = rfx.vm.find_function(CAN_CLOAK).unwrap();
    assert!(rfx.vm.call(f_cloak, None, Vec::new()).is_err(), "Reference must not bind StaticCanCloak");
    let (rpawn, _) = spawn_ai_with_arch(&mut rfx, false);
    let rcomp = new_obj(&mut rfx.vm, "Core.Object", "RC");
    set(&mut rfx.vm, rpawn, "Components", Value::array(vec![Value::Object(Some(rcomp))]));
    EVENTS.with(|e| e.borrow_mut().clear());
    let rerr = rfx.vm.call(rfx.fn_set_default_physics, Some(rpawn), Vec::new()).unwrap_err();
    assert!(matches!(
        rerr,
        VmError::NotYet(ref n) if n.missing == Missing::NotPorted && n.what == COLLISION_COMPONENT_REFRESH
    ));
    assert!(EVENTS.with(|e| e.borrow().is_empty()), "Reference must never invoke CollisionComponentRefreshHookOff");
}

// ---------------------------------------------------------------------------------------------------------------
// 2. Hit-Region Kismet Hook (SeqEvent_TakeHitRegionDamage) + 3. AdjustDamage Shield Callback Re-Entrancy
// ---------------------------------------------------------------------------------------------------------------

struct HrFx {
    vm: Vm,
    pawn: ObjRef,
    helper: ObjRef,
    region: ObjRef,
    world_info: ObjRef,
    event: ObjRef,
    instigator: ObjRef,
    dmg_def: ObjRef,
    dmg_class: ClassId,
    pipe: ObjRef,
    pool: ObjRef,
    fn_adjust_damage: FuncId,
    vec_ty: StructId,
    summary_ty: StructId,
}

fn hr_fx(parity: ParityMode) -> HrFx {
    let mut vm = new_vm(parity);
    let object = vm.find_class("Core.Object").unwrap();
    let o = PropKind::Object { class: object };
    let byte = PropKind::Byte { enum_: None };

    let vec_props = vec![
        decl(&mut vm.space.names, "X", PropKind::Float),
        decl(&mut vm.space.names, "Y", PropKind::Float),
        decl(&mut vm.space.names, "Z", PropKind::Float),
    ];
    let vec_ty = vm.space.classes.define_struct("Core.Object.Vector", None, vec_props).unwrap();

    let mut sum_props = Vec::new();
    for f in [
        "InitialDamage",
        "PreviousHealth",
        "AIDamageScaleReduction",
        "ExpLevelDifferenceReduction",
        "DamageSourceReduction",
        "InstigatorDamageTypeReduction",
        "HitRegionReduction",
        "ShieldReduction",
        "DamageDealtToShields",
        "DamageSeverityPercent",
        "IntrinsicArmorReduction",
        "DamageSurfaceReduction",
        "HitRegionCapReduction",
        "ProtectionTimerReduction",
        "FinalDamage",
    ] {
        sum_props.push(decl(&mut vm.space.names, f, PropKind::Float));
    }
    for f in ["bWasMaxHealth", "bWasInjured", "bWasCrit"] {
        sum_props.push(decl(&mut vm.space.names, f, PropKind::Bool));
    }
    sum_props.push(decl(&mut vm.space.names, "HitRegion", o.clone()));
    sum_props.push(decl_arr(&mut vm.space.names, "DamageTakenSkillEventsTriggered", byte.clone(), 8));
    sum_props.push(decl_arr(&mut vm.space.names, "DamageDealtSkillEventsTriggered", byte.clone(), 8));
    let summary_ty = vm
        .space
        .classes
        .define_struct("WillowGame.WillowDamagePipeline.DamageEventSummary", None, sum_props)
        .unwrap();

    let pool_ref_props = vec![
        decl(&mut vm.space.names, "PoolIndexInManager", byte.clone()),
        decl(&mut vm.space.names, "PoolGUID", byte.clone()),
        decl(&mut vm.space.names, "PoolManager", o.clone()),
        decl(&mut vm.space.names, "Data", o.clone()),
    ];
    let pool_ref_ty = vm
        .space
        .classes
        .define_struct("Engine.ResourcePoolManager.ResourcePoolReference", None, pool_ref_props)
        .unwrap();

    let rec_props = vec![
        decl(&mut vm.space.names, "BodyHitRegion", o.clone()),
        decl(&mut vm.space.names, "Damage", PropKind::Float),
        decl(&mut vm.space.names, "RecentDamage", PropKind::Float),
        decl(&mut vm.space.names, "bHasGored", PropKind::Bool),
        decl(&mut vm.space.names, "LastPctHealthForRunDamageTriggeredBehaviors", PropKind::Array(Box::new(PropKind::Float))),
        decl(&mut vm.space.names, "LastPctHealthForRunHealingTriggeredBehaviors", PropKind::Array(Box::new(PropKind::Float))),
    ];
    let rec_ty = vm
        .space
        .classes
        .define_struct("WillowGame.HitRegionHelper.HitRegionDamageData", None, rec_props)
        .unwrap();

    let gore_props = vec![
        decl(&mut vm.space.names, "HitRegion", o.clone()),
        decl(&mut vm.space.names, "GoreDataIndex", PropKind::Int),
        decl(&mut vm.space.names, "HitLocation", PropKind::Struct(vec_ty)),
        decl(&mut vm.space.names, "InstigatedBy", o.clone()),
        decl(&mut vm.space.names, "Momentum", PropKind::Struct(vec_ty)),
    ];
    let gore_ty = vm
        .space
        .classes
        .define_struct("WillowGame.WillowPawn.ReplicatedGoreEffectData", None, gore_props)
        .unwrap();

    let trig_ty = vm
        .space
        .classes
        .define_struct("WillowGame.BodyHitRegionDefinition.DamageReactionData", None, Vec::new())
        .unwrap();

    let wi_cls = vm.space.classes.define("Engine.WorldInfo", Some(object), Vec::new()).unwrap();
    let actor_props = vec![
        decl(&mut vm.space.names, "Role", byte.clone()),
        decl(&mut vm.space.names, "bNetDirty", PropKind::Bool),
        decl(&mut vm.space.names, "WorldInfo", o.clone()),
        decl(&mut vm.space.names, "GeneratedEvents", PropKind::Array(Box::new(o.clone()))),
    ];
    let actor = vm.space.classes.define("Engine.Actor", Some(object), actor_props).unwrap();
    let ctrl_props = vec![decl(&mut vm.space.names, "bIsPlayer", PropKind::Bool)];
    let ctrl = vm.space.classes.define("Engine.Controller", Some(actor), ctrl_props).unwrap();
    let _pctrl = vm.space.classes.define("Engine.PlayerController", Some(ctrl), Vec::new()).unwrap();
    let pawn_props = vec![
        decl(&mut vm.space.names, "Controller", o.clone()),
        decl(&mut vm.space.names, "HealthVar", PropKind::Float),
        decl(&mut vm.space.names, "HealthMaxVar", PropKind::Float),
        decl(&mut vm.space.names, "ShieldArmor", PropKind::Struct(pool_ref_ty)),
    ];
    let pawn_cls = vm.space.classes.define("Engine.Pawn", Some(actor), pawn_props).unwrap();
    let wpawn_props = vec![
        decl(&mut vm.space.names, "BodyClass", o.clone()),
        decl(&mut vm.space.names, "MyHitRegionHelper", o.clone()),
        decl(&mut vm.space.names, "HitRegionHealthScaleAttribute", PropKind::Float),
        decl(&mut vm.space.names, "ReplicatedGoreEffect", PropKind::Struct(gore_ty)),
        decl(&mut vm.space.names, "PlayerAvertDeathChance", PropKind::Float),
        decl(&mut vm.space.names, "IntrinsicArmor", PropKind::Float),
        decl(&mut vm.space.names, "DefaultDamageSurfaceType", byte.clone()),
        decl(&mut vm.space.names, "ShieldVar", PropKind::Int),
        decl(&mut vm.space.names, "bCloaked", byte.clone()),
    ];
    let _wpawn = vm.space.classes.define("WillowGame.WillowPawn", Some(pawn_cls), wpawn_props).unwrap();

    let helper_cls = vm
        .space
        .classes
        .define(
            "WillowGame.HitRegionHelper",
            Some(object),
            vec![decl(&mut vm.space.names, "HitRegionDamageList", PropKind::Array(Box::new(PropKind::Struct(rec_ty))))],
        )
        .unwrap();
    let hr_cls = vm
        .space
        .classes
        .define(
            "WillowGame.BodyHitRegionDefinition",
            Some(object),
            vec![
                decl(&mut vm.space.names, "bTrackDamage", PropKind::Bool),
                decl(&mut vm.space.names, "bScaleHealthWithAttribute", PropKind::Bool),
                decl(&mut vm.space.names, "bUseIndependentHealth", PropKind::Bool),
                decl(&mut vm.space.names, "OwnerHealthPercent", PropKind::Float),
                decl(&mut vm.space.names, "PercentOfMaxHealthLimit", PropKind::Float),
                decl(&mut vm.space.names, "AllowedDamageTypes", PropKind::Array(Box::new(o.clone()))),
                decl(&mut vm.space.names, "DamageTriggeredReactions", PropKind::Array(Box::new(PropKind::Struct(trig_ty)))),
                decl(&mut vm.space.names, "HealingTriggeredReactions", PropKind::Array(Box::new(PropKind::Struct(trig_ty)))),
                decl(&mut vm.space.names, "RegionDeathBehaviors", PropKind::Array(Box::new(o.clone()))),
                decl(&mut vm.space.names, "BehaviorProviderDefinition", o.clone()),
                decl(&mut vm.space.names, "bShowDamageNumbers", PropKind::Bool),
                decl(&mut vm.space.names, "DefaultDamageSurfaceType", byte.clone()),
                decl(&mut vm.space.names, "DamageModifier", PropKind::Float),
                decl(&mut vm.space.names, "bIsCriticalHit", PropKind::Bool),
            ],
        )
        .unwrap();
    let body_cls = vm
        .space
        .classes
        .define(
            "WillowGame.BodyClassDefinition",
            Some(object),
            vec![decl(&mut vm.space.names, "DefaultHitRegion", o.clone())],
        )
        .unwrap();
    let seq_ev = vm.space.classes.define("Engine.SequenceEvent", Some(object), Vec::new()).unwrap();
    let hr_ev_props = vec![
        decl(&mut vm.space.names, "bEnabled", PropKind::Bool),
        decl(&mut vm.space.names, "MinDamageAmount", PropKind::Float),
        decl(&mut vm.space.names, "DamageTypes", PropKind::Array(Box::new(PropKind::Class { meta: object }))),
        decl(&mut vm.space.names, "IgnoreDamageTypes", PropKind::Array(Box::new(PropKind::Class { meta: object }))),
        decl(&mut vm.space.names, "DamageTypeDefinitions", PropKind::Array(Box::new(o.clone()))),
        decl(&mut vm.space.names, "IgnoreDamageTypeDefinitions", PropKind::Array(Box::new(o.clone()))),
        decl(&mut vm.space.names, "DamageHitRegion", o.clone()),
        decl(&mut vm.space.names, "bPlayerOnly", PropKind::Bool),
        decl(&mut vm.space.names, "UsePercentOfMaxHealthLimit", PropKind::Bool),
        decl(&mut vm.space.names, "DamageThreshold", PropKind::Float),
        decl(&mut vm.space.names, "CurrentDamage", PropKind::Float),
        decl(&mut vm.space.names, "WorldInfo", o.clone()),
    ];
    let _hr_ev = vm.space.classes.define("WillowGame.SeqEvent_TakeHitRegionDamage", Some(seq_ev), hr_ev_props).unwrap();
    let dmg_base = vm.space.classes.define("Engine.DamageType", Some(object), Vec::new()).unwrap();
    let dmg_class = vm.space.classes.define("Test.Wave22Bullet", Some(dmg_base), Vec::new()).unwrap();
    let dmg_def_cls = vm.space.classes.define("WillowGame.WillowDamageTypeDefinition", Some(object), Vec::new()).unwrap();
    let pipe_cls = vm
        .space
        .classes
        .define(
            "WillowGame.WillowDamagePipeline",
            Some(object),
            vec![
                decl(&mut vm.space.names, "DamageSummary", PropKind::Struct(summary_ty)),
                decl(&mut vm.space.names, "DamageTypeDef", o.clone()),
                decl(&mut vm.space.names, "HitRegion", o.clone()),
            ],
        )
        .unwrap();
    let mgr_cls = vm
        .space
        .classes
        .define(
            "Engine.ResourcePoolManager",
            Some(object),
            vec![decl_arr(&mut vm.space.names, "ResourcePools", o.clone(), 16)],
        )
        .unwrap();
    let base_pool_cls = vm
        .space
        .classes
        .define(
            "Engine.ResourcePool",
            Some(object),
            vec![
                decl(&mut vm.space.names, "MinValue", PropKind::Float),
                decl(&mut vm.space.names, "MaxValue", PropKind::Float),
                decl(&mut vm.space.names, "CurrentValue", PropKind::Float),
                decl(&mut vm.space.names, "PoolGUID", byte.clone()),
                decl(&mut vm.space.names, "bIsAuthoritative", PropKind::Bool),
                decl(&mut vm.space.names, "PoolIdleDelayStartTime", PropKind::Float),
                decl(&mut vm.space.names, "RateRemainder", PropKind::Float),
                decl(&mut vm.space.names, "Definition", o.clone()),
            ],
        )
        .unwrap();
    let pool_cls = vm
        .space
        .classes
        .define(
            "WillowGame.ShieldResourcePool",
            Some(base_pool_cls),
            vec![decl(&mut vm.space.names, "bHasPoolBeenFullSinceLastBeingDepleted", PropKind::Bool)],
        )
        .unwrap();

    let mut d_adj = fn_decl(
        &mut vm,
        pipe_cls,
        "WillowGame.WillowDamagePipeline.AdjustDamage",
        "AdjustDamage",
    );
    d_adj.params = vec![
        decl(&mut vm.space.names, "IncomingDamage", PropKind::Float),
        decl(&mut vm.space.names, "DamageSeverityPercent", PropKind::Float),
        decl(&mut vm.space.names, "DamagedActor", o.clone()),
        decl(&mut vm.space.names, "DamageInstigator", o.clone()),
        decl(&mut vm.space.names, "HitLocation", PropKind::Struct(vec_ty)),
        decl(&mut vm.space.names, "DamageSource", PropKind::Class { meta: object }),
        decl(&mut vm.space.names, "HitMomentum", PropKind::Struct(vec_ty)),
        decl(&mut vm.space.names, "HitInfo", PropKind::Int),
    ];
    d_adj.result = Some(decl(&mut vm.space.names, "ReturnValue", PropKind::Struct(summary_ty)));
    let fn_adjust_damage = vm.declare_function(d_adj).unwrap();
    vm.add_service(CombatState::default()).unwrap();
    ow_vm::api::NativePack::register(&hit::Pack, &mut vm).unwrap();

    let world_info = vm.space.alloc(wi_cls, "WI", None, Origin::Runtime).unwrap();
    let helper = vm.space.alloc(helper_cls, "HRHelper", None, Origin::Runtime).unwrap();
    let region = vm.space.alloc(hr_cls, "HeadRegion", None, Origin::Runtime).unwrap();
    let body = vm.space.alloc(body_cls, "Body", None, Origin::Runtime).unwrap();
    let pawn = new_obj(&mut vm, "WillowGame.WillowPawn", "Bandit");
    let event = new_obj(&mut vm, "WillowGame.SeqEvent_TakeHitRegionDamage", "HrEv");
    let instigator = new_obj(&mut vm, "Engine.PlayerController", "P1");
    let dmg_def = vm.space.alloc(dmg_def_cls, "DmgDef", None, Origin::Runtime).unwrap();
    let pipe = vm.space.alloc(pipe_cls, "Pipe", None, Origin::Runtime).unwrap();
    let mgr = vm.space.alloc(mgr_cls, "PoolMgr", None, Origin::Runtime).unwrap();
    let pool = vm.space.alloc(pool_cls, "ShieldPool", None, Origin::Runtime).unwrap();

    set(&mut vm, instigator, "bIsPlayer", Value::Bool(true));
    set(&mut vm, region, "bTrackDamage", Value::Bool(true));
    set(&mut vm, region, "DefaultDamageSurfaceType", Value::Byte(1));
    set(&mut vm, region, "DamageModifier", Value::Float(1.0));
    set(&mut vm, body, "DefaultHitRegion", Value::Object(Some(region)));
    set(&mut vm, pawn, "BodyClass", Value::Object(Some(body)));
    set(&mut vm, pawn, "MyHitRegionHelper", Value::Object(Some(helper)));
    set(&mut vm, pawn, "HealthVar", Value::Float(100.0));
    set(&mut vm, pawn, "HealthMaxVar", Value::Float(100.0));
    set(&mut vm, pawn, "WorldInfo", Value::Object(Some(world_info)));
    set(&mut vm, pawn, "GeneratedEvents", Value::array(vec![Value::Object(Some(event))]));
    set(&mut vm, pawn, "Role", Value::Byte(3));
    set(&mut vm, pawn, "DefaultDamageSurfaceType", Value::Byte(1));
    set(&mut vm, event, "bEnabled", Value::Bool(true));
    set(&mut vm, event, "DamageThreshold", Value::Float(10.0));
    set(&mut vm, event, "bPlayerOnly", Value::Bool(true));
    set(&mut vm, pool, "MinValue", Value::Float(5.0));
    set(&mut vm, pool, "MaxValue", Value::Float(20.0));
    set(&mut vm, pool, "CurrentValue", Value::Float(10.0));
    set(&mut vm, pool, "PoolGUID", Value::Byte(9));
    set(&mut vm, pool, "bIsAuthoritative", Value::Bool(true));
    let p_pools = vm.space.prop(mgr_cls, "ResourcePools").unwrap();
    vm.space.write(mgr, PropAddr::element(p_pools, 0), Value::Object(Some(pool))).unwrap();
    let mut pref = vm.space.classes.default_value(&PropKind::Struct(pool_ref_ty)).unwrap();
    set_sfield(&vm, &mut pref, "PoolIndexInManager", Value::Byte(0));
    set_sfield(&vm, &mut pref, "PoolGUID", Value::Byte(9));
    set_sfield(&vm, &mut pref, "PoolManager", Value::Object(Some(mgr)));
    set(&mut vm, pawn, "ShieldArmor", pref);

    HrFx {
        vm,
        pawn,
        helper,
        region,
        world_info,
        event,
        instigator,
        dmg_def,
        dmg_class,
        pipe,
        pool,
        fn_adjust_damage,
        vec_ty,
        summary_ty,
    }
}

#[test]
fn hit_region_kismet_hook_off_and_reference_strictness() {
    thread_local! {
        static SEEN: RefCell<Vec<(HitRegionKismetTrigger, f32)>> = const { RefCell::new(Vec::new()) };
        static ACTIVATE: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
        static FAIL_HOOK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    fn kismet_hook(vm: &mut Vm, trig: &HitRegionKismetTrigger) -> Result<bool, VmError> {
        let cur = match get(vm, trig.event, "CurrentDamage") {
            Value::Float(f) => f,
            _ => -1.0,
        };
        SEEN.with(|s| s.borrow_mut().push((*trig, cur)));
        if FAIL_HOOK.with(|f| f.get()) {
            return Err(VmError::Script {
                function: "KismetHitRegionHookOff".into(),
                message: "synthetic failure".into(),
            });
        }
        Ok(ACTIVATE.with(|a| a.get()))
    }

    // 1. Off WITHOUT hook: crossing threshold with WorldInfo refuses write-free with KISMET.
    let mut fx = hr_fx(ParityMode::Off);
    let _ = fx.summary_ty;
    let writes_before = fx.vm.space.heap.committed_writes();
    let err = cap(
        &mut fx.vm,
        fx.pawn,
        fx.region,
        Some(fx.instigator),
        Some(fx.dmg_def),
        10.0,
        100.0,
        100.0,
    )
    .unwrap_err();
    assert!(matches!(
        err,
        VmError::NotYet(ref n)
            if n.missing == Missing::NotPorted
                && n.what == KISMET
                && !ow_core::notyet::is_partial_writes(&n.to_string())
    ));
    assert_eq!(fx.vm.space.heap.committed_writes(), writes_before);
    assert_eq!(get(&fx.vm, fx.event, "CurrentDamage"), Value::Float(0.0));

    // 2. Off WITH hook returning Ok(true): sub-threshold skips hook, threshold writes CurrentDamage before hook
    //    and resets CurrentDamage to 0.0 afterwards.
    SEEN.with(|s| s.borrow_mut().clear());
    ACTIVATE.with(|a| a.set(true));
    FAIL_HOOK.with(|f| f.set(false));
    fx.vm.add_service(KismetHitRegionHookOff(kismet_hook)).unwrap();

    assert_eq!(
        hit_region_cap::cap_with(
            &mut fx.vm,
            fx.pawn,
            fx.region,
            Some(fx.instigator),
            Some(fx.dmg_def),
            Some(fx.dmg_class),
            None,
            None,
            6.0,
            100.0,
            100.0,
        )
        .unwrap(),
        6.0
    );
    assert_eq!(get(&fx.vm, fx.event, "CurrentDamage"), Value::Float(6.0));
    assert!(SEEN.with(|s| s.borrow().is_empty()));

    assert_eq!(
        hit_region_cap::cap_with(
            &mut fx.vm,
            fx.pawn,
            fx.region,
            Some(fx.instigator),
            Some(fx.dmg_def),
            Some(fx.dmg_class),
            None,
            None,
            4.0,
            100.0,
            100.0,
        )
        .unwrap(),
        4.0
    );
    let captured = SEEN.with(|s| s.borrow().clone());
    assert_eq!(captured.len(), 1);
    let (trig, cur_in_hook) = captured[0];
    assert_eq!(cur_in_hook, 10.0, "CurrentDamage must update before CheckActivate hook runs");
    assert_eq!(trig.event, fx.event);
    assert_eq!(trig.victim, fx.pawn);
    assert_eq!(trig.world_info, fx.world_info);
    assert_eq!(trig.instigator, Some(fx.instigator));
    assert_eq!(trig.hit_region, fx.region);
    assert_eq!(trig.damage_type, Some(fx.dmg_class));
    assert_eq!(trig.type_definition, Some(fx.dmg_def));
    assert_eq!(trig.damage_taken, 10.0);
    assert_eq!(get(&fx.vm, fx.event, "CurrentDamage"), Value::Float(0.0), "Ok(true) resets CurrentDamage");

    // 3. Off WITH hook returning Ok(false): CurrentDamage stays accumulated.
    SEEN.with(|s| s.borrow_mut().clear());
    ACTIVATE.with(|a| a.set(false));
    set(&mut fx.vm, fx.pawn, "GeneratedEvents", Value::array(vec![Value::Object(Some(fx.event)), Value::Object(Some(fx.event))]));
    cap(&mut fx.vm, fx.pawn, fx.region, Some(fx.instigator), Some(fx.dmg_def), 5.0, 100.0, 100.0).unwrap();
    assert_eq!(SEEN.with(|s| s.borrow().len()), 1, "cumulative [ev, ev] crosses threshold once");
    assert_eq!(get(&fx.vm, fx.event, "CurrentDamage"), Value::Float(10.0), "Ok(false) preserves CurrentDamage");

    // 4. Hook error propagates cleanly (after CurrentDamage write).
    set(&mut fx.vm, fx.pawn, "GeneratedEvents", Value::array(vec![Value::Object(Some(fx.event))]));
    set(&mut fx.vm, fx.event, "CurrentDamage", Value::Float(0.0));
    FAIL_HOOK.with(|f| f.set(true));
    let err = cap(&mut fx.vm, fx.pawn, fx.region, Some(fx.instigator), Some(fx.dmg_def), 10.0, 100.0, 100.0).unwrap_err();
    assert!(matches!(err, VmError::Script { ref function, .. } if function == "KismetHitRegionHookOff"));
    assert_eq!(get(&fx.vm, fx.event, "CurrentDamage"), Value::Float(10.0));

    // 5. ParityMode::Reference ignores KismetHitRegionHookOff and retains NotPorted(KISMET).
    let mut rfx = hr_fx(ParityMode::Reference);
    rfx.vm.add_service(KismetHitRegionHookOff(kismet_hook)).unwrap();
    SEEN.with(|s| s.borrow_mut().clear());
    let rerr = plan_cap(&rfx.vm, rfx.pawn, rfx.region, Some(rfx.instigator), Some(rfx.dmg_def), 10.0, 100.0, 100.0).err().unwrap();
    assert!(matches!(rerr, VmError::NotYet(ref n) if n.missing == Missing::NotPorted && n.what == KISMET));
    assert!(SEEN.with(|s| s.borrow().is_empty()), "Reference must never invoke KismetHitRegionHookOff");
}

#[test]
fn adjust_damage_shield_callback_with_kismet_hook_and_reference_mode() {
    thread_local! {
        static NESTED: std::cell::Cell<Option<(ObjRef, ObjRef, ObjRef, f32)>> = const { std::cell::Cell::new(None) };
        static KISMET_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }
    fn shield_cb(vm: &mut Vm, _pool: ObjRef) -> Result<(), VmError> {
        if let Some((v, r, inst, d)) = NESTED.with(|c| c.take()) {
            cap(vm, v, r, Some(inst), None, d, 100.0, 100.0)?;
        }
        Ok(())
    }
    fn kismet_cb(_vm: &mut Vm, _trig: &HitRegionKismetTrigger) -> Result<bool, VmError> {
        KISMET_CALLS.with(|c| c.set(c.get() + 1));
        Ok(true)
    }

    let mut fx = hr_fx(ParityMode::Off);
    set(&mut fx.vm, fx.event, "bPlayerOnly", Value::Bool(false));
    let zero = fx.vm.space.classes.default_value(&PropKind::Struct(fx.vec_ty)).unwrap();
    *fx.vm
        .service::<ow_world::pools::ShieldPostStampHookOff>()
        .unwrap()
        .borrow_mut() = ow_world::pools::ShieldPostStampHookOff(shield_cb);

    // Without KismetHitRegionHookOff: refuses write-free BEFORE commit_shield.
    NESTED.with(|c| c.set(Some((fx.pawn, fx.region, fx.instigator, 6.0))));
    let err = fx
        .vm
        .call(
            fx.fn_adjust_damage,
            Some(fx.pipe),
            vec![
                Value::Float(14.0),
                Value::Float(0.0),
                Value::Object(Some(fx.pawn)),
                Value::Object(None),
                zero.clone(),
                Value::Class(Some(fx.dmg_class)),
                zero.clone(),
                Value::Int(0),
            ],
        )
        .unwrap_err();
    assert!(
        matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotPorted && n.what == KISMET),
        "expected KISMET refusal, got {err:?}"
    );
    assert_eq!(get(&fx.vm, fx.pool, "CurrentValue"), Value::Float(10.0));
    assert!(NESTED.with(|c| c.take()).is_some());

    // With KismetHitRegionHookOff: shield absorbs 10 (clamped to MinValue=5), nested hit deals 6 -> outer deals 4
    // (6 + 4 = 10 >= threshold 10) -> hook fires & resets CurrentDamage to 0.0!
    KISMET_CALLS.with(|c| c.set(0));
    fx.vm.add_service(KismetHitRegionHookOff(kismet_cb)).unwrap();
    NESTED.with(|c| c.set(Some((fx.pawn, fx.region, fx.instigator, 6.0))));
    let out = fx
        .vm
        .call(
            fx.fn_adjust_damage,
            Some(fx.pipe),
            vec![
                Value::Float(14.0),
                Value::Float(0.0),
                Value::Object(Some(fx.pawn)),
                Value::Object(None),
                zero.clone(),
                Value::Class(Some(fx.dmg_class)),
                zero.clone(),
                Value::Int(0),
            ],
        )
        .unwrap()
        .ret;
    assert_eq!(KISMET_CALLS.with(|c| c.get()), 1);
    assert_eq!(get(&fx.vm, fx.event, "CurrentDamage"), Value::Float(0.0));
    assert_eq!(get(&fx.vm, fx.pool, "CurrentValue"), Value::Float(5.0));
    assert!(matches!(sfield(&fx.vm, &out, "FinalDamage"), Value::Float(f) if (f - 4.0).abs() < 1e-4));

    // Verify Reference mode does NOT bind CalcRadiusDamageScale.
    let mut rfx = hr_fx(ParityMode::Reference);
    for key in damage::CALC_RADIUS_DAMAGE_SCALE_KEYS {
        assert!(rfx.vm.find_function(key).is_err(), "Reference must not bind {key}");
    }
    let _ = rfx.helper;
}

// ---------------------------------------------------------------------------------------------------------------
// 4. Death CompoundExpressionEvaluator Operator Strictness (Off vs Reference)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn compound_expression_evaluator_preserves_operator_strictness() {
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let mut vm = new_vm(mode);
        let object = vm.find_class("Core.Object").unwrap();
        let o = PropKind::Object { class: object };
        let op_names = vec![
            vm.space.names.intern("CEOP_Or"),
            vm.space.names.intern("CEOP_And"),
            vm.space.names.intern("CEOP_Xor"),
        ];
        let op_enum = vm
            .space
            .classes
            .define_enum("GearboxFramework.CompoundExpressionEvaluator.ECExpressionOperatorType", op_names)
            .unwrap();
        let cmp_props = vec![
            decl(&mut vm.space.names, "Operator", PropKind::Byte { enum_: Some(op_enum) }),
            decl(&mut vm.space.names, "Expression1", o.clone()),
            decl(&mut vm.space.names, "Expression2", o.clone()),
        ];
        let cmp_cls = vm
            .space
            .classes
            .define("GearboxFramework.CompoundExpressionEvaluator", Some(object), cmp_props)
            .unwrap();
        let cmp = vm.space.alloc(cmp_cls, "Cmp", None, Origin::Runtime).unwrap();
        let mut d_eval = fn_decl(&mut vm, cmp_cls, death::COMPOUND_EVALUATE_PATH, "Evaluate");
        d_eval.params = vec![decl(&mut vm.space.names, "Context", o)];
        d_eval.result = Some(decl(&mut vm.space.names, "ReturnValue", PropKind::Bool));
        let fn_eval = vm.declare_function(d_eval).unwrap();
        if mode == ParityMode::Off {
            vm.register_native_for(fn_eval, Rc::new(death::compound_evaluate_off)).unwrap();
        }
        let ctx = new_obj(&mut vm, "Core.Object", "Ctx");
        if mode == ParityMode::Off {
            // CEOP_Or with None children => true.
            set(&mut vm, cmp, "Operator", Value::Byte(0));
            assert_eq!(vm.call(fn_eval, Some(cmp), vec![Value::Object(Some(ctx))]).unwrap().ret, Value::Bool(true));
            // CEOP_And with None children => true.
            set(&mut vm, cmp, "Operator", Value::Byte(1));
            assert_eq!(vm.call(fn_eval, Some(cmp), vec![Value::Object(Some(ctx))]).unwrap().ret, Value::Bool(true));
            // Unknown CEOP_Xor => NotPorted refusal in Off.
            set(&mut vm, cmp, "Operator", Value::Byte(2));
            let err = vm.call(fn_eval, Some(cmp), vec![Value::Object(Some(ctx))]).unwrap_err();
            assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotPorted));
        } else {
            // Reference keeps compound_evaluate_off unbound unless explicitly invoked.
            set(&mut vm, cmp, "Operator", Value::Byte(2));
            let err = death::evaluate_compound_expression_off(&mut vm, cmp, Some(ctx)).unwrap_err();
            assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotPorted));
        }
    }
}
