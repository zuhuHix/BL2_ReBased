//! Wave 13 #4 synthetic E2E tests for:
//! - Dedicated combat VFX spawners in `ow_host::vfx`:
//!   `spawn_riot_shield_deflect_fx`, `spawn_tesla_arc_pulse_fx`, `spawn_mirv_split_burst_fx`,
//!   and `spawn_bouncing_betty_pulse_fx` (bounded caps, finite vertex emission, NaN/Inf/zero-normal/
//!   extreme-count guards, clean expiration).
//! - Non-weapon 3D ground gear descriptor parity in `ow_host::gear_visuals`:
//!   rarity tier preservation (Legendary / Pearlescent / Seraph / Effervescent never downgraded to
//!   `"Rare"`), and manufacturer/archetype/rarity-aware `ClassMod` and `Relic` defaults.
//!
//! AI-assisted (Antigravity / Gemini Helium). Synthetic fixtures only (`AGENTS.md` rule 9).

use ow_host::gear_visuals::{GearSlotKind, GearVisualSpec};
use ow_host::vfx::{
    MAX_BURST_RINGS, MAX_MUZZLE_FLASHES, MAX_SPARKS, MAX_TENDRILS, MAX_TRACERS, MAX_VFX_QUADS,
    VfxElement, VfxState, build_vfx_vertices,
};

fn assert_all_vertex_floats_finite(bytes: &[u8]) {
    assert_eq!(bytes.len() % 4, 0, "packed vertex buffer must be 4-byte aligned");
    for (idx, chunk) in bytes.chunks_exact(4).enumerate() {
        let val = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        assert!(val.is_finite(), "vertex float #{idx} must be finite, got {val}");
    }
}

fn assert_caps_respected(state: &VfxState) {
    let snap = state.budget_snapshot();
    assert!(snap.tracers <= MAX_TRACERS, "tracers exceeded cap: {}", snap.tracers);
    assert!(
        snap.muzzle_flashes <= MAX_MUZZLE_FLASHES,
        "muzzle_flashes exceeded cap: {}",
        snap.muzzle_flashes
    );
    assert!(snap.sparks <= MAX_SPARKS, "sparks exceeded cap: {}", snap.sparks);
    assert!(snap.tendrils <= MAX_TENDRILS, "tendrils exceeded cap: {}", snap.tendrils);
    assert!(
        snap.burst_rings <= MAX_BURST_RINGS,
        "burst_rings exceeded cap: {}",
        snap.burst_rings
    );
    assert_eq!(snap.max_vfx_quads, MAX_VFX_QUADS);
}

#[test]
fn wave13_riot_shield_deflect_emits_bounded_finite_sparks_and_ricochets() {
    let mut state = VfxState::with_preallocated_budgets();

    // Rejects NaN / Inf inputs.
    assert!(!state.spawn_riot_shield_deflect_fx([f32::NAN, 0.0, 0.0], [1.0, 0.0, 0.0]));
    assert!(!state.spawn_riot_shield_deflect_fx([0.0, f32::INFINITY, 0.0], [1.0, 0.0, 0.0]));
    assert!(!state.spawn_riot_shield_deflect_fx([0.0, 0.0, 0.0], [0.0, f32::NEG_INFINITY, 0.0]));
    assert!(state.is_empty());

    // Zero-length normal falls back cleanly instead of producing NaNs.
    assert!(state.spawn_riot_shield_deflect_fx([100.0, 200.0, 64.0], [0.0, 0.0, 0.0]));
    assert!(state.spawn_riot_shield_deflect_fx([120.0, 210.0, 72.0], [-1.0, 0.25, 0.1]));

    let snap = state.budget_snapshot();
    assert!(snap.sparks > 0, "riot shield deflect must emit metallic spark fan");
    assert!(snap.tracers >= 3, "riot shield deflect must emit glancing ricochet streaks");
    assert_caps_respected(&state);

    let (bytes, quads) =
        build_vfx_vertices([0.0, 0.0, 120.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], &state)
            .expect("build_vfx_vertices");
    assert!(quads > 0 && quads <= MAX_VFX_QUADS);
    assert_all_vertex_floats_finite(&bytes);

    state.step(1.0);
    assert!(state.is_empty(), "riot shield deflect VFX must expire cleanly");
}

