//! Wave 22 synthetic end-to-end tests for `ow-inventory` gestalt assembly, gestalt data bounds, anim tree,
//! attach mesh, equip base-value fallback, and globals/population removal fallback policies.
//! AI-assisted (Antigravity / Gemini Helium).
//!
//! All values are synthetic invented fixtures (AGENTS.md rule 9). Verifies:
//! 1. `ParityMode::Reference` remains 100% strict (binds nothing; `enable_*_fallback` are no-ops).
//! 2. Default `ParityMode::Off` (without fallback policies) preserves existing `NotYet::not_ported` /
//!    `NotYet::layer_absent` refusals.
//! 3. Opt-in `ParityMode::Off` fallback policies (`UNVERIFIED`) succeed cleanly and deterministically with
//!    finite-guarded bounds/modifiers and zero panics.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::AttributeSystem;
use ow_core::{Missing, NotYet, ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_inventory::anim_tree::{
    AnimTreeFallbackPolicy, MORPH_NODE_INIT, REGISTRY_LAYER, SET_ANIM_TREE_TEMPLATE, add_empty_registry,
    enable_anim_tree_fallback, register as register_anim_tree, set_anim_tree_template,
};
use ow_inventory::attach_mesh::{
    AttachMeshFallbackPolicy, HIDE_BONE_PHYSICS, OwnerNoSeeHeadlessPolicy, PHYSICS_LAYER, REATTACH_OWNER,
    SCENE_LAYER, add_empty_scene, attach_component, enable_attach_mesh_fallback, hide_bone_by_name,
    install_owner_no_see_headless_policy, register as register_attach_mesh,
};
use ow_inventory::equip::{EquipFallbackPolicy, calculate_weapon_base_values, enable_equip_fallback};
use ow_inventory::gestalt::{
    ARGUMENT_NOT_LOADED, BUILD_COMPOSITE_MESH, COMPONENT_NOT_LOADED, GestaltFallbackPolicy,
    INIT_GESTALT_MESH_DATA, MERGE_LAYER, NOT_LOADED, RECEIVER_NOT_LOADED, STAND_IN, build_composite_mesh,
    enable_gestalt_fallback, init_gestalt_mesh_data, register as register_gestalt,
};
use ow_inventory::gestalt_data::{Bounds, sanitize_bounds, union, union_finite};
use ow_inventory::globals::{
    GET_GLOBALS_DEFINITION, GlobalsFallbackPolicy, REMOVE_SPAWNED_ACTOR, enable_globals_fallback,
    register as register_globals,
};
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ObjRef, PropAddr, StructId};
use ow_object::layout::PropKind;
use ow_object::value::{StructValue, Value};
use ow_package::testkit::ints;
use ow_package::testkit::reflect::{toy_array_of, toy_struct};
use ow_package::testkit::script::{FunctionSpec, Param, ScriptToy};
use ow_vm::api::{StubPolicy, Vm};
use ow_vm::error::VmError;

const NATIVE: u32 = 0x400 | 0x20000;
static NEXT: AtomicU32 = AtomicU32::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("ow_inv_w22_{tag}_{}_{id}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn new_vm(dir: &TempDir, pkgs: &[(&str, &[u8])], mode: ParityMode) -> Vm {
    let defs = DefStore::from_synthetic(&dir.0, pkgs, IdentityPolicy::FirstInScanOrder, mode).unwrap();
    Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), mode)
        .with_stub_policy(StubPolicy::refuse_all())
}

fn native_fn(t: &mut ScriptToy, owner: i32, name: &str, flags: u32, params: &[Param], ret: Option<(&str, i32)>) {
    t.function(owner, name, params, ret, &[], &FunctionSpec::new(flags, name), |_| None);
}

fn static_prop(t: &mut ScriptToy, kind: &str, owner: i32, name: &str, dim: i32, type_ref: i32) -> i32 {
    let mut payload = ints(&[0]);
    payload.extend_from_slice(&t.none);
    payload.extend_from_slice(&ints(&[0, dim]));
    payload.extend_from_slice(&0u64.to_le_bytes());
    payload.extend_from_slice(&t.none);
    payload.extend_from_slice(&ints(&[0, type_ref]));
    let class = t.import(&format!("{kind}Property"));
    let mut export = ow_package::testkit::Export::new(class, name, payload);
    export.outer = owner;
    t.p.add_export_with(export)
}

fn prop_get(vm: &Vm, o: ObjRef, name: &str) -> Value {
    let cls = vm.space.heap.get(o).unwrap().class;
    let p = vm.space.prop(cls, name).unwrap();
    vm.space.read(o, PropAddr::scalar(p)).unwrap().clone()
}

fn prop_set(vm: &mut Vm, o: ObjRef, name: &str, v: Value) {
    let cls = vm.space.heap.get(o).unwrap().class;
    let p = vm.space.prop(cls, name).unwrap();
    vm.space.write(o, PropAddr::scalar(p), v).unwrap();
}

fn alloc(vm: &mut Vm, class_path: &str, name: &str) -> ObjRef {
    let cls = vm.find_class(class_path).unwrap();
    vm.space.alloc(cls, name, None, Origin::Runtime).unwrap()
}

fn make_struct(vm: &Vm, path: &str, fields: Vec<(&str, Value)>) -> Value {
    let ty: StructId = vm.space.classes.struct_by_path(path).unwrap();
    let mut sv = vm.space.classes.struct_defaults(ty).unwrap();
    let layout = vm.space.classes.struct_layout(ty).unwrap();
    let inner = sv.struct_mut().unwrap();
    for (k, v) in fields {
        let id = vm.space.names.find(k).unwrap();
        let (idx, _) = layout.field(id).unwrap();
        inner.fields[idx as usize] = v;
    }
    sv
}

fn expect_not_yet(r: Result<Value, VmError>) -> NotYet {
    match r {
        Err(VmError::NotYet(n)) => n,
        other => panic!("expected NotYet, got {other:?}"),
    }
}

fn expect_not_yet_unit(r: Result<(), VmError>) -> NotYet {
    expect_not_yet(r.map(|()| Value::None))
}

// =================================================================================================
// 1. Gestalt + GestaltData
// =================================================================================================

const WEAPON_PARTS: [&str; 11] = [
    "BodyPartDefinition",
    "GripPartDefinition",
    "BarrelPartDefinition",
    "SightPartDefinition",
    "StockPartDefinition",
    "ElementalPartDefinition",
    "Accessory1PartDefinition",
    "Accessory2PartDefinition",
    "MaterialPartDefinition",
    "PrefixPartDefinition",
    "TitlePartDefinition",
];

