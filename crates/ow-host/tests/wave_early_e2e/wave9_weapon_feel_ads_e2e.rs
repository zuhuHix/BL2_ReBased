//! Wave 9A #4 — Manufacturer Weapon Feel, Reticle Bloom/Recovery, Tediore Reload Arc & Projectile Variety E2E tests.
//!
//! AI-assisted (Antigravity / remote zuhuPC worker).
//!
//! 100% synthetic test fixtures (AGENTS.md Rule 9); verifies all 8 Borderlands 2 manufacturers' distinct firing,
//! spread, recoil, and projectile signatures, `ReticleFeedbackState` smoothing & dry-fire edge detection, Tediore
//! impact + fuse reload explosions, Torgue accelerating gyrojets, Maliwan elemental splash & trail metadata,
//! `60 Hz` / `144 Hz` / `240 Hz` framerate determinism, and strict NaN/Inf/negative-`dt` physics guards.
//! All host gun-feel and physics safety tunings exercised here are `UNVERIFIED` against running `Borderlands2.exe`
//! unless explicitly cited as live-confirmed in `weapon.rs` / `projectiles.rs`.

use ow_core::ParityMode;
use ow_core::num::sqrt_f64;
use ow_core::rand::GameRng;
use ow_core::units::Rotator;
use ow_host::loadout::WeaponFamily;
use ow_host::movement::collide::{Brush, CollisionWorld};
use ow_host::projectiles::{
    COOKED_TORGUE_AR_AIR_FRICTION, COOKED_TORGUE_AR_GYROJET_SPEED_UU_S, GrenadeDelivery, GrenadePool, GrenadeSpec,
    MAX_PROJECTILE_SPEED_UU_S, PROJECTILE_FIXED_STEP_S, ProjectileKind, ProjectileVisualStyle, ProjectileWorld,
};
use ow_host::vfx::VfxElement;
use ow_host::weapon::{
    AdsState, BarrelSpinState, DAHL_MIN_INTER_BURST_PAUSE_S, Gun, HYPERION_MIN_SPREAD_SCALE,
    MALIWAN_STATUS_PROC_BONUS_SCALE, MAX_RETICLE_KICK_DEG, MAX_RETICLE_SPREAD_DEG, PawnTarget,
    ReloadInterruptReason, ReticleFeedbackState, WeaponManufacturerFeel, WeaponStats,
    manufacturer_gun_feel_profile, tediore_scaled_throw_damage, tediore_throw_spec_for_family,
};
use ow_host::weapon_firing_data::{
    DamageElement, MAX_PROJECTILE_LIFETIME_S, MAX_SPLASH_RADIUS_UU, SplashSpec, StatusEffectSpec, TedioreThrowSpec,
    WeaponFireKind, WeaponFiringProfile,
};
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::ObjRef;

const DT_60: f64 = 1.0 / 60.0;
const DT_144: f64 = 1.0 / 144.0;
const DT_240: f64 = 1.0 / 240.0;

fn synth_pawns(count: usize) -> Vec<ObjRef> {
    let mut space = ObjectSpace::new();
    let cls = space.classes.define("Test.Wave9Pawn", None, Vec::new()).unwrap();
    (0..count)
        .map(|i| space.alloc(cls, &format!("Wave9Pawn{i}"), None, Origin::Runtime).unwrap())
        .collect()
}

fn wall_at_x(x_front: f64) -> CollisionWorld {
    let pts = [
        [x_front, -800.0, -800.0],
        [x_front + 60.0, -800.0, -800.0],
        [x_front, 800.0, -800.0],
        [x_front + 60.0, 800.0, -800.0],
        [x_front, -800.0, 800.0],
        [x_front + 60.0, -800.0, 800.0],
        [x_front, 800.0, 800.0],
        [x_front + 60.0, 800.0, 800.0],
    ];
    CollisionWorld::new(vec![Brush::from_hull(&pts, &[], 1).unwrap()])
}

fn vec3_dist(a: [f64; 3], b: [f64; 3]) -> f64 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    let dz = a[2] - b[2];
    sqrt_f64(dx * dx + dy * dy + dz * dz)
}

// ---------------------------------------------------------------------------------------------------------------
// 1. All 8 Manufacturers: Unmistakable Firing, Recoil, Spread & Projectile Signatures
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn wave9_jakobs_zero_trigger_delay_semi_auto_and_crisp_kick_recovery() {
    let empty = CollisionWorld::new(Vec::new());
    let mut rng = GameRng::from_world_seed(9001, ParityMode::Off);

    // Even with a slow nominal fire_interval (0.25 s) and burst_interval (0.50 s), Jakobs semi-auto Pistol
    // fires once per hold (never auto-fires) and fires immediately on every fresh click after trigger release.
    let mut ws = WeaponStats::new(90.0, 0.25, Some(1.0), Some(4000.0));
    ws.burst_interval = 0.50;
    ws.clip_size = Some(10);
    ws.initial_clip = Some(10);
    ws.initial_total_ammo = Some(60);
    let mut jakobs = Gun::new(Ok(ws));
    let j_prof = jakobs.apply_manufacturer_feel_profile(Some("Jakobs"), WeaponFamily::Pistol);
    let b_prof = manufacturer_gun_feel_profile(WeaponManufacturerFeel::Bandit, WeaponFamily::AssaultRifle);

    assert!(jakobs.is_jakobs_semi_auto());
    assert_eq!(jakobs.effective_burst_count(), 1);
    assert!(j_prof.kick_data.up > b_prof.kick_data.up, "Jakobs must kick crisper vertically than Bandit");
    assert!(j_prof.kick_data.speed > b_prof.kick_data.speed, "Jakobs kick snap speed must exceed Bandit");
    assert!(
        j_prof.kick_data.recovery_time < b_prof.kick_data.recovery_time,
        "Jakobs kick recovery must be faster than Bandit"
    );

    // Holding trigger across 30 frames (0.5 s) emits strictly 1 round.
    let mut held_shots = 0usize;
    for step in 1..=30u64 {
        if jakobs
            .step_combat(&empty, &[], &mut rng, true, [0.0; 3], Rotator::default(), DT_60, step)
            .is_some()
        {
            held_shots += 1;
        }
    }
    assert_eq!(held_shots, 1, "holding trigger on Jakobs must fire strictly 1 round");

    // Rapid alternating release/click every 2 frames (0.033 s << 0.25 s fire_interval): fires on EVERY fresh click!
    let mut rapid_click_shots = 0usize;
    for step in 31..=42u64 {
        let click = step % 2 == 0;
        if jakobs
            .step_combat(&empty, &[], &mut rng, click, [0.0; 3], Rotator::default(), DT_60, step)
            .is_some()
        {
            rapid_click_shots += 1;
        }
    }
    assert_eq!(
        rapid_click_shots, 6,
        "Jakobs must fire with zero trigger delay on every fresh click after release, got {rapid_click_shots}"
    );

    // Crisp kick rises right after firing and recovers back near zero quickly within 0.45 s.
    let peak_kick = jakobs.reticle_feedback().recoil_pitch_deg.abs();
    assert!(peak_kick > 0.1, "Jakobs shot must register crisp vertical kick, got {peak_kick}");
    for step in 43..=70u64 {
        let _ = jakobs.step_combat(&empty, &[], &mut rng, false, [0.0; 3], Rotator::default(), DT_60, step);
    }
    let settled_kick = jakobs.reticle_feedback().recoil_pitch_deg.abs();
    assert!(
        settled_kick < peak_kick * 0.15,
        "Jakobs crisp kick must recover rapidly: peak={peak_kick}, settled={settled_kick}"
    );
}

