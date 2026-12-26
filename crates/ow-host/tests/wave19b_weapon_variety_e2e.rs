//! Wave 19B #4 — All 8 BL2 Manufacturer Quirks & Gun-Feel Depth E2E tests.
//!
//! AI-assisted (Antigravity / remote zuhuPC worker).
//!
//! 100% synthetic test fixtures (AGENTS.md Rule 9); verifies all 8 Borderlands 2 manufacturers' signature mechanics:
//! 1. Jakobs: crisp semi-auto uncapped trigger-pull responsiveness & innate crit bonus helper.
//! 2. Dahl: 3-round Pistol/AR/Sniper & 4-round SMG ADS burst-fire cadence, hipfire fallback, and clean burst reset
//!    on ADS release and reload.
//! 3. Hyperion: monotonic reverse-recoil accuracy stabilization ramp & smooth relaxation on trigger release.
//! 4. Vladof: spin-up fire-rate acceleration ramp capped cleanly & smooth spin-down on release.
//! 5. Tediore: remaining-mag throw-reload damage scaling (`remaining_mag * base_damage`, `0` on empty mag, overflow-safe).
//! 6. Maliwan: innate elemental splash damage bonus & status-proc chance boost helper.
//! 7. Torgue: gyrojet velocity acceleration & guaranteed explosive splash radius descriptor.
//! 8. Bandit: oversized magazine capacity / sustained-fire reload rhythm & zero-panic edge guards.
//!
//! All host curves/multipliers not cited as live-confirmed are `UNVERIFIED`.

use ow_core::units::Rotator;
use ow_host::loadout::WeaponFamily;
use ow_host::movement::collide::CollisionWorld;
use ow_host::weapon::{
    BarrelSpinState, Gun, HYPERION_MIN_SPREAD_SCALE, JAKOBS_INNATE_CRIT_BONUS_MULT, MALIWAN_ELEMENTAL_SPLASH_BONUS,
    MALIWAN_STATUS_PROC_BONUS_SCALE, ReloadInterruptReason, ReticleFeedbackState, VLADOF_SPIN_UP_MAX_RATE_SCALE,
    VLADOF_SPIN_UP_MIN_RATE_SCALE, WeaponManufacturerFeel, WeaponSkillModifiers, WeaponStats, jakobs_crit_damage,
    manufacturer_gun_feel_profile, tediore_live_throw_damage, tediore_scaled_throw_damage,
};
use ow_host::weapon_firing_data::{
    DEFAULT_DAHL_ADS_BURST_COUNT, DEFAULT_DAHL_SMG_ADS_BURST_COUNT, DamageElement, SplashSpec, StatusEffectSpec,
    TorgueGyrojetDescriptor, WeaponFireKind, WeaponFiringProfile,
};

const DT_60: f64 = 1.0 / 60.0;
const EYE: [f64; 3] = [0.0, 0.0, 64.0];
const VIEW: Rotator = Rotator { pitch: 0, yaw: 0, roll: 0 };

fn empty_world() -> CollisionWorld {
    CollisionWorld::new(Vec::new())
}

fn synth_stats(damage: f64, fire_interval: f64, clip_size: i32, spread_degrees: f64) -> WeaponStats {
    let mut ws = WeaponStats::new(damage, fire_interval, Some(1.0), Some(10_000.0));
    ws.clip_size = Some(clip_size);
    ws.initial_clip = Some(clip_size);
    ws.initial_total_ammo = Some(clip_size.saturating_mul(6));
    ws.spread_degrees = spread_degrees;
    ws.reload_time = Some(2.0);
    ws
}

