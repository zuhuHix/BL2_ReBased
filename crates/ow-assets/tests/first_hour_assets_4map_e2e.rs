//! Zero-silent-failure `ow-assets` decode & bounds audit across the four first-hour maps
//! (`Glacial_P`, `SouthernShelf_P`, `Ice_P`, `Sanctuary_P`).
//!
//! AI-assisted (Antigravity / Gemini Helium Medium).

use std::path::{Path, PathBuf};

use ow_assets::movement::collide::Brush;
use ow_assets::scene::{HiddenFlags, Placement, Pose, ScaleSource, Scene, SceneAssets};
use ow_assets::sound_volumes::{
    MAX_HULL_PLANES, SoundVolumeOcclusion, WwiseSoundVolumeZone, extract_soundscape_from_scene,
};
use ow_assets::story_cast::{StoryActorArchetype, load_story_cast_for_map};
use ow_assets::texture::{
    AssetError, CompressedFormat, TextureAddressMode, argb, bc1_has_alpha_below_255,
    bc3_has_alpha_below_255, dxt, grayscale, read_texture_2d_flags,
};
use ow_core::{DetSet, PackageName, ParityMode, install};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::ObjectSpace;
use ow_package::package::Package;
use ow_package::props::NoArrayTypes;
use ow_package::testkit::{PackageBuilder, words};

const FIRST_HOUR_MAPS: [&str; 4] = ["Glacial_P", "SouthernShelf_P", "Ice_P", "Sanctuary_P"];

fn resolve_bl2_cooked_dir() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    for var in ["OPENWILLOW_BL2", "OW_BL2_ROOT"] {
        if let Some(val) = std::env::var_os(var) {
            candidates.push(PathBuf::from(val));
        }
    }
    candidates.push(PathBuf::from(
        r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2",
    ));
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        candidates.push(home.join(".local/share/Steam/steamapps/common/Borderlands 2"));
        candidates.push(home.join(".steam/steam/steamapps/common/Borderlands 2"));
    }

    for root in candidates {
        if let Ok(Some(wg)) = install::resolve_child(&root, "WillowGame")
            && let Ok(Some(cooked)) = install::resolve_child(&wg, "CookedPCConsole")
            && cooked.is_dir()
        {
            return Some(cooked);
        }
        let direct_win = root.join("WillowGame").join("CookedPCConsole");
        if direct_win.is_dir() {
            return Some(direct_win);
        }
        let direct_linux = root.join("willowgame").join("cookedpcconsole");
        if direct_linux.is_dir() {
            return Some(direct_linux);
        }
        if root.is_dir()
            && root
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case("CookedPCConsole"))
        {
            return Some(root);
        }
    }
    None
}

fn find_map_file(cooked: &Path, map_name: &str) -> Option<PathBuf> {
    let filename = format!("{map_name}.upk");
    if let Ok(Some(path)) = install::resolve_child(cooked, &filename)
        && path.is_file()
    {
        return Some(path);
    }
    None
}

fn make_texture_flags_package(
    class: &str,
    explicit_srgb: Option<bool>,
    compression: Option<&str>,
    address_x: Option<&str>,
    address_y: Option<&str>,
) -> Package {
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let cls = b.add_import("Core", "Class", 0, class);
    let mut payload = words(&[0]);
    if let Some(srgb) = explicit_srgb {
        payload.extend(b.bool_tag("SRGB", srgb));
    }
    if let Some(comp) = compression {
        let detail = b.fname("TextureCompressionSettings", 0);
        let value = b.fname(comp, 0);
        payload.extend(b.tag_detail("CompressionSettings", "ByteProperty", &detail, &value));
    }
    if let Some(ax) = address_x {
        let detail = b.fname("TextureAddress", 0);
        let value = b.fname(ax, 0);
        payload.extend(b.tag_detail("AddressX", "ByteProperty", &detail, &value));
    }
    if let Some(ay) = address_y {
        let detail = b.fname("TextureAddress", 0);
        let value = b.fname(ay, 0);
        payload.extend(b.tag_detail("AddressY", "ByteProperty", &detail, &value));
    }
    payload.extend(b.none());
    b.add_export(cls, "TexFlagsProbe", payload);
    Package::from_decoded(Default::default(), "tex_flags_probe".into(), b.build())
        .expect("synthetic texture flags package builds")
}

