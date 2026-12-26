//! Wave 33-D (`w33-foliage-ext`) E2E tests & real-install 5-map foliage census.
//!
//! Pure synthetic tests always run in CI (zero BL2 install dependency, zero `wgpu`).
//! Real-install 5-map census test is marked `#[ignore = "requires local BL2 install"]`.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};

use ow_assets::mesh::{MeshAsset, MeshLod, MeshSection, MeshVertex};
use ow_assets::scene::{
    ActorPose, ComponentPose, ExportKey, HiddenFlags, INSTANCED_FOLIAGE_ACTOR,
    INSTANCED_SM_DATA_STRIDE_BYTES, INSTANCED_STATIC_MESH_COMPONENT, INTERACTIVE_FOLIAGE_ACTOR,
    INTERACTIVE_FOLIAGE_COMPONENT, MAX_INSTANCED_FOLIAGE_PER_COMPONENT, PLACED_OWNER_CLASSES,
    Placement, Pose, ScaleSource, Scene, SceneAssets, SceneMaterial, SceneMesh, MaterialStatus,
    MeshStatus, decode_per_instance_sm_data,
};
use ow_core::units::Rotator;
use ow_host::draw::{DrawPlan, MAX_INSTANCES_PER_BATCH};
use ow_host::material::{
    Blend, DEFAULT_CLIP, MAX_OPACITY_MASK_CLIP, MIN_OPACITY_MASK_CLIP, MaterialInfo,
    MaterialLibrary, NO_DRAW_MASTER, is_cutout_foliage_material, sanitize_opacity_mask_clip,
};
use ow_package::package::Package;
use ow_package::props::{self, NoArrayTypes, PropEntry, PropValue};

const FIVE_MAPS: [&str; 5] = [
    "Menumap",
    "Glacial_P",
    "SouthernShelf_P",
    "Ice_P",
    "Sanctuary_P",
];

fn make_raw_per_instance_sm_data(transforms: &[[f32; 16]]) -> PropValue {
    let mut bytes = Vec::with_capacity(4 + transforms.len() * INSTANCED_SM_DATA_STRIDE_BYTES);
    bytes.extend_from_slice(&(transforms.len() as i32).to_le_bytes());
    for m in transforms {
        for f in m {
            bytes.extend_from_slice(&f.to_le_bytes());
        }
        // LightmapUVBias + ShadowmapUVBias
        for bias in [0.1f32, 0.2, 0.3, 0.4] {
            bytes.extend_from_slice(&bias.to_le_bytes());
        }
    }
    PropValue::Raw(bytes)
}

fn identity_matrix_at(tx: f32, ty: f32, tz: f32) -> [f32; 16] {
    [
        1.0, 0.0, 0.0, 0.0,
        0.0, 1.0, 0.0, 0.0,
        0.0, 0.0, 1.0, 0.0,
        tx, ty, tz, 1.0,
    ]
}

fn make_unit_triangle_mesh() -> MeshAsset {
    let mut lod = MeshLod::default();
    lod.vertices = [
        [0.0, 0.0, 0.0],
        [64.0, 0.0, 0.0],
        [0.0, 64.0, 0.0],
    ]
    .into_iter()
    .enumerate()
    .map(|(i, pos)| {
        let mut v = MeshVertex::default();
        v.position = pos;
        v.normal = [0.0, 0.0, 1.0];
        v.uvs = vec![[i as f32 * 0.5, i as f32 * 0.5]];
        v
    })
    .collect();
    lod.indices = vec![0, 1, 2];
    let mut section = MeshSection::default();
    section.first_index = 0;
    section.face_count = 1;
    section.min_vertex = 0;
    section.max_vertex = 2;
    lod.sections = vec![section];
    let mut asset = MeshAsset::default();
    asset.lods.push(lod);
    asset
}