fn gestalt_engine() -> Vec<u8> {
    let mut e = ScriptToy::with_imports(&[
        "Class",
        "Function",
        "ScriptStruct",
        "ObjectProperty",
        "BoolProperty",
        "IntProperty",
        "FloatProperty",
        "NameProperty",
        "StructProperty",
        "ArrayProperty",
    ]);
    let obj = e.class("Object", 0);
    let vec_s = toy_struct(&mut e, obj, "Vector", None);
    for axis in ["X", "Y", "Z"] {
        e.prop("Float", vec_s, axis, 0, 0);
    }
    let bounds_s = toy_struct(&mut e, obj, "BoxSphereBounds", None);
    e.prop("Struct", bounds_s, "Origin", 0, vec_s);
    e.prop("Struct", bounds_s, "BoxExtent", 0, vec_s);
    e.prop("Float", bounds_s, "SphereRadius", 0, 0);

    let frag_s = toy_struct(&mut e, obj, "GestaltFragment", None);
    e.prop("Int", frag_s, "MaterialIndex", 0, 0);
    e.prop("Int", frag_s, "FirstIndex", 0, 0);
    e.prop("Int", frag_s, "NumPrimitives", 0, 0);
    let lod_s = toy_struct(&mut e, obj, "GestaltLODModel", None);
    toy_array_of(&mut e, lod_s, "GestaltFragments", "Struct", frag_s);
    let remap_s = toy_struct(&mut e, obj, "SocketRemap", None);
    e.prop("Name", remap_s, "OriginalSocketName", 0, 0);
    e.prop("Name", remap_s, "MangledSocketName", 0, 0);
    let container_s = toy_struct(&mut e, obj, "GestaltDataContainer", None);
    toy_array_of(&mut e, container_s, "PartMeshNames", "Name", 0);
    e.prop("Object", container_s, "SkeletalMesh", 0, obj);
    toy_array_of(&mut e, container_s, "LODModelData", "Struct", lod_s);
    toy_array_of(&mut e, container_s, "SocketMappings", "Struct", remap_s);
    let acc_s = toy_struct(&mut e, obj, "Accessory", None);
    toy_array_of(&mut e, container_s, "GestaltAccessoryList", "Struct", acc_s);
    e.prop("Object", container_s, "GestaltPartMatricesContainer", 0, obj);
    e.prop("Struct", container_s, "ReferencePoseBounds", 0, bounds_s);

    let skel_mesh = e.class("SkeletalMesh", obj);
    let skel_comp = e.class("SkeletalMeshComponent", obj);
    e.prop("Struct", skel_comp, "GestaltData", 0, container_s);
    native_fn(
        &mut e,
        skel_comp,
        "InitGestaltMeshDataFromOther",
        NATIVE,
        &[Param { type_ref: skel_comp, ..Param::new("Object", "ComponentToCopyFrom") }],
        None,
    );

    let g_part = toy_struct(&mut e, obj, "GestaltPart", None);
    e.prop("Name", g_part, "SkeletalMeshFragmentName", 0, 0);
    e.prop("Int", g_part, "MaterialIndex", 0, 0);
    e.prop("Int", g_part, "FirstIndex", 0, 0);
    e.prop("Int", g_part, "NumPrimitives", 0, 0);
    let g_info = toy_struct(&mut e, obj, "GestaltInfo", None);
    toy_array_of(&mut e, g_info, "Parts", "Struct", g_part);
    let g_sock = toy_struct(&mut e, obj, "GestaltSocket", None);
    e.prop("Name", g_sock, "SkeletalMeshFragmentName", 0, 0);
    e.prop("Name", g_sock, "OriginalSocketName", 0, 0);
    e.prop("Name", g_sock, "MangledSocketName", 0, 0);
    let g_pb = toy_struct(&mut e, obj, "GestaltPartBound", None);
    e.prop("Name", g_pb, "SkeletalMeshFragmentName", 0, 0);
    e.prop("Struct", g_pb, "ReferencePoseBounds", 0, bounds_s);

    let gdef = e.class("GestaltSkeletalMeshDefinition", obj);
    e.prop("Object", gdef, "GestaltSkeletalMesh", 0, skel_mesh);
    toy_array_of(&mut e, gdef, "GestaltInfos", "Struct", g_info);
    toy_array_of(&mut e, gdef, "GestaltSocketMappings", "Struct", g_sock);
    toy_array_of(&mut e, gdef, "GestaltPartBounds", "Struct", g_pb);

    let wtype = e.class("WeaponTypeDefinition", obj);
    e.prop("Object", wtype, "GestaltMesh", 0, gdef);
    let wpart = e.class("WeaponPartDefinition", obj);
    e.prop("Bool", wpart, "bIsGestaltMode", 0, 0);
    e.prop("Name", wpart, "GestaltModeSkeletalMeshName", 0, 0);
    e.prop("Object", wpart, "NongestaltSkeletalMesh", 0, skel_mesh);
    static_prop(&mut e, "Name", wpart, "AdditionalGestaltModeSkeletalMeshNames", 2, 0);

    let wdata = toy_struct(&mut e, obj, "WeaponDefinitionData", None);
    e.prop("Object", wdata, "WeaponTypeDefinition", 0, wtype);
    for slot in WEAPON_PARTS {
        e.prop("Object", wdata, slot, 0, wpart);
    }

    let wpn = e.class("WillowWeapon", obj);
    native_fn(
        &mut e,
        wpn,
        "BuildCompositeMesh",
        NATIVE,
        &[
            Param { type_ref: skel_comp, ..Param::new("Object", "Component") },
            Param { type_ref: wdata, ..Param::new("Struct", "Data") },
        ],
        Some(("Object", skel_mesh)),
    );

    e.build()
}

fn weapon_data(vm: &Vm, ty: Option<ObjRef>, body: Option<ObjRef>, grip: Option<ObjRef>) -> Value {
    let mut fields = vec![("WeaponTypeDefinition", Value::Object(ty))];
    for slot in WEAPON_PARTS {
        let val = match slot {
            "BodyPartDefinition" => body,
            "GripPartDefinition" => grip,
            _ => None,
        };
        fields.push((slot, Value::Object(val)));
    }
    make_struct(vm, "Engine.Object.WeaponDefinitionData", fields)
}

#[test]
fn reference_mode_binds_nothing_and_ignores_all_wave22_fallbacks() {
    let dir = TempDir::new("ref");
    let eng = gestalt_engine();
    let mut vm = new_vm(&dir, &[("Engine.upk", eng.as_slice())], ParityMode::Reference);

    register_gestalt(&mut vm).unwrap();
    register_anim_tree(&mut vm).unwrap();
    register_attach_mesh(&mut vm).unwrap();
    register_globals(&mut vm).unwrap();

    assert!(!vm.has_native(BUILD_COMPOSITE_MESH));
    assert!(!vm.has_native(INIT_GESTALT_MESH_DATA));
    assert!(!vm.has_native(SET_ANIM_TREE_TEMPLATE));

    enable_gestalt_fallback(&mut vm).unwrap();
    enable_anim_tree_fallback(&mut vm).unwrap();
    enable_attach_mesh_fallback(&mut vm).unwrap();
    enable_equip_fallback(&mut vm).unwrap();
    enable_globals_fallback(&mut vm).unwrap();

    assert!(vm.service::<GestaltFallbackPolicy>().is_none());
    assert!(vm.service::<AnimTreeFallbackPolicy>().is_none());
    assert!(vm.service::<AttachMeshFallbackPolicy>().is_none());
    assert!(vm.service::<EquipFallbackPolicy>().is_none());
    assert!(vm.service::<GlobalsFallbackPolicy>().is_none());
}