#[test]
fn texture_decode_rejects_crafted_dimensions_and_mismatched_buffers() {
    let crafted_dims = [
        (0u32, 4u32),
        (4, 0),
        (0, 0),
        (16385, 4),
        (4, 16385),
        (16384, 8192), // 128 Mi pixels > 64 Mi limit
        (u32::MAX, 1),
        (u32::MAX, u32::MAX),
    ];

    for (w, h) in crafted_dims {
        assert_eq!(dxt(&[], w, h, false), Err(AssetError::TextureDimensions));
        assert_eq!(dxt(&[], w, h, true), Err(AssetError::TextureDimensions));
        assert_eq!(argb(Vec::new(), w, h), Err(AssetError::TextureDimensions));
        assert_eq!(grayscale(&[], w, h), Err(AssetError::TextureDimensions));
        assert_eq!(
            CompressedFormat::Bc1.expected_bytes(w, h),
            Err(AssetError::TextureDimensions)
        );
        assert_eq!(
            CompressedFormat::Bc3.expected_bytes(w, h),
            Err(AssetError::TextureDimensions)
        );
        assert_eq!(
            bc1_has_alpha_below_255(&[], w, h),
            Err(AssetError::TextureDimensions)
        );
        assert_eq!(
            bc3_has_alpha_below_255(&[], w, h),
            Err(AssetError::TextureDimensions)
        );
    }

    // Valid dimensions with truncated / oversized payloads fail cleanly.
    assert_eq!(dxt(&[0u8; 7], 4, 4, false), Err(AssetError::DxtSize));
    assert_eq!(dxt(&[0u8; 9], 4, 4, false), Err(AssetError::DxtSize));
    assert_eq!(dxt(&[0u8; 15], 4, 4, true), Err(AssetError::DxtSize));
    assert_eq!(dxt(&[0u8; 17], 4, 4, true), Err(AssetError::DxtSize));
    assert_eq!(argb(vec![0u8; 15], 2, 2), Err(AssetError::ArgbSize));
    assert_eq!(argb(vec![0u8; 17], 2, 2), Err(AssetError::ArgbSize));
    assert_eq!(grayscale(&[0u8; 3], 2, 2), Err(AssetError::G8Size));
    assert_eq!(grayscale(&[0u8; 5], 2, 2), Err(AssetError::G8Size));

    assert_eq!(bc1_has_alpha_below_255(&[0u8; 7], 4, 4), Err(AssetError::DxtSize));
    assert_eq!(bc3_has_alpha_below_255(&[0u8; 15], 4, 4), Err(AssetError::DxtSize));

    // Non-multiple-of-4 valid edge mip dimensions decode cleanly without overflow.
    assert_eq!(dxt(&[0u8; 8], 1, 1, false).expect("1x1 dxt1").len(), 4);
    assert_eq!(dxt(&[0u8; 16], 3, 2, true).expect("3x2 dxt5").len(), 24);
    assert_eq!(CompressedFormat::Bc1.expected_bytes(5, 5), Ok(32));
    assert_eq!(CompressedFormat::Bc3.expected_bytes(5, 5), Ok(64));
}