#[test]
fn w19b_jakobs_semi_auto_responsiveness_and_innate_crit_bonus() {
    let world = empty_world();
    let mut gun = Gun::new(Ok(synth_stats(100.0, 0.25, 8, 2.0)));
    gun.apply_manufacturer_feel_profile(Some("Jakobs"), WeaponFamily::Pistol);

    assert!(gun.is_jakobs_semi_auto());
    assert_eq!(gun.effective_burst_count(), 1);
    assert!((gun.manufacturer_crit_bonus_mult() - JAKOBS_INNATE_CRIT_BONUS_MULT).abs() < 1e-9);
    assert!((gun.effective_crit_multiplier(2.0) - 2.0 * JAKOBS_INNATE_CRIT_BONUS_MULT).abs() < 1e-9);
    assert!((jakobs_crit_damage(100.0, 2.0) - 250.0).abs() < 1e-9);

    // Non-finite / negative guards on crit helper.
    assert_eq!(jakobs_crit_damage(f64::NAN, 2.0), 0.0);
    assert_eq!(jakobs_crit_damage(-10.0, 2.0), 0.0);
    assert_eq!(jakobs_crit_damage(f64::MAX, 2.0), 0.0);

    // Rapid press-release-press cycles fire immediately with zero artificial lock on fresh clicks.
    let mut shots = 0u32;
    let mut step = 0u64;
    for _ in 0..4 {
        step += 1;
        if gun.step(&world, true, EYE, VIEW, DT_60, step).is_some() {
            shots += 1;
        }
        // Holding trigger must NOT auto-fire a second semi-auto round.
        step += 1;
        assert!(
            gun.step(&world, true, EYE, VIEW, DT_60, step).is_none(),
            "Jakobs semi-auto must not auto-fire while held"
        );
        // Releasing clears refire lock for the next fresh pull.
        step += 1;
        assert!(gun.step(&world, false, EYE, VIEW, DT_60, step).is_none());
    }
    assert_eq!(shots, 4, "Each fresh Jakobs click must fire immediately");
}

#[test]
fn w19b_dahl_ads_burst_3_and_4_round_smg_with_clean_reset() {
    let world = empty_world();

    // Verify per-family ADS burst counts: Pistol/AR/Sniper = 3, SMG = 4.
    for (family, expected) in [
        (WeaponFamily::Pistol, DEFAULT_DAHL_ADS_BURST_COUNT),
        (WeaponFamily::AssaultRifle, DEFAULT_DAHL_ADS_BURST_COUNT),
        (WeaponFamily::SniperRifle, DEFAULT_DAHL_ADS_BURST_COUNT),
        (WeaponFamily::Smg, DEFAULT_DAHL_SMG_ADS_BURST_COUNT),
    ] {
        let prof = manufacturer_gun_feel_profile(WeaponManufacturerFeel::Dahl, family);
        assert_eq!(prof.ads_burst_count, expected, "family={family:?}");
    }
    assert_eq!(DEFAULT_DAHL_ADS_BURST_COUNT, 3);
    assert_eq!(DEFAULT_DAHL_SMG_ADS_BURST_COUNT, 4);

    // SMG: full-auto hipfire, 4-round burst while ADS, clean reset on ADS release mid-burst.
    let mut smg = Gun::new(Ok(synth_stats(25.0, 0.08, 32, 3.0)));
    smg.apply_manufacturer_feel_profile(Some("Dahl"), WeaponFamily::Smg);

    smg.set_aiming_down_sights(false);
    assert_eq!(smg.effective_burst_count(), 0, "Hipfire Dahl SMG must stay auto");

    smg.set_aiming_down_sights(true);
    assert_eq!(smg.effective_burst_count(), 4, "ADS Dahl SMG must use 4-round burst");

    let mut burst_shots = 0u32;
    for step in 1..=60 {
        if smg.step(&world, true, EYE, VIEW, DT_60, step).is_some() {
            burst_shots += 1;
            if smg.is_in_burst_pause() {
                break;
            }
        }
    }
    assert_eq!(burst_shots, 4, "Single ADS pull on Dahl SMG must fire 4-round burst");

    // Start another burst and release ADS after the first shot: burst must cleanly reset.
    let mut smg2 = Gun::new(Ok(synth_stats(25.0, 0.08, 32, 3.0)));
    smg2.apply_manufacturer_feel_profile(Some("Dahl"), WeaponFamily::Smg);
    smg2.set_aiming_down_sights(true);
    assert!(smg2.step(&world, true, EYE, VIEW, DT_60, 1).is_some());
    assert_eq!(smg2.current_burst_shot_count(), 1);
    smg2.set_aiming_down_sights(false);
    assert_eq!(smg2.current_burst_shot_count(), 0);
    assert!(!smg2.is_in_burst_pause());

    // Reload mid-burst also resets burst state cleanly.
    smg2.set_aiming_down_sights(true);
    let mut fired_again = false;
    for step in 2..=20 {
        if smg2.step(&world, true, EYE, VIEW, DT_60, step).is_some() {
            fired_again = true;
            break;
        }
    }
    assert!(fired_again);
    assert!(smg2.begin_reload());
    assert_eq!(smg2.current_burst_shot_count(), 0);
    assert!(!smg2.is_in_burst_pause());
}