#[test]
fn gestalt_fallback_handles_stand_ins_unloaded_handles_merge_and_non_finite_bounds() {
    let dir = TempDir::new("gestalt");
    let eng = gestalt_engine();
    let mut vm = new_vm(&dir, &[("Engine.upk", eng.as_slice())], ParityMode::Off);
    register_gestalt(&mut vm).unwrap();

    let wtype_cls = vm.find_class("Engine.WeaponTypeDefinition").unwrap();
    let _ = vm.find_function("Engine.WillowWeapon.BuildCompositeMesh").unwrap();
    let gdef_cls = vm.find_class("Engine.GestaltSkeletalMeshDefinition").unwrap();
    let wpart_cls = vm.find_class("Engine.WeaponPartDefinition").unwrap();
    let skel_comp_cls = vm.find_class("Engine.SkeletalMeshComponent").unwrap();

    let stand_in_type = vm
        .space
        .alloc_stand_in(wtype_cls, "GhostType", Origin::Resource { package: 0, index: 1 })
        .unwrap();
    let stand_in_gdef = vm
        .space
        .alloc_stand_in(gdef_cls, "GhostGdef", Origin::Resource { package: 0, index: 2 })
        .unwrap();
    let stand_in_part = vm
        .space
        .alloc_stand_in(wpart_cls, "GhostPart", Origin::Resource { package: 0, index: 3 })
        .unwrap();
    let stand_in_comp = vm
        .space
        .alloc_stand_in(skel_comp_cls, "GhostComp", Origin::Resource { package: 0, index: 4 })
        .unwrap();

    let mesh_a = alloc(&mut vm, "Engine.SkeletalMesh", "MeshA");
    let mesh_b = alloc(&mut vm, "Engine.SkeletalMesh", "MeshB");
    let shared_mesh = alloc(&mut vm, "Engine.SkeletalMesh", "SharedMesh");
    let ty = alloc(&mut vm, "Engine.WeaponTypeDefinition", "Ty");
    let gdef = alloc(&mut vm, "Engine.GestaltSkeletalMeshDefinition", "Gdef");
    let part_a = alloc(&mut vm, "Engine.WeaponPartDefinition", "PartA");
    let part_b = alloc(&mut vm, "Engine.WeaponPartDefinition", "PartB");
    let comp = alloc(&mut vm, "Engine.SkeletalMeshComponent", "Comp");
    let comp_other = alloc(&mut vm, "Engine.SkeletalMeshComponent", "CompOther");

    prop_set(&mut vm, gdef, "GestaltSkeletalMesh", Value::Object(Some(shared_mesh)));
    prop_set(&mut vm, part_a, "bIsGestaltMode", Value::Bool(false));
    prop_set(&mut vm, part_a, "NongestaltSkeletalMesh", Value::Object(Some(mesh_a)));
    prop_set(&mut vm, part_b, "bIsGestaltMode", Value::Bool(false));
    prop_set(&mut vm, part_b, "NongestaltSkeletalMesh", Value::Object(Some(mesh_b)));

    // --- Default Off mode remains strict ---
    let d_stand_in_type = weapon_data(&vm, Some(stand_in_type), None, None);
    let n = expect_not_yet(build_composite_mesh(&mut vm, Some(comp), &d_stand_in_type).map(Value::Object));
    assert_eq!((n.missing, n.what.as_ref()), (Missing::NotPorted, STAND_IN));

    let d_merge = weapon_data(&vm, Some(ty), Some(part_a), Some(part_b));
    let n = expect_not_yet(build_composite_mesh(&mut vm, Some(comp), &d_merge).map(Value::Object));
    assert_eq!(n.missing, Missing::LayerAbsent(MERGE_LAYER));

    let n = expect_not_yet_unit(init_gestalt_mesh_data(&mut vm, Some(stand_in_comp), Some(comp)));
    assert_eq!(n.missing, Missing::NotPorted);
    let n = expect_not_yet_unit(init_gestalt_mesh_data(&mut vm, Some(comp), Some(stand_in_comp)));
    assert_eq!(n.missing, Missing::NotPorted);

    assert!(!NOT_LOADED.is_empty());
    assert!(!COMPONENT_NOT_LOADED.is_empty());
    assert!(!RECEIVER_NOT_LOADED.is_empty());
    assert!(!ARGUMENT_NOT_LOADED.is_empty());

    // --- Enable Off-mode First-Hour fallback policy ---
    enable_gestalt_fallback(&mut vm).unwrap();
    enable_gestalt_fallback(&mut vm).unwrap(); // idempotent

    // 1. Stand-in WeaponTypeDefinition -> Ok(None)
    assert_eq!(build_composite_mesh(&mut vm, Some(comp), &d_stand_in_type).unwrap(), None);

    // 2. Stand-in GestaltMesh -> degrades to non-gestalt path cleanly
    prop_set(&mut vm, ty, "GestaltMesh", Value::Object(Some(stand_in_gdef)));
    let d_single = weapon_data(&vm, Some(ty), Some(part_a), None);
    assert_eq!(build_composite_mesh(&mut vm, Some(comp), &d_single).unwrap(), Some(mesh_a));

    // 3. Stand-in weapon part skipped cleanly while resident part succeeds
    let d_mixed = weapon_data(&vm, Some(ty), Some(stand_in_part), Some(part_b));
    assert_eq!(build_composite_mesh(&mut vm, Some(comp), &d_mixed).unwrap(), Some(mesh_b));

    // 4. Multi-mesh non-gestalt merge picks first mesh deterministically
    prop_set(&mut vm, ty, "GestaltMesh", Value::Object(None));
    assert_eq!(build_composite_mesh(&mut vm, Some(comp), &d_merge).unwrap(), Some(mesh_a));

    // 5. Gestalt path with stand-in component returns shared mesh with no crash/write
    prop_set(&mut vm, ty, "GestaltMesh", Value::Object(Some(gdef)));
    let d_gestalt = weapon_data(&vm, Some(ty), Some(part_a), None);
    assert_eq!(
        build_composite_mesh(&mut vm, Some(stand_in_comp), &d_gestalt).unwrap(),
        Some(shared_mesh)
    );

    // 6. InitGestaltMeshDataFromOther with stand-in operands -> clean no-op
    init_gestalt_mesh_data(&mut vm, Some(stand_in_comp), Some(comp)).unwrap();
    init_gestalt_mesh_data(&mut vm, Some(comp), Some(stand_in_comp)).unwrap();
    // Real None data errors are NOT swallowed!
    assert!(matches!(
        init_gestalt_mesh_data(&mut vm, None, Some(comp_other)),
        Err(VmError::Script { .. })
    ));
    assert!(matches!(init_gestalt_mesh_data(&mut vm, Some(comp), None), Err(VmError::Script { .. })));

    // 7. Finite bounds sanitization: non-finite/negative -> 0.0; valid finite bit-identical to union().
    let finite_a = Bounds { origin: [1.0, 2.0, 3.0], extent: [2.0, 3.0, 4.0], radius: 5.0 };
    let finite_b = Bounds { origin: [-2.0, 0.0, 1.0], extent: [1.0, 2.0, 3.0], radius: 4.0 };
    assert_eq!(union_finite(finite_a, finite_b), union(finite_a, finite_b));

    let poisoned = Bounds {
        origin: [f32::NAN, f32::INFINITY, f32::NEG_INFINITY],
        extent: [-3.0, f32::NAN, f32::INFINITY],
        radius: f32::NAN,
    };
    let clean = sanitize_bounds(poisoned);
    assert_eq!(clean, Bounds { origin: [0.0; 3], extent: [0.0; 3], radius: 0.0 });
    let merged = union_finite(finite_a, poisoned);
    assert!(merged.origin.iter().chain(merged.extent.iter()).all(|x| x.is_finite()));
    assert!(merged.radius.is_finite() && merged.radius >= 0.0);
}

