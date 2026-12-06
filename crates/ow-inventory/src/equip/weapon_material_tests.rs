//! `BuildWeaponMaterial` in Off (`NATIVE_WEAPON_VISUALS.md` §1.1 + `NATIVE_NAV_POINTS_AND_WEAPON_MATERIAL_GAPS.md`
//! §§3–4, decision `2026-12-05-72`) on invented synthetic packages (AGENTS.md rule 9):
//! - `Engine`: `Object` (`Guid`, `LinearColor`, `InterpCurveVector`), `MaterialInterface`, `MaterialInstance`
//!   (`Parent`), `MaterialInstanceConstant` (`VectorParameterValues`), `MaterialInstanceTimeVarying`
//!   (`VectorParameterValues`), `ToyMIC`, `ToyColdMIC`, `ToyMITV`, `ToyBaseMI`, `ToyNotMI`, `MeshComponent`,
//!   `SkeletalMesh`, `SkeletalMeshComponent`, `StaticMeshComponent`, and material/mesh exports;
//! - `WillowGame`: `WillowWeapon` with static native `BuildWeaponMaterial` and `WeaponDefinitionData`,
//!   `WeaponTypeDefinition` (`MaterialClass`), part classes with `Material` and `MaterialVectorParameterValues`
//!   (carrying `LinearColor`), and a holder whose references stay unloaded store handles.
//!
//! Every value is invented; every call goes through the VM. AI-assisted (Antigravity).

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::AttributeSystem;
use ow_core::notyet::Missing;
use ow_core::{ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ObjRef, StructId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_package::testkit::ints;
use ow_package::testkit::reflect::{DEFAULT_CLASS_FLAGS, Declarations, toy_array_of, toy_struct};
use ow_package::testkit::script::{FunctionSpec, Param, ScriptToy};
use ow_vm::api::Vm;
use ow_vm::error::VmError;

use super::*;

static NEXT: AtomicU32 = AtomicU32::new(0);
const IMPORTS: [&str; 12] = [
    "Class",
    "Function",
    "ScriptStruct",
    "ObjectProperty",
    "ClassProperty",
    "ArrayProperty",
    "StructProperty",
    "NameProperty",
    "FloatProperty",
    "IntProperty",
    "BoolProperty",
    "ByteProperty",
];
const PATH: &str = "WillowGame.WillowWeapon.BuildWeaponMaterial";

fn engine() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&IMPORTS);
    let object = t.class("Object", 0);
    let guid = toy_struct(&mut t, object, "Guid", None);
    for f in ["A", "B", "C", "D"] {
        t.prop("Int", guid, f, 0, 0);
    }
    let linear_color = toy_struct(&mut t, object, "LinearColor", None);
    for f in ["R", "G", "B", "A"] {
        t.prop("Float", linear_color, f, 0, 0);
    }
    let curve = toy_struct(&mut t, object, "InterpCurveVector", None);
    toy_array_of(&mut t, curve, "Points", "Int", 0);
    t.prop("Byte", curve, "InterpMethod", 0, 0);

    let interface = t.class("MaterialInterface", object);
    let mi = t.class("MaterialInstance", interface);
    t.prop("Object", mi, "Parent", 0, interface);

    let mic = t.class("MaterialInstanceConstant", mi);
    let vpv = toy_struct(&mut t, mic, "VectorParameterValue", None);
    t.prop("Name", vpv, "ParameterName", 0, 0);
    t.prop("Struct", vpv, "ParameterValue", 0, linear_color);
    t.prop("Struct", vpv, "ExpressionGUID", 0, guid);
    toy_array_of(&mut t, mic, "VectorParameterValues", "Struct", vpv);

    let mitv = t.class("MaterialInstanceTimeVarying", mi);
    let vpvot = toy_struct(&mut t, mitv, "VectorParameterValueOverTime", None);
    t.prop("Struct", vpvot, "ExpressionGUID", 0, guid);
    t.prop("Float", vpvot, "StartTime", 0, 0);
    t.prop("Name", vpvot, "ParameterName", 0, 0);
    t.prop("Bool", vpvot, "bLoop", 0, 0);
    t.prop("Bool", vpvot, "bAutoActivate", 0, 0);
    t.prop("Float", vpvot, "CycleTime", 0, 0);
    t.prop("Bool", vpvot, "bNormalizeTime", 0, 0);
    t.prop("Float", vpvot, "OffsetTime", 0, 0);
    t.prop("Bool", vpvot, "bOffsetFromEnd", 0, 0);
    t.prop("Struct", vpvot, "ParameterValue", 0, linear_color);
    t.prop("Struct", vpvot, "ParameterValueCurve", 0, curve);
    toy_array_of(&mut t, mitv, "VectorParameterValues", "Struct", vpvot);

    t.class("ToyMIC", mic);
    t.class("ToyColdMIC", mic);
    t.class("ToyMITV", mitv);
    t.class("ToyBaseMI", mi);
    let not_mi = t.class("ToyNotMI", interface);
    t.prop("Object", not_mi, "Parent", 0, interface);

    let mesh_comp = t.class("MeshComponent", object);
    toy_array_of(&mut t, mesh_comp, "Materials", "Object", interface);
    let skel_mesh = t.class("SkeletalMesh", object);
    toy_array_of(&mut t, skel_mesh, "Materials", "Object", interface);
    let skel_comp = t.class("SkeletalMeshComponent", mesh_comp);
    t.prop("Object", skel_comp, "SkeletalMesh", 0, skel_mesh);
    t.class("ToySubSkeletalMeshComponent", skel_comp);
    t.class("StaticMeshComponent", mesh_comp);

    let mut empty = ints(&[0]);
    empty.extend_from_slice(&t.none);
    t.p.add_export(mic, "Mati_Toy", empty.clone());
    t.p.add_export(mic, "Mati_CompSlot0", empty.clone());
    t.p.add_export(mic, "Mati_SkelSlot0", empty);
    t.build()
}

/// The `WillowGame` package; with `mistyped`, `MaterialVectorParameterValues` is an array of ints.
fn willow(mistyped: bool) -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&IMPORTS);
    let engine = t.p.add_import("Core", "Package", 0, "Engine");
    let object = t.p.add_import("Core", "Class", engine, "Object");
    let interface = t.p.add_import("Core", "Class", engine, "MaterialInterface");
    let mic = t.p.add_import("Core", "Class", engine, "MaterialInstanceConstant");
    let skel_mesh = t.p.add_import("Core", "Class", engine, "SkeletalMesh");
    let linear_color = t.p.add_import("Core", "ScriptStruct", object, "LinearColor");

    let part = t.class("WillowInventoryPartDefinition", object);
    t.prop("Object", part, "Material", 0, mic);
    if mistyped {
        toy_array_of(&mut t, part, "MaterialVectorParameterValues", "Int", 0);
    } else {
        let vpv = toy_struct(&mut t, part, "VectorParameterValue", None);
        t.prop("Name", vpv, "ParameterName", 0, 0);
        t.prop("Struct", vpv, "ParameterValue", 0, linear_color);
        toy_array_of(&mut t, part, "MaterialVectorParameterValues", "Struct", vpv);
    }
    let weapon_part = t.class("WeaponPartDefinition", part);
    let name_part = t.class("WeaponNamePartDefinition", part);
    let weapon_type = t.class("WeaponTypeDefinition", object);
    t.prop_tail("Class", weapon_type, "MaterialClass", 0, &ints(&[object, interface]));
    let weapon = t.class("WillowWeapon", object);
    let data = toy_struct(&mut t, weapon, "WeaponDefinitionData", None);
    t.prop("Object", data, "WeaponTypeDefinition", 0, weapon_type);
    for f in crate::equip::WEAPON_PART_FIELDS {
        t.prop("Object", data, f, 0, weapon_part);
    }
    for f in ["PrefixPartDefinition", "TitlePartDefinition"] {
        t.prop("Object", data, f, 0, name_part);
    }
    let params = [
        Param { type_ref: object, ..Param::new("Object", "Weapon") },
        Param { type_ref: object, ..Param::new("Object", "Mesh") },
        Param { type_ref: data, ..Param::new("Struct", "WeaponData") },
    ];
    let spec = FunctionSpec::new(0x400 | 0x20000 | 0x2000, "BuildWeaponMaterial");
    t.function(weapon, "BuildWeaponMaterial", &params, Some(("Object", object)), &[], &spec, |_| None);

    // Store handles: lazy Material part, lazy Material, and lazy SkeletalMesh held by a holder export.
    let holder = t.class("ToyHolder", object);
    t.prop("Object", holder, "Part", 0, weapon_part);
    t.prop("Object", holder, "Mat", 0, mic);
    t.prop("Object", holder, "SkelMesh", 0, skel_mesh);
    let mut empty = ints(&[0]);
    empty.extend_from_slice(&t.none);
    let stored_part = t.p.add_export(weapon_part, "ToyStoredPart", empty.clone());
    let stored_mat = t.p.add_export(mic, "ToyStoredMat", empty.clone());
    let stored_skel = t.p.add_export(skel_mesh, "ToyStoredSkelMesh", empty);
    let mut h = ints(&[0]);
    h.extend(t.p.object_tag("Part", stored_part));
    h.extend(t.p.object_tag("Mat", stored_mat));
    h.extend(t.p.object_tag("SkelMesh", stored_skel));
    h.extend_from_slice(&t.none);
    t.p.add_export(holder, "ToyHolderObject", h);
    t.build()
}

