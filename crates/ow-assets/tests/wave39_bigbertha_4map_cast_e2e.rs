//! Wave 39: `BigBertha` (`SouthernShelf_P`) story-cast fix & 4-map First-Hour story-cast
//! completeness E2E tests.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! **Clean-Room & Verification Status:** Synthetic CI tests use only invented empty packages and
//! metadata table checks (pure CPU, no GPU backend). The real-install 4-map audit is marked
//! `#[ignore = "requires local BL2 install"]` and reads the local user-installed cooked packages
//! read-only; runtime in-game turret behavior remains **UNVERIFIED**.

use std::path::PathBuf;

use ow_assets::story_cast::{
    StoryActorArchetype, load_story_actor_from_package, load_story_cast_for_map,
};
use ow_core::{DetSet, install};
use ow_package::package::Package;
use ow_package::testkit::PackageBuilder;

const GLACIAL_ARCHETYPES: &[StoryActorArchetype] = &[
    StoryActorArchetype::Claptrap,
    StoryActorArchetype::BullymongMonglet,
    StoryActorArchetype::BullymongAdult,
    StoryActorArchetype::BossKnuckleDragger,
];

const SOUTHERN_SHELF_ARCHETYPES: &[StoryActorArchetype] = &[
    StoryActorArchetype::Claptrap,
    StoryActorArchetype::SirHammerlock,
    StoryActorArchetype::BullymongMonglet,
    StoryActorArchetype::BullymongAdult,
    StoryActorArchetype::BanditPsycho,
    StoryActorArchetype::BanditMarauder,
    StoryActorArchetype::BanditBruiser,
    StoryActorArchetype::BanditMidget,
    StoryActorArchetype::BigBertha,
    StoryActorArchetype::BossBoom,
    StoryActorArchetype::BossBewm,
    StoryActorArchetype::BossCaptainFlynt,
];

const ICE_ARCHETYPES: &[StoryActorArchetype] = &[
    StoryActorArchetype::CorporalReiss,
    StoryActorArchetype::SkagPup,
    StoryActorArchetype::BullymongMonglet,
    StoryActorArchetype::BullymongAdult,
    StoryActorArchetype::BanditPsycho,
    StoryActorArchetype::BanditMarauder,
    StoryActorArchetype::BanditBruiser,
    StoryActorArchetype::BanditMidget,
];

const SANCTUARY_ARCHETYPES: &[StoryActorArchetype] = &[
    StoryActorArchetype::Claptrap,
    StoryActorArchetype::SirHammerlock,
    StoryActorArchetype::Marcus,
    StoryActorArchetype::Scooter,
    StoryActorArchetype::Moxxi,
    StoryActorArchetype::Roland,
    StoryActorArchetype::Lilith,
    StoryActorArchetype::DrZed,
    StoryActorArchetype::Tannis,
    StoryActorArchetype::CrazyEarl,
    StoryActorArchetype::TargetDummy,
    StoryActorArchetype::CitizenMale,
    StoryActorArchetype::CitizenFemale,
    StoryActorArchetype::ResistanceFighter,
];

const FIRST_HOUR_MAP_CASTS: &[(&str, &[StoryActorArchetype], usize)] = &[
    ("Glacial_P", GLACIAL_ARCHETYPES, 4),
    ("SouthernShelf_P", SOUTHERN_SHELF_ARCHETYPES, 12),
    ("Ice_P", ICE_ARCHETYPES, 8),
    ("Sanctuary_P", SANCTUARY_ARCHETYPES, 14),
];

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
        if let Ok(Some(cooked)) = install::cooked_folder(&root)
            && cooked.is_dir()
        {
            return Some(cooked);
        }
    }
    None
}