#[test]
fn wave9_hyperion_reverse_recoil_converges_tight_and_relaxes_smoothly_on_stop() {
    let empty = CollisionWorld::new(Vec::new());
    let mut rng = GameRng::from_world_seed(9002, ParityMode::Off);

    let mut ws = WeaponStats::new(28.0, 0.08, Some(1.0), Some(3500.0));
    ws.spread_degrees = 9.0;
    ws.clip_size = Some(32);
    ws.initial_clip = Some(32);
    ws.initial_total_ammo = Some(160);
    let mut hyp = Gun::new(Ok(ws));
    hyp.apply_manufacturer_feel_profile(Some("Hyperion"), WeaponFamily::Smg);

    let init_fb = hyp.reticle_feedback();
    assert!(init_fb.is_finite_and_clamped());
    assert_eq!(init_fb.manufacturer, WeaponManufacturerFeel::Hyperion);
    assert!((init_fb.hyperion_stabilization - 0.0).abs() < 1e-9);
    let initial_spread = init_fb.spread_degrees;

    // Sustained automatic fire strictly converges toward tight minimum spread.
    let mut shot_spreads = Vec::new();
    for step in 1..=60u64 {
        if hyp
            .step_combat(&empty, &[], &mut rng, true, [0.0; 3], Rotator::default(), DT_60, step)
            .is_some()
        {
            let fb = hyp.reticle_feedback();
            assert!(fb.is_finite_and_clamped());
            shot_spreads.push(fb.spread_degrees);
        }
    }
    assert!(shot_spreads.len() >= 10);
    for i in 1..=8 {
        assert!(
            shot_spreads[i] < shot_spreads[i - 1],
            "Hyperion spread must tighten on shot {i}: {:?}",
            &shot_spreads[..=8]
        );
    }
    let min_base = 9.0 * HYPERION_MIN_SPREAD_SCALE;
    let tight_fb = hyp.reticle_feedback();
    assert!((tight_fb.base_spread_degrees - min_base).abs() < 1e-6);
    assert!((tight_fb.hyperion_stabilization - 1.0).abs() < 1e-6);
    assert!(tight_fb.spread_degrees < initial_spread * 0.35);

    // On release, stabilization & base spread relax SMOOTHLY on every 60 Hz frame (not coarse 125ms jumps!).
    let mut prev_stab = tight_fb.hyperion_stabilization;
    let mut prev_base = tight_fb.base_spread_degrees;
    for step in 61..=70u64 {
        let _ = hyp.step_combat(&empty, &[], &mut rng, false, [0.0; 3], Rotator::default(), DT_60, step);
        let fb = hyp.reticle_feedback();
        assert!(
            fb.hyperion_stabilization < prev_stab,
            "Hyperion stabilization must relax smoothly every frame (step {step}): prev={prev_stab}, cur={}",
            fb.hyperion_stabilization
        );
        assert!(
            fb.base_spread_degrees > prev_base,
            "Hyperion base spread must relax smoothly every frame (step {step}): prev={prev_base}, cur={}",
            fb.base_spread_degrees
        );
        prev_stab = fb.hyperion_stabilization;
        prev_base = fb.base_spread_degrees;
    }

    // After full pause (2.0 s), returns cleanly to initial wide hipfire spread.
    for step in 71..=200u64 {
        let _ = hyp.step_combat(&empty, &[], &mut rng, false, [0.0; 3], Rotator::default(), DT_60, step);
    }
    let rested_fb = hyp.reticle_feedback();
    assert!(rested_fb.hyperion_stabilization < 1e-6);
    assert!((rested_fb.spread_degrees - initial_spread).abs() < 1e-4);
}

#[test]
fn wave9_dahl_ads_burst_cadence_distinct_inter_burst_pause_and_tight_stability() {
    let empty = CollisionWorld::new(Vec::new());
    let mut rng = GameRng::from_world_seed(9003, ParityMode::Off);

    // Construct Dahl AR WITHOUT manually populating `burst_interval` (stays 0.0) -> manufacturer feel still
    // enforces a crisp 3-round ADS burst with a distinct inter-burst pause and tight burst stability!
    let mut ws = WeaponStats::new(32.0, 0.08, Some(1.0), Some(4000.0));
    ws.clip_size = Some(24);
    ws.initial_clip = Some(24);
    ws.initial_total_ammo = Some(120);
    let mut dahl = Gun::new(Ok(ws.clone()));
    dahl.apply_manufacturer_feel_profile(Some("Dahl"), WeaponFamily::AssaultRifle);

    assert_eq!(dahl.effective_burst_count(), 0, "Dahl AR hipfire stays full-auto");
    dahl.set_aiming_down_sights(true);
    assert_eq!(dahl.effective_burst_count(), 3, "Dahl AR ADS switches to 3-round burst");
    assert!(
        dahl.effective_burst_interval_seconds() >= DAHL_MIN_INTER_BURST_PAUSE_S,
        "Dahl ADS burst must have a distinct inter-burst pause >= {} s, got {}",
        DAHL_MIN_INTER_BURST_PAUSE_S,
        dahl.effective_burst_interval_seconds()
    );

    // Pull trigger once in ADS -> fires exactly 3 rounds, then enters distinct inter-burst pause.
    let mut shot_times = Vec::new();
    let mut saw_burst_pause = false;
    for step in 1..=45u64 {
        let held = step == 1;
        if dahl
            .step_combat(&empty, &[], &mut rng, held, [0.0; 3], Rotator::default(), DT_60, step)
            .is_some()
        {
            shot_times.push((step as f64) * DT_60);
        }
        if dahl.is_in_burst_pause() {
            assert!(dahl.reticle_feedback().in_burst_pause);
            saw_burst_pause = true;
        }
    }
    assert_eq!(shot_times.len(), 3, "single ADS pull must fire exactly 3 burst rounds");
    assert!(saw_burst_pause, "completing 3-round Dahl ADS burst must enter distinct inter-burst pause");

    // Re-pulling immediately after the 3rd shot is blocked until the distinct inter-burst pause elapses!
    let mut dahl2 = Gun::new(Ok(ws));
    dahl2.apply_manufacturer_feel_profile(Some("Dahl"), WeaponFamily::AssaultRifle);
    dahl2.set_aiming_down_sights(true);
    let mut burst_times = Vec::new();
    for step in 1..=60u64 {
        // Re-pull trigger every other frame to measure earliest possible 2nd burst onset.
        let held = step % 2 == 1;
        if dahl2
            .step_combat(&empty, &[], &mut rng, held, [0.0; 3], Rotator::default(), DT_60, step)
            .is_some()
        {
            burst_times.push((step as f64) * DT_60);
        }
    }
    assert!(burst_times.len() >= 6, "expected at least two 3-round bursts, got {burst_times:?}");
    let intra_gap = burst_times[1] - burst_times[0];
    let inter_gap = burst_times[3] - burst_times[2];
    assert!(
        inter_gap > intra_gap * 2.0,
        "inter-burst pause ({inter_gap} s) must clearly exceed intra-burst shot gap ({intra_gap} s)"
    );

    // Tight burst stability: Dahl 3-round ADS burst accumulates strictly less bloom than 3 shots from Bandit AR.
    let mut bandit_ws = WeaponStats::new(32.0, 0.08, Some(1.0), Some(4000.0));
    bandit_ws.clip_size = Some(24);
    bandit_ws.initial_clip = Some(24);
    let mut bandit = Gun::new(Ok(bandit_ws));
    bandit.apply_manufacturer_feel_profile(Some("Bandit"), WeaponFamily::AssaultRifle);
    let mut dahl_stab = Gun::new(Ok(WeaponStats::new(32.0, 0.08, Some(1.0), Some(4000.0))));
    dahl_stab.apply_manufacturer_feel_profile(Some("Dahl"), WeaponFamily::AssaultRifle);
    dahl_stab.set_aiming_down_sights(true);
    let mut d_count = 0;
    let mut b_count = 0;
    for step in 1..=30u64 {
        if d_count < 3
            && dahl_stab
                .step_combat(&empty, &[], &mut rng, true, [0.0; 3], Rotator::default(), DT_60, step)
                .is_some()
        {
            d_count += 1;
        }
        if b_count < 3
            && bandit
                .step_combat(&empty, &[], &mut rng, true, [0.0; 3], Rotator::default(), DT_60, step)
                .is_some()
        {
            b_count += 1;
        }
    }
    assert_eq!(d_count, 3);
    assert_eq!(b_count, 3);
    assert!(
        dahl_stab.bloom_degrees() < bandit.bloom_degrees(),
        "Dahl ADS burst must stay tighter than Bandit auto: dahl={}, bandit={}",
        dahl_stab.bloom_degrees(),
        bandit.bloom_degrees()
    );
}