struct Fx {
    vm: Vm,
    dir: PathBuf,
    data: StructId,
    weapon: ObjRef,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn fx_with(mode: ParityMode, mistyped: bool) -> Fx {
    let dir = std::env::temp_dir().join(format!(
        "ow-inventory-bwm-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let (e, w) = (engine(), willow(mistyped));
    let files: Vec<(&str, &[u8])> = vec![("Engine.upk", &e), ("WillowGame.upk", &w)];
    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, mode).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), mode);
    for c in [
        "Engine.MaterialInstance",
        "Engine.MaterialInstanceConstant",
        "Engine.MaterialInstanceTimeVarying",
        "Engine.ToyMIC",
        "Engine.ToyMITV",
        "Engine.ToyBaseMI",
        "Engine.ToyNotMI",
        "Engine.SkeletalMesh",
        "Engine.SkeletalMeshComponent",
        "Engine.ToySubSkeletalMeshComponent",
        "Engine.StaticMeshComponent",
        "WillowGame.WeaponPartDefinition",
        "WillowGame.WeaponNamePartDefinition",
        "WillowGame.WeaponTypeDefinition",
        "WillowGame.WillowWeapon",
    ] {
        vm.find_class(c).unwrap();
    }
    for c in ["Engine.ToyMIC", "Engine.ToyMITV", "Engine.ToyBaseMI"] {
        vm.defs.class_default(&mut vm.space, c).unwrap();
    }
    register(&mut vm).unwrap();
    let data = vm
        .space
        .classes
        .struct_by_path("WillowGame.WillowWeapon.WeaponDefinitionData")
        .unwrap();
    let weapon = {
        let c = vm.space.classes.by_path("WillowGame.WillowWeapon").unwrap();
        ow_vm::interp::instantiate_from_defaults(&mut vm, c).unwrap()
    };
    Fx { vm, dir, data, weapon }
}

fn fx() -> Fx {
    fx_with(ParityMode::Off, false)
}

impl Fx {
    fn obj(&mut self, class: &str) -> ObjRef {
        let c = self.vm.find_class(class).unwrap();
        ow_vm::interp::instantiate_from_defaults(&mut self.vm, c).unwrap()
    }

    fn set(&mut self, o: ObjRef, name: &str, v: Value) {
        let class = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(class, name).unwrap();
        self.vm.space.write(o, ow_object::ids::PropAddr::scalar(p), v).unwrap();
    }

    fn get(&self, o: ObjRef, name: &str) -> Value {
        crate::equip::read_prop(&self.vm, o, name).unwrap()
    }

    fn export(&mut self, path: &str) -> ObjRef {
        let path = ObjectPath::parse(path).unwrap();
        self.vm.defs.find(&mut self.vm.space, &path).unwrap().unwrap()
    }

    /// The holder's reference `name`: a store handle, not loaded.
    fn handle(&mut self, name: &str) -> ObjRef {
        let holder = self.export("WillowGame.ToyHolderObject");
        match self.get(holder, name) {
            Value::Object(Some(o)) => {
                assert!(self.vm.defs.is_unloaded(&self.vm.space, o));
                o
            }
            other => panic!("{other:?}"),
        }
    }

    /// A weapon type whose `MaterialClass` is the class at `class` (None for no class).
    fn weapon_type(&mut self, class: Option<&str>) -> ObjRef {
        let t = self.obj("WillowGame.WeaponTypeDefinition");
        let c = class.map(|p| self.vm.space.classes.by_path(p).unwrap());
        self.set(t, "MaterialClass", Value::Class(c));
        t
    }

    fn linear_color(&self, rgba: [f32; 4]) -> Value {
        let ty = self.vm.space.classes.struct_by_path("Engine.Object.LinearColor").unwrap();
        let mut c = self.vm.space.classes.struct_defaults(ty).unwrap();
        let layout = self.vm.space.classes.struct_layout(ty).unwrap();
        for (name, val) in ["R", "G", "B", "A"].iter().zip(rgba) {
            let id = self.vm.space.names.find(name).unwrap();
            let at = layout.field(id).unwrap().0 as usize;
            c.struct_mut().unwrap().fields[at] = Value::Float(val);
        }
        c
    }

    fn part_entry(&mut self, param_name: &str, rgba: [f32; 4]) -> Value {
        let owner = self
            .vm
            .space
            .classes
            .by_path("WillowGame.WillowInventoryPartDefinition")
            .unwrap();
        let p_decl = self.vm.space.prop(owner, "MaterialVectorParameterValues").unwrap();
        let PropKind::Array(inner) = self.vm.space.classes.decl(p_decl).unwrap().kind.clone() else {
            panic!();
        };
        let PropKind::Struct(ty) = *inner else { panic!() };
        let mut e = self.vm.space.classes.struct_defaults(ty).unwrap();
        let name = Value::Name(self.vm.space.names.intern(param_name));
        let color = self.linear_color(rgba);
        let layout = self.vm.space.classes.struct_layout(ty).unwrap();
        let name_at = layout.field(self.vm.space.names.find("ParameterName").unwrap()).unwrap().0 as usize;
        let val_at = layout.field(self.vm.space.names.find("ParameterValue").unwrap()).unwrap().0 as usize;
        e.struct_mut().unwrap().fields[name_at] = name;
        e.struct_mut().unwrap().fields[val_at] = color;
        e
    }

    /// A weapon part of `class` with `Material` `material` and `entries` in `MaterialVectorParameterValues`.
    fn part_with(&mut self, class: &str, material: Option<ObjRef>, entries: &[(&str, [f32; 4])]) -> ObjRef {
        let p = self.obj(class);
        self.set(p, "Material", Value::Object(material));
        if !entries.is_empty() {
            let built: Vec<Value> = entries.iter().map(|&(n, c)| self.part_entry(n, c)).collect();
            self.set(p, "MaterialVectorParameterValues", Value::array(built));
        }
        p
    }

    /// A weapon part with optional single default `p_TestAccentColor` entry.
    fn part(&mut self, class: &str, material: Option<ObjRef>, entry: bool) -> ObjRef {
        let entries: &[(&str, [f32; 4])] = if entry { &[("p_TestAccentColor", [0.25, 0.5, 0.75, 1.0])] } else { &[] };
        self.part_with(class, material, entries)
    }

