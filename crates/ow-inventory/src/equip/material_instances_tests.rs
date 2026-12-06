//! The material natives of NATIVE_INITIALIZE_BEHAVIOR_PROVIDERS.md section 3 and
//! NATIVE_INVENTORY_GLOBALS_AND_MATERIAL_INSTANCES_GAPS.md section 3 in Off, on invented packages in a synthetic store
//! (AGENTS.md rule 9):
//! - `Engine`: `LinearColor`, `Guid`, `InterpCurvePointVector`, `InterpCurveVector`; the material classes
//!   (`MaterialInterface`, `MaterialInstance` with `Parent`, `MaterialInstanceConstant` with `VectorParameterValues`,
//!   `MaterialInstanceTimeVarying` with `ParameterValueOverTime` / `VectorParameterValueOverTime` and its own native
//!   declarations, an unlisted `ToyOtherMaterialInstance`, `Material`); `MeshComponent` with the deferred reattach's
//!   fields and `Materials`, `SkeletalMeshComponent` with `SkeletalMesh`, `StaticMeshComponent` with `StaticMesh` plus
//!   `SplineMeshComponent`, `ApexComponentBase` with `Asset` plus `ApexDynamicComponent`, an unlisted
//!   `ToyOtherMeshComponent`; `SkeletalMesh`, `StaticMesh`, `ApexAsset`; a lazy mesh reached through a holder;
//! - `GearboxFramework`: `GearboxSkeletalMeshComponent`, `GearboxStaticMeshComponent`;
//! - `WillowGame`: `CustomSkeletalMeshComponent`, `GearLikenessMeshComponent`, and a toy owner with the owner rule's
//!   flags.
//!
//! Every value is invented; every call goes through the VM. AI-assisted (Claude Code / Antigravity).

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::AttributeSystem;
use ow_core::notyet::Missing;
use ow_core::{ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::value::Value;
use ow_package::testkit::{Export, ints};
use ow_package::testkit::reflect::{ClassBodySpec, class_body, toy_array_of, toy_struct};
use ow_package::testkit::script::{FunctionSpec, Param, ScriptToy};
use ow_vm::api::Vm;
use ow_vm::error::VmError;
use ow_world::world::component_setters::REATTACH_OWNER;

use super::*;

static NEXT: AtomicU32 = AtomicU32::new(0);
const IMPORTS: [&str; 11] = [
    "Class",
    "Function",
    "ScriptStruct",
    "ObjectProperty",
    "ArrayProperty",
    "StructProperty",
    "NameProperty",
    "FloatProperty",
    "IntProperty",
    "BoolProperty",
    "ByteProperty",
];
const NATIVE: u32 = 0x400 | 0x20000;
const GET_PATH: &str = "Engine.MeshComponent.GetMaterial";
const SET_MATERIAL_PATH: &str = "Engine.MeshComponent.SetMaterial";
const INSTANCED_PATH: &str = "Engine.MeshComponent.GetInstancedMaterialInstanceConstant";
const PARENT_PATH: &str = "Engine.MaterialInstance.SetParent";
const VECTOR_PATH: &str = "Engine.MaterialInstance.SetVectorParameterValue";
const MIC: &str = "Engine.MaterialInstanceConstant";
const MITV: &str = "Engine.MaterialInstanceTimeVarying";
const MIC_PARENT_PATH: &str = "Engine.MaterialInstanceConstant.SetParent";
const MIC_VECTOR_PATH: &str = "Engine.MaterialInstanceConstant.SetVectorParameterValue";
const MITV_PARENT_PATH: &str = "Engine.MaterialInstanceTimeVarying.SetParent";
const MITV_VECTOR_PATH: &str = "Engine.MaterialInstanceTimeVarying.SetVectorParameterValue";

fn toy_child_struct(t: &mut ScriptToy, owner: i32, super_: i32, name: &str) -> i32 {
    let mut export = Export::new(t.import("ScriptStruct"), name, ints(&[0, 0, 0, 0]));
    export.outer = owner;
    export.super_ = super_;
    t.p.add_export_with(export)
}

fn toy_script_class(t: &mut ScriptToy, name: &str, super_: i32, object: i32) -> i32 {
    let at = t.p.next_export();
    let spec = ClassBodySpec { flags: 2, ..ClassBodySpec::new(super_, object, at + 1) };
    let body = class_body(&mut t.p, &spec);
    let mut export = Export::new(0, name, body);
    export.super_ = super_;
    t.p.add_export_with(export);
    let mut payload = ints(&[0]);
    payload.extend_from_slice(&t.none);
    t.p.add_export(at, &format!("Default__{name}"), payload);
    at
}

fn engine() -> Vec<u8> {
    engine_with(true)
}

/// [`engine`]; with `mic_native` false, `MaterialInstanceConstant` gets a real class body without the native flag, so
/// its first native class is `MaterialInstance` (queue 0r / M6 test).
fn engine_with(mic_native: bool) -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&IMPORTS);
    let object = t.class("Object", 0);
    let color = toy_struct(&mut t, object, "LinearColor", None);
    for c in ["R", "G", "B", "A"] {
        t.prop("Float", color, c, 0, 0);
    }
    let guid = toy_struct(&mut t, object, "Guid", None);
    for c in ["A", "B", "C", "D"] {
        t.prop("Int", guid, c, 0, 0);
    }
    let curve_pt = toy_struct(&mut t, object, "InterpCurvePointVector", None);
    t.prop("Float", curve_pt, "InVal", 0, 0);
    let curve = toy_struct(&mut t, object, "InterpCurveVector", None);
    toy_array_of(&mut t, curve, "Points", "Struct", curve_pt);
    t.prop("Byte", curve, "InterpMethod", 0, 0);

    let interface = t.class("MaterialInterface", object);
    let instance = t.class("MaterialInstance", interface);
    t.prop("Object", instance, "Parent", 0, interface);

    let mic = if mic_native {
        t.class("MaterialInstanceConstant", instance)
    } else {
        let at = t.p.next_export();
        let spec = ClassBodySpec { flags: 2, ..ClassBodySpec::new(instance, object, at + 1) };
        let body = class_body(&mut t.p, &spec);
        let mut export = Export::new(0, "MaterialInstanceConstant", body);
        export.super_ = instance;
        t.p.add_export_with(export);
        let mut payload = ints(&[0]);
        payload.extend_from_slice(&t.none);
        t.p.add_export(at, "Default__MaterialInstanceConstant", payload);
        at
    };
    let entry = toy_struct(&mut t, mic, "VectorParameterValue", None);
    t.prop("Name", entry, "ParameterName", 0, 0);
    t.prop("Struct", entry, "ParameterValue", 0, color);
    t.prop("Struct", entry, "ExpressionGUID", 0, guid);
    toy_array_of(&mut t, mic, "VectorParameterValues", "Struct", entry);

    let mitv = t.class("MaterialInstanceTimeVarying", instance);
    let base_over_time = toy_struct(&mut t, mitv, "ParameterValueOverTime", None);
    t.prop("Struct", base_over_time, "ExpressionGUID", 0, guid);
    t.prop("Float", base_over_time, "StartTime", 0, 0);
    t.prop("Name", base_over_time, "ParameterName", 0, 0);
    t.prop("Bool", base_over_time, "bLoop", 0, 0);
    t.prop("Bool", base_over_time, "bAutoActivate", 0, 0);
    t.prop("Float", base_over_time, "CycleTime", 0, 0);
    t.prop("Bool", base_over_time, "bNormalizeTime", 0, 0);
    t.prop("Float", base_over_time, "OffsetTime", 0, 0);
    t.prop("Bool", base_over_time, "bOffsetFromEnd", 0, 0);
    let vec_over_time = toy_child_struct(&mut t, mitv, base_over_time, "VectorParameterValueOverTime");
    t.prop("Struct", vec_over_time, "ParameterValue", 0, color);
    t.prop("Struct", vec_over_time, "ParameterValueCurve", 0, curve);
    toy_array_of(&mut t, mitv, "VectorParameterValues", "Struct", vec_over_time);

    t.class("ToyOtherMaterialInstance", instance);
    toy_script_class(&mut t, "ScriptSubMITV", mitv, object);
    t.class("Material", interface);

    let parent = [Param { type_ref: interface, ..Param::new("Object", "NewParent") }];
    t.function(instance, "SetParent", &parent, None, &[], &FunctionSpec::new(NATIVE, "SetParent"), |_| None);
    let vector = [Param::new("Name", "ParameterName"), Param { type_ref: color, ..Param::new("Struct", "Value") }];
    t.function(
        instance,
        "SetVectorParameterValue",
        &vector,
        None,
        &[],
        &FunctionSpec::new(NATIVE, "SetVectorParameterValue"),
        |_| None,
    );
    if mic_native {
        t.function(mic, "SetParent", &parent, None, &[], &FunctionSpec::new(NATIVE, "SetParent"), |_| None);
        t.function(
            mic,
            "SetVectorParameterValue",
            &vector,
            None,
            &[],
            &FunctionSpec::new(NATIVE, "SetVectorParameterValue"),
            |_| None,
        );
    }
    t.function(mitv, "SetParent", &parent, None, &[], &FunctionSpec::new(NATIVE, "SetParent"), |_| None);
    t.function(
        mitv,
        "SetVectorParameterValue",
        &vector,
        None,
        &[],
        &FunctionSpec::new(NATIVE, "SetVectorParameterValue"),
        |_| None,
    );

    let scene = toy_struct(&mut t, object, "ToyScenePointer", None);
    t.prop("Int", scene, "Ptr", 0, 0);
    let mesh = t.class("MeshComponent", object);
    t.prop("Object", mesh, "Owner", 0, object);
    t.prop("Struct", mesh, "Scene", 0, scene);
    t.prop("Bool", mesh, "bNeedsReattach", 0, 0);
    toy_array_of(&mut t, mesh, "Materials", "Object", interface);
    let set = [Param::new("Int", "ElementIndex"), Param { type_ref: interface, ..Param::new("Object", "Material") }];
    t.function(mesh, "SetMaterial", &set, None, &[], &FunctionSpec::new(NATIVE, "SetMaterial"), |_| None);
    let index = [Param::new("Int", "ElementIndex")];
    t.function(
        mesh,
        "GetMaterial",
        &index,
        Some(("Object", interface)),
        &[],
        &FunctionSpec::new(NATIVE, "GetMaterial"),
        |_| None,
    );
    t.function(
        mesh,
        "GetInstancedMaterialInstanceConstant",
        &index,
        Some(("Object", mic)),
        &[],
        &FunctionSpec::new(NATIVE, "GetInstancedMaterialInstanceConstant"),
        |_| None,
    );

    let skeletal_mesh = t.class("SkeletalMesh", object);
    toy_array_of(&mut t, skeletal_mesh, "Materials", "Object", interface);
    let skeletal = t.class("SkeletalMeshComponent", mesh);
    t.prop("Object", skeletal, "SkeletalMesh", 0, skeletal_mesh);

    let static_mesh = t.class("StaticMesh", object);
    let static_comp = t.class("StaticMeshComponent", mesh);
    t.prop("Object", static_comp, "StaticMesh", 0, static_mesh);
    t.class("SplineMeshComponent", static_comp);

    let apex_asset = t.class("ApexAsset", object);
    let apex = t.class("ApexComponentBase", mesh);
    t.prop("Object", apex, "Asset", 0, apex_asset);
    t.class("ApexDynamicComponent", apex);

    t.class("ToyOtherMeshComponent", mesh);
    toy_script_class(&mut t, "ScriptSubMesh", mesh, object);

    // Lazy meshes/assets reached through a holder.
    let holder = t.class("ToyHolder", object);
    t.prop("Object", holder, "Mesh", 0, skeletal_mesh);
    t.prop("Object", holder, "StaticMeshRef", 0, static_mesh);
    let mut empty = ints(&[0]);
    empty.extend_from_slice(&t.none);
    let lazy = t.p.add_export(skeletal_mesh, "Mesh_Lazy", empty.clone());
    let lazy_static = t.p.add_export(static_mesh, "StaticMesh_Lazy", empty);
    let mut h = ints(&[0]);
    h.extend(t.p.object_tag("Mesh", lazy));
    h.extend(t.p.object_tag("StaticMeshRef", lazy_static));
    h.extend_from_slice(&t.none);
    t.p.add_export(holder, "ToyHolderObject", h);
    t.build()
}