// =================================================================================================
// 2. AnimTree (MORPH_NODE_INIT, missing ComponentRegistry, custom AnimNode, MorphSets)
// =================================================================================================

fn anim_tree_engine() -> Vec<u8> {
    let mut e = ScriptToy::with_imports(&[
        "Class",
        "Function",
        "ScriptStruct",
        "ObjectProperty",
        "BoolProperty",
        "IntProperty",
        "FloatProperty",
        "ByteProperty",
        "NameProperty",
        "StructProperty",
        "ArrayProperty",
        "MapProperty",
    ]);
    let obj = e.class("Object", 0);
    let actor = e.class("Actor", obj);
    let child_s = toy_struct(&mut e, obj, "AnimBlendChild", None);
    e.prop("Object", child_s, "Anim", 0, obj);
    e.prop("Bool", child_s, "bMirrorSkeleton", 0, 0);
    e.prop("Bool", child_s, "bIsAdditive", 0, 0);
    e.prop("Float", child_s, "Weight", 0, 0);
    e.prop("Float", child_s, "AdditiveWeightScale", 0, 0);
    let scl_s = toy_struct(&mut e, obj, "SkelControlListHead", None);
    e.prop("Object", scl_s, "ControlHead", 0, obj);

    let anim_node = e.class("AnimNode", obj);
    toy_array_of(&mut e, anim_node, "ParentNodes", "Object", anim_node);
    toy_array_of(&mut e, anim_node, "Children", "Struct", child_s);
    e.prop("Object", anim_node, "SkelComponent", 0, obj);
    e.prop("Int", anim_node, "NodeTickTag", 0, 0);
    e.prop("Int", anim_node, "NodeInitTag", 0, 0);
    e.prop("Int", anim_node, "TickArrayIndex", 0, 0);
    e.prop("Bool", anim_node, "bRelevant", 0, 0);
    e.prop("Bool", anim_node, "bJustBecameRelevant", 0, 0);
    e.prop("Bool", anim_node, "bCallScriptEventOnInit", 0, 0);
    e.prop("Bool", anim_node, "bTickDuringPausedAnims", 0, 0);
    e.prop("Bool", anim_node, "bDisableCaching", 0, 0);
    e.prop("Float", anim_node, "NodeTotalWeight", 0, 0);

    let anim_tree = e.class("AnimTree", anim_node);
    e.prop("Object", anim_tree, "AnimTreeTemplate", 0, anim_tree);
    e.prop("Bool", anim_tree, "bEnablePooling", 0, 0);
    e.prop("Bool", anim_tree, "bRebuildAnimTickArray", 0, 0);
    e.prop("Bool", anim_tree, "bParentNodeArrayBuilt", 0, 0);
    toy_array_of(&mut e, anim_tree, "RootMorphNodes", "Object", obj);
    toy_array_of(&mut e, anim_tree, "SkelControlLists", "Struct", scl_s);
    toy_array_of(&mut e, anim_tree, "AnimTickArray", "Object", anim_node);

    let skel_comp = e.class("SkeletalMeshComponent", obj);
    e.prop("Object", skel_comp, "AnimTreeTemplate", 0, anim_tree);
    e.prop("Object", skel_comp, "Animations", 0, anim_tree);
    e.prop("Object", skel_comp, "Owner", 0, actor);
    e.prop("Bool", skel_comp, "bAnimTreeInitialised", 0, 0);
    e.prop("Bool", skel_comp, "bForceNonThreadedSkelUpdate", 0, 0);
    e.prop("Bool", skel_comp, "bUpdateComposeSkeletonPasses", 0, 0);
    e.prop("Int", skel_comp, "TickTag", 0, 0);
    e.prop("Int", skel_comp, "InitTag", 0, 0);
    for list in [
        "AnimTickArray",
        "AnimAlwaysTickArray",
        "SkelControlTickArray",
        "ActiveMorphs",
        "ActiveCurveMorphs",
        "MorphSets",
        "AnimTickRelevancyArray",
        "AnimTickWeightsArray",
        "SkelControlIndex",
        "PostPhysSkelControlIndex",
    ] {
        let (elem, target) = match list {
            "AnimTickRelevancyArray" => ("Int", 0),
            "AnimTickWeightsArray" => ("Float", 0),
            "SkelControlIndex" | "PostPhysSkelControlIndex" => ("Byte", 0),
            _ => ("Object", obj),
        };
        toy_array_of(&mut e, skel_comp, list, elem, target);
    }
    e.prop("Map", skel_comp, "MorphTargetIndexMap", 0, 0);
    native_fn(
        &mut e,
        skel_comp,
        "SetAnimTreeTemplate",
        NATIVE,
        &[Param { type_ref: anim_tree, ..Param::new("Object", "NewTemplate") }],
        None,
    );

    e.build()
}

#[test]
fn anim_tree_fallback_handles_missing_registry_morphs_custom_node_and_morph_sets() {
    let dir = TempDir::new("anim");
    let eng = anim_tree_engine();
    let mut vm = new_vm(&dir, &[("Engine.upk", eng.as_slice())], ParityMode::Off);
    register_anim_tree(&mut vm).unwrap();

    let comp = alloc(&mut vm, "Engine.SkeletalMeshComponent", "MeshComp");
    let tmpl = alloc(&mut vm, "Engine.AnimTree", "TreeTmpl");
    let morph = alloc(&mut vm, "Engine.Actor", "MorphNode");

    // 1. Default Off mode refuses missing ComponentRegistry.
    let n = expect_not_yet_unit(set_anim_tree_template(&mut vm, comp, Some(tmpl)));
    assert_eq!(n.missing, Missing::LayerAbsent(REGISTRY_LAYER));

    // 2. With empty registry, default Off mode still refuses MORPH_NODE_INIT.
    add_empty_registry(&mut vm).unwrap();
    prop_set(&mut vm, tmpl, "RootMorphNodes", Value::array(vec![Value::Object(Some(morph))]));
    let n = expect_not_yet_unit(set_anim_tree_template(&mut vm, comp, Some(tmpl)));
    assert_eq!(n.missing, Missing::NotPorted);
    assert!(n.what.contains(MORPH_NODE_INIT), "{}", n.what);
    assert_eq!(prop_get(&vm, comp, "bAnimTreeInitialised"), Value::Bool(false));

    // 3. With AnimTreeFallbackPolicy enabled, missing registry + morphs + custom AnimNode + MorphSets all succeed!
    let mut vm2 = new_vm(&dir, &[("Engine.upk", eng.as_slice())], ParityMode::Off);
    register_anim_tree(&mut vm2).unwrap();
    enable_anim_tree_fallback(&mut vm2).unwrap();
    let anim_node_cls2 = vm2.find_class("Engine.AnimNode").unwrap();
    vm2.space.classes.define("Test.CustomAnimNode", Some(anim_node_cls2), vec![]).unwrap();

    let comp2 = alloc(&mut vm2, "Engine.SkeletalMeshComponent", "MeshComp2");
    let tmpl2 = alloc(&mut vm2, "Engine.AnimTree", "TreeTmpl2");
    let morph2 = alloc(&mut vm2, "Engine.Actor", "MorphNode2");
    let custom2 = alloc(&mut vm2, "Test.CustomAnimNode", "CustomNode2");
    let mset2 = alloc(&mut vm2, "Engine.Actor", "MorphSet2");
    let ch = make_struct(
        &vm2,
        "Engine.Object.AnimBlendChild",
        vec![
            ("Anim", Value::Object(Some(custom2))),
            ("bMirrorSkeleton", Value::Bool(false)),
            ("bIsAdditive", Value::Bool(false)),
        ],
    );
    prop_set(&mut vm2, tmpl2, "RootMorphNodes", Value::array(vec![Value::Object(Some(morph2))]));
    prop_set(&mut vm2, tmpl2, "Children", Value::array(vec![ch]));
    prop_set(&mut vm2, comp2, "MorphSets", Value::array(vec![Value::Object(Some(mset2))]));

    set_anim_tree_template(&mut vm2, comp2, Some(tmpl2)).unwrap();
    assert_eq!(prop_get(&vm2, comp2, "bAnimTreeInitialised"), Value::Bool(true));
    assert_eq!(prop_get(&vm2, comp2, "bForceNonThreadedSkelUpdate"), Value::Bool(false));
    assert_eq!(prop_get(&vm2, comp2, "AnimTreeTemplate"), Value::Object(Some(tmpl2)));
    assert!(vm2.log.iter().any(|l| l.contains("RootMorphNodes")));
    assert!(vm2.log.iter().any(|l| l.contains("UNVERIFIED")));
}