    /// The definition data with `fields`.
    fn data(&self, fields: &[(&str, Option<ObjRef>)]) -> Value {
        let mut v = self.vm.space.classes.struct_defaults(self.data).unwrap();
        let layout = self.vm.space.classes.struct_layout(self.data).unwrap();
        for (name, o) in fields {
            let id = self.vm.space.names.find(name).unwrap();
            let at = layout.field(id).unwrap().0;
            v.struct_mut().unwrap().fields[at as usize] = Value::Object(*o);
        }
        v
    }

    fn call(&mut self, weapon: Option<ObjRef>, mesh: Option<ObjRef>, data: Value) -> Result<Value, VmError> {
        let f = self.vm.find_function(PATH).unwrap();
        Ok(self.vm.call(f, None, vec![Value::Object(weapon), Value::Object(mesh), data])?.ret)
    }

    /// #518's counters, the class-code loads, the name table and the heap.
    fn state(&self) -> (u64, u64, u64, u64, usize, String) {
        let vm = &self.vm;
        (
            vm.space.heap.committed_writes(),
            vm.rng.draws(),
            vm.defs.load_transitions(),
            vm.class_code_loads(),
            vm.space.names.len(),
            format!("{:?}", vm.space.heap),
        )
    }

    /// A preflight answer or refusal with nothing changed.
    fn same(&mut self, weapon: Option<ObjRef>, mesh: Option<ObjRef>, data: Value) -> Result<Value, VmError> {
        let before = self.state();
        let r = self.call(weapon, mesh, data);
        assert_eq!(self.state(), before, "nothing changed: {r:?}");
        r
    }

    fn objects(&self) -> usize {
        self.vm.space.heap.handles().len()
    }
}

fn not_yet(r: Result<Value, VmError>) -> (Missing, String) {
    match r {
        Err(VmError::NotYet(n)) => (n.missing, n.what.to_string()),
        other => panic!("expected NotYet, got {other:?}"),
    }
}

fn script_err(r: Result<Value, VmError>) -> String {
    match r {
        Err(VmError::Script { message, .. }) => message,
        other => panic!("expected VmError::Script, got {other:?}"),
    }
}

fn rgba_of(vm: &Vm, entry: &Value) -> [f32; 4] {
    let color = ow_attr::eval::field(&vm.space, entry, "ParameterValue").unwrap();
    let ch = |n| match ow_attr::eval::field(&vm.space, color, n).unwrap() {
        Value::Float(f) => *f,
        other => panic!("{other:?}"),
    };
    [ch("R"), ch("G"), ch("B"), ch("A")]
}

/// Test 1: no `WeaponTypeDefinition`: None, nothing created (and no weapon needed).
#[test]
fn no_weapon_type_answers_none() {
    let mut x = fx();
    let data = x.data(&[]);
    assert_eq!(x.same(None, None, data).unwrap(), Value::Object(None));
}

/// Test 2: a Material part's `Material` overrides the fallback mesh and becomes `Parent`; heap grows by one object,
/// zero class/store loads, CDO untouched.
#[test]
fn a_material_part_s_material_is_the_parent() {
    let mut x = fx();
    let weapon_type = x.weapon_type(Some("Engine.ToyMIC"));
    let mat = x.export("Engine.Mati_Toy");
    let part = x.part("WillowGame.WeaponPartDefinition", Some(mat), false);
    let mesh = x.obj("Engine.SkeletalMeshComponent");
    let data = x.data(&[
        ("WeaponTypeDefinition", Some(weapon_type)),
        ("MaterialPartDefinition", Some(part)),
    ]);
    let default_of = |x: &Fx| {
        let c = x.vm.space.classes.by_path("Engine.ToyMIC").unwrap();
        x.vm.space
            .heap
            .handles()
            .into_iter()
            .filter(|&o| {
                let o = x.vm.space.heap.get(o).unwrap();
                o.class == c && matches!(o.origin, Origin::Default { .. })
            })
            .collect::<Vec<_>>()
    };
    let (objects, loads, store_loads, defaults) =
        (x.objects(), x.vm.class_code_loads(), x.vm.defs.load_transitions(), default_of(&x));
    assert_eq!(defaults.len(), 1, "one default object");
    let weapon = x.weapon;
    let Value::Object(Some(instance)) = x.call(Some(weapon), Some(mesh), data).unwrap() else {
        panic!("an instance");
    };
    assert_eq!(x.objects(), objects + 1, "one new object");
    assert_eq!(x.vm.class_code_loads(), loads, "no class code loaded");
    assert_eq!(x.vm.defs.load_transitions(), store_loads, "no store load");
    assert_eq!(default_of(&x), defaults, "the same default object, not built again");
    let o = x.vm.space.heap.get(instance).unwrap();
    assert_eq!((o.class, o.outer), (x.vm.space.classes.by_path("Engine.ToyMIC").unwrap(), Some(weapon)));
    assert_eq!(x.get(instance, "Parent"), Value::Object(Some(mat)));
}

/// Test 3: no Material part's material and no mesh component: `Parent` is `None`.
#[test]
fn no_material_and_no_mesh_gives_no_parent() {
    let mut x = fx();
    let weapon_type = x.weapon_type(Some("Engine.ToyMIC"));
    let weapon = x.weapon;
    let empty = x.part("WillowGame.WeaponPartDefinition", None, false);
    for part in [None, Some(empty)] {
        let data = x.data(&[
            ("WeaponTypeDefinition", Some(weapon_type)),
            ("MaterialPartDefinition", part),
        ]);
        let Value::Object(Some(instance)) = x.call(Some(weapon), None, data).unwrap() else {
            panic!();
        };
        assert_eq!(x.get(instance, "Parent"), Value::Object(None), "{part:?}");
    }
}

