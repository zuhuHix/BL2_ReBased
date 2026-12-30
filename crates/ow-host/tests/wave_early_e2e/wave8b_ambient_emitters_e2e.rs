//! Wave 8B #5 E2E tests for cooked world `Emitter` template coverage in `ow_host::ambient_vfx`.
//!
//! AI-assisted (Antigravity / Gemini Helium).
//!
//! Verifies:
//! 1. All targeted cooked templates across `Menumap.upk`, `Glacial_Dynamic.upk`, and
//!    `Sanctuary_FX.upk` classify cleanly (never returning `None`).
//! 2. `EXCLUDED_TOKENS` (explosions, gore, liftoff, combat bursts, debris) and `Part_WaterDripFlow`
//!    remain strictly rejected.
//! 3. Stepping over several seconds produces finite, non-zero, bounded quads strictly
//!    `<= MAX_AMBIENT_QUADS`, with NaN / Inf / negative `dt` safety and `MAX_AMBIENT_STEP_DT_S`
//!    preserved at `0.25`.
//! 4. Optional `#[ignore = "requires local BL2 install"]` test checks real cooked emitter
//!    classification coverage inside `Menumap.upk`, `Glacial_Dynamic.upk`, and `Sanctuary_FX.upk`.

use std::path::PathBuf;

use ow_core::units::Rotator;
use ow_host::ambient_vfx::{
    classify_emitter_template, AmbientEmitter, AmbientEmitterKind, AmbientVfxState,
    MAX_AMBIENT_QUADS, MAX_AMBIENT_STEP_DT_S,
};
use ow_object::prefix::PropertyPrefix;
use ow_package::package::Package;
use ow_package::props::{self, NoArrayTypes, PropValue};

const TARGET_COOKED_TEMPLATES: &[(&str, AmbientEmitterKind)] = &[
    // Menumap.upk
    (
        "FX_ENV_Water.Particles.Part_WaterfallBaseSplashesNoSmoke",
        AmbientEmitterKind::WaterfallMist,
    ),
    (
        "FX_ENV_Water.Particles.Part_Water_Jump_Splash",
        AmbientEmitterKind::WaterfallMist,
    ),
    (
        "FX_ENV_Water.Particles.Part_WaterfallTall",
        AmbientEmitterKind::WaterfallMist,
    ),
    (
        "FX_ENV_Animals.Particles.Part_Distant_Rakks_SubUVLess",
        AmbientEmitterKind::DistantRakks,
    ),
    (
        "FX_ENV_Animals.Particles.Part_InsectsGlowBugs",
        AmbientEmitterKind::AmbientInsects,
    ),
    // Glacial_Dynamic.upk
    (
        "FX_ENV_Hyperion.Particles.Part_Welcome",
        AmbientEmitterKind::HologramBeam,
    ),
    (
        "FX_ENV_Hyperion.Particles.Part_HyperionAccessScan",
        AmbientEmitterKind::HologramBeam,
    ),
    (
        "FX_ENE_Loader.Particles.Part_Loader_EyeGlow",
        AmbientEmitterKind::HologramBeam,
    ),
    // Sanctuary_FX.upk
    (
        "FX_ENV_Animals.Particles.Part_Insects01_Flying",
        AmbientEmitterKind::AmbientInsects,
    ),
    (
        "FX_ENV_Trash.Particles.Blowing_Trash_Orbit_Part",
        AmbientEmitterKind::BlowingTrash,
    ),
];

fn synthetic_emitter(
    name: &str,
    template: &str,
    location: [f32; 3],
    kind: AmbientEmitterKind,
    seed: u32,
) -> AmbientEmitter {
    AmbientEmitter {
        level: "Wave8BTest".into(),
        path: format!("TheWorld.PersistentLevel.{name}"),
        template: template.into(),
        kind,
        location,
        rotation: Rotator::default(),
        scale: 1.0,
        seed,
    }
}