#[test]
fn wave39_four_map_story_cast_roster_invariants() {
    let all_set: DetSet<StoryActorArchetype> = StoryActorArchetype::ALL.iter().copied().collect();
    assert_eq!(all_set.len(), StoryActorArchetype::ALL.len());

    let mut union: DetSet<StoryActorArchetype> = DetSet::new();
    for &(map_stem, roster, expected_count) in FIRST_HOUR_MAP_CASTS {
        assert_eq!(
            roster.len(),
            expected_count,
            "{map_stem} roster count mismatch"
        );
        let mut per_map: DetSet<StoryActorArchetype> = DetSet::new();
        for &arch in roster {
            assert!(
                per_map.insert(arch),
                "{map_stem} contains duplicate archetype {arch:?}"
            );
            assert!(
                all_set.contains(&arch),
                "{map_stem} archetype {arch:?} missing from StoryActorArchetype::ALL"
            );
            union.insert(arch);
        }
    }

    // Union of the 4 First-Hour map rosters covers every archetype in StoryActorArchetype::ALL.
    assert_eq!(
        union.len(),
        StoryActorArchetype::ALL.len(),
        "4-map First-Hour union must cover all {} archetypes",
        StoryActorArchetype::ALL.len()
    );
}

#[test]
fn wave39_all_archetype_search_hints_are_well_formed() {
    for &arch in StoryActorArchetype::ALL {
        let hints = arch.mesh_search_hints();
        assert!(!hints.packages.is_empty(), "{arch:?} packages empty");
        assert!(!hints.mesh_exports.is_empty(), "{arch:?} mesh_exports empty");
        assert!(
            !hints.material_overrides.is_empty(),
            "{arch:?} material_overrides empty"
        );
        assert!(!hints.anim_sets.is_empty(), "{arch:?} anim_sets empty");

        let mut seen_pkgs: DetSet<String> = DetSet::new();
        for &pkg in hints.packages {
            let trimmed = pkg.trim();
            assert!(!trimmed.is_empty(), "{arch:?} has blank package hint");
            assert!(
                trimmed.to_ascii_lowercase().ends_with(".upk"),
                "{arch:?} package hint '{pkg}' must end with .upk"
            );
            assert!(
                seen_pkgs.insert(trimmed.to_ascii_lowercase()),
                "{arch:?} duplicate package hint '{pkg}'"
            );
        }

        for (label, list) in [
            ("mesh_exports", hints.mesh_exports),
            ("material_overrides", hints.material_overrides),
            ("anim_sets", hints.anim_sets),
        ] {
            let mut seen: DetSet<String> = DetSet::new();
            for &entry in list {
                let trimmed = entry.trim();
                assert!(!trimmed.is_empty(), "{arch:?} {label} has blank entry");
                assert!(
                    seen.insert(trimmed.to_ascii_lowercase()),
                    "{arch:?} {label} has duplicate entry '{entry}'"
                );
            }
        }
    }
}

#[test]
fn wave39_bigbertha_descriptor_and_cooked_cannon_hints() {
    let arch = StoryActorArchetype::BigBertha;
    assert_eq!(arch.display_name(), "Big Bertha");
    assert!(!arch.is_boss());
    assert!(!arch.is_friendly_npc());
    assert!(!arch.is_ambient_npc());
    assert!(!arch.is_named_story_npc());
    assert!(arch.default_scale() > 0.0 && arch.default_scale().is_finite());
    assert!(arch.capsule_height_uu() > 0.0 && arch.capsule_height_uu().is_finite());

    let hints = arch.mesh_search_hints();
    assert_eq!(
        hints.packages.first().copied(),
        Some("SouthernShelf_Dynamic.upk")
    );
    assert!(
        hints
            .packages
            .iter()
            .any(|p| p.eq_ignore_ascii_case("SouthernShelf_P.upk"))
    );
    assert_eq!(
        hints.mesh_exports.first().copied(),
        Some("Prop_Cannon.Mesh.Skel_Cannon")
    );
    assert!(
        hints
            .mesh_exports
            .iter()
            .any(|m| m.eq_ignore_ascii_case("Skel_Cannon"))
    );
    assert_eq!(
        hints.material_overrides.first().copied(),
        Some("Prop_Cannon.Materials.Mati_Cannon")
    );
    assert!(!hints.anim_sets.is_empty());
}

