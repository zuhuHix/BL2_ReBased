//! Synthetic unit tests for [`super`] (`l5_pickup_spawn`). AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! Covers section 6 test oracles 3–11 of `docs/verification/NATIVE_L5_LOOT_TOSS_AND_PICKUP_SPAWN.md`
//! (PR #854, decision `2026-12-04-32`, Hub rulings R1–R3), plus `Actor.SpawnForMap` / `ISpawnActor.SpawnForMap`,
//! `GestaltData.SocketMappings`, pack coexistence, and strict write-free / load-free / RNG-free / name-table-free
//! preflight invariants on every refusal. Every test uses invented data (AGENTS.md rule 9).

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::AttributeSystem;
use ow_core::notyet::Missing;
use ow_core::{DetSet, ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, NameId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::{StructValue, Value};
use ow_package::testkit::ints;
use ow_package::testkit::reflect::{toy_array_of, toy_struct};
use ow_package::testkit::script::ScriptToy;
use ow_vm::api::{CallResult, FunctionDecl, NativePack, StubPolicy, Vm};
use ow_vm::error::VmError;
use ow_world::actors::Actors;
use ow_world::world::skeletal::{ReferenceSkeleton, SkeletalMeshes, SkeletonBone, SkeletonSource};

use super::*;

static TEMP_SEQ: AtomicU32 = AtomicU32::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Marks {
    writes: u64,
    loads: u64,
    names: usize,
    logs: usize,
}

fn marks(vm: &Vm) -> Marks {
    Marks {
        writes: vm.space.heap.committed_writes(),
        loads: vm.defs.load_transitions(),
        names: vm.space.names.len(),
        logs: vm.log.len(),
    }
}

fn decl(space: &mut ObjectSpace, name: &str, kind: PropKind) -> PropertyDecl {
    PropertyDecl::new(space.names.intern(name), kind)
}

fn decl_opt(space: &mut ObjectSpace, name: &str, kind: PropKind) -> PropertyDecl {
    let mut p = PropertyDecl::new(space.names.intern(name), kind);
    p.flags |= PropertyDecl::OPTIONAL;
    p
}

fn decl_out(space: &mut ObjectSpace, name: &str, kind: PropKind, optional: bool) -> PropertyDecl {
    let mut p = PropertyDecl::new(space.names.intern(name), kind);
    p.flags |= PropertyDecl::OUT;
    if optional {
        p.flags |= PropertyDecl::OPTIONAL;
    }
    p
}

fn decl_dim(space: &mut ObjectSpace, name: &str, kind: PropKind, array_dim: i32) -> PropertyDecl {
    let mut p = PropertyDecl::new(space.names.intern(name), kind);
    p.array_dim = array_dim;
    p
}

fn write_prop(vm: &mut Vm, o: ObjRef, name: &str, val: Value) {
    let c = vm.space.heap.get(o).unwrap().class;
    let p = vm.space.prop(c, name).unwrap_or_else(|| panic!("no prop {name}"));
    vm.space.write(o, PropAddr::scalar(p), val).unwrap();
}

fn read_prop(vm: &Vm, o: ObjRef, name: &str) -> Value {
    let c = vm.space.heap.get(o).unwrap().class;
    let p = vm.space.prop(c, name).unwrap_or_else(|| panic!("no prop {name}"));
    vm.space.read(o, PropAddr::scalar(p)).unwrap().clone()
}

fn make_struct(ty: StructId, fields: Vec<Value>) -> Value {
    Value::Struct(Rc::new(StructValue { ty, fields }))
}

fn make_vec(ty: StructId, x: f32, y: f32, z: f32) -> Value {
    make_struct(ty, vec![Value::Float(x), Value::Float(y), Value::Float(z)])
}

fn make_rot(ty: StructId, p: i32, y: i32, r: i32) -> Value {
    make_struct(ty, vec![Value::Int(p), Value::Int(y), Value::Int(r)])
}

fn make_array(elems: Vec<Value>) -> Value {
    Value::Array(Rc::new(elems))
}

fn expect_not_yet(r: Result<impl std::fmt::Debug, VmError>) -> NotYet {
    match r {
        Err(VmError::NotYet(ny)) => ny,
        other => panic!("expected NotYet, got {other:?}"),
    }
}

fn register_native_decl(
    vm: &mut Vm,
    path: &str,
    owner: Option<ClassId>,
    key: &str,
    params: Vec<PropertyDecl>,
    ret: Option<PropertyDecl>,
) {
    let mut f = FunctionDecl::native(ObjectPath::parse(path).unwrap(), key).with_params(params);
    if let Some(o) = owner {
        f = f.with_owner(o);
    }
    if let Some(r) = ret {
        f = f.with_result(r);
    }
    vm.declare_function(f).unwrap();
}

struct Fixture {
    vm: Vm,
    object_c: ClassId,
    actor_c: ClassId,
    comp_c: ClassId,
    cyl_c: ClassId,
    skel_comp_c: ClassId,
    inv_c: ClassId,
    engine_weapon_c: ClassId,
    weapon_c: ClassId,
    item_c: ClassId,
    inv_sub_c: ClassId,
    drop_list_c: ClassId,
    pickup_c: ClassId,
    leviathan_c: ClassId,
    lerp_ctrl_c: ClassId,
    flap_ctrl_c: ClassId,
    rot_bone_ctrl_c: ClassId,
    rot_s: StructId,
    pointer_s: StructId,
    attachment_s: StructId,
    weapon_def_s: StructId,
    item_def_s: StructId,
    bone_ctrl_entry_s: StructId,
}

fn define_fixture_unbound(parity: ParityMode) -> Fixture {
    let mut space = ObjectSpace::new();

    let vec_s = {
        let f = vec![
            decl(&mut space, "X", PropKind::Float),
            decl(&mut space, "Y", PropKind::Float),
            decl(&mut space, "Z", PropKind::Float),
        ];
        space
            .classes
            .define_struct("Core.Object.Vector", None, f)
            .unwrap()
    };
    let rot_s = {
        let f = vec![
            decl(&mut space, "Pitch", PropKind::Int),
            decl(&mut space, "Yaw", PropKind::Int),
            decl(&mut space, "Roll", PropKind::Int),
        ];
        space
            .classes
            .define_struct("Core.Object.Rotator", None, f)
            .unwrap()
    };
    let pointer_s = {
        let f = vec![decl(&mut space, "Dummy", PropKind::Int)];
        space
            .classes
            .define_struct("Core.Object.Pointer", None, f)
            .unwrap()
    };
    let weapon_def_s = {
        let f = vec![decl(&mut space, "UniqueId", PropKind::Int)];
        space
            .classes
            .define_struct("WillowGame.WillowWeapon.WeaponDefinitionData", None, f)
            .unwrap()
    };
    let item_def_s = {
        let f = vec![decl(&mut space, "UniqueId", PropKind::Int)];
        space
            .classes
            .define_struct("WillowGame.WillowItem.ItemDefinitionData", None, f)
            .unwrap()
    };
    let sock_map_s = {
        let f = vec![
            decl(&mut space, "OriginalSocketName", PropKind::Name),
            decl(&mut space, "MangledSocketName", PropKind::Name),
        ];
        space
            .classes
            .define_struct("Engine.SkeletalMeshComponent.GestaltSocketMapping", None, f)
            .unwrap()
    };
    let gestalt_s = {
        let f = vec![decl(
            &mut space,
            "SocketMappings",
            PropKind::Array(Box::new(PropKind::Struct(sock_map_s))),
        )];
        space
            .classes
            .define_struct("Engine.SkeletalMeshComponent.GestaltDataStruct", None, f)
            .unwrap()
    };

    let object_c = space.classes.define("Core.Object", None, vec![]).unwrap();
    let obj_kind = PropKind::Object { class: object_c };
    let comp_props = vec![
        decl(&mut space, "Owner", obj_kind.clone()),
        decl(&mut space, "Scene", PropKind::Struct(pointer_s)),
        decl(&mut space, "bAttached", PropKind::Bool),
        decl(&mut space, "bNeedsReattach", PropKind::Bool),
    ];
    let comp_c = space
        .classes
        .define("Engine.ActorComponent", Some(object_c), comp_props)
        .unwrap();

    let attachment_s = {
        let f = vec![
            decl(&mut space, "Component", PropKind::Object { class: comp_c }),
            decl(&mut space, "BoneName", PropKind::Name),
        ];
        space
            .classes
            .define_struct("Engine.SkeletalMeshComponent.Attachment", None, f)
            .unwrap()
    };

    let actor_props = vec![
        decl(&mut space, "bStatic", PropKind::Bool),
        decl(&mut space, "bTickIsDisabled", PropKind::Bool),
        decl(&mut space, "bNoDelete", PropKind::Bool),
        decl(&mut space, "bDeleteMe", PropKind::Bool),
        decl(&mut space, "bCollideActors", PropKind::Bool),
        decl(&mut space, "bCollideWorld", PropKind::Bool),
        decl(&mut space, "bCollideWhenPlacing", PropKind::Bool),
        decl(&mut space, "bShouldBaseAtStartup", PropKind::Bool),
        decl(&mut space, "bMovable", PropKind::Bool),
        decl(&mut space, "bNoEncroachCheck", PropKind::Bool),
        decl(&mut space, "Role", PropKind::Byte { enum_: None }),
        decl(&mut space, "RemoteRole", PropKind::Byte { enum_: None }),
        decl(&mut space, "Physics", PropKind::Byte { enum_: None }),
        decl(&mut space, "CreationTime", PropKind::Float),
        decl(&mut space, "Owner", obj_kind.clone()),
        decl(&mut space, "Instigator", obj_kind.clone()),
        decl(&mut space, "WorldInfo", obj_kind.clone()),
        decl(&mut space, "Base", obj_kind.clone()),
        decl(&mut space, "Location", PropKind::Struct(vec_s)),
        decl(&mut space, "Rotation", PropKind::Struct(rot_s)),
        decl(
            &mut space,
            "Components",
            PropKind::Array(Box::new(PropKind::Object { class: comp_c })),
        ),
    ];
    let actor_c = space
        .classes
        .define("Engine.Actor", Some(object_c), actor_props)
        .unwrap();

    let world_info_props = vec![
        decl(&mut space, "NetMode", PropKind::Byte { enum_: None }),
        decl(&mut space, "TimeSeconds", PropKind::Float),
    ];
    let _world_info_c = space
        .classes
        .define("Engine.WorldInfo", Some(actor_c), world_info_props)
        .unwrap();

    let cyl_props = vec![
        decl(&mut space, "CollisionRadius", PropKind::Float),
        decl(&mut space, "CollisionHeight", PropKind::Float),
    ];
    let cyl_c = space
        .classes
        .define("Engine.CylinderComponent", Some(comp_c), cyl_props)
        .unwrap();

    let skel_comp_props = vec![
        decl(&mut space, "SkeletalMesh", obj_kind.clone()),
        decl(&mut space, "ParentAnimComponent", PropKind::Object { class: comp_c }),
        decl(
            &mut space,
            "Attachments",
            PropKind::Array(Box::new(PropKind::Struct(attachment_s))),
        ),
        decl(&mut space, "GestaltData", PropKind::Struct(gestalt_s)),
    ];
    let skel_comp_c = space
        .classes
        .define("Engine.SkeletalMeshComponent", Some(comp_c), skel_comp_props)
        .unwrap();

    let inv_c = space
        .classes
        .define("Engine.WillowInventory", Some(actor_c), vec![])
        .unwrap();

    let engine_weapon_props = vec![decl(&mut space, "FireInterval", PropKind::FloatAttribute)];
    let engine_weapon_c = space
        .classes
        .define("Engine.Weapon", Some(inv_c), engine_weapon_props)
        .unwrap();

    let bone_ctrl_entry_s = {
        let f = vec![
            decl(&mut space, "BoneController", obj_kind.clone()),
            decl(&mut space, "BoneControlType", PropKind::Byte { enum_: None }),
            decl(&mut space, "SourcePartType", PropKind::Byte { enum_: None }),
        ];
        space
            .classes
            .define_struct("WillowGame.WillowWeapon.WeaponBoneControllerInstance", None, f)
            .unwrap()
    };

    let weapon_props = vec![
        decl(&mut space, "DefinitionData", PropKind::Struct(weapon_def_s)),
        decl(
            &mut space,
            "WeaponPartBoneControllers",
            PropKind::Array(Box::new(PropKind::Struct(bone_ctrl_entry_s))),
        ),
    ];
    let weapon_c = space
        .classes
        .define("WillowGame.WillowWeapon", Some(engine_weapon_c), weapon_props)
        .unwrap();

    let skel_ctrl_base_props = vec![decl(&mut space, "ControlName", PropKind::Name)];
    let skel_ctrl_base_c = space
        .classes
        .define("Engine.SkelControlBase", Some(object_c), skel_ctrl_base_props)
        .unwrap();
    let skel_ctrl_single_props = vec![decl(&mut space, "BoneRotation", PropKind::Struct(rot_s))];
    let skel_ctrl_single_c = space
        .classes
        .define("Engine.SkelControlSingleBone", Some(skel_ctrl_base_c), skel_ctrl_single_props)
        .unwrap();
    let lerp_props = vec![
        decl(&mut space, "IncrementSize", PropKind::Float),
        decl(&mut space, "RotationRate", PropKind::Float),
        decl(&mut space, "bAdjustRotationRateByFireInterval", PropKind::Bool),
        decl(&mut space, "StartRotation", PropKind::Struct(rot_s)),
        decl(&mut space, "RotationExtent", PropKind::Struct(rot_s)),
        decl(&mut space, "DestinationRotation", PropKind::Struct(rot_s)),
        decl(&mut space, "RemainingRotations", PropKind::Float),
        decl(&mut space, "CurrentRotationRate", PropKind::Float),
    ];
    let lerp_ctrl_c = space
        .classes
        .define("WillowGame.WillowSkelControlLerpSingleBone", Some(skel_ctrl_single_c), lerp_props)
        .unwrap();
    let rot_firing_props = |sp: &mut ObjectSpace| {
        vec![
            decl(sp, "BlendPercent", PropKind::Float),
            decl(sp, "BlendPercentRate", PropKind::Float),
            decl(sp, "BlendPercentRateDelay", PropKind::Float),
            decl(sp, "bPaused", PropKind::Bool),
        ]
    };
    let flap_props = rot_firing_props(&mut space);
    let flap_ctrl_c = space
        .classes
        .define(
            "WillowGame.WillowSkelControl_RotateFlapFromFiring",
            Some(skel_ctrl_single_c),
            flap_props,
        )
        .unwrap();
    let rot_bone_props = rot_firing_props(&mut space);
    let rot_bone_ctrl_c = space
        .classes
        .define(
            "WillowGame.WillowSkelControl_RotateWeaponBoneFromFiring",
            Some(skel_ctrl_single_c),
            rot_bone_props,
        )
        .unwrap();

    let item_props = vec![decl(&mut space, "DefinitionData", PropKind::Struct(item_def_s))];
    let item_c = space
        .classes
        .define("WillowGame.WillowItem", Some(inv_c), item_props)
        .unwrap();

    let inv_sub_c = space
        .classes
        .define("WillowGame.ToyInventorySub", Some(inv_c), vec![])
        .unwrap();

    let drop_list_props = vec![
        decl_dim(&mut space, "RecentDrops", PropKind::Int, RECENT_DROPS_LEN),
        decl(&mut space, "NextIndex", PropKind::Int),
    ];
    let drop_list_c = space
        .classes
        .define("WillowGame.RecentDropList", Some(object_c), drop_list_props)
        .unwrap();

    let pickup_props = vec![decl(
        &mut space,
        "PickupParticleComponent",
        PropKind::Object { class: comp_c },
    )];
    let pickup_c = space
        .classes
        .define("WillowGame.WillowPickup", Some(actor_c), pickup_props)
        .unwrap();

    let leviathan_c = space
        .classes
        .define("WillowGame.WillowLeviathanService", Some(object_c), vec![])
        .unwrap();

    let mut vm = Vm::new(
        space,
        DefStore::new_empty(),
        Rc::new(AttributeSystem::new_empty()),
        parity,
    );
    vm.stub_policy = StubPolicy::refuse_all();

    let byte_k = PropKind::Byte { enum_: None };
    let class_k = PropKind::Class { meta: actor_c };
    let comp_k = PropKind::Object { class: comp_c };

    // Declare all 19 native functions with accurate signatures.
    let p_all = vec![
        decl(&mut vm.space, "EventType", byte_k.clone()),
        decl(&mut vm.space, "Inv", obj_kind.clone()),
        decl_opt(&mut vm.space, "SourceResp", PropKind::Name),
        decl_opt(&mut vm.space, "SourceDef", PropKind::Name),
    ];
    register_native_decl(
        &mut vm,
        RECORD_ITEM_SPAWNED_ALL,
        Some(leviathan_c),
        "WillowLeviathanService.RecordItemSpawnedEventForAllPlayers",
        p_all,
        None,
    );

    let p_pl = vec![
        decl(&mut vm.space, "WPC", obj_kind.clone()),
        decl(&mut vm.space, "EventType", byte_k.clone()),
        decl(&mut vm.space, "Inv", obj_kind.clone()),
        decl_opt(&mut vm.space, "SourceResp", PropKind::Name),
        decl_opt(&mut vm.space, "SourceDef", PropKind::Name),
    ];
    register_native_decl(
        &mut vm,
        RECORD_ITEM_SPAWNED_PLAYER,
        Some(leviathan_c),
        "WillowLeviathanService.RecordItemSpawnedEventForPlayer",
        p_pl,
        None,
    );

    for (path, owner, key) in [
        (INV_GET_UNIQUE_ID, inv_c, "WillowInventory.GetUniqueID()"),
        (WEAPON_GET_UNIQUE_ID, weapon_c, "WillowWeapon.GetUniqueID()"),
        (ITEM_GET_UNIQUE_ID, item_c, "WillowItem.GetUniqueID()"),
    ] {
        let ret = decl(&mut vm.space, "ReturnValue", PropKind::Int);
        register_native_decl(&mut vm, path, Some(owner), key, vec![], Some(ret));
    }

    let p_add = vec![decl(&mut vm.space, "Id", PropKind::Int)];
    register_native_decl(
        &mut vm,
        RECENT_DROP_ADD,
        Some(drop_list_c),
        "RecentDropList.Add(int)",
        p_add,
        None,
    );
    let p_contains = vec![decl(&mut vm.space, "Id", PropKind::Int)];
    let r_bool = decl(&mut vm.space, "ReturnValue", PropKind::Bool);
    register_native_decl(
        &mut vm,
        RECENT_DROP_CONTAINS,
        Some(drop_list_c),
        "RecentDropList.Contains(int)",
        p_contains,
        Some(r_bool),
    );

    let p_sock = vec![
        decl(&mut vm.space, "InSocketName", PropKind::Name),
        decl_out(&mut vm.space, "OutLocation", PropKind::Struct(vec_s), false),
        decl_out(&mut vm.space, "OutRotation", PropKind::Struct(rot_s), true),
        decl_opt(&mut vm.space, "Space", PropKind::Int),
    ];
    let r_sock = decl(&mut vm.space, "ReturnValue", PropKind::Bool);
    register_native_decl(
        &mut vm,
        GET_SOCKET_WORLD_LOC_ROT,
        Some(skel_comp_c),
        "SkeletalMeshComponent.GetSocketWorldLocationAndRotation",
        p_sock,
        Some(r_sock),
    );

    for (path, owner, key) in [
        (ACTOR_SPAWN_FOR_MAP, Some(actor_c), "Actor.SpawnForMap"),
        (ISPAWN_ACTOR_SPAWN_FOR_MAP, None, "ISpawnActor.SpawnForMap"),
    ] {
        let p_sp = vec![
            decl(&mut vm.space, "SpawnClass", class_k.clone()),
            decl_opt(&mut vm.space, "SpawnOwner", obj_kind.clone()),
            decl_opt(&mut vm.space, "SpawnTag", PropKind::Name),
            decl_opt(&mut vm.space, "SpawnLocation", PropKind::Struct(vec_s)),
            decl_opt(&mut vm.space, "SpawnRotation", PropKind::Struct(rot_s)),
            decl_opt(&mut vm.space, "ActorTemplate", obj_kind.clone()),
            decl_opt(&mut vm.space, "bNoCollisionFail", PropKind::Bool),
        ];
        let r_sp = decl(&mut vm.space, "ReturnValue", obj_kind.clone());
        register_native_decl(&mut vm, path, owner, key, p_sp, Some(r_sp));
    }

    let p_cyl = vec![
        decl(&mut vm.space, "NewRadius", PropKind::Float),
        decl(&mut vm.space, "NewHeight", PropKind::Float),
    ];
    register_native_decl(
        &mut vm,
        CYLINDER_SET_SIZE,
        Some(cyl_c),
        "CylinderComponent.SetCylinderSize",
        p_cyl,
        None,
    );

    let p_det_a = vec![decl(&mut vm.space, "ExComponent", comp_k.clone())];
    register_native_decl(
        &mut vm,
        ACTOR_DETACH_COMPONENT,
        Some(actor_c),
        "Actor.DetachComponent",
        p_det_a,
        None,
    );
    register_native_decl(
        &mut vm,
        COMP_DETACH_FROM_ANY,
        Some(comp_c),
        "ActorComponent.DetachFromAny",
        vec![],
        None,
    );
    let p_det_s = vec![decl(&mut vm.space, "Component", comp_k)];
    register_native_decl(
        &mut vm,
        SKEL_DETACH_COMPONENT,
        Some(skel_comp_c),
        "SkeletalMeshComponent.DetachComponent",
        p_det_s,
        None,
    );

    let p_bc = vec![
        decl(&mut vm.space, "BoneControlName", PropKind::Name),
        decl(&mut vm.space, "Action", byte_k.clone()),
        decl_opt(&mut vm.space, "Filter", byte_k),
    ];
    register_native_decl(
        &mut vm,
        WEAPON_NOTIFY_BONE_CONTROL,
        Some(weapon_c),
        "WillowWeapon.NotifyWeaponBoneControl",
        p_bc,
        None,
    );

    let p_prn = vec![decl(&mut vm.space, "Mesh", obj_kind)];
    register_native_decl(
        &mut vm,
        WEAPON_PRE_REMOVE_NOTIFY,
        Some(weapon_c),
        "WillowWeapon.PreRemoveNotify",
        p_prn,
        None,
    );

    let p_zoom = vec![decl(&mut vm.space, "ZoomFactor", PropKind::Float)];
    register_native_decl(
        &mut vm,
        WEAPON_SET_VIEW_DIST_ZOOM,
        Some(weapon_c),
        "WillowWeapon.SetViewDistanceScaleWeaponZoomFactor",
        p_zoom,
        None,
    );

    register_native_decl(
        &mut vm,
        PICKUP_INIT_RB_PHYSICS,
        Some(pickup_c),
        "WillowPickup.InitializeRBPhysics",
        vec![],
        None,
    );
    register_native_decl(
        &mut vm,
        PICKUP_DESTROY_PARTICLES,
        Some(pickup_c),
        "WillowPickup.DestroyPickupParticles",
        vec![],
        None,
    );

    Fixture {
        vm,
        object_c,
        actor_c,
        comp_c,
        cyl_c,
        skel_comp_c,
        inv_c,
        engine_weapon_c,
        weapon_c,
        item_c,
        inv_sub_c,
        drop_list_c,
        pickup_c,
        leviathan_c,
        lerp_ctrl_c,
        flap_ctrl_c,
        rot_bone_ctrl_c,
        rot_s,
        pointer_s,
        attachment_s,
        weapon_def_s,
        item_def_s,
        bone_ctrl_entry_s,
    }
}

fn define_fixture(parity: ParityMode) -> Fixture {
    let mut fx = define_fixture_unbound(parity);
    register(&mut fx.vm).unwrap();
    fx
}

fn alloc(vm: &mut Vm, class: ClassId, name: &str) -> ObjRef {
    vm.space.alloc(class, name, None, Origin::Runtime).unwrap()
}

fn alloc_unloaded(vm: &mut Vm, class: ClassId, name: &str) -> ObjRef {
    vm.space
        .alloc_stand_in(class, name, Origin::Default { class })
        .unwrap()
}

fn call(vm: &mut Vm, path: &str, this: Option<ObjRef>, args: Vec<Value>) -> Result<CallResult, VmError> {
    let f = vm.find_function(path)?;
    vm.call(f, this, args)
}

// ---------------------------------------------------------------------------------------------------------------
// Registration, uniqueness, pack coexistence, and Reference invariance (Oracle 11)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn registration_keys_unique_idempotent_and_coexist_with_combat_pack() {
    let mut seen: DetSet<&str> = DetSet::new();
    for k in ALL_KEYS {
        assert!(seen.insert(k), "duplicate key in ALL_KEYS: {k}");
    }
    assert_eq!(seen.len(), 19);

    let mut fx = define_fixture_unbound(ParityMode::Off);
    for k in ALL_KEYS {
        let f = fx.vm.find_function(k).unwrap();
        assert!(!fx.vm.is_bound(f), "expected {k} to start unbound before hit::Pack");
    }

    // Registering combat hit::Pack alone must wire l5_pickup_spawn via go_down::register and bind all 19 keys
    // with zero duplicate-key errors.
    crate::hit::Pack.register(&mut fx.vm).unwrap();
    for k in ALL_KEYS {
        let f = fx.vm.find_function(k).unwrap();
        assert!(fx.vm.is_bound(f), "expected hit::Pack alone to bind {k} in ParityMode::Off");
    }

    // Idempotent keep-existing re-registration must also succeed cleanly.
    register(&mut fx.vm).unwrap();

    // In ParityMode::Reference, hit::Pack must leave all 19 Off-only keys unbound.
    let mut ref_fx = define_fixture_unbound(ParityMode::Reference);
    crate::hit::Pack.register(&mut ref_fx.vm).unwrap();
    for k in ALL_KEYS {
        let f = ref_fx.vm.find_function(k).unwrap();
        assert!(!ref_fx.vm.is_bound(f), "Reference hit::Pack must leave {k} unbound");
    }
}

