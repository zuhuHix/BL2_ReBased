//! Wave 35 pure-CPU synthetic E2E tests covering:
//! - All 8 BL2 weapon manufacturers' firing, recoil, projectile, and splash behaviors.
//! - Extreme skill & Badass Rank multiplier clamping and finiteness.
//! - NaN/Inf/zero-clip/zero-dt/huge-dt fuzzing across weapon, firing profile, projectile,
//!   weapon feel, ADS sway, and inventory rounding paths.
//! - 4-slot loadout + full-backpack swap, unequip, drag-and-drop, trash, favorite, and level-lock integrity.
//!
//! Synthetic fixtures only (`AGENTS.md` rule 9). All host tunings remain `UNVERIFIED` in the running game.
//! AI-assisted (Antigravity / Gemini Helium).

use ow_combat::firing::Falloff;
use ow_core::ParityMode;
use ow_core::rand::GameRng;
use ow_core::units::Rotator;
use ow_host::inventory::{
    BackpackItem, GearItem, GearSlotKind, GearStatRow, InventoryDragTarget, InventoryPanelFocus,
    InventoryState, card_round_ceil, card_round_floor, card_round_half_up,
};
use ow_host::loadout::{
    BadassRankProfile, BadassStat, BadassStatTokens, EquippedGearCombatStats, LoadoutSlot,
    LoadoutSwapError, PlayLoadout, WeaponFamily, WeaponFeel, try_swap_gear_with_backpack,
    try_swap_weapon_with_backpack, try_unequip_gear_to_backpack, try_unequip_weapon_to_backpack,
};
use ow_host::movement::collide::CollisionWorld;
use ow_host::play::attach_firing_profile_to_slot;
use ow_host::projectiles::{
    MAX_ACTIVE_PROJECTILES, MAX_PROJECTILE_SPEED_UU_S, PROJECTILE_FIXED_STEP_S, ProjectileKind,
    ProjectileVisualStyle, ProjectileWorld,
};
use ow_host::weapon::{
    ADS_SWAY_TIME_WRAP_S, AdsState, BarrelSpinState, DefenseSurface, Gun,
    HYPERION_MAX_SUSTAINED_SHOTS, JAKOBS_INNATE_CRIT_BONUS_MULT, MALIWAN_ELEMENTAL_SPLASH_BONUS,
    MALIWAN_PISTOL_IMPACT_SPLASH_RADIUS_UU, MALIWAN_PISTOL_IMPACT_SPLASH_SCALE,
    MALIWAN_STATUS_PROC_BONUS_SCALE, ReloadInterruptReason, WeaponManufacturerFeel,
    WeaponSkillModifiers, WeaponStats, evaluate_ads_sway_rad, jakobs_crit_damage,
    tediore_live_throw_damage,
};
use ow_host::weapon_firing_data::{
    DamageElement, SpinUpSpec, SplashSpec, StatusEffectSpec, WeaponFireKind, WeaponFiringProfile,
};

const DT: f64 = 1.0 / 60.0;

fn empty_world() -> CollisionWorld {
    CollisionWorld::new(Vec::new())
}

fn synthetic_weapon_slot(
    name: &str,
    manufacturer: &str,
    family: WeaponFamily,
    level: u32,
    damage: f64,
    clip: i32,
    value: i32,
) -> LoadoutSlot {
    let mut stats = WeaponStats::new(damage, 0.2, Some(1.0), Some(5_000.0));
    stats.clip_size = Some(clip);
    stats.initial_clip = Some(clip);
    stats.initial_total_ammo = Some(clip * 6);
    stats.reload_time = Some(2.0);
    let mut slot = LoadoutSlot::new(name, manufacturer, family, "Rare", level, stats, Default::default());
    slot.monetary_value = value;
    slot
}

fn synthetic_shield(id: u64, title: &str, level: u32, cap: f32, value: i32) -> GearItem {
    GearItem::new(
        id,
        GearSlotKind::Shield,
        title,
        "Anshin",
        "Rare",
        level,
        value,
        vec![GearStatRow::new(
            "capacity",
            "Capacity",
            cap,
            ow_core::fmt::fmt_f(f64::from(cap), 0),
            0,
            Some(true),
        )],
        None,
    )
}