/// `NATIVE_NAV_POINTS_AND_WEAPON_MATERIAL_GAPS.md` §4.1 step 4: `FallbackMeshComp` resolves slot 0 via
/// `SkeletalMeshComponent.GetMaterial(0)` (`Materials[0]` else `SkeletalMesh.Materials[0]` else `None`), refusing
/// unloaded mesh/material with `NotPorted`, non-skeletal `MeshComponent` with `NotPorted`, and non-`MeshComponent`
/// with `VmError::Script`.
#[test]
fn fallback_mesh_material_uses_skeletal_mesh_get_material_0() {
    let mut x = fx();
    let weapon_type = x.weapon_type(Some("Engine.ToyMIC"));
    let weapon = x.weapon;
    let comp_mat = x.export("Engine.Mati_CompSlot0");
    let skel_mat = x.export("Engine.Mati_SkelSlot0");
    let lazy_skel = x.handle("SkelMesh");
    let lazy_mat = x.handle("Mat");

    // 1. SkeletalMeshComponent.Materials[0] wins even when SkeletalMesh is unloaded.
    let mesh = x.obj("Engine.SkeletalMeshComponent");
    x.set(mesh, "Materials", Value::array(vec![Value::Object(Some(comp_mat))]));
    x.set(mesh, "SkeletalMesh", Value::Object(Some(lazy_skel)));
    let data = x.data(&[("WeaponTypeDefinition", Some(weapon_type))]);
    let Value::Object(Some(inst)) = x.call(Some(weapon), Some(mesh), data).unwrap() else {
        panic!();
    };
    assert_eq!(x.get(inst, "Parent"), Value::Object(Some(comp_mat)));
    assert!(x.vm.defs.is_unloaded(&x.vm.space, lazy_skel), "SkeletalMesh not touched when Materials[0] is set");

    // 2. Empty/None Materials[0] falls back to SkeletalMesh.Materials[0].
    let skel = x.obj("Engine.SkeletalMesh");
    x.set(skel, "Materials", Value::array(vec![Value::Object(Some(skel_mat))]));
    let mesh2 = x.obj("Engine.SkeletalMeshComponent");
    x.set(mesh2, "Materials", Value::array(vec![Value::Object(None)]));
    x.set(mesh2, "SkeletalMesh", Value::Object(Some(skel)));
    let empty_part = x.part("WillowGame.WeaponPartDefinition", None, false);
    let data = x.data(&[
        ("WeaponTypeDefinition", Some(weapon_type)),
        ("MaterialPartDefinition", Some(empty_part)),
    ]);
    let Value::Object(Some(inst2)) = x.call(Some(weapon), Some(mesh2), data).unwrap() else {
        panic!();
    };
    assert_eq!(x.get(inst2, "Parent"), Value::Object(Some(skel_mat)));

    // 3. Both empty -> Parent is None.
    let mesh3 = x.obj("Engine.SkeletalMeshComponent");
    let data = x.data(&[("WeaponTypeDefinition", Some(weapon_type))]);
    let Value::Object(Some(inst3)) = x.call(Some(weapon), Some(mesh3), data).unwrap() else {
        panic!();
    };
    assert_eq!(x.get(inst3, "Parent"), Value::Object(None));

    // 4. Unloaded SkeletalMesh or unloaded slot-0 material -> NotPorted, write-free and load-free.
    let mesh_lazy_skel = x.obj("Engine.SkeletalMeshComponent");
    x.set(mesh_lazy_skel, "SkeletalMesh", Value::Object(Some(lazy_skel)));
    let data = x.data(&[("WeaponTypeDefinition", Some(weapon_type))]);
    assert_eq!(not_yet(x.same(Some(weapon), Some(mesh_lazy_skel), data)), (Missing::NotPorted, NOT_LOADED.to_string()));
    assert!(x.vm.defs.is_unloaded(&x.vm.space, lazy_skel));

    let mesh_lazy_mat = x.obj("Engine.SkeletalMeshComponent");
    x.set(mesh_lazy_mat, "Materials", Value::array(vec![Value::Object(Some(lazy_mat))]));
    let data = x.data(&[("WeaponTypeDefinition", Some(weapon_type))]);
    assert_eq!(not_yet(x.same(Some(weapon), Some(mesh_lazy_mat), data)), (Missing::NotPorted, NOT_LOADED.to_string()));
    assert!(x.vm.defs.is_unloaded(&x.vm.space, lazy_mat));

    // 5. Concrete SkeletalMeshComponent subclass resolves GetMaterial(0) identically.
    let sub_mesh = x.obj("Engine.ToySubSkeletalMeshComponent");
    x.set(sub_mesh, "SkeletalMesh", Value::Object(Some(skel)));
    let data = x.data(&[("WeaponTypeDefinition", Some(weapon_type))]);
    let Value::Object(Some(sub_inst)) = x.call(Some(weapon), Some(sub_mesh), data).unwrap() else {
        panic!();
    };
    assert_eq!(x.get(sub_inst, "Parent"), Value::Object(Some(skel_mat)));

    // 6. Non-skeletal MeshComponent -> NotPorted; non-MeshComponent -> VmError::Script; undefined mesh class -> NotPorted.
    let static_mesh = x.obj("Engine.StaticMeshComponent");
    let data = x.data(&[("WeaponTypeDefinition", Some(weapon_type))]);
    assert_eq!(
        not_yet(x.same(Some(weapon), Some(static_mesh), data)),
        (Missing::NotPorted, NON_SKELETAL_MESH.to_string())
    );
    let data = x.data(&[("WeaponTypeDefinition", Some(weapon_type))]);
    let msg = script_err(x.same(Some(weapon), Some(weapon), data));
    assert!(msg.contains("MeshComponent"), "{msg}");
    let undef_mesh_cls = x.vm.space.classes.declare("Engine.ToyUndefinedMesh").unwrap();
    let skel_comp_cls = x.vm.space.classes.by_path("Engine.SkeletalMeshComponent").unwrap();
    let undef_mesh = x
        .vm
        .space
        .alloc_stand_in(skel_comp_cls, "UndefMesh", Origin::Resource { package: 0, index: 701 })
        .unwrap();
    x.vm.space.heap.get_mut(undef_mesh).unwrap().class = undef_mesh_cls;
    let data = x.data(&[("WeaponTypeDefinition", Some(weapon_type))]);
    assert_eq!(
        not_yet(x.same(Some(weapon), Some(undef_mesh), data)),
        (Missing::NotPorted, class_not_ready("Engine.ToyUndefinedMesh"))
    );
}

/// `NATIVE_NAV_POINTS_AND_WEAPON_MATERIAL_GAPS.md` §4.1 step 5:
/// - `MaterialClass == None` and non-`MaterialInstance` classes are `VmError::Script`;
/// - abstract `Engine.MaterialInstance` (and any class carrying `CLASS_Abstract`) returns `None` write-free;
/// - cold / declared-only classes and missing CDOs are `NotPorted`.
#[test]
fn the_class_refusals_and_abstract_none() {
    let mut x = fx();
    let weapon = x.weapon;

    // MaterialClass == None -> VmError::Script.
    let none = x.weapon_type(None);
    let data = x.data(&[("WeaponTypeDefinition", Some(none))]);
    let msg = script_err(x.same(Some(weapon), None, data));
    assert!(msg.contains("MaterialClass"), "{msg}");

    // Outside Engine.MaterialInstance -> VmError::Script.
    let not_mi = x.weapon_type(Some("Engine.ToyNotMI"));
    let data = x.data(&[("WeaponTypeDefinition", Some(not_mi))]);
    let msg = script_err(x.same(Some(weapon), None, data));
    assert!(msg.contains("ToyNotMI") && msg.contains(MATERIAL_INSTANCE), "{msg}");

    // Abstract Engine.MaterialInstance -> None write-free (zero objects allocated).
    let abs_mi = x.weapon_type(Some("Engine.MaterialInstance"));
    let data = x.data(&[("WeaponTypeDefinition", Some(abs_mi))]);
    assert_eq!(x.same(Some(weapon), None, data).unwrap(), Value::Object(None));

    // Cold class (layout defined, code not loaded) -> NotPorted, stays cold.
    let cold = {
        let vm = &mut x.vm;
        let (code, store) = vm.defs.code_mut();
        let key = code.find_class(store, "Engine.ToyColdMIC").unwrap();
        code.define_layout(store, &mut vm.space.names, &mut vm.space.classes, key).unwrap()
    };
    assert!(!x.vm.class_code_loaded(cold));
    let t = x.obj("WillowGame.WeaponTypeDefinition");
    x.set(t, "MaterialClass", Value::Class(Some(cold)));
    let data = x.data(&[("WeaponTypeDefinition", Some(t))]);
    assert_eq!(
        not_yet(x.same(Some(weapon), None, data)),
        (Missing::NotPorted, class_not_ready("Engine.ToyColdMIC"))
    );
    assert!(!x.vm.class_code_loaded(cold), "still cold");

    // Declared-only class (no defined layout, no super chain) -> NotPorted, not VmError::Script.
    let declared = x.vm.space.classes.declare("Engine.ToyDeclaredMIC").unwrap();
    let t = x.obj("WillowGame.WeaponTypeDefinition");
    let class = x.vm.space.heap.get(t).unwrap().class;
    let p = x.vm.space.prop(class, "MaterialClass").unwrap();
    *x.vm.space.slot_mut(t, ow_object::ids::PropAddr::scalar(p)).unwrap() = Value::Class(Some(declared));
    let data = x.data(&[("WeaponTypeDefinition", Some(t))]);
    assert_eq!(
        not_yet(x.same(Some(weapon), None, data)),
        (Missing::NotPorted, class_not_ready("Engine.ToyDeclaredMIC"))
    );
}