#[test]
fn texture_srgb_and_address_mode_flags_are_preserved() {
    let default_pkg = make_texture_flags_package("Texture2D", None, None, None, None);
    let default_flags = read_texture_2d_flags(&default_pkg, 1, 4, &NoArrayTypes)
        .expect("default texture flags");
    assert!(default_flags.srgb);
    assert_eq!(default_flags.address_x, TextureAddressMode::Wrap);
    assert_eq!(default_flags.address_y, TextureAddressMode::Wrap);

    let explicit_linear = make_texture_flags_package(
        "Texture2D",
        Some(false),
        None,
        Some("TA_Clamp"),
        Some("TA_Mirror"),
    );
    let flags = read_texture_2d_flags(&explicit_linear, 1, 4, &NoArrayTypes)
        .expect("explicit linear flags");
    assert!(!flags.srgb);
    assert_eq!(flags.address_x, TextureAddressMode::Clamp);
    assert_eq!(flags.address_y, TextureAddressMode::Mirror);

    for linear_comp in [
        "TC_Normalmap",
        "TC_NormalmapAlpha",
        "TC_NormalmapUncompressed",
        "TC_NormalmapBC5",
        "TC_Grayscale",
        "TC_Displacementmap",
        "TC_HighDynamicRange",
    ] {
        let pkg = make_texture_flags_package("Texture2D", None, Some(linear_comp), None, None);
        let f = read_texture_2d_flags(&pkg, 1, 4, &NoArrayTypes).expect("compression flags");
        assert!(!f.srgb, "{linear_comp} must default to linear");
    }

    let explicit_override =
        make_texture_flags_package("Texture2D", Some(true), Some("TC_Normalmap"), None, None);
    let f = read_texture_2d_flags(&explicit_override, 1, 4, &NoArrayTypes)
        .expect("explicit srgb override");
    assert!(f.srgb);
}

#[test]
fn scene_dynamic_hidden_interp_actor_classification() {
    let pose = Pose::Collection {
        matrix: [
            1.0, 0.0, 0.0, 0.0,
            0.0, 1.0, 0.0, 0.0,
            0.0, 0.0, 1.0, 0.0,
            0.0, 0.0, 0.0, 1.0,
        ],
        scale3d: [1.0, 1.0, 1.0],
        scale: 1.0,
        scale_source: ScaleSource::Component,
    };
    let interp_owner_hidden = Placement {
        path: "TheWorld.PersistentLevel.InterpActor_0.StaticMeshComponent_0".into(),
        owner_class: "Engine.InterpActor".into(),
        mesh: "Test.Mesh".into(),
        pose,
        hidden: HiddenFlags {
            hidden_game: false,
            owner_hidden: true,
        },
        materials: Vec::new(),
    };
    assert!(interp_owner_hidden.is_hidden());
    assert!(interp_owner_hidden.initially_hidden());
    assert!(interp_owner_hidden.is_dynamic_initially_hidden());

    let interp_comp_hidden = Placement {
        hidden: HiddenFlags {
            hidden_game: true,
            owner_hidden: true,
        },
        ..interp_owner_hidden.clone()
    };
    assert!(interp_comp_hidden.is_hidden());
    assert!(!interp_comp_hidden.is_dynamic_initially_hidden());

    let static_hidden = Placement {
        owner_class: "Engine.StaticMeshActor".into(),
        ..interp_owner_hidden
    };
    assert!(static_hidden.is_hidden());
    assert!(!static_hidden.is_dynamic_initially_hidden());
}