#[test]
fn wave9_vladof_spin_up_ramp_decay_and_weapon_swap_reset() {
    let empty = CollisionWorld::new(Vec::new());
    let mut rng = GameRng::from_world_seed(9004, ParityMode::Off);

    let mut ws = WeaponStats::new(22.0, 0.10, Some(1.0), Some(3500.0));
    ws.clip_size = Some(50);
    ws.initial_clip = Some(50);
    ws.initial_total_ammo = Some(200);
    let mut vladof = Gun::new(Ok(ws));
    vladof.apply_manufacturer_feel_profile(Some("Vladof"), WeaponFamily::AssaultRifle);

    assert_eq!(vladof.barrel_spin_state(), BarrelSpinState::Idle);
    let cold_interval = vladof.effective_fire_interval_seconds();
    let mut prev_spin = 0.0;
    for step in 1..=60u64 {
        let _ = vladof.step_combat(&empty, &[], &mut rng, true, [0.0; 3], Rotator::default(), DT_60, step);
        let cur_spin = vladof.reticle_feedback().barrel_spin_percent;
        assert!(cur_spin >= prev_spin, "Vladof spin must ramp monotonically while firing");
        prev_spin = cur_spin;
    }
    assert_eq!(vladof.barrel_spin_state(), BarrelSpinState::FullySpunUp);
    assert!(
        vladof.effective_fire_interval_seconds() < cold_interval * 0.65,
        "Vladof spun-up interval must be dramatically faster than cold interval"
    );

    // Release -> smooth spin-down decay.
    let mut decay_prev = vladof.spin_percent();
    for step in 61..=80u64 {
        let _ = vladof.step_combat(&empty, &[], &mut rng, false, [0.0; 3], Rotator::default(), DT_60, step);
        let cur = vladof.spin_percent();
        assert!(cur < decay_prev, "Vladof spin must decay smoothly on release");
        decay_prev = cur;
    }
    assert_eq!(vladof.barrel_spin_state(), BarrelSpinState::SpinningDown);

    // WeaponSwap resets remaining spin cleanly to Idle (0.0).
    let _ = vladof.interrupt_for_action(ReloadInterruptReason::WeaponSwap);
    assert_eq!(vladof.barrel_spin_state(), BarrelSpinState::Idle);
    assert!((vladof.spin_percent() - 0.0).abs() < 1e-9);
    assert!((vladof.reticle_feedback().barrel_spin_percent - 0.0).abs() < 1e-9);
}

#[test]
fn wave9_tediore_reload_arc_mag_scaling_impact_and_fuse_explosions() {
    let pawns = synth_pawns(2);
    let (target_a, target_b) = (pawns[0], pawns[1]);
    let mut rng = GameRng::from_world_seed(9005, ParityMode::Off);
    let empty = CollisionWorld::new(Vec::new());

    // 1. Linear remaining_ammo * per_bullet_scale damage helper & per-family throw spec wiring.
    assert!((tediore_scaled_throw_damage(12, 35.0) - 420.0).abs() < 1e-9);
    assert!((tediore_scaled_throw_damage(0, 35.0) - 0.0).abs() < 1e-9);
    assert!((tediore_scaled_throw_damage(-4, 35.0) - 0.0).abs() < 1e-9);
    assert!((tediore_scaled_throw_damage(8, f64::NAN) - 0.0).abs() < 1e-9);

    let mut ws = WeaponStats::new(35.0, 0.10, Some(1.0), Some(3000.0));
    ws.clip_size = Some(16);
    ws.initial_clip = Some(12);
    ws.initial_total_ammo = Some(64);
    ws.reload_time = Some(1.8);
    let mut smg = Gun::new(Ok(ws));
    smg.apply_manufacturer_feel_profile(Some("Tediore"), WeaponFamily::Smg);
    let (started, req_opt) = smg.begin_reload_with_throw();
    assert!(started);
    let req_12 = req_opt.expect("Tediore SMG mid-mag reload must emit throw request");
    assert_eq!(req_12.rounds_left, 12);
    assert!((req_12.live_total_damage() - tediore_scaled_throw_damage(12, 35.0)).abs() < 1e-6);
    // Uses per-family SMG throw spec (radius 160 uu, full_damage = true, upward_velocity_bonus = 180).
    let expected_smg = tediore_throw_spec_for_family(WeaponFamily::Smg);
    assert!((req_12.spec.splash_radius - expected_smg.splash_radius).abs() < 1e-6);
    assert_eq!(req_12.spec.full_damage, expected_smg.full_damage);

    // 2. Impact detonation scales directly with remaining mag bullets (12 rounds vs 4 rounds = 3x damage!).
    let mut pw = ProjectileWorld::new();
    let wall = wall_at_x(300.0);
    let near_wall = [PawnTarget::cylinder(target_a, [295.0, 40.0, 80.0], 20.0, 60.0)];

    let mut run_impact_splash = |rounds_left: i32| -> f64 {
        pw.clear();
        let spec = tediore_throw_spec_for_family(WeaponFamily::Smg);
        let id = pw
            .spawn_tediore_throw_with_scale_and_fuse(
                &spec,
                [0.0, 0.0, 90.0],
                [1.0, 0.0, 0.0],
                rounds_left,
                35.0,
                3.0,
                DamageElement::Explosive,
                None,
                None,
            )
            .expect("tediore throw spawned");
        assert_eq!(pw.active()[0].kind, ProjectileKind::ThrownWeapon);
        for _ in 0..30 {
            let rep = pw.step(DT_60, &wall, &near_wall, &mut rng);
            if let Some(hit) = rep.splash_hits.iter().find(|h| h.projectile_id == id) {
                assert_eq!(rep.explosions.len(), 1, "Tediore impact must trigger explosion VFX");
                return hit.damage;
            }
        }
        panic!("Tediore throw with {rounds_left} rounds never hit wall");
    };

    let splash_12 = run_impact_splash(12);
    let splash_4 = run_impact_splash(4);
    assert!((splash_12 - 210.0).abs() < 1e-4, "12 * 35 * 0.5 splash expected 210, got {splash_12}");
    assert!((splash_4 - 70.0).abs() < 1e-4, "4 * 35 * 0.5 splash expected 70, got {splash_4}");
    assert!((splash_12 / splash_4 - 3.0).abs() < 1e-6);

    // 3. Mid-air fuse expiry detonation: thrown gun that hits NO wall still detonates with explosive splash on fuse!
    pw.clear();
    let fuse_spec = TedioreThrowSpec {
        enabled: true,
        speed: 600.0,
        gravity_scale: 0.50,
        splash_radius: 200.0,
        direct_fraction: 0.5,
        splash_fraction: 0.5,
        upward_velocity_bonus: 150.0,
        full_damage: true,
    };
    let fuse_id = pw
        .spawn_tediore_throw_with_scale_and_fuse(
            &fuse_spec,
            [0.0, 0.0, 200.0],
            [1.0, 0.0, 0.0],
            8,
            50.0,
            0.50, // Short 0.50 s fuse -> lands near x = 300, z = 200 + 150*0.5 - 0.5*500*0.25 = 212.5
            DamageElement::Fire,
            None,
            None,
        )
        .expect("fused Tediore throw spawned");
    let fuse_bystander = [PawnTarget::cylinder(target_b, [300.0, 60.0, 212.5], 20.0, 60.0)];

    let mut fuse_explosion = None;
    let mut fuse_splash_dmg = 0.0;
    let mut fuse_expired = false;
    for _ in 0..40 {
        let rep = pw.step(DT_60, &empty, &fuse_bystander, &mut rng);
        if let Some(exp) = rep.explosions.first().copied() {
            fuse_explosion = Some(exp);
        }
        for sh in &rep.splash_hits {
            if sh.projectile_id == fuse_id && sh.target == target_b {
                fuse_splash_dmg += sh.damage;
            }
        }
        if rep.expired_ids.contains(&fuse_id) {
            fuse_expired = true;
            break;
        }
    }
    assert!(fuse_expired, "Tediore throw must expire cleanly at 0.50 s fuse");
    let exp = fuse_explosion.expect("Tediore throw MUST emit explosive splash VFX on fuse expiry");
    assert_eq!(exp.element, DamageElement::Fire);
    assert_eq!(exp.kind, ProjectileKind::ThrownWeapon);
    assert!((fuse_splash_dmg - 200.0).abs() < 1e-4, "8 * 50 * 0.5 splash expected 200, got {fuse_splash_dmg}");
    assert!(pw.is_empty());
}

