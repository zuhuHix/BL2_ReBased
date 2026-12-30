//! First-hour cooked weapon firing profiles, all-8 manufacturer mechanics, and elemental parity E2E tests.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon Medium on zuhuPC).
//!
//! - Synthetic E2E tests (run by default in `cargo test`) exercise all 8 Borderlands 2 gun manufacturers
//!   (Jakobs, Maliwan, Dahl, Tediore, Vladof, Bandit, Hyperion, Torgue) across all 6 weapon families
//!   (Pistols, SMGs, Shotguns, Assault Rifles, Sniper Rifles, Rocket Launchers).
//! - Real-install tests are marked `#[ignore = "requires local BL2 install"]` so default `cargo test --workspace`
//!   remains 100% synthetic (AGENTS.md Rule 9), and verify cooked `WeaponFiringData` extraction directly against
//!   `Startup.upk`, `Glacial_P.upk`, `SouthernShelf_P.upk`, and `Ice_P.upk`.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use ow_combat::firing::Falloff;
use ow_core::ParityMode;
use ow_core::rand::GameRng;
use ow_core::units::Rotator;
use ow_host::loadout::WeaponFamily;
use ow_host::movement::collide::CollisionWorld;
use ow_host::projectiles::ProjectileWorld;
use ow_host::weapon::{
    BarrelSpinState, DefenseSurface, ElementalType, Gun, MALIWAN_PISTOL_IMPACT_SPLASH_RADIUS_UU,
    MALIWAN_PISTOL_IMPACT_SPLASH_SCALE, ReloadInterruptReason, StatusEffectAccumulator, StatusProcFactors,
    WeaponManufacturerFeel, WeaponStats, compute_elemental_damage, evaluate_full_status_chance,
    tediore_live_throw_damage, tediore_throw_damage, tediore_throw_spec_for_family, vladof_minigun_spin_up_spec,
};
use ow_host::weapon_firing_data::{
    DamageElement, SplashSpec, StatusEffectSpec, WeaponFireKind, WeaponPackageIndex,
    WeaponPackageQuery, extract_firing_profile_from_package_objects, extract_weapon_firing_catalog_from_package,
};
use ow_package::package::Package;

const DT: f64 = 1.0 / 60.0;