#[test]
fn wave13_tesla_arc_pulse_emits_ring_arcs_and_guards_radius() {
    let mut state = VfxState::with_preallocated_budgets();

    assert!(!state.spawn_tesla_arc_pulse_fx([f32::NAN, 0.0, 0.0], 180.0));
    assert!(!state.spawn_tesla_arc_pulse_fx([0.0, 0.0, 0.0], 0.0));
    assert!(!state.spawn_tesla_arc_pulse_fx([0.0, 0.0, 0.0], -50.0));
    assert!(!state.spawn_tesla_arc_pulse_fx([0.0, 0.0, 0.0], f32::INFINITY));
    assert!(state.is_empty());

    assert!(state.spawn_tesla_arc_pulse_fx([250.0, -40.0, 32.0], 220.0));
    // Extreme positive finite radius clamps cleanly.
    assert!(state.spawn_tesla_arc_pulse_fx([260.0, -30.0, 32.0], 50_000.0));

    let snap = state.budget_snapshot();
    assert!(snap.burst_rings >= 2, "tesla pulse must emit expanding shock rings");
    assert!(snap.tendrils >= 6, "tesla pulse must emit crackling electric arcs");
    assert!(snap.sparks > 0, "tesla pulse must emit shock sparks");
    assert_caps_respected(&state);

    let (bytes, quads) =
        build_vfx_vertices([0.0, 0.0, 200.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], &state)
            .expect("build_vfx_vertices");
    assert!(quads > 0 && quads <= MAX_VFX_QUADS);
    assert_all_vertex_floats_finite(&bytes);

    state.step(1.0);
    assert!(state.is_empty(), "tesla pulse VFX must expire cleanly");
}

#[test]
fn wave13_mirv_split_burst_clamps_extreme_child_count_and_guards_inputs() {
    let mut state = VfxState::with_preallocated_budgets();

    assert!(!state.spawn_mirv_split_burst_fx([f32::NAN, 0.0, 10.0], 6));
    assert!(!state.spawn_mirv_split_burst_fx([0.0, 0.0, f32::INFINITY], 6));
    assert!(!state.spawn_mirv_split_burst_fx([0.0, 0.0, 10.0], 0));
    assert!(state.is_empty());

    assert!(state.spawn_mirv_split_burst_fx([0.0, 0.0, 180.0], 6));
    let after_six = state.budget_snapshot();
    assert_eq!(after_six.muzzle_flashes, 1);
    assert_eq!(after_six.burst_rings, 1);
    assert_eq!(after_six.tracers, 6);
    assert_eq!(after_six.sparks, 6);

    // Extreme child count clamps to 16 per burst without panicking or exceeding caps.
    assert!(state.spawn_mirv_split_burst_fx([40.0, 10.0, 190.0], usize::MAX));
    let after_extreme = state.budget_snapshot();
    assert_eq!(after_extreme.tracers, 6 + 16);
    assert_eq!(after_extreme.sparks, 6 + 16);
    assert_caps_respected(&state);

    let (bytes, quads) =
        build_vfx_vertices([-200.0, 0.0, 220.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], &state)
            .expect("build_vfx_vertices");
    assert!(quads > 0 && quads <= MAX_VFX_QUADS);
    assert_all_vertex_floats_finite(&bytes);

    state.step(1.0);
    assert!(state.is_empty(), "mirv split VFX must expire cleanly");
}

