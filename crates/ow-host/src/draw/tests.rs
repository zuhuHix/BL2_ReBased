//! Owner: lane H2-DRAW. Tests of the draw plan on an invented scene (AGENTS.md rule 9): every path and value is made up.

use super::*;
use crate::frame;
use crate::material::{Blend, DiffuseSource, MaterialLibrary};
use crate::scene::{
    ActorPose, ComponentPose, ExportKey, HiddenFlags, MaterialStatus, MaterialTexture, Placement,
    ScaleSource, Scene, SceneAssets, SceneMesh, TextureSource,
};
use ow_assets::mesh::{MeshAsset, MeshLod, MeshSection, MeshVertex};
use ow_core::units::Rotator;

/// A one-section triangle mesh, or a two-section one whose second section is empty.
fn mesh(sections: usize) -> SceneMesh {
    let mut lod = MeshLod::default();
    for p in [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]] {
        let mut v = MeshVertex::default();
        v.position = p;
        v.normal = [0.0, 0.0, 1.0];
        v.uvs = vec![[0.5, 0.25]];
        lod.vertices.push(v);
    }
    lod.indices = vec![0, 1, 2];
    for i in 0..sections {
        let mut s = MeshSection::default();
        s.face_count = u32::from(i == 0);
        s.max_vertex = 2;
        lod.sections.push(s);
    }
    let mut asset = MeshAsset::default();
    asset.lods.push(lod);
    SceneMesh {
        holder: None,
        status: MeshStatus::Decoded(asset),
        section_materials: vec![Some("Mats.Base".to_string()); sections],
    }
}

fn texture(path: &str, parameter: Option<&str>, depth: u32) -> MaterialTexture {
    MaterialTexture {
        path: path.to_string(),
        parameter: parameter.map(str::to_string),
        from: TextureSource::Instance,
        depth,
    }
}

fn material(textures: Vec<MaterialTexture>, two_sided: Option<bool>) -> SceneMaterial {
    SceneMaterial {
        class: "Engine.MaterialInstanceConstant".into(),
        parent: None,
        textures,
        two_sided,
        status: MaterialStatus::Read,
    }
}

fn attached(location: [f32; 3], draw_scale3d: [f32; 3]) -> Pose {
    Pose::Attached {
        actor: ActorPose {
            location,
            rotation: Rotator::new(0, 16384, 0),
            draw_scale: 1.0,
            draw_scale3d,
        },
        component: ComponentPose {
            translation: [0.0; 3],
            rotation: Rotator::default(),
            scale: 1.0,
            scale3d: [1.0; 3],
        },
    }
}

fn placement(mesh: &str, pose: Pose, hidden: bool, materials: Vec<Option<String>>) -> Placement {
    Placement {
        path: format!("TheWorld.PersistentLevel.{mesh}"),
        owner_class: "Engine.StaticMeshActor".into(),
        mesh: mesh.into(),
        pose,
        hidden: HiddenFlags {
            hidden_game: hidden,
            owner_hidden: false,
        },
        materials,
    }
}

/// Six placements: two of `Meshes.A` at different places (one batch), one mirrored (its own batch), one hidden, one
/// of a mesh that did not decode, one of `Meshes.B` through a collection with a material override.
fn scene() -> Scene {
    let mut scene = Scene::empty("Test_P", SceneAssets::new("."));
    scene.meshes.insert("Meshes.A".into(), mesh(1));
    scene.meshes.insert("Meshes.B".into(), mesh(2));
    let gone = SceneMesh {
        holder: None,
        status: MeshStatus::NotYet(ow_core::NotYet::not_read("an invented gap", "test")),
        section_materials: Vec::new(),
    };
    scene.meshes.insert("Meshes.Gone".into(), gone);
    scene.materials.insert(
        "Mats.Base".into(),
        material(
            vec![texture("Tex.Base_Dif", Some("p_Diffuse"), 0)],
            Some(false),
        ),
    );
    scene.materials.insert(
        "Mats.Glass".into(),
        material(
            vec![texture("Tex.Glass_Dif", Some("Diffuse"), 0)],
            Some(true),
        ),
    );
    let mut matrix = [0f32; 16];
    for i in [0, 5, 10, 15] {
        matrix[i] = 1.0;
    }
    matrix[12] = 500.0;
    let collection = Pose::Collection {
        matrix,
        scale3d: [2.0, 2.0, 2.0],
        scale: 0.5,
        scale_source: ScaleSource::CollectionTail,
    };
    let rows = [
        placement(
            "Meshes.A",
            attached([1.0, 2.0, 3.0], [1.0; 3]),
            false,
            vec![],
        ),
        placement(
            "Meshes.A",
            attached([9.0, 2.0, 3.0], [1.0; 3]),
            false,
            vec![],
        ),
        placement(
            "Meshes.A",
            attached([0.0; 3], [-1.0, 1.0, 1.0]),
            false,
            vec![],
        ),
        placement("Meshes.A", attached([0.0; 3], [1.0; 3]), true, vec![]),
        placement("Meshes.Gone", attached([0.0; 3], [1.0; 3]), false, vec![]),
        placement(
            "Meshes.B",
            collection,
            false,
            vec![Some("Mats.Glass".into())],
        ),
    ];
    for (i, p) in rows.into_iter().enumerate() {
        let key = ExportKey {
            level: 0,
            export: i32::try_from(i).unwrap() + 1,
        };
        scene.placements.insert(key, p);
    }
    scene
}

#[test]
fn the_plan_uploads_each_mesh_once_and_batches_its_placements() {
    let plan = DrawPlan::build(&scene());
    let paths: Vec<&str> = plan.meshes.iter().map(|m| m.path.as_str()).collect();
    assert_eq!(paths, ["Meshes.A", "Meshes.B"]);
    let a = &plan.meshes[0];
    assert_eq!(a.vertex_bytes().len(), 3 * VERTEX_BYTES);
    assert_eq!(a.index_bytes(), [0, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0]);
    assert_eq!(
        &a.vertex_bytes()[24..32],
        &[0.5f32.to_le_bytes(), 0.25f32.to_le_bytes()].concat()[..]
    );
    assert_eq!(
        a.sections,
        [SectionRange {
            first_index: 0,
            index_count: 3
        }]
    );
    let s = plan.stats;
    assert_eq!(
        (
            s.placements,
            s.hidden,
            s.no_mesh,
            s.bad_transform,
            s.drawn,
            s.mirrored
        ),
        (6, 1, 1, 0, 4, 1)
    );
    // Meshes.B's second section has no triangles.
    assert_eq!((s.instances, s.empty_sections), (4, 1));
    let firsts: Vec<&str> = plan
        .slots
        .iter()
        .map(|c| c.diffuse[0].path.as_str())
        .collect();
    assert_eq!(firsts, ["Tex.Base_Dif", "Tex.Glass_Dif"]);
    assert_eq!(
        (
            s.untextured_no_material,
            s.untextured_unknown_material,
            s.untextured_no_diffuse
        ),
        (0, 0, 0)
    );
    let batches: Vec<(BatchKey, usize)> = plan
        .batches
        .iter()
        .map(|b| (b.key, b.instances.len()))
        .collect();
    let key = |mesh, material, two_sided, mirrored| BatchKey {
        mesh,
        section: 0,
        material: Some(material),
        lighting: None,
        two_sided,
        mirrored,
    };
    assert_eq!(
        batches,
        [
            (key(0, 0, false, false), 2),
            (key(0, 0, false, true), 1),
            (key(1, 1, true, false), 1),
        ]
    );
    // The two placements of one batch keep their own matrices, in placement order: yaw 16384 turns X onto Y.
    let first = &plan.batches[0].instances;
    assert_eq!(first[0].world.cols[3], [1.0, 2.0, 3.0, 1.0]);
    assert_eq!(first[1].world.cols[3], [9.0, 2.0, 3.0, 1.0]);
    assert!(first[0].world.cols[0][1] > 0.999);
}

#[test]
fn a_mirroring_placement_has_its_own_batch_key() {
    let plan = DrawPlan::build(&scene());
    let mirrored: Vec<&Batch> = plan.batches.iter().filter(|b| b.key.mirrored).collect();
    assert_eq!(mirrored.len(), 1);
    let m = mirrored[0].instances[0].world;
    // DrawScale3D (-1, 1, 1) under yaw 16384: the X axis points along -Y.
    assert!(m.cols[0][1] < -0.999);
    assert!(
        world_affine(&attached([0.0; 3], [-1.0, 1.0, 1.0]))
            .unwrap()
            .mirrors()
    );
    assert!(
        !world_affine(&attached([0.0; 3], [-1.0, -1.0, 1.0]))
            .unwrap()
            .mirrors()
    );
}

#[test]
fn a_collection_pose_scales_each_row_by_scale3d_times_scale() {
    let plan = DrawPlan::build(&scene());
    let b = plan.batches.iter().find(|b| b.key.mesh == 1).unwrap();
    let m = b.instances[0].world;
    assert_eq!(m.cols[0], [1.0, 0.0, 0.0, 0.0]);
    assert_eq!(m.cols[3], [500.0, 0.0, 0.0, 1.0]);
}

