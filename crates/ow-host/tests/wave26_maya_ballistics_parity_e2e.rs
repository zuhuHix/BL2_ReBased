//! Wave 26 #2 E2E test suite: Maya mid/capstone combat skill effects (`Chain Reaction`,
//! `Blight Phoenix`, `Kinetic Reflection`, `Life Tap`, `Reaper`) across Class Mod boosted ranks
//! `0..=11`, single-hop ballistic ricochet redirect, elemental splash bounds, and weapon firing
//! telemetry integration.
//!
//! AI-assisted (Antigravity / remote zuhuPC worker).
//!
//! All tests use synthetic fixtures only (`AGENTS.md` rule 9). All new curves remain `UNVERIFIED`
//! in the running game until confirmed against `Borderlands2.exe`.

use ow_core::ParityMode;
use ow_core::rand::GameRng;
use ow_core::units::Rotator;
use ow_host::movement::collide::CollisionWorld;
use ow_host::projectiles::{
    EXPLOSIVE_FALLOFF, MAX_PROJECTILE_SPEED_UU_S, MAX_RICOCHET_HOPS,
    RICOCHET_REFLECTION_SPEED_SCALE, RicochetRedirect, clamp_elemental_splash_damage,
    compute_ricochet_redirect, select_ricochet_redirect_excluding_victim,
};
use ow_host::skill_effects::{
    BLIGHT_PHOENIX_MELEE_SCALE_PER_RANK, BLIGHT_PHOENIX_RADIUS_UU, BLIGHT_PHOENIX_STATUS_CHANCE,
    BLIGHT_PHOENIX_TICK_INTERVAL_SEC, BULLET_REFLECTION_RADIUS_UU, BULLET_REFLECTION_SPEED_SCALE,
    BlightPhoenixAuraState, CHAIN_REACTION_MAX_HOPS, CHAIN_REACTION_MAX_RICOCHET_CHANCE,
    ChainReactionRoll, KINETIC_REFLECTION_DEFLECT_PER_RANK, KINETIC_REFLECTION_DR_PER_RANK,
    KINETIC_REFLECTION_MAX_DEFLECT_MULT, KineticReflectionState, LIFE_TAP_LIFESTEAL_PER_RANK,
    LifeTapHealCalc, LiveMayaSkillModifiers, MAX_BOOSTED_SKILL_RANK, MAYA_KILL_SKILL_DURATION_SEC,
    MayaSkillId, REAPER_BONUS_PER_RANK, REAPER_MIN_TARGET_HEALTH_FRAC, ReaperDamageBonus,
    player_melee_damage,
};
use ow_host::weapon::{
    CombatShotMayaSummary, Gun, MayaBallisticShotFlags, PawnTarget, WeaponStats,
    build_maya_ballistic_flags, evaluate_combat_shot_with_maya_flags,
};
use ow_host::weapon_firing_data::{DamageElement, SplashSpec};
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::ObjRef;

fn alloc_synth_pawns(count: usize) -> Vec<ObjRef> {
    let mut space = ObjectSpace::new();
    let cls = space
        .classes
        .define("Test.Wave26Pawn", None, Vec::new())
        .expect("define synthetic pawn class");
    (0..count)
        .map(|i| {
            space
                .alloc(cls, &format!("SynthPawn{i}"), None, Origin::Runtime)
                .expect("alloc synthetic pawn")
        })
        .collect()
}

fn approx_eq(a: f32, b: f32, eps: f32) -> bool {
    (a - b).abs() <= eps
}

fn approx_eq_f64(a: f64, b: f64, eps: f64) -> bool {
    (a - b).abs() <= eps
}

#[test]
fn all_wave26_types_are_send_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<ChainReactionRoll>();
    assert_send_sync::<ReaperDamageBonus>();
    assert_send_sync::<BlightPhoenixAuraState>();
    assert_send_sync::<KineticReflectionState>();
    assert_send_sync::<LifeTapHealCalc>();
    assert_send_sync::<RicochetRedirect>();
    assert_send_sync::<MayaBallisticShotFlags>();
    assert_send_sync::<CombatShotMayaSummary>();
}

