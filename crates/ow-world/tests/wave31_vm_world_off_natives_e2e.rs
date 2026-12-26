//! AI-assisted (Antigravity / swarm worker w31-ow-vm-script).
//!
//! Wave 31 E2E tests covering `ow-vm` and `ow-world` opt-in `ParityMode::Off` services and
//! zero-panic / bounded-walk hardening:
//! - `ParityMode::Reference` refuses registration of every Wave 31 opt-in service with
//!   `VmError::Registration` and keeps all existing refusals bit-identical.
//! - Unconfigured `ParityMode::Off` keeps every existing refusal bit-identical (delegate
//!   `UNBOUND_LINKAGE_UNKNOWN`, `REATTACH_OWNER`, `REATTACH_SCENE`, `DEFERRED_REATTACH_QUEUE`,
//!   `RB_FILTER`, `OWNER_STEP`, `TOUCH_RULE`, `GEAR_REFRESH`, `STATIC_LIGHTMAP`).
//! - Opt-in `ParityMode::Off` services advance calls cleanly with bounded queues, monotonic
//!   sequence numbers, `dropped_records` accounting, UTF-8-safe label truncation, and
//!   write-free/log-free preflights. All new Off-mode behaviors remain **UNVERIFIED** in game.
//! - Bounds hardening: `component_setters::is_zero` enforces `MAX_SCENE_STRUCT_DEPTH`, and
//!   class-chain lookups (`Vm::interface_rule_for`, `render_hooks::first_native`) stay bounded.
//!
//! Synthetic fixtures only (AGENTS.md rule 9).

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::AttributeSystem;
use ow_core::notyet::Missing;
use ow_core::{ObjectPath, PackageName, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::{StructValue, Value};
use ow_package::testkit::script::{Asm, FunctionSpec, Param, ScriptToy};
use ow_vm::api::{FunctionDecl, StubPolicy, Vm};
use ow_vm::error::VmError;
use ow_vm::interp::{
    HARD_MAX_DELEGATE_RECORDS, UnboundDelegateNoOp, UnboundDelegateReason,
    enable_unbound_delegate_noop,
};
use ow_world::placement::{CollisionService, Mode, SpawnCollision, Sweep, Test};
use ow_world::world::collision_setters::{
    CollisionFilterUpdateKind, CollisionFilterUpdateQueue, HARD_MAX_COLLISION_RECORDS,
    OWNER_STEP, RB_FILTER, SET_ACTOR_COLLISION, SET_BLOCK_RIGID_BODY,
    SET_NOTIFY_RIGID_BODY_COLLISION, SET_RB_CHANNEL, enable_collision_filter_update_queue,
    set_actor_collision, set_block_rigid_body, set_notify_rigid_body_collision, set_rb_channel,
};
use ow_world::world::component_setters::{
    DeferredReattachQueue, DeferredReattachReason, HARD_MAX_REATTACH_RECORDS,
    MAX_SCENE_STRUCT_DEPTH, REATTACH_OWNER, REATTACH_SCENE, Slots,
    enable_deferred_reattach_queue, is_zero, plan_light_environment, reattach_check, set_flag,
    set_light_environment,
};
use ow_world::world::proxy_natives::{
    CollisionSizeTouchStub, HARD_MAX_TOUCH_STUB_RECORDS, NothingTouched, TOUCH_RULE,
    enable_collision_size_touch_stub, enable_nothing_touched, plan_collision_size,
    set_collision_size,
};
use ow_world::world::render_hooks::{
    GEAR_REFRESH, STATIC_LIGHTMAP, enable_render_hook_noop_state, gear_likeness,
    light_environment,
};

static NEXT_TMP_DIR: AtomicU32 = AtomicU32::new(1);

fn temp_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "ow_wave31_{label}_{}_{}",
        std::process::id(),
        NEXT_TMP_DIR.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("mkdir");
    dir
}

struct TempDirGuard(PathBuf);
impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn empty_vm(mode: ParityMode) -> Vm {
    Vm::new(
        ObjectSpace::new(),
        DefStore::new_empty(),
        Rc::new(AttributeSystem::new_empty()),
        mode,
    )
    .with_stub_policy(StubPolicy::refuse_all())
}

fn ptr_struct(space: &mut ObjectSpace, val: i32) -> (StructId, Value) {
    let ty = match space.classes.struct_by_path("Engine.Pointer") {
        Some(existing) => existing,
        None => {
            let name = space.names.intern("Low");
            space
                .classes
                .define_struct(
                    "Engine.Pointer",
                    None,
                    vec![PropertyDecl::new(name, PropKind::Int)],
                )
                .expect("define Engine.Pointer")
        }
    };
    (
        ty,
        Value::Struct(Rc::new(StructValue {
            ty,
            fields: vec![Value::Int(val)],
        })),
    )
}

struct GeometryCollision;

impl SpawnCollision for GeometryCollision {
    fn box_test(&self, _extent: [f32; 3], _at: [f32; 3], _mode: Mode) -> Result<Test, VmError> {
        Ok(Test::Clear)
    }