#[test]
fn w19b_hyperion_reverse_recoil_monotonic_tightening_and_release_relaxation() {
    let world = empty_world();
    let mut gun = Gun::new(Ok(synth_stats(40.0, 0.08, 24, 5.0)));
    gun.apply_manufacturer_feel_profile(Some("Hyperion"), WeaponFamily::Smg);

    assert!(gun.is_hyperion_reverse_recoil());
    let initial_spread = gun.effective_spread_degrees();
    let mut prev_spread = initial_spread;
    let mut shots = 0u32;

    for step in 1..=200 {
        if gun.step(&world, true, EYE, VIEW, DT_60, step).is_some() {
            shots += 1;
            let cur = gun.effective_spread_degrees();
            assert!(
                cur <= prev_spread + 1e-9,
                "Hyperion spread must tighten monotonically on shot {shots}: prev={prev_spread}, cur={cur}"
            );
            prev_spread = cur;
            if shots >= 10 {
                break;
            }
        }
    }
    assert!(shots >= 8);
    let floor = 5.0 * HYPERION_MIN_SPREAD_SCALE;
    assert!((prev_spread - floor).abs() < 1e-6, "Expected Hyperion floor {floor}, got {prev_spread}");
    assert!((gun.hyperion_stabilization() - 1.0).abs() < 1e-6);

    // Releasing trigger smoothly relaxes stabilization back toward wide bloom.
    for step in 201..=320 {
        let _ = gun.step(&world, false, EYE, VIEW, DT_60, step);
    }
    assert!(gun.effective_spread_degrees() > prev_spread, "Hyperion spread must relax after release");
    assert!(gun.hyperion_stabilization() < 1.0);
}

#[test]
fn w19b_vladof_spin_up_cap_and_smooth_spin_down() {
    let world = empty_world();
    let mut gun = Gun::new(Ok(synth_stats(20.0, 0.10, 60, 2.0)));
    gun.apply_manufacturer_feel_profile(Some("Vladof"), WeaponFamily::AssaultRifle);

    assert!(gun.is_vladof_spin_up());
    assert_eq!(gun.barrel_spin_state(), BarrelSpinState::Idle);
    assert!((gun.spin_fire_rate_scale() - VLADOF_SPIN_UP_MIN_RATE_SCALE).abs() < 1e-6);

    let mut prev_rate = gun.spin_fire_rate_scale();
    for step in 1..=90 {
        let _ = gun.step(&world, true, EYE, VIEW, DT_60, step);
        let rate = gun.spin_fire_rate_scale();
        assert!(rate >= prev_rate - 1e-9, "Vladof spin-up rate must rise monotonically");
        assert!(rate <= VLADOF_SPIN_UP_MAX_RATE_SCALE + 1e-9, "Vladof spin-up must stay capped");
        prev_rate = rate;
    }
    assert_eq!(gun.barrel_spin_state(), BarrelSpinState::FullySpunUp);
    assert!((gun.spin_fire_rate_scale() - VLADOF_SPIN_UP_MAX_RATE_SCALE).abs() < 1e-6);

    // Release trigger: spins down smoothly back to Idle.
    for step in 91..=180 {
        let _ = gun.step(&world, false, EYE, VIEW, DT_60, step);
    }
    assert_eq!(gun.barrel_spin_state(), BarrelSpinState::Idle);
    assert!((gun.spin_fire_rate_scale() - VLADOF_SPIN_UP_MIN_RATE_SCALE).abs() < 1e-6);
}