// =================================================================================================
// 3. AttachMesh (SetOwnerNoSee headless, HideBoneByName physics, AttachComponent missing SceneLayer)
// =================================================================================================

fn attach_mesh_engine() -> Vec<u8> {
    let mut e = ScriptToy::with_imports(&[
        "Class",
        "Function",
        "ScriptStruct",
        "ObjectProperty",
        "BoolProperty",
        "IntProperty",
        "FloatProperty",
        "ArrayProperty",
        "StructProperty",
        "NameProperty",
        "ByteProperty",
    ]);
    let obj = e.class("Object", 0);
    let ptr_s = toy_struct(&mut e, obj, "Pointer", None);
    e.prop("Int", ptr_s, "Dummy", 0, 0);
    let bone_atom_s = toy_struct(&mut e, obj, "BoneAtom", None);
    e.prop("Float", bone_atom_s, "Scale", 0, 0);
    let actor = e.class("Actor", obj);
    toy_array_of(&mut e, actor, "Components", "Object", obj);
    e.prop("Bool", actor, "bDeleteMe", 0, 0);
    e.prop("Bool", actor, "bStatic", 0, 0);
    e.prop("Bool", actor, "bTickIsDisabled", 0, 0);
    native_fn(
        &mut e,
        actor,
        "AttachComponent",
        NATIVE,
        &[Param { type_ref: obj, ..Param::new("Object", "NewComponent") }],
        None,
    );

    let comp = e.class("ActorComponent", obj);
    e.prop("Struct", comp, "Scene", 0, ptr_s);
    e.prop("Object", comp, "Owner", 0, actor);
    e.prop("Bool", comp, "bAttached", 0, 0);
    e.prop("Bool", comp, "bNeedsReattach", 0, 0);
    e.prop("Bool", comp, "bNeedsUpdateTransform", 0, 0);

    let prim = e.class("PrimitiveComponent", comp);
    e.prop("Bool", prim, "HiddenGame", 0, 0);
    e.prop("Bool", prim, "bOwnerNoSee", 0, 0);
    native_fn(&mut e, prim, "SetHidden", NATIVE, &[Param::new("Bool", "NewHidden")], None);
    native_fn(&mut e, prim, "SetOwnerNoSee", NATIVE, &[Param::new("Bool", "bNewOwnerNoSee")], None);

    let skel_mesh = e.class("SkeletalMesh", obj);
    let mut mesh_payload = ints(&[0]);
    mesh_payload.extend_from_slice(&e.none);
    e.p.add_export(skel_mesh, "ToyMesh", mesh_payload);
    let bone_s = toy_struct(&mut e, obj, "MeshBone", None);
    e.prop("Name", bone_s, "Name", 0, 0);
    e.prop("Int", bone_s, "ParentIndex", 0, 0);
    toy_array_of(&mut e, skel_mesh, "RefSkeleton", "Struct", bone_s);

    let skel_comp = e.class("SkeletalMeshComponent", prim);
    e.prop("Int", skel_comp, "bForceRefpose", 0, 0);
    e.prop("Object", skel_comp, "SkeletalMesh", 0, skel_mesh);
    e.prop("Object", skel_comp, "PhysicsAssetInstance", 0, obj);
    toy_array_of(&mut e, skel_comp, "BoneVisibilityStates", "Byte", 0);
    toy_array_of(&mut e, skel_comp, "SpaceBases", "Struct", bone_atom_s);
    native_fn(&mut e, skel_comp, "SetForceRefPose", NATIVE, &[Param::new("Bool", "bNew")], None);
    native_fn(
        &mut e,
        skel_comp,
        "HideBoneByName",
        NATIVE,
        &[Param::new("Name", "BoneName"), Param::new("Byte", "PhysBodyOption")],
        None,
    );
    e.build()
}

fn always_false(_vm: &Vm) -> bool {
    false
}