// ---------------------------------------------------------------------------------------------------------------
// Synthetic E2E tests covering all 8 manufacturers and 6 weapon families
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn dahl_ads_burst_cancels_on_un_ads_post_burst_and_empty_mag() {
    let col = CollisionWorld::new(Vec::new());
    let mut rng = GameRng::from_world_seed(401, ParityMode::Off);

    // 1. Dahl Assault Rifle: full-auto hipfire (0), 3-round ADS burst.
    let mut ar_ws = WeaponStats::new(28.0, 0.09, Some(1.0), Some(3500.0));
    ar_ws.burst_interval = 0.27;
    ar_ws.clip_size = Some(18);
    ar_ws.initial_clip = Some(18);
    ar_ws.initial_total_ammo = Some(90);
    ar_ws.reload_time = Some(1.6);
    ar_ws.firing_profile.quirks.dahl_ads_burst_count = 3;
    let mut ar = Gun::new(Ok(ar_ws));
    ar.apply_manufacturer_feel_profile(Some("Dahl"), WeaponFamily::AssaultRifle);

    // Enter ADS, fire shot 1 of a 3-round burst, then exit ADS immediately -> remaining 2 rounds cancel cleanly.
    ar.set_aiming_down_sights(true);
    assert!(
        ar.step_combat(&col, &[], &mut rng, true, [0.0; 3], Rotator::default(), DT, 1)
            .is_some()
    );
    assert!(ar.burst().active(), "Dahl ADS burst must owe 2 rounds after shot 1");
    ar.set_aiming_down_sights(false);
    assert!(!ar.burst().active(), "exiting ADS mid-burst must cancel owed rounds");
    assert_eq!(ar.current_burst_shot_count(), 0);
    let mut leaked_shots = 0usize;
    for step in 2..=25u64 {
        if ar
            .step_combat(&col, &[], &mut rng, false, [0.0; 3], Rotator::default(), DT, step)
            .is_some()
        {
            leaked_shots += 1;
        }
    }
    assert_eq!(leaked_shots, 0, "no leftover ADS burst shots may fire after un-ADS");

    // Complete a full 3-round ADS burst while holding trigger (`done == true`), then un-ADS while still holding
    // trigger -> full-auto hipfire must resume cleanly without wedging!
    ar.set_aiming_down_sights(true);
    let mut burst_shots = 0usize;
    for step in 26..=60u64 {
        if ar
            .step_combat(&col, &[], &mut rng, true, [0.0; 3], Rotator::default(), DT, step)
            .is_some()
        {
            burst_shots += 1;
        }
    }
    assert_eq!(burst_shots, 3, "holding trigger in ADS fires one 3-round burst");
    assert!(ar.burst().done, "burst must mark done after 3rd round while trigger held");

    ar.set_aiming_down_sights(false);
    assert!(!ar.burst().done, "un-ADS on full-auto Dahl AR must clear burst.done");
    let mut resumed_hip_shots = 0usize;
    for step in 61..=90u64 {
        if ar
            .step_combat(&col, &[], &mut rng, true, [0.0; 3], Rotator::default(), DT, step)
            .is_some()
        {
            resumed_hip_shots += 1;
        }
    }
    assert!(
        resumed_hip_shots >= 2,
        "full-auto hipfire must resume cleanly after un-ADS while holding trigger, got {resumed_hip_shots}"
    );

    // Empty magazine mid-burst (only 2 rounds left in clip on a 3-round ADS burst) -> stops at 2 & auto-reloads.
    ar.sync_ammo(2, Some(30));
    ar.set_aiming_down_sights(true);
    let _ = ar.step_combat(&col, &[], &mut rng, false, [0.0; 3], Rotator::default(), 0.4, 91);
    let mut empty_burst_shots = 0usize;
    for step in 92..=125u64 {
        let held = step == 92;
        if ar
            .step_combat(&col, &[], &mut rng, held, [0.0; 3], Rotator::default(), DT, step)
            .is_some()
        {
            empty_burst_shots += 1;
        }
    }
    assert_eq!(empty_burst_shots, 2, "burst must stop cleanly on empty mag");
    assert!(!ar.burst().active());
    assert!(ar.is_reloading(), "empty mag mid-burst must trigger auto-reload");

    // 2. Dahl Pistol: semi-auto hipfire (1), 2-round ADS burst. Exiting ADS mid-burst requires fresh press.
    let mut p_ws = WeaponStats::new(22.0, 0.10, Some(1.0), Some(3000.0));
    p_ws.automatic_burst_count = 1;
    p_ws.firing_profile.quirks.dahl_ads_burst_count = 2;
    let mut pistol = Gun::new(Ok(p_ws));
    pistol.set_aiming_down_sights(true);
    assert!(
        pistol
            .step_combat(&col, &[], &mut rng, true, [0.0; 3], Rotator::default(), DT, 1)
            .is_some()
    );
    pistol.set_aiming_down_sights(false);
    assert!(!pistol.burst().active());
    assert!(pistol.burst().done);
    assert!(
        pistol
            .step_combat(&col, &[], &mut rng, true, [0.0; 3], Rotator::default(), 0.25, 2)
            .is_none(),
        "semi-auto Dahl pistol must require fresh press after un-ADS mid-burst"
    );
}

