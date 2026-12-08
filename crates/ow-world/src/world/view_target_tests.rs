//! Synthetic unit tests for `view_target.rs` (`ParityMode::Off` and `ParityMode::Reference`).
//! AI-assisted (Antigravity / Gemini 4 Neon).

use std::rc::Rc;

use ow_attr::AttributeSystem;
use ow_balance::types::{AwesomeLevel, BalanceSnapshot, ExpLevel, GameStage, LevelCapUpgrades, OpLevel, PlayerCount, Playthrough};
use ow_core::{Missing, ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ClassId, FuncId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::{StructValue, Value};
use ow_package::store::PackageStore;
use ow_vm::api::{FunctionDecl, Vm};
use ow_vm::error::VmError;

use crate::pools::Counters;
use crate::world::view_target::{
    CAMERA_SET_VIEW_TARGET_KEY, ENGINE_PACKAGE, GET_VIEW_TARGET_KEY, SET_VIEW_TARGET_KEY, WILLOW_PACKAGE,
    WILLOW_SET_VIEW_TARGET_KEY, exec_set_view_target,
};
use crate::world::{BalanceState, World};

struct Fx {
    world: World,
    object_cls: ClassId,
    actor_cls: ClassId,
    pri_cls: ClassId,
    pawn_cls: ClassId,
    pc_cls: ClassId,
    wpc_cls: ClassId,
    cam_cls: ClassId,
    tview_struct: StructId,
    params_struct: StructId,
    f_pc_set: FuncId,
    f_wpc_set: FuncId,
    f_pc_get: FuncId,
    f_cam_set: FuncId,
}

fn decl(vm: &mut Vm, name: &str, kind: PropKind) -> PropertyDecl {
    PropertyDecl::new(vm.space.names.intern(name), kind)
}

fn def_class(vm: &mut Vm, path: &str, parent: Option<ClassId>, props: Vec<(&str, PropKind)>) -> ClassId {
    let decls: Vec<PropertyDecl> = props.into_iter().map(|(n, k)| decl(vm, n, k)).collect();
    vm.space.classes.define(path, parent, decls).unwrap()
}

fn def_struct(vm: &mut Vm, path: &str, props: Vec<(&str, PropKind)>) -> StructId {
    let decls: Vec<PropertyDecl> = props.into_iter().map(|(n, k)| decl(vm, n, k)).collect();
    vm.space.classes.define_struct(path, None, decls).unwrap()
}

fn build_fx(mode: ParityMode) -> Fx {
    let defs = DefStore::new(PackageStore::new_empty(), IdentityPolicy::FirstInScanOrder, mode);
    let attrs = AttributeSystem::standard().unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(attrs), mode);
    let object_cls = def_class(&mut vm, "Core.Object", None, vec![]);
    let actor_cls = def_class(&mut vm, "Engine.Actor", Some(object_cls), vec![("bDeleteMe", PropKind::Bool)]);
    let snap = BalanceSnapshot::new(
        Playthrough::NORMAL,
        OpLevel::new(0).unwrap(),
        PlayerCount::SINGLE,
        ExpLevel::new(1),
        GameStage(1),
        AwesomeLevel::new(0),
        LevelCapUpgrades::ALL,
    )
    .unwrap();
    let mut world = World::new(vm, BalanceState::new(snap), &[]).unwrap();
    let vm = &mut world.vm;

    let pri_cls = def_class(vm, "Engine.PlayerReplicationInfo", Some(actor_cls), vec![]);
    let obj_prop = PropKind::Object { class: object_cls };
    let pri_prop = PropKind::Object { class: pri_cls };
    let pawn_cls = def_class(vm, "Engine.Pawn", Some(actor_cls), vec![("PlayerReplicationInfo", pri_prop.clone())]);

    let tview_struct =
        def_struct(vm, "Engine.Camera.TViewTarget", vec![("Target", obj_prop.clone()), ("PRI", pri_prop.clone())]);
    let params_struct =
        def_struct(vm, "Engine.Camera.ViewTargetTransitionParams", vec![("BlendTime", PropKind::Float)]);

    let cam_cls = def_class(
        vm,
        "Engine.Camera",
        Some(actor_cls),
        vec![("PCOwner", obj_prop.clone()), ("ViewTarget", PropKind::Struct(tview_struct))],
    );
    let pc_cls = def_class(
        vm,
        "Engine.PlayerController",
        Some(actor_cls),
        vec![
            ("ViewTarget", obj_prop),
            ("RealViewTarget", pri_prop),
            ("PlayerCamera", PropKind::Object { class: cam_cls }),
        ],
    );
    let wpc_cls = def_class(vm, "WillowGame.WillowPlayerController", Some(pc_cls), vec![]);

    let reg = |vm: &mut Vm, owner: ClassId, path: &str, key: &str, params: Vec<(&str, PropKind)>| {
        let pdecls: Vec<PropertyDecl> = params.into_iter().map(|(n, k)| decl(vm, n, k)).collect();
        let f = FunctionDecl::native(ObjectPath::parse(path).unwrap(), key)
            .with_owner(owner)
            .with_params(pdecls);
        vm.declare_function(f).unwrap()
    };
    let vt_params = || {
        vec![
            ("NewViewTarget", PropKind::Object { class: actor_cls }),
            ("TransitionParams", PropKind::Struct(params_struct)),
        ]
    };
    let f_pc_set = reg(vm, pc_cls, "Engine.PlayerController.SetViewTarget", SET_VIEW_TARGET_KEY, vt_params());
    let f_wpc_set =
        reg(vm, wpc_cls, "WillowGame.WillowPlayerController.SetViewTarget", WILLOW_SET_VIEW_TARGET_KEY, vt_params());
    let f_pc_get = reg(vm, pc_cls, "Engine.PlayerController.GetViewTarget", GET_VIEW_TARGET_KEY, vec![]);
    let f_cam_set = reg(vm, cam_cls, "Engine.Camera.SetViewTarget", CAMERA_SET_VIEW_TARGET_KEY, vt_params());

    Fx {
        world,
        object_cls,
        actor_cls,
        pri_cls,
        pawn_cls,
        pc_cls,
        wpc_cls,
        cam_cls,
        tview_struct,
        params_struct,
        f_pc_set,
        f_wpc_set,
        f_pc_get,
        f_cam_set,
    }
}

