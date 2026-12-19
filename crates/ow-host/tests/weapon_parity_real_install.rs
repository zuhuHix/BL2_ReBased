//! Real-install weapon firing, ADS FOV, sight part, and Siren first-person animation parity tests.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Lane `W5-1-GUNS-PROJECTILES-TESTS`.
//!
//! Marked `#[ignore]` so standard `cargo test --workspace` stays 100% synthetic (AGENTS.md rule 9).
//! Asserts only numeric constants, formulas, and UE3 object paths read live from the user's own
//! installed `Startup.upk` and `GD_Siren_Streaming_SF.upk` (no game-derived assets or text payloads).
//!
//! Run against an installed copy of Borderlands 2 with:
//! `cargo test -p ow-host --test weapon_parity_real_install -- --ignored --nocapture`

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use ow_host::loadout::WeaponFamily;
use ow_host::weapon::{
    AdsState, WeaponOpticKind, infer_weapon_optic_kind, sight_zoom_grade_increase,
    zoom_fov_for_sight_and_manufacturer,
};
use ow_host::weapon_firing_data::{
    DamageElement, WeaponFireKind, WeaponPackageQuery, extract_firing_profile_from_package_objects,
};
use ow_package::package::Package;
use ow_package::props::{self, PropEntry, PropValue};
use ow_package::schema::SchemaTyper;

fn discover_bl2_cooked_dir() -> PathBuf {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(env_dir) = std::env::var("OW_GAME_DIR")
        && !env_dir.trim().is_empty()
    {
        candidates.push(PathBuf::from(env_dir));
    }
    if let Ok(home) = std::env::var("HOME") {
        let h = PathBuf::from(home);
        candidates.push(h.join(".local/share/Steam/steamapps/common/Borderlands 2"));
        candidates.push(h.join(".steam/steam/steamapps/common/Borderlands 2"));
    }
    candidates.push(PathBuf::from(
        "/mnt/games/SteamLibrary/steamapps/common/Borderlands 2",
    ));
    candidates.push(PathBuf::from(
        r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2",
    ));
    candidates.push(PathBuf::from(
        r"D:\SteamLibrary\steamapps\common\Borderlands 2",
    ));

    for root in &candidates {
        if let Ok(install) = ow_host::find_install(root) {
            return install.cooked;
        }
        // Also accept OW_GAME_DIR pointing directly at CookedPCConsole.
        if root.is_dir()
            && ow_core::install::resolve_or_join(root, "Startup.upk")
                .is_ok_and(|p| p.is_file())
        {
            return root.clone();
        }
    }

    panic!(
        "Borderlands 2 installation not found. Set OW_GAME_DIR to the Borderlands 2 install root \
         (or CookedPCConsole directory) before running `--ignored` real-install parity tests. \
         Checked: {candidates:?}"
    );
}

fn load_cooked_package(cooked: &Path, filename: &str) -> Package {
    let path = ow_core::install::resolve_or_join(cooked, filename)
        .unwrap_or_else(|e| panic!("failed to resolve {filename} under {}: {e}", cooked.display()));
    assert!(
        path.is_file(),
        "expected {filename} at {} in installed Borderlands 2 directory",
        path.display()
    );
    let arc = Package::load(&path)
        .unwrap_or_else(|e| panic!("failed to load {}: {e}", path.display()));
    std::sync::Arc::try_unwrap(arc).unwrap_or_else(|a| (*a).clone())
}

fn export_class_name(pkg: &Package, idx: i32) -> String {
    let Ok(obj) = pkg.object(idx) else {
        return String::new();
    };
    if obj.class == 0 {
        return String::new();
    }
    pkg.object(obj.class).map(|c| c.name.clone()).unwrap_or_default()
}

fn exports_of_class(pkg: &Package, class_short_name: &str) -> Vec<(i32, String)> {
    let mut out = Vec::new();
    for idx in 1..=pkg.exports.len() {
        let Ok(export_i32) = i32::try_from(idx) else {
            break;
        };
        if export_class_name(pkg, export_i32).eq_ignore_ascii_case(class_short_name)
            && let Ok(path) = pkg.path_of(export_i32)
        {
            out.push((export_i32, path));
        }
    }
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out
}