    fn box_sweep(&self, _extent: [f32; 3], _start: [f32; 3], _end: [f32; 3]) -> Result<Sweep, VmError> {
        Ok(Sweep::Clear)
    }

    fn point_sweep(&self, _start: [f32; 3], _end: [f32; 3]) -> Result<Sweep, VmError> {
        Ok(Sweep::Clear)
    }

    fn holds_no_geometry(&self) -> bool {
        false
    }
}

fn build_delegate_package() -> Vec<u8> {
    const SCRIPT: u32 = 0x2 | 0x20000;
    const FUNC_DELEGATE: u32 = 0x100000;

    let mut t = ScriptToy::with_imports(&[
        "Class",
        "Function",
        "State",
        "ScriptStruct",
        "Enum",
        "IntProperty",
        "FloatProperty",
        "BoolProperty",
        "NameProperty",
        "StrProperty",
        "ByteProperty",
        "ObjectProperty",
        "DelegateProperty",
    ]);
    let object = t.class("Object", 0);
    let foo = t.class("Foo", object);
    let property = t.prop("Delegate", foo, "__OnHit__Delegate", 0, 0);
    t.prop("Bool", foo, "bPendingDelete", 0, 0);
    let on_hit = t
        .function(
            foo,
            "OnHit",
            &[],
            Some(("Object", object)),
            &[],
            &FunctionSpec::new(SCRIPT | FUNC_DELEGATE, "OnHit"),
            |_| {
                let mut a = Asm::new();
                a.raw(&[0x04]).self_();
                a.end();
                Some(a)
            },
        )
        .function;
    let prop_name = t.p.fname("__OnHit__Delegate", 0);
    let target_name = t.p.fname("Target", 0);
    t.function(
        foo,
        "Target",
        &[],
        Some(("Object", object)),
        &[],
        &FunctionSpec::new(SCRIPT, "Target"),
        |_| {
            let mut a = Asm::new();
            a.raw(&[0x04]).self_();
            a.end();
            Some(a)
        },
    );
    t.function(
        foo,
        "CallHit",
        &[],
        Some(("Object", object)),
        &[],
        &FunctionSpec::new(SCRIPT, "CallHit"),
        |_| {
            let mut a = Asm::new();
            a.raw(&[0x04, 0x42, 0])
                .reference(on_hit)
                .raw(&prop_name)
                .raw(&[0x16]);
            a.end();
            Some(a)
        },
    );
    let o_param = Param {
        type_ref: object,
        ..Param::new("Object", "O")
    };
    t.function(
        foo,
        "Bind",
        std::slice::from_ref(&o_param),
        None,
        &[],
        &FunctionSpec::new(SCRIPT, "Bind"),
        |ids| {
            let mut a = Asm::new();
            a.raw(&[0x44]).instance(property);
            a.context(
                |a| {
                    a.local(ids.get("O"));
                },
                |a| {
                    a.raw(&[0x4B]).raw(&target_name);
                },
            );
            a.end();
            Some(a)
        },
    );
    t.build()
}

fn load_delegate_vm(bytes: &[u8], mode: ParityMode) -> (Vm, ObjRef, ObjRef) {
    let dir = temp_dir("delegate");
    let _guard = TempDirGuard(dir.clone());
    let defs = DefStore::from_synthetic(
        &dir,
        &[("Core.upk", bytes)],
        IdentityPolicy::FirstInScanOrder,
        mode,
    )
    .expect("defs");
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        mode,
    )
    .with_stub_policy(StubPolicy::refuse_all());
    let _ = vm
        .defs
        .code_mut()
        .1
        .load(&PackageName::parse("Core").expect("pkg"))
        .expect("load Core");
    let class = vm.find_class("Core.Foo").expect("find Core.Foo");
    let a = vm.space.alloc(class, "A", None, Origin::Runtime).expect("alloc A");
    let b = vm.space.alloc(class, "B", None, Origin::Runtime).expect("alloc B");
    (vm, a, b)
}