impl Fx {
    fn inst(&mut self, class: ClassId, name: &str) -> ObjRef {
        self.world.vm.instantiate(class, name).unwrap()
    }

    fn set(&mut self, o: ObjRef, name: &str, v: Value) {
        let cls = self.world.vm.space.heap.get(o).unwrap().class;
        let p = self.world.vm.space.prop(cls, name).unwrap();
        self.world.vm.space.write(o, PropAddr::scalar(p), v).unwrap();
    }

    fn get(&self, o: ObjRef, name: &str) -> Value {
        let cls = self.world.vm.space.heap.get(o).unwrap().class;
        let p = self.world.vm.space.prop(cls, name).unwrap();
        self.world.vm.space.read(o, PropAddr::scalar(p)).unwrap().clone()
    }

    fn default_params(&self) -> Value {
        Value::Struct(Rc::new(StructValue { ty: self.params_struct, fields: vec![Value::Float(0.0)] }))
    }

    fn default_tview(&self) -> Value {
        Value::Struct(Rc::new(StructValue {
            ty: self.tview_struct,
            fields: vec![Value::Object(None), Value::Object(None)],
        }))
    }
}

#[test]
fn set_view_target_updates_pc_real_view_target_and_camera_in_off() {
    let mut fx = build_fx(ParityMode::Off);
    let pc = fx.inst(fx.wpc_cls, "WPC_0");
    let cam = fx.inst(fx.cam_cls, "Cam_0");
    let pawn = fx.inst(fx.pawn_cls, "Pawn_0");
    let pri = fx.inst(fx.pri_cls, "PRI_0");
    fx.set(cam, "PCOwner", Value::Object(Some(pc)));
    fx.set(cam, "ViewTarget", fx.default_tview());
    fx.set(pc, "PlayerCamera", Value::Object(Some(cam)));
    fx.set(pawn, "PlayerReplicationInfo", Value::Object(Some(pri)));

    let params = fx.default_params();
    fx.world.vm.call(fx.f_wpc_set, Some(pc), vec![Value::Object(Some(pawn)), params.clone()]).unwrap();
    assert_eq!(fx.get(pc, "ViewTarget"), Value::Object(Some(pawn)));
    assert_eq!(fx.get(pc, "RealViewTarget"), Value::Object(Some(pri)));
    let cam_vt = fx.get(cam, "ViewTarget");
    let fields = &cam_vt.as_struct().unwrap().fields;
    assert_eq!(fields[0], Value::Object(Some(pawn)));
    assert_eq!(fields[1], Value::Object(Some(pri)));

    assert_eq!(
        fx.world.vm.call(fx.f_pc_get, Some(pc), vec![]).unwrap().ret,
        Value::Object(Some(pawn))
    );

    // None falls back to self and clears RealViewTarget to None.
    fx.world.vm.call(fx.f_pc_set, Some(pc), vec![Value::Object(None), params.clone()]).unwrap();
    assert_eq!(fx.get(pc, "ViewTarget"), Value::Object(Some(pc)));
    assert_eq!(fx.get(pc, "RealViewTarget"), Value::Object(None));
    let cam_vt = fx.get(cam, "ViewTarget");
    assert_eq!(cam_vt.as_struct().unwrap().fields[0], Value::Object(Some(pc)));
    assert_eq!(cam_vt.as_struct().unwrap().fields[1], Value::Object(None));

    // Destroyed target (bDeleteMe or heap.destroyed) falls back to self cleanly.
    fx.set(pawn, "bDeleteMe", Value::Bool(true));
    fx.world.vm.call(fx.f_pc_set, Some(pc), vec![Value::Object(Some(pawn)), params.clone()]).unwrap();
    assert_eq!(fx.get(pc, "ViewTarget"), Value::Object(Some(pc)));

    let pawn2 = fx.inst(fx.pawn_cls, "Pawn_1");
    fx.world.vm.space.heap.get_mut(pawn2).unwrap().destroyed = true;
    fx.world.vm.call(fx.f_pc_set, Some(pc), vec![Value::Object(Some(pawn2)), params]).unwrap();
    assert_eq!(fx.get(pc, "ViewTarget"), Value::Object(Some(pc)));
}