#[test]
fn wave8b_cooked_templates_classify_cleanly() {
    for &(template, expected_kind) in TARGET_COOKED_TEMPLATES {
        let actual = classify_emitter_template(template);
        assert_eq!(
            actual,
            Some(expected_kind),
            "template {template} classified as {actual:?}, expected {expected_kind:?}"
        );
    }

    // Verify case-insensitive matching on bare names too.
    assert_eq!(
        classify_emitter_template("part_waterfalltall"),
        Some(AmbientEmitterKind::WaterfallMist)
    );
    assert_eq!(
        classify_emitter_template("PART_DISTANT_RAKKS_SUBUVLESS"),
        Some(AmbientEmitterKind::DistantRakks)
    );
    assert_eq!(
        classify_emitter_template("part_insectsglowbugs"),
        Some(AmbientEmitterKind::AmbientInsects)
    );
    assert_eq!(
        classify_emitter_template("part_insects01_flying"),
        Some(AmbientEmitterKind::AmbientInsects)
    );
    assert_eq!(
        classify_emitter_template("BLOWING_TRASH_ORBIT_PART"),
        Some(AmbientEmitterKind::BlowingTrash)
    );
}

#[test]
fn wave8b_excluded_tokens_remain_strictly_rejected() {
    const REJECTED: &[&str] = &[
        "FX_ENV_InteractiveObjects.Particles.Explosions.Part_Explosion_Large",
        "FX_GOR_Particles.Particles.Blood.Part_Blood_Spray",
        "FX_GOR_Particles.Particles.Blood.Part_Gib_Explosion",
        "FX_ENV_Dust.Particles.Dynamic.Part_Impact_Large",
        "FX_WEP_Muzzle.Particles.Part_MuzzleFlash_Pistol",
        "FX_ENV_Sanctuary.Particles.Part_Sanctuary_Liftoff_Debris",
        "FX_ENV_Story.Particles.Part_Moonshot_Impact",
        "FX_PC_Siren.Particles.Part_Phasewalk_Blast",
        "FX_PC_Siren.Particles.Part_Phase_Blast",
        "FX_PC_Siren.Particles.Part_PhaseOutter",
        "FX_ENV_Combat.Particles.Part_Shockwave_Ring",
        "FX_ENV_Cave.Particles.Part_FallingRocks",
        "FX_ENV_Cave.Particles.Part_Falling_Chunks",
        "FX_ENV_Sky.Particles.Part_Sky_Fire",
        "FX_ENV_Sky.Particles.Part_Skybox_Fire",
        "FX_WEP_Shield.Particles.Part_Shield_Hit",
        "FX_ENV_Ground.Particles.Part_DirtKickup",
        "FX_ENV_Trash.Particles.Blowing_Debris_Orbit_Part",
        "FX_WEP_Fire.Particles.Part_Flamethrower_Loop",
        "FX_WEP_Fire.Particles.Part_Muzzle_Flame",
        "FX_WEP_Proj.Particles.Part_Projectile_Trail",
        "FX_WEP_Elemental.Particles.Part_Fire_DoT",
        // Guard against matching unrelated water-drip template from existing unit test.
        "FX_ENV_Water.Particles.Part_WaterDripFlow",
    ];
    for tpl in REJECTED {
        assert_eq!(
            classify_emitter_template(tpl),
            None,
            "excluded template {tpl} must remain rejected"
        );
    }
}