/// `n` through `m` (column vectors, 3x3 columns as given).
fn apply3(m: &[[f32; 3]; 3], v: [f64; 3]) -> [f64; 3] {
    let mut out = [0.0; 3];
    for (c, col) in m.iter().enumerate() {
        for (r, cell) in out.iter_mut().enumerate() {
            *cell += f64::from(col[r]) * v[c];
        }
    }
    out
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[test]
fn normals_stay_perpendicular_under_a_non_uniform_scale() {
    // DrawScale3D (4, 1, 1), no rotation; a face at 45 degrees: normal (1, 1, 0), a tangent (1, -1, 0).
    let affine = frame::Placement::new([0.0; 3], Rotator::default(), 1.0, [4.0, 1.0, 1.0])
        .affine()
        .unwrap();
    let n = normal_matrix(&affine);
    let normal = apply3(&n, [1.0, 1.0, 0.0]);
    let tangent = affine.direction([1.0, -1.0, 0.0]);
    assert!(dot(normal, tangent).abs() < 1e-9, "{normal:?} {tangent:?}");
    // The transformed normal is (1, 4, 0) up to length; the model matrix would have given (4, 1, 0).
    assert!((normal[1] / normal[0] - 4.0).abs() < 1e-9);
    // A rotated, mirrored, non-uniform transform: still perpendicular, and still on the outward side.
    let affine = frame::Placement::new(
        [5.0; 3],
        Rotator::new(3000, 12000, -7000),
        1.5,
        [-2.0, 1.0, 3.0],
    )
    .affine()
    .unwrap();
    assert!(affine.mirrors());
    let n = normal_matrix(&affine);
    for (normal, tangent) in [
        ([1.0, 1.0, 0.0], [1.0, -1.0, 0.0]),
        ([0.0, 0.3, 1.0], [0.0, 1.0, -0.3]),
    ] {
        let turned = apply3(&n, normal);
        assert!(dot(turned, affine.direction(tangent)).abs() < 1e-5);
        assert!(dot(turned, affine.direction(normal)) > 0.0);
    }
}

#[test]
fn a_candidate_that_does_not_decode_is_skipped_for_the_next() {
    let m = material(
        vec![
            texture("Tex.Main", Some("p_Diffuse"), 0),
            texture("Tex.Layer", Some("Diffuse_A"), 0),
            texture("Common_Textures.Stub.StubGray", Some("Diffuse_B"), 1),
        ],
        None,
    );
    let candidates = diffuse_candidates(&m);
    let pick =
        |usable: &dyn Fn(&str) -> bool| pick_from(&candidates, usable).map(|c| c.path.as_str());
    assert_eq!(pick(&|_| true), Some("Tex.Main"));
    assert_eq!(pick(&|p| p != "Tex.Main"), Some("Tex.Layer"));
    // A stub is still taken when it is all that decodes.
    assert_eq!(
        pick(&|p| p.starts_with("Common")),
        Some("Common_Textures.Stub.StubGray")
    );
    assert_eq!(pick(&|_| false), None);
}

#[test]
fn untextured_sections_are_counted_by_cause() {
    let mut s = scene();
    s.materials.insert(
        "Mats.Plain".into(),
        material(vec![texture("Tex.N", Some("p_Normal"), 0)], Some(false)),
    );
    let mut bare = mesh(1);
    bare.section_materials = vec![None];
    s.meshes.insert("Meshes.Bare".into(), bare);
    let rows = [
        placement("Meshes.Bare", attached([0.0; 3], [1.0; 3]), false, vec![]),
        placement(
            "Meshes.A",
            attached([0.0; 3], [1.0; 3]),
            false,
            vec![Some("Mats.Nowhere".into())],
        ),
        placement(
            "Meshes.A",
            attached([0.0; 3], [1.0; 3]),
            false,
            vec![Some("Mats.Plain".into())],
        ),
    ];
    for (i, p) in rows.into_iter().enumerate() {
        let key = ExportKey {
            level: 1,
            export: i32::try_from(i).unwrap() + 1,
        };
        s.placements.insert(key, p);
    }
    let st = DrawPlan::build(&s).stats;
    assert_eq!(
        (
            st.untextured_no_material,
            st.untextured_unknown_material,
            st.untextured_no_diffuse
        ),
        (1, 1, 1)
    );
}

#[test]
fn a_mesh_with_no_vertex_or_an_index_past_them_is_refused() {
    let SceneMesh {
        status: MeshStatus::Decoded(asset),
        ..
    } = mesh(1)
    else {
        panic!("a decoded mesh");
    };
    let lod = &asset.lods[0];
    assert!(MeshData::from_lod("M", lod).is_some());
    let mut past = lod.clone();
    past.indices[2] = 3;
    assert!(MeshData::from_lod("M", &past).is_none());
    let mut empty = lod.clone();
    empty.vertices.clear();
    empty.indices.clear();
    empty.sections.clear();
    assert!(MeshData::from_lod("M", &empty).is_none());
}

/// A library over `scene()`'s materials: `Mats.Base` translucent with no named diffuse but a fallback texture, and
/// `Mats.Glass` the sky.
fn library(scene: &Scene) -> MaterialLibrary {
    use crate::material::{MaterialInfo, SkyInputs};
    let info = |blend, diffuse, sky| MaterialInfo {
        blend,
        two_sided: Some(false),
        opacity_mask_clip: 0.5,
        diffuse,
        sky,
        ..MaterialInfo::empty()
    };
    let mut l = MaterialLibrary::default();
    let _ = scene;
    l.materials.insert(
        "Mats.Base".into(),
        info(Blend::Translucent, DiffuseSource::Named, None),
    );
    let sky = SkyInputs {
        strip: "Tex.Strip".into(),
        clouds: "Tex.Clouds".into(),
        time_of_day: 128.0,
        sky_brightness: 1.0,
        cloud_brightness: 1.0,
        cloud_cap_opacity: 1.0,
    };
    l.materials.insert(
        "Mats.Glass".into(),
        info(Blend::Opaque, DiffuseSource::Named, Some(sky)),
    );
    l
}

#[test]
fn a_library_gives_each_slot_its_blend_and_the_sky_its_inputs() {
    let s = scene();
    let plan = DrawPlan::build_with(&s, Some(&library(&s)));
    let st = plan.stats;
    // Three Meshes.A instances of the translucent Mats.Base, one Meshes.B instance of the sky.
    assert_eq!(st.blend_count(Blend::Translucent), 3);
    assert_eq!((st.blend_count(Blend::Opaque), st.sky_instances), (0, 1));
    let base = &plan.slots[0];
    assert_eq!(
        (base.blend, base.clip, base.sky.is_some()),
        (Blend::Translucent, 0.5, false)
    );
    assert!(
        plan.slots[1]
            .sky
            .as_ref()
            .is_some_and(|k| k.column() == 0.5)
    );
    // Without a library: opaque, named only, as stage 2.
    let plain = DrawPlan::build(&s);
    assert_eq!(plain.stats.blend_count(Blend::Opaque), 4);
}

#[test]
fn a_fallback_texture_or_constant_fills_a_material_with_no_named_diffuse() {
    use crate::material::MaterialInfo;
    let mut s = scene();
    s.materials
        .insert("Mats.Plain".into(), material(vec![], Some(false)));
    s.materials
        .insert("Mats.Black".into(), material(vec![], Some(false)));
    let rows = [
        placement(
            "Meshes.A",
            attached([0.0; 3], [1.0; 3]),
            false,
            vec![Some("Mats.Plain".into())],
        ),
        placement(
            "Meshes.A",
            attached([0.0; 3], [1.0; 3]),
            false,
            vec![Some("Mats.Black".into())],
        ),
    ];
    for (i, p) in rows.into_iter().enumerate() {
        let key = ExportKey {
            level: 2,
            export: i32::try_from(i).unwrap() + 1,
        };
        s.placements.insert(key, p);
    }
    let named_only = DrawPlan::build(&s).stats;
    assert_eq!(named_only.untextured_no_diffuse, 2);
    let mut l = MaterialLibrary::default();
    let info = |diffuse| MaterialInfo {
        diffuse,
        ..MaterialInfo::empty()
    };
    l.materials.insert(
        "Mats.Plain".into(),
        info(DiffuseSource::CookedDif("Tex.Plain_Dif".into())),
    );
    l.materials.insert(
        "Mats.Black".into(),
        info(DiffuseSource::Constant([0.0, 0.0, 0.0])),
    );
    let st = DrawPlan::build_with(&s, Some(&l)).stats;
    assert_eq!(
        (
            st.untextured_no_diffuse,
            st.fallback_textured,
            st.constant_coloured
        ),
        (0, 1, 1)
    );
}

#[test]
fn a_blended_material_with_nothing_to_draw_is_not_batched() {
    use crate::material::MaterialInfo;
    let mut s = scene();
    s.materials
        .insert("Mats.Water".into(), material(vec![], Some(false)));
    let key = ExportKey {
        level: 2,
        export: 1,
    };
    s.placements.insert(
        key,
        placement(
            "Meshes.A",
            attached([0.0; 3], [1.0; 3]),
            false,
            vec![Some("Mats.Water".into())],
        ),
    );
    let mut l = MaterialLibrary::default();
    l.materials.insert(
        "Mats.Water".into(),
        MaterialInfo {
            blend_name: Some("BLEND_Translucent".into()),
            blend: Blend::Translucent,
            // A non-white tint on an untextured blended material must not turn it into an opaque constant quad.
            diffuse_tint: [0.2, 0.6, 0.9],
            ..MaterialInfo::empty()
        },
    );
    let before = DrawPlan::build(&s);
    let plan = DrawPlan::build_with(&s, Some(&l));
    let st = plan.stats;
    assert_eq!((st.blended_skipped, st.untextured_no_diffuse), (1, 1));
    assert_eq!(st.instances + 1, before.stats.instances);
    // Additive and modulate ones too (a grey veil, a darkening); an opaque one stays, drawn grey.
    for (blend, skipped) in [
        (Blend::Additive, 1),
        (Blend::Modulate, 1),
        (Blend::Opaque, 0),
    ] {
        let mut l = l.clone();
        if let Some(m) = l.materials.get_mut("Mats.Water") {
            m.blend = blend;
        }
        assert_eq!(
            DrawPlan::build_with(&s, Some(&l)).stats.blended_skipped,
            skipped,
            "{blend:?}"
        );
    }
    let water = plan
        .slots
        .iter()
        .position(|m| m.path == "Mats.Water")
        .map(|i| u32::try_from(i).unwrap());
    assert!(water.is_some());
    assert!(plan.batches.iter().all(|b| b.key.material != water));
}

#[test]
fn baked_lighting_goes_to_each_instance_and_splits_the_batches() {
    use crate::lightmap::{ComponentLight, LightMap, SceneLighting, ShadowMap};
    let s = scene();
    let key = |export| ExportKey { level: 0, export };
    let key_of = |c: &str| Some(format!("lightmap:Test_P.{c}"));
    let mut l = SceneLighting::default();
    l.uv_sets.insert("Meshes.A".into(), 0);
    // Export 1: atlas textures and a distance-field shadow map; export 2: per-vertex samples for the three vertices;
    // export 3 (the mirrored one): per-vertex samples of the wrong count.
    l.components.insert(
        key(1),
        ComponentLight {
            light_map: Some(LightMap::Texture {
                textures: [key_of("Env"), key_of("Bounce"), None],
                scales: [[1.0; 3], [4.0; 3], [0.0; 3]],
                uv_scale: [0.5, 0.25],
                uv_bias: [0.125, 0.0],
            }),
            shadow: Some(ShadowMap {
                texture: "lightmap:Test_P.Shadow".into(),
                uv_scale: [1.0, 0.5],
                uv_bias: [0.0, 0.5],
                shadow_factor: false,
            }),
            override_colors: None,
        },
    );
    let vertex = |n| ComponentLight {
        light_map: Some(LightMap::Vertex {
            samples: vec![[1, 2, 3, 0, 4, 5, 6, 0]; n],
            scales: [[2.0; 3], [3.0; 3], [0.0; 3]],
        }),
        shadow: None,
        override_colors: None,
    };
    l.components.insert(key(2), vertex(3));
    l.components.insert(key(3), vertex(2));
    let plan = DrawPlan::build_lit(&s, None, Some(&l));
    let st = plan.stats;
    assert_eq!(
        (
            st.lit_texture,
            st.lit_vertex,
            st.shadowed,
            st.lightmap_vertex_mismatch,
            st.lightmap_no_uvs
        ),
        (1, 1, 1, 1, 0)
    );
    assert_eq!(plan.lightings.len(), 2);
    assert_eq!(
        plan.lightings[0].textures,
        [key_of("Env"), key_of("Bounce")]
    );
    assert_eq!(
        plan.lightings[0].shadow.as_deref(),
        Some("lightmap:Test_P.Shadow")
    );
    assert_eq!(plan.lightings[1].samples.as_ref().map(Vec::len), Some(3));
    let lit = |id| {
        plan.batches
            .iter()
            .find(|b| b.key.lighting == Some(id))
            .map(|b| (b.instances.len(), b.instances[0].light))
            .unwrap()
    };
    let (n, light) = lit(0);
    assert_eq!(n, 1);
    assert_eq!(light.mode, LightMode::Texture);
    assert_eq!(
        (light.lightmap_rect, light.scales),
        ([0.5, 0.25, 0.125, 0.0], [[1.0; 3], [4.0; 3]])
    );
    assert_eq!(
        (light.shadow, light.shadow_rect),
        (ShadowMode::DistanceField, [1.0, 0.5, 0.0, 0.5])
    );
    let (_, light) = lit(1);
    assert_eq!(
        (light.mode, light.scales, light.shadow),
        (LightMode::Vertex, [[2.0; 3], [3.0; 3]], ShadowMode::None)
    );
    // The two unmirrored Meshes.A placements batched together without lighting are apart with it: one batch more.
    assert_eq!(DrawPlan::build(&s).batches.len() + 1, plan.batches.len());
    // A light-map UV set the mesh does not have: neither map is applied.
    l.uv_sets.insert("Meshes.A".into(), 1);
    let st = DrawPlan::build_lit(&s, None, Some(&l)).stats;
    assert_eq!(
        (
            st.lit_texture,
            st.lightmap_no_uvs,
            st.shadowed,
            st.shadow_no_uvs
        ),
        (0, 1, 0, 1)
    );
    // A mesh whose light-map UV set was not read (absent from `uv_sets`): the same, while the per-vertex light map,
    // which needs no UVs, still applies.
    l.uv_sets = Default::default();
    let st = DrawPlan::build_lit(&s, None, Some(&l)).stats;
    assert_eq!(
        (
            st.lit_texture,
            st.lit_vertex,
            st.lightmap_no_uvs,
            st.shadow_no_uvs
        ),
        (0, 1, 1, 1)
    );
}

#[test]
fn blended_instances_are_ordered_far_to_near() {
    let items = [
        (0, 0, [10.0, 0.0, 0.0]),
        (0, 1, [300.0, 0.0, 0.0]),
        (1, 0, [-50.0, 0.0, 0.0]),
        (2, 0, [0.0, 300.0, 0.0]),
    ];
    // (0,1) and (2,0) tie at 300: batch order breaks the tie.
    assert_eq!(
        back_to_front(&items, [0.0; 3]),
        [(0, 1), (2, 0), (1, 0), (0, 0)]
    );
}

#[test]
fn the_diffuse_is_picked_by_parameter_name() {
    // A child's parameter replaces its parent's of the same name; the folded name is the key.
    let m = material(
        vec![
            texture("Tex.Child", Some("P_DIFFUSE"), 0),
            texture("Tex.Parent", Some("p_Diffuse"), 1),
        ],
        None,
    );
    assert_eq!(pick_diffuse(&m).as_deref(), Some("Tex.Child"));
    // A real texture replaces a stub; a stub never replaces a real one.
    let m = material(
        vec![
            texture("Common_Textures.Stub.StubGray", Some("p_Diffuse"), 1),
            texture("Tex.Real", Some("Diffuse_A"), 0),
        ],
        None,
    );
    assert_eq!(pick_diffuse(&m).as_deref(), Some("Tex.Real"));
    // Higher priority wins between real textures: p_Diffuse (100) over Diffuse_A (90), whatever the order.
    let m = material(
        vec![
            texture("Tex.Layer", Some("Diffuse_A"), 0),
            texture("Tex.Main", Some("p_Diffuse"), 0),
        ],
        None,
    );
    assert_eq!(pick_diffuse(&m).as_deref(), Some("Tex.Main"));
    // Aliases count; other channels and unnamed entries do not.
    let m = material(
        vec![
            texture("Tex.Normal", Some("p_Normal"), 0),
            texture("Tex.Unnamed", None, 0),
            texture("Tex.Alias", Some("Tex_Diff"), 0),
        ],
        None,
    );
    assert_eq!(pick_diffuse(&m).as_deref(), Some("Tex.Alias"));
    let m = material(vec![texture("Tex.Normal", Some("p_Normal"), 0)], None);
    assert_eq!(pick_diffuse(&m).as_deref(), None);
    assert_eq!(
        channel_for_parameter("EmissiveOpacityInput"),
        Some(Channel::Emissive)
    );
    assert_eq!(channel_for_parameter("p_Mask"), None);
}

#[test]
fn hidden_visual_mesh_excludes_sanctuary_helpers_and_counts_them() {
    let some = |s: &str| vec![Some(s.to_string())];
    // Blocking_Cube is always hidden, even if an override material is attached.
    assert!(hidden_visual_mesh(
        HIDDEN_VISUAL_MESH,
        &some("Mats.Concrete"),
        "TheWorld.PersistentLevel.StaticMeshActor_1.StaticMeshComponent_1",
        Some("Sanctuary_P"),
        false,
    ));
    // CollisionCube with no material or Mat_Collision is hidden; with a concrete override it is visible!
    assert!(hidden_visual_mesh(
        HIDDEN_COLLISION_MESH,
        &[None],
        "TheWorld.PersistentLevel.StaticMeshActor_2.StaticMeshComponent_1",
        Some("Sanctuary_Land"),
        false,
    ));
    assert!(hidden_visual_mesh(
        HIDDEN_COLLISION_MESH,
        &some(HIDDEN_COLLISION_MATERIAL),
        "TheWorld.PersistentLevel.StaticMeshActor_2.StaticMeshComponent_1",
        Some("Sanctuary_Land"),
        false,
    ));
    assert!(!hidden_visual_mesh(
        HIDDEN_COLLISION_MESH,
        &some("Prop_Sanc.Mati_FloorConcrete01"),
        "TheWorld.PersistentLevel.StaticMeshActor_2.StaticMeshComponent_1",
        Some("Sanctuary_Land"),
        false,
    ));
    // The three exact Sanctuary_P oversized CollisionCube helpers stay hidden even with concrete override.
    for src in HIDDEN_COLLISION_SOURCES {
        assert!(hidden_visual_mesh(
            HIDDEN_COLLISION_MESH,
            &some("Prop_Sanc.Mati_FloorConcrete01"),
            src,
            Some("Sanctuary_P"),
            false,
        ));
    }
    // BoxLrg blocking volumes at the exact three InterpActor sources are hidden; ordinary BoxLrg stays visible.
    for src in HIDDEN_BOX_LRG_SOURCES {
        assert!(hidden_visual_mesh(
            HIDDEN_BOX_LRG_MESH,
            &some("Prop_Garbage.Mati_Box"),
            src,
            Some("Sanctuary_Outer"),
            false,
        ));
    }
    assert!(!hidden_visual_mesh(
        HIDDEN_BOX_LRG_MESH,
        &some("Prop_Garbage.Mati_Box"),
        "TheWorld.PersistentLevel.StaticMeshActor_99.StaticMeshComponent_1",
        Some("Sanctuary_P"),
        false,
    ));
    // Cloud layer and WorldTransition helper planes.
    for cloud_mat in HIDDEN_CLOUD_MATERIALS {
        assert!(hidden_visual_mesh(
            HIDDEN_CLOUD_MESH,
            &some(cloud_mat),
            "TheWorld.PersistentLevel.StaticMeshActor_5.StaticMeshComponent_1",
            Some("Sanctuary_P"),
            false,
        ));
    }
    assert!(hidden_visual_mesh(
        HIDDEN_TRANSITION_MESH,
        &some(HIDDEN_TRANSITION_MATERIAL),
        "TheWorld.PersistentLevel.StaticMeshActor_6.StaticMeshComponent_1",
        Some("Sanctuary_P"),
        false,
    ));
    assert!(!hidden_visual_mesh(
        HIDDEN_TRANSITION_MESH,
        &some("Env_Ice.Materials.IcePlate"),
        "TheWorld.PersistentLevel.StaticMeshActor_6.StaticMeshComponent_1",
        Some("Sanctuary_P"),
        false,
    ));
    // Any mesh surfaced exclusively with Mat_Collision or EditorOnly is hidden.
    assert!(hidden_visual_mesh(
        "Custom.Meshes.Ramp",
        &some("Common_Materials.Collision.Mat_Collision"),
        "TheWorld.PersistentLevel.StaticMeshActor_7.StaticMeshComponent_1",
        Some("Sanctuary_P"),
        false,
    ));
    assert!(hidden_visual_mesh(
        "Custom.Meshes.Marker",
        &some("Common_Materials.EditorOnly_Mat"),
        "TheWorld.PersistentLevel.StaticMeshActor_8.StaticMeshComponent_1",
        Some("Sanctuary_P"),
        false,
    ));
    // source_hidden hides static placements, not InterpActors directly in hidden_visual_mesh.
    assert!(hidden_visual_mesh(
        "Meshes.Wall",
        &some("Mats.Base"),
        "TheWorld.PersistentLevel.StaticMeshActor_9.StaticMeshComponent_1",
        None,
        true,
    ));
    assert!(!hidden_visual_mesh(
        "Meshes.Door",
        &some("Mats.Base"),
        "TheWorld.PersistentLevel.InterpActor_9.StaticMeshComponent_1",
        None,
        true,
    ));

    // End-to-end DrawPlan check: helpers are counted in hidden_helpers and excluded from batches while remaining
    // intact in scene.placements (collision independence).
    let mut s = scene();
    let mut helper_mesh = mesh(1);
    helper_mesh.section_materials = vec![None];
    s.meshes.insert(HIDDEN_VISUAL_MESH.into(), helper_mesh.clone());
    s.meshes.insert(HIDDEN_COLLISION_MESH.into(), helper_mesh.clone());
    s.meshes.insert(HIDDEN_BOX_LRG_MESH.into(), mesh(1));
    s.meshes.insert(HIDDEN_CLOUD_MESH.into(), helper_mesh.clone());
    s.meshes.insert(HIDDEN_TRANSITION_MESH.into(), helper_mesh);
    s.materials.insert(
        HIDDEN_COLLISION_MATERIAL.into(),
        material(vec![], Some(false)),
    );
    s.materials.insert(
        HIDDEN_CLOUD_MATERIALS[0].into(),
        material(vec![], Some(false)),
    );
    s.materials.insert(
        HIDDEN_TRANSITION_MATERIAL.into(),
        material(vec![], Some(false)),
    );
    let mut p_box = placement(HIDDEN_BOX_LRG_MESH, attached([0.0; 3], [1.0; 3]), false, vec![]);
    p_box.path = HIDDEN_BOX_LRG_SOURCES[0].into();
    let helpers = [
        placement(HIDDEN_VISUAL_MESH, attached([0.0; 3], [1.0; 3]), false, vec![]),
        placement(
            HIDDEN_COLLISION_MESH,
            attached([0.0; 3], [1.0; 3]),
            false,
            vec![Some(HIDDEN_COLLISION_MATERIAL.into())],
        ),
        p_box,
        placement(
            HIDDEN_CLOUD_MESH,
            attached([0.0; 3], [1.0; 3]),
            false,
            vec![Some(HIDDEN_CLOUD_MATERIALS[0].into())],
        ),
        placement(
            HIDDEN_TRANSITION_MESH,
            attached([0.0; 3], [1.0; 3]),
            false,
            vec![Some(HIDDEN_TRANSITION_MATERIAL.into())],
        ),
        // This CollisionCube has a real concrete material override -> NOT hidden!
        placement(
            HIDDEN_COLLISION_MESH,
            attached([50.0, 0.0, 0.0], [1.0; 3]),
            false,
            vec![Some("Mats.Base".into())],
        ),
    ];
    let placements_before = s.placements.len();
    for (i, p) in helpers.into_iter().enumerate() {
        s.placements.insert(
            ExportKey {
                level: 3,
                export: i32::try_from(i).unwrap() + 1,
            },
            p,
        );
    }
    assert_eq!(s.placements.len(), placements_before + 6);
    let base_plan = DrawPlan::build(&scene());
    let plan = DrawPlan::build(&s);
    assert_eq!(plan.stats.hidden_helpers, 5);
    assert_eq!(plan.stats.drawn, base_plan.stats.drawn + 1);
}

#[test]
fn material_slot_exposes_normals_emissive_tints_and_regular_fallback() {
    use crate::material::MaterialInfo;
    let mut s = scene();
    s.materials.insert(
        "Mats.Pbr".into(),
        material(
            vec![
                texture("Tex.Wall_Dif", Some("p_Dif"), 0),
                texture("Tex.Wall_Nrm", Some("p_Nrm"), 0),
                texture("Tex.Wall_Emis", Some("Emissive_GP"), 0),
            ],
            Some(false),
        ),
    );
    s.materials.insert(
        "Mats.UntexturedTinted".into(),
        material(vec![], Some(false)),
    );
    s.materials.insert(
        "Prop_SancBuildings.Optimization.Mati_SancBuild4a".into(),
        material(
            vec![texture("Tex.BadLuminosity", Some("p_Diffuse"), 0)],
            Some(false),
        ),
    );
    for (i, mat) in [
        "Mats.Pbr",
        "Mats.UntexturedTinted",
        "Prop_SancBuildings.Optimization.Mati_SancBuild4a",
    ]
    .into_iter()
    .enumerate()
    {
        s.placements.insert(
            ExportKey {
                level: 4,
                export: i32::try_from(i).unwrap() + 1,
            },
            placement(
                "Meshes.A",
                attached([0.0; 3], [1.0; 3]),
                false,
                vec![Some(mat.into())],
            ),
        );
    }
    let mut lib = MaterialLibrary::default();
    lib.materials.insert(
        "Mats.Pbr".into(),
        MaterialInfo {
            diffuse: DiffuseSource::Named,
            normal_candidates: vec!["Tex.Wall_Nrm".into(), "Tex.Cooked_Nrm".into()],
            emissive_candidates: vec!["Tex.Wall_Emis".into()],
            diffuse_tint: [0.9, 0.8, 0.7],
            emissive_color: [1.5, 0.6, 0.2],
            ..MaterialInfo::empty()
        },
    );
    lib.materials.insert(
        "Mats.UntexturedTinted".into(),
        MaterialInfo {
            diffuse: DiffuseSource::VectorColor([0.3, 0.4, 0.5]),
            diffuse_tint: [0.3, 0.4, 0.5],
            ..MaterialInfo::empty()
        },
    );
    lib.materials.insert(
        "Prop_SancBuildings.Optimization.Mati_SancBuild4a".into(),
        MaterialInfo {
            diffuse: DiffuseSource::RegularFallback(
                "Prop_SancBuildings.Textures.SancBuild4a_Dif".into(),
            ),
            ..MaterialInfo::empty()
        },
    );
    let plan = DrawPlan::build_with(&s, Some(&lib));
    let pbr = plan.slots.iter().find(|m| m.path == "Mats.Pbr").unwrap();
    assert_eq!(pbr.constant, None, "textured slot keeps constant None");
    assert_eq!(pbr.diffuse_tint, [0.9, 0.8, 0.7]);
    assert_eq!(pbr.emissive_color, [1.5, 0.6, 0.2]);
    assert_eq!(
        pbr.normal_candidates
            .iter()
            .map(|c| c.path.as_str())
            .collect::<Vec<_>>(),
        ["Tex.Wall_Nrm", "Tex.Cooked_Nrm"]
    );
    assert_eq!(
        pbr.emissive_candidates
            .iter()
            .map(|c| c.path.as_str())
            .collect::<Vec<_>>(),
        ["Tex.Wall_Emis"]
    );

    let flat = plan
        .slots
        .iter()
        .find(|m| m.path == "Mats.UntexturedTinted")
        .unwrap();
    assert!(flat.diffuse.is_empty());
    assert_eq!(flat.constant, Some([0.3, 0.4, 0.5]));
    assert_eq!(plan.stats.constant_coloured, 1);

    let hls = plan
        .slots
        .iter()
        .find(|m| m.path == "Prop_SancBuildings.Optimization.Mati_SancBuild4a")
        .unwrap();
    assert_eq!(
        hls.diffuse
            .iter()
            .map(|c| c.path.as_str())
            .collect::<Vec<_>>(),
        ["Prop_SancBuildings.Textures.SancBuild4a_Dif"]
    );
    assert_eq!(plan.stats.fallback_textured, 1);
}

/// Sanctuary's draw plan on the installed game (`OW_BL2_ROOT`): counts for the report, and the winding data check of
/// decision 51 (does the index order of a LOD 0 triangle run against its stored vertex normals?). Writes only
/// `local/p2/h2-draw/plan.md`. Run with
/// `cargo test --release -p ow-host --locked -- --ignored sanctuary_plan_on_the_installed_game`.
#[test]
#[ignore = "reads the installed game (OW_BL2_ROOT); writes local/p2/h2-draw/"]
fn sanctuary_plan_on_the_installed_game() {
    use ow_defs::DefStore;
    use ow_defs::identity::IdentityPolicy;
    use std::fmt::Write as _;
    let root = std::env::var_os("OW_BL2_ROOT").expect("set OW_BL2_ROOT to the install folder");
    let install = crate::find_install(std::path::Path::new(&root)).expect("an install");
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../local/p2/h2-draw");
    std::fs::create_dir_all(&out).expect("the output folder");
    let mut defs = DefStore::open(
        install.cooked.clone(),
        IdentityPolicy::FirstInScanOrder,
        ow_core::ParityMode::Off,
    )
    .expect("the store");
    let mut space = ow_object::heap::ObjectSpace::new();
    let map = ow_core::PackageName::parse("Sanctuary_P").unwrap();
    let scene = Scene::load(
        &mut defs,
        &mut space,
        &SceneAssets::new(install.cooked.clone()),
        &map,
    )
    .expect("the scene");
    let plan = DrawPlan::build(&scene);

    // Winding: the face normal of the index order against the sum of the three stored normals; 0 against, 1
    // along, 2 flat. Unique triangles once each; weighted, each batch's section times its instances.
    let winding = |m: &MeshData, t: &[u32]| -> usize {
        let v = |i: u32| &m.vertices[i as usize];
        let (a, b, c) = (v(t[0]), v(t[1]), v(t[2]));
        let e1 = [0, 1, 2].map(|k| f64::from(b.position[k]) - f64::from(a.position[k]));
        let e2 = [0, 1, 2].map(|k| f64::from(c.position[k]) - f64::from(a.position[k]));
        let cross = [
            e1[1] * e2[2] - e1[2] * e2[1],
            e1[2] * e2[0] - e1[0] * e2[2],
            e1[0] * e2[1] - e1[1] * e2[0],
        ];
        let n = [0, 1, 2].map(|k| f64::from(a.normal[k] + b.normal[k] + c.normal[k]));
        let dot = cross[0] * n[0] + cross[1] * n[1] + cross[2] * n[2];
        if dot < 0.0 {
            0
        } else if dot > 0.0 {
            1
        } else {
            2
        }
    };
    let mut unique = [0u64; 3];
    for m in &plan.meshes {
        for t in m.indices.chunks_exact(3) {
            unique[winding(m, t)] += 1;
        }
    }
    let (against, along, flat) = (unique[0], unique[1], unique[2]);
    let mut weighted = [0u64; 3];
    for b in &plan.batches {
        let m = &plan.meshes[b.key.mesh as usize];
        let range = m.sections[b.key.section as usize];
        let first = range.first_index as usize;
        let section = &m.indices[first..first + range.index_count as usize];
        for t in section.chunks_exact(3) {
            weighted[winding(m, t)] += b.instances.len() as u64;
        }
    }
    let s = plan.stats;
    let mut r = String::new();
    let _ = writeln!(r, "# H2 draw plan: Sanctuary_P (local, counts only)");
    let _ = writeln!(
        r,
        "placements {} hidden {} no_mesh {} bad_transform {} drawn {} mirrored {}",
        s.placements, s.hidden, s.no_mesh, s.bad_transform, s.drawn, s.mirrored
    );
    let _ = writeln!(
        r,
        "meshes {} material slots {} batches {} section instances {} empty sections {}",
        plan.meshes.len(),
        plan.slots.len(),
        plan.batches.len(),
        s.instances,
        s.empty_sections
    );
    let by = |f: &dyn Fn(&BatchKey) -> bool| plan.batches.iter().filter(|b| f(&b.key)).count();
    let _ = writeln!(
        r,
        "batches: mirrored {}, two-sided {}, untextured {}",
        by(&|k| k.mirrored),
        by(&|k| k.two_sided),
        by(&|k| k.material.is_none())
    );
    let mut groups = ow_core::DetSet::new();
    for b in &plan.batches {
        groups.insert((b.key.mesh, b.key.material));
    }
    let _ = writeln!(r, "distinct (mesh, texture) pairs {}", groups.len());
    let mut meshes = ow_core::DetSet::new();
    for b in &plan.batches {
        meshes.insert(b.key.mesh);
    }
    let _ = writeln!(r, "distinct meshes drawn {}", meshes.len());
    let materials_with_diffuse = scene
        .materials
        .values()
        .filter(|m| pick_diffuse(m).is_some())
        .count();
    let _ = writeln!(
        r,
        "materials {} with a named diffuse {}",
        scene.materials.len(),
        materials_with_diffuse
    );
    let _ = writeln!(
        r,
        "winding (unique LOD 0 triangles): against the stored normals {against}, along {along}, flat {flat}"
    );
    let _ = writeln!(
        r,
        "winding (weighted by drawn section instances): against {}, along {}, flat {}",
        weighted[0], weighted[1], weighted[2]
    );
    // Other batch keys, for comparing with B2's 784 instanced draws (its grouping is not on this PC): by effective
    // material instead of diffuse texture, and by mesh section alone.
    let mut by_material = ow_core::DetSet::new();
    let mut by_section = ow_core::DetSet::new();
    let mut by_mesh_material = ow_core::DetSet::new();
    for p in scene.placements.values() {
        if p.is_hidden() {
            continue;
        }
        let Some(affine) = world_affine(&p.pose) else {
            continue;
        };
        let effective = scene.effective_materials(p);
        for (slot, m) in effective.iter().enumerate() {
            by_material.insert((p.mesh.clone(), slot, m.clone(), affine.mirrors()));
            by_section.insert((p.mesh.clone(), slot));
            by_mesh_material.insert((p.mesh.clone(), m.clone()));
        }
    }
    let _ = writeln!(
        r,
        "other keys: (mesh, section, material, mirrored) {}, (mesh, section) {}, (mesh, material) {}",
        by_material.len(),
        by_section.len(),
        by_mesh_material.len()
    );
    std::fs::write(out.join("plan.md"), &r).expect("plan.md");
    print!("{r}");
}

#[test]
fn draw_plan_records_dynamic_placement_instance_slots_and_normal_matrix_matches() {
    let mut s = scene();
    let interp_key = ExportKey { level: 0, export: 90 };
    let static_key = ExportKey { level: 0, export: 91 };
    let interactive_key = ExportKey { level: 0, export: 92 };

    let mut p_interp = placement("Meshes.A", attached([10.0, 20.0, 30.0], [1.0, 2.0, 0.5]), false, Vec::new());
    p_interp.owner_class = "Engine.InterpActor".into();
    let p_static = placement("Meshes.A", attached([40.0, 50.0, 60.0], [1.0, 1.0, 1.0]), false, Vec::new());
    let mut p_inter = placement("Meshes.A", attached([70.0, 80.0, 90.0], [1.0, 1.0, 1.0]), false, Vec::new());
    p_inter.owner_class = "WillowGame.WillowInteractiveObject".into();

    s.placements.insert(interp_key, p_interp.clone());
    s.placements.insert(static_key, p_static);
    s.placements.insert(interactive_key, p_inter);

    let plan = DrawPlan::build(&s);
    assert!(plan.dynamic_placements.contains_key(&interp_key));
    assert!(plan.dynamic_placements.contains_key(&interactive_key));
    assert!(!plan.dynamic_placements.contains_key(&static_key));

    let refs = &plan.dynamic_placements[&interp_key];
    assert_eq!(refs.len(), 1);
    let inst = plan.batches[refs[0].batch].instances[refs[0].instance];
    let affine = world_affine(&p_interp.pose).unwrap();
    assert_eq!(inst.world, affine.to_engine());
    assert_eq!(normal_matrix_from_cols(&inst.world.cols), normal_matrix(&affine));
}

#[test]
fn draw_plan_build_lit_excluding_filters_levels_case_insensitively() {
    let mut s = scene();
    s.levels.push(crate::scene::SceneLevel {
        name: "Test_P".into(),
        package: 0,
    });
    s.levels.push(crate::scene::SceneLevel {
        name: "Test_Outer".into(),
        package: 1,
    });
    let outer_key = ExportKey { level: 1, export: 1 };
    let mut outer_placement = placement("Meshes.A", attached([500.0, 600.0, 700.0], [1.0; 3]), false, Vec::new());
    outer_placement.owner_class = "Engine.InterpActor".into();
    s.placements.insert(outer_key, outer_placement);

    let full = DrawPlan::build_lit(&s, None, None);
    let filtered = DrawPlan::build_lit_excluding(&s, None, None, &["test_outer".into()]);

    assert_eq!(full.stats.excluded_level, 0);
    assert_eq!(filtered.stats.excluded_level, 1);
    assert_eq!(filtered.stats.drawn + 1, full.stats.drawn);
    assert!(full.dynamic_placements.contains_key(&outer_key));
    assert!(!filtered.dynamic_placements.contains_key(&outer_key));
}

#[test]
#[ignore]
fn sanctuary_landed_draw_plan_excludes_sanctuary_outer_takeoff_meshes() {
    use std::path::Path;
    use ow_core::{PackageName, ParityMode};
    use ow_defs::DefStore;
    use ow_defs::identity::IdentityPolicy;
    use ow_object::heap::ObjectSpace;

    let cooked = Path::new(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole");
    let mut defs = DefStore::open(cooked.to_path_buf(), IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut space = ObjectSpace::new();
    let assets = SceneAssets::new(cooked.to_path_buf());
    let name = PackageName::parse("Sanctuary_P").unwrap();
    let scene = Scene::load_at(&mut defs, &mut space, &assets, &name, None).unwrap();

    let excluded = crate::movement::sanctuary::landed_excluded_levels("Sanctuary_P");
    let plan_all = DrawPlan::build_lit(&scene, None, None);
    let plan_landed = DrawPlan::build_lit_excluding(&scene, None, None, &excluded);

    println!(
        "Sanctuary DrawPlan: all drawn={}, landed drawn={}, excluded_level={}",
        plan_all.stats.drawn, plan_landed.stats.drawn, plan_landed.stats.excluded_level
    );
    assert_eq!(plan_landed.stats.excluded_level, 29);
    assert!(plan_landed.stats.drawn < plan_all.stats.drawn);

    // None of Sanctuary_Outer's airborne/takeoff meshes may appear in the landed DrawPlan.
    for forbidden in [
        "Prop_Skybox.Meshes.SanctuarySky",
        "FX_ENV_Sanctuary.Meshes.SanctuarySkybox_Antenna1",
        "FX_ENV_Sanctuary.Meshes.SanctuarySkybox_Antenna2",
        "FX_ENV_Sanctuary.Meshes.Sanc_Building01_Skybox",
        "FX_ENV_Sanctuary.Meshes.Sanc_Building01_Roof_Skybox",
    ] {
        assert!(
            !plan_landed.meshes.iter().any(|m| m.path.eq_ignore_ascii_case(forbidden)),
            "forbidden takeoff mesh {forbidden} leaked into landed Sanctuary DrawPlan"
        );
    }
    // Verify no Sanctuary_Outer ExportKey appears in dynamic_placements.
    for key in plan_landed.dynamic_placements.keys() {
        let lvl = &scene.levels[key.level as usize].name;
        assert!(
            !lvl.eq_ignore_ascii_case("Sanctuary_Outer"),
            "Sanctuary_Outer dynamic placement leaked into landed DrawPlan"
        );
    }
}

#[test]
fn draw_plan_computes_world_aabbs_and_marks_sky_and_dynamic_batches_uncullable() {
    let mut s = scene();
    let plan = DrawPlan::build(&s);
    // Mesh A local vertices: (0,0,0), (10,0,0), (0,10,0) => local AABB [0..10, 0..10, 0..0].
    assert_eq!(plan.meshes[0].local_bounds(), Some(([0.0, 0.0, 0.0], [10.0, 10.0, 0.0])));

    // Batch 0 has two instances of Meshes.A with yaw +16384 (+90 deg: local +X -> world +Y, local +Y -> world -X)
    // at locations (1, 2, 3) and (9, 2, 3):
    //   inst 0 corners span x in [-9, 1], y in [2, 12], z = 3
    //   inst 1 corners span x in [-1, 9], y in [2, 12], z = 3
    // Union: min = (-9, 2, 3), max = (9, 12, 3).
    let (bmin, bmax) = plan.batches[0].bounds.expect("static batch has finite world AABB");
    let near = |a: [f32; 3], b: [f32; 3]| (0..3).all(|k| (a[k] - b[k]).abs() < 1e-3);
    assert!(near(bmin, [-9.0, 2.0, 3.0]), "min={bmin:?}");
    assert!(near(bmax, [9.0, 12.0, 3.0]), "max={bmax:?}");

    // Batch 2 (Meshes.B, collection at x=500, scale=1, identity rot): min=(500, 0, 0), max=(510, 10, 0).
    let b_batch = plan.batches.iter().find(|b| b.key.mesh == 1).unwrap();
    let (cmin, cmax) = b_batch.bounds.expect("collection batch has finite world AABB");
    assert!(near(cmin, [500.0, 0.0, 0.0]), "min={cmin:?}");
    assert!(near(cmax, [510.0, 10.0, 0.0]), "max={cmax:?}");

    // Sky batch (Mats.Glass via library) must have bounds == None so sky dome is never culled.
    let lib = library(&s);
    let plan_with_sky = DrawPlan::build_with(&s, Some(&lib));
    let sky_batch = plan_with_sky
        .batches
        .iter()
        .find(|b| {
            b.key
                .material
                .and_then(|m| plan_with_sky.slots.get(m as usize))
                .is_some_and(|slot| slot.sky.is_some())
        })
        .expect("sky batch present");
    assert_eq!(sky_batch.bounds, None, "sky batch must remain uncullable");

    // Non-sky translucent batch still receives valid world AABB.
    let translucent_batch = plan_with_sky
        .batches
        .iter()
        .find(|b| !b.key.mirrored && b.key.mesh == 0)
        .expect("translucent batch present");
    assert!(translucent_batch.bounds.is_some());

    // A batch containing a dynamic placement (InterpActor or WillowInteractiveObject) must have bounds == None.
    let dyn_key = ExportKey { level: 0, export: 99 };
    let mut dyn_p = placement("Meshes.A", attached([100.0, 200.0, 300.0], [1.0; 3]), false, Vec::new());
    dyn_p.owner_class = "Engine.InterpActor".into();
    s.placements.insert(dyn_key, dyn_p);
    let dyn_plan = DrawPlan::build(&s);
    let refs = &dyn_plan.dynamic_placements[&dyn_key];
    assert_eq!(refs.len(), 1);
    let dyn_batch = &dyn_plan.batches[refs[0].batch];
    assert_eq!(
        dyn_batch.bounds, None,
        "batch containing dynamic placement must be uncullable"
    );
    // Unaffected static batch (Meshes.B) still retains finite bounds.
    let static_b = dyn_plan.batches.iter().find(|b| b.key.mesh == 1).unwrap();
    assert!(static_b.bounds.is_some());
}

#[test]
fn mesh_local_bounds_ignores_non_finite_vertices_and_rejects_empty() {
    let mut m = MeshData {
        path: "Meshes.Empty".into(),
        vertices: Vec::new(),
        indices: Vec::new(),
        sections: Vec::new(),
        lightmap_uvs: false,
    };
    assert_eq!(m.local_bounds(), None);

    let v = |position| Vertex {
        position,
        normal: [0.0, 0.0, 1.0],
        uv: [0.0, 0.0],
        lightmap_uv: [0.0, 0.0],
    };
    m.vertices = vec![
        v([f32::NAN, 0.0, 0.0]),
        v([1.0, -2.0, 3.0]),
        v([f32::INFINITY, 5.0, 0.0]),
        v([-4.0, 6.0, -1.0]),
    ];
    assert_eq!(m.local_bounds(), Some(([-4.0, -2.0, -1.0], [1.0, 6.0, 3.0])));

    m.vertices = vec![v([f32::NAN, 0.0, 0.0])];
    assert_eq!(m.local_bounds(), None);
}

#[test]
fn draw_plan_sorts_batches_by_render_state_and_keeps_dynamic_indices_accurate() {
    let mut s = scene();
    // Add a two-sided mesh 0 placement and an InterpActor on a one-sided mesh 1 placement so batch sorting
    // reorders relative to BatchKey (mesh-first) order.
    let dyn_key = ExportKey { level: 0, export: 120 };
    let mut dyn_p = placement(
        "Meshes.B",
        attached([42.0, 84.0, 126.0], [1.0; 3]),
        false,
        vec![Some("Mats.Base".into())],
    );
    dyn_p.owner_class = "WillowGame.WillowInteractiveObject".into();
    s.placements.insert(dyn_key, dyn_p.clone());

    let plan = DrawPlan::build(&s);
    // Verify batches are sorted by (two_sided, mirrored, blend, material, lighting, mesh, section).
    for pair in plan.batches.windows(2) {
        let key_of = |b: &Batch| {
            let blend_rank = b
                .key
                .material
                .and_then(|m| plan.slots.get(m as usize))
                .map_or(0usize, |slot| blend_index(slot.blend));
            (
                b.key.two_sided,
                b.key.mirrored,
                blend_rank,
                b.key.material,
                b.key.lighting,
                b.key.mesh,
                b.key.section,
            )
        };
        assert!(
            key_of(&pair[0]) <= key_of(&pair[1]),
            "batches out of state-sorted order: {:?} > {:?}",
            pair[0].key,
            pair[1].key
        );
    }
    // Dynamic placement ref must point to the exact sorted batch and instance.
    let refs = &plan.dynamic_placements[&dyn_key];
    assert_eq!(refs.len(), 1);
    let inst = plan.batches[refs[0].batch].instances[refs[0].instance];
    assert_eq!(inst.world, world_affine(&dyn_p.pose).unwrap().to_engine());
    assert_eq!(plan.batches[refs[0].batch].bounds, None);
}

#[test]
fn draw_plan_skips_disabled_daytime_aurora_and_keeps_nighttime_aurora() {
    let mut s = Scene::empty("Test_P", SceneAssets::new("."));
    s.meshes.insert("Meshes.Borealis".into(), mesh(1));
    s.materials.insert(
        "Mats.DayAurora".into(),
        material(vec![texture("Tex.Caustic_Dif", Some("p_Diffuse"), 0)], Some(true)),
    );
    s.materials.insert(
        "Mats.NightAurora".into(),
        material(vec![texture("Tex.Caustic_Dif", Some("p_Diffuse"), 0)], Some(true)),
    );
    s.placements.insert(
        ExportKey { level: 0, export: 1 },
        placement(
            "Meshes.Borealis",
            attached([0.0, 0.0, 5000.0], [1.0; 3]),
            false,
            vec![Some("Mats.DayAurora".into())],
        ),
    );
    s.placements.insert(
        ExportKey { level: 0, export: 2 },
        placement(
            "Meshes.Borealis",
            attached([0.0, 0.0, 6000.0], [1.0; 3]),
            false,
            vec![Some("Mats.NightAurora".into())],
        ),
    );

    let mut lib = MaterialLibrary::default();
    let mut day_info = crate::material::MaterialInfo::empty();
    day_info.base = Some(crate::material::AURORA_MASTER.into());
    day_info.blend = Blend::Additive;
    day_info.lighting_model = Some("MLM_Unlit".into());
    day_info.scalars.push(("p_EnableAurara".into(), 0.0));
    lib.materials.insert("Mats.DayAurora".into(), day_info);

    let mut night_info = crate::material::MaterialInfo::empty();
    night_info.base = Some(crate::material::AURORA_MASTER.into());
    night_info.blend = Blend::Additive;
    night_info.lighting_model = Some("MLM_Unlit".into());
    night_info.scalars.push(("p_EnableAurara".into(), 1.0));
    lib.materials.insert("Mats.NightAurora".into(), night_info);

    let plan = DrawPlan::build_with(&s, Some(&lib));
    assert_eq!(plan.stats.blended_skipped, 1, "disabled daytime aurora must be skipped");
    assert_eq!(plan.stats.instances, 1, "enabled nighttime aurora must still draw");
    assert_eq!(plan.batches.len(), 1);
}

#[test]
fn decal_quad_clip_to_aabb_clamps_overhang_with_exact_proportional_uvs_and_rejects_floating() {
    let backing_wall = ([0.0, 0.0, -150.0], [300.0, 20.0, 150.0]);
    let base = DecalProjection {
        level: "Synth_P".into(),
        material: crate::material::DMAT_GRAFITTO_BURRITO_PATH.into(),
        texture: "Prop_Decals.GraffitoBurrito_Dif".into(),
        hit_location: [100.0, 0.0, 0.0],
        hit_normal: [0.0, -1.0, 0.0],
        hit_tangent: [1.0, 0.0, 0.0],
        hit_binormal: [0.0, 0.0, 1.0],
        width: 600.0,
        height: 300.0,
        tile_x: 2.0,
        tile_y: 2.0,
        offset_x: 0.25,
        offset_y: 0.5,
        decal_rotation_deg: 0.0,
    };

    // Overhanging 600 uu decal centered at x = 100 (unclipped x in [-200, +400]) must clamp to [0, 300]
    // with exact proportional UVs and zero stretching.
    let clipped = clip_decal_quad_to_aabb(&base, backing_wall).expect("backed decal must clip");
    assert_eq!(clipped.path, "OpenWillow.DecalQuad.ClippedAabb");
    assert_eq!(clipped.vertices.len(), 4);
    assert_eq!(clipped.indices.len(), 6);
    let mut min_x = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    for v in &clipped.vertices {
        assert!(v.position.iter().all(|c| c.is_finite()));
        assert!(v.uv.iter().all(|c| c.is_finite()));
        assert!((v.position[1] - (-DECAL_SURFACE_BIAS_UU)).abs() < 1e-3, "pos={:?}", v.position);
        assert!(v.position[0] >= -1e-2 && v.position[0] <= 300.0 + 1e-2, "x={:?}", v.position[0]);
        assert!(v.position[2] >= -150.0 - 1e-2 && v.position[2] <= 150.0 + 1e-2, "z={:?}", v.position[2]);
        min_x = min_x.min(v.position[0]);
        max_x = max_x.max(v.position[0]);
        // Exact proportional UV check: for -Y wall, screen-right (+U) is -X, screen-down (+V) is -Z.
        let lx = (100.0 - v.position[0]) / 600.0;
        let ly = -v.position[2] / 300.0;
        let expected_u = 0.25 + (lx + 0.5) * 2.0;
        let expected_v = 0.5 + (ly + 0.5) * 2.0;
        assert!(
            (v.uv[0] - expected_u).abs() < 1e-3 && (v.uv[1] - expected_v).abs() < 1e-3,
            "UV mismatch at {:?}: got {:?}, expected [{:?}, {:?}]",
            v.position,
            v.uv,
            expected_u,
            expected_v
        );
    }
    assert!((min_x - 0.0).abs() < 1e-2 && (max_x - 300.0).abs() < 1e-2);

    // Verify CCW outward-facing winding when viewed from outside the -Y wall.
    let view = frame::view_matrix([150.0, -500.0, 0.0], Rotator::new(0, 16384, 0)).unwrap();
    for tri in clipped.indices.chunks_exact(3) {
        let p = |i: u32| {
            let v = &clipped.vertices[i as usize];
            view.apply([v.position[0], v.position[1], v.position[2], 1.0])
        };
        let (a, b, c) = (p(tri[0]), p(tri[1]), p(tri[2]));
        let cross2 = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
        assert!(cross2 > 0.0, "clipped AABB quad must be CCW front-facing, cross2={cross2:?}");
    }

    // Off-wall projector 60 uu in front along +HitNormal snaps onto the front wall face (y = -1.5).
    let off_wall = DecalProjection {
        hit_location: [100.0, -60.0, 0.0],
        ..base.clone()
    };
    let snapped = clip_decal_quad_to_aabb(&off_wall, backing_wall).expect("off-wall within 128 uu snaps");
    for v in &snapped.vertices {
        assert!(
            (v.position[1] - (-DECAL_SURFACE_BIAS_UU)).abs() < 1e-3,
            "snapped decal must sit on front face y=-1.5, got {:?}",
            v.position
        );
    }

    // Floating mid-air decal 200 uu away along +HitNormal (outside 128 uu tolerance) is rejected.
    let too_far = DecalProjection {
        hit_location: [100.0, -200.0, 0.0],
        ..base.clone()
    };
    assert!(clip_decal_quad_to_aabb(&too_far, backing_wall).is_none());

    // Laterally disjoint decal (no overlap with backing wall) is rejected.
    let disjoint = DecalProjection {
        hit_location: [1200.0, 0.0, 0.0],
        width: 200.0,
        ..base.clone()
    };
    assert!(clip_decal_quad_to_aabb(&disjoint, backing_wall).is_none());

    // Non-finite or inverted backing AABBs are rejected.
    assert!(clip_decal_quad_to_aabb(&base, ([f32::NAN, 0.0, 0.0], [300.0, 20.0, 150.0])).is_none());
    assert!(clip_decal_quad_to_aabb(&base, ([300.0, 0.0, 0.0], [0.0, 20.0, 150.0])).is_none());
}

#[test]
fn decal_scene_projection_snaps_off_wall_projector_without_interior_bleed_and_skips_floating() {
    let make_wall = |path: &str, y: f32, normal: [f32; 3]| MeshData {
        path: path.into(),
        vertices: vec![
            Vertex { position: [400.0, y, 150.0], normal, uv: [0.0, 0.0], lightmap_uv: [0.0, 0.0] },
            Vertex { position: [0.0, y, 150.0], normal, uv: [1.0, 0.0], lightmap_uv: [1.0, 0.0] },
            Vertex { position: [0.0, y, -150.0], normal, uv: [1.0, 1.0], lightmap_uv: [1.0, 1.0] },
            Vertex { position: [400.0, y, -150.0], normal, uv: [0.0, 1.0], lightmap_uv: [0.0, 1.0] },
        ],
        indices: vec![0, 3, 2, 0, 2, 1],
        sections: vec![SectionRange { first_index: 0, index_count: 6 }],
        lightmap_uvs: false,
    };

    // Exterior wall at y = 0 (bounds = None simulating dynamic-shared batch to verify it is not skipped),
    // interior back wall at y = 80 facing -Y, and a separate back-facing wall at x in [800, 1200], y = 0 facing +Y.
    let ext_wall = make_wall("Synth.ExtWall", 0.0, [0.0, -1.0, 0.0]);
    let int_wall = make_wall("Synth.IntWall", 80.0, [0.0, -1.0, 0.0]);
    let mut back_wall = make_wall("Synth.BackWall", 0.0, [0.0, 1.0, 0.0]);
    for v in &mut back_wall.vertices {
        v.position[0] += 800.0;
    }

    let wall_slot = MaterialSlot {
        path: "Synth.WallMat".into(),
        diffuse: Vec::new(),
        constant: Some([0.5, 0.5, 0.5]),
        blend: Blend::Opaque,
        unlit: false,
        clip: DEFAULT_CLIP,
        sky: None,
        normal_candidates: Vec::new(),
        emissive_candidates: Vec::new(),
        specular_candidates: Vec::new(),
        diffuse_tint: [1.0; 3],
        emissive_color: [0.0; 3],
        specular_color: DEFAULT_DIELECTRIC_SPECULAR_COLOR,
        specular_power: DEFAULT_SPECULAR_POWER,
        snow_overlay: [0.0; 4],
        extra: None,
    };
    let id = Instance::new(&Affine::IDENTITY);
    let int_bounds = instances_world_bounds(int_wall.local_bounds(), std::slice::from_ref(&id));
    let back_bounds = instances_world_bounds(back_wall.local_bounds(), std::slice::from_ref(&id));

    let mut plan = DrawPlan {
        meshes: vec![ext_wall, int_wall, back_wall],
        slots: vec![wall_slot],
        lightings: Vec::new(),
        batches: vec![
            Batch {
                key: BatchKey { mesh: 0, section: 0, material: Some(0), lighting: None, two_sided: false, mirrored: false },
                instances: vec![id],
                bounds: None,
            },
            Batch {
                key: BatchKey { mesh: 1, section: 0, material: Some(0), lighting: None, two_sided: false, mirrored: false },
                instances: vec![id],
                bounds: int_bounds,
            },
            Batch {
                key: BatchKey { mesh: 2, section: 0, material: Some(0), lighting: None, two_sided: false, mirrored: false },
                instances: vec![id],
                bounds: back_bounds,
            },
        ],
        dynamic_placements: DetMap::new(),
        stats: PlanStats::default(),
    };

    let base_decal = DecalProjection {
        level: "Synth_P".into(),
        material: crate::material::DMAT_GRAFITTO_BURRITO_PATH.into(),
        texture: "Prop_Decals.GraffitoBurrito_Dif".into(),
        hit_location: [200.0, 0.0, 0.0],
        hit_normal: [0.0, -1.0, 0.0],
        hit_tangent: [1.0, 0.0, 0.0],
        hit_binormal: [0.0, 0.0, 1.0],
        width: 240.0,
        height: 160.0,
        tile_x: 1.0,
        tile_y: 1.0,
        offset_x: 0.0,
        offset_y: 0.0,
        decal_rotation_deg: 0.0,
    };
    // 1. Flush on exterior wall -> clips to y = -1.5, never bleeds to interior wall y = 80.
    let flush = base_decal.clone();
    // 2. UE3 projector 70 uu off exterior wall, overhanging corner x = 0 -> snaps to y = -1.5, clipped at x >= 0.
    let off_wall_corner = DecalProjection {
        hit_location: [60.0, -70.0, 0.0],
        width: 300.0,
        ..base_decal.clone()
    };
    // 3. Floating mid-air 220 uu off exterior wall -> skipped!
    let floating = DecalProjection {
        hit_location: [200.0, -220.0, 0.0],
        ..base_decal.clone()
    };
    // 4. Only a back-facing one-sided wall at x=1000 -> skipped!
    let back_facing_only = DecalProjection {
        hit_location: [1000.0, 0.0, 0.0],
        ..base_decal.clone()
    };

    let added = append_allowlisted_decal_quads(
        &mut plan,
        &[flush, off_wall_corner, floating, back_facing_only],
        &[],
    );
    assert_eq!(added, 2, "flush and off-wall backed decals accepted; floating and back-facing skipped");
    assert_eq!(plan.stats.decals_skipped_unbacked, 2);

    let decal_meshes: Vec<&MeshData> = plan
        .meshes
        .iter()
        .filter(|m| m.path == "OpenWillow.DecalQuad.Clipped")
        .collect();
    assert_eq!(decal_meshes.len(), 2);
    for dm in &decal_meshes {
        for v in &dm.vertices {
            assert!(
                (v.position[1] - (-DECAL_SURFACE_BIAS_UU)).abs() < 1e-3,
                "every clipped decal vertex must lie on exterior wall y=-1.5 (no bleed to y=80, no float at y=-71.5), got {:?}",
                v.position
            );
            assert!(
                v.position[0] >= -1e-2 && v.position[0] <= 400.0 + 1e-2,
                "decal must never overhang wall corner [0, 400], got {:?}",
                v.position
            );
        }
    }
    // Second clipped decal (off_wall_corner: centered at x=60, width=300 => unclipped [-90..210], clipped [0..210]):
    // u at x=210 (lx=-0.5) => 0.0, u at x=0 (lx=+0.2) => 0.7 (proportional, unstretched).
    let corner_mesh = decal_meshes[1];
    let min_x = corner_mesh.vertices.iter().map(|v| v.position[0]).fold(f32::INFINITY, f32::min);
    let max_u = corner_mesh.vertices.iter().map(|v| v.uv[0]).fold(f32::NEG_INFINITY, f32::max);
    assert!((min_x - 0.0).abs() < 1e-2, "clipped corner min_x={min_x:?}");
    assert!((max_u - 0.7).abs() < 1e-3, "clipped corner max_u={max_u:?}");
}

#[test]
fn spatial_clustering_leaves_small_compact_blended_and_dynamic_batches_untouched() {
    let build_scene = |positions: &[[f32; 3]], dynamic_first: bool| -> (Scene, ExportKey) {
        let mut s = Scene::empty("ClusterTest_P", SceneAssets::new("."));
        s.meshes.insert("Meshes.Prop".into(), mesh(1));
        s.materials.insert(
            "Mats.Base".into(),
            material(vec![texture("Tex.Base_Dif", Some("p_Diffuse"), 0)], Some(false)),
        );
        let first_key = ExportKey { level: 0, export: 1 };
        for (i, &pos) in positions.iter().enumerate() {
            let mut p = placement("Meshes.Prop", attached(pos, [1.0; 3]), false, Vec::new());
            if dynamic_first && i == 0 {
                p.owner_class = "Engine.InterpActor".into();
            }
            s.placements.insert(
                ExportKey {
                    level: 0,
                    export: i32::try_from(i).unwrap() + 1,
                },
                p,
            );
        }
        (s, first_key)
    };

    // 1. 7 instances spanning 24,000 uu (< 8 threshold) -> stays 1 batch untouched.
    let wide_7: Vec<[f32; 3]> = (0..7).map(|i| [(i as f32) * 4000.0, 0.0, 0.0]).collect();
    let (s7, _) = build_scene(&wide_7, false);
    let p7 = DrawPlan::build(&s7);
    assert_eq!(p7.batches.len(), 1);
    assert_eq!(p7.batches[0].instances.len(), 7);
    assert_eq!(p7.stats.spatial_split_batches, 0);

    // 2. 16 instances packed inside [0..2000] (diagonal <= 4096 uu) -> stays 1 batch untouched.
    let compact_16: Vec<[f32; 3]> = (0..16).map(|i| [(i as f32) * 120.0, 0.0, 0.0]).collect();
    let (sc, _) = build_scene(&compact_16, false);
    let pc = DrawPlan::build(&sc);
    assert_eq!(pc.batches.len(), 1);
    assert_eq!(pc.batches[0].instances.len(), 16);
    assert_eq!(pc.stats.spatial_split_batches, 0);

    // 3. 16 blended (Translucent) instances spanning 30,000 uu -> stays 1 batch untouched.
    let wide_16: Vec<[f32; 3]> = (0..16).map(|i| [(i as f32) * 2000.0, 0.0, 0.0]).collect();
    let (sb, _) = build_scene(&wide_16, false);
    let mut lib = MaterialLibrary::default();
    lib.materials.insert(
        "Mats.Base".into(),
        crate::material::MaterialInfo {
            blend: Blend::Translucent,
            two_sided: Some(false),
            diffuse: DiffuseSource::Named,
            ..crate::material::MaterialInfo::empty()
        },
    );
    let pb = DrawPlan::build_with(&sb, Some(&lib));
    assert_eq!(pb.batches.len(), 1);
    assert_eq!(pb.batches[0].instances.len(), 16);
    assert_eq!(pb.stats.spatial_split_batches, 0);

    // 4. 16 opaque instances with 1 dynamic InterpActor -> stays 1 uncullable batch and dynamic ref stays valid.
    let (sd, dyn_key) = build_scene(&wide_16, true);
    let pd = DrawPlan::build(&sd);
    assert_eq!(pd.batches.len(), 1);
    assert_eq!(pd.batches[0].bounds, None);
    assert_eq!(pd.stats.spatial_split_batches, 0);
    let refs = &pd.dynamic_placements[&dyn_key];
    assert_eq!(refs.len(), 1);
    assert_eq!(refs[0].batch, 0);
    assert_eq!(refs[0].instance, 0);
}

#[test]
fn spatial_clustering_splits_map_wide_opaque_and_masked_batches_deterministically_with_tight_aabbs() {
    use crate::lightmap::{ComponentLight, LightMap, SceneLighting, ShadowMap};

    let mut s = Scene::empty("WideWorld_P", SceneAssets::new("."));
    s.meshes.insert("Meshes.Rock".into(), mesh(1));
    s.meshes.insert("Meshes.Fence".into(), mesh(1));
    s.materials.insert(
        "Mats.Base".into(),
        material(vec![texture("Tex.Rock_Dif", Some("p_Diffuse"), 0)], Some(false)),
    );
    s.materials.insert(
        "Mats.Fence".into(),
        material(vec![texture("Tex.Fence_Dif", Some("p_Diffuse"), 0)], Some(true)),
    );

    let mut lib = MaterialLibrary::default();
    lib.materials.insert(
        "Mats.Base".into(),
        crate::material::MaterialInfo {
            blend: Blend::Opaque,
            two_sided: Some(false),
            diffuse: DiffuseSource::Named,
            ..crate::material::MaterialInfo::empty()
        },
    );
    lib.materials.insert(
        "Mats.Fence".into(),
        crate::material::MaterialInfo {
            blend: Blend::Masked,
            two_sided: Some(true),
            diffuse: DiffuseSource::Named,
            ..crate::material::MaterialInfo::empty()
        },
    );

    let mut lighting = SceneLighting::default();
    lighting.uv_sets.insert("Meshes.Rock".into(), 0);

    // 24 opaque rocks interleaved across 3 distant map clusters well inside cells 0, 3, and 6
    // (x ~ 500, x ~ 12_500, x ~ 25_000), each with distinct texture lightmap & shadow rects to
    // verify per-instance metadata preservation.
    let mut expected_rocks: Vec<(Mat4, [f32; 4], [f32; 4])> = Vec::new();
    let cluster_bases = [500.0f32, 12_500.0, 25_000.0];
    for i in 0..24usize {
        let cluster = i % 3;
        let local_idx = i / 3;
        let pos = [cluster_bases[cluster] + (local_idx as f32) * 50.0, 100.0, 25.0];
        let p = placement("Meshes.Rock", attached(pos, [1.0; 3]), false, Vec::new());
        let world = world_affine(&p.pose).unwrap().to_engine();
        let lm_rect = [0.25, 0.25, (i as f32) * 0.01, 0.125];
        let sh_rect = [0.5, 0.5, 0.0, (i as f32) * 0.02];
        expected_rocks.push((world, lm_rect, sh_rect));

        let key = ExportKey { level: 0, export: i32::try_from(i).unwrap() + 1 };
        s.placements.insert(key, p);
        lighting.components.insert(
            key,
            ComponentLight {
                light_map: Some(LightMap::Texture {
                    textures: [Some("lightmap:WideWorld_P.Env".into()), None, None],
                    scales: [[1.0; 3], [1.0; 3], [0.0; 3]],
                    uv_scale: [lm_rect[0], lm_rect[1]],
                    uv_bias: [lm_rect[2], lm_rect[3]],
                }),
                shadow: Some(ShadowMap {
                    texture: "lightmap:WideWorld_P.Shadow".into(),
                    uv_scale: [sh_rect[0], sh_rect[1]],
                    uv_bias: [sh_rect[2], sh_rect[3]],
                    shadow_factor: true,
                }),
                override_colors: None,
            },
        );
    }

    // 16 masked fences split across 2 distant regions (y ~ 500 and y ~ 16_500).
    for i in 0..16usize {
        let y_base = if i % 2 == 0 { 500.0 } else { 16_500.0 };
        let pos = [0.0, y_base + ((i / 2) as f32) * 40.0, 0.0];
        let p = placement(
            "Meshes.Fence",
            attached(pos, [1.0; 3]),
            false,
            vec![Some("Mats.Fence".into())],
        );
        s.placements.insert(
            ExportKey { level: 1, export: i32::try_from(i).unwrap() + 1 },
            p,
        );
    }

    let plan_a = DrawPlan::build_lit(&s, Some(&lib), Some(&lighting));
    let plan_b = DrawPlan::build_lit(&s, Some(&lib), Some(&lighting));
    assert_eq!(plan_a, plan_b, "spatial clustering must be 100% deterministic across runs");
    assert_eq!(plan_a.stats.spatial_split_batches, 2);
    assert_eq!(plan_a.stats.instances, 40);

    let rock_mesh_id = plan_a
        .meshes
        .iter()
        .position(|m| m.path == "Meshes.Rock")
        .unwrap() as u32;
    let rock_local = plan_a.meshes[rock_mesh_id as usize].local_bounds();
    let rock_batches: Vec<&Batch> = plan_a
        .batches
        .iter()
        .filter(|b| b.key.mesh == rock_mesh_id)
        .collect();
    assert_eq!(rock_batches.len(), 3, "24 rocks across 3 distant zones must split into 3 sub-batches");

    let mut collected_rocks: Vec<(Mat4, [f32; 4], [f32; 4])> = Vec::new();
    let mut prev_min_x = f32::NEG_INFINITY;
    for rb in &rock_batches {
        assert_eq!(rb.instances.len(), 8);
        let bounds = rb.bounds.expect("sub-batch must carry tight world bounds");
        assert_eq!(
            Some(bounds),
            instances_world_bounds(rock_local, &rb.instances),
            "sub-batch bounds must match exact recomputed world AABB"
        );
        let diag = aabb_diagonal_f64(bounds);
        assert!(
            diag < 1_000.0,
            "sub-batch diagonal must shrink drastically from >24000 uu, got {diag:?}"
        );
        assert!(
            bounds.0[0] > prev_min_x,
            "sub-batches must be emitted in deterministic ascending spatial cell order"
        );
        prev_min_x = bounds.0[0];
        for inst in &rb.instances {
            collected_rocks.push((inst.world, inst.light.lightmap_rect, inst.light.shadow_rect));
        }
    }
    assert_eq!(collected_rocks.len(), expected_rocks.len());
    for expected in &expected_rocks {
        assert!(
            collected_rocks.contains(expected),
            "exact instance transform and baked lightmap/shadow metadata must be preserved"
        );
    }

    // Masked fences must also split cleanly into 2 tight sub-batches.
    let fence_mesh_id = plan_a
        .meshes
        .iter()
        .position(|m| m.path == "Meshes.Fence")
        .unwrap() as u32;
    let fence_batches: Vec<&Batch> = plan_a
        .batches
        .iter()
        .filter(|b| b.key.mesh == fence_mesh_id)
        .collect();
    assert_eq!(fence_batches.len(), 2);
    assert_eq!(fence_batches[0].instances.len(), 8);
    assert_eq!(fence_batches[1].instances.len(), 8);
    for fb in &fence_batches {
        assert!(aabb_diagonal_f64(fb.bounds.unwrap()) < 1_000.0);
    }

    // Render-state sort order must remain monotonically non-decreasing across all batches.
    for pair in plan_a.batches.windows(2) {
        let rank = |b: &Batch| {
            let blend_rank = b
                .key
                .material
                .and_then(|m| plan_a.slots.get(m as usize))
                .map_or(0usize, |slot| blend_index(slot.blend));
            (
                b.key.two_sided,
                b.key.mirrored,
                blend_rank,
                b.key.material,
                b.key.lighting,
                b.key.mesh,
                b.key.section,
            )
        };
        assert!(rank(&pair[0]) <= rank(&pair[1]));
    }
}

#[test]
fn spatial_clustering_coalesces_adjacent_orphans_and_caps_sparse_batch_splits() {
    let local = ([0.0, 0.0, 0.0], [10.0, 10.0, 10.0]);
    let key = BatchKey {
        mesh: 0,
        section: 0,
        material: Some(0),
        lighting: None,
        two_sided: false,
        mirrored: false,
    };
    let inst_at = |x: f32| {
        let aff = frame::Placement::new([x, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
            .affine()
            .unwrap();
        Instance::new(&aff)
    };

    // 1. Orphan coalescing: 7 instances in cell 0 (x=100..700), 1 singleton in adjacent cell 1 (x=4200),
    //    and 1 truly isolated instance in distant cell 3 (x=16000) -> adjacent singleton coalesces into
    //    cell 0 (8 instances) while distant cell 3 stays separated (1 instance).
    let mut mixed: Vec<Instance> = (0..7).map(|i| inst_at(100.0 + (i as f32) * 80.0)).collect();
    mixed.push(inst_at(4_200.0));
    mixed.push(inst_at(16_000.0));
    let full = instances_world_bounds(Some(local), &mixed).unwrap();
    let split = split_wide_opaque_batch(key, mixed.clone(), local, full);
    assert_eq!(split.len(), 2, "adjacent orphan coalesces; distant isolated instance stays separate");
    assert_eq!(split[0].instances.len(), 8);
    assert_eq!(split[1].instances.len(), 1);
    assert!(aabb_diagonal_f64(split[0].bounds.unwrap()) < 4_500.0);
    assert!(aabb_diagonal_f64(split[1].bounds.unwrap()) < 50.0);

    // 2. Sparse worst-case: 40 instances spaced 5000 uu apart (every instance in its own 4096 cell)
    //    must step cell size up to stay within SPATIAL_CLUSTER_MAX_SUB_BATCHES while shrinking AABBs.
    let sparse: Vec<Instance> = (0..40).map(|i| inst_at((i as f32) * 5_000.0)).collect();
    let full_sparse = instances_world_bounds(Some(local), &sparse).unwrap();
    let full_diag = aabb_diagonal_f64(full_sparse);
    let split_sparse = split_wide_opaque_batch(key, sparse.clone(), local, full_sparse);
    assert!(split_sparse.len() >= 2 && split_sparse.len() <= SPATIAL_CLUSTER_MAX_SUB_BATCHES);
    let total_insts: usize = split_sparse.iter().map(|b| b.instances.len()).sum();
    assert_eq!(total_insts, 40, "exact instance count preserved");
    let max_sub_diag = split_sparse
        .iter()
        .map(|b| aabb_diagonal_f64(b.bounds.unwrap()))
        .fold(0.0f64, f64::max);
    assert!(
        max_sub_diag < full_diag * 0.25,
        "capped sparse clustering must still cut max diagonal >4x: full={full_diag:?}, max_sub={max_sub_diag:?}"
    );
}