#[test]
fn vladof_spin_up_ramps_and_decays_smoothly_on_release_reload_and_swap() {
    let col = CollisionWorld::new(Vec::new());
    let mut rng = GameRng::from_world_seed(402, ParityMode::Off);

    // Cooked Vladof Minigun spin-up barrel (`start_multiplier = 3.0`, `up = 1.5 s`, `down = 1.75 s`).
    let mut ws = WeaponStats::new(18.0, 0.08, Some(1.0), Some(3500.0));
    ws.clip_size = Some(60);
    ws.initial_clip = Some(60);
    ws.initial_total_ammo = Some(240);
    ws.reload_time = Some(2.4);
    ws.firing_profile.spin_up = vladof_minigun_spin_up_spec();
    let mut gun = Gun::new(Ok(ws));

    assert_eq!(gun.barrel_spin_state(), BarrelSpinState::Idle);
    assert!((gun.spin_percent() - 0.0).abs() < 1e-9);
    let cold_interval = gun.effective_fire_interval_seconds();
    assert!((cold_interval - 0.24).abs() < 1e-6, "cold interval should be 3x base (0.24 s), got {cold_interval}");

    // Hold fire for 0.75 s (half of 1.5 s spin-up) -> mid-ramp SpinningUp.
    for step in 1..=45u64 {
        let _ = gun.step_combat(&col, &[], &mut rng, true, [0.0; 3], Rotator::default(), DT, step);
    }
    assert_eq!(gun.barrel_spin_state(), BarrelSpinState::SpinningUp);
    let mid_spin = gun.spin_percent();
    assert!(mid_spin > 0.45 && mid_spin < 0.55, "expected ~0.5 spin at 0.75 s, got {mid_spin}");
    assert!(gun.effective_fire_interval_seconds() < cold_interval);

    // Continue holding another 1.0 s -> FullySpunUp at base interval (0.08 s).
    for step in 46..=105u64 {
        let _ = gun.step_combat(&col, &[], &mut rng, true, [0.0; 3], Rotator::default(), DT, step);
    }
    assert_eq!(gun.barrel_spin_state(), BarrelSpinState::FullySpunUp);
    assert!((gun.spin_percent() - 1.0).abs() < 1e-6);
    assert!((gun.effective_fire_interval_seconds() - 0.08).abs() < 1e-6);

    // Release trigger -> decays smoothly over 1.75 s (SpinningDown -> Idle).
    let mut prev_spin = gun.spin_percent();
    for step in 106..=135u64 {
        let _ = gun.step_combat(&col, &[], &mut rng, false, [0.0; 3], Rotator::default(), DT, step);
        let cur = gun.spin_percent();
        assert!(cur <= prev_spin, "spin must decay monotonically on release");
        prev_spin = cur;
    }
    assert_eq!(gun.barrel_spin_state(), BarrelSpinState::SpinningDown);
    assert!(prev_spin > 0.5 && prev_spin < 0.8);

    // Spin back up partially, then start manual reload -> immediate SpinningDown and smooth decay during reload!
    for step in 136..=145u64 {
        let _ = gun.step_combat(&col, &[], &mut rng, true, [0.0; 3], Rotator::default(), DT, step);
    }
    let spin_before_reload = gun.spin_percent();
    assert!(spin_before_reload > 0.75 && spin_before_reload < 0.99);
    assert_eq!(gun.barrel_spin_state(), BarrelSpinState::SpinningUp);
    assert!(gun.begin_reload());
    assert_eq!(
        gun.barrel_spin_state(),
        BarrelSpinState::SpinningDown,
        "starting reload must immediately transition partial spin to SpinningDown"
    );
    for step in 166..=225u64 {
        let _ = gun.step_combat(&col, &[], &mut rng, true, [0.0; 3], Rotator::default(), DT, step);
    }
    assert!(
        gun.spin_percent() < spin_before_reload - 0.4,
        "spin must decay smoothly during reload even if trigger stays held"
    );

    // WeaponSwap resets remaining spin cleanly to Idle (0.0).
    let _ = gun.interrupt_for_action(ReloadInterruptReason::WeaponSwap);
    assert_eq!(gun.barrel_spin_state(), BarrelSpinState::Idle);
    assert!((gun.spin_percent() - 0.0).abs() < 1e-9);
}

#[test]
fn hyperion_reverse_recoil_tightens_on_fire_and_resets_cleanly_on_weapon_swap() {
    let col = CollisionWorld::new(Vec::new());
    let mut rng = GameRng::from_world_seed(403, ParityMode::Off);

    let mut ws = WeaponStats::new(32.0, 0.10, Some(1.0), Some(3000.0));
    ws.spread_degrees = 8.0;
    ws.clip_size = Some(24);
    ws.initial_clip = Some(24);
    ws.initial_total_ammo = Some(120);
    ws.firing_profile.quirks.hyperion_reverse_recoil = true;
    let mut gun = Gun::new(Ok(ws));
    gun.apply_manufacturer_feel_profile(Some("Hyperion"), WeaponFamily::Smg);

    let initial_spread = gun.effective_total_spread_degrees();
    let initial_pool = gun.accuracy_pool().value;
    assert!((initial_pool - 12.0).abs() < 1e-6, "Hyperion starts wide at max_value (12 deg)");
    assert_eq!(gun.hyperion_sustained_shots(), 0);

    // Sustained fire narrows both spread and accuracy pool monotonically.
    for step in 1..=60u64 {
        let _ = gun.step_combat(&col, &[], &mut rng, true, [0.0; 3], Rotator::default(), DT, step);
    }
    assert!(gun.hyperion_sustained_shots() >= 6);
    assert!(gun.hyperion_stabilization() > 0.7);
    assert!(gun.effective_total_spread_degrees() < initial_spread * 0.5);
    assert!(gun.accuracy_pool().value < initial_pool);

    // Swapping away resets Hyperion reverse recoil, sustained-shot counter, accuracy pool, and kick cleanly!
    let _ = gun.interrupt_for_action(ReloadInterruptReason::WeaponSwap);
    assert_eq!(gun.hyperion_sustained_shots(), 0);
    assert!((gun.hyperion_stabilization() - 0.0).abs() < 1e-9);
    assert!(
        (gun.accuracy_pool().value - 12.0).abs() < 1e-6,
        "Hyperion WeaponSwap must reset accuracy_pool back to wide max_value (12 deg), got {}",
        gun.accuracy_pool().value
    );
    assert!(
        (gun.effective_total_spread_degrees() - initial_spread).abs() < 1e-6,
        "Hyperion WeaponSwap must restore initial wide spread"
    );
    assert!((gun.kick().current_pitch).abs() < 1e-9 && (gun.kick().current_yaw).abs() < 1e-9);
}

