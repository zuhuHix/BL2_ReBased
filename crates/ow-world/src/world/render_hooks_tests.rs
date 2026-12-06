//! Synthetic unit tests for `NATIVE_SKEL_BOUNDS_AND_RENDER_HOOKS_GAPS.md` section 2 (`render_hooks.rs`):
//! complete 21-class `Pawn.IsPlayerPawn` census, complete 7-class `PlayerController.UsingFirstPersonCamera` census,
//! hook 3 `StaticMeshComponent` `LayerAbsent` reclassification, and `ParityMode::Reference` preservation.
//! AI-assisted (Antigravity).

use std::rc::Rc;

use ow_attr::AttributeSystem;
use ow_core::notyet::Missing;
use ow_core::ParityMode;
use ow_defs::DefStore;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_vm::api::Vm;
use ow_vm::error::VmError;

use super::*;

struct Fx {
    vm: Vm,
    object: ClassId,
    actor: ClassId,
    pawn: ClassId,
    player_pawn: ClassId,
    controller: ClassId,
    player_controller: ClassId,
    willow_pc: ClassId,
    camera: ClassId,
    player: ClassId,
    local_player: ClassId,
    primitive: ClassId,
    static_mesh: ClassId,
    scene: StructId,
}

fn decl(vm: &mut Vm, name: &str, kind: PropKind) -> PropertyDecl {
    PropertyDecl::new(vm.space.names.intern(name), kind)
}

fn def(vm: &mut Vm, path: &str, sup: Option<ClassId>, props: Vec<PropertyDecl>, native: bool) -> ClassId {
    let c = vm.space.classes.define(path, sup, props).unwrap();
    if native {
        vm.space.classes.mark_native(c).unwrap();
    }
    c
}

