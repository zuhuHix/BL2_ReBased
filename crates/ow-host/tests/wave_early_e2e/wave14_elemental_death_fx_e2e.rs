//! Wave 14 #4 E2E tests: Enemy Elemental Death FX spawners (`vfx.rs`) and bounded `Send`
//! dissolve / hit-reaction descriptors (`story_actors.rs`).
//!
//! All synthetic coordinates, timings, and particle counts are invented test values (AGENTS.md
//! rule 9) covering **UNVERIFIED** clean-room host visuals.
//!
//! AI-assisted (Antigravity / Gemini Helium).

use ow_host::story_actors::{ElementalDeathDissolveState, EnemyHitReactionFlash};
use ow_host::vfx::{
    ElementalDeathKind, MAX_BURST_RINGS, MAX_COMBAT_ALPHA_PARTICLES, MAX_MUZZLE_FLASHES,
    MAX_SPARKS, MAX_TENDRILS, VfxElement, VfxPool,
};

const ALL_DEATH_KINDS: [ElementalDeathKind; 5] = [
    ElementalDeathKind::IncendiaryAsh,
    ElementalDeathKind::ShockElectrocute,
    ElementalDeathKind::CorrosiveMelt,
    ElementalDeathKind::SlagShatter,
    ElementalDeathKind::ExplosiveGib,
];

const _: () = {
    fn assert_send<T: Send>() {}
    let _ = assert_send::<ElementalDeathKind>;
    let _ = assert_send::<ElementalDeathDissolveState>;
    let _ = assert_send::<EnemyHitReactionFlash>;
};

#[test]
fn all_elemental_death_kinds_spawn_bounded_distinct_bursts() {
    let origin = [120.0, -45.0, 32.0];
    for kind in ALL_DEATH_KINDS {
        let mut pool = VfxPool::with_preallocated_budgets();
        assert!(pool.spawn_elemental_death_fx(origin, kind, 1.0));
        let snap = pool.budget_snapshot();
        assert!(snap.burst_rings >= 1, "{kind:?} should emit a burst ring");
        assert!(snap.burst_rings <= MAX_BURST_RINGS);
        assert!(snap.sparks <= MAX_SPARKS);
        assert!(snap.tendrils <= MAX_TENDRILS);
        assert!(snap.muzzle_flashes <= MAX_MUZZLE_FLASHES);
        assert!(snap.combat_alpha_particles <= MAX_COMBAT_ALPHA_PARTICLES);

        match kind {
            ElementalDeathKind::IncendiaryAsh => {
                assert!(snap.sparks >= 10);
                assert!(snap.combat_alpha_particles >= 8);
                assert_eq!(kind.to_vfx_element(), VfxElement::Fire);
            }
            ElementalDeathKind::ShockElectrocute => {
                assert!(snap.tendrils >= 6);
                assert!(snap.sparks >= 8);
                assert_eq!(kind.to_vfx_element(), VfxElement::Shock);
            }
            ElementalDeathKind::CorrosiveMelt => {
                assert!(snap.combat_alpha_particles >= 16);
                assert_eq!(kind.to_vfx_element(), VfxElement::Corrosive);
            }
            ElementalDeathKind::SlagShatter => {
                assert!(snap.sparks >= 18);
                assert!(snap.combat_alpha_particles >= 6);
                assert_eq!(kind.to_vfx_element(), VfxElement::Slag);
            }
            ElementalDeathKind::ExplosiveGib => {
                assert!(snap.muzzle_flashes >= 1);
                assert!(snap.sparks >= 10);
                assert!(snap.combat_alpha_particles >= 8);
                assert_eq!(kind.to_vfx_element(), VfxElement::Explosive);
            }
        }
    }
}

