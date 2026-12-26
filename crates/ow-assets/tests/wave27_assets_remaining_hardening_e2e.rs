//! Wave 27 #1: zero-panic defensive hardening & synthetic fuzz tests across the remaining
//! `ow-assets` modules (`png`, `obj`, `actorx`, `animation`, `aim_profiles`, `gestalt_mesh`,
//! `skeletal_lods`, `localization`, `mission_log`, `challenges`, `skill_tree`, `vog_assets`,
//! `placement`, `story_cast`, and `movement::collide`).
//!
//! Synthetic fixtures only (AGENTS.md rule 9). AI-assisted (Antigravity / Gemini Helium).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use ow_assets::actorx;
use ow_assets::aim_profiles;
use ow_assets::animation;
use ow_assets::challenges;
use ow_assets::gestalt_mesh::{
    self, DecodedGestaltDef, GestaltBounds, GestaltPartBounds, GestaltPartInfo,
    GestaltSocketMapping,
};
use ow_assets::localization::{
    GameTextCatalog, IntFile, MissionTextCatalog, decode_int_text, normalize_vo_subtitle_key,
    parse_subtitle_entry, strip_bl2_text_markup, unquote_int_value,
};
use ow_assets::mesh::{MeshAsset, MeshLod, MeshSection, MeshVertex};
use ow_assets::mission_log;
use ow_assets::movement::collide::{Brush, CollisionWorld, Plane, Shape};
use ow_assets::obj;
use ow_assets::placement::{self, Affine, Placement, Ue3Matrix};
use ow_assets::png;
use ow_assets::skeletal::{Bone, BoneTransform, SkeletalMesh};
use ow_assets::skeletal_lods::{self, NativeSkeletalMesh};
use ow_assets::skill_tree;
use ow_assets::story_cast;
use ow_assets::texture::AssetError;
use ow_assets::vog_assets::{self, DecodedVogTexture, VogScalingMode};
use ow_core::units::Rotator;
use ow_package::package::Package;
use ow_package::props::NoArrayTypes;
use ow_package::testkit::{PackageBuilder, words};

fn empty_pkg_with_export(class_name: &str, name: &str, payload: Vec<u8>) -> Package {
    let mut b = PackageBuilder::new_empty();
    let cls = b.add_import("Engine", "Class", 0, class_name);
    let _exp = b.add_export(cls, name, payload);
    let raw = b.build();
    Package::from_bytes(PathBuf::from("SynthPkg.upk"), "SynthPkg".to_string(), &raw)
        .expect("build synthetic package")
}

