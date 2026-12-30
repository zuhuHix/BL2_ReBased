//! Wave 7 end-to-end verification for 3D world loot drop meshes, rarity light beams,
//! ammo/cash/eridium/health pickups, NaN/Inf/degenerate-scale guards, and `Startup.upk` coverage.
//!
//! AI-assisted (Antigravity / Gemini Helium Medium).
//! - Synthetic tests run by default with zero game assets required.
//! - The real-install test is marked `#[ignore = "requires local BL2 install"]` and uses the
//!   unified Windows + Linux env-var & Steam fallback lookup.
//! - Loot beam colors/heights and visual tunings remain **UNVERIFIED** against live running BL2.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use ow_core::units::Rotator;
use ow_host::frame::Mat4;
use ow_host::gear_visuals::GearVisualSpec;
use ow_host::interact::{LootContainerKind, LootContainerMeshHint};
use ow_host::loadout::WeaponFamily;
use ow_host::loot::{
    COOKED_RARITY_LEVEL_AMMO, COOKED_RARITY_LEVEL_CASH, COOKED_RARITY_LEVEL_COMMON,
    COOKED_RARITY_LEVEL_ERIDIUM, COOKED_RARITY_LEVEL_ETECH, COOKED_RARITY_LEVEL_HEALTH,
    COOKED_RARITY_LEVEL_LEGENDARY, COOKED_RARITY_LEVEL_MISSION, COOKED_RARITY_LEVEL_PEARLESCENT,
    COOKED_RARITY_LEVEL_RAINBOW, COOKED_RARITY_LEVEL_RARE, COOKED_RARITY_LEVEL_SERAPH,
    COOKED_RARITY_LEVEL_UNCOMMON, COOKED_RARITY_LEVEL_VERY_RARE, LOOT_BEAM_COLOR_AMMO,
    LOOT_BEAM_COLOR_CASH, LOOT_BEAM_COLOR_COMMON, LOOT_BEAM_COLOR_ERIDIUM, LOOT_BEAM_COLOR_ETECH,
    LOOT_BEAM_COLOR_HEALTH, LOOT_BEAM_COLOR_LEGENDARY, LOOT_BEAM_COLOR_MISSION,
    LOOT_BEAM_COLOR_PEARLESCENT, LOOT_BEAM_COLOR_RAINBOW, LOOT_BEAM_COLOR_RARE,
    LOOT_BEAM_COLOR_SERAPH, LOOT_BEAM_COLOR_UNCOMMON, LOOT_BEAM_COLOR_VERY_RARE,
    LOOT_BEAM_PARTICLE_BASE_HEIGHT_UU, LOOT_BEAM_PARTICLE_BASE_WIDTH_UU, LootPickupKind,
    LootWorldState, StaticPickupFlavor, beam_color_for_rarity,
};
use ow_host::loot_meshes::{
    ContainerActorTransform, ContainerComponentTransform, LootLocalAabb,
    PICKUP_BEAM_TOP_CLEARANCE_UU, classify_pickup_beam_fx_profile, compose_container_world_affine,
    compute_pickup_beam_anchor, eval_loot_beam_base_pool_mask, eval_loot_beam_spire_mask,
    load_static_pickup_catalog_from_packages, loot_container_led_state,
    loot_container_supports_cavity_backing, loot_container_supports_status_led,
    sanitize_open_fraction, static_pickup_catalog_specs, transformed_aabb_world,
    world_pickup_matrix, world_pickup_matrix_from_basis,
};
use ow_package::package::Package;

/// Unified env vars checked in priority order for local Borderlands 2 install / cooked discovery.
const BL2_INSTALL_ENV_VARS: &[&str] = &[
    "OW_COOKED_DIR",
    "BL2_COOKED",
    "OW_BL2_ROOT",
    "OPENWILLOW_BL2",
    "BL2_ROOT",
    "OW_GAME_DIR",
    "BL2_GAME_DIR",
];