#[test]
fn chain_reaction_ranks_0_to_11_phaselock_gate_and_single_hop_cap() {
    assert_eq!(MAX_BOOSTED_SKILL_RANK, 11);
    assert_eq!(CHAIN_REACTION_MAX_HOPS, 1);
    assert!(approx_eq(CHAIN_REACTION_MAX_RICOCHET_CHANCE, 0.88, 1e-5));

    // Rank 0..=11 exact curve + Phaselock gating.
    for rank in 0u8..=11 {
        let off = ChainReactionRoll::evaluate(rank, false, 0, 0.0);
        assert_eq!(off.effective_rank, rank);
        assert_eq!(off.ricochet_chance, 0.0);
        assert!(!off.triggered);
        assert_eq!(off.next_hop_count(), 0);

        let expected = if rank == 0 {
            0.0
        } else {
            (f32::from(rank) * 0.08).min(0.88)
        };
        let on_chance = ChainReactionRoll::chance_for_rank(rank, true);
        assert!(approx_eq(on_chance, expected, 1e-5), "rank {rank}: {on_chance} vs {expected}");

        let roll_hit = ChainReactionRoll::evaluate(rank, true, 0, (expected - 0.01).max(0.0));
        if rank == 0 {
            assert!(!roll_hit.triggered);
            assert_eq!(roll_hit.next_hop_count(), 0);
        } else {
            assert!(roll_hit.triggered, "rank {rank} should trigger below {expected}");
            assert_eq!(roll_hit.next_hop_count(), 1);
        }

        let roll_miss = ChainReactionRoll::evaluate(rank, true, 0, expected);
        assert!(!roll_miss.triggered, "strict < boundary at rank {rank}");

        // Single-hop cap: once hops_used >= 1, a bullet can NEVER ricochet a second time.
        for hops in [1u8, 2, 5, u8::MAX] {
            let blocked = ChainReactionRoll::evaluate(rank, true, hops, 0.0);
            assert!(!blocked.triggered, "rank {rank} hops {hops} must be blocked");
            assert_eq!(blocked.next_hop_count(), 1);
        }
    }

    // Over-cap ranks (e.g. +12 COM bug) clamp cleanly to 11/5 -> 0.88.
    for over in [12u8, 15, 25, u8::MAX] {
        let r = ChainReactionRoll::evaluate(over, true, 0, 0.87);
        assert_eq!(r.effective_rank, 11);
        assert!(approx_eq(r.ricochet_chance, 0.88, 1e-5));
        assert!(r.triggered);
        let r_high = ChainReactionRoll::evaluate(over, true, 0, 0.88);
        assert!(!r_high.triggered);
    }

    // Invalid / non-finite roll samples fail closed.
    for bad_u in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -0.1, 1.0, 1.5] {
        let r = ChainReactionRoll::evaluate(11, true, 0, bad_u);
        assert!(!r.triggered, "bad roll_u={bad_u} must not trigger");
    }

    // Deterministic seeded rolls are reproducible and stay in [0.0, 1.0).
    let d1 = ChainReactionRoll::evaluate_deterministic(11, true, 0, 0xCAFE_BABE_1234);
    let d2 = ChainReactionRoll::evaluate_deterministic(11, true, 0, 0xCAFE_BABE_1234);
    assert_eq!(d1, d2);
    assert!((0.0..1.0).contains(&d1.roll_u));

    // Integration with LiveMayaSkillModifiers (5/5 + 6 COM = 11/5).
    let mods = LiveMayaSkillModifiers::from_maya_ranks_with_bonuses(
        true,
        &[(MayaSkillId::ChainReaction, 5)],
        &[("chain_reaction".to_string(), 6)],
    );
    let from_mods = ChainReactionRoll::from_modifiers(&mods, true, 0, 0.85);
    assert_eq!(from_mods.effective_rank, 11);
    assert!(approx_eq(from_mods.ricochet_chance, 0.88, 1e-5));
    assert!(from_mods.triggered);
}