#[test]
fn tediore_partial_empty_and_dry_reload_throw_damage_guards() {
    // 1. Partial-magazine manual reload throw: deducts remaining rounds, live damage = card * rounds_left.
    let mut ws = WeaponStats::new(25.891, 0.10, Some(1.0), Some(3000.0));
    ws.clip_size = Some(12);
    ws.initial_clip = Some(10);
    ws.initial_total_ammo = Some(50);
    ws.reload_time = Some(1.2);
    ws.firing_profile.quirks.tediore_reload_throw = tediore_throw_spec_for_family(WeaponFamily::Pistol);
    let mut gun = Gun::new(Ok(ws));

    let (started, req_opt) = gun.begin_reload_with_throw();
    assert!(started);
    let req = req_opt.expect("partial Tediore reload must emit throw request");
    assert!(req.has_remaining_rounds());
    assert!(!req.empty_mag);
    assert_eq!(req.rounds_left, 10);
    assert!((req.live_total_damage() - 258.91).abs() < 1e-4);
    assert!((req.live_direct_damage() - 129.455).abs() < 1e-4);
    assert!((req.live_splash_damage() - 129.455).abs() < 1e-4);
    assert!((req.total_throw_damage - tediore_throw_damage(25.891, 10)).abs() < 1e-4);
    assert_eq!(gun.ammo().unwrap().in_clip, 0);
    assert_eq!(gun.ammo().unwrap().total_ammo, Some(40));

    // 2. Empty-magazine reload (0 rounds in clip, spare > 0): live damage strictly guarded to 0.0, no reserve lost.
    assert!(gun.abort_reload());
    gun.sync_ammo(0, Some(24));
    let (started_empty, empty_opt) = gun.begin_reload_with_throw();
    assert!(started_empty);
    let empty_req = empty_opt.expect("empty-mag Tediore reload emits empty_mag request");
    assert!(!empty_req.has_remaining_rounds());
    assert!(empty_req.empty_mag);
    assert_eq!(empty_req.rounds_left, 0);
    assert!((empty_req.live_total_damage() - 0.0).abs() < 1e-9);
    assert!((empty_req.live_direct_damage() - 0.0).abs() < 1e-9);
    assert!((empty_req.live_splash_damage() - 0.0).abs() < 1e-9);
    assert_eq!(gun.ammo().unwrap().total_ammo, Some(24), "empty throw deducts 0 reserve rounds");

    // 3. Dry weapon (0 rounds in clip AND 0 spare reserve): reload refused, no throw emitted!
    assert!(gun.abort_reload());
    gun.sync_ammo(0, Some(0));
    let (started_dry, dry_opt) = gun.begin_reload_with_throw();
    assert!(!started_dry);
    assert!(dry_opt.is_none(), "0-ammo dry Tediore weapon must not reload or throw");

    // 4. Negative / NaN damage guards.
    assert!((tediore_live_throw_damage(-50.0, 5) - 0.0).abs() < 1e-9);
    assert!((tediore_live_throw_damage(f64::NAN, 5) - 0.0).abs() < 1e-9);
    assert!((tediore_live_throw_damage(50.0, -3) - 0.0).abs() < 1e-9);
    assert!((tediore_throw_damage(-50.0, 0) - 0.0).abs() < 1e-9);
    assert!((tediore_throw_damage(f64::NAN, 5) - 0.0).abs() < 1e-9);
}