#[test]
fn all_eight_manufacturers_exhibit_distinct_ballistics_and_quirks() {
    let world = empty_world();
    let mut rng = GameRng::from_world_seed(0x35_08_0001, ParityMode::Off);
    let eye = [0.0, 0.0, 100.0];
    let aim = Rotator::default();

    // 1. Jakobs: semi-auto trigger gating + zero release delay + innate 1.25x crit bonus.
    {
        let mut ws = WeaponStats::new(100.0, 0.20, Some(1.0), Some(5_000.0));
        ws.clip_size = Some(8);
        ws.initial_clip = Some(8);
        ws.initial_total_ammo = Some(40);
        let mut gun = Gun::new(Ok(ws));
        let profile = gun.apply_manufacturer_feel_profile(Some("Jakobs"), WeaponFamily::Pistol);
        assert!(profile.jakobs_semi_auto);
        assert_eq!(gun.manufacturer_feel(), WeaponManufacturerFeel::Jakobs);
        assert_eq!(gun.effective_burst_count(), 1);
        assert!(gun.step_combat(&world, &[], &mut rng, true, eye, aim, DT, 1).is_some());
        for step in 2..=20 {
            assert!(
                gun.step_combat(&world, &[], &mut rng, true, eye, aim, DT, step).is_none(),
                "holding trigger on Jakobs must not auto-fire"
            );
        }
        // Release clears remaining cooldown immediately on non-sniper Jakobs.
        assert!(gun.step_combat(&world, &[], &mut rng, false, eye, aim, DT, 21).is_none());
        assert!(gun.step_combat(&world, &[], &mut rng, true, eye, aim, DT, 22).is_some());
        assert!((jakobs_crit_damage(100.0, 2.0) - 200.0 * JAKOBS_INNATE_CRIT_BONUS_MULT).abs() < 1e-6);
        assert_eq!(jakobs_crit_damage(f64::NAN, 2.0), 0.0);
        assert_eq!(jakobs_crit_damage(100.0, f64::INFINITY), 250.0);
    }

    // 2. Dahl: hip-fire full auto vs ADS 3-round burst + un-ADS cancels owed burst + inter-burst pause.
    {
        let mut ws = WeaponStats::new(40.0, 0.10, Some(1.0), Some(5_000.0));
        ws.clip_size = Some(30);
        ws.initial_clip = Some(30);
        ws.initial_total_ammo = Some(150);
        let mut gun = Gun::new(Ok(ws));
        gun.apply_manufacturer_feel_profile(Some("Dahl"), WeaponFamily::AssaultRifle);
        assert_eq!(gun.manufacturer_feel(), WeaponManufacturerFeel::Dahl);
        assert_eq!(gun.effective_burst_count(), 0);
        gun.set_aiming_down_sights(true);
        assert_eq!(gun.effective_burst_count(), 3);
        let mut shots = 0usize;
        let mut saw_pause = false;
        for step in 1..=25 {
            if gun.step_combat(&world, &[], &mut rng, true, eye, aim, DT, step).is_some() {
                shots += 1;
            }
            if gun.is_in_burst_pause() {
                saw_pause = true;
            }
        }
        assert_eq!(shots, 3, "single ADS trigger press must fire exactly 3 rounds");
        assert!(saw_pause, "completed Dahl burst must enter inter-burst pause");
        // Un-ADS mid-burst cleanly drops owed rounds and reverts to hip-fire full auto.
        assert!(gun.step_combat(&world, &[], &mut rng, false, eye, aim, DT, 26).is_none());
        let mut wait_step = 27;
        while gun.is_in_burst_pause() && wait_step < 60 {
            let _ = gun.step_combat(&world, &[], &mut rng, false, eye, aim, DT, wait_step);
            wait_step += 1;
        }
        assert!(gun.step_combat(&world, &[], &mut rng, true, eye, aim, DT, wait_step).is_some());
        gun.set_aiming_down_sights(false);
        assert_eq!(gun.effective_burst_count(), 0);
        assert!(!gun.is_in_burst_pause());
    }

    // 3. Vladof: automatic spin-up ramps rate and transitions BarrelSpinState cleanly.
    {
        let mut ws = WeaponStats::new(30.0, 0.12, Some(1.0), Some(5_000.0));
        ws.clip_size = Some(80);
        ws.initial_clip = Some(80);
        ws.initial_total_ammo = Some(400);
        let mut gun = Gun::new(Ok(ws));
        gun.apply_manufacturer_feel_profile(Some("Vladof"), WeaponFamily::AssaultRifle);
        assert_eq!(gun.manufacturer_feel(), WeaponManufacturerFeel::Vladof);
        assert_eq!(gun.barrel_spin_state(), BarrelSpinState::Idle);
        let cold_rate = gun.spin_fire_rate_scale();
        let _ = gun.step_combat(&world, &[], &mut rng, true, eye, aim, DT, 1);
        assert_eq!(gun.barrel_spin_state(), BarrelSpinState::SpinningUp);
        for step in 2..=80 {
            let _ = gun.step_combat(&world, &[], &mut rng, true, eye, aim, DT, step);
        }
        assert_eq!(gun.barrel_spin_state(), BarrelSpinState::FullySpunUp);
        let hot_rate = gun.spin_fire_rate_scale();
        assert!(hot_rate > cold_rate + 0.3, "Vladof spin-up must ramp rate: {cold_rate} -> {hot_rate}");
        let _ = gun.step_combat(&world, &[], &mut rng, false, eye, aim, 0.1, 81);
        assert_eq!(gun.barrel_spin_state(), BarrelSpinState::SpinningDown);
    }

    // 4. Hyperion: reverse recoil monotonically tightens spread toward 20% floor & recovers on release.
    {
        let mut ws = WeaponStats::new(35.0, 0.10, Some(1.0), Some(5_000.0));
        ws.spread_degrees = 10.0;
        ws.clip_size = Some(32);
        ws.initial_clip = Some(32);
        ws.initial_total_ammo = Some(200);
        let mut gun = Gun::new(Ok(ws));
        gun.apply_manufacturer_feel_profile(Some("Hyperion"), WeaponFamily::Smg);
        assert_eq!(gun.manufacturer_feel(), WeaponManufacturerFeel::Hyperion);
        assert!(gun.is_alternative_kick_enabled());
        let start_spread = gun.effective_spread_degrees();
        for step in 1..=90 {
            let _ = gun.step_combat(&world, &[], &mut rng, true, eye, aim, DT, step);
        }
        assert_eq!(gun.hyperion_sustained_shots(), HYPERION_MAX_SUSTAINED_SHOTS);
        let end_spread = gun.effective_spread_degrees();
        assert!(end_spread < start_spread * 0.25, "expected Hyperion stabilization: {start_spread} -> {end_spread}");
        for step in 91..=220 {
            let _ = gun.step_combat(&world, &[], &mut rng, false, eye, aim, DT, step);
        }
        assert_eq!(gun.hyperion_sustained_shots(), 0);
        assert!((gun.effective_spread_degrees() - 10.0).abs() < 1e-6);
    }

    // 5. Torgue: accelerating gyrojet LightBullet with negative air_friction + Explosive splash.
    {
        let mut ws = WeaponStats::new(80.0, 0.30, Some(1.0), Some(6_000.0));
        ws.clip_size = Some(12);
        ws.initial_clip = Some(12);
        let mut gun = Gun::new(Ok(ws));
        gun.apply_manufacturer_feel_profile(Some("Torgue"), WeaponFamily::AssaultRifle);
        let prof = gun.effective_firing_profile();
        assert_eq!(prof.fire_kind, WeaponFireKind::LightBullet);
        assert_eq!(prof.element, DamageElement::Explosive);
        assert!(prof.air_friction < 0.0);
        assert!(prof.impact_splash.is_some());

        let mut pw = ProjectileWorld::new();
        let mut pat = 0;
        let rep = pw.spawn_shot(&prof, eye, aim, 1, 0.0, 80.0, None, &mut pat, &mut rng, &world, &[]);
        assert_eq!(rep.spawned_ids.len(), 1);
        let v0 = pw.active()[0].vel[0];
        let step1 = pw.step(DT, &world, &[], &mut rng);
        let v1 = pw.active()[0].vel[0];
        assert!(v1 > v0, "negative air_friction gyrojet must accelerate: {v0} -> {v1}");
        assert_eq!(step1.render_samples[0].visual_style(), ProjectileVisualStyle::TorgueGyrojet);
        // Many steps must clamp strictly <= MAX_PROJECTILE_SPEED_UU_S and remain finite.
        for _ in 0..180 {
            let _ = pw.step(DT, &world, &[], &mut rng);
        }
        for p in pw.active() {
            assert!(p.vel[0].is_finite() && p.vel[0].abs() <= MAX_PROJECTILE_SPEED_UU_S + 1e-6);
        }
    }

    // 6. Maliwan: full-damage elemental splash + 1.30x proc bonus + 1.20x splash bonus + Slag no-falloff.
    {
        let mut ws = WeaponStats::new(50.0, 0.25, Some(1.0), Some(5_000.0));
        ws.clip_size = Some(16);
        ws.initial_clip = Some(16);
        ws.firing_profile.element = DamageElement::Slag;
        ws.firing_profile.status = Some(StatusEffectSpec {
            element: DamageElement::Slag,
            dps: 0.0,
            duration_s: 8.0,
            base_chance: 0.20,
        });
        let mut gun = Gun::new(Ok(ws));
        gun.apply_manufacturer_feel_profile(Some("Maliwan"), WeaponFamily::Pistol);
        let prof = gun.effective_firing_profile();
        let Some(splash) = prof.impact_splash else {
            assert!(false, "Maliwan pistol must provide elemental splash");
            return;
        };
        assert!(splash.full_damage);
        assert!((splash.radius - MALIWAN_PISTOL_IMPACT_SPLASH_RADIUS_UU).abs() < 1e-6);
        assert!((splash.damage_scale - MALIWAN_PISTOL_IMPACT_SPLASH_SCALE).abs() < 1e-6);
        let proc_chance = gun.effective_elemental_status_chance(1.0, 0.25);
        assert!(
            (proc_chance - 0.20 * MALIWAN_STATUS_PROC_BONUS_SCALE).abs() < 1e-6,
            "Slag ignores radius falloff and gets Maliwan proc bonus: {proc_chance}"
        );
        let splash_dmg = gun.effective_maliwan_splash_damage(50.0);
        assert!(
            (splash_dmg - 50.0 * MALIWAN_PISTOL_IMPACT_SPLASH_SCALE * MALIWAN_ELEMENTAL_SPLASH_BONUS).abs() < 1e-6
        );
    }

    // 7. Tediore: mid-mag reload throw deducts clip rounds, splits 50/50 direct+splash, arcs under gravity,
    //    and empty-mag reload emits base-damage throw; abort clears stale request.
    {
        let mut ws = WeaponStats::new(25.891, 0.20, Some(1.0), Some(5_000.0));
        ws.clip_size = Some(12);
        ws.initial_clip = Some(10);
        ws.initial_total_ammo = Some(50);
        let mut gun = Gun::new(Ok(ws));
        gun.apply_manufacturer_feel_profile(Some("Tediore"), WeaponFamily::Pistol);
        let Some(req) = gun.tediore_throw_on_reload() else {
            assert!(false, "Tediore mid-mag reload must emit throw request");
            return;
        };
        assert_eq!(req.rounds_left, 10);
        assert!(!req.empty_mag);
        assert!((req.live_total_damage() - tediore_live_throw_damage(25.891, 10)).abs() < 1e-6);
        assert!((req.live_direct_damage() - 129.455).abs() < 1e-6);
        assert!((req.live_splash_damage() - 129.455).abs() < 1e-6);
        assert!(gun.ammo().is_some_and(|a| a.in_clip == 0 && a.total_ammo == Some(40)));

        let mut pw = ProjectileWorld::new();
        let thrown_id = pw.spawn_tediore_throw_from_request(&req, eye, [1.0, 0.0, 0.0], Some(0.5), None);
        assert!(thrown_id.is_some());
        let vz0 = pw.active()[0].vel[2];
        let _ = pw.step(0.25, &world, &[], &mut rng);
        assert!(pw.active()[0].vel[2] < vz0, "Tediore throw must fall under gravity");
        let fuse_rep = pw.step(0.30, &world, &[], &mut rng);
        assert_eq!(fuse_rep.explosions.len(), 1, "Tediore throw must detonate on fuse expiry");
        assert_eq!(fuse_rep.explosions[0].kind, ProjectileKind::ThrownWeapon);

        assert!(gun.abort_reload());
        assert!(gun.take_pending_tediore_throw().is_none());
        let Some(empty_req) = gun.tediore_throw_on_reload() else {
            assert!(false, "Tediore empty-mag reload must emit base-damage throw request");
            return;
        };
        assert!(empty_req.empty_mag);
        assert_eq!(empty_req.rounds_left, 0);
        assert!((empty_req.total_damage() - 25.891).abs() < 1e-6);
        assert!(gun.interrupt_for_action(ReloadInterruptReason::PhaselockCast).reload_canceled);
    }

    // 8. Bandit: larger magazine (1.65x) and slower reload (1.25x).
    {
        let mut ws = WeaponStats::new(40.0, 0.16, Some(1.0), Some(5_000.0));
        ws.clip_size = Some(20);
        ws.initial_clip = Some(20);
        ws.initial_total_ammo = Some(200);
        ws.reload_time = Some(2.0);
        let mut gun = Gun::new(Ok(ws));
        gun.apply_manufacturer_feel_profile(Some("Bandit"), WeaponFamily::AssaultRifle);
        assert_eq!(gun.manufacturer_feel(), WeaponManufacturerFeel::Bandit);
        assert_eq!(gun.ammo().map(|a| a.clip_size), Some(33));
        assert!((gun.manufacturer_reload_scale() - 1.25).abs() < 1e-6);
        assert!(gun.step_combat(&world, &[], &mut rng, true, eye, aim, DT, 1).is_some());
        assert!(gun.begin_reload());
        assert!(gun.reload_state().is_some_and(|r| (r.duration - 2.5).abs() < 1e-6));
    }
}