fn find_prop<'a>(entries: &'a [PropEntry], name: &str) -> Option<&'a PropValue> {
    entries
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case(name))
        .map(|e| &e.value)
}

fn prop_f64(entries: &[PropEntry], name: &str) -> Option<f64> {
    match find_prop(entries, name)? {
        PropValue::Float(v) if v.is_finite() => Some(f64::from(*v)),
        PropValue::Int(i) => Some(f64::from(*i)),
        _ => None,
    }
}

fn prop_bool(entries: &[PropEntry], name: &str) -> Option<bool> {
    match find_prop(entries, name)? {
        PropValue::Bool(b) => Some(*b),
        _ => None,
    }
}

fn prop_i32(entries: &[PropEntry], name: &str) -> Option<i32> {
    match find_prop(entries, name)? {
        PropValue::Int(i) => Some(*i),
        PropValue::Byte(b) => Some(i32::from(*b)),
        _ => None,
    }
}

fn prop_text<'a>(entries: &'a [PropEntry], name: &str) -> Option<&'a str> {
    match find_prop(entries, name)? {
        PropValue::Enum(s) | PropValue::Name(s) | PropValue::Str(s) => Some(s.as_str()),
        _ => None,
    }
}

fn family_from_wt_path(path: &str) -> WeaponFamily {
    let lower = path.to_ascii_lowercase();
    if lower.contains("pistol") {
        WeaponFamily::Pistol
    } else if lower.contains("smg") {
        WeaponFamily::Smg
    } else if lower.contains("shotgun") {
        WeaponFamily::Shotgun
    } else if lower.contains("assaultrifle") || lower.contains("assault") {
        WeaponFamily::AssaultRifle
    } else if lower.contains("sniper") {
        WeaponFamily::SniperRifle
    } else if lower.contains("launcher") {
        WeaponFamily::Launcher
    } else {
        panic!("unrecognized weapon family in path: {path}");
    }
}

fn family_from_sight_path(path: &str) -> WeaponFamily {
    let short = path.rsplit('.').next().unwrap_or(path).to_ascii_lowercase();
    if short.starts_with("pistol_") {
        WeaponFamily::Pistol
    } else if short.starts_with("smg_") {
        WeaponFamily::Smg
    } else if short.starts_with("sg_") {
        WeaponFamily::Shotgun
    } else if short.starts_with("ar_") {
        WeaponFamily::AssaultRifle
    } else if short.starts_with("sniper_") {
        WeaponFamily::SniperRifle
    } else if short.starts_with("rl_") {
        WeaponFamily::Launcher
    } else {
        panic!("unrecognized weapon family in sight path: {path}");
    }
}

fn manufacturer_from_wt_path(path: &str) -> &'static str {
    let lower = path.to_ascii_lowercase();
    if lower.contains("bandit") {
        "Bandit"
    } else if lower.contains("dahl") {
        "Dahl"
    } else if lower.contains("hyperion") {
        "Hyperion"
    } else if lower.contains("jakobs") {
        "Jakobs"
    } else if lower.contains("maliwan") {
        "Maliwan"
    } else if lower.contains("tediore") {
        "Tediore"
    } else if lower.contains("torgue") {
        "Torgue"
    } else if lower.contains("vladof") {
        "Vladof"
    } else {
        panic!("unrecognized manufacturer in path: {path}");
    }
}

