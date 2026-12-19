//! Owner: lane H2-SCENE. Tests of the scene loader on invented packages (AGENTS.md rule 9): every name, value and
//! file below is made up for the test. The two installed-game drivers use `ow-host`'s install, material and
//! lighting modules, so they stay in `ow-host` (`scene_install_tests.rs`; lane LINK-2-HEADLESS-MOVER).

use super::*;
use ow_core::ParityMode;
use ow_defs::identity::IdentityPolicy;
use std::path::Path;

// ------------------------------------------------------------------------------------------ synthetic packages

use ow_package::testkit::reflect::Declarations;
use ow_package::testkit::{Export, PackageBuilder, ints, words};

fn f32s(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// `Core.upk`: `Object` with the native structs `Vector` and `Rotator`, `Component`, and `Package`.
fn core() -> Vec<u8> {
    let mut d = Declarations::new(&["Float", "Int"]);
    let object = d.cls("Object", 0);
    d.default_object(object, "Object");
    let vector = d.struct_in(object, "Vector", 0, None);
    for f in ["Z", "Y", "X"] {
        d.prop("Float", vector, f, 0);
    }
    let rotator = d.struct_in(object, "Rotator", 0, None);
    for f in ["Roll", "Yaw", "Pitch"] {
        d.prop("Int", rotator, f, 0);
    }
    let component = d.cls("Component", object);
    d.default_object(component, "Component");
    let package = d.cls("Package", object);
    d.default_object(package, "Package");
    d.build()
}

/// `Engine.upk`: the classes the scene reads, each with the properties it reads, and their defaults (`DrawScale` 1
/// and `DrawScale3D` (1, 1, 1) on `Actor`; `Scale` 1 and `Scale3D` (1, 1, 1) on `PrimitiveComponent`). Like the
/// installed `Engine.upk`, it exports no `StaticMesh` class.
fn engine() -> Vec<u8> {
    let mut d = Declarations::new(&["Bool", "Float", "Struct", "Object", "Array", "Name"]);
    let core = d.p.add_import("Core", "Package", 0, "Core");
    let object = d.p.add_import("Core", "Class", core, "Object");
    let component = d.p.add_import("Core", "Class", core, "Component");
    let vector = d.p.add_import("Core", "ScriptStruct", object, "Vector");
    let rotator = d.p.add_import("Core", "ScriptStruct", object, "Rotator");
    let one = f32s(&[1.0, 1.0, 1.0]);

    let actor = d.cls("Actor", object);
    d.prop("Struct", actor, "Location", vector);
    d.prop("Struct", actor, "Rotation", rotator);
    d.prop("Float", actor, "DrawScale", 0);
    d.prop("Struct", actor, "DrawScale3D", vector);
    d.prop("Bool", actor, "bHidden", 0);
    let mut cdo = ints(&[0]);
    cdo.extend(d.p.float_tag("DrawScale", 1.0));
    cdo.extend(d.p.struct_tag("DrawScale3D", "Vector", &one));
    cdo.extend_from_slice(&d.none);
    d.p.add_export(actor, "Default__Actor", cdo);

    let actor_component = d.cls("ActorComponent", component);
    d.default_object(actor_component, "ActorComponent");
    let primitive = d.cls("PrimitiveComponent", actor_component);
    for flag in DUPLICATE_FLAGS {
        d.prop("Bool", primitive, flag, 0);
    }
    d.prop("Struct", primitive, "Translation", vector);
    d.prop("Struct", primitive, "Rotation", rotator);
    d.prop("Float", primitive, "Scale", 0);
    d.prop("Struct", primitive, "Scale3D", vector);
    let mut cdo = ints(&[0]);
    cdo.extend(d.p.float_tag("Scale", 1.0));
    cdo.extend(d.p.struct_tag("Scale3D", "Vector", &one));
    cdo.extend_from_slice(&d.none);
    d.p.add_export(primitive, "Default__PrimitiveComponent", cdo);

    let mesh_component = d.cls("StaticMeshComponent", primitive);
    // Typed as a Core.Object reference here; the scene reads the reference from the tags anyway.
    d.prop("Object", mesh_component, "StaticMesh", object);
    d.array_of(mesh_component, "Materials", "Object", object);
    d.default_object(mesh_component, "StaticMeshComponent");

    let collection = d.cls("StaticMeshCollectionActor", actor);
    d.array_of(collection, "StaticMeshComponents", "Object", mesh_component);
    d.default_object(collection, "StaticMeshCollectionActor");
    let light = d.cls("LightComponent", actor_component);
    d.default_object(light, "LightComponent");
    let point = d.cls("PointLightComponent", light);
    d.default_object(point, "PointLightComponent");
    let streaming = d.cls("LevelStreaming", object);
    d.prop("Name", streaming, "PackageName", 0);
    d.default_object(streaming, "LevelStreaming");
    let kismet = d.cls("LevelStreamingKismet", streaming);
    d.default_object(kismet, "LevelStreamingKismet");
    for (name, super_ref) in [
        ("StaticMeshActor", actor),
        ("InterpActor", actor),
        ("Emitter", actor),
        ("PlayerStart", actor),
        ("Terrain", actor),
        ("StaticLightCollectionActor", actor),
        ("TerrainComponent", primitive),
        ("ModelComponent", primitive),
        ("Level", object),
        ("World", object),
    ] {
        let class = d.cls(name, super_ref);
        d.default_object(class, name);
    }
    let texture = d.cls("Texture", object);
    d.default_object(texture, "Texture");
    let texture2d = d.cls("Texture2D", texture);
    d.default_object(texture2d, "Texture2D");
    let cube = d.cls("TextureCube", texture);
    d.default_object(cube, "TextureCube");

    let interface = d.cls("MaterialInterface", object);
    d.default_object(interface, "MaterialInterface");
    let material = d.cls("Material", interface);
    d.array_of(material, "Expressions", "Object", object);
    d.default_object(material, "Material");
    let instance = d.cls("MaterialInstance", interface);
    d.prop("Object", instance, "Parent", interface);
    let parameter = d.struct_in(instance, "TextureParameterValue", 0, None);
    d.prop("Object", parameter, "ParameterValue", texture);
    d.prop("Name", parameter, "ParameterName", 0);
    d.array_of(instance, "TextureParameterValues", "Struct", parameter);
    d.default_object(instance, "MaterialInstance");
    let constant = d.cls("MaterialInstanceConstant", instance);
    d.default_object(constant, "MaterialInstanceConstant");
    let expression = d.cls("MaterialExpression", object);
    d.default_object(expression, "MaterialExpression");
    let sample = d.cls("MaterialExpressionTextureSample", expression);
    d.prop("Object", sample, "Texture", texture);
    d.default_object(sample, "MaterialExpressionTextureSample");
    d.build()
}

/// `WillowGame.upk`: the two game owner classes the tests use.
fn willow_game() -> Vec<u8> {
    let mut d = Declarations::new(&[]);
    let engine = d.p.add_import("Core", "Package", 0, "Engine");
    let actor = d.p.add_import("Core", "Class", engine, "Actor");
    for name in ["WillowInteractiveObject", "WillowMissionPickupSpawner"] {
        let class = d.cls(name, actor);
        d.default_object(class, name);
    }
    d.build()
}

/// A map package's class imports, by class name.
struct Classes {
    refs: Vec<(&'static str, i32)>,
}

impl Classes {
    fn new(p: &mut PackageBuilder) -> Self {
        let core = p.add_import("Core", "Package", 0, "Core");
        let engine = p.add_import("Core", "Package", 0, "Engine");
        let willow = p.add_import("Core", "Package", 0, "WillowGame");
        let mut refs = vec![("Package", p.add_import("Core", "Class", core, "Package"))];
        for name in [
            "World",
            "Level",
            "StaticMeshActor",
            "StaticMeshComponent",
            "StaticMeshCollectionActor",
            "Emitter",
            "PlayerStart",
            "PointLightComponent",
            "Terrain",
            "TerrainComponent",
            "Model",
            "LevelStreamingKismet",
            "StaticMesh",
            "Material",
            "MaterialInstanceConstant",
            "MaterialExpressionTextureSample",
            "Texture2D",
            "TextureCube",
        ] {
            refs.push((name, p.add_import("Core", "Class", engine, name)));
        }
        for name in ["WillowInteractiveObject", "WillowMissionPickupSpawner"] {
            refs.push((name, p.add_import("Core", "Class", willow, name)));
        }
        Classes { refs }
    }

    fn get(&self, name: &str) -> i32 {
        self.refs
            .iter()
            .find(|(n, _)| *n == name)
            .map(|&(_, r)| r)
            .unwrap_or_else(|| panic!("no class import {name}"))
    }
}

/// `prefix` zero bytes, the tags, then `None`.
fn payload(p: &mut PackageBuilder, prefix: usize, tags: &[Vec<u8>]) -> Vec<u8> {
    let mut out = vec![0u8; prefix];
    for t in tags {
        out.extend_from_slice(t);
    }
    out.extend_from_slice(&p.none());
    out
}

fn add(p: &mut PackageBuilder, class: i32, name: &str, outer: i32, payload: Vec<u8>) -> i32 {
    let mut export = Export::new(class, name, payload);
    export.outer = outer;
    p.add_export_with(export)
}

/// A static mesh with one LOD: 3 vertices, one section of one triangle using material `material` (the shape of
/// `ow-assets`' own mesh fixture, invented values).
fn mesh_payload(p: &mut PackageBuilder, material: i32) -> Vec<u8> {
    let mut native = vec![0u8; 28 + 4 + 24];
    native.extend(words(&[6, 0, 8, 0, 18, 0, 0, 0, 1]));
    native.extend(words(&[0, 0, 0, 0, 1]));
    native.extend(material.to_le_bytes());
    native.extend(words(&[0, 0, 1, 0, 1, 0, 2, 0, 0]));
    native.push(0);
    native.extend(words(&[12, 3, 12, 3]));
    native.extend(f32s(&[0.0, 0.0, 0.0, 100.0, 0.0, 0.0, 0.0, 100.0, 0.0]));
    native.extend(words(&[1, 16, 3, 1, 16, 3]));
    for (u, v) in [(0.0f32, 0.0f32), (1.0, 0.0), (0.0, 1.0)] {
        native.extend([255, 128, 128, 255, 128, 128, 255, 255]);
        native.extend(f32s(&[u, v]));
    }
    native.extend(words(&[0, 0]));
    native.extend(words(&[3, 2, 3]));
    for i in [0u16, 1, 2] {
        native.extend(i.to_le_bytes());
    }
    let mut out = ints(&[0]);
    out.extend(p.none());
    out.extend(native);
    out
}

/// A PF_G8 texture of 4 x 4 pixels with one inline mip (the record shape of `ow-assets`' texture fixture).
fn texture_payload(p: &mut PackageBuilder, shade: u8) -> Vec<u8> {
    let mut out = ints(&[0]);
    let detail = p.fname("EPixelFormat", 0);
    let value = p.fname("PF_G8", 0);
    out.extend(p.tag_detail("Format", "ByteProperty", &detail, &value));
    out.extend(p.none());
    out.extend(vec![0u8; 16]);
    out.extend(words(&[1, 0, 16, 16, 0]));
    out.extend([shade; 16]);
    out.extend(words(&[4, 4]));
    out
}

fn vector_tag(p: &mut PackageBuilder, name: &str, v: [f32; 3]) -> Vec<u8> {
    p.struct_tag(name, "Vector", &f32s(&v))
}

fn rotator_tag(p: &mut PackageBuilder, name: &str, r: [i32; 3]) -> Vec<u8> {
    p.struct_tag(name, "Rotator", &ints(&r))
}

/// One collection tail row: an affine matrix with translation `at`, Scale3D `scale3d`, scale 1, flags 0.
fn tail_row(at: [f32; 3], scale3d: [f32; 3]) -> Vec<u8> {
    let mut row = f32s(&[
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, at[0], at[1], at[2], 1.0,
    ]);
    row.extend(f32s(&scale3d));
    row.extend(f32s(&[1.0]));
    row.extend(ints(&[0]));
    row
}

/// `Test_P.upk`, export by export (the numbers the tests use):
/// 1 `TheWorld`, 2 `PersistentLevel`; 3 `StaticMeshActor_0` at (10, 20, 30), yaw 16384, `DrawScale` 2, holding
/// 4 `StaticMeshComponent_0` (mesh `Meshes.Box`, translation (1, 2, 3), material override `Mati_Red`),
/// 5 `StaticMeshComponent_1` (`HiddenGame`), 6 `StaticMeshComponent_2` (mesh `Missing.Meshes.Gone`, which no file
/// holds) and 7 `StaticMeshComponent_3` (no mesh); 8 `StaticMeshActor_1` (`bHidden`) holding 9
/// `StaticMeshComponent_4`; 10 `StaticMeshCollectionActor_0` listing 11 (own `Scale3D` 0.5) and 12 (the tail's 2);
/// 13 `Emitter_0` holding 14; 15 `WillowInteractiveObject_0` holding two identical components 16 and 17; 18
/// `WillowMissionPickupSpawner_0` whose `PreviewMesh` is 19; 20 `PlayerStart_0`; 21 `PointLightComponent_0`; 22
/// `Terrain_0` with 23 `TerrainComponent_0`; 24 `Model_0`; 25 `LevelStreamingKismet_0` naming `Test_Sub`; then the
/// assets: 26 `Meshes`, 27 `Meshes.Box`, 28 `Materials`, 29 `Mati_Red` (parent `Mat_Base`, textures `Tex_Red` and
/// `Cube_Sky`), 30 `Mat_Base` with expression 31 (texture `Tex_Base`), 32 `Tex_Red`, 33 `Tex_Base`, 34 `Cube_Sky`.
/// `variant.tail` spoils collection 10's tail; `variant.extras` appends the exports of [`extras`].
fn test_p(variant: Variant) -> Vec<u8> {
    let mut p = PackageBuilder::new_empty();
    let c = Classes::new(&mut p);
    let gone_package = p.add_import("Core", "Package", 0, "Missing");
    let gone_group = p.add_import("Core", "Package", gone_package, "Meshes");
    let gone = p.add_import("Engine", "StaticMesh", gone_group, "Gone");
    let (box_mesh, mati_red, mat_base, tex_red, tex_base, cube) = (27, 29, 30, 32, 33, 34);
    let mesh_component = c.get("StaticMeshComponent");

    let world = payload(&mut p, 4, &[]);
    assert_eq!(add(&mut p, c.get("World"), "TheWorld", 0, world), 1);
    let level = payload(&mut p, 4, &[]);
    assert_eq!(add(&mut p, c.get("Level"), "PersistentLevel", 1, level), 2);

    let tags = [
        vector_tag(&mut p, "Location", [10.0, 20.0, 30.0]),
        rotator_tag(&mut p, "Rotation", [0, 16384, 0]),
        p.float_tag("DrawScale", 2.0),
    ];
    let actor = payload(&mut p, 26, &tags);
    assert_eq!(
        add(
            &mut p,
            c.get("StaticMeshActor"),
            "StaticMeshActor_0",
            2,
            actor
        ),
        3
    );
    let tags = [
        p.object_tag("StaticMesh", box_mesh),
        vector_tag(&mut p, "Translation", [1.0, 2.0, 3.0]),
        p.array_tag("Materials", 1, &ints(&[mati_red])),
    ];
    let comp = payload(&mut p, 8, &tags);
    assert_eq!(
        add(&mut p, mesh_component, "StaticMeshComponent_0", 3, comp),
        4
    );
    let tags = [
        p.object_tag("StaticMesh", box_mesh),
        p.bool_tag("HiddenGame", true),
    ];
    let comp = payload(&mut p, 8, &tags);
    assert_eq!(
        add(&mut p, mesh_component, "StaticMeshComponent_1", 3, comp),
        5
    );
    let tags = [p.object_tag("StaticMesh", gone)];
    let comp = payload(&mut p, 8, &tags);
    assert_eq!(
        add(&mut p, mesh_component, "StaticMeshComponent_2", 3, comp),
        6
    );
    let comp = payload(&mut p, 8, &[]);
    assert_eq!(
        add(&mut p, mesh_component, "StaticMeshComponent_3", 3, comp),
        7
    );

    let tags = [p.bool_tag("bHidden", true)];
    let actor = payload(&mut p, 26, &tags);
    assert_eq!(
        add(
            &mut p,
            c.get("StaticMeshActor"),
            "StaticMeshActor_1",
            2,
            actor
        ),
        8
    );
    let tags = [p.object_tag("StaticMesh", box_mesh)];
    let comp = payload(&mut p, 8, &tags);
    assert_eq!(
        add(&mut p, mesh_component, "StaticMeshComponent_4", 8, comp),
        9
    );

    let tags = [p.array_tag("StaticMeshComponents", 2, &ints(&[11, 12]))];
    let mut collection = payload(&mut p, 4, &tags);
    let row0 = collection.len();
    collection.extend(tail_row([500.0, 0.0, 0.0], [0.5, 0.5, 0.5]));
    collection.extend(tail_row([600.0, 0.0, 0.0], [2.0, 2.0, 2.0]));
    match variant.tail {
        Tail::Good => {}
        Tail::Short => collection.truncate(collection.len() - 4),
        // The first row's Scale3D.X, then its matrix[3] (the affine column).
        Tail::NonFinite => {
            collection[row0 + 64..row0 + 68].copy_from_slice(&f32::NAN.to_le_bytes())
        }
        Tail::NonAffine => collection[row0 + 12..row0 + 16].copy_from_slice(&0.5f32.to_le_bytes()),
    }
    let class = c.get("StaticMeshCollectionActor");
    assert_eq!(
        add(&mut p, class, "StaticMeshCollectionActor_0", 2, collection),
        10
    );
    let tags = [
        p.object_tag("StaticMesh", box_mesh),
        vector_tag(&mut p, "Scale3D", [0.5, 0.5, 0.5]),
    ];
    let comp = payload(&mut p, 8, &tags);
    assert_eq!(
        add(&mut p, mesh_component, "StaticMeshComponent_5", 10, comp),
        11
    );
    let tags = [p.object_tag("StaticMesh", box_mesh)];
    let comp = payload(&mut p, 8, &tags);
    assert_eq!(
        add(&mut p, mesh_component, "StaticMeshComponent_6", 10, comp),
        12
    );

    let emitter = payload(&mut p, 26, &[]);
    assert_eq!(add(&mut p, c.get("Emitter"), "Emitter_0", 2, emitter), 13);
    let tags = [p.object_tag("StaticMesh", box_mesh)];
    let comp = payload(&mut p, 8, &tags);
    assert_eq!(
        add(&mut p, mesh_component, "StaticMeshComponent_7", 13, comp),
        14
    );

    let io = payload(&mut p, 26, &[]);
    let class = c.get("WillowInteractiveObject");
    assert_eq!(add(&mut p, class, "WillowInteractiveObject_0", 2, io), 15);
    for (name, index) in [("StaticMeshComponent_8", 16), ("StaticMeshComponent_9", 17)] {
        let tags = [p.object_tag("StaticMesh", box_mesh)];
        let comp = payload(&mut p, 8, &tags);
        assert_eq!(add(&mut p, mesh_component, name, 15, comp), index);
    }
    let tags = [p.object_tag("PreviewMesh", 19)];
    let spawner = payload(&mut p, 26, &tags);
    let class = c.get("WillowMissionPickupSpawner");
    assert_eq!(
        add(&mut p, class, "WillowMissionPickupSpawner_0", 2, spawner),
        18
    );
    let tags = [p.object_tag("StaticMesh", box_mesh)];
    let comp = payload(&mut p, 8, &tags);
    assert_eq!(
        add(&mut p, mesh_component, "StaticMeshComponent_10", 18, comp),
        19
    );

    let tags = [
        vector_tag(&mut p, "Location", [100.0, 200.0, 300.0]),
        rotator_tag(&mut p, "Rotation", [0, 8192, 0]),
    ];
    let start = payload(&mut p, 26, &tags);
    assert_eq!(
        add(&mut p, c.get("PlayerStart"), "PlayerStart_0", 2, start),
        20
    );
    let light = payload(&mut p, 8, &[]);
    let class = c.get("PointLightComponent");
    assert_eq!(add(&mut p, class, "PointLightComponent_0", 2, light), 21);
    let terrain = payload(&mut p, 26, &[]);
    assert_eq!(add(&mut p, c.get("Terrain"), "Terrain_0", 2, terrain), 22);
    let part = payload(&mut p, 8, &[]);
    let class = c.get("TerrainComponent");
    assert_eq!(add(&mut p, class, "TerrainComponent_0", 22, part), 23);
    let model = payload(&mut p, 4, &[]);
    assert_eq!(add(&mut p, c.get("Model"), "Model_0", 2, model), 24);
    let tags = [p.name_tag("PackageName", "Test_Sub")];
    let streaming = payload(&mut p, 4, &tags);
    let class = c.get("LevelStreamingKismet");
    assert_eq!(
        add(&mut p, class, "LevelStreamingKismet_0", 1, streaming),
        25
    );

    let group = payload(&mut p, 4, &[]);
    assert_eq!(add(&mut p, c.get("Package"), "Meshes", 0, group), 26);
    let mesh = mesh_payload(&mut p, mat_base);
    assert_eq!(add(&mut p, c.get("StaticMesh"), "Box", 26, mesh), box_mesh);
    let group = payload(&mut p, 4, &[]);
    assert_eq!(add(&mut p, c.get("Package"), "Materials", 0, group), 28);
    let mut parameters = p.name_tag("ParameterName", "Diffuse");
    parameters.extend(p.object_tag("ParameterValue", tex_red));
    parameters.extend(p.none());
    parameters.extend(p.name_tag("ParameterName", "Sky"));
    parameters.extend(p.object_tag("ParameterValue", cube));
    parameters.extend(p.none());
    let tags = [
        p.object_tag("Parent", mat_base),
        p.array_tag("TextureParameterValues", 2, &parameters),
    ];
    let instance = payload(&mut p, 4, &tags);
    let class = c.get("MaterialInstanceConstant");
    assert_eq!(add(&mut p, class, "Mati_Red", 28, instance), mati_red);
    let tags = [p.array_tag("Expressions", 1, &ints(&[31]))];
    let base = payload(&mut p, 4, &tags);
    assert_eq!(
        add(&mut p, c.get("Material"), "Mat_Base", 28, base),
        mat_base
    );
    let tags = [p.object_tag("Texture", tex_base)];
    let sample = payload(&mut p, 4, &tags);
    let class = c.get("MaterialExpressionTextureSample");
    assert_eq!(
        add(
            &mut p,
            class,
            "MaterialExpressionTextureSample_0",
            30,
            sample
        ),
        31
    );
    let red = texture_payload(&mut p, 200);
    assert_eq!(add(&mut p, c.get("Texture2D"), "Tex_Red", 28, red), tex_red);
    let base = texture_payload(&mut p, 50);
    assert_eq!(
        add(&mut p, c.get("Texture2D"), "Tex_Base", 28, base),
        tex_base
    );
    let sky = payload(&mut p, 4, &[]);
    assert_eq!(add(&mut p, c.get("TextureCube"), "Cube_Sky", 28, sky), cube);
    if variant.extras {
        extras(&mut p, &c, box_mesh);
    }
    p.build()
}

/// How collection 10's tail is spoilt.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
enum Tail {
    #[default]
    Good,
    /// 4 bytes short.
    Short,
    /// A NaN in the first row.
    NonFinite,
    /// A non-zero affine column in the first row.
    NonAffine,
}

/// Which `Test_P` to build.
#[derive(Debug, Clone, Copy, Default)]
struct Variant {
    tail: Tail,
    extras: bool,
}

/// The exports after 34 (invented values): 35 `StaticMeshCollectionActor_1` (`bHidden`) listing 36, a null entry
/// and 11 (which collection 10 lists already); 36 `StaticMeshComponent_11`; 37 `WillowMissionPickupSpawner_1`
/// whose `PreviewMesh` is 4, not its own 38; 39 `StaticMeshComponent_13` of actor 3, with a payload shorter than a
/// component's prefix; 40 `WillowInteractiveObject_1` holding 41 and 42, which differ only in `CastShadow`.
fn extras(p: &mut PackageBuilder, c: &Classes, box_mesh: i32) {
    let mesh_component = c.get("StaticMeshComponent");
    let tags = [
        p.bool_tag("bHidden", true),
        p.array_tag("StaticMeshComponents", 3, &ints(&[36, 0, 11])),
    ];
    let mut collection = payload(p, 4, &tags);
    collection.extend(tail_row([700.0, 0.0, 0.0], [1.0, 1.0, 1.0]));
    collection.extend(tail_row([800.0, 0.0, 0.0], [1.0, 1.0, 1.0]));
    collection.extend(tail_row([900.0, 0.0, 0.0], [1.0, 1.0, 1.0]));
    let class = c.get("StaticMeshCollectionActor");
    assert_eq!(
        add(p, class, "StaticMeshCollectionActor_1", 2, collection),
        35
    );
    let tags = [p.object_tag("StaticMesh", box_mesh)];
    let comp = payload(p, 8, &tags);
    assert_eq!(
        add(p, mesh_component, "StaticMeshComponent_11", 35, comp),
        36
    );

    let tags = [p.object_tag("PreviewMesh", 4)];
    let spawner = payload(p, 26, &tags);
    let class = c.get("WillowMissionPickupSpawner");
    assert_eq!(
        add(p, class, "WillowMissionPickupSpawner_1", 2, spawner),
        37
    );
    let tags = [p.object_tag("StaticMesh", box_mesh)];
    let comp = payload(p, 8, &tags);
    assert_eq!(
        add(p, mesh_component, "StaticMeshComponent_12", 37, comp),
        38
    );

    assert_eq!(
        add(p, mesh_component, "StaticMeshComponent_13", 3, ints(&[0])),
        39
    );

    let io = payload(p, 26, &[]);
    let class = c.get("WillowInteractiveObject");
    assert_eq!(add(p, class, "WillowInteractiveObject_1", 2, io), 40);
    let tags = [p.object_tag("StaticMesh", box_mesh)];
    let comp = payload(p, 8, &tags);
    assert_eq!(
        add(p, mesh_component, "StaticMeshComponent_14", 40, comp),
        41
    );
    let tags = [
        p.object_tag("StaticMesh", box_mesh),
        p.bool_tag("CastShadow", true),
    ];
    let comp = payload(p, 8, &tags);
    assert_eq!(
        add(p, mesh_component, "StaticMeshComponent_15", 40, comp),
        42
    );
}

/// `Test_Sub.upk`: `StaticMeshActor_0` holding `StaticMeshComponent_0` (export 4), whose mesh is an import of
/// `Meshes.Box`, which `Test_P` exports.
fn test_sub() -> Vec<u8> {
    let mut p = PackageBuilder::new_empty();
    let c = Classes::new(&mut p);
    let group = p.add_import("Core", "Package", 0, "Meshes");
    let mesh = p.add_import("Engine", "StaticMesh", group, "Box");
    let world = payload(&mut p, 4, &[]);
    add(&mut p, c.get("World"), "TheWorld", 0, world);
    let level = payload(&mut p, 4, &[]);
    add(&mut p, c.get("Level"), "PersistentLevel", 1, level);
    let tags = [vector_tag(&mut p, "Location", [-5.0, 0.0, 0.0])];
    let actor = payload(&mut p, 26, &tags);
    add(
        &mut p,
        c.get("StaticMeshActor"),
        "StaticMeshActor_0",
        2,
        actor,
    );
    let tags = [p.object_tag("StaticMesh", mesh)];
    let comp = payload(&mut p, 8, &tags);
    add(
        &mut p,
        c.get("StaticMeshComponent"),
        "StaticMeshComponent_0",
        3,
        comp,
    );
    p.build()
}

/// A folder of its own under the system temp folder, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("ow-host-scene-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        Scratch(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn load(name: &str, variant: Variant) -> (Scratch, DefStore, Result<Scene, SceneError>) {
    let dir = Scratch::new(name);
    let files = [
        ("Core.upk", core()),
        ("Engine.upk", engine()),
        ("WillowGame.upk", willow_game()),
        ("Test_P.upk", test_p(variant)),
        ("Test_Sub.upk", test_sub()),
    ];
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (*n, b.as_slice())).collect();
    let defs = DefStore::from_synthetic(
        &dir.0,
        &refs,
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .expect("the store");
    let (defs, scene) = load_from(defs, &dir.0);
    (dir, defs, scene)
}

/// `Test_P` through `defs`, in a new object space.
fn load_from(mut defs: DefStore, dir: &Path) -> (DefStore, Result<Scene, SceneError>) {
    let mut space = ObjectSpace::new();
    let assets = SceneAssets::new(dir.to_path_buf());
    let map = PackageName::parse("Test_P").unwrap();
    let scene = Scene::load(&mut defs, &mut space, &assets, &map);
    (defs, scene)
}

fn key(level: u32, export: i32) -> ExportKey {
    ExportKey { level, export }
}

#[test]
fn placements_and_exclusions_follow_the_owner_rules() {
    let (_dir, _defs, scene) = load("placements", Variant::default());
    let scene = scene.expect("the scene");
    let levels: Vec<&str> = scene.levels.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(levels, ["Test_P", "Test_Sub"]);
    let placed: Vec<ExportKey> = scene.placements.keys().copied().collect();
    assert_eq!(
        placed,
        [
            key(0, 4),
            key(0, 5),
            key(0, 6),
            key(0, 9),
            key(0, 11),
            key(0, 12),
            key(0, 16),
            key(1, 4)
        ]
    );
    let excluded: Vec<(ExportKey, Exclusion)> = scene
        .excluded
        .iter()
        .map(|(k, e)| (*k, e.reason.clone()))
        .collect();
    assert_eq!(
        excluded,
        [
            (key(0, 7), Exclusion::NoStaticMesh),
            (
                key(0, 14),
                Exclusion::UnsupportedOwner("Engine.Emitter".into())
            ),
            (key(0, 17), Exclusion::DuplicateComponent),
            (key(0, 19), Exclusion::MissionItemPreview),
        ]
    );
    let p = scene.placements.get(&key(0, 4)).unwrap();
    assert_eq!(
        (p.path.as_str(), p.owner_class.as_str(), p.mesh.as_str()),
        (
            "TheWorld.PersistentLevel.StaticMeshActor_0.StaticMeshComponent_0",
            "Engine.StaticMeshActor",
            "Meshes.Box"
        )
    );
}

#[test]
fn poses_keep_the_serialized_values_and_the_class_defaults() {
    let (_dir, _defs, scene) = load("poses", Variant::default());
    let scene = scene.expect("the scene");
    let Pose::Attached { actor, component } = scene.placements.get(&key(0, 4)).unwrap().pose else {
        panic!("an attached pose");
    };
    assert_eq!(actor.location, [10.0, 20.0, 30.0]);
    assert_eq!(actor.rotation, Rotator::new(0, 16384, 0));
    // DrawScale is the actor's own tag; DrawScale3D, Scale and Scale3D come from the class defaults.
    assert_eq!(
        (actor.draw_scale, actor.draw_scale3d),
        (2.0, [1.0, 1.0, 1.0])
    );
    assert_eq!(component.translation, [1.0, 2.0, 3.0]);
    assert_eq!((component.scale, component.scale3d), (1.0, [1.0, 1.0, 1.0]));

    let Pose::Collection {
        matrix,
        scale3d,
        scale,
        scale_source,
    } = scene.placements.get(&key(0, 11)).unwrap().pose
    else {
        panic!("a collection pose");
    };
    assert_eq!(&matrix[12..16], &[500.0, 0.0, 0.0, 1.0]);
    assert_eq!(
        (scale3d, scale, scale_source),
        ([0.5; 3], 1.0, ScaleSource::Component)
    );
    let Pose::Collection {
        scale3d,
        scale_source,
        ..
    } = scene.placements.get(&key(0, 12)).unwrap().pose
    else {
        panic!("a collection pose");
    };
    assert_eq!(
        (scale3d, scale_source),
        ([2.0; 3], ScaleSource::CollectionTail)
    );

    let start = scene.player_starts.get(&key(0, 20)).unwrap();
    assert_eq!(
        (start.pose.location, start.pose.rotation.yaw),
        ([100.0, 200.0, 300.0], 8192)
    );
    assert_eq!(start.class, "Engine.PlayerStart");
}

#[test]
fn the_hidden_filter_reads_the_component_and_the_owner_flags() {
    let (_dir, _defs, scene) = load("hidden", Variant::default());
    let scene = scene.expect("the scene");
    let hidden: Vec<(ExportKey, HiddenFlags)> = scene
        .placements
        .iter()
        .filter(|(_, p)| p.is_hidden())
        .map(|(k, p)| (*k, p.hidden))
        .collect();
    assert_eq!(
        hidden,
        [
            (
                key(0, 5),
                HiddenFlags {
                    hidden_game: true,
                    owner_hidden: false
                }
            ),
            (
                key(0, 9),
                HiddenFlags {
                    hidden_game: false,
                    owner_hidden: true
                }
            ),
        ]
    );
    let s = scene.summary();
    assert_eq!((s.placements, s.hidden), (8, 2));
    // One triangle per placement of the decoded box; the placement of the missing mesh counts 0.
    assert_eq!((s.triangles_all, s.triangles_drawn), (7, 5));
}

#[test]
fn a_mesh_no_file_holds_is_not_yet_and_an_import_resolves_in_the_loaded_levels() {
    let (_dir, _defs, scene) = load("meshes", Variant::default());
    let scene = scene.expect("the scene");
    let paths: Vec<&str> = scene.meshes.keys().map(String::as_str).collect();
    assert_eq!(paths, ["Meshes.Box", "Missing.Meshes.Gone"]);
    let gone = scene.meshes.get("Missing.Meshes.Gone").unwrap();
    assert!(
        matches!(&gone.status, MeshStatus::NotYet(n) if n.what.contains("no installed package")),
        "{gone:?}"
    );
    assert_eq!(gone.holder, None);
    let mesh = scene.meshes.get("Meshes.Box").unwrap();
    assert_eq!(
        mesh.holder.as_ref().map(|h| (h.file.as_str(), h.export)),
        Some(("Test_P", 27))
    );
    assert_eq!(mesh.lod0_triangles(), Some(1));
    assert_eq!(
        mesh.section_materials,
        [Some("Materials.Mat_Base".to_string())]
    );
    // Test_Sub's import of Meshes.Box is the export Test_P holds.
    assert_eq!(scene.placements.get(&key(1, 4)).unwrap().mesh, "Meshes.Box");
    let gaps: Vec<(GapPart, &str)> = scene
        .gaps
        .iter()
        .map(|g| (g.part, g.object.as_str()))
        .collect();
    assert!(
        gaps.contains(&(GapPart::Mesh, "Missing.Meshes.Gone")),
        "{gaps:?}"
    );
}

#[test]
fn materials_name_their_textures_and_textures_decode_on_demand() {
    let (_dir, defs, scene) = load("textures", Variant::default());
    let scene = scene.expect("the scene");
    let red = scene.materials.get("Materials.Mati_Red").unwrap();
    assert_eq!(red.status, MaterialStatus::Read);
    assert_eq!(red.class, "Engine.MaterialInstanceConstant");
    assert_eq!(red.parent.as_deref(), Some("Materials.Mat_Base"));
    let named = |path: &str, parameter: Option<&str>, from, depth| MaterialTexture {
        path: path.to_string(),
        parameter: parameter.map(str::to_string),
        from,
        depth,
    };
    assert_eq!(
        red.textures,
        [
            named(
                "Materials.Tex_Red",
                Some("Diffuse"),
                TextureSource::Instance,
                0
            ),
            named(
                "Materials.Cube_Sky",
                Some("Sky"),
                TextureSource::Instance,
                0
            ),
            named("Materials.Tex_Base", None, TextureSource::Expression, 1),
        ]
    );
    // The fixture's base material declares no TwoSided.
    assert_eq!(red.two_sided, None);
    let placement = scene.placements.get(&key(0, 4)).unwrap();
    assert_eq!(
        scene.effective_materials(placement),
        [Some("Materials.Mati_Red".to_string())]
    );
    let other = scene.placements.get(&key(0, 11)).unwrap();
    assert_eq!(
        scene.effective_materials(other),
        [Some("Materials.Mat_Base".to_string())]
    );
    let s = scene.summary();
    assert_eq!(
        (s.textures_named, s.textures_all, s.textures_drawn),
        (3, 3, 3)
    );

    let texture = scene
        .decode_texture(&defs, "Materials.Tex_Red")
        .expect("a texture");
    assert_eq!((texture.mips.len(), texture.mips[0].width), (1, 4));
    assert_eq!(&texture.mips[0].rgba[..4], &[200, 200, 200, 255]);
    assert!(matches!(
        scene.decode_texture(&defs, "Materials.Cube_Sky"),
        Err(TextureError::NotYet(_))
    ));
    assert!(matches!(
        scene.decode_texture(&defs, "Materials.Nope"),
        Err(TextureError::NotInScene(_))
    ));
}

#[test]
fn lights_terrain_and_bsp_are_counted_and_named_as_gaps() {
    let (_dir, _defs, scene) = load("census", Variant::default());
    let scene = scene.expect("the scene");
    let lights: Vec<(&str, LightCount)> =
        scene.lights.iter().map(|(c, n)| (c.as_str(), *n)).collect();
    assert_eq!(
        lights,
        [(
            "Engine.PointLightComponent",
            LightCount {
                total: 1,
                in_collections: 0
            }
        )]
    );
    assert_eq!(scene.terrains.get(&key(0, 22)).unwrap().components, 1);
    assert_eq!(
        scene.models.get(&0),
        Some(&LevelModels {
            models: 1,
            components: 0
        })
    );
    let gaps: Vec<(GapPart, String)> = scene
        .summary()
        .gaps
        .into_iter()
        .map(|((part, what), n)| (part, format!("{n} {what}")))
        .collect();
    assert_eq!(
        gaps,
        [
            (
                GapPart::Mesh,
                "1 StaticMesh export: no installed package holds its path".to_string()
            ),
            (
                GapPart::Texture,
                "1 a texture class ow-assets does not read (it reads Texture2D and TerrainWeightMapTexture)"
                    .to_string()
            ),
            (GapPart::Terrain, "1 terrain height and layer data".to_string()),
            (GapPart::Bsp, "1 BSP model geometry".to_string()),
        ]
    );
}

#[test]
fn a_collection_tail_off_the_recorded_layout_is_a_gap_not_a_guess() {
    let (_dir, _defs, scene) = load(
        "broken",
        Variant {
            tail: Tail::Short,
            extras: false,
        },
    );
    let scene = scene.expect("the scene");
    assert!(!scene.placements.contains_key(&key(0, 11)));
    assert!(
        matches!(
            &scene.excluded.get(&key(0, 12)).unwrap().reason,
            Exclusion::CollectionUnreadable(r) if r.contains("tail of 164 bytes for 2 components")
        ),
        "{:?}",
        scene.excluded.get(&key(0, 12))
    );
    assert!(scene.gaps.iter().any(|g| g.part == GapPart::Collection));
}

#[test]
fn a_non_finite_or_non_affine_tail_is_a_gap() {
    for (tail, reason) in [
        (Tail::NonFinite, "a non-finite tail value"),
        (Tail::NonAffine, "a non-affine tail matrix"),
    ] {
        let variant = Variant {
            tail,
            extras: false,
        };
        let (_dir, _defs, scene) = load(&format!("{tail:?}"), variant);
        let scene = scene.expect("the scene");
        for export in [11, 12] {
            let excluded = &scene.excluded.get(&key(0, export)).unwrap().reason;
            assert_eq!(
                excluded,
                &Exclusion::CollectionUnreadable(reason.to_string()),
                "{tail:?}"
            );
        }
        assert!(scene.gaps.iter().any(|g| g.part == GapPart::Collection));
    }
}

#[test]
fn collection_listings_owner_previews_failed_loads_and_near_duplicates() {
    let variant = Variant {
        tail: Tail::Good,
        extras: true,
    };
    let (_dir, _defs, scene) = load("extras", variant);
    let scene = scene.expect("the scene");
    // Component 11 is listed by collections 10 and 35: a gap, and not placed.
    assert_eq!(
        scene.excluded.get(&key(0, 11)).map(|e| &e.reason),
        Some(&Exclusion::CollectionUnreadable(
            "listed by two collection entries".to_string()
        ))
    );
    let listed: Vec<&str> = scene
        .gaps
        .iter()
        .filter(|g| g.part == GapPart::Collection)
        .map(|g| g.object.as_str())
        .collect();
    assert_eq!(
        listed,
        ["Test_P:TheWorld.PersistentLevel.StaticMeshCollectionActor_0.StaticMeshComponent_5"]
    );
    // Collection 35's null entry is skipped; its own bHidden hides 36.
    let p = scene.placements.get(&key(0, 36)).unwrap();
    assert_eq!(
        p.hidden,
        HiddenFlags {
            hidden_game: false,
            owner_hidden: true
        }
    );
    let Pose::Collection { matrix, .. } = p.pose else {
        panic!("a collection pose");
    };
    assert_eq!(matrix[12], 700.0);
    // A spawner whose PreviewMesh names another component is an unsupported owner of its own component.
    assert_eq!(
        scene.excluded.get(&key(0, 38)).map(|e| &e.reason),
        Some(&Exclusion::UnsupportedOwner(
            "WillowGame.WillowMissionPickupSpawner".to_string()
        ))
    );
    assert!(matches!(
        scene.excluded.get(&key(0, 39)).map(|e| &e.reason),
        Some(Exclusion::LoadFailed(_))
    ));
    // Two components that differ in one flag of DUPLICATE_FLAGS are both placed.
    assert!(scene.placements.contains_key(&key(0, 41)));
    assert!(scene.placements.contains_key(&key(0, 42)));
}

#[test]
fn two_loads_give_the_same_scene() {
    let variant = Variant {
        tail: Tail::Good,
        extras: true,
    };
    let (dir, defs, first) = load("twice", variant);
    drop(defs);
    let again = DefStore::open(
        dir.0.clone(),
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let (_defs, second) = load_from(again, &dir.0);
    assert_eq!(first.expect("the first"), second.expect("the second"));
}

#[test]
fn a_map_no_file_holds_is_an_error() {
    let dir = Scratch::new("nomap");
    let core = core();
    let files: [(&str, &[u8]); 1] = [("Core.upk", &core)];
    let mut defs = DefStore::from_synthetic(
        &dir.0,
        &files,
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut space = ObjectSpace::new();
    let map = PackageName::parse("Nope_P").unwrap();
    let result = Scene::load(
        &mut defs,
        &mut space,
        &SceneAssets::new(dir.0.clone()),
        &map,
    );
    assert!(
        matches!(
            result,
            Err(SceneError::Store(StoreError::PackageNotFound(_)))
        ),
        "{result:?}"
    );
}

#[test]
fn cooked_only_material_textures_are_registered_and_decodable() {
    let dir = Scratch::new("cooked-tex");
    let mut p = PackageBuilder::new_empty();
    let c = Classes::new(&mut p);
    let world = payload(&mut p, 4, &[]);
    assert_eq!(add(&mut p, c.get("World"), "TheWorld", 0, world), 1);
    let level = payload(&mut p, 4, &[]);
    assert_eq!(add(&mut p, c.get("Level"), "PersistentLevel", 1, level), 2);
    let actor = payload(&mut p, 26, &[]);
    assert_eq!(
        add(&mut p, c.get("StaticMeshActor"), "StaticMeshActor_0", 2, actor),
        3
    );
    let (box_mesh, mat_cooked, tex_cooked, cube_cooked) = (6, 8, 9, 10);
    let tags = [p.object_tag("StaticMesh", box_mesh)];
    let comp = payload(&mut p, 8, &tags);
    assert_eq!(
        add(&mut p, c.get("StaticMeshComponent"), "StaticMeshComponent_0", 3, comp),
        4
    );
    let mesh_group = payload(&mut p, 4, &[]);
    assert_eq!(add(&mut p, c.get("Package"), "Meshes", 0, mesh_group), 5);
    let mesh = mesh_payload(&mut p, mat_cooked);
    assert_eq!(add(&mut p, c.get("StaticMesh"), "Box", 5, mesh), box_mesh);
    let mat_group = payload(&mut p, 4, &[]);
    assert_eq!(add(&mut p, c.get("Package"), "Materials", 0, mat_group), 7);
    // Base Material with NO Expressions, only a cooked texture list tail naming Tex_CookedOnly and Cube_CookedOnly.
    let mut mat = payload(&mut p, 4, &[]);
    mat.extend(ints(&[0, 0, 7, 1, 2, 3, 4, 9, 2, tex_cooked, cube_cooked]));
    assert_eq!(
        add(&mut p, c.get("Material"), "Mat_Cooked", 7, mat),
        mat_cooked
    );
    let tex = texture_payload(&mut p, 142);
    assert_eq!(
        add(&mut p, c.get("Texture2D"), "Tex_CookedOnly", 7, tex),
        tex_cooked
    );
    let cube = payload(&mut p, 4, &[]);
    assert_eq!(
        add(&mut p, c.get("TextureCube"), "Cube_CookedOnly", 7, cube),
        cube_cooked
    );
    let test_pkg = p.build();

    let files = [
        ("Core.upk", core()),
        ("Engine.upk", engine()),
        ("WillowGame.upk", willow_game()),
        ("Cooked_P.upk", test_pkg),
    ];
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (*n, b.as_slice())).collect();

    let load_with = |mode: ParityMode, sub: &str| {
        let sub_dir = dir.0.join(sub);
        let mut defs = DefStore::from_synthetic(&sub_dir, &refs, IdentityPolicy::FirstInScanOrder, mode)
            .expect("the store");
        let mut space = ObjectSpace::new();
        let map = PackageName::parse("Cooked_P").unwrap();
        let scene = Scene::load(&mut defs, &mut space, &SceneAssets::new(sub_dir), &map)
            .expect("the scene");
        (defs, scene)
    };

    let (defs_off, mut scene_off) = load_with(ParityMode::Off, "off");
    let (_defs_ref, scene_ref) = load_with(ParityMode::Reference, "ref");
    // ParityMode::Reference invariance: both modes produce identical scene data and cooked texture tables.
    assert_eq!(scene_off.placements, scene_ref.placements);
    assert_eq!(scene_off.materials, scene_ref.materials);
    assert_eq!(scene_off.textures, scene_ref.textures);

    // Cooked-only textures are registered in Scene::textures and decodable via Scene::decode_texture.
    assert!(scene_off.textures.contains_key("Materials.Tex_CookedOnly"));
    assert!(scene_off.textures.contains_key("Materials.Cube_CookedOnly"));
    let decoded = scene_off
        .decode_texture(&defs_off, "Materials.Tex_CookedOnly")
        .expect("cooked-only Texture2D decodes through Scene::decode_texture");
    assert_eq!(&decoded.mips[0].rgba[..4], &[142, 142, 142, 255]);
    assert!(matches!(
        scene_off.decode_texture(&defs_off, "Materials.Cube_CookedOnly"),
        Err(TextureError::NotYet(_))
    ));

    // register_texture inserts new entries without clobbering existing ones.
    let existing = scene_off.textures.get("Materials.Tex_CookedOnly").unwrap().clone();
    scene_off.register_texture(
        "Materials.Tex_CookedOnly".into(),
        SceneTexture {
            class: "Engine.TextureCube".into(),
            holder: None,
        },
    );
    assert_eq!(scene_off.textures.get("Materials.Tex_CookedOnly"), Some(&existing));
    scene_off.register_texture(
        "Materials.Tex_Extra".into(),
        SceneTexture {
            class: "Engine.Texture2D".into(),
            holder: None,
        },
    );
    assert!(scene_off.textures.contains_key("Materials.Tex_Extra"));

    // On-demand decode_terrains and decode_bsp_batches handle 0-terrain / 0-BSP maps cleanly with no errors
    // and preserve ParityMode::Reference invariance.
    let terrains = scene_off.decode_terrains(&defs_off);
    assert!(terrains.meshes.is_empty());
    assert!(terrains.errors.is_empty());
    assert_eq!(terrains.total_triangles(), 0);
    let bsp = scene_off.decode_bsp_batches(&defs_off, &crate::bsp::BspBatchOptions::default());
    assert!(bsp.batches.is_empty());
    assert!(bsp.errors.is_empty());
    assert_eq!(bsp.total_triangles(), 0);
}

// ------------------------------------------------------------------ fast-path determinism and multi-level tests

fn assert_scenes_semantically_identical(a: &Scene, b: &Scene) {
    fn level_names(s: &Scene) -> Vec<&str> {
        s.levels.iter().map(|l| l.name.as_str()).collect()
    }
    assert_eq!(level_names(a), level_names(b), "levels mismatch");
    assert_eq!(a.placements, b.placements, "placements mismatch");
    assert_eq!(a.excluded, b.excluded, "excluded mismatch");
    assert_eq!(a.materials, b.materials, "materials mismatch");
    assert_eq!(a.player_starts, b.player_starts, "player_starts mismatch");
    assert_eq!(a.lights, b.lights, "lights mismatch");
    assert_eq!(a.terrains, b.terrains, "terrains mismatch");
    assert_eq!(a.models, b.models, "models mismatch");
    assert_eq!(a.gaps, b.gaps, "gaps mismatch");
    assert_eq!(
        a.interactive_component_states, b.interactive_component_states,
        "interactive_component_states mismatch"
    );
    assert_eq!(
        a.interactive_object_sockets, b.interactive_object_sockets,
        "interactive_object_sockets mismatch"
    );

    fn mesh_keys(s: &Scene) -> Vec<(&str, Option<(&str, i32)>, &MeshStatus, &[Option<String>])> {
        s.meshes
            .iter()
            .map(|(k, m)| {
                (
                    k.as_str(),
                    m.holder.as_ref().map(|h| (h.file.as_str(), h.export)),
                    &m.status,
                    m.section_materials.as_slice(),
                )
            })
            .collect()
    }
    assert_eq!(mesh_keys(a), mesh_keys(b), "meshes mismatch");

    fn tex_keys(s: &Scene) -> Vec<(&str, &str, Option<(&str, i32)>)> {
        s.textures
            .iter()
            .map(|(k, t)| {
                (
                    k.as_str(),
                    t.class.as_str(),
                    t.holder.as_ref().map(|h| (h.file.as_str(), h.export)),
                )
            })
            .collect()
    }
    assert_eq!(tex_keys(a), tex_keys(b), "textures mismatch");
}

/// Builds a synthetic sublevel streaming optional `next_sub` and importing `Meshes.Box` and `Materials.Mati_SharedA`
/// from `FastRoot_P`, with multiple actors, collection actors, player starts, lights, and an intentionally truncated
/// component when `include_bad_comp` is true.
fn fast_sublevel(x_offset: f32, next_sub: Option<&str>, include_bad_comp: bool) -> Vec<u8> {
    let mut p = PackageBuilder::new_empty();
    let c = Classes::new(&mut p);
    let mesh_grp = p.add_import("Core", "Package", 0, "Meshes");
    let box_mesh = p.add_import("Engine", "StaticMesh", mesh_grp, "Box");
    let mat_grp = p.add_import("Core", "Package", 0, "Materials");
    let mati_a = p.add_import("Engine", "MaterialInstanceConstant", mat_grp, "Mati_SharedA");
    let mati_b = p.add_import("Engine", "MaterialInstanceConstant", mat_grp, "Mati_SharedB");

    let empty4 = payload(&mut p, 4, &[]);
    let world = add(&mut p, c.get("World"), "TheWorld", 0, empty4);
    let empty4 = payload(&mut p, 4, &[]);
    let level = add(&mut p, c.get("Level"), "PersistentLevel", world, empty4);

    let mut last_idx = level;
    for i in 0..4u32 {
        let tags = [
            vector_tag(&mut p, "Location", [x_offset + (i as f32) * 100.0, 20.0, 5.0]),
            rotator_tag(&mut p, "Rotation", [0, (i as i32) * 4096, 0]),
            p.float_tag("DrawScale", 1.5),
        ];
        let body = payload(&mut p, 26, &tags);
        let actor = add(
            &mut p,
            c.get("StaticMeshActor"),
            &format!("StaticMeshActor_{i}"),
            level,
            body,
        );
        let ov = if i % 2 == 0 { mati_a } else { mati_b };
        let ctags = [
            p.object_tag("StaticMesh", box_mesh),
            p.array_tag("Materials", 1, &ints(&[ov])),
            p.bool_tag("HiddenGame", i == 3),
        ];
        let cbody = payload(&mut p, 8, &ctags);
        last_idx = add(
            &mut p,
            c.get("StaticMeshComponent"),
            &format!("StaticMeshComponent_{i}"),
            actor,
            cbody,
        );
    }

    // Collection actor posing a child component (export index = last_idx + 1, child = last_idx + 2).
    let col_idx = last_idx + 1;
    let col_comp_idx = col_idx + 1;
    let col_tags = [p.array_tag("StaticMeshComponents", 1, &ints(&[col_comp_idx]))];
    let mut col_payload = payload(&mut p, 4, &col_tags);
    col_payload.extend(tail_row([x_offset, -50.0, 10.0], [2.0, 2.0, 2.0]));
    assert_eq!(
        add(
            &mut p,
            c.get("StaticMeshCollectionActor"),
            "StaticMeshCollectionActor_0",
            level,
            col_payload
        ),
        col_idx
    );
    let col_comp_tags = [p.object_tag("StaticMesh", box_mesh)];
    let col_comp_body = payload(&mut p, 8, &col_comp_tags);
    assert_eq!(
        add(
            &mut p,
            c.get("StaticMeshComponent"),
            "StaticMeshComponent_Col",
            col_idx,
            col_comp_body
        ),
        col_comp_idx
    );

    // Interactive object with duplicate and near-duplicate components exercising DUPLICATE_FLAGS.
    let wio_body = payload(&mut p, 26, &[]);
    let wio = add(
        &mut p,
        c.get("WillowInteractiveObject"),
        "WillowInteractiveObject_0",
        level,
        wio_body,
    );
    let dup_tags = [p.object_tag("StaticMesh", box_mesh)];
    let dup0 = payload(&mut p, 8, &dup_tags);
    add(
        &mut p,
        c.get("StaticMeshComponent"),
        "StaticMeshComponent_Wio0",
        wio,
        dup0,
    );
    let dup1 = payload(&mut p, 8, &dup_tags);
    add(
        &mut p,
        c.get("StaticMeshComponent"),
        "StaticMeshComponent_Wio1",
        wio,
        dup1,
    );
    let near_dup = [
        p.object_tag("StaticMesh", box_mesh),
        p.bool_tag("CastShadow", true),
    ];
    let near_body = payload(&mut p, 8, &near_dup);
    add(
        &mut p,
        c.get("StaticMeshComponent"),
        "StaticMeshComponent_Wio2",
        wio,
        near_body,
    );

    if include_bad_comp {
        // Truncated payload shorter than 8-byte component prefix: must fail cleanly via slow fallback.
        add(
            &mut p,
            c.get("StaticMeshComponent"),
            "StaticMeshComponent_Truncated",
            wio,
            ints(&[0]),
        );
    }

    let ps_tags = [vector_tag(&mut p, "Location", [x_offset, 0.0, 64.0])];
    let ps_body = payload(&mut p, 26, &ps_tags);
    add(&mut p, c.get("PlayerStart"), "PlayerStart_0", level, ps_body);
    let light_body = payload(&mut p, 8, &[]);
    add(
        &mut p,
        c.get("PointLightComponent"),
        "PointLightComponent_0",
        level,
        light_body,
    );

    if let Some(next) = next_sub {
        let st_tags = [p.name_tag("PackageName", next)];
        let st_body = payload(&mut p, 4, &st_tags);
        add(
            &mut p,
            c.get("LevelStreamingKismet"),
            "LevelStreamingKismet_0",
            world,
            st_body,
        );
    }

    p.build()
}

/// Builds a synthetic persistent root level streaming 3 direct sublevels (with multi-hop BFS on `FastSub_B`)
/// and exporting shared mesh/material chains (2-level `MaterialInstanceConstant` -> base `Material`).
fn fast_root_level() -> Vec<u8> {
    let mut p = PackageBuilder::new_empty();
    let c = Classes::new(&mut p);

    let b = payload(&mut p, 4, &[]);
    let world = add(&mut p, c.get("World"), "TheWorld", 0, b);
    let b = payload(&mut p, 4, &[]);
    let level = add(&mut p, c.get("Level"), "PersistentLevel", world, b);

    for (i, sub) in ["FastSub_A", "FastSub_B", "FastSub_C"].iter().enumerate() {
        let st_tags = [p.name_tag("PackageName", sub)];
        let b = payload(&mut p, 4, &st_tags);
        add(
            &mut p,
            c.get("LevelStreamingKismet"),
            &format!("LevelStreamingKismet_{i}"),
            world,
            b,
        );
    }

    let b = payload(&mut p, 4, &[]);
    let mesh_grp = add(&mut p, c.get("Package"), "Meshes", 0, b);
    let b = payload(&mut p, 4, &[]);
    let mat_grp = add(&mut p, c.get("Package"), "Materials", 0, b);
    let tb = texture_payload(&mut p, 111);
    let tex_a = add(&mut p, c.get("Texture2D"), "Tex_A", mat_grp, tb);
    let tb = texture_payload(&mut p, 177);
    let tex_b = add(&mut p, c.get("Texture2D"), "Tex_B", mat_grp, tb);
    let tb = texture_payload(&mut p, 222);
    let tex_base = add(&mut p, c.get("Texture2D"), "Tex_Master", mat_grp, tb);
    let tb = texture_payload(&mut p, 88);
    let tex_cooked = add(&mut p, c.get("Texture2D"), "Tex_Cooked", mat_grp, tb);

    // Base Material export + TextureSample expression + cooked tail referencing `tex_cooked`.
    let mat_base_idx = tex_cooked + 1;
    let expr_idx = mat_base_idx + 1;
    let base_tags = [p.array_tag("Expressions", 1, &ints(&[expr_idx]))];
    let mut base_payload = payload(&mut p, 4, &base_tags);
    base_payload.extend(ints(&[0, 0, 7, 1, 2, 3, 4, 9, 1, tex_cooked]));
    assert_eq!(
        add(&mut p, c.get("Material"), "Mat_Master", mat_grp, base_payload),
        mat_base_idx
    );
    let expr_tags = [p.object_tag("Texture", tex_base)];
    let expr_body = payload(&mut p, 4, &expr_tags);
    assert_eq!(
        add(
            &mut p,
            c.get("MaterialExpressionTextureSample"),
            "MaterialExpressionTextureSample_0",
            mat_base_idx,
            expr_body
        ),
        expr_idx
    );

    // Shared intermediate MaterialInstanceConstant -> Mat_Master.
    let mut mid_params = p.name_tag("ParameterName", "Normal");
    mid_params.extend(p.object_tag("ParameterValue", tex_b));
    mid_params.extend(p.none());
    let mid_tags = [
        p.object_tag("Parent", mat_base_idx),
        p.array_tag("TextureParameterValues", 1, &mid_params),
    ];
    let mid_body = payload(&mut p, 4, &mid_tags);
    let mati_mid = add(
        &mut p,
        c.get("MaterialInstanceConstant"),
        "Mati_Mid",
        mat_grp,
        mid_body,
    );

    // Two leaf MaterialInstanceConstants sharing Mati_Mid -> Mat_Master.
    let mut a_params = p.name_tag("ParameterName", "Diffuse");
    a_params.extend(p.object_tag("ParameterValue", tex_a));
    a_params.extend(p.none());
    let a_tags = [
        p.object_tag("Parent", mati_mid),
        p.array_tag("TextureParameterValues", 1, &a_params),
    ];
    let a_body = payload(&mut p, 4, &a_tags);
    let mati_a = add(
        &mut p,
        c.get("MaterialInstanceConstant"),
        "Mati_SharedA",
        mat_grp,
        a_body,
    );
    let b_tags = [p.object_tag("Parent", mati_mid)];
    let b_body = payload(&mut p, 4, &b_tags);
    let _mati_b = add(
        &mut p,
        c.get("MaterialInstanceConstant"),
        "Mati_SharedB",
        mat_grp,
        b_body,
    );

    let mesh_body = mesh_payload(&mut p, mati_a);
    let box_mesh = add(&mut p, c.get("StaticMesh"), "Box", mesh_grp, mesh_body);

    let root_tags = [vector_tag(&mut p, "Location", [10.0, 20.0, 30.0])];
    let root_body = payload(&mut p, 26, &root_tags);
    let root_actor = add(
        &mut p,
        c.get("StaticMeshActor"),
        "StaticMeshActor_Root",
        level,
        root_body,
    );
    let rc_tags = [p.object_tag("StaticMesh", box_mesh)];
    let rc_body = payload(&mut p, 8, &rc_tags);
    add(
        &mut p,
        c.get("StaticMeshComponent"),
        "StaticMeshComponent_Root",
        root_actor,
        rc_body,
    );
    let t_body = payload(&mut p, 26, &[]);
    let terrain = add(&mut p, c.get("Terrain"), "Terrain_0", level, t_body);
    let tc_body = payload(&mut p, 8, &[]);
    add(
        &mut p,
        c.get("TerrainComponent"),
        "TerrainComponent_0",
        terrain,
        tc_body,
    );
    let m_body = payload(&mut p, 4, &[]);
    add(&mut p, c.get("Model"), "Model_0", level, m_body);

    p.build()
}

#[test]
fn multi_level_fast_load_matches_slow_path_and_is_deterministic() {
    let dir = Scratch::new("fast-multilevel");
    let files = [
        ("Core.upk", core()),
        ("Engine.upk", engine()),
        ("WillowGame.upk", willow_game()),
        ("FastRoot_P.upk", fast_root_level()),
        ("FastSub_A.upk", fast_sublevel(1000.0, None, false)),
        ("FastSub_B.upk", fast_sublevel(2000.0, Some("FastSub_D"), true)),
        ("FastSub_C.upk", fast_sublevel(3000.0, None, false)),
        ("FastSub_D.upk", fast_sublevel(4000.0, None, false)),
    ];
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (*n, b.as_slice())).collect();

    let load_with = |policy: IdentityPolicy, mode: ParityMode| -> Scene {
        let mut defs = DefStore::open(dir.0.clone(), policy, mode).expect("DefStore");
        let mut space = ObjectSpace::new();
        let map = PackageName::parse("FastRoot_P").unwrap();
        Scene::load(&mut defs, &mut space, &SceneAssets::new(dir.0.clone()), &map).expect("Scene::load")
    };

    // Materialize the synthetic tree once so repeated loads open the exact same folder.
    let _seed = DefStore::from_synthetic(
        &dir.0,
        &refs,
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .expect("seed DefStore");
    drop(_seed);

    let fast_1 = load_with(IdentityPolicy::FirstInScanOrder, ParityMode::Off);
    let fast_2 = load_with(IdentityPolicy::FirstInScanOrder, ParityMode::Off);
    // Repeated loads on the fast path are 100% bit-identical including PackageId assignment.
    assert_eq!(fast_1, fast_2);

    // Exact BFS streaming order across 5 levels (multi-hop FastSub_B -> FastSub_D).
    let lvl_names: Vec<&str> = fast_1.levels.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(
        lvl_names,
        ["FastRoot_P", "FastSub_A", "FastSub_B", "FastSub_C", "FastSub_D"]
    );
    // 1 root + 4 sublevels * (4 StaticMeshActor + 1 collection + 2 non-dup WIO) = 29 placements.
    assert_eq!(fast_1.placements.len(), 29);
    // 4 sublevels * 1 duplicate WIO + 1 truncated component in FastSub_B = 5 exclusions.
    assert_eq!(fast_1.excluded.len(), 5);
    assert!(
        fast_1
            .excluded
            .values()
            .any(|e| matches!(e.reason, Exclusion::LoadFailed(_))),
        "truncated component must surface LoadFailed via slow fallback"
    );
    assert_eq!(fast_1.player_starts.len(), 4);
    assert_eq!(fast_1.terrains.len(), 1);
    assert_eq!(fast_1.models.len(), 1);
    assert!(fast_1.textures.contains_key("Materials.Tex_Cooked"));

    // Verify fast direct-tag path (FirstInScanOrder) matches the DefStore::load_export slow path
    // (`IdentityPolicy::Loaded` disables `can_fast_read_package`) bit-for-bit semantically.
    let load_set = ow_defs::identity::LoadSet::new(
        [
            "Core",
            "Engine",
            "WillowGame",
            "FastRoot_P",
            "FastSub_A",
            "FastSub_B",
            "FastSub_C",
            "FastSub_D",
        ]
        .into_iter()
        .map(|n| PackageName::parse(n).unwrap())
        .collect(),
    );
    let slow_loaded = load_with(IdentityPolicy::Loaded(load_set), ParityMode::Off);
    assert_scenes_semantically_identical(&fast_1, &slow_loaded);

    // ParityMode::Reference must also produce identical scene data.
    let fast_ref = load_with(IdentityPolicy::FirstInScanOrder, ParityMode::Reference);
    assert_scenes_semantically_identical(&fast_1, &fast_ref);
}

#[test]
fn overlay_patches_bypass_fast_reader_and_apply_to_placed_actors_and_components() {
    let dir = Scratch::new("overlay-fast-bypass");
    let files = [
        ("Core.upk", core()),
        ("Engine.upk", engine()),
        ("WillowGame.upk", willow_game()),
        ("Test_P.upk", test_p(Variant::default())),
        ("Test_Sub.upk", test_sub()),
    ];
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (*n, b.as_slice())).collect();
    let mut defs = DefStore::from_synthetic(
        &dir.0,
        &refs,
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .expect("DefStore");
    let mut space = ObjectSpace::new();
    let overlay = ow_defs::overlay::Overlay::from_text(
        "test-scene-patch",
        ow_defs::overlay::OverlayKind::Test,
        concat!(
            "Test_P.TheWorld.PersistentLevel.StaticMeshActor_0 Location = {\"X\": 777.0, \"Y\": 888.0, \"Z\": 999.0}\n",
            "Test_P.TheWorld.PersistentLevel.StaticMeshActor_0.StaticMeshComponent_0 HiddenGame = true\n",
        ),
    )
    .expect("overlay parse");
    defs.push_overlay(&mut space, overlay).expect("push_overlay");

    let map = PackageName::parse("Test_P").unwrap();
    let scene = Scene::load(&mut defs, &mut space, &SceneAssets::new(dir.0.clone()), &map)
        .expect("Scene::load with overlay");
    let p = scene
        .placements
        .get(&key(0, 4))
        .expect("StaticMeshComponent_0 placement");
    assert!(p.hidden.hidden_game, "overlay must set HiddenGame = true");
    match &p.pose {
        Pose::Attached { actor, .. } => {
            assert_eq!(actor.location, [777.0, 888.0, 999.0]);
        }
        other => panic!("expected Attached pose, got {other:?}"),
    }
}

#[test]
fn shared_material_chain_caches_preserve_depths_parent_and_errors() {
    let dir = Scratch::new("shared-mat-chains");
    let mut p = PackageBuilder::new_empty();
    let c = Classes::new(&mut p);

    let b = payload(&mut p, 4, &[]);
    let world = add(&mut p, c.get("World"), "TheWorld", 0, b);
    let b = payload(&mut p, 4, &[]);
    let level = add(&mut p, c.get("Level"), "PersistentLevel", world, b);
    let b = payload(&mut p, 4, &[]);
    let mesh_grp = add(&mut p, c.get("Package"), "Meshes", 0, b);
    let b = payload(&mut p, 4, &[]);
    let mat_grp = add(&mut p, c.get("Package"), "Materials", 0, b);

    let tb = texture_payload(&mut p, 11);
    let tex_leaf1 = add(&mut p, c.get("Texture2D"), "Tex_Leaf1", mat_grp, tb);
    let tb = texture_payload(&mut p, 22);
    let tex_leaf2 = add(&mut p, c.get("Texture2D"), "Tex_Leaf2", mat_grp, tb);
    let tb = texture_payload(&mut p, 33);
    let tex_mid = add(&mut p, c.get("Texture2D"), "Tex_Mid", mat_grp, tb);
    let tb = texture_payload(&mut p, 44);
    let tex_base = add(&mut p, c.get("Texture2D"), "Tex_Base", mat_grp, tb);

    let mat_base_idx = tex_base + 1;
    let expr_idx = mat_base_idx + 1;
    let base_tags = [p.array_tag("Expressions", 1, &ints(&[expr_idx]))];
    let base_body = payload(&mut p, 4, &base_tags);
    assert_eq!(
        add(&mut p, c.get("Material"), "Mat_SharedBase", mat_grp, base_body),
        mat_base_idx
    );
    let expr_tags = [p.object_tag("Texture", tex_base)];
    let expr_body = payload(&mut p, 4, &expr_tags);
    assert_eq!(
        add(
            &mut p,
            c.get("MaterialExpressionTextureSample"),
            "MaterialExpressionTextureSample_0",
            mat_base_idx,
            expr_body
        ),
        expr_idx
    );

    let mut mid_params = p.name_tag("ParameterName", "Detail");
    mid_params.extend(p.object_tag("ParameterValue", tex_mid));
    mid_params.extend(p.none());
    let mid_tags = [
        p.object_tag("Parent", mat_base_idx),
        p.array_tag("TextureParameterValues", 1, &mid_params),
    ];
    let mid_body = payload(&mut p, 4, &mid_tags);
    let mati_mid = add(
        &mut p,
        c.get("MaterialInstanceConstant"),
        "Mati_SharedMid",
        mat_grp,
        mid_body,
    );

    let mk_leaf = |p: &mut PackageBuilder, name: &str, tex: i32| -> i32 {
        let mut params = p.name_tag("ParameterName", "Diffuse");
        params.extend(p.object_tag("ParameterValue", tex));
        params.extend(p.none());
        let tags = [
            p.object_tag("Parent", mati_mid),
            p.array_tag("TextureParameterValues", 1, &params),
        ];
        let body = payload(p, 4, &tags);
        add(p, c.get("MaterialInstanceConstant"), name, mat_grp, body)
    };
    let mati_1 = mk_leaf(&mut p, "Mati_Leaf1", tex_leaf1);
    let mati_2 = mk_leaf(&mut p, "Mati_Leaf2", tex_leaf2);

    // Broken parent material (truncated payload) shared by two MaterialInstances.
    let broken_parent = add(
        &mut p,
        c.get("Material"),
        "Mat_BrokenParent",
        mat_grp,
        vec![0u8; 2],
    );
    let bp_tags = [p.object_tag("Parent", broken_parent)];
    let bp1_body = payload(&mut p, 4, &bp_tags);
    let mati_broken_1 = add(
        &mut p,
        c.get("MaterialInstanceConstant"),
        "Mati_Broken1",
        mat_grp,
        bp1_body,
    );
    let bp2_body = payload(&mut p, 4, &bp_tags);
    let mati_broken_2 = add(
        &mut p,
        c.get("MaterialInstanceConstant"),
        "Mati_Broken2",
        mat_grp,
        bp2_body,
    );

    // Non-material class referenced as a material override (NotYet gap).
    let nm_body = payload(&mut p, 4, &[]);
    let not_a_mat = add(&mut p, c.get("Model"), "NotAMaterial", mat_grp, nm_body);

    let m1_body = mesh_payload(&mut p, mati_1);
    let mesh_1 = add(&mut p, c.get("StaticMesh"), "Mesh_1", mesh_grp, m1_body);
    let m2_body = mesh_payload(&mut p, mati_2);
    let mesh_2 = add(&mut p, c.get("StaticMesh"), "Mesh_2", mesh_grp, m2_body);

    let a_body = payload(&mut p, 26, &[]);
    let actor = add(&mut p, c.get("StaticMeshActor"), "StaticMeshActor_0", level, a_body);
    let c0_tags = [
        p.object_tag("StaticMesh", mesh_1),
        p.array_tag("Materials", 3, &ints(&[mati_broken_1, mati_broken_2, not_a_mat])),
    ];
    let c0_body = payload(&mut p, 8, &c0_tags);
    add(
        &mut p,
        c.get("StaticMeshComponent"),
        "StaticMeshComponent_0",
        actor,
        c0_body,
    );
    let c1_tags = [p.object_tag("StaticMesh", mesh_2)];
    let c1_body = payload(&mut p, 8, &c1_tags);
    add(
        &mut p,
        c.get("StaticMeshComponent"),
        "StaticMeshComponent_1",
        actor,
        c1_body,
    );

    let files = [
        ("Core.upk", core()),
        ("Engine.upk", engine()),
        ("WillowGame.upk", willow_game()),
        ("MatChain_P.upk", p.build()),
    ];
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (*n, b.as_slice())).collect();

    let mut defs = DefStore::from_synthetic(
        &dir.0,
        &refs,
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .expect("DefStore");
    let mut space = ObjectSpace::new();
    let map = PackageName::parse("MatChain_P").unwrap();
    let scene = Scene::load(&mut defs, &mut space, &SceneAssets::new(dir.0.clone()), &map)
        .expect("Scene::load");

    // Both leaf instances must have identical depth layout: depth 0 (own), depth 1 (Mati_SharedMid), depth 2 (Mat_SharedBase).
    for (mat_name, own_tex) in [
        ("Materials.Mati_Leaf1", "Materials.Tex_Leaf1"),
        ("Materials.Mati_Leaf2", "Materials.Tex_Leaf2"),
    ] {
        let m = scene.materials.get(mat_name).expect(mat_name);
        assert_eq!(m.status, MaterialStatus::Read);
        assert_eq!(m.parent.as_deref(), Some("Materials.Mati_SharedMid"));
        assert_eq!(m.textures.len(), 3);
        assert_eq!(m.textures[0].path, own_tex);
        assert_eq!(m.textures[0].depth, 0);
        assert_eq!(m.textures[0].from, TextureSource::Instance);
        assert_eq!(m.textures[1].path, "Materials.Tex_Mid");
        assert_eq!(m.textures[1].depth, 1);
        assert_eq!(m.textures[1].from, TextureSource::Instance);
        assert_eq!(m.textures[2].path, "Materials.Tex_Base");
        assert_eq!(m.textures[2].depth, 2);
        assert_eq!(m.textures[2].from, TextureSource::Expression);
    }

    // Both children of the broken parent record Failed status cleanly via CachedMatStep::LoadFailed.
    for broken in ["Materials.Mati_Broken1", "Materials.Mati_Broken2"] {
        let m = scene.materials.get(broken).expect(broken);
        assert!(matches!(m.status, MaterialStatus::Failed(_)), "{broken}: {m:?}");
    }

    // Non-material override records NotYet and pushes a Material gap.
    let bad_mat = scene.materials.get("Materials.NotAMaterial").expect("NotAMaterial");
    assert!(matches!(bad_mat.status, MaterialStatus::NotYet(_)));
    assert!(scene.gaps.iter().any(|g| g.part == GapPart::Material));
}

#[test]
fn multi_level_extractors_are_deterministic_across_repeated_loads() {
    let dir = Scratch::new("multilevel-extractors");
    let build_sub = |x: f32| -> Vec<u8> {
        let mut p = PackageBuilder::new_empty();
        let c = Classes::new(&mut p);
        let engine_imp = p.add_import("Core", "Package", 0, "Engine");
        let decal_actor_cls = p.add_import("Core", "Class", engine_imp, "DecalActor");
        let decal_comp_cls = p.add_import("Core", "Class", engine_imp, "DecalComponent");
        let skel_actor_cls = p.add_import("Core", "Class", engine_imp, "SkeletalMeshActor");
        let skel_comp_cls = p.add_import("Core", "Class", engine_imp, "SkeletalMeshComponent");
        let skel_mesh_cls = p.add_import("Core", "Class", engine_imp, "SkeletalMesh");
        let interp_cls = p.add_import("Core", "Class", engine_imp, "InterpActor");

        let b = payload(&mut p, 4, &[]);
        let world = add(&mut p, c.get("World"), "TheWorld", 0, b);
        let b = payload(&mut p, 4, &[]);
        let level = add(&mut p, c.get("Level"), "PersistentLevel", world, b);

        // InterpActor (extracted by extract_named_actors).
        let itags = [
            vector_tag(&mut p, "Location", [x, 10.0, 20.0]),
            p.name_tag("Tag", "AnchorTag"),
        ];
        let ibody = payload(&mut p, 26, &itags);
        add(&mut p, interp_cls, "InterpActor_0", level, ibody);

        // DecalActor + child DecalComponent.
        let datags = [vector_tag(&mut p, "Location", [x + 5.0, 0.0, 0.0])];
        let dabody = payload(&mut p, 26, &datags);
        let decal_actor = add(&mut p, decal_actor_cls, "DecalActor_0", level, dabody);
        let dctags = [p.float_tag("Width", 128.0), p.float_tag("Height", 64.0)];
        let dcbody = payload(&mut p, 8, &dctags);
        add(&mut p, decal_comp_cls, "DecalComponent_0", decal_actor, dcbody);

        // SkeletalMeshActor + child SkeletalMeshComponent -> local SkeletalMesh.
        let b = payload(&mut p, 4, &[]);
        let skel_grp = add(&mut p, c.get("Package"), "Skels", 0, b);
        let b = payload(&mut p, 4, &[]);
        let skel_mesh = add(&mut p, skel_mesh_cls, "BannerMesh", skel_grp, b);
        let satags = [vector_tag(&mut p, "Location", [x + 15.0, 0.0, 0.0])];
        let sabody = payload(&mut p, 26, &satags);
        let skel_actor = add(&mut p, skel_actor_cls, "SkeletalMeshActor_0", level, sabody);
        let sctags = [p.object_tag("SkeletalMesh", skel_mesh)];
        let scbody = payload(&mut p, 8, &sctags);
        add(&mut p, skel_comp_cls, "SkeletalMeshComponent_0", skel_actor, scbody);

        p.build()
    };

    let root_pkg = {
        let mut p = PackageBuilder::new_empty();
        let c = Classes::new(&mut p);
        let b = payload(&mut p, 4, &[]);
        let world = add(&mut p, c.get("World"), "TheWorld", 0, b);
        let b = payload(&mut p, 4, &[]);
        let _level = add(&mut p, c.get("Level"), "PersistentLevel", world, b);
        for (i, name) in ["ExtSub_A", "ExtSub_B"].iter().enumerate() {
            let stags = [p.name_tag("PackageName", name)];
            let sbody = payload(&mut p, 4, &stags);
            add(
                &mut p,
                c.get("LevelStreamingKismet"),
                &format!("LevelStreamingKismet_{i}"),
                world,
                sbody,
            );
        }
        p.build()
    };

    let files = [
        ("Core.upk", core()),
        ("Engine.upk", engine()),
        ("WillowGame.upk", willow_game()),
        ("ExtRoot_P.upk", root_pkg),
        ("ExtSub_A.upk", build_sub(100.0)),
        ("ExtSub_B.upk", build_sub(200.0)),
    ];
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (*n, b.as_slice())).collect();

    let _seed = DefStore::from_synthetic(
        &dir.0,
        &refs,
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .expect("seed DefStore");
    drop(_seed);

    let run = || {
        let mut defs = DefStore::open(
            dir.0.clone(),
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .expect("DefStore");
        let mut space = ObjectSpace::new();
        let map = PackageName::parse("ExtRoot_P").unwrap();
        let scene = Scene::load(&mut defs, &mut space, &SceneAssets::new(dir.0.clone()), &map)
            .expect("Scene::load");
        let named = scene.extract_named_actors(&defs);
        let decals = scene.extract_decals(&defs);
        let skels = scene.extract_skeletal_actors(&defs);
        let lighting = scene.extract_placement_lighting(&defs);
        (scene, named, decals, skels, lighting)
    };

    let (s1, n1, d1, k1, l1) = run();
    let (s2, n2, d2, k2, l2) = run();
    assert_eq!(s1, s2);
    assert_eq!(n1, n2);
    assert_eq!(d1, d2);
    assert_eq!(k1, k2);
    assert_eq!(l1, l2);
    // 2 InterpActors + 2 DecalActors = 4 named actors; 2 decals; 2 skeletal actors.
    assert_eq!(n1.len(), 4);
    assert_eq!(d1.len(), 2);
    assert_eq!(k1.len(), 2);
    assert_eq!(d1[0].width, 128.0);
    assert_eq!(d1[0].height, 64.0);
    assert_eq!(k1[0].skeletal_mesh, "Skels.BannerMesh");
}