fn gearbox() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&IMPORTS);
    let engine = t.p.add_import("Core", "Package", 0, "Engine");
    let skeletal = t.p.add_import("Core", "Class", engine, "SkeletalMeshComponent");
    let static_comp = t.p.add_import("Core", "Class", engine, "StaticMeshComponent");
    t.class("GearboxSkeletalMeshComponent", skeletal);
    t.class("GearboxStaticMeshComponent", static_comp);
    t.build()
}

fn willow() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&IMPORTS);
    let engine = t.p.add_import("Core", "Package", 0, "Engine");
    let object = t.p.add_import("Core", "Class", engine, "Object");
    let skeletal = t.p.add_import("Core", "Class", engine, "SkeletalMeshComponent");
    let gbx = t.p.add_import("Core", "Package", 0, "GearboxFramework");
    let gbx_skeletal = t.p.add_import("Core", "Class", gbx, "GearboxSkeletalMeshComponent");
    t.class("CustomSkeletalMeshComponent", gbx_skeletal);
    t.class("GearLikenessMeshComponent", skeletal);
    let owner = t.class("ToyOwner", object);
    for flag in ["bStatic", "bTickIsDisabled", "bDeleteMe"] {
        t.prop("Bool", owner, flag, 0, 0);
    }
    t.build()
}