fn make_material_info(
    base: Option<&str>,
    blend: Blend,
    two_sided: Option<bool>,
    clip: f32,
) -> MaterialInfo {
    let mut info = MaterialInfo::empty();
    info.base = base.map(str::to_string);
    info.blend = blend;
    info.two_sided = two_sided;
    info.opacity_mask_clip = clip;
    info
}

// ============================================================================
// Pure Synthetic CI Tests (zero BL2 install dependency, zero wgpu)
// ============================================================================

#[test]
fn synth_per_instance_sm_data_raw_and_tagged_decoding() {
    assert!(PLACED_OWNER_CLASSES.contains(&INTERACTIVE_FOLIAGE_ACTOR));
    assert!(PLACED_OWNER_CLASSES.contains(&INSTANCED_FOLIAGE_ACTOR));
    assert_eq!(INTERACTIVE_FOLIAGE_COMPONENT, "Engine.InteractiveFoliageComponent");
    assert_eq!(INSTANCED_STATIC_MESH_COMPONENT, "Engine.InstancedStaticMeshComponent");

    // 1. Raw 80-byte stride payload (3 valid affine transforms).
    let raw = make_raw_per_instance_sm_data(&[
        identity_matrix_at(10.0, 20.0, 30.0),
        identity_matrix_at(-40.0, 50.0, 60.0),
        identity_matrix_at(100.0, 200.0, 0.0),
    ]);
    let instances = decode_per_instance_sm_data(&raw, MAX_INSTANCED_FOLIAGE_PER_COMPONENT)
        .expect("3 valid raw instances must decode");
    assert_eq!(instances.len(), 3);
    assert_eq!(instances[0].matrix[12..15], [10.0, 20.0, 30.0]);
    assert_eq!(instances[1].matrix[12..15], [-40.0, 50.0, 60.0]);
    assert_eq!(instances[2].matrix[12..15], [100.0, 200.0, 0.0]);

    // 2. Tagged struct array payload (`PerInstanceSMData` -> `InstancedStaticMeshInstanceData`).
    let mut raw_mat = Vec::with_capacity(64);
    for f in identity_matrix_at(12.5, -33.0, 4.0) {
        raw_mat.extend_from_slice(&f.to_le_bytes());
    }
    let tagged_array = PropValue::Array(vec![PropValue::Struct {
        ty: "InstancedStaticMeshInstanceData".to_string(),
        fields: vec![PropEntry::new("Transform", 0, PropValue::Raw(raw_mat), None)],
        start: 0,
    }]);
    let tagged_instances =
        decode_per_instance_sm_data(&tagged_array, MAX_INSTANCED_FOLIAGE_PER_COMPONENT)
            .expect("tagged struct array must decode");
    assert_eq!(tagged_instances.len(), 1);
    assert_eq!(tagged_instances[0].matrix[12..15], [12.5, -33.0, 4.0]);
}