#[test]
fn extreme_skill_and_badass_rank_multipliers_stay_finite_and_bounded() {
    let mut ws = WeaponStats::new(50.0, 0.15, Some(1.0), Some(5_000.0));
    ws.clip_size = Some(10);
    ws.initial_clip = Some(10);
    ws.initial_total_ammo = Some(1_000);
    ws.reload_time = Some(2.0);
    ws.firing_profile.element = DamageElement::Fire;
    ws.firing_profile.status = Some(StatusEffectSpec {
        element: DamageElement::Fire,
        dps: 20.0,
        duration_s: 5.0,
        base_chance: 0.25,
    });
    let mut gun = Gun::new(Ok(ws));

    // Non-finite / zero / huge skill multipliers sanitize cleanly.
    gun.set_skill_modifiers(WeaponSkillModifiers {
        gun_damage_mult: f32::NAN,
        fire_rate_mult: f32::INFINITY,
        reload_speed_mult: f32::NEG_INFINITY,
        mag_size_mult: -5.0,
        projectile_speed_mult: 1.0e9,
        crit_damage_mult: 0.0,
        elemental_chance_mult: 999.0,
    });
    let clean = gun.skill_modifiers();
    assert_eq!(clean.gun_damage_mult, 1.0);
    assert_eq!(clean.fire_rate_mult, 1.0);
    assert_eq!(clean.reload_speed_mult, 1.0);
    assert_eq!(clean.mag_size_mult, 0.1);
    assert_eq!(clean.projectile_speed_mult, 10.0);
    assert_eq!(clean.crit_damage_mult, 0.1);
    assert_eq!(clean.elemental_chance_mult, 10.0);
    assert!(gun.ammo().is_some_and(|a| a.clip_size >= 1 && a.in_clip <= a.clip_size));
    assert!(gun.effective_damage().is_ok_and(|d| d.is_finite() && d >= 0.0));
    assert!(gun.effective_fire_interval_seconds().is_finite());
    assert!(gun.effective_elemental_status_chance(1.0, 1.0) <= 1.0);

    // Extreme Badass Rank profile with NaN/Inf/huge values keeps EquippedGearCombatStats strictly finite.
    let mut tokens = BadassStatTokens::default();
    for stat in BadassStat::ALL {
        *tokens.get_pct_mut(stat) = match stat {
            BadassStat::GunDamage => f32::NAN,
            BadassStat::FireRate => f32::INFINITY,
            BadassStat::ReloadSpeed => f32::NEG_INFINITY,
            BadassStat::ShieldCapacity => 1.0e9,
            BadassStat::ShieldRechargeDelay => -50.0,
            _ => 9_999.0,
        };
    }
    let mut bar = BadassRankProfile::new(true, u32::MAX, tokens);
    let _ = bar.spend_token(BadassStat::GunDamage);
    let _ = bar.spend_token(BadassStat::ElementalEffectDamage);
    let base_gear = EquippedGearCombatStats::default();
    let combined = base_gear.with_badass_rank(&bar);
    assert!(combined.is_finite());
    assert!((0.1..=1.0).contains(&bar.shield_recharge_delay_multiplier()));
    assert!((0.1..=1.0).contains(&bar.gun_accuracy_multiplier()));
    assert!((0.1..=1.0).contains(&bar.recoil_reduction_multiplier()));
    assert!((1.0..=6.0).contains(&bar.elemental_effect_damage_multiplier()));

    let mut disabled = bar.clone();
    disabled.enabled = false;
    assert_eq!(disabled.effective_bonus_fraction(BadassStat::GunDamage), 0.0);
    assert_eq!(disabled.shield_recharge_delay_multiplier(), 1.0);

    // Combat damage helper stays finite under extreme inputs.
    assert!(
        gun.compute_shot_damage_with_amp(DefenseSurface::Flesh, true, true, f64::INFINITY, f64::NAN)
            .is_ok_and(f64::is_finite)
    );
}