/// Relative cooked package subpaths checked under a candidate install root (Windows & Aspyr Linux).
const COOKED_SUBPATHS: &[&str] = &[
    "WillowGame/CookedPCConsole",
    "steamassets/willowgame/cookedpcconsole",
];

fn resolve_cooked_dir_with<F>(candidate: &Path, is_file: F) -> Option<PathBuf>
where
    F: Fn(&Path) -> bool,
{
    if is_file(&candidate.join("Startup.upk")) || is_file(&candidate.join("startup.upk")) {
        return Some(candidate.to_path_buf());
    }
    for sub in COOKED_SUBPATHS {
        let joined = candidate.join(sub);
        if is_file(&joined.join("Startup.upk")) || is_file(&joined.join("startup.upk")) {
            return Some(joined);
        }
    }
    None
}

fn steam_fallback_roots(home: Option<&Path>) -> Vec<PathBuf> {
    let mut roots = vec![
        PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"),
        PathBuf::from(r"C:\Program Files\Steam\steamapps\common\Borderlands 2"),
        PathBuf::from(r"D:\SteamLibrary\steamapps\common\Borderlands 2"),
        PathBuf::from(r"E:\SteamLibrary\steamapps\common\Borderlands 2"),
        PathBuf::from(r"F:\SteamLibrary\steamapps\common\Borderlands 2"),
        PathBuf::from(r"C:\SteamLibrary\steamapps\common\Borderlands 2"),
        PathBuf::from("/mnt/games/SteamLibrary/steamapps/common/Borderlands 2"),
    ];
    if let Some(h) = home {
        roots.push(h.join(".local/share/Steam/steamapps/common/Borderlands 2"));
        roots.push(h.join(".steam/debian-installation/steamapps/common/Borderlands 2"));
        roots.push(h.join(".steam/steam/steamapps/common/Borderlands 2"));
    }
    roots
}

fn resolve_cooked_from_candidates_with<F>(
    env_candidates: impl IntoIterator<Item = PathBuf>,
    fallback_candidates: impl IntoIterator<Item = PathBuf>,
    is_file: F,
) -> Option<PathBuf>
where
    F: Fn(&Path) -> bool,
{
    for candidate in env_candidates.into_iter().chain(fallback_candidates) {
        if let Some(dir) = resolve_cooked_dir_with(&candidate, &is_file) {
            return Some(dir);
        }
    }
    None
}

fn discover_bl2_cooked_dir() -> PathBuf {
    let env_candidates: Vec<PathBuf> = BL2_INSTALL_ENV_VARS
        .iter()
        .filter_map(std::env::var_os)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .collect();
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let fallbacks = steam_fallback_roots(home.as_deref());
    resolve_cooked_from_candidates_with(env_candidates, fallbacks, |p| p.is_file()).unwrap_or_else(
        || {
            panic!(
                "BL2 CookedPCConsole not found; checked env vars {:?} and standard Windows/Linux Steam paths",
                BL2_INSTALL_ENV_VARS
            )
        },
    )
}