#[test]
fn sound_volumes_bounds_and_occlusion_guards() {
    let zone = WwiseSoundVolumeZone {
        level: "Glacial_Audio".into(),
        actor_path: "TheWorld.PersistentLevel.WwiseSoundVolume_1".into(),
        name: "WwiseSoundVolume_1".into(),
        location: [0.0; 3],
        midpoint_uu: [0.0; 3],
        radius_uu: 100.0,
        bounds_min: Some([-50.0, -50.0, -50.0]),
        bounds_max: Some([50.0, 50.0, 50.0]),
        convex_hulls: Vec::new(),
        ambient_sound_event: Some("Ak_Play_Interior_Igloo".into()),
        ambient_sound_event_path: None,
        reverb_effect: None,
        effect_sound_bank: None,
        auto_play: true,
        occluded_volumes: vec![SoundVolumeOcclusion {
            sound_volume_path: Some("TheWorld.PersistentLevel.WwiseSoundVolume_0".into()),
            max_occlusion: f32::NAN,
            fade_distance: 100.0,
            fade_in: false,
            external_fade: false,
        }],
        suppressed_environments: Vec::new(),
    };

    assert!(!zone.contains_point([f64::NAN, 0.0, 0.0]));
    assert!(!zone.contains_point([f64::INFINITY, 0.0, 0.0]));
    assert!(!zone.contains_point([0.0, f64::NEG_INFINITY, 0.0]));
    assert!(zone.contains_point([0.0, 0.0, 0.0]));
    assert!(!zone.contains_point([75.0, 0.0, 0.0]));
    assert!(zone.is_interior_zone());
    assert_eq!(
        zone.occlusion_for_volume("TheWorld.PersistentLevel.WwiseSoundVolume_0"),
        Some(0.5)
    );

    let bad_sphere = WwiseSoundVolumeZone {
        bounds_min: None,
        bounds_max: None,
        radius_uu: f32::NAN,
        ..zone.clone()
    };
    assert!(!bad_sphere.contains_point([0.0, 0.0, 0.0]));

    let zero_sphere = WwiseSoundVolumeZone {
        radius_uu: 0.0,
        ..bad_sphere
    };
    assert!(!zero_sphere.contains_point([0.0, 0.0, 0.0]));

    // Oversized hull (> MAX_HULL_PLANES) is rejected cleanly by contains_point.
    let mut oversized_brush = Brush {
        planes: Vec::new(),
        lo: [-100.0; 3],
        hi: [100.0; 3],
        source: 1,
    };
    for _ in 0..=MAX_HULL_PLANES {
        oversized_brush.planes.push(ow_assets::movement::collide::Plane {
            n: [1.0, 0.0, 0.0],
            d: 100.0,
        });
    }
    let hull_zone = WwiseSoundVolumeZone {
        convex_hulls: vec![oversized_brush],
        ..zone
    };
    assert!(!hull_zone.contains_point([0.0, 0.0, 0.0]));
}

#[test]
fn story_cast_all_27_archetypes_have_valid_metadata() {
    assert_eq!(StoryActorArchetype::ALL.len(), 27);
    let mut names = DetSet::new();
    for &arch in StoryActorArchetype::ALL {
        let name = arch.display_name();
        assert!(!name.is_empty(), "{arch:?} has empty display name");
        assert!(names.insert(name), "duplicate display name {name}");

        let scale = arch.default_scale();
        assert!(scale.is_finite() && scale > 0.0, "{arch:?} invalid scale {scale}");

        let height = arch.capsule_height_uu();
        assert!(
            height.is_finite() && height > 0.0,
            "{arch:?} invalid capsule height {height}"
        );

        let hints = arch.mesh_search_hints();
        assert!(
            !hints.packages.is_empty(),
            "{arch:?} has no package search hints"
        );
        assert!(
            !hints.mesh_exports.is_empty(),
            "{arch:?} has no mesh export hints"
        );
        assert_eq!(
            arch.is_named_story_npc(),
            arch.is_friendly_npc() && !arch.is_ambient_npc()
        );
        if arch.is_boss() {
            assert!(!arch.is_friendly_npc());
        }
    }
}

