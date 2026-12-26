//! Pure-CPU E2E test suite for Wave 30B first-hour combat & RPG hardening (`UNVERIFIED` host stand-ins).
//!
//! AI-assisted (Antigravity / swarm worker w30-boss-combat).
//! Zero headless `wgpu::Instance`/`request_device`, zero Gearbox payloads, synthetic inputs only.

use ow_core::num::{acos_f64, sqrt_f64};
use ow_host::down::{shield_archetype_on_damage, shield_archetype_on_recharge};
use ow_host::inventory::effective_com_skill_rank;
use ow_host::loadout::{
    default_kick_profile_for_family, EquippedShieldStats, ShieldSpecialKind, WeaponFamily,
};
use ow_host::projectiles::{
    GrenadeDelivery, GrenadeDeliveryKind, GrenadePool, GrenadeSpec, MAX_HOMING_TURN_RATE_RAD_S,
    MAX_LONGBOW_RANGE_UU, MAX_MIRV_CHILD_COUNT, MAX_MIRV_CHILD_SPREAD_UU,
    MAX_RUBBERIZED_BOUNCE_DAMPING,
};
use ow_host::skill_effects::{
    clamp_maya_skill_rank_with_com, effective_skill_rank_with_com, LiveMayaSkillModifiers,
    MayaCombatContext, MayaSkillId, MAX_BASE_SKILL_RANK, MAX_BOOSTED_SKILL_RANK,
    MAX_COM_SKILL_BONUS,
};
use ow_host::stats::{
    ElementalResistances, PlayerVitalsState, ShieldArchetype, ShieldRechargeConfig, StatElement,
    TEDIORE_FAST_RECHARGE_DELAY_MULT,
};

#[test]
fn shield_amp_fires_only_at_full_shield_and_drains_cleanly() {
    let amp = ShieldArchetype::Amp {
        amp_damage: 180.0,
        amp_drain: 35.0,
    };

    // Full shield triggers Amp bonus and drains exact amount.
    let (bonus, next) = amp.try_fire_amp_shot(100.0, 100.0);
    assert!((bonus - 180.0).abs() < 1e-4);
    assert!((next - 65.0).abs() < 1e-4);

    // Partial shield never triggers Amp bonus or extra drain.
    let (bonus_partial, next_partial) = amp.try_fire_amp_shot(next, 100.0);
    assert_eq!(bonus_partial, 0.0);
    assert!((next_partial - 65.0).abs() < 1e-4);

    // Over-drain clamps cleanly to 0.0.
    let big_drain = ShieldArchetype::Amp {
        amp_damage: 90.0,
        amp_drain: 500.0,
    };
    let (b2, n2) = big_drain.try_fire_amp_shot(100.0, 100.0);
    assert!((b2 - 90.0).abs() < 1e-4);
    assert_eq!(n2, 0.0);

    // Standard shield never grants Amp bonus.
    assert_eq!(ShieldArchetype::Standard.try_fire_amp_shot(100.0, 100.0), (0.0, 100.0));
}

#[test]
fn shield_nova_fires_once_and_rearms_only_after_full_recharge() {
    let mut nova = ShieldArchetype::Nova {
        element: StatElement::Fire,
        nova_damage: 250.0,
        nova_radius_uu: 450.0,
        armed: true,
    };
    let mut vitals = PlayerVitalsState::new(
        150.0,
        ShieldRechargeConfig {
            capacity: 100.0,
            recharge_rate_per_sec: 50.0,
            recharge_delay_sec: 1.0,
        },
        ElementalResistances::default(),
    );

    // Full break triggers Nova once and disarms.
    let prev = vitals.shield;
    let rep = vitals.apply_damage(120.0, StatElement::Kinetic);
    assert!(rep.shield_broke);
    let fired = shield_archetype_on_damage(&mut nova, prev, vitals.shield);
    assert_eq!(fired, Some((StatElement::Fire, 250.0, 450.0)));

    // Partial recharge (50%) must NOT re-arm Nova.
    vitals.step(2.0); // 1.0s delay + 1.0s * 50/s = 50.0
    assert!((vitals.shield - 50.0).abs() < 1e-3);
    assert!(!shield_archetype_on_recharge(&mut nova, vitals.shield, vitals.shield_config.capacity));

    // Re-breaking from 50% must NOT emit a second Nova.
    let prev2 = vitals.shield;
    vitals.apply_damage(60.0, StatElement::Kinetic);
    assert_eq!(shield_archetype_on_damage(&mut nova, prev2, vitals.shield), None);

    // Recharge to 99% still must NOT re-arm Nova.
    assert!(!shield_archetype_on_recharge(&mut nova, 99.0, 100.0));

    // Full recharge (100%) re-arms Nova exactly once.
    assert!(shield_archetype_on_recharge(&mut nova, 100.0, 100.0));
    assert!(!shield_archetype_on_recharge(&mut nova, 100.0, 100.0));

    // Next full depletion fires Nova again.
    assert_eq!(
        shield_archetype_on_damage(&mut nova, 100.0, 0.0),
        Some((StatElement::Fire, 250.0, 450.0))
    );
}