#[test]
fn wave13_bouncing_betty_pulse_emits_360_ring_across_elements_and_guards_inputs() {
    let mut state = VfxState::with_preallocated_budgets();

    assert!(!state.spawn_bouncing_betty_pulse_fx([f32::NAN, 0.0, 0.0], 0.0, VfxElement::Fire));
    assert!(!state.spawn_bouncing_betty_pulse_fx([0.0, 0.0, 0.0], f32::NAN, VfxElement::Shock));
    assert!(
        !state.spawn_bouncing_betty_pulse_fx([0.0, 0.0, 0.0], f32::INFINITY, VfxElement::Kinetic)
    );
    assert!(state.is_empty());

    let elements = [
        VfxElement::Kinetic,
        VfxElement::Fire,
        VfxElement::Shock,
        VfxElement::Corrosive,
        VfxElement::Explosive,
        VfxElement::Slag,
    ];
    for (idx, elem) in elements.iter().copied().enumerate() {
        let yaw = (idx as f32) * 0.65;
        assert!(state.spawn_bouncing_betty_pulse_fx([idx as f32 * 50.0, 0.0, 24.0], yaw, elem));
    }

    let snap = state.budget_snapshot();
    assert_eq!(snap.burst_rings, elements.len());
    assert_eq!(snap.tracers, elements.len() * 6);
    assert_eq!(snap.sparks, elements.len() * 6);
    assert!(snap.tendrils >= 6, "shock bouncing betty pulse must emit shock arcs");
    assert_caps_respected(&state);

    let (bytes, quads) =
        build_vfx_vertices([120.0, -300.0, 240.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], &state)
            .expect("build_vfx_vertices");
    assert!(quads > 0 && quads <= MAX_VFX_QUADS);
    assert_all_vertex_floats_finite(&bytes);

    state.step(1.0);
    assert!(state.is_empty(), "bouncing betty pulse VFX must expire cleanly");
}

#[test]
fn wave13_vfx_storm_never_exceeds_hard_caps() {
    let mut state = VfxState::with_preallocated_budgets();
    for i in 0..200usize {
        let x = (i as f32) * 7.5;
        assert!(state.spawn_riot_shield_deflect_fx([x, 0.0, 50.0], [-1.0, 0.2, 0.0]));
        assert!(state.spawn_tesla_arc_pulse_fx([x, 40.0, 30.0], 200.0));
        assert!(state.spawn_mirv_split_burst_fx([x, 80.0, 150.0], usize::MAX));
        assert!(state.spawn_bouncing_betty_pulse_fx([x, 120.0, 20.0], i as f32 * 0.4, VfxElement::Shock));
        assert_caps_respected(&state);
    }

    let (bytes, quads) =
        build_vfx_vertices([500.0, -400.0, 300.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], &state)
            .expect("build_vfx_vertices");
    assert!(quads <= MAX_VFX_QUADS, "quads {quads} exceeded MAX_VFX_QUADS {MAX_VFX_QUADS}");
    assert_all_vertex_floats_finite(&bytes);
}