#[test]
fn attach_mesh_fallback_handles_owner_no_see_hide_bone_physics_and_missing_scene() {
    use ow_world::world::skeletal::{ReferenceSkeleton, SkeletalMeshes, SkeletonBone, SkeletonSource};

    struct ToySkel;
    impl SkeletonSource for ToySkel {
        fn skeleton(&self, _: &str, _: &str, leaf: &str) -> Result<Option<ReferenceSkeleton>, String> {
            if leaf != "ToyMesh" {
                return Ok(None);
            }
            let b = |name: &str, parent: Option<usize>| SkeletonBone { name: name.into(), parent, bind: None };
            Ok(Some(ReferenceSkeleton { bones: vec![b("Root", None), b("Arm", Some(0))] }))
        }
    }

    let dir = TempDir::new("attach");
    let eng = attach_mesh_engine();
    let mut vm = new_vm(&dir, &[("Engine.upk", eng.as_slice())], ParityMode::Off);
    register_attach_mesh(&mut vm).unwrap();
    SkeletalMeshes::install(&mut vm, Box::new(ToySkel)).unwrap();

    let actor = alloc(&mut vm, "Engine.Actor", "OwnerActor");
    prop_set(&mut vm, actor, "bStatic", Value::Bool(true));
    let skel_mesh = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("Engine.ToyMesh").unwrap())
        .unwrap()
        .unwrap();
    let arm_name = vm.space.names.intern("Arm");

    let comp = alloc(&mut vm, "Engine.SkeletalMeshComponent", "SkelComp");
    let phys_inst = alloc(&mut vm, "Engine.Object", "PhysInst");
    let space_bases = Value::array(vec![
        make_struct(&vm, "Engine.Object.BoneAtom", vec![("Scale", Value::Float(1.0))]),
        make_struct(&vm, "Engine.Object.BoneAtom", vec![("Scale", Value::Float(1.0))]),
    ]);
    prop_set(&mut vm, comp, "Owner", Value::Object(Some(actor)));
    prop_set(&mut vm, comp, "SkeletalMesh", Value::Object(Some(skel_mesh)));
    prop_set(&mut vm, comp, "PhysicsAssetInstance", Value::Object(Some(phys_inst)));
    prop_set(&mut vm, comp, "SpaceBases", space_bases);

    // 1. Default Off refuses missing SceneLayer, HideBoneByName physics, and REATTACH_OWNER.
    let n = expect_not_yet_unit(attach_component(&mut vm, actor, Some(comp)));
    assert_eq!(n.missing, Missing::LayerAbsent(SCENE_LAYER));
    let n = expect_not_yet_unit(hide_bone_by_name(&mut vm, comp, arm_name, 1));
    assert_eq!((n.missing, n.what.as_ref()), (Missing::LayerAbsent(PHYSICS_LAYER), HIDE_BONE_PHYSICS));
    let set_no_see = vm.find_function("Engine.PrimitiveComponent.SetOwnerNoSee").unwrap();
    let n = expect_not_yet(vm.call(set_no_see, Some(comp), vec![Value::Bool(true)]).map(|r| r.ret));
    assert_eq!(n.what.as_ref(), REATTACH_OWNER);

    // 2. Explicitly disabled OwnerNoSeeHeadlessPolicy keeps returning NotPorted.
    install_owner_no_see_headless_policy(
        &mut vm,
        OwnerNoSeeHeadlessPolicy {
            is_enabled: always_false,
            log_line: "unused",
            disabled_record: "docs/verification/NATIVE_ATTACH_MESH_TO_PICKUP.md",
        },
    )
    .unwrap();
    let n = expect_not_yet(vm.call(set_no_see, Some(comp), vec![Value::Bool(true)]).map(|r| r.ret));
    assert_eq!(n.missing, Missing::NotPorted);

    // 3. Fresh VM with AttachMeshFallbackPolicy enabled succeeds across all three paths!
    let mut vm2 = new_vm(&dir, &[("Engine.upk", eng.as_slice())], ParityMode::Off);
    register_attach_mesh(&mut vm2).unwrap();
    enable_attach_mesh_fallback(&mut vm2).unwrap();
    SkeletalMeshes::install(&mut vm2, Box::new(ToySkel)).unwrap();

    let actor2 = alloc(&mut vm2, "Engine.Actor", "OwnerActor2");
    prop_set(&mut vm2, actor2, "bStatic", Value::Bool(true));
    let skel_mesh2 = vm2
        .defs
        .find(&mut vm2.space, &ObjectPath::parse("Engine.ToyMesh").unwrap())
        .unwrap()
        .unwrap();
    let arm2 = vm2.space.names.intern("Arm");
    let comp2 = alloc(&mut vm2, "Engine.SkeletalMeshComponent", "SkelComp2");
    let phys2 = alloc(&mut vm2, "Engine.Object", "PhysInst2");
    let space_bases2 = Value::array(vec![
        make_struct(&vm2, "Engine.Object.BoneAtom", vec![("Scale", Value::Float(1.0))]),
        make_struct(&vm2, "Engine.Object.BoneAtom", vec![("Scale", Value::Float(1.0))]),
    ]);
    prop_set(&mut vm2, comp2, "Owner", Value::Object(Some(actor2)));
    prop_set(&mut vm2, comp2, "SkeletalMesh", Value::Object(Some(skel_mesh2)));
    prop_set(&mut vm2, comp2, "PhysicsAssetInstance", Value::Object(Some(phys2)));
    prop_set(&mut vm2, comp2, "SpaceBases", space_bases2);

    attach_component(&mut vm2, actor2, Some(comp2)).unwrap(); // missing SceneLayer -> clean no-op
    hide_bone_by_name(&mut vm2, comp2, arm2, 1).unwrap();
    assert_eq!(prop_get(&vm2, comp2, "BoneVisibilityStates"), Value::array(vec![Value::Byte(1), Value::Byte(2)]));
    let set_no_see2 = vm2.find_function("Engine.PrimitiveComponent.SetOwnerNoSee").unwrap();
    vm2.call(set_no_see2, Some(comp2), vec![Value::Bool(true)]).unwrap();
    assert_eq!(prop_get(&vm2, comp2, "bOwnerNoSee"), Value::Bool(true));
    assert_eq!(prop_get(&vm2, comp2, "bNeedsReattach"), Value::Bool(true));

    // Also confirm SceneLayer works normally when present.
    add_empty_scene(&mut vm2).unwrap();
    let comp3 = alloc(&mut vm2, "Engine.SkeletalMeshComponent", "SkelComp3");
    attach_component(&mut vm2, actor2, Some(comp3)).unwrap();
    assert_eq!(prop_get(&vm2, comp3, "Owner"), Value::Object(Some(actor2)));
}

// =================================================================================================
// 4. Equip (CalculateWeaponBaseValues with WeaponTypeDefinition == None)
// =================================================================================================