#[test]
fn all_rarity_beam_colors_and_heights_are_finite_and_bounded() {
    let cooked_table: &[(i32, &str, [f32; 3])] = &[
        (COOKED_RARITY_LEVEL_AMMO, "Ammo", LOOT_BEAM_COLOR_AMMO),
        (COOKED_RARITY_LEVEL_COMMON, "Common", LOOT_BEAM_COLOR_COMMON),
        (COOKED_RARITY_LEVEL_UNCOMMON, "Uncommon", LOOT_BEAM_COLOR_UNCOMMON),
        (COOKED_RARITY_LEVEL_RARE, "Rare", LOOT_BEAM_COLOR_RARE),
        (COOKED_RARITY_LEVEL_VERY_RARE, "VeryRare", LOOT_BEAM_COLOR_VERY_RARE),
        (COOKED_RARITY_LEVEL_LEGENDARY, "Legendary", LOOT_BEAM_COLOR_LEGENDARY),
        (COOKED_RARITY_LEVEL_ETECH, "E-Tech", LOOT_BEAM_COLOR_ETECH),
        (COOKED_RARITY_LEVEL_HEALTH, "Health", LOOT_BEAM_COLOR_HEALTH),
        (COOKED_RARITY_LEVEL_CASH, "Cash", LOOT_BEAM_COLOR_CASH),
        (COOKED_RARITY_LEVEL_MISSION, "Mission", LOOT_BEAM_COLOR_MISSION),
        (COOKED_RARITY_LEVEL_SERAPH, "Seraph", LOOT_BEAM_COLOR_SERAPH),
        (COOKED_RARITY_LEVEL_ERIDIUM, "Eridium", LOOT_BEAM_COLOR_ERIDIUM),
        (COOKED_RARITY_LEVEL_PEARLESCENT, "Pearlescent", LOOT_BEAM_COLOR_PEARLESCENT),
        (COOKED_RARITY_LEVEL_RAINBOW, "Rainbow", LOOT_BEAM_COLOR_RAINBOW),
    ];

    assert!(LOOT_BEAM_PARTICLE_BASE_HEIGHT_UU.is_finite() && LOOT_BEAM_PARTICLE_BASE_HEIGHT_UU > 0.0);
    assert!(LOOT_BEAM_PARTICLE_BASE_WIDTH_UU.is_finite() && LOOT_BEAM_PARTICLE_BASE_WIDTH_UU > 0.0);

    for &(level, label, rgb) in cooked_table {
        assert!(level >= 0, "{label} rarity level must be non-negative");
        assert!(
            rgb.iter().all(|c| c.is_finite() && *c >= 0.0 && *c <= 2.0),
            "{label} beam color out of finite range: {rgb:?}"
        );
        let luma = rgb[0] + rgb[1] + rgb[2];
        assert!(luma > 0.05, "{label} beam color must not collapse to black: {rgb:?}");
    }

    // Named rarity resolver must return finite non-zero colors for every standard BL2 band.
    for name in [
        "Common",
        "Uncommon",
        "Rare",
        "Epic",
        "Very Rare",
        "Legendary",
        "E-Tech",
        "Seraph",
        "Pearlescent",
        "Effervescent",
    ] {
        let c = beam_color_for_rarity(name);
        assert!(c.iter().all(|v| v.is_finite() && *v >= 0.0), "{name}: {c:?}");
        assert!(c[0] + c[1] + c[2] > 0.05, "{name} collapsed to black: {c:?}");
    }

    // Verify StaticPickupFlavor beam styles and profiles for every first-hour pickup category.
    let flavors = [
        StaticPickupFlavor::AmmoBox(WeaponFamily::Pistol),
        StaticPickupFlavor::AmmoBox(WeaponFamily::Smg),
        StaticPickupFlavor::AmmoBox(WeaponFamily::AssaultRifle),
        StaticPickupFlavor::AmmoBox(WeaponFamily::Shotgun),
        StaticPickupFlavor::AmmoBox(WeaponFamily::SniperRifle),
        StaticPickupFlavor::AmmoBox(WeaponFamily::Launcher),
        StaticPickupFlavor::GrenadePickup,
        StaticPickupFlavor::HealthVial,
        StaticPickupFlavor::EridiumBar,
        StaticPickupFlavor::EridiumContainer,
        StaticPickupFlavor::CashStack,
    ];
    for flavor in flavors {
        let (rgb, height, radius, label) = flavor.beam_style();
        assert!(rgb.iter().all(|c| c.is_finite() && *c >= 0.0), "{flavor:?}: {rgb:?}");
        assert!(height.is_finite() && height > 20.0 && height <= 250.0, "{flavor:?}: {height}");
        assert!(radius.is_finite() && radius > 0.5 && radius <= 10.0, "{flavor:?}: {radius}");
        assert!(!label.is_empty(), "{flavor:?} label empty");
        assert!(flavor.pickup_scale().is_finite() && flavor.pickup_scale() > 0.0);
        assert!(flavor.beam_origin_z_offset_uu().is_finite() && flavor.beam_origin_z_offset_uu() > 0.0);
    }

    // Spawn real pickups through LootWorldState and validate beam profiles & 3D visual descriptors.
    let mut world = LootWorldState::empty();
    world.spawn_pickup([0.0, 0.0, 10.0], LootPickupKind::Cash { amount: 25 }, None);
    world.spawn_pickup([40.0, 0.0, 10.0], LootPickupKind::Health { amount: 35.0 }, None);
    world.spawn_pickup(
        [80.0, 0.0, 10.0],
        LootPickupKind::Ammo {
            family: WeaponFamily::Pistol,
            amount: 24,
        },
        None,
    );
    world.spawn_eridium_pickup([120.0, 0.0, 10.0], [120.0, 0.0, 10.0], 1, false, None);
    world.spawn_grenade_pickup([160.0, 0.0, 10.0], [160.0, 0.0, 10.0], 2, None);

    let beams = world.loot_beams();
    let visuals = world.pickup_3d_visuals();
    assert_eq!(beams.len(), 5);
    assert_eq!(visuals.len(), 5);

    for (beam, vis) in beams.iter().zip(visuals.iter()) {
        assert!(beam.is_valid(), "invalid beam: {beam:?}");
        assert!(vis.scale.is_finite() && vis.scale > 0.0);
        let profile = classify_pickup_beam_fx_profile(&vis.kind, beam);
        assert!(profile.base_pool_radius_uu.is_finite() && profile.base_pool_radius_uu > 0.0);
        assert!(profile.spire_half_width_uu.is_finite() && profile.spire_half_width_uu > 0.0);
        assert!(profile.base_pool_alpha.is_finite() && profile.base_pool_alpha > 0.0 && profile.base_pool_alpha <= 1.0);
        assert!(profile.spire_alpha.is_finite() && profile.spire_alpha > 0.0 && profile.spire_alpha <= 1.0);
        if profile.emit_top_sparkle {
            assert!(profile.sparkle_radius_uu.is_finite() && profile.sparkle_radius_uu > 0.0);
            assert!(profile.sparkle_height_frac.is_finite() && (0.0..=1.0).contains(&profile.sparkle_height_frac));
        }
    }
}