#[test]
fn maliwan_elemental_splash_dot_and_slag_amplification_parity() {
    // Maliwan Shock pistol splash (0.8x card damage, 106 uu radius) + Fire/Shock/Corrosive DoT + Slag 2x amp.
    let mut ws = WeaponStats::new(100.0, 0.25, Some(1.0), Some(3000.0));
    ws.firing_profile.element = DamageElement::Shock;
    ws.firing_profile.impact_splash = Some(SplashSpec {
        radius: MALIWAN_PISTOL_IMPACT_SPLASH_RADIUS_UU,
        damage_scale: MALIWAN_PISTOL_IMPACT_SPLASH_SCALE,
        full_damage: true,
        falloff: Falloff::default(),
        momentum: 0.0,
        element: DamageElement::Shock,
    });
    ws.firing_profile.status = Some(StatusEffectSpec {
        element: DamageElement::Shock,
        dps: 45.0,
        duration_s: 2.0,
        base_chance: 0.20,
    });
    let mut gun = Gun::new(Ok(ws));
    gun.apply_manufacturer_feel_profile(Some("Maliwan"), WeaponFamily::Pistol);
    assert_eq!(gun.manufacturer_feel(), WeaponManufacturerFeel::Maliwan);

    // Shock vs Shield deals 2.0x; Fire vs Flesh deals 1.5x; Corrosive vs Armor deals 1.5x (Normal mode).
    let shock_vs_shield = gun
        .compute_shot_damage_against(DefenseSurface::Shield, false, false, 2.0)
        .expect("shock damage");
    assert!((shock_vs_shield - 200.0).abs() < 1e-6);
    let shock_vs_slagged_shield = gun
        .compute_shot_damage_against(DefenseSurface::Shield, true, false, 2.0)
        .expect("slagged shock damage");
    assert!((shock_vs_slagged_shield - 400.0).abs() < 1e-6);

    // StatusEffectAccumulator: apply Slag (8 s, 2x non-Slag amp) + Fire DoT vs Flesh.
    let mut acc = StatusEffectAccumulator::new();
    assert!(acc.apply(ElementalType::Slag, 0.0, Some(8.0)));
    assert!(acc.is_slagged());
    assert!((acc.slag_multiplier_for(ElementalType::Fire) - 2.0).abs() < 1e-6);
    assert!((acc.slag_multiplier_for(ElementalType::Slag) - 1.0).abs() < 1e-6);

    assert!(acc.apply(ElementalType::Fire, 30.0, Some(3.0)));
    let mut total_dot = 0.0;
    for _ in 0..30 {
        for tick in acc.step(0.1, DefenseSurface::Flesh) {
            total_dot += tick.surface_damage;
        }
    }
    assert!(total_dot > 100.0, "slagged Fire DoT on Flesh must tick substantial damage, got {total_dot}");

    // Slag honors `bNoStatusEffectChanceFalloff`: splash edge radius_scale = 0.25 keeps full chance.
    let slag_edge = evaluate_full_status_chance(&StatusProcFactors {
        base_chance_percent: 25.0,
        radius_scale: 0.25,
        element: DamageElement::Slag,
        ..StatusProcFactors::default()
    });
    assert!((slag_edge - 0.25).abs() < 1e-6);

    // Direct elemental matchup helper check.
    assert!(
        compute_elemental_damage(100.0, ElementalType::Corrosive, DefenseSurface::Armor, false, None)
            > compute_elemental_damage(100.0, ElementalType::Corrosive, DefenseSurface::Flesh, false, None)
    );
}

#[test]
fn torgue_gyrojet_accelerates_in_flight_with_explosive_splash() {
    let mut ws = WeaponStats::new(80.0, 0.30, Some(1.0), Some(4000.0));
    ws.firing_profile.fire_kind = WeaponFireKind::LightBullet;
    ws.firing_profile.speed_uu_s = 1000.0;
    ws.firing_profile.air_friction = -10.0; // Torgue AR gyrojet acceleration (`WEAPON_PROJECTILES.md:59`).
    ws.firing_profile.element = DamageElement::Explosive;
    ws.firing_profile.impact_splash = Some(SplashSpec {
        radius: 100.0,
        damage_scale: 1.0,
        full_damage: false,
        falloff: Falloff::default(),
        momentum: 10_000.0,
        element: DamageElement::Explosive,
    });
    let mut gun = Gun::new(Ok(ws));
    gun.apply_manufacturer_feel_profile(Some("Torgue"), WeaponFamily::AssaultRifle);
    assert_eq!(gun.manufacturer_feel(), WeaponManufacturerFeel::Torgue);

    let prof = gun.effective_firing_profile();
    assert_eq!(prof.fire_kind, WeaponFireKind::LightBullet);
    assert!((prof.air_friction - (-10.0)).abs() < 1e-6);
    assert!(prof.impact_splash.is_some());
    assert!((prof.speed_uu_s - 1000.0).abs() < 1e-6);

    // Spawn gyrojet into ProjectileWorld and confirm speed accelerates over flight steps with zero gravity drop.
    let col = CollisionWorld::new(Vec::new());
    let mut rng = GameRng::from_world_seed(405, ParityMode::Off);
    let mut pworld = ProjectileWorld::new();
    let mut pat_idx = 0;
    let _report = pworld.spawn_shot(
        &prof,
        [0.0, 0.0, 100.0],
        Rotator::default(),
        1,
        0.0,
        80.0,
        None,
        &mut pat_idx,
        &mut rng,
        &col,
        &[],
    );
    let v0 = pworld.active()[0].vel[0];
    for _ in 1..=6u64 {
        let _ = pworld.step(DT, &col, &[], &mut rng);
    }
    let proj = &pworld.active()[0];
    assert!(proj.vel[0] > v0 * 2.0, "Torgue gyrojet must accelerate in flight: v0={v0}, v={}", proj.vel[0]);
    assert!((proj.vel[2]).abs() < 1e-6, "Torgue gyrojet light bullet has zero gravity drop");
}

