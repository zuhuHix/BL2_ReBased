//! `InitializeBodyComposition` on invented classes and structs (AGENTS.md rule 9: invented values; the class, struct,
//! field and enum names are the packages'), through the pawn wrapper (`InitializePawnMeshes`) and the script native.
//! Graded by the `VmError` variant and the `NotYet` kind. The note is NATIVE_INITIALIZE_BODY_COMPOSITION.md at 87c8b9cd.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::AttributeSystem;
use ow_core::notyet::Missing;
use ow_core::{ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, FuncId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_package::testkit::reflect::{toy_array_of, toy_struct};
use ow_package::testkit::script::{FunctionSpec, ScriptToy};
use ow_vm::api::{FunctionDecl, Vm};
use ow_vm::error::VmError;

use super::*;

static NEXT: AtomicU32 = AtomicU32::new(0);

thread_local! {
    /// Review r1 of #641, item 2: build the toy `Attachment` with a rotation whose `Yaw` is a float, a destination the
    /// socket attach's int write cannot take.
    static ODD_ATTACHMENT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

struct Env {
    vm: Vm,
    dir: PathBuf,
    object: ClassId,
    pawn: ClassId,
    body: ClassId,
    cylinder: ClassId,
    skeletal: ClassId,
    union: StructId,
    body_union: StructId,
    component_data: StructId,
    composition: StructId,
    wrapper: FuncId,
    /// The rendering hooks' classes (lane IMPL-BODYCOMP-RENDER-HOOKS): a plain `Engine.ActorComponent`, an
    /// `Engine.PlayerController`, a package component that implements `WillowGame.IGearLikenessConsumer` (by the
    /// structural rule: these synthetic class bodies do not decode), and a cylinder that declares the deferred
    /// reattach's fields (the package's `PrimitiveComponent` does not, so `SetOwnerNoSee`'s planner refuses it).
    actor_component: ClassId,
    player_controller: ClassId,
    likeness: ClassId,
    reattach_cylinder: ClassId,
    /// Hook 2's classes (lane IMPL-BODYCOMP-HOOK2-PAWN-TEST, section 6 of the note): `WillowGame.WillowPlayerPawn`,
    /// hand-declared and marked native (as `WillowGame.WillowPawn` is here), and the package's
    /// `WillowGame.WillowPlayerController`.
    player_pawn: ClassId,
    willow_pc: ClassId,
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn decl(vm: &mut Vm, name: &str, kind: PropKind) -> PropertyDecl {
    PropertyDecl::new(vm.space.names.intern(name), kind)
}

fn class(vm: &mut Vm, path: &str, base: ClassId, props: &[(&str, PropKind)]) -> ClassId {
    let props = props.iter().map(|(n, k)| decl(vm, n, k.clone())).collect();
    vm.space.classes.define(path, Some(base), props).unwrap()
}

fn strukt(vm: &mut Vm, path: &str, props: &[(&str, PropKind)]) -> StructId {
    let props = props.iter().map(|(n, k)| decl(vm, n, k.clone())).collect();
    vm.space.classes.define_struct(path, None, props).unwrap()
}

/// The type enum: the note's names, at the positions the note gives for the ones it numbers.
const TYPES: [&str; 13] = [
    "IDT_Bool", "IDT_Int", "IDT_Float", "IDT_Vector", "IDT_Object", "IDT_ActorComponent", "IDT_String", "IDT_ActorTemplate",
    "IDT_Actor", "IDT_Switch", "IDT_PickupTemplate", "IDT_CustomHead", "IDT_CustomSkin",
];
const COMPONENT: u8 = 5;
const SWITCH: u8 = 9;
const HEAD: u8 = 11;
const ACTOR_TEMPLATE: u8 = 7;

const FLAGS: [&str; 5] = ["CollideActors", "BlockActors", "BlockRigidBody", "BlockNonZeroExtent", "BlockZeroExtent"];

fn env() -> Env {
    env_with(true)
}

/// The fixture; with `reattach`, the pawn class has the canonical `WillowPawn.ReattachWeapons` (a hand-declared class
/// gets it through `Vm::declare_method`).
fn env_with(reattach: bool) -> Env {
    env_opts(Opts { reattach, ..Opts::default() })
}

/// The rendering hooks' malformed-field options (lane IMPL-BODYCOMP-RENDER-HOOKS, review of #657, LOW 3).
#[derive(Clone, Copy)]
struct Opts {
    reattach: bool,
    /// The pawn class declares `HeadMesh`.
    head_mesh: bool,
    /// The pawn's `Controller` declared as an int.
    controller_int: bool,
    /// The pawn's `LightEnvironment` declared as an int.
    light_int: bool,
    /// `PrimitiveComponent`'s `bOwnerNoSee` and `bAcceptsLights` declared as ints.
    flags_int: bool,
    /// `WillowPlayerController`'s `bBehindView` declared as an int (lane IMPL-BODYCOMP-HOOK2-PAWN-TEST).
    behind_view_int: bool,
    /// `WillowPlayerController` declares no `bViewingThirdPersonMenu`.
    no_third_person_menu: bool,
    /// `PrimitiveComponent`'s own `LightEnvironment` declared as an int (hook 3's planner, lane IMPL-HOOK3-ARRAY-CHECK).
    component_light_int: bool,
    /// `SkeletalMeshComponent.ParentBoneMap` declared as an int, not an array (the `Parent` link, lane
    /// IMPL-CUSTOMHEAD-PARENT-LINK).
    parent_map_int: bool,
    /// `SkeletalMeshComponent.bIsGestaltAccessoryMesh` declared as an int.
    gestalt_flag_int: bool,
    /// The pawn's `HeadMesh` takes only a `CylinderComponent`: the custom-head write fails in the write phase, a seam for
    /// the write-order test.
    head_mesh_cylinder: bool,
    /// The actor's `Components` takes only `Test.ToyReattachSkeletal` components: the actor attach of any other class
    /// fails in the write phase, a seam for the `Parent` link's order test (review of #721, MED).
    components_reattach_only: bool,
}

impl Default for Opts {
    fn default() -> Self {
        Opts {
            reattach: true,
            head_mesh: true,
            controller_int: false,
            light_int: false,
            flags_int: false,
            behind_view_int: false,
            no_third_person_menu: false,
            component_light_int: false,
            parent_map_int: false,
            gestalt_flag_int: false,
            head_mesh_cylinder: false,
            components_reattach_only: false,
        }
    }
}

/// [`env_with`] with [`Opts`].
fn env_opts(opts: Opts) -> Env {
    let Opts {
        reattach,
        head_mesh,
        controller_int,
        light_int,
        flags_int,
        behind_view_int,
        no_third_person_menu,
        component_light_int,
        parent_map_int,
        gestalt_flag_int,
        head_mesh_cylinder,
        components_reattach_only,
    } = opts;
    // The attach's tree-copy check (lane IMPL-COPY-ANIM-TREE) comes before the lookups; this fixture's tree has no
    // copy fields, so these tests skip it (the check has its own tests in anim_tree_copy_tests.rs).
    crate::world::anim_tree_copy::skip_attach_check_for_tests(true);
    let dir = std::env::temp_dir().join(format!("ow-world-bodycomp-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    let core = {
        let mut t = ScriptToy::new(&[]);
        t.class("Object", 0);
        t.build()
    };
    let engine = {
        let mut t = ScriptToy::with_imports(&[
            "Class",
            "ObjectProperty",
            "BoolProperty",
            "FloatProperty",
            "ScriptStruct",
            "NameProperty",
            "IntProperty",
            "ArrayProperty",
            "StructProperty",
            "ByteProperty",
        ]);
        let core = t.p.add_import("Core", "Package", 0, "Core");
        let object = t.p.add_import("Core", "Class", core, "Object");
        let component = t.class("ActorComponent", object);
        t.prop("Object", component, "Owner", 0, object);
        // The socket attach's fields (lane IMPL-BODYCOMP-SOCKET-BONE-TABLES).
        t.prop("Bool", component, "bAttached", 0, 0);
        let primitive = t.class("PrimitiveComponent", component);
        for flag in FLAGS {
            t.prop("Bool", primitive, flag, 0, 0);
        }
        t.prop("Bool", primitive, "bAcceptsDynamicDecals", 0, 0);
        t.class("DecalComponent", primitive);
        if component_light_int {
            t.prop("Int", primitive, "LightEnvironment", 0, 0);
        } else {
            t.prop("Object", primitive, "LightEnvironment", 0, object);
        }
        // The setter's attached path writes it (hook 3 through SetLightEnvironment, lane IMPL-HOOK3-ARRAY-CHECK).
        t.prop("Object", primitive, "PreviousLightEnvironment", 0, object);
        t.prop("Float", primitive, "Scale", 0, 0);
        // The rendering hooks' flags (NATIVE_BODYCOMP_RENDER_HOOKS.md: hook 2's and hook 3's).
        for flag in ["bOwnerNoSee", "bAcceptsLights"] {
            t.prop(if flags_int { "Int" } else { "Bool" }, primitive, flag, 0, 0);
        }
        let controller = t.class("Controller", object);
        // Hook 2's pawn test reads it (section 6 of the note).
        t.prop("Bool", controller, "bIsPlayer", 0, 0);
        let player_controller = t.class("PlayerController", controller);
        t.prop("Object", player_controller, "Player", 0, object);
        t.prop("Object", player_controller, "PlayerCamera", 0, object);
        let camera = t.class("Camera", object);
        t.prop("Name", camera, "CameraStyle", 0, 0);
        t.class("LocalPlayer", object);
        let cylinder = t.class("CylinderComponent", primitive);
        t.prop("Float", cylinder, "CollisionRadius", 0, 0);
        let mesh = t.class("MeshComponent", primitive);
        // Hook 3's static-mesh branch (NATIVE_BODYCOMP_RENDER_HOOKS.md section 7.1, lane IMPL-HOOK3-ARRAY-CHECK).
        t.class("StaticMeshComponent", mesh);
        let skeletal = t.class("SkeletalMeshComponent", mesh);
        t.prop("Object", skeletal, "SkeletalMesh", 0, object);
        // The socket attach's component fields and the mesh and socket classes (lane IMPL-BODYCOMP-SOCKET-BONE-TABLES).
        let vector = toy_struct(&mut t, skeletal, "ToyVector", None);
        for c in ["X", "Y", "Z"] {
            t.prop("Float", vector, c, 0, 0);
        }
        let rotator = toy_struct(&mut t, skeletal, "ToyRotator", None);
        for c in ["Pitch", "Yaw", "Roll"] {
            t.prop("Int", rotator, c, 0, 0);
        }
        let odd_rotator = toy_struct(&mut t, skeletal, "ToyOddRotator", None);
        for (c, k) in [("Pitch", "Int"), ("Yaw", "Float"), ("Roll", "Int")] {
            t.prop(k, odd_rotator, c, 0, 0);
        }
        let remap = toy_struct(&mut t, skeletal, "SocketRemapEntry", None);
        t.prop("Name", remap, "OriginalSocketName", 0, 0);
        t.prop("Name", remap, "MangledSocketName", 0, 0);
        let gestalt = toy_struct(&mut t, skeletal, "GestaltDataContainer", None);
        toy_array_of(&mut t, gestalt, "SocketMappings", "Struct", remap);
        t.prop("Struct", skeletal, "GestaltData", 0, gestalt);
        let entry = toy_struct(&mut t, skeletal, "Attachment", None);
        t.prop("Object", entry, "Component", 0, component);
        t.prop("Name", entry, "BoneName", 0, 0);
        t.prop("Struct", entry, "RelativeLocation", 0, vector);
        let entry_rotator = if ODD_ATTACHMENT.with(std::cell::Cell::get) { odd_rotator } else { rotator };
        t.prop("Struct", entry, "RelativeRotation", 0, entry_rotator);
        t.prop("Struct", entry, "RelativeScale", 0, vector);
        toy_array_of(&mut t, skeletal, "Attachments", "Struct", entry);
        t.prop("Object", skeletal, "AttachedToSkelComponent", 0, skeletal);
        // The initialisation's own gate (review r1 of #631, item 1).
        t.prop("Object", skeletal, "ParentAnimComponent", 0, skeletal);
        // The `Parent` link's other two fields (NATIVE_INITIALIZE_BODY_COMPOSITION.md section 8.1, lane
        // IMPL-CUSTOMHEAD-PARENT-LINK).
        if parent_map_int {
            t.prop("Int", skeletal, "ParentBoneMap", 0, 0);
        } else {
            toy_array_of(&mut t, skeletal, "ParentBoneMap", "Int", 0);
        }
        t.prop(if gestalt_flag_int { "Int" } else { "Bool" }, skeletal, "bIsGestaltAccessoryMesh", 0, 0);
        let skel_mesh = t.class("SkeletalMesh", object);
        toy_array_of(&mut t, skel_mesh, "Sockets", "Object", object);
        let socket = t.class("SkeletalMeshSocket", object);
        t.prop("Name", socket, "SocketName", 0, 0);
        t.prop("Name", socket, "BoneName", 0, 0);
        t.prop("Struct", socket, "RelativeLocation", 0, vector);
        t.prop("Struct", socket, "RelativeRotation", 0, rotator);
        t.prop("Struct", socket, "RelativeScale", 0, vector);
        t.prop("Bool", skeletal, "bSkipAllUpdateWhenPhysicsAsleep", 0, 0);
        // InitializeRBPhysics' class table reads these (review of #773, LOW c: the composed socket test).
        for flag in ["bDisableAllRigidBody", "bHasPhysicsAssetInstance", "bSkelCompFixed", "bEnableSoftBodySimulation"] {
            t.prop("Bool", skeletal, flag, 0, 0);
        }
        t.prop("Int", skeletal, "bUseSingleBodyPhysics", 0, 0);
        let pointer = toy_struct(&mut t, skeletal, "ToyPointer", None);
        t.prop("Int", pointer, "Dummy", 0, 0);
        t.prop("Struct", skeletal, "ClothSim", 0, pointer);
        toy_array_of(&mut t, skeletal, "ClothMeshIndexData", "Int", 0);
        t.prop("Bool", skel_mesh, "bClothMetal", 0, 0);
        // The animation classes the lookups read (NATIVE_ANIM_NODE_LOOKUP.md), with only the fields they read.
        let node = t.class("AnimNode", object);
        t.prop("Name", node, "NodeName", 0, 0);
        t.prop("Int", node, "TickArrayIndex", 0, 0);
        // The fields the attach's tree copy and initialisation read (review r1 of #618, item 3), so a test can run
        // the copy's own check here.
        toy_array_of(&mut t, node, "ParentNodes", "Object", node);
        t.prop("Object", node, "SkelComponent", 0, skeletal);
        for name in ["NodeTickTag", "NodeInitTag"] {
            t.prop("Int", node, name, 0, 0);
        }
        for name in ["bRelevant", "bJustBecameRelevant", "bCallScriptEventOnInit"] {
            t.prop("Bool", node, name, 0, 0);
        }
        t.prop("Float", node, "NodeTotalWeight", 0, 0);
        let blend = t.class("AnimNodeBlendBase", node);
        let child = toy_struct(&mut t, blend, "AnimBlendChild", None);
        t.prop("Object", child, "Anim", 0, node);
        t.prop("Float", child, "Weight", 0, 0);
        t.prop("Bool", child, "bIsAdditive", 0, 0);
        t.prop("Float", child, "AdditiveWeightScale", 0, 0);
        toy_array_of(&mut t, blend, "Children", "Struct", child);
        t.class("AnimNodeBlendPerBone", blend);
        let slot = t.class("AnimNodeSlot", blend);
        // The slot's and the aim-offset node's fields the copy's per-node initialisation reads (review r2 of #618).
        toy_array_of(&mut t, slot, "TargetWeight", "Float", 0);
        t.prop("Object", slot, "SynchNode", 0, node);
        let aim = t.class("AnimNodeAimOffset", blend);
        t.prop("Object", aim, "TemplateNode", 0, aim);
        toy_array_of(&mut t, aim, "Profiles", "Object", object);
        let control = t.class("SkelControlBase", object);
        t.prop("Name", control, "ControlName", 0, 0);
        t.prop("Object", control, "NextControl", 0, control);
        t.prop("Int", control, "ControlTickTag", 0, 0);
        t.prop("Bool", control, "bPostPhysicsController", 0, 0);
        t.class("SkelControlLeftHandGripWeapon", control);
        let tree = t.class("AnimTree", blend);
        let head = toy_struct(&mut t, tree, "SkelControlListHead", None);
        t.prop("Object", head, "ControlHead", 0, control);
        toy_array_of(&mut t, tree, "SkelControlLists", "Struct", head);
        t.prop("Object", skeletal, "AnimTreeTemplate", 0, tree);
        // The copy's tree and component fields (review r1 of #618, item 3).
        t.prop("Object", tree, "AnimTreeTemplate", 0, tree);
        for name in ["bParentNodeArrayBuilt", "bRebuildAnimTickArray"] {
            t.prop("Bool", tree, name, 0, 0);
        }
        let group = toy_struct(&mut t, tree, "AnimGroup", None);
        toy_array_of(&mut t, group, "SeqNodes", "Object", node);
        t.prop("Object", group, "SynchMaster", 0, node);
        t.prop("Object", group, "NotifyMaster", 0, node);
        toy_array_of(&mut t, tree, "AnimGroups", "Struct", group);
        toy_array_of(&mut t, tree, "RootMorphNodes", "Object", node);
        toy_array_of(&mut t, tree, "AnimTickArray", "Object", node);
        t.prop("Object", skeletal, "Animations", 0, node);
        toy_array_of(&mut t, skeletal, "AnimTickArray", "Object", node);
        for name in ["TickTag", "InitTag"] {
            t.prop("Int", skeletal, name, 0, 0);
        }
        for name in ["bAnimTreeInitialised", "bUpdateComposeSkeletonPasses"] {
            t.prop("Bool", skeletal, name, 0, 0);
        }
        toy_array_of(&mut t, skeletal, "MorphSets", "Object", object);
        toy_array_of(&mut t, skeletal, "SkelControlIndex", "Byte", 0);
        toy_array_of(&mut t, skeletal, "PostPhysSkelControlIndex", "Byte", 0);
        toy_array_of(&mut t, skeletal, "SkelControlTickArray", "Object", control);
        toy_array_of(&mut t, skeletal, "AnimTickRelevancyArray", "Int", 0);
        toy_array_of(&mut t, skeletal, "AnimTickWeightsArray", "Float", 0);
        let holder = t.class("ToyTemplateHolder", object);
        for name in ["Skel", "Cyl", "Cycle", "SkelTree", "PC", "WillowPC"] {
            t.prop("Object", holder, name, 0, object);
        }
        t.build()
    };
    let templates = {
        let mut t = ScriptToy::with_imports(&["Class"]);
        let engine = t.p.add_import("Core", "Package", 0, "Engine");
        let skeletal = t.p.add_import("Core", "Class", engine, "SkeletalMeshComponent");
        let cylinder = t.p.add_import("Core", "Class", engine, "CylinderComponent");
        let holder = t.p.add_import("Core", "Class", engine, "ToyTemplateHolder");
        let skel_mesh = t.p.add_import("Core", "Class", engine, "SkeletalMesh");
        let socket = t.p.add_import("Core", "Class", engine, "SkeletalMeshSocket");
        let anim_tree = t.p.add_import("Core", "Class", engine, "AnimTree");
        // Hook 2's lazy controllers (lane IMPL-BODYCOMP-HOOK2-PAWN-TEST): an Engine and a Willow player controller.
        let pc_class = t.p.add_import("Core", "Class", engine, "PlayerController");
        let willow_pkg = t.p.add_import("Core", "Package", 0, "WillowGame");
        let wpc_class = t.p.add_import("Core", "Class", willow_pkg, "WillowPlayerController");
        let component = |t: &mut ScriptToy, class: i32, name: &str| {
            let mut payload = ow_package::testkit::ints(&[0, 0]);
            payload.extend_from_slice(&t.none);
            t.p.add_export(class, name, payload)
        };
        let skel = component(&mut t, skeletal, "SkelTemplate");
        let cyl = component(&mut t, cylinder, "CylTemplate");
        // An export whose archetype is itself: the Off store's load refuses it (archetype chain cycle).
        let cycle_ref = t.p.next_export();
        let mut cycle_payload = ow_package::testkit::ints(&[0, 0]);
        cycle_payload.extend_from_slice(&t.none);
        let mut cycle = ow_package::testkit::Export::new(cylinder, "CycleTemplate", cycle_payload);
        cycle.archetype = cycle_ref;
        t.p.add_export_with(cycle);
        // A skeletal template whose AnimTreeTemplate is a store handle of its own.
        let tree = component(&mut t, anim_tree, "TreeTemplate");
        let mut payload = ow_package::testkit::ints(&[0, 0]);
        payload.extend(t.p.object_tag("AnimTreeTemplate", tree));
        payload.extend_from_slice(&t.none);
        let skel_tree = t.p.add_export(skeletal, "SkelTreeTemplate", payload);
        let mut payload = ow_package::testkit::ints(&[0]);
        let pc = component(&mut t, pc_class, "PCTemplate");
        let wpc = component(&mut t, wpc_class, "WillowPCTemplate");
        for (name, r) in [("Skel", skel), ("Cyl", cyl), ("Cycle", cycle_ref), ("SkelTree", skel_tree), ("PC", pc), ("WillowPC", wpc)] {
            payload.extend(t.p.object_tag(name, r));
        }
        payload.extend_from_slice(&t.none);
        t.p.add_export(holder, "Holder", payload);
        // A mesh export whose one socket is a subobject the store leaves unloaded until asked (lane
        // IMPL-BODYCOMP-SOCKET-BONE-TABLES): the skeleton source answers for it by its leaf name.
        let m = t.p.next_export();
        let mut payload = ow_package::testkit::ints(&[0]);
        payload.extend(t.p.array_tag("Sockets", 1, &ow_package::testkit::ints(&[m + 1])));
        payload.extend_from_slice(&t.none);
        t.p.add_export(skel_mesh, "ToyBodyMesh", payload);
        let mut empty = ow_package::testkit::ints(&[0]);
        empty.extend_from_slice(&t.none);
        let cold = t.p.add_export(socket, "Socket_Cold", empty.clone());
        t.p.set_outer(cold, m);
        // A second mesh, with no sockets, for the `Parent` link (lane IMPL-CUSTOMHEAD-PARENT-LINK).
        t.p.add_export(skel_mesh, "ToyHeadMesh", empty);
        t.build()
    };
    // The gear-likeness interface and one component that defines its function (hook 1).
    let willow = {
        let mut t = ScriptToy::with_imports(&["Class", "Function", "BoolProperty", "IntProperty"]);
        let core = t.p.add_import("Core", "Package", 0, "Core");
        let object = t.p.add_import("Core", "Class", core, "Object");
        let engine = t.p.add_import("Core", "Package", 0, "Engine");
        let component = t.p.add_import("Core", "Class", engine, "ActorComponent");
        // Hook 2's controller class (lane IMPL-BODYCOMP-HOOK2-PAWN-TEST), a package class so a lazy handle of it stays
        // unloaded; its body does not decode, so the first-native walk takes it as native.
        let pc = t.p.add_import("Core", "Class", engine, "PlayerController");
        let wpc = t.class("WillowPlayerController", pc);
        t.prop(if behind_view_int { "Int" } else { "Bool" }, wpc, "bBehindView", 0, 0);
        if !no_third_person_menu {
            t.prop("Bool", wpc, "bViewingThirdPersonMenu", 0, 0);
        }
        let iface = t.class("IGearLikenessConsumer", object);
        let likeness = t.class("ToyLikenessComponent", component);
        for owner in [iface, likeness] {
            t.function(owner, "ToyRefresh", &[], None, &[], &FunctionSpec::new(0x400 | 0x20000, "ToyRefresh"), |_| None);
        }
        t.build()
    };
    let files: Vec<(&str, &[u8])> = vec![
        ("Core.upk", core.as_slice()),
        ("Engine.upk", engine.as_slice()),
        ("GD_ToyBody.upk", templates.as_slice()),
        ("WillowGame.upk", willow.as_slice()),
    ];
    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, ParityMode::Off).expect("store");
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let object = vm.find_class("Core.Object").unwrap();
    let o = PropKind::Object { class: object };
    let names = TYPES.iter().map(|n| vm.space.names.intern(n)).collect();
    let types = vm.space.classes.define_enum("Engine.IInstanceData.EInstanceDataType", names).unwrap();
    let component_data = strukt(&mut vm, "Engine.IInstanceData.ComponentData", &[
        ("Component", o.clone()),
        ("CollisionType", PropKind::Byte { enum_: None }),
        ("MeshSocketName", PropKind::Name),
        ("HitRegionDefinition", o.clone()),
    ]);
    let union = strukt(&mut vm, "Engine.IInstanceData.InstanceDataUnion", &[
        ("Name", PropKind::Name),
        ("Type", PropKind::Byte { enum_: Some(types) }),
        ("Replication", PropKind::Byte { enum_: None }),
        ("MaxSwitchValue", PropKind::Byte { enum_: None }),
        ("BitsRequiredForMaxSwitchValue", PropKind::Byte { enum_: None }),
        ("DeleteByOwner", PropKind::Bool),
        ("Int", PropKind::Int),
        ("Float", PropKind::Float),
        ("Object", o.clone()),
        ("ComponentData", PropKind::Struct(component_data)),
        ("BodyCompositionIndex", PropKind::Int),
    ]);
    let body_union = strukt(&mut vm, "Engine.InstanceDataHelper.BodyInstanceDataUnion", &[
        ("Data", PropKind::Struct(union)),
        ("ParentAttachmentIdentifier", PropKind::Name),
        ("AttachmentBaseInstanceDataIndex", PropKind::Int),
        ("SwitchIdentifier", PropKind::Byte { enum_: None }),
    ]);
    let composition = strukt(&mut vm, "Engine.InstanceDataHelper.BodyCompositionData", &[
        ("Attachments", PropKind::Array(Box::new(PropKind::Struct(body_union)))),
        ("MaxExpectedComponents", PropKind::Byte { enum_: None }),
    ]);
    let set = strukt(&mut vm, "Engine.IInstanceData.InstanceDataSet", &[("Data", PropKind::Array(Box::new(PropKind::Struct(union))))]);
    let rep = strukt(&mut vm, "Engine.IInstanceData.ReplicatedInstanceDataState", &[
        ("SwitchStateBitField", PropKind::Int),
        ("ActiveSwitchValues", PropKind::Int),
        ("RemovedBodyCompositionPartsBitField", PropKind::Int),
        ("bNeedToApplyThisState", PropKind::Bool),
    ]);
    class(&mut vm, crate::world::pawn_meshes::HELPER, object, &[]);
    let cylinder = vm.find_class(CYLINDER).unwrap();
    let skeletal = vm.find_class(SKELETAL).unwrap();
    vm.find_class(PRIMITIVE).unwrap();
    vm.find_class(MESH_COMPONENT).unwrap();
    for c in ["Engine.SkeletalMesh", "Engine.SkeletalMeshSocket", DECAL] {
        vm.find_class(c).unwrap();
    }
    // The rendering hooks' set-up classes (defined at set-up, as the game has them loaded).
    vm.find_class(crate::world::render_hooks::GEAR_LIKENESS).unwrap();
    let likeness = vm.find_class("WillowGame.ToyLikenessComponent").unwrap();
    let player_controller = vm.find_class("Engine.PlayerController").unwrap();
    let actor_component = vm.find_class("Engine.ActorComponent").unwrap();
    let scene = strukt(&mut vm, "Test.ToyScenePointer", &[("Ptr", PropKind::Int)]);
    let reattach_cylinder = class(&mut vm, "Test.ToyReattachCylinder", cylinder, &[
        ("Scene", PropKind::Struct(scene)),
        ("bNeedsReattach", PropKind::Bool),
        ("bNeedsUpdateTransform", PropKind::Bool),
    ]);
    // Hook 3's mesh components with the deferred reattach's fields (lane IMPL-HOOK3-ARRAY-CHECK): a skeletal one, a
    // subclass of it standing in for `GearLikenessMeshComponent`, and a static mesh one.
    let reattach_fields = [
        ("Scene", PropKind::Struct(scene)),
        ("bNeedsReattach", PropKind::Bool),
        ("bNeedsUpdateTransform", PropKind::Bool),
    ];
    let reattach_skeletal = class(&mut vm, "Test.ToyReattachSkeletal", skeletal, &reattach_fields);
    class(&mut vm, "Test.ToyGearLikenessMesh", reattach_skeletal, &[]);
    let static_mesh = vm.find_class("Engine.StaticMeshComponent").unwrap();
    class(&mut vm, "Test.ToyReattachStaticMesh", static_mesh, &reattach_fields);
    let actor = class(&mut vm, "Engine.Actor", object, &[
        ("Role", PropKind::Byte { enum_: None }),
        ("bNetDirty", PropKind::Bool),
        ("bForceNetUpdate", PropKind::Bool),
        ("bCollideActors", PropKind::Bool),
        ("bBlockActors", PropKind::Bool),
        ("bPushedByEncroachers", PropKind::Bool),
        ("CollisionComponent", o.clone()),
        ("Components", PropKind::Array(Box::new(if components_reattach_only {
            PropKind::Object { class: reattach_skeletal }
        } else {
            o.clone()
        }))),
        // The deferred reattach's owner rule (NATIVE_ATTACH_MESH_TO_PICKUP.md section 2.1.1).
        ("bStatic", PropKind::Bool),
        ("bTickIsDisabled", PropKind::Bool),
        ("bDeleteMe", PropKind::Bool),
        // InitializeRBPhysics' pawn fields (review of #773, LOW c).
        ("Physics", PropKind::Byte { enum_: None }),
        ("bPushesRigidBodies", PropKind::Bool),
    ]);
    let body = class(&mut vm, "WillowGame.BodyClassDefinition", object, &[
        ("BodyComposition", PropKind::Struct(composition)),
        ("UseRootMotion", PropKind::Bool),
        ("UseRootRotation", PropKind::Bool),
        ("bUseMeshForCollision", PropKind::Bool),
        ("AimOffsetNodeName", PropKind::Name),
        ("HeadLookAtName", PropKind::Name),
    ]);
    let mut pawn_props = vec![
        ("BodyClass", PropKind::Object { class: body }),
        ("InstanceDataState", PropKind::Struct(set)),
        ("ReplicatedInstanceDataState", PropKind::Struct(rep)),
        ("CylinderComponent", o.clone()),
        ("Mesh", o.clone()),
        ("HeadMesh", if head_mesh_cylinder { PropKind::Object { class: cylinder } } else { o.clone() }),
        ("LightEnvironment", if light_int { PropKind::Int } else { o.clone() }),
        // The rest of the made-Mesh step (NATIVE_MESH_REST.md).
        ("MeshBodyCompositionIndex", PropKind::Byte { enum_: None }),
        ("ArmBoneBlend", o.clone()),
        ("AimOffset", o.clone()),
        ("LeftHandIK", o.clone()),
        ("HeadLookAt", o.clone()),
        ("bUsingFootIK", PropKind::Bool),
        ("SlotNodes", PropKind::Array(Box::new(o.clone()))),
        ("RepMeshScale", PropKind::Float),
        ("Weapon", o.clone()),
        ("OffHandWeapon", o.clone()),
        ("Controller", if controller_int { PropKind::Int } else { o.clone() }),
    ];
    if !head_mesh {
        pawn_props.retain(|(n, _)| *n != "HeadMesh");
    }
    let pawn = class(&mut vm, crate::world::pawn_meshes::WILLOW_PAWN, actor, &pawn_props);
    // Hook 2's first native classes (section 6 of the note): the pawn class and `WillowPlayerPawn` below it, marked
    // native as in the game (`WillowPlayerController` is a package class, above).
    vm.space.classes.mark_native(pawn).unwrap();
    let player_pawn = class(&mut vm, "WillowGame.WillowPlayerPawn", pawn, &[]);
    vm.space.classes.mark_native(player_pawn).unwrap();
    let willow_pc = vm.find_class("WillowGame.WillowPlayerController").unwrap();
    let path = "WillowGame.WillowPawn.InitializePawnMeshes";
    let d = FunctionDecl::native(ObjectPath::parse(path).unwrap(), "WillowPawn.InitializePawnMeshes()").with_owner(pawn);
    let wrapper = vm.declare_function(d).unwrap();
    if reattach {
        declare_reattach(&mut vm, pawn, REATTACH_WEAPONS);
    }
    crate::world::pawn_meshes::register(&mut vm).unwrap();
    Env {
        vm,
        dir,
        object,
        pawn,
        body,
        cylinder,
        skeletal,
        union,
        body_union,
        component_data,
        composition,
        wrapper,
        actor_component,
        player_controller,
        likeness,
        reattach_cylinder,
        player_pawn,
        willow_pc,
    }
}

/// `ReattachWeapons` at `path`, a method of the hand-declared `class`.
fn declare_reattach(vm: &mut Vm, class: ClassId, path: &str) {
    let d = FunctionDecl::native(ObjectPath::parse(path).unwrap(), path).with_owner(class);
    let f = vm.declare_function(d).unwrap();
    vm.declare_method(class, "ReattachWeapons", None, f).unwrap();
}

fn make(vm: &mut Vm, c: ClassId, name: &str) -> ObjRef {
    vm.space.alloc(c, name, None, Origin::Runtime).unwrap()
}

fn prop(vm: &Vm, o: ObjRef, name: &str) -> Value {
    let class = vm.space.heap.get(o).unwrap().class;
    let p = vm.space.prop(class, name).unwrap();
    vm.space.read(o, PropAddr::scalar(p)).unwrap().clone()
}

fn put(vm: &mut Vm, o: ObjRef, name: &str, v: Value) {
    let class = vm.space.heap.get(o).unwrap().class;
    let p = vm.space.prop(class, name).unwrap();
    vm.space.write(o, PropAddr::scalar(p), v).unwrap();
}

/// A struct value of `s` with `fields` set, the rest at their defaults.
fn value(vm: &Vm, s: StructId, fields: Vec<(&str, Value)>) -> Value {
    let mut v = vm.space.classes.struct_defaults(s).unwrap();
    for (n, x) in fields {
        set_field(vm, &mut v, n, x, "test").unwrap();
    }
    v
}

fn name(vm: &mut Vm, s: &str) -> Value {
    Value::Name(vm.space.names.intern(s))
}

/// One attachment.
struct A<'a> {
    ty: u8,
    base: i32,
    socket: &'a str,
    parent: &'a str,
    data_name: &'a str,
    template: Option<ObjRef>,
    collision: u8,
    switch_id: u8,
    int: i32,
    bits: u8,
    hit_region: Option<ObjRef>,
    /// `Data.BodyCompositionIndex`: the packages hold the attachment's index + 1.
    index: i32,
}

impl Default for A<'_> {
    fn default() -> Self {
        A {
            ty: COMPONENT,
            base: -1,
            socket: "None",
            parent: "None",
            data_name: "None",
            template: None,
            collision: 0,
            switch_id: 0,
            int: 0,
            bits: 1,
            hit_region: None,
            index: 1,
        }
    }
}

fn attachment(e: &mut Env, a: A<'_>) -> Value {
    let socket = name(&mut e.vm, a.socket);
    let parent = name(&mut e.vm, a.parent);
    let entry_name = name(&mut e.vm, a.data_name);
    let cd = value(&e.vm, e.component_data, vec![
        ("Component", Value::Object(a.template)),
        ("CollisionType", Value::Byte(a.collision)),
        ("MeshSocketName", socket),
        ("HitRegionDefinition", Value::Object(a.hit_region)),
    ]);
    let object = e.object;
    let marker = make(&mut e.vm, object, "DataObject");
    let data = value(&e.vm, e.union, vec![
        ("Name", entry_name),
        ("Type", Value::Byte(a.ty)),
        ("Replication", Value::Byte(2)),
        ("MaxSwitchValue", Value::Byte(1)),
        ("BitsRequiredForMaxSwitchValue", Value::Byte(a.bits)),
        ("DeleteByOwner", Value::Bool(true)),
        ("Int", Value::Int(a.int)),
        ("Float", Value::Float(3.0)),
        ("Object", Value::Object(Some(marker))),
        ("ComponentData", cd),
        ("BodyCompositionIndex", Value::Int(a.index)),
    ]);
    value(&e.vm, e.body_union, vec![
        ("Data", data),
        ("ParentAttachmentIdentifier", parent),
        ("AttachmentBaseInstanceDataIndex", Value::Int(a.base)),
        ("SwitchIdentifier", Value::Byte(a.switch_id)),
    ])
}

/// A pawn (Role 3) whose body class holds `attachments`.
fn pawn_with(e: &mut Env, attachments: Vec<Value>) -> ObjRef {
    let pawn = e.pawn;
    pawn_of(e, pawn, attachments)
}

/// [`pawn_with`] for a pawn of `class` (the pawn class or a subclass).
fn pawn_of(e: &mut Env, class: ClassId, attachments: Vec<Value>) -> ObjRef {
    let body = make(&mut e.vm, e.body, "BodyClass_Test");
    let comp = value(&e.vm, e.composition, vec![("Attachments", Value::array(attachments))]);
    put(&mut e.vm, body, "BodyComposition", comp);
    let p = make(&mut e.vm, class, "Pawn_Test");
    put(&mut e.vm, p, "Role", Value::Byte(3));
    put(&mut e.vm, p, "BodyClass", Value::Object(Some(body)));
    p
}

fn run(e: &mut Env, p: ObjRef) -> Result<(), VmError> {
    let w = e.wrapper;
    e.vm.call(w, Some(p), vec![]).map(|_| ())
}

fn entries(e: &Env, p: ObjRef) -> Vec<Value> {
    field(&e.vm, &prop(&e.vm, p, "InstanceDataState"), "Data", "set").unwrap().elements().unwrap().to_vec()
}

fn f(e: &Env, v: &Value, n: &str) -> Value {
    field(&e.vm, v, n, "test").unwrap()
}

fn made_of(e: &Env, entry: &Value) -> ObjRef {
    let Value::Object(Some(made)) = f(e, &f(e, entry, "ComponentData"), "Component") else { panic!("no component") };
    made
}

fn rep(e: &Env, p: ObjRef) -> (Value, Value) {
    let r = prop(&e.vm, p, "ReplicatedInstanceDataState");
    (f(e, &r, "SwitchStateBitField"), f(e, &r, "ActiveSwitchValues"))
}

/// A refusal of the preflight: its kind and text, with no counter moved and no entry written.
fn refused(e: &mut Env, p: ObjRef) -> (Missing, String) {
    let before = Counters::read(&e.vm);
    let names = e.vm.space.names.len();
    let err = run(e, p).unwrap_err();
    let VmError::NotYet(n) = err else { panic!("{err:?}") };
    assert!(!ow_core::notyet::is_partial_writes(&n.what), "{}", n.what);
    assert_eq!(Counters::read(&e.vm), before, "write-free: {}", n.what);
    assert_eq!(e.vm.space.names.len(), names, "intern-free: {}", n.what);
    assert!(entries(e, p).is_empty());
    (n.missing, n.what.to_string())
}

/// Attachment 13's shape: a baseless cylinder, identifier `CylinderComponent`, collision 2. The component is made from
/// the template and owned by the pawn; the entry follows 4.1's table (Name, Type, DeleteByOwner, ComponentData with the
/// new component, BodyCompositionIndex copied; the rest zero); collision 2 sets the five component flags and the
/// owner's three; the actor attach sets `Owner` and `Components`; `PostInitBodyComposition` sets `CylinderComponent`
/// and `CollisionComponent`; then the authority flags.
#[test]
fn a_cylinder_is_made_entered_collided_attached_and_posted() {
    let mut e = env();
    let template = make(&mut e.vm, e.cylinder, "Cylinder_Template");
    put(&mut e.vm, template, "CollisionRadius", Value::Float(34.0));
    let a = attachment(&mut e, A { template: Some(template), parent: CYLINDER_ID, collision: 2, index: 14, ..A::default() });
    let p = pawn_with(&mut e, vec![a]);
    run(&mut e, p).unwrap();
    let list = entries(&e, p);
    assert_eq!(list.len(), 1);
    let entry = &list[0];
    assert_eq!(f(&e, entry, "Type"), Value::Byte(COMPONENT));
    assert_eq!(f(&e, entry, "BodyCompositionIndex"), Value::Int(14), "copied from Data");
    assert_eq!(f(&e, entry, "DeleteByOwner"), Value::Bool(true), "copied");
    for (n, zero) in [("Replication", Value::Byte(0)), ("Int", Value::Int(0)), ("Float", Value::Float(0.0)), ("Object", Value::Object(None)), ("BitsRequiredForMaxSwitchValue", Value::Byte(0))] {
        assert_eq!(f(&e, entry, n), zero, "{n} is zero");
    }
    let made = made_of(&e, entry);
    assert_ne!(made, template, "a new component, not the template");
    assert_eq!(e.vm.space.heap.get(made).unwrap().outer, Some(p), "outered to the pawn");
    assert_eq!(prop(&e.vm, made, "CollisionRadius"), Value::Float(34.0), "the template's properties");
    for flag in FLAGS {
        assert_eq!(prop(&e.vm, made, flag), Value::Bool(true), "{flag}");
    }
    for flag in ["bCollideActors", "bBlockActors", "bPushedByEncroachers"] {
        assert_eq!(prop(&e.vm, p, flag), Value::Bool(true), "{flag}");
    }
    assert_eq!(prop(&e.vm, made, "Owner"), Value::Object(Some(p)));
    assert_eq!(prop(&e.vm, p, "Components"), Value::array(vec![Value::Object(Some(made))]), "attached to the pawn");
    assert_eq!(prop(&e.vm, p, "CylinderComponent"), Value::Object(Some(made)));
    assert_eq!(prop(&e.vm, p, "CollisionComponent"), Value::Object(Some(made)));
    assert_eq!(prop(&e.vm, p, "bNetDirty"), Value::Bool(true));
    assert_eq!(prop(&e.vm, p, "bForceNetUpdate"), Value::Bool(true));
}

/// With the body class's `bUseMeshForCollision` set, the cylinder does not become `CollisionComponent`.
#[test]
fn a_mesh_for_collision_body_keeps_collision_component() {
    let mut e = env();
    let template = make(&mut e.vm, e.cylinder, "Cylinder_Template");
    let a = attachment(&mut e, A { template: Some(template), parent: CYLINDER_ID, ..A::default() });
    let p = pawn_with(&mut e, vec![a]);
    let Value::Object(Some(body)) = prop(&e.vm, p, "BodyClass") else { panic!() };
    put(&mut e.vm, body, "bUseMeshForCollision", Value::Bool(true));
    run(&mut e, p).unwrap();
    let made = made_of(&e, &entries(&e, p)[0]);
    assert_eq!(prop(&e.vm, p, "CylinderComponent"), Value::Object(Some(made)));
    assert_eq!(prop(&e.vm, p, "CollisionComponent"), Value::Object(None));
}

/// The collision table for types 3, 1 and 8: what each sets and clears.
#[test]
fn the_collision_table_sets_and_clears_by_type() {
    for (ty, want, owner) in [
        (3u8, [true, true, false, false, true], [true, true, false]),
        (1, [false, false, false, true, true], [false, false, false]),
        (8, [false, true, true, true, true], [false, false, false]),
    ] {
        let mut e = env();
        let template = make(&mut e.vm, e.cylinder, "Cylinder_Template");
        for flag in FLAGS {
            put(&mut e.vm, template, flag, Value::Bool(true));
        }
        let a = attachment(&mut e, A { template: Some(template), collision: ty, ..A::default() });
        let p = pawn_with(&mut e, vec![a]);
        run(&mut e, p).unwrap();
        let made = made_of(&e, &entries(&e, p)[0]);
        for (flag, w) in FLAGS.iter().zip(want) {
            assert_eq!(prop(&e.vm, made, flag), Value::Bool(w), "type {ty}: {flag}");
        }
        for (flag, w) in ["bCollideActors", "bBlockActors", "bPushedByEncroachers"].iter().zip(owner) {
            assert_eq!(prop(&e.vm, p, flag), Value::Bool(w), "type {ty}: {flag}");
        }
    }
}

/// A switch entry is the whole `Data` with `Float` 0 (`Object`, `Replication` and the index copied). A component under
/// it whose identifier differs from the switch's `Int` is not made; one that matches is made, with the switch's parent
/// (the pawn) as its parent. The packing sets the switch's bit.
#[test]
fn a_switch_is_copied_and_gates_its_components() {
    let mut e = env();
    let t1 = make(&mut e.vm, e.cylinder, "Cylinder_T1");
    let t2 = make(&mut e.vm, e.cylinder, "Cylinder_T2");
    let s = attachment(&mut e, A { ty: SWITCH, int: 1, index: 1, ..A::default() });
    let waits = attachment(&mut e, A { base: 0, template: Some(t1), switch_id: 2, index: 2, ..A::default() });
    let goes = attachment(&mut e, A { base: 0, template: Some(t2), switch_id: 1, index: 3, ..A::default() });
    let p = pawn_with(&mut e, vec![s.clone(), waits, goes]);
    run(&mut e, p).unwrap();
    let list = entries(&e, p);
    assert_eq!(list.len(), 2, "the switch and the matching component");
    let mut want = f(&e, &s, "Data");
    set_field(&e.vm, &mut want, "Float", Value::Float(0.0), "t").unwrap();
    assert_eq!(list[0], want, "the whole Data, Float 0");
    assert_eq!(f(&e, &list[1], "BodyCompositionIndex"), Value::Int(3));
    let made = made_of(&e, &list[1]);
    assert_eq!(prop(&e.vm, p, "Components"), Value::array(vec![Value::Object(Some(made))]), "the switch's parent: the pawn");
    assert_eq!(rep(&e, p), (Value::Int(1), Value::Int(1)));
}

/// The packing (section 5): a switch that is not made (removed) uses up its position without a bit or an offset; a width
/// of 0 packs its value at the current offset without moving it; values are not masked to their width.
#[test]
fn the_switch_packing_follows_the_note() {
    let mut e = env();
    let removed = attachment(&mut e, A { ty: SWITCH, int: 1, index: 1, ..A::default() });
    let zero_width = attachment(&mut e, A { ty: SWITCH, int: 4, bits: 0, index: 2, ..A::default() });
    let wide = attachment(&mut e, A { ty: SWITCH, int: 3, bits: 1, index: 3, ..A::default() });
    let next = attachment(&mut e, A { ty: SWITCH, int: 1, bits: 2, index: 4, ..A::default() });
    let p = pawn_with(&mut e, vec![removed, zero_width, wide, next]);
    let mut r = prop(&e.vm, p, "ReplicatedInstanceDataState");
    set_field(&e.vm, &mut r, "RemovedBodyCompositionPartsBitField", Value::Int(1), "t").unwrap();
    put(&mut e.vm, p, "ReplicatedInstanceDataState", r);
    run(&mut e, p).unwrap();
    assert_eq!(entries(&e, p).len(), 3, "the removed switch makes no entry");
    // Positions 1, 2, 3 set (0 used up). Values: 4 at offset 0 (width 0, offset stays 0), 3 at offset 0 (width 1, not
    // masked), 1 at offset 1 (width 2): 4 | 3 | 2 = 7.
    assert_eq!(rep(&e, p), (Value::Int(0b1110), Value::Int(7)));
}

/// More than 32 switches: the packing stops after the 32nd.
#[test]
fn the_switch_packing_stops_after_32() {
    let mut e = env();
    let mut list = Vec::new();
    for i in 0..34 {
        list.push(attachment(&mut e, A { ty: SWITCH, bits: 0, index: i + 1, ..A::default() }));
    }
    let p = pawn_with(&mut e, list);
    run(&mut e, p).unwrap();
    assert_eq!(entries(&e, p).len(), 34);
    assert_eq!(rep(&e, p), (Value::Int(-1), Value::Int(0)));
}

/// Ruling 2: a custom head entry has Name, Type and the index, every other field zero (Replication and Object
/// included); it counts as not made, so a component based on it is not made.
#[test]
fn a_custom_head_entry_is_appended_and_counts_as_not_made() {
    let mut e = env();
    let t = make(&mut e.vm, e.cylinder, "T");
    let h = attachment(&mut e, A { ty: HEAD, data_name: "CustomHead", index: 1, ..A::default() });
    let child = attachment(&mut e, A { base: 0, template: Some(t), index: 2, ..A::default() });
    let p = pawn_with(&mut e, vec![h, child]);
    run(&mut e, p).unwrap();
    let list = entries(&e, p);
    assert_eq!(list.len(), 1);
    assert_eq!(f(&e, &list[0], "Type"), Value::Byte(HEAD));
    assert_eq!(f(&e, &list[0], "BodyCompositionIndex"), Value::Int(1));
    assert_eq!(f(&e, &list[0], "Replication"), Value::Byte(0));
    assert_eq!(f(&e, &list[0], "Object"), Value::Object(None));
    assert_eq!(f(&e, &list[0], "Float"), Value::Float(0.0));
    assert_eq!(prop(&e.vm, p, "HeadMesh"), Value::Object(None), "no component, no HeadMesh");
}

/// A skeletal parent with a socket but no mesh asset answers false: the owner retry attaches the child to the pawn.
/// A child named `CustomHead` becomes `HeadMesh`. The light environment is not written (ruling 4, review r1 of #542).
#[test]
fn the_owner_retry_and_head_mesh() {
    let mut e = env();
    let skel = make(&mut e.vm, e.skeletal, "Skel_Template");
    let head = make(&mut e.vm, e.skeletal, "Head_Template");
    let base = attachment(&mut e, A { template: Some(skel), index: 1, ..A::default() });
    let h = attachment(&mut e, A { base: 0, template: Some(head), socket: "Root", data_name: CUSTOM_HEAD_NAME, index: 2, ..A::default() });
    let p = pawn_with(&mut e, vec![base, h]);
    let object = e.object;
    let light = make(&mut e.vm, object, "Light");
    put(&mut e.vm, p, "LightEnvironment", Value::Object(Some(light)));
    run(&mut e, p).unwrap();
    let list = entries(&e, p);
    let (m0, m1) = (made_of(&e, &list[0]), made_of(&e, &list[1]));
    assert_eq!(prop(&e.vm, p, "Components"), Value::array(vec![Value::Object(Some(m0)), Value::Object(Some(m1))]));
    assert_eq!(prop(&e.vm, p, "HeadMesh"), Value::Object(Some(m1)));
    assert_eq!(prop(&e.vm, m0, "LightEnvironment"), Value::Object(None), "no light environment write");
    assert_eq!(prop(&e.vm, m1, "LightEnvironment"), Value::Object(None));
}

/// A component attachment with no template makes nothing.
#[test]
fn a_missing_template_makes_nothing() {
    let mut e = env();
    let a = attachment(&mut e, A::default());
    let p = pawn_with(&mut e, vec![a]);
    run(&mut e, p).unwrap();
    assert!(entries(&e, p).is_empty());
}

/// Maya's order: attachment 0 (`Mesh`, a skeletal component whose loaded tree has a kept `AimOffset` node) is the
/// animation-node `LayerAbsent`, found before any write, so attachment 13's cylinder (later in the list) is not written
/// either.
#[test]
fn the_new_mesh_s_animation_nodes_are_layer_absent_and_write_free() {
    let mut e = env();
    let t = Anim::new(&mut e);
    let aim = t.node(&mut e, "WillowAnimNodeAimOffset", "AimOffset", 1);
    t.children(&mut e, t.root, &[aim]);
    let skel = skel_with(&mut e, Some(t.root));
    let cyl = make(&mut e.vm, e.cylinder, "Cyl_Template");
    let a0 = attachment(&mut e, A { template: Some(skel), parent: MESH_ID, index: 1, ..A::default() });
    let a1 = attachment(&mut e, A { template: Some(cyl), parent: CYLINDER_ID, collision: 2, index: 2, ..A::default() });
    let p = pawn_with(&mut e, vec![a0, a1]);
    aim_offset_named(&mut e, p, "AimOffset");
    let (missing, what) = refused(&mut e, p);
    assert!(matches!(missing, Missing::LayerAbsent(l) if l == ANIM_LAYER), "{missing:?}");
    assert_eq!(what, ANIM_NODES);
    assert_eq!(prop(&e.vm, p, "CylinderComponent"), Value::Object(None));
}

/// `old` in the attach record under `pawn` (its `Owner` set first, then published), on a world with the empty scene.
fn attach_old(e: &mut Env, pawn: ObjRef, old: ObjRef) {
    crate::actors::add_empty_scene(&mut e.vm).unwrap();
    put(&mut e.vm, old, "Owner", Value::Object(Some(pawn)));
    crate::actors::publish_attach(&mut e.vm, old, pawn).unwrap();
    assert!(crate::actors::attached_to(&e.vm, old, pawn).unwrap());
}

/// Hub, 20:03Z, narrowed by the release ruling (lane IMPL-MAYA-PAWN-FROM-ARCHETYPE, NATIVE_MAYA_PAWN_SPAWN_SOURCE.md
/// section 6.3, test 5): a pawn whose old `CylinderComponent` is in the attach record under it meets the release of the
/// old one, `NotRead`, before any write. With an old attached `Mesh`, that release comes before attachment 0's
/// animation-node `LayerAbsent` (section 4.5.1, review r1 of #542, item 2).
/// `NATIVE_BODY_COMPOSITION_GAPS.md` §3.6: an old `CylinderComponent` or `Mesh` with `bAttached == true` requires
/// virtual scene `Detach(false)` (`Missing::LayerAbsent(SCENE_LAYER)`), write-free, while an unattached old component
/// is detached cleanly from `Owner.Components` with `Owner = None`.
#[test]
fn releasing_the_old_cylinder_or_mesh_is_not_read() {
    let mut e = env();
    let cyl = make(&mut e.vm, e.cylinder, "Cyl_Template");
    let a = attachment(&mut e, A { template: Some(cyl), parent: CYLINDER_ID, collision: 2, ..A::default() });
    let p = pawn_with(&mut e, vec![a]);
    let old = make(&mut e.vm, e.cylinder, "OldCylinder");
    put(&mut e.vm, p, "CylinderComponent", Value::Object(Some(old)));
    put(&mut e.vm, old, "bAttached", Value::Bool(true));
    attach_old(&mut e, p, old);
    let (missing, what) = refused(&mut e, p);
    assert_eq!(missing, Missing::LayerAbsent(SCENE_LAYER));
    assert_eq!(what, releasing_old("CylinderComponent"));
    assert_eq!(prop(&e.vm, p, "CylinderComponent"), Value::Object(Some(old)), "untouched");

    let mut e = env();
    let skel = make(&mut e.vm, e.skeletal, "Skel_Template");
    let a0 = attachment(&mut e, A { template: Some(skel), parent: MESH_ID, ..A::default() });
    let p = pawn_with(&mut e, vec![a0]);
    let old = make(&mut e.vm, e.skeletal, "OldMesh");
    put(&mut e.vm, p, "Mesh", Value::Object(Some(old)));
    put(&mut e.vm, old, "bAttached", Value::Bool(true));
    attach_old(&mut e, p, old);
    let (missing, what) = refused(&mut e, p);
    assert_eq!(missing, Missing::LayerAbsent(SCENE_LAYER));
    assert_eq!(what, releasing_old("Mesh"));
}

/// The release ruling's other half (test 5): with a scene layer present, an old `CylinderComponent` or `Mesh` that is
/// set, not in the attach record and not owned by the pawn is released with nothing to detach: the build goes on and
/// writes the new component in its place.
#[test]
fn an_old_component_not_in_the_attach_record_is_replaced() {
    let mut e = env();
    crate::actors::add_empty_scene(&mut e.vm).unwrap();
    let cyl = make(&mut e.vm, e.cylinder, "Cyl_Template");
    let a = attachment(&mut e, A { template: Some(cyl), parent: CYLINDER_ID, collision: 2, ..A::default() });
    let p = pawn_with(&mut e, vec![a]);
    let old = make(&mut e.vm, e.cylinder, "OldCylinder");
    put(&mut e.vm, p, "CylinderComponent", Value::Object(Some(old)));
    run(&mut e, p).unwrap();
    let now = prop(&e.vm, p, "CylinderComponent");
    assert!(matches!(now, Value::Object(Some(c)) if c != old && c != cyl), "the new component is written: {now:?}");

    let mut e = env();
    crate::actors::add_empty_scene(&mut e.vm).unwrap();
    let skel = make(&mut e.vm, e.skeletal, "Skel_Template");
    let a0 = attachment(&mut e, A { template: Some(skel), parent: MESH_ID, ..A::default() });
    let p = pawn_with(&mut e, vec![a0]);
    let old = make(&mut e.vm, e.skeletal, "OldMesh");
    put(&mut e.vm, p, "Mesh", Value::Object(Some(old)));
    run(&mut e, p).unwrap();
    let now = prop(&e.vm, p, "Mesh");
    assert!(matches!(now, Value::Object(Some(m)) if m != old && m != skel), "the new mesh is written: {now:?}");
}

/// `NATIVE_BODY_COMPOSITION_GAPS.md` §3.6: an unattached (`bAttached == false`) old `CylinderComponent` or `Mesh` is
/// released cleanly (removed from `Owner.Components`, `Owner = None`) even without a scene layer or when owned by the
/// pawn; only `bAttached == true` refuses with `LayerAbsent(SCENE_LAYER)`.
#[test]
fn the_release_is_refused_where_the_port_cannot_tell() {
    // No scene layer, unattached old CylinderComponent -> detached cleanly and replaced.
    let mut e = env();
    let cyl = make(&mut e.vm, e.cylinder, "Cyl_Template");
    let a = attachment(&mut e, A { template: Some(cyl), parent: CYLINDER_ID, collision: 2, ..A::default() });
    let p = pawn_with(&mut e, vec![a]);
    let old = make(&mut e.vm, e.cylinder, "OldCylinder");
    put(&mut e.vm, p, "CylinderComponent", Value::Object(Some(old)));
    put(&mut e.vm, p, "Components", Value::array(vec![Value::Object(Some(old))]));
    put(&mut e.vm, old, "Owner", Value::Object(Some(p)));
    run(&mut e, p).unwrap();
    let now = prop(&e.vm, p, "CylinderComponent");
    assert!(matches!(now, Value::Object(Some(c)) if c != old && c != cyl), "new cylinder written: {now:?}");
    assert_eq!(prop(&e.vm, old, "Owner"), Value::Object(None), "old owner cleared");
    assert!(!prop(&e.vm, p, "Components").elements().unwrap().contains(&Value::Object(Some(old))), "old removed");

    // Attached (`bAttached == true`) old Mesh -> refuses write-free with `LayerAbsent(SCENE_LAYER)`.
    let mut e = env();
    crate::actors::add_empty_scene(&mut e.vm).unwrap();
    let skel = make(&mut e.vm, e.skeletal, "Skel_Template");
    let a0 = attachment(&mut e, A { template: Some(skel), parent: MESH_ID, ..A::default() });
    let p = pawn_with(&mut e, vec![a0]);
    let old = make(&mut e.vm, e.skeletal, "OldMesh");
    put(&mut e.vm, p, "Mesh", Value::Object(Some(old)));
    put(&mut e.vm, old, "Owner", Value::Object(Some(p)));
    put(&mut e.vm, old, "bAttached", Value::Bool(true));
    let (missing, what) = refused(&mut e, p);
    assert_eq!((missing, what), (Missing::LayerAbsent(SCENE_LAYER), releasing_old("Mesh")));
    assert_eq!(prop(&e.vm, p, "Mesh"), Value::Object(Some(old)), "untouched");
}

/// The hub's ruling (lane BODYCOMP-ATTACH-PUBLISHES): the body composition's actor attach publishes each component to
/// the attach record under the pawn, after the writes, as the spawn's component update does.
#[test]
fn the_actor_attached_components_are_in_the_record_under_the_pawn() {
    let mut e = env();
    crate::actors::add_empty_scene(&mut e.vm).unwrap();
    let skel = make(&mut e.vm, e.skeletal, "Skel_Template");
    let cyl = make(&mut e.vm, e.cylinder, "Cyl_Template");
    let a0 = attachment(&mut e, A { template: Some(skel), parent: MESH_ID, ..A::default() });
    let a1 = attachment(&mut e, A { template: Some(cyl), parent: CYLINDER_ID, collision: 2, index: 2, ..A::default() });
    let p = pawn_with(&mut e, vec![a0, a1]);
    run(&mut e, p).unwrap();
    for name in ["Mesh", "CylinderComponent"] {
        let Value::Object(Some(made)) = prop(&e.vm, p, name) else { panic!("no {name}") };
        assert!(crate::actors::attached_to(&e.vm, made, p).unwrap(), "{name} is in the record under the pawn");
    }
    let layer = e.vm.service::<crate::actors::SceneLayer>().unwrap();
    assert_eq!(layer.borrow().len(), 2, "the two made components, nothing else");
}

/// `NATIVE_BODY_COMPOSITION_GAPS.md` §§3.1 & 3.6: a second `InitializePawnMeshes` rebuilds cleanly when old components
/// are unattached (`bAttached == false`); when an old component has `bAttached == true`, rebuild refuses with
/// `LayerAbsent(SCENE_LAYER)` (`REBUILD`), and with `InstanceDataState.Data` cleared the release check refuses with
/// `LayerAbsent(SCENE_LAYER)` (`releasing_old(name)`), both write-free.
#[test]
fn a_second_build_refuses_on_the_old_recorded_mesh() {
    for (parent, name) in [(MESH_ID, "Mesh"), (CYLINDER_ID, "CylinderComponent")] {
        let mut e = env();
        crate::actors::add_empty_scene(&mut e.vm).unwrap();
        let template = if parent == MESH_ID {
            make(&mut e.vm, e.skeletal, "Skel_Template")
        } else {
            make(&mut e.vm, e.cylinder, "Cyl_Template")
        };
        let a = attachment(&mut e, A { template: Some(template), parent, collision: 2, ..A::default() });
        let p = pawn_with(&mut e, vec![a]);
        run(&mut e, p).unwrap();
        let Value::Object(Some(first)) = prop(&e.vm, p, name) else { panic!("no {name}") };
        assert!(crate::actors::attached_to(&e.vm, first, p).unwrap(), "{name} recorded");

        // Unattached rebuild succeeds, detaching `first` and installing a fresh component.
        run(&mut e, p).unwrap();
        let Value::Object(Some(old)) = prop(&e.vm, p, name) else { panic!("no {name} after rebuild") };
        assert_ne!(old, first, "{name} rebuilt");
        assert_eq!(prop(&e.vm, first, "Owner"), Value::Object(None), "old detached");

        // With `bAttached == true` on `old`: rebuild refuses write-free, then with `Data` cleared release refuses.
        put(&mut e.vm, old, "bAttached", Value::Bool(true));
        let before = Counters::read(&e.vm);
        match run(&mut e, p) {
            Err(VmError::NotYet(n)) => {
                assert_eq!((n.missing, n.what.as_ref()), (Missing::LayerAbsent(SCENE_LAYER), REBUILD));
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(Counters::read(&e.vm), before, "write-free");
        let mut set = prop(&e.vm, p, "InstanceDataState");
        set_field(&e.vm, &mut set, "Data", Value::array(Vec::new()), "set").unwrap();
        put(&mut e.vm, p, "InstanceDataState", set);
        let before = Counters::read(&e.vm);
        match run(&mut e, p) {
            Err(VmError::NotYet(n)) => {
                assert_eq!((n.missing, n.what.to_string()), (Missing::LayerAbsent(SCENE_LAYER), releasing_old(name)));
                assert!(!ow_core::notyet::is_partial_writes(&n.what), "{}", n.what);
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(Counters::read(&e.vm), before, "write-free");
        assert_eq!(prop(&e.vm, p, name), Value::Object(Some(old)), "untouched");
    }
}

/// A borrowed scene layer refuses the build before any write. Through `Vm::call` it is the VM's own
/// `check_none_borrowed` that refuses first (review of #770), so this pins the write-free refusal, not the preflight's
/// `record_ready`, which stays as the build's own guard (as in the spawn's component update) for a caller that does not
/// come through `Vm::call`.
#[test]
fn a_borrowed_attach_record_refuses_before_any_write() {
    let mut e = env();
    crate::actors::add_empty_scene(&mut e.vm).unwrap();
    let cyl = make(&mut e.vm, e.cylinder, "Cyl_Template");
    let a = attachment(&mut e, A { template: Some(cyl), parent: CYLINDER_ID, collision: 2, ..A::default() });
    let p = pawn_with(&mut e, vec![a]);
    let layer = e.vm.service::<crate::actors::SceneLayer>().unwrap();
    let guard = layer.borrow_mut();
    let before = Counters::read(&e.vm);
    let r = run(&mut e, p);
    assert!(matches!(r, Err(VmError::ServiceBorrowed(_))), "{r:?}");
    assert_eq!(Counters::read(&e.vm), before, "write-free");
    drop(guard);
    assert!(entries(&e, p).is_empty());
}

/// `NATIVE_BODY_COMPOSITION_GAPS.md` §3.6: a second `CylinderComponent` attachment in the same build releases the
/// first unattached one (removing it from `Owner.Components` and clearing its `Owner`) and installs the second.
#[test]
fn a_second_cylinder_attachment_is_a_release() {
    let mut e = env();
    let c1 = make(&mut e.vm, e.cylinder, "Cyl_1");
    let c2 = make(&mut e.vm, e.cylinder, "Cyl_2");
    let a0 = attachment(&mut e, A { template: Some(c1), parent: CYLINDER_ID, ..A::default() });
    let a1 = attachment(&mut e, A { template: Some(c2), parent: CYLINDER_ID, index: 2, ..A::default() });
    let p = pawn_with(&mut e, vec![a0, a1]);
    run(&mut e, p).unwrap();
    let list = entries(&e, p);
    let m0 = made_of(&e, &list[0]);
    let m1 = made_of(&e, &list[1]);
    assert_eq!(prop(&e.vm, p, "CylinderComponent"), Value::Object(Some(m1)));
    assert_eq!(prop(&e.vm, m0, "Owner"), Value::Object(None), "first released");
    assert!(!prop(&e.vm, p, "Components").elements().unwrap().contains(&Value::Object(Some(m0))));
}

/// The rendering hooks (lane IMPL-BODYCOMP-RENDER-HOOKS, which replaced ruling 4's refusal of every made component):
/// a made cylinder on a pawn with no controller and no light environment passes all three and is written; a body with
/// only switches and custom entries still writes.
#[test]
fn a_made_component_passes_the_rendering_hooks_when_none_acts() {
    let mut e = env();
    let cyl = make(&mut e.vm, e.cylinder, "Cyl_Template");
    let a = attachment(&mut e, A { template: Some(cyl), parent: CYLINDER_ID, collision: 2, ..A::default() });
    let p = pawn_with(&mut e, vec![a]);
    run(&mut e, p).unwrap();
    let made = made_of(&e, &entries(&e, p)[0]);
    assert_eq!(prop(&e.vm, p, "CylinderComponent"), Value::Object(Some(made)));
    assert_eq!(prop(&e.vm, made, "bOwnerNoSee"), Value::Bool(false), "no hook wrote");
    assert_eq!(prop(&e.vm, made, "LightEnvironment"), Value::Object(None), "no hook wrote");

    let mut e = env();
    let s = attachment(&mut e, A { ty: SWITCH, index: 1, ..A::default() });
    let h = attachment(&mut e, A { ty: HEAD, index: 2, ..A::default() });
    let p = pawn_with(&mut e, vec![s, h]);
    run(&mut e, p).unwrap();
    assert_eq!(entries(&e, p).len(), 2, "switches and custom entries still write");
}

/// Review r1 of #542, item 7 & `NATIVE_WORLD_PAWN_MESHES_ONLINE_MISSION_NUMBERS_GAPS.md` §2.2 (PM3a/PM3b):
/// - `UseRootMotion` writes `Pawn.Mesh.RootMotionMode = 3` (`RMM_Accel`) and `UseRootRotation` writes
///   `Pawn.Mesh.RootMotionRotationMode = 1` (`RMRM_RotateActor`) after the body-composition build commits;
/// - a missing/`None` `Pawn.Mesh` (or unloaded `Mesh`) refuses before the build's first write (write-free);
/// - with a component whose own preflight refuses (`stop_at_light`), the build's preflight still comes first.
#[test]
fn the_root_motion_check_follows_the_preflight() {
    // 1. Missing/None Mesh with UseRootMotion refuses write-free BEFORE body_composition writes anything.
    let mut e = env();
    let s = attachment(&mut e, A { ty: SWITCH, ..A::default() });
    let p = pawn_with(&mut e, vec![s]);
    let Value::Object(Some(body)) = prop(&e.vm, p, "BodyClass") else { panic!() };
    put(&mut e.vm, body, "UseRootMotion", Value::Bool(true));
    let before = e.vm.space.heap.committed_writes();
    let err = run(&mut e, p).unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "None Mesh must fail with Script error, got {err:?}");
    assert_eq!(e.vm.space.heap.committed_writes(), before, "write-free on None Mesh");

    // 2. Non-resident Mesh (short slots) with UseRootRotation refuses NotPorted write-free BEFORE any write.
    let rm_mesh_cls = class(&mut e.vm, "Test.RootMotionSkelMesh", e.skeletal, &[
        ("RootMotionMode", PropKind::Byte { enum_: None }),
        ("RootMotionRotationMode", PropKind::Byte { enum_: None }),
    ]);
    let cold_mesh = make(&mut e.vm, rm_mesh_cls, "ColdMesh");
    e.vm.space.heap.get_mut(cold_mesh).unwrap().slots.clear();
    put(&mut e.vm, p, "Mesh", Value::Object(Some(cold_mesh)));
    put(&mut e.vm, body, "UseRootMotion", Value::Bool(false));
    put(&mut e.vm, body, "UseRootRotation", Value::Bool(true));
    let before = e.vm.space.heap.committed_writes();
    let (missing, _) = refused(&mut e, p);
    assert_eq!(missing, Missing::NotPorted);
    assert_eq!(e.vm.space.heap.committed_writes(), before, "write-free on unloaded Mesh");

    // 3. Resident Mesh declaring byte RootMotionMode & RootMotionRotationMode receives exact writes (3 and 1).
    let live_mesh = make(&mut e.vm, rm_mesh_cls, "LiveMesh");
    put(&mut e.vm, p, "Mesh", Value::Object(Some(live_mesh)));
    put(&mut e.vm, body, "UseRootMotion", Value::Bool(true));
    put(&mut e.vm, body, "UseRootRotation", Value::Bool(false));
    run(&mut e, p).unwrap();
    assert_eq!(prop(&e.vm, live_mesh, "RootMotionMode"), Value::Byte(crate::world::pawn_meshes::RMM_ACCEL));
    assert_eq!(prop(&e.vm, live_mesh, "RootMotionRotationMode"), Value::Byte(0));

    let s2 = attachment(&mut e, A { ty: SWITCH, ..A::default() });
    let p2 = pawn_with(&mut e, vec![s2]);
    let Value::Object(Some(body2)) = prop(&e.vm, p2, "BodyClass") else { panic!() };
    let live_mesh2 = make(&mut e.vm, rm_mesh_cls, "LiveMesh2");
    put(&mut e.vm, p2, "Mesh", Value::Object(Some(live_mesh2)));
    put(&mut e.vm, body2, "UseRootMotion", Value::Bool(true));
    put(&mut e.vm, body2, "UseRootRotation", Value::Bool(true));
    run(&mut e, p2).unwrap();
    assert_eq!(prop(&e.vm, live_mesh2, "RootMotionMode"), Value::Byte(crate::world::pawn_meshes::RMM_ACCEL));
    assert_eq!(prop(&e.vm, live_mesh2, "RootMotionRotationMode"), Value::Byte(crate::world::pawn_meshes::RMRM_ROTATE_ACTOR));

    // 4. Build preflight still runs BEFORE root-motion preflight.
    let mut e = env();
    let skel = make(&mut e.vm, e.skeletal, "Skel_Template");
    let a = attachment(&mut e, A { template: Some(skel), ..A::default() });
    let p = pawn_with(&mut e, vec![a]);
    stop_at_light(&mut e, p, skel);
    let Value::Object(Some(body)) = prop(&e.vm, p, "BodyClass") else { panic!() };
    put(&mut e.vm, body, "UseRootMotion", Value::Bool(true));
    let (missing, what) = refused(&mut e, p);
    assert!(is_light_stop(&missing, &what), "the preflight's refusal comes first: {what}");
}

/// Review r1 of #542, item 5: a replicated state without the packing's fields is the build's shape error before any
/// write, even for a body whose walk makes only a switch.
#[test]
fn the_packing_fields_are_probed_before_any_write() {
    let mut e = env();
    let s = attachment(&mut e, A { ty: SWITCH, ..A::default() });
    let p = pawn_with(&mut e, vec![s]);
    // A replicated state with the fields the walk reads but not the packing's two.
    let short = strukt(&mut e.vm, "Test.ShortReplicatedState", &[
        ("RemovedBodyCompositionPartsBitField", PropKind::Int),
        ("bNeedToApplyThisState", PropKind::Bool),
    ]);
    let composition = prop(&e.vm, prop_object(&e, p, "BodyClass"), "BodyComposition");
    let inputs = Inputs {
        owner: Some(p),
        composition,
        set: prop(&e.vm, p, "InstanceDataState"),
        replicated: e.vm.space.classes.struct_defaults(short).unwrap(),
        mode: 0,
    };
    let before = Counters::read(&e.vm);
    let err = build(&mut e.vm, inputs).unwrap_err();
    assert!(matches!(&err, VmError::Script { message, .. } if message.contains("SwitchStateBitField")), "{err:?}");
    assert_eq!(Counters::read(&e.vm), before, "write-free");
    assert!(entries(&e, p).is_empty());
}

fn prop_object(e: &Env, o: ObjRef, name: &str) -> ObjRef {
    let Value::Object(Some(x)) = prop(&e.vm, o, name) else { panic!("{name}") };
    x
}

/// The preflight's typed non-`NotRead` boundaries (`NATIVE_BODY_COMPOSITION_GAPS.md` §4), each write-free:
/// - `REBUILD` with an attached (`bAttached == true`) old component -> `LayerAbsent(SCENE_LAYER)`;
/// - `CLIENT_APPLY` with a timed switch (`Float >= 1e-8 && BitsRequiredForMaxSwitchValue != 0`) -> `NotPorted`;
/// - `OBJECT_TEMPLATES` (`IDT_ActorTemplate` with a resident `Engine.Actor` archetype) -> `NotPorted`;
/// - `HIT_REGION` (`BodyHitRegionDefinition` with non-empty `BehaviorSequences`) -> `NotPorted`;
/// - `other_target` with a bone-attached non-skeletal parent -> `LayerAbsent(BONE_TRANSFORM_LAYER)`.
#[test]
fn the_named_refusals_are_write_free() {
    for case in ["rebuild", "client", "template", "hit", "other target"] {
        let mut e = env();
        let skel = make(&mut e.vm, e.skeletal, "Skel_Template");
        let cyl = make(&mut e.vm, e.cylinder, "Cyl_Template");
        let (list, want_missing, want): (Vec<Value>, Missing, String) = match case {
            "rebuild" => (
                vec![attachment(&mut e, A { template: Some(cyl), ..A::default() })],
                Missing::LayerAbsent(SCENE_LAYER),
                REBUILD.into(),
            ),
            "client" => {
                let mut sw = attachment(&mut e, A { ty: SWITCH, index: 1, ..A::default() });
                let mut d = field(&e.vm, &sw, "Data", "b").unwrap();
                set_field(&e.vm, &mut d, "BitsRequiredForMaxSwitchValue", Value::Byte(1), "u").unwrap();
                set_field(&e.vm, &mut d, "Float", Value::Float(0.5), "u").unwrap();
                set_field(&e.vm, &mut sw, "Data", d, "b").unwrap();
                (vec![sw], Missing::NotPorted, CLIENT_APPLY.into())
            }
            "template" => {
                let actor_cls = e.vm.find_class("Engine.Actor").unwrap();
                let arch = make(&mut e.vm, actor_cls, "ToyActorArch");
                let mut a = attachment(&mut e, A { ty: ACTOR_TEMPLATE, ..A::default() });
                let mut d = field(&e.vm, &a, "Data", "b").unwrap();
                set_field(&e.vm, &mut d, "Object", Value::Object(Some(arch)), "u").unwrap();
                set_field(&e.vm, &mut a, "Data", d, "b").unwrap();
                (vec![a], Missing::NotPorted, OBJECT_TEMPLATES.into())
            }
            "hit" => {
                let obj = e.object;
                let bpd_cls = class(&mut e.vm, "GearboxFramework.BehaviorProviderDefinition", obj, &[
                    ("BehaviorSequences", PropKind::Array(Box::new(PropKind::Int))),
                ]);
                let hr_cls = class(&mut e.vm, BODY_HIT_REGION, obj, &[
                    ("BehaviorProviderDefinition", PropKind::Object { class: obj }),
                ]);
                let bpd = make(&mut e.vm, bpd_cls, "ToyBPD");
                put(&mut e.vm, bpd, "BehaviorSequences", Value::array(vec![Value::Int(1)]));
                let hr = make(&mut e.vm, hr_cls, "ToyHitRegion");
                put(&mut e.vm, hr, "BehaviorProviderDefinition", Value::Object(Some(bpd)));
                (vec![attachment(&mut e, A { template: Some(cyl), hit_region: Some(hr), ..A::default() })], Missing::NotPorted, HIT_REGION.into())
            }
            _ => {
                // Skeletal parent (0) -> bone-attached cylinder (1) -> child of bone-attached cylinder (2).
                let mesh_path = ObjectPath::parse("GD_ToyBody.ToyBodyMesh").unwrap();
                let m = e.vm.defs.find(&mut e.vm.space, &mesh_path).unwrap().unwrap();
                e.vm.defs.ensure_loaded(&mut e.vm.space, m).unwrap();
                let sock_cls = e.vm.find_class("Engine.SkeletalMeshSocket").unwrap();
                let sock = make(&mut e.vm, sock_cls, "BoneSock");
                let sn = name(&mut e.vm, "Hip");
                let bn = name(&mut e.vm, "HipBone");
                put(&mut e.vm, sock, "SocketName", sn);
                put(&mut e.vm, sock, "BoneName", bn);
                put(&mut e.vm, m, "Sockets", Value::array(vec![Value::Object(Some(sock))]));
                put(&mut e.vm, skel, "SkeletalMesh", Value::Object(Some(m)));
                let a0 = attachment(&mut e, A { template: Some(skel), ..A::default() });
                let a1 = attachment(&mut e, A { base: 0, template: Some(cyl), socket: "Hip", index: 2, ..A::default() });
                let a2 = attachment(&mut e, A { base: 1, template: Some(skel), index: 3, ..A::default() });
                (vec![a0, a1, a2], Missing::LayerAbsent(BONE_TRANSFORM_LAYER), other_target(CYLINDER))
            }
        };
        let p = pawn_with(&mut e, list);
        match case {
            "rebuild" => {
                let old = make(&mut e.vm, e.cylinder, "OldAttached");
                put(&mut e.vm, old, "bAttached", Value::Bool(true));
                let mut set = prop(&e.vm, p, "InstanceDataState");
                let union = e.union;
                let mut u = e.vm.space.classes.struct_defaults(union).unwrap();
                set_field(&e.vm, &mut u, "Type", Value::Byte(COMPONENT), "u").unwrap();
                let mut cd = field(&e.vm, &u, "ComponentData", "u").unwrap();
                set_field(&e.vm, &mut cd, "Component", Value::Object(Some(old)), "cd").unwrap();
                set_field(&e.vm, &mut u, "ComponentData", cd, "u").unwrap();
                set_field(&e.vm, &mut set, "Data", Value::array(vec![u]), "t").unwrap();
                put(&mut e.vm, p, "InstanceDataState", set);
            }
            "client" => {
                put(&mut e.vm, p, "Role", Value::Byte(2));
                let mut r = prop(&e.vm, p, "ReplicatedInstanceDataState");
                set_field(&e.vm, &mut r, "bNeedToApplyThisState", Value::Bool(true), "t").unwrap();
                set_field(&e.vm, &mut r, "SwitchStateBitField", Value::Int(1), "t").unwrap();
                set_field(&e.vm, &mut r, "ActiveSwitchValues", Value::Int(1), "t").unwrap();
                put(&mut e.vm, p, "ReplicatedInstanceDataState", r);
            }
            _ => {}
        }
        let before = Counters::read(&e.vm);
        let err = run(&mut e, p).unwrap_err();
        let VmError::NotYet(n) = &err else { panic!("{case}: {err:?}") };
        assert_eq!(n.missing, want_missing, "{case}");
        assert_eq!(n.what, want, "{case}");
        assert_eq!(Counters::read(&e.vm), before, "{case}: write-free");
    }
}

/// The tracker: a `NotYet` after a counter moved is marked, kind and record kept; with no write since, it is plain.
#[test]
fn a_refusal_after_a_write_is_marked() {
    let mut e = env();
    let before = Counters::read(&e.vm);
    let plain = after_writes(&e.vm, before, NotYet::not_read("x", RECORD).into());
    let VmError::NotYet(n) = &plain else { panic!() };
    assert!(!ow_core::notyet::is_partial_writes(&n.what), "no write, no prefix");
    let object = e.object;
    make(&mut e.vm, object, "Written");
    let marked = after_writes(&e.vm, before, NotYet::layer_absent("y", "z", RECORD).into());
    let VmError::NotYet(n) = &marked else { panic!() };
    assert!(ow_core::notyet::is_partial_writes(&n.what), "a write since: marked");
    assert!(matches!(n.missing, Missing::LayerAbsent(_)), "kind kept");
    assert_eq!(n.record, RECORD);
}

/// The script native, for callers outside the pawn wrapper: `NotYet { NotPorted }`.
#[test]
fn the_script_native_is_not_ported() {
    let mut e = env();
    let helper = e.vm.space.classes.by_path(crate::world::pawn_meshes::HELPER).unwrap();
    let d = FunctionDecl::native(
        ObjectPath::parse(FUNCTION).unwrap(),
        "InstanceDataHelper.InitializeBodyComposition(object,struct,struct,struct,byte)",
    )
    .with_owner(helper)
    .with_static(true);
    let fun = e.vm.declare_function(d).unwrap();
    register(&mut e.vm).unwrap();
    let err = e.vm.call(fun, None, vec![]).unwrap_err();
    let VmError::NotYet(n) = &err else { panic!("{err:?}") };
    assert_eq!(n.missing, Missing::NotPorted);
    assert_eq!(n.what, SCRIPT_CALL);
}

/// The holder's three template handles, unloaded: `Skel`, `Cyl`, `Cycle`.
/// Hook 2's two lazy controllers, `(Engine.PlayerController, WillowGame.WillowPlayerController)`, still unloaded.
fn store_controllers(e: &mut Env) -> (ObjRef, ObjRef) {
    let path = ObjectPath::parse("GD_ToyBody.Holder").unwrap();
    let holder = e.vm.defs.find(&mut e.vm.space, &path).unwrap().unwrap();
    let t = (prop_object(e, holder, "PC"), prop_object(e, holder, "WillowPC"));
    for h in [t.0, t.1] {
        assert!(e.vm.defs.is_unloaded(&e.vm.space, h), "a store handle, not loaded");
    }
    t
}

fn store_templates(e: &mut Env) -> (ObjRef, ObjRef, ObjRef) {
    let path = ObjectPath::parse("GD_ToyBody.Holder").unwrap();
    let holder = e.vm.defs.find(&mut e.vm.space, &path).unwrap().unwrap();
    let get = |e: &Env, n: &str| prop_object(e, holder, n);
    let t = (get(e, "Skel"), get(e, "Cyl"), get(e, "Cycle"));
    for h in [t.0, t.1, t.2] {
        assert!(e.vm.defs.is_unloaded(&e.vm.space, h), "a store handle, not loaded");
    }
    t
}

/// Review r1 of #542, item 8: a skeletal parent whose template the store has not loaded cannot give its mesh asset
/// without a load, so a child with a socket is the named `NotRead`, write-free, and nothing is loaded.
#[test]
fn an_unloaded_skeletal_parent_template_is_not_read() {
    let mut e = env();
    let (skel, _, _) = store_templates(&mut e);
    let cyl = make(&mut e.vm, e.cylinder, "Cyl");
    let a0 = attachment(&mut e, A { template: Some(skel), ..A::default() });
    let a1 = attachment(&mut e, A { base: 0, template: Some(cyl), socket: "Spine3", index: 2, ..A::default() });
    let p = pawn_with(&mut e, vec![a0, a1]);
    let (missing, what) = refused(&mut e, p);
    assert_eq!(missing, Missing::NotRead);
    assert_eq!(what, lazy_template("GD_ToyBody.SkelTemplate"));
    assert!(e.vm.defs.is_unloaded(&e.vm.space, skel), "nothing loaded");
}

/// Review r1 of #542, item 8: a template the store has not loaded is loaded by the writes, and that load moves
/// `DefStore::load_transitions` (a counted write).
#[test]
fn a_template_loaded_by_the_writes_is_counted() {
    let mut e = env();
    let (_, cyl, _) = store_templates(&mut e);
    let a = attachment(&mut e, A { template: Some(cyl), ..A::default() });
    let p = pawn_with(&mut e, vec![a]);
    let loads = e.vm.defs.load_transitions();
    run(&mut e, p).unwrap();
    assert!(!e.vm.defs.is_unloaded(&e.vm.space, cyl), "loaded by the writes");
    assert!(e.vm.defs.load_transitions() > loads, "the load is counted");
    let made = made_of(&e, &entries(&e, p)[0]);
    assert_ne!(made, cyl);
}

/// Review r1 of #542, item 6: a template whose load already failed is refused in the preflight, before any write.
#[test]
fn a_failed_template_is_refused_before_any_write() {
    let mut e = env();
    let (_, _, cycle) = store_templates(&mut e);
    assert!(e.vm.defs.ensure_loaded(&mut e.vm.space, cycle).is_err(), "the cycle export's load fails");
    assert!(e.vm.defs.is_failed(&e.vm.space, cycle));
    let a = attachment(&mut e, A { template: Some(cycle), ..A::default() });
    let p = pawn_with(&mut e, vec![a]);
    let (missing, what) = refused(&mut e, p);
    assert_eq!(missing, Missing::NotRead);
    assert_eq!(what, failed_template("GD_ToyBody.CycleTemplate"));
}

// ---------------------------------------------------------------------------------------------------------------
// The animation-node lookups (NATIVE_ANIM_NODE_LOOKUP.md at b09720f6, lane IMPL-ANIM-NODE-LOOKUP)
// ---------------------------------------------------------------------------------------------------------------

use crate::world::anim_node_lookup::{Settled, check};

/// An invented template tree, made of runtime objects (loaded, so the template settles what it can).
struct Anim {
    root: ObjRef,
}

impl Anim {
    /// A root `AnimTree` with no name and saved tick index 0.
    fn new(e: &mut Env) -> Self {
        let class = e.vm.find_class("Engine.AnimTree").unwrap();
        Anim { root: make(&mut e.vm, class, "AnimTree_Toy") }
    }

    /// A node of class `class` (an engine class, or one of the invented game classes), named `name` ("None" for
    /// none), at saved tick index `tick`.
    fn node(&self, e: &mut Env, class: &str, node_name: &str, tick: i32) -> ObjRef {
        let class = anim_class(e, class);
        let n = make(&mut e.vm, class, "Node");
        let v = name(&mut e.vm, node_name);
        put(&mut e.vm, n, "NodeName", v);
        put(&mut e.vm, n, "TickArrayIndex", Value::Int(tick));
        n
    }

    /// `parent.Children`, one child per node, in order.
    fn children(&self, e: &mut Env, parent: ObjRef, nodes: &[ObjRef]) {
        let s = e.vm.space.classes.struct_by_path("Engine.AnimNodeBlendBase.AnimBlendChild").unwrap();
        let list = nodes.iter().map(|n| value(&e.vm, s, vec![("Anim", Value::Object(Some(*n)))])).collect();
        put(&mut e.vm, parent, "Children", Value::array(list));
    }

    /// One control list per chain, each control of the class and name given, linked by `NextControl`.
    fn controls(&self, e: &mut Env, chains: &[&[(&str, &str)]]) {
        let s = e.vm.space.classes.struct_by_path("Engine.AnimTree.SkelControlListHead").unwrap();
        let mut heads = Vec::new();
        for chain in chains {
            let mut list: Vec<ObjRef> = Vec::new();
            for (class, control_name) in *chain {
                let class = anim_class(e, class);
                let c = make(&mut e.vm, class, "Control");
                let v = name(&mut e.vm, control_name);
                put(&mut e.vm, c, "ControlName", v);
                if let Some(&prev) = list.last() {
                    put(&mut e.vm, prev, "NextControl", Value::Object(Some(c)));
                }
                list.push(c);
            }
            heads.push(value(&e.vm, s, vec![("ControlHead", Value::Object(list.first().copied()))]));
        }
        put(&mut e.vm, self.root, "SkelControlLists", Value::array(heads));
    }
}

/// The engine class `short`, or one of the invented game classes (defined on first use under the class the game's
/// extends).
fn anim_class(e: &mut Env, short: &str) -> ClassId {
    if let Some(c) = e.vm.space.classes.by_path(&format!("WillowGame.{short}")) {
        return c;
    }
    let base = match short {
        "WillowAnimNodeAimOffset" => "Engine.AnimNodeAimOffset",
        "AnimNodeSpecialMoveBlend" => "Engine.AnimNodeSlot",
        "WillowSkelControl_LookAtActor" | "WillowSkelControl_FootPlacement" => "Engine.SkelControlBase",
        engine => return e.vm.find_class(&format!("Engine.{engine}")).unwrap(),
    };
    let base = e.vm.find_class(base).unwrap();
    class(&mut e.vm, &format!("WillowGame.{short}"), base, &[])
}

fn body_of(e: &Env, p: ObjRef) -> ObjRef {
    let Value::Object(Some(body)) = prop(&e.vm, p, "BodyClass") else { panic!("no body class") };
    body
}

/// Sets the pawn's body class's `AimOffsetNodeName` (`HeadLookAtName` stays None).
fn aim_offset_named(e: &mut Env, p: ObjRef, aim: &str) {
    let body = body_of(e, p);
    let v = name(&mut e.vm, aim);
    put(&mut e.vm, body, "AimOffsetNodeName", v);
}

/// A pawn with one `Mesh` attachment from `template`, its body class naming `AimOffset` (Maya's).
fn mesh_pawn(e: &mut Env, template: ObjRef) -> ObjRef {
    let a = attachment(e, A { template: Some(template), parent: MESH_ID, ..A::default() });
    let p = pawn_with(e, vec![a]);
    aim_offset_named(e, p, "AimOffset");
    p
}

fn skel_with(e: &mut Env, tree: Option<ObjRef>) -> ObjRef {
    let skel = make(&mut e.vm, e.skeletal, "Skel_Template");
    put(&mut e.vm, skel, "AnimTreeTemplate", Value::Object(tree));
    skel
}

/// #529's refusal, text and layer unchanged.
fn is_anim_refusal(missing: &Missing, what: &str) -> bool {
    matches!(missing, Missing::LayerAbsent(l) if *l == ANIM_LAYER) && what == ANIM_NODES
}

/// Rule 5: a template with no tree settles all four lookups as None, `bUsingFootIK` false and `SlotNodes` empty. The
/// rest of the made-`Mesh` step (NATIVE_MESH_REST.md) then passes its preflight, and the walk reaches the rendering
/// hooks: here hook 3's array check (the pawn's light environment set, the template's `bAcceptsLights` set), write-free.
#[test]
fn no_tree_settles_everything_and_the_mesh_step_reaches_the_rendering_hooks() {
    let mut e = env();
    let skel = skel_with(&mut e, None);
    let p = mesh_pawn(&mut e, skel);
    stop_at_light(&mut e, p, skel);
    let body = body_of(&e, p);
    assert_eq!(check(&e.vm, skel, Some(body), None).unwrap(), Settled::default());
    let (missing, what) = refused(&mut e, p);
    assert!(is_light_stop(&missing, &what), "{missing:?} {what}");
    assert_eq!(prop(&e.vm, p, "Mesh"), Value::Object(None), "untouched");
}

/// Lane FIX-BODY-COMPOSITION-LOOKUP-STALE: the lookups search the planned copy, so a tree with no planned copy (this
/// fixture switches the copy's check off: its classes declare none of the copy's fields) is #529's refusal unchanged,
/// whatever the tree holds, write-free. The rules themselves are tested on the copy's fixture
/// (anim_tree_copy_tests.rs, "the body composition's lookups over the copy").
#[test]
fn a_tree_with_no_planned_copy_is_the_refusal() {
    let mut e = env();
    let t = Anim::new(&mut e);
    let arm = t.node(&mut e, "AnimNode", "ArmBoneBlend", 1);
    let blend = t.node(&mut e, "AnimNodeBlendBase", "UBMoveBlend", 2);
    let leaf = t.node(&mut e, "AnimNode", "Leaf", 3);
    t.children(&mut e, t.root, &[arm, blend]);
    t.children(&mut e, blend, &[leaf]);
    let foot = ("WillowSkelControl_FootPlacement", "WillowFootIK");
    t.controls(&mut e, &[&[("SkelControlBase", "LeftHandGrip")], &[foot, foot]]);
    let skel = skel_with(&mut e, Some(t.root));
    let p = mesh_pawn(&mut e, skel);
    let body = body_of(&e, p);
    let before = Counters::read(&e.vm);
    match check(&e.vm, skel, Some(body), None) {
        Err(VmError::NotYet(n)) => assert!(is_anim_refusal(&n.missing, &n.what), "{n}"),
        other => panic!("expected #529's refusal, got {other:?}"),
    }
    assert_eq!(Counters::read(&e.vm), before, "the check writes nothing");
    let (missing, what) = refused(&mut e, p);
    assert!(is_anim_refusal(&missing, &what), "{missing:?} {what}");
}

/// Review r1 of #561, item 8: with the attach's tree-copy check on (lane IMPL-COPY-ANIM-TREE), a tree the copy refuses
/// stops at the copy's own check, before the lookups, and nothing is written. Since `PARENTS` is now implemented
/// (`NATIVE_ANIM_TREE_COPY_GAPS.md`), a non-empty `MorphSets` triggers the copy preflight's `MORPH_SETS` refusal before
/// the lookups.
#[test]
fn with_the_copy_check_on_the_copy_refuses_before_the_lookups() {
    let mut e = env();
    crate::world::anim_tree_copy::skip_attach_check_for_tests(false);
    let t = Anim::new(&mut e);
    let arm = t.node(&mut e, "AnimNode", "ArmBoneBlend", 1);
    t.children(&mut e, t.root, &[arm]);
    let skel = skel_with(&mut e, Some(t.root));
    let morph_set = e.vm.space.alloc(e.vm.space.classes.by_path("Core.Object").unwrap(), "ToyMorphSet", None, Origin::Runtime).unwrap();
    put(&mut e.vm, skel, "MorphSets", Value::array(vec![Value::Object(Some(morph_set))]));
    let p = mesh_pawn(&mut e, skel);
    let before = Counters::read(&e.vm);
    match run(&mut e, p).unwrap_err() {
        VmError::NotYet(n) => assert_eq!(&*n.what, crate::world::control_arrays::MORPH_SETS, "{n}"),
        other => panic!("expected the copy's refusal, got {other:?}"),
    }
    assert_eq!(Counters::read(&e.vm), before, "write-free");
    assert!(entries(&e, p).is_empty());
    crate::world::anim_tree_copy::skip_attach_check_for_tests(true);
}

/// The copy's check on (its switches off) for the length of `f`: the fixture declares the copy's fields (review r1 of
/// #618, item 3), so the attach's planned copy is the lookups' input, as in production.
fn with_copy<T>(f: impl FnOnce() -> T) -> T {
    crate::world::anim_tree_copy::skip_attach_check_for_tests(false);
    let out = f();
    crate::world::anim_tree_copy::skip_attach_check_for_tests(true);
    out
}

/// The attach's planned copy of `skel`'s tree, with the copy's check on.
fn planned(e: &Env, skel: ObjRef) -> Option<crate::world::anim_tree_copy::Plan> {
    with_copy(|| crate::world::anim_tree_copy::attach_plan(&e.vm, skel, None).unwrap())
}

/// Review r1 of #618, item 3: with the copy's check on, a tree the copy can plan (a root with no children, its parent
/// array built) goes through `attach_plan` and the lookups over the planned copy, past the made `Mesh`'s rest (#570),
/// to the next refusal of the walk, the rendering hooks, with every counter unchanged.
#[test]
fn with_the_copy_check_on_a_plannable_tree_passes_the_lookups() {
    let mut e = env();
    let t = Anim::new(&mut e);
    put(&mut e.vm, t.root, "bParentNodeArrayBuilt", Value::Bool(true));
    let skel = skel_with(&mut e, Some(t.root));
    let p = mesh_pawn(&mut e, skel);
    stop_at_light(&mut e, p, skel);
    let (missing, what) = with_copy(|| refused(&mut e, p));
    assert!(is_light_stop(&missing, &what), "{missing:?} {what}");
}

/// With no planned copy, a kept find and a slot node are #529's refusal too (as before this lane), write-free.
#[test]
fn a_kept_find_or_a_slot_node_is_the_refusal() {
    // (node class, node name, control class, control name, head look-at name)
    let cases: [(&str, &str, &str, &str, &str); 5] = [
        ("AnimNodeBlendPerBone", "ArmBoneBlend", "SkelControlBase", "Other", "None"),
        ("WillowAnimNodeAimOffset", "AimOffset", "SkelControlBase", "Other", "None"),
        ("AnimNode", "Other", "SkelControlLeftHandGripWeapon", "LeftHandGrip", "None"),
        ("AnimNode", "Other", "WillowSkelControl_LookAtActor", "HeadLook", "HeadLook"),
        ("AnimNodeSpecialMoveBlend", "SpecialMoveBlend", "SkelControlBase", "Other", "None"),
    ];
    for (node_class, node_name, control_class, control_name, head) in cases {
        let mut e = env();
        let t = Anim::new(&mut e);
        let n = t.node(&mut e, node_class, node_name, 1);
        t.children(&mut e, t.root, &[n]);
        t.controls(&mut e, &[&[(control_class, control_name)]]);
        let skel = skel_with(&mut e, Some(t.root));
        let p = mesh_pawn(&mut e, skel);
        let body = body_of(&e, p);
        let v = name(&mut e.vm, head);
        put(&mut e.vm, body, "HeadLookAtName", v);
        let (missing, what) = refused(&mut e, p);
        assert!(is_anim_refusal(&missing, &what), "{node_class} {control_class}: {missing:?} {what}");
        assert_eq!(prop(&e.vm, p, "Mesh"), Value::Object(None));
    }
}

/// Rule 2: an unloaded template component is #529's refusal with nothing loaded; so is a loaded template whose tree
/// is an unloaded handle.
#[test]
fn an_unloaded_template_or_tree_is_the_refusal_with_nothing_loaded() {
    let mut e = env();
    let (skel, _, _) = store_templates(&mut e);
    let p = mesh_pawn(&mut e, skel);
    let (missing, what) = refused(&mut e, p);
    assert!(is_anim_refusal(&missing, &what), "{missing:?} {what}");
    assert!(e.vm.defs.is_unloaded(&e.vm.space, skel), "nothing loaded");

    let mut e = env();
    let path = ObjectPath::parse("GD_ToyBody.Holder").unwrap();
    let holder = e.vm.defs.find(&mut e.vm.space, &path).unwrap().unwrap();
    let skel_tree = prop_object(&e, holder, "SkelTree");
    e.vm.defs.ensure_loaded(&mut e.vm.space, skel_tree).unwrap();
    let tree = prop_object(&e, skel_tree, "AnimTreeTemplate");
    assert!(e.vm.defs.is_unloaded(&e.vm.space, tree), "the tree is a handle the store has not loaded");
    let p = mesh_pawn(&mut e, skel_tree);
    let (missing, what) = refused(&mut e, p);
    assert!(is_anim_refusal(&missing, &what), "{missing:?} {what}");
    assert!(e.vm.defs.is_unloaded(&e.vm.space, tree), "nothing loaded");
}

/// Section 4.5.1's order: with an attached (`bAttached == true`) old `Mesh` set, its release is refused with
/// `LayerAbsent(SCENE_LAYER)` before the lookups, even on a tree that would be the refusal.
#[test]
fn the_old_mesh_release_comes_before_the_lookups() {
    let mut e = env();
    let t = Anim::new(&mut e);
    let n = t.node(&mut e, "AnimNodeSlot", "Slot", 1);
    t.children(&mut e, t.root, &[n]);
    let skel = skel_with(&mut e, Some(t.root));
    let p = mesh_pawn(&mut e, skel);
    let old = make(&mut e.vm, e.skeletal, "OldMesh");
    put(&mut e.vm, p, "Mesh", Value::Object(Some(old)));
    put(&mut e.vm, old, "bAttached", Value::Bool(true));
    attach_old(&mut e, p, old);
    let (missing, what) = refused(&mut e, p);
    assert_eq!(missing, Missing::LayerAbsent(SCENE_LAYER));
    assert_eq!(what, releasing_old("Mesh"));
}

/// Review r1 of #557, item 1: a control reached from two lists' chains is not a loop. It keeps its first place, and
/// the lookups still find it.
#[test]
fn a_control_shared_by_two_lists_is_not_a_loop() {
    let mut e = env();
    let t = Anim::new(&mut e);
    put(&mut e.vm, t.root, "bParentNodeArrayBuilt", Value::Bool(true));
    t.controls(&mut e, &[&[("WillowSkelControl_FootPlacement", "WillowFootIK")]]);
    let lists = prop(&e.vm, t.root, "SkelControlLists");
    let head = lists.elements().unwrap()[0].clone();
    put(&mut e.vm, t.root, "SkelControlLists", Value::array(vec![head.clone(), head]));
    let skel = skel_with(&mut e, Some(t.root));
    let p = mesh_pawn(&mut e, skel);
    let body = body_of(&e, p);
    let copy = planned(&e, skel);
    assert_eq!(check(&e.vm, skel, Some(body), copy.as_ref()).unwrap(), Settled { foot_ik: true, ..Settled::default() });
    stop_at_light(&mut e, p, skel);
    let (missing, what) = with_copy(|| refused(&mut e, p));
    assert!(is_light_stop(&missing, &what), "{missing:?} {what}");
}

/// `check` on its own, with #518's counters read around it: a refusal moves none of them.
fn check_refused(e: &Env, skel: ObjRef, body: Option<ObjRef>) -> (Missing, String) {
    let copy = planned(e, skel);
    let before = Counters::read(&e.vm);
    let err = check(&e.vm, skel, body, copy.as_ref()).unwrap_err();
    let VmError::NotYet(n) = err else { panic!("{err:?}") };
    assert_eq!(Counters::read(&e.vm), before, "write-free: {}", n.what);
    (n.missing, n.what.to_string())
}

/// Gaps section 4.3 (UNVERIFIED in game): `BodyClass == None` succeeds write-free, setting `HeadLookAt = None` and
/// searching `NameId::NONE` for `AimOffset` (unnamed root fails cast -> `None`).
#[test]
fn no_body_class_is_not_read() {
    let mut e = env();
    let t = Anim::new(&mut e);
    put(&mut e.vm, t.root, "bParentNodeArrayBuilt", Value::Bool(true));
    let skel = skel_with(&mut e, Some(t.root));
    let copy = planned(&e, skel);
    let before = Counters::read(&e.vm);
    let settled = check(&e.vm, skel, None, copy.as_ref()).unwrap();
    assert_eq!(Counters::read(&e.vm), before, "write-free");
    assert_eq!(settled, Settled::default());
}

/// Review r1 of #557, items 2 and 3 + gaps section 4.2: an unloaded body class is #529's refusal with nothing loaded;
/// one whose load failed is `NotPorted`, naming it. Store handles stand in for the body class (only their state is
/// read first).
#[test]
fn an_unloaded_or_failed_body_class_is_refused_with_nothing_loaded() {
    let mut e = env();
    let t = Anim::new(&mut e);
    put(&mut e.vm, t.root, "bParentNodeArrayBuilt", Value::Bool(true));
    let skel = skel_with(&mut e, Some(t.root));
    let (_, cyl, cycle) = store_templates(&mut e);
    let (missing, what) = check_refused(&e, skel, Some(cyl));
    assert!(is_anim_refusal(&missing, &what), "{missing:?} {what}");
    assert!(e.vm.defs.is_unloaded(&e.vm.space, cyl), "nothing loaded");
    assert!(e.vm.defs.ensure_loaded(&mut e.vm.space, cycle).is_err(), "the cycle export's load fails");
    let (missing, what) = check_refused(&e, skel, Some(cycle));
    assert_eq!(missing, Missing::NotPorted);
    assert_eq!(what, crate::world::anim_node_lookup::failed_body_class("GD_ToyBody.CycleTemplate"));
}

/// Review r1 of #557, item 2: an unloaded node inside a loaded tree is #529's refusal with nothing loaded, through the
/// pawn wrapper.
#[test]
fn an_unloaded_node_in_a_loaded_tree_is_the_refusal() {
    let mut e = env();
    let path = ObjectPath::parse("GD_ToyBody.Holder").unwrap();
    let holder = e.vm.defs.find(&mut e.vm.space, &path).unwrap().unwrap();
    let skel_tree = prop_object(&e, holder, "SkelTree");
    e.vm.defs.ensure_loaded(&mut e.vm.space, skel_tree).unwrap();
    let handle = prop_object(&e, skel_tree, "AnimTreeTemplate");
    assert!(e.vm.defs.is_unloaded(&e.vm.space, handle));
    let t = Anim::new(&mut e);
    t.children(&mut e, t.root, &[handle]);
    let skel = skel_with(&mut e, Some(t.root));
    let p = mesh_pawn(&mut e, skel);
    let (missing, what) = refused(&mut e, p);
    assert!(is_anim_refusal(&missing, &what), "{missing:?} {what}");
    assert!(e.vm.defs.is_unloaded(&e.vm.space, handle), "nothing loaded");
}

// The rest of the made-Mesh step (NATIVE_MESH_REST.md, lane IMPL-MESH-REST)
// ---------------------------------------------------------------------------------------------------------------

/// A cylinder at attachment 0 and the `Mesh` (no tree) at attachment 1, on a body that uses the mesh for collision.
/// The pawn's animation fields and `SlotNodes` start set, so the writes are seen to clear them.
fn mesh_rest_pawn(e: &mut Env) -> (ObjRef, ObjRef) {
    let cyl = make(&mut e.vm, e.cylinder, "Cyl_Template");
    let skel = skel_with(e, None);
    put(&mut e.vm, skel, "Scale", Value::Float(1.25));
    let a0 = attachment(e, A { template: Some(cyl), parent: CYLINDER_ID, ..A::default() });
    let a1 = attachment(e, A { template: Some(skel), parent: MESH_ID, index: 2, ..A::default() });
    let p = pawn_with(e, vec![a0, a1]);
    aim_offset_named(e, p, "AimOffset");
    let body = body_of(e, p);
    put(&mut e.vm, body, "bUseMeshForCollision", Value::Bool(true));
    let object = e.object;
    let stale = make(&mut e.vm, object, "Stale");
    for name in &ANIM_FIELDS[..4] {
        put(&mut e.vm, p, name, Value::Object(Some(stale)));
    }
    put(&mut e.vm, p, "bUsingFootIK", Value::Bool(true));
    put(&mut e.vm, p, "SlotNodes", Value::array(vec![Value::Object(Some(stale))]));
    (p, skel)
}

/// Section 3's writes on authority, checked by their final values: `Mesh`, the index as a byte, the flag on the new component (a layout fit,
/// UNVERIFIED), the four animation fields None, `bUsingFootIK` as settled, `SlotNodes` empty, `RepMeshScale` from the
/// component's `Scale`, and `CollisionComponent` = the mesh. `ReattachWeapons` with no weapon held and no override
/// (the canonical `WillowPawn.ReattachWeapons`) runs nothing.
#[test]
fn the_rest_of_the_mesh_step_sets_its_fields_on_authority() {
    let mut e = env();
    let (p, skel) = mesh_rest_pawn(&mut e);
    run(&mut e, p).unwrap();
    let list = entries(&e, p);
    assert_eq!(list.len(), 2);
    let cyl = made_of(&e, &list[0]);
    let mesh = made_of(&e, &list[1]);
    assert_ne!(mesh, skel, "a new component");
    assert_eq!(prop(&e.vm, p, "Mesh"), Value::Object(Some(mesh)));
    assert_eq!(prop(&e.vm, p, "MeshBodyCompositionIndex"), Value::Byte(1), "the attachment's index");
    assert_eq!(prop(&e.vm, mesh, SKIP_FLAG), Value::Bool(true));
    assert_eq!(prop(&e.vm, skel, SKIP_FLAG), Value::Bool(false), "the template is untouched");
    for name in &ANIM_FIELDS[..4] {
        assert_eq!(prop(&e.vm, p, name), Value::Object(None), "{name}");
    }
    assert_eq!(prop(&e.vm, p, "bUsingFootIK"), Value::Bool(false), "no tree: no foot IK");
    assert_eq!(prop(&e.vm, p, "SlotNodes"), Value::array(Vec::new()));
    assert_eq!(prop(&e.vm, p, "RepMeshScale"), Value::Float(1.25));
    assert_eq!(prop(&e.vm, p, "CylinderComponent"), Value::Object(Some(cyl)));
    assert_eq!(prop(&e.vm, p, "CollisionComponent"), Value::Object(Some(mesh)), "the mesh is used for collision");
}

/// Review r2 of #618, on the merged path (#570's write path): a `Mesh` whose tree the attach copies (the root, a slot
/// node, and under it a node named `AimOffset` of the kept class). The lookups over the planned copy and the copy's map
/// write the copies: `AimOffset` is the copied aim-offset node (outered to the made `Mesh`) and `SlotNodes` holds the
/// copied slot. A refusal of the same lookups (the template component already initialised, so the copy has no tick
/// list) writes nothing.
#[test]
fn the_lookups_write_the_copies_of_aim_offset_and_the_slot_nodes() {
    let build = |e: &mut Env| -> (ObjRef, ObjRef, ObjRef, ObjRef) {
        let t = Anim::new(e);
        put(&mut e.vm, t.root, "bParentNodeArrayBuilt", Value::Bool(true));
        let slot = t.node(e, "AnimNodeSlot", "Slot", 1);
        let aim = t.node(e, "WillowAnimNodeAimOffset", "AimOffset", 2);
        t.children(e, t.root, &[slot]);
        t.children(e, slot, &[aim]);
        let s = e.vm.space.classes.struct_by_path("Engine.AnimNodeBlendBase.AnimBlendChild").unwrap();
        let child = value(&e.vm, s, vec![("Anim", Value::Object(Some(aim))), ("Weight", Value::Float(1.0))]);
        put(&mut e.vm, slot, "Children", Value::array(vec![child]));
        put(&mut e.vm, slot, "ParentNodes", Value::array(vec![Value::Object(Some(t.root))]));
        put(&mut e.vm, aim, "ParentNodes", Value::array(vec![Value::Object(Some(slot))]));
        let (p, skel) = mesh_rest_pawn(e);
        put(&mut e.vm, skel, "AnimTreeTemplate", Value::Object(Some(t.root)));
        (p, skel, slot, aim)
    };
    let mut e = env();
    let (p, _, slot, aim) = build(&mut e);
    with_copy(|| run(&mut e, p)).unwrap();
    let mesh = made_of(&e, &entries(&e, p)[1]);
    let Value::Object(Some(copy)) = prop(&e.vm, p, "AimOffset") else { panic!("AimOffset set") };
    assert_ne!(copy, aim, "the copy, not the template node");
    assert_eq!(e.vm.space.heap.get(copy).unwrap().outer, Some(mesh), "outered to the made Mesh");
    let Value::Object(Some(_)) = prop(&e.vm, p, "Mesh") else { panic!("Mesh set") };
    let slots = prop(&e.vm, p, "SlotNodes");
    let slots = slots.elements().unwrap();
    assert_eq!(slots.len(), 1, "the one slot node");
    let Value::Object(Some(slot_copy)) = slots[0] else { panic!() };
    assert_ne!(slot_copy, slot);
    assert_eq!(e.vm.space.heap.get(slot_copy).unwrap().outer, Some(mesh));
    assert_eq!(prop(&e.vm, p, "ArmBoneBlend"), Value::Object(None), "no ArmBoneBlend node");

    // Gaps section 4.1: when bAnimTreeInitialised is already set (!plan.initialise), pre-order DFS find_node still
    // resolves AimOffset to the copy while SlotNodes is empty (AnimNodes was not built).
    let mut e = env();
    let (p, skel, _, aim2) = build(&mut e);
    put(&mut e.vm, skel, "bAnimTreeInitialised", Value::Bool(true));
    with_copy(|| run(&mut e, p)).unwrap();
    let mesh2 = made_of(&e, &entries(&e, p)[1]);
    let Value::Object(Some(copy2)) = prop(&e.vm, p, "AimOffset") else { panic!("AimOffset set via DFS fallback") };
    assert_ne!(copy2, aim2, "the copy, not the template node");
    assert_eq!(e.vm.space.heap.get(copy2).unwrap().outer, Some(mesh2));
    assert!(prop(&e.vm, p, "SlotNodes").elements().unwrap().is_empty(), "SlotNodes empty when !plan.initialise");
}

/// Off authority (the plan's authority, #529 section 7 step 3), `RepMeshScale` is neither required nor written.
#[test]
fn off_authority_the_mesh_scale_is_not_replicated() {
    let mut e = env();
    let (p, _) = mesh_rest_pawn(&mut e);
    put(&mut e.vm, p, "Role", Value::Byte(2));
    put(&mut e.vm, p, "RepMeshScale", Value::Float(9.0));
    run(&mut e, p).unwrap();
    let mesh = made_of(&e, &entries(&e, p)[1]);
    assert_eq!(prop(&e.vm, p, "Mesh"), Value::Object(Some(mesh)));
    assert_eq!(prop(&e.vm, p, "RepMeshScale"), Value::Float(9.0), "untouched");
}

/// `NATIVE_BODY_COMPOSITION_GAPS.md` §1: `ReattachWeapons` on a held `WillowWeapon` with `ThirdPersonMesh == None`
/// sets `Instigator = owner` and succeeds; with `ThirdPersonMesh != None` refuses with `Missing::NotPorted`
/// (`HELD_WEAPON`) write-free; a non-`WillowWeapon` object is a clean no-op.
#[test]
fn a_held_weapon_is_not_read_and_write_free() {
    for hand in ["Weapon", "OffHandWeapon"] {
        let mut e = env();
        let (p, _) = mesh_rest_pawn(&mut e);
        let obj = e.object;
        let wp_cls = class(&mut e.vm, WILLOW_WEAPON, obj, &[
            ("ThirdPersonMesh", PropKind::Object { class: obj }),
            ("Instigator", PropKind::Object { class: obj }),
        ]);
        // ThirdPersonMesh == None -> sets Instigator = p and succeeds.
        let gun = make(&mut e.vm, wp_cls, "GunNoMesh");
        put(&mut e.vm, p, hand, Value::Object(Some(gun)));
        run(&mut e, p).unwrap();
        assert_eq!(prop(&e.vm, gun, "Instigator"), Value::Object(Some(p)), "{hand}: Instigator set");

        // ThirdPersonMesh != None -> NotPorted write-free.
        let mut e = env();
        let (p, _) = mesh_rest_pawn(&mut e);
        let obj = e.object;
        let wp_cls = class(&mut e.vm, WILLOW_WEAPON, obj, &[
            ("ThirdPersonMesh", PropKind::Object { class: obj }),
            ("Instigator", PropKind::Object { class: obj }),
        ]);
        let gun = make(&mut e.vm, wp_cls, "GunWithMesh");
        let tp = make(&mut e.vm, e.skeletal, "TPMesh");
        put(&mut e.vm, gun, "ThirdPersonMesh", Value::Object(Some(tp)));
        put(&mut e.vm, p, hand, Value::Object(Some(gun)));
        let (missing, what) = refused(&mut e, p);
        assert_eq!((missing, what.as_str()), (Missing::NotPorted, HELD_WEAPON), "{hand}");
        assert_eq!(prop(&e.vm, p, "Mesh"), Value::Object(None));

        // Non-WillowWeapon -> no-op.
        let mut e = env();
        let (p, _) = mesh_rest_pawn(&mut e);
        let non_wp = make(&mut e.vm, e.object, "PlainItem");
        put(&mut e.vm, p, hand, Value::Object(Some(non_wp)));
        run(&mut e, p).unwrap();
        assert!(matches!(prop(&e.vm, p, "Mesh"), Value::Object(Some(_))), "{hand}: non-WillowWeapon no-op");
    }
}

/// `NATIVE_BODY_COMPOSITION_GAPS.md` §3.6: two `Mesh` attachments in the same build release the first unattached one
/// and install the second as `Pawn.Mesh`.
#[test]
fn a_second_mesh_attachment_is_a_release() {
    let mut e = env();
    let s1 = skel_with(&mut e, None);
    let s2 = skel_with(&mut e, None);
    let a0 = attachment(&mut e, A { template: Some(s1), parent: MESH_ID, ..A::default() });
    let a1 = attachment(&mut e, A { template: Some(s2), parent: MESH_ID, index: 2, ..A::default() });
    let p = pawn_with(&mut e, vec![a0, a1]);
    run(&mut e, p).unwrap();
    let list = entries(&e, p);
    let m0 = made_of(&e, &list[0]);
    let m1 = made_of(&e, &list[1]);
    assert_eq!(prop(&e.vm, p, "Mesh"), Value::Object(Some(m1)));
    assert_eq!(prop(&e.vm, m0, "Owner"), Value::Object(None), "first mesh released");
}

/// The kind checks: each destination must take its write; a missing field or another kind is `VmError::Script`.
#[test]
fn the_flag_and_the_mesh_scale_are_kind_checked() {
    let e = env();
    let skeletal = e.skeletal;
    let pawn = e.pawn;
    let cylinder = e.cylinder;
    assert!(require_kind(&e.vm, skeletal, SKIP_FLAG, Want::Bool).is_ok());
    assert!(require_kind(&e.vm, pawn, "RepMeshScale", Want::Float).is_ok());
    assert!(require_kind(&e.vm, pawn, "Mesh", Want::Takes(skeletal)).is_ok());
    let cases = [
        (pawn, "Role", Want::Float),
        (skeletal, "Scale", Want::Bool),
        (pawn, "NoSuchField", Want::Float),
        (pawn, "BodyClass", Want::Takes(cylinder)),
        (pawn, "SlotNodes", Want::Byte),
    ];
    for (class, name, want) in cases {
        let err = require_kind(&e.vm, class, name, want).unwrap_err();
        assert!(matches!(err, VmError::Script { .. }), "{name}: {err:?}");
    }
}

/// `NATIVE_BODY_COMPOSITION_GAPS.md` §1.2: a pawn class with no `ReattachWeapons` (`Some(None)`) is an exact no-op.
#[test]
fn no_reattach_weapons_is_refused_like_an_override() {
    let mut e = env_with(false);
    let (p, _) = mesh_rest_pawn(&mut e);
    run(&mut e, p).unwrap();
    assert!(matches!(prop(&e.vm, p, "Mesh"), Value::Object(Some(_))), "mesh written, no ReattachWeapons is no-op");
}

/// `NATIVE_BODY_COMPOSITION_GAPS.md` §1.2: a subclass override of `ReattachWeapons` is dispatched in the write phase
/// through normal VM event dispatch rather than refusing with `NotRead` in preflight.
#[test]
fn an_override_is_refused_before_a_held_weapon() {
    use std::cell::Cell;
    let called = Rc::new(Cell::new(false));
    let called_clone = Rc::clone(&called);
    let mut e = env_with(false);
    let pawn = e.pawn;
    let sub = class(&mut e.vm, "WillowGame.ToyPawnSub", pawn, &[]);
    let override_key = "WillowGame.ToyPawnSub.ReattachWeapons";
    declare_reattach(&mut e.vm, sub, override_key);
    e.vm.register_native(
        override_key,
        Rc::new(move |_call| {
            called_clone.set(true);
            Ok(Value::None)
        }),
    )
    .unwrap();
    let skel = skel_with(&mut e, None);
    let a = attachment(&mut e, A { template: Some(skel), parent: MESH_ID, ..A::default() });
    let p = pawn_of(&mut e, sub, vec![a]);
    aim_offset_named(&mut e, p, "AimOffset");
    run(&mut e, p).unwrap();
    assert!(called.get(), "subclass ReattachWeapons override ran in write phase");
    assert!(matches!(prop(&e.vm, p, "Mesh"), Value::Object(Some(_))));
}

/// `NATIVE_BODY_COMPOSITION_GAPS.md` §1.2: a pawn with a cold state (`find_loaded_event == None`) dispatches
/// `ReattachWeapons` in the write phase via `send_event` (no `REATTACH_UNREAD` preflight refusal).
#[test]
fn a_dispatch_that_needs_a_read_is_refused_before_a_held_weapon() {
    use std::cell::Cell;
    let called = Rc::new(Cell::new(false));
    let called_clone = Rc::clone(&called);
    let mut e = env();
    e.vm.register_native(
        REATTACH_WEAPONS,
        Rc::new(move |_call| {
            called_clone.set(true);
            Ok(Value::None)
        }),
    )
    .unwrap();
    let (p, _) = mesh_rest_pawn(&mut e);
    let state = e.vm.space.names.intern("Aiming");
    e.vm.space.heap.get_mut(p).unwrap().state = Some(state);
    run(&mut e, p).unwrap();
    assert!(called.get(), "ReattachWeapons dispatched in write phase");
    assert!(matches!(prop(&e.vm, p, "Mesh"), Value::Object(Some(_))));
}

/// Review r1 of #570, item 3: on authority a component class whose `Scale` is not a float is `VmError::Script` in the
/// preflight, before the mesh is made or any pawn field written.
#[test]
fn a_scale_that_is_not_a_float_fails_before_any_write() {
    let mut e = env();
    let skeletal = e.skeletal;
    let odd = class(&mut e.vm, "Engine.ToyIntScaleMeshComponent", skeletal, &[("Scale", PropKind::Int)]);
    let skel = make(&mut e.vm, odd, "Odd_Template");
    let p = mesh_pawn(&mut e, skel);
    let before = Counters::read(&e.vm);
    let err = run(&mut e, p).unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "{err:?}");
    assert_eq!(Counters::read(&e.vm), before, "write-free");
    assert!(entries(&e, p).is_empty());
    assert_eq!(prop(&e.vm, p, "Mesh"), Value::Object(None));
}

/// The socket attach (lane IMPL-BODYCOMP-SOCKET-BONE-TABLES, NATIVE_BODYCOMP_SOCKET_BONE_TABLES.md section 4.1).
#[path = "body_composition_socket_tests.rs"]
mod socket_tests;

#[path = "body_composition_parent_tests.rs"]
mod parent_tests;

// ---------------------------------------------------------------------------------------------------------------
// The rendering hooks (NATIVE_BODYCOMP_RENDER_HOOKS.md section 4, lane IMPL-BODYCOMP-RENDER-HOOKS). Numbers are the
// note's test list. Each refusal goes through `refused`: no heap write, no draw, no load transition, no entry.
// ---------------------------------------------------------------------------------------------------------------

use crate::world::render_hooks::{
    STATIC_LIGHTMAP, GEAR_INTERFACE, GEAR_LIKENESS, GEAR_REFRESH, GEAR_UNRESOLVED, NOT_LOADED, NOT_SETTLED, PAWN_TEST,
    RECORD as HOOKS_RECORD, RENDER_LAYER as HOOKS_LAYER,
};
use crate::world::component_setters::REATTACH_OWNER;

/// A write-free stop at hook 3 on the made component from `template`: the pawn's `LightEnvironment` set, the
/// template's `bAcceptsLights` set and `bAttached` set, and the pawn tick-disabled, so `SetLightEnvironment`'s planner
/// reaches the deferred reattach and its owner rule refuses (`REATTACH_OWNER`). Since hook 3's array check is read
/// (section 7.1, lane IMPL-HOOK3-ARRAY-CHECK), that is the hook's preflight refusal these tests stop at.
fn stop_at_light(e: &mut Env, p: ObjRef, template: ObjRef) {
    let light = make(&mut e.vm, e.object, "Light_Test");
    put(&mut e.vm, p, "LightEnvironment", Value::Object(Some(light)));
    put(&mut e.vm, template, "bAcceptsLights", Value::Bool(true));
    put(&mut e.vm, template, "bAttached", Value::Bool(true));
    put(&mut e.vm, p, "bTickIsDisabled", Value::Bool(true));
}

fn is_light_stop(missing: &Missing, what: &str) -> bool {
    *missing == Missing::LayerAbsent(crate::world::component_setters::SCENE_RENDER_LAYER) && what == REATTACH_OWNER
}

/// A `WillowPlayerController` for `p`, `bIsPlayer` set and both camera bits clear: hook 2's pawn test (the pawn
/// class is `WillowPawn`) and controller test both pass (section 6 of the note).
fn controller_for(e: &mut Env, p: ObjRef) -> ObjRef {
    let wpc = e.willow_pc;
    let pc = make(&mut e.vm, wpc, "PC_Test");
    put(&mut e.vm, pc, "bIsPlayer", Value::Bool(true));
    put(&mut e.vm, p, "Controller", Value::Object(Some(pc)));
    pc
}

/// A pawn with one made attachment from `template` (identifier None, collision 0).
fn one_made(e: &mut Env, template: ObjRef) -> ObjRef {
    let a = attachment(e, A { template: Some(template), ..A::default() });
    pawn_with(e, vec![a])
}

fn hooks_not_read(e: &mut Env, p: ObjRef, want: &str) {
    let (missing, what) = refused(e, p);
    assert_eq!((missing, what.as_str()), (Missing::NotRead, want));
}

/// Hook 2's plan applied (NATIVE_ATTACH_MESH_TO_PICKUP.md section 2.1.1, lane IMPL-DEFERRED-REATTACH-OWNER): with an
/// ordinary pawn the owner rule passes, the walk runs, and the made component has `bOwnerNoSee` and `bNeedsReattach`
/// set by the write phase.
fn hook_2_applies(e: &mut Env, p: ObjRef) {
    run(e, p).unwrap();
    let made = made_of(e, &entries(e, p)[0]);
    assert_eq!(prop(&e.vm, made, "bOwnerNoSee"), Value::Bool(true), "hook 2's write");
    assert_eq!(prop(&e.vm, made, "bNeedsReattach"), Value::Bool(true), "the setter's reattach flag");
}

/// Review of #714, LOW 1: hook 2's plan passes on attachment 0, and a later attachment's preflight refuses. The
/// refusal is write-free and unprefixed, so hook 2's writes wait for the write phase (moving them into the preflight
/// loop fails this test).
#[test]
fn hook_2_s_plan_is_not_applied_before_a_later_refusal() {
    let mut e = env();
    let rc = e.reattach_cylinder;
    let t = make(&mut e.vm, rc, "Cyl_Template");
    let a0 = attachment(&mut e, A { template: Some(t), ..A::default() });
    let actor_cls = e.vm.find_class("Engine.Actor").unwrap();
    let arch = make(&mut e.vm, actor_cls, "ToyActorArch");
    let mut a1 = attachment(&mut e, A { ty: ACTOR_TEMPLATE, ..A::default() });
    let mut d = field(&e.vm, &a1, "Data", "b").unwrap();
    set_field(&e.vm, &mut d, "Object", Value::Object(Some(arch)), "u").unwrap();
    set_field(&e.vm, &mut a1, "Data", d, "b").unwrap();
    let p = pawn_with(&mut e, vec![a0, a1]);
    controller_for(&mut e, p);
    assert!(hook_2_plan(&e, p, t).unwrap(), "attachment 0's hook 2 plans its write");
    let (missing, what) = refused(&mut e, p);
    assert_eq!((missing, what.as_str()), (Missing::NotPorted, OBJECT_TEMPLATES));
    assert_eq!(prop(&e.vm, t, "bOwnerNoSee"), Value::Bool(false), "the template untouched");
}

/// The same pawn shape with its `bTickIsDisabled` set: the owner rule refuses, write-free.
fn hook_2_refuses_a_tick_disabled_pawn(e: &mut Env, p: ObjRef) {
    put(&mut e.vm, p, "bTickIsDisabled", Value::Bool(true));
    let (missing, what) = refused(e, p);
    assert_eq!((missing, what.as_str()), (Missing::LayerAbsent(crate::world::component_setters::SCENE_RENDER_LAYER), REATTACH_OWNER));
}

/// Test 1 (and hook 1's no on the walk): Engine components do not implement the interface; nothing is written by the
/// hooks. The made cylinder of [`a_made_component_passes_the_rendering_hooks_when_none_acts`] covers the write side.
#[test]
fn hook_1_an_engine_component_does_not_implement_the_gear_likeness_interface() {
    let e = env();
    for class in [e.cylinder, e.skeletal, e.actor_component, e.reattach_cylinder] {
        crate::world::render_hooks::gear_likeness(&e.vm, class).unwrap();
    }
}

/// Test 2: a made component whose class implements it is the refresh's `LayerAbsent`, before any write.
#[test]
fn hook_1_an_implementer_is_the_gear_likeness_layer_absent() {
    let mut e = env();
    let likeness = e.likeness;
    let t = make(&mut e.vm, likeness, "Likeness_Template");
    let p = one_made(&mut e, t);
    let before = Counters::read(&e.vm);
    let VmError::NotYet(n) = run(&mut e, p).unwrap_err() else { panic!() };
    assert_eq!(Counters::read(&e.vm), before, "write-free");
    assert!(matches!(&n.missing, Missing::LayerAbsent(l) if &**l == HOOKS_LAYER), "{:?}", n.missing);
    assert_eq!((&*n.what, n.record), (GEAR_REFRESH, HOOKS_RECORD));
}

/// Test 3, on decoded class bodies (a WillowGame package built with `Declarations`): an implementing class whose interface entry is not resolved yet (`NotRead`: resolving it would load), the
/// same class once the entry is resolved (the refresh's `LayerAbsent`), and a class with no entries (nothing).
#[test]
fn hook_1_reads_only_resolved_interface_entries() {
    use ow_object::class_body::CLASS_INTERFACE;
    use ow_package::testkit::reflect::{ClassBodySpec, Declarations, class_body};
    let dir = std::env::temp_dir().join(format!("ow-world-gearlike-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    let mut d = Declarations::with_imports(&["Class", "Function", "StructProperty"]);
    let object_body = class_body(&mut d.p, &ClassBodySpec::new(0, 1, 2));
    let obj = d.p.add_export(0, "Object", object_body);
    d.default_object(obj, "Object");
    let iface = d.real_class("IGearLikenessConsumer", obj, obj, 2 | CLASS_INTERFACE, &[], None);
    d.real_class("ToyConsumer", obj, obj, 2, &[iface], None);
    d.real_class("ToyPlain", obj, obj, 2, &[], None);
    let bytes = d.build();
    let defs = DefStore::from_synthetic(&dir, &[("WillowGame.upk", &bytes)], IdentityPolicy::FirstInScanOrder, ParityMode::Off)
        .expect("store");
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let consumer = vm.find_class("WillowGame.ToyConsumer").unwrap();
    let plain = vm.find_class("WillowGame.ToyPlain").unwrap();
    let not_read = |r: Result<(), VmError>, want: &str| {
        let VmError::NotYet(n) = r.unwrap_err() else { panic!() };
        assert_eq!((n.missing, &*n.what, n.record), (Missing::NotRead, want, HOOKS_RECORD));
    };
    let gear = vm.find_class(GEAR_LIKENESS).unwrap();
    not_read(crate::world::render_hooks::gear_likeness(&vm, consumer), GEAR_UNRESOLVED);
    assert!(vm.implements(consumer, gear), "the entry resolved (as a loaded pawn class's would be)");
    let VmError::NotYet(n) = crate::world::render_hooks::gear_likeness(&vm, consumer).unwrap_err() else { panic!() };
    assert_eq!(&*n.what, GEAR_REFRESH);
    crate::world::render_hooks::gear_likeness(&vm, plain).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Test 3, the fixture's side: a store whose interface class is not defined at set-up is `NotRead` on the walk.
#[test]
fn hook_1_the_interface_not_defined_at_set_up_is_not_read() {
    let mut e = env();
    let cyl = make(&mut e.vm, e.cylinder, "Cyl_Template");
    let p = one_made(&mut e, cyl);
    // A hand class of the same path cannot stand in: `by_path` must find no class. So the lookup is asked directly on
    // a fresh store with no WillowGame package.
    let dir = std::env::temp_dir().join(format!("ow-world-gearless-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    let core = {
        let mut t = ScriptToy::new(&[]);
        t.class("Object", 0);
        t.build()
    };
    let defs = DefStore::from_synthetic(&dir, &[("Core.upk", core.as_slice())], IdentityPolicy::FirstInScanOrder, ParityMode::Off)
        .expect("store");
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let object = vm.find_class("Core.Object").unwrap();
    let VmError::NotYet(n) = crate::world::render_hooks::gear_likeness(&vm, object).unwrap_err() else { panic!() };
    assert_eq!((n.missing, &*n.what), (Missing::NotRead, GEAR_INTERFACE));
    let _ = std::fs::remove_dir_all(&dir);
    run(&mut e, p).unwrap();
}

/// Test 4: hook 1 comes before the custom-head step, so its refusal masks a pawn class that declares no `HeadMesh`.
#[test]
fn hook_1_is_reported_before_the_custom_head_declaration() {
    let mut e = env_opts(Opts { head_mesh: false, ..Opts::default() });
    let likeness = e.likeness;
    let t = make(&mut e.vm, likeness, "Likeness_Template");
    let a = attachment(&mut e, A { template: Some(t), data_name: CUSTOM_HEAD_NAME, ..A::default() });
    let p = pawn_with(&mut e, vec![a]);
    let (_, what) = refused(&mut e, p);
    assert_eq!(what, GEAR_REFRESH);
    // Without hook 1's refusal the missing declaration is the custom-head step's script error.
    let cyl = make(&mut e.vm, e.cylinder, "Cyl_Template");
    let a = attachment(&mut e, A { template: Some(cyl), data_name: CUSTOM_HEAD_NAME, ..A::default() });
    let p = pawn_with(&mut e, vec![a]);
    match run(&mut e, p).unwrap_err() {
        VmError::Script { message, .. } => assert!(message.contains("HeadMesh"), "{message}"),
        other => panic!("{other:?}"),
    }
}

/// Test 5: a local player's pawn, `bOwnerNoSee` already true: the setter would do nothing, so the pawn test does not
/// decide; nothing, and the component is written.
#[test]
fn hook_2_a_flag_already_set_is_nothing() {
    let mut e = env();
    let rc = e.reattach_cylinder;
    let t = make(&mut e.vm, rc, "Cyl_Template");
    put(&mut e.vm, t, "bOwnerNoSee", Value::Bool(true));
    let p = one_made(&mut e, t);
    controller_for(&mut e, p);
    run(&mut e, p).unwrap();
    let made = made_of(&e, &entries(&e, p)[0]);
    assert_eq!(prop(&e.vm, made, "bOwnerNoSee"), Value::Bool(true));
    assert_eq!(prop(&e.vm, made, "bNeedsReattach"), Value::Bool(false), "no setter ran");
}

/// Test 6 (section 6 of the note supersedes the pawn-test refusal): both tests pass and `bOwnerNoSee` is clear, so
/// the setter writes. Its deferred reattach applies the owner rule to the pawn (NATIVE_ATTACH_MESH_TO_PICKUP.md section
/// 2.1.1, lane IMPL-DEFERRED-REATTACH-OWNER): an ordinary pawn passes and the plan is applied in the write phase; a
/// tick-disabled pawn is `REATTACH_OWNER`, before any write.
#[test]
fn hook_2_a_clear_flag_is_the_setter_s_reattach_refusal() {
    let mut e = env();
    let rc = e.reattach_cylinder;
    let t = make(&mut e.vm, rc, "Cyl_Template");
    let p = one_made(&mut e, t);
    controller_for(&mut e, p);
    hook_2_applies(&mut e, p);
    let mut e = env();
    let t = make(&mut e.vm, rc, "Cyl_Template");
    let p = one_made(&mut e, t);
    controller_for(&mut e, p);
    hook_2_refuses_a_tick_disabled_pawn(&mut e, p);
}

/// Test 7: no controller, a plain `Engine.Controller` (its `bIsPlayer` clear fails the pawn test), and a made object
/// that is not a `PrimitiveComponent`: the gate fails, so nothing. The old non-local case is gone with the local-player
/// check (section 6): see [`hook_2_the_controller_test_reads_the_two_camera_bits`]. Mode 3 never reaches the hooks
/// (the walk refuses every mode other than 0 first, `MENU_MODES`).
#[test]
fn hook_2_a_failing_known_gate_is_nothing() {
    let rc_flag_clear = |e: &mut Env| {
        let rc = e.reattach_cylinder;
        make(&mut e.vm, rc, "Cyl_Template")
    };
    // No controller.
    let mut e = env();
    let t = rc_flag_clear(&mut e);
    let p = one_made(&mut e, t);
    run(&mut e, p).unwrap();
    // A plain controller.
    let mut e = env();
    let t = rc_flag_clear(&mut e);
    let p = one_made(&mut e, t);
    let c = e.vm.find_class("Engine.Controller").unwrap();
    let ai = make(&mut e.vm, c, "AI_Test");
    put(&mut e.vm, p, "Controller", Value::Object(Some(ai)));
    run(&mut e, p).unwrap();
    // A local player, but the made object is not a PrimitiveComponent.
    let mut e = env();
    let ac = e.actor_component;
    let t = make(&mut e.vm, ac, "Plain_Template");
    let p = one_made(&mut e, t);
    controller_for(&mut e, p);
    run(&mut e, p).unwrap();
}

// Hook 2's pawn test and controller test (NATIVE_BODYCOMP_RENDER_HOOKS.md section 6, lane IMPL-BODYCOMP-HOOK2-PAWN-TEST).
// Numbers are section 6.2's test list. A refusal through the walk goes through `refused` (write-free, intern-free, no
// load, no class-code load); a direct call through `hook_2_direct`.

/// A reattach-ready cylinder template, `bOwnerNoSee` clear (`set` true: already set).
fn owner_no_see_template(e: &mut Env, set: bool) -> ObjRef {
    let rc = e.reattach_cylinder;
    let t = make(&mut e.vm, rc, "Cyl_Template");
    if set {
        put(&mut e.vm, t, "bOwnerNoSee", Value::Bool(true));
    }
    t
}

/// A controller of `class` for `p`, its `bIsPlayer` as given.
fn controller_of(e: &mut Env, p: ObjRef, class: ClassId, is_player: bool) -> ObjRef {
    let c = make(&mut e.vm, class, "Controller_Test");
    put(&mut e.vm, c, "bIsPlayer", Value::Bool(is_player));
    put(&mut e.vm, p, "Controller", Value::Object(Some(c)));
    c
}

/// Hook 2 called directly on `pawn` for `template`: its answer, with no write, draw, load, class-code load or intern.
fn hook_2_direct(e: &Env, pawn: ObjRef, template: ObjRef) -> Result<(), VmError> {
    hook_2_plan(e, pawn, template).map(|_| ())
}

/// The same, with hook 2's plan: `true` when the write phase applies `bOwnerNoSee` (lane IMPL-DEFERRED-REATTACH-OWNER).
fn hook_2_plan(e: &Env, pawn: ObjRef, template: ObjRef) -> Result<bool, VmError> {
    let (before, names) = (Counters::read(&e.vm), e.vm.space.names.len());
    let class = e.vm.space.heap.get(template).unwrap().class;
    let r = crate::world::render_hooks::owner_no_see(&e.vm, pawn, template, class);
    assert_eq!((Counters::read(&e.vm), e.vm.space.names.len()), (before, names), "read only");
    r
}

fn not_read_text(r: Result<(), VmError>) -> String {
    let VmError::NotYet(n) = r.unwrap_err() else { panic!() };
    assert_eq!((n.missing, n.record), (Missing::NotRead, HOOKS_RECORD));
    n.what.to_string()
}

/// A pawn of a hand class below `Engine.Actor` whose first native class is itself (not one of the note's), for the
/// direct calls (the walk runs only on a `WillowPawn`).
fn unlisted_pawn(e: &mut Env) -> ObjRef {
    let actor = e.vm.space.classes.by_path("Engine.Actor").unwrap();
    let object = e.object;
    let c = class(&mut e.vm, "Test.ToyNativePawn", actor, &[("Controller", PropKind::Object { class: object })]);
    e.vm.space.classes.mark_native(c).unwrap();
    make(&mut e.vm, c, "Pawn_Unlisted")
}

/// 6.2 test 1: a pawn below `WillowPlayerPawn` passes the pawn test whatever its controller's `bIsPlayer` (the class
/// rule), so a clear flag reaches the setter, whose owner rule passes for an ordinary pawn: the plan is applied.
#[test]
fn hook_2_a_player_pawn_passes_the_pawn_test_by_its_class() {
    let mut e = env();
    let player_pawn = e.player_pawn;
    let toy = class(&mut e.vm, "Test.ToyPlayerPawn", player_pawn, &[]);
    let t = owner_no_see_template(&mut e, false);
    let a = attachment(&mut e, A { template: Some(t), ..A::default() });
    let p = pawn_of(&mut e, toy, vec![a]);
    let wpc = e.willow_pc;
    controller_of(&mut e, p, wpc, false);
    hook_2_applies(&mut e, p);
}

/// 6.2 test 2: a pawn below `WillowPawn` reads `Controller.bIsPlayer`: clear fails (nothing), set passes (the plan is
/// applied), and a None `Controller` fails.
#[test]
fn hook_2_a_willow_pawn_s_pawn_test_reads_bis_player() {
    let toy_pawn = |e: &mut Env| {
        let pawn = e.pawn;
        let toy = class(&mut e.vm, "Test.ToyWillowPawn", pawn, &[]);
        let t = owner_no_see_template(e, false);
        let a = attachment(e, A { template: Some(t), ..A::default() });
        pawn_of(e, toy, vec![a])
    };
    for (is_player, refuses) in [(false, false), (true, true)] {
        let mut e = env();
        let p = toy_pawn(&mut e);
        let wpc = e.willow_pc;
        controller_of(&mut e, p, wpc, is_player);
        if refuses {
            hook_2_applies(&mut e, p);
        } else {
            run(&mut e, p).unwrap();
            let made = made_of(&e, &entries(&e, p)[0]);
            assert_eq!(prop(&e.vm, made, "bOwnerNoSee"), Value::Bool(false), "nothing set");
        }
    }
    let mut e = env();
    let p = toy_pawn(&mut e);
    run(&mut e, p).unwrap();
}

/// 6.2 test 3: a `WillowPlayerController` passes only with `bBehindView` and `bViewingThirdPersonMenu` both clear. A
/// controller with a `Player` set and in no local-player list (the old non-local case) still passes.
#[test]
fn hook_2_the_controller_test_reads_the_two_camera_bits() {
    for (bit, set) in [("bBehindView", true), ("bViewingThirdPersonMenu", true), ("bBehindView", false)] {
        let mut e = env();
        let t = owner_no_see_template(&mut e, false);
        let p = one_made(&mut e, t);
        let pc = controller_for(&mut e, p);
        put(&mut e.vm, pc, bit, Value::Bool(set));
        if set {
            run(&mut e, p).unwrap();
        } else {
            let player = make(&mut e.vm, e.object, "Player_Test");
            put(&mut e.vm, pc, "Player", Value::Object(Some(player)));
            hook_2_applies(&mut e, p);
        }
    }
}

/// 6.2 test 4 + gaps section 2.2: a plain `Engine.PlayerController` now evaluates `UsingFirstPersonCamera`:
/// without a `LocalPlayer` it returns `Fail` (nothing); with `Player` an `Engine.LocalPlayer` and `PlayerCamera ==
/// None` it passes and hook 2 applies `bOwnerNoSee`.
#[test]
fn hook_2_an_engine_player_controller_uses_the_base_camera_rule() {
    let mut e = env();
    let t = owner_no_see_template(&mut e, false);
    let p = one_made(&mut e, t);
    let pc_cls = e.player_controller;
    controller_of(&mut e, p, pc_cls, true);
    // Player == None -> UsingFirstPersonCamera fails -> nothing applied.
    run(&mut e, p).unwrap();
    let made = made_of(&e, &entries(&e, p)[0]);
    assert_eq!(prop(&e.vm, made, "bOwnerNoSee"), Value::Bool(false));
    // With Player = LocalPlayer and PlayerCamera == None -> passes -> hook 2 applies.
    let mut e = env();
    let t = owner_no_see_template(&mut e, false);
    let p = one_made(&mut e, t);
    let pc = controller_of(&mut e, p, pc_cls, true);
    let lp_cls = e.vm.find_class("Engine.LocalPlayer").unwrap();
    let lp = make(&mut e.vm, lp_cls, "LocalPlayer_0");
    put(&mut e.vm, pc, "Player", Value::Object(Some(lp)));
    hook_2_applies(&mut e, p);
    // Unloaded PlayerCamera on Engine.PlayerController -> Undecided(NOT_LOADED), nothing loaded.
    let mut e = env();
    let t = owner_no_see_template(&mut e, false);
    let p = one_made(&mut e, t);
    let pc = controller_of(&mut e, p, pc_cls, true);
    let lp_cls = e.vm.find_class("Engine.LocalPlayer").unwrap();
    let lp = make(&mut e.vm, lp_cls, "LocalPlayer_2");
    let (lazy_cam, _, _) = store_templates(&mut e);
    put(&mut e.vm, pc, "Player", Value::Object(Some(lp)));
    put(&mut e.vm, pc, "PlayerCamera", Value::Object(Some(lazy_cam)));
    hooks_not_read(&mut e, p, NOT_LOADED);
    assert!(e.vm.defs.is_unloaded(&e.vm.space, lazy_cam), "nothing loaded");
}

/// 6.2 test 5: a controller that is not a `PlayerController` (here on a player pawn, whose pawn test passes by class):
/// nothing.
#[test]
fn hook_2_a_controller_that_is_not_a_player_controller_is_nothing() {
    let mut e = env();
    let t = owner_no_see_template(&mut e, false);
    let a = attachment(&mut e, A { template: Some(t), ..A::default() });
    let player_pawn = e.player_pawn;
    let p = pawn_of(&mut e, player_pawn, vec![a]);
    let c = e.vm.find_class("Engine.Controller").unwrap();
    controller_of(&mut e, p, c, true);
    run(&mut e, p).unwrap();
}

/// 6.2 test 6: both tests pass: `bOwnerNoSee` already true is nothing (the made component keeps it, no setter ran);
/// clear is the setter's write with an ordinary pawn, applied in the write phase, and `REATTACH_OWNER` with a
/// tick-disabled one ([`hook_2_a_clear_flag_is_the_setter_s_reattach_refusal`]).
#[test]
fn hook_2_both_tests_pass_and_the_setter_decides() {
    let mut e = env();
    let t = owner_no_see_template(&mut e, true);
    let p = one_made(&mut e, t);
    controller_for(&mut e, p);
    run(&mut e, p).unwrap();
    let made = made_of(&e, &entries(&e, p)[0]);
    assert_eq!(prop(&e.vm, made, "bNeedsReattach"), Value::Bool(false), "no setter ran");
    let mut e = env();
    let t = owner_no_see_template(&mut e, false);
    let p = one_made(&mut e, t);
    controller_for(&mut e, p);
    hook_2_applies(&mut e, p);
    let mut e = env();
    let t = owner_no_see_template(&mut e, false);
    let p = one_made(&mut e, t);
    controller_for(&mut e, p);
    hook_2_refuses_a_tick_disabled_pawn(&mut e, p);
}

/// 6.2 test 7 + gaps section 2.1: a non-`Pawn` `Engine.Actor` (such as `Test.ToyNativePawn`) is now decided `false`
/// (`Actor::IsPlayerPawn()`), so hook 2 does nothing; a non-`Actor` object still hits `PAWN_TEST` only when it
/// decides (a failing controller test or already-set flag is nothing; an unsettled template is `NOT_SETTLED` first).
#[test]
fn hook_2_an_unlisted_pawn_class_is_the_pawn_test_s_not_read_only_when_it_decides() {
    let mut e = env();
    let p_actor = unlisted_pawn(&mut e);
    let wpc = e.willow_pc;
    controller_of(&mut e, p_actor, wpc, true);
    let clear = owner_no_see_template(&mut e, false);
    assert!(!hook_2_plan(&e, p_actor, clear).unwrap(), "non-Pawn Actor fails pawn test cleanly");
    // A class directly under Core.Object (not an Actor) still tests the undecided-order invariant.
    let object = e.object;
    let non_actor_cls = class(&mut e.vm, "Test.ToyNonActor", object, &[("Controller", PropKind::Object { class: object })]);
    e.vm.space.classes.mark_native(non_actor_cls).unwrap();
    let p = make(&mut e.vm, non_actor_cls, "NonActor_Unlisted");
    let pc = controller_of(&mut e, p, wpc, true);
    assert_eq!(not_read_text(hook_2_direct(&e, p, clear)), format!("{PAWN_TEST} on Test.ToyNonActor"));
    let set = owner_no_see_template(&mut e, true);
    hook_2_direct(&e, p, set).unwrap();
    put(&mut e.vm, pc, "bBehindView", Value::Bool(true));
    hook_2_direct(&e, p, clear).unwrap();
    put(&mut e.vm, pc, "bBehindView", Value::Bool(false));
    let (_, cyl, _) = store_templates(&mut e);
    assert_eq!(not_read_text(hook_2_direct(&e, p, cyl)), NOT_SETTLED);
}

/// 6.2 test 8: a lazy `Controller` that a test must read is the not-loaded `NotRead`, nothing loaded: a `WillowPawn`
/// pawn (its pawn test reads `bIsPlayer`; the first undecided part in gate order, ahead of the Engine controller's
/// camera test), and a `WillowPlayerController` on a player pawn (the controller test reads its two bits). With a flag
/// already true it is nothing; a lazy handle that is not a `PlayerController` fails the cast by its class: nothing.
#[test]
fn hook_2_a_lazy_controller_is_not_loaded() {
    for set in [false, true] {
        for willow in [false, true] {
            let mut e = env();
            let (pc, wpc) = store_controllers(&mut e);
            let t = owner_no_see_template(&mut e, set);
            let a = attachment(&mut e, A { template: Some(t), ..A::default() });
            let class = if willow { e.player_pawn } else { e.pawn };
            let p = pawn_of(&mut e, class, vec![a]);
            let c = if willow { wpc } else { pc };
            put(&mut e.vm, p, "Controller", Value::Object(Some(c)));
            if set {
                run(&mut e, p).unwrap();
            } else {
                hooks_not_read(&mut e, p, NOT_LOADED);
            }
            assert!(e.vm.defs.is_unloaded(&e.vm.space, c), "nothing loaded");
        }
    }
    let mut e = env();
    let (skel, _, _) = store_templates(&mut e);
    let t = owner_no_see_template(&mut e, false);
    let p = one_made(&mut e, t);
    put(&mut e.vm, p, "Controller", Value::Object(Some(skel)));
    run(&mut e, p).unwrap();
    assert!(e.vm.defs.is_unloaded(&e.vm.space, skel), "nothing loaded");
}

/// 6.2 tests 10 and 11: nothing-cases with an undecided part, and the order against the not-settled refusal.
#[test]
fn hook_2_an_undecided_part_waits_for_every_decided_one() {
    // A camera-test class with a failing pawn test (a WillowPawn whose controller has bIsPlayer clear): nothing.
    let mut e = env();
    let t = owner_no_see_template(&mut e, false);
    let p = one_made(&mut e, t);
    let engine_pc = e.player_controller;
    controller_of(&mut e, p, engine_pc, false);
    run(&mut e, p).unwrap();
    // A pawn of an unlisted native class whose Controller is not a PlayerController: nothing.
    let mut e = env();
    let p = unlisted_pawn(&mut e);
    let c = e.vm.find_class("Engine.Controller").unwrap();
    controller_of(&mut e, p, c, true);
    let clear = owner_no_see_template(&mut e, false);
    hook_2_direct(&e, p, clear).unwrap();
    // Test 11: an unsettled template with a passing Engine.PlayerController (LocalPlayer) and bOwnerNoSee clear: NOT_SETTLED first.
    let mut e = env();
    let (_, cyl, _) = store_templates(&mut e);
    let p = one_made(&mut e, cyl);
    let engine_pc = e.player_controller;
    let pc = controller_of(&mut e, p, engine_pc, true);
    let lp_cls = e.vm.find_class("Engine.LocalPlayer").unwrap();
    let lp = make(&mut e.vm, lp_cls, "LocalPlayer_1");
    put(&mut e.vm, pc, "Player", Value::Object(Some(lp)));
    hooks_not_read(&mut e, p, NOT_SETTLED);
    assert!(e.vm.defs.is_unloaded(&e.vm.space, cyl), "nothing loaded");
}

/// 6.2 test 9: `bIsPlayer`, `bBehindView` or `bViewingThirdPersonMenu` not declared as a bool (or not declared) is a
/// script error naming it, before any write.
#[test]
fn hook_2_malformed_test_fields_are_script_errors() {
    // bIsPlayer an int, on a controller class of its own.
    let mut e = env();
    let t = owner_no_see_template(&mut e, false);
    let p = one_made(&mut e, t);
    let object = e.object;
    let odd = class(&mut e.vm, "Test.OddController", object, &[("bIsPlayer", PropKind::Int)]);
    let c = make(&mut e.vm, odd, "Odd_Test");
    put(&mut e.vm, p, "Controller", Value::Object(Some(c)));
    script_refusal(&mut e, p, "bIsPlayer");
    // bBehindView an int; bViewingThirdPersonMenu not declared.
    for (opts, needle) in [
        (Opts { behind_view_int: true, ..Opts::default() }, "bBehindView"),
        (Opts { no_third_person_menu: true, ..Opts::default() }, "bViewingThirdPersonMenu"),
    ] {
        let mut e = env_opts(opts);
        let t = owner_no_see_template(&mut e, false);
        let p = one_made(&mut e, t);
        controller_for(&mut e, p);
        script_refusal(&mut e, p, needle);
    }
}

/// Test 8: the setter's planner keeps its order: a component class that declares no deferred-reattach fields is the
/// planner's script error even when the flag already equals the value, before any write.
#[test]
fn hook_2_a_malformed_reattach_declaration_is_the_planner_s_error() {
    let mut e = env();
    let cyl = make(&mut e.vm, e.cylinder, "Cyl_Template");
    put(&mut e.vm, cyl, "bOwnerNoSee", Value::Bool(true));
    let p = one_made(&mut e, cyl);
    controller_for(&mut e, p);
    let before = Counters::read(&e.vm);
    match run(&mut e, p).unwrap_err() {
        VmError::Script { message, .. } => assert!(message.contains("Scene"), "{message}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(Counters::read(&e.vm), before, "write-free");
    assert!(entries(&e, p).is_empty());
}

/// Test 9: no pawn `LightEnvironment`, a non-mesh component with one set, or a mesh template whose `bAcceptsLights` is
/// clear: nothing, and the light environment is not written.
#[test]
fn hook_3_nothing_without_a_light_environment_a_mesh_or_accepted_lights() {
    // No light environment (the default).
    let mut e = env();
    let skel = make(&mut e.vm, e.skeletal, "Skel_Template");
    put(&mut e.vm, skel, "bAcceptsLights", Value::Bool(true));
    let p = one_made(&mut e, skel);
    run(&mut e, p).unwrap();
    // A cylinder (not a MeshComponent) with lights accepted and a light environment set.
    let mut e = env();
    let cyl = make(&mut e.vm, e.cylinder, "Cyl_Template");
    let p = one_made(&mut e, cyl);
    stop_at_light(&mut e, p, cyl);
    run(&mut e, p).unwrap();
    let made = made_of(&e, &entries(&e, p)[0]);
    assert_eq!(prop(&e.vm, made, "LightEnvironment"), Value::Object(None));
    // A mesh whose bAcceptsLights is clear.
    let mut e = env();
    let skel = make(&mut e.vm, e.skeletal, "Skel_Template");
    let p = one_made(&mut e, skel);
    stop_at_light(&mut e, p, skel);
    put(&mut e.vm, skel, "bAcceptsLights", Value::Bool(false));
    run(&mut e, p).unwrap();
    let made = made_of(&e, &entries(&e, p)[0]);
    assert_eq!(prop(&e.vm, made, "LightEnvironment"), Value::Object(None));
}

// Hook 3 (NATIVE_BODYCOMP_RENDER_HOOKS.md section 7, lane IMPL-HOOK3-ARRAY-CHECK). Numbers are section 7.2's.

/// A skeletal template of `class` with `bAcceptsLights` set, made on a pawn whose `LightEnvironment` is a new object:
/// (pawn, template, the pawn's light environment).
fn lit(e: &mut Env, class: ClassId) -> (ObjRef, ObjRef, ObjRef) {
    let t = make(&mut e.vm, class, "Skel_Template");
    put(&mut e.vm, t, "bAcceptsLights", Value::Bool(true));
    let p = one_made(e, t);
    let light = make(&mut e.vm, e.object, "Light_Test");
    put(&mut e.vm, p, "LightEnvironment", Value::Object(Some(light)));
    (p, t, light)
}

/// 7.2 tests 1 and 3: a made skeletal component (and a toy subclass, standing in for `GearLikenessMeshComponent`),
/// `bAcceptsLights` set, not attached, its template's `LightEnvironment` different from the pawn's: no refusal; the
/// made component's `LightEnvironment` is the pawn's, and hook 3 writes nothing else.
#[test]
fn hook_3_a_skeletal_component_takes_the_pawn_s_light_environment() {
    for class_path in ["Test.ToyReattachSkeletal", "Test.ToyGearLikenessMesh"] {
        let mut e = env();
        let class = e.vm.find_class(class_path).unwrap();
        let (p, t, light) = lit(&mut e, class);
        let other = make(&mut e.vm, e.object, "Template_Light");
        put(&mut e.vm, t, "LightEnvironment", Value::Object(Some(other)));
        run(&mut e, p).unwrap();
        let made = made_of(&e, &entries(&e, p)[0]);
        assert_eq!(prop(&e.vm, made, "LightEnvironment"), Value::Object(Some(light)), "{class_path}");
        assert_eq!(prop(&e.vm, made, "PreviousLightEnvironment"), Value::Object(None), "{class_path}: nothing else");
    }
}

/// 7.2 test 2: the template's `LightEnvironment` already the pawn's: nothing.
#[test]
fn hook_3_the_same_light_environment_is_nothing() {
    let mut e = env();
    let skeletal = e.vm.find_class("Test.ToyReattachSkeletal").unwrap();
    let (p, t, light) = lit(&mut e, skeletal);
    put(&mut e.vm, t, "LightEnvironment", Value::Object(Some(light)));
    run(&mut e, p).unwrap();
    let made = made_of(&e, &entries(&e, p)[0]);
    assert_eq!(prop(&e.vm, made, "LightEnvironment"), Value::Object(Some(light)));
    assert_eq!(prop(&e.vm, made, "bNeedsReattach"), Value::Bool(false), "no setter ran");
}

/// 7.2 tests 4 and 5 + gaps section 2.3: a made `StaticMeshComponent` with `bAcceptsLights` set is now reclassified
/// to `LayerAbsent(STATIC_LIGHTMAP_LAYER)`, before any write; with `bAcceptsLights` clear it is nothing, and so is a
/// `CylinderComponent` (not a mesh component).
#[test]
fn hook_3_a_static_mesh_component_is_layer_absent() {
    use crate::world::render_hooks::{GAPS_RECORD, STATIC_LIGHTMAP_LAYER};
    let mut e = env();
    let class = e.vm.find_class("Test.ToyReattachStaticMesh").unwrap();
    let (p, _, _) = lit(&mut e, class);
    let before = Counters::read(&e.vm);
    match run(&mut e, p).unwrap_err() {
        VmError::NotYet(n) => {
            assert_eq!(
                (n.missing, n.what.as_ref(), n.record),
                (Missing::LayerAbsent(STATIC_LIGHTMAP_LAYER), STATIC_LIGHTMAP, GAPS_RECORD)
            );
        }
        other => panic!("expected LayerAbsent, got {other:?}"),
    }
    assert_eq!(Counters::read(&e.vm), before, "write-free");
    let mut e = env();
    let (p, t, _) = lit(&mut e, class);
    put(&mut e.vm, t, "bAcceptsLights", Value::Bool(false));
    run(&mut e, p).unwrap();
    let made = made_of(&e, &entries(&e, p)[0]);
    assert_eq!(prop(&e.vm, made, "LightEnvironment"), Value::Object(None));
    let mut e = env();
    let cylinder = e.cylinder;
    let (p, _, _) = lit(&mut e, cylinder);
    run(&mut e, p).unwrap();
    let made = made_of(&e, &entries(&e, p)[0]);
    assert_eq!(prop(&e.vm, made, "LightEnvironment"), Value::Object(None));
}

/// 7.2 test 6: on one component, hook 2's writes (`bOwnerNoSee`, `bNeedsReattach`) and then hook 3's
/// `LightEnvironment`, both after the walk's own writes (the entry and the component in the pawn's `Components`).
#[test]
fn hook_3_comes_after_hook_2_on_one_component() {
    let mut e = env();
    let skeletal = e.vm.find_class("Test.ToyReattachSkeletal").unwrap();
    let (p, _, light) = lit(&mut e, skeletal);
    controller_for(&mut e, p);
    run(&mut e, p).unwrap();
    let made = made_of(&e, &entries(&e, p)[0]);
    assert_eq!(prop(&e.vm, made, "bOwnerNoSee"), Value::Bool(true), "hook 2");
    assert_eq!(prop(&e.vm, made, "bNeedsReattach"), Value::Bool(true), "hook 2's reattach flag");
    assert_eq!(prop(&e.vm, made, "LightEnvironment"), Value::Object(Some(light)), "hook 3");
    assert!(prop(&e.vm, p, "Components").elements().unwrap().contains(&Value::Object(Some(made))), "the walk's attach");
}

/// 7.2 test 8: a template with `bAttached` set: `PreviousLightEnvironment`, `LightEnvironment`, then `bNeedsReattach`
/// (the owner rule passes for an ordinary pawn); with the pawn tick-disabled, `REATTACH_OWNER`, write-free.
#[test]
fn hook_3_an_attached_template_takes_the_setter_s_attached_path() {
    let mut e = env();
    let skeletal = e.vm.find_class("Test.ToyReattachSkeletal").unwrap();
    let (p, t, light) = lit(&mut e, skeletal);
    let old = make(&mut e.vm, e.object, "Template_Light");
    put(&mut e.vm, t, "LightEnvironment", Value::Object(Some(old)));
    put(&mut e.vm, t, "bAttached", Value::Bool(true));
    run(&mut e, p).unwrap();
    let made = made_of(&e, &entries(&e, p)[0]);
    assert_eq!(prop(&e.vm, made, "PreviousLightEnvironment"), Value::Object(Some(old)));
    assert_eq!(prop(&e.vm, made, "LightEnvironment"), Value::Object(Some(light)));
    assert_eq!(prop(&e.vm, made, "bNeedsReattach"), Value::Bool(true));
    let mut e = env();
    let skeletal = e.vm.find_class("Test.ToyReattachSkeletal").unwrap();
    let (p, t, _) = lit(&mut e, skeletal);
    put(&mut e.vm, t, "bAttached", Value::Bool(true));
    put(&mut e.vm, p, "bTickIsDisabled", Value::Bool(true));
    let (missing, what) = refused(&mut e, p);
    assert_eq!((missing, what.as_str()), (Missing::LayerAbsent(crate::world::component_setters::SCENE_RENDER_LAYER), REATTACH_OWNER));
}

/// 7.2 test 7: a component `LightEnvironment` declared as an int, and a component class without the deferred
/// reattach's fields whose template is attached: the planner's `VmError::Script` naming the field, before any write.
#[test]
fn hook_3_a_malformed_component_declaration_is_the_planner_s_error() {
    let mut e = env_opts(Opts { component_light_int: true, ..Opts::default() });
    let skeletal = e.vm.find_class("Test.ToyReattachSkeletal").unwrap();
    let (p, _, _) = lit(&mut e, skeletal);
    script_refusal(&mut e, p, "LightEnvironment");
    let mut e = env();
    let skeletal = e.skeletal;
    let (p, t, _) = lit(&mut e, skeletal);
    put(&mut e.vm, t, "bAttached", Value::Bool(true));
    script_refusal(&mut e, p, "bNeedsReattach");
}

/// 7.2 test 9: Maya-shaped: a skeletal attachment 0 named `Mesh` with lights accepted, then a skeletal `Parent`
/// attachment on it. The build passes attachment 0's hooks (hook 3 plans its `LightEnvironment`) and stops at the
/// `Parent` link, write-free. Since the link is answered (NATIVE_INITIALIZE_BODY_COMPOSITION.md section 8.1, lane
/// IMPL-CUSTOMHEAD-PARENT-LINK), that stop is the link's skeleton reader: two different meshes and no skeleton source.
#[test]
fn hook_3_a_maya_shaped_build_stops_at_the_parent_link() {
    let mut e = env();
    let skeletal = e.vm.find_class("Test.ToyReattachSkeletal").unwrap();
    let mesh = |e: &mut Env, leaf: &str| {
        let m = e.vm.defs.find(&mut e.vm.space, &ObjectPath::parse(&format!("GD_ToyBody.{leaf}")).unwrap()).unwrap().unwrap();
        e.vm.defs.ensure_loaded(&mut e.vm.space, m).unwrap();
        m
    };
    let (body_mesh, head_mesh) = (mesh(&mut e, "ToyBodyMesh"), mesh(&mut e, "ToyHeadMesh"));
    let body = make(&mut e.vm, skeletal, "Body_Template");
    put(&mut e.vm, body, "bAcceptsLights", Value::Bool(true));
    put(&mut e.vm, body, "SkeletalMesh", Value::Object(Some(body_mesh)));
    let head = make(&mut e.vm, skeletal, "Head_Template");
    put(&mut e.vm, head, "bAcceptsLights", Value::Bool(true));
    put(&mut e.vm, head, "SkeletalMesh", Value::Object(Some(head_mesh)));
    let a0 = attachment(&mut e, A { template: Some(body), data_name: "Mesh", ..A::default() });
    let a1 = attachment(&mut e, A { base: 0, template: Some(head), parent: PARENT_ID, index: 2, ..A::default() });
    let p = pawn_with(&mut e, vec![a0, a1]);
    let light = make(&mut e.vm, e.object, "Light_Test");
    put(&mut e.vm, p, "LightEnvironment", Value::Object(Some(light)));
    // Attachment 0 alone passes hook 3 with its one write.
    let direct = crate::world::render_hooks::light_environment(&e.vm, p, body, skeletal).unwrap();
    assert!(matches!(direct, Some(crate::world::component_setters::LightPlan::Detached(_))), "{direct:?}");
    let (missing, what) = refused(&mut e, p);
    assert!(matches!(missing, Missing::LayerAbsent(_)), "{missing:?}");
    assert!(what.contains("no skeleton source is installed"), "{what}");
}

/// Test 11: a template the store has not loaded, on a path that needs its values, is the not-settled `NotRead`, with
/// nothing loaded: hook 2 (a local player's cylinder) and hook 3 (a skeletal template with a light environment).
#[test]
fn an_unloaded_template_on_a_hook_path_is_not_settled() {
    let mut e = env();
    let (_, cyl, _) = store_templates(&mut e);
    let p = one_made(&mut e, cyl);
    controller_for(&mut e, p);
    hooks_not_read(&mut e, p, NOT_SETTLED);
    assert!(e.vm.defs.is_unloaded(&e.vm.space, cyl), "nothing loaded");

    let mut e = env();
    let (skel, _, _) = store_templates(&mut e);
    let p = one_made(&mut e, skel);
    let light = make(&mut e.vm, e.object, "Light_Test");
    put(&mut e.vm, p, "LightEnvironment", Value::Object(Some(light)));
    hooks_not_read(&mut e, p, NOT_SETTLED);
    assert!(e.vm.defs.is_unloaded(&e.vm.space, skel), "nothing loaded");
}

/// Test 12: a pawn `Controller` not declared as an object is a script error naming it, before any write.
#[test]
fn a_malformed_controller_field_is_a_script_error() {
    let mut e = env_opts(Opts { controller_int: true, ..Opts::default() });
    let cyl = make(&mut e.vm, e.cylinder, "Cyl_Template");
    let p = one_made(&mut e, cyl);
    // Write-free and intern-free, as every other refusal here (review r1 of #665; #657's LOW 4).
    script_refusal(&mut e, p, "Controller");
}

/// A script error before any write, nothing interned, its message naming `needle`.
fn script_refusal(e: &mut Env, p: ObjRef, needle: &str) {
    let (before, names) = (Counters::read(&e.vm), e.vm.space.names.len());
    match run(e, p).unwrap_err() {
        VmError::Script { message, .. } => assert!(message.contains(needle), "{message}"),
        other => panic!("{other:?}"),
    }
    assert_eq!((Counters::read(&e.vm), e.vm.space.names.len()), (before, names), "write-free and intern-free");
    assert!(entries(e, p).is_empty());
}

/// Test 12, the other half (review of #657, LOW 3): a pawn `LightEnvironment` not declared as an object, and a
/// `bOwnerNoSee` or `bAcceptsLights` that is not a bool, are script errors naming the field, before any write.
#[test]
fn malformed_light_environment_and_flag_fields_are_script_errors() {
    // The pawn's LightEnvironment declared as an int: hook 3 reads it for every made component.
    let mut e = env_opts(Opts { light_int: true, ..Opts::default() });
    let cyl = make(&mut e.vm, e.cylinder, "Cyl_Template");
    let p = one_made(&mut e, cyl);
    script_refusal(&mut e, p, "LightEnvironment");
    // bOwnerNoSee an int: hook 2's setter planner (a local player's reattach-ready cylinder).
    let mut e = env_opts(Opts { flags_int: true, ..Opts::default() });
    let rc = e.reattach_cylinder;
    let t = make(&mut e.vm, rc, "Cyl_Template");
    let p = one_made(&mut e, t);
    controller_for(&mut e, p);
    script_refusal(&mut e, p, "bOwnerNoSee");
    // bAcceptsLights an int: hook 3 on a mesh with a light environment.
    let mut e = env_opts(Opts { flags_int: true, ..Opts::default() });
    let skel = make(&mut e.vm, e.skeletal, "Skel_Template");
    let p = one_made(&mut e, skel);
    let light = make(&mut e.vm, e.object, "Light_Test");
    put(&mut e.vm, p, "LightEnvironment", Value::Object(Some(light)));
    script_refusal(&mut e, p, "bAcceptsLights");
}

/// Review of #657, LOW 2: the walk refuses a failed template before the hooks, so their not-settled answer for one is
/// tested on the hooks directly: hook 2 on a local player's pawn, and hook 3 with a light environment set.
#[test]
fn the_hooks_called_directly_refuse_a_failed_template_as_not_settled() {
    use crate::world::render_hooks::{light_environment, owner_no_see};
    let mut e = env();
    let (_, _, cycle) = store_templates(&mut e);
    assert!(e.vm.defs.ensure_loaded(&mut e.vm.space, cycle).is_err(), "the cycle export's load fails");
    assert!(e.vm.defs.is_failed(&e.vm.space, cycle));
    let p = pawn_with(&mut e, Vec::new());
    controller_for(&mut e, p);
    let light = make(&mut e.vm, e.object, "Light_Test");
    put(&mut e.vm, p, "LightEnvironment", Value::Object(Some(light)));
    let (before, names) = (Counters::read(&e.vm), e.vm.space.names.len());
    let class = e.vm.space.heap.get(cycle).unwrap().class;
    let not_settled = |r: Result<(), VmError>| {
        let VmError::NotYet(n) = r.unwrap_err() else { panic!() };
        assert_eq!((n.missing, &*n.what), (Missing::NotRead, NOT_SETTLED));
    };
    not_settled(owner_no_see(&e.vm, p, cycle, class).map(|_| ()));
    // Hook 3 needs a mesh class: the same failed handle asked as one (its class is a cylinder, so the mesh test is
    // the hand-picked skeletal class here).
    let skeletal = e.skeletal;
    not_settled(light_environment(&e.vm, p, cycle, skeletal).map(|_| ()));
    assert_eq!((Counters::read(&e.vm), e.vm.space.names.len()), (before, names), "read only");
}

// ---- Pawn.IsPlayerPawn() as the native (lane FIX-IS-PLAYER-PAWN-AND-UNBOUND-KEYS) -----------------------------------

/// The native answers by hook 2's pawn test (NATIVE_BODYCOMP_RENDER_HOOKS.md section 6): a `WillowPlayerPawn` true by
/// its class, a `WillowPawn` by its controller's `bIsPlayer` (no controller: false), an unlisted native class the
/// test's `NotRead`, a lazy controller the not-loaded `NotRead`, an unloaded receiver its own `NotRead`. Bound in Off
/// only, keep-existing; nothing written.
#[test]
fn is_player_pawn_answers_by_the_pawn_test() {
    use crate::world::render_hooks::{
        IS_PLAYER_PAWN, IS_PLAYER_PAWN_RECORD, PAWN_CONTROLLER_NOT_LOADED, PAWN_NOT_LOADED, PAWN_UNLISTED, is_player_pawn,
    };
    let native_not_read = |r: Result<bool, VmError>| {
        let VmError::NotYet(n) = r.unwrap_err() else { panic!() };
        assert_eq!((n.missing, n.record), (Missing::NotRead, IS_PLAYER_PAWN_RECORD), "the native's own record");
        n.what.to_string()
    };
    let mut e = env();
    let player = e.player_pawn;
    let p = make(&mut e.vm, player, "Pawn_Player");
    assert!(is_player_pawn(&e.vm, p).unwrap(), "a WillowPlayerPawn by its class");
    let pawn = e.pawn;
    let w = make(&mut e.vm, pawn, "Pawn_Willow");
    assert!(!is_player_pawn(&e.vm, w).unwrap(), "no controller");
    let wpc = e.willow_pc;
    controller_of(&mut e, w, wpc, false);
    assert!(!is_player_pawn(&e.vm, w).unwrap(), "a controller that is not a player's");
    controller_of(&mut e, w, wpc, true);
    assert!(is_player_pawn(&e.vm, w).unwrap(), "a player's controller");
    let u = unlisted_pawn(&mut e);
    assert!(!is_player_pawn(&e.vm, u).unwrap(), "non-Pawn Actor answers false");
    let object = e.object;
    let non_actor = class(&mut e.vm, "Test.ToyNonActorPawn", object, &[("Controller", PropKind::Object { class: object })]);
    e.vm.space.classes.mark_native(non_actor).unwrap();
    let na = make(&mut e.vm, non_actor, "NonActor_Direct");
    assert_eq!(native_not_read(is_player_pawn(&e.vm, na)), format!("{PAWN_UNLISTED} on Test.ToyNonActorPawn"));
    let (pc, _) = store_controllers(&mut e);
    put(&mut e.vm, w, "Controller", Value::Object(Some(pc)));
    assert_eq!(native_not_read(is_player_pawn(&e.vm, w)), PAWN_CONTROLLER_NOT_LOADED);
    assert!(e.vm.defs.is_unloaded(&e.vm.space, pc), "nothing loaded");
    assert_eq!(native_not_read(is_player_pawn(&e.vm, pc)), PAWN_NOT_LOADED);
    // The registration: Off binds the key once (a second call keeps it); Reference binds nothing.
    crate::world::render_hooks::register(&mut e.vm).unwrap();
    crate::world::render_hooks::register(&mut e.vm).unwrap();
    assert!(e.vm.has_native(IS_PLAYER_PAWN));
    let mut r = env();
    r.vm.parity = ParityMode::Reference;
    crate::world::render_hooks::register(&mut r.vm).unwrap();
    assert!(!r.vm.has_native(IS_PLAYER_PAWN));
}

// ---- NATIVE_BODY_COMPOSITION_GAPS.md section 5 (lane IMPL-BODY-COMPOSITION-GAPS) ------------------------------------

/// Section 5.1: `ParentAttachmentIdentifier == 'Mesh'` on a non-skeletal component sets `Pawn.Mesh = None`, clears
/// `CollisionComponent = None` when `bUseMeshForCollision == true`, skips skeletal writes, and still runs
/// `ReattachWeapons` (setting `Instigator = owner` on a held `WillowWeapon` without a third-person mesh).
#[test]
fn mesh_not_skeletal_clears_mesh_and_collision_and_runs_reattach() {
    let mut e = env();
    let cyl = make(&mut e.vm, e.cylinder, "NonSkelMesh_Template");
    let a = attachment(&mut e, A { template: Some(cyl), parent: MESH_ID, ..A::default() });
    let p = pawn_with(&mut e, vec![a]);
    let body = body_of(&e, p);
    put(&mut e.vm, body, "bUseMeshForCollision", Value::Bool(true));
    let stale_mesh = make(&mut e.vm, e.skeletal, "StaleMesh");
    let stale_col = make(&mut e.vm, e.cylinder, "StaleCol");
    put(&mut e.vm, p, "Mesh", Value::Object(Some(stale_mesh)));
    put(&mut e.vm, p, "CollisionComponent", Value::Object(Some(stale_col)));
    put(&mut e.vm, p, "MeshBodyCompositionIndex", Value::Byte(77));
    put(&mut e.vm, p, "RepMeshScale", Value::Float(3.5));
    let obj = e.object;
    let wp_cls = class(&mut e.vm, WILLOW_WEAPON, obj, &[
        ("ThirdPersonMesh", PropKind::Object { class: obj }),
        ("Instigator", PropKind::Object { class: obj }),
    ]);
    let gun = make(&mut e.vm, wp_cls, "HeldNoMesh");
    put(&mut e.vm, p, "Weapon", Value::Object(Some(gun)));

    run(&mut e, p).unwrap();
    assert_eq!(prop(&e.vm, p, "Mesh"), Value::Object(None), "non-skeletal Mesh cleared");
    assert_eq!(prop(&e.vm, p, "CollisionComponent"), Value::Object(None), "CollisionComponent cleared");
    assert_eq!(prop(&e.vm, p, "MeshBodyCompositionIndex"), Value::Byte(77), "skeletal writes skipped");
    assert_eq!(prop(&e.vm, p, "RepMeshScale"), Value::Float(3.5), "RepMeshScale skipped");
    assert_eq!(prop(&e.vm, gun, "Instigator"), Value::Object(Some(p)), "ReattachWeapons still ran");
}

/// Section 5.2 (`ACTOR_SOCKETS` and `other_target`):
/// 1. `Parent::Owner` with `MeshSocketName` matching an `Engine.SocketComponent` adds its `Translation`/`Rotation`
///    onto the made `PrimitiveComponent` and attaches to `Owner`.
/// 2. Missing socket on `Owner` delegates to `Pawn.Mesh` when set (attaching to its skeletal socket) and falls back to
///    `attach_to_actor` when neither matches.
/// 3. Non-skeletal actor-attached parent component delegates to `Owner` with `SocketName = None`, adding its local
///    `Translation`/`Rotation` onto the child.
#[test]
fn actor_sockets_and_other_target() {
    let mut e = env();
    let vec_s = e.vm.space.classes.struct_by_path("Engine.SkeletalMeshComponent.ToyVector").unwrap();
    let rot_s = e.vm.space.classes.struct_by_path("Engine.SkeletalMeshComponent.ToyRotator").unwrap();
    let prim_sub = class(&mut e.vm, "Test.ToyOffsetCylinder", e.cylinder, &[
        ("Translation", PropKind::Struct(vec_s)),
        ("Rotation", PropKind::Struct(rot_s)),
    ]);
    let sock_comp_cls = class(&mut e.vm, SOCKET_COMPONENT, e.actor_component, &[
        ("SocketName", PropKind::Name),
        ("Translation", PropKind::Struct(vec_s)),
        ("Rotation", PropKind::Struct(rot_s)),
    ]);

    // 1. SocketComponent hit on Owner.Components.
    let sc = make(&mut e.vm, sock_comp_cls, "ActorSock");
    let sn = name(&mut e.vm, "BackMount");
    put(&mut e.vm, sc, "SocketName", sn);
    let sc_loc = value(&e.vm, vec_s, vec![("X", Value::Float(10.0)), ("Y", Value::Float(-4.0)), ("Z", Value::Float(2.5))]);
    let sc_rot = value(&e.vm, rot_s, vec![("Pitch", Value::Int(100)), ("Yaw", Value::Int(200)), ("Roll", Value::Int(-50))]);
    put(&mut e.vm, sc, "Translation", sc_loc);
    put(&mut e.vm, sc, "Rotation", sc_rot);

    let kid_tpl = make(&mut e.vm, prim_sub, "OffsetKid");
    let k_loc = value(&e.vm, vec_s, vec![("X", Value::Float(1.0)), ("Y", Value::Float(2.0)), ("Z", Value::Float(3.0))]);
    let k_rot = value(&e.vm, rot_s, vec![("Pitch", Value::Int(10)), ("Yaw", Value::Int(20)), ("Roll", Value::Int(30))]);
    put(&mut e.vm, kid_tpl, "Translation", k_loc);
    put(&mut e.vm, kid_tpl, "Rotation", k_rot);

    // 2. Non-skeletal actor-attached parent -> child (`other_target`).
    let parent_tpl = make(&mut e.vm, prim_sub, "OffsetParent");
    let p_loc = value(&e.vm, vec_s, vec![("X", Value::Float(5.0)), ("Y", Value::Float(6.0)), ("Z", Value::Float(7.0))]);
    let p_rot = value(&e.vm, rot_s, vec![("Pitch", Value::Int(1)), ("Yaw", Value::Int(2)), ("Roll", Value::Int(3))]);
    put(&mut e.vm, parent_tpl, "Translation", p_loc);
    put(&mut e.vm, parent_tpl, "Rotation", p_rot);

    let a0 = attachment(&mut e, A { template: Some(kid_tpl), socket: "BackMount", index: 1, ..A::default() });
    let a1 = attachment(&mut e, A { template: Some(parent_tpl), index: 2, ..A::default() });
    let a2 = attachment(&mut e, A { base: 1, template: Some(kid_tpl), socket: "Ignored", index: 3, ..A::default() });
    let p = pawn_with(&mut e, vec![a0, a1, a2]);
    put(&mut e.vm, p, "Components", Value::array(vec![Value::Object(Some(sc))]));

    run(&mut e, p).unwrap();
    let list = entries(&e, p);
    let m0 = made_of(&e, &list[0]);
    let m2 = made_of(&e, &list[2]);
    assert_eq!(prop(&e.vm, m0, "Owner"), Value::Object(Some(p)));
    let t0 = prop(&e.vm, m0, "Translation");
    assert_eq!(field(&e.vm, &t0, "X", "v").unwrap(), Value::Float(11.0));
    assert_eq!(field(&e.vm, &t0, "Y", "v").unwrap(), Value::Float(-2.0));
    assert_eq!(field(&e.vm, &t0, "Z", "v").unwrap(), Value::Float(5.5));
    let r0 = prop(&e.vm, m0, "Rotation");
    assert_eq!(field(&e.vm, &r0, "Pitch", "r").unwrap(), Value::Int(110));
    assert_eq!(field(&e.vm, &r0, "Yaw", "r").unwrap(), Value::Int(220));
    assert_eq!(field(&e.vm, &r0, "Roll", "r").unwrap(), Value::Int(-20));

    // `other_target` child attached to Owner with parent's offset added.
    assert_eq!(prop(&e.vm, m2, "Owner"), Value::Object(Some(p)));
    let t2 = prop(&e.vm, m2, "Translation");
    assert_eq!(field(&e.vm, &t2, "X", "v").unwrap(), Value::Float(6.0));
    assert_eq!(field(&e.vm, &t2, "Y", "v").unwrap(), Value::Float(8.0));
    assert_eq!(field(&e.vm, &t2, "Z", "v").unwrap(), Value::Float(10.0));

    // 3. Miss on Owner.Components delegates to Pawn.Mesh (and falls back to attach_to_actor on miss).
    let mut e = env();
    let mesh_path = ObjectPath::parse("GD_ToyBody.ToyBodyMesh").unwrap();
    let m = e.vm.defs.find(&mut e.vm.space, &mesh_path).unwrap().unwrap();
    e.vm.defs.ensure_loaded(&mut e.vm.space, m).unwrap();
    let sock_cls = e.vm.find_class("Engine.SkeletalMeshSocket").unwrap();
    let sock = make(&mut e.vm, sock_cls, "MeshSock");
    let sn = name(&mut e.vm, "Shield");
    let bn = name(&mut e.vm, "Spine1");
    put(&mut e.vm, sock, "SocketName", sn);
    put(&mut e.vm, sock, "BoneName", bn);
    put(&mut e.vm, m, "Sockets", Value::array(vec![Value::Object(Some(sock))]));
    let skel = skel_with(&mut e, None);
    put(&mut e.vm, skel, "SkeletalMesh", Value::Object(Some(m)));
    let cyl = make(&mut e.vm, e.cylinder, "Cyl_Template");
    let a_mesh = attachment(&mut e, A { template: Some(skel), parent: MESH_ID, index: 1, ..A::default() });
    let a_hit = attachment(&mut e, A { template: Some(cyl), socket: "Shield", index: 2, ..A::default() });
    let a_miss = attachment(&mut e, A { template: Some(cyl), socket: "NoSuchSocket", index: 3, ..A::default() });
    let p = pawn_with(&mut e, vec![a_mesh, a_hit, a_miss]);
    struct RootOnlySkel;
    impl crate::world::skeletal::SkeletonSource for RootOnlySkel {
        fn skeleton(&self, _p: &str, _pa: &str, _l: &str) -> Result<Option<crate::world::skeletal::ReferenceSkeleton>, String> {
            Ok(Some(crate::world::skeletal::ReferenceSkeleton {
                bones: vec![crate::world::skeletal::SkeletonBone { name: "Root".to_string(), parent: None, bind: None }],
            }))
        }
    }
    crate::world::skeletal::SkeletalMeshes::install(&mut e.vm, Box::new(RootOnlySkel)).unwrap();
    run(&mut e, p).unwrap();
    let list = entries(&e, p);
    let m_mesh = made_of(&e, &list[0]);
    let m_hit = made_of(&e, &list[1]);
    let m_miss = made_of(&e, &list[2]);
    let atts = prop(&e.vm, m_mesh, "Attachments");
    assert_eq!(atts.elements().unwrap().len(), 1, "miss on Owner delegated to Pawn.Mesh");
    assert_eq!(field(&e.vm, &atts.elements().unwrap()[0], "Component", "a").unwrap(), Value::Object(Some(m_hit)));
    assert_eq!(prop(&e.vm, m_miss, "Owner"), Value::Object(Some(p)), "double miss falls back to attach_to_actor");
}

/// Section 5.3 (`REBUILD`): non-empty `InstanceDataState.Data` with switches, customs, and unattached components tears
/// down in reverse (removing old components from `Owner.Components` and clearing `Owner`), empties `Data`, and
/// rebuilds cleanly; deferred `ParticleSystemComponent` (`DeleteByOwner == false`) refuses `NotPorted` write-free;
/// `IDT_Object` `SkelControlBase` refuses `LayerAbsent(ANIM_LAYER)` write-free.
#[test]
fn rebuild_tears_down_in_reverse_and_rebuilds() {
    let mut e = env();
    let cyl = make(&mut e.vm, e.cylinder, "FreshCyl");
    let a = attachment(&mut e, A { template: Some(cyl), index: 1, ..A::default() });
    let p = pawn_with(&mut e, vec![a]);
    let old1 = make(&mut e.vm, e.cylinder, "Old1");
    let old2 = make(&mut e.vm, e.cylinder, "Old2");
    put(&mut e.vm, old1, "Owner", Value::Object(Some(p)));
    put(&mut e.vm, old2, "Owner", Value::Object(Some(p)));
    put(&mut e.vm, p, "Components", Value::array(vec![Value::Object(Some(old1)), Value::Object(Some(old2))]));
    let union = e.union;
    let mk_comp = |e: &Env, c: ObjRef| {
        let mut u = e.vm.space.classes.struct_defaults(union).unwrap();
        set_field(&e.vm, &mut u, "Type", Value::Byte(COMPONENT), "u").unwrap();
        let mut cd = field(&e.vm, &u, "ComponentData", "u").unwrap();
        set_field(&e.vm, &mut cd, "Component", Value::Object(Some(c)), "cd").unwrap();
        set_field(&e.vm, &mut u, "ComponentData", cd, "u").unwrap();
        u
    };
    let mut sw = e.vm.space.classes.struct_defaults(union).unwrap();
    set_field(&e.vm, &mut sw, "Type", Value::Byte(SWITCH), "u").unwrap();
    let mut ch = e.vm.space.classes.struct_defaults(union).unwrap();
    set_field(&e.vm, &mut ch, "Type", Value::Byte(HEAD), "u").unwrap();
    let mut set = prop(&e.vm, p, "InstanceDataState");
    set_field(&e.vm, &mut set, "Data", Value::array(vec![mk_comp(&e, old1), sw, ch, mk_comp(&e, old2)]), "s").unwrap();
    put(&mut e.vm, p, "InstanceDataState", set);

    run(&mut e, p).unwrap();
    assert_eq!(entries(&e, p).len(), 1, "rebuilt cleanly");
    let fresh = made_of(&e, &entries(&e, p)[0]);
    assert_eq!(prop(&e.vm, old1, "Owner"), Value::Object(None));
    assert_eq!(prop(&e.vm, old2, "Owner"), Value::Object(None));
    assert_eq!(prop(&e.vm, p, "Components"), Value::array(vec![Value::Object(Some(fresh))]));

    // ParticleSystemComponent with DeleteByOwner == false -> NotPorted write-free.
    let mut e = env();
    let psc_cls = class(&mut e.vm, PARTICLE_SYSTEM, e.actor_component, &[]);
    let psc = make(&mut e.vm, psc_cls, "OldPSC");
    let cyl = make(&mut e.vm, e.cylinder, "FreshCyl");
    let a_fresh = attachment(&mut e, A { template: Some(cyl), ..A::default() });
    let p = pawn_with(&mut e, vec![a_fresh]);
    let mut u = e.vm.space.classes.struct_defaults(e.union).unwrap();
    set_field(&e.vm, &mut u, "Type", Value::Byte(COMPONENT), "u").unwrap();
    set_field(&e.vm, &mut u, "DeleteByOwner", Value::Bool(false), "u").unwrap();
    let mut cd = field(&e.vm, &u, "ComponentData", "u").unwrap();
    set_field(&e.vm, &mut cd, "Component", Value::Object(Some(psc)), "cd").unwrap();
    set_field(&e.vm, &mut u, "ComponentData", cd, "u").unwrap();
    let mut set = prop(&e.vm, p, "InstanceDataState");
    set_field(&e.vm, &mut set, "Data", Value::array(vec![u]), "s").unwrap();
    put(&mut e.vm, p, "InstanceDataState", set);
    let before = Counters::read(&e.vm);
    let VmError::NotYet(n) = run(&mut e, p).unwrap_err() else { panic!("expected NotYet") };
    assert_eq!((n.missing, n.what.as_ref()), (Missing::NotPorted, REBUILD));
    assert_eq!(Counters::read(&e.vm), before, "write-free");

    // IDT_Object holding SkelControlBase -> LayerAbsent(ANIM_LAYER) write-free.
    let mut e = env();
    let sc_cls = e.vm.find_class(SKEL_CONTROL_BASE).unwrap();
    let sc = make(&mut e.vm, sc_cls, "OldCtrl");
    let cyl = make(&mut e.vm, e.cylinder, "FreshCyl");
    let a_fresh = attachment(&mut e, A { template: Some(cyl), ..A::default() });
    let p = pawn_with(&mut e, vec![a_fresh]);
    let mut u = e.vm.space.classes.struct_defaults(e.union).unwrap();
    set_field(&e.vm, &mut u, "Type", Value::Byte(4), "u").unwrap();
    set_field(&e.vm, &mut u, "Object", Value::Object(Some(sc)), "u").unwrap();
    let mut set = prop(&e.vm, p, "InstanceDataState");
    set_field(&e.vm, &mut set, "Data", Value::array(vec![u]), "s").unwrap();
    put(&mut e.vm, p, "InstanceDataState", set);
    let before = Counters::read(&e.vm);
    let VmError::NotYet(n) = run(&mut e, p).unwrap_err() else { panic!("expected NotYet") };
    assert_eq!((n.missing, n.what.as_ref()), (Missing::LayerAbsent(ANIM_LAYER), REBUILD));
    assert_eq!(Counters::read(&e.vm), before, "write-free");
}

/// Section 5.3 (`CLIENT_APPLY`): non-authority owner with `bNeedToApplyThisState == true` and `SwitchStateBitField != 0`
/// unpacks `ActiveSwitchValues`, updates the switch's `Int`, builds the matching branch's children (skipping the old
/// branch), and clears `bNeedToApplyThisState = false`; when `SwitchStateBitField == 0`, keeps it `true`.
#[test]
fn client_apply_unpacks_switches_and_clears_flag() {
    let mut e = env();
    let c0 = make(&mut e.vm, e.cylinder, "Branch0");
    let c1 = make(&mut e.vm, e.cylinder, "Branch1");
    let mut sw = attachment(&mut e, A { ty: SWITCH, index: 1, ..A::default() });
    let mut d = field(&e.vm, &sw, "Data", "b").unwrap();
    set_field(&e.vm, &mut d, "BitsRequiredForMaxSwitchValue", Value::Byte(2), "u").unwrap();
    set_field(&e.vm, &mut d, "MaxSwitchValue", Value::Byte(2), "u").unwrap();
    set_field(&e.vm, &mut d, "Float", Value::Float(0.0), "u").unwrap();
    set_field(&e.vm, &mut d, "Int", Value::Int(0), "u").unwrap();
    set_field(&e.vm, &mut sw, "Data", d, "b").unwrap();
    let a0 = attachment(&mut e, A { base: 0, switch_id: 0, template: Some(c0), index: 2, ..A::default() });
    let a1 = attachment(&mut e, A { base: 0, switch_id: 1, template: Some(c1), index: 3, ..A::default() });
    let p = pawn_with(&mut e, vec![sw, a0, a1]);
    put(&mut e.vm, p, "Role", Value::Byte(2));
    let mut r = prop(&e.vm, p, "ReplicatedInstanceDataState");
    set_field(&e.vm, &mut r, "bNeedToApplyThisState", Value::Bool(true), "r").unwrap();
    set_field(&e.vm, &mut r, "SwitchStateBitField", Value::Int(1), "r").unwrap();
    set_field(&e.vm, &mut r, "ActiveSwitchValues", Value::Int(1), "r").unwrap();
    put(&mut e.vm, p, "ReplicatedInstanceDataState", r);

    run(&mut e, p).unwrap();
    let list = entries(&e, p);
    assert_eq!(list.len(), 2, "switch + branch 1 only");
    assert_eq!(field(&e.vm, &list[0], "Int", "u").unwrap(), Value::Int(1), "unpacked switch value");
    assert_eq!(field(&e.vm, &list[1], "BodyCompositionIndex", "u").unwrap(), Value::Int(3), "branch 1 built");
    let r_after = prop(&e.vm, p, "ReplicatedInstanceDataState");
    assert_eq!(field(&e.vm, &r_after, "bNeedToApplyThisState", "r").unwrap(), Value::Bool(false), "cleared");

    // With SwitchStateBitField == 0, bNeedToApplyThisState stays true.
    let mut e = env();
    let c0 = make(&mut e.vm, e.cylinder, "Branch0");
    let a_c0 = attachment(&mut e, A { template: Some(c0), ..A::default() });
    let p = pawn_with(&mut e, vec![a_c0]);
    put(&mut e.vm, p, "Role", Value::Byte(2));
    let mut r = prop(&e.vm, p, "ReplicatedInstanceDataState");
    set_field(&e.vm, &mut r, "bNeedToApplyThisState", Value::Bool(true), "r").unwrap();
    put(&mut e.vm, p, "ReplicatedInstanceDataState", r);
    run(&mut e, p).unwrap();
    let r_after = prop(&e.vm, p, "ReplicatedInstanceDataState");
    assert_eq!(field(&e.vm, &r_after, "bNeedToApplyThisState", "r").unwrap(), Value::Bool(true), "stays true");
}

/// Section 5.3 (`MENU_MODES`): modes 1, 2, 4, 5 set `DepthPriorityGroup`, `bOnlyOwnerSee`, `HiddenGame`,
/// `TranslucencySortPriority`, and `bNeedsReattach` via `component_setters`; `Mesh` and `CylinderComponent` hooks are
/// skipped outside modes 0 and 3; modes 1 and 2 on `WillowPlayerPawn` refuse `NotPorted` write-free.
#[test]
fn menu_modes_set_visibility_and_gate_post_init() {
    for (mode, want_dpg, want_only_owner, want_hidden, want_sort, want_reattach) in [
        (1u8, 2u8, true, false, 255u8, true),
        (2u8, 1u8, true, false, 255u8, true),
        (4u8, 0u8, false, false, 0u8, false),
        (5u8, 2u8, false, false, 0u8, true),
    ] {
        let mut e = env();
        let menu_cyl = class(&mut e.vm, "Test.ToyMenuCylinder", e.reattach_cylinder, &[
            ("DepthPriorityGroup", PropKind::Byte { enum_: None }),
            ("bOnlyOwnerSee", PropKind::Bool),
            ("HiddenGame", PropKind::Bool),
            ("TranslucencySortPriority", PropKind::Byte { enum_: None }),
        ]);
        let tpl = make(&mut e.vm, menu_cyl, "MenuCyl_Template");
        let a = attachment(&mut e, A { template: Some(tpl), parent: CYLINDER_ID, ..A::default() });
        let p = pawn_with(&mut e, vec![a]);
        let composition = prop(&e.vm, prop_object(&e, p, "BodyClass"), "BodyComposition");
        let set = prop(&e.vm, p, "InstanceDataState");
        let replicated = prop(&e.vm, p, "ReplicatedInstanceDataState");
        build(
            &mut e.vm,
            Inputs { owner: Some(p), composition, set, replicated, mode },
        )
        .unwrap();
        let made = made_of(&e, &entries(&e, p)[0]);
        assert_eq!(prop(&e.vm, made, "DepthPriorityGroup"), Value::Byte(want_dpg), "mode {mode} DPG");
        assert_eq!(prop(&e.vm, made, "bOnlyOwnerSee"), Value::Bool(want_only_owner), "mode {mode} bOnlyOwnerSee");
        assert_eq!(prop(&e.vm, made, "HiddenGame"), Value::Bool(want_hidden), "mode {mode} HiddenGame");
        assert_eq!(prop(&e.vm, made, "TranslucencySortPriority"), Value::Byte(want_sort), "mode {mode} Sort");
        assert_eq!(prop(&e.vm, made, "bNeedsReattach"), Value::Bool(want_reattach), "mode {mode} bNeedsReattach");
        assert_eq!(prop(&e.vm, p, "CylinderComponent"), Value::Object(None), "mode {mode} skips CylinderComponent");
    }

    // Modes 1 and 2 on `WillowPlayerPawn` refuse with `Missing::NotPorted` (`MENU_MODES`), write-free.
    for mode in [1u8, 2u8] {
        let mut e = env();
        let pp_cls = e.player_pawn;
        let cyl = make(&mut e.vm, e.cylinder, "Cyl");
        let a_pp = attachment(&mut e, A { template: Some(cyl), ..A::default() });
        let p = pawn_of(&mut e, pp_cls, vec![a_pp]);
        let composition = prop(&e.vm, prop_object(&e, p, "BodyClass"), "BodyComposition");
        let set = prop(&e.vm, p, "InstanceDataState");
        let replicated = prop(&e.vm, p, "ReplicatedInstanceDataState");
        let before = Counters::read(&e.vm);
        let err = build(
            &mut e.vm,
            Inputs { owner: Some(p), composition, set, replicated, mode },
        )
        .unwrap_err();
        let VmError::NotYet(n) = err else { panic!("{err:?}") };
        assert_eq!((n.missing, n.what.as_ref()), (Missing::NotPorted, MENU_MODES), "mode {mode}");
        assert_eq!(Counters::read(&e.vm), before, "mode {mode} write-free");
    }
}

/// Section 5.3 (`OBJECT_TEMPLATES`, `unknown_type`, `HIT_REGION`):
/// - Unknown `EInstanceDataType` byte -> `Made::No`, zero entries;
/// - `IDT_Object` with non-`SkelControlBase` -> `Made::No`; with `SkelControlBase` on skeletal parent ->
///   `LayerAbsent(ANIM_LAYER)` (`OBJECT_TEMPLATES`) write-free;
/// - `IDT_ActorTemplate` with `IDR_Server` (1) on `NM_Client` (3) -> `Made::No`;
/// - `BodyHitRegionDefinition` with `BehaviorProviderDefinition == None` or empty `BehaviorSequences` -> exact no-op
///   with `HitRegionDefinition` preserved in `InstanceDataState.Data`.
#[test]
fn object_templates_unknown_type_and_hit_region() {
    let mut e = env();
    let cyl = make(&mut e.vm, e.cylinder, "Cyl_Template");
    let obj = e.object;
    let plain = make(&mut e.vm, obj, "PlainObj");
    let actor_cls = e.vm.find_class("Engine.Actor").unwrap();
    let arch = make(&mut e.vm, actor_cls, "ServerOnlyActor");

    // 1. Unknown type (99) + IDT_Object non-SkelControlBase + IDT_ActorTemplate (IDR_Server on NM_Client).
    let a_unk = attachment(&mut e, A { ty: 99, index: 1, ..A::default() });
    let mut a_obj = attachment(&mut e, A { ty: 4, index: 2, ..A::default() });
    let mut d = field(&e.vm, &a_obj, "Data", "b").unwrap();
    set_field(&e.vm, &mut d, "Object", Value::Object(Some(plain)), "u").unwrap();
    set_field(&e.vm, &mut a_obj, "Data", d, "b").unwrap();

    let mut a_srv = attachment(&mut e, A { ty: ACTOR_TEMPLATE, index: 3, ..A::default() });
    let mut d = field(&e.vm, &a_srv, "Data", "b").unwrap();
    set_field(&e.vm, &mut d, "Object", Value::Object(Some(arch)), "u").unwrap();
    set_field(&e.vm, &mut d, "Replication", Value::Byte(0), "u").unwrap(); // IDR_Server
    set_field(&e.vm, &mut a_srv, "Data", d, "b").unwrap();

    // 2. BodyHitRegionDefinition with BehaviorProviderDefinition == None and empty BehaviorSequences -> exact no-op.
    let bpd_cls = class(&mut e.vm, "GearboxFramework.BehaviorProviderDefinition", obj, &[
        ("BehaviorSequences", PropKind::Array(Box::new(PropKind::Int))),
    ]);
    let hr_cls = class(&mut e.vm, BODY_HIT_REGION, obj, &[
        ("BehaviorProviderDefinition", PropKind::Object { class: obj }),
    ]);
    let hr_none = make(&mut e.vm, hr_cls, "HitNone");
    let empty_bpd = make(&mut e.vm, bpd_cls, "EmptyBPD");
    let hr_empty = make(&mut e.vm, hr_cls, "HitEmpty");
    put(&mut e.vm, hr_empty, "BehaviorProviderDefinition", Value::Object(Some(empty_bpd)));
    let a_hr1 = attachment(&mut e, A { template: Some(cyl), hit_region: Some(hr_none), index: 4, ..A::default() });
    let a_hr2 = attachment(&mut e, A { template: Some(cyl), hit_region: Some(hr_empty), index: 5, ..A::default() });

    let wi_cls = class(&mut e.vm, "Engine.WorldInfo", obj, &[("NetMode", PropKind::Byte { enum_: None })]);
    let wi = make(&mut e.vm, wi_cls, "ClientWorldInfo");
    put(&mut e.vm, wi, "NetMode", Value::Byte(3)); // NM_Client
    let sub_pawn = class(&mut e.vm, "WillowGame.ToyClientPawn", e.pawn, &[("WorldInfo", PropKind::Object { class: wi_cls })]);
    let p = pawn_of(&mut e, sub_pawn, vec![a_unk, a_obj, a_srv, a_hr1, a_hr2]);
    put(&mut e.vm, p, "WorldInfo", Value::Object(Some(wi)));

    run(&mut e, p).unwrap();
    let list = entries(&e, p);
    assert_eq!(list.len(), 2, "only the two hit-region components made; unknown, non-SkelControl, and client-skipped actor skipped");
    let cd0 = field(&e.vm, &list[0], "ComponentData", "u").unwrap();
    let cd1 = field(&e.vm, &list[1], "ComponentData", "u").unwrap();
    assert_eq!(field(&e.vm, &cd0, "HitRegionDefinition", "cd").unwrap(), Value::Object(Some(hr_none)));
    assert_eq!(field(&e.vm, &cd1, "HitRegionDefinition", "cd").unwrap(), Value::Object(Some(hr_empty)));

    // 3. IDT_Object holding SkelControlBase on a skeletal parent -> LayerAbsent(ANIM_LAYER) write-free.
    let mut e = env();
    let skel = skel_with(&mut e, None);
    let sc_cls = e.vm.find_class(SKEL_CONTROL_BASE).unwrap();
    let sc = make(&mut e.vm, sc_cls, "ToyCtrl");
    let a0 = attachment(&mut e, A { template: Some(skel), index: 1, ..A::default() });
    let mut a1 = attachment(&mut e, A { base: 0, ty: 4, index: 2, ..A::default() });
    let mut d = field(&e.vm, &a1, "Data", "b").unwrap();
    set_field(&e.vm, &mut d, "Object", Value::Object(Some(sc)), "u").unwrap();
    set_field(&e.vm, &mut a1, "Data", d, "b").unwrap();
    let p = pawn_with(&mut e, vec![a0, a1]);
    assert_eq!(refused(&mut e, p), (Missing::LayerAbsent(ANIM_LAYER), OBJECT_TEMPLATES.to_string()));
}

/// Pre-Sol audit (#907 vs #904 `ebaa96657`):
/// - non-resident `owner` refuses write-free with `NotRead`;
/// - non-resident `BodyClass` does NOT refuse when no `Mesh`/`CylinderComponent` dereferences `bUseMeshForCollision`,
///   and refuses write-free with `NotRead` when `CylinderComponent` dereferences it;
/// - non-resident skeletal sibling in `Owner.Components` during `REBUILD` refuses write-free with `NotRead`;
/// - zero native shadows.
#[test]
fn pre_sol_residency_on_dereference_and_rebuild_sibling() {
    let mut e = env();
    let cyl = make(&mut e.vm, e.cylinder, "CylTpl");
    let plain_a = attachment(&mut e, A { template: Some(cyl), ..A::default() });
    let p_ok = pawn_with(&mut e, vec![plain_a.clone()]);
    let composition = prop(&e.vm, prop_object(&e, p_ok, "BodyClass"), "BodyComposition");
    let set = prop(&e.vm, p_ok, "InstanceDataState");
    let replicated = prop(&e.vm, p_ok, "ReplicatedInstanceDataState");

    // 1. Non-resident owner refuses write-free with NotRead.
    let short_owner = e
        .vm
        .space
        .alloc_stand_in(e.pawn, "ShortOwner", Origin::Default { class: e.pawn })
        .unwrap();
    let before = Counters::read(&e.vm);
    let err = build(
        &mut e.vm,
        Inputs {
            owner: Some(short_owner),
            composition: composition.clone(),
            set: set.clone(),
            replicated: replicated.clone(),
            mode: 0,
        },
    )
    .unwrap_err();
    let VmError::NotYet(ny) = err else { panic!("expected NotYet, got {err:?}") };
    assert_eq!(ny.missing, Missing::NotRead);
    assert_eq!(Counters::read(&e.vm), before, "unloaded owner write-free");

    // 2. Non-resident BodyClass: plain attachment (no Mesh/Cylinder hook) succeeds without dereferencing BodyClass.
    let short_bc = e
        .vm
        .space
        .alloc_stand_in(e.body, "ShortBodyClass", Origin::Default { class: e.body })
        .unwrap();
    put(&mut e.vm, p_ok, "BodyClass", Value::Object(Some(short_bc)));
    build(
        &mut e.vm,
        Inputs { owner: Some(p_ok), composition: composition.clone(), set, replicated, mode: 0 },
    )
    .unwrap();
    assert_eq!(entries(&e, p_ok).len(), 1);

    // 3. Non-resident BodyClass + CylinderComponent hook refuses write-free with NotRead.
    let cyl_a = attachment(&mut e, A { template: Some(cyl), parent: CYLINDER_ID, ..A::default() });
    let p_cyl = pawn_with(&mut e, vec![cyl_a]);
    let cyl_comp = prop(&e.vm, prop_object(&e, p_cyl, "BodyClass"), "BodyComposition");
    let cyl_set = prop(&e.vm, p_cyl, "InstanceDataState");
    let cyl_rep = prop(&e.vm, p_cyl, "ReplicatedInstanceDataState");
    put(&mut e.vm, p_cyl, "BodyClass", Value::Object(Some(short_bc)));
    let before = Counters::read(&e.vm);
    let err = build(
        &mut e.vm,
        Inputs { owner: Some(p_cyl), composition: cyl_comp, set: cyl_set, replicated: cyl_rep, mode: 0 },
    )
    .unwrap_err();
    let VmError::NotYet(ny) = err else { panic!("expected NotYet, got {err:?}") };
    assert_eq!(ny.missing, Missing::NotRead);
    assert_eq!(Counters::read(&e.vm), before, "unloaded BodyClass on Cylinder hook write-free");

    // 4. REBUILD with an unloaded skeletal sibling in Owner.Components refuses write-free before tearing down.
    let short_skel = e
        .vm
        .space
        .alloc_stand_in(e.skeletal, "ShortSkelSibling", Origin::Default { class: e.skeletal })
        .unwrap();
    let mut comps = prop(&e.vm, p_ok, "Components").elements().unwrap().to_vec();
    comps.push(Value::Object(Some(short_skel)));
    put(&mut e.vm, p_ok, "Components", Value::array(comps));
    let set_after = prop(&e.vm, p_ok, "InstanceDataState");
    let rep_after = prop(&e.vm, p_ok, "ReplicatedInstanceDataState");
    let before = Counters::read(&e.vm);
    let err = build(
        &mut e.vm,
        Inputs { owner: Some(p_ok), composition, set: set_after, replicated: rep_after, mode: 0 },
    )
    .unwrap_err();
    let VmError::NotYet(ny) = err else { panic!("expected NotYet, got {err:?}") };
    assert_eq!(ny.missing, Missing::NotRead);
    assert_eq!(Counters::read(&e.vm), before, "REBUILD with unloaded skeletal sibling write-free");
    assert!(e.vm.native_shadows().is_empty(), "zero native shadows");
}

/// Wave 3 Class E hardening (#907): non-finite `InstanceDataUnion.Float` in client-side replicated switch unpacking
/// refuses write-free with `VmError::Script` before mask width conversion.
#[test]
fn client_apply_rejects_non_finite_template_float_write_free() {
    for bad_float in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let mut e = env();
        let mut sw = attachment(&mut e, A { ty: SWITCH, index: 1, ..A::default() });
        let mut d = field(&e.vm, &sw, "Data", "b").unwrap();
        set_field(&e.vm, &mut d, "BitsRequiredForMaxSwitchValue", Value::Byte(0), "u").unwrap();
        set_field(&e.vm, &mut d, "Float", Value::Float(bad_float), "u").unwrap();
        set_field(&e.vm, &mut d, "Int", Value::Int(0), "u").unwrap();
        set_field(&e.vm, &mut sw, "Data", d, "b").unwrap();
        let p = pawn_with(&mut e, vec![sw]);
        put(&mut e.vm, p, "Role", Value::Byte(2));
        let mut r = prop(&e.vm, p, "ReplicatedInstanceDataState");
        set_field(&e.vm, &mut r, "bNeedToApplyThisState", Value::Bool(true), "r").unwrap();
        set_field(&e.vm, &mut r, "SwitchStateBitField", Value::Int(1), "r").unwrap();
        set_field(&e.vm, &mut r, "ActiveSwitchValues", Value::Int(1), "r").unwrap();
        put(&mut e.vm, p, "ReplicatedInstanceDataState", r);

        let before = Counters::read(&e.vm);
        match run(&mut e, p) {
            Err(VmError::Script { message, .. }) => assert!(message.contains("not finite"), "{message}"),
            other => panic!("expected VmError::Script for bad_float={bad_float}, got {other:?}"),
        }
        assert_eq!(Counters::read(&e.vm), before, "non-finite Float refusal must be write-free");
    }
}

/// Wave 4 Class H hardening (#907): malformed `Translation`, `InstanceDataUnion.Object`, and sibling skeletal
/// `Attachments` entries propagate `VmError::Script` write-free instead of being swallowed by `.ok()`.
#[test]
fn malformed_optional_and_attachment_fields_refuse_write_free() {
    // 1. Malformed `InstanceDataUnion.Object` (non-object value) on `Kind::Object` refuses write-free.
    {
        let mut e = env();
        let p = pawn_with(&mut e, vec![]);
        let mut a_obj = attachment(&mut e, A { ty: 4, index: 1, ..A::default() });
        let mut d = field(&e.vm, &a_obj, "Data", "b").unwrap();
        set_field(&e.vm, &mut d, "Object", Value::Int(7), "u").unwrap();
        set_field(&e.vm, &mut a_obj, "Data", d, "b").unwrap();
        let mut composition = prop(&e.vm, prop_object(&e, p, "BodyClass"), "BodyComposition");
        set_field(&e.vm, &mut composition, "Attachments", Value::array(vec![a_obj]), "BodyComposition").unwrap();
        let set = prop(&e.vm, p, "InstanceDataState");
        let replicated = prop(&e.vm, p, "ReplicatedInstanceDataState");
        let before = Counters::read(&e.vm);
        match build(&mut e.vm, Inputs { owner: Some(p), composition, set, replicated, mode: 0 }) {
            Err(VmError::Script { message, .. }) => assert!(message.contains("InstanceDataUnion.Object"), "{message}"),
            other => panic!("expected VmError::Script for malformed Object, got {other:?}"),
        }
        assert_eq!(Counters::read(&e.vm), before, "malformed Object refusal must be write-free");
    }

    // 2. Malformed `Translation` (non-struct prop) on a SocketComponent refuses write-free in `local_offset_of`.
    {
        let mut e = env();
        let sock_comp_cls = class(&mut e.vm, SOCKET_COMPONENT, e.actor_component, &[
            ("SocketName", PropKind::Name),
            ("Translation", PropKind::Int),
        ]);
        let sc = make(&mut e.vm, sock_comp_cls, "BadOffsetSock");
        let sn = name(&mut e.vm, "BackMount");
        put(&mut e.vm, sc, "SocketName", sn);
        put(&mut e.vm, sc, "Translation", Value::Int(12));
        let kid_tpl = make(&mut e.vm, e.cylinder, "OffsetKid");
        let a0 = attachment(&mut e, A { template: Some(kid_tpl), socket: "BackMount", index: 1, ..A::default() });
        let p = pawn_with(&mut e, vec![a0]);
        put(&mut e.vm, p, "Components", Value::array(vec![Value::Object(Some(sc))]));
        let before = Counters::read(&e.vm);
        match run(&mut e, p) {
            Err(VmError::Script { message, .. }) => assert!(message.contains("Translation"), "{message}"),
            other => panic!("expected VmError::Script for malformed Translation, got {other:?}"),
        }
        assert_eq!(Counters::read(&e.vm), before, "malformed Translation refusal must be write-free");
    }

    // 3. Malformed `Attachment` entry in a sibling skeletal component's `Attachments` during REBUILD refuses write-free.
    {
        let mut e = env();
        let cyl = make(&mut e.vm, e.cylinder, "RebuildCyl");
        let a = attachment(&mut e, A { template: Some(cyl), index: 1, ..A::default() });
        let p = pawn_with(&mut e, vec![a]);
        run(&mut e, p).unwrap();

        let bad_skel_cls = class(&mut e.vm, "Test.ToyBadAttachSkel", e.skeletal, &[
            ("Attachments", PropKind::Array(Box::new(PropKind::Int))),
        ]);
        let bad_skel = make(&mut e.vm, bad_skel_cls, "SiblingBadAttach");
        put(&mut e.vm, bad_skel, "Attachments", Value::array(vec![Value::Int(99)]));

        let mut comps = prop(&e.vm, p, "Components").elements().unwrap().to_vec();
        comps.push(Value::Object(Some(bad_skel)));
        put(&mut e.vm, p, "Components", Value::array(comps));

        let composition = prop(&e.vm, prop_object(&e, p, "BodyClass"), "BodyComposition");
        let set_after = prop(&e.vm, p, "InstanceDataState");
        let rep_after = prop(&e.vm, p, "ReplicatedInstanceDataState");
        let before = Counters::read(&e.vm);
        match build(&mut e.vm, Inputs { owner: Some(p), composition, set: set_after, replicated: rep_after, mode: 0 }) {
            Err(VmError::Script { message, .. }) => assert!(message.contains("Attachment"), "{message}"),
            other => panic!("expected VmError::Script for malformed Attachment entry, got {other:?}"),
        }
        assert_eq!(Counters::read(&e.vm), before, "malformed sibling Attachment refusal must be write-free");
    }
}

/// Pre-Sol audit regressions (#907):
/// 1. `CLIENT_APPLY` switch bit offset >= 32 reads 0 instead of wrapping back to bit 0.
/// 2. Non-rebuild `releasing_old` (`ReleaseOld::Existing`) preflights sibling skeletal `Attachments` write-free.
/// 3. `ACTOR_SOCKETS` skips unloaded non-`SocketComponent` siblings instead of refusing them, and rejects non-finite
///    `Translation` offsets write-free.
#[test]
fn body_composition_audit_bit_off_release_preflight_and_actor_sockets() {
    // 1. CLIENT_APPLY with switch 0 consuming 32 bits (val = 5) and switch 1 at bit_off = 32:
    // switch 1 must unpack 0 (not wrap around to bit 0 and read 5!).
    {
        let mut e = env();
        let mut sw0 = attachment(&mut e, A { ty: 9, index: 1, int: 0, bits: 32, ..A::default() });
        let mut sw1 = attachment(&mut e, A { ty: 9, index: 2, int: 0, bits: 4, ..A::default() });
        for sw in [&mut sw0, &mut sw1] {
            let mut d = field(&e.vm, sw, "Data", "BodyInstanceDataUnion").unwrap();
            set_field(&e.vm, &mut d, "Float", Value::Float(0.0), "InstanceDataUnion").unwrap();
            set_field(&e.vm, &mut d, "MaxSwitchValue", Value::Byte(10), "InstanceDataUnion").unwrap();
            set_field(&e.vm, sw, "Data", d, "BodyInstanceDataUnion").unwrap();
        }
        let p = pawn_with(&mut e, vec![sw0, sw1]);
        put(&mut e.vm, p, "Role", Value::Byte(2)); // ROLE_SimulatedProxy (non-authority)
        let mut rep = prop(&e.vm, p, "ReplicatedInstanceDataState");
        set_field(&e.vm, &mut rep, "bNeedToApplyThisState", Value::Bool(true), "ReplicatedInstanceDataState").unwrap();
        set_field(&e.vm, &mut rep, "SwitchStateBitField", Value::Int(0b11), "ReplicatedInstanceDataState").unwrap();
        set_field(&e.vm, &mut rep, "ActiveSwitchValues", Value::Int(5), "ReplicatedInstanceDataState").unwrap();
        put(&mut e.vm, p, "ReplicatedInstanceDataState", rep.clone());
        let composition = prop(&e.vm, prop_object(&e, p, "BodyClass"), "BodyComposition");
        let set = prop(&e.vm, p, "InstanceDataState");
        build(&mut e.vm, Inputs { owner: Some(p), composition, set, replicated: rep, mode: 0 }).unwrap();
        let data = field(&e.vm, &prop(&e.vm, p, "InstanceDataState"), "Data", "InstanceDataSet").unwrap();
        let items = data.elements().unwrap();
        assert_eq!(int(&field(&e.vm, &items[0], "Int", "InstanceDataUnion").unwrap()), 5);
        assert_eq!(int(&field(&e.vm, &items[1], "Int", "InstanceDataUnion").unwrap()), 0, "bit_off >= 32 must not wrap");
    }

    // 2. Non-rebuild ReleaseOld::Existing preflights sibling skeletal Attachments write-free.
    {
        let mut e = env();
        let old_cyl = make(&mut e.vm, e.cylinder, "OldCyl");
        let new_cyl_tpl = make(&mut e.vm, e.cylinder, "NewCylTpl");
        let bad_skel_cls = class(&mut e.vm, "Test.ToyBadReleaseSkel", e.skeletal, &[
            ("Attachments", PropKind::Array(Box::new(PropKind::Int))),
        ]);
        let bad_skel = make(&mut e.vm, bad_skel_cls, "SiblingBadRelease");
        put(&mut e.vm, bad_skel, "Attachments", Value::array(vec![Value::Int(7)]));
        let a = attachment(&mut e, A { template: Some(new_cyl_tpl), parent: CYLINDER_ID, index: 1, ..A::default() });
        let p = pawn_with(&mut e, vec![a]);
        put(&mut e.vm, p, "CylinderComponent", Value::Object(Some(old_cyl)));
        put(&mut e.vm, p, "Components", Value::array(vec![Value::Object(Some(old_cyl)), Value::Object(Some(bad_skel))]));
        let before = Counters::read(&e.vm);
        match run(&mut e, p) {
            Err(VmError::Script { message, .. }) => assert!(message.contains("Attachment"), "{message}"),
            other => panic!("expected write-free Script error for sibling Attachment on release_cylinder, got {other:?}"),
        }
        assert_eq!(Counters::read(&e.vm), before, "non-rebuild release preflight must be write-free");
    }

    // 3. ACTOR_SOCKETS skips unloaded non-SocketComponent siblings and rejects non-finite Translation write-free.
    {
        let mut e = env();
        let vec_st = e.vm.space.classes.struct_by_path("Core.Object.Vector").unwrap_or_else(|| {
            strukt(&mut e.vm, "Core.Object.Vector", &[("X", PropKind::Float), ("Y", PropKind::Float), ("Z", PropKind::Float)])
        });
        let sock_comp_cls = class(&mut e.vm, SOCKET_COMPONENT, e.actor_component, &[
            ("SocketName", PropKind::Name),
            ("Translation", PropKind::Struct(vec_st)),
        ]);
        let unloaded_other = make(&mut e.vm, e.cylinder, "UnloadedNonSocket");
        e.vm.space.heap.get_mut(unloaded_other).unwrap().slots.clear();
        let sc = make(&mut e.vm, sock_comp_cls, "NaNSock");
        let sn = name(&mut e.vm, "MountX");
        put(&mut e.vm, sc, "SocketName", sn);
        let mut nan_v = e.vm.space.classes.zero_value(&PropKind::Struct(vec_st));
        set_field(&e.vm, &mut nan_v, "X", Value::Float(f32::NAN), "Vector").unwrap();
        put(&mut e.vm, sc, "Translation", nan_v);
        let kid_tpl = make(&mut e.vm, e.cylinder, "FiniteKid");
        let a = attachment(&mut e, A { template: Some(kid_tpl), socket: "MountX", index: 1, ..A::default() });
        let p = pawn_with(&mut e, vec![a]);
        put(&mut e.vm, p, "Components", Value::array(vec![Value::Object(Some(unloaded_other)), Value::Object(Some(sc))]));
        let before = Counters::read(&e.vm);
        match run(&mut e, p) {
            Err(VmError::Script { message, .. }) => assert!(message.contains("not finite"), "{message}"),
            other => panic!("expected write-free Script error for NaN socket Translation after skipping non-socket, got {other:?}"),
        }
        assert_eq!(Counters::read(&e.vm), before, "NaN socket delta must fail write-free");
    }
}

/// Skip-guard & ancestry-order hardening (#907):
/// 1. Direct, cooked-archetype-inherited, and runtime-archetype-inherited decode skips on
///    `BodyHitRegionDefinition.BehaviorProviderDefinition` refuse write-free with `Missing::NotRead`.
/// 2. Unloaded non-`BodyHitRegionDefinition` hit region skips cleanly without refusing residency (ancestry first).
#[test]
fn decode_skipped_properties_and_hit_region_ancestry_order_hardened() {
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::script::ScriptToy;
    use ow_package::testkit::{Export, ints};

    // 1. Ancestry before residency in `plan_hit_region`: unloaded non-BodyHitRegionDefinition is an exact no-op.
    {
        let mut e = env();
        let non_hr = make(&mut e.vm, e.cylinder, "UnloadedNonHitRegion");
        e.vm.space.heap.get_mut(non_hr).unwrap().slots.clear();
        let cyl = make(&mut e.vm, e.cylinder, "Cyl");
        let a = attachment(&mut e, A { template: Some(cyl), hit_region: Some(non_hr), ..A::default() });
        let p = pawn_with(&mut e, vec![a]);
        run(&mut e, p).expect("non-BodyHitRegionDefinition skips before residency check");
    }

    // 2. Direct, cooked-archetype-inherited, and clean-override decode skips on `BehaviorProviderDefinition`.
    let mut t = ScriptToy::with_imports(&["Class", "ObjectProperty"]);
    let object = t.class("Object", 0);
    let hr = t.class("BodyHitRegionDefinition", object);
    t.prop("Object", hr, "BehaviorProviderDefinition", 0, object);

    let mut bad_hr = ints(&[0]);
    bad_hr.extend_from_slice(&t.p.str_tag("BehaviorProviderDefinition", "bad-type"));
    bad_hr.extend_from_slice(&t.none);
    let skipped_hr = t.p.add_export(hr, "SkippedHR", bad_hr);
    let mut inh_pl = ints(&[0]);
    inh_pl.extend_from_slice(&t.none);
    let mut inh_exp = Export::new(hr, "InheritedSkippedHR", inh_pl);
    inh_exp.archetype = skipped_hr;
    t.p.add_export_with(inh_exp);
    let mut clean_pl = ints(&[0]);
    clean_pl.extend_from_slice(&t.p.object_tag("BehaviorProviderDefinition", 0));
    clean_pl.extend_from_slice(&t.none);
    let mut clean_exp = Export::new(hr, "CleanOverrideHR", clean_pl);
    clean_exp.archetype = skipped_hr;
    t.p.add_export_with(clean_exp);

    let bytes = t.build();
    let dir = std::env::temp_dir().join(format!("ow-world-bc-skip-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let defs = DefStore::from_synthetic(&dir, &[("WillowGame.upk", &bytes)], IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let _ = vm.find_class("WillowGame.BodyHitRegionDefinition").unwrap();
    let hr_d = vm.defs.find(&mut vm.space, &ObjectPath::parse("WillowGame.SkippedHR").unwrap()).unwrap().unwrap();
    let hr_i = vm.defs.find(&mut vm.space, &ObjectPath::parse("WillowGame.InheritedSkippedHR").unwrap()).unwrap().unwrap();
    let hr_ov = vm.defs.find(&mut vm.space, &ObjectPath::parse("WillowGame.CleanOverrideHR").unwrap()).unwrap().unwrap();

    for h in [hr_d, hr_i] {
        let before = Counters::read(&vm);
        match plan_hit_region(&vm, h).unwrap_err() {
            VmError::NotYet(ny) => {
                assert_eq!(ny.missing, Missing::NotRead);
                assert!(ny.what.contains("BehaviorProviderDefinition"), "{ny:?}");
            }
            other => panic!("expected NotRead on skipped BehaviorProviderDefinition, got {other:?}"),
        }
        assert_eq!(Counters::read(&vm), before);
    }
    // A derived export supplying a clean whole-slot override clears ancestor taint and must NOT be falsely rejected.
    plan_hit_region(&vm, hr_ov).expect("clean whole-slot override clears ancestor decode-skip taint");
    let _ = std::fs::remove_dir_all(&dir);
}