#[test]
fn nan_inf_zero_clip_and_huge_dt_fuzzing_never_panics_or_poisons_state() {
    let world = empty_world();
    let mut rng = GameRng::from_world_seed(0x35_F0_0002, ParityMode::Off);

    // 1. Fuzz Gun with hostile WeaponStats and hostile dt values.
    let mut bad_ws = WeaponStats::new(f64::NAN, f64::INFINITY, Some(f64::NAN), Some(-10.0));
    bad_ws.spread_degrees = f64::INFINITY;
    bad_ws.clip_size = Some(0);
    bad_ws.shot_cost = i32::MAX;
    bad_ws.reload_time = Some(f64::NAN);
    bad_ws.reload_complete_percent = f64::INFINITY;
    bad_ws.burst_interval = f64::NAN;
    let mut gun = Gun::new(Ok(bad_ws));
    for (i, &dt) in [0.0, -1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY, f64::MAX, 1e-9, DT]
        .iter()
        .enumerate()
    {
        let _ = gun.step_combat(&world, &[], &mut rng, i % 2 == 0, [0.0; 3], Rotator::default(), dt, (i + 1) as u64);
        gun.tick_accuracy_and_kick(dt);
        assert!(gun.effective_damage().is_ok_and(|d| d.is_finite() && d >= 0.0));
        assert!(gun.effective_fire_interval_seconds().is_finite());
        assert!(gun.effective_total_spread_degrees().is_finite());
        assert!(gun.reticle_feedback().is_finite_and_clamped());
    }

    // 2. ADS sway + WeaponFeel never produce NaN on extreme dt or time_s.
    let mut ads = AdsState::new(WeaponFamily::SniperRifle);
    ads.set_aiming(true);
    for &dt in &[0.0_f32, -5.0, f32::NAN, f32::INFINITY, f32::MAX, 0.05] {
        ads.step(dt);
        let (yaw, pitch) = ads.ads_sway_offsets_rad();
        assert!(yaw.is_finite() && pitch.is_finite());
    }
    let (big_y, big_p) = evaluate_ads_sway_rad(WeaponFamily::SniperRifle, 1.0, 1e308, f32::NAN);
    assert!(big_y.is_finite() && big_p.is_finite());
    let (wrap_y, wrap_p) = evaluate_ads_sway_rad(WeaponFamily::SniperRifle, 1.0, ADS_SWAY_TIME_WRAP_S * 3.5, 0.5);
    assert!(wrap_y.is_finite() && wrap_p.is_finite());

    let mut feel = WeaponFeel::default();
    feel.kick_fire_with_data(f64::NAN, *gun.kick_data(), f64::INFINITY, f64::NAN, -1.0, 5.0);
    for &dt in &[0.0_f32, -1.0, f32::NAN, f32::INFINITY, f32::MAX, 1.0 / 60.0] {
        feel.step(dt, f32::NAN, true, false);
        let (pos, rot) = feel.local_offset();
        assert!(pos.iter().all(|v| v.is_finite()) && rot.iter().all(|v| v.is_finite()));
    }

    // 3. Firing profile sanitizers scrub falloff, spin_up, split_after_s, and Tediore throw fields.
    let mut bad_prof = WeaponFiringProfile::default_hitscan();
    bad_prof.fire_kind = WeaponFireKind::RocketProjectile;
    bad_prof.speed_uu_s = f64::NAN;
    bad_prof.air_friction = f64::NEG_INFINITY;
    bad_prof.gravity_scale = f64::NAN;
    bad_prof.acceleration_uu_s2 = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY];
    bad_prof.trace_extent_uu = f64::INFINITY;
    bad_prof.max_range_uu = f64::NAN;
    bad_prof.max_lifetime_s = f64::INFINITY;
    bad_prof.impact_splash = Some(SplashSpec {
        radius: f64::NAN,
        damage_scale: f64::INFINITY,
        full_damage: false,
        falloff: Falloff {
            max_damage_radius: f64::NAN,
            min_damage_radius: f64::INFINITY,
            min_damage_percent: -5.0,
        },
        momentum: f64::NEG_INFINITY,
        element: DamageElement::Explosive,
    });
    bad_prof.spin_up = SpinUpSpec {
        spins_up_to_full_rate: true,
        start_multiplier: f64::NAN,
        spin_up_duration: f64::INFINITY,
        spin_down_duration: -10.0,
    };
    bad_prof.split_after_s = Some((0.1, u8::MAX, f64::NAN));
    bad_prof.quirks.dahl_ads_burst_count = -9;

    let clean_core = bad_prof.sanitized();
    assert!(clean_core.speed_uu_s.is_finite() && clean_core.speed_uu_s > 0.0);
    assert!(clean_core.air_friction.is_finite());
    assert!(clean_core.spin_up.start_multiplier.is_finite() && clean_core.spin_up.start_multiplier >= 1.0);
    assert!(clean_core.spin_up.spin_up_duration.is_finite() && clean_core.spin_up.spin_up_duration >= 0.0);
    assert!(clean_core.spin_up.spin_down_duration.is_finite() && clean_core.spin_up.spin_down_duration_ok());
    assert!(clean_core.split_after_s.is_none());
    assert_eq!(clean_core.quirks.dahl_ads_burst_count, 0);

    let mut fuzz_slot = synthetic_weapon_slot("Fuzz Slot", "Torgue", WeaponFamily::Launcher, 8, 50.0, 4, 100);
    attach_firing_profile_to_slot(&mut fuzz_slot, bad_prof);
    let clean_play = &fuzz_slot.stats.firing_profile;
    let Some(sp) = clean_play.impact_splash else {
        assert!(false, "play sanitizer replaces NaN splash radius with fallback");
        return;
    };
    assert!(sp.radius.is_finite() && sp.radius > 0.0);
    assert!(sp.falloff.max_damage_radius.is_finite());
    assert!(sp.falloff.min_damage_radius.is_finite());
    assert!(sp.falloff.min_damage_percent.is_finite());
    assert!(clean_play.spin_up.start_multiplier.is_finite());
    assert_eq!(clean_play.quirks.dahl_ads_burst_count, 0);

    // 4. ProjectileWorld handles NaN inputs, massive split counts, and keeps fixed-step trajectories identical.
    let mut pw = ProjectileWorld::new();
    let mut pat = 0;
    let nan_rep = pw.spawn_shot(&clean_core, [f64::NAN, 0.0, 0.0], Rotator::default(), 1, f64::NAN, f64::NAN, None, &mut pat, &mut rng, &world, &[]);
    assert!(nan_rep.spawned_ids.is_empty());

    let mut split_prof = WeaponFiringProfile::default_hitscan();
    split_prof.fire_kind = WeaponFireKind::LightBullet;
    split_prof.speed_uu_s = 1_500.0;
    split_prof.split_after_s = Some((0.05, 32, 45.0));
    for _ in 0..24 {
        let _ = pw.spawn_shot(&split_prof, [0.0; 3], Rotator::default(), 1, 0.0, 10.0, None, &mut pat, &mut rng, &world, &[]);
    }
    let _ = pw.step(0.0, &world, &[], &mut rng);
    let _ = pw.step(-1.0, &world, &[], &mut rng);
    let _ = pw.step(f64::NAN, &world, &[], &mut rng);
    let _ = pw.step(f64::INFINITY, &world, &[], &mut rng);
    let _ = pw.step(0.1, &world, &[], &mut rng);
    assert!(pw.len() <= MAX_ACTIVE_PROJECTILES);

    let mut pw60 = ProjectileWorld::new();
    let mut pw144 = ProjectileWorld::new();
    let mut arc_prof = WeaponFiringProfile::default_hitscan();
    arc_prof.fire_kind = WeaponFireKind::LightBullet;
    arc_prof.speed_uu_s = 1_200.0;
    arc_prof.gravity_scale = 0.85;
    let mut p60 = 0;
    let mut p144 = 0;
    let mut r60 = GameRng::from_world_seed(7, ParityMode::Off);
    let mut r144 = GameRng::from_world_seed(7, ParityMode::Off);
    let _ = pw60.spawn_shot(&arc_prof, [0.0, 0.0, 200.0], Rotator::default(), 1, 0.0, 10.0, None, &mut p60, &mut r60, &world, &[]);
    let _ = pw144.spawn_shot(&arc_prof, [0.0, 0.0, 200.0], Rotator::default(), 1, 0.0, 10.0, None, &mut p144, &mut r144, &world, &[]);
    for _ in 0..60 {
        let _ = pw60.step_fixed(1.0 / 60.0, PROJECTILE_FIXED_STEP_S, &world, &[], &mut r60);
    }
    for _ in 0..144 {
        let _ = pw144.step_fixed(1.0 / 144.0, PROJECTILE_FIXED_STEP_S, &world, &[], &mut r144);
    }
    let pos60 = pw60.active()[0].pos;
    let pos144 = pw144.active()[0].pos;
    assert!((pos60[0] - pos144[0]).abs() < 1e-3 && (pos60[2] - pos144[2]).abs() < 1e-3);

    // 5. Inventory card rounding on extreme f32 values always stays finite.
    for &v in &[f32::MAX, f32::MIN, f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -0.0] {
        assert!(card_round_ceil(v).is_finite());
        assert!(card_round_floor(v).is_finite());
        assert!(card_round_half_up(v, 1).is_finite());
        assert!(card_round_half_up(v, 6).is_finite());
    }
}