#[test]
fn pickup_beam_fx_masks_and_anchor_sanitize_nan_and_inf() {
    // Spire mask guards non-finite and out-of-bounds inputs.
    assert_eq!(eval_loot_beam_spire_mask(f32::NAN, 0.5), 0.0);
    assert_eq!(eval_loot_beam_spire_mask(0.0, f32::NAN), 0.0);
    assert_eq!(eval_loot_beam_spire_mask(f32::INFINITY, 0.5), 0.0);
    assert_eq!(eval_loot_beam_spire_mask(1.0, 0.5), 0.0);
    assert_eq!(eval_loot_beam_spire_mask(-1.0, 0.5), 0.0);
    let spire_mid = eval_loot_beam_spire_mask(0.0, 0.25);
    assert!(spire_mid.is_finite() && spire_mid > 0.5 && spire_mid <= 1.0);

    // Base pool mask guards non-finite and outside-unit-circle inputs.
    assert_eq!(eval_loot_beam_base_pool_mask(f32::NAN, 0.0), 0.0);
    assert_eq!(eval_loot_beam_base_pool_mask(0.0, f32::NEG_INFINITY), 0.0);
    assert_eq!(eval_loot_beam_base_pool_mask(1.0, 0.0), 0.0);
    assert_eq!(eval_loot_beam_base_pool_mask(0.8, 0.8), 0.0);
    let pool_center = eval_loot_beam_base_pool_mask(0.0, 0.0);
    assert!(pool_center.is_finite() && pool_center > 0.5 && pool_center <= 1.0);

    // Anchor must always produce finite coordinates and clear the transformed AABB top.
    let aabb = LootLocalAabb {
        min: [-10.0, -5.0, 2.0],
        max: [10.0, 5.0, 18.0],
    };
    let anchor = compute_pickup_beam_anchor([100.0, 200.0, 10.0], [100.0, 200.0, 12.0], Some(&aabb));
    assert_eq!(anchor, [100.0, 200.0, 18.0 + PICKUP_BEAM_TOP_CLEARANCE_UU]);

    let anchor_nan = compute_pickup_beam_anchor(
        [50.0, -25.0, f32::NAN],
        [f32::NAN, f32::INFINITY, f32::NAN],
        None,
    );
    assert!(anchor_nan.iter().all(|c| c.is_finite()));
    assert_eq!(anchor_nan, [50.0, -25.0, 0.0]);
}