#[test]
fn wave9_torgue_gyrojet_acceleration_splash_and_maliwan_elemental_proc_and_trails() {
    let pawns = synth_pawns(2);
    let (enemy_a, enemy_b) = (pawns[0], pawns[1]);
    let wall = wall_at_x(450.0);
    let mut rng = GameRng::from_world_seed(9006, ParityMode::Off);
    let mut pat_idx = 0;

    // 1. Torgue synthetic weapon automatically configures accelerating gyrojet + explosive splash!
    let mut torgue_ws = WeaponStats::new(85.0, 0.25, Some(1.0), Some(4000.0));
    torgue_ws.clip_size = Some(20);
    torgue_ws.initial_clip = Some(20);
    let mut torgue = Gun::new(Ok(torgue_ws));
    torgue.apply_manufacturer_feel_profile(Some("Torgue"), WeaponFamily::AssaultRifle);
    let torgue_prof = torgue.effective_firing_profile();
    assert_eq!(torgue_prof.fire_kind, WeaponFireKind::LightBullet);
    assert!((torgue_prof.speed_uu_s - COOKED_TORGUE_AR_GYROJET_SPEED_UU_S).abs() < 1e-6);
    assert!((torgue_prof.air_friction - COOKED_TORGUE_AR_AIR_FRICTION).abs() < 1e-6);
    assert_eq!(torgue_prof.element, DamageElement::Explosive);
    assert!(torgue_prof.impact_splash.is_some());

    let mut pw = ProjectileWorld::new();
    let targets = [PawnTarget::cylinder(enemy_a, [440.0, 35.0, 80.0], 20.0, 60.0)];
    pw.spawn_shot(
        &torgue_prof,
        [0.0, 0.0, 80.0],
        Rotator::default(),
        1,
        0.0,
        85.0,
        None,
        &mut pat_idx,
        &mut rng,
        &wall,
        &targets,
    );
    let v0 = pw.active()[0].vel[0];
    let torgue_meta = pw.active()[0].elemental_trail_metadata();
    assert_eq!(torgue_meta.visual_style, ProjectileVisualStyle::TorgueGyrojet);
    assert!(torgue_meta.has_smoke_trail, "Torgue gyrojet must emit propellant smoke trail metadata");

    let mut accelerated = false;
    let mut detonated = false;
    let mut prev_v = v0;
    for _ in 0..60 {
        let rep = pw.step(DT_60, &wall, &targets, &mut rng);
        if let Some(p) = pw.active().first() {
            assert!(p.vel[0] > prev_v, "Torgue gyrojet must accelerate monotonically in flight");
            prev_v = p.vel[0];
            accelerated = true;
        }
        if !rep.explosions.is_empty() {
            assert_eq!(rep.explosions[0].element, DamageElement::Explosive);
            assert!(!rep.splash_hits.is_empty(), "Torgue gyrojet impact must deal explosive splash");
            detonated = true;
            break;
        }
    }
    assert!(accelerated && detonated, "Torgue gyrojet must accelerate and detonate on impact");

    // 2. Maliwan elemental splash projectile + clean +30% elemental proc bonus + distinct elemental trails!
    let mut maliwan_ws = WeaponStats::new(60.0, 0.22, Some(1.0), Some(3500.0));
    maliwan_ws.firing_profile.element = DamageElement::Shock;
    maliwan_ws.firing_profile.status = Some(StatusEffectSpec {
        element: DamageElement::Shock,
        dps: 40.0,
        duration_s: 2.0,
        base_chance: 0.20,
    });
    let mut maliwan = Gun::new(Ok(maliwan_ws.clone()));
    maliwan.apply_manufacturer_feel_profile(Some("Maliwan"), WeaponFamily::Pistol);
    let mut non_maliwan = Gun::new(Ok(maliwan_ws));
    non_maliwan.apply_manufacturer_feel_profile(Some("Dahl"), WeaponFamily::Pistol);

    assert!((maliwan.manufacturer_status_chance_scale() - MALIWAN_STATUS_PROC_BONUS_SCALE).abs() < 1e-9);
    let m_chance = maliwan.effective_elemental_status_chance(1.0, 1.0);
    let d_chance = non_maliwan.effective_elemental_status_chance(1.0, 1.0);
    assert!(
        (m_chance - d_chance * MALIWAN_STATUS_PROC_BONUS_SCALE).abs() < 1e-6,
        "Maliwan must apply clean elemental proc bonus: maliwan={m_chance}, dahl={d_chance}"
    );

    let m_prof = maliwan.effective_firing_profile();
    assert_eq!(m_prof.fire_kind, WeaponFireKind::LightBullet);
    assert!(m_prof.impact_splash.is_some(), "Maliwan elemental pistol must carry impact splash");

    // Verify all 4 Maliwan elemental trail colors are distinct and carry elemental splash aura metadata.
    let empty = CollisionWorld::new(Vec::new());
    let mut seen_rgbs: Vec<[f32; 3]> = Vec::new();
    for elem in [
        DamageElement::Fire,
        DamageElement::Shock,
        DamageElement::Corrosive,
        DamageElement::Slag,
    ] {
        pw.clear();
        let prof = WeaponFiringProfile::maliwan_elemental_splash(elem, 2400.0, 106.0, 0.80, None);
        pw.spawn_shot(
            &prof,
            [0.0, 0.0, 80.0],
            Rotator::default(),
            1,
            0.0,
            60.0,
            None,
            &mut pat_idx,
            &mut rng,
            &empty,
            &[],
        );
        let vis = pw.active_visuals();
        assert_eq!(vis.len(), 1);
        let meta = vis[0].elemental_trail_metadata();
        assert_eq!(meta.element, elem);
        assert_eq!(meta.visual_style, ProjectileVisualStyle::ElementalPlasma);
        assert!(meta.has_elemental_splash_aura);
        assert!(!meta.has_smoke_trail);
        assert!(!seen_rgbs.contains(&meta.trail_rgb), "element {elem:?} trail color must be unique");
        seen_rgbs.push(meta.trail_rgb);
    }

    // Confirm Maliwan elemental splash impacts nearby enemy with full splash damage.
    pw.clear();
    let shock_prof = WeaponFiringProfile::maliwan_elemental_splash(DamageElement::Shock, 2400.0, 106.0, 0.80, None);
    let m_targets = [PawnTarget::cylinder(enemy_b, [440.0, 80.0, 80.0], 20.0, 60.0)];
    pw.spawn_shot(
        &shock_prof,
        [0.0, 0.0, 80.0],
        Rotator::default(),
        1,
        0.0,
        100.0,
        None,
        &mut pat_idx,
        &mut rng,
        &wall,
        &m_targets,
    );
    let mut got_shock_splash = false;
    for _ in 0..30 {
        let rep = pw.step(DT_60, &wall, &m_targets, &mut rng);
        if let Some(sh) = rep.splash_hits.first() {
            assert_eq!(sh.element, DamageElement::Shock);
            assert!((sh.damage - 80.0).abs() < 1e-4, "Maliwan 0.8x full_damage splash expected 80, got {}", sh.damage);
            got_shock_splash = true;
            break;
        }
    }
    assert!(got_shock_splash, "Maliwan elemental projectile must deal full elemental splash on wall impact");
}