#[test]
fn reaper_ranks_0_to_11_hp_threshold_and_finite_guards() {
    assert!(approx_eq(REAPER_MIN_TARGET_HEALTH_FRAC, 0.50, 1e-6));
    assert!(approx_eq(REAPER_BONUS_PER_RANK, 0.08, 1e-6));

    for rank in 0u8..=11 {
        let expected_bonus = f32::from(rank) * 0.08;
        let expected_mult = 1.0 + expected_bonus;

        // Strictly <= 50% HP stays inactive.
        for low_hp in [0.0_f32, 0.1, 0.499, 0.50, -0.5] {
            let r = ReaperDamageBonus::evaluate(rank, low_hp);
            assert!(!r.active, "rank {rank} hp {low_hp} must be inactive");
            assert_eq!(r.bonus_fraction, 0.0);
            assert_eq!(r.damage_multiplier, 1.0);
            assert!(approx_eq_f64(r.apply_to_damage(100.0), 100.0, 1e-6));
        }

        // Strictly > 50% HP activates for rank >= 1.
        for high_hp in [0.5001_f32, 0.75, 1.0, 1.5] {
            let r = ReaperDamageBonus::evaluate(rank, high_hp);
            if rank == 0 {
                assert!(!r.active);
                assert_eq!(r.damage_multiplier, 1.0);
            } else {
                assert!(r.active, "rank {rank} hp {high_hp} must be active");
                assert!(approx_eq(r.bonus_fraction, expected_bonus, 1e-5));
                assert!(approx_eq(r.damage_multiplier, expected_mult, 1e-5));
                assert!(approx_eq_f64(
                    r.apply_to_damage(100.0),
                    100.0 * f64::from(expected_mult),
                    1e-3
                ));
                assert!(r.target_hp_ratio <= 1.0);
            }
        }

        // Non-finite ratios fail closed.
        for bad_hp in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let r = ReaperDamageBonus::evaluate(rank, bad_hp);
            assert!(!r.active);
            assert_eq!(r.damage_multiplier, 1.0);
        }
    }

    // Over-cap rank clamps to 11/5 (+88% -> 1.88x).
    let over = ReaperDamageBonus::evaluate(20, 0.90);
    assert_eq!(over.effective_rank, 11);
    assert!(approx_eq(over.damage_multiplier, 1.88, 1e-5));

    // Invalid base damage produces finite 0.0.
    for bad_dmg in [0.0_f64, -50.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(over.apply_to_damage(bad_dmg), 0.0);
    }

    // LiveMayaSkillModifiers +6 COM integration.
    let mods = LiveMayaSkillModifiers::from_maya_ranks_with_bonuses(
        true,
        &[(MayaSkillId::Reaper, 5)],
        &[("reaper".to_string(), 6)],
    );
    let r = ReaperDamageBonus::from_modifiers(&mods, 0.80);
    assert_eq!(r.effective_rank, 11);
    assert!(r.active);
    assert!(approx_eq(r.damage_multiplier, 1.88, 1e-5));
}