#[test]
#[ignore = "requires local Borderlands 2 installation (Startup.upk)"]
fn real_install_all_33_weapon_types_firing_profiles() {
    let cooked = discover_bl2_cooked_dir();
    let startup = load_cooked_package(&cooked, "Startup.upk");

    let wts = exports_of_class(&startup, "WeaponTypeDefinition");
    assert_eq!(
        wts.len(),
        33,
        "expected exactly 33 WeaponTypeDefinition exports in Startup.upk, found {}",
        wts.len()
    );

    let mut bullet_count = 0usize;
    let mut rocket_count = 0usize;

    for (_, wt_path) in &wts {
        let short = wt_path.rsplit('.').next().unwrap_or(wt_path);
        let q = WeaponPackageQuery::new(wt_path);
        let prof = extract_firing_profile_from_package_objects(&startup, Some(&startup), &q);

        assert_ne!(
            prof.fire_kind,
            WeaponFireKind::InstantHit,
            "{wt_path} must NOT resolve to InstantHit (omitted FireType defaults to LightBullet)"
        );
        assert!(
            prof.speed_uu_s >= 600.0 && prof.speed_uu_s.is_finite(),
            "{wt_path} must have positive cooked projectile speed, got {}",
            prof.speed_uu_s
        );

        match prof.fire_kind {
            WeaponFireKind::LightBullet => bullet_count += 1,
            WeaponFireKind::RocketProjectile => rocket_count += 1,
            other => panic!("unexpected fire kind {other:?} on {wt_path}"),
        }

        // Exact Torgue gyrojet speeds, negative AirFriction, and Behavior_Explode splash radii.
        match short {
            "WeaponType_Torgue_Pistol" => {
                assert!((prof.speed_uu_s - 800.0).abs() < 1e-2);
                assert!((prof.air_friction - (-8.0)).abs() < 1e-3);
                let sp = prof.impact_splash.expect("Torgue pistol gyrojet splash");
                assert!((sp.radius - 90.0).abs() < 1e-2);
            }
            "WT_Torgue_AssaultRifle" => {
                assert!((prof.speed_uu_s - 1000.0).abs() < 1e-2);
                assert!((prof.air_friction - (-10.0)).abs() < 1e-3);
                let sp = prof.impact_splash.expect("Torgue AR gyrojet splash");
                assert!((sp.radius - 100.0).abs() < 1e-2);
            }
            "WT_Torgue_Shotgun" => {
                assert!((prof.speed_uu_s - 600.0).abs() < 1e-2);
                assert!((prof.air_friction - (-6.0)).abs() < 1e-3);
                let sp = prof.impact_splash.expect("Torgue shotgun gyrojet splash");
                assert!((sp.radius - 90.0).abs() < 1e-2);
            }
            // Maliwan elemental splash pistols & snipers.
            "WeaponType_Maliwan_Pistol" => {
                assert!((prof.speed_uu_s - 12_000.0).abs() < 1e-1);
                let sp = prof.impact_splash.expect("Maliwan pistol splash");
                assert!((sp.radius - 106.0).abs() < 1e-2);
                assert!((sp.damage_scale - 0.8).abs() < 1e-3);
                assert!((prof.zoomed_recoil_anim_scale - 0.9).abs() < 1e-3);
            }
            "WeaponType_Maliwan_Sniper" => {
                assert!((prof.speed_uu_s - 45_000.0).abs() < 1e-1);
                let sp = prof.impact_splash.expect("Maliwan sniper splash");
                assert!((sp.radius - 170.0).abs() < 1e-2);
                assert!((sp.damage_scale - 0.5).abs() < 1e-3);
            }
            // Hyperion +0.60 PreAdd (1.6x).
            "WeaponType_Hyperion_Pistol" => assert!((prof.speed_uu_s - 34_400.0).abs() < 1.0),
            "WT_SMG_Hyperion" => assert!((prof.speed_uu_s - 32_000.0).abs() < 1.0),
            "WT_Hyperion_Shotgun" => assert!((prof.speed_uu_s - 32_000.0).abs() < 1.0),
            "WeaponType_Hyperion_Sniper" => assert!((prof.speed_uu_s - 72_000.0).abs() < 1.0),
            // Jakobs +0.30 PreAdd / +0.50 Scale & semi-auto.
            "WeaponType_Jakobs_Pistol" => {
                assert!((prof.speed_uu_s - 27_950.0).abs() < 1.0);
                assert!(prof.quirks.jakobs_semi_auto);
            }
            "WT_Jakobs_AssaultRifle" => {
                assert!((prof.speed_uu_s - 32_500.0).abs() < 1.0);
                assert!(prof.quirks.jakobs_semi_auto);
            }
            "WT_Jakobs_Shotgun" => {
                assert!((prof.speed_uu_s - 30_000.0).abs() < 1.0);
                assert!(prof.quirks.jakobs_semi_auto);
            }
            "WeaponType_Jakobs_Sniper" => {
                assert!((prof.speed_uu_s - 58_500.0).abs() < 1.0);
                assert!(prof.quirks.jakobs_semi_auto);
            }
            // Maliwan SMG -0.20 PreAdd (0.8x = 16000).
            "WT_SMG_Maliwan" => assert!((prof.speed_uu_s - 16_000.0).abs() < 1.0),
            // Dahl base ADS bursts & NOT jakobs_semi_auto.
            "WeaponType_Dahl_Pistol" => {
                assert_eq!(prof.quirks.dahl_ads_burst_count, 2);
                assert!(!prof.quirks.jakobs_semi_auto);
            }
            "WT_SMG_Dahl" => {
                assert_eq!(prof.quirks.dahl_ads_burst_count, 3);
                assert!(!prof.quirks.jakobs_semi_auto);
            }
            "WT_Dahl_AssaultRifle" => {
                assert_eq!(prof.quirks.dahl_ads_burst_count, 3);
                assert!(!prof.quirks.jakobs_semi_auto);
            }
            "WeaponType_Dahl_Sniper" => {
                assert_eq!(prof.quirks.dahl_ads_burst_count, 3);
                assert!(!prof.quirks.jakobs_semi_auto);
            }
            // Tediore standard throws (must NOT pick _BabyMaker / _Legendary / _Bunny!).
            "WeaponType_Tediore_Pistol" => {
                let t = prof.quirks.tediore_reload_throw;
                assert!(t.enabled);
                assert!((t.speed - 2700.0).abs() < 1e-1);
                assert!((t.gravity_scale - 0.85).abs() < 1e-3);
                assert!((t.upward_velocity_bonus - 170.0).abs() < 1e-2);
                assert!((t.splash_radius - 120.0).abs() < 1e-2);
                assert!(!t.full_damage);
            }
            "WT_SMG_Tediore" => {
                let t = prof.quirks.tediore_reload_throw;
                assert!(t.enabled);
                assert!((t.speed - 2700.0).abs() < 1e-1);
                assert!((t.gravity_scale - 0.9).abs() < 1e-3);
                assert!((t.upward_velocity_bonus - 180.0).abs() < 1e-2);
                assert!((t.splash_radius - 160.0).abs() < 1e-2);
                assert!(t.full_damage);
            }
            "WT_Tediore_Shotgun" => {
                let t = prof.quirks.tediore_reload_throw;
                assert!(t.enabled);
                assert!((t.speed - 2000.0).abs() < 1e-1);
                assert!((t.gravity_scale - 0.9).abs() < 1e-3);
                assert!((t.upward_velocity_bonus - 400.0).abs() < 1e-2);
                assert!((t.splash_radius - 200.0).abs() < 1e-2);
                assert!(!t.full_damage);
            }
            "WT_Tediore_Launcher" => {
                let t = prof.quirks.tediore_reload_throw;
                assert!(t.enabled);
                assert!((t.speed - 800.0).abs() < 1e-1);
                assert!((t.gravity_scale - 0.1).abs() < 1e-3);
                assert!((t.splash_radius - 400.0).abs() < 1e-2);
            }
            _ => {}
        }
    }

    assert_eq!(bullet_count, 28, "expected 28 LightBullet weapon types");
    assert_eq!(rocket_count, 5, "expected 5 RocketProjectile launcher types");

    // Verify Launcher WeaponRocketSpeed (+4 grade part -> 2.6x: Bandit/Maliwan 7800, Tediore 8580).
    for (wt, expected_speed) in [
        ("GD_Weap_Launchers.A_Weapons.WT_Bandit_Launcher", 7800.0),
        ("GD_Weap_Launchers.A_Weapons.WT_Maliwan_Launcher", 7800.0),
        ("GD_Weap_Launchers.A_Weapons.WT_Tediore_Launcher", 8580.0),
    ] {
        let mut q = WeaponPackageQuery::new(wt);
        q.extra_parts.push("GD_Weap_Launchers.Exhaust.L_Exhaust_Maliwan");
        let prof = extract_firing_profile_from_package_objects(&startup, Some(&startup), &q);
        assert!(
            (prof.speed_uu_s - expected_speed).abs() < 1.0,
            "{wt} + L_Exhaust_Maliwan expected {expected_speed} uu/s, got {}",
            prof.speed_uu_s
        );
        assert!((prof.gravity_scale - 0.0).abs() < 1e-6);
    }

    // Verify Dahl part-driven ADS burst counts (Pistol 4/5, SMG 4/5/6, AR 5, Sniper 5/6) & uniques.
    let burst_checks: &[(&str, Option<&str>, &[&str], i32)] = &[
        ("GD_Weap_Pistol.A_Weapons.WeaponType_Dahl_Pistol", Some("GD_Weap_Pistol.Barrel.Pistol_Barrel_Dahl"), &[], 4),
        ("GD_Weap_Pistol.A_Weapons.WeaponType_Dahl_Pistol", Some("GD_Weap_Pistol.Barrel.Pistol_Barrel_Dahl_Hornet"), &[], 5),
        ("GD_Weap_SMG.A_Weapons.WT_SMG_Dahl", Some("GD_Weap_SMG.Barrel.SMG_Barrel_Dahl"), &[], 4),
        ("GD_Weap_SMG.A_Weapons.WT_SMG_Dahl", Some("GD_Weap_SMG.Barrel.SMG_Barrel_Dahl"), &["GD_Weap_SMG.Stock.SMG_Stock_Dahl"], 5),
        ("GD_Weap_SMG.A_Weapons.WT_SMG_Dahl", Some("GD_Weap_SMG.Barrel.SMG_Barrel_Dahl_Emperor"), &[], 6),
        ("GD_Weap_AssaultRifle.A_Weapons.WT_Dahl_AssaultRifle", Some("GD_Weap_AssaultRifle.Barrel.AR_Barrel_Dahl"), &[], 5),
        ("GD_Weap_SniperRifles.A_Weapons.WeaponType_Dahl_Sniper", Some("GD_Weap_SniperRifles.Barrel.SR_Barrel_Dahl"), &[], 5),
        ("GD_Weap_SniperRifles.A_Weapons.WeaponType_Dahl_Sniper", Some("GD_Weap_SniperRifles.Barrel.SR_Barrel_Dahl"), &["GD_Weap_SniperRifles.Stock.SR_Stock_Dahl"], 6),
        ("GD_Weap_Pistol.A_Weapons.WeaponType_Hyperion_Pistol", Some("GD_Weap_Pistol.Barrel.Pistol_Barrel_Hyperion_GwensHead"), &[], 5),
        ("GD_Weap_SMG.A_Weapons.WT_SMG_Bandit", Some("GD_Weap_SMG.Barrel.SMG_Barrel_Bandit_Lascaux"), &[], 6),
        ("GD_Weap_SniperRifles.A_Weapons.WeaponType_Hyperion_Sniper", Some("GD_Weap_SniperRifles.Barrel.SR_Barrel_Hyperion_Invader"), &[], 5),
    ];
    for &(wt, barrel, extra, expected_burst) in burst_checks {
        let mut q = WeaponPackageQuery::new(wt);
        q.barrel_part = barrel;
        q.extra_parts = extra.to_vec();
        let prof = extract_firing_profile_from_package_objects(&startup, Some(&startup), &q);
        assert_eq!(
            prof.quirks.dahl_ads_burst_count, expected_burst,
            "ADS burst mismatch for {wt} + {barrel:?} + {extra:?}"
        );
    }

    // Verify Maliwan SMG VarB/VarC body does NOT enable fire-rate spin-up ramp.
    for body in [
        "GD_Weap_SMG.Body.SMG_Body_Maliwan_VarB",
        "GD_Weap_SMG.Body.SMG_Body_Maliwan_VarC",
    ] {
        let mut q = WeaponPackageQuery::new("GD_Weap_SMG.A_Weapons.WT_SMG_Maliwan");
        q.extra_parts.push(body);
        let prof = extract_firing_profile_from_package_objects(&startup, Some(&startup), &q);
        assert!(!prof.spin_up.spins_up_to_full_rate, "{body} must not trigger fire-rate spin-up ramp");
    }

    // Verify arcing light bullets (Acceleration.Z) and PHYS_Falling projectiles (SplatBall, Dahl Grenade, Cannonball, Plasma).
    let accel_checks: &[(&str, &str, f64)] = &[
        ("GD_Weap_AssaultRifle.A_Weapons.WT_Vladof_AssaultRifle", "GD_Weap_AssaultRifle.Barrel.AR_Barrel_Dahl_Hail", -1300.0),
        ("GD_Weap_Pistol.A_Weapons.WeaponType_Hyperion_Pistol", "GD_Weap_Pistol.Barrel.Fibber.Pistol_Barrel_Bandit_Fibber_3", -800.0),
        ("GD_Weap_Pistol.A_Weapons.WeaponType_Bandit_Pistol", "GD_Weap_Pistol.Barrel.Pistol_Barrel_Dahl_Tinderbox", -200.0),
        ("GD_Weap_SniperRifles.A_Weapons.WeaponType_Hyperion_Sniper", "GD_Weap_SniperRifles.Barrel.SR_Barrel_Alien_Longbow", -180.0),
    ];
    for &(wt, barrel, expected_az) in accel_checks {
        let mut q = WeaponPackageQuery::new(wt);
        q.barrel_part = Some(barrel);
        let prof = extract_firing_profile_from_package_objects(&startup, Some(&startup), &q);
        assert_eq!(prof.fire_kind, WeaponFireKind::LightBullet);
        assert!(
            (prof.acceleration_uu_s2[2] - expected_az).abs() < 1e-2,
            "{barrel} expected Acceleration.Z={expected_az}, got {:?}",
            prof.acceleration_uu_s2
        );
    }

    let falling_checks: &[(&str, &str, f64)] = &[
        ("GD_Weap_Shotgun.A_Weapons.WT_Bandit_Shotgun", "GD_Weap_Shotgun.Barrel.SG_Barrel_Alien", 0.8),
        ("GD_Weap_AssaultRifle.A_Weapons.WT_Dahl_AssaultRifle", "GD_Weap_AssaultRifle.Barrel.AR_Barrel_Torgue_Dahl", 0.8),
        ("GD_Weap_AssaultRifle.A_Weapons.WT_Jakobs_AssaultRifle", "GD_Weap_AssaultRifle.Barrel.AR_Barrel_Torgue_Jakobs", 0.9),
        ("GD_Weap_Launchers.A_Weapons.WT_Bandit_Launcher", "GD_Weap_Launchers.Barrel.L_Barrel_Alien_Bandit", 0.8),
    ];
    for &(wt, barrel, expected_grav) in falling_checks {
        let mut q = WeaponPackageQuery::new(wt);
        q.barrel_part = Some(barrel);
        let prof = extract_firing_profile_from_package_objects(&startup, Some(&startup), &q);
        assert_eq!(prof.fire_kind, WeaponFireKind::RocketProjectile);
        assert!(
            (prof.gravity_scale - expected_grav).abs() < 1e-3,
            "{barrel} PHYS_Falling expected gravity_scale={expected_grav}, got {}",
            prof.gravity_scale
        );
    }

    // Verify E-Tech Plasma Casters/Blasters/Railguns resolve to LightBullet (not InstantHit).
    for (wt, barrel) in [
        ("GD_Weap_SMG.A_Weapons.WT_SMG_Maliwan", "GD_Weap_SMG.Barrel.SMG_Barrel_Alien"),
        ("GD_Weap_AssaultRifle.A_Weapons.WT_Vladof_AssaultRifle", "GD_Weap_AssaultRifle.Barrel.AR_Barrel_Alien"),
        ("GD_Weap_SniperRifles.A_Weapons.WeaponType_Maliwan_Sniper", "GD_Weap_SniperRifles.Barrel.SR_Barrel_Alien"),
    ] {
        let mut q = WeaponPackageQuery::new(wt);
        q.barrel_part = Some(barrel);
        q.element_hint = Some(DamageElement::Shock);
        let prof = extract_firing_profile_from_package_objects(&startup, Some(&startup), &q);
        assert_eq!(prof.fire_kind, WeaponFireKind::LightBullet, "{barrel} must fire LightBullet");
        assert!(prof.speed_uu_s > 0.0);
    }
}