#[test]
fn wave9_bandit_oversized_magazine_slower_reload_and_steady_automatic_recoil() {
    let empty = CollisionWorld::new(Vec::new());
    let mut rng = GameRng::from_world_seed(9007, ParityMode::Off);

    let mut base_ws = WeaponStats::new(24.0, 0.09, Some(1.0), Some(3500.0));
    base_ws.spread_degrees = 4.5;
    base_ws.clip_size = Some(30);
    base_ws.initial_clip = Some(30);
    base_ws.initial_total_ammo = Some(200);
    base_ws.reload_time = Some(2.4);

    let mut bandit = Gun::new(Ok(base_ws.clone()));
    bandit.apply_manufacturer_feel_profile(Some("Bandit"), WeaponFamily::AssaultRifle);
    let mut std_gun = Gun::new(Ok(base_ws));
    std_gun.apply_manufacturer_feel_profile(None, WeaponFamily::AssaultRifle);

    let bandit_clip = bandit.ammo().unwrap().clip_size;
    let std_clip = std_gun.ammo().unwrap().clip_size;
    assert!(
        bandit_clip >= (std_clip as f64 * 1.6) as i32,
        "Bandit magazine ({bandit_clip}) must be dramatically oversized vs standard ({std_clip})"
    );
    assert!(bandit.manufacturer_reload_scale() > 1.2);

    // Fire steady full-auto magazine and assert every frame stays finite & clamped.
    let mut shots = 0usize;
    for step in 1..=400u64 {
        if bandit
            .step_combat(&empty, &[], &mut rng, true, [0.0; 3], Rotator::default(), DT_60, step)
            .is_some()
        {
            shots += 1;
        }
        let fb = bandit.reticle_feedback();
        assert!(fb.is_finite_and_clamped());
        if bandit.is_reloading() {
            break;
        }
    }
    assert_eq!(shots as i32, bandit_clip, "Bandit must fire full oversized magazine cleanly");
    let bandit_reload_dur = bandit.reload_state().unwrap().duration;
    assert!(
        bandit_reload_dur > 2.4 * 1.2,
        "Bandit reload ({bandit_reload_dur} s) must be slower than 2.4 s base"
    );
}