#[test]
fn blight_phoenix_ranks_0_to_11_cadence_expiry_and_safety() {
    // Rank 0 never activates even on kill trigger.
    let mut zero = BlightPhoenixAuraState::new(0, 20);
    zero.trigger_kill(MAYA_KILL_SKILL_DURATION_SEC);
    assert!(!zero.active);
    assert_eq!(zero.step(1.0), 0);
    assert_eq!(zero.total_active_dps(), 0.0);
    assert!(zero.current_pulse().is_none());

    for rank in 1u8..=11 {
        let mut aura = BlightPhoenixAuraState::new(rank, 20);
        assert_eq!(aura.effective_rank, rank);
        assert!(approx_eq(aura.radius_uu, BLIGHT_PHOENIX_RADIUS_UU, 1e-4));
        assert!(approx_eq(aura.tick_interval_sec, BLIGHT_PHOENIX_TICK_INTERVAL_SEC, 1e-5));
        assert!(approx_eq(aura.status_chance, BLIGHT_PHOENIX_STATUS_CHANCE, 1e-5));

        let expected_per_tick =
            BLIGHT_PHOENIX_MELEE_SCALE_PER_RANK * f32::from(rank) * player_melee_damage(20, 0.0);
        assert!(approx_eq(aura.fire_damage_per_tick, expected_per_tick, 1e-3));
        assert!(approx_eq(aura.corrosive_damage_per_tick, expected_per_tick, 1e-3));
        assert!(approx_eq(aura.fire_dps, expected_per_tick / 0.5, 1e-2));
        assert!(approx_eq(aura.corrosive_dps, expected_per_tick / 0.5, 1e-2));
        assert_eq!(aura.total_active_dps(), 0.0);
        assert!(aura.current_pulse().is_none());

        // Bad kill durations ignored.
        for bad_dur in [0.0_f32, -2.0, f32::NAN, f32::INFINITY] {
            aura.trigger_kill(bad_dur);
            assert!(!aura.active);
        }

        // Trigger 7.0 s solo kill-skill window.
        aura.trigger_kill(MAYA_KILL_SKILL_DURATION_SEC);
        assert!(aura.active);
        assert!(approx_eq(aura.total_active_dps(), 2.0 * aura.fire_dps, 1e-2));
        let pulse = aura.current_pulse().expect("active pulse");
        assert!(approx_eq(pulse.incendiary_damage, aura.fire_damage_per_tick, 1e-4));
        assert!(approx_eq(pulse.corrosive_damage, aura.corrosive_damage_per_tick, 1e-4));

        // Zero / negative / NaN / Inf dt are safe no-ops.
        for bad_dt in [0.0_f32, -0.5, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(aura.step(bad_dt), 0);
            assert!(aura.active);
        }

        // Step 0.1 s * 70 = 7.0 s -> exactly 14 pulses (0.5 s cadence) then clean expiry.
        let mut total_ticks = 0u32;
        for _ in 0..70 {
            total_ticks += aura.step(0.1);
        }
        assert_eq!(total_ticks, 14, "rank {rank} expected 14 ticks over 7.0 s");
        assert_eq!(aura.ticks_emitted, 14);
        assert!(!aura.active);
        assert_eq!(aura.remaining_sec, 0.0);
        assert_eq!(aura.tick_accum_sec, 0.0);
        assert_eq!(aura.total_active_dps(), 0.0);
        assert!(aura.current_pulse().is_none());
    }

    // Over-cap rank clamps to 11/5 and huge dt is bounded cleanly.
    let mut over = BlightPhoenixAuraState::new(30, 50);
    assert_eq!(over.effective_rank, 11);
    over.trigger_kill(1000.0);
    let ticks = over.step(10_000.0);
    assert!(ticks <= 32);
    assert!(!over.active);
    assert!(over.total_active_dps().is_finite());

    // LiveMayaSkillModifiers +6 COM integration.
    let mods = LiveMayaSkillModifiers::from_maya_ranks_with_bonuses(
        true,
        &[(MayaSkillId::BlightPhoenix, 5)],
        &[("blight_phoenix".to_string(), 6)],
    );
    let mut aura = BlightPhoenixAuraState::from_modifiers(&mods, 30);
    assert_eq!(aura.effective_rank, 11);
    aura.trigger_kill(1.0);
    assert_eq!(aura.step(0.5), 1);
    assert_eq!(aura.step(0.5), 1);
    assert!(!aura.active);
}