#[test]
#[ignore = "requires local Borderlands 2 installation (Startup.upk)"]
fn real_install_all_40_sight_parts_and_ads_fov_matrix() {
    let cooked = discover_bl2_cooked_dir();
    let startup = load_cooked_package(&cooked, "Startup.upk");

    let mut typer = SchemaTyper::new_empty();
    let _ = typer.add_text("AttributeSlotUpgrades=StructProperty:AttributeSlotUpgradeData\n");

    let all_parts = exports_of_class(&startup, "WeaponPartDefinition");
    let sights: Vec<(i32, String)> = all_parts
        .into_iter()
        .filter(|(_, p)| p.to_ascii_lowercase().contains("sight"))
        .collect();
    assert_eq!(
        sights.len(),
        40,
        "expected exactly 40 sight WeaponPartDefinition exports in Startup.upk, found {}",
        sights.len()
    );

    // Verify all 40 sight parts match infer_weapon_optic_kind (bScoped) and sight_zoom_grade_increase.
    let mut sights_by_family: BTreeMap<WeaponFamily, Vec<String>> = BTreeMap::new();
    for (idx, path) in &sights {
        let family = family_from_sight_path(path);
        let short = path.rsplit('.').next().unwrap_or(path);
        let entries = props::read_tagged(&startup, *idx, 4, &typer)
            .expect("decode sight part")
            .entries;

        let cooked_scoped = prop_bool(&entries, "bScoped").unwrap_or(false);
        let optic = infer_weapon_optic_kind(family, Some(short));
        assert_eq!(
            optic == WeaponOpticKind::MagnifyingScope,
            cooked_scoped,
            "bScoped mismatch on {short}: cooked={cooked_scoped}, inferred={optic:?}"
        );

        let mut cooked_grade = 0i32;
        if let Some(PropValue::Array(upgrades)) = find_prop(&entries, "AttributeSlotUpgrades") {
            for up in upgrades {
                if let PropValue::Struct { fields, .. } = up
                    && prop_text(fields, "SlotName").is_some_and(|s| s.eq_ignore_ascii_case("WeaponZoomFOV"))
                {
                    cooked_grade += prop_i32(fields, "GradeIncrease").unwrap_or(0);
                }
            }
        }
        let inferred_grade = sight_zoom_grade_increase(family, Some(short));
        assert_eq!(
            i32::try_from(inferred_grade).unwrap(),
            cooked_grade,
            "WeaponZoomFOV GradeIncrease mismatch on {short}"
        );

        sights_by_family.entry(family).or_default().push(short.to_string());
    }

    // Verify all 33 WeaponTypeDefinitions (including all 5 per-manufacturer Snipers) x valid sights zoom IN at 90 deg.
    let wts = exports_of_class(&startup, "WeaponTypeDefinition");
    assert_eq!(wts.len(), 33);
    let mut pairs_checked = 0usize;
    for (idx, wt_path) in &wts {
        let family = family_from_wt_path(wt_path);
        let mfr = manufacturer_from_wt_path(wt_path);
        let entries = props::read_tagged(&startup, *idx, 4, &typer)
            .expect("decode WeaponTypeDefinition")
            .entries;
        let cooked_zoom = prop_f64(&entries, "ZoomedEndFOV").expect("ZoomedEndFOV present") as f32;
        let expected_base = AdsState::default_zoom_fov_for_manufacturer(family, Some(mfr));
        assert!(
            (cooked_zoom - expected_base).abs() < 1e-3,
            "{wt_path} cooked ZoomedEndFOV={cooked_zoom} != default_zoom_fov_for_manufacturer={expected_base}"
        );

        let family_sights = sights_by_family.get(&family).expect("family has sights");
        for sight_short in family_sights {
            let zoom_fov = zoom_fov_for_sight_and_manufacturer(family, Some(mfr), Some(sight_short));
            let mut ads = AdsState::new(family);
            ads.set_zoom_fov_deg(zoom_fov);
            ads.set_aiming(true);
            ads.step(0.25);

            let eff_90 = ads.effective_fov_deg(90.0);
            assert!(
                eff_90 < 90.0 && eff_90 > 5.0,
                "{wt_path} + {sight_short} (zoom={zoom_fov}) must strictly zoom IN from 90.0, got {eff_90}"
            );
            let sens = ads.fov_sensitivity_scale(90.0);
            assert!(
                sens < 1.0 && sens >= 0.05,
                "{wt_path} + {sight_short} sensitivity scale must narrow below 1.0, got {sens}"
            );
            pairs_checked += 1;
        }
    }
    assert!(
        pairs_checked >= 200,
        "expected full 33-type x compatible-sights matrix (>= 200 pairs), checked {pairs_checked}"
    );
}