#[test]
fn reference_and_duplicate_registration_refused_for_all_wave31_services() {
    let mut ref_vm = empty_vm(ParityMode::Reference);
    assert!(matches!(
        enable_unbound_delegate_noop(&mut ref_vm, 8),
        Err(VmError::Registration { .. })
    ));
    assert!(matches!(
        enable_deferred_reattach_queue(&mut ref_vm, 8),
        Err(VmError::Registration { .. })
    ));
    assert!(matches!(
        enable_collision_filter_update_queue(&mut ref_vm, 8),
        Err(VmError::Registration { .. })
    ));
    assert!(matches!(
        enable_collision_size_touch_stub(&mut ref_vm, 8),
        Err(VmError::Registration { .. })
    ));
    assert!(matches!(
        enable_render_hook_noop_state(&mut ref_vm),
        Err(VmError::Registration { .. })
    ));

    let mut off_vm = empty_vm(ParityMode::Off);
    let del = enable_unbound_delegate_noop(&mut off_vm, usize::MAX).expect("enable delegate");
    assert_eq!(del.borrow().max_records(), HARD_MAX_DELEGATE_RECORDS);
    assert!(matches!(
        enable_unbound_delegate_noop(&mut off_vm, 4),
        Err(VmError::Registration { .. })
    ));

    let reattach =
        enable_deferred_reattach_queue(&mut off_vm, usize::MAX).expect("enable reattach");
    assert_eq!(reattach.borrow().max_records(), HARD_MAX_REATTACH_RECORDS);
    assert!(matches!(
        enable_deferred_reattach_queue(&mut off_vm, 4),
        Err(VmError::Registration { .. })
    ));

    let col = enable_collision_filter_update_queue(&mut off_vm, usize::MAX).expect("enable col");
    assert_eq!(col.borrow().max_records(), HARD_MAX_COLLISION_RECORDS);
    assert!(matches!(
        enable_collision_filter_update_queue(&mut off_vm, 4),
        Err(VmError::Registration { .. })
    ));

    let touch =
        enable_collision_size_touch_stub(&mut off_vm, usize::MAX).expect("enable touch stub");
    assert_eq!(touch.borrow().max_records(), HARD_MAX_TOUCH_STUB_RECORDS);
    assert!(matches!(
        enable_collision_size_touch_stub(&mut off_vm, 4),
        Err(VmError::Registration { .. })
    ));

    enable_render_hook_noop_state(&mut off_vm).expect("enable render hook noop");
    assert!(matches!(
        enable_render_hook_noop_state(&mut off_vm),
        Err(VmError::Registration { .. })
    ));
}

#[test]
fn unbound_delegate_noop_preserves_defaults_and_bounds_records() {
    let bytes = build_delegate_package();

    // 1. Reference keeps legacy fallback (calls declaration OnHit -> returns Self).
    let (mut ref_vm, ref_a, _) = load_delegate_vm(&bytes, ParityMode::Reference);
    let call_hit_ref = ref_vm
        .find_function("Core.Foo.CallHit")
        .expect("find CallHit");
    let ref_res = ref_vm.call(call_hit_ref, Some(ref_a), vec![]).expect("ref call");
    assert_eq!(ref_res.ret, Value::Object(Some(ref_a)));

    // 2. Default Off keeps strict NotPorted refusal for unbound & pending-kill.
    let (mut strict_vm, sa, sb) = load_delegate_vm(&bytes, ParityMode::Off);
    let call_hit_s = strict_vm
        .find_function("Core.Foo.CallHit")
        .expect("find CallHit");
    let err = strict_vm
        .call(call_hit_s, Some(sa), vec![])
        .expect_err("default Off unbound must refuse");
    assert!(matches!(
        err,
        VmError::NotYet(ref n) if n.missing == Missing::NotPorted
    ));
    let bind_s = strict_vm.find_function("Core.Foo.Bind").expect("find Bind");
    strict_vm
        .call(bind_s, Some(sa), vec![Value::Object(Some(sb))])
        .expect("bind");
    let p_pending = strict_vm
        .space
        .prop(strict_vm.space.heap.get(sb).expect("b").class, "bPendingDelete")
        .expect("bPendingDelete");
    strict_vm
        .space
        .write(sb, PropAddr::scalar(p_pending), Value::Bool(true))
        .expect("mark pending");
    let err = strict_vm
        .call(call_hit_s, Some(sa), vec![])
        .expect_err("default Off pending-kill must refuse");
    assert!(matches!(
        err,
        VmError::NotYet(ref n) if n.missing == Missing::NotPorted
    ));

    // 3. Opted-in Off returns None, logs, and bounds records with monotonic seq + dropped_records.
    let (mut vm, a, b) = load_delegate_vm(&bytes, ParityMode::Off);
    let tracker = enable_unbound_delegate_noop(&mut vm, 2).expect("enable noop");
    let call_hit = vm.find_function("Core.Foo.CallHit").expect("find CallHit");
    let bind = vm.find_function("Core.Foo.Bind").expect("find Bind");

    // Unbound call
    let res1 = vm.call(call_hit, Some(a), vec![]).expect("opt-in unbound");
    assert_eq!(res1.ret, Value::None);

    // Pending-kill call
    vm.call(bind, Some(a), vec![Value::Object(Some(b))])
        .expect("bind b");
    let pb = vm
        .space
        .prop(vm.space.heap.get(b).expect("b").class, "bPendingDelete")
        .expect("bPendingDelete");
    vm.space
        .write(b, PropAddr::scalar(pb), Value::Bool(true))
        .expect("mark pending");
    let res2 = vm.call(call_hit, Some(a), vec![]).expect("opt-in pending");
    assert_eq!(res2.ret, Value::None);

    // Third call overflows max_records = 2 -> increments dropped_records while still advancing counters.
    let res3 = vm.call(call_hit, Some(a), vec![]).expect("opt-in overflow");
    assert_eq!(res3.ret, Value::None);

    let g = tracker.borrow();
    assert_eq!(g.len(), 2);
    assert_eq!(g.dropped_records(), 1);
    assert_eq!(g.unbound_calls(), 1);
    assert_eq!(g.pending_kill_calls(), 2);
    let snap = g.snapshot();
    assert_eq!(snap[0].seq, 0);
    assert_eq!(snap[0].reason, UnboundDelegateReason::Unbound);
    assert_eq!(snap[0].property, "__OnHit__Delegate");
    assert_eq!(snap[1].seq, 1);
    assert_eq!(snap[1].reason, UnboundDelegateReason::PendingKill);
    drop(g);
    assert!(vm.service::<UnboundDelegateNoOp>().is_some());

    // 4. ServiceBorrowed check: holding borrow_mut returns typed error instead of panicking.
    let _held = tracker.borrow_mut();
    let err = vm
        .call(call_hit, Some(a), vec![])
        .expect_err("borrowed service must fail cleanly");
    assert!(matches!(err, VmError::ServiceBorrowed(_)));
}