#[test]
fn oracle_11_reference_mode_binds_nothing_and_refuses_opt_in_settings() {
    let mut fx = define_fixture(ParityMode::Reference);
    for k in ALL_KEYS {
        let f = fx.vm.find_function(k).unwrap();
        assert!(!fx.vm.is_bound(f), "Reference mode must leave {k} unbound");
    }

    let before = marks(&fx.vm);
    assert!(matches!(
        enable_headless_weapon_presentation_no_op(&mut fx.vm),
        Err(VmError::Registration { .. })
    ));
    assert!(matches!(
        enable_pickup_at_rest_rb_no_op(&mut fx.vm),
        Err(VmError::Registration { .. })
    ));
    assert_eq!(marks(&fx.vm), before);
}

// ---------------------------------------------------------------------------------------------------------------
// Oracle 3: WillowLeviathanService item-spawned telemetry no-ops (Hub ruling R1)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn oracle_3_leviathan_telemetry_no_ops_and_preflight() {
    let mut fx = define_fixture(ParityMode::Off);
    let svc = alloc(&mut fx.vm, fx.leviathan_c, "LeviathanSvc");
    let wpn = alloc(&mut fx.vm, fx.weapon_c, "ToyWpn");
    let wpc = alloc(&mut fx.vm, fx.actor_c, "ToyWPC");
    let unloaded = alloc_unloaded(&mut fx.vm, fx.weapon_c, "UnloadedInv");
    let tag_resp = fx.vm.space.names.intern("RespTag");
    let tag_def = fx.vm.space.names.intern("DefTag");

    let before = marks(&fx.vm);

    // Inv = None and resident Inv for both functions -> zero writes, zero loads, zero logs.
    let r1 = call(
        &mut fx.vm,
        RECORD_ITEM_SPAWNED_ALL,
        Some(svc),
        vec![Value::Byte(3), Value::Object(None), Value::Name(tag_resp), Value::Name(tag_def)],
    )
    .unwrap();
    assert_eq!(r1.ret, Value::None);

    let r2 = call(
        &mut fx.vm,
        RECORD_ITEM_SPAWNED_ALL,
        Some(svc),
        vec![Value::Byte(3), Value::Object(Some(wpn))],
    )
    .unwrap();
    assert_eq!(r2.ret, Value::None);

    let r3 = call(
        &mut fx.vm,
        RECORD_ITEM_SPAWNED_PLAYER,
        Some(svc),
        vec![
            Value::Object(Some(wpc)),
            Value::Byte(5),
            Value::Object(Some(wpn)),
            Value::Name(tag_resp),
            Value::Name(tag_def),
        ],
    )
    .unwrap();
    assert_eq!(r3.ret, Value::None);

    let r4 = call(
        &mut fx.vm,
        RECORD_ITEM_SPAWNED_PLAYER,
        Some(svc),
        vec![Value::Object(None), Value::Byte(1), Value::Object(None)],
    )
    .unwrap();
    assert_eq!(r4.ret, Value::None);

    assert_eq!(marks(&fx.vm), before);

    // Unloaded inventory refuses with NotPorted (host residency, gaps section 3.1), write-free / load-free.
    let ny = expect_not_yet(call(
        &mut fx.vm,
        RECORD_ITEM_SPAWNED_ALL,
        Some(svc),
        vec![Value::Byte(3), Value::Object(Some(unloaded))],
    ));
    assert_eq!(ny.missing, Missing::NotPorted);
    assert_eq!(marks(&fx.vm), before);

    // Wrong argument kind refuses with VmError::Script.
    let err = call(
        &mut fx.vm,
        RECORD_ITEM_SPAWNED_ALL,
        Some(svc),
        vec![Value::Int(3), Value::Object(None)],
    );
    assert!(matches!(err, Err(VmError::Script { .. })));
    assert_eq!(marks(&fx.vm), before);
}