#[test]
fn jakobs_semi_auto_trigger_release_cadence_and_bandit_high_capacity_stability() {
    let col = CollisionWorld::new(Vec::new());
    let mut rng = GameRng::from_world_seed(404, ParityMode::Off);

    // 1. Jakobs Pistol: semi-auto (1 shot per press, never full-auto while held; rapid tap-release fires every press).
    let mut j_ws = WeaponStats::new(75.0, 0.06, Some(1.0), Some(3000.0));
    j_ws.clip_size = Some(6);
    j_ws.initial_clip = Some(6);
    j_ws.initial_total_ammo = Some(60);
    j_ws.firing_profile.quirks.jakobs_semi_auto = true;
    let mut jakobs = Gun::new(Ok(j_ws));
    jakobs.apply_manufacturer_feel_profile(Some("Jakobs"), WeaponFamily::Pistol);
    assert!(jakobs.is_jakobs_semi_auto());
    assert_eq!(jakobs.effective_burst_count(), 1);

    let mut held_shots = 0usize;
    for step in 1..=30u64 {
        if jakobs
            .step_combat(&col, &[], &mut rng, true, [0.0; 3], Rotator::default(), DT, step)
            .is_some()
        {
            held_shots += 1;
        }
    }
    assert_eq!(held_shots, 1, "holding trigger on Jakobs must fire exactly 1 shot");

    // Rapid press/release cadence (press every 5 steps = 0.083 s > 0.06 s fire_interval) fires on every press.
    let mut tap_shots = 0usize;
    for step in 31..=50u64 {
        let held = (step - 31) % 5 == 1;
        if jakobs
            .step_combat(&col, &[], &mut rng, held, [0.0; 3], Rotator::default(), DT, step)
            .is_some()
        {
            tap_shots += 1;
        }
    }
    assert_eq!(tap_shots, 4, "Jakobs must fire cleanly on each fresh trigger pull, got {tap_shots}");

    // 2. Bandit Assault Rifle: high-capacity magazine (1.65x scale), slower reload (1.25x), stable sustained fire.
    let mut b_ws = WeaponStats::new(20.0, 0.10, Some(1.0), Some(3000.0));
    b_ws.spread_degrees = 4.0;
    b_ws.clip_size = Some(40);
    b_ws.initial_clip = Some(40);
    b_ws.initial_total_ammo = Some(200);
    b_ws.reload_time = Some(3.0);
    let mut bandit = Gun::new(Ok(b_ws));
    let feel = bandit.apply_manufacturer_feel_profile(Some("Bandit"), WeaponFamily::AssaultRifle);
    assert_eq!(feel.manufacturer, WeaponManufacturerFeel::Bandit);
    assert_eq!(bandit.ammo().unwrap().clip_size, 66, "Bandit 1.65x mag scale on 40 -> 66");
    assert!((bandit.manufacturer_reload_scale() - 1.25).abs() < 1e-6);

    let mut shots_fired = 0usize;
    for step in 1..=500u64 {
        if bandit
            .step_combat(&col, &[], &mut rng, true, [0.0; 3], Rotator::default(), DT, step)
            .is_some()
        {
            shots_fired += 1;
            assert!(bandit.effective_total_spread_degrees().is_finite());
            assert!(bandit.bloom_degrees().is_finite());
        }
        if bandit.is_reloading() {
            break;
        }
    }
    assert_eq!(shots_fired, 66, "Bandit AR must fire full 66-round high-capacity clip before auto-reloading");
    assert!(bandit.is_reloading());
}

// ---------------------------------------------------------------------------------------------------------------
// Real-install cooked package extraction E2E test (`Startup.upk` + first-hour maps)
// ---------------------------------------------------------------------------------------------------------------