#[test]
fn w19b_tediore_remaining_mag_scaling_empty_zero_and_overflow_safe() {
    let mut ws = synth_stats(50.0, 0.12, 16, 2.0);
    ws.initial_clip = Some(10);
    let mut gun = Gun::new(Ok(ws));
    gun.apply_manufacturer_feel_profile(Some("Tediore"), WeaponFamily::Pistol);

    assert!(gun.is_tediore_reload_throw_enabled());
    let req = gun.tediore_throw_on_reload().expect("Tediore reload must emit throw request");
    assert_eq!(req.rounds_left, 10);
    assert!((req.remaining_mag_bonus_damage() - 500.0).abs() < 1e-9);
    assert!((req.live_total_damage() - 500.0).abs() < 1e-9);
    assert!((req.live_direct_damage() - 250.0).abs() < 1e-9);
    assert!((req.live_splash_damage() - 250.0).abs() < 1e-9);

    // Empty-mag reload has 0 remaining-mag bonus damage.
    let mut empty_ws = synth_stats(50.0, 0.12, 16, 2.0);
    empty_ws.initial_clip = Some(0);
    let mut empty_gun = Gun::new(Ok(empty_ws));
    empty_gun.apply_manufacturer_feel_profile(Some("Tediore"), WeaponFamily::Pistol);
    let empty_req = empty_gun.tediore_throw_on_reload().expect("Empty Tediore reload emits request");
    assert!(empty_req.empty_mag);
    assert_eq!(empty_req.remaining_mag_bonus_damage(), 0.0);
    assert_eq!(empty_req.live_total_damage(), 0.0);

    // Overflow & non-finite safety.
    assert_eq!(tediore_live_throw_damage(f64::MAX, i32::MAX), 0.0);
    assert_eq!(tediore_live_throw_damage(f64::NAN, 10), 0.0);
    assert_eq!(tediore_live_throw_damage(f64::INFINITY, 10), 0.0);
    assert_eq!(tediore_live_throw_damage(-25.0, 10), 0.0);
    assert_eq!(tediore_live_throw_damage(25.0, -5), 0.0);
    assert_eq!(tediore_scaled_throw_damage(i32::MAX, f64::MAX), 0.0);
}

#[test]
fn w19b_maliwan_elemental_splash_bonus_and_status_proc_boost() {
    let mut ws = synth_stats(100.0, 0.15, 16, 1.5);
    ws.firing_profile = WeaponFiringProfile::maliwan_elemental_splash(
        DamageElement::Fire,
        2_400.0,
        106.0,
        0.80,
        Some(StatusEffectSpec {
            element: DamageElement::Fire,
            dps: 45.0,
            duration_s: 5.0,
            base_chance: 0.20,
        }),
    );
    let mut maliwan = Gun::new(Ok(ws.clone()));
    maliwan.apply_manufacturer_feel_profile(Some("Maliwan"), WeaponFamily::Pistol);

    let mut standard = Gun::new(Ok(ws));
    standard.apply_manufacturer_feel_profile(Some("Standard"), WeaponFamily::Pistol);

    assert!((maliwan.manufacturer_status_chance_scale() - MALIWAN_STATUS_PROC_BONUS_SCALE).abs() < 1e-9);
    assert!((maliwan.manufacturer_elemental_splash_bonus_scale() - MALIWAN_ELEMENTAL_SPLASH_BONUS).abs() < 1e-9);
    assert!(
        maliwan.effective_elemental_status_chance(1.0, 1.0)
            > standard.effective_elemental_status_chance(1.0, 1.0)
    );
    let expected_splash = 100.0 * 0.80 * MALIWAN_ELEMENTAL_SPLASH_BONUS;
    assert!((maliwan.effective_maliwan_splash_damage(100.0) - expected_splash).abs() < 1e-9);
    assert_eq!(maliwan.effective_maliwan_splash_damage(f64::NAN), 0.0);
    assert_eq!(maliwan.effective_maliwan_splash_damage(-5.0), 0.0);
}