#[test]
fn shield_spike_turtle_booster_and_tediore_archetypes() {
    // Spike reflects only while shield charge > 0.
    let spike = ShieldArchetype::Spike {
        element: StatElement::Corrosive,
        spike_damage: 64.0,
    };
    assert_eq!(spike.spike_melee_reflection(12.0), Some((StatElement::Corrosive, 64.0)));
    assert_eq!(spike.spike_melee_reflection(0.0), None);
    assert_eq!(spike.spike_melee_reflection(-5.0), None);

    // Turtle subtracts max HP penalty and strictly clamps >= 1.0.
    let turtle_mod = ShieldArchetype::Turtle {
        max_hp_penalty: 40.0,
    };
    assert!((turtle_mod.apply_turtle_max_hp(120.0) - 80.0).abs() < 1e-4);
    let turtle_huge = ShieldArchetype::Turtle {
        max_hp_penalty: 9999.0,
    };
    assert_eq!(turtle_huge.apply_turtle_max_hp(120.0), 1.0);
    assert_eq!(turtle_huge.apply_turtle_max_hp(f32::NAN), 1.0);

    // Booster rolls deterministically within [0.0, drop_chance).
    let booster = ShieldArchetype::Booster {
        drop_chance: 0.25,
        restore_frac: 0.20,
    };
    assert_eq!(booster.roll_booster_pickup(50.0, 200.0, 0.0), Some(40.0));
    assert_eq!(booster.roll_booster_pickup(50.0, 200.0, 0.249), Some(40.0));
    assert_eq!(booster.roll_booster_pickup(50.0, 200.0, 0.25), None);
    assert_eq!(booster.roll_booster_pickup(50.0, 200.0, -0.1), None);

    // Tediore fast recharge marker & reduced delay multiplier.
    let tediore = ShieldArchetype::TedioreFastRecharge;
    assert!(tediore.is_tediore_fast_recharge());
    assert!((tediore.recharge_delay_multiplier() - TEDIORE_FAST_RECHARGE_DELAY_MULT).abs() < 1e-5);
    assert!(tediore.recharge_delay_multiplier() < 1.0);
    assert!(!ShieldArchetype::Standard.is_tediore_fast_recharge());
    assert_eq!(ShieldArchetype::Standard.recharge_delay_multiplier(), 1.0);
}

#[test]
fn loadout_equipped_shield_converts_cleanly_to_archetype() {
    let nova_card = EquippedShieldStats {
        capacity: 140.0,
        recharge_rate: 28.0,
        recharge_delay_s: 3.0,
        elemental_resist_name: None,
        special: ShieldSpecialKind::Nova {
            damage: 210.0,
            radius_uu: 400.0,
            element_name: "Shock".to_string(),
        },
    };
    assert_eq!(
        nova_card.to_shield_archetype(true),
        ShieldArchetype::Nova {
            element: StatElement::Shock,
            nova_damage: 210.0,
            nova_radius_uu: 400.0,
            armed: true,
        }
    );

    let amp_card = EquippedShieldStats {
        special: ShieldSpecialKind::Amp {
            amp_damage: 110.0,
            amp_drain: 25.0,
        },
        ..EquippedShieldStats::default()
    };
    assert_eq!(
        amp_card.to_shield_archetype(true),
        ShieldArchetype::Amp {
            amp_damage: 110.0,
            amp_drain: 25.0,
        }
    );

    let spike_card = EquippedShieldStats {
        special: ShieldSpecialKind::Spike {
            damage: 45.0,
            element_name: "Incendiary".to_string(),
        },
        ..EquippedShieldStats::default()
    };
    assert_eq!(
        spike_card.to_shield_archetype(true),
        ShieldArchetype::Spike {
            element: StatElement::Fire,
            spike_damage: 45.0,
        }
    );

    let booster_card = EquippedShieldStats {
        special: ShieldSpecialKind::Booster {
            drop_chance: 0.30,
            restore_fraction: 0.25,
            cooldown_s: 4.0,
        },
        ..EquippedShieldStats::default()
    };
    assert_eq!(
        booster_card.to_shield_archetype(true),
        ShieldArchetype::Booster {
            drop_chance: 0.30,
            restore_frac: 0.25,
        }
    );

    assert_eq!(
        EquippedShieldStats::default().to_shield_archetype(true),
        ShieldArchetype::Standard
    );
}