// ---------------------------------------------------------------------------------------------------------------
// 2. Smooth Reticle Spread, ADS Blend, Recoil State & Dry-Fire Click Edge Detection
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn wave9_reticle_feedback_ads_blend_and_dry_fire_edge_detection_no_held_spam() {
    let empty = CollisionWorld::new(Vec::new());
    let mut rng = GameRng::from_world_seed(9008, ParityMode::Off);

    // Dry weapon: clip = 0, reserve = 0.
    let mut ws = WeaponStats::new(35.0, 0.12, Some(1.0), Some(3000.0));
    ws.spread_degrees = 3.5;
    ws.clip_size = Some(10);
    ws.initial_clip = Some(0);
    ws.initial_total_ammo = Some(0);
    let mut gun = Gun::new(Ok(ws));
    gun.apply_manufacturer_feel_profile(Some("Dahl"), WeaponFamily::Pistol);

    // Frame 1: trigger pulled on empty mag -> dry_fire_clicked == true (count = 1).
    assert!(
        gun.step_combat(&empty, &[], &mut rng, true, [0.0; 3], Rotator::default(), DT_60, 1)
            .is_none()
    );
    assert!(gun.dry_fire_clicked(), "first pull on empty mag must emit rising-edge dry-fire click");
    assert!(gun.reticle_feedback().dry_fire_clicked);
    assert_eq!(gun.dry_fire_click_count(), 1);

    // Frames 2..=120: trigger HELD continuously -> MUST NOT spam dry-fire clicks!
    for step in 2..=120u64 {
        assert!(
            gun.step_combat(&empty, &[], &mut rng, true, [0.0; 3], Rotator::default(), DT_60, step)
                .is_none()
        );
        assert!(
            !gun.dry_fire_clicked(),
            "held trigger on empty mag must NEVER spam dry_fire_clicked (frame {step})"
        );
        assert!(!gun.reticle_feedback().dry_fire_clicked);
    }
    assert_eq!(gun.dry_fire_click_count(), 1);

    // Frame 121: release trigger -> still false. Frame 122: fresh pull -> emits 2nd single-frame click!
    let _ = gun.step_combat(&empty, &[], &mut rng, false, [0.0; 3], Rotator::default(), DT_60, 121);
    assert!(!gun.dry_fire_clicked());
    let _ = gun.step_combat(&empty, &[], &mut rng, true, [0.0; 3], Rotator::default(), DT_60, 122);
    assert!(gun.dry_fire_clicked(), "fresh trigger pull after release must emit a new dry-fire click");
    assert_eq!(gun.dry_fire_click_count(), 2);
    let _ = gun.step_combat(&empty, &[], &mut rng, true, [0.0; 3], Rotator::default(), DT_60, 123);
    assert!(!gun.dry_fire_clicked());

    // During an active reload, pulling the trigger must NOT trigger a dry-fire click!
    gun.sync_ammo(0, Some(20));
    assert!(gun.begin_reload());
    let _ = gun.step_combat(&empty, &[], &mut rng, false, [0.0; 3], Rotator::default(), DT_60, 124);
    let _ = gun.step_combat(&empty, &[], &mut rng, true, [0.0; 3], Rotator::default(), DT_60, 125);
    assert!(!gun.dry_fire_clicked(), "pulling trigger while reloading must not emit dry-fire click");
    assert_eq!(gun.dry_fire_click_count(), 2);

    // Smooth ADS blend narrows reticle spread smoothly from hipfire -> ADS, and ReticleFeedbackState clamps extremes.
    let mut ads = AdsState::new(WeaponFamily::AssaultRifle);
    let mut live_ws = WeaponStats::new(30.0, 0.10, Some(1.0), Some(3000.0));
    live_ws.spread_degrees = 4.0;
    let mut live_gun = Gun::new(Ok(live_ws));
    live_gun.apply_manufacturer_feel_profile(Some("Dahl"), WeaponFamily::AssaultRifle);
    // Fire 3 hipfire shots to build bloom + recoil.
    for step in 1..=20u64 {
        let _ = live_gun.step_combat(&empty, &[], &mut rng, true, [0.0; 3], Rotator::default(), DT_60, step);
    }
    let hip_fb = live_gun.reticle_feedback_with_ads(&ads);
    assert!((hip_fb.ads_blend - 0.0).abs() < 1e-6);
    assert!(hip_fb.bloom_degrees > 1.0);
    assert!(hip_fb.spread_degrees > hip_fb.base_spread_degrees);

    ads.set_aiming(true);
    let mut prev_ads = 0.0f32;
    let mut prev_spread = hip_fb.spread_degrees;
    for _ in 0..12 {
        ads.step(DT_60 as f32);
        live_gun.sync_ads_blend(ads.aiming, ads.zoom_effect());
        let fb = live_gun.reticle_feedback_with_ads(&ads);
        assert!(fb.is_finite_and_clamped());
        assert!(fb.ads_blend >= prev_ads);
        assert!(fb.spread_degrees <= prev_spread + 1e-9);
        prev_ads = fb.ads_blend;
        prev_spread = fb.spread_degrees;
    }
    assert!((prev_ads - 1.0).abs() < 1e-4);
    assert!(
        (prev_spread - live_gun.effective_spread_degrees()).abs() < 1e-4,
        "full ADS collapses bloom cone so spread converges to base spread"
    );

    // Extreme/non-finite sanitization guard on ReticleFeedbackState.
    let mut corrupt = ReticleFeedbackState::default();
    corrupt.spread_degrees = 9999.0;
    corrupt.bloom_degrees = f64::NAN;
    corrupt.ads_blend = 5.0;
    corrupt.recoil_pitch_deg = f64::INFINITY;
    corrupt.recoil_yaw_deg = -500.0;
    let clean = corrupt.sanitized();
    assert!(clean.is_finite_and_clamped());
    assert!((clean.spread_degrees - MAX_RETICLE_SPREAD_DEG).abs() < 1e-9);
    assert!((clean.bloom_degrees - 0.0).abs() < 1e-9);
    assert!((clean.ads_blend - 1.0).abs() < 1e-6);
    assert!((clean.recoil_pitch_deg - 0.0).abs() < 1e-9);
    assert!((clean.recoil_yaw_deg - (-MAX_RETICLE_KICK_DEG)).abs() < 1e-9);
}