#[test]
fn synth_per_instance_sm_data_rejects_corrupt_and_huge_counts() {
    // 1. Huge count (1_000_000) must be rejected immediately without OOM.
    let huge = PropValue::Raw(1_000_000i32.to_le_bytes().to_vec());
    assert!(
        decode_per_instance_sm_data(&huge, MAX_INSTANCED_FOLIAGE_PER_COMPONENT).is_err(),
        "huge raw count must fail cap check"
    );

    // 2. Negative count must be rejected.
    let neg = PropValue::Raw((-1i32).to_le_bytes().to_vec());
    assert!(
        decode_per_instance_sm_data(&neg, MAX_INSTANCED_FOLIAGE_PER_COMPONENT).is_err(),
        "negative raw count must fail"
    );

    // 3. Truncated buffer (count=1 but only 16 bytes) must fail structural size oracle.
    let mut trunc = Vec::new();
    trunc.extend_from_slice(&1i32.to_le_bytes());
    trunc.extend_from_slice(&[0u8; 16]);
    assert!(
        decode_per_instance_sm_data(&PropValue::Raw(trunc), MAX_INSTANCED_FOLIAGE_PER_COMPONENT)
            .is_err(),
        "truncated buffer must fail size check"
    );

    // 4. Non-finite float inside transform must fail.
    let mut bad_nan = identity_matrix_at(0.0, 0.0, 0.0);
    bad_nan[12] = f32::NAN;
    let raw_nan = make_raw_per_instance_sm_data(&[bad_nan]);
    assert!(
        decode_per_instance_sm_data(&raw_nan, MAX_INSTANCED_FOLIAGE_PER_COMPONENT).is_err(),
        "NaN matrix must fail"
    );

    // 5. Non-affine matrix (w != 1.0) must fail.
    let mut bad_affine = identity_matrix_at(0.0, 0.0, 0.0);
    bad_affine[15] = 0.0;
    let raw_affine = make_raw_per_instance_sm_data(&[bad_affine]);
    assert!(
        decode_per_instance_sm_data(&raw_affine, MAX_INSTANCED_FOLIAGE_PER_COMPONENT).is_err(),
        "non-affine matrix must fail"
    );

    // 6. Tagged array exceeding cap must fail.
    let oversized_tagged = PropValue::Array(vec![PropValue::Int(0); 5]);
    assert!(
        decode_per_instance_sm_data(&oversized_tagged, 4).is_err(),
        "tagged array exceeding cap must fail"
    );
}

#[test]
fn synth_cutout_foliage_classification_all_maps_and_clip_sanitization() {
    // Clip sanitization strictly finite in 0.01..=0.99.
    assert_eq!(sanitize_opacity_mask_clip(f32::NAN), DEFAULT_CLIP);
    assert_eq!(sanitize_opacity_mask_clip(f32::INFINITY), DEFAULT_CLIP);
    assert_eq!(sanitize_opacity_mask_clip(f32::NEG_INFINITY), DEFAULT_CLIP);
    assert_eq!(sanitize_opacity_mask_clip(-5.0), MIN_OPACITY_MASK_CLIP);
    assert_eq!(sanitize_opacity_mask_clip(0.0), MIN_OPACITY_MASK_CLIP);
    assert_eq!(sanitize_opacity_mask_clip(0.005), MIN_OPACITY_MASK_CLIP);
    assert!((sanitize_opacity_mask_clip(0.3333) - 0.3333).abs() < 1e-6);
    assert_eq!(sanitize_opacity_mask_clip(1.0), MAX_OPACITY_MASK_CLIP);
    assert_eq!(sanitize_opacity_mask_clip(2.5), MAX_OPACITY_MASK_CLIP);

    // Cutout foliage across all 5 maps (not just Menumap's Foliage3TypeCombiner).
    let foliage_cases = [
        (
            "Prop_Plants.Materials.Foliage3TypeCombiner",
            None,
            Blend::Masked,
        ),
        (
            "Prop_Plants.Materials.Foliage3TypeCombinerWiggle",
            None,
            Blend::Masked,
        ),
        (
            "Prop_Plants.Mat_Prop_Shrub",
            Some("Prop_Plants.Materials.Mat_Shrub_01"),
            Blend::Masked,
        ),
        (
            "Prop_Trees.Materials.Mati_SwampBranch",
            Some("Prop_Trees.Materials.Mat_SwampBranch"),
            Blend::Masked,
        ),
        (
            "Prop_Plants.Materials.Mati_DeadTree01",
            Some("Common_Materials.Environment.Master_WorldMasked"),
            Blend::Masked,
        ),
        (
            "Prop_Plants.Materials.Mati_Lily",
            Some("Common_Materials.Environment.Master_Wind"),
            Blend::Masked,
        ),
    ];
    for (mat_path, base, blend) in foliage_cases {
        let info = make_material_info(base, blend, Some(false), 0.3333);
        assert!(
            is_cutout_foliage_material(mat_path, &info),
            "{mat_path} must be classified as cutout foliage"
        );
    }

    // Non-foliage materials must NOT be misclassified.
    let non_foliage_cases = [
        (NO_DRAW_MASTER, None, Blend::Masked),
        ("Common_Meshes.Collision.Mat_Collision", None, Blend::Masked),
        (
            "FX_Shared_Foliage_px.Materials.Grass_BulletImpact_DIFF_Mat",
            None,
            Blend::Masked,
        ),
        ("Env_Ice.Materials.Mat_ColdGrass", None, Blend::Opaque),
        ("Env_Grass.Materials.Mat_RockBluff_Grass_Light", None, Blend::Opaque),
        ("Prop_Decals.DMat_GrafittoBurrito", None, Blend::Masked),
    ];
    for (mat_path, base, blend) in non_foliage_cases {
        let info = make_material_info(base, blend, Some(false), 0.3333);
        assert!(
            !is_cutout_foliage_material(mat_path, &info),
            "{mat_path} must NOT be classified as cutout foliage"
        );
    }
}