fn setup_none_type_weapon(mode: ParityMode) -> (TempDir, Vm, ObjRef, ObjRef, ObjRef) {
    let dir = TempDir::new("equip");
    let mut pkg = ScriptToy::with_imports(&["Class", "ObjectProperty", "ByteProperty", "FloatProperty"]);
    let pkg_obj = pkg.class("Object", 0);
    let pkg_mod = pkg.class("AttributeModifier", pkg_obj);
    pkg.prop("Byte", pkg_mod, "Type", 0, 0);
    pkg.prop("Float", pkg_mod, "Value", 0, 0);
    let pkg_holder = pkg.class("ModHolder", pkg_obj);
    pkg.prop("Object", pkg_holder, "Ref", 0, pkg_mod);
    let mut lazy_body = ints(&[0]);
    lazy_body.extend_from_slice(&pkg.none);
    let lazy_ref = pkg.p.add_export(pkg_mod, "LazyMod", lazy_body);
    let ref_name = pkg.p.fname("Ref", 0);
    let obj_prop_name = pkg.p.fname("ObjectProperty", 0);
    let none_name = pkg.none;
    let mut holder_body = ints(&[0]);
    holder_body.extend_from_slice(&ref_name);
    holder_body.extend_from_slice(&obj_prop_name);
    holder_body.extend_from_slice(&ints(&[4, 0, lazy_ref]));
    holder_body.extend_from_slice(&none_name);
    pkg.p.add_export(pkg_holder, "Holder", holder_body);
    let pkg_bytes = pkg.build();

    let mut vm = Vm::new(
        ObjectSpace::new(),
        DefStore::from_synthetic(
            &dir.0,
            &[("Engine.upk", pkg_bytes.as_slice())],
            IdentityPolicy::FirstInScanOrder,
            mode,
        )
        .unwrap(),
        Rc::new(AttributeSystem::new_empty()),
        mode,
    );
    let obj_cls = vm.find_class("Engine.Object").unwrap();
    let mod_cls = vm.find_class("Engine.AttributeModifier").unwrap();
    let holder = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("Engine.Holder").unwrap())
        .unwrap()
        .unwrap();
    let Value::Object(Some(unloaded_mod)) = prop_get(&vm, holder, "Ref") else {
        panic!("expected Holder.Ref to point to unloaded LazyMod");
    };
    assert!(vm.defs.is_unloaded(&vm.space, unloaded_mod), "LazyMod must stay unloaded");

    let wdata_ty = vm
        .space
        .classes
        .define_struct(
            "WillowGame.WeaponDefinitionData",
            None,
            vec![ow_object::layout::PropertyDecl::new(
                vm.space.names.intern("WeaponTypeDefinition"),
                PropKind::Object { class: obj_cls },
            )],
        )
        .unwrap();

    let attrs: [(&str, bool); 22] = [
        ("ShotCost", true),
        ("ClipSize", true),
        ("InstantHitDamage", false),
        ("InstantHitMomentum", false),
        ("ProjectilesPerShot", true),
        ("MeleeDamage", false),
        ("BaseStatusEffectChanceModifier", false),
        ("StatusEffectDamage", false),
        ("ExtraShotDelay", false),
        ("AimError", false),
        ("Spread", false),
        ("PerShotAccuracyImpulse", false),
        ("WeaponRange", false),
        ("FireInterval", false),
        ("BurstInterval", false),
        ("AutomaticBurstCount", true),
        ("BurstShotAccuracyImpulseScale", false),
        ("ReloadTime", false),
        ("EquipTime", false),
        ("PutDownTime", false),
        ("ZoomedEndFOV", false),
        ("ZoomedRate", false),
    ];

    let mut decls = vec![ow_object::layout::PropertyDecl::new(
        vm.space.names.intern("DefinitionData"),
        PropKind::Struct(wdata_ty),
    )];
    let mut base_indices: Vec<(String, String, String)> = Vec::new();
    for (name, is_int) in attrs {
        let base_name = format!("{name}_Base");
        let stack_name = format!("{name}_Stack");
        let attr_kind = if is_int { PropKind::IntAttribute } else { PropKind::FloatAttribute };
        let base_kind = if is_int { PropKind::Int } else { PropKind::Float };
        decls.push(
            ow_object::layout::PropertyDecl::new(vm.space.names.intern(name), attr_kind)
                .with_flags(ow_object::layout::PropertyDecl::STACK_ATTRIBUTE),
        );
        decls.push(
            ow_object::layout::PropertyDecl::new(vm.space.names.intern(&base_name), base_kind)
                .with_flags(ow_object::layout::PropertyDecl::PLAIN_ATTRIBUTE),
        );
        decls.push(ow_object::layout::PropertyDecl::new(
            vm.space.names.intern(&stack_name),
            PropKind::Array(Box::new(PropKind::Object { class: mod_cls })),
        ));
        base_indices.push((name.to_string(), base_name, stack_name));
    }
    let wpn_cls = vm.space.classes.define("WillowGame.WillowWeapon", Some(obj_cls), decls).unwrap();
    for (name, base_name, stack_name) in base_indices {
        let n_attr = vm.space.names.intern(&name);
        let n_base = vm.space.names.intern(&base_name);
        let n_stack = vm.space.names.intern(&stack_name);
        vm.space.classes.link_attribute(wpn_cls, n_attr, n_base, n_stack).unwrap();
    }

    let weapon = vm.space.alloc(wpn_cls, "ToyWpn", None, Origin::Runtime).unwrap();
    let wdata = Value::Struct(Rc::new(StructValue { ty: wdata_ty, fields: vec![Value::Object(None)] }));
    prop_set(&mut vm, weapon, "DefinitionData", wdata);

    let nan_mod = vm.space.alloc(mod_cls, "NanMod", None, Origin::Runtime).unwrap();
    prop_set(&mut vm, nan_mod, "Type", Value::Byte(2)); // PreAdd
    prop_set(&mut vm, nan_mod, "Value", Value::Float(f32::NAN));
    let huge_mod = vm.space.alloc(mod_cls, "HugeMod", None, Origin::Runtime).unwrap();
    prop_set(&mut vm, huge_mod, "Type", Value::Byte(2)); // PreAdd
    prop_set(&mut vm, huge_mod, "Value", Value::Float(f32::MAX));
    prop_set(&mut vm, weapon, "InstantHitMomentum_Stack", Value::array(vec![Value::Object(Some(huge_mod))]));

    (dir, vm, weapon, unloaded_mod, nan_mod)
}

#[test]
fn equip_fallback_skips_unloaded_and_non_finite_modifiers_and_sanitizes_overflow() {
    let (_dir, mut vm, weapon, unloaded_mod, nan_mod) = setup_none_type_weapon(ParityMode::Off);

    // 1. Default Off refuses unloaded modifier with NotPorted.
    prop_set(&mut vm, weapon, "InstantHitDamage_Stack", Value::array(vec![Value::Object(Some(unloaded_mod))]));
    let n = expect_not_yet_unit(calculate_weapon_base_values(&mut vm, weapon));
    assert_eq!(n.missing, Missing::NotPorted);

    // 2. Enable EquipFallbackPolicy: unloaded modifier, NaN modifier, and InstantHitMomentum * 100 overflow succeed!
    enable_equip_fallback(&mut vm).unwrap();
    prop_set(
        &mut vm,
        weapon,
        "InstantHitDamage_Stack",
        Value::array(vec![Value::Object(Some(unloaded_mod)), Value::Object(Some(nan_mod))]),
    );
    calculate_weapon_base_values(&mut vm, weapon).unwrap();
    assert_eq!(prop_get(&vm, weapon, "InstantHitDamage_Base"), Value::Float(0.0));
    assert_eq!(prop_get(&vm, weapon, "InstantHitMomentum_Base"), Value::Float(0.0));
}

// =================================================================================================
// 5. Globals (GetGlobalsDefinition + RemoveSpawnedActor)
// =================================================================================================