// ---------------------------------------------------------------------------------------------------------------
// 3. 60 Hz / 144 Hz / 240 Hz Framerate Consistency Across Weapons, Reticle & Projectiles
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn wave9_framerate_consistency_60hz_144hz_240hz_projectiles_reticle_and_manufacturers() {
    let empty = CollisionWorld::new(Vec::new());

    // 1. Ballistic Tediore throw arc (trapezoidal gravity integrator): exact across 60 / 144 / 240 Hz!
    let sim_tediore = |hz: usize| -> ([f64; 3], [f64; 3]) {
        let dt = 1.0 / (hz as f64);
        let mut pw = ProjectileWorld::new();
        let mut rng = GameRng::from_world_seed(9100, ParityMode::Off);
        let spec = tediore_throw_spec_for_family(WeaponFamily::Pistol);
        pw.spawn_tediore_throw(
            &spec,
            [0.0, 0.0, 120.0],
            [1.0, 0.0, 0.0],
            40.0,
            10,
            DamageElement::Explosive,
            None,
            None,
        )
        .expect("tediore spawned");
        for _ in 0..hz {
            let _ = pw.step(dt, &empty, &[], &mut rng);
        }
        (pw.active()[0].pos, pw.active()[0].vel)
    };
    let (ted_pos_60, ted_vel_60) = sim_tediore(60);
    let (ted_pos_144, ted_vel_144) = sim_tediore(144);
    let (ted_pos_240, ted_vel_240) = sim_tediore(240);
    assert!(vec3_dist(ted_pos_60, ted_pos_144) < 1e-6, "60Hz vs 144Hz Tediore pos drift");
    assert!(vec3_dist(ted_pos_60, ted_pos_240) < 1e-6, "60Hz vs 240Hz Tediore pos drift");
    assert!(vec3_dist(ted_vel_60, ted_vel_144) < 1e-6, "60Hz vs 144Hz Tediore vel drift");
    assert!(vec3_dist(ted_vel_60, ted_vel_240) < 1e-6, "60Hz vs 240Hz Tediore vel drift");

    // 2. Torgue accelerating gyrojet via `step_fixed(..., PROJECTILE_FIXED_STEP_S, ...)`: exact across 60/144/240 Hz!
    let sim_gyrojet_fixed = |hz: usize| -> ([f64; 3], [f64; 3]) {
        let dt = 1.0 / (hz as f64);
        let mut pw = ProjectileWorld::new();
        let mut rng = GameRng::from_world_seed(9101, ParityMode::Off);
        let mut pat = 0;
        let prof = WeaponFiringProfile::torgue_gyrojet(1000.0, -10.0, 120.0, 1.0);
        pw.spawn_shot(
            &prof,
            [0.0, 0.0, 100.0],
            Rotator::default(),
            1,
            0.0,
            80.0,
            None,
            &mut pat,
            &mut rng,
            &empty,
            &[],
        );
        // Simulate 0.5 s = 30 fixed 60 Hz ticks at hz frames/sec.
        let frames = hz / 2;
        for _ in 0..frames {
            let _ = pw.step_fixed(dt, PROJECTILE_FIXED_STEP_S, &empty, &[], &mut rng);
        }
        (pw.active()[0].pos, pw.active()[0].vel)
    };
    let (g_pos_60, g_vel_60) = sim_gyrojet_fixed(60);
    let (g_pos_144, g_vel_144) = sim_gyrojet_fixed(144);
    let (g_pos_240, g_vel_240) = sim_gyrojet_fixed(240);
    assert!(vec3_dist(g_pos_60, g_pos_144) < 1e-6, "60Hz vs 144Hz fixed gyrojet pos drift");
    assert!(vec3_dist(g_pos_60, g_pos_240) < 1e-6, "60Hz vs 240Hz fixed gyrojet pos drift");
    assert!(vec3_dist(g_vel_60, g_vel_144) < 1e-6, "60Hz vs 144Hz fixed gyrojet vel drift");
    assert!(vec3_dist(g_vel_60, g_vel_240) < 1e-6, "60Hz vs 240Hz fixed gyrojet vel drift");

    // 3. Airborne Lobbed Grenade arc (`GrenadePool::step`): consistent across 60 / 144 / 240 Hz!
    let sim_grenade = |hz: usize| -> [f32; 3] {
        let dt = 1.0 / (hz as f32);
        let mut pool = GrenadePool::new().with_floor_z(-100_000.0);
        pool.throw_grenade([0.0, 0.0, 500.0], [1.0, 0.0, 0.0], GrenadeSpec::default())
            .expect("grenade thrown");
        for _ in 0..hz {
            let _ = pool.step(dt, &[], |_, _| None);
        }
        pool.active()[0].pos
    };
    let gr_60 = sim_grenade(60);
    let gr_144 = sim_grenade(144);
    let gr_240 = sim_grenade(240);
    for axis in 0..3 {
        assert!((gr_60[axis] - gr_144[axis]).abs() < 0.05, "grenade 60 vs 144 axis {axis}");
        assert!((gr_60[axis] - gr_240[axis]).abs() < 0.05, "grenade 60 vs 240 axis {axis}");
    }

    // 4. ReticleFeedbackState exponential smoother + Hyperion relaxation + Vladof spin: consistent across 60/144/240 Hz!
    let sim_reticle_and_mfr = |hz: usize| -> (f64, f64, f64, f32) {
        let dt = 1.0 / (hz as f64);
        let mut target = ReticleFeedbackState::default();
        target.spread_degrees = 12.0;
        target.ads_blend = 1.0;
        let mut smoothed = ReticleFeedbackState::default();
        for _ in 0..(hz / 4) {
            smoothed.step_toward(target, dt);
        }

        // Hyperion relaxation over 0.50 s after 8 shots.
        let mut rng = GameRng::from_world_seed(9102, ParityMode::Off);
        let mut h_ws = WeaponStats::new(25.0, 0.05, Some(1.0), Some(3000.0));
        h_ws.spread_degrees = 8.0;
        let mut hyp = Gun::new(Ok(h_ws));
        hyp.apply_manufacturer_feel_profile(Some("Hyperion"), WeaponFamily::Smg);
        for s in 1..=8u64 {
            let _ = hyp.step_combat(&empty, &[], &mut rng, true, [0.0; 3], Rotator::default(), 0.06, s);
        }
        for s in 1..=(hz / 2) {
            let _ = hyp.step_combat(&empty, &[], &mut rng, false, [0.0; 3], Rotator::default(), dt, 100 + s as u64);
        }

        // Vladof spin-up over 0.45 s (half of 0.9 s ramp).
        let v_ws = WeaponStats::new(20.0, 0.10, Some(1.0), Some(3000.0));
        let mut vladof = Gun::new(Ok(v_ws));
        vladof.apply_manufacturer_feel_profile(Some("Vladof"), WeaponFamily::AssaultRifle);
        let v_steps = (hz as f64 * 0.45) as usize;
        for s in 1..=v_steps {
            let _ = vladof.step_combat(&empty, &[], &mut rng, true, [0.0; 3], Rotator::default(), dt, s as u64);
        }

        // AdsState smooth raise over 0.10 s (half of 0.20 s raise).
        let mut ads = AdsState::new(WeaponFamily::Pistol);
        ads.set_aiming(true);
        let ads_steps = (hz as f64 * 0.10) as usize;
        for _ in 0..ads_steps {
            ads.step(dt as f32);
        }

        (smoothed.spread_degrees, hyp.hyperion_stabilization(), vladof.spin_percent(), ads.blend)
    };
    let (ret_60, hyp_60, vla_60, ads_60) = sim_reticle_and_mfr(60);
    let (ret_144, hyp_144, vla_144, ads_144) = sim_reticle_and_mfr(144);
    let (ret_240, hyp_240, vla_240, ads_240) = sim_reticle_and_mfr(240);
    assert!((ret_60 - ret_144).abs() < 1e-6 && (ret_60 - ret_240).abs() < 1e-6);
    assert!((hyp_60 - hyp_144).abs() < 1e-6 && (hyp_60 - hyp_240).abs() < 1e-6);
    assert!((vla_60 - vla_144).abs() < 0.02 && (vla_60 - vla_240).abs() < 0.02);
    assert!((ads_60 - ads_144).abs() < 0.04 && (ads_60 - ads_240).abs() < 0.04);
}