#[test]
fn grenade_delivery_archetypes_all_five_modes_bounded_and_finite() {
    // 1. Lobbed projection and real pool throw.
    let lobbed = GrenadeDeliveryKind::Lobbed;
    assert_eq!(lobbed.to_grenade_delivery(), GrenadeDelivery::Lobbed);
    let mut pool = GrenadePool::new();
    let id = pool.throw_grenade([0.0, 0.0, 100.0], [1.0, 0.0, 0.0], GrenadeSpec::default());
    assert!(id.is_some());
    assert_eq!(pool.len(), 1);

    // 2. Longbow instant-ray placement (hit + miss + range clamp + NaN guard).
    let longbow = GrenadeDeliveryKind::Longbow;
    assert_eq!(longbow.to_grenade_delivery(), GrenadeDelivery::Longbow);
    let placed_hit = GrenadeDeliveryKind::longbow_place_instant(
        [0.0, 0.0, 50.0],
        [1.0, 0.0, 0.0],
        1000.0,
        Some(([400.0, 0.0, 50.0], [-1.0, 0.0, 0.0])),
    )
    .expect("valid longbow hit");
    assert!((placed_hit[0] - 398.0).abs() < 1e-4);
    let placed_far = GrenadeDeliveryKind::longbow_place_instant(
        [0.0, 0.0, 50.0],
        [1.0, 0.0, 0.0],
        99_999.0,
        None,
    )
    .expect("valid longbow miss");
    assert!((placed_far[0] - MAX_LONGBOW_RANGE_UU).abs() < 1e-3);
    assert!(
        GrenadeDeliveryKind::longbow_place_instant([f32::NAN, 0.0, 0.0], [1.0, 0.0, 0.0], 500.0, None)
            .is_none()
    );
    assert!(
        GrenadeDeliveryKind::longbow_place_instant([0.0, 0.0, 0.0], [0.0, 0.0, 0.0], 500.0, None)
            .is_none()
    );

    // 3. Rubberized bounce velocity dampening + clamping + NaN guard.
    assert_eq!(GrenadeDeliveryKind::Rubberized.to_grenade_delivery(), GrenadeDelivery::Rubberized);
    let bounced = GrenadeDeliveryKind::rubberized_bounce_velocity(
        [100.0, 0.0, -200.0],
        [0.0, 0.0, 1.0],
        0.80,
    );
    assert!((bounced[0] - 80.0).abs() < 1e-3);
    assert!((bounced[2] - 160.0).abs() < 1e-3);
    let clamped_bounce = GrenadeDeliveryKind::rubberized_bounce_velocity(
        [0.0, 0.0, -100.0],
        [0.0, 0.0, 1.0],
        5.0,
    );
    assert!((clamped_bounce[2] - 100.0 * MAX_RUBBERIZED_BOUNCE_DAMPING).abs() < 1e-3);
    assert_eq!(
        GrenadeDeliveryKind::rubberized_bounce_velocity([f32::NAN, 0.0, 0.0], [0.0, 0.0, 1.0], 0.8),
        [0.0, 0.0, 0.0]
    );

    // 4. Homing turn-rate clamping + NaN target safety.
    assert_eq!(GrenadeDeliveryKind::Homing.to_grenade_delivery(), GrenadeDelivery::Homing);
    let cur_vel = [500.0, 0.0, 0.0];
    let steered = GrenadeDeliveryKind::homing_steer_velocity(
        [0.0, 0.0, 0.0],
        cur_vel,
        [0.0, 1000.0, 0.0],
        500.0,
        999.0, // clamped to MAX_HOMING_TURN_RATE_RAD_S
        0.05,
    );
    let speed = sqrt_f64(
        f64::from(steered[0]) * f64::from(steered[0])
            + f64::from(steered[1]) * f64::from(steered[1])
            + f64::from(steered[2]) * f64::from(steered[2]),
    ) as f32;
    assert!((speed - 500.0).abs() < 1e-2);
    let dot = (steered[0] / speed).clamp(-1.0, 1.0);
    let turn_angle = acos_f64(f64::from(dot)) as f32;
    assert!(turn_angle <= MAX_HOMING_TURN_RATE_RAD_S * 0.05 + 1e-3);
    assert_eq!(
        GrenadeDeliveryKind::homing_steer_velocity(
            [0.0, 0.0, 0.0],
            cur_vel,
            [f32::NAN, 0.0, 0.0],
            500.0,
            4.0,
            0.05,
        ),
        cur_vel
    );

    // 5. MIRV hard child cap (<= 10) + spread clamp + NaN guard.
    let mirv_over = GrenadeDeliveryKind::Mirv {
        child_count: 255,
        child_spread_uu: f32::NAN,
    };
    assert_eq!(mirv_over.to_grenade_delivery(), GrenadeDelivery::Mirv);
    let sanitized = mirv_over.sanitized();
    assert!(matches!(
        sanitized,
        GrenadeDeliveryKind::Mirv {
            child_count,
            child_spread_uu
        } if child_count == MAX_MIRV_CHILD_COUNT && child_spread_uu.is_finite() && child_spread_uu <= MAX_MIRV_CHILD_SPREAD_UU
    ));
    let offsets = mirv_over.mirv_child_offsets();
    assert_eq!(offsets.len(), usize::from(MAX_MIRV_CHILD_COUNT));
    assert!(offsets.len() <= 10);
    for off in &offsets {
        assert!(off.iter().all(|c| c.is_finite()));
    }
    let children = mirv_over.spawn_mirv_children_spec(GrenadeSpec::default());
    assert_eq!(children.len(), usize::from(MAX_MIRV_CHILD_COUNT));
    assert!(children.iter().all(|(spec, _)| spec.damage.is_finite() && spec.blast_radius_uu.is_finite()));
    assert!(GrenadeDeliveryKind::Lobbed.mirv_child_offsets().is_empty());
}