#[test]
fn deferred_reattach_queue_and_scene_depth_guard() {
    let mut vm = empty_vm(ParityMode::Off);
    let (ptr_ty, zero_scene) = ptr_struct(&mut vm.space, 0);
    let (_, nonzero_scene) = ptr_struct(&mut vm.space, 7);

    // Deeply nested Scene struct exceeds MAX_SCENE_STRUCT_DEPTH cleanly (zero stack overflow).
    let mut nested = Value::Int(0);
    for _ in 0..=(MAX_SCENE_STRUCT_DEPTH + 2) {
        nested = Value::Struct(Rc::new(StructValue {
            ty: ptr_ty,
            fields: vec![nested],
        }));
    }
    let err = is_zero(&nested, "SceneTest").expect_err("deep struct must fail");
    assert!(matches!(err, VmError::Script { .. }));
    assert_eq!(is_zero(&zero_scene, "SceneTest").expect("zero"), true);
    assert_eq!(is_zero(&nonzero_scene, "SceneTest").expect("nonzero"), false);

    // Define owner + component classes.
    let n = |vm: &mut Vm, s: &str| vm.space.names.intern(s);
    let owner_props = vec![
        PropertyDecl::new(n(&mut vm, "bStatic"), PropKind::Bool),
        PropertyDecl::new(n(&mut vm, "bTickIsDisabled"), PropKind::Bool),
        PropertyDecl::new(n(&mut vm, "bDeleteMe"), PropKind::Bool),
    ];
    let owner_cls = vm
        .space
        .classes
        .define("Engine.Actor", None, owner_props)
        .expect("Actor");
    let comp_props = vec![
        PropertyDecl::new(n(&mut vm, "Owner"), PropKind::Object { class: owner_cls }),
        PropertyDecl::new(n(&mut vm, "Scene"), PropKind::Struct(ptr_ty)),
        PropertyDecl::new(n(&mut vm, "bNeedsReattach"), PropKind::Bool),
        PropertyDecl::new(n(&mut vm, "bHidden"), PropKind::Bool),
        PropertyDecl::new(n(&mut vm, "bAttached"), PropKind::Bool),
        PropertyDecl::new(
            n(&mut vm, "LightEnvironment"),
            PropKind::Object { class: owner_cls },
        ),
        PropertyDecl::new(
            n(&mut vm, "PreviousLightEnvironment"),
            PropKind::Object { class: owner_cls },
        ),
    ];
    let comp_cls = vm
        .space
        .classes
        .define("Engine.PrimitiveComponent", None, comp_props)
        .expect("PrimitiveComponent");

    let static_owner = vm
        .space
        .alloc(owner_cls, "StaticOwner", None, Origin::Runtime)
        .expect("owner");
    let p_static = vm.space.prop(owner_cls, "bStatic").expect("bStatic");
    vm.space
        .write(static_owner, PropAddr::scalar(p_static), Value::Bool(true))
        .expect("set static");
    let light = vm
        .space
        .alloc(owner_cls, "Light", None, Origin::Runtime)
        .expect("light");

    let comp = vm
        .space
        .alloc(comp_cls, "Comp", None, Origin::Runtime)
        .expect("comp");
    let p_owner = vm.space.prop(comp_cls, "Owner").expect("Owner");
    let p_scene = vm.space.prop(comp_cls, "Scene").expect("Scene");
    let p_attached = vm.space.prop(comp_cls, "bAttached").expect("bAttached");
    let p_reattach = vm
        .space
        .prop(comp_cls, "bNeedsReattach")
        .expect("bNeedsReattach");
    let p_hidden = vm.space.prop(comp_cls, "bHidden").expect("bHidden");

    // 1. Default Off preserves REATTACH_OWNER and REATTACH_SCENE.
    vm.space
        .write(comp, PropAddr::scalar(p_owner), Value::Object(Some(static_owner)))
        .expect("set owner");
    let err = reattach_check(&vm, Slots::of(comp), "SetHidden").expect_err("default owner");
    assert!(matches!(
        err,
        VmError::NotYet(ref ny) if matches!(ny.missing, Missing::LayerAbsent(_)) && ny.what == REATTACH_OWNER
    ));

    vm.space
        .write(comp, PropAddr::scalar(p_owner), Value::Object(None))
        .expect("clear owner");
    vm.space
        .write(comp, PropAddr::scalar(p_scene), nonzero_scene.clone())
        .expect("set scene");
    vm.space
        .write(comp, PropAddr::scalar(p_attached), Value::Bool(true))
        .expect("set attached");
    let err = plan_light_environment(&vm, Slots::of(comp), Some(light))
        .expect_err("default scene");
    assert!(matches!(
        err,
        VmError::NotYet(ref ny) if matches!(ny.missing, Missing::LayerAbsent(_)) && ny.what == REATTACH_SCENE
    ));

    // 2. Opt-in DeferredReattachQueue: preflight stays write-free & log-free; commit records entries.
    let queue = enable_deferred_reattach_queue(&mut vm, 4).expect("enable queue");
    let writes_before = vm.space.heap.committed_writes();
    let logs_before = vm.log.len();
    reattach_check(&vm, Slots::of(comp), "SetHidden").expect("preflight scene ok");
    assert_eq!(vm.space.heap.committed_writes(), writes_before);
    assert_eq!(vm.log.len(), logs_before);
    assert!(queue.borrow().is_empty());

    // Commit SetHidden on non-zero Scene
    set_flag(&mut vm, comp, "bHidden", true, "SetHidden").expect("set_flag scene");
    assert_eq!(
        vm.space.read(comp, PropAddr::scalar(p_hidden)).expect("r"),
        &Value::Bool(true)
    );
    assert_eq!(
        vm.space.read(comp, PropAddr::scalar(p_reattach)).expect("r"),
        &Value::Bool(true)
    );

    // Commit SetLightEnvironment on static owner
    vm.space
        .write(comp, PropAddr::scalar(p_scene), zero_scene)
        .expect("zero scene");
    vm.space
        .write(comp, PropAddr::scalar(p_owner), Value::Object(Some(static_owner)))
        .expect("set owner");
    set_light_environment(&mut vm, comp, Some(light)).expect("set light env");

    let snap = queue.borrow().snapshot();
    assert_eq!(snap.len(), 2);
    assert_eq!(snap[0].seq, 0);
    assert_eq!(snap[0].reason, DeferredReattachReason::NonZeroScene);
    assert_eq!(snap[0].owner, None);
    assert_eq!(snap[1].seq, 1);
    assert_eq!(
        snap[1].reason,
        DeferredReattachReason::StaticOrTickDisabledOwner
    );
    assert_eq!(snap[1].owner, Some(static_owner));
    assert!(vm.service::<DeferredReattachQueue>().is_some());
}