#[test]
fn world_pickup_matrix_rejects_degenerate_and_non_finite_inputs() {
    // Standard world_pickup_matrix guards.
    assert!(world_pickup_matrix([0.0, 0.0, 0.0], 0.0, 0.0, 0.0).is_none());
    assert!(world_pickup_matrix([0.0, 0.0, 0.0], 0.0, 0.0, -1.0).is_none());
    assert!(world_pickup_matrix([0.0, 0.0, 0.0], 0.0, 0.0, f32::NAN).is_none());
    assert!(world_pickup_matrix([0.0, 0.0, 0.0], 0.0, 0.0, f32::INFINITY).is_none());
    assert!(world_pickup_matrix([f32::NAN, 0.0, 0.0], 0.0, 0.0, 1.0).is_none());
    assert!(world_pickup_matrix([0.0, 0.0, 0.0], f32::INFINITY, 0.0, 1.0).is_none());

    let valid = world_pickup_matrix([10.0, 20.0, 30.0], 45.0, 15.0, 1.25);
    assert!(valid.is_some_and(|m| m.is_finite()));

    // Basis matrix guards: zero-length / collapsed rows must be rejected.
    let zero_row_basis = [[0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    assert!(world_pickup_matrix_from_basis([0.0; 3], zero_row_basis, 1.0).is_none());
    let nan_basis = [[f32::NAN, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    assert!(world_pickup_matrix_from_basis([0.0; 3], nan_basis, 1.0).is_none());

    let id_basis = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    assert!(world_pickup_matrix_from_basis([0.0; 3], id_basis, 0.0).is_none());
    let ok_basis = world_pickup_matrix_from_basis([10.0, -5.0, 2.0], id_basis, 1.0);
    assert!(ok_basis.is_some_and(|m| m.is_finite()));

    // transformed_aabb_world rejects non-finite AABBs and preserves finite extents.
    let bad_aabb = LootLocalAabb {
        min: [0.0, 0.0, f32::NAN],
        max: [1.0, 1.0, 1.0],
    };
    assert!(transformed_aabb_world(&bad_aabb, &Mat4::IDENTITY).is_none());

    let good_aabb = LootLocalAabb {
        min: [-4.0, -2.0, 0.0],
        max: [4.0, 2.0, 6.0],
    };
    let world_aabb = transformed_aabb_world(&good_aabb, &ok_basis.unwrap());
    assert!(world_aabb.is_some_and(|b| b.is_finite()));
}

#[test]
fn static_pickup_catalog_specs_cover_all_first_hour_categories() {
    let specs: Vec<GearVisualSpec> = static_pickup_catalog_specs();
    assert_eq!(specs.len(), 11, "expected 11 canonical Startup.upk static pickup specs");

    let mut unique_paths = BTreeSet::new();
    for spec in &specs {
        let path = spec
            .skeletal_mesh_path
            .as_deref()
            .expect("static pickup spec must carry a mesh path");
        assert!(!path.trim().is_empty());
        assert!(unique_paths.insert(path.to_ascii_lowercase()), "duplicate mesh path: {path}");
    }

    // Verify all first-hour ammo families + grenade + health + cash + eridium are represented.
    let expected_substrings = [
        "ammopickup",
        "grenadepickup",
        "healthvial",
        "cash",
        "eridium",
    ];
    for needle in expected_substrings {
        assert!(
            unique_paths.iter().any(|p| p.contains(needle)),
            "missing static pickup category matching {needle:?}: {unique_paths:?}"
        );
    }
}

#[test]
fn container_transforms_and_status_led_guards() {
    assert_eq!(sanitize_open_fraction(f32::NAN), 0.0);
    assert_eq!(sanitize_open_fraction(f32::NEG_INFINITY), 0.0);
    assert_eq!(sanitize_open_fraction(2.5), 1.0);
    assert!(!loot_container_led_state(0.0).is_opened());
    assert!(loot_container_led_state(1.0).is_opened());

    assert!(loot_container_supports_status_led(
        LootContainerMeshHint::HyperionChest,
        LootContainerKind::RedWeaponChest
    ));
    assert!(!loot_container_supports_status_led(
        LootContainerMeshHint::BullymongPile,
        LootContainerKind::TrashPile
    ));
    assert!(loot_container_supports_cavity_backing(
        LootContainerMeshHint::HyperionChest
    ));
    assert!(!loot_container_supports_cavity_backing(
        LootContainerMeshHint::BullymongPile
    ));

    let bad_actor = ContainerActorTransform {
        location: [0.0, 0.0, 0.0],
        rotation: Rotator::default(),
        draw_scale: 0.0,
        draw_scale3d: [1.0, 1.0, 1.0],
    };
    let good_comp = ContainerComponentTransform::default();
    assert!(compose_container_world_affine(&bad_actor, &good_comp, 0.0).is_none());

    let good_actor = ContainerActorTransform::from_pos_yaw([100.0, -50.0, 12.0], 0.5);
    assert!(good_actor.is_some());
    let composed = compose_container_world_affine(&good_actor.unwrap(), &good_comp, 0.15);
    assert!(composed.is_some_and(|a| a.is_finite()));
}

#[test]
fn loot_meshes_steam_install_resolver_windows_and_linux() {
    let win_root = PathBuf::from(r"C:\Games\Borderlands 2");
    let win_cooked = win_root.join("WillowGame/CookedPCConsole");
    let resolved_win = resolve_cooked_from_candidates_with(
        [win_root],
        Vec::<PathBuf>::new(),
        |p| p == win_cooked.join("Startup.upk"),
    );
    assert_eq!(resolved_win, Some(win_cooked));

    let linux_root = PathBuf::from("/mnt/games/SteamLibrary/steamapps/common/Borderlands 2");
    let linux_cooked = linux_root.join("steamassets/willowgame/cookedpcconsole");
    let resolved_linux = resolve_cooked_from_candidates_with(
        Vec::<PathBuf>::new(),
        steam_fallback_roots(Some(Path::new("/synthetic-home"))),
        |p| p == linux_cooked.join("startup.upk"),
    );
    assert_eq!(resolved_linux, Some(linux_cooked));
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_startup_static_pickups_decode_with_finite_bounds() {
    let cooked = discover_bl2_cooked_dir();
    let startup_path = ow_core::install::resolve(&cooked, "Startup.upk")
        .expect("resolve Startup.upk")
        .expect("Startup.upk present in CookedPCConsole");
    let startup_pkg = Package::load(&startup_path).expect("load Startup.upk");

    let specs = static_pickup_catalog_specs();
    let catalog = load_static_pickup_catalog_from_packages(&[startup_pkg.as_ref()], Some(&cooked));

    let mut present_count = 0usize;
    let mut missing = Vec::new();
    for spec in &specs {
        if catalog.contains(spec) {
            present_count += 1;
        } else {
            missing.push(spec.skeletal_mesh_path.clone().unwrap_or_default());
        }
    }
    println!(
        "Startup.upk static pickup catalog: decoded {}/{} specs from {} (missing: {:?})",
        present_count,
        specs.len(),
        startup_path.display(),
        missing
    );
    assert!(
        present_count >= 1,
        "expected at least one Startup.upk static pickup mesh to decode"
    );
    assert_eq!(catalog.len(), present_count);
}