#[test]
fn camera_set_view_target_updates_struct_and_falls_back_to_pc_owner() {
    let mut fx = build_fx(ParityMode::Off);
    let pc = fx.inst(fx.pc_cls, "PC_0");
    let cam = fx.inst(fx.cam_cls, "Cam_0");
    let pawn = fx.inst(fx.pawn_cls, "Pawn_0");
    let pri = fx.inst(fx.pri_cls, "PRI_0");
    fx.set(cam, "PCOwner", Value::Object(Some(pc)));
    fx.set(cam, "ViewTarget", fx.default_tview());
    fx.set(pawn, "PlayerReplicationInfo", Value::Object(Some(pri)));

    let params = fx.default_params();
    fx.world.vm.call(fx.f_cam_set, Some(cam), vec![Value::Object(Some(pawn)), params.clone()]).unwrap();
    let cam_vt = fx.get(cam, "ViewTarget");
    assert_eq!(cam_vt.as_struct().unwrap().fields[0], Value::Object(Some(pawn)));
    assert_eq!(cam_vt.as_struct().unwrap().fields[1], Value::Object(Some(pri)));

    fx.world.vm.call(fx.f_cam_set, Some(cam), vec![Value::Object(None), params]).unwrap();
    let cam_vt = fx.get(cam, "ViewTarget");
    assert_eq!(cam_vt.as_struct().unwrap().fields[0], Value::Object(Some(pc)));
    assert_eq!(cam_vt.as_struct().unwrap().fields[1], Value::Object(None));
}