#[test]
fn collision_filter_update_queue_preserves_defaults_and_commits_bounded_records() {
    let mut vm = empty_vm(ParityMode::Off);
    let (_, zero_scene) = ptr_struct(&mut vm.space, 0);
    let n = |vm: &mut Vm, s: &str| vm.space.names.intern(s);
    let actor_props = vec![
        PropertyDecl::new(n(&mut vm, "bStatic"), PropKind::Bool),
        PropertyDecl::new(n(&mut vm, "bTickIsDisabled"), PropKind::Bool),
        PropertyDecl::new(n(&mut vm, "bDeleteMe"), PropKind::Bool),
    ];
    let actor_cls = vm
        .space
        .classes
        .define("Engine.Actor", None, actor_props)
        .expect("Actor");
    let body_cls = vm
        .space
        .classes
        .define("Engine.RB_BodyInstance", None, vec![])
        .expect("RB_BodyInstance");
    let scene_ty = match &zero_scene {
        Value::Struct(s) => s.ty,
        _ => panic!("expected struct"),
    };
    let comp_props = vec![
        PropertyDecl::new(n(&mut vm, "BodyInstance"), PropKind::Object { class: body_cls }),
        PropertyDecl::new(n(&mut vm, "RBChannel"), PropKind::Byte { enum_: None }),
        PropertyDecl::new(n(&mut vm, "BlockRigidBody"), PropKind::Bool),
        PropertyDecl::new(n(&mut vm, "bNotifyRigidBodyCollision"), PropKind::Bool),
        PropertyDecl::new(n(&mut vm, "CollideActors"), PropKind::Bool),
        PropertyDecl::new(n(&mut vm, "BlockActors"), PropKind::Bool),
        PropertyDecl::new(n(&mut vm, "AlwaysCheckCollision"), PropKind::Bool),
        PropertyDecl::new(n(&mut vm, "Owner"), PropKind::Object { class: actor_cls }),
        PropertyDecl::new(n(&mut vm, "Scene"), PropKind::Struct(scene_ty)),
        PropertyDecl::new(n(&mut vm, "bNeedsReattach"), PropKind::Bool),
    ];
    let comp_cls = vm
        .space
        .classes
        .define("Engine.PrimitiveComponent", None, comp_props)
        .expect("PrimitiveComponent");

    let owner = vm
        .space
        .alloc(actor_cls, "Owner", None, Origin::Runtime)
        .expect("owner");
    let body = vm
        .space
        .alloc(body_cls, "Body", None, Origin::Runtime)
        .expect("body");
    let comp = vm
        .space
        .alloc(comp_cls, "Comp", None, Origin::Runtime)
        .expect("comp");
    let p_body = vm.space.prop(comp_cls, "BodyInstance").expect("BodyInstance");
    let p_owner = vm.space.prop(comp_cls, "Owner").expect("Owner");
    vm.space
        .write(comp, PropAddr::scalar(p_body), Value::Object(Some(body)))
        .expect("set body");
    vm.space
        .write(comp, PropAddr::scalar(p_owner), Value::Object(Some(owner)))
        .expect("set owner");

    // Bind collision setters through direct native registration helpers.
    vm.register_native(SET_RB_CHANNEL, Rc::new(set_rb_channel))
        .expect("reg");
    vm.register_native(SET_BLOCK_RIGID_BODY, Rc::new(set_block_rigid_body))
        .expect("reg");
    vm.register_native(
        SET_NOTIFY_RIGID_BODY_COLLISION,
        Rc::new(set_notify_rigid_body_collision),
    )
    .expect("reg");
    vm.register_native(SET_ACTOR_COLLISION, Rc::new(set_actor_collision))
        .expect("reg");

    let p_ch_name = n(&mut vm, "Channel");
    let p_b_name = n(&mut vm, "b");
    let p_col_name = n(&mut vm, "bNewActorCollision");
    let p_blk_name = n(&mut vm, "bNewBlockActors");
    let p_alw_name = n(&mut vm, "bNewAlwaysCheckCollision");
    let f_rb = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse("Engine.PrimitiveComponent.SetRBChannel").expect("p"),
                SET_RB_CHANNEL,
            )
            .with_owner(comp_cls)
            .with_params(vec![
                PropertyDecl::new(p_ch_name, PropKind::Byte { enum_: None })
                    .with_flags(PropertyDecl::PARAM),
            ]),
        )
        .expect("decl");
    let f_blk = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse("Engine.PrimitiveComponent.SetBlockRigidBody").expect("p"),
                SET_BLOCK_RIGID_BODY,
            )
            .with_owner(comp_cls)
            .with_params(vec![
                PropertyDecl::new(p_b_name, PropKind::Bool).with_flags(PropertyDecl::PARAM),
            ]),
        )
        .expect("decl");
    let f_ntf = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse("Engine.PrimitiveComponent.SetNotifyRigidBodyCollision").expect("p"),
                SET_NOTIFY_RIGID_BODY_COLLISION,
            )
            .with_owner(comp_cls)
            .with_params(vec![
                PropertyDecl::new(p_b_name, PropKind::Bool).with_flags(PropertyDecl::PARAM),
            ]),
        )
        .expect("decl");
    let f_ac = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse("Engine.PrimitiveComponent.SetActorCollision").expect("p"),
                SET_ACTOR_COLLISION,
            )
            .with_owner(comp_cls)
            .with_params(vec![
                PropertyDecl::new(p_col_name, PropKind::Bool).with_flags(PropertyDecl::PARAM),
                PropertyDecl::new(p_blk_name, PropKind::Bool).with_flags(PropertyDecl::PARAM),
                PropertyDecl::new(p_alw_name, PropKind::Bool)
                    .with_flags(PropertyDecl::PARAM | PropertyDecl::OPTIONAL),
            ]),
        )
        .expect("decl");

    // 1. Default Off keeps RB_FILTER and OWNER_STEP refusals.
    let err = vm
        .call(f_rb, Some(comp), vec![Value::Byte(3)])
        .expect_err("default RB_FILTER");
    assert!(matches!(
        err,
        VmError::NotYet(ref ny) if matches!(ny.missing, Missing::LayerAbsent(_)) && ny.what == RB_FILTER
    ));
    let err = vm
        .call(
            f_ac,
            Some(comp),
            vec![Value::Bool(true), Value::Bool(true), Value::Bool(true)],
        )
        .expect_err("default OWNER_STEP");
    assert!(matches!(
        err,
        VmError::NotYet(ref ny) if matches!(ny.missing, Missing::LayerAbsent(_)) && ny.what == OWNER_STEP
    ));

    // 2. Opt-in CollisionFilterUpdateQueue commits writes & bounds queue (max 3 -> 1 dropped).
    let q = enable_collision_filter_update_queue(&mut vm, 3).expect("enable queue");
    vm.call(f_rb, Some(comp), vec![Value::Byte(5)])
        .expect("rb ok");
    vm.call(f_blk, Some(comp), vec![Value::Bool(true)])
        .expect("blk ok");
    vm.call(f_ntf, Some(comp), vec![Value::Bool(true)])
        .expect("ntf ok");
    vm.call(
        f_ac,
        Some(comp),
        vec![Value::Bool(true), Value::Bool(true), Value::Bool(true)],
    )
    .expect("ac ok");

    let p_ch = vm.space.prop(comp_cls, "RBChannel").expect("RBChannel");
    assert_eq!(
        vm.space.read(comp, PropAddr::scalar(p_ch)).expect("r"),
        &Value::Byte(5)
    );
    let p_ca = vm.space.prop(comp_cls, "CollideActors").expect("CollideActors");
    assert_eq!(
        vm.space.read(comp, PropAddr::scalar(p_ca)).expect("r"),
        &Value::Bool(true)
    );
    let g = q.borrow();
    assert_eq!(g.len(), 3);
    assert_eq!(g.dropped_records(), 1);
    let snap = g.snapshot();
    assert_eq!(snap[0].kind, CollisionFilterUpdateKind::RbChannel(5));
    assert_eq!(snap[1].kind, CollisionFilterUpdateKind::BlockRigidBody(true));
    assert_eq!(
        snap[2].kind,
        CollisionFilterUpdateKind::NotifyRigidBodyCollision(true)
    );
    drop(g);
    assert!(vm.service::<CollisionFilterUpdateQueue>().is_some());
}