#[test]
fn class_mod_rank_clamping_zero_gated_and_feeds_maya_skills() {
    assert_eq!(MAX_BASE_SKILL_RANK, 5);
    assert_eq!(MAX_COM_SKILL_BONUS, 6);
    assert_eq!(MAX_BOOSTED_SKILL_RANK, 11);

    // Untrained (base == 0) never receives COM bonuses.
    assert_eq!(effective_skill_rank_with_com(0, 6), 0);
    assert_eq!(effective_com_skill_rank(0, 6), 0);
    assert_eq!(clamp_maya_skill_rank_with_com(MayaSkillId::Ward, 0, 6), 0);

    // Trained skills clamp base 0..=5 + bonus 0..=6 -> 0..=11.
    assert_eq!(effective_skill_rank_with_com(5, 6), 11);
    assert_eq!(effective_com_skill_rank(5, 6), 11);
    assert_eq!(effective_skill_rank_with_com(99, 99), 11);
    assert_eq!(effective_skill_rank_with_com(2, 4), 6);
    assert_eq!(effective_skill_rank_with_com(2, 20), 8);

    // One-point skills cap base at 1 (+ up to 6 COM bonus = 7, never exceeding 11).
    assert_eq!(clamp_maya_skill_rank_with_com(MayaSkillId::CloudKill, 0, 5), 0);
    assert_eq!(clamp_maya_skill_rank_with_com(MayaSkillId::CloudKill, 5, 6), 7);
    assert_eq!(clamp_maya_skill_rank_with_com(MayaSkillId::Ruin, 1, 6), 7);

    // Feed Maya ranks + COM bonuses through LiveMayaSkillModifiers into mid/capstone formulas.
    let bonuses = vec![
        ("Ward".to_string(), 6),
        ("Helios".to_string(), 6),
        ("Backdraft".to_string(), 6),
        ("Inertia".to_string(), 6),
        ("Life Tap".to_string(), 6),
        ("Fleet".to_string(), 6), // untrained below -> must stay 0!
    ];
    let ranks = vec![
        (MayaSkillId::Ward, 5),
        (MayaSkillId::Helios, 5),
        (MayaSkillId::Backdraft, 5),
        (MayaSkillId::Inertia, 5),
        (MayaSkillId::LifeTap, 5),
        (MayaSkillId::Fleet, 0),
    ];
    let mods = LiveMayaSkillModifiers::from_maya_ranks_with_bonuses(true, &ranks, &bonuses);
    assert_eq!(mods.effective_rank(MayaSkillId::Ward), 11);
    assert_eq!(mods.effective_rank(MayaSkillId::Helios), 11);
    assert_eq!(mods.effective_rank(MayaSkillId::Backdraft), 11);
    assert_eq!(mods.effective_rank(MayaSkillId::Inertia), 11);
    assert_eq!(mods.effective_rank(MayaSkillId::LifeTap), 11);
    assert_eq!(mods.effective_rank(MayaSkillId::Fleet), 0);
    assert_eq!(mods.active_fleet_move_bonus(0.0), 0.0);

    let helios = mods.helios_nova_payload(12).expect("helios 11/5 payload");
    assert!(helios.fire_damage.is_finite() && helios.fire_damage > 0.0);
    let backdraft = mods
        .backdraft_shield_nova_payload(12)
        .expect("backdraft 11/5 payload");
    assert!(backdraft.fire_damage.is_finite() && backdraft.fire_damage > 0.0);
    let (shield_regen, reload_bonus) = mods.active_inertia_bonuses(true, 100.0);
    assert!(shield_regen.is_finite() && shield_regen > 0.0);
    assert!(reload_bonus.is_finite() && reload_bonus > 0.0);
    let heal = mods.active_life_tap_heal(true, 500.0);
    assert!(heal.is_finite() && heal > 0.0);
    let wep = mods.to_weapon_modifiers_with_context(MayaCombatContext {
        phaselock_active: true,
        kill_skill_active: true,
        ..MayaCombatContext::default()
    });
    assert_eq!(wep, wep.sanitized());
    assert!(wep.gun_damage_mult.is_finite() && wep.reload_speed_mult.is_finite());
}