#[test]
fn set_view_target_rejects_bad_receivers_and_targets_write_free() {
    let mut fx = build_fx(ParityMode::Off);
    let pc = fx.inst(fx.pc_cls, "PC_0");
    let actor = fx.inst(fx.actor_cls, "Actor_0");
    let non_actor = fx.inst(fx.object_cls, "Obj_0");
    let params = fx.default_params();

    let before = Counters::read(&fx.world.vm);
    let err = fx.world.vm.call(fx.f_pc_set, None, vec![Value::Object(Some(actor)), params.clone()]).unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "{err:?}");
    assert_eq!(Counters::read(&fx.world.vm), before);

    let err = fx
        .world
        .vm
        .call(fx.f_pc_set, Some(actor), vec![Value::Object(Some(actor)), params.clone()])
        .unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "{err:?}");
    assert_eq!(Counters::read(&fx.world.vm), before);

    let err = fx
        .world
        .vm
        .call(fx.f_pc_set, Some(pc), vec![Value::Object(Some(non_actor)), params.clone()])
        .unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "{err:?}");
    assert_eq!(Counters::read(&fx.world.vm), before);

    fx.world.vm.space.heap.get_mut(pc).unwrap().destroyed = true;
    let err = fx.world.vm.call(fx.f_pc_set, Some(pc), vec![Value::Object(Some(actor)), params]).unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "{err:?}");
    assert_eq!(Counters::read(&fx.world.vm), before);
}

#[test]
fn reference_mode_leaves_view_target_unbound_and_refuses_write_free() {
    let mut fx = build_fx(ParityMode::Reference);
    assert!(!fx.world.vm.is_bound_in(ENGINE_PACKAGE, SET_VIEW_TARGET_KEY));
    assert!(!fx.world.vm.is_bound_in(WILLOW_PACKAGE, WILLOW_SET_VIEW_TARGET_KEY));
    assert!(!fx.world.vm.is_bound_in(ENGINE_PACKAGE, GET_VIEW_TARGET_KEY));
    assert!(!fx.world.vm.is_bound_in(ENGINE_PACKAGE, CAMERA_SET_VIEW_TARGET_KEY));

    let pc = fx.inst(fx.pc_cls, "PC_Ref");
    let pawn = fx.inst(fx.pawn_cls, "Pawn_Ref");
    let before = Counters::read(&fx.world.vm);
    let err = exec_set_view_target(&mut fx.world.vm, Some(pc), Some(pawn)).unwrap_err();
    let VmError::NotYet(ny) = err else {
        panic!("expected NotYet under Reference, got {err:?}");
    };
    assert_eq!(ny.missing, Missing::NotPorted);
    assert_eq!(Counters::read(&fx.world.vm), before, "Reference refusal must be write-free");
    assert_eq!(fx.get(pc, "ViewTarget"), Value::Object(None));

    // Even if directly registered under Reference, the thunk must refuse with NotYet before arg validation.
    fx.world
        .vm
        .register_native_in(ENGINE_PACKAGE, SET_VIEW_TARGET_KEY, Rc::new(super::set_view_target))
        .unwrap();
    let err = fx.world.vm.call(fx.f_pc_set, Some(pc), vec![Value::Int(42)]).unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref ny) if ny.missing == Missing::NotPorted), "{err:?}");
    assert_eq!(Counters::read(&fx.world.vm), before, "Reference thunk refusal must be write-free");
}

#[test]
fn set_view_target_skips_short_camera_without_error_or_partial_mutation() {
    let mut fx = build_fx(ParityMode::Off);
    let pc = fx.inst(fx.pc_cls, "PC_ShortCam");
    let cam = fx.inst(fx.cam_cls, "Cam_Short");
    let pawn = fx.inst(fx.pawn_cls, "Pawn_ShortCam");
    fx.set(pc, "PlayerCamera", Value::Object(Some(cam)));
    // Truncate camera slots so `cam` is short / non-resident.
    fx.world.vm.space.heap.get_mut(cam).unwrap().slots.clear();

    let resolved = exec_set_view_target(&mut fx.world.vm, Some(pc), Some(pawn)).unwrap();
    assert_eq!(resolved, pawn);
    assert_eq!(fx.get(pc, "ViewTarget"), Value::Object(Some(pawn)));
    assert_eq!(fx.world.vm.space.heap.get(cam).unwrap().slots.len(), 0);
}