#[test]
fn w19b_torgue_gyrojet_acceleration_and_splash_descriptor() {
    let mut ws = synth_stats(120.0, 0.22, 12, 3.0);
    ws.firing_profile = WeaponFiringProfile::torgue_gyrojet(1_000.0, -10.0, 120.0, 0.85);
    let mut gun = Gun::new(Ok(ws));
    gun.apply_manufacturer_feel_profile(Some("Torgue"), WeaponFamily::Pistol);

    let desc: TorgueGyrojetDescriptor = gun
        .torgue_gyrojet_descriptor()
        .expect("Torgue must expose gyrojet descriptor");
    assert!(desc.is_accelerating());
    assert!((desc.splash_radius_uu - 120.0).abs() < 1e-9);
    assert!(desc.speed_after_s(0.1) > desc.initial_speed_uu_s);
    assert!(desc.speed_after_s(0.2) > desc.speed_after_s(0.1));
    assert!(desc.speed_after_s(f64::NAN).is_finite());
    assert!(desc.speed_after_s(-1.0).is_finite());

    // Synthetic Torgue without explicit firing_profile still gets guaranteed explosive splash & gyrojet.
    let mut plain = Gun::new(Ok(synth_stats(80.0, 0.25, 10, 3.0)));
    plain.apply_manufacturer_feel_profile(Some("Torgue"), WeaponFamily::AssaultRifle);
    let prof = plain.effective_firing_profile();
    assert_eq!(prof.fire_kind, WeaponFireKind::LightBullet);
    assert_eq!(prof.element, DamageElement::Explosive);
    assert!(prof.air_friction < 0.0);
    assert!(prof.explosive_splash_radius_uu().is_some());
}

#[test]
fn w19b_bandit_oversized_magazine_reload_rhythm_and_edge_safety() {
    let base_ws = synth_stats(30.0, 0.09, 20, 3.0);
    let mut bandit = Gun::new(Ok(base_ws.clone()));
    bandit.apply_manufacturer_feel_profile(Some("Bandit"), WeaponFamily::AssaultRifle);

    let ammo = bandit.ammo().expect("Bandit ammo present");
    assert!(ammo.clip_size >= 33, "Expected oversized Bandit mag >= 33, got {}", ammo.clip_size);
    assert!(bandit.manufacturer_reload_scale() > 1.2);

    // Extreme clip_size edge guard must never overflow or panic.
    let mut huge_ws = synth_stats(10.0, 0.1, i32::MAX, 1.0);
    huge_ws.initial_total_ammo = None;
    let mut huge_bandit = Gun::new(Ok(huge_ws));
    huge_bandit.apply_manufacturer_feel_profile(Some("Bandit"), WeaponFamily::AssaultRifle);
    assert!(huge_bandit.ammo().expect("huge ammo").clip_size > 0);

    // NaN/Inf/negative/zero-dt edge safety across trigger step & feedback smoothing.
    let world = empty_world();
    let _ = bandit.step(&world, true, EYE, VIEW, 0.0, 1);
    assert!(bandit.reticle_feedback().is_finite_and_clamped());
    for bad_dt in [-1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(bandit.step(&world, true, EYE, VIEW, bad_dt, 1).is_none());
        let mut fb = ReticleFeedbackState::default();
        fb.step_toward(bandit.reticle_feedback(), bad_dt);
        assert!(fb.is_finite_and_clamped());
    }

    // Reload interrupt clears burst/state cleanly without panicking.
    let _ = bandit.interrupt_for_action(ReloadInterruptReason::WeaponSwap);
    bandit.set_skill_modifiers(WeaponSkillModifiers {
        gun_damage_mult: f32::NAN,
        fire_rate_mult: f32::INFINITY,
        reload_speed_mult: -5.0,
        mag_size_mult: f32::NAN,
        projectile_speed_mult: f32::INFINITY,
        crit_damage_mult: f32::NAN,
        elemental_chance_mult: -2.0,
    });
    assert!(bandit.reticle_feedback().is_finite_and_clamped());
}

#[test]
fn w19b_weapon_types_are_send_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Gun>();
    assert_send_sync::<WeaponStats>();
    assert_send_sync::<WeaponFiringProfile>();
    assert_send_sync::<TorgueGyrojetDescriptor>();
    assert_send_sync::<SplashSpec>();
    assert_send_sync::<ReticleFeedbackState>();
    assert_send_sync::<WeaponManufacturerFeel>();
}