#[test]
fn wave13_gear_visuals_preserve_legendary_pearlescent_seraph_effervescent_tiers() {
    let expected = [
        ("Common", "Common"),
        ("White", "Common"),
        ("Uncommon", "Uncommon"),
        ("Green", "Uncommon"),
        ("Rare", "Rare"),
        ("Blue", "Rare"),
        ("VeryRare", "VeryRare"),
        ("Epic", "VeryRare"),
        ("Purple", "VeryRare"),
        ("RARITY_LEGENDARY", "Legendary"),
        ("Legendary", "Legendary"),
        ("Orange", "Legendary"),
        ("LegendaryPlus", "Legendary"),
        ("Pearlescent", "Pearlescent"),
        ("Pearl", "Pearlescent"),
        ("Cyan", "Pearlescent"),
        ("Seraph", "Seraph"),
        ("Pink", "Seraph"),
        ("Effervescent", "Effervescent"),
        ("Rainbow", "Effervescent"),
    ];

    for kind in GearSlotKind::ALL {
        for (input_rarity, expected_suffix) in expected {
            let spec = GearVisualSpec::default_for_gear(kind, "Hyperion", input_rarity);
            assert!(spec.has_3d_asset(), "{kind:?} {input_rarity} must have 3D asset");
            assert!(
                spec.fallback_material_path().is_some(),
                "{kind:?} {input_rarity} must retain safe fallback material path"
            );
            let mat = spec
                .material_path
                .as_deref()
                .expect("material_path must be set");
            assert!(
                mat.ends_with(expected_suffix),
                "expected {kind:?} rarity {input_rarity:?} to end with {expected_suffix:?}, got {mat:?}"
            );
            if matches!(
                expected_suffix,
                "Legendary" | "Pearlescent" | "Seraph" | "Effervescent"
            ) {
                assert!(
                    !mat.ends_with("Rare"),
                    "{kind:?} {input_rarity} must NOT downgrade to Rare: {mat:?}"
                );
            }
        }
    }
}

#[test]
fn wave13_class_mod_and_relic_defaults_are_manufacturer_and_rarity_aware() {
    let starter_com = GearVisualSpec::starter_siren_class_mod();
    let starter_relic = GearVisualSpec::starter_proficiency_relic();

    let dahl_leg_com = GearVisualSpec::default_for_gear(GearSlotKind::ClassMod, "Dahl", "Legendary");
    let bandit_pearl_com =
        GearVisualSpec::default_for_gear(GearSlotKind::ClassMod, "Bandit", "Pearlescent");
    let maliwan_seraph_com =
        GearVisualSpec::default_for_gear(GearSlotKind::ClassMod, "Maliwan", "Seraph");

    assert_ne!(dahl_leg_com, starter_com);
    assert_ne!(bandit_pearl_com, starter_com);
    assert_ne!(maliwan_seraph_com, starter_com);
    assert_ne!(dahl_leg_com, bandit_pearl_com);
    assert_ne!(dahl_leg_com.skeletal_mesh_path, bandit_pearl_com.skeletal_mesh_path);
    assert!(dahl_leg_com
        .material_path
        .as_deref()
        .is_some_and(|m| m.contains("Dahl") && m.ends_with("Legendary")));
    assert!(bandit_pearl_com
        .material_path
        .as_deref()
        .is_some_and(|m| m.contains("Bandit") && m.ends_with("Pearlescent")));
    assert!(maliwan_seraph_com
        .material_path
        .as_deref()
        .is_some_and(|m| m.contains("Maliwan") && m.ends_with("Seraph")));

    let maliwan_leg_relic =
        GearVisualSpec::default_for_gear(GearSlotKind::Relic, "Maliwan", "Legendary");
    let pangolin_seraph_relic =
        GearVisualSpec::default_for_gear(GearSlotKind::Relic, "Pangolin", "Seraph");
    let torgue_eff_relic =
        GearVisualSpec::default_for_gear(GearSlotKind::Relic, "Torgue", "Effervescent");

    assert_ne!(maliwan_leg_relic, starter_relic);
    assert_ne!(pangolin_seraph_relic, starter_relic);
    assert_ne!(torgue_eff_relic, starter_relic);
    assert_ne!(maliwan_leg_relic.gestalt_fragments, pangolin_seraph_relic.gestalt_fragments);
    assert!(maliwan_leg_relic
        .material_path
        .as_deref()
        .is_some_and(|m| m.contains("Maliwan") && m.ends_with("Legendary")));
    assert!(pangolin_seraph_relic
        .material_path
        .as_deref()
        .is_some_and(|m| m.contains("Pangolin") && m.ends_with("Seraph")));
    assert!(torgue_eff_relic
        .material_path
        .as_deref()
        .is_some_and(|m| m.contains("Torgue") && m.ends_with("Effervescent")));
}