#[test]
fn wave8b_step_contract_and_quad_bounds_over_several_seconds() {
    assert!((MAX_AMBIENT_STEP_DT_S - 0.25).abs() < f32::EPSILON);

    let emitters: Vec<AmbientEmitter> = TARGET_COOKED_TEMPLATES
        .iter()
        .enumerate()
        .map(|(i, &(tpl, kind))| {
            let x = 280.0 + (i as f32) * 35.0;
            let y = ((i % 3) as f32 - 1.0) * 60.0;
            let z = 20.0 + (i % 4) as f32 * 12.0;
            synthetic_emitter(
                &format!("Emitter_W8B_{i}"),
                tpl,
                [x, y, z],
                kind,
                0x8B00_0001_u32.wrapping_add(i as u32 * 97),
            )
        })
        .collect();

    let mut state = AmbientVfxState::from_emitters(emitters, false);
    assert_eq!(state.counts().active_emitters(), TARGET_COOKED_TEMPLATES.len());

    // Summary includes new category counts cleanly.
    let summary = state.summary();
    assert!(summary.contains("3 waterfall"), "summary missing waterfall: {summary}");
    assert!(summary.contains("1 rakks"), "summary missing rakks: {summary}");
    assert!(summary.contains("2 insects"), "summary missing insects: {summary}");
    assert!(summary.contains("1 trash"), "summary missing trash: {summary}");

    // NaN / Inf / negative / zero dt must be ignored without corrupting state.
    let elapsed_before = state.elapsed();
    for bad_dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0, -0.01, 0.0] {
        state.step(bad_dt);
    }
    assert_eq!(state.elapsed(), elapsed_before);

    // dt larger than MAX_AMBIENT_STEP_DT_S must be clamped to 0.25 s.
    state.step(10.0);
    assert!(
        (state.elapsed() - MAX_AMBIENT_STEP_DT_S).abs() < 1e-6,
        "elapsed {} did not clamp to {}",
        state.elapsed(),
        MAX_AMBIENT_STEP_DT_S
    );

    let cam = [0.0_f32, 0.0, 60.0];
    let mut alpha = Vec::with_capacity(MAX_AMBIENT_QUADS);
    let mut additive = Vec::with_capacity(MAX_AMBIENT_QUADS);

    // Step across 6 seconds at 0.20 s increments and verify every emitted quad is valid and bounded.
    for tick in 0..30 {
        state.step(0.20);
        state.collect_quads_into(cam, &mut alpha, &mut additive);
        let total = alpha.len() + additive.len();
        assert!(
            total > 0 && total <= MAX_AMBIENT_QUADS,
            "tick {tick}: total quads {total} out of bounds (1..={MAX_AMBIENT_QUADS})"
        );
        assert!(!alpha.is_empty(), "tick {tick}: expected alpha quads (waterfall/rakks/trash/insects)");
        assert!(!additive.is_empty(), "tick {tick}: expected additive quads (glowbugs/welcome/scanner/eyeglow)");

        for q in alpha.iter().chain(additive.iter()) {
            assert!(q.position.iter().all(|v| v.is_finite()));
            assert!(q.half_size.is_finite() && q.half_size > 0.0);
            assert!(q.roll_rad.is_finite());
            assert!(q.color.iter().all(|v| v.is_finite() && *v >= 0.0));
            assert!(q.color[3] <= 1.0);
            assert!(q.dist_sq.is_finite() && q.dist_sq >= 0.0);
        }
    }
}

#[test]
fn wave8b_each_individual_template_emits_finite_nonzero_quads() {
    let cam = [0.0_f32, 0.0, 50.0];
    for (i, &(tpl, kind)) in TARGET_COOKED_TEMPLATES.iter().enumerate() {
        let em = synthetic_emitter(
            &format!("Single_{i}"),
            tpl,
            [320.0, 0.0, 40.0],
            kind,
            0xBEEF_0001_u32.wrapping_add(i as u32),
        );
        let mut state = AmbientVfxState::from_emitters(vec![em], false);
        state.step(0.25);
        state.step(0.25);
        let (alpha, additive) = state.collect_quads(cam);
        let total = alpha.len() + additive.len();
        assert!(
            total > 0 && total <= MAX_AMBIENT_QUADS,
            "template {tpl} emitted {total} quads (expected non-zero <= {MAX_AMBIENT_QUADS})"
        );
    }
}

fn find_cooked_dir() -> Option<PathBuf> {
    for env_key in ["BL2_GAME_DIR", "OW_GAME_DIR", "OW_BL2_ROOT", "BL2_DIR"] {
        if let Some(val) = std::env::var_os(env_key) {
            let p = PathBuf::from(val);
            let cooked = p.join("WillowGame").join("CookedPCConsole");
            if cooked.is_dir() {
                return Some(cooked);
            }
            if p.is_dir() {
                return Some(p);
            }
        }
    }
    if let Some(env_dir) = std::env::var_os("BL2_COOKED") {
        let p = PathBuf::from(env_dir);
        if p.is_dir() {
            return Some(p);
        }
    }
    for candidate in [
        r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
        r"D:\SteamLibrary\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
        r"E:\SteamLibrary\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
    ] {
        let p = PathBuf::from(candidate);
        if p.is_dir() {
            return Some(p);
        }
    }
    None
}