fn globals_packages() -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    const IMPORTS: [&str; 11] = [
        "Class",
        "Function",
        "ScriptStruct",
        "ObjectProperty",
        "IntProperty",
        "ByteProperty",
        "StructProperty",
        "ArrayProperty",
        "BoolProperty",
        "StrProperty",
        "NameProperty",
    ];
    let mut e = ScriptToy::with_imports(&IMPORTS);
    let _obj = e.class("Object", 0);
    let eng_bytes = e.build();

    let mut g = ScriptToy::with_imports(&IMPORTS);
    let eng_pkg = g.p.add_import("Core", "Package", 0, "Engine");
    let g_obj = g.p.add_import("Core", "Class", eng_pkg, "Object");
    let ggd = g.class("GearboxGlobalsDefinition", g_obj);
    let pm = g.class("PopulationMaster", g_obj);
    let nbop = toy_struct(&mut g, pm, "NameBasedObjectPath", None);
    static_prop(&mut g, "Name", nbop, "PathComponentNames", 4, 0);
    let rem_s = toy_struct(&mut g, pm, "RemovedPopulationActor", None);
    g.prop("Bool", rem_s, "bReuseActor", 0, 0);
    g.prop("Int", rem_s, "CreationFlags", 0, 0);
    g.prop("Struct", rem_s, "FactoryPath", 0, nbop);
    let sa_s = toy_struct(&mut g, pm, "SpawnedActorInfo", None);
    g.prop("Object", sa_s, "SpawnedActor", 0, g_obj);
    g.prop("Bool", sa_s, "bIsDead", 0, 0);
    g.prop("Bool", sa_s, "bShouldRemove", 0, 0);
    g.prop("Int", sa_s, "SpawnCost", 0, 0);
    g.prop("Int", sa_s, "CreationFlags", 0, 0);
    g.prop("Bool", sa_s, "Reuse", 0, 0);
    g.prop("Object", sa_s, "SpawnFactory", 0, g_obj);
    let tr_s = toy_struct(&mut g, pm, "OpportunityTracker", None);
    g.prop("Object", tr_s, "LoadedOpportunity", 0, g_obj);
    g.prop("Name", tr_s, "OpportunityOutermostName", 0, 0);
    toy_array_of(&mut g, tr_s, "SpawnedActors", "Struct", sa_s);
    toy_array_of(&mut g, tr_s, "ActorsRemovedWhileUnloaded", "Struct", rem_s);
    g.prop("Int", pm, "ActiveActorCost", 0, 0);
    toy_array_of(&mut g, pm, "OpportunityList", "Struct", tr_s);
    native_fn(
        &mut g,
        pm,
        "RemoveSpawnedActor",
        NATIVE,
        &[
            Param { type_ref: g_obj, ..Param::new("Object", "TheActor") },
            Param { flags: 0x10, ..Param::new("Bool", "bKeepBody") },
            Param { flags: 0x10, ..Param::new("Bool", "bActorDied") },
        ],
        None,
    );
    let gg = g.class("GearboxGlobals", g_obj);
    g.prop("Object", gg, "TheGlobalsDefinition", 0, ggd);
    g.prop("Object", gg, "ThePopulationMaster", 0, pm);
    let g_bytes = g.build();

    let mut w = ScriptToy::with_imports(&IMPORTS);
    let eng_pkg = w.p.add_import("Core", "Package", 0, "Engine");
    let w_obj = w.p.add_import("Core", "Class", eng_pkg, "Object");
    let gbx_pkg = w.p.add_import("Core", "Package", 0, "GearboxFramework");
    let w_gg = w.p.add_import("Core", "Class", gbx_pkg, "GearboxGlobals");
    let w_ggd = w.p.add_import("Core", "Class", gbx_pkg, "GearboxGlobalsDefinition");
    let _gd = w.class("GlobalsDefinition", w_ggd);
    let opp_cls = w.class("PopulationOpportunity", w_obj);
    w.prop("Object", opp_cls, "Aspect", 0, w_obj);
    let wg = w.class("WillowGlobals", w_gg);
    w.prop("Str", wg, "DefaultGlobalsDefinitionName", 0, 0);
    native_fn(&mut w, wg, "GetGlobalsDefinition", NATIVE, &[], Some(("Object", w_ggd)));
    let w_bytes = w.build();

    (eng_bytes, g_bytes, w_bytes)
}

#[test]
fn globals_fallback_handles_missing_package_unready_master_and_on_actor_death() {
    let dir = TempDir::new("globals");
    let (eng, gbx, wlw) = globals_packages();
    let pkgs = [
        ("Engine.upk", eng.as_slice()),
        ("GearboxFramework.upk", gbx.as_slice()),
        ("WillowGame.upk", wlw.as_slice()),
    ];

    let mut vm = new_vm(&dir, &pkgs, ParityMode::Off);
    register_globals(&mut vm).unwrap();

    let globals = alloc(&mut vm, "WillowGame.WillowGlobals", "WGlobals");
    prop_set(&mut vm, globals, "DefaultGlobalsDefinitionName", Value::Str("MissingPkg.MissingDef".into()));
    let get_gd = vm.find_function(GET_GLOBALS_DEFINITION).unwrap();

    // 1. Default Off refuses missing package with NotPorted.
    let n = expect_not_yet(vm.call(get_gd, Some(globals), vec![]).map(|r| r.ret));
    assert_eq!(n.missing, Missing::NotPorted);

    // 2. Default Off refuses LoadedOpportunity Aspect.OnActorDeath write-free.
    let master = alloc(&mut vm, "GearboxFramework.PopulationMaster", "Master");
    let actor = alloc(&mut vm, "Engine.Object", "EnemyActor");
    let opp = alloc(&mut vm, "WillowGame.PopulationOpportunity", "Opp");
    let aspect = alloc(&mut vm, "Engine.Object", "AspectObj");
    prop_set(&mut vm, opp, "Aspect", Value::Object(Some(aspect)));
    let outermost = vm.space.names.intern("SubLevel");
    let sa = make_struct(
        &vm,
        "GearboxFramework.PopulationMaster.SpawnedActorInfo",
        vec![
            ("SpawnedActor", Value::Object(Some(actor))),
            ("bIsDead", Value::Bool(false)),
            ("bShouldRemove", Value::Bool(false)),
            ("SpawnCost", Value::Int(5)),
            ("CreationFlags", Value::Int(0)),
            ("Reuse", Value::Bool(false)),
            ("SpawnFactory", Value::Object(None)),
        ],
    );
    let tr = make_struct(
        &vm,
        "GearboxFramework.PopulationMaster.OpportunityTracker",
        vec![
            ("LoadedOpportunity", Value::Object(Some(opp))),
            ("OpportunityOutermostName", Value::Name(outermost)),
            ("SpawnedActors", Value::array(vec![sa])),
            ("ActorsRemovedWhileUnloaded", Value::array(vec![])),
        ],
    );
    prop_set(&mut vm, master, "ActiveActorCost", Value::Int(10));
    prop_set(&mut vm, master, "OpportunityList", Value::array(vec![tr]));

    let rem_fn = vm.find_function(REMOVE_SPAWNED_ACTOR[0]).unwrap();
    let n = expect_not_yet(
        vm.call(rem_fn, Some(master), vec![Value::Object(Some(actor)), Value::Bool(false), Value::Bool(true)])
            .map(|r| r.ret),
    );
    assert_eq!(n.missing, Missing::NotPorted);
    assert_eq!(prop_get(&vm, master, "ActiveActorCost"), Value::Int(10));

    // 3. With GlobalsFallbackPolicy enabled: missing package -> None; unready master -> no-op;
    //    RemoveSpawnedActor skips unported OnActorDeath/removal hook while decrementing cost & compacting!
    enable_globals_fallback(&mut vm).unwrap();
    let ret = vm.call(get_gd, Some(globals), vec![]).unwrap().ret;
    assert_eq!(ret, Value::Object(None));

    let pm_cls = vm.find_class("GearboxFramework.PopulationMaster").unwrap();
    let ghost_master = vm
        .space
        .alloc_stand_in(pm_cls, "GhostMaster", Origin::Resource { package: 0, index: 5 })
        .unwrap();
    vm.call(
        rem_fn,
        Some(ghost_master),
        vec![Value::Object(Some(actor)), Value::Bool(false), Value::Bool(true)],
    )
    .unwrap();

    vm.call(rem_fn, Some(master), vec![Value::Object(Some(actor)), Value::Bool(false), Value::Bool(true)])
        .unwrap();
    assert_eq!(prop_get(&vm, master, "ActiveActorCost"), Value::Int(5));
    let opps = prop_get(&vm, master, "OpportunityList");
    let tr_out = opps.elements().unwrap()[0].as_struct().unwrap();
    let sa_arr_idx = vm
        .space
        .classes
        .struct_layout(tr_out.ty)
        .unwrap()
        .field(vm.space.names.find("SpawnedActors").unwrap())
        .unwrap()
        .0 as usize;
    assert!(tr_out.fields[sa_arr_idx].elements().unwrap().is_empty(), "entry compacted after removal");

    assert!(ObjectPath::parse("WillowGame.GlobalsDefinition").is_ok());
}