#[test]
fn kinetic_reflection_ranks_0_to_11_dr_clamping_and_deflection() {
    for rank in 0u8..=11 {
        // Inactive off kill-skill or off-foot.
        let off_kill = KineticReflectionState::evaluate(rank, false, true);
        assert!(!off_kill.active);
        assert_eq!(off_kill.damage_reduction_fraction, 0.0);
        assert_eq!(off_kill.incoming_damage_scale, 1.0);
        assert_eq!(off_kill.deflected_bullet_damage(100.0), 0.0);
        assert!(approx_eq(off_kill.mitigate_incoming_damage(100.0), 100.0, 1e-5));

        let off_foot = KineticReflectionState::evaluate(rank, true, false);
        assert!(!off_foot.active);
        assert_eq!(off_foot.deflected_bullet_damage(100.0), 0.0);

        let st = KineticReflectionState::evaluate(rank, true, true);
        if rank == 0 {
            assert!(!st.active);
            assert_eq!(st.incoming_damage_scale, 1.0);
            continue;
        }
        assert!(st.active);
        let expected_dr = (f32::from(rank) * KINETIC_REFLECTION_DR_PER_RANK).clamp(0.0, 1.0);
        let expected_deflect =
            (f32::from(rank) * KINETIC_REFLECTION_DEFLECT_PER_RANK).clamp(0.0, KINETIC_REFLECTION_MAX_DEFLECT_MULT);
        assert!(approx_eq(st.damage_reduction_fraction, expected_dr, 1e-5));
        assert!(st.damage_reduction_fraction <= 1.0, "DR must never exceed 1.0");
        assert!(approx_eq(st.incoming_damage_scale, 1.0 - expected_dr, 1e-5));
        assert!(st.incoming_damage_scale >= 0.0);
        assert!(approx_eq(st.deflection_damage_multiplier, expected_deflect, 1e-5));
        assert!(approx_eq(st.reflect_radius_uu, BULLET_REFLECTION_RADIUS_UU, 1e-4));
        assert!(approx_eq(st.reflected_speed_scale, BULLET_REFLECTION_SPEED_SCALE, 1e-5));

        let taken = st.mitigate_incoming_damage(200.0);
        assert!(taken >= 0.0 && taken <= 200.0);
        assert!(approx_eq(taken, 200.0 * (1.0 - expected_dr), 1e-3));
        assert!(approx_eq(st.deflected_bullet_damage(200.0), 200.0 * expected_deflect, 1e-3));

        // Parity with KineticReflectionPayload.
        let payload = st.to_payload();
        assert_eq!(payload.active, st.active);
        assert_eq!(payload.incoming_damage_scale, st.incoming_damage_scale);
        assert_eq!(payload.reflected_damage_scale, st.deflection_damage_multiplier);
    }

    // Ranks 10 & 11 clamp DR strictly to 1.0 -> 0 damage taken, never negative.
    let r10 = KineticReflectionState::evaluate(10, true, true);
    let r11 = KineticReflectionState::evaluate(11, true, true);
    assert_eq!(r10.damage_reduction_fraction, 1.0);
    assert_eq!(r11.damage_reduction_fraction, 1.0);
    assert_eq!(r11.mitigate_incoming_damage(500.0), 0.0);
    assert!(approx_eq(r11.deflected_bullet_damage(100.0), 220.0, 1e-3));

    // Extreme / NaN / Inf custom DR and deflect inputs sanitize cleanly.
    let extreme = KineticReflectionState::evaluate_with_custom_dr(11, true, true, 5.0, 99.0);
    assert_eq!(extreme.damage_reduction_fraction, 1.0);
    assert_eq!(extreme.incoming_damage_scale, 0.0);
    assert_eq!(extreme.deflection_damage_multiplier, KINETIC_REFLECTION_MAX_DEFLECT_MULT);
    let bad = KineticReflectionState::evaluate_with_custom_dr(11, true, true, f32::NAN, f32::INFINITY);
    assert_eq!(bad.damage_reduction_fraction, 0.0);
    assert_eq!(bad.incoming_damage_scale, 1.0);
    assert_eq!(bad.deflection_damage_multiplier, 0.0);
    assert_eq!(r11.mitigate_incoming_damage(f32::NAN), 0.0);
    assert_eq!(r11.mitigate_incoming_damage(-10.0), 0.0);
    assert_eq!(r11.deflected_bullet_damage(f32::INFINITY), 0.0);
    assert_eq!(r11.deflected_bullet_damage(-10.0), 0.0);

    // LiveMayaSkillModifiers +6 COM integration.
    let mods = LiveMayaSkillModifiers::from_maya_ranks_with_bonuses(
        true,
        &[(MayaSkillId::KineticReflection, 5)],
        &[("kinetic_reflection".to_string(), 6)],
    );
    let st = KineticReflectionState::from_modifiers(&mods, true, true);
    assert_eq!(st.effective_rank, 11);
    assert_eq!(st.damage_reduction_fraction, 1.0);
    assert_eq!(st.mitigate_incoming_damage(1000.0), 0.0);
}