fn fx() -> Fx {
    let mut space = ObjectSpace::new();
    let object = space.classes.define("Core.Object", None, vec![]).unwrap();
    let mut vm = Vm::new(space, DefStore::new_empty(), Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let o = PropKind::Object { class: object };
    let scene_fields = vec![decl(&mut vm, "Dummy", PropKind::Int)];
    let scene = vm.space.classes.define_struct("Engine.ActorComponent.Pointer", None, scene_fields).unwrap();

    let actor_props = vec![
        decl(&mut vm, "bStatic", PropKind::Bool),
        decl(&mut vm, "bTickIsDisabled", PropKind::Bool),
        decl(&mut vm, "bDeleteMe", PropKind::Bool),
        decl(&mut vm, "LightEnvironment", o.clone()),
    ];
    let actor = def(&mut vm, "Engine.Actor", Some(object), actor_props, true);
    let pawn_props = vec![decl(&mut vm, "Controller", o.clone())];
    let pawn = def(&mut vm, "Engine.Pawn", Some(actor), pawn_props, true);
    let player_pawn = def(&mut vm, "WillowGame.WillowPlayerPawn", Some(pawn), vec![], true);

    let ctrl_props = vec![decl(&mut vm, "bIsPlayer", PropKind::Bool)];
    let controller = def(&mut vm, "Engine.Controller", Some(actor), ctrl_props, true);
    let pc_props = vec![decl(&mut vm, "PlayerCamera", o.clone()), decl(&mut vm, "Player", o.clone())];
    let player_controller = def(&mut vm, "Engine.PlayerController", Some(controller), pc_props, true);
    let wpc_props = vec![
        decl(&mut vm, "bBehindView", PropKind::Bool),
        decl(&mut vm, "bViewingThirdPersonMenu", PropKind::Bool),
    ];
    let willow_pc = def(&mut vm, "WillowGame.WillowPlayerController", Some(player_controller), wpc_props, true);

    let cam_props = vec![decl(&mut vm, "CameraStyle", PropKind::Name)];
    let camera = def(&mut vm, "Engine.Camera", Some(actor), cam_props, true);
    let player = def(&mut vm, "Engine.Player", Some(object), vec![], true);
    let local_player = def(&mut vm, "Engine.LocalPlayer", Some(player), vec![], true);

    let prim_props = vec![
        decl(&mut vm, "Owner", o.clone()),
        decl(&mut vm, "Scene", PropKind::Struct(scene)),
        decl(&mut vm, "bOwnerNoSee", PropKind::Bool),
        decl(&mut vm, "bNeedsReattach", PropKind::Bool),
        decl(&mut vm, "bNeedsUpdateTransform", PropKind::Bool),
        decl(&mut vm, "bAcceptsLights", PropKind::Bool),
    ];
    let primitive = def(&mut vm, "Engine.PrimitiveComponent", Some(object), prim_props, true);
    let mesh = def(&mut vm, "Engine.MeshComponent", Some(primitive), vec![], true);
    let static_mesh = def(&mut vm, "Engine.StaticMeshComponent", Some(mesh), vec![], true);

    Fx {
        vm,
        object,
        actor,
        pawn,
        player_pawn,
        controller,
        player_controller,
        willow_pc,
        camera,
        player,
        local_player,
        primitive,
        static_mesh,
        scene,
    }
}

impl Fx {
    fn make(&mut self, c: ClassId, name: &str) -> ObjRef {
        self.vm.space.alloc(c, name, None, Origin::Runtime).unwrap()
    }

    fn set(&mut self, o: ObjRef, name: &str, v: Value) {
        let c = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(c, name).unwrap();
        self.vm.space.write(o, PropAddr::scalar(p), v).unwrap();
    }

    fn prim_template(&mut self) -> ObjRef {
        let t = self.make(self.primitive, "PrimTpl");
        let s = self.scene;
        self.set(t, "Scene", Value::structure(s, vec![Value::Int(0)]));
        t
    }
}

/// Section 3.2.1 (`PAWN_TEST` / `PAWN_UNLISTED` closed): all cooked `Pawn` subclasses (`WillowVehicle`, `SVehicle`,
/// `DeployableTurretActor`, `Scout`, `GamePawn`) follow `Controller != None && Controller.bIsPlayer`;
/// `WillowPlayerPawn` returns `true` even with `Controller == None`; non-`Pawn` `Actor` returns `false`.
#[test]
fn is_player_pawn_covers_all_pawn_subclasses_without_unlisted_refusal() {
    let mut x = fx();
    let game_pawn = def(&mut x.vm, "GameFramework.GamePawn", Some(x.pawn), vec![], true);
    let scout = def(&mut x.vm, "Engine.Scout", Some(x.pawn), vec![], true);
    let vehicle = def(&mut x.vm, "Engine.Vehicle", Some(x.pawn), vec![], true);
    let svehicle = def(&mut x.vm, "Engine.SVehicle", Some(vehicle), vec![], true);
    let willow_veh = def(&mut x.vm, "WillowGame.WillowVehicle", Some(svehicle), vec![], true);
    let turret = def(&mut x.vm, "WillowGame.DeployableTurretActor", Some(x.pawn), vec![], true);

    let player_ctrl = x.make(x.controller, "PlayerCtrl");
    x.set(player_ctrl, "bIsPlayer", Value::Bool(true));
    let ai_ctrl = x.make(x.controller, "AICtrl");
    x.set(ai_ctrl, "bIsPlayer", Value::Bool(false));

    for (cls, label) in [
        (willow_veh, "WillowVehicle"),
        (svehicle, "SVehicle"),
        (turret, "DeployableTurretActor"),
        (scout, "Scout"),
        (game_pawn, "GamePawn"),
    ] {
        let p = x.make(cls, label);
        assert!(!is_player_pawn(&x.vm, p).unwrap(), "{label} with Controller == None -> false");
        x.set(p, "Controller", Value::Object(Some(ai_ctrl)));
        assert!(!is_player_pawn(&x.vm, p).unwrap(), "{label} with bIsPlayer == false -> false");
        x.set(p, "Controller", Value::Object(Some(player_ctrl)));
        assert!(is_player_pawn(&x.vm, p).unwrap(), "{label} with bIsPlayer == true -> true");
    }

    let maya = x.make(x.player_pawn, "Maya");
    assert!(is_player_pawn(&x.vm, maya).unwrap(), "WillowPlayerPawn with Controller == None -> true");

    let plain_actor = x.make(x.actor, "Crate");
    assert!(!is_player_pawn(&x.vm, plain_actor).unwrap(), "non-Pawn Actor -> false");
}

/// Section 3.2.2 (`CAMERA_TEST` closed): `GearboxPlayerController`, `Engine.PlayerController`,
/// `DebugCameraController`, and `Admin` evaluate `(PlayerCamera == None || CameraStyle == 'FirstPerson') && Player !=
/// None && Player.IsA(LocalPlayer)`; `WillowPendingLevelPlayerController` (script subclass of
/// `WillowPlayerController`) uses `!bBehindView && !bViewingThirdPersonMenu`.
#[test]
fn using_first_person_camera_covers_all_seven_player_controller_classes() {
    let mut x = fx();
    let gbx_pc = def(&mut x.vm, "GearboxFramework.GearboxPlayerController", Some(x.player_controller), vec![], true);
    let debug_pc = def(&mut x.vm, "Engine.DebugCameraController", Some(x.player_controller), vec![], true);
    let admin_pc = def(&mut x.vm, "Engine.Admin", Some(x.player_controller), vec![], false);
    let pending_wpc = def(&mut x.vm, "WillowGame.WillowPendingLevelPlayerController", Some(x.willow_pc), vec![], false);

    let pawn = x.make(x.player_pawn, "Maya");
    let tpl = x.prim_template();
    let lp = x.make(x.local_player, "LocalPlayer0");
    let net_player = x.make(x.player, "NetPlayer0");
    let cam = x.make(x.camera, "Cam0");
    let fp = x.vm.space.names.intern("FirstPerson");
    let tp = x.vm.space.names.intern("ThirdPerson");

    for (cls, label) in [
        (gbx_pc, "GearboxPlayerController"),
        (x.player_controller, "Engine.PlayerController"),
        (debug_pc, "DebugCameraController"),
        (admin_pc, "Admin"),
    ] {
        let pc = x.make(cls, label);
        x.set(pawn, "Controller", Value::Object(Some(pc)));

        // Player == None -> Fail -> hook 2 returns false.
        assert!(!owner_no_see(&x.vm, pawn, tpl, x.primitive).unwrap(), "{label} Player == None");
        // Player is base Engine.Player (not LocalPlayer) -> Fail.
        x.set(pc, "Player", Value::Object(Some(net_player)));
        assert!(!owner_no_see(&x.vm, pawn, tpl, x.primitive).unwrap(), "{label} non-LocalPlayer");
        // Player is LocalPlayer and PlayerCamera == None -> Pass -> hook 2 returns true.
        x.set(pc, "Player", Value::Object(Some(lp)));
        assert!(owner_no_see(&x.vm, pawn, tpl, x.primitive).unwrap(), "{label} PlayerCamera == None + LocalPlayer");
        // PlayerCamera.CameraStyle == 'FirstPerson' + LocalPlayer -> Pass.
        x.set(cam, "CameraStyle", Value::Name(fp));
        x.set(pc, "PlayerCamera", Value::Object(Some(cam)));
        assert!(owner_no_see(&x.vm, pawn, tpl, x.primitive).unwrap(), "{label} FirstPerson + LocalPlayer");
        // PlayerCamera.CameraStyle == 'ThirdPerson' -> Fail.
        x.set(cam, "CameraStyle", Value::Name(tp));
        assert!(!owner_no_see(&x.vm, pawn, tpl, x.primitive).unwrap(), "{label} ThirdPerson");
    }

    // WillowPendingLevelPlayerController (script subclass of WillowPlayerController): !bBehindView && !bViewingThirdPersonMenu.
    let ppc = x.make(pending_wpc, "PendingWPC");
    x.set(pawn, "Controller", Value::Object(Some(ppc)));
    assert!(owner_no_see(&x.vm, pawn, tpl, x.primitive).unwrap(), "PendingWPC both flags clear -> Pass");
    x.set(ppc, "bBehindView", Value::Bool(true));
    assert!(!owner_no_see(&x.vm, pawn, tpl, x.primitive).unwrap(), "PendingWPC bBehindView -> Fail");
    x.set(ppc, "bBehindView", Value::Bool(false));
    x.set(ppc, "bViewingThirdPersonMenu", Value::Bool(true));
    assert!(!owner_no_see(&x.vm, pawn, tpl, x.primitive).unwrap(), "PendingWPC bViewingThirdPersonMenu -> Fail");
}

/// Section 3.2.3 (`STATIC_LIGHTMAP` reclassified to `LayerAbsent`): a made `StaticMeshComponent` with
/// `bAcceptsLights == true` refuses with `Missing::LayerAbsent("a static mesh component's LOD lightmap data")`.
#[test]
fn static_mesh_light_environment_refuses_layer_absent() {
    let mut x = fx();
    let pawn = x.make(x.player_pawn, "Maya");
    let light = x.make(x.object, "LightEnv");
    x.set(pawn, "LightEnvironment", Value::Object(Some(light)));
    let tpl = x.make(x.static_mesh, "StaticTpl");
    x.set(tpl, "bAcceptsLights", Value::Bool(true));
    match light_environment(&x.vm, pawn, tpl, x.static_mesh).unwrap_err() {
        VmError::NotYet(n) => {
            assert_eq!(
                (n.missing, n.what.as_ref(), n.record),
                (Missing::LayerAbsent(STATIC_LIGHTMAP_LAYER), STATIC_LIGHTMAP, GAPS_RECORD)
            );
        }
        other => panic!("expected LayerAbsent, got {other:?}"),
    }
}

/// `ParityMode::Reference` leaves `Pawn.IsPlayerPawn()` unbound.
#[test]
fn reference_leaves_is_player_pawn_unbound() {
    let mut vm = Vm::new(
        ObjectSpace::new(),
        DefStore::new_empty(),
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Reference,
    );
    ow_vm::api::NativePack::register(&crate::world::Pack, &mut vm).unwrap();
    assert!(!vm.has_native(IS_PLAYER_PAWN));
}

/// Direct and inherited skipped decode properties (`DefStore::is_skipped_or_inherited`) refuse with
/// `NotYet { NotRead }` across both `render_hooks` (`is_player_pawn`, `owner_no_see`) and
/// `skeletal_bounds::skeletal_box`.
#[test]
fn skipped_direct_and_inherited_properties_refuse_not_read_in_render_hooks_and_skeletal_bounds() {
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::reflect::Declarations;
    use ow_package::testkit::{Export, PackageBuilder};

    let mut d = Declarations::new(&["Object", "Bool", "Byte", "Int", "Name"]);
    let object = d.cls("Object", 0);
    d.default_object(object, "Object");
    let actor = d.cls("Actor", object);
    d.default_object(actor, "Actor");
    let pawn = d.cls("Pawn", actor);
    d.prop("Object", pawn, "Controller", object);
    d.default_object(pawn, "Pawn");
    let ctrl = d.cls("Controller", actor);
    d.prop("Bool", ctrl, "bIsPlayer", 0);
    d.default_object(ctrl, "Controller");
    let skel_comp = d.cls("SkeletalMeshComponent", object);
    d.prop("Object", skel_comp, "Owner", actor);
    d.prop("Bool", skel_comp, "bSkipUpdateSkelPose", 0);
    d.prop("Byte", skel_comp, "DetailMode", 0);
    d.default_object(skel_comp, "SkeletalMeshComponent");
    let engine = d.build();

    let mut p = PackageBuilder::new_empty();
    let pkg_engine = p.add_import("Core", "Package", 0, "Engine");
    let cls_pawn = p.add_import("Core", "Class", pkg_engine, "Pawn");
    let cls_skel = p.add_import("Core", "Class", pkg_engine, "SkeletalMeshComponent");
    let none = p.none();

    // Direct + inherited skipped Controller on Pawn.
    let mut pawn_arch_body = 0i32.to_le_bytes().to_vec();
    pawn_arch_body.extend(p.tag("Controller", "IntProperty", &[0u8; 8]));
    pawn_arch_body.extend_from_slice(&none);
    let pawn_arch = p.add_export(cls_pawn, "Pawn_DirectSkip", pawn_arch_body);

    let mut pawn_child_body = 0i32.to_le_bytes().to_vec();
    pawn_child_body.extend_from_slice(&none);
    let mut pawn_child = Export::new(cls_pawn, "Pawn_InheritedSkip", pawn_child_body);
    pawn_child.archetype = pawn_arch;
    p.add_export_with(pawn_child);

    // Direct + inherited skipped bSkipUpdateSkelPose on SkeletalMeshComponent.
    let mut skel_arch_body = 0i32.to_le_bytes().to_vec();
    skel_arch_body.extend(p.tag("bSkipUpdateSkelPose", "IntProperty", &[0u8; 8]));
    skel_arch_body.extend_from_slice(&none);
    let skel_arch = p.add_export(cls_skel, "Skel_DirectSkip", skel_arch_body);

    let mut skel_child_body = 0i32.to_le_bytes().to_vec();
    skel_child_body.extend_from_slice(&none);
    let mut skel_child = Export::new(cls_skel, "Skel_InheritedSkip", skel_child_body);
    skel_child.archetype = skel_arch;
    p.add_export_with(skel_child);
    let gd = p.build();

    let dir = std::env::temp_dir().join(format!("ow-world-skel-render-skip-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut defs = DefStore::from_synthetic(
        &dir,
        &[("Engine.upk", engine.as_slice()), ("GD_SkipHooks.upk", gd.as_slice())],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut space = ObjectSpace::new();
    let load = |defs: &mut DefStore, space: &mut ObjectSpace, path: &str| {
        let h = defs.find(space, &ow_core::ObjectPath::parse(path).unwrap()).unwrap().unwrap();
        defs.load(space, h).unwrap()
    };
    let pawn_direct = load(&mut defs, &mut space, "GD_SkipHooks.Pawn_DirectSkip");
    let pawn_inherited = load(&mut defs, &mut space, "GD_SkipHooks.Pawn_InheritedSkip");
    let skel_direct = load(&mut defs, &mut space, "GD_SkipHooks.Skel_DirectSkip");
    let skel_inherited = load(&mut defs, &mut space, "GD_SkipHooks.Skel_InheritedSkip");
    let vm = Vm::new(space, defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);

    for (label, obj) in [("direct", pawn_direct), ("inherited", pawn_inherited)] {
        let err = is_player_pawn(&vm, obj).unwrap_err();
        assert!(
            matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead),
            "render_hooks {label} skipped Controller: {err:?}"
        );
    }
    for (label, comp) in [("direct", skel_direct), ("inherited", skel_inherited)] {
        let err = crate::world::skeletal_bounds::skeletal_box(&vm, pawn_direct, comp).unwrap_err();
        assert!(
            matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead),
            "skeletal_bounds {label} skipped bSkipUpdateSkelPose: {err:?}"
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}