struct Fx {
    vm: Vm,
    dir: PathBuf,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A VM over the three packages in `mode`, every class loaded, both material modules registered. With `warm`, one
/// `MaterialInstanceConstant` is made, so its default object is built (the creation branch's readiness).
fn fx_with(mode: ParityMode, warm: bool) -> Fx {
    fx_over(engine(), mode, warm)
}

fn fx_over(e: Vec<u8>, mode: ParityMode, warm: bool) -> Fx {
    let dir = std::env::temp_dir().join(format!("ow-inventory-mic-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    let (g, w) = (gearbox(), willow());
    let files: Vec<(&str, &[u8])> = vec![("Engine.upk", &e), ("GearboxFramework.upk", &g), ("WillowGame.upk", &w)];
    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, mode).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), mode);
    for c in [
        "Engine.MaterialInterface",
        "Engine.MaterialInstance",
        MIC,
        MITV,
        "Engine.ToyOtherMaterialInstance",
        "Engine.ScriptSubMITV",
        "Engine.ScriptSubMesh",
        "Engine.Material",
        "Engine.MeshComponent",
        "Engine.SkeletalMeshComponent",
        "Engine.StaticMesh",
        "Engine.StaticMeshComponent",
        "Engine.SplineMeshComponent",
        "Engine.ApexAsset",
        "Engine.ApexComponentBase",
        "Engine.ApexDynamicComponent",
        "Engine.ToyOtherMeshComponent",
        "Engine.SkeletalMesh",
        "GearboxFramework.GearboxSkeletalMeshComponent",
        "GearboxFramework.GearboxStaticMeshComponent",
        "WillowGame.CustomSkeletalMeshComponent",
        "WillowGame.GearLikenessMeshComponent",
        "WillowGame.ToyOwner",
    ] {
        vm.find_class(c).unwrap();
    }
    super::super::material_natives::register(&mut vm).unwrap();
    register(&mut vm).unwrap();
    let mut x = Fx { vm, dir };
    if warm {
        x.obj(MIC);
    }
    x
}

fn fx() -> Fx {
    fx_with(ParityMode::Off, true)
}

impl Fx {
    fn obj(&mut self, class: &str) -> ObjRef {
        let c = self.vm.find_class(class).unwrap();
        ow_vm::interp::instantiate_from_defaults(&mut self.vm, c).unwrap()
    }

    fn set(&mut self, o: ObjRef, name: &str, v: Value) {
        let class = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(class, name).unwrap();
        self.vm.space.write(o, PropAddr::scalar(p), v).unwrap();
    }

    fn get(&self, o: ObjRef, name: &str) -> Value {
        crate::equip::read_prop(&self.vm, o, name).unwrap()
    }

    fn name(&mut self, text: &str) -> Value {
        Value::Name(self.vm.space.names.intern(text))
    }

    fn list(items: &[Option<ObjRef>]) -> Value {
        Value::array(items.iter().map(|i| Value::Object(*i)).collect())
    }

    /// A component of `class` with its own `Materials` and a skeletal mesh whose `Materials` is `mesh` (no mesh for `None`).
    fn component(&mut self, class: &str, own: &[Option<ObjRef>], mesh: Option<&[Option<ObjRef>]>) -> ObjRef {
        let c = self.obj(class);
        self.set(c, "Materials", Self::list(own));
        if let Some(entries) = mesh {
            let m = self.obj("Engine.SkeletalMesh");
            self.set(m, "Materials", Self::list(entries));
            self.set(c, "SkeletalMesh", Value::Object(Some(m)));
        }
        c
    }

    fn call(&mut self, path: &str, this: ObjRef, args: Vec<Value>) -> Result<Value, VmError> {
        let f = self.vm.find_function(path).unwrap();
        Ok(self.vm.call(f, Some(this), args)?.ret)
    }

    fn get_material(&mut self, c: ObjRef, index: i32) -> Result<Value, VmError> {
        self.call(GET_PATH, c, vec![Value::Int(index)])
    }

    fn instanced(&mut self, c: ObjRef, index: i32) -> Result<Value, VmError> {
        self.call(INSTANCED_PATH, c, vec![Value::Int(index)])
    }

    fn set_parent(&mut self, m: ObjRef, parent: Option<ObjRef>) -> Result<Value, VmError> {
        self.call(PARENT_PATH, m, vec![Value::Object(parent)])
    }

    fn color(&self, rgba: [f32; 4]) -> Value {
        let ty = self.vm.space.classes.struct_by_path("Engine.Object.LinearColor").unwrap();
        let layout = self.vm.space.classes.struct_layout(ty).unwrap();
        let mut v = layout.zero().clone();
        // By name: the toy package's field order is not R, G, B, A.
        for (c, x) in ["R", "G", "B", "A"].into_iter().zip(rgba) {
            let at = layout.field(self.vm.space.names.find(c).unwrap()).unwrap().0 as usize;
            v.struct_mut().unwrap().fields[at] = Value::Float(x);
        }
        v
    }

    fn set_vector(&mut self, m: ObjRef, name: &str, rgba: [f32; 4]) -> Result<Value, VmError> {
        let name = self.name(name);
        let color = self.color(rgba);
        self.call(VECTOR_PATH, m, vec![name, color])
    }

    /// The `VectorParameterValues` entries as (name, R, G, B, A).
    fn vectors(&self, m: ObjRef) -> Vec<(String, [f32; 4])> {
        let list = self.get(m, "VectorParameterValues");
        list.elements()
            .unwrap()
            .iter()
            .map(|e| {
                let f = |n: &str| ow_attr::eval::field(&self.vm.space, e, n).unwrap().clone();
                let name = match f("ParameterName") {
                    Value::Name(n) => self.vm.space.names.text(n).into_owned(),
                    other => panic!("{other:?}"),
                };
                let value = f("ParameterValue");
                let c = |n: &str| match ow_attr::eval::field(&self.vm.space, &value, n).unwrap() {
                    Value::Float(x) => *x,
                    other => panic!("{other:?}"),
                };
                (name, [c("R"), c("G"), c("B"), c("A")])
            })
            .collect()
    }