#[test]
fn life_tap_ranks_0_to_11_finite_non_negative_healing() {
    for rank in 0u8..=11 {
        let off = LifeTapHealCalc::compute(rank, false, 1000.0);
        assert_eq!(off.lifesteal_fraction, 0.0);
        assert_eq!(off.heal_amount, 0.0);

        let on = LifeTapHealCalc::compute(rank, true, 1000.0);
        let expected_frac = f32::from(rank) * LIFE_TAP_LIFESTEAL_PER_RANK;
        assert!(approx_eq(on.lifesteal_fraction, expected_frac, 1e-5));
        assert!(approx_eq(on.heal_amount, 1000.0 * expected_frac, 1e-3));
        assert!(on.heal_amount >= 0.0 && on.heal_amount.is_finite());
    }

    // Over-cap rank clamps to 11/5 (13.2%).
    let over = LifeTapHealCalc::compute(20, true, 1000.0);
    assert_eq!(over.effective_rank, 11);
    assert!(approx_eq(over.lifesteal_fraction, 0.132, 1e-5));
    assert!(approx_eq(over.heal_amount, 132.0, 1e-3));

    // Invalid / huge dealt damage remains finite & non-negative.
    for bad_dmg in [0.0_f32, -500.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let c = LifeTapHealCalc::compute(11, true, bad_dmg);
        assert_eq!(c.heal_amount, 0.0);
        assert!(c.heal_amount.is_finite());
    }
    let huge = LifeTapHealCalc::compute(11, true, f32::MAX);
    assert!(huge.heal_amount.is_finite() && huge.heal_amount >= 0.0);

    // Capped healing prevents over-heal.
    assert!(approx_eq(LifeTapHealCalc::compute_capped(11, true, 1000.0, 40.0), 40.0, 1e-5));
    assert_eq!(LifeTapHealCalc::compute_capped(11, true, 1000.0, 0.0), 0.0);
    assert_eq!(LifeTapHealCalc::compute_capped(11, true, 1000.0, f32::NAN), 0.0);

    // LiveMayaSkillModifiers +6 COM integration.
    let mods = LiveMayaSkillModifiers::from_maya_ranks_with_bonuses(
        true,
        &[(MayaSkillId::LifeTap, 5)],
        &[("life_tap".to_string(), 6)],
    );
    let calc = LifeTapHealCalc::from_modifiers(&mods, true, 500.0);
    assert_eq!(calc.effective_rank, 11);
    assert!(approx_eq(calc.heal_amount, 66.0, 1e-3));
}