fn scan_upk_emitter_coverage(pkg: &Package, upk_name: &str) -> (usize, usize, Vec<String>) {
    let export_count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);
    let mut total = 0usize;
    let mut classified = 0usize;
    let mut missing = Vec::new();

    for index in 1..=export_count {
        let Ok(entry) = pkg.object(index) else {
            continue;
        };
        if entry.class == 0 {
            continue;
        }
        let Ok(class_path) = pkg.path_of(entry.class) else {
            continue;
        };
        if class_path != "Engine.Emitter" {
            continue;
        }
        let Ok(actor_path) = pkg.path_of(index) else {
            continue;
        };
        if !actor_path.starts_with("TheWorld.PersistentLevel.") {
            continue;
        }
        let Ok(actor_tagged) =
            props::read_tagged(pkg, index, PropertyPrefix::PlacedActor.bytes(), &NoArrayTypes)
        else {
            continue;
        };
        let comp_ref = actor_tagged
            .entries
            .iter()
            .find(|e| e.name == "ParticleSystemComponent")
            .and_then(|e| match e.value {
                PropValue::Object(r) if r > 0 => Some(r),
                _ => None,
            })
            .or_else(|| {
                (1..=export_count).find(|&i| {
                    pkg.object(i).is_ok_and(|e| {
                        e.outer == index
                            && e.class != 0
                            && pkg
                                .path_of(e.class)
                                .ok()
                                .is_some_and(|c| c.ends_with("ParticleSystemComponent"))
                    })
                })
            });
        let Some(comp_ref) = comp_ref else {
            continue;
        };
        let Ok(comp_tagged) =
            props::read_tagged(pkg, comp_ref, PropertyPrefix::Component.bytes(), &NoArrayTypes)
        else {
            continue;
        };
        let Some(tpl_ref) = comp_tagged
            .entries
            .iter()
            .find(|e| e.name == "Template")
            .and_then(|e| match e.value {
                PropValue::Object(r) if r != 0 => Some(r),
                _ => None,
            })
        else {
            continue;
        };
        let Ok(tpl_path) = pkg.path_of(tpl_ref) else {
            continue;
        };
        total += 1;
        if classify_emitter_template(&tpl_path).is_some() {
            classified += 1;
        } else {
            missing.push(format!("{upk_name}: {tpl_path}"));
        }
    }

    (total, classified, missing)
}

#[test]
#[ignore = "requires local BL2 install"]
fn wave8b_real_upk_emitter_classification_coverage() {
    let Some(cooked_dir) = find_cooked_dir() else {
        panic!("local BL2 CookedPCConsole directory not found");
    };

    let targets = [
        ("Menumap.upk", 20usize),
        ("Glacial_Dynamic.upk", 5usize),
        ("Sanctuary_FX.upk", 4usize),
    ];

    for (upk_name, min_expected_classified) in targets {
        let upk_path = ow_core::install::resolve(&cooked_dir, upk_name)
            .expect("resolve upk")
            .unwrap_or_else(|| panic!("{upk_name} missing under {}", cooked_dir.display()));
        let pkg = Package::load(&upk_path).expect("load upk");
        let (total, classified, missing) = scan_upk_emitter_coverage(&pkg, upk_name);
        eprintln!(
            "wave8b census {upk_name}: classified {classified}/{total} placed Engine.Emitter actors (remaining unclassified: {})",
            missing.len()
        );
        for m in missing.iter().take(12) {
            eprintln!("  unclassified: {m}");
        }
        assert!(
            classified >= min_expected_classified,
            "{upk_name}: classified {classified}/{total}, expected >= {min_expected_classified}"
        );
    }
}