#[test]
fn elemental_death_fx_rejects_non_finite_and_invalid_scale_and_respects_caps() {
    let mut pool = VfxPool::new();
    assert!(!pool.spawn_elemental_death_fx([f32::NAN, 0.0, 0.0], ElementalDeathKind::IncendiaryAsh, 1.0));
    assert!(!pool.spawn_elemental_death_fx([0.0, f32::INFINITY, 0.0], ElementalDeathKind::ShockElectrocute, 1.0));
    assert!(!pool.spawn_elemental_death_fx([0.0, 0.0, 0.0], ElementalDeathKind::CorrosiveMelt, 0.0));
    assert!(!pool.spawn_elemental_death_fx([0.0, 0.0, 0.0], ElementalDeathKind::SlagShatter, -1.5));
    assert!(!pool.spawn_elemental_death_fx([0.0, 0.0, 0.0], ElementalDeathKind::ExplosiveGib, f32::NAN));
    let empty = pool.budget_snapshot();
    assert_eq!(empty.sparks, 0);
    assert_eq!(empty.burst_rings, 0);
    assert_eq!(empty.tendrils, 0);
    assert_eq!(empty.combat_alpha_particles, 0);

    // Spamming deaths across all elements must stay strictly inside every pool cap.
    for i in 0..80usize {
        let kind = ALL_DEATH_KINDS[i % ALL_DEATH_KINDS.len()];
        assert!(pool.spawn_elemental_death_fx([i as f32, 0.0, 10.0], kind, 50.0));
    }
    let snap = pool.budget_snapshot();
    assert!(snap.sparks <= MAX_SPARKS);
    assert!(snap.burst_rings <= MAX_BURST_RINGS);
    assert!(snap.tendrils <= MAX_TENDRILS);
    assert!(snap.muzzle_flashes <= MAX_MUZZLE_FLASHES);
    assert!(snap.combat_alpha_particles <= MAX_COMBAT_ALPHA_PARTICLES);
}

#[test]
fn elemental_death_dissolve_progresses_and_fades_smoothly() {
    for kind in ALL_DEATH_KINDS {
        let dur = kind.dissolve_duration_sec();
        assert!((1.1..=1.6).contains(&dur), "{kind:?} duration {dur} out of 1.1..=1.6 s");

        let mut d = ElementalDeathDissolveState::new(kind);
        assert_eq!(d.progress, 0.0);
        assert_eq!(d.fade_alpha, 1.0);
        assert!(!d.is_complete());

        // Non-finite / non-positive steps are ignored.
        assert!(!d.advance(f32::NAN));
        assert!(!d.advance(-0.5));
        assert_eq!(d.progress, 0.0);

        // At ~30% progress, mesh is still solid and emissive rim is glowing.
        assert!(!d.advance(dur * 0.30));
        assert!(d.rim_intensity > 0.5);
        assert_eq!(d.fade_alpha, 1.0);

        // At ~75% progress, mesh is fading out smoothly.
        assert!(!d.advance(dur * 0.45));
        assert!(d.fade_alpha > 0.0 && d.fade_alpha < 1.0);

        // Past full duration, dissolve completes cleanly at progress 1.0 / alpha 0.0.
        assert!(d.advance(dur * 0.50));
        assert!(d.is_complete());
        assert_eq!(d.progress, 1.0);
        assert_eq!(d.fade_alpha, 0.0);
        let (rim, alpha) = d.to_dissolve_uniforms();
        assert_eq!(alpha, 0.0);
        assert_eq!(rim[3], 0.0);
    }
}

#[test]
fn enemy_hit_reaction_flash_handles_normal_crit_and_bad_input() {
    let mut idle = EnemyHitReactionFlash::idle();
    assert!(!idle.is_active());
    assert_eq!(idle.flinch_offset(), [0.0, 0.0, 0.0]);
    assert_eq!(idle.emissive_boost_rgb(), [0.0, 0.0, 0.0]);
    idle.advance(0.1);
    assert!(!idle.is_active());

    let mut normal = EnemyHitReactionFlash::trigger([3.0, 4.0, 0.0], false, None);
    assert!(normal.is_active());
    assert!(!normal.crit_stagger);
    assert!((normal.flinch_dir_local[0] - 0.6).abs() < 1e-4);
    assert!((normal.flinch_dir_local[1] - 0.8).abs() < 1e-4);

    let mut crit = EnemyHitReactionFlash::trigger([0.0, 0.0, f32::NAN], true, None);
    assert!(crit.is_active());
    assert!(crit.crit_stagger);
    assert_eq!(crit.flinch_dir_local, [0.0, 0.0, 0.0]);
    assert!(crit.flinch_magnitude > normal.flinch_magnitude);
    assert!(crit.decay_per_sec < normal.decay_per_sec);

    normal.advance(0.5);
    assert!(!normal.is_active());
    assert_eq!(normal.flinch_offset(), [0.0, 0.0, 0.0]);

    crit.advance(0.2);
    assert!(crit.is_active());
    crit.advance(0.5);
    assert!(!crit.is_active());
    assert!(!crit.crit_stagger);
}