    fn lazy_ref(&mut self, field: &str) -> ObjRef {
        let path = ObjectPath::parse("Engine.ToyHolderObject").unwrap();
        let holder = self.vm.defs.find(&mut self.vm.space, &path).unwrap().unwrap();
        match self.get(holder, field) {
            Value::Object(Some(o)) => {
                assert!(self.vm.defs.is_unloaded(&self.vm.space, o));
                o
            }
            other => panic!("{other:?}"),
        }
    }

    /// #518's counters, the class-code loads, the name table and the heap's object count.
    fn marks(&self) -> (u64, u64, u64, u64, usize, usize) {
        let vm = &self.vm;
        (
            vm.space.heap.committed_writes(),
            vm.rng.draws(),
            vm.defs.load_transitions(),
            vm.class_code_loads(),
            vm.space.names.len(),
            vm.space.heap.handles().len(),
        )
    }
}

/// A `NotYet` with `missing` and `what`, and nothing moved (no write, draw, load or intern, no object made).
fn refused_as(x: &mut Fx, run: impl FnOnce(&mut Fx) -> Result<Value, VmError>, missing: Missing, what: &str) {
    let before = x.marks();
    match run(x) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, missing, "{n}");
            assert_eq!(&*n.what, what, "{n}");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(x.marks(), before, "nothing moved: {what}");
}

/// A `NotPorted` with `what`, and nothing moved.
fn refused_ported(x: &mut Fx, run: impl FnOnce(&mut Fx) -> Result<Value, VmError>, what: &str) {
    refused_as(x, run, Missing::NotPorted, what);
}