// ---------------------------------------------------------------------------------------------------------------
// 4. Projectile Lifetime Caps, Splash-Radius Bounds & NaN / Inf / Negative dt Safety
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn wave9_physics_bounds_lifetime_caps_and_nan_inf_negative_dt_safety() {
    let empty = CollisionWorld::new(Vec::new());
    let mut rng = GameRng::from_world_seed(9200, ParityMode::Off);
    let mut pat = 0;

    // 1. Corrupt firing profile with huge lifetime, infinite splash radius, NaN friction/gravity is strictly clamped.
    let mut bad_prof = WeaponFiringProfile::default_hitscan();
    bad_prof.fire_kind = WeaponFireKind::LightBullet;
    bad_prof.speed_uu_s = 1e12;
    bad_prof.air_friction = -9999.0;
    bad_prof.gravity_scale = f64::INFINITY;
    bad_prof.max_lifetime_s = 1e9;
    bad_prof.impact_splash = Some(SplashSpec {
        radius: 1e9,
        damage_scale: f64::NAN,
        full_damage: false,
        falloff: ow_combat::firing::Falloff {
            max_damage_radius: f64::NAN,
            min_damage_radius: -5.0,
            min_damage_percent: 2.0,
        },
        momentum: f64::INFINITY,
        element: DamageElement::Explosive,
    });
    let clean_prof = bad_prof.sanitized();
    assert!(clean_prof.speed_uu_s <= MAX_PROJECTILE_SPEED_UU_S);
    assert!((clean_prof.max_lifetime_s - MAX_PROJECTILE_LIFETIME_S).abs() < 1e-9);
    let sp = clean_prof.impact_splash.expect("positive splash radius clamped, not dropped");
    assert!((sp.radius - MAX_SPLASH_RADIUS_UU).abs() < 1e-9);
    assert!(sp.damage_scale.is_finite() && sp.momentum.is_finite());

    // Spawning raw bad_prof directly into ProjectileWorld still enforces strict caps & expires by MAX_PROJECTILE_LIFETIME_S!
    let mut pw = ProjectileWorld::new();
    let rep_spawn = pw.spawn_shot(
        &bad_prof,
        [0.0, 0.0, 100.0],
        Rotator::default(),
        1,
        f64::NAN,
        50.0,
        None,
        &mut pat,
        &mut rng,
        &empty,
        &[],
    );
    assert_eq!(rep_spawn.spawned_ids.len(), 1);
    assert!(pw.active()[0].max_lifetime_s <= MAX_PROJECTILE_LIFETIME_S);
    assert!(pw.active()[0].splash.unwrap().radius <= MAX_SPLASH_RADIUS_UU);

    // Non-finite / negative / zero dt calls on ProjectileWorld must be safe no-ops leaving state finite.
    for bad_dt in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1.0, -DT_60, 0.0] {
        let r1 = pw.step(bad_dt, &empty, &[], &mut rng);
        assert!(r1.direct_hits.is_empty() && r1.expired_ids.is_empty());
        let r2 = pw.step_fixed(bad_dt, PROJECTILE_FIXED_STEP_S, &empty, &[], &mut rng);
        assert!(r2.direct_hits.is_empty() && r2.expired_ids.is_empty());
        assert!(pw.active()[0].pos.iter().all(|v| v.is_finite()));
        assert!(pw.active()[0].vel.iter().all(|v| v.is_finite()));
    }

    // Giant hitch dt (50.0 s) is clamped & substepped safely -> projectile expires cleanly at MAX_PROJECTILE_LIFETIME_S.
    let hitch_rep = pw.step(50.0, &empty, &[], &mut rng);
    assert_eq!(hitch_rep.expired_ids.len(), 1);
    assert!(pw.is_empty());

    // 2. GrenadeSpec blast_radius_uu upper cap & NaN/Inf/negative dt safety on GrenadePool.
    let bad_gren = GrenadeSpec {
        damage: 100.0,
        blast_radius_uu: 1e12,
        fuse_time_s: 999.0,
        element: VfxElement::Explosive,
        delivery: GrenadeDelivery::Lobbed,
        child_count: 4,
    }
    .sanitized();
    assert!(bad_gren.blast_radius_uu <= MAX_SPLASH_RADIUS_UU as f32);
    assert!(bad_gren.fuse_time_s <= 15.0);

    let mut gpool = GrenadePool::new();
    assert!(gpool.throw_grenade([f32::NAN, 0.0, 0.0], [1.0, 0.0, 0.0], bad_gren).is_none());
    assert!(gpool.throw_grenade([0.0, 0.0, 100.0], [1.0, 0.0, 0.0], bad_gren).is_some());
    for bad_dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -0.5, 0.0] {
        assert!(gpool.step(bad_dt, &[], |_, _| None).is_empty());
        assert!(gpool.active()[0].pos.iter().all(|v| v.is_finite()));
        assert!(gpool.active()[0].vel.iter().all(|v| v.is_finite()));
    }

    // 3. Gun, AdsState & ReticleFeedbackState survive NaN / Inf / negative dt without poisoning state.
    let mut gun_ws = WeaponStats::new(40.0, 0.10, Some(1.0), Some(3000.0));
    gun_ws.spread_degrees = 4.0;
    gun_ws.clip_size = Some(10);
    gun_ws.initial_clip = Some(0);
    gun_ws.initial_total_ammo = Some(0);
    let mut gun = Gun::new(Ok(gun_ws));
    gun.apply_manufacturer_feel_profile(Some("Hyperion"), WeaponFamily::Pistol);

    let mut ads = AdsState::new(WeaponFamily::SniperRifle);
    ads.set_aiming(true);
    let mut smoothed = ReticleFeedbackState::default();

    for bad_dt in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -0.25] {
        assert!(gun.step(&empty, true, [0.0; 3], Rotator::default(), bad_dt, 1).is_none());
        assert!(!gun.dry_fire_clicked(), "invalid dt must never leave dry_fire_clicked latched");
        gun.tick_accuracy_and_kick(bad_dt);
        gun.sync_ads_blend(true, bad_dt as f32);
        ads.step(bad_dt as f32);
        let fb = gun.reticle_feedback_with_ads(&ads);
        assert!(fb.is_finite_and_clamped());
        smoothed.step_toward(fb, bad_dt);
        assert!(smoothed.is_finite_and_clamped());
        assert!(!smoothed.dry_fire_clicked);
    }

    // Subsequent valid steps at 144 Hz and 240 Hz still operate cleanly after bad dt storms!
    let _ = gun.step(&empty, true, [0.0; 3], Rotator::default(), DT_144, 2);
    assert!(gun.dry_fire_clicked(), "valid step after bad-dt storm still detects fresh dry-fire edge");
    let _ = gun.step(&empty, true, [0.0; 3], Rotator::default(), DT_240, 3);
    assert!(!gun.dry_fire_clicked(), "held trigger on subsequent 240 Hz frame must not re-fire dry click");
    assert!(gun.reticle_feedback().is_finite_and_clamped());
}

#[test]
fn wave9_tediore_request_bridge_and_all_8_manufacturers_summary_matrix() {
    let empty = CollisionWorld::new(Vec::new());
    let mut rng = GameRng::from_world_seed(9300, ParityMode::Off);
    let pawn = synth_pawns(1)[0];

    // Bridge Gun::begin_reload_with_throw -> ProjectileWorld::spawn_tediore_throw_from_request end-to-end.
    let mut ws = WeaponStats::new(40.0, 0.10, Some(1.0), Some(3000.0));
    ws.clip_size = Some(10);
    ws.initial_clip = Some(6);
    ws.initial_total_ammo = Some(50);
    ws.reload_time = Some(1.5);
    let mut tediore = Gun::new(Ok(ws));
    tediore.apply_manufacturer_feel_profile(Some("Tediore"), WeaponFamily::Pistol);
    let (started, req_opt) = tediore.begin_reload_with_throw();
    assert!(started);
    let req = req_opt.expect("Tediore pistol partial reload emits throw request");

    let mut pw = ProjectileWorld::new();
    let tid = pw
        .spawn_tediore_throw_from_request(&req, [0.0, 0.0, 100.0], [1.0, 0.0, 0.0], Some(0.25), None)
        .expect("throw request spawns projectile");
    assert_eq!(pw.active()[0].elemental_trail_metadata().visual_style, ProjectileVisualStyle::TedioreThrow);

    // Detonates on 0.25 s fuse cleanly in open air, splashing a nearby bystander at y = 60 (< 120 uu radius).
    let target = [PawnTarget::cylinder(pawn, [675.0, 60.0, 115.0], 20.0, 60.0)];
    let mut detonated = false;
    for _ in 0..25 {
        let rep = pw.step(DT_60, &empty, &target, &mut rng);
        if rep.expired_ids.contains(&tid) {
            assert_eq!(rep.explosions.len(), 1);
            assert_eq!(rep.splash_hits.len(), 1, "fuse detonation must splash nearby bystander");
            detonated = true;
            break;
        }
    }
    assert!(detonated, "request-spawned Tediore projectile must detonate at 0.25 s fuse");

    // Verify all 8 manufacturers produce valid, finite, distinct ReticleFeedbackState identities.
    for (name, expected_feel) in [
        ("Jakobs", WeaponManufacturerFeel::Jakobs),
        ("Hyperion", WeaponManufacturerFeel::Hyperion),
        ("Dahl", WeaponManufacturerFeel::Dahl),
        ("Vladof", WeaponManufacturerFeel::Vladof),
        ("Tediore", WeaponManufacturerFeel::Tediore),
        ("Torgue", WeaponManufacturerFeel::Torgue),
        ("Maliwan", WeaponManufacturerFeel::Maliwan),
        ("Bandit", WeaponManufacturerFeel::Bandit),
    ] {
        let mut s = WeaponStats::new(30.0, 0.10, Some(1.0), Some(3000.0));
        s.spread_degrees = 4.0;
        s.clip_size = Some(20);
        s.initial_clip = Some(20);
        s.initial_total_ammo = Some(100);
        let mut g = Gun::new(Ok(s));
        g.apply_manufacturer_feel_profile(Some(name), WeaponFamily::AssaultRifle);
        let _ = g.step_combat(&empty, &[], &mut rng, true, [0.0; 3], Rotator::default(), DT_60, 1);
        let fb = g.reticle_feedback();
        assert_eq!(fb.manufacturer, expected_feel);
        assert!(fb.is_finite_and_clamped());
    }
}