#[test]
fn synth_draw_plan_foliage_two_sided_masked_clip_and_batch_cap() {
    let mat_path = "Prop_Plants.Materials.Mati_Shrub_01";
    let mesh_path = "Prop_Plants.Meshes.SynthShrub_01";

    let mut scene = Scene::empty("SynthFoliage_P", SceneAssets::new(Path::new(".")));
    scene.meshes.insert(
        mesh_path.to_string(),
        SceneMesh {
            holder: None,
            status: MeshStatus::Decoded(make_unit_triangle_mesh()),
            section_materials: vec![Some(mat_path.to_string())],
        },
    );
    scene.materials.insert(
        mat_path.to_string(),
        SceneMaterial {
            class: "Engine.MaterialInstanceConstant".to_string(),
            parent: Some("Prop_Plants.Materials.Mat_Shrub_01".to_string()),
            textures: Vec::new(),
            two_sided: Some(false),
            status: MaterialStatus::Read,
        },
    );

    // Interactive foliage + instanced foliage placements.
    scene.placements.insert(
        ExportKey { level: 0, export: 1 },
        Placement {
            path: "TheWorld.PersistentLevel.InteractiveFoliageActor_0.InteractiveFoliageComponent_0"
                .to_string(),
            owner_class: INTERACTIVE_FOLIAGE_ACTOR.to_string(),
            mesh: mesh_path.to_string(),
            pose: Pose::Attached {
                actor: ActorPose {
                    location: [0.0, 0.0, 0.0],
                    rotation: Rotator::new(0, 0, 0),
                    draw_scale: 1.0,
                    draw_scale3d: [1.0, 1.0, 1.0],
                },
                component: ComponentPose {
                    translation: [0.0, 0.0, 0.0],
                    rotation: Rotator::new(0, 0, 0),
                    scale: 1.0,
                    scale3d: [1.0, 1.0, 1.0],
                },
            },
            hidden: HiddenFlags::default(),
            materials: vec![Some(mat_path.to_string())],
        },
    );
    scene.placements.insert(
        ExportKey { level: 0, export: 2 },
        Placement {
            path: "TheWorld.PersistentLevel.InstancedFoliageActor_0.InstancedStaticMeshComponent_0"
                .to_string(),
            owner_class: INSTANCED_FOLIAGE_ACTOR.to_string(),
            mesh: mesh_path.to_string(),
            pose: Pose::Collection {
                matrix: identity_matrix_at(128.0, 64.0, 0.0),
                scale3d: [1.0, 1.0, 1.0],
                scale: 1.0,
                scale_source: ScaleSource::CollectionTail,
            },
            hidden: HiddenFlags::default(),
            materials: vec![Some(mat_path.to_string())],
        },
    );

    let mut library = MaterialLibrary::default();
    library.materials.insert(
        mat_path.to_string(),
        make_material_info(
            Some("Prop_Plants.Materials.Mat_Shrub_01"),
            Blend::Masked,
            Some(false),
            f32::NAN,
        ),
    );

    let plan = DrawPlan::build_with(&scene, Some(&library));
    assert_eq!(plan.stats.drawn, 2);
    assert_eq!(plan.stats.instances, 2);
    assert_eq!(plan.stats.capped_instances, 0);
    assert_eq!(plan.slots.len(), 1);
    assert_eq!(plan.slots[0].blend, Blend::Masked);
    assert!(
        plan.slots[0].clip.is_finite()
            && (MIN_OPACITY_MASK_CLIP..=MAX_OPACITY_MASK_CLIP).contains(&plan.slots[0].clip),
        "sanitized clip must be finite in 0.01..=0.99, got {}",
        plan.slots[0].clip
    );
    assert_eq!(plan.batches.len(), 1);
    assert!(
        plan.batches[0].key.two_sided,
        "cutout foliage batch must be two-sided"
    );

    // Bounded batching: exceeding MAX_INSTANCES_PER_BATCH caps cleanly without panic or OOM.
    let overflow_count = 25usize;
    for i in 3..=(MAX_INSTANCES_PER_BATCH + overflow_count) {
        scene.placements.insert(
            ExportKey {
                level: 0,
                export: i as i32,
            },
            Placement {
                path: format!("TheWorld.PersistentLevel.InstancedFoliageActor_0.Foliage_{i}"),
                owner_class: INSTANCED_FOLIAGE_ACTOR.to_string(),
                mesh: mesh_path.to_string(),
                pose: Pose::Collection {
                    matrix: identity_matrix_at((i % 64) as f32 * 4.0, (i / 64) as f32 * 4.0, 0.0),
                    scale3d: [1.0, 1.0, 1.0],
                    scale: 1.0,
                    scale_source: ScaleSource::CollectionTail,
                },
                hidden: HiddenFlags::default(),
                materials: vec![Some(mat_path.to_string())],
            },
        );
    }
    let capped_plan = DrawPlan::build_with(&scene, Some(&library));
    assert_eq!(capped_plan.stats.instances, MAX_INSTANCES_PER_BATCH);
    assert_eq!(capped_plan.stats.capped_instances, overflow_count);
}