#[test]
#[ignore = "requires local BL2 install"]
fn first_hour_4map_real_install_assets_audit() {
    let cooked = resolve_bl2_cooked_dir()
        .expect("BL2 CookedPCConsole required (set OPENWILLOW_BL2 or OW_BL2_ROOT)");
    println!("BL2 CookedPCConsole: {}", cooked.display());

    let mut resolved_archetypes: DetSet<StoryActorArchetype> = DetSet::new();

    for map_stem in FIRST_HOUR_MAPS {
        let map_file = find_map_file(&cooked, map_stem)
            .unwrap_or_else(|| panic!("missing map package {map_stem}.upk under {}", cooked.display()));
        let mut defs = DefStore::open(
            cooked.clone(),
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .expect("open DefStore");
        let mut space = ObjectSpace::new();
        let assets = SceneAssets::new(cooked.clone());
        let map_name = PackageName::parse(map_stem).expect("valid map PackageName");

        let mut scene = Scene::load_at(&mut defs, &mut space, &assets, &map_name, Some(&map_file))
            .unwrap_or_else(|e| panic!("Scene::load_at failed on {map_stem}: {e:?}"));

        let dynamic_hidden_interp = scene
            .placements
            .values()
            .filter(|p| p.is_dynamic_initially_hidden())
            .count();

        let synth_io = scene
            .synthesize_interactive_object_definition_placements(&mut defs, &mut space)
            .unwrap_or_else(|e| {
                panic!("synthesize_interactive_object_definition_placements failed on {map_stem}: {e:?}")
            });
        let synth_signs = scene
            .synthesize_mesh_particle_sign_placements(&mut defs, &mut space)
            .unwrap_or_else(|e| {
                panic!("synthesize_mesh_particle_sign_placements failed on {map_stem}: {e:?}")
            });

        let soundscape = extract_soundscape_from_scene(&defs, &scene);
        let mut hull_volumes = 0usize;
        let mut interior_volumes = 0usize;
        for vol in &soundscape.sound_volumes {
            assert!(
                vol.midpoint_uu.iter().all(|c| c.is_finite()),
                "{map_stem}: non-finite midpoint on {}",
                vol.actor_path
            );
            assert!(
                vol.radius_uu.is_finite() && vol.radius_uu > 0.0,
                "{map_stem}: invalid radius {} on {}",
                vol.radius_uu,
                vol.actor_path
            );
            if let (Some(lo), Some(hi)) = (vol.bounds_min, vol.bounds_max) {
                for axis in 0..3 {
                    assert!(
                        lo[axis].is_finite() && hi[axis].is_finite() && lo[axis] <= hi[axis],
                        "{map_stem}: invalid AABB on {}",
                        vol.actor_path
                    );
                }
            }
            if !vol.convex_hulls.is_empty() {
                hull_volumes += 1;
            }
            if vol.is_interior_zone() {
                interior_volumes += 1;
            }
        }
        for amb in &soundscape.replicated_ambient_sounds {
            assert!(
                amb.location.iter().all(|c| c.is_finite()),
                "{map_stem}: non-finite location on {}",
                amb.actor_path
            );
        }

        let cast = load_story_cast_for_map(&cooked, map_stem, StoryActorArchetype::ALL);
        for &arch in cast.keys() {
            resolved_archetypes.insert(arch);
        }

        println!(
            "{map_stem}: levels={} placements={} dynamic_hidden_interp={} synth_io={} synth_signs={} \
             meshes={} materials={} gaps={} sound_vols={} (hulls={hull_volumes}, interior={interior_volumes}) \
             replicated_amb={} cast={}/27",
            scene.levels.len(),
            scene.placements.len(),
            dynamic_hidden_interp,
            synth_io,
            synth_signs,
            scene.meshes.len(),
            scene.materials.len(),
            scene.gaps.len(),
            soundscape.sound_volumes.len(),
            soundscape.replicated_ambient_sounds.len(),
            cast.len(),
        );
    }

    let missing: Vec<StoryActorArchetype> = StoryActorArchetype::ALL
        .iter()
        .copied()
        .filter(|a| !resolved_archetypes.contains(a))
        .collect();
    println!(
        "story_cast union across 4 maps: {}/27 resolved; missing={missing:?}",
        resolved_archetypes.len()
    );
}