fn discover_bl2_cooked_dir() -> PathBuf {
    let mut candidates: Vec<PathBuf> = Vec::new();
    for env_key in [
        "OW_COOKED_DIR",
        "BL2_COOKED",
        "OW_BL2_ROOT",
        "OPENWILLOW_BL2",
        "BL2_ROOT",
        "BL2_GAME_DIR",
        "OW_GAME_DIR",
    ] {
        if let Ok(val) = std::env::var(env_key)
            && !val.trim().is_empty()
        {
            candidates.push(PathBuf::from(val));
        }
    }
    candidates.push(PathBuf::from(
        "/mnt/games/SteamLibrary/steamapps/common/Borderlands 2",
    ));
    if let Ok(home) = std::env::var("HOME") {
        let h = PathBuf::from(home);
        candidates.push(h.join(".steam/steam/steamapps/common/Borderlands 2"));
        candidates.push(h.join(".local/share/Steam/steamapps/common/Borderlands 2"));
    }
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
        if root.is_dir()
            && ow_core::install::resolve_or_join(root, "Startup.upk").is_ok_and(|p| p.is_file())
        {
            return root.clone();
        }
    }

    panic!(
        "Borderlands 2 installation not found. Set OW_COOKED_DIR or OW_GAME_DIR to the BL2 install root \
         (or CookedPCConsole directory) before running `--ignored` real-install tests. Checked: {candidates:?}"
    );
}