// ---------------------------------------------------------------------------------------------------------------
// Oracle 4: WillowInventory.GetUniqueID
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn oracle_4_inventory_get_unique_id() {
    let mut fx = define_fixture(ParityMode::Off);
    let wpn = alloc(&mut fx.vm, fx.weapon_c, "WpnA");
    write_prop(
        &mut fx.vm,
        wpn,
        "DefinitionData",
        make_struct(fx.weapon_def_s, vec![Value::Int(424_242)]),
    );

    let item = alloc(&mut fx.vm, fx.item_c, "ItemA");
    write_prop(
        &mut fx.vm,
        item,
        "DefinitionData",
        make_struct(fx.item_def_s, vec![Value::Int(-77)]),
    );

    let base_inv = alloc(&mut fx.vm, fx.inv_c, "BaseInv");
    let engine_wpn = alloc(&mut fx.vm, fx.engine_weapon_c, "EngineWpn");
    let sub_inv = alloc(&mut fx.vm, fx.inv_sub_c, "UnknownInvSub");
    let actor = alloc(&mut fx.vm, fx.actor_c, "NotAnInv");

    // Bad weapon subclass with wrong field kind for DefinitionData.
    let bad_wpn_c = {
        let bad_p = vec![decl(&mut fx.vm.space, "DefinitionData", PropKind::Int)];
        fx.vm
            .space
            .classes
            .define("WillowGame.BadWeapon", Some(fx.weapon_c), bad_p)
            .unwrap()
    };
    let bad_wpn = alloc(&mut fx.vm, bad_wpn_c, "BadWpn");

    let before = marks(&fx.vm);

    assert_eq!(
        call(&mut fx.vm, INV_GET_UNIQUE_ID, Some(wpn), vec![]).unwrap().ret,
        Value::Int(424_242)
    );
    assert_eq!(
        call(&mut fx.vm, WEAPON_GET_UNIQUE_ID, Some(wpn), vec![]).unwrap().ret,
        Value::Int(424_242)
    );
    assert_eq!(
        call(&mut fx.vm, ITEM_GET_UNIQUE_ID, Some(item), vec![]).unwrap().ret,
        Value::Int(-77)
    );
    assert_eq!(
        call(&mut fx.vm, INV_GET_UNIQUE_ID, Some(base_inv), vec![]).unwrap().ret,
        Value::Int(0)
    );
    // Gaps section 3.2: Engine.Weapon shares Engine.WillowInventory's 0-returning stub.
    assert_eq!(
        call(&mut fx.vm, INV_GET_UNIQUE_ID, Some(engine_wpn), vec![]).unwrap().ret,
        Value::Int(0)
    );

    // Unknown synthetic WillowInventory subclass outside 15-class census refuses with NotPorted.
    let ny = expect_not_yet(call(&mut fx.vm, INV_GET_UNIQUE_ID, Some(sub_inv), vec![]));
    assert_eq!(ny.missing, Missing::NotPorted);
    assert!(ny.what.contains("unknown WillowInventory subclass"));

    // Mistyped receiver or mistyped DefinitionData refuses with VmError::Script.
    assert!(matches!(
        call(&mut fx.vm, INV_GET_UNIQUE_ID, Some(actor), vec![]),
        Err(VmError::Script { .. })
    ));
    assert!(matches!(
        call(&mut fx.vm, WEAPON_GET_UNIQUE_ID, Some(bad_wpn), vec![]),
        Err(VmError::Script { .. })
    ));

    assert_eq!(marks(&fx.vm), before);
}

// ---------------------------------------------------------------------------------------------------------------
// Oracle 5: RecentDropList.Add and RecentDropList.Contains
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn oracle_5_recent_drop_list_ring_buffer_semantics() {
    let mut fx = define_fixture(ParityMode::Off);
    let list = alloc(&mut fx.vm, fx.drop_list_c, "DropList");

    // Contains(0) is always false even after Add(0).
    let m0 = marks(&fx.vm);
    assert_eq!(
        call(&mut fx.vm, RECENT_DROP_CONTAINS, Some(list), vec![Value::Int(0)])
            .unwrap()
            .ret,
        Value::Bool(false)
    );
    assert_eq!(marks(&fx.vm), m0);

    // Add(0) writes 0 at slot 0 and advances NextIndex to 1.
    call(&mut fx.vm, RECENT_DROP_ADD, Some(list), vec![Value::Int(0)]).unwrap();
    assert_eq!(read_prop(&fx.vm, list, "NextIndex"), Value::Int(1));
    assert_eq!(
        call(&mut fx.vm, RECENT_DROP_CONTAINS, Some(list), vec![Value::Int(0)])
            .unwrap()
            .ret,
        Value::Bool(false)
    );

    // Add(1001) writes at slot 1 and advances NextIndex to 2.
    call(&mut fx.vm, RECENT_DROP_ADD, Some(list), vec![Value::Int(1001)]).unwrap();
    assert_eq!(read_prop(&fx.vm, list, "NextIndex"), Value::Int(2));
    assert_eq!(
        call(&mut fx.vm, RECENT_DROP_CONTAINS, Some(list), vec![Value::Int(1001)])
            .unwrap()
            .ret,
        Value::Bool(true)
    );

    // Duplicate non-zero Add(1001) performs ZERO writes and does not advance NextIndex.
    let before_dup = marks(&fx.vm);
    call(&mut fx.vm, RECENT_DROP_ADD, Some(list), vec![Value::Int(1001)]).unwrap();
    assert_eq!(marks(&fx.vm), before_dup);
    assert_eq!(read_prop(&fx.vm, list, "NextIndex"), Value::Int(2));

    // Fill slots 2..=199 with 198 distinct entries (1002..=1199); NextIndex wraps 199 -> 0.
    for id in 1002..=1199 {
        call(&mut fx.vm, RECENT_DROP_ADD, Some(list), vec![Value::Int(id)]).unwrap();
    }
    assert_eq!(read_prop(&fx.vm, list, "NextIndex"), Value::Int(0));
    assert_eq!(
        call(&mut fx.vm, RECENT_DROP_CONTAINS, Some(list), vec![Value::Int(1001)])
            .unwrap()
            .ret,
        Value::Bool(true)
    );

    // Overwrite slot 0 (which held 0) with 2000, then slot 1 (which held 1001) with 2001.
    call(&mut fx.vm, RECENT_DROP_ADD, Some(list), vec![Value::Int(2000)]).unwrap();
    assert_eq!(read_prop(&fx.vm, list, "NextIndex"), Value::Int(1));
    assert_eq!(
        call(&mut fx.vm, RECENT_DROP_CONTAINS, Some(list), vec![Value::Int(1001)])
            .unwrap()
            .ret,
        Value::Bool(true)
    );

    call(&mut fx.vm, RECENT_DROP_ADD, Some(list), vec![Value::Int(2001)]).unwrap();
    assert_eq!(read_prop(&fx.vm, list, "NextIndex"), Value::Int(2));
    assert_eq!(
        call(&mut fx.vm, RECENT_DROP_CONTAINS, Some(list), vec![Value::Int(1001)])
            .unwrap()
            .ret,
        Value::Bool(false)
    );
    assert_eq!(
        call(&mut fx.vm, RECENT_DROP_CONTAINS, Some(list), vec![Value::Int(2001)])
            .unwrap()
            .ret,
        Value::Bool(true)
    );

    // Out-of-range NextIndex refuses with VmError::Script and performs 0 writes.
    write_prop(&mut fx.vm, list, "NextIndex", Value::Int(200));
    let before_oob = marks(&fx.vm);
    assert!(matches!(
        call(&mut fx.vm, RECENT_DROP_ADD, Some(list), vec![Value::Int(9999)]),
        Err(VmError::Script { .. })
    ));
    assert_eq!(marks(&fx.vm), before_oob);
}

// ---------------------------------------------------------------------------------------------------------------
// Oracle 6: SkeletalMeshComponent.GetSocketWorldLocationAndRotation (fast-path miss + match LayerAbsent)
// ---------------------------------------------------------------------------------------------------------------