#[test]
fn extreme_nan_inf_inputs_and_zero_panic_loadout_kick() {
    let mut nan_nova = ShieldArchetype::Nova {
        element: StatElement::Shock,
        nova_damage: f32::NAN,
        nova_radius_uu: f32::INFINITY,
        armed: true,
    }
    .sanitized();
    assert_eq!(nan_nova.try_trigger_nova(f32::NAN, 0.0), None);
    assert_eq!(nan_nova.try_trigger_nova(100.0, f32::NEG_INFINITY), None);
    assert_eq!(nan_nova.try_trigger_nova(100.0, 0.0), None);
    assert!(!nan_nova.notify_shield_recharged(f32::NAN, 100.0));
    assert!(!nan_nova.notify_shield_recharged(100.0, 0.0));

    let nan_amp = ShieldArchetype::Amp {
        amp_damage: f32::INFINITY,
        amp_drain: f32::NAN,
    };
    let (ad, ns) = nan_amp.try_fire_amp_shot(f32::NAN, 100.0);
    assert!(ad.is_finite() && ns.is_finite());
    assert_eq!(nan_amp.try_fire_amp_shot(100.0, f32::NAN), (0.0, 0.0));

    let nan_booster = ShieldArchetype::Booster {
        drop_chance: f32::NAN,
        restore_frac: f32::INFINITY,
    };
    assert_eq!(nan_booster.roll_booster_pickup(10.0, 100.0, f32::NAN), None);
    assert_eq!(nan_booster.roll_booster_pickup(f32::NAN, 100.0, 0.0), None);

    let nan_turtle = ShieldArchetype::Turtle {
        max_hp_penalty: f32::INFINITY,
    };
    assert_eq!(nan_turtle.apply_turtle_max_hp(f32::NEG_INFINITY), 1.0);

    let (imp, kick) = default_kick_profile_for_family(WeaponFamily::Pistol);
    assert!(imp.is_finite() && imp > 0.0);
    assert!(kick.recovery_time.is_finite() && kick.recovery_time > 0.0);
}