fn load_cooked_package(cooked: &Path, filename: &str) -> Package {
    let path = ow_core::install::resolve_or_join(cooked, filename)
        .unwrap_or_else(|e| panic!("failed to resolve {filename} under {}: {e}", cooked.display()));
    assert!(
        path.is_file(),
        "expected {filename} at {}",
        path.display()
    );
    let arc = Package::load(&path)
        .unwrap_or_else(|e| panic!("failed to load {}: {e}", path.display()));
    std::sync::Arc::try_unwrap(arc).unwrap_or_else(|a| (*a).clone())
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_first_hour_weapon_catalog_and_map_extraction() {
    let cooked = discover_bl2_cooked_dir();
    let startup = load_cooked_package(&cooked, "Startup.upk");

    // 1. Extract the full 33-entry WeaponFiringCatalog from Startup.upk and verify all 8 manufacturers & 6 families.
    let catalog = extract_weapon_firing_catalog_from_package(&startup, Some(&startup));
    assert_eq!(
        catalog.len(),
        33,
        "expected 33 WeaponTypeDefinition entries in Startup.upk catalog, got {}",
        catalog.len()
    );

    let mut seen_manufacturers: BTreeSet<&'static str> = BTreeSet::new();
    let mut seen_families: BTreeSet<WeaponFamily> = BTreeSet::new();
    let mut light_bullets = 0usize;
    let mut rockets = 0usize;

    for entry in catalog.iter() {
        let lower = entry.weapon_type_path.to_ascii_lowercase();
        for mfr in [
            "bandit", "dahl", "hyperion", "jakobs", "maliwan", "tediore", "torgue", "vladof",
        ] {
            if lower.contains(mfr) {
                seen_manufacturers.insert(mfr);
            }
        }
        if lower.contains("pistol") {
            seen_families.insert(WeaponFamily::Pistol);
        } else if lower.contains("smg") {
            seen_families.insert(WeaponFamily::Smg);
        } else if lower.contains("shotgun") {
            seen_families.insert(WeaponFamily::Shotgun);
        } else if lower.contains("assaultrifle") {
            seen_families.insert(WeaponFamily::AssaultRifle);
        } else if lower.contains("sniper") {
            seen_families.insert(WeaponFamily::SniperRifle);
        } else if lower.contains("launcher") {
            seen_families.insert(WeaponFamily::Launcher);
        }

        let p = &entry.profile;
        assert!(p.speed_uu_s.is_finite() && p.speed_uu_s >= 600.0, "bad speed on {}", entry.weapon_type_path);
        assert!(p.air_friction.is_finite(), "non-finite air_friction on {}", entry.weapon_type_path);
        assert!(p.gravity_scale.is_finite() && p.gravity_scale >= 0.0, "bad gravity on {}", entry.weapon_type_path);
        assert!(p.max_range_uu.is_finite() && p.max_range_uu > 0.0, "bad range on {}", entry.weapon_type_path);
        assert!(p.max_lifetime_s.is_finite() && p.max_lifetime_s > 0.0, "bad lifetime on {}", entry.weapon_type_path);
        match p.fire_kind {
            WeaponFireKind::LightBullet => light_bullets += 1,
            WeaponFireKind::RocketProjectile => rockets += 1,
            other => panic!("unexpected fire kind {other:?} on {}", entry.weapon_type_path),
        }
    }

    assert_eq!(seen_manufacturers.len(), 8, "all 8 manufacturers must be present: {seen_manufacturers:?}");
    assert_eq!(seen_families.len(), 6, "all 6 weapon families must be present: {seen_families:?}");
    assert_eq!(light_bullets, 28);
    assert_eq!(rockets, 5);

    // 2. Verify representative cooked manufacturer mechanics in Startup.upk:
    //    - Maliwan elemental pistol ExplosionOverrideDefinition across Fire / Shock / Corrosive / Slag.
    for elem in [
        DamageElement::Fire,
        DamageElement::Shock,
        DamageElement::Corrosive,
        DamageElement::Slag,
    ] {
        let mut q = WeaponPackageQuery::new("GD_Weap_Pistol.A_Weapons.WeaponType_Maliwan_Pistol");
        q.element_hint = Some(elem);
        let prof = extract_firing_profile_from_package_objects(&startup, Some(&startup), &q);
        let sp = prof.impact_splash.expect("Maliwan pistol must have impact splash");
        assert_eq!(sp.element, elem, "Maliwan pistol ExplosionOverrideDefinition element mismatch");
        assert!((sp.damage_scale - 0.80).abs() < 1e-3);
        assert!((sp.radius - 106.0).abs() < 1e-2);
    }

    //    - Vladof Minigun & Shredifier spin-up barrels (`BSM_SpinUpToFullFireRate`).
    for (barrel, expected_up, expected_down) in [
        ("GD_Weap_AssaultRifle.Barrel.AR_Barrel_Vladof_Minigun", 1.5, 1.75),
        ("GD_Weap_AssaultRifle.Barrel.AR_Barrel_Vladof_Shredifier", 0.75, 6.0),
    ] {
        let mut q = WeaponPackageQuery::new("GD_Weap_AssaultRifle.A_Weapons.WT_Vladof_AssaultRifle");
        q.barrel_part = Some(barrel);
        let prof = extract_firing_profile_from_package_objects(&startup, Some(&startup), &q);
        assert!(prof.spin_up.spins_up_to_full_rate, "{barrel} must spin up");
        assert!((prof.spin_up.start_multiplier - 3.0).abs() < 1e-3);
        assert!((prof.spin_up.spin_up_duration - expected_up).abs() < 1e-3);
        assert!((prof.spin_up.spin_down_duration - expected_down).abs() < 1e-3);
    }

    //    - Hyperion reverse recoil (`bAlternativeKickEnabled`) across all 4 Hyperion families.
    for wt in [
        "GD_Weap_Pistol.A_Weapons.WeaponType_Hyperion_Pistol",
        "GD_Weap_SMG.A_Weapons.WT_SMG_Hyperion",
        "GD_Weap_Shotgun.A_Weapons.WT_Hyperion_Shotgun",
        "GD_Weap_SniperRifles.A_Weapons.WeaponType_Hyperion_Sniper",
    ] {
        let prof = catalog.get(wt).unwrap_or_else(|| panic!("missing {wt} in catalog"));
        assert!(prof.quirks.hyperion_reverse_recoil, "{wt} must have hyperion_reverse_recoil");
    }

    // 3. Verify first-hour map packages (`Glacial_P.upk`, `SouthernShelf_P.upk`, `Ice_P.upk`) load and extract cleanly
    //    when paired with `Startup.upk` as `defaults_pkg`.
    for map_upk in ["Glacial_P.upk", "SouthernShelf_P.upk", "Ice_P.upk"] {
        let map_pkg = load_cooked_package(&cooked, map_upk);
        let map_index = WeaponPackageIndex::build(&map_pkg);
        let map_catalog = extract_weapon_firing_catalog_from_package(&map_pkg, Some(&startup));

        let wt_count = map_index.exports_of_class("WeaponTypeDefinition").len();
        let part_count = map_index.exports_of_class("WeaponPartDefinition").len();
        let fm_count = map_index.exports_of_class("FiringModeDefinition").len();
        let proj_count = map_index.exports_of_class("ProjectileDefinition").len();
        println!(
            "first-hour map {map_upk}: exports={}, WeaponTypeDefinition={wt_count}, \
             WeaponPartDefinition={part_count}, FiringModeDefinition={fm_count}, \
             ProjectileDefinition={proj_count}, catalog_entries={}",
            map_index.export_count(),
            map_catalog.len(),
        );

        for entry in map_catalog.iter() {
            let p = &entry.profile;
            assert!(p.speed_uu_s.is_finite() && p.speed_uu_s >= 0.0, "{map_upk} {}", entry.weapon_type_path);
            assert!(p.air_friction.is_finite(), "{map_upk} {}", entry.weapon_type_path);
            assert!(p.gravity_scale.is_finite() && p.gravity_scale >= 0.0, "{map_upk} {}", entry.weapon_type_path);
            assert!(p.max_range_uu.is_finite() && p.max_range_uu > 0.0, "{map_upk} {}", entry.weapon_type_path);
        }
    }
}
