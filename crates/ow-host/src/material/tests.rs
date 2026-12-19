//! Owner: lane H8-MATERIALS. Tests of the material reads on invented values (AGENTS.md rule 9); the last test is the
//! installed-game driver, `#[ignore]`d, writing only under `local/p2/h8-materials/`.

use super::*;
use crate::scene::{MaterialStatus, MaterialTexture, TextureSource};
use std::fmt::Write as _;

fn words(values: &[i32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

#[test]
fn a_cooked_resource_prefix_gives_its_texture_references() {
    // Two empty arrays, a resource int, a 16-byte GUID, a resource int, two references, then opaque bytes.
    let mut tail = words(&[0, 0, 7, 1, 2, 3, 4, 9, 2, -5, 12]);
    tail.extend([0xAB; 10]);
    assert_eq!(cooked_texture_references(&tail), Ok(vec![-5, 12]));
    let mut errors = words(&[1, 0, 7, 1, 2, 3, 4, 9, 0]);
    assert!(cooked_texture_references(&errors).is_err());
    errors = words(&[0, 0, 7, 1, 2, 3, 4, 9, 3, -5]);
    assert_eq!(
        cooked_texture_references(&errors),
        Err("invalid cooked material texture count".to_string())
    );
    assert!(cooked_texture_references(&words(&[0, 0, 7])).is_err());
}

#[test]
fn texture_names_follow_the_tools_suffix_rules() {
    for (name, diffuse) in [
        ("Pkg.Tex.Wall_Dif", true),
        ("Pkg.Tex.Wall_DIFF", true),
        ("Pkg.Tex.Wall_Dif_04", true),
        ("Pkg.Tex.Wall_Diffuse", false),
        ("Pkg.Tex.Wall_N", false),
    ] {
        assert_eq!(is_diffuse_name(name), diffuse, "{name}");
    }
    for (name, auxiliary) in [
        ("Pkg.Tex.Wall_N", true),
        ("Pkg.Tex.Wall_Spec_2", true),
        ("Pkg.Tex.CloudNoise", true),
        ("Pkg.Tex.Wall_Base", false),
        ("Pkg.Tex.Wall_Dif", false),
    ] {
        assert_eq!(is_auxiliary_name(name), auxiliary, "{name}");
    }
    assert!(is_unnamed_sample(
        "MaterialExpressionTextureSampleParameter2D_12"
    ));
    assert!(!is_unnamed_sample(
        "MaterialExpressionTextureSampleParameter2D_"
    ));
    assert!(!is_unnamed_sample("p_Diffuse"));
}

fn texture(path: &str, parameter: Option<&str>, depth: u32) -> MaterialTexture {
    MaterialTexture {
        path: path.to_string(),
        parameter: parameter.map(str::to_string),
        from: TextureSource::Expression,
        depth,
    }
}

fn scene_material(textures: Vec<MaterialTexture>) -> SceneMaterial {
    SceneMaterial {
        class: "Engine.Material".into(),
        parent: None,
        textures,
        two_sided: None,
        status: MaterialStatus::Read,
    }
}

fn info(blend: Blend, cooked: &[&str]) -> MaterialInfo {
    MaterialInfo {
        blend,
        cooked_textures: cooked.iter().map(|s| s.to_string()).collect(),
        ..MaterialInfo::empty()
    }
}

#[test]
fn a_material_with_no_named_diffuse_takes_the_tools_fallbacks_in_order() {
    let planar = |_: &str| Some("Engine.Texture2D".to_string());
    // A named diffuse wins over everything.
    let named = scene_material(vec![texture("T.Named", Some("p_Diffuse"), 0)]);
    assert_eq!(
        diffuse_source(&named, &info(Blend::Opaque, &["T.Other_Dif"]), &planar),
        DiffuseSource::Named
    );
    // A sole unnamed sample parameter whose texture ends in _Dif.
    let unnamed = scene_material(vec![
        texture(
            "T.Wall_Dif_02",
            Some("MaterialExpressionTextureSampleParameter2D_4"),
            0,
        ),
        texture(
            "T.Wall_N",
            Some("MaterialExpressionTextureSampleParameter2D_5"),
            0,
        ),
    ]);
    assert_eq!(
        diffuse_source(&unnamed, &info(Blend::Opaque, &[]), &planar),
        DiffuseSource::Unnamed("T.Wall_Dif_02".into())
    );
    // The cooked list: a sole _Dif texture, whatever the blend.
    let none = scene_material(vec![]);
    assert_eq!(
        diffuse_source(
            &none,
            &info(Blend::Translucent, &["T.A_Dif", "T.A_N"]),
            &planar
        ),
        DiffuseSource::CookedDif("T.A_Dif".into())
    );
    // Two _Dif textures: opaque picks a deterministic primary non-overlay _Dif; translucent refuses to guess.
    assert_eq!(
        diffuse_source(
            &none,
            &info(Blend::Opaque, &["T.SmokePanner_Dif", "T.Concrete_Dif"]),
            &planar
        ),
        DiffuseSource::CookedPrimaryDif("T.Concrete_Dif".into())
    );
    assert_eq!(
        diffuse_source(
            &none,
            &info(Blend::Opaque, &["T.A_Dif", "T.B_Dif"]),
            &planar
        ),
        DiffuseSource::CookedPrimaryDif("T.A_Dif".into())
    );
    assert_eq!(
        diffuse_source(
            &none,
            &info(Blend::Translucent, &["T.A_Dif", "T.B_Dif"]),
            &planar
        ),
        DiffuseSource::None
    );
    // Stem preference when material path is provided.
    assert_eq!(
        diffuse_source_for(
            "Pkg.Mat_ChemTank02",
            &none,
            &info(
                Blend::Opaque,
                &["T.Smoke2_Dif", "T.Generic_Dif", "T.ChemTank02_Dif"]
            ),
            &planar
        ),
        DiffuseSource::CookedPrimaryDif("T.ChemTank02_Dif".into())
    );
    // A sole plain texture, for opaque and masked materials only.
    assert_eq!(
        diffuse_source(
            &none,
            &info(Blend::Masked, &["T.Leaves", "T.Leaves_N"]),
            &planar
        ),
        DiffuseSource::CookedSole("T.Leaves".into())
    );
    assert_eq!(
        diffuse_source(
            &none,
            &info(Blend::Translucent, &["T.Leaves", "T.Leaves_N"]),
            &planar
        ),
        DiffuseSource::None
    );
    // A cube map is not a planar texture.
    let cube = |_: &str| Some("Engine.TextureCube".to_string());
    assert_eq!(
        diffuse_source(&none, &info(Blend::Opaque, &["T.Env_Dif"]), &cube),
        DiffuseSource::None
    );
}

#[test]
fn blend_names_and_the_sky_inputs() {
    assert_eq!(Blend::from_name("BLEND_Masked"), Some(Blend::Masked));
    assert_eq!(Blend::from_name("BLEND_SoftMasked"), None);
    assert!(Blend::Masked.writes_depth() && !Blend::Additive.writes_depth());
    let sky = scene_material(vec![
        texture("T.Strip_Base", Some("Transition_Track"), 1),
        texture("T.Strip_Override", Some("Transition_Track"), 0),
        texture("T.Clouds", Some("clouds"), 1),
    ]);
    let mut i = MaterialInfo::empty();
    i.scalars = vec![
        ("Time_of_Day".into(), 64.0),
        ("sky_brightness".into(), 1.5),
        ("p_CouldBrightness".into(), 0.5),
        ("cloud_cap_opacity".into(), 1.0),
    ];
    let inputs = sky_inputs(&sky, &i).unwrap();
    assert_eq!(
        (inputs.strip.as_str(), inputs.clouds.as_str()),
        ("T.Strip_Override", "T.Clouds")
    );
    assert_eq!(
        (
            inputs.column(),
            inputs.sky_brightness,
            inputs.cloud_brightness
        ),
        (0.25, 1.5, 0.5)
    );
    i.scalars[0].1 = 300.0;
    assert!(
        sky_inputs(&sky, &i).is_none(),
        "a time past the strip is refused"
    );
}

/// `Core.upk` for the store fixture: `Object` with the native `Color` struct (B, G, R, A bytes), and `Package`.
fn store_core() -> Vec<u8> {
    use ow_package::testkit::reflect::Declarations;
    let mut d = Declarations::new(&["Byte"]);
    let object = d.cls("Object", 0);
    d.default_object(object, "Object");
    let color = d.struct_in(object, "Color", 0, None);
    for f in ["A", "R", "G", "B"] {
        d.prop("Byte", color, f, 0);
    }
    let package = d.cls("Package", object);
    d.default_object(package, "Package");
    d.build()
}

/// `Engine.upk` for the store fixture: the material classes with the properties the reads need.
fn store_engine() -> Vec<u8> {
    use ow_package::testkit::reflect::Declarations;
    let mut d = Declarations::new(&["Int", "Float", "Struct", "Object", "Array", "Name"]);
    let core = d.p.add_import("Core", "Package", 0, "Core");
    let object = d.p.add_import("Core", "Class", core, "Object");
    let color = d.p.add_import("Core", "ScriptStruct", object, "Color");
    let interface = d.cls("MaterialInterface", object);
    d.default_object(interface, "MaterialInterface");
    let material = d.cls("Material", interface);
    let input = d.struct_in(material, "ColorMaterialInput", 0, None);
    d.prop("Struct", input, "Constant", color);
    for mask in ["MaskA", "MaskB", "MaskG", "MaskR", "Mask"] {
        d.prop("Int", input, mask, 0);
    }
    d.prop("Object", input, "Expression", object);
    d.prop("Struct", material, "DiffuseColor", input);
    d.array_of(material, "Expressions", "Object", object);
    d.default_object(material, "Material");
    let instance = d.cls("MaterialInstance", interface);
    d.prop("Object", instance, "Parent", interface);
    let scalar = d.struct_in(instance, "ScalarParameterValue", 0, None);
    d.prop("Float", scalar, "ParameterValue", 0);
    d.prop("Name", scalar, "ParameterName", 0);
    d.array_of(instance, "ScalarParameterValues", "Struct", scalar);
    d.default_object(instance, "MaterialInstance");
    let constant = d.cls("MaterialInstanceConstant", instance);
    d.default_object(constant, "MaterialInstanceConstant");
    d.build()
}

/// `Mats.upk`: `Base`, a material whose cooked list names itself (refused); `Inst`, an instance of it with a
/// `Time_of_Day` scalar; `Plain`, a material with an empty cooked list and an unconnected `DiffuseColor` of red 128.
fn store_mats() -> Vec<u8> {
    use ow_package::testkit::PackageBuilder;
    let mut p = PackageBuilder::new_empty();
    p.names(["None"]);
    let engine = p.add_import("Core", "Package", 0, "Engine");
    let material = p.add_import("Core", "Class", engine, "Material");
    let constant = p.add_import("Core", "Class", engine, "MaterialInstanceConstant");
    let colour = |p: &mut PackageBuilder| {
        let mut input = p.struct_tag("Constant", "Color", &[0, 0, 128, 255]);
        input.extend(p.none());
        let mut tags = vec![0u8; 4];
        tags.extend(p.struct_tag("DiffuseColor", "ColorMaterialInput", &input));
        tags.extend(p.none());
        tags
    };
    let mut base = colour(&mut p);
    base.extend(words(&[0, 0, 7, 1, 2, 3, 4, 9, 1, 1]));
    assert_eq!(p.add_export(material, "Base", base), 1);
    let mut scalar = p.name_tag("ParameterName", "Time_of_Day");
    scalar.extend(p.float_tag("ParameterValue", 5.0));
    scalar.extend(p.none());
    let mut inst = vec![0u8; 4];
    inst.extend(p.object_tag("Parent", 1));
    inst.extend(p.array_tag("ScalarParameterValues", 1, &scalar));
    inst.extend(p.none());
    p.add_export(constant, "Inst", inst);
    let mut plain = colour(&mut p);
    plain.extend(words(&[0, 0, 7, 1, 2, 3, 4, 9, 0]));
    p.add_export(material, "Plain", plain);
    p.build()
}

#[test]
fn a_refused_cooked_list_keeps_the_scalars_and_a_constant_is_linear() {
    use ow_defs::identity::IdentityPolicy;
    use ow_object::heap::ObjectSpace;
    let dir = std::env::temp_dir().join(format!("ow-host-material-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let files = [
        ("Core.upk", store_core()),
        ("Engine.upk", store_engine()),
        ("Mats.upk", store_mats()),
    ];
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (*n, b.as_slice())).collect();
    let mut defs = DefStore::from_synthetic(
        &dir,
        &refs,
        IdentityPolicy::FirstInScanOrder,
        ow_core::ParityMode::Off,
    )
    .expect("the store");
    let mut space = ObjectSpace::new();
    let mut scene = Scene::empty("Mats", crate::scene::SceneAssets::new(dir.clone()));
    for path in ["Mats.Inst", "Mats.Plain"] {
        scene.materials.insert(path.into(), scene_material(vec![]));
    }
    let library = MaterialLibrary::read(&mut defs, &mut space, &scene);
    let _ = std::fs::remove_dir_all(&dir);
    // H8 review r2 L2: the cooked list is refused, and the instance's scalar is still there.
    let inst = library.materials.get("Mats.Inst").expect("Mats.Inst");
    assert!(
        inst.error
            .as_deref()
            .is_some_and(|e| e.contains("Mats.Base")),
        "{:?}",
        inst.error
    );
    assert_eq!(inst.scalar("Time_of_Day"), Some(5.0));
    // H8 review r2 L3: an unconnected DiffuseColor of red 128 is linear 0.2195 (byte/255 to the power 2.2).
    match &library
        .materials
        .get("Mats.Plain")
        .expect("Mats.Plain")
        .diffuse
    {
        &DiffuseSource::Constant([r, g, b]) => {
            assert!(
                (r - 0.2195).abs() < 1e-3 && g == 0.0 && b == 0.0,
                "{r} {g} {b}"
            );
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn inspected_color_fallbacks_and_glacier_select_diffuse_normal_emissive() {
    let planar = |_: &str| Some("Engine.Texture2D".to_string());
    let none = scene_material(vec![]);
    let mut moon = info(
        Blend::Opaque,
        &[
            "Prop_MoonBase.Textures.Tiling_SmokePanner2_Dif",
            "Prop_MoonBase.Textures.MoonBase02a_Dif",
            "Prop_MoonBase.Textures.MoonBase02a_Nrm",
            "Prop_MoonBase.Textures.MoonBase02a_Emis",
        ],
    );
    moon.base = Some("Prop_MoonBase.Materials.Mat_MoonBase_02a".into());
    assert_eq!(
        diffuse_source_for(
            "Prop_MoonBase.Materials.Mati_MoonBase_02a",
            &none,
            &moon,
            &planar
        ),
        DiffuseSource::InspectedFallback("Prop_MoonBase.Textures.MoonBase02a_Dif".into())
    );
    assert_eq!(
        resolve_normal_candidates(
            "Prop_MoonBase.Materials.Mati_MoonBase_02a",
            &none,
            &moon,
            &planar
        ),
        vec!["Prop_MoonBase.Textures.MoonBase02a_Nrm".to_string()]
    );
    assert_eq!(
        resolve_emissive_candidates(
            "Prop_MoonBase.Materials.Mati_MoonBase_02a",
            &none,
            &moon,
            &planar
        ),
        vec!["Prop_MoonBase.Textures.MoonBase02a_Emis".to_string()]
    );

    // Glacier primary layer (33 Sanctuary sections).
    let mut glacier = info(
        Blend::Opaque,
        &[
            "Prop_Terrain.Textures.Snow_Dif",
            "Prop_Glacier.Textures.GlacierFront_Dif",
            "Prop_Glacier.Textures.GlacierFront_Nrm",
        ],
    );
    glacier.base = Some("Prop_Glacier.Materials.Mat_Glacier".into());
    assert_eq!(
        diffuse_source_for(
            "Prop_Glacier.Materials.Mati_Glacier2x",
            &none,
            &glacier,
            &planar
        ),
        DiffuseSource::InspectedFallback("Prop_Glacier.Textures.GlacierFront_Dif".into())
    );
    assert_eq!(
        resolve_normal_candidates(
            "Prop_Glacier.Materials.Mati_Glacier2x",
            &none,
            &glacier,
            &planar
        ),
        vec!["Prop_Glacier.Textures.GlacierFront_Nrm".to_string()]
    );

    // Mismatched base must not match an inspected instance fallback.
    let mut wrong_base = moon.clone();
    wrong_base.base = Some("Other.Materials.Mat_Other".into());
    assert!(matches!(
        diffuse_source_for(
            "Prop_MoonBase.Materials.Mati_MoonBase_02a",
            &none,
            &wrong_base,
            &planar
        ),
        DiffuseSource::CookedPrimaryDif(_)
    ));
}

#[test]
fn stub_emissive_black_emissive_and_generic_color_tint_do_not_blow_out() {
    let planar = |_: &str| Some("Engine.Texture2D".to_string());
    let stub_mat = scene_material(vec![
        MaterialTexture {
            path: "Common_Textures.Stub.White_Emis".into(),
            parameter: Some("p_Emissive".into()),
            from: TextureSource::Instance,
            depth: 1,
        },
        MaterialTexture {
            path: "Common_Textures.Stub.Flat_Nrm".into(),
            parameter: Some("p_Normal".into()),
            from: TextureSource::Instance,
            depth: 1,
        },
    ]);
    let mut stub_info = info(
        Blend::Opaque,
        &[
            "Common_Textures.Stub.White_Emis",
            "Common_Textures.Stub.Flat_Nrm",
        ],
    );
    stub_info.emissive_candidates =
        resolve_emissive_candidates("Sanctuary.Mat_Road", &stub_mat, &stub_info, &planar);
    stub_info.normal_candidates =
        resolve_normal_candidates("Sanctuary.Mat_Road", &stub_mat, &stub_info, &planar);
    assert!(
        stub_info.emissive_candidates.is_empty(),
        "stub emissive textures must be excluded"
    );
    assert!(
        stub_info.normal_candidates.is_empty(),
        "stub normal textures must be excluded"
    );
    assert_eq!(
        resolve_emissive_color("Sanctuary.Mat_Road", &stub_info),
        [0.0, 0.0, 0.0]
    );

    // Explicit black EmissiveColor or zero EmissiveIntensity disables emissive even with a real _Emis texture.
    let none = scene_material(vec![]);
    let mut black_emis = info(Blend::Opaque, &["Prop_Signs.Sign_Emis"]);
    black_emis.emissive_candidates =
        resolve_emissive_candidates("Prop_Signs.Mat_Sign", &none, &black_emis, &planar);
    black_emis
        .vectors
        .push(("p_EmissiveColor".into(), [0.0, 0.0, 0.0, 1.0]));
    assert_eq!(
        resolve_emissive_color("Prop_Signs.Mat_Sign", &black_emis),
        [0.0, 0.0, 0.0]
    );

    let mut zero_int = info(Blend::Opaque, &["Prop_Signs.Sign_Emis"]);
    zero_int.emissive_candidates =
        resolve_emissive_candidates("Prop_Signs.Mat_Sign", &none, &zero_int, &planar);
    zero_int
        .vectors
        .push(("p_EmissiveColor".into(), [1.0, 1.0, 1.0, 1.0]));
    zero_int.scalars.push(("p_EmissiveIntensity".into(), 0.0));
    assert_eq!(
        resolve_emissive_color("Prop_Signs.Mat_Sign", &zero_int),
        [0.0, 0.0, 0.0]
    );

    // Generic p_Color / p_Tint parameters must not tint arbitrary lit materials.
    let mut generic_color = info(Blend::Opaque, &["Env.Wall_Dif"]);
    generic_color
        .vectors
        .push(("p_Color".into(), [0.02, 0.02, 0.02, 1.0]));
    generic_color
        .vectors
        .push(("p_Tint".into(), [6.0, 6.0, 6.0, 1.0]));
    assert_eq!(
        resolve_diffuse_tint("Env.Mat_Wall", &generic_color),
        [1.0, 1.0, 1.0]
    );
}

#[test]
fn vector_tints_emissive_regular_fallback_and_reference_parity_invariance() {
    use ow_defs::identity::IdentityPolicy;
    use ow_object::heap::ObjectSpace;
    use ow_package::testkit::reflect::Declarations;
    use ow_package::testkit::{Export, PackageBuilder};

    let f32s = |vals: &[f32]| -> Vec<u8> { vals.iter().flat_map(|v| v.to_le_bytes()).collect() };
    let add = |p: &mut PackageBuilder, class: i32, name: &str, outer: i32, payload: Vec<u8>| {
        let mut e = Export::new(class, name, payload);
        e.outer = outer;
        p.add_export_with(e)
    };

    // Core.upk with Color and LinearColor.
    let core_bytes = {
        let mut d = Declarations::new(&["Byte", "Float"]);
        let object = d.cls("Object", 0);
        d.default_object(object, "Object");
        let color = d.struct_in(object, "Color", 0, None);
        for f in ["A", "R", "G", "B"] {
            d.prop("Byte", color, f, 0);
        }
        let lcolor = d.struct_in(object, "LinearColor", 0, None);
        for f in ["A", "B", "G", "R"] {
            d.prop("Float", lcolor, f, 0);
        }
        let package = d.cls("Package", object);
        d.default_object(package, "Package");
        d.build()
    };

    // Engine.upk with VectorParameterValues, ScalarParameterValues, Texture2D, and vector/scalar expressions.
    let engine_bytes = {
        let mut d = Declarations::new(&["Int", "Float", "Struct", "Object", "Array", "Name"]);
        let core = d.p.add_import("Core", "Package", 0, "Core");
        let object = d.p.add_import("Core", "Class", core, "Object");
        let lcolor = d.p.add_import("Core", "ScriptStruct", object, "LinearColor");
        let texture = d.cls("Texture", object);
        d.default_object(texture, "Texture");
        let tex2d = d.cls("Texture2D", texture);
        d.default_object(tex2d, "Texture2D");
        let interface = d.cls("MaterialInterface", object);
        d.default_object(interface, "MaterialInterface");
        let material = d.cls("Material", interface);
        d.array_of(material, "Expressions", "Object", object);
        d.default_object(material, "Material");
        let instance = d.cls("MaterialInstance", interface);
        d.prop("Object", instance, "Parent", interface);
        let scalar = d.struct_in(instance, "ScalarParameterValue", 0, None);
        d.prop("Float", scalar, "ParameterValue", 0);
        d.prop("Name", scalar, "ParameterName", 0);
        d.array_of(instance, "ScalarParameterValues", "Struct", scalar);
        let vector = d.struct_in(instance, "VectorParameterValue", 0, None);
        d.prop("Struct", vector, "ParameterValue", lcolor);
        d.prop("Name", vector, "ParameterName", 0);
        d.array_of(instance, "VectorParameterValues", "Struct", vector);
        d.default_object(instance, "MaterialInstance");
        let constant = d.cls("MaterialInstanceConstant", instance);
        d.default_object(constant, "MaterialInstanceConstant");
        let expr = d.cls("MaterialExpression", object);
        d.default_object(expr, "MaterialExpression");
        let vparam = d.cls("MaterialExpressionVectorParameter", expr);
        d.prop("Name", vparam, "ParameterName", 0);
        d.prop("Struct", vparam, "DefaultValue", lcolor);
        d.default_object(vparam, "MaterialExpressionVectorParameter");
        d.build()
    };

    // Synthetic package with:
    // - Mat_Base (cooked textures: Brick_Dif, Brick_Nrm, Brick_Emis; base expression default p_diffmod=(1,1,1,1))
    // - Mati_Tinted (parent Mat_Base; overrides p_diffmod=(0.8,0.4,0.2,1), p_EmissiveColor=(0.5,0.25,0.0,1),
    //   p_EmissiveIntensity=2.0)
    // - Mat_FlatColor (empty cooked list; base expression default p_Color=(0.2,0.5,0.7,1))
    // - Prop_SancBuildings.Optimization.Sanc_HLS_Master + Mati_SancBuild4a + Textures.SancBuild4a_Dif
    let mats_bytes = {
        let mut p = PackageBuilder::new_empty();
        p.names(["None"]);
        let core = p.add_import("Core", "Package", 0, "Core");
        let engine = p.add_import("Core", "Package", 0, "Engine");
        let pkg_cls = p.add_import("Core", "Class", core, "Package");
        let mat_cls = p.add_import("Core", "Class", engine, "Material");
        let mic_cls = p.add_import("Core", "Class", engine, "MaterialInstanceConstant");
        let vparam_cls = p.add_import("Core", "Class", engine, "MaterialExpressionVectorParameter");
        let tex_cls = p.add_import("Core", "Class", engine, "Texture2D");

        let tex_payload = |p: &mut PackageBuilder, shade: u8| {
            let mut out = vec![0u8; 4];
            let detail = p.fname("EPixelFormat", 0);
            let value = p.fname("PF_G8", 0);
            out.extend(p.tag_detail("Format", "ByteProperty", &detail, &value));
            out.extend(p.none());
            out.extend(vec![0u8; 16]);
            out.extend(words(&[1, 0, 16, 16, 0]));
            out.extend([shade; 16]);
            out.extend(words(&[4, 4]));
            out
        };

        let make_vec_entry = |p: &mut PackageBuilder, name: &str, rgba: [f32; 4]| {
            let mut e = p.name_tag("ParameterName", name);
            e.extend(p.struct_tag("ParameterValue", "LinearColor", &f32s(&rgba)));
            e.extend(p.none());
            e
        };
        let make_scalar_entry = |p: &mut PackageBuilder, name: &str, v: f32| {
            let mut e = p.name_tag("ParameterName", name);
            e.extend(p.float_tag("ParameterValue", v));
            e.extend(p.none());
            e
        };

        // Exports 1..3: Brick_Dif, Brick_Nrm, Brick_Emis
        let tdif = tex_payload(&mut p, 180);
        let brick_dif = add(&mut p, tex_cls, "Brick_Dif", 0, tdif);
        let tnrm = tex_payload(&mut p, 128);
        let brick_nrm = add(&mut p, tex_cls, "Brick_Nrm", 0, tnrm);
        let temis = tex_payload(&mut p, 220);
        let brick_emis = add(&mut p, tex_cls, "Brick_Emis", 0, temis);

        // Export 4: vector expression p_diffmod = (1, 1, 1, 1)
        let mut expr_base = vec![0u8; 4];
        expr_base.extend(p.name_tag("ParameterName", "p_diffmod"));
        expr_base.extend(p.struct_tag(
            "DefaultValue",
            "LinearColor",
            &f32s(&[1.0, 1.0, 1.0, 1.0]),
        ));
        expr_base.extend(p.none());
        let expr_diffmod = add(&mut p, vparam_cls, "VecExpr_0", 0, expr_base);

        // Export 5: Mat_Base with cooked list [brick_dif, brick_nrm, brick_emis]
        let mut mat_base_bytes = vec![0u8; 4];
        mat_base_bytes.extend(p.array_tag("Expressions", 1, &words(&[expr_diffmod])));
        mat_base_bytes.extend(p.none());
        mat_base_bytes.extend(words(&[
            0, 0, 7, 1, 2, 3, 4, 9, 3, brick_dif, brick_nrm, brick_emis,
        ]));
        let mat_base = add(&mut p, mat_cls, "Mat_Base", 0, mat_base_bytes);

        // Export 6: Mati_Tinted overriding p_diffmod, p_EmissiveColor, p_EmissiveIntensity, plus a NaN vector (ignored)
        let mut vecs = make_vec_entry(&mut p, "p_diffmod", [0.8, 0.4, 0.2, 1.0]);
        vecs.extend(make_vec_entry(&mut p, "p_EmissiveColor", [0.5, 0.25, 0.0, 1.0]));
        vecs.extend(make_vec_entry(&mut p, "BadNan", [f32::NAN, 0.0, 0.0, 1.0]));
        let scs = make_scalar_entry(&mut p, "p_EmissiveIntensity", 2.0);
        let mut inst_bytes = vec![0u8; 4];
        inst_bytes.extend(p.object_tag("Parent", mat_base));
        inst_bytes.extend(p.array_tag("VectorParameterValues", 3, &vecs));
        inst_bytes.extend(p.array_tag("ScalarParameterValues", 1, &scs));
        inst_bytes.extend(p.none());
        add(&mut p, mic_cls, "Mati_Tinted", 0, inst_bytes);

        // Export 7 & 8: Mat_FlatColor with no cooked textures and p_Color = (0.2, 0.5, 0.7, 1.0)
        let mut expr_flat = vec![0u8; 4];
        expr_flat.extend(p.name_tag("ParameterName", "p_Color"));
        expr_flat.extend(p.struct_tag(
            "DefaultValue",
            "LinearColor",
            &f32s(&[0.2, 0.5, 0.7, 1.0]),
        ));
        expr_flat.extend(p.none());
        let expr_color = add(&mut p, vparam_cls, "VecExpr_1", 0, expr_flat);
        let mut flat_bytes = vec![0u8; 4];
        flat_bytes.extend(p.array_tag("Expressions", 1, &words(&[expr_color])));
        flat_bytes.extend(p.none());
        flat_bytes.extend(words(&[0, 0, 7, 1, 2, 3, 4, 9, 0]));
        add(&mut p, mat_cls, "Mat_FlatColor", 0, flat_bytes);

        // Prop_SancBuildings.Optimization.Sanc_HLS_Master + Mati_SancBuild4a + Textures.SancBuild4a_Dif
        let empty_pkg = |p: &mut PackageBuilder| {
            let mut b = vec![0u8; 4];
            b.extend(p.none());
            b
        };
        let b = empty_pkg(&mut p);
        let g_root = add(&mut p, pkg_cls, "Prop_SancBuildings", 0, b);
        let b = empty_pkg(&mut p);
        let g_opt = add(&mut p, pkg_cls, "Optimization", g_root, b);
        let b = empty_pkg(&mut p);
        let g_tex = add(&mut p, pkg_cls, "Textures", g_root, b);
        let mut hls_bytes = vec![0u8; 4];
        hls_bytes.extend(p.none());
        hls_bytes.extend(words(&[0, 0, 7, 1, 2, 3, 4, 9, 0]));
        let hls_master = add(&mut p, mat_cls, "Sanc_HLS_Master", g_opt, hls_bytes);
        let mut hls_inst_bytes = vec![0u8; 4];
        hls_inst_bytes.extend(p.object_tag("Parent", hls_master));
        hls_inst_bytes.extend(p.none());
        add(&mut p, mic_cls, "Mati_SancBuild4a", g_opt, hls_inst_bytes);
        let sanc_dif = tex_payload(&mut p, 99);
        add(&mut p, tex_cls, "SancBuild4a_Dif", g_tex, sanc_dif);

        p.build()
    };

    let dir = std::env::temp_dir().join(format!("ow-host-mat-v1-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let files = [
        ("Core.upk", core_bytes),
        ("Engine.upk", engine_bytes),
        ("Mats.upk", mats_bytes),
    ];
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (*n, b.as_slice())).collect();

    let run_mode = |mode: ow_core::ParityMode, sub: &str| {
        let sub_dir = dir.join(sub);
        let mut defs =
            DefStore::from_synthetic(&sub_dir, &refs, IdentityPolicy::FirstInScanOrder, mode)
                .expect("the store");
        let mut space = ObjectSpace::new();
        let mut scene = Scene::empty("Mats", crate::scene::SceneAssets::new(sub_dir));
        for path in [
            "Mats.Mati_Tinted",
            "Mats.Mat_FlatColor",
            "Prop_SancBuildings.Optimization.Mati_SancBuild4a",
        ] {
            scene.materials.insert(path.into(), scene_material(vec![]));
        }
        let library = MaterialLibrary::read(&mut defs, &mut space, &scene);
        (defs, scene, library)
    };

    let (defs_off, mut scene_off, lib_off) = run_mode(ow_core::ParityMode::Off, "off");
    let (_defs_ref, _scene_ref, lib_ref) = run_mode(ow_core::ParityMode::Reference, "ref");
    // ParityMode::Reference invariance.
    assert_eq!(lib_off.materials, lib_ref.materials);
    assert_eq!(
        lib_off.textures.keys().collect::<Vec<_>>(),
        lib_ref.textures.keys().collect::<Vec<_>>()
    );

    let tinted = lib_off.materials.get("Mats.Mati_Tinted").unwrap();
    assert_eq!(tinted.diffuse, DiffuseSource::CookedDif("Mats.Brick_Dif".into()));
    assert_eq!(tinted.normal_candidates, vec!["Mats.Brick_Nrm".to_string()]);
    assert_eq!(
        tinted.emissive_candidates,
        vec!["Mats.Brick_Emis".to_string()]
    );
    assert_eq!(tinted.diffuse_tint, [0.8, 0.4, 0.2]);
    // Emissive color [0.5, 0.25, 0.0] scaled by p_EmissiveIntensity 2.0.
    assert_eq!(tinted.emissive_color, [1.0, 0.5, 0.0]);
    assert!(tinted.vector("BadNan").is_none(), "non-finite vector rejected");

    let flat = lib_off.materials.get("Mats.Mat_FlatColor").unwrap();
    assert_eq!(flat.diffuse, DiffuseSource::VectorColor([0.2, 0.5, 0.7]));

    let hls = lib_off
        .materials
        .get("Prop_SancBuildings.Optimization.Mati_SancBuild4a")
        .unwrap();
    assert_eq!(
        hls.diffuse,
        DiffuseSource::RegularFallback("Prop_SancBuildings.Textures.SancBuild4a_Dif".into())
    );
    // Register extra library textures into scene and verify Scene::decode_texture succeeds directly!
    lib_off.register_textures_into(&mut scene_off);
    let decoded = scene_off
        .decode_texture(&defs_off, "Prop_SancBuildings.Textures.SancBuild4a_Dif")
        .expect("regular fallback texture decodes via Scene::decode_texture");
    assert_eq!(&decoded.mips[0].rgba[..4], &[99, 99, 99, 255]);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn extract_master_gun_params_reads_compiled_and_shorthand_names() {
    let mut named = DetMap::new();
    named.insert("p_masks".into(), "Weap.Test_Masks".into());
    named.insert("p_pattern".into(), "Weap.Test_Pattern".into());

    // 1. Compiled BL2 parameter names from tools/weapon_paint_model.py.
    let scalars = vec![
        ("p_HighlightsIntensity".into(), 1.35),
        ("p_ShadowsIntensity".into(), 0.85),
        ("p_ReplacePattern".into(), 0.5),
        ("p_ReflectColorScale".into(), 0.75),
        ("p_Wear".into(), 0.6),
        ("p_SpecularPower".into(), 48.0),
    ];
    let vectors = vec![
        ("p_DColor".into(), [0.15, 0.16, 0.18, 1.0]),
        ("p_AColorMidtone".into(), [0.8, 0.2, 0.1, 1.0]),
        ("p_AColorHilight".into(), [1.0, 0.5, 0.3, 1.0]),
        ("p_AColorShadow".into(), [0.3, 0.05, 0.02, 1.0]),
        ("p_BColorMidtone".into(), [0.1, 0.6, 0.2, 1.0]),
        ("p_CColorMidtone".into(), [0.1, 0.2, 0.7, 1.0]),
        ("p_PatternColor".into(), [0.9, 0.85, 0.2, 1.0]),
        ("p_PatternChannelScale".into(), [1.0, 0.5, 0.0, 1.0]),
        ("p_PatternScalePosition".into(), [4.0, 4.0, 0.25, 0.5]),
        ("p_ReflectColor".into(), [0.7, 0.75, 0.8, 1.0]),
        ("p_ReflectionChannelScale".into(), [0.9, 0.4, 0.2, 1.0]),
    ];
    let p = extract_master_gun_params(
        Some("Common_Materials.Weapons.Master_Gun"),
        &named,
        &scalars,
        &vectors,
        [0.0, 0.0, 0.0],
    )
    .expect("Master_Gun params extracted");
    assert!(p.enabled);
    assert_eq!(p.d_color, [0.15, 0.16, 0.18]);
    assert_eq!(p.midtone_a, [0.8, 0.2, 0.1]);
    assert_eq!(p.hilight_a, [1.0, 0.5, 0.3]);
    assert_eq!(p.shadow_a, [0.3, 0.05, 0.02]);
    assert_eq!(p.midtone_b, [0.1, 0.6, 0.2]);
    assert_eq!(p.midtone_c, [0.1, 0.2, 0.7]);
    assert_eq!(p.highlights_intensity, 1.35);
    assert_eq!(p.shadows_intensity, 0.85);
    assert_eq!(p.pattern_color, [0.9, 0.85, 0.2]);
    assert_eq!(p.pattern_channel_scale, [1.0, 0.5, 0.0]);
    assert_eq!(p.pattern_scale_offset, [4.0, 4.0, 0.25, 0.5]);
    assert_eq!(p.replace_pattern, 0.5);
    assert_eq!(p.reflect_color, [0.7, 0.75, 0.8]);
    assert_eq!(p.reflect_channel_scale, [0.9, 0.4, 0.2]);
    assert_eq!(p.reflect_color_scale, 0.75);
    assert_eq!(p.wear, 0.6);
    assert_eq!(p.spec_power, 48.0);

    // 2. Shorthand aliases (`p_MidtoneA`, `p_HilightA`, `p_ShadowA`, `p_PatternScale`, `p_SpecPower`) and clamping.
    let short_scalars = vec![
        ("p_PatternScale".into(), 3.0),
        ("p_SpecPower".into(), 500.0), // clamped to 128
        ("p_Wear".into(), f32::NAN),   // falls back to default 0.35
    ];
    let short_vectors = vec![
        ("p_MidtoneA".into(), [0.4, 0.5, 0.6, 1.0]),
        ("p_HilightA".into(), [0.8, 0.9, 1.0, 1.0]),
        ("p_ShadowA".into(), [0.1, 0.15, 0.2, 1.0]),
    ];
    let p2 = extract_master_gun_params(
        None,
        &DetMap::new(),
        &short_scalars,
        &short_vectors,
        [0.0, 0.2, 0.4],
    )
    .expect("shorthand params extracted");
    assert_eq!(p2.midtone_a, [0.4, 0.5, 0.6]);
    assert_eq!(p2.hilight_a, [0.8, 0.9, 1.0]);
    assert_eq!(p2.shadow_a, [0.1, 0.15, 0.2]);
    assert_eq!(p2.pattern_scale_offset, [3.0, 3.0, 0.0, 0.0]);
    assert_eq!(p2.spec_power, 128.0);
    assert_eq!(p2.wear, 0.35);
    assert_eq!(p2.emissive_color, [0.0, 0.2, 0.4]);

    // 3. Non-Master_Gun material returns None.
    assert!(
        extract_master_gun_params(
            Some("Common_Materials.Environment.Master_World"),
            &DetMap::new(),
            &[("p_SpecPower".into(), 16.0)],
            &[("p_diffmod".into(), [0.8, 0.8, 0.8, 1.0])],
            [0.0; 3],
        )
        .is_none()
    );
}

#[test]
fn decode_mic_static_parameters_parses_switches_and_component_masks_strictly() {
    let names = vec![
        "None".to_string(),
        "sw_FlipDecalOnRightSide".to_string(),
        "p_WeapClassSelect".to_string(),
        "p_PatternChannel".to_string(),
        "p_DecalChannel".to_string(),
    ];
    let mut tail = Vec::new();
    // material_resource: 0 compile errors, 0 dep map, max_dep=0, 16B guid, user_texcoords=2, 1 tex ref,
    // 6 flag words, 1 lookup (16B), trailing_word=0.
    tail.extend(words(&[0, 0, 0]));
    tail.extend([0x11u8; 16]);
    tail.extend(words(&[2, 1, -7]));
    tail.extend(words(&[0, 0, 0, 0, 0, 0]));
    tail.extend(words(&[1, 0, -7]));
    tail.extend(1.0f32.to_le_bytes());
    tail.extend(1.0f32.to_le_bytes());
    tail.extend(words(&[0]));
    // static_parameters: 16B base_material_id, 1 switch, 3 component masks, 0 normals, 0 terrain layers.
    tail.extend([0x22u8; 16]);
    tail.extend(words(&[1]));
    tail.extend(words(&[1, 0, 0, 0])); // sw_FlipDecalOnRightSide = false, override = false
    tail.extend([0x33u8; 16]);
    tail.extend(words(&[3]));
    // p_WeapClassSelect = B (0,0,1,0), override=1
    tail.extend(words(&[2, 0, 0, 0, 1, 0, 1]));
    tail.extend([0x44u8; 16]);
    // p_PatternChannel = R (1,0,0,0), override=1
    tail.extend(words(&[3, 0, 1, 0, 0, 0, 1]));
    tail.extend([0x55u8; 16]);
    // p_DecalChannel = RGB (1,1,1,0), override=0
    tail.extend(words(&[4, 0, 1, 1, 1, 0, 0]));
    tail.extend([0x66u8; 16]);
    // 0 normals, 0 terrain layers.
    tail.extend(words(&[0, 0]));

    let parsed = decode_mic_static_parameters(&tail, &names).expect("valid MIC static tail");
    assert_eq!(
        parsed.switches,
        vec![("sw_FlipDecalOnRightSide".to_string(), false, false)]
    );
    assert_eq!(parsed.component_masks.len(), 3);
    assert_eq!(
        parsed.component_masks[0],
        ("p_WeapClassSelect".to_string(), StaticComponentMask::new(false, false, true, false), true)
    );
    assert_eq!(parsed.component_masks[0].1.single_rgb_channel(), Some(2));
    assert_eq!(parsed.component_masks[1].1.rgb_mask_f32(), [1.0, 0.0, 0.0]);
    assert_eq!(parsed.component_masks[2].1.rgb_mask_f32(), [1.0, 1.0, 1.0]);

    // Leftover byte is refused.
    let mut extra = tail.clone();
    extra.push(0);
    assert!(decode_mic_static_parameters(&extra, &names).is_err());
    // Truncated tail is refused.
    assert!(decode_mic_static_parameters(&tail[..tail.len() - 4], &names).is_err());
    // Non-boolean value in a switch is refused.
    let mut bad_bool = tail.clone();
    let sw_val_off = 3 * 4 + 16 + 3 * 4 + 6 * 4 + 16 + 4 + 4 + 16 + 4 + 8;
    bad_bool[sw_val_off..sw_val_off + 4].copy_from_slice(&2i32.to_le_bytes());
    assert!(decode_mic_static_parameters(&bad_bool, &names).is_err());
}

#[test]
fn base_child_parameter_defaults_reads_omitted_defaults_and_drops_conflicts() {
    use ow_package::package::Package;
    use ow_package::testkit::{PackageBuilder, words as uwords};

    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let mat_cls = b.add_import("Engine", "Class", 0, "Material");
    let sca_cls = b.add_import("Engine", "Class", 0, "MaterialExpressionScalarParameter");
    let vec_cls = b.add_import("Engine", "Class", 0, "MaterialExpressionVectorParameter");

    let mut base_payload = uwords(&[0]);
    base_payload.extend(b.none());
    let base_exp = b.add_export(mat_cls, "ToyMasterGun", base_payload);

    let add_child = |b: &mut PackageBuilder, cls: i32, name: &str, payload: Vec<u8>| -> i32 {
        let idx = b.add_export(cls, name, payload);
        b.set_outer(idx, base_exp);
        idx
    };

    // Explicit scalar: p_HighlightsIntensity = 2.0
    let mut p1 = uwords(&[0]);
    p1.extend(b.name_tag("ParameterName", "p_HighlightsIntensity"));
    p1.extend(b.float_tag("DefaultValue", 2.0));
    p1.extend(b.none());
    let c1 = add_child(&mut b, sca_cls, "ScalarExpr_0", p1);

    // Omitted scalar DefaultValue -> class default 0.0
    let mut p2 = uwords(&[0]);
    p2.extend(b.name_tag("ParameterName", "p_ReplacePattern"));
    p2.extend(b.none());
    let c2 = add_child(&mut b, sca_cls, "ScalarExpr_1", p2);

    // Explicit LinearColor vector (native 16-byte RGBA floats): p_PatternScalePosition = (1, 1, 0, 0)
    let mut lc_body = Vec::new();
    for f in [1.0f32, 1.0, 0.0, 0.0] {
        lc_body.extend(f.to_le_bytes());
    }
    let mut p3 = uwords(&[0]);
    p3.extend(b.name_tag("ParameterName", "p_PatternScalePosition"));
    p3.extend(b.struct_tag("DefaultValue", "LinearColor", &lc_body));
    p3.extend(b.none());
    let c3 = add_child(&mut b, vec_cls, "VecExpr_0", p3);

    // Omitted vector DefaultValue -> class default [0, 0, 0, 1]
    let mut p4 = uwords(&[0]);
    p4.extend(b.name_tag("ParameterName", "p_EmissiveColor"));
    p4.extend(b.none());
    let c4 = add_child(&mut b, vec_cls, "VecExpr_1", p4);

    // Conflicting duplicate scalar name -> omitted from result.
    let mut p5a = uwords(&[0]);
    p5a.extend(b.name_tag("ParameterName", "p_Conflict"));
    p5a.extend(b.float_tag("DefaultValue", 1.0));
    p5a.extend(b.none());
    let c5a = add_child(&mut b, sca_cls, "ScalarExpr_2", p5a);
    let mut p5b = uwords(&[0]);
    p5b.extend(b.name_tag("ParameterName", "p_Conflict"));
    p5b.extend(b.float_tag("DefaultValue", 3.0));
    p5b.extend(b.none());
    let c5b = add_child(&mut b, sca_cls, "ScalarExpr_3", p5b);

    let pkg = Package::from_decoded(Default::default(), "toy_master".into(), b.build()).unwrap();
    let indexed = index_param_child_exports(&pkg);
    let kids = indexed.get(&base_exp).expect("indexed children for base_exp");
    assert_eq!(kids.len(), 6);
    assert!(kids.contains(&(c1, false)) && kids.contains(&(c2, false)) && kids.contains(&(c3, true)) && kids.contains(&(c4, true)));
    let _ = (c5a, c5b);

    let (scalars, vectors) = read_base_child_parameter_defaults(&pkg, kids);
    assert!(scalars.contains(&("p_HighlightsIntensity".to_string(), 2.0)));
    assert!(scalars.contains(&("p_ReplacePattern".to_string(), 0.0)));
    assert!(!scalars.iter().any(|(n, _)| n == "p_Conflict"));
    assert!(vectors.contains(&("p_PatternScalePosition".to_string(), [1.0, 1.0, 0.0, 0.0])));
    assert!(vectors.contains(&("p_EmissiveColor".to_string(), [0.0, 0.0, 0.0, 1.0])));
}

#[test]
fn extract_master_gun_params_with_masks_preserves_static_channels_decal_and_hdr_ranges() {
    let masks = vec![
        ("p_WeapClassSelect".to_string(), StaticComponentMask::new(false, true, false, false)),
        ("p_PatternChannel".to_string(), StaticComponentMask::new(false, false, true, false)),
        ("p_DecalChannel".to_string(), StaticComponentMask::new(false, false, true, false)),
    ];
    let scalars = vec![
        ("p_ShadowsIntensity".to_string(), 8.0),
        ("p_DecalRotate".to_string(), 0.25),
        ("p_UseFullColorDecal".to_string(), 0.0),
        ("p_ReplaceDecal".to_string(), 1.0),
        ("p_ReflectColorScale".to_string(), 1.0),
    ];
    let vectors = vec![
        ("p_DecalColor".to_string(), [5.5, 3.0, 0.5, 1.0]),
        ("p_DecalChannel".to_string(), [0.85, 0.0, 0.0, 1.0]),
        ("p_DecalScalePosition".to_string(), [7.14, 35.15, 0.36, 0.52]),
    ];
    let p = extract_master_gun_params_with_masks(
        Some("Common_Materials.Weapons.Master_Gun"),
        &DetMap::new(),
        &scalars,
        &vectors,
        &masks,
        [0.0; 3],
    )
    .expect("extracted");
    assert_eq!(p.detail_channel, 1);
    assert_eq!(p.pattern_channels, [0.0, 0.0, 1.0]);
    assert_eq!(p.decal_channels, [0.0, 0.0, 1.0]);
    assert_eq!(p.shadows_intensity, 8.0);
    assert_eq!(p.decal_color, [5.5, 3.0, 0.5]);
    assert_eq!(p.decal_channel_scale, [0.85, 0.0, 0.0]);
    assert_eq!(p.decal_scale_offset, [7.14, 35.15, 0.36, 0.52]);
    assert_eq!(p.decal_rotate, 0.25);
    assert_eq!(p.use_full_color_decal, 0.0);
    assert_eq!(p.replace_decal, 1.0);
    assert_eq!(p.diffuse_scale, 0.50);
}

#[test]
fn master_gun_diffuse_scale_calibration_and_hdr_emissive_extraction() {
    // Default and sanitized fallback use calibrated diffuse_scale = 0.50 (WEAPON_VISUALS.md section 8).
    let def = MasterGunGpuParams::default();
    assert_eq!(def.diffuse_scale, 0.50);
    let mut bad = def;
    bad.diffuse_scale = f32::NAN;
    assert_eq!(bad.sanitized().diffuse_scale, 0.50);

    // HDR chrome paint vectors + Fire elemental p_EmissiveColor extract cleanly with diffuse_scale = 0.50.
    let scalars = vec![
        ("p_ReflectColorScale".to_string(), 1.0),
        ("p_EmissiveScale".to_string(), 1.0),
    ];
    let vectors = vec![
        ("p_DColor".to_string(), [1.14, 1.29, 1.68, 1.0]),
        ("p_AColorMidtone".to_string(), [1.37, 1.42, 1.51, 1.0]),
        ("p_BColorHilight".to_string(), [1.75, 2.07, 3.23, 1.0]),
        ("p_ReflectColor".to_string(), [1.896, 2.125, 2.351, 1.0]),
        ("p_EmissiveColor".to_string(), [4.02, 0.27, 0.0, 1.0]),
    ];
    let p = extract_master_gun_params_with_masks(
        Some("Common_Materials.Weapons.Master_Gun"),
        &DetMap::new(),
        &scalars,
        &vectors,
        &[],
        [0.0; 3],
    )
    .expect("extracted");
    assert_eq!(p.diffuse_scale, 0.50);
    assert_eq!(p.emissive_color, [4.02, 0.27, 0.0]);
    assert_eq!(p.reflect_color, [1.896, 2.125, 2.351]);
}

#[test]
fn specular_candidates_color_and_power_extract_from_params_and_cooked_textures() {
    let planar = |_: &str| Some("Engine.Texture2D".to_string());

    // 1. Named specular parameter beats stubs and cooked fallbacks; cooked _Spec/_SPC beats _S.
    let sm = scene_material(vec![
        texture("Common_Textures.Stub.StubWhite_Gray", Some("p_Specular"), 1),
        texture("Prop_Metal.Textures.Pipe_Spec", Some("tex_spec"), 0),
    ]);
    let mut mi = info(
        Blend::Opaque,
        &[
            "Prop_Metal.Textures.Pipe_S",
            "Prop_Metal.Textures.Pipe_SPC",
            "Prop_Metal.Textures.Detail_Spec",
        ],
    );
    mi.specular_candidates = resolve_specular_candidates(&sm, &mi, &planar);
    assert_eq!(
        mi.specular_candidates,
        vec![
            "Prop_Metal.Textures.Pipe_Spec",
            "Prop_Metal.Textures.Pipe_SPC",
            "Prop_Metal.Textures.Pipe_S",
            "Prop_Metal.Textures.Detail_Spec",
        ]
    );
    // Mapped specular default colour [0.25, 0.25, 0.25], default power 24.0.
    assert_eq!(resolve_specular_color(&mi), DEFAULT_MAPPED_SPECULAR_COLOR);
    assert_eq!(resolve_specular_power(&mi), DEFAULT_SPECULAR_POWER);

    // 2. Unmapped baseline dielectric [0.12, 0.12, 0.12].
    let empty_mi = MaterialInfo::empty();
    assert_eq!(resolve_specular_color(&empty_mi), DEFAULT_DIELECTRIC_SPECULAR_COLOR);
    assert_eq!(resolve_specular_power(&empty_mi), DEFAULT_SPECULAR_POWER);

    // 3. p_SpecColor_SpecPow extracts linear RGB and .w specular power clamped to [4.0, 128.0].
    let mut mw = MaterialInfo::empty();
    mw.vectors.push(("p_SpecColor_SpecPow".into(), [0.4, 0.5, 0.6, 15.0]));
    assert_eq!(resolve_specular_color(&mw), [0.4, 0.5, 0.6]);
    assert_eq!(resolve_specular_power(&mw), 15.0);

    // Explicit scalar SpecularPower overrides p_SpecColor_SpecPow.w and clamps to [4.0, 128.0].
    mw.scalars.push(("SpecularPower".into(), 256.0));
    assert_eq!(resolve_specular_power(&mw), MAX_SPECULAR_POWER);
    mw.scalars[0].1 = 1.0;
    assert_eq!(resolve_specular_power(&mw), MIN_SPECULAR_POWER);
}

#[test]
fn disabled_daytime_aurora_is_suppressed_and_sky_cloud_cap_is_calibrated() {
    let planar = |_: &str| Some("Engine.Texture2D".to_string());
    let sm = scene_material(vec![]);
    let mut aurora = info(Blend::Additive, &["FX_ENV_Misc.Textures.Caustic_Dif"]);
    aurora.base = Some(AURORA_MASTER.into());
    aurora.lighting_model = Some("MLM_Unlit".into());
    aurora.scalars.push(("p_EnableAurara".into(), 0.0));

    // Daytime aurora (p_EnableAurara == 0.0) must be suppressed so it never draws a pale-cyan additive arc.
    assert!(is_disabled_aurora(&aurora));
    assert_eq!(
        diffuse_source_for("Mat.DayAurora", &sm, &aurora, &planar),
        DiffuseSource::None
    );

    // Nighttime aurora (p_EnableAurara > 0.0) keeps its diffuse texture cleanly.
    aurora.scalars[0].1 = 1.0;
    assert!(!is_disabled_aurora(&aurora));
    assert_eq!(
        diffuse_source_for("Mat.NightAurora", &sm, &aurora, &planar),
        DiffuseSource::CookedDif("FX_ENV_Misc.Textures.Caustic_Dif".into())
    );

    // Sky cloud-cap opacity calibration scales raw 1.0 by SKY_CLOUD_CAP_SCALE (0.14) and guards non-finite.
    let sky = SkyInputs {
        strip: "T.Strip".into(),
        clouds: "T.Clouds".into(),
        time_of_day: 170.0,
        sky_brightness: 1.0,
        cloud_brightness: 1.0,
        cloud_cap_opacity: 1.0,
    };
    assert!((sky.effective_cloud_cap_opacity() - SKY_CLOUD_CAP_SCALE).abs() < 1e-6);
    let mut bad_sky = sky;
    bad_sky.cloud_cap_opacity = f32::NAN;
    assert_eq!(bad_sky.effective_cloud_cap_opacity(), 0.0);
}

#[test]
fn sanctuary_landmark_hdr_emissive_recipes_resolve_vibrant_hdr_drives() {
    let planar = |_: &str| Some("Engine.Texture2D".to_string());
    let none = scene_material(vec![]);

    let cases: &[(&str, &str, &str, [f32; 3])] = &[
        (
            "Prop_Signs_02.Materials.Mat_SanctuaryMoxxis",
            "Prop_Signs_02.Materials.Mat_SanctuaryMoxxis",
            "Prop_Signs_02.Textures.SanctuaryMoxxis_Mask",
            [4.20, 0.55, 1.35],
        ),
        (
            "Prop_Carnival.Materials.Mati_LightStrips_01",
            "Prop_Carnival.Materials.Mat_LightStrips_01",
            "Prop_Carnival.LightStrip_Comp",
            [4.80, 3.80, 2.40],
        ),
        (
            "Prop_Wiretech.MAT_WireXMasWhite",
            "Prop_Wiretech.MAT_WireXMasWhite",
            "Prop_Wiretech.XmasLightBulbs_Dif",
            [4.00, 2.48, 1.12],
        ),
        (
            "Prop_Electronics.Materials.Mat_WorldMap",
            "Prop_Electronics.Materials.Mat_WorldMap",
            "Prop_Electronics.Textures.WorldMap_Comp",
            [0.55, 2.40, 3.20],
        ),
        (
            "Prop_CustomizationMachine.Materials.Master_CharacterCustomization",
            "Prop_CustomizationMachine.Materials.Master_CharacterCustomization",
            "FX_Shared_Energy.Textures.EnergySwirls_Dif_Tex",
            [0.36, 3.20, 4.40],
        ),
    ];

    for &(mat, base, emis_tex, expected_rgb) in cases {
        let mut mi = info(Blend::Opaque, &[emis_tex]);
        mi.base = Some(base.to_string());
        let cands = resolve_emissive_candidates(mat, &none, &mi, &planar);
        assert_eq!(cands, vec![emis_tex.to_string()], "{mat}");
        let color = resolve_emissive_color(mat, &mi);
        assert_eq!(color, expected_rgb, "{mat}");
        let peak = color[0].max(color[1]).max(color[2]);
        assert!(peak >= 3.0, "{mat} peak {peak} should drive HDR bloom cleanly");
    }

    // Roland's map table uses cyan-teal diffuse tint compensating for R-heavy WorldMap_Comp.
    let mut map_info = info(Blend::Opaque, &["Prop_Electronics.Textures.WorldMap_Comp"]);
    map_info.base = Some("Prop_Electronics.Materials.Mat_WorldMap".into());
    let map_tint = resolve_diffuse_tint("Prop_Electronics.Materials.Mat_WorldMap", &map_info);
    assert_eq!(map_tint, [0.28, 0.85, 0.95]);
    assert!(map_tint[2] > map_tint[1] && map_tint[1] > map_tint[0]);
}

// ------------------------------------------------------------------------------------------ installed driver

/// Sanctuary's materials and lights on the installed game (`OW_BL2_ROOT`): counts by diffuse source, blend mode and
/// lighting model, expression classes, the lights and the lightmap census. Writes `local/p2/h8-materials/report.md`
/// and `materials.tsv` (game-derived, ignored). Run with
/// `cargo test --release -p ow-host --locked -- --ignored sanctuary_materials_on_the_installed_game`.
#[test]
#[ignore = "reads the installed game (OW_BL2_ROOT); writes local/p2/h8-materials/"]
fn sanctuary_materials_on_the_installed_game() {
    use crate::lighting::SceneLights;
    use crate::scene::SceneAssets;
    use ow_defs::identity::IdentityPolicy;
    let root = std::env::var_os("OW_BL2_ROOT").expect("set OW_BL2_ROOT to the install folder");
    let install = crate::find_install(std::path::Path::new(&root)).expect("an install");
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../local/p2/h8-materials");
    std::fs::create_dir_all(&out).expect("the output folder");
    let mut defs = DefStore::open(
        install.cooked.clone(),
        IdentityPolicy::FirstInScanOrder,
        ow_core::ParityMode::Off,
    )
    .expect("the store");
    let mut space = ObjectSpace::new();
    let map = ow_core::PackageName::parse("Sanctuary_P").unwrap();
    let scene = Scene::load(
        &mut defs,
        &mut space,
        &SceneAssets::new(install.cooked.clone()),
        &map,
    )
    .expect("the scene");
    let started = std::time::Instant::now();
    let library = MaterialLibrary::read(&mut defs, &mut space, &scene);
    let read_ms = started.elapsed().as_millis();
    let lights = SceneLights::read(&mut defs, &mut space, &scene);

    let mut r = String::new();
    let _ = writeln!(r, "# H8 materials: Sanctuary_P (local, counts only)");
    let _ = writeln!(r, "material read {read_ms} ms");
    let _ = writeln!(r, "materials {}", library.materials.len());
    let mut tally: ow_core::DetMap<(String, String), usize> = ow_core::DetMap::new();
    let mut tsv = String::new();
    for (path, m) in library.materials.iter() {
        for (what, key) in [
            ("diffuse", m.diffuse.label().to_string()),
            (
                "blend",
                m.blend_name.clone().unwrap_or_else(|| "(none)".into()),
            ),
            (
                "lighting",
                m.lighting_model.clone().unwrap_or_else(|| "(none)".into()),
            ),
            ("two_sided", format!("{:?}", m.two_sided)),
            (
                "error",
                m.error.clone().map_or("none".into(), |_| "some".into()),
            ),
            ("sky", m.sky.is_some().to_string()),
        ] {
            *tally.entry((what.to_string(), key)).or_insert(0) += 1;
        }
        for class in &m.expression_classes {
            *tally
                .entry(("expression".into(), class.clone()))
                .or_insert(0) += 1;
        }
        let _ = writeln!(
            tsv,
            "{path}\t{}\t{}\t{}\t{}\t{}",
            m.diffuse.label(),
            m.diffuse.texture().unwrap_or("-"),
            m.blend_name.as_deref().unwrap_or("-"),
            m.lighting_model.as_deref().unwrap_or("-"),
            m.error.as_deref().unwrap_or("-")
        );
    }
    for ((what, key), n) in &tally {
        let _ = writeln!(r, "  {what}: {key}: {n}");
    }
    let errors: Vec<&str> = library
        .materials
        .values()
        .filter_map(|m| m.error.as_deref())
        .collect();
    for e in errors.iter().take(10) {
        let _ = writeln!(r, "  error example: {e}");
    }
    let _ = writeln!(
        r,
        "textures named only by cooked lists: {}",
        library.textures.len()
    );
    if let Some(sky) = library.materials.values().find_map(|m| m.sky.as_ref()) {
        let _ = writeln!(
            r,
            "sky: strip {} clouds {} time {} column {} brightness {} cloud {} cap {}",
            sky.strip,
            sky.clouds,
            ow_core::fmt::fmt_py_repr(f64::from(sky.time_of_day)),
            ow_core::fmt::fmt_py_repr(f64::from(sky.column())),
            ow_core::fmt::fmt_py_repr(f64::from(sky.sky_brightness)),
            ow_core::fmt::fmt_py_repr(f64::from(sky.cloud_brightness)),
            ow_core::fmt::fmt_py_repr(f64::from(sky.cloud_cap_opacity))
        );
    }
    let f = |v: f32| ow_core::fmt::fmt_py_repr(f64::from(v));
    match &lights.sun {
        Some(s) => {
            let _ = writeln!(
                r,
                "sun ({} found): {}:{} rotation {} {} {} colour {} {} {} brightness {} tags at {} toward {} {} {}",
                lights.suns,
                s.level,
                s.path,
                s.rotation.pitch,
                s.rotation.yaw,
                s.rotation.roll,
                f(s.color[0]),
                f(s.color[1]),
                f(s.color[2]),
                f(s.brightness),
                s.tags_at,
                f(s.toward()[0]),
                f(s.toward()[1]),
                f(s.toward()[2])
            );
        }
        None => {
            let _ = writeln!(r, "sun: none ({} found)", lights.suns);
        }
    }
    match &lights.sky {
        Some(s) => {
            let _ = writeln!(
                r,
                "sky light ({} found): {}:{} colour {} {} {} x {} lower {} {} {} x {}",
                lights.skies,
                s.level,
                s.path,
                f(s.color[0]),
                f(s.color[1]),
                f(s.color[2]),
                f(s.brightness),
                f(s.lower_color[0]),
                f(s.lower_color[1]),
                f(s.lower_color[2]),
                f(s.lower_brightness)
            );
        }
        None => {
            let _ = writeln!(r, "sky light: none ({} found)", lights.skies);
        }
    }
    let l = &lights.lightmaps;
    let _ = writeln!(
        r,
        "lightmaps: LightMapTexture2D {} ShadowMap2D {} ShadowMap1D {} decodable {:?}",
        l.light_map_textures, l.shadow_maps_2d, l.shadow_maps_1d, l.decodable
    );
    for e in &lights.errors {
        let _ = writeln!(r, "  light error: {e}");
    }
    // Per material slot of the plan: its section instances and the nearest instance origin's distance from the first
    // player start, to tell which slots draw what the player-start screenshot shows.
    let plan = crate::draw::DrawPlan::build_with(&scene, Some(&library));
    let start = scene
        .player_starts
        .values()
        .next()
        .map_or([0.0; 3], |p| p.pose.location);
    let mut per_slot: Vec<(usize, f32)> = vec![(0, f32::MAX); plan.slots.len()];
    for batch in &plan.batches {
        let Some(i) = batch.key.material else {
            continue;
        };
        let Some(slot) = per_slot.get_mut(i as usize) else {
            continue;
        };
        for instance in &batch.instances {
            let o = instance.world.cols[3];
            let squared: f64 = (0..3)
                .map(|k| f64::from(o[k] - start[k]) * f64::from(o[k] - start[k]))
                .sum();
            let d = ow_core::num::sqrt_f64(squared) as f32;
            slot.0 += 1;
            slot.1 = slot.1.min(d);
        }
    }
    let mut slots_tsv = String::from(
        "path	diffuse	first texture	constant	blend	unlit	sky	instances	nearest uu	holder
",
    );
    for (slot, (n, d)) in plan.slots.iter().zip(&per_slot) {
        let label = library
            .materials
            .get(slot.path.as_str())
            .map_or("-", |m| m.diffuse.label());
        let holder = slot
            .diffuse
            .first()
            .and_then(|c| library.texture(&scene, &c.path))
            .and_then(|t| t.holder)
            .map_or("-".to_string(), |h| format!("{} {}", h.file, h.export));
        let _ = writeln!(
            slots_tsv,
            "{}	{label}	{}	{}	{:?}	{}	{}	{n}	{}	{holder}",
            slot.path,
            slot.diffuse.first().map_or("-", |c| c.path.as_str()),
            slot.constant.is_some(),
            slot.blend,
            slot.unlit,
            slot.sky.is_some(),
            f(*d)
        );
    }
    std::fs::write(out.join("slots.tsv"), &slots_tsv).expect("slots.tsv");
    std::fs::write(out.join("report.md"), &r).expect("report.md");
    std::fs::write(out.join("materials.tsv"), &tsv).expect("materials.tsv");
    print!("{r}");
}

#[test]
fn inspected_snow_and_igloo_fallbacks_pick_snow_textures_over_blue_ice() {
    // AI-assisted (Antigravity / Gemini 4 Neon). Synthetic verification of inspected fallbacks
    // for Master_IglooWalls, Mat_IciclesNoglow, Mat_GlacierLightEmissiveVertexPaintLight, and
    // Mat_PatchySnow terrain materials.
    let empty_mat = SceneMaterial {
        class: "Engine.Material".into(),
        parent: None,
        textures: Vec::new(),
        two_sided: None,
        status: crate::scene::MaterialStatus::Read,
    };
    let tex2d = |_: &str| Some("Engine.Texture2D".to_string());

    // 1. Master_IglooWalls & Master_IglooWallsNoGlow pick IceBlocks_Dif + IceBlocks_Nrm over Ice_Dif.
    let mut igloo = MaterialInfo::empty();
    igloo.base = Some("Prop_Igloo.Materials.Master_IglooWalls".into());
    igloo.cooked_textures = vec![
        "Prop_Igloo.Textures.IceBlocks_Nrm".into(),
        "Prop_Skybox.MoveMe.Ice_Dif".into(),
        "Prop_Igloo.Textures.IceBlocks_Dif".into(),
        "Prop_Terrain.Textures.Snow_Dif".into(),
    ];
    assert_eq!(
        diffuse_source_for("Prop_Igloo.Materials.Master_IglooWalls", &empty_mat, &igloo, &tex2d),
        DiffuseSource::InspectedFallback("Prop_Igloo.Textures.IceBlocks_Dif".into())
    );
    assert_eq!(
        diffuse_source_for("Prop_Igloo.Materials.Master_IglooWallsNoGlow", &empty_mat, &igloo, &tex2d),
        DiffuseSource::InspectedFallback("Prop_Igloo.Textures.IceBlocks_Dif".into())
    );
    let nrms = resolve_normal_candidates(
        "Prop_Igloo.Materials.Master_IglooWalls",
        &empty_mat,
        &igloo,
        &tex2d,
    );
    assert_eq!(nrms.first().map(String::as_str), Some("Prop_Igloo.Textures.IceBlocks_Nrm"));

    // 2. Mat_IciclesNoglow inherits Mat_Icicles' SnowDrift_01_Dif instead of blue Ice_Dif.
    let mut icicles = MaterialInfo::empty();
    icicles.base = Some("Prop_Icicles.Materials.Mat_Icicles".into());
    icicles.cooked_textures = vec![
        "Prop_Skybox.MoveMe.Ice_Dif".into(),
        "Prop_Aliens.Textures.SnowDrift_01_Dif".into(),
        "Prop_Icicles.Textures.IcicleMultiple_Nrm".into(),
    ];
    assert_eq!(
        diffuse_source_for("Prop_Icicles.Materials.Mat_IciclesNoglow", &empty_mat, &icicles, &tex2d),
        DiffuseSource::InspectedFallback("Prop_Aliens.Textures.SnowDrift_01_Dif".into())
    );

    // 3. Mat_GlacierLightEmissiveVertexPaintLight prefers GlacierFront_Dif over Ice_Dif.
    let mut glac = MaterialInfo::empty();
    glac.base = Some("Env_Glacial.Materials.Mat_GlacierLightEmissiveVertexPaintLight".into());
    glac.cooked_textures = vec![
        "Prop_Skybox.MoveMe.Ice_Dif".into(),
        "Prop_Glacier.Textures.GlacierFront_Dif".into(),
    ];
    assert_eq!(
        diffuse_source_for(
            "Env_Glacial.Materials.Mat_GlacierLightEmissiveVertexPaintLight",
            &empty_mat,
            &glac,
            &tex2d
        ),
        DiffuseSource::InspectedFallback("Prop_Glacier.Textures.GlacierFront_Dif".into())
    );
}

#[test]
fn resolve_snow_overlay_gates_strictly_on_sw_enablesnowontop_and_glacier_bases() {
    // AI-assisted (Antigravity / Gemini 4 Neon). Synthetic verification of data-driven snow overlay.
    let mat_with_snow_tex = SceneMaterial {
        class: "Engine.MaterialInstanceConstant".into(),
        parent: Some("Common_Materials.Environment.Master_Rocks".into()),
        textures: vec![
            crate::scene::MaterialTexture {
                path: "Synth.Rock_Dif".into(),
                parameter: Some("p_Diffuse".into()),
                from: crate::scene::TextureSource::Instance,
                depth: 0,
            },
            crate::scene::MaterialTexture {
                path: "Prop_Terrain.Textures.Snow_Dif".into(),
                parameter: Some("p_SnowDiffuse".into()),
                from: crate::scene::TextureSource::Expression,
                depth: 1,
            },
        ],
        two_sided: None,
        status: crate::scene::MaterialStatus::Read,
    };

    // 1. Non-snow prop with sw_EnableSnowOnTop = false stays completely untouched even with inherited p_SnowDiffuse.
    let mut non_snow = MaterialInfo::empty();
    non_snow.base = Some("Common_Materials.Environment.Master_World".into());
    non_snow.static_switches.push(("sw_EnableSnowOnTop".into(), false));
    non_snow.vectors.push(("p_SnowColor".into(), [1.0, 1.0, 1.0, 1.0]));
    non_snow.vectors.push(("p_SnowAmount".into(), [1.0, 1.0, 1.0, 1.0]));
    assert_eq!(resolve_snow_overlay(&mat_with_snow_tex, &non_snow), [0.0; 4]);

    // 2. Snow rock with sw_EnableSnowOnTop = true + custom p_SnowAmount.z = 1.49 resolves snow overlay.
    let mut snow_rock = non_snow.clone();
    snow_rock.static_switches = vec![("sw_EnableSnowOnTop".into(), true)];
    snow_rock.vectors = vec![
        ("p_SnowColor".into(), [1.0, 0.95, 1.0, 1.0]),
        ("p_SnowAmount".into(), [1.0, 1.0, 1.4914, 1.0]),
    ];
    let ov = resolve_snow_overlay(&mat_with_snow_tex, &snow_rock);
    assert!((ov[0] - SNOW_OVERLAY_BASE_LINEAR[0]).abs() < 1e-5);
    assert!((ov[1] - SNOW_OVERLAY_BASE_LINEAR[1] * 0.95).abs() < 1e-5);
    assert!((ov[2] - SNOW_OVERLAY_BASE_LINEAR[2]).abs() < 1e-5);
    assert!((ov[3] - 1.4914).abs() < 1e-5);

    // 3. Unlit or translucent material never receives world-up snow overlay.
    let mut unlit_snow = snow_rock.clone();
    unlit_snow.lighting_model = Some("MLM_Unlit".into());
    assert_eq!(resolve_snow_overlay(&mat_with_snow_tex, &unlit_snow), [0.0; 4]);
    let mut trans_snow = snow_rock;
    trans_snow.blend = Blend::Translucent;
    assert_eq!(resolve_snow_overlay(&mat_with_snow_tex, &trans_snow), [0.0; 4]);

    // 4. Cooked snow-capped glacier base with Snow_Dif enables snow cap; without Snow_Dif stays 0.
    let empty_mat = SceneMaterial {
        class: "Engine.Material".into(),
        parent: None,
        textures: Vec::new(),
        two_sided: None,
        status: crate::scene::MaterialStatus::Read,
    };
    let mut glacier = MaterialInfo::empty();
    glacier.base = Some("Prop_Glacier.Materials.Mat_GlacierNoEmissive".into());
    glacier.cooked_textures = vec![
        "Prop_Glacier.Textures.GlacierFront_Dif".into(),
        "Prop_Terrain.Textures.Snow_Dif".into(),
    ];
    let gov = resolve_snow_overlay(&empty_mat, &glacier);
    assert_eq!(gov, [SNOW_OVERLAY_BASE_LINEAR[0], SNOW_OVERLAY_BASE_LINEAR[1], SNOW_OVERLAY_BASE_LINEAR[2], 1.0]);
    glacier.cooked_textures.pop();
    assert_eq!(resolve_snow_overlay(&empty_mat, &glacier), [0.0; 4]);
}

#[test]
fn fogsheet_cloudlayer_volumetric_and_nodraw_material_rules() {
    // AI-assisted (Antigravity / Gemini 4 Neon). Synthetic unit tests verifying translucent fogsheet,
    // cloud-layer, volumetric-environment, light-cone, and Master_NoDraw resolution rules.
    let empty_mat = scene_material(vec![]);
    let tex2d = |_: &str| Some("Engine.Texture2D".to_string());

    // 1. Shadow fogsheet (Color = [0, 0, 0, 1], empty cooked list) stays DiffuseSource::None so it
    // never renders as an opaque solid black quad; non-black fogsheet still stays DiffuseSource::None
    // while resolve_diffuse_tint preserves Color * Opacity.
    let mut shadow_fog = MaterialInfo::empty();
    shadow_fog.base = Some(FOGSHEET_MASTER.into());
    shadow_fog.blend = Blend::Translucent;
    shadow_fog.lighting_model = Some("MLM_Unlit".into());
    shadow_fog.scalars = vec![("Opacity".into(), 1.0), ("DepthBias".into(), 100.0)];
    shadow_fog.vectors = vec![("Color".into(), [0.0, 0.0, 0.0, 1.0])];
    assert!(is_fogsheet_material(&shadow_fog));
    assert_eq!(
        diffuse_source_for(
            "Common_Meshes.FogSheets.Mati_FogsheetShadowThick",
            &empty_mat,
            &shadow_fog,
            &tex2d
        ),
        DiffuseSource::None
    );
    assert_eq!(
        resolve_diffuse_tint("Common_Meshes.FogSheets.Mati_FogsheetShadowThick", &shadow_fog),
        [1.0, 1.0, 1.0]
    );

    let mut tinted_fog = shadow_fog.clone();
    tinted_fog.scalars = vec![("Opacity".into(), 0.5)];
    tinted_fog.vectors = vec![("Color".into(), [0.6, 0.7, 0.8, 1.0])];
    assert_eq!(
        diffuse_source_for("Synth.Mati_FogsheetTinted", &empty_mat, &tinted_fog, &tex2d),
        DiffuseSource::InspectedFallback("FX_Shared_Gradients.Textures.Round_Sphere_Dif".into())
    );
    let fog_tint = resolve_diffuse_tint("Synth.Mati_FogsheetTinted", &tinted_fog);
    assert!((fog_tint[0] - 0.30).abs() < 1e-5);
    assert!((fog_tint[1] - 0.35).abs() < 1e-5);
    assert!((fog_tint[2] - 0.40).abs() < 1e-5);

    // 2. CloudLayer materials keep their translucent CookedDif Basic_Dust_Dif (skipped by render.rs
    // translucent_without_alpha rather than turning into opaque yellow-brown cards).
    let mut cloud = MaterialInfo::empty();
    cloud.base = Some("Env_Ice.Materials.Mat_CloudLayer_01".into());
    cloud.blend = Blend::Translucent;
    cloud.lighting_model = Some("MLM_Unlit".into());
    cloud.cooked_textures = vec!["FX_Shared_Smoke.Textures.Basic_Dust_Dif".into()];
    assert_eq!(
        diffuse_source_for("Env_Ice.Materials.Mat_CloudLayer_01", &empty_mat, &cloud, &tex2d),
        DiffuseSource::CookedDif("FX_Shared_Smoke.Textures.Basic_Dust_Dif".into())
    );

    // 3. Mat_VolumetricEnvironment resolves soft radial Round_Sphere_Dif with cooked Color/Opacity/Brightness
    // tint; disabled (Opacity <= 0) or black (Color = 0) stays DiffuseSource::None.
    let mut vol = MaterialInfo::empty();
    vol.base = Some(VOLUMETRIC_ENV_MASTER.into());
    vol.blend = Blend::Additive;
    vol.lighting_model = Some("MLM_Unlit".into());
    vol.scalars = vec![("Opacity".into(), 0.25), ("Brightness".into(), 2.0)];
    vol.vectors = vec![("Color".into(), [1.0, 0.8, 0.6, 1.0])];
    vol.cooked_textures = vec![
        "FX_Shared_Smoke.Textures.Tiling_DisturbanceC_Dif".into(),
        "FX_Shared_Gradients.Textures.Grad_Y_Dif".into(),
        "FX_Shared_Gradients.Textures.Round_Sphere_Dif".into(),
    ];
    assert_eq!(
        diffuse_source_for(
            "Env_Hyperion.Materials.Mat_VolumetricEnvironment_Yellow_INST",
            &empty_mat,
            &vol,
            &tex2d
        ),
        DiffuseSource::InspectedFallback("FX_Shared_Gradients.Textures.Round_Sphere_Dif".into())
    );
    let vt = resolve_diffuse_tint("Env_Hyperion.Materials.Mat_VolumetricEnvironment_Yellow_INST", &vol);
    let expected_scale = 0.25 * 2.0 * 0.22;
    assert!((vt[0] - expected_scale).abs() < 1e-5);
    assert!((vt[1] - 0.8 * expected_scale).abs() < 1e-5);
    assert!((vt[2] - 0.6 * expected_scale).abs() < 1e-5);

    let mut vol_zero = vol.clone();
    vol_zero.scalars = vec![("Opacity".into(), 0.0), ("Brightness".into(), 2.0)];
    assert_eq!(
        diffuse_source_for("Synth.VolDisabled", &empty_mat, &vol_zero, &tex2d),
        DiffuseSource::None
    );
    let mut vol_black = vol;
    vol_black.vectors = vec![("Color".into(), [0.0, 0.0, 0.0, 1.0])];
    assert_eq!(
        diffuse_source_for("Synth.VolBlack", &empty_mat, &vol_black, &tex2d),
        DiffuseSource::None
    );

    // 4. Mat_LightConeMod applies BeamColor * 0.40 soft additive tint.
    let mut cone = MaterialInfo::empty();
    cone.base = Some("Env_Fridge.Materials.Mat_LightConeMod".into());
    cone.blend = Blend::Additive;
    cone.lighting_model = Some("MLM_Unlit".into());
    cone.vectors = vec![("BeamColor".into(), [1.0, 0.8, 1.2, 1.0])];
    let ct = resolve_diffuse_tint("Env_Fridge.Materials.Mati_LightConeMod_LightBlue", &cone);
    assert!((ct[0] - 0.40).abs() < 1e-5);
    assert!((ct[1] - 0.32).abs() < 1e-5);
    assert!((ct[2] - 0.48).abs() < 1e-5);

    // 5. Master_NoDraw with empty cooked list stays DiffuseSource::None.
    let mut nodraw = MaterialInfo::empty();
    nodraw.base = Some(NO_DRAW_MASTER.into());
    nodraw.blend = Blend::Masked;
    nodraw.lighting_model = Some("MLM_Unlit".into());
    assert_eq!(
        diffuse_source_for("Env_Ice.Materials.Mati_IceRoad_Transparent", &empty_mat, &nodraw, &tex2d),
        DiffuseSource::None
    );
}

#[test]
fn inspected_icerock_ice_glacier_swamp_branch_and_eye_fallbacks() {
    // AI-assisted (Antigravity / Gemini 4 Neon). Synthetic unit tests for Master_IceRock, Mat_Ice,
    // Mat_Ice_NoEmissive, Mat_IceFalls, Mat_SolidSnowDeco, glacier base variants, Mati_SwampBranch,
    // and Master_HyperionEye / Mati_ClapTrapLensScripted.
    let empty_mat = scene_material(vec![]);
    let tex2d = |_: &str| Some("Engine.Texture2D".to_string());

    // 1. Master_IceRock and its instances pick Snow_Dif instead of cyan Ice_Dif, preserve instance
    // p_Normal overrides first, and apply p_DiffuseColor tint.
    let den_mat = scene_material(vec![
        texture("Prop_PrimalBeastDen.Textures.PrimalBeastDenBottom_Nrm", Some("p_Normal"), 0),
        texture("Prop_Skybox.MoveMe.Ice_Dif", Some("p_InternalGlowTexture"), 1),
    ]);
    let mut ice_rock = MaterialInfo::empty();
    ice_rock.base = Some("Prop_Skybox.MoveMe.Master_IceRock".into());
    ice_rock.vectors = vec![("p_DiffuseColor".into(), [0.95, 0.99, 1.10, 1.0])];
    ice_rock.cooked_textures = vec![
        "Prop_Skybox.MoveMe.Ice_Nrm".into(),
        "Prop_Skybox.MoveMe.Ice_Dif".into(),
        "Prop_Terrain.Textures.Snow_Dif".into(),
    ];
    for inst in [
        "Prop_Skybox.MoveMe.Master_IceRock",
        "Prop_Skybox.MoveMe.MasterMati_IceRock",
        "Prop_Skybox.MoveMe.Mati_IceRockDenBottom",
        "Prop_Igloo.Materials.Mati_IceBlock",
    ] {
        assert_eq!(
            diffuse_source_for(inst, &den_mat, &ice_rock, &tex2d),
            DiffuseSource::InspectedFallback("Prop_Terrain.Textures.Snow_Dif".into()),
            "{inst}"
        );
        assert_eq!(resolve_diffuse_tint(inst, &ice_rock), [0.95, 0.99, 1.10], "{inst}");
    }
    let nrms = resolve_normal_candidates(
        "Prop_Skybox.MoveMe.Mati_IceRockDenBottom",
        &den_mat,
        &ice_rock,
        &tex2d,
    );
    assert_eq!(
        nrms.first().map(String::as_str),
        Some("Prop_PrimalBeastDen.Textures.PrimalBeastDenBottom_Nrm")
    );

    // 2. Mat_Ice & Mat_Ice_NoEmissive pick SnowDrift_01_Dif over cyan Ice_Dif; Mat_Ice gets frosty tint.
    let mut mat_ice = MaterialInfo::empty();
    mat_ice.base = Some("Prop_Skybox.MoveMe.Mat_Ice".into());
    mat_ice.cooked_textures = vec![
        "Prop_Skybox.MoveMe.Ice_Dif".into(),
        "Prop_Aliens.Textures.SnowDrift_01_Dif".into(),
    ];
    assert_eq!(
        diffuse_source_for("Prop_Skybox.MoveMe.Mat_Ice", &empty_mat, &mat_ice, &tex2d),
        DiffuseSource::InspectedFallback("Prop_Aliens.Textures.SnowDrift_01_Dif".into())
    );
    assert_eq!(
        resolve_diffuse_tint("Prop_Skybox.MoveMe.Mat_Ice", &mat_ice),
        [0.78, 0.88, 0.96]
    );

    let mut ice_no_em = MaterialInfo::empty();
    ice_no_em.base = Some("Test_Carl.Materials.Mat_Ice_NoEmissive".into());
    ice_no_em.cooked_textures = vec![
        "Prop_Skybox.MoveMe.Ice_Dif".into(),
        "Prop_Aliens.Textures.SnowDrift_01_Dif".into(),
    ];
    assert_eq!(
        diffuse_source_for("Test_Carl.Materials.Mat_Ice_NoEmissive", &empty_mat, &ice_no_em, &tex2d),
        DiffuseSource::InspectedFallback("Prop_Aliens.Textures.SnowDrift_01_Dif".into())
    );

    // 3. Mat_IceFalls picks DirtySnow_Dif + Falls_Nrm; Mat_SolidSnowDeco picks SnowDrift_01_Dif + WasteLandRock_Nrm.
    let mut ice_falls = MaterialInfo::empty();
    ice_falls.base = Some("Prop_IcePack.Material.Mat_IceFalls".into());
    ice_falls.cooked_textures = vec![
        "Prop_IcePack.Texture.Falls_Nrm".into(),
        "Prop_Terrain.Textures.DirtySnow_Dif".into(),
        "Prop_Skybox.MoveMe.Ice_Dif".into(),
    ];
    assert_eq!(
        diffuse_source_for("Prop_IcePack.Material.Mat_IceFalls", &empty_mat, &ice_falls, &tex2d),
        DiffuseSource::InspectedFallback("Prop_Terrain.Textures.DirtySnow_Dif".into())
    );
    assert_eq!(
        resolve_normal_candidates("Prop_IcePack.Material.Mat_IceFalls", &empty_mat, &ice_falls, &tex2d)
            .first()
            .map(String::as_str),
        Some("Prop_IcePack.Texture.Falls_Nrm")
    );

    let mut snow_deco = MaterialInfo::empty();
    snow_deco.base = Some("Prop_Skybox.MoveMe.Mat_SolidSnowDeco".into());
    snow_deco.cooked_textures = vec![
        "Prop_Rocks_02.Textures.WasteLandRock_Nrm".into(),
        "Prop_Aliens.Textures.SnowDrift_01_Dif".into(),
        "Prop_Skybox.MoveMe.SlateGravel_Dif".into(),
    ];
    assert_eq!(
        diffuse_source_for("Prop_Skybox.MoveMe.Mat_SolidSnowDeco", &empty_mat, &snow_deco, &tex2d),
        DiffuseSource::InspectedFallback("Prop_Aliens.Textures.SnowDrift_01_Dif".into())
    );

    // 4. Glacier base variants (including Mati_Galcier_Rotate & Mat_GlacierLightEmissive* instances)
    // lock in GlacierFront_Dif + GlacierFront_Nrm.
    for (mat, base) in [
        ("Prop_Glacier.Materials.Mat_GlacierNoEmissive", "Prop_Glacier.Materials.Mat_GlacierNoEmissive"),
        ("Prop_Glacier.Materials.Mat_GlacierNoEmissive_2x", "Prop_Glacier.Materials.Mat_GlacierNoEmissive_2x"),
        ("Prop_Glacier.Materials.Mati_Galcier_Rotate", "Prop_Glacier.Materials.Mat_Glacier_Rotate"),
        ("Env_Glacial.Materials.Mat_GlacierLightEmissive2xFlip", "Env_Glacial.Materials.Mat_GlacierLightEmissive"),
    ] {
        let mut g = MaterialInfo::empty();
        g.base = Some(base.into());
        g.cooked_textures = vec![
            "Prop_Glacier.Textures.GlacierFront_Nrm".into(),
            "Prop_Glacier.Textures.GlacierFront_Dif".into(),
            "Prop_Terrain.Textures.Snow_Dif".into(),
        ];
        assert_eq!(
            diffuse_source_for(mat, &empty_mat, &g, &tex2d),
            DiffuseSource::InspectedFallback("Prop_Glacier.Textures.GlacierFront_Dif".into()),
            "{mat}"
        );
    }

    // 5. Mati_SwampBranch picks WinterWillowRoot_Dif over GrasslandsBarrens_Dif.
    let mut branch = MaterialInfo::empty();
    branch.base = Some("Prop_Trees.Materials.Mat_SwampBranch".into());
    branch.cooked_textures = vec![
        "Prop_Terrain.Textures.GrasslandsBarrens_Dif".into(),
        "Prop_Plants.Textures.WinterWillowRoot_Dif".into(),
    ];
    assert_eq!(
        diffuse_source_for("Prop_Trees.Materials.Mati_SwampBranch", &empty_mat, &branch, &tex2d),
        DiffuseSource::InspectedFallback("Prop_Plants.Textures.WinterWillowRoot_Dif".into())
    );

    // 6. Master_HyperionEye & Mati_ClapTrapLensScripted resolve VectorColor(p_EyeColorA) instead of Death_Dif.
    for eye_path in [
        "Common_Materials.Hyperion.Master_HyperionEye",
        "Char_ClapTrap.Materials.Mati_ClapTrapLensScripted",
    ] {
        let mut eye = MaterialInfo::empty();
        eye.base = Some("Common_Materials.Hyperion.Master_HyperionEye".into());
        eye.blend = Blend::Masked;
        eye.lighting_model = Some("MLM_Unlit".into());
        eye.vectors = vec![("p_EyeColorA".into(), [0.10, 1.25, 1.30, 1.0])];
        eye.cooked_textures = vec!["Common_Materials.Death_Dif".into()];
        assert_eq!(
            diffuse_source_for(eye_path, &empty_mat, &eye, &tex2d),
            DiffuseSource::VectorColor([0.10, 1.25, 1.30]),
            "{eye_path}"
        );
        assert_eq!(resolve_emissive_color(eye_path, &eye), [0.10, 1.25, 1.30]);
    }
}

#[test]
fn resolve_snow_overlay_supports_vertex_painted_snow_rocks_and_keeps_sanctuary_untouched() {
    // AI-assisted (Antigravity / Gemini 4 Neon). Synthetic verification of Master_Rocks sw_VertexPaint
    // snow overlay gating and non-snow Sanctuary material invariance.
    let snow_vp_mat = scene_material(vec![
        texture("Prop_Glacier.Textures.GlacierFront_Dif", Some("p_Diffuse"), 0),
        texture("Prop_Terrain.Textures.Snow_Dif", Some("p_DiffuseVertexPaint"), 0),
        texture("Common_Textures.Stub.StubGray_Gray", Some("p_DiffuseVertexPaint"), 1),
    ]);
    let mut vp_rock = MaterialInfo::empty();
    vp_rock.base = Some("Common_Materials.Environment.Master_Rocks".into());
    vp_rock.static_switches = vec![
        ("sw_VertexPaint".into(), true),
        ("sw_EnableSnowOnTop".into(), false),
    ];
    assert_eq!(
        resolve_snow_overlay(&snow_vp_mat, &vp_rock),
        [
            SNOW_OVERLAY_BASE_LINEAR[0],
            SNOW_OVERLAY_BASE_LINEAR[1],
            SNOW_OVERLAY_BASE_LINEAR[2],
            0.85,
        ]
    );

    // Child overriding p_DiffuseVertexPaint to non-snow or stub stays [0.0; 4].
    let stub_override_mat = scene_material(vec![
        texture("Prop_Rocks.Textures.SlateRock_Dif", Some("p_Diffuse"), 0),
        texture("Common_Textures.Stub.StubGray_Gray", Some("p_DiffuseVertexPaint"), 0),
        texture("Prop_Terrain.Textures.Snow_Dif", Some("p_DiffuseVertexPaint"), 1),
    ]);
    assert_eq!(resolve_snow_overlay(&stub_override_mat, &vp_rock), [0.0; 4]);

    // sw_VertexPaint = false stays [0.0; 4] even when Snow_Dif is attached.
    let mut vp_off = vp_rock.clone();
    vp_off.static_switches = vec![
        ("sw_VertexPaint".into(), false),
        ("sw_EnableSnowOnTop".into(), false),
    ];
    assert_eq!(resolve_snow_overlay(&snow_vp_mat, &vp_off), [0.0; 4]);

    // Non-snow Sanctuary building on Master_World stays strictly [0.0; 4].
    let sanc_building = scene_material(vec![
        texture("Prop_SancBuildings.Textures.SancBuild1a_Dif", Some("p_Diffuse"), 0),
        texture("Prop_Terrain.Textures.Snow_Dif", Some("p_SnowDiffuse"), 1),
    ]);
    let mut sanc_info = MaterialInfo::empty();
    sanc_info.base = Some("Common_Materials.Environment.Master_World".into());
    sanc_info.static_switches = vec![
        ("sw_VertexPaint".into(), false),
        ("sw_EnableSnowOnTop".into(), false),
    ];
    assert_eq!(resolve_snow_overlay(&sanc_building, &sanc_info), [0.0; 4]);
}

#[test]
fn broadened_diffuse_params_resolve_and_reject_normal_mask_specular_textures() {
    // AI-assisted (Antigravity / Gemini 4 Neon). Synthetic verification of broadened UE3/BL2
    // diffuse parameter lookup and strict rejection of normal/bump/specular/mask albedo traps.
    let planar = |t: &str| {
        if t.ends_with("Cube") {
            Some("Engine.TextureCube".to_string())
        } else {
            Some("Engine.Texture2D".to_string())
        }
    };
    let opaque_empty = info(Blend::Opaque, &[]);

    // 1. Direct draw::CHANNEL_NAMES diffuse params resolve Named; broadened UE3/BL2 params resolve ParameterFallback.
    for (param, tex_path) in [
        ("Diffuse", "Synth.WallMain_Dif"),
        ("p_Diffuse", "Synth.SteelMain_Dif"),
        ("Albedo", "Synth.SteelAlbedo"),
    ] {
        let mat = scene_material(vec![texture(tex_path, Some(param), 0)]);
        assert_eq!(
            diffuse_source_for("Synth.Mat_Prop", &mat, &opaque_empty, &planar),
            DiffuseSource::Named,
            "direct channel parameter {param} should resolve Named"
        );
    }
    for (param, tex_path) in [
        ("DiffuseTexture", "Synth.Locker_Dif"),
        ("BaseTexture", "Synth.CabinetBase"),
        ("AlbedoTexture", "Synth.SteelAlbedoTex"),
        ("Color", "Synth.TrimColorTex"),
        ("DetailDiffuse", "Synth.MetalDetail_Dif"),
        ("SnowDiffuse", "Synth.ArcticSnow_Dif"),
        ("IceDiffuse", "Synth.GlacierIce_Dif"),
    ] {
        let mat = scene_material(vec![texture(tex_path, Some(param), 0)]);
        assert_eq!(
            diffuse_source_for("Synth.Mat_Prop", &mat, &opaque_empty, &planar),
            DiffuseSource::ParameterFallback(tex_path.into()),
            "parameter {param} should resolve {tex_path}"
        );
    }

    // 2. Primary DiffuseTexture beats lower-priority DetailDiffuse and ignores non-diffuse siblings.
    let multi = scene_material(vec![
        texture("Synth.Cabinet_Nrm", Some("NormalMap"), 0),
        texture("Synth.Cabinet_Bump", Some("Bump"), 0),
        texture("Synth.Cabinet_Masks", Some("p_Masks"), 0),
        texture("Synth.Cabinet_Spec", Some("Specular"), 0),
        texture("Synth.MetalDetail_Dif", Some("DetailDiffuse"), 0),
        texture("Synth.CabinetPrimary_Dif", Some("DiffuseTexture"), 1),
    ]);
    assert_eq!(
        diffuse_source_for("Synth.Mati_Cabinet", &multi, &opaque_empty, &planar),
        DiffuseSource::ParameterFallback("Synth.CabinetPrimary_Dif".into())
    );

    // 3. Nearer child MIC overrides parent MIC for both same-name and equal-priority aliases.
    let child_override = scene_material(vec![
        texture("Synth.ParentSteel_Dif", Some("DiffuseTexture"), 2),
        texture("Synth.ChildLocker_Dif", Some("BaseTexture"), 0),
    ]);
    assert_eq!(
        diffuse_source_for("Synth.Mati_ChildLocker", &child_override, &opaque_empty, &planar),
        DiffuseSource::ParameterFallback("Synth.ChildLocker_Dif".into())
    );

    // 4. Normal, bump, specular, and mask parameters & textures are NEVER picked as diffuse albedo.
    let only_non_diffuse_params = scene_material(vec![
        texture("Synth.Cabinet_Nrm", Some("Normal"), 0),
        texture("Synth.Cabinet_NormalMap", Some("NormalMap"), 0),
        texture("Synth.Cabinet_Norm", Some("p_Normal"), 0),
        texture("Synth.Cabinet_Bump", Some("Bump"), 0),
        texture("Synth.Cabinet_Spec", Some("Specular"), 0),
        texture("Synth.Cabinet_Mask", Some("Mask"), 0),
        texture("Synth.Cabinet_Masks", Some("p_Masks"), 0),
    ]);
    assert_eq!(
        diffuse_source_for("Synth.Mati_OnlyAux", &only_non_diffuse_params, &opaque_empty, &planar),
        DiffuseSource::None
    );

    // Even if a normal/mask/specular/stub/cube texture is mistakenly wired into a diffuse parameter,
    // it must be rejected.
    for bad_tex in [
        "Synth.Cabinet_Nrm",
        "Synth.Cabinet_Norm",
        "Synth.Cabinet_Normal",
        "Synth.Cabinet_Bump",
        "Synth.Cabinet_Spec",
        "Synth.Cabinet_SPC",
        "Synth.Cabinet_S",
        "Synth.Cabinet_Mask",
        "Synth.Cabinet_Masks",
        "Common_Textures.Stub.StubGrey",
        "Synth.EnvReflection_Cube",
    ] {
        let bad_mat = scene_material(vec![texture(bad_tex, Some("DiffuseTexture"), 0)]);
        assert_eq!(
            diffuse_source_for("Synth.Mati_BadTex", &bad_mat, &opaque_empty, &planar),
            DiffuseSource::None,
            "{bad_tex} must never be accepted as diffuse albedo"
        );
    }

    // Cooked-list fallback must also reject _Masks, _SPC, _Norm, _Bump, _S so CookedSole never
    // picks a packed mask or normal map.
    let aux_cooked = info(
        Blend::Opaque,
        &[
            "Synth.Cabinet_Norm",
            "Synth.Cabinet_Bump",
            "Synth.Cabinet_Masks",
            "Synth.Cabinet_SPC",
            "Synth.Cabinet_S",
            "Synth.Cabinet_Glow",
        ],
    );
    assert_eq!(
        diffuse_source_for("Synth.Mati_AuxCooked", &scene_material(vec![]), &aux_cooked, &planar),
        DiffuseSource::None
    );

    // A stub in p_Diffuse must not block a real DiffuseTexture or cooked _Dif.
    let stub_plus_real = scene_material(vec![
        texture("Common_Textures.Stub.StubGrey", Some("p_Diffuse"), 0),
        texture("Synth.RealLocker_Dif", Some("DiffuseTexture"), 1),
    ]);
    assert_eq!(
        diffuse_source_for("Synth.Mati_StubOverridden", &stub_plus_real, &opaque_empty, &planar),
        DiffuseSource::ParameterFallback("Synth.RealLocker_Dif".into())
    );

    // Explicit `_Dif` asset whose subject happens to mention "Mask" stays allowed as diffuse.
    let subject_mask_dif = scene_material(vec![texture(
        "Synth.BanditMask_Dif",
        Some("DiffuseTexture"),
        0,
    )]);
    assert_eq!(
        diffuse_source_for("Synth.Mati_Bandit", &subject_mask_dif, &opaque_empty, &planar),
        DiffuseSource::ParameterFallback("Synth.BanditMask_Dif".into())
    );
}

#[test]
fn multi_hop_mic_chain_diffuse_resolution_cycle_safety_and_peach_fallback_suppression() {
    // AI-assisted (Antigravity / Gemini 4 Neon). End-to-end synthetic DefStore verification of:
    // - 3-hop MaterialInstanceConstant parent chain diffuse texture inheritance & override,
    // - unparameterized MaterialExpressionTextureSample diffuse recovery,
    // - 2-hop and self-parent cycle detection (terminating cleanly without hanging or losing params),
    // - bright peach/pink/magenta/white untextured placeholder rejection -> grounded neutral fallback.
    use ow_defs::identity::IdentityPolicy;
    use ow_object::heap::ObjectSpace;
    use ow_package::testkit::reflect::Declarations;
    use ow_package::testkit::{Export, PackageBuilder};

    let f32s = |vals: &[f32]| -> Vec<u8> { vals.iter().flat_map(|v| v.to_le_bytes()).collect() };
    let add = |p: &mut PackageBuilder, class: i32, name: &str, outer: i32, payload: Vec<u8>| {
        let mut e = Export::new(class, name, payload);
        e.outer = outer;
        p.add_export_with(e)
    };

    let core_bytes = {
        let mut d = Declarations::new(&["Byte", "Float"]);
        let object = d.cls("Object", 0);
        d.default_object(object, "Object");
        let color = d.struct_in(object, "Color", 0, None);
        for f in ["A", "R", "G", "B"] {
            d.prop("Byte", color, f, 0);
        }
        let lcolor = d.struct_in(object, "LinearColor", 0, None);
        for f in ["A", "B", "G", "R"] {
            d.prop("Float", lcolor, f, 0);
        }
        let package = d.cls("Package", object);
        d.default_object(package, "Package");
        d.build()
    };

    let engine_bytes = {
        let mut d = Declarations::new(&["Int", "Float", "Struct", "Object", "Array", "Name"]);
        let core = d.p.add_import("Core", "Package", 0, "Core");
        let object = d.p.add_import("Core", "Class", core, "Object");
        let lcolor = d.p.add_import("Core", "ScriptStruct", object, "LinearColor");
        let texture = d.cls("Texture", object);
        d.default_object(texture, "Texture");
        let tex2d = d.cls("Texture2D", texture);
        d.default_object(tex2d, "Texture2D");
        let interface = d.cls("MaterialInterface", object);
        d.default_object(interface, "MaterialInterface");
        let material = d.cls("Material", interface);
        d.array_of(material, "Expressions", "Object", object);
        d.default_object(material, "Material");
        let instance = d.cls("MaterialInstance", interface);
        d.prop("Object", instance, "Parent", interface);
        let scalar = d.struct_in(instance, "ScalarParameterValue", 0, None);
        d.prop("Float", scalar, "ParameterValue", 0);
        d.prop("Name", scalar, "ParameterName", 0);
        d.array_of(instance, "ScalarParameterValues", "Struct", scalar);
        let vector = d.struct_in(instance, "VectorParameterValue", 0, None);
        d.prop("Struct", vector, "ParameterValue", lcolor);
        d.prop("Name", vector, "ParameterName", 0);
        d.array_of(instance, "VectorParameterValues", "Struct", vector);
        let tex_param = d.struct_in(instance, "TextureParameterValue", 0, None);
        d.prop("Object", tex_param, "ParameterValue", texture);
        d.prop("Name", tex_param, "ParameterName", 0);
        d.array_of(instance, "TextureParameterValues", "Struct", tex_param);
        d.default_object(instance, "MaterialInstance");
        let constant = d.cls("MaterialInstanceConstant", instance);
        d.default_object(constant, "MaterialInstanceConstant");
        let expr = d.cls("MaterialExpression", object);
        d.default_object(expr, "MaterialExpression");
        let tex_sample = d.cls("MaterialExpressionTextureSample", expr);
        d.prop("Object", tex_sample, "Texture", texture);
        d.default_object(tex_sample, "MaterialExpressionTextureSample");
        d.build()
    };

    let mats_bytes = {
        let mut p = PackageBuilder::new_empty();
        p.names(["None"]);
        let engine = p.add_import("Core", "Package", 0, "Engine");
        let mat_cls = p.add_import("Core", "Class", engine, "Material");
        let mic_cls = p.add_import("Core", "Class", engine, "MaterialInstanceConstant");
        let tex_cls = p.add_import("Core", "Class", engine, "Texture2D");
        let sample_cls = p.add_import("Core", "Class", engine, "MaterialExpressionTextureSample");

        let tex_payload = |p: &mut PackageBuilder, shade: u8| {
            let mut out = vec![0u8; 4];
            let detail = p.fname("EPixelFormat", 0);
            let value = p.fname("PF_G8", 0);
            out.extend(p.tag_detail("Format", "ByteProperty", &detail, &value));
            out.extend(p.none());
            out.extend(vec![0u8; 16]);
            out.extend(words(&[1, 0, 16, 16, 0]));
            out.extend([shade; 16]);
            out.extend(words(&[4, 4]));
            out
        };
        let make_tex_entry = |p: &mut PackageBuilder, name: &str, tex_export: i32| {
            let mut e = p.name_tag("ParameterName", name);
            e.extend(p.object_tag("ParameterValue", tex_export));
            e.extend(p.none());
            e
        };
        let make_vec_entry = |p: &mut PackageBuilder, name: &str, rgba: [f32; 4]| {
            let mut e = p.name_tag("ParameterName", name);
            e.extend(p.struct_tag("ParameterValue", "LinearColor", &f32s(&rgba)));
            e.extend(p.none());
            e
        };
        let make_scalar_entry = |p: &mut PackageBuilder, name: &str, v: f32| {
            let mut e = p.name_tag("ParameterName", name);
            e.extend(p.float_tag("ParameterValue", v));
            e.extend(p.none());
            e
        };

        // Textures
        let t_steel = tex_payload(&mut p, 120);
        let steel_dif = add(&mut p, tex_cls, "SteelBase_Dif", 0, t_steel);
        let t_nrm = tex_payload(&mut p, 128);
        let steel_nrm = add(&mut p, tex_cls, "SteelBase_Nrm", 0, t_nrm);
        let t_masks = tex_payload(&mut p, 90);
        let steel_masks = add(&mut p, tex_cls, "SteelBase_Masks", 0, t_masks);
        let t_slab = tex_payload(&mut p, 140);
        let slab_dif = add(&mut p, tex_cls, "ConcreteSlab_Dif", 0, t_slab);
        let t_cycle = tex_payload(&mut p, 110);
        let cycle_dif = add(&mut p, tex_cls, "CycleMetal_Dif", 0, t_cycle);

        // Base material with empty cooked list (forces chain TextureParameterValues lookup)
        let mut base_empty = vec![0u8; 4];
        base_empty.extend(p.none());
        base_empty.extend(words(&[0, 0, 7, 1, 2, 3, 4, 9, 0]));
        let mat_master = add(&mut p, mat_cls, "Mat_IndustrialMaster", 0, base_empty);

        // 3-hop chain: Leaf_MetalLocker -> Mid_Cabinet -> Top_Steel -> Mat_IndustrialMaster
        let mut top_texs = make_tex_entry(&mut p, "DiffuseTexture", steel_dif);
        top_texs.extend(make_tex_entry(&mut p, "NormalMap", steel_nrm));
        let mut top_bytes = vec![0u8; 4];
        top_bytes.extend(p.object_tag("Parent", mat_master));
        top_bytes.extend(p.array_tag("TextureParameterValues", 2, &top_texs));
        top_bytes.extend(p.none());
        let top_mic = add(&mut p, mic_cls, "Mati_TopSteel", 0, top_bytes);

        let mid_texs = make_tex_entry(&mut p, "p_Masks", steel_masks);
        let mut mid_bytes = vec![0u8; 4];
        mid_bytes.extend(p.object_tag("Parent", top_mic));
        mid_bytes.extend(p.array_tag("TextureParameterValues", 1, &mid_texs));
        mid_bytes.extend(p.none());
        let mid_mic = add(&mut p, mic_cls, "Mati_MidCabinet", 0, mid_bytes);

        let mut leaf_bytes = vec![0u8; 4];
        leaf_bytes.extend(p.object_tag("Parent", mid_mic));
        leaf_bytes.extend(p.none());
        add(&mut p, mic_cls, "Mati_LeafLocker", 0, leaf_bytes);

        // Unparameterized MaterialExpressionTextureSample on a base Material
        let mut expr_bytes = vec![0u8; 4];
        expr_bytes.extend(p.object_tag("Texture", slab_dif));
        expr_bytes.extend(p.none());
        let sample_expr = add(&mut p, sample_cls, "TexSample_0", 0, expr_bytes);
        let mut slab_mat = vec![0u8; 4];
        slab_mat.extend(p.array_tag("Expressions", 1, &words(&[sample_expr])));
        slab_mat.extend(p.none());
        slab_mat.extend(words(&[0, 0, 7, 1, 2, 3, 4, 9, 0]));
        let slab_mat_idx = add(&mut p, mat_cls, "Mat_ExprSampleSlab", 0, slab_mat);

        // 2-hop parent cycle: CycleA -> CycleB -> CycleA (export indices follow slab_mat_idx sequentially).
        let idx_a = slab_mat_idx + 1;
        let idx_b = idx_a + 1;
        let cyc_a_tex = make_tex_entry(&mut p, "DiffuseTexture", cycle_dif);
        let cyc_a_sc = make_scalar_entry(&mut p, "SpecularPower", 40.0);
        let mut cyc_a_bytes = vec![0u8; 4];
        cyc_a_bytes.extend(p.object_tag("Parent", idx_b));
        cyc_a_bytes.extend(p.array_tag("TextureParameterValues", 1, &cyc_a_tex));
        cyc_a_bytes.extend(p.array_tag("ScalarParameterValues", 1, &cyc_a_sc));
        cyc_a_bytes.extend(p.none());
        assert_eq!(add(&mut p, mic_cls, "Mati_CycleA", 0, cyc_a_bytes), idx_a);

        let cyc_b_vec = make_vec_entry(&mut p, "p_Color", [0.22, 0.28, 0.34, 1.0]);
        let mut cyc_b_bytes = vec![0u8; 4];
        cyc_b_bytes.extend(p.object_tag("Parent", idx_a));
        cyc_b_bytes.extend(p.array_tag("VectorParameterValues", 1, &cyc_b_vec));
        cyc_b_bytes.extend(p.none());
        assert_eq!(add(&mut p, mic_cls, "Mati_CycleB", 0, cyc_b_bytes), idx_b);

        // Self-cycle MIC: SelfLoop -> SelfLoop
        let idx_self = idx_b + 1;
        let mut self_bytes = vec![0u8; 4];
        self_bytes.extend(p.object_tag("Parent", idx_self));
        self_bytes.extend(p.none());
        assert_eq!(add(&mut p, mic_cls, "Mati_SelfLoop", 0, self_bytes), idx_self);

        // Untextured metal cabinet with bright peach p_Color = [0.95, 0.58, 0.44, 1.0] -> must NOT
        // emit peach; must fall back to grounded weathered industrial steel!
        let peach_vec = make_vec_entry(&mut p, "p_Color", [0.95, 0.58, 0.44, 1.0]);
        let mut peach_cab_bytes = vec![0u8; 4];
        peach_cab_bytes.extend(p.object_tag("Parent", mat_master));
        peach_cab_bytes.extend(p.array_tag("VectorParameterValues", 1, &peach_vec));
        peach_cab_bytes.extend(p.none());
        add(&mut p, mic_cls, "Mati_PeachCabinet", 0, peach_cab_bytes);

        // Untextured concrete slab with hot magenta p_DiffuseColor = [1.0, 0.0, 1.0, 1.0] -> grounded slate!
        let mag_vec = make_vec_entry(&mut p, "p_DiffuseColor", [1.0, 0.0, 1.0, 1.0]);
        let mut mag_slab_bytes = vec![0u8; 4];
        mag_slab_bytes.extend(p.object_tag("Parent", mat_master));
        mag_slab_bytes.extend(p.array_tag("VectorParameterValues", 1, &mag_vec));
        mag_slab_bytes.extend(p.none());
        add(&mut p, mic_cls, "Mati_MagentaConcreteSlab", 0, mag_slab_bytes);

        // Untextured glacial ice with identity white p_Color = [1.0, 1.0, 1.0, 1.0] -> grounded ice tone!
        let white_vec = make_vec_entry(&mut p, "p_Color", [1.0, 1.0, 1.0, 1.0]);
        let mut white_ice_bytes = vec![0u8; 4];
        white_ice_bytes.extend(p.object_tag("Parent", mat_master));
        white_ice_bytes.extend(p.array_tag("VectorParameterValues", 1, &white_vec));
        white_ice_bytes.extend(p.none());
        add(&mut p, mic_cls, "Mati_UntexturedIceSheet", 0, white_ice_bytes);

        p.build()
    };

    let dir = std::env::temp_dir().join(format!("ow-host-wc7-chain-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let files = [
        ("Core.upk", core_bytes),
        ("Engine.upk", engine_bytes),
        ("ChainMats.upk", mats_bytes),
    ];
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (*n, b.as_slice())).collect();
    let mut defs = DefStore::from_synthetic(
        &dir,
        &refs,
        IdentityPolicy::FirstInScanOrder,
        ow_core::ParityMode::Off,
    )
    .expect("synthetic chain store");
    let mut space = ObjectSpace::new();
    let mut scene = Scene::empty("ChainMats", crate::scene::SceneAssets::new(dir.clone()));
    for path in [
        "ChainMats.Mati_LeafLocker",
        "ChainMats.Mat_ExprSampleSlab",
        "ChainMats.Mati_CycleA",
        "ChainMats.Mati_SelfLoop",
        "ChainMats.Mati_PeachCabinet",
        "ChainMats.Mati_MagentaConcreteSlab",
        "ChainMats.Mati_UntexturedIceSheet",
    ] {
        scene.materials.insert(path.into(), scene_material(vec![]));
    }

    let mut library = MaterialLibrary::read(&mut defs, &mut space, &scene);

    // 1. 3-hop MIC parent chain resolves inherited DiffuseTexture and normal without picking p_Masks.
    let leaf = library.materials.get("ChainMats.Mati_LeafLocker").unwrap();
    assert_eq!(
        leaf.diffuse,
        DiffuseSource::ParameterFallback("ChainMats.SteelBase_Dif".into())
    );
    assert_eq!(leaf.diffuse.texture(), Some("ChainMats.SteelBase_Dif"));
    assert_eq!(leaf.normal_candidates, vec!["ChainMats.SteelBase_Nrm".to_string()]);
    assert!(leaf.error.is_none(), "unexpected error: {:?}", leaf.error);

    // 2. Unparameterized MaterialExpressionTextureSample resolves ConcreteSlab_Dif.
    let expr_slab = library.materials.get("ChainMats.Mat_ExprSampleSlab").unwrap();
    assert_eq!(
        expr_slab.diffuse,
        DiffuseSource::Unnamed("ChainMats.ConcreteSlab_Dif".into())
    );

    // 3. 2-hop parent cycle terminates immediately with cycle error while retaining collected params & diffuse.
    let cyc_a = library.materials.get("ChainMats.Mati_CycleA").unwrap();
    assert!(
        cyc_a.error.as_deref().is_some_and(|e| e.contains("cycle")),
        "expected cycle error, got {:?}",
        cyc_a.error
    );
    assert_eq!(cyc_a.scalar("SpecularPower"), Some(40.0));
    assert_eq!(cyc_a.vector("p_Color"), Some([0.22, 0.28, 0.34, 1.0]));
    assert_eq!(
        cyc_a.diffuse,
        DiffuseSource::ParameterFallback("ChainMats.CycleMetal_Dif".into())
    );

    // Self-loop also terminates cleanly and resolves grounded neutral fallback rather than looping.
    let self_loop = library.materials.get("ChainMats.Mati_SelfLoop").unwrap();
    assert!(
        self_loop.error.as_deref().is_some_and(|e| e.contains("cycle")),
        "expected self-cycle error, got {:?}",
        self_loop.error
    );
    assert!(matches!(self_loop.diffuse, DiffuseSource::FallbackNeutral(_)));

    // Skinned material resolution over cyclic MIC chain also terminates cleanly without duplicates.
    let skinned_cyc = library.resolve_skinned_material(&mut defs, &mut space, &scene, "ChainMats.Mati_CycleA");
    assert_eq!(skinned_cyc.diffuse.len(), 1);
    assert_eq!(skinned_cyc.diffuse[0].path, "ChainMats.CycleMetal_Dif");

    // 4. Peach/magenta/white placeholder untextured slabs fall back to grounded weathered neutral tones.
    for (mat_path, expected_kind) in [
        ("ChainMats.Mati_PeachCabinet", FallbackSurfaceKind::IndustrialMetal),
        ("ChainMats.Mati_MagentaConcreteSlab", FallbackSurfaceKind::ConcreteSlate),
        ("ChainMats.Mati_UntexturedIceSheet", FallbackSurfaceKind::GlacialIce),
    ] {
        let m = library.materials.get(mat_path).unwrap();
        let expected_rgb = fallback_surface_tint(expected_kind);
        assert_eq!(
            m.diffuse,
            DiffuseSource::FallbackNeutral(expected_rgb),
            "{mat_path} should reject placeholder colour and emit grounded {expected_kind:?}"
        );
        assert_eq!(m.diffuse.constant_color(), Some(expected_rgb));
        assert!(
            !is_placeholder_peach_or_pink(expected_rgb),
            "fallback colour for {mat_path} must never look peach/pink: {expected_rgb:?}"
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn fallback_surface_classifier_produces_grounded_muted_tones_and_never_peach_or_magenta() {
    // AI-assisted (Antigravity / Gemini 4 Neon). Synthetic verification of untextured fallback
    // surface classification and placeholder peach/pink/salmon/magenta detection.
    assert!(is_placeholder_peach_or_pink([0.95, 0.58, 0.44])); // bright peach
    assert!(is_placeholder_peach_or_pink([0.88, 0.34, 0.25])); // salmon
    assert!(is_placeholder_peach_or_pink([1.0, 0.42, 0.56])); // pastel pink
    assert!(is_placeholder_peach_or_pink([1.0, 0.0, 1.0])); // hot magenta
    assert!(is_placeholder_peach_or_pink([1.6, 1.1, 0.9])); // over-bright lit slab
    assert!(is_placeholder_peach_or_pink([f32::NAN, 0.2, 0.2]));

    // Grounded muted colours must NOT be flagged as placeholders.
    assert!(!is_placeholder_peach_or_pink([0.20, 0.50, 0.70]));
    assert!(!is_placeholder_peach_or_pink([0.2195, 0.0, 0.0]));
    assert!(!is_placeholder_peach_or_pink([0.16, 0.18, 0.20]));

    let cases: &[(&str, Option<&str>, FallbackSurfaceKind)] = &[
        (
            "Prop_SancBuildings.Materials.Mati_MetalCabinet_01",
            Some("Common_Materials.Environment.Master_World"),
            FallbackSurfaceKind::IndustrialMetal,
        ),
        (
            "Env_Ice.Materials.Mati_LockerDoor",
            Some("Common_Materials.Environment.Master_World"),
            FallbackSurfaceKind::IndustrialMetal,
        ),
        (
            "Env_Sanctuary.Materials.Mat_ConcreteSlab",
            None,
            FallbackSurfaceKind::ConcreteSlate,
        ),
        (
            "Prop_Buildings.Materials.Mat_OfficeWall",
            None,
            FallbackSurfaceKind::ConcreteSlate,
        ),
        (
            "Prop_Shack.Materials.Mat_WeatheredPlank",
            None,
            FallbackSurfaceKind::WeatheredWood,
        ),
        (
            "Env_Glacial.Materials.Mat_SnowDrift",
            None,
            FallbackSurfaceKind::ArcticSnow,
        ),
        (
            "Prop_Glacier.Materials.Mat_FrozenPond",
            None,
            FallbackSurfaceKind::GlacialIce,
        ),
        (
            "Prop_Vehicles.Materials.Mat_RubberTire",
            None,
            FallbackSurfaceKind::DarkIndustrial,
        ),
        (
            "Synth.Materials.Mat_UnclassifiedProp",
            None,
            FallbackSurfaceKind::NeutralSlate,
        ),
    ];

    for &(path, base, expected_kind) in cases {
        let kind = classify_fallback_surface(path, base);
        assert_eq!(kind, expected_kind, "{path}");
        let rgb = fallback_untextured_surface_tint(path, base);
        assert!(
            rgb.iter().all(|c| c.is_finite() && (0.05..=0.45).contains(c)),
            "{path} fallback tint must be finite and grounded in [0.05, 0.45], got {rgb:?}"
        );
        assert!(
            !is_placeholder_peach_or_pink(rgb),
            "{path} fallback tint must never be peach/pink/salmon/magenta, got {rgb:?}"
        );
    }
}

#[test]
fn translucent_glass_water_and_frozen_pond_ice_classification_yields_valid_bounded_hints() {
    // AI-assisted (Antigravity / Gemini 4 Neon). Synthetic verification of translucent glass/water
    // Fresnel opacity bounds, frozen pond/glacier ice sheen hints, neon-blowout clamping, and
    // strict FX/opaque/substring exclusions.

    // 1. Translucent glass window -> crisp grazing Fresnel sheen, never invisible or milky fog.
    let mut glass_info = MaterialInfo::empty();
    glass_info.blend = Blend::Translucent;
    glass_info.scalars.push(("Opacity".into(), 1.0)); // hostile milky 1.0 must be clamped below milky fog
    glass_info.scalars.push(("FresnelPower".into(), 3.5));
    let glass = glass_info.shading_hints("Env_Sanctuary.Materials.Mat_WindowGlass");
    assert_eq!(glass.surface_class, MaterialSurfaceClass::TranslucentGlass);
    assert_eq!(glass.shader_flags, MATERIAL_FLAG_TRANSLUCENT_GLASS);
    assert!(glass.frozen_ice.is_none());
    let gf = glass.translucent_fresnel.expect("glass Fresnel hints");
    assert!(gf.fresnel_strength.is_finite() && (0.2..=1.0).contains(&gf.fresnel_strength), "{gf:?}");
    assert!(gf.fresnel_power.is_finite() && gf.fresnel_power > 0.0, "{gf:?}");
    assert!(
        (0.05..=0.40).contains(&gf.min_opacity)
            && (gf.min_opacity..=0.90).contains(&gf.max_opacity)
            && gf.max_opacity > gf.min_opacity,
        "glass opacity must stay visible yet non-milky: {gf:?}"
    );
    assert!(
        gf.fresnel_tint.iter().all(|c| c.is_finite() && (0.0..=0.95).contains(c)),
        "{gf:?}"
    );
    assert!(is_translucent_glass_slot("Env_Sanctuary.Materials.Mat_WindowGlass", Blend::Translucent));
    assert!(!is_translucent_glass_slot("Env_Sanctuary.Materials.Mat_WindowGlass", Blend::Opaque));

    // Hostile zero / NaN glass scalars still produce valid finite Fresnel & opacity bounds.
    let mut hostile_glass = MaterialInfo::empty();
    hostile_glass.blend = Blend::Translucent;
    hostile_glass.scalars.push(("Opacity".into(), 0.0));
    hostile_glass.scalars.push(("FresnelPower".into(), f32::NAN));
    hostile_glass.vectors.push(("p_GlassColor".into(), [f32::NAN, 99.0, 99.0, 1.0]));
    let hg = hostile_glass
        .shading_hints("Prop_Vehicle.Materials.Mati_Windshield")
        .translucent_fresnel
        .expect("hostile glass fallback hints");
    assert!(hg.min_opacity > 0.0 && hg.max_opacity <= 1.0 && hg.min_opacity <= hg.max_opacity, "{hg:?}");
    assert!(hg.fresnel_power.is_finite() && hg.fresnel_power > 0.0, "{hg:?}");
    assert!(hg.fresnel_tint.iter().all(|c| c.is_finite() && *c >= 0.0), "{hg:?}");

    // 2. Translucent water / street puddle -> strong water Fresnel, clear facing opacity.
    let mut water_info = MaterialInfo::empty();
    water_info.blend = Blend::Translucent;
    water_info.scalars.push(("Opacity".into(), 0.35));
    let water = water_info.shading_hints("Env_Sanctuary.Materials.Mat_StreetPuddle");
    assert_eq!(water.surface_class, MaterialSurfaceClass::TranslucentWater);
    assert_eq!(water.shader_flags, MATERIAL_FLAG_TRANSLUCENT_WATER);
    assert!(water.frozen_ice.is_none());
    let wf = water.translucent_fresnel.expect("water Fresnel hints");
    assert!(wf.fresnel_strength.is_finite() && wf.fresnel_strength > 0.5, "{wf:?}");
    assert!(wf.fresnel_power.is_finite() && wf.fresnel_power > 0.0, "{wf:?}");
    assert!(
        (0.05..=0.50).contains(&wf.min_opacity)
            && (wf.min_opacity..=0.92).contains(&wf.max_opacity),
        "{wf:?}"
    );
    assert!(wf.fresnel_tint.iter().all(|c| c.is_finite() && (0.0..=0.95).contains(c)), "{wf:?}");
    assert!(is_translucent_water_slot("Env_Sanctuary.Materials.Mat_StreetPuddle", Blend::Translucent));
    assert!(!is_translucent_water_slot("Prop_Glacier.Materials.Mat_FrozenPond", Blend::Translucent));

    // 3. Frozen pond / Mat_FrozenLake vs glacier ice wall + neon cyan blowout guard.
    let mut pond_info = MaterialInfo::empty();
    pond_info.base = Some(MAT_FROZEN_LAKE_PATH.into());
    pond_info.blend = Blend::Opaque;
    pond_info.specular_power = 64.0;
    // Hostile oversaturated neon cyan reflect vector must be clamped below neon blowout.
    pond_info.vectors.push(("p_ReflectColor".into(), [0.0, 12.0, 16.0, 1.0]));
    let pond = pond_info.shading_hints(MAT_FROZEN_LAKE_PATH);
    assert_eq!(pond.surface_class, MaterialSurfaceClass::FrozenPondIce);
    assert_eq!(
        pond.shader_flags,
        MATERIAL_FLAG_FROZEN_LAKE | MATERIAL_FLAG_FROZEN_ICE_SHEEN
    );
    assert!(pond.translucent_fresnel.is_none());
    let p_ice = pond.frozen_ice.expect("Mat_FrozenLake ice hints");
    assert!(p_ice.is_frozen_pond_sheet);
    assert!(p_ice.specular_boost > 1.2 && p_ice.specular_boost <= 2.5, "{p_ice:?}");
    assert!(p_ice.roughness_hint.is_finite() && (0.08..=0.55).contains(&p_ice.roughness_hint), "{p_ice:?}");
    assert!(
        p_ice.fresnel_tint.iter().all(|c| c.is_finite() && (0.0..=0.92).contains(c)),
        "frozen pond Fresnel tint must stay sub-HDR (no neon blowout): {p_ice:?}"
    );
    assert!(
        p_ice.fresnel_tint[0] >= 0.45,
        "anti-neon-cyan guard must keep silvery red balance on ice reflection: {p_ice:?}"
    );

    // Non-Mat_FrozenLake frozen pond gets MATERIAL_FLAG_FROZEN_ICE_SHEEN without MATERIAL_FLAG_FROZEN_LAKE.
    let mut other_pond = MaterialInfo::empty();
    other_pond.blend = Blend::Opaque;
    let other_pond_hints = other_pond.shading_hints("Env_Glacial.Materials.Mat_FrozenPond");
    assert_eq!(other_pond_hints.surface_class, MaterialSurfaceClass::FrozenPondIce);
    assert_eq!(other_pond_hints.shader_flags, MATERIAL_FLAG_FROZEN_ICE_SHEEN);
    assert!(other_pond_hints.frozen_ice.unwrap().is_frozen_pond_sheet);

    // Glacier wall has frosted roughness > glazed frozen pond sheet.
    let mut glacier_info = MaterialInfo::empty();
    glacier_info.base = Some("Prop_Glacier.Materials.Mat_GlacierNoEmissive".into());
    glacier_info.blend = Blend::Opaque;
    let glacier_hints = glacier_info.shading_hints("Prop_Glacier.Materials.Mat_GlacierNoEmissive");
    assert_eq!(glacier_hints.surface_class, MaterialSurfaceClass::FrozenPondIce);
    let g_ice = glacier_hints.frozen_ice.expect("glacier ice hints");
    assert!(!g_ice.is_frozen_pond_sheet);
    assert!(g_ice.roughness_hint > p_ice.roughness_hint, "glacier={g_ice:?} pond={p_ice:?}");

    // Translucent thin ice sheet carries both frozen_ice and translucent_fresnel hints.
    let mut trans_ice_info = MaterialInfo::empty();
    trans_ice_info.blend = Blend::Translucent;
    let trans_ice = trans_ice_info.shading_hints("Env_Glacial.Materials.Mat_IceSheet");
    assert_eq!(trans_ice.surface_class, MaterialSurfaceClass::FrozenPondIce);
    assert!(trans_ice.frozen_ice.is_some());
    assert!(trans_ice.translucent_fresnel.is_some());

    // 4. Strict exclusions: opaque window frame, additive aurora/cones, fogsheets, NoDraw,
    //    modulate decals, and non-ice words containing "ice" ("Office", "Service", "Device").
    let mut opaque_frame = MaterialInfo::empty();
    opaque_frame.blend = Blend::Opaque;
    assert_eq!(
        opaque_frame.shading_hints("Env_Sanctuary.Materials.Mat_WindowFrame").surface_class,
        MaterialSurfaceClass::Standard
    );
    for non_ice_word in [
        "Prop_Buildings.Materials.Mat_OfficeWall",
        "Prop_Buildings.Materials.Mat_officewall",
        "Prop_Buildings.Materials.Mat_PoliceBlock",
        "Prop_Doors.Materials.Mat_ServiceDoor",
        "Prop_Tech.Materials.Mati_DevicePanel",
        "Env_Ice.Materials.Mati_MetalCabinet",
    ] {
        let h = opaque_frame.shading_hints(non_ice_word);
        assert_eq!(h.surface_class, MaterialSurfaceClass::Standard, "{non_ice_word}");
        assert!(h.frozen_ice.is_none(), "{non_ice_word}");
        assert_eq!(h.shader_flags, 0, "{non_ice_word}");
    }

    let mut fog_ice = MaterialInfo::empty();
    fog_ice.base = Some(FOGSHEET_MASTER.into());
    fog_ice.blend = Blend::Translucent;
    fog_ice.lighting_model = Some("MLM_Unlit".into());
    assert_eq!(
        fog_ice.shading_hints("Common_Meshes.FogSheets.Mati_FogsheetIce").surface_class,
        MaterialSurfaceClass::VolumetricOrFx
    );
    assert!(fog_ice.shading_hints("Common_Meshes.FogSheets.Mati_FogsheetIce").translucent_fresnel.is_none());

    let mut aurora_info = MaterialInfo::empty();
    aurora_info.base = Some(AURORA_MASTER.into());
    aurora_info.blend = Blend::Additive;
    aurora_info.lighting_model = Some("MLM_Unlit".into());
    assert_eq!(
        aurora_info.shading_hints(GLACIAL_AURORA_PATH).surface_class,
        MaterialSurfaceClass::VolumetricOrFx
    );

    // 5. Slot-level integration helper for render.rs combines legacy and WC-7 flags cleanly.
    let flags_glass = material_shader_flags_for_slot(
        "Env_Sanctuary.Materials.Mat_WindowGlass",
        Blend::Translucent,
        false,
        &[],
        false,
    );
    assert_eq!(flags_glass, MATERIAL_FLAG_TRANSLUCENT_GLASS);

    let flags_water = material_shader_flags_for_slot(
        "Env_Sanctuary.Materials.Mat_StreetPuddle",
        Blend::Translucent,
        false,
        &[],
        false,
    );
    assert_eq!(flags_water, MATERIAL_FLAG_TRANSLUCENT_WATER);

    let flags_lake = material_shader_flags_for_slot(
        MAT_FROZEN_LAKE_PATH,
        Blend::Opaque,
        false,
        &[],
        true,
    );
    assert_eq!(flags_lake, MATERIAL_FLAG_FROZEN_LAKE | MATERIAL_FLAG_FROZEN_ICE_SHEEN);

    let flags_decal = material_shader_flags_for_slot(
        DMAT_GRAFITTO_BURRITO_PATH,
        Blend::Modulate,
        false,
        &[],
        false,
    );
    assert_eq!(flags_decal, MATERIAL_FLAG_GRAFITTO_DECAL);
}