#[test]
fn wave39_bigbertha_fallback_safety_on_missing_or_empty_packages() {
    let missing_dir = PathBuf::from("__wave39_nonexistent_cooked_dir__");
    let cast = load_story_cast_for_map(
        &missing_dir,
        "SouthernShelf_P",
        &[
            StoryActorArchetype::BigBertha,
            StoryActorArchetype::BigBertha,
            StoryActorArchetype::BossBoom,
        ],
    );
    assert!(cast.is_empty());

    let mut pb = PackageBuilder::new_empty();
    let obj_cls = pb.add_import("Core", "Class", 0, "Object");
    pb.add_export(obj_cls, "NotACannon", vec![0, 0, 0, 0]);
    let raw = pb.build();
    let empty_pkg = Package::from_bytes(
        PathBuf::from("SyntheticEmpty.upk"),
        "SyntheticEmpty".to_string(),
        &raw,
    )
    .expect("build synthetic empty package");
    assert!(
        load_story_actor_from_package(&empty_pkg, None, StoryActorArchetype::BigBertha).is_none()
    );
}

#[test]
#[ignore = "requires local BL2 install"]
fn wave39_real_install_four_map_story_cast_completeness_audit() {
    let cooked = resolve_bl2_cooked_dir()
        .expect("local Borderlands 2 CookedPCConsole directory must be present");

    for &(map_stem, roster, expected_count) in FIRST_HOUR_MAP_CASTS {
        let loaded = load_story_cast_for_map(&cooked, map_stem, roster);
        let missing: Vec<StoryActorArchetype> = roster
            .iter()
            .copied()
            .filter(|a| !loaded.contains_key(a))
            .collect();
        println!(
            "[W39] {map_stem}: requested={} loaded={} missing={missing:?}",
            roster.len(),
            loaded.len()
        );
        assert_eq!(
            loaded.len(),
            expected_count,
            "{map_stem} expected {expected_count}/{expected_count} loaded, missing={missing:?}"
        );

        for &arch in roster {
            let asset = loaded
                .get(&arch)
                .unwrap_or_else(|| panic!("{map_stem}: missing {arch:?}"));
            let verts = asset.mesh.mesh.vertices.len();
            let tris = asset.mesh.mesh.indices.len() / 3;
            let bones = asset.mesh.mesh.bones.len();
            let sections = asset.mesh.mesh.sections.len();
            assert!(verts > 0, "{map_stem} {arch:?} has 0 vertices");
            assert!(tris > 0, "{map_stem} {arch:?} has 0 triangles");
            assert!(bones > 0, "{map_stem} {arch:?} has 0 bones");
            assert!(sections > 0, "{map_stem} {arch:?} has 0 sections");
            assert!(
                asset.bounds_height_uu.is_finite() && asset.bounds_height_uu > 0.0,
                "{map_stem} {arch:?} invalid bounds_height_uu"
            );
            assert!(
                asset.ground_offset_z_uu.is_finite(),
                "{map_stem} {arch:?} non-finite ground_offset_z_uu"
            );
            assert!(
                asset.diffuse_rgba.is_some(),
                "{map_stem} {arch:?} missing diffuse_rgba"
            );

            if arch == StoryActorArchetype::BigBertha {
                let diff_slots = asset.material_diffuses.iter().filter(|d| d.is_some()).count();
                let nrm_slots = asset.material_normals.iter().filter(|n| n.is_some()).count();
                println!(
                    "[W39] BigBertha | pkg={} | mesh={} | verts={verts} tris={tris} bones={bones} sections={sections} | diffuse_slots={diff_slots}/{} normal_slots={nrm_slots} | clips={}",
                    asset.package_name,
                    asset.mesh_export,
                    asset.material_diffuses.len(),
                    asset.clips.len(),
                );
                assert!(
                    asset.package_name.eq_ignore_ascii_case("SouthernShelf_Dynamic"),
                    "unexpected BigBertha package: {}",
                    asset.package_name
                );
                assert!(
                    asset
                        .mesh_export
                        .eq_ignore_ascii_case("Prop_Cannon.Mesh.Skel_Cannon"),
                    "unexpected BigBertha mesh export: {}",
                    asset.mesh_export
                );
                assert!(bones >= 2, "BigBertha expected >= 2 bones (Root, Cannon)");
            }
        }
    }
}