#[test]
fn projectiles_ricochet_redirect_victim_exclusion_and_splash_bounds() {
    assert_eq!(MAX_RICOCHET_HOPS, 1);
    assert!(approx_eq_f64(RICOCHET_REFLECTION_SPEED_SCALE, 0.70, 1e-6));

    // Basic valid redirect.
    let r = compute_ricochet_redirect([0.0, 0.0, 10.0], [300.0, 400.0, 10.0], 2000.0)
        .expect("valid redirect");
    assert!(approx_eq_f64(r.distance_uu, 500.0, 1e-6));
    assert!(approx_eq_f64(r.direction[0], 0.6, 1e-6));
    assert!(approx_eq_f64(r.direction[1], 0.8, 1e-6));
    assert!(approx_eq_f64(r.velocity[0], 1200.0, 1e-6));
    assert!(approx_eq_f64(r.velocity[1], 1600.0, 1e-6));
    assert_eq!(r.hops_used, 1);

    // Speed capped to MAX_PROJECTILE_SPEED_UU_S.
    let fast = compute_ricochet_redirect([0.0, 0.0, 0.0], [100.0, 0.0, 0.0], 1e9)
        .expect("speed capped");
    assert!(approx_eq_f64(fast.speed_uu_s, MAX_PROJECTILE_SPEED_UU_S, 1e-6));

    // Zero distance, non-finite coords, non-positive/non-finite speed return None.
    assert!(compute_ricochet_redirect([1.0, 2.0, 3.0], [1.0, 2.0, 3.0], 1000.0).is_none());
    assert!(compute_ricochet_redirect([1.0, 2.0, 3.0], [1.0005, 2.0, 3.0], 1000.0).is_none());
    assert!(compute_ricochet_redirect([f64::NAN, 0.0, 0.0], [100.0, 0.0, 0.0], 1000.0).is_none());
    assert!(compute_ricochet_redirect([0.0, 0.0, 0.0], [f64::INFINITY, 0.0, 0.0], 1000.0).is_none());
    assert!(compute_ricochet_redirect([0.0, 0.0, 0.0], [100.0, 0.0, 0.0], 0.0).is_none());
    assert!(compute_ricochet_redirect([0.0, 0.0, 0.0], [100.0, 0.0, 0.0], -100.0).is_none());
    assert!(compute_ricochet_redirect([0.0, 0.0, 0.0], [100.0, 0.0, 0.0], f64::NAN).is_none());

    // Victim exclusion & nearest selection & single-hop enforcement.
    let pawns = alloc_synth_pawns(4);
    let victim = pawns[0];
    let far = pawns[1];
    let near = pawns[2];
    let out_of_range = pawns[3];
    let candidates = [
        (victim, [50.0, 0.0, 0.0]),
        (far, [900.0, 0.0, 0.0]),
        (near, [300.0, 0.0, 0.0]),
        (out_of_range, [5000.0, 0.0, 0.0]),
    ];
    let (picked, redir) = select_ricochet_redirect_excluding_victim(
        [0.0, 0.0, 0.0],
        victim,
        &candidates,
        1400.0,
        1800.0,
        0,
    )
    .expect("should pick nearest non-victim");
    assert_eq!(picked, near);
    assert_ne!(picked, victim);
    assert_eq!(redir.hops_used, 1);
    assert!(approx_eq_f64(redir.distance_uu, 300.0, 1e-6));

    // Once hops_used >= 1, no further ricochet is permitted.
    assert!(
        select_ricochet_redirect_excluding_victim(
            [0.0, 0.0, 0.0],
            victim,
            &candidates,
            1400.0,
            1800.0,
            1
        )
        .is_none()
    );

    // Only victim in list -> None.
    assert!(
        select_ricochet_redirect_excluding_victim(
            [0.0, 0.0, 0.0],
            victim,
            &[(victim, [100.0, 0.0, 0.0])],
            1400.0,
            1800.0,
            0
        )
        .is_none()
    );

    // Elemental splash bounds.
    let center = clamp_elemental_splash_damage(100.0, 200.0, 0.0, 0.5, &EXPLOSIVE_FALLOFF, false);
    assert!(approx_eq_f64(center, 50.0, 1e-6));
    let outside =
        clamp_elemental_splash_damage(100.0, 200.0, 250.0, 0.5, &EXPLOSIVE_FALLOFF, false);
    assert_eq!(outside, 0.0);
    assert_eq!(
        clamp_elemental_splash_damage(f64::NAN, 200.0, 0.0, 0.5, &EXPLOSIVE_FALLOFF, true),
        0.0
    );
    assert_eq!(
        clamp_elemental_splash_damage(100.0, -50.0, 0.0, 0.5, &EXPLOSIVE_FALLOFF, true),
        0.0
    );
    assert_eq!(
        clamp_elemental_splash_damage(100.0, 200.0, -1.0, 0.5, &EXPLOSIVE_FALLOFF, true),
        0.0
    );
    assert_eq!(
        clamp_elemental_splash_damage(100.0, 200.0, 0.0, f64::INFINITY, &EXPLOSIVE_FALLOFF, true),
        0.0
    );
}