fn lcg_bytes(seed: u64, len: usize) -> Vec<u8> {
    let mut s = seed;
    let mut out = Vec::with_capacity(len);
    for _ in 0..len {
        s = s
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        out.push((s >> 33) as u8);
    }
    out
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ow_wave27_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

#[test]
fn png_rejects_bad_dims_overflow_and_buffers() {
    assert_eq!(png::encode(0, 1, &[]), Err(AssetError::PngDimensions));
    assert_eq!(png::encode(1, 0, &[]), Err(AssetError::PngDimensions));
    assert_eq!(png::encode(u32::MAX, 1, &[]), Err(AssetError::PngBufferSize));
    assert_eq!(
        png::encode(u32::MAX, u32::MAX, &[]),
        Err(AssetError::PngBufferSize)
    );
    assert_eq!(png::encode(2, 2, &[0u8; 4]), Err(AssetError::PngBufferSize));
    let ok = png::encode(2, 1, &[255, 0, 0, 255, 0, 255, 0, 255]).expect("valid 2x1 png");
    assert!(ok.starts_with(&[137, 80, 78, 71, 13, 10, 26, 10]));
}

#[test]
fn obj_rejects_overflow_and_oob_sections_without_panic() {
    let mut mesh = MeshAsset::default();
    assert_eq!(obj::obj_text(&mesh, 0), Err(AssetError::LodUnavailable));

    let mut v = MeshVertex::default();
    v.position = [0.0, f32::NAN, f32::INFINITY];
    v.normal = [0.0, 0.0, 1.0];
    v.uvs = vec![[0.5, 0.5]];

    let mut sec = MeshSection::default();
    sec.first_index = u32::MAX;
    sec.face_count = u32::MAX;

    let mut lod = MeshLod::default();
    lod.vertices = vec![v];
    lod.indices = vec![0, 0, 0];
    lod.sections = vec![sec];
    mesh.lods.push(lod);
    assert_eq!(obj::obj_text(&mesh, 0), Err(AssetError::SectionRange));

    mesh.lods[0].sections[0].first_index = 0;
    mesh.lods[0].sections[0].face_count = 0x5555_5556;
    assert_eq!(obj::obj_text(&mesh, 0), Err(AssetError::SectionRange));

    mesh.lods[0].sections[0].face_count = 1;
    mesh.lods[0].vertices[0].uvs.clear();
    assert_eq!(obj::obj_text(&mesh, 0), Err(AssetError::NoUvSet));
}

#[test]
fn actorx_and_animation_fuzz_no_panic() {
    for seed in 0u64..16 {
        let len = (seed as usize) * 17;
        let data = lcg_bytes(0xA100 + seed, len);
        let _ = actorx::chunks(&data);
        let _ = animation::read_psa(&data);
    }

    // Negative record size / count and overflowing product
    let mut bad = vec![0u8; 32];
    bad[..4].copy_from_slice(b"TEST");
    bad[24..28].copy_from_slice(&i32::MAX.to_le_bytes());
    bad[28..32].copy_from_slice(&i32::MAX.to_le_bytes());
    assert!(actorx::chunks(&bad).is_err());

    bad[24..28].copy_from_slice(&(-4i32).to_le_bytes());
    bad[28..32].copy_from_slice(&1i32.to_le_bytes());
    assert!(actorx::chunks(&bad).is_err());

    // Non-ASCII chunk name and non-unit/non-finite checks
    bad[0] = 0xFF;
    assert!(actorx::fixed_name(&bad[..20]).is_none());
    assert!(!actorx::all_finite(&[0.0, f32::NAN]));
    assert!(!actorx::near_unit([f32::MAX, f32::MAX, f32::MAX, f32::MAX]));
    assert!(!actorx::near_unit([f32::NAN, 0.0, 0.0, 1.0]));
}

#[test]
fn aim_profiles_rejects_corrupt_and_non_finite_inputs() {
    let names = vec!["Root".to_string(), "AnimA".to_string()];
    for seed in 0u64..16 {
        let data = lcg_bytes(0xB200 + seed, (seed as usize) * 23);
        let _ = aim_profiles::read(&data, &names);
    }
    // Negative and huge counts
    assert!(aim_profiles::read(&(-1i32).to_le_bytes(), &names).is_err());
    assert!(aim_profiles::read(&i32::MAX.to_le_bytes(), &names).is_err());
    // Trailing bytes after zero count
    assert!(aim_profiles::read(&[0, 0, 0, 0, 99], &names).is_err());
    // Valid empty array
    assert!(
        aim_profiles::read(&0i32.to_le_bytes(), &names)
            .expect("empty ok")
            .is_empty()
    );

    // Malformed package read_export
    let pkg = empty_pkg_with_export("AnimNodeAimOffset", "AimNode", vec![0xFF; 4]);
    assert!(aim_profiles::read_export(&pkg, 1, 4).is_err());
}

#[test]
fn gestalt_mesh_and_skeletal_lods_reject_malformed_inputs() {
    let pkg = empty_pkg_with_export("StaticMesh", "NotGestalt", words(&[0, 0, 0, 0]));
    assert!(gestalt_mesh::decode_gestalt_def(&pkg, 1).is_err());
    assert!(skeletal_lods::read_lod_count(&pkg, 1, 4, &NoArrayTypes).is_err());
    assert!(skeletal_lods::read_lod_models(&pkg, 1, 4, &NoArrayTypes).is_err());
    assert!(skeletal_lods::lod0_to_skeletal_mesh(&pkg, 1).is_err());

    let base_mesh = SkeletalMesh::new(
        vec![Bone::new("Root", None, BoneTransform::IDENTITY)],
        Vec::new(),
        vec![0, 1, 2],
        Vec::new(),
        vec!["Mat0".to_string()],
    );
    let base = NativeSkeletalMesh::new(
        base_mesh,
        Vec::new(),
        vec!["Mat0".to_string()],
        Vec::new(),
        [0.0; 3],
        [1.0; 3],
    );
    let def_overflow = DecodedGestaltDef::new(
        0,
        None,
        vec![GestaltPartInfo::new("Barrel", 0, usize::MAX - 1, usize::MAX)],
        vec![GestaltPartBounds::new(
            "Barrel",
            GestaltBounds::new([f32::NAN; 3], [f32::INFINITY; 3], f32::NAN),
        )],
        vec![GestaltSocketMapping::new("Barrel", "Muzzle", "Mangled")],
    );
    assert!(gestalt_mesh::filter_gestalt_mesh(&base, &def_overflow, &[]).is_err());
    assert!(gestalt_mesh::filter_gestalt_mesh(&base, &def_overflow, &["Barrel"]).is_err());

    // Normal count mismatch
    let base_bad_norm = NativeSkeletalMesh::new(
        base.mesh.clone(),
        vec![[0.0, 0.0, 1.0]],
        vec!["Mat0".to_string()],
        Vec::new(),
        [0.0; 3],
        [1.0; 3],
    );
    assert!(gestalt_mesh::filter_gestalt_mesh(&base_bad_norm, &def_overflow, &["Barrel"]).is_err());

    // Truncated & fuzzed SkeletalMesh export payloads
    for seed in 0u64..8 {
        let payload = lcg_bytes(0xE500 + seed, (seed as usize) * 19 + 4);
        let skel_pkg = empty_pkg_with_export("SkeletalMesh", "BrokenSkel", payload);
        assert!(skeletal_lods::read_lod_count(&skel_pkg, 1, 4, &NoArrayTypes).is_err());
        assert!(skeletal_lods::read_lod_models(&skel_pkg, 1, 4, &NoArrayTypes).is_err());
        assert!(skeletal_lods::lod0_to_skeletal_mesh(&skel_pkg, 1).is_err());
    }
}

#[test]
fn localization_fuzz_markup_and_corrupt_cache() {
    let inputs: [&[u8]; 6] = [
        b"",
        &[0xFF, 0xFE],
        &[0xFF, 0xFE, 0x41],
        &[0xFE, 0xFF, 0x00],
        &[0xEF, 0xBB, 0xBF, 0xFF, 0xFE],
        b"[Section\nKey=\"unterminated\\x",
    ];
    for raw in inputs {
        let _ = decode_int_text(raw);
        let _ = IntFile::parse_bytes(raw);
    }
    for s in [
        "",
        "\"",
        "text=",
        "text=\"unclosed\\",
        "text=é",
        "[color=#fff]é[/-color]",
    ] {
        let _ = unquote_int_value(s);
        let _ = parse_subtitle_entry(s);
        let _ = strip_bl2_text_markup(s);
        let _ = normalize_vo_subtitle_key(s);
        let _ = IntFile::parse_str(s);
    }
    for seed in 0u64..12 {
        let raw = lcg_bytes(0xC300 + seed, (seed as usize) * 31);
        let _ = IntFile::parse_bytes(&raw);
    }
    let pkg = empty_pkg_with_export("MissionDefinition", "M_Test", vec![0xAA; 6]);
    let _ = MissionTextCatalog::extract_from_package(&pkg);

    let dir = temp_dir("loc_cache");
    let cache_dir = dir.join("cache");
    std::fs::create_dir_all(&cache_dir).expect("create cache dir");
    std::fs::write(cache_dir.join("bad.bin"), lcg_bytes(0x1234, 64)).expect("write corrupt file");
    let _ = GameTextCatalog::load_for_map_with_cache_dir(&dir, &[], Some(&cache_dir));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mission_log_challenges_skill_tree_vog_assets_no_panic() {
    let bad_pkg = empty_pkg_with_export("MissionDefinition", "BadMission", vec![0x55; 8]);
    let _ = mission_log::extract_mission_definition_from_package(&bad_pkg, "");
    let _ = mission_log::extract_mission_definition_from_package(&bad_pkg, "BadMission");
    let _ = mission_log::extract_mission_definition_from_package(&bad_pkg, "Missing.Mission");

    let dir = temp_dir("data_mods");
    let _ = mission_log::extract_mission_log_bundle(&dir, None);
    let _ = challenges::extract_challenges_from_package(&bad_pkg);
    let _ = challenges::extract_challenges_from_cooked_with_cache_dir(&dir, Some(&dir));

    // Skill tree helpers & malformed package
    let _ = skill_tree::format_description_html("<StringAliasMap:é<Strings:x|y", &BTreeMap::new());
    let _ = skill_tree::movie_url("Pkg.Movie");
    let _ = skill_tree::movie_virtual_path("Pkg.Movie");
    let _ = skill_tree::extract_skill_tree_from_package(&bad_pkg, "BadMission");

    // VoG assets dimension overflow and malformed packages
    assert!(DecodedVogTexture::new(0, 1, vec![], "zero", "PF_G8", 0, false).is_err());
    assert!(
        DecodedVogTexture::new(u32::MAX, u32::MAX, vec![], "ovf", "PF_A8R8G8B8", 0, false).is_err()
    );
    assert!(DecodedVogTexture::new(2, 2, vec![0; 4], "short", "PF_A8R8G8B8", 0, false).is_err());
    assert_eq!(VogScalingMode::from_byte(255), None);
    assert_eq!(VogScalingMode::from_enum_name("not_a_mode"), None);
    let _ = vog_assets::extract_vog_echo_assets_from_packages(&bad_pkg, &dir, None, None);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn placement_story_cast_and_collide_fuzz_no_panic() {
    // Placement: NaN/Inf/bad-W matrix and extreme scales
    let bad_mat = Ue3Matrix {
        x_plane: [1.0, 0.0, 0.0, 0.5],
        y_plane: [0.0, 1.0, 0.0, 0.0],
        z_plane: [0.0, 0.0, 1.0, 0.0],
        w_plane: [0.0, 0.0, 0.0, 1.0],
    };
    assert!(Affine::from_ue3_matrix(&bad_mat, [1.0; 3]).is_none());
    assert!(Affine::from_ue3_matrix(&bad_mat, [f32::NAN; 3]).is_none());
    let bad_place = Placement::new([f32::MAX, 0.0, 0.0], Rotator::default(), f32::MAX, [2.0; 3]);
    assert!(bad_place.affine().is_none());
    assert!(placement::component_to_world(&bad_place, &Placement::default()).is_none());
    let _ = placement::direction_to_rotator([f32::NAN, f32::INFINITY, 0.0]);
    let _ = placement::direction_to_rotator([0.0, 0.0, 0.0]);

    // Story cast: static mesh conversion, masked composite, UTF-8 classifiers
    let mut bad_static = MeshAsset::default();
    assert!(story_cast::static_mesh_lod0_to_rigid_skeletal_mesh(&bad_static).is_none());

    let mut v = MeshVertex::default();
    v.position = [0.0, 0.0, 0.0];
    v.normal = [0.0, 0.0, 1.0];
    v.uvs = vec![[f32::NAN, 0.0]];

    let mut sec = MeshSection::default();
    sec.first_index = u32::MAX;
    sec.face_count = u32::MAX;

    let mut lod = MeshLod::default();
    lod.vertices.push(v);
    lod.indices = vec![0, 99, 0];
    lod.sections.push(sec);
    bad_static.lods.push(lod);
    assert!(story_cast::static_mesh_lod0_to_rigid_skeletal_mesh(&bad_static).is_none());

    assert!(
        story_cast::composite_linear_masked_material_diffuse(
            u32::MAX,
            u32::MAX,
            &[],
            None,
            None,
            [1.0; 3],
            [0.0; 3],
        )
        .is_none()
    );
    assert!(
        story_cast::composite_linear_masked_material_diffuse(
            2,
            2,
            &[0u8; 3],
            None,
            None,
            [1.0; 3],
            [0.0; 3],
        )
        .is_none()
    );
    let _ = story_cast::classify_story_anim_role("éééééé");
    let _ = story_cast::score_story_anim_for_role("ééé", story_cast::StoryAnimRole::Idle);

    // Collision cache binary fuzz + non-finite brush/trace queries
    for seed in 0u64..24 {
        let blob = lcg_bytes(0xD400 + seed, (seed as usize) * 19);
        assert!(CollisionWorld::deserialize_binary(&blob, None).is_err());
    }
    let bad_brush = Brush {
        planes: vec![Plane {
            n: [f64::NAN, 0.0, 1.0],
            d: f64::INFINITY,
        }],
        lo: [f64::NAN; 3],
        hi: [f64::INFINITY; 3],
        source: 1,
    };
    let world = CollisionWorld::new(vec![bad_brush]);
    let cyl = Shape::Cylinder {
        radius: 24.0,
        half_height: 80.0,
    };
    let _ = world.trace(&cyl, [0.0; 3], [1.0, 1.0, 1.0]);
    let _ = world.trace(&cyl, [f64::NAN; 3], [f64::INFINITY; 3]);
    let _ = Brush::from_triangle([f64::NAN; 3], [0.0; 3], [1.0; 3], 0);
    let _ = Path::new("");
}