#[test]
#[ignore = "requires local Borderlands 2 installation (Startup.upk + GD_Siren_Streaming_SF.upk)"]
fn real_install_siren_hands_all_33_reload_and_sight_clips() {
    let cooked = discover_bl2_cooked_dir();
    let startup = load_cooked_package(&cooked, "Startup.upk");
    let siren = load_cooked_package(&cooked, "GD_Siren_Streaming_SF.upk");

    let seqs = exports_of_class(&siren, "AnimSequence");
    let mut clips_by_set: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (idx, path) in &seqs {
        let Some((anim_set, _)) = path.rsplit_once('.') else {
            continue;
        };
        let Ok(tagged) = props::read_tagged(&siren, *idx, 4, &props::NoArrayTypes) else {
            continue;
        };
        if let Some(seq_name) = prop_text(&tagged.entries, "SequenceName") {
            clips_by_set
                .entry(anim_set.to_ascii_lowercase())
                .or_default()
                .insert(seq_name.to_string());
        }
    }

    let family_to_set = |family: WeaponFamily| -> &'static str {
        match family {
            WeaponFamily::Pistol => "anim_1st_person.1st_person_pistol",
            WeaponFamily::Smg => "anim_1st_person.1st_person_smg",
            WeaponFamily::Shotgun => "anim_1st_person.1st_person_shotgun",
            WeaponFamily::AssaultRifle => "anim_1st_person.1st_person_assaultrifle",
            WeaponFamily::SniperRifle => "anim_1st_person.1st_person_sniperrifle",
            WeaponFamily::Launcher => "anim_1st_person.1st_person_rocketlauncher",
            other => panic!("unexpected WeaponFamily: {other:?}"),
        }
    };

    // 1. All 6 weapon families have core idle/draw/sight/sprint clips.
    let required_core = ["Idle", "Draw", "Sight_Idle", "Sight_Walk_F", "Sprint"];
    for family in [
        WeaponFamily::Pistol,
        WeaponFamily::Smg,
        WeaponFamily::Shotgun,
        WeaponFamily::AssaultRifle,
        WeaponFamily::SniperRifle,
        WeaponFamily::Launcher,
    ] {
        let set_key = family_to_set(family);
        let clips = clips_by_set
            .get(set_key)
            .unwrap_or_else(|| panic!("missing 1st-person AnimSet {set_key} in GD_Siren_Streaming_SF.upk"));
        for clip in required_core {
            assert!(
                clips.contains(clip),
                "{set_key} missing required clip {clip:?}"
            );
        }
    }

    // 2. All 33 (WeaponFamily, Manufacturer) pairs from Startup.upk have their Reload_<Manufacturer> clip.
    let wts = exports_of_class(&startup, "WeaponTypeDefinition");
    assert_eq!(wts.len(), 33);
    for (_, wt_path) in &wts {
        let family = family_from_wt_path(wt_path);
        let mfr = manufacturer_from_wt_path(wt_path);
        let clip_name = if mfr == "Bandit" {
            "Reload_BanditMade".to_string()
        } else {
            format!("Reload_{mfr}")
        };
        let set_key = family_to_set(family);
        let clips = clips_by_set.get(set_key).expect("AnimSet present");
        assert!(
            clips.contains(&clip_name),
            "{set_key} missing reload clip {clip_name:?} for {wt_path}"
        );
    }
}