#[test]
fn weapon_telemetry_combines_reaper_chain_reaction_and_elemental_splash() {
    let pawns = alloc_synth_pawns(2);
    let collision = CollisionWorld::new(Vec::new());
    let targets = [PawnTarget::cylinder(pawns[0], [500.0, 0.0, 0.0], 40.0, 90.0)];
    let mut stats = WeaponStats::new(100.0, 0.25, Some(1.0), Some(10_000.0));
    stats.firing_profile.element = DamageElement::Fire;
    let mut gun = Gun::new(Ok(stats));
    let mut rng = GameRng::from_world_seed(42, ParityMode::Off);
    let shot = gun
        .step_combat(
            &collision,
            &targets,
            &mut rng,
            true,
            [0.0, 0.0, 0.0],
            Rotator { pitch: 0, yaw: 0, roll: 0 },
            0.05,
            1,
        )
        .expect("shot fired");

    let fire_splash = SplashSpec {
        radius: 150.0,
        damage_scale: 0.5,
        full_damage: true,
        falloff: EXPLOSIVE_FALLOFF,
        momentum: 0.0,
        element: DamageElement::Fire,
    };

    // Reaper 11/5 (+88% on 80% HP target) + Chain Reaction 11/5 (Phaselock on, roll 0.50 < 0.88).
    let flags_on = build_maya_ballistic_flags(11, 0.80, 11, true, 0, 0.50);
    let summary_on = evaluate_combat_shot_with_maya_flags(&shot, flags_on, Some(fire_splash));
    assert_eq!(summary_on.step, 1);
    assert_eq!(summary_on.pellet_count, 1);
    assert_eq!(summary_on.hit_pawn_count, 1);
    assert!(approx_eq_f64(summary_on.base_pellet_damage, 100.0, 1e-6));
    assert!(approx_eq_f64(summary_on.effective_pellet_damage, 188.0, 1e-3));
    assert!(approx_eq_f64(summary_on.elemental_splash_damage, 94.0, 1e-3));
    assert!(summary_on.flags.reaper_active);
    assert!(summary_on.flags.chain_reaction_triggered);
    assert_eq!(summary_on.ricochet_candidates_eligible, 1);

    // Same shot with target at 50% HP and Phaselock inactive: neutral damage, no ricochet.
    let flags_off = build_maya_ballistic_flags(11, 0.50, 11, false, 0, 0.0);
    let summary_off = evaluate_combat_shot_with_maya_flags(&shot, flags_off, Some(fire_splash));
    assert!(approx_eq_f64(summary_off.effective_pellet_damage, 100.0, 1e-6));
    assert!(approx_eq_f64(summary_off.elemental_splash_damage, 50.0, 1e-3));
    assert!(!summary_off.flags.reaper_active);
    assert!(!summary_off.flags.chain_reaction_triggered);
    assert_eq!(summary_off.ricochet_candidates_eligible, 0);

    // Already-ricocheted bullet (hops_used = 1) cannot become eligible again even if flag claims true.
    let forced_second_hop = MayaBallisticShotFlags {
        phaselock_active: true,
        reaper_active: true,
        reaper_damage_mult: f64::NAN,
        chain_reaction_chance: f32::INFINITY,
        chain_reaction_triggered: true,
        ricochet_hops_used: 1,
        max_ricochet_hops: 1,
    };
    let summary_sanitized =
        evaluate_combat_shot_with_maya_flags(&shot, forced_second_hop, Some(fire_splash));
    assert!(approx_eq_f64(summary_sanitized.effective_pellet_damage, 100.0, 1e-6));
    assert_eq!(summary_sanitized.flags.chain_reaction_chance, 0.0);
    assert!(!summary_sanitized.flags.chain_reaction_triggered);
    assert_eq!(summary_sanitized.ricochet_candidates_eligible, 0);
}