// ============================================================================
// Real-Install 5-Map Census (strictly #[ignore = "requires local BL2 install"])
// ============================================================================

fn find_cooked_pc_console() -> Option<PathBuf> {
    let candidates = [
        std::env::var_os("BL2_COOKED_DIR").map(PathBuf::from),
        std::env::var_os("BL2_DIR")
            .map(|p| PathBuf::from(p).join("WillowGame").join("CookedPCConsole")),
        Some(PathBuf::from(
            r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
        )),
        Some(PathBuf::from(
            r"D:\SteamLibrary\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
        )),
    ];
    candidates
        .into_iter()
        .flatten()
        .find(|p| p.join("Menumap.upk").is_file())
}

fn open_package(path: &Path, name: &str) -> Option<Package> {
    let raw = std::fs::read(path).ok()?;
    Package::from_bytes(path.to_path_buf(), name.to_string(), &raw).ok()
}

fn discover_streaming_levels(cooked: &Path, root_map: &str) -> Vec<String> {
    let mut visited = BTreeSet::new();
    let mut order = Vec::new();
    let mut queue = VecDeque::new();
    queue.push_back(root_map.to_string());
    visited.insert(root_map.to_ascii_lowercase());

    while let Some(name) = queue.pop_front() {
        let path = cooked.join(format!("{name}.upk"));
        if !path.is_file() {
            continue;
        }
        order.push(name.clone());
        let Some(pkg) = open_package(&path, &name) else {
            continue;
        };
        for idx in 1..=pkg.exports.len() as i32 {
            let Ok(entry) = pkg.object(idx) else {
                continue;
            };
            let Ok(cls) = pkg.path_of(entry.class) else {
                continue;
            };
            if !cls.contains("LevelStreaming") {
                continue;
            }
            if let Ok(tagged) = props::read_tagged(&pkg, idx, 4, &NoArrayTypes) {
                for prop in &tagged.entries {
                    if prop.name.eq_ignore_ascii_case("PackageName") {
                        if let PropValue::Name(pkg_name) = &prop.value {
                            if !pkg_name.is_empty() && !pkg_name.eq_ignore_ascii_case("None") {
                                let key = pkg_name.to_ascii_lowercase();
                                if visited.insert(key) {
                                    queue.push_back(pkg_name.clone());
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    order
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_five_map_foliage_census() {
    let Some(cooked) = find_cooked_pc_console() else {
        panic!("BL2 CookedPCConsole directory not found");
    };
    println!("CookedPCConsole: {}", cooked.display());

    for map in FIVE_MAPS {
        let levels = discover_streaming_levels(&cooked, map);
        let mut smc_count = 0usize;
        let mut ismc_count = 0usize;
        let mut ifc_count = 0usize;
        let mut fractured_count = 0usize;
        let mut speedtree_count = 0usize;
        let mut masked_material_count = 0usize;
        let mut foliage_named_materials: BTreeSet<String> = BTreeSet::new();

        for level_name in &levels {
            let upk = cooked.join(format!("{level_name}.upk"));
            let Some(pkg) = open_package(&upk, level_name) else {
                continue;
            };
            for idx in 1..=pkg.exports.len() as i32 {
                let Ok(entry) = pkg.object(idx) else {
                    continue;
                };
                let Ok(cls) = pkg.path_of(entry.class) else {
                    continue;
                };
                match cls.as_str() {
                    "Engine.StaticMeshComponent" => smc_count += 1,
                    "Engine.InstancedStaticMeshComponent" => ismc_count += 1,
                    "Engine.InteractiveFoliageComponent" => ifc_count += 1,
                    "Engine.FracturedStaticMeshComponent" => fractured_count += 1,
                    "Engine.SpeedTreeComponent" => speedtree_count += 1,
                    _ => {}
                }
                if cls == "Engine.Material" || cls == "Engine.MaterialInstanceConstant" {
                    let path = pkg.path_of(idx).unwrap_or_default();
                    let pl = path.to_ascii_lowercase();
                    if pl.contains("foliage")
                        || pl.contains("leaf")
                        || pl.contains("leaves")
                        || pl.contains("grass")
                        || pl.contains("bush")
                        || pl.contains("shrub")
                        || pl.contains("tree")
                        || pl.contains("fern")
                        || pl.contains("vine")
                        || pl.contains("plant")
                        || pl.contains("branch")
                    {
                        foliage_named_materials.insert(format!("{cls}:{path}"));
                    }
                    if cls == "Engine.Material"
                        && let Ok(tagged) = props::read_tagged(&pkg, idx, 4, &NoArrayTypes)
                    {
                        let is_masked = tagged.entries.iter().any(|p| {
                            p.name.eq_ignore_ascii_case("BlendMode")
                                && match &p.value {
                                    PropValue::Name(n) | PropValue::Enum(n) => {
                                        n.eq_ignore_ascii_case("BLEND_Masked")
                                    }
                                    PropValue::Byte(1) => true,
                                    _ => false,
                                }
                        });
                        if is_masked {
                            masked_material_count += 1;
                        }
                    }
                }
            }
        }

        let summary: BTreeMap<&str, usize> = BTreeMap::from([
            ("levels", levels.len()),
            ("StaticMeshComponent", smc_count),
            ("InstancedStaticMeshComponent", ismc_count),
            ("InteractiveFoliageComponent", ifc_count),
            ("FracturedStaticMeshComponent", fractured_count),
            ("SpeedTreeComponent", speedtree_count),
            ("Engine.Material_BLEND_Masked", masked_material_count),
            ("foliage_named_materials", foliage_named_materials.len()),
        ]);
        println!("CENSUS {map}: {summary:?}");
    }
}