struct ToySkeletonSource;

impl SkeletonSource for ToySkeletonSource {
    fn skeleton(&self, _package: &str, _path: &str, leaf: &str) -> Result<Option<ReferenceSkeleton>, String> {
        if leaf == "ToyMesh" {
            return Ok(Some(ReferenceSkeleton {
                bones: vec![
                    SkeletonBone {
                        name: "Root".to_string(),
                        parent: None,
                        bind: None,
                    },
                    SkeletonBone {
                        name: "DropBone".to_string(),
                        parent: Some(0),
                        bind: None,
                    },
                ],
            }));
        }
        Ok(None)
    }
}

struct SyntheticMeshEnv {
    vm: Vm,
    dir: PathBuf,
    mesh: ObjRef,
    skel_comp_c: ClassId,
    vec_s: StructId,
    rot_s: StructId,
    sock_map_s: StructId,
    gestalt_s: StructId,
}

impl Drop for SyntheticMeshEnv {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn synthetic_mesh_env() -> SyntheticMeshEnv {
    let dir = std::env::temp_dir().join(format!(
        "ow-combat-l5-skel-{}-{}",
        std::process::id(),
        TEMP_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);

    let core = {
        let mut t = ScriptToy::with_imports(&["Class", "ScriptStruct", "FloatProperty", "IntProperty"]);
        let obj = t.class("Object", 0);
        let vec = toy_struct(&mut t, obj, "Vector", None);
        t.prop("Float", vec, "X", 0, 0);
        t.prop("Float", vec, "Y", 0, 0);
        t.prop("Float", vec, "Z", 0, 0);
        let rot = toy_struct(&mut t, obj, "Rotator", None);
        t.prop("Int", rot, "Pitch", 0, 0);
        t.prop("Int", rot, "Yaw", 0, 0);
        t.prop("Int", rot, "Roll", 0, 0);
        t.build()
    };
    let engine = {
        let mut t = ScriptToy::with_imports(&[
            "Class",
            "ObjectProperty",
            "ArrayProperty",
            "NameProperty",
            "StructProperty",
            "ScriptStruct",
        ]);
        let core_p = t.p.add_import("Core", "Package", 0, "Core");
        let object = t.p.add_import("Core", "Class", core_p, "Object");
        let vec_imp = t.p.add_import("Core", "ScriptStruct", object, "Vector");
        let rot_imp = t.p.add_import("Core", "ScriptStruct", object, "Rotator");
        let mesh_c = t.class("SkeletalMesh", object);
        toy_array_of(&mut t, mesh_c, "Sockets", "Object", object);
        let socket_c = t.class("SkeletalMeshSocket", object);
        t.prop("Name", socket_c, "SocketName", 0, 0);
        t.prop("Name", socket_c, "BoneName", 0, 0);
        t.prop("Struct", socket_c, "RelativeLocation", 0, vec_imp);
        t.prop("Struct", socket_c, "RelativeRotation", 0, rot_imp);
        t.prop("Struct", socket_c, "RelativeScale", 0, vec_imp);
        t.build()
    };
    let toy_pkg = {
        let mut t = ScriptToy::with_imports(&["Class"]);
        let engine_p = t.p.add_import("Core", "Package", 0, "Engine");
        let mesh_c = t.p.add_import("Core", "Class", engine_p, "SkeletalMesh");
        let socket_c = t.p.add_import("Core", "Class", engine_p, "SkeletalMeshSocket");
        let mut empty = ints(&[0]);
        empty.extend_from_slice(&t.none);
        let m_idx = t.p.next_export();
        let mut payload = ints(&[0]);
        payload.extend(t.p.array_tag("Sockets", 2, &ints(&[m_idx + 1, m_idx + 2])));
        payload.extend_from_slice(&t.none);
        t.p.add_export(mesh_c, "ToyMesh", payload);
        let s1 = t.p.add_export(socket_c, "Sock_Good", empty.clone());
        t.p.set_outer(s1, m_idx);
        let s2 = t.p.add_export(socket_c, "Sock_BadBone", empty);
        t.p.set_outer(s2, m_idx);
        t.build()
    };

    let files = [
        ("Core.upk", core.as_slice()),
        ("Engine.upk", engine.as_slice()),
        ("GD_ToyL5.upk", toy_pkg.as_slice()),
    ];
    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    vm.stub_policy = StubPolicy::refuse_all();

    // Load ToyMesh and its socket subobjects first so DefStore reflects Core.Object / Vector / Rotator /
    // Engine.SkeletalMesh / Engine.SkeletalMeshSocket cleanly from the synthetic packages.
    let mesh_path = ObjectPath::parse("GD_ToyL5.ToyMesh").unwrap();
    let mesh = vm.defs.find(&mut vm.space, &mesh_path).unwrap().unwrap();
    let s_good_path = ObjectPath::parse("GD_ToyL5.ToyMesh:Sock_Good").unwrap();
    let s_good = vm.defs.find(&mut vm.space, &s_good_path).unwrap().unwrap();
    let s_bad_path = ObjectPath::parse("GD_ToyL5.ToyMesh:Sock_BadBone").unwrap();
    let s_bad = vm.defs.find(&mut vm.space, &s_bad_path).unwrap().unwrap();

    let object_c = vm.space.classes.by_path("Core.Object").unwrap();
    let vec_s = vm.space.classes.struct_by_path("Core.Object.Vector").unwrap();
    let rot_s = vm.space.classes.struct_by_path("Core.Object.Rotator").unwrap();

    let sock_map_s = {
        let f = vec![
            decl(&mut vm.space, "OriginalSocketName", PropKind::Name),
            decl(&mut vm.space, "MangledSocketName", PropKind::Name),
        ];
        vm.space
            .classes
            .define_struct("Engine.SkeletalMeshComponent.GestaltSocketMapping", None, f)
            .unwrap()
    };
    let gestalt_s = {
        let f = vec![decl(
            &mut vm.space,
            "SocketMappings",
            PropKind::Array(Box::new(PropKind::Struct(sock_map_s))),
        )];
        vm.space
            .classes
            .define_struct("Engine.SkeletalMeshComponent.GestaltDataStruct", None, f)
            .unwrap()
    };

    let obj_kind = PropKind::Object { class: object_c };
    let comp_c = vm
        .space
        .classes
        .define("Engine.ActorComponent", Some(object_c), vec![])
        .unwrap();
    let skel_comp_props = vec![
        decl(&mut vm.space, "SkeletalMesh", obj_kind),
        decl(&mut vm.space, "GestaltData", PropKind::Struct(gestalt_s)),
    ];
    let skel_comp_c = vm
        .space
        .classes
        .define("Engine.SkeletalMeshComponent", Some(comp_c), skel_comp_props)
        .unwrap();

    let p_sock = vec![
        decl(&mut vm.space, "InSocketName", PropKind::Name),
        decl_out(&mut vm.space, "OutLocation", PropKind::Struct(vec_s), false),
        decl_out(&mut vm.space, "OutRotation", PropKind::Struct(rot_s), true),
        decl_opt(&mut vm.space, "Space", PropKind::Int),
    ];
    let r_sock = decl(&mut vm.space, "ReturnValue", PropKind::Bool);
    register_native_decl(
        &mut vm,
        GET_SOCKET_WORLD_LOC_ROT,
        Some(skel_comp_c),
        "SkeletalMeshComponent.GetSocketWorldLocationAndRotation",
        p_sock,
        Some(r_sock),
    );
    register(&mut vm).unwrap();
    SkeletalMeshes::install(&mut vm, Box::new(ToySkeletonSource)).unwrap();

    let n_good_sock = vm.space.names.intern("MangledLootSocket");
    let n_good_bone = vm.space.names.intern("DropBone");
    let n_bad_sock = vm.space.names.intern("OrphanSocket");
    let n_missing_bone = vm.space.names.intern("NoSuchBone");

    write_prop(&mut vm, s_good, "SocketName", Value::Name(n_good_sock));
    write_prop(&mut vm, s_good, "BoneName", Value::Name(n_good_bone));
    write_prop(&mut vm, s_good, "RelativeScale", make_vec(vec_s, 1.0, 1.0, 1.0));

    write_prop(&mut vm, s_bad, "SocketName", Value::Name(n_bad_sock));
    write_prop(&mut vm, s_bad, "BoneName", Value::Name(n_missing_bone));
    write_prop(&mut vm, s_bad, "RelativeScale", make_vec(vec_s, 1.0, 1.0, 1.0));

    write_prop(
        &mut vm,
        mesh,
        "Sockets",
        make_array(vec![Value::Object(Some(s_good)), Value::Object(Some(s_bad))]),
    );

    SyntheticMeshEnv {
        vm,
        dir,
        mesh,
        skel_comp_c,
        vec_s,
        rot_s,
        sock_map_s,
        gestalt_s,
    }
}

#[test]
fn oracle_6_get_socket_world_loc_rot_miss_fast_path_and_match_layer_absent() {
    let mut env = synthetic_mesh_env();
    let comp = alloc(&mut env.vm, env.skel_comp_c, "SkelComp");

    let none_name = env.vm.space.names.intern("None");
    let orig_name = env.vm.space.names.intern("LootSocket");
    let mangled_name = env.vm.space.names.intern("MangledLootSocket");
    let unknown_name = env.vm.space.names.intern("DoesNotExist");
    let orphan_name = env.vm.space.names.intern("OrphanSocket");

    let non_zero_loc = make_vec(env.vec_s, 12.0, 34.0, 56.0);
    let non_zero_rot = make_rot(env.rot_s, 100, 200, 300);
    let zero_loc = make_vec(env.vec_s, 0.0, 0.0, 0.0);
    let zero_rot = make_rot(env.rot_s, 0, 0, 0);

    // 1. Missing SkeletalMesh -> false, zeroes OutLocation and OutRotation (works without bone-transform layer).
    let m0 = marks(&env.vm);
    let r = call(
        &mut env.vm,
        GET_SOCKET_WORLD_LOC_ROT,
        Some(comp),
        vec![Value::Name(orig_name), non_zero_loc.clone(), non_zero_rot.clone()],
    )
    .unwrap();
    assert_eq!(r.ret, Value::Bool(false));
    assert_eq!(r.outs[1], zero_loc);
    assert_eq!(r.outs[2], zero_rot);
    assert_eq!(marks(&env.vm), m0);

    // Attach the mesh and wire GestaltData.SocketMappings (LootSocket -> MangledLootSocket).
    write_prop(&mut env.vm, comp, "SkeletalMesh", Value::Object(Some(env.mesh)));
    let mapping = make_struct(
        env.sock_map_s,
        vec![Value::Name(orig_name), Value::Name(mangled_name)],
    );
    write_prop(
        &mut env.vm,
        comp,
        "GestaltData",
        make_struct(env.gestalt_s, vec![make_array(vec![mapping])]),
    );

    let m1 = marks(&env.vm);

    // 2. SocketName == None -> false, zeroes OutLocation (optional OutRotation omitted).
    let r = call(
        &mut env.vm,
        GET_SOCKET_WORLD_LOC_ROT,
        Some(comp),
        vec![Value::Name(none_name), non_zero_loc.clone()],
    )
    .unwrap();
    assert_eq!(r.ret, Value::Bool(false));
    assert_eq!(r.outs[1], zero_loc);

    // 3. Unknown socket name -> false, zeroes OutLocation and OutRotation.
    let r = call(
        &mut env.vm,
        GET_SOCKET_WORLD_LOC_ROT,
        Some(comp),
        vec![Value::Name(unknown_name), non_zero_loc.clone(), non_zero_rot.clone()],
    )
    .unwrap();
    assert_eq!(r.ret, Value::Bool(false));
    assert_eq!(r.outs[1], zero_loc);
    assert_eq!(r.outs[2], zero_rot);

    // 4. Socket exists, but its BoneName is missing from reference skeleton -> false, zeroes outputs.
    let r = call(
        &mut env.vm,
        GET_SOCKET_WORLD_LOC_ROT,
        Some(comp),
        vec![Value::Name(orphan_name), non_zero_loc.clone(), non_zero_rot.clone()],
    )
    .unwrap();
    assert_eq!(r.ret, Value::Bool(false));
    assert_eq!(r.outs[1], zero_loc);
    assert_eq!(r.outs[2], zero_rot);
    assert_eq!(marks(&env.vm), m1);

    // 5. Matching socket (via GestaltData remap) + valid bone -> typed LayerAbsent, zero writes/loads/logs.
    let ny = expect_not_yet(call(
        &mut env.vm,
        GET_SOCKET_WORLD_LOC_ROT,
        Some(comp),
        vec![Value::Name(orig_name), non_zero_loc, non_zero_rot],
    ));
    assert_eq!(ny.missing, Missing::LayerAbsent(BONE_TRANSFORM_LAYER));
    assert_eq!(marks(&env.vm), m1);

    // 6. SkeletalMeshComponent declaring no GestaltData -> VmError::Script, zero writes/loads/names/logs.
    {
        let mut space = ObjectSpace::new();
        let vec_s = {
            let f = vec![
                decl(&mut space, "X", PropKind::Float),
                decl(&mut space, "Y", PropKind::Float),
                decl(&mut space, "Z", PropKind::Float),
            ];
            space.classes.define_struct("Core.Object.Vector", None, f).unwrap()
        };
        let obj_c = space.classes.define("Core.Object", None, vec![]).unwrap();
        let comp_c = space.classes.define("Engine.ActorComponent", Some(obj_c), vec![]).unwrap();
        let skel_props = vec![decl(&mut space, "SkeletalMesh", PropKind::Object { class: obj_c })];
        let skel_c = space
            .classes
            .define("Engine.SkeletalMeshComponent", Some(comp_c), skel_props)
            .unwrap();
        let mut vm = Vm::new(
            space,
            DefStore::new_empty(),
            Rc::new(AttributeSystem::new_empty()),
            ParityMode::Off,
        );
        vm.stub_policy = StubPolicy::refuse_all();
        let params = vec![
            decl(&mut vm.space, "InSocketName", PropKind::Name),
            decl_out(&mut vm.space, "OutLocation", PropKind::Struct(vec_s), false),
        ];
        let ret = decl(&mut vm.space, "ReturnValue", PropKind::Bool);
        register_native_decl(
            &mut vm,
            GET_SOCKET_WORLD_LOC_ROT,
            Some(skel_c),
            "SkeletalMeshComponent.GetSocketWorldLocationAndRotation",
            params,
            Some(ret),
        );
        register(&mut vm).unwrap();
        let bare = alloc(&mut vm, skel_c, "BareSkelComp");
        let sock = vm.space.names.intern("LootSocket");
        let m_bare = marks(&vm);
        let err = call(
            &mut vm,
            GET_SOCKET_WORLD_LOC_ROT,
            Some(bare),
            vec![Value::Name(sock), make_vec(vec_s, 1.0, 2.0, 3.0)],
        )
        .unwrap_err();
        assert!(matches!(err, VmError::Script { .. }), "{err:?}");
        assert_eq!(marks(&vm), m_bare);
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Oracle 6b: Actor.SpawnForMap / ISpawnActor.SpawnForMap (7-arg stream, bNoCollisionFail = true)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn spawn_for_map_delegates_seven_arg_stream_and_honors_no_collision_fail() {
    let dir = std::env::temp_dir().join(format!(
        "ow-combat-l5-spawn-{}-{}",
        std::process::id(),
        TEMP_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);

    let core = {
        let mut t = ScriptToy::with_imports(&["Class", "ScriptStruct", "FloatProperty", "IntProperty"]);
        let obj = t.class("Object", 0);
        let vec = toy_struct(&mut t, obj, "Vector", None);
        t.prop("Float", vec, "X", 0, 0);
        t.prop("Float", vec, "Y", 0, 0);
        t.prop("Float", vec, "Z", 0, 0);
        let rot = toy_struct(&mut t, obj, "Rotator", None);
        t.prop("Int", rot, "Pitch", 0, 0);
        t.prop("Int", rot, "Yaw", 0, 0);
        t.prop("Int", rot, "Roll", 0, 0);
        t.build()
    };
    let engine = {
        let mut t = ScriptToy::with_imports(&[
            "Class",
            "BoolProperty",
            "ByteProperty",
            "FloatProperty",
            "ObjectProperty",
            "StructProperty",
            "ArrayProperty",
        ]);
        let core_p = t.p.add_import("Core", "Package", 0, "Core");
        let object = t.p.add_import("Core", "Class", core_p, "Object");
        let vec_imp = t.p.add_import("Core", "ScriptStruct", object, "Vector");
        let rot_imp = t.p.add_import("Core", "ScriptStruct", object, "Rotator");
        let actor = t.class("Actor", object);
        for b in [
            "bStatic",
            "bNoDelete",
            "bDeleteMe",
            "bCollideActors",
            "bCollideWorld",
            "bCollideWhenPlacing",
            "bShouldBaseAtStartup",
            "bMovable",
            "bNoEncroachCheck",
        ] {
            t.prop("Bool", actor, b, 0, 0);
        }
        for b in ["Role", "RemoteRole", "Physics"] {
            t.prop("Byte", actor, b, 0, 0);
        }
        t.prop("Float", actor, "CreationTime", 0, 0);
        for o in ["Owner", "Instigator", "WorldInfo", "Base"] {
            t.prop("Object", actor, o, 0, object);
        }
        t.prop("Struct", actor, "Location", 0, vec_imp);
        t.prop("Struct", actor, "Rotation", 0, rot_imp);
        toy_array_of(&mut t, actor, "Components", "Object", object);
        toy_array_of(&mut t, actor, "AllComponents", "Object", object);

        let wi = t.class("WorldInfo", actor);
        t.prop("Byte", wi, "NetMode", 0, 0);
        t.prop("Float", wi, "TimeSeconds", 0, 0);

        let pickup = t.class("ToyPickup", actor);
        let mut empty = ints(&[0]);
        empty.extend_from_slice(&t.none);
        t.p.add_export(pickup, "Default__ToyPickup", empty);
        t.build()
    };

    let files = [("Core.upk", core.as_slice()), ("Engine.upk", engine.as_slice())];
    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    vm.stub_policy = StubPolicy::refuse_all();

    // Reflect Engine.ToyPickup (and its Actor / WorldInfo chain) via its CDO.
    let _cdo = vm.defs.class_default(&mut vm.space, "Engine.ToyPickup").unwrap();
    let _wi_cdo = vm.defs.class_default(&mut vm.space, "Engine.WorldInfo").unwrap();
    let object_c = vm.space.classes.by_path("Core.Object").unwrap();
    let actor_c = vm.space.classes.by_path("Engine.Actor").unwrap();
    let world_info_c = vm.space.classes.by_path("Engine.WorldInfo").unwrap();
    let pickup_c = vm.space.classes.by_path("Engine.ToyPickup").unwrap();
    let vec_s = vm.space.classes.struct_by_path("Core.Object.Vector").unwrap();
    let rot_s = vm.space.classes.struct_by_path("Core.Object.Rotator").unwrap();

    let obj_kind = PropKind::Object { class: object_c };
    let class_k = PropKind::Class { meta: actor_c };
    for (path, owner, key) in [
        (ACTOR_SPAWN_FOR_MAP, Some(actor_c), "Actor.SpawnForMap"),
        (ISPAWN_ACTOR_SPAWN_FOR_MAP, None, "ISpawnActor.SpawnForMap"),
    ] {
        let p_sp = vec![
            decl(&mut vm.space, "SpawnClass", class_k.clone()),
            decl_opt(&mut vm.space, "SpawnOwner", obj_kind.clone()),
            decl_opt(&mut vm.space, "SpawnTag", PropKind::Name),
            decl_opt(&mut vm.space, "SpawnLocation", PropKind::Struct(vec_s)),
            decl_opt(&mut vm.space, "SpawnRotation", PropKind::Struct(rot_s)),
            decl_opt(&mut vm.space, "ActorTemplate", obj_kind.clone()),
            decl_opt(&mut vm.space, "bNoCollisionFail", PropKind::Bool),
        ];
        let r_sp = decl(&mut vm.space, "ReturnValue", obj_kind.clone());
        register_native_decl(&mut vm, path, owner, key, p_sp, Some(r_sp));
    }
    register(&mut vm).unwrap();

    let wi = alloc(&mut vm, world_info_c, "WorldInfo0");
    let spawner = alloc(&mut vm, actor_c, "SpawnerActor");
    let owner = alloc(&mut vm, actor_c, "OwnerActor");
    write_prop(&mut vm, spawner, "WorldInfo", Value::Object(Some(wi)));

    let mut actors = Actors::new(actor_c);
    actors.place_world_info(wi).unwrap();
    actors.place(spawner).unwrap();
    actors.place(owner).unwrap();
    vm.add_service(actors).unwrap();

    // Class = None returns Object(None) with zero writes.
    let before_none = marks(&vm);
    let r_none = call(
        &mut vm,
        ISPAWN_ACTOR_SPAWN_FOR_MAP,
        Some(spawner),
        vec![Value::Class(None)],
    )
    .unwrap();
    assert_eq!(r_none.ret, Value::Object(None));
    assert_eq!(marks(&vm), before_none);

    // Spawn via ISpawnActor.SpawnForMap with 7 arguments including bNoCollisionFail = true.
    let tag: NameId = vm.space.names.intern("DropTag");
    let loc = make_vec(vec_s, 10.0, 20.0, 30.0);
    let rot = make_rot(rot_s, 0, 16384, 0);
    let r = call(
        &mut vm,
        ISPAWN_ACTOR_SPAWN_FOR_MAP,
        Some(spawner),
        vec![
            Value::Class(Some(pickup_c)),
            Value::Object(Some(owner)),
            Value::Name(tag),
            loc.clone(),
            rot.clone(),
            Value::Object(None),
            Value::Bool(true),
        ],
    )
    .unwrap();
    let spawned = match r.ret {
        Value::Object(Some(o)) => o,
        other => panic!("expected spawned pickup ObjRef, got {other:?}"),
    };
    assert_eq!(read_prop(&vm, spawned, "Owner"), Value::Object(Some(owner)));
    assert_eq!(read_prop(&vm, spawned, "Location"), loc);
    assert_eq!(read_prop(&vm, spawned, "Rotation"), rot);

    // Also works through Engine.Actor.SpawnForMap, and accepts Value::None for bNoCollisionFail (matching Actor.Spawn).
    let r2 = call(
        &mut vm,
        ACTOR_SPAWN_FOR_MAP,
        Some(spawner),
        vec![
            Value::Class(Some(pickup_c)),
            Value::Object(None),
            Value::Name(tag),
            loc.clone(),
            rot.clone(),
            Value::Object(None),
            Value::Bool(true),
        ],
    )
    .unwrap();
    assert!(matches!(r2.ret, Value::Object(Some(_))));

    let r3 = call(
        &mut vm,
        ACTOR_SPAWN_FOR_MAP,
        Some(spawner),
        vec![
            Value::Class(Some(pickup_c)),
            Value::Object(None),
            Value::Name(tag),
            loc,
            rot,
            Value::Object(None),
            Value::None,
        ],
    )
    .unwrap();
    assert!(matches!(r3.ret, Value::Object(Some(_))));

    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------------------------------------------------
// Oracle 7: CylinderComponent.SetCylinderSize(NewRadius, NewHeight)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn oracle_7_cylinder_set_cylinder_size_parameter_order_and_static_refusal() {
    let mut fx = define_fixture(ParityMode::Off);
    let dynamic_owner = alloc(&mut fx.vm, fx.pickup_c, "DynamicPickup");
    write_prop(&mut fx.vm, dynamic_owner, "bStatic", Value::Bool(false));

    let cyl = alloc(&mut fx.vm, fx.cyl_c, "PickupCyl");
    write_prop(&mut fx.vm, cyl, "Owner", Value::Object(Some(dynamic_owner)));
    write_prop(&mut fx.vm, cyl, "bNeedsReattach", Value::Bool(false));

    // Distinct NewRadius (350.0) and NewHeight (48.5) verify argument order.
    call(
        &mut fx.vm,
        CYLINDER_SET_SIZE,
        Some(cyl),
        vec![Value::Float(350.0), Value::Float(48.5)],
    )
    .unwrap();
    assert_eq!(read_prop(&fx.vm, cyl, "CollisionRadius"), Value::Float(350.0));
    assert_eq!(read_prop(&fx.vm, cyl, "CollisionHeight"), Value::Float(48.5));
    assert_eq!(read_prop(&fx.vm, cyl, "bNeedsReattach"), Value::Bool(true));

    // Non-finite argument refuses with VmError::Script, write-free.
    let before_nan = marks(&fx.vm);
    assert!(matches!(
        call(
            &mut fx.vm,
            CYLINDER_SET_SIZE,
            Some(cyl),
            vec![Value::Float(f32::NAN), Value::Float(10.0)],
        ),
        Err(VmError::Script { .. })
    ));
    assert_eq!(marks(&fx.vm), before_nan);

    // Static owner refuses write-free via reattach_check (NotRead).
    let static_owner = alloc(&mut fx.vm, fx.actor_c, "StaticActor");
    write_prop(&mut fx.vm, static_owner, "bStatic", Value::Bool(true));
    write_prop(&mut fx.vm, cyl, "Owner", Value::Object(Some(static_owner)));
    write_prop(&mut fx.vm, cyl, "bNeedsReattach", Value::Bool(false));

    let before_static = marks(&fx.vm);
    let ny = expect_not_yet(call(
        &mut fx.vm,
        CYLINDER_SET_SIZE,
        Some(cyl),
        vec![Value::Float(12.0), Value::Float(34.0)],
    ));
    assert_eq!(ny.missing, Missing::LayerAbsent(ow_world::world::component_setters::SCENE_RENDER_LAYER));
    assert_eq!(marks(&fx.vm), before_static);
    assert_eq!(read_prop(&fx.vm, cyl, "CollisionRadius"), Value::Float(350.0));
    assert_eq!(read_prop(&fx.vm, cyl, "CollisionHeight"), Value::Float(48.5));
    assert_eq!(read_prop(&fx.vm, cyl, "bNeedsReattach"), Value::Bool(false));
}

// ---------------------------------------------------------------------------------------------------------------
// Oracle 8: ActorComponent.DetachFromAny, Actor.DetachComponent, SkeletalMeshComponent.DetachComponent
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn oracle_8_component_detach_natives() {
    let mut fx = define_fixture(ParityMode::Off);
    let actor = alloc(&mut fx.vm, fx.actor_c, "HolderActor");
    let c1 = alloc(&mut fx.vm, fx.comp_c, "Comp1");
    let c2 = alloc(&mut fx.vm, fx.comp_c, "Comp2");
    let c3 = alloc(&mut fx.vm, fx.comp_c, "Comp3");

    // 1. ActorComponent.DetachFromAny: !bAttached is exact no-op; bAttached refuses LayerAbsent.
    let m0 = marks(&fx.vm);
    call(&mut fx.vm, COMP_DETACH_FROM_ANY, Some(c1), vec![]).unwrap();
    assert_eq!(marks(&fx.vm), m0);

    write_prop(&mut fx.vm, c1, "bAttached", Value::Bool(true));
    let m_att = marks(&fx.vm);
    let ny = expect_not_yet(call(&mut fx.vm, COMP_DETACH_FROM_ANY, Some(c1), vec![]));
    assert_eq!(ny.missing, Missing::LayerAbsent(SCENE_DETACH_LAYER));
    assert_eq!(marks(&fx.vm), m_att);
    write_prop(&mut fx.vm, c1, "bAttached", Value::Bool(false));

    // 2. Actor.DetachComponent: removes all occurrences preserving order, clears Owner/Scene.
    write_prop(&mut fx.vm, c1, "Owner", Value::Object(Some(actor)));
    write_prop(&mut fx.vm, c2, "Owner", Value::Object(Some(actor)));
    write_prop(
        &mut fx.vm,
        actor,
        "Components",
        make_array(vec![
            Value::Object(Some(c2)),
            Value::Object(Some(c1)),
            Value::Object(Some(c3)),
            Value::Object(Some(c1)),
        ]),
    );

    // None or absent component is an exact no-op (zero writes).
    let absent = alloc(&mut fx.vm, fx.comp_c, "AbsentComp");
    let m_noop = marks(&fx.vm);
    call(&mut fx.vm, ACTOR_DETACH_COMPONENT, Some(actor), vec![Value::Object(None)]).unwrap();
    call(
        &mut fx.vm,
        ACTOR_DETACH_COMPONENT,
        Some(actor),
        vec![Value::Object(Some(absent))],
    )
    .unwrap();
    assert_eq!(marks(&fx.vm), m_noop);

    // Detach c1 -> removes both occurrences, leaves [c2, c3] in order, clears c1.Owner and c1.Scene.
    call(
        &mut fx.vm,
        ACTOR_DETACH_COMPONENT,
        Some(actor),
        vec![Value::Object(Some(c1))],
    )
    .unwrap();
    assert_eq!(
        read_prop(&fx.vm, actor, "Components"),
        make_array(vec![Value::Object(Some(c2)), Value::Object(Some(c3))])
    );
    assert_eq!(read_prop(&fx.vm, c1, "Owner"), Value::Object(None));
    assert_eq!(
        read_prop(&fx.vm, c1, "Scene"),
        make_struct(fx.pointer_s, vec![Value::Int(0)])
    );

    // Attached or non-zero Scene refuses LayerAbsent write-free.
    write_prop(&mut fx.vm, c2, "Scene", make_struct(fx.pointer_s, vec![Value::Int(7)]));
    let m_scene = marks(&fx.vm);
    let ny = expect_not_yet(call(
        &mut fx.vm,
        ACTOR_DETACH_COMPONENT,
        Some(actor),
        vec![Value::Object(Some(c2))],
    ));
    assert_eq!(ny.missing, Missing::LayerAbsent(SCENE_DETACH_LAYER));
    assert_eq!(marks(&fx.vm), m_scene);

    // 3. SkeletalMeshComponent.DetachComponent: removes FIRST matching Attachment, clears Owner/Scene
    //    and clears ParentAnimComponent when child is a SkeletalMeshComponent.
    let parent_skel = alloc(&mut fx.vm, fx.skel_comp_c, "ParentSkel");
    let child_skel = alloc(&mut fx.vm, fx.skel_comp_c, "ChildSkel");
    let bone_name = fx.vm.space.names.intern("HandBone");

    write_prop(&mut fx.vm, child_skel, "Owner", Value::Object(Some(actor)));
    write_prop(
        &mut fx.vm,
        child_skel,
        "ParentAnimComponent",
        Value::Object(Some(parent_skel)),
    );
    let att_c3 = make_struct(fx.attachment_s, vec![Value::Object(Some(c3)), Value::Name(bone_name)]);
    let att_child = make_struct(
        fx.attachment_s,
        vec![Value::Object(Some(child_skel)), Value::Name(bone_name)],
    );
    write_prop(
        &mut fx.vm,
        parent_skel,
        "Attachments",
        make_array(vec![att_c3.clone(), att_child.clone(), att_child.clone()]),
    );

    call(
        &mut fx.vm,
        SKEL_DETACH_COMPONENT,
        Some(parent_skel),
        vec![Value::Object(Some(child_skel))],
    )
    .unwrap();
    // Only FIRST matching entry removed -> [att_c3, att_child] remains.
    assert_eq!(
        read_prop(&fx.vm, parent_skel, "Attachments"),
        make_array(vec![att_c3, att_child])
    );
    assert_eq!(read_prop(&fx.vm, child_skel, "Owner"), Value::Object(None));
    assert_eq!(
        read_prop(&fx.vm, child_skel, "ParentAnimComponent"),
        Value::Object(None)
    );

    // Attached child refuses LayerAbsent write-free.
    write_prop(&mut fx.vm, child_skel, "bAttached", Value::Bool(true));
    let m_skel_att = marks(&fx.vm);
    let ny = expect_not_yet(call(
        &mut fx.vm,
        SKEL_DETACH_COMPONENT,
        Some(parent_skel),
        vec![Value::Object(Some(child_skel))],
    ));
    assert_eq!(ny.missing, Missing::LayerAbsent(SCENE_DETACH_LAYER));
    assert_eq!(marks(&fx.vm), m_skel_att);
}

// ---------------------------------------------------------------------------------------------------------------
// Oracle 9: WillowWeapon.NotifyWeaponBoneControl, PreRemoveNotify, SetViewDistanceScaleWeaponZoomFactor (R2)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn oracle_9_weapon_bone_control_and_r2_headless_presentation_setting() {
    let mut fx = define_fixture(ParityMode::Off);
    let wpn = alloc(&mut fx.vm, fx.weapon_c, "Weapon0");
    let mesh_comp = alloc(&mut fx.vm, fx.skel_comp_c, "WeaponMesh");
    let ctrl_unknown = alloc(&mut fx.vm, fx.object_c, "BoneCtrlUnknown");
    let ctrl_name = fx.vm.space.names.intern("ReloadCtrl");
    let none_name = fx.vm.space.names.intern("None");
    let barrel_name = fx.vm.space.names.intern("BarrelSpin");
    let flap_name = fx.vm.space.names.intern("SideFlap");
    let bone_name = fx.vm.space.names.intern("BoltSlide");

    // 1. NotifyWeaponBoneControl: empty WeaponPartBoneControllers is exact no-op.
    let m0 = marks(&fx.vm);
    call(
        &mut fx.vm,
        WEAPON_NOTIFY_BONE_CONTROL,
        Some(wpn),
        vec![Value::Name(ctrl_name), Value::Byte(1), Value::Byte(0)],
    )
    .unwrap();
    assert_eq!(marks(&fx.vm), m0);

    // Unknown IWeaponBoneController class outside 3-class census refuses with NotPorted (write-free).
    let entry_s = fx.bone_ctrl_entry_s;
    let unknown_entry = make_struct(
        entry_s,
        vec![Value::Object(Some(ctrl_unknown)), Value::Byte(0), Value::Byte(2)],
    );
    write_prop(&mut fx.vm, wpn, "WeaponPartBoneControllers", make_array(vec![unknown_entry]));
    let m_non_empty = marks(&fx.vm);
    let ny = expect_not_yet(call(
        &mut fx.vm,
        WEAPON_NOTIFY_BONE_CONTROL,
        Some(wpn),
        vec![Value::Name(none_name), Value::Byte(1)],
    ));
    assert_eq!(ny.missing, Missing::NotPorted);
    assert_eq!(marks(&fx.vm), m_non_empty);

    // Complete 3-class IWeaponBoneController dispatch across actions 0..=4, Filter, and ControlName (gaps 3.3).
    let lerp = alloc(&mut fx.vm, fx.lerp_ctrl_c, "Lerp0");
    write_prop(&mut fx.vm, lerp, "ControlName", Value::Name(barrel_name));
    write_prop(&mut fx.vm, lerp, "IncrementSize", Value::Float(0.5));
    write_prop(&mut fx.vm, lerp, "RotationRate", Value::Float(4.0));
    write_prop(&mut fx.vm, lerp, "bAdjustRotationRateByFireInterval", Value::Bool(true));
    write_prop(&mut fx.vm, lerp, "StartRotation", make_rot(fx.rot_s, 100, 200, 300));
    // Pitch 65536 * 0.5 = 32768 -> i16 truncation = -32768!
    write_prop(&mut fx.vm, lerp, "RotationExtent", make_rot(fx.rot_s, 65536, 16384, -8192));
    write_prop(&mut fx.vm, wpn, "FireInterval", Value::Float(0.25));

    let flap = alloc(&mut fx.vm, fx.flap_ctrl_c, "Flap0");
    write_prop(&mut fx.vm, flap, "ControlName", Value::Name(flap_name));
    write_prop(&mut fx.vm, flap, "BlendPercent", Value::Float(0.75));
    write_prop(&mut fx.vm, flap, "BlendPercentRate", Value::Float(2.0));
    write_prop(&mut fx.vm, flap, "BlendPercentRateDelay", Value::Float(0.5));
    write_prop(&mut fx.vm, flap, "BoneRotation", make_rot(fx.rot_s, 11, 22, 33));

    let rot_bone = alloc(&mut fx.vm, fx.rot_bone_ctrl_c, "RotBone0");
    write_prop(&mut fx.vm, rot_bone, "ControlName", Value::Name(bone_name));
    write_prop(&mut fx.vm, rot_bone, "BlendPercent", Value::Float(0.5));
    write_prop(&mut fx.vm, rot_bone, "BoneRotation", make_rot(fx.rot_s, 5, 6, 7));

    let entries = vec![
        make_struct(entry_s, vec![Value::Object(None), Value::Byte(0), Value::Byte(0)]),
        make_struct(entry_s, vec![Value::Object(Some(lerp)), Value::Byte(0), Value::Byte(1)]),
        make_struct(entry_s, vec![Value::Object(Some(flap)), Value::Byte(0), Value::Byte(2)]),
        make_struct(entry_s, vec![Value::Object(Some(rot_bone)), Value::Byte(0), Value::Byte(3)]),
    ];
    write_prop(&mut fx.vm, wpn, "WeaponPartBoneControllers", make_array(entries));

    // Action 0 with wildcard Filter (omitted = 255) & None name: updates LerpSingleBone only (Flap/RotBone are no-op).
    call(
        &mut fx.vm,
        WEAPON_NOTIFY_BONE_CONTROL,
        Some(wpn),
        vec![Value::Name(none_name), Value::Byte(0)],
    )
    .unwrap();
    assert_eq!(
        read_prop(&fx.vm, lerp, "DestinationRotation"),
        make_rot(fx.rot_s, 100 - 32768, 200 + 8192, 300 - 4096)
    );
    assert_eq!(read_prop(&fx.vm, lerp, "RemainingRotations"), Value::Float(0.5));
    assert_eq!(read_prop(&fx.vm, lerp, "CurrentRotationRate"), Value::Float(16.0));
    assert_eq!(read_prop(&fx.vm, flap, "BlendPercent"), Value::Float(0.75), "Action 0 no-op on Flap");

    // Action 0 with bAdjustRotationRateByFireInterval = false (or FireInterval == 0) keeps RotationRate unchanged.
    write_prop(&mut fx.vm, lerp, "IncrementSize", Value::Float(-0.25));
    write_prop(&mut fx.vm, wpn, "FireInterval", Value::Float(0.0));
    call(
        &mut fx.vm,
        WEAPON_NOTIFY_BONE_CONTROL,
        Some(wpn),
        vec![Value::Name(barrel_name), Value::Byte(0), Value::Byte(1)],
    )
    .unwrap();
    assert_eq!(read_prop(&fx.vm, lerp, "RemainingRotations"), Value::Float(0.25));
    assert_eq!(read_prop(&fx.vm, lerp, "CurrentRotationRate"), Value::Float(4.0));

    // Action 1 filtered to SourcePartType == 2: resets Flap only, leaves RotBone untouched.
    call(
        &mut fx.vm,
        WEAPON_NOTIFY_BONE_CONTROL,
        Some(wpn),
        vec![Value::Name(none_name), Value::Byte(1), Value::Byte(2)],
    )
    .unwrap();
    assert_eq!(read_prop(&fx.vm, flap, "BlendPercent"), Value::Float(0.0));
    assert_eq!(read_prop(&fx.vm, flap, "BlendPercentRate"), Value::Float(0.0));
    assert_eq!(read_prop(&fx.vm, flap, "BlendPercentRateDelay"), Value::Float(0.0));
    assert_eq!(read_prop(&fx.vm, flap, "BoneRotation"), make_rot(fx.rot_s, 0, 0, 0));
    assert_eq!(read_prop(&fx.vm, rot_bone, "BlendPercent"), Value::Float(0.5), "filtered out");

    // Action 1 by ControlName == BoltSlide resets RotBone; Actions 2 & 3 toggle bPaused; Action 4 is no-op.
    call(
        &mut fx.vm,
        WEAPON_NOTIFY_BONE_CONTROL,
        Some(wpn),
        vec![Value::Name(bone_name), Value::Byte(1)],
    )
    .unwrap();
    assert_eq!(read_prop(&fx.vm, rot_bone, "BlendPercent"), Value::Float(0.0));
    assert_eq!(read_prop(&fx.vm, rot_bone, "BoneRotation"), make_rot(fx.rot_s, 0, 0, 0));
    call(
        &mut fx.vm,
        WEAPON_NOTIFY_BONE_CONTROL,
        Some(wpn),
        vec![Value::Name(none_name), Value::Byte(2)],
    )
    .unwrap();
    assert_eq!(read_prop(&fx.vm, flap, "bPaused"), Value::Bool(true));
    assert_eq!(read_prop(&fx.vm, rot_bone, "bPaused"), Value::Bool(true));
    call(
        &mut fx.vm,
        WEAPON_NOTIFY_BONE_CONTROL,
        Some(wpn),
        vec![Value::Name(flap_name), Value::Byte(3)],
    )
    .unwrap();
    assert_eq!(read_prop(&fx.vm, flap, "bPaused"), Value::Bool(false));
    assert_eq!(read_prop(&fx.vm, rot_bone, "bPaused"), Value::Bool(true));
    let m_act4 = marks(&fx.vm);
    call(
        &mut fx.vm,
        WEAPON_NOTIFY_BONE_CONTROL,
        Some(wpn),
        vec![Value::Name(none_name), Value::Byte(4)],
    )
    .unwrap();
    assert_eq!(marks(&fx.vm), m_act4, "Action >= 4 is exact no-op");

    // Write-free preflight: a later unloaded controller refuses NotPorted without mutating an earlier matching entry.
    let lazy_ctrl = alloc_unloaded(&mut fx.vm, fx.flap_ctrl_c, "LazyFlap");
    write_prop(
        &mut fx.vm,
        wpn,
        "WeaponPartBoneControllers",
        make_array(vec![
            make_struct(entry_s, vec![Value::Object(Some(flap)), Value::Byte(0), Value::Byte(2)]),
            make_struct(entry_s, vec![Value::Object(Some(lazy_ctrl)), Value::Byte(0), Value::Byte(2)]),
        ]),
    );
    let m_pre = marks(&fx.vm);
    let ny = expect_not_yet(call(
        &mut fx.vm,
        WEAPON_NOTIFY_BONE_CONTROL,
        Some(wpn),
        vec![Value::Name(none_name), Value::Byte(2)],
    ));
    assert_eq!(ny.missing, Missing::NotPorted);
    assert_eq!(read_prop(&fx.vm, flap, "bPaused"), Value::Bool(false), "earlier entry untouched");
    assert_eq!(marks(&fx.vm), m_pre);

    // Truncated non-empty runtime controller preserves HeapError::SlotMissing (not misclassified as NotPorted).
    let trunc_flap = alloc(&mut fx.vm, fx.flap_ctrl_c, "TruncFlap");
    fx.vm.space.heap.get_mut(trunc_flap).unwrap().slots.truncate(1);
    write_prop(
        &mut fx.vm,
        wpn,
        "WeaponPartBoneControllers",
        make_array(vec![make_struct(
            entry_s,
            vec![Value::Object(Some(trunc_flap)), Value::Byte(0), Value::Byte(2)],
        )]),
    );
    let m_trunc = marks(&fx.vm);
    assert!(matches!(
        call(
            &mut fx.vm,
            WEAPON_NOTIFY_BONE_CONTROL,
            Some(wpn),
            vec![Value::Name(none_name), Value::Byte(2)],
        ),
        Err(VmError::Heap(ow_object::heap::HeapError::SlotMissing { .. }))
    ));
    assert_eq!(marks(&fx.vm), m_trunc);
    let m_non_empty = marks(&fx.vm);

    // 2. PreRemoveNotify: Mesh == None is exact no-op even with R2 off.
    call(
        &mut fx.vm,
        WEAPON_PRE_REMOVE_NOTIFY,
        Some(wpn),
        vec![Value::Object(None)],
    )
    .unwrap();
    assert_eq!(marks(&fx.vm), m_non_empty);

    // Non-None Mesh refuses LayerAbsent without R2.
    let ny = expect_not_yet(call(
        &mut fx.vm,
        WEAPON_PRE_REMOVE_NOTIFY,
        Some(wpn),
        vec![Value::Object(Some(mesh_comp))],
    ));
    assert_eq!(ny.missing, Missing::LayerAbsent(RENDERING_OVERLAY_LAYER));
    assert_eq!(marks(&fx.vm), m_non_empty);

    // 3. SetViewDistanceScaleWeaponZoomFactor refuses LayerAbsent without R2; Inf refuses Script.
    let ny = expect_not_yet(call(
        &mut fx.vm,
        WEAPON_SET_VIEW_DIST_ZOOM,
        Some(wpn),
        vec![Value::Float(1.0)],
    ));
    assert_eq!(ny.missing, Missing::LayerAbsent(RENDERING_OVERLAY_LAYER));
    assert!(matches!(
        call(
            &mut fx.vm,
            WEAPON_SET_VIEW_DIST_ZOOM,
            Some(wpn),
            vec![Value::Float(f32::INFINITY)],
        ),
        Err(VmError::Script { .. })
    ));
    assert_eq!(marks(&fx.vm), m_non_empty);

    // 4. Turn on R2 headless presentation setting: setup logs once, both calls succeed and log UNVERIFIED lines.
    enable_headless_weapon_presentation_no_op(&mut fx.vm).unwrap();
    assert!(
        fx.vm
            .log
            .iter()
            .any(|l| l == HEADLESS_WEAPON_PRESENTATION_INPUT)
    );

    let before_r2_calls = marks(&fx.vm);
    call(
        &mut fx.vm,
        WEAPON_PRE_REMOVE_NOTIFY,
        Some(wpn),
        vec![Value::Object(Some(mesh_comp))],
    )
    .unwrap();
    call(
        &mut fx.vm,
        WEAPON_SET_VIEW_DIST_ZOOM,
        Some(wpn),
        vec![Value::Float(1.25)],
    )
    .unwrap();

    // Zero heap writes, zero loads; two labelled UNVERIFIED log lines appended.
    assert_eq!(fx.vm.space.heap.committed_writes(), before_r2_calls.writes);
    assert_eq!(fx.vm.defs.load_transitions(), before_r2_calls.loads);
    assert_eq!(fx.vm.log.len(), before_r2_calls.logs + 2);
    assert_eq!(fx.vm.log[before_r2_calls.logs], PRE_REMOVE_NOTIFY_HEADLESS_LINE);
    assert!(fx.vm.log[before_r2_calls.logs + 1].starts_with(VIEW_DISTANCE_SCALE_HEADLESS_PREFIX));
    assert!(fx.vm.log[before_r2_calls.logs + 1].contains("UNVERIFIED"));
}

// ---------------------------------------------------------------------------------------------------------------
// Oracle 10: WillowPickup.InitializeRBPhysics (R3) and WillowPickup.DestroyPickupParticles
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn oracle_10_pickup_initialize_rb_physics_and_destroy_particles() {
    let mut fx = define_fixture(ParityMode::Off);
    let pickup = alloc(&mut fx.vm, fx.pickup_c, "Pickup0");
    let particle = alloc(&mut fx.vm, fx.comp_c, "ParticleComp");
    let other_comp = alloc(&mut fx.vm, fx.comp_c, "OtherComp");

    // 1. InitializeRBPhysics: refuses LayerAbsent by default when !bDeleteMe.
    let m0 = marks(&fx.vm);
    let ny = expect_not_yet(call(&mut fx.vm, PICKUP_INIT_RB_PHYSICS, Some(pickup), vec![]));
    assert_eq!(ny.missing, Missing::LayerAbsent(RIGID_BODY_PHYSICS_LAYER));
    assert_eq!(marks(&fx.vm), m0);

    // When bDeleteMe == true, returns early cleanly without needing physics.
    write_prop(&mut fx.vm, pickup, "bDeleteMe", Value::Bool(true));
    let m_del = marks(&fx.vm);
    call(&mut fx.vm, PICKUP_INIT_RB_PHYSICS, Some(pickup), vec![]).unwrap();
    assert_eq!(marks(&fx.vm), m_del);
    write_prop(&mut fx.vm, pickup, "bDeleteMe", Value::Bool(false));

    // Enabling R3 (or #574's ow_inventory::pickup_take::enable_at_rest_body_pose) turns InitializeRBPhysics into
    // a logged physics-layer no-op with zero heap writes.
    enable_pickup_at_rest_rb_no_op(&mut fx.vm).unwrap();
    assert!(fx.vm.log.iter().any(|l| l == PICKUP_AT_REST_RB_INPUT));
    let before_rb = marks(&fx.vm);
    call(&mut fx.vm, PICKUP_INIT_RB_PHYSICS, Some(pickup), vec![]).unwrap();
    assert_eq!(fx.vm.space.heap.committed_writes(), before_rb.writes);
    assert_eq!(fx.vm.defs.load_transitions(), before_rb.loads);
    assert_eq!(fx.vm.log.len(), before_rb.logs + 1);
    assert_eq!(fx.vm.log[before_rb.logs], INIT_RB_PHYSICS_HEADLESS_LINE);

    // 2. DestroyPickupParticles: exact no-op when PickupParticleComponent == None.
    let m_none = marks(&fx.vm);
    call(&mut fx.vm, PICKUP_DESTROY_PARTICLES, Some(pickup), vec![]).unwrap();
    assert_eq!(marks(&fx.vm), m_none);

    // When non-None and bAttached: refuses LayerAbsent write-free (PickupParticleComponent stays intact).
    write_prop(&mut fx.vm, particle, "Owner", Value::Object(Some(pickup)));
    write_prop(&mut fx.vm, particle, "bAttached", Value::Bool(true));
    write_prop(
        &mut fx.vm,
        pickup,
        "Components",
        make_array(vec![Value::Object(Some(other_comp)), Value::Object(Some(particle))]),
    );
    write_prop(
        &mut fx.vm,
        pickup,
        "PickupParticleComponent",
        Value::Object(Some(particle)),
    );
    let m_att = marks(&fx.vm);
    let ny = expect_not_yet(call(&mut fx.vm, PICKUP_DESTROY_PARTICLES, Some(pickup), vec![]));
    assert_eq!(ny.missing, Missing::LayerAbsent(SCENE_DETACH_LAYER));
    assert_eq!(marks(&fx.vm), m_att);
    assert_eq!(
        read_prop(&fx.vm, pickup, "PickupParticleComponent"),
        Value::Object(Some(particle))
    );

    // When non-None and !bAttached: removes particle from Components, clears Owner/Scene, sets field to None.
    write_prop(&mut fx.vm, particle, "bAttached", Value::Bool(false));
    call(&mut fx.vm, PICKUP_DESTROY_PARTICLES, Some(pickup), vec![]).unwrap();
    assert_eq!(
        read_prop(&fx.vm, pickup, "Components"),
        make_array(vec![Value::Object(Some(other_comp))])
    );
    assert_eq!(read_prop(&fx.vm, particle, "Owner"), Value::Object(None));
    assert_eq!(
        read_prop(&fx.vm, particle, "Scene"),
        make_struct(fx.pointer_s, vec![Value::Int(0)])
    );
    assert_eq!(
        read_prop(&fx.vm, pickup, "PickupParticleComponent"),
        Value::Object(None)
    );
}

#[test]
fn notify_weapon_bone_control_rejects_non_finite_floats_and_overflow_write_free() {
    let mut fx = define_fixture(ParityMode::Off);
    let wpn = alloc(&mut fx.vm, fx.weapon_c, "WpnFin");
    let lerp = alloc(&mut fx.vm, fx.lerp_ctrl_c, "LerpFin");
    let none_name = fx.vm.space.names.intern("None");
    let entry_s = fx.bone_ctrl_entry_s;

    write_prop(
        &mut fx.vm,
        wpn,
        "WeaponPartBoneControllers",
        make_array(vec![make_struct(
            entry_s,
            vec![Value::Object(Some(lerp)), Value::Byte(0), Value::Byte(1)],
        )]),
    );
    write_prop(&mut fx.vm, lerp, "bAdjustRotationRateByFireInterval", Value::Bool(true));

    // 1. Non-finite FireInterval -> VmError::Script, zero writes.
    write_prop(&mut fx.vm, wpn, "FireInterval", Value::Float(f32::NAN));
    write_prop(&mut fx.vm, lerp, "IncrementSize", Value::Float(1.0));
    write_prop(&mut fx.vm, lerp, "RotationRate", Value::Float(10.0));
    let m0 = marks(&fx.vm);
    let err = call(&mut fx.vm, WEAPON_NOTIFY_BONE_CONTROL, Some(wpn), vec![Value::Name(none_name), Value::Byte(0)]).unwrap_err();
    assert!(matches!(err, VmError::Script { ref message, .. } if message.contains("FireInterval")), "{err:?}");
    assert_eq!(marks(&fx.vm), m0);

    // 2. Non-finite IncrementSize -> VmError::Script, zero writes.
    write_prop(&mut fx.vm, wpn, "FireInterval", Value::Float(0.25));
    write_prop(&mut fx.vm, lerp, "IncrementSize", Value::Float(f32::INFINITY));
    let m1 = marks(&fx.vm);
    let err = call(&mut fx.vm, WEAPON_NOTIFY_BONE_CONTROL, Some(wpn), vec![Value::Name(none_name), Value::Byte(0)]).unwrap_err();
    assert!(matches!(err, VmError::Script { ref message, .. } if message.contains("IncrementSize")), "{err:?}");
    assert_eq!(marks(&fx.vm), m1);

    // 3. Finite RotationRate / tiny FireInterval overflowing to Inf -> VmError::Script, zero writes.
    write_prop(&mut fx.vm, wpn, "FireInterval", Value::Float(0.5));
    write_prop(&mut fx.vm, lerp, "IncrementSize", Value::Float(1.0));
    write_prop(&mut fx.vm, lerp, "RotationRate", Value::Float(f32::MAX));
    let m2 = marks(&fx.vm);
    let err = call(&mut fx.vm, WEAPON_NOTIFY_BONE_CONTROL, Some(wpn), vec![Value::Name(none_name), Value::Byte(0)]).unwrap_err();
    assert!(matches!(err, VmError::Script { ref message, .. } if message.contains("CurrentRotationRate")), "{err:?}");
    assert_eq!(marks(&fx.vm), m2);
}

#[test]
fn class_checks_precede_residency_and_control_name_lookup() {
    let mut fx = define_fixture(ParityMode::Off);

    // 1. GetUniqueID: slotless Engine.Weapon returns 0 (reads no properties); slotless non-inventory fails as Script;
    //    slotless WillowWeapon refuses NotPorted.
    let unloaded_engine_wpn = alloc_unloaded(&mut fx.vm, fx.engine_weapon_c, "UnloadedEngineWpn");
    assert_eq!(
        call(&mut fx.vm, INV_GET_UNIQUE_ID, Some(unloaded_engine_wpn), vec![]).unwrap().ret,
        Value::Int(0)
    );
    let unloaded_actor = alloc_unloaded(&mut fx.vm, fx.actor_c, "UnloadedActor");
    assert!(matches!(
        call(&mut fx.vm, INV_GET_UNIQUE_ID, Some(unloaded_actor), vec![]),
        Err(VmError::Script { .. })
    ));
    let unloaded_wpn = alloc_unloaded(&mut fx.vm, fx.weapon_c, "UnloadedWillowWpn");
    let ny = expect_not_yet(call(&mut fx.vm, INV_GET_UNIQUE_ID, Some(unloaded_wpn), vec![]));
    assert_eq!(ny.missing, Missing::NotPorted);

    // 2. NotifyWeaponBoneControl: unknown controller class without ControlName still refuses NotPorted even when
    //    BoneControlName != None, and slotless non-WillowWeapon receiver fails as Script.
    let wpn = alloc(&mut fx.vm, fx.weapon_c, "WpnOrder");
    let unknown_ctrl = alloc(&mut fx.vm, fx.object_c, "UnknownNoControlName");
    let named = fx.vm.space.names.intern("BarrelSpin");
    let entry_s = fx.bone_ctrl_entry_s;
    write_prop(
        &mut fx.vm,
        wpn,
        "WeaponPartBoneControllers",
        make_array(vec![make_struct(
            entry_s,
            vec![Value::Object(Some(unknown_ctrl)), Value::Byte(0), Value::Byte(1)],
        )]),
    );
    let ny = expect_not_yet(call(
        &mut fx.vm,
        WEAPON_NOTIFY_BONE_CONTROL,
        Some(wpn),
        vec![Value::Name(named), Value::Byte(0)],
    ));
    assert_eq!(ny.missing, Missing::NotPorted);

    assert!(matches!(
        call(
            &mut fx.vm,
            WEAPON_NOTIFY_BONE_CONTROL,
            Some(unloaded_actor),
            vec![Value::Name(named), Value::Byte(0)],
        ),
        Err(VmError::Script { .. })
    ));
}

/// Skip-guard hardening (#976): direct, cooked-archetype-inherited, and runtime-archetype-inherited decode skips on
/// `DefinitionData` (`GetUniqueID`) and `WeaponPartBoneControllers` (`NotifyWeaponBoneControl`) refuse write-free with
/// `Missing::NotRead`, and an undefined receiver class stub refuses write-free with `Missing::NotPorted`.
#[test]
fn decode_skipped_inventory_and_bone_control_properties_refuse_write_free() {
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::script::ScriptToy;
    use ow_package::testkit::{Export, ints};

    // 1. Undefined receiver class stub refuses write-free with `NotPorted`.
    {
        let mut fx = define_fixture(ParityMode::Off);
        let undef_cls = fx.vm.space.classes.declare("Test.UndefinedInvStub").unwrap();
        let wpn = alloc(&mut fx.vm, fx.weapon_c, "WpnUndef");
        fx.vm.space.heap.get_mut(wpn).unwrap().class = undef_cls;
        let before = marks(&fx.vm);
        let ny = expect_not_yet(call(&mut fx.vm, INV_GET_UNIQUE_ID, Some(wpn), vec![]));
        assert_eq!(ny.missing, Missing::NotPorted);
        assert!(ny.what.contains("undefined class layout"), "{ny:?}");
        assert_eq!(marks(&fx.vm), before);
    }

    // 2. Direct, cooked-archetype-inherited, and runtime-archetype-inherited decode skips via a synthetic UPK.
    let mut t = ScriptToy::with_imports(&[
        "Class",
        "ScriptStruct",
        "IntProperty",
        "ByteProperty",
        "ObjectProperty",
        "ArrayProperty",
        "StructProperty",
    ]);
    let object = t.class("Object", 0);
    let def_data = ow_package::testkit::reflect::toy_struct(&mut t, object, "WeaponDefinitionData", None);
    t.prop("Int", def_data, "UniqueId", 0, 0);
    let bc_entry = ow_package::testkit::reflect::toy_struct(&mut t, object, "WeaponPartBoneController", None);
    t.prop("Object", bc_entry, "BoneController", 0, object);
    t.prop("Byte", bc_entry, "SourcePartType", 0, 0);
    let wpn = t.class("WillowWeapon", object);
    t.prop("Struct", wpn, "DefinitionData", 0, def_data);
    let bc_elem = t.prop("Struct", 0, "BCElem", 0, bc_entry);
    t.prop("Array", wpn, "WeaponPartBoneControllers", 0, bc_elem);

    let mut bad_wpn = ints(&[0]);
    bad_wpn.extend_from_slice(&t.p.str_tag("DefinitionData", "bad-type"));
    bad_wpn.extend_from_slice(&t.p.str_tag("WeaponPartBoneControllers", "bad-type"));
    bad_wpn.extend_from_slice(&t.none);
    let skipped_wpn = t.p.add_export(wpn, "SkippedWeapon", bad_wpn);
    let mut inh_pl = ints(&[0]);
    inh_pl.extend_from_slice(&t.none);
    let mut inh_exp = Export::new(wpn, "InheritedSkippedWeapon", inh_pl);
    inh_exp.archetype = skipped_wpn;
    t.p.add_export_with(inh_exp);
    let mut clean_pl = ints(&[0]);
    let mut def_body = Vec::new();
    def_body.extend_from_slice(&t.p.tag("UniqueId", "IntProperty", &42i32.to_le_bytes()));
    def_body.extend_from_slice(&t.none);
    clean_pl.extend_from_slice(&t.p.struct_tag("DefinitionData", "WeaponDefinitionData", &def_body));
    clean_pl.extend_from_slice(&t.p.tag("WeaponPartBoneControllers", "ArrayProperty", &0u32.to_le_bytes()));
    clean_pl.extend_from_slice(&t.none);
    let mut clean_exp = Export::new(wpn, "CleanOverrideWeapon", clean_pl);
    clean_exp.archetype = skipped_wpn;
    t.p.add_export_with(clean_exp);

    let bytes = t.build();
    let dir = std::env::temp_dir().join(format!("ow-combat-l5-skip-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let defs = DefStore::from_synthetic(&dir, &[("WillowGame.upk", &bytes)], IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let _wpn_cls = vm.find_class("WillowGame.WillowWeapon").unwrap();
    let w_d = vm.defs.find(&mut vm.space, &ObjectPath::parse("WillowGame.SkippedWeapon").unwrap()).unwrap().unwrap();
    let w_i = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("WillowGame.InheritedSkippedWeapon").unwrap())
        .unwrap()
        .unwrap();
    let w_clean = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("WillowGame.CleanOverrideWeapon").unwrap())
        .unwrap()
        .unwrap();
    let none_name = vm.space.names.intern("None");

    for w in [w_d, w_i] {
        let before = marks(&vm);
        match get_unique_id(&vm, w).unwrap_err() {
            VmError::NotYet(ny) => {
                assert_eq!(ny.missing, Missing::NotRead);
                assert!(ny.what.contains("DefinitionData"), "{ny:?}");
            }
            other => panic!("expected NotRead on skipped DefinitionData, got {other:?}"),
        }
        match notify_weapon_bone_control(&mut vm, w, none_name, 0, 255).unwrap_err() {
            VmError::NotYet(ny) => {
                assert_eq!(ny.missing, Missing::NotRead);
                assert!(ny.what.contains("WeaponPartBoneControllers"), "{ny:?}");
            }
            other => panic!("expected NotRead on skipped WeaponPartBoneControllers, got {other:?}"),
        }
        assert_eq!(marks(&vm), before);
    }
    // Clean whole-slot overrides clear ancestor taint (delegating directly to DefStore::is_skipped_or_inherited).
    assert_eq!(get_unique_id(&vm, w_clean).unwrap(), 42);
    assert!(notify_weapon_bone_control(&mut vm, w_clean, none_name, 0, 255).is_ok());
    let _ = std::fs::remove_dir_all(&dir);
}