trait SpinDownDurationHelper {
    fn spin_down_duration_ok(&self) -> bool;
}

impl SpinDownDurationHelper for SpinUpSpec {
    fn spin_down_duration_ok(&self) -> bool {
        self.spin_down_duration.is_finite() && self.spin_down_duration >= 0.0
    }
}

#[test]
fn four_slot_loadout_and_full_backpack_swap_trash_favorite_and_level_lock_integrity() {
    // 1. Atomic low-level loadout & gear helpers on full backpack.
    let mut lo = PlayLoadout::new(vec![
        synthetic_weapon_slot("Slot1 Pistol", "Jakobs", WeaponFamily::Pistol, 8, 50.0, 6, 100),
        synthetic_weapon_slot("Slot2 SMG", "Hyperion", WeaponFamily::Smg, 8, 25.0, 24, 120),
        synthetic_weapon_slot("Slot3 AR", "Dahl", WeaponFamily::AssaultRifle, 8, 35.0, 30, 140),
        synthetic_weapon_slot("Slot4 Shotgun", "Torgue", WeaponFamily::Shotgun, 8, 90.0, 8, 160),
    ]);
    let mut bp_weapons = vec![synthetic_weapon_slot("BP Vladof", "Vladof", WeaponFamily::AssaultRifle, 8, 40.0, 40, 200)];
    assert!(try_swap_weapon_with_backpack(&mut lo, 4, 1, &mut bp_weapons, 0, 1).is_ok());
    assert_eq!(lo.slots[1].display_name, "BP Vladof");
    assert_eq!(bp_weapons[0].display_name, "Slot2 SMG");
    assert_eq!(
        try_unequip_weapon_to_backpack(&mut lo, 0, &mut bp_weapons, 1),
        Err(LoadoutSwapError::BackpackFull { capacity: 1, occupied: 1 })
    );

    let mut eq_gear = [Some(synthetic_shield(10, "Eq Shield", 8, 200.0, 90)), None, None, None];
    let mut bp_gear = vec![synthetic_shield(11, "BP Shield", 8, 300.0, 150)];
    assert!(try_swap_gear_with_backpack(&mut eq_gear, GearSlotKind::Shield, &mut bp_gear, 0, 1).is_ok());
    assert_eq!(eq_gear[0].as_ref().map(|g| g.title.as_str()), Some("BP Shield"));
    assert_eq!(
        try_unequip_gear_to_backpack(&mut eq_gear, GearSlotKind::Shield, &mut bp_gear, 1),
        Err(LoadoutSwapError::BackpackFull { capacity: 1, occupied: 1 })
    );

    // 2. Full InventoryState workflow at 12/12 capacity.
    let mut inv = InventoryState::new();
    inv.equipped_gear[0] = Some(synthetic_shield(200, "Starter Shield", 8, 200.0, 100));
    let mut loadout = Some(lo.clone());
    for i in 0..10 {
        let res = inv.add_weapon_to_backpack(synthetic_weapon_slot(
            &format!("Pack Gun {i}"),
            "Bandit",
            WeaponFamily::Pistol,
            8,
            30.0 + f64::from(i),
            18,
            50 + i as i32 * 10,
        ));
        assert!(res.is_ok());
    }
    let shield_id = inv.add_gear_to_backpack(synthetic_shield(0, "Spare Shield", 8, 350.0, 220)).ok();
    let over_lvl_id = inv
        .add_weapon_to_backpack(synthetic_weapon_slot("Future Rifle", "Dahl", WeaponFamily::AssaultRifle, 25, 250.0, 30, 999))
        .ok();
    assert!(shield_id.is_some() && over_lvl_id.is_some());
    assert!(inv.is_full(), "backpack should be full at 12/12");

    let _ = inv.open(Some(0));
    // Mark first item Favorite and second item Junk.
    let fav_id = inv.backpack[0].id();
    let junk_id = inv.backpack[1].id();
    let junk_val = inv.backpack[1].monetary_value() as u64;
    assert!(inv.toggle_mark_by_id(fav_id, true, loadout.as_ref()));
    assert!(inv.toggle_mark_by_id(junk_id, false, loadout.as_ref()));
    assert_eq!(inv.total_trash_sell_value(), junk_val);

    // Favorite cannot be dropped.
    inv.focus = InventoryPanelFocus::Backpack;
    let vis = inv.visible_backpack_indices();
    let Some(fav_row) = vis.iter().position(|&idx| inv.backpack[idx].id() == fav_id) else {
        assert!(false, "favorite item missing from visible rows");
        return;
    };
    inv.backpack_cursor = fav_row;
    assert!(inv.drop_selected(&mut loadout).is_none());
    assert_eq!(inv.used(), 12);

    // Drag-and-drop swap between equipped slots preserves active weapon tracking.
    let active_before = loadout.as_ref().and_then(|l| l.active_slot()).map(|s| s.display_name.clone());
    let drag_eq = inv.drag_drop_transfer(
        InventoryDragTarget::EquippedWeapon(0),
        InventoryDragTarget::EquippedWeapon(3),
        &mut loadout,
    );
    assert!(drag_eq.loadout_changed && drag_eq.active_slot_changed);
    assert_eq!(loadout.as_ref().map(|l| l.active_index()), Some(3));
    assert_eq!(loadout.as_ref().and_then(|l| l.active_slot()).map(|s| s.display_name.clone()), active_before);

    // Full-backpack gear swap succeeds without exceeding capacity.
    if let Some(sid) = shield_id {
        let gear_swap = inv.drag_drop_transfer(
            InventoryDragTarget::BackpackItem(sid),
            InventoryDragTarget::EquippedGear(GearSlotKind::Shield),
            &mut loadout,
        );
        assert!(gear_swap.gear_changed);
        assert_eq!(inv.used(), 12);
        assert_eq!(inv.equipped_gear[0].as_ref().map(|g| g.title.as_str()), Some("Spare Shield"));
    }

    // Full-backpack unequip is denied cleanly without item loss.
    let deny_unequip = inv.drag_drop_transfer(
        InventoryDragTarget::EquippedWeapon(0),
        InventoryDragTarget::BackpackZone,
        &mut loadout,
    );
    assert!(deny_unequip.is_error);
    assert_eq!(inv.used(), 12);
    assert_eq!(loadout.as_ref().map(PlayLoadout::len), Some(4));

    // Level-gated confirm blocks over-leveled weapon equip cleanly.
    if let Some(oid) = over_lvl_id {
        let vis2 = inv.visible_backpack_indices();
        if let Some(row) = vis2.iter().position(|&idx| inv.backpack[idx].id() == oid) {
            inv.focus = InventoryPanelFocus::Backpack;
            inv.backpack_cursor = row;
            let locked_out = inv.confirm_action_for_level(&mut loadout, 8);
            assert!(locked_out.is_error);
            assert!(locked_out.toast.as_deref().is_some_and(|t| t.contains("25")));
            assert_eq!(inv.used(), 12);
        }
    }

    // Empty-loadout weapon swap toast reports the actual pushed slot (SLOT 1, not requested SLOT 3).
    let mut empty_inv = InventoryState::new();
    let mut empty_lo = Some(PlayLoadout::empty());
    let wp_id = empty_inv
        .add_weapon_to_backpack(synthetic_weapon_slot("Only Gun", "Jakobs", WeaponFamily::Pistol, 1, 20.0, 6, 40))
        .ok();
    let _ = empty_inv.open(Some(0));
    if let Some(id) = wp_id {
        let out = empty_inv.drag_drop_transfer(
            InventoryDragTarget::BackpackItem(id),
            InventoryDragTarget::EquippedWeapon(2),
            &mut empty_lo,
        );
        assert!(out.loadout_changed);
        assert!(
            out.toast.as_deref().is_some_and(|t| t.contains("SLOT 1")),
            "expected toast to report actual SLOT 1, got {:?}",
            out.toast
        );
    }

    // Removing the last weapon from backpack clears stale pending_equip_target_slot.
    let mut stale_inv = InventoryState::new();
    let _ = stale_inv.add_weapon_to_backpack(synthetic_weapon_slot("Temp Gun", "Maliwan", WeaponFamily::Smg, 5, 18.0, 20, 60));
    let _ = stale_inv.open(Some(0));
    stale_inv.pending_equip_target_slot = Some(0);
    let removed = stale_inv.remove_backpack_at(0);
    assert!(matches!(removed, Some(BackpackItem::Weapon { .. })));
    assert!(stale_inv.pending_equip_target_slot.is_none());
}