/// Abstract subclass carrying `CLASS_Abstract` (`0x1`) in its decoded `ClassBody` also returns `None` write-free.
#[test]
fn abstract_subclass_with_class_flag_returns_none_write_free() {
    let dir = std::env::temp_dir().join(format!(
        "ow-inventory-bwm-abs-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let eng_bytes = {
        let mut d = Declarations::with_imports(&[
            "Class",
            "ScriptStruct",
            "ObjectProperty",
            "ClassProperty",
            "ArrayProperty",
            "StructProperty",
            "NameProperty",
            "FloatProperty",
            "IntProperty",
        ]);
        let obj = d.real_class("Object", 0, 0, DEFAULT_CLASS_FLAGS, &[], None);
        let iface = d.real_class("MaterialInterface", obj, obj, DEFAULT_CLASS_FLAGS, &[], None);
        let mi = d.real_class("MaterialInstance", iface, obj, DEFAULT_CLASS_FLAGS | CLASS_ABSTRACT, &[], None);
        d.real_class("ToyAbstractSubMI", mi, obj, DEFAULT_CLASS_FLAGS | CLASS_ABSTRACT, &[], None);
        d.real_class("MaterialInstanceConstant", mi, obj, DEFAULT_CLASS_FLAGS, &[], None);
        d.real_class("SkeletalMesh", obj, obj, DEFAULT_CLASS_FLAGS, &[], None);
        // LinearColor struct on Object for WillowGame import.
        let lc = d.struct_in(obj, "LinearColor", 0, None);
        for f in ["R", "G", "B", "A"] {
            d.prop("Float", lc, f, 0);
        }
        d.build()
    };
    let w = willow(false);
    let files: Vec<(&str, &[u8])> = vec![("Engine.upk", &eng_bytes), ("WillowGame.upk", &w)];
    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    for c in [
        "Engine.MaterialInstance",
        "Engine.ToyAbstractSubMI",
        "WillowGame.WeaponTypeDefinition",
        "WillowGame.WillowWeapon",
    ] {
        vm.find_class(c).unwrap();
    }
    register(&mut vm).unwrap();
    let wt_cls = vm.space.classes.by_path("WillowGame.WeaponTypeDefinition").unwrap();
    let wt = ow_vm::interp::instantiate_from_defaults(&mut vm, wt_cls).unwrap();
    let abs_sub = vm.space.classes.by_path("Engine.ToyAbstractSubMI").unwrap();
    let p = vm.space.prop(wt_cls, "MaterialClass").unwrap();
    vm.space.write(wt, ow_object::ids::PropAddr::scalar(p), Value::Class(Some(abs_sub))).unwrap();
    let w_cls = vm.space.classes.by_path("WillowGame.WillowWeapon").unwrap();
    let weapon = ow_vm::interp::instantiate_from_defaults(&mut vm, w_cls).unwrap();
    let data_ty = vm.space.classes.struct_by_path("WillowGame.WillowWeapon.WeaponDefinitionData").unwrap();
    let mut data = vm.space.classes.struct_defaults(data_ty).unwrap();
    let layout = vm.space.classes.struct_layout(data_ty).unwrap();
    let at = layout.field(vm.space.names.find("WeaponTypeDefinition").unwrap()).unwrap().0 as usize;
    data.struct_mut().unwrap().fields[at] = Value::Object(Some(wt));

    let writes_before = vm.space.heap.committed_writes();
    let objs_before = vm.space.heap.handles().len();
    let f = vm.find_function(PATH).unwrap();
    let ret = vm.call(f, None, vec![Value::Object(Some(weapon)), Value::Object(None), data]).unwrap().ret;
    assert_eq!(ret, Value::Object(None));
    assert_eq!(vm.space.heap.committed_writes(), writes_before);
    assert_eq!(vm.space.heap.handles().len(), objs_before);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Ready class whose default object is not built yet is `NotPorted` (the construction would build it, a load).
#[test]
fn a_class_whose_default_is_not_built_is_not_ready() {
    let mut x = fx();
    let weapon = x.weapon;
    x.vm.find_class("Engine.ToyColdMIC").unwrap();
    let t = x.weapon_type(Some("Engine.ToyColdMIC"));
    let class = x.vm.space.classes.by_path("Engine.ToyColdMIC").unwrap();
    assert!(!x.vm.space.heap.handles().into_iter().any(|o| {
        matches!(x.vm.space.heap.get(o).unwrap().origin, Origin::Default { class: c } if c == class)
    }));
    let data = x.data(&[("WeaponTypeDefinition", Some(t))]);
    assert_eq!(
        not_yet(x.same(Some(weapon), None, data)),
        (Missing::NotPorted, class_not_ready("Engine.ToyColdMIC"))
    );
}

/// `NATIVE_NAV_POINTS_AND_WEAPON_MATERIAL_GAPS.md` §3 step 6 & §4.1 step 6:
/// - `MaterialInstanceConstant`: appends/overwrites `VectorParameterValues` in slot & entry order, zeroed GUID;
/// - `MaterialInstanceTimeVarying`: appends `VectorParameterValueOverTime` (`StartTime = -1.0`, `bAutoActivate = true`,
///   `CycleTime = 1.0`, other flags false/0) and updates existing CDO entry RGBA without clobbering timing fields;
/// - Concrete base `MaterialInstance` subclass (`ToyBaseMI`): writes `Parent` unconditionally and skips vector params.
#[test]
fn vector_parameters_applied_for_mic_mitv_and_base() {
    let mut x = fx();
    let weapon = x.weapon;
    let mat = x.export("Engine.Mati_Toy");

    // 1. MIC: two parts in slot order; later slot overwrites same ParameterName; Prefix/Title ignored.
    let wt_mic = x.weapon_type(Some("Engine.ToyMIC"));
    let body = x.part_with(
        "WillowGame.WeaponPartDefinition",
        None,
        &[("p_TestAccentColor", [1.0, 0.0, 0.0, 1.0]), ("p_TestPrimaryTint", [0.1, 0.2, 0.3, 1.0])],
    );
    let elemental = x.part_with(
        "WillowGame.WeaponPartDefinition",
        None,
        &[("p_TestAccentColor", [0.0, 1.0, 0.5, 1.0])],
    );
    let prefix = x.part_with(
        "WillowGame.WeaponNamePartDefinition",
        None,
        &[("p_IgnoredNamePart", [9.0, 9.0, 9.0, 1.0])],
    );
    let data = x.data(&[
        ("WeaponTypeDefinition", Some(wt_mic)),
        ("BodyPartDefinition", Some(body)),
        ("ElementalPartDefinition", Some(elemental)),
        ("PrefixPartDefinition", Some(prefix)),
    ]);
    let Value::Object(Some(mic_inst)) = x.call(Some(weapon), None, data).unwrap() else {
        panic!();
    };
    let Value::Array(vpvs) = x.get(mic_inst, "VectorParameterValues") else {
        panic!();
    };
    assert_eq!(vpvs.len(), 2, "two unique parameters (Prefix ignored, Elemental overwrote Body)");
    assert_eq!(
        ow_attr::eval::field(&x.vm.space, &vpvs[0], "ParameterName").unwrap(),
        &Value::Name(x.vm.space.names.find("p_TestAccentColor").unwrap())
    );
    assert_eq!(rgba_of(&x.vm, &vpvs[0]), [0.0, 1.0, 0.5, 1.0]);
    assert_eq!(
        ow_attr::eval::field(&x.vm.space, &vpvs[1], "ParameterName").unwrap(),
        &Value::Name(x.vm.space.names.find("p_TestPrimaryTint").unwrap())
    );
    assert_eq!(rgba_of(&x.vm, &vpvs[1]), [0.1, 0.2, 0.3, 1.0]);

    // 2. MITV: pre-seed CDO with one entry (custom StartTime=2.5, CycleTime=4.0) to verify update preserves timing,
    //    and append a brand-new parameter to verify native defaults (StartTime=-1.0, bAutoActivate=true, CycleTime=1.0).
    let mitv_cls = x.vm.space.classes.by_path("Engine.ToyMITV").unwrap();
    let mitv_cdo = default_object(&x.vm, mitv_cls).unwrap();
    let vpv_prop = x.vm.space.prop(mitv_cls, "VectorParameterValues").unwrap();
    let PropKind::Array(inner) = x.vm.space.classes.decl(vpv_prop).unwrap().kind.clone() else {
        panic!();
    };
    let PropKind::Struct(tv_ty) = *inner else { panic!() };
    let mut existing = x.vm.space.classes.struct_layout(tv_ty).unwrap().zero().clone();
    let name_id = x.vm.space.names.intern("p_TestPrimaryTint");
    let color = x.linear_color([0.1, 0.2, 0.3, 1.0]);
    {
        let layout = x.vm.space.classes.struct_layout(tv_ty).unwrap();
        let idx = |n: &str| layout.field(x.vm.space.names.find(n).unwrap()).unwrap().0 as usize;
        let s = existing.struct_mut().unwrap();
        s.fields[idx("ParameterName")] = Value::Name(name_id);
        s.fields[idx("StartTime")] = Value::Float(2.5);
        s.fields[idx("CycleTime")] = Value::Float(4.0);
        s.fields[idx("ParameterValue")] = color;
    }
    x.set(mitv_cdo, "VectorParameterValues", Value::array(vec![existing]));

    let wt_mitv = x.weapon_type(Some("Engine.ToyMITV"));
    let body_tv = x.part_with(
        "WillowGame.WeaponPartDefinition",
        None,
        &[("p_TestPrimaryTint", [0.4, 0.5, 0.6, 1.0]), ("p_NewTV", [0.8, 0.7, 0.6, 1.0])],
    );
    let data = x.data(&[
        ("WeaponTypeDefinition", Some(wt_mitv)),
        ("BodyPartDefinition", Some(body_tv)),
    ]);
    let Value::Object(Some(mitv_inst)) = x.call(Some(weapon), None, data).unwrap() else {
        panic!();
    };
    let Value::Array(tv_vpvs) = x.get(mitv_inst, "VectorParameterValues") else {
        panic!();
    };
    assert_eq!(tv_vpvs.len(), 2);
    // Entry 0 (updated existing): RGBA updated, StartTime/CycleTime preserved!
    assert_eq!(rgba_of(&x.vm, &tv_vpvs[0]), [0.4, 0.5, 0.6, 1.0]);
    assert_eq!(ow_attr::eval::field(&x.vm.space, &tv_vpvs[0], "StartTime").unwrap(), &Value::Float(2.5));
    assert_eq!(ow_attr::eval::field(&x.vm.space, &tv_vpvs[0], "CycleTime").unwrap(), &Value::Float(4.0));
    // Entry 1 (fresh append): native defaults applied!
    assert_eq!(rgba_of(&x.vm, &tv_vpvs[1]), [0.8, 0.7, 0.6, 1.0]);
    assert_eq!(ow_attr::eval::field(&x.vm.space, &tv_vpvs[1], "StartTime").unwrap(), &Value::Float(-1.0));
    assert_eq!(ow_attr::eval::field(&x.vm.space, &tv_vpvs[1], "bLoop").unwrap(), &Value::Bool(false));
    assert_eq!(ow_attr::eval::field(&x.vm.space, &tv_vpvs[1], "bAutoActivate").unwrap(), &Value::Bool(true));
    assert_eq!(ow_attr::eval::field(&x.vm.space, &tv_vpvs[1], "CycleTime").unwrap(), &Value::Float(1.0));
    assert_eq!(ow_attr::eval::field(&x.vm.space, &tv_vpvs[1], "bNormalizeTime").unwrap(), &Value::Bool(false));
    assert_eq!(ow_attr::eval::field(&x.vm.space, &tv_vpvs[1], "OffsetTime").unwrap(), &Value::Float(0.0));
    assert_eq!(ow_attr::eval::field(&x.vm.space, &tv_vpvs[1], "bOffsetFromEnd").unwrap(), &Value::Bool(false));

    // 3. Base MaterialInstance concrete subclass (ToyBaseMI): Parent written unconditionally, vector params are a no-op.
    let wt_base = x.weapon_type(Some("Engine.ToyBaseMI"));
    let mat_part = x.part_with("WillowGame.WeaponPartDefinition", Some(mat), &[("p_BaseIgnored", [1.0, 1.0, 1.0, 1.0])]);
    let data = x.data(&[
        ("WeaponTypeDefinition", Some(wt_base)),
        ("MaterialPartDefinition", Some(mat_part)),
    ]);
    let Value::Object(Some(base_inst)) = x.call(Some(weapon), None, data).unwrap() else {
        panic!();
    };
    assert_eq!(x.get(base_inst, "Parent"), Value::Object(Some(mat)));

    // 4. Commit Parent-write rule (§4.2 step 3): when CDO Parent already equals parent (None == None), Constant skips
    //    the redundant Parent write, whereas Base writes Parent unconditionally (1 extra committed write).
    let w_const_before = x.vm.space.heap.committed_writes();
    let data_const_none = x.data(&[("WeaponTypeDefinition", Some(wt_mic))]);
    let _ = x.call(Some(weapon), None, data_const_none).unwrap();
    let const_writes = x.vm.space.heap.committed_writes() - w_const_before;

    let w_base_before = x.vm.space.heap.committed_writes();
    let data_base_none = x.data(&[("WeaponTypeDefinition", Some(wt_base))]);
    let _ = x.call(Some(weapon), None, data_base_none).unwrap();
    let base_writes = x.vm.space.heap.committed_writes() - w_base_before;
    assert_eq!(
        base_writes,
        const_writes + 1,
        "Base always writes Parent even when equal to CDO; Constant skips redundant Parent write"
    );
}

/// Name parts carrying an entry and empty part arrays refuse nothing.
#[test]
fn name_parts_and_empty_arrays_refuse_nothing() {
    let mut x = fx();
    let weapon_type = x.weapon_type(Some("Engine.ToyMIC"));
    let prefix = x.part("WillowGame.WeaponNamePartDefinition", None, true);
    let body = x.part("WillowGame.WeaponPartDefinition", None, false);
    let weapon = x.weapon;
    let data = x.data(&[
        ("WeaponTypeDefinition", Some(weapon_type)),
        ("PrefixPartDefinition", Some(prefix)),
        ("BodyPartDefinition", Some(body)),
    ]);
    let Value::Object(Some(inst)) = x.call(Some(weapon), None, data).unwrap() else {
        panic!();
    };
    let Value::Array(vpvs) = x.get(inst, "VectorParameterValues") else {
        panic!();
    };
    assert!(vpvs.is_empty());
}

/// Lazy Material part or lazy `Material`: `NotPorted` (`NOT_LOADED`), nothing loaded.
#[test]
fn lazy_parts_and_materials_are_not_ported() {
    let mut x = fx();
    let weapon_type = x.weapon_type(Some("Engine.ToyMIC"));
    let weapon = x.weapon;
    let lazy_part = x.handle("Part");
    let data = x.data(&[
        ("WeaponTypeDefinition", Some(weapon_type)),
        ("MaterialPartDefinition", Some(lazy_part)),
    ]);
    assert_eq!(not_yet(x.same(Some(weapon), None, data)), (Missing::NotPorted, NOT_LOADED.to_string()));
    let lazy_mat = x.handle("Mat");
    let part = x.part("WillowGame.WeaponPartDefinition", Some(lazy_mat), false);
    let data = x.data(&[
        ("WeaponTypeDefinition", Some(weapon_type)),
        ("MaterialPartDefinition", Some(part)),
    ]);
    assert_eq!(not_yet(x.same(Some(weapon), None, data)), (Missing::NotPorted, NOT_LOADED.to_string()));
    // Non-resident WeaponTypeDefinition stand-in and undefined-layout stand-in are both NotPorted (NOT_LOADED).
    let wt_cls = x.vm.space.classes.by_path("WillowGame.WeaponTypeDefinition").unwrap();
    let lazy_wt = x
        .vm
        .space
        .alloc_stand_in(wt_cls, "LazyWT", Origin::Resource { package: 0, index: 702 })
        .unwrap();
    let data = x.data(&[("WeaponTypeDefinition", Some(lazy_wt))]);
    assert_eq!(not_yet(x.same(Some(weapon), None, data)), (Missing::NotPorted, NOT_LOADED.to_string()));
    let undef_wt_cls = x.vm.space.classes.declare("WillowGame.ToyUndefinedWT").unwrap();
    let undef_wt = x
        .vm
        .space
        .alloc_stand_in(wt_cls, "UndefWT", Origin::Resource { package: 0, index: 703 })
        .unwrap();
    x.vm.space.heap.get_mut(undef_wt).unwrap().class = undef_wt_cls;
    let data = x.data(&[("WeaponTypeDefinition", Some(undef_wt))]);
    assert_eq!(not_yet(x.same(Some(weapon), None, data)), (Missing::NotPorted, NOT_LOADED.to_string()));
    for o in [lazy_part, lazy_mat] {
        assert!(x.vm.defs.is_unloaded(&x.vm.space, o), "still unloaded");
    }
}

/// `MaterialVectorParameterValues` not an array of `VectorParameterValue`: a script error naming it.
#[test]
fn a_mistyped_vector_parameter_array_is_a_script_error() {
    let mut x = fx_with(ParityMode::Off, true);
    let weapon_type = x.weapon_type(Some("Engine.ToyMIC"));
    let body = x.obj("WillowGame.WeaponPartDefinition");
    let weapon = x.weapon;
    let data = x.data(&[
        ("WeaponTypeDefinition", Some(weapon_type)),
        ("BodyPartDefinition", Some(body)),
    ]);
    let message = script_err(x.same(Some(weapon), None, data));
    assert!(message.contains("MaterialVectorParameterValues"), "{message}");
}

/// `NATIVE_NAV_POINTS_AND_WEAPON_MATERIAL_GAPS.md` §4.1 step 5: `Weapon == None` returns `None` write-free
/// (object allocation refuses a null outer for any non-`Package` class).
#[test]
fn no_weapon_returns_none_write_free() {
    let mut x = fx();
    let weapon_type = x.weapon_type(Some("Engine.ToyMIC"));
    let data = x.data(&[("WeaponTypeDefinition", Some(weapon_type))]);
    assert_eq!(x.same(None, None, data).unwrap(), Value::Object(None));
}

/// `ParityMode::Reference` binds nothing.
#[test]
fn reference_binds_nothing() {
    let x = fx_with(ParityMode::Reference, false);
    assert!(!x.vm.has_native(KEY));
}

/// Direct and inherited skipped properties (`DefStore::is_skipped_or_inherited`) refuse write-free with
/// `NotYet { LayerAbsent("ow-defs") }`, and `fallback_mesh_material` checks ancestry before residency and skips
/// reading `SkeletalMesh` when `Materials[0]` is present.
#[test]
fn skipped_props_and_fallback_mesh_ancestry_order_refuse_write_free() {
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::{Export, PackageBuilder};

    let mut p = PackageBuilder::new_empty();
    let pkg_engine = p.add_import("Core", "Package", 0, "Engine");
    let pkg_willow = p.add_import("Core", "Package", 0, "WillowGame");
    let cls_wtype = p.add_import("Core", "Class", pkg_willow, "WeaponTypeDefinition");
    let cls_mat_part = p.add_import("Core", "Class", pkg_willow, "WeaponPartDefinition");
    let cls_skel_comp = p.add_import("Core", "Class", pkg_engine, "SkeletalMeshComponent");
    let cls_static_comp = p.add_import("Core", "Class", pkg_engine, "StaticMeshComponent");
    let cls_obj = p.add_import("Core", "Class", pkg_engine, "ToyNotMI");
    let none = p.none();

    // Direct + inherited skipped MaterialClass on WeaponTypeDefinition.
    let mut wt_arch_body = 0i32.to_le_bytes().to_vec();
    wt_arch_body.extend(p.tag("MaterialClass", "IntProperty", &[0u8; 8]));
    wt_arch_body.extend_from_slice(&none);
    let wt_arch = p.add_export(cls_wtype, "WT_DirectSkip", wt_arch_body);

    let mut wt_child_body = 0i32.to_le_bytes().to_vec();
    wt_child_body.extend_from_slice(&none);
    let mut wt_child = Export::new(cls_wtype, "WT_InheritedSkip", wt_child_body);
    wt_child.archetype = wt_arch;
    p.add_export_with(wt_child);

    // Direct + inherited skipped MaterialVectorParameterValues on WeaponPartDefinition.
    let mut part_arch_body = 0i32.to_le_bytes().to_vec();
    part_arch_body.extend(p.tag("MaterialVectorParameterValues", "IntProperty", &[0u8; 8]));
    part_arch_body.extend_from_slice(&none);
    let part_arch = p.add_export(cls_mat_part, "Part_DirectSkip", part_arch_body);

    let mut part_child_body = 0i32.to_le_bytes().to_vec();
    part_child_body.extend_from_slice(&none);
    let mut part_child = Export::new(cls_mat_part, "Part_InheritedSkip", part_child_body);
    part_child.archetype = part_arch;
    p.add_export_with(part_child);

    // SkeletalMeshComponent with skipped SkeletalMesh (to verify Materials[0] wins without reading SkeletalMesh).
    let mut skel_skip_body = 0i32.to_le_bytes().to_vec();
    skel_skip_body.extend(p.tag("SkeletalMesh", "IntProperty", &[0u8; 8]));
    skel_skip_body.extend_from_slice(&none);
    p.add_export(cls_skel_comp, "Skel_SkippedMesh", skel_skip_body);

    // Unloaded non-skeletal StaticMeshComponent and non-MeshComponent Object handles.
    let mut empty_body = 0i32.to_le_bytes().to_vec();
    empty_body.extend_from_slice(&none);
    p.add_export(cls_static_comp, "LazyStaticMesh", empty_body.clone());
    p.add_export(cls_obj, "LazyNonMesh", empty_body);
    let extra = p.build();

    let dir = std::env::temp_dir().join(format!("ow-inv-wmat-skip-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let defs = DefStore::from_synthetic(
        &dir,
        &[
            ("Engine.upk", engine().as_slice()),
            ("WillowGame.upk", willow(false).as_slice()),
            ("GD_SkipWMat.upk", extra.as_slice()),
        ],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    for c in [
        "Engine.MaterialInterface",
        "Engine.MaterialInstance",
        "Engine.MaterialInstanceConstant",
        "Engine.ToyMIC",
        "Engine.ToyNotMI",
        "Engine.MeshComponent",
        "Engine.SkeletalMesh",
        "Engine.SkeletalMeshComponent",
        "Engine.ToySubSkeletalMeshComponent",
        "Engine.StaticMeshComponent",
        "WillowGame.WeaponTypeDefinition",
        "WillowGame.WeaponPartDefinition",
        "WillowGame.WillowWeapon",
    ] {
        vm.find_class(c).unwrap();
    }
    vm.defs.class_default(&mut vm.space, "Engine.ToyMIC").unwrap();
    register(&mut vm).unwrap();

    let find = |vm: &mut Vm, path: &str| {
        vm.defs
            .find(&mut vm.space, &ow_core::ObjectPath::parse(path).unwrap())
            .unwrap()
            .unwrap()
    };
    let load = |vm: &mut Vm, path: &str| {
        let h = find(vm, path);
        vm.defs.load(&mut vm.space, h).unwrap()
    };

    let wt_direct = load(&mut vm, "GD_SkipWMat.WT_DirectSkip");
    let wt_inherited = load(&mut vm, "GD_SkipWMat.WT_InheritedSkip");
    let part_direct = load(&mut vm, "GD_SkipWMat.Part_DirectSkip");
    let part_inherited = load(&mut vm, "GD_SkipWMat.Part_InheritedSkip");
    let skel_skip = load(&mut vm, "GD_SkipWMat.Skel_SkippedMesh");
    let static_cls = vm.find_class("Engine.StaticMeshComponent").unwrap();
    let lazy_static = vm
        .space
        .alloc_stand_in(static_cls, "LazyStaticMesh", Origin::Resource { package: 0, index: 901 })
        .unwrap();
    let wt_cls = vm.find_class("WillowGame.WeaponTypeDefinition").unwrap();
    let lazy_obj = vm
        .space
        .alloc_stand_in(wt_cls, "LazyNonMesh", Origin::Resource { package: 0, index: 902 })
        .unwrap();
    assert!(resident(&vm, lazy_static).is_err(), "precondition: lazy_static is non-resident");
    assert!(resident(&vm, lazy_obj).is_err(), "precondition: lazy_obj is non-resident");

    let w_cls = vm.find_class("WillowGame.WillowWeapon").unwrap();
    let weapon = vm.space.alloc(w_cls, "Gun", None, Origin::Runtime).unwrap();
    let good_wt = vm.space.alloc(wt_cls, "GoodWT", None, Origin::Runtime).unwrap();
    let mic_cls = vm.find_class("Engine.ToyMIC").unwrap();
    let p_mc = vm.space.prop(wt_cls, "MaterialClass").unwrap();
    vm.space.write(good_wt, PropAddr::scalar(p_mc), Value::Class(Some(mic_cls))).unwrap();
    let mat_cls = vm.find_class("Engine.MaterialInterface").unwrap();
    let mat0 = vm.space.alloc(mat_cls, "Mat0", None, Origin::Runtime).unwrap();

    let wdd_ty = vm.space.classes.struct_by_path("WillowGame.WillowWeapon.WeaponDefinitionData").unwrap();
    let make_data = |vm: &Vm, pairs: &[(&str, Option<ObjRef>)]| {
        let mut v = vm.space.classes.struct_layout(wdd_ty).unwrap().zero().clone();
        let layout = vm.space.classes.struct_layout(wdd_ty).unwrap();
        let s = v.struct_mut().unwrap();
        for (name, obj) in pairs {
            let id = vm.space.names.find(name).unwrap();
            let (idx, _) = layout.field(id).unwrap();
            s.fields[idx as usize] = Value::Object(*obj);
        }
        v
    };
    let call_fn = vm.find_method(w_cls, "BuildWeaponMaterial", None).unwrap().unwrap();

    // 1. Direct + inherited skipped MaterialClass refuse write-free with NotYet { LayerAbsent("ow-defs") }.
    for (label, wt) in [("direct", wt_direct), ("inherited", wt_inherited)] {
        let m0 = marks(&vm);
        let data = make_data(&vm, &[("WeaponTypeDefinition", Some(wt))]);
        let err = vm
            .call(call_fn, Some(weapon), vec![Value::Object(Some(weapon)), Value::Object(None), data])
            .unwrap_err();
        assert!(
            matches!(err, VmError::NotYet(ref n) if matches!(n.missing, Missing::LayerAbsent("ow-defs")) && !ow_core::notyet::is_partial_writes(&n.what)),
            "{label} skipped MaterialClass: {err:?}"
        );
        assert_eq!(marks(&vm), m0);
    }

    // 2. Direct + inherited skipped MaterialVectorParameterValues refuse write-free with NotYet { LayerAbsent("ow-defs") }.
    for (label, part) in [("direct", part_direct), ("inherited", part_inherited)] {
        let m0 = marks(&vm);
        let data = make_data(&vm, &[("WeaponTypeDefinition", Some(good_wt)), ("BodyPartDefinition", Some(part))]);
        let err = vm
            .call(call_fn, Some(weapon), vec![Value::Object(Some(weapon)), Value::Object(None), data])
            .unwrap_err();
        assert!(
            matches!(err, VmError::NotYet(ref n) if matches!(n.missing, Missing::LayerAbsent("ow-defs")) && !ow_core::notyet::is_partial_writes(&n.what)),
            "{label} skipped MaterialVectorParameterValues: {err:?}"
        );
        assert_eq!(marks(&vm), m0);
    }

    // 3. FallbackMeshComp ancestry before residency: non-resident StaticMeshComponent -> NON_SKELETAL_MESH;
    //    non-resident non-MeshComponent -> VmError::Script (neither loads the handle).
    let m0 = marks(&vm);
    let data = make_data(&vm, &[("WeaponTypeDefinition", Some(good_wt))]);
    let err = vm
        .call(call_fn, Some(weapon), vec![Value::Object(Some(weapon)), Value::Object(Some(lazy_static)), data])
        .unwrap_err();
    assert_eq!(not_yet(Err(err)), (Missing::NotPorted, NON_SKELETAL_MESH.to_string()));
    assert_eq!(marks(&vm), m0);

    let data = make_data(&vm, &[("WeaponTypeDefinition", Some(good_wt))]);
    let err = vm
        .call(call_fn, Some(weapon), vec![Value::Object(Some(weapon)), Value::Object(Some(lazy_obj)), data])
        .unwrap_err();
    assert!(script_err(Err(err)).contains("MeshComponent"));
    assert_eq!(marks(&vm), m0);

    // 4. SkeletalMeshComponent with Materials[0] set succeeds without touching skipped SkeletalMesh;
    //    clearing Materials[0] hits the skipped SkeletalMesh guard (LayerAbsent("ow-defs")).
    let skel_cls = vm.find_class("Engine.SkeletalMeshComponent").unwrap();
    let p_mats = vm.space.prop(skel_cls, "Materials").unwrap();
    vm.space
        .write(skel_skip, PropAddr::scalar(p_mats), Value::array(vec![Value::Object(Some(mat0))]))
        .unwrap();
    let data = make_data(&vm, &[("WeaponTypeDefinition", Some(good_wt))]);
    let Value::Object(Some(inst)) = vm
        .call(call_fn, Some(weapon), vec![Value::Object(Some(weapon)), Value::Object(Some(skel_skip)), data])
        .unwrap()
        .ret
    else {
        panic!("expected ToyMIC instance");
    };
    let p_parent = vm.space.prop(mic_cls, "Parent").unwrap();
    assert_eq!(vm.space.read(inst, PropAddr::scalar(p_parent)).unwrap(), &Value::Object(Some(mat0)));

    vm.space.write(skel_skip, PropAddr::scalar(p_mats), Value::array(vec![])).unwrap();
    let m0 = marks(&vm);
    let data = make_data(&vm, &[("WeaponTypeDefinition", Some(good_wt))]);
    let err = vm
        .call(call_fn, Some(weapon), vec![Value::Object(Some(weapon)), Value::Object(Some(skel_skip)), data])
        .unwrap_err();
    assert!(
        matches!(err, VmError::NotYet(ref n) if matches!(n.missing, Missing::LayerAbsent("ow-defs")) && !ow_core::notyet::is_partial_writes(&n.what)),
        "empty Materials[0] must refuse skipped SkeletalMesh: {err:?}"
    );
    assert_eq!(marks(&vm), m0);

    let _ = std::fs::remove_dir_all(&dir);
}