fn object(v: Value) -> ObjRef {
    match v {
        Value::Object(Some(o)) => o,
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_keys_bind_in_off_and_none_in_reference() {
    let mut x = fx();
    for (path, key) in [
        (GET_PATH, GET_MATERIAL),
        (PARENT_PATH, SET_PARENT),
        (VECTOR_PATH, SET_VECTOR_PARAMETER_VALUE),
        (INSTANCED_PATH, GET_INSTANCED),
        (MIC_PARENT_PATH, MIC_SET_PARENT),
        (MIC_VECTOR_PATH, MIC_SET_VECTOR_PARAMETER_VALUE),
        (MITV_PARENT_PATH, MITV_SET_PARENT),
        (MITV_VECTOR_PATH, MITV_SET_VECTOR_PARAMETER_VALUE),
    ] {
        let f = x.vm.find_function(path).unwrap();
        assert_eq!(x.vm.function(f).unwrap().native_key.as_deref(), Some(key), "{path}");
        assert!(x.vm.has_native(key), "{key}");
    }
    let x = fx_with(ParityMode::Reference, false);
    for key in [
        GET_MATERIAL,
        SET_PARENT,
        SET_VECTOR_PARAMETER_VALUE,
        GET_INSTANCED,
        MIC_SET_PARENT,
        MIC_SET_VECTOR_PARAMETER_VALUE,
        MITV_SET_PARENT,
        MITV_SET_VECTOR_PARAMETER_VALUE,
    ] {
        assert!(!x.vm.has_native(key), "{key}");
    }
}

// ---- 3.1 GetMaterial across all 4 families -------------------------------------------------------------------------

#[test]
fn get_material_skeletal_family_override_then_mesh_then_none() {
    let mut x = fx();
    let (a, b, m) = (x.obj("Engine.Material"), x.obj("Engine.Material"), x.obj("Engine.Material"));
    let c = x.component("Engine.SkeletalMeshComponent", &[Some(a), None], Some(&[Some(m), Some(b)]));
    let before = x.marks();
    // An override entry wins.
    assert_eq!(x.get_material(c, 0).unwrap(), Value::Object(Some(a)));
    // A None override entry falls through to the mesh's entry.
    assert_eq!(x.get_material(c, 1).unwrap(), Value::Object(Some(b)));
    // Past both lists, and a negative index: None.
    assert_eq!(x.get_material(c, 2).unwrap(), Value::Object(None));
    assert_eq!(x.get_material(c, -1).unwrap(), Value::Object(None));
    assert_eq!(x.marks(), before, "nothing written");
    // No mesh: None.
    let bare = x.component("Engine.SkeletalMeshComponent", &[None], None);
    assert_eq!(x.get_material(bare, 0).unwrap(), Value::Object(None));
    // Subclasses across the SkeletalMeshComponent family share the rule.
    for cls in [
        "GearboxFramework.GearboxSkeletalMeshComponent",
        "WillowGame.CustomSkeletalMeshComponent",
        "WillowGame.GearLikenessMeshComponent",
    ] {
        let g = x.component(cls, &[], Some(&[Some(m)]));
        let before_g = x.marks();
        assert_eq!(x.get_material(g, 0).unwrap(), Value::Object(Some(m)), "{cls}");
        assert_eq!(x.marks(), before_g, "nothing written for {cls}");
    }
}

#[test]
fn get_material_static_family_override_null_mesh_and_lod_boundary() {
    let mut x = fx();
    let a = x.obj("Engine.Material");
    let mesh = x.obj("Engine.StaticMesh");
    for cls in [
        "Engine.StaticMeshComponent",
        "Engine.SplineMeshComponent",
        "GearboxFramework.GearboxStaticMeshComponent",
    ] {
        let s = x.component(cls, &[Some(a), None], None);
        let before = x.marks();
        // Override entry wins without touching StaticMesh.
        assert_eq!(x.get_material(s, 0).unwrap(), Value::Object(Some(a)), "{cls}");
        // Null StaticMesh returns None (in bounds, out of bounds, negative).
        assert_eq!(x.get_material(s, 1).unwrap(), Value::Object(None), "{cls}");
        assert_eq!(x.get_material(s, 5).unwrap(), Value::Object(None), "{cls}");
        assert_eq!(x.get_material(s, -1).unwrap(), Value::Object(None), "{cls}");
        assert_eq!(x.marks(), before, "nothing written for {cls}");
        // With a resident StaticMesh: override still wins, fallback stops at LOD decoding boundary (NotPorted).
        x.set(s, "StaticMesh", Value::Object(Some(mesh)));
        assert_eq!(x.get_material(s, 0).unwrap(), Value::Object(Some(a)), "{cls}");
        refused_ported(&mut x, |x| x.get_material(s, 1), STATIC_MESH_LOD_MATERIALS);
        refused_ported(&mut x, |x| x.get_material(s, -1), STATIC_MESH_LOD_MATERIALS);
    }
    // Unloaded StaticMesh stops at residency boundary (NotPorted).
    let lazy_static = x.lazy_ref("StaticMeshRef");
    let s = x.component("Engine.StaticMeshComponent", &[], None);
    x.set(s, "StaticMesh", Value::Object(Some(lazy_static)));
    refused_ported(&mut x, |x| x.get_material(s, 0), &not_loaded("MeshComponent.GetMaterial"));
    assert!(x.vm.defs.is_unloaded(&x.vm.space, lazy_static), "still unloaded");
}

#[test]
fn get_material_apex_family_override_null_asset_negative_and_asset_boundary() {
    let mut x = fx();
    let a = x.obj("Engine.Material");
    let asset = x.obj("Engine.ApexAsset");
    for cls in ["Engine.ApexComponentBase", "Engine.ApexDynamicComponent"] {
        let c = x.component(cls, &[Some(a), None], None);
        let before = x.marks();
        assert_eq!(x.get_material(c, 0).unwrap(), Value::Object(Some(a)), "{cls}");
        assert_eq!(x.get_material(c, 1).unwrap(), Value::Object(None), "{cls}");
        assert_eq!(x.get_material(c, 3).unwrap(), Value::Object(None), "{cls}");
        assert_eq!(x.marks(), before, "nothing written for {cls}");
        // Negative index triggers binary bounds-assertion trap -> NotPorted.
        refused_ported(&mut x, |x| x.get_material(c, -1), NEGATIVE_INDEX_ASSERT);
        // Non-null ApexAsset: override wins, fallback stops with NotPorted.
        x.set(c, "Asset", Value::Object(Some(asset)));
        assert_eq!(x.get_material(c, 0).unwrap(), Value::Object(Some(a)), "{cls}");
        refused_ported(&mut x, |x| x.get_material(c, 1), APEX_ASSET_MATERIALS);
    }
}

#[test]
fn get_material_base_mesh_component_unlisted_class_and_unloaded_mesh_are_not_ported() {
    let mut x = fx();
    let a = x.obj("Engine.Material");
    let base = x.component("Engine.MeshComponent", &[Some(a), None], None);
    let before = x.marks();
    assert_eq!(x.get_material(base, 0).unwrap(), Value::Object(Some(a)));
    assert_eq!(x.get_material(base, 1).unwrap(), Value::Object(None));
    assert_eq!(x.get_material(base, 4).unwrap(), Value::Object(None));
    assert_eq!(x.marks(), before, "nothing written");
    refused_ported(&mut x, |x| x.get_material(base, -1), NEGATIVE_INDEX_ASSERT);

    let other = x.component("Engine.ToyOtherMeshComponent", &[], None);
    refused_ported(&mut x, |x| x.get_material(other, 0), &get_material_for("Engine.ToyOtherMeshComponent"));

    let lazy = x.lazy_ref("Mesh");
    let c = x.component("Engine.SkeletalMeshComponent", &[], None);
    x.set(c, "SkeletalMesh", Value::Object(Some(lazy)));
    refused_ported(&mut x, |x| x.get_material(c, 0), &not_loaded("MeshComponent.GetMaterial"));
    assert!(x.vm.defs.is_unloaded(&x.vm.space, lazy), "still unloaded");
    // An override entry answers without reading the mesh.
    x.set(c, "Materials", Fx::list(&[Some(a)]));
    assert_eq!(x.get_material(c, 0).unwrap(), Value::Object(Some(a)));
}

// ---- 3.2 SetParent across all 3 classes ----------------------------------------------------------------------------

#[test]
fn set_parent_all_three_classes_and_unlisted() {
    let mut x = fx();
    let p = x.obj("Engine.Material");

    // 1. Base MaterialInstance: unconditionally writes even when already equal.
    let base = x.obj("Engine.MaterialInstance");
    let before = x.marks();
    x.set_parent(base, Some(p)).unwrap();
    assert_eq!(x.get(base, "Parent"), Value::Object(Some(p)));
    assert_eq!(x.marks().0, before.0 + 1, "base writes new parent");
    let before = x.marks();
    x.set_parent(base, Some(p)).unwrap();
    assert_eq!(x.marks().0, before.0 + 1, "base writes unconditionally even when equal");

    // 2. MaterialInstanceConstant: writes only when Parent differs.
    let mic = x.obj(MIC);
    let before = x.marks();
    x.set_parent(mic, Some(p)).unwrap();
    assert_eq!(x.get(mic, "Parent"), Value::Object(Some(p)));
    assert_eq!(x.marks().0, before.0 + 1, "one write");
    let before = x.marks();
    x.set_parent(mic, Some(p)).unwrap();
    assert_eq!(x.marks(), before, "the same parent writes nothing");

    // 3. MaterialInstanceTimeVarying: writes only when Parent differs (via base and MITV keys).
    let mitv = x.obj(MITV);
    let before = x.marks();
    x.call(MITV_PARENT_PATH, mitv, vec![Value::Object(Some(p))]).unwrap();
    assert_eq!(x.get(mitv, "Parent"), Value::Object(Some(p)));
    assert_eq!(x.marks().0, before.0 + 1, "one write");
    let before = x.marks();
    x.set_parent(mitv, Some(p)).unwrap();
    assert_eq!(x.marks(), before, "the same parent writes nothing on MITV");

    // Unlisted native subclass -> NotPorted with zero writes.
    let other = x.obj("Engine.ToyOtherMaterialInstance");
    refused_ported(&mut x, |x| x.set_parent(other, Some(p)), &set_parent_for("Engine.ToyOtherMaterialInstance"));
}

// ---- 3.3 GetInstancedMaterialInstanceConstant ----------------------------------------------------------------------

#[test]
fn an_instance_the_component_owns_is_returned_with_nothing_written() {
    let mut x = fx();
    let c = x.component("Engine.SkeletalMeshComponent", &[], None);
    let m = x.obj(MIC);
    x.vm.space.heap.get_mut(m).unwrap().outer = Some(c);
    x.set(c, "Materials", Fx::list(&[Some(m)]));
    let before = x.marks();
    assert_eq!(x.instanced(c, 0).unwrap(), Value::Object(Some(m)));
    assert_eq!(x.marks(), before);
}

#[test]
fn another_owner_s_instance_or_a_plain_material_gets_a_new_instance() {
    for plain in [false, true] {
        let mut x = fx();
        let c = x.component("Engine.SkeletalMeshComponent", &[], None);
        let elsewhere = x.obj("WillowGame.ToyOwner");
        let m = if plain { x.obj("Engine.Material") } else { x.obj(MIC) };
        x.vm.space.heap.get_mut(m).unwrap().outer = Some(elsewhere);
        x.set(c, "Materials", Fx::list(&[Some(m)]));
        let made = object(x.instanced(c, 0).unwrap());
        assert_ne!(made, m);
        let o = x.vm.space.heap.get(made).unwrap();
        assert_eq!(o.outer, Some(c), "the component is its Outer");
        assert_eq!(x.vm.space.classes.get_layout(o.class).unwrap().path().as_str(), MIC);
        assert_eq!(x.get(made, "Parent"), Value::Object(Some(m)));
        assert_eq!(x.get(c, "Materials"), Fx::list(&[Some(made)]));
        assert_eq!(x.get(c, "bNeedsReattach"), Value::Bool(true));
    }
}

#[test]
fn an_index_past_the_end_grows_the_list() {
    let mut x = fx();
    let mat = x.obj("Engine.Material");
    let c = x.component("Engine.SkeletalMeshComponent", &[], Some(&[None, None, Some(mat)]));
    let made = object(x.instanced(c, 2).unwrap());
    assert_eq!(x.get(c, "Materials"), Fx::list(&[None, None, Some(made)]));
    assert_eq!(x.get(made, "Parent"), Value::Object(Some(mat)), "the mesh's entry is the parent");
}

#[test]
fn a_static_owner_is_the_reattach_refusal_with_no_object_made() {
    let mut x = fx();
    let owner = x.obj("WillowGame.ToyOwner");
    x.set(owner, "bStatic", Value::Bool(true));
    let c = x.component("Engine.SkeletalMeshComponent", &[], None);
    x.set(c, "Owner", Value::Object(Some(owner)));
    refused_as(&mut x, |x| x.instanced(c, 0), Missing::LayerAbsent(crate::attach_mesh::SCENE_RENDER_LAYER), REATTACH_OWNER);
}

#[test]
fn a_negative_index_still_makes_an_instance_and_leaves_materials() {
    let mut x = fx();
    let a = x.obj("Engine.Material");
    let c = x.component("Engine.SkeletalMeshComponent", &[Some(a)], None);
    let made = object(x.instanced(c, -1).unwrap());
    assert_eq!(x.vm.space.heap.get(made).unwrap().outer, Some(c));
    assert_eq!(x.get(made, "Parent"), Value::Object(None));
    assert_eq!(x.get(c, "Materials"), Fx::list(&[Some(a)]), "unchanged");
}

#[test]
fn the_instance_class_not_ready_and_unlisted_component_are_not_ported() {
    let mut x = fx_with(ParityMode::Off, false);
    let c = x.component("Engine.SkeletalMeshComponent", &[], None);
    refused_ported(&mut x, |x| x.instanced(c, 0), &instance_class_not_ready());
    // A component of an unlisted native class stops in GetMaterial first (NotPorted).
    let mut x = fx();
    let other = x.component("Engine.ToyOtherMeshComponent", &[], None);
    refused_ported(&mut x, |x| x.instanced(other, 0), &get_material_for("Engine.ToyOtherMeshComponent"));
    // StaticMeshComponent with null StaticMesh works end to end.
    let s = x.component("Engine.StaticMeshComponent", &[], None);
    let made = object(x.instanced(s, 0).unwrap());
    assert_eq!(x.get(s, "Materials"), Fx::list(&[Some(made)]));
    assert_eq!(x.get(made, "Parent"), Value::Object(None));
}

// ---- 3.4 SetVectorParameterValue across all 3 classes --------------------------------------------------------------

#[test]
fn set_vector_base_is_noop_and_mic_appends_updates_and_skips() {
    let mut x = fx();
    // Base MaterialInstance is an exact no-op (zero reads, zero writes).
    let base = x.obj("Engine.MaterialInstance");
    let before = x.marks();
    x.set_vector(base, "PrimaryColor", [0.1, 0.2, 0.3, 1.0]).unwrap();
    assert_eq!(x.marks().0, before.0, "base MaterialInstance writes nothing");

    let m = x.obj(MIC);
    x.set_vector(m, "PrimaryColor", [0.1, 0.2, 0.3, 1.0]).unwrap();
    assert_eq!(x.vectors(m), vec![("PrimaryColor".to_string(), [0.1, 0.2, 0.3, 1.0])]);
    // The appended entry's ExpressionGUID is zero.
    let list = x.get(m, "VectorParameterValues");
    let guid = ow_attr::eval::field(&x.vm.space, &list.elements().unwrap()[0], "ExpressionGUID").unwrap().clone();
    let ty = x.vm.space.classes.struct_by_path("Engine.Object.Guid").unwrap();
    assert_eq!(&guid, x.vm.space.classes.struct_layout(ty).unwrap().zero());
    // Two entries of one name: the first is updated.
    x.set_vector(m, "Secondary", [0.0; 4]).unwrap();
    let doubled = {
        let mut l = list.elements().unwrap().to_vec();
        l.push(l[0].clone());
        l
    };
    x.set(m, "VectorParameterValues", Value::array(doubled));
    x.set_vector(m, "PrimaryColor", [0.5, 0.5, 0.5, 0.5]).unwrap();
    let v = x.vectors(m);
    assert_eq!(v[0], ("PrimaryColor".to_string(), [0.5; 4]));
    assert_eq!(v[1], ("PrimaryColor".to_string(), [0.1, 0.2, 0.3, 1.0]), "the second is untouched");
    // The same value: no write.
    let before = x.marks();
    x.set_vector(m, "PrimaryColor", [0.5, 0.5, 0.5, 0.5]).unwrap();
    assert_eq!(x.marks(), before);
}

#[test]
fn set_vector_time_varying_appends_with_over_time_defaults_and_updates_on_diff() {
    let mut x = fx();
    let tv = x.obj(MITV);
    let name = x.name("GlowColor");
    let color = x.color([0.25, 0.5, 0.75, 1.0]);
    x.call(MITV_VECTOR_PATH, tv, vec![name, color]).unwrap();
    assert_eq!(x.vectors(tv), vec![("GlowColor".to_string(), [0.25, 0.5, 0.75, 1.0])]);

    // Verify all VectorParameterValueOverTime / ParameterValueOverTime defaults on the appended entry.
    let list = x.get(tv, "VectorParameterValues");
    let entry = &list.elements().unwrap()[0];
    let field = |n: &str| ow_attr::eval::field(&x.vm.space, entry, n).unwrap().clone();
    let guid_ty = x.vm.space.classes.struct_by_path("Engine.Object.Guid").unwrap();
    assert_eq!(&field("ExpressionGUID"), x.vm.space.classes.struct_layout(guid_ty).unwrap().zero());
    assert_eq!(field("StartTime"), Value::Float(-1.0));
    assert_eq!(field("bLoop"), Value::Bool(false));
    assert_eq!(field("bAutoActivate"), Value::Bool(true));
    assert_eq!(field("CycleTime"), Value::Float(1.0));
    assert_eq!(field("bNormalizeTime"), Value::Bool(false));
    assert_eq!(field("OffsetTime"), Value::Float(0.0));
    assert_eq!(field("bOffsetFromEnd"), Value::Bool(false));
    let curve = field("ParameterValueCurve");
    assert_eq!(ow_attr::eval::field(&x.vm.space, &curve, "Points").unwrap().elements().unwrap().len(), 0);
    assert_eq!(*ow_attr::eval::field(&x.vm.space, &curve, "InterpMethod").unwrap(), Value::Byte(0));

    // Same value: no write.
    let before = x.marks();
    x.set_vector(tv, "GlowColor", [0.25, 0.5, 0.75, 1.0]).unwrap();
    assert_eq!(x.marks(), before, "equal vector writes nothing on MITV");

    // Different value: updates ParameterValue only, leaving over-time fields intact.
    let before = x.marks();
    x.set_vector(tv, "GlowColor", [1.0, 0.0, 0.5, 0.25]).unwrap();
    assert_eq!(x.marks().0, before.0 + 1);
    assert_eq!(x.vectors(tv), vec![("GlowColor".to_string(), [1.0, 0.0, 0.5, 0.25])]);
    let list2 = x.get(tv, "VectorParameterValues");
    let entry2 = &list2.elements().unwrap()[0];
    assert_eq!(*ow_attr::eval::field(&x.vm.space, entry2, "StartTime").unwrap(), Value::Float(-1.0));
    assert_eq!(*ow_attr::eval::field(&x.vm.space, entry2, "bAutoActivate").unwrap(), Value::Bool(true));
    assert_eq!(*ow_attr::eval::field(&x.vm.space, entry2, "CycleTime").unwrap(), Value::Float(1.0));

    // NaN always writes on MITV too.
    x.set_vector(tv, "GlowColor", [f32::NAN, 0.0, 0.0, 1.0]).unwrap();
    let before = x.marks();
    x.set_vector(tv, "GlowColor", [f32::NAN, 0.0, 0.0, 1.0]).unwrap();
    assert_eq!(x.marks().0, before.0 + 1, "NaN always writes on MITV");
}

#[test]
fn set_vector_with_a_nan_always_writes_and_other_classes_are_not_ported() {
    let mut x = fx();
    let m = x.obj(MIC);
    x.set_vector(m, "ThirdColor", [f32::NAN, 0.0, 0.0, 1.0]).unwrap();
    let before = x.marks();
    x.set_vector(m, "ThirdColor", [f32::NAN, 0.0, 0.0, 1.0]).unwrap();
    assert_eq!(x.marks().0, before.0 + 1, "a NaN never compares equal");
    let other = x.obj("Engine.ToyOtherMaterialInstance");
    let name = x.name("ThirdColor");
    let color = x.color([0.0; 4]);
    refused_ported(
        &mut x,
        |x| x.call(VECTOR_PATH, other, vec![name, color]),
        &set_vector_for("Engine.ToyOtherMaterialInstance"),
    );
}

// ---- 3.5 The arms' two instances ----------------------------------------------------------------------------------

/// The arms material on `maya:8`'s path: both `Materials` lists empty. The first instance takes `GetMaterial(0)`'s
/// None (no write), the second takes the first as its parent (one write); each is set at index 0.
#[test]
fn the_arms_two_instances() {
    let mut x = fx();
    let arms = x.component("GearboxFramework.GearboxSkeletalMeshComponent", &[], Some(&[]));
    let first = x.obj(MIC);
    let parent = x.get_material(arms, 0).unwrap();
    assert_eq!(parent, Value::Object(None));
    let before = x.marks();
    x.call(PARENT_PATH, first, vec![parent]).unwrap();
    assert_eq!(x.marks(), before, "a None parent onto a None Parent writes nothing");
    x.call(SET_MATERIAL_PATH, arms, vec![Value::Int(0), Value::Object(Some(first))]).unwrap();
    let second = x.obj(MIC);
    let before = x.marks();
    x.set_parent(second, Some(first)).unwrap();
    assert_eq!(x.marks().0, before.0 + 1, "one Parent write");
    x.call(SET_MATERIAL_PATH, arms, vec![Value::Int(0), Value::Object(Some(second))]).unwrap();
    assert_eq!(x.get(arms, "Materials"), Fx::list(&[Some(second)]));
    assert_eq!(x.get(second, "Parent"), Value::Object(Some(first)));
}

/// Queue 0r (review of #744; M6): a stand-in `MaterialInstanceConstant` whose first native class is not
/// `MaterialInstanceConstant` is refused (`NotPorted`) before the instance is made (no object, no write, no name
/// interned).
#[test]
fn a_non_native_instance_class_is_refused_before_the_instance_is_made() {
    let mut x = fx_over(engine_with(false), ParityMode::Off, true);
    let c = x.component("Engine.SkeletalMeshComponent", &[], None);
    refused_ported(&mut x, |x| x.instanced(c, 0), &set_parent_for("Engine.MaterialInstance"));
}

// ---- MaterialInstanceConstant's own keys (lane FIX-IS-PLAYER-PAWN-AND-UNBOUND-KEYS) --------------------------------

/// `MaterialInstanceConstant.SetParent(object)` and `.SetVectorParameterValue(name,linearcolor)`: their own keys, bound
/// in Off to the `MaterialInstance` rules (one exec in the game's native table), so a call through either declaration
/// writes the same; Reference binds neither.
#[test]
fn the_material_instance_constant_keys_answer_by_the_material_instance_rules() {
    let mut x = fx();
    for (path, key) in [(MIC_PARENT_PATH, MIC_SET_PARENT), (MIC_VECTOR_PATH, MIC_SET_VECTOR_PARAMETER_VALUE)] {
        let f = x.vm.find_function(path).unwrap();
        assert_eq!(x.vm.function(f).unwrap().native_key.as_deref(), Some(key), "{path}");
        assert!(x.vm.has_native(key), "{key}");
    }
    let (m, p) = (x.obj(MIC), x.obj("Engine.Material"));
    let before = x.marks();
    x.call(MIC_PARENT_PATH, m, vec![Value::Object(Some(p))]).unwrap();
    assert_eq!(x.get(m, "Parent"), Value::Object(Some(p)));
    assert_eq!(x.marks().0, before.0 + 1, "one write");
    let before = x.marks();
    x.call(MIC_PARENT_PATH, m, vec![Value::Object(Some(p))]).unwrap();
    assert_eq!(x.marks(), before, "the same parent writes nothing");
    let name = x.name("PrimaryColor");
    let color = x.color([0.1, 0.2, 0.3, 1.0]);
    x.call(MIC_VECTOR_PATH, m, vec![name, color]).unwrap();
    assert_eq!(x.vectors(m), vec![("PrimaryColor".to_string(), [0.1, 0.2, 0.3, 1.0])]);
    let x = fx_with(ParityMode::Reference, false);
    for key in [MIC_SET_PARENT, MIC_SET_VECTOR_PARAMETER_VALUE] {
        assert!(!x.vm.has_native(key), "{key}");
    }
}

#[test]
fn script_subclasses_inherit_nearest_native_ancestor_dispatch() {
    let mut x = fx();
    let p = x.obj("Engine.Material");
    let sub_tv = x.obj("Engine.ScriptSubMITV");
    x.set_parent(sub_tv, Some(p)).unwrap();
    assert_eq!(x.get(sub_tv, "Parent"), Value::Object(Some(p)));
    let before = x.marks();
    x.set_parent(sub_tv, Some(p)).unwrap();
    assert_eq!(x.marks(), before, "script subclass of MITV skips equal SetParent");
    x.set_vector(sub_tv, "Accent", [0.2, 0.4, 0.6, 1.0]).unwrap();
    assert_eq!(x.vectors(sub_tv), vec![("Accent".to_string(), [0.2, 0.4, 0.6, 1.0])]);

    let sub_mesh = x.component("Engine.ScriptSubMesh", &[Some(p)], None);
    assert_eq!(x.get_material(sub_mesh, 0).unwrap(), Value::Object(Some(p)));
    assert_eq!(x.get_material(sub_mesh, 1).unwrap(), Value::Object(None));
    refused_ported(&mut x, |x| x.get_material(sub_mesh, -1), NEGATIVE_INDEX_ASSERT);
}

/// Pre-Sol hardening (PR #959):
/// 1. Unloaded unlisted native receiver checks class family BEFORE residency (`set_parent_for` / `get_material_for`).
/// 2. Direct and inherited skipped-decode tags (`DefStore::is_skipped_or_inherited`) on `Parent` refuse write-free
///    with typed `NotRead` in `MaterialInstanceConstant.SetParent` (while a clean child override succeeds).
#[test]
fn pre_sol_hardening_ancestry_order_and_skipped_tags() {
    use std::sync::atomic::{AtomicU32, Ordering};
    use ow_package::testkit::Export;
    use ow_package::testkit::reflect::Declarations;

    // 1. Unloaded unlisted native receiver checks class family before residency.
    let mut x = fx();
    let other_cls = x.vm.space.classes.by_path("Engine.ToyOtherMaterialInstance").unwrap();
    let lazy_other = x
        .vm
        .space
        .alloc_stand_in(other_cls, "LazyOtherMI", ow_object::heap::Origin::Default { class: other_cls })
        .unwrap();
    let before = x.marks();
    refused_ported(
        &mut x,
        |x| x.set_parent(lazy_other, None),
        &set_parent_for("Engine.ToyOtherMaterialInstance"),
    );
    assert_eq!(x.marks(), before, "0 writes/loads");

    // 2. Direct and inherited skipped-decode tags on Parent -> NotRead write-free.
    static SKIP_N: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "ow_matinst_skip_{}_{}",
        std::process::id(),
        SKIP_N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let core_pkg = {
        let mut d = Declarations::new(&[]);
        let obj = d.cls("Object", 0);
        d.default_object(obj, "Object");
        d.build()
    };
    let eng_pkg = {
        let mut d = Declarations::new(&["Object"]);
        let core_imp = d.p.add_import("Core", "Package", 0, "Core");
        let obj_imp = d.p.add_import("Core", "Class", core_imp, "Object");
        let mi = d.cls("MaterialInstance", obj_imp);
        d.prop("Object", mi, "Parent", obj_imp);
        d.default_object(mi, "MaterialInstance");
        let mic = d.cls("MaterialInstanceConstant", mi);
        d.default_object(mic, "MaterialInstanceConstant");
        let none = d.none;

        let mut arch_body = 0i32.to_le_bytes().to_vec();
        // Type mismatch (`IntProperty` for declared `ObjectProperty`) causes DefStore to skip Parent.
        arch_body.extend(d.p.tag("Parent", "IntProperty", &1i32.to_le_bytes()));
        arch_body.extend_from_slice(&none);
        let arch_idx = d.p.add_export(mic, "ArchSkippedMIC", arch_body);

        let mut inh_body = 0i32.to_le_bytes().to_vec();
        inh_body.extend_from_slice(&none);
        let mut inh = Export::new(mic, "ChildInheritedMIC", inh_body);
        inh.archetype = arch_idx;
        d.p.add_export_with(inh);

        let mut clean_body = 0i32.to_le_bytes().to_vec();
        clean_body.extend(d.p.object_tag("Parent", 0));
        clean_body.extend_from_slice(&none);
        let mut clean = Export::new(mic, "ChildCleanMIC", clean_body);
        clean.archetype = arch_idx;
        d.p.add_export_with(clean);

        d.build()
    };
    std::fs::write(dir.join("Core.upk"), core_pkg).unwrap();
    std::fs::write(dir.join("Engine.upk"), eng_pkg).unwrap();

    let defs = DefStore::open(dir.clone(), IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let direct = vm.defs.find(&mut vm.space, &ObjectPath::parse("Engine.ArchSkippedMIC").unwrap()).unwrap().unwrap();
    let inherited = vm.defs.find(&mut vm.space, &ObjectPath::parse("Engine.ChildInheritedMIC").unwrap()).unwrap().unwrap();
    let clean = vm.defs.find(&mut vm.space, &ObjectPath::parse("Engine.ChildCleanMIC").unwrap()).unwrap().unwrap();

    for (label, obj) in [("direct skipped", direct), ("inherited skipped", inherited)] {
        let writes = vm.space.heap.committed_writes();
        match set_parent(&mut vm, obj, None) {
            Err(VmError::NotYet(n)) => {
                assert_eq!(n.missing, Missing::NotRead, "{label}: {n:?}");
                assert!(n.what.contains("Parent"), "{label}: {n:?}");
            }
            other => panic!("{label}: expected NotRead, got {other:?}"),
        }
        assert_eq!(vm.space.heap.committed_writes(), writes, "{label}: write-free");
    }
    // Clean child override succeeds (Parent is already None -> no-op).
    let writes = vm.space.heap.committed_writes();
    set_parent(&mut vm, clean, None).unwrap();
    assert_eq!(vm.space.heap.committed_writes(), writes);

    let _ = std::fs::remove_dir_all(&dir);
}