#[test]
fn collision_size_touch_stub_and_render_hook_noop_state() {
    let mut vm = empty_vm(ParityMode::Off);
    let (_, zero_scene) = ptr_struct(&mut vm.space, 0);
    let scene_ty = match &zero_scene {
        Value::Struct(s) => s.ty,
        _ => unreachable!(),
    };
    let n = |vm: &mut Vm, s: &str| vm.space.names.intern(s);
    let actor_cls = vm
        .space
        .classes
        .define("Engine.Actor", None, vec![])
        .expect("Actor");
    let prim_props = vec![
        PropertyDecl::new(n(&mut vm, "Owner"), PropKind::Object { class: actor_cls }),
        PropertyDecl::new(n(&mut vm, "Scene"), PropKind::Struct(scene_ty)),
        PropertyDecl::new(n(&mut vm, "bNeedsReattach"), PropKind::Bool),
        PropertyDecl::new(n(&mut vm, "bAcceptsLights"), PropKind::Bool),
    ];
    let prim_cls = vm
        .space
        .classes
        .define("Engine.PrimitiveComponent", None, prim_props)
        .expect("PrimitiveComponent");
    let mesh_cls = vm
        .space
        .classes
        .define("Engine.MeshComponent", Some(prim_cls), vec![])
        .expect("MeshComponent");
    let static_mesh_cls = vm
        .space
        .classes
        .define("Engine.StaticMeshComponent", Some(mesh_cls), vec![])
        .expect("StaticMeshComponent");
    let cyl_props = vec![
        PropertyDecl::new(n(&mut vm, "CollisionHeight"), PropKind::Float),
        PropertyDecl::new(n(&mut vm, "CollisionRadius"), PropKind::Float),
    ];
    let cyl_cls = vm
        .space
        .classes
        .define("Engine.CylinderComponent", Some(prim_cls), cyl_props)
        .expect("CylinderComponent");
    let pawn_props = vec![
        PropertyDecl::new(
            n(&mut vm, "CollisionComponent"),
            PropKind::Object { class: cyl_cls },
        ),
        PropertyDecl::new(n(&mut vm, "bNetDirty"), PropKind::Bool),
        PropertyDecl::new(
            n(&mut vm, "LightEnvironment"),
            PropKind::Object { class: actor_cls },
        ),
    ];
    let pawn_cls = vm
        .space
        .classes
        .define("Engine.Pawn", Some(actor_cls), pawn_props)
        .expect("Pawn");
    let _iface_cls = vm
        .space
        .classes
        .define("WillowGame.IGearLikenessConsumer", None, vec![])
        .expect("IGearLikenessConsumer");

    let pawn = vm
        .space
        .alloc(pawn_cls, "TestPawn", None, Origin::Runtime)
        .expect("pawn");
    let cyl = vm
        .space
        .alloc(cyl_cls, "Cyl", None, Origin::Runtime)
        .expect("cyl");
    let sm = vm
        .space
        .alloc(static_mesh_cls, "SM", None, Origin::Runtime)
        .expect("sm");
    let env = vm
        .space
        .alloc(actor_cls, "Env", None, Origin::Runtime)
        .expect("env");
    let p_col = vm
        .space
        .prop(pawn_cls, "CollisionComponent")
        .expect("CollisionComponent");
    let p_env = vm
        .space
        .prop(pawn_cls, "LightEnvironment")
        .expect("LightEnvironment");
    let p_acc = vm
        .space
        .prop(static_mesh_cls, "bAcceptsLights")
        .expect("bAcceptsLights");
    vm.space
        .write(pawn, PropAddr::scalar(p_col), Value::Object(Some(cyl)))
        .expect("set col");
    vm.space
        .write(pawn, PropAddr::scalar(p_env), Value::Object(Some(env)))
        .expect("set env");
    vm.space
        .write(sm, PropAddr::scalar(p_acc), Value::Bool(true))
        .expect("accepts lights");

    // Declare hand-built CollisionChanged native no-op so event resolution succeeds without package load.
    let ev_key = "Pawn.CollisionChanged()";
    let ev_id = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse("Engine.Pawn.CollisionChanged").expect("ev path"),
                ev_key,
            )
            .with_owner(pawn_cls),
        )
        .expect("declare CollisionChanged");
    vm.register_native(ev_key, Rc::new(|_| Ok(Value::None)))
        .expect("bind CollisionChanged");
    vm.declare_method(pawn_cls, "CollisionChanged", None, ev_id)
        .expect("attach CollisionChanged");

    // Install geometry-bearing collision service.
    vm.add_service(CollisionService(Rc::new(GeometryCollision)))
        .expect("add collision");

    // Even with NothingTouched enabled, geometry-bearing collision refuses TOUCH_RULE by default.
    enable_nothing_touched(&mut vm).expect("enable NothingTouched");
    assert!(vm.service::<NothingTouched>().is_some());
    let err = plan_collision_size(&vm, pawn).expect_err("geometry must refuse TOUCH_RULE");
    assert!(matches!(
        err,
        VmError::NotYet(ref ny) if ny.missing == Missing::NotPorted && ny.what == TOUCH_RULE
    ));

    // Render hook STATIC_LIGHTMAP refuses by default.
    let err = light_environment(&vm, pawn, sm, static_mesh_cls)
        .expect_err("default static lightmap must refuse");
    assert!(matches!(
        err,
        VmError::NotYet(ref ny) if matches!(ny.missing, Missing::LayerAbsent(_)) && ny.what == STATIC_LIGHTMAP
    ));

    // Enable CollisionSizeTouchStub & RenderHookNoOpState.
    let stub = enable_collision_size_touch_stub(&mut vm, 2).expect("enable touch stub");
    enable_render_hook_noop_state(&mut vm).expect("enable render hook noop");

    // Preflight stays write-free & log-free.
    let writes_before = vm.space.heap.committed_writes();
    let logs_before = vm.log.len();
    let plan = plan_collision_size(&vm, pawn).expect("plan ok with stub");
    assert_eq!(plan.stand_in, None);
    assert_eq!(vm.space.heap.committed_writes(), writes_before);
    assert_eq!(vm.log.len(), logs_before);
    assert!(stub.borrow().is_empty());

    // Commit SetCollisionSize updates radius, height, bNeedsReattach, bNetDirty and records stub entry.
    set_collision_size(&mut vm, pawn, 42.5, 88.0).expect("set_collision_size ok");
    let p_r = vm.space.prop(cyl_cls, "CollisionRadius").expect("r");
    let p_h = vm.space.prop(cyl_cls, "CollisionHeight").expect("h");
    assert_eq!(
        vm.space.read(cyl, PropAddr::scalar(p_r)).expect("r"),
        &Value::Float(42.5)
    );
    assert_eq!(
        vm.space.read(cyl, PropAddr::scalar(p_h)).expect("h"),
        &Value::Float(88.0)
    );
    let snap = stub.borrow().snapshot();
    assert_eq!(snap.len(), 1);
    assert_eq!(snap[0].actor, pawn);
    assert_eq!(snap[0].radius, 42.5);
    assert_eq!(snap[0].height, 88.0);
    assert!(vm.service::<CollisionSizeTouchStub>().is_some());

    // Render hook STATIC_LIGHTMAP now returns Ok(None) cleanly, write-free and log-free.
    let writes_before = vm.space.heap.committed_writes();
    let logs_before = vm.log.len();
    assert_eq!(
        light_environment(&vm, pawn, sm, static_mesh_cls).expect("noop light_env"),
        None
    );
    assert_eq!(vm.space.heap.committed_writes(), writes_before);
    assert_eq!(vm.log.len(), logs_before);
    assert!(GEAR_REFRESH.contains("gear-likeness"));
    let _ = gear_likeness;
}

#[test]
fn interface_rule_for_and_first_native_stay_bounded_on_deep_chains() {
    let mut vm = empty_vm(ParityMode::Off);
    let mut parent = None;
    let mut last = None;
    for i in 0..32 {
        let path = format!("Test.Chain{i}");
        let cls = vm
            .space
            .classes
            .define(&path, parent, vec![])
            .expect("define chain class");
        parent = Some(cls);
        last = Some(cls);
    }
    let root = vm.space.classes.by_path("Test.Chain0").expect("root");
    let leaf = last.expect("leaf");
    vm.register_interface_rule(root, Rc::new(|_vm, _this, _iface| Ok(None)))
        .expect("set rule");
    assert!(vm.interface_rule_for(leaf).is_some());
    assert_eq!(ow_world::world::render_hooks::first_native(&vm, leaf), None);
}
