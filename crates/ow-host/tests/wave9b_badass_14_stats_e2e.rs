//! Synthetic E2E verification for all 14 Badass Rank stats (`ShieldRechargeDelay`, `GunAccuracy`,
//! `RecoilReduction`, `ElementalEffectDamage` added to `loadout::BadassStat`).
//!
//! AI-assisted (Antigravity / Gemini Helium).
//! **UNVERIFIED** host-tuned diminishing-returns curve and modifier helpers.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

use ow_host::challenges_movie::{BadassBonusStat, ChallengeTracker};
use ow_host::loadout::{
    BADASS_DIMINISHING_RETURNS_EXPONENT, BadassRankProfile, BadassStat, BadassStatTokens,
    EquippedGearCombatStats, EquippedShieldStats, ShieldSpecialKind,
};
use ow_core::units::Rotator;
use ow_host::movement::collide::{Brush, CollisionWorld};
use ow_host::movement::mover::{MovementParams, Mover};
use ow_host::play::{PlayStats, PlayWorld};
use ow_save::model::{BADASS_STAT_COUNT, LEGACY_BADASS_STAT_COUNT, decode_host_session};

fn synthetic_world() -> CollisionWorld {
    let lo = [-2000.0, -2000.0, -100.0];
    let hi = [2000.0, 2000.0, 0.0];
    let mut pts = Vec::with_capacity(8);
    for i in 0..8 {
        pts.push([
            if i & 4 == 0 { lo[0] } else { hi[0] },
            if i & 2 == 0 { lo[1] } else { hi[1] },
            if i & 1 == 0 { lo[2] } else { hi[2] },
        ]);
    }
    CollisionWorld::new(vec![Brush::from_hull(&pts, &[], 0).expect("floor brush")])
}

fn synthetic_mover() -> Mover {
    Mover::spawn(MovementParams::maya(), [0.0, 0.0, 100.0], Rotator::new(0, 0, 0))
}

#[test]
fn all_14_badass_stats_round_trip_between_challenges_and_loadout() {
    assert_eq!(BadassBonusStat::ALL.len(), 14);
    assert_eq!(BadassStat::ALL.len(), 14);
    assert_eq!(BadassStat::ALL.len(), BADASS_STAT_COUNT);
    assert_eq!(BadassStat::LEGACY_ALL.len(), LEGACY_BADASS_STAT_COUNT);

    let mut seen_loadout = BTreeSet::new();
    for bonus in BadassBonusStat::ALL {
        let mapped = bonus
            .to_loadout_stat()
            .expect("all 14 BadassBonusStat variants must map to loadout::BadassStat");
        assert_eq!(BadassBonusStat::from_loadout_stat(mapped), bonus);
        assert!(
            seen_loadout.insert(mapped),
            "duplicate loadout mapping for {bonus:?} -> {mapped:?}"
        );
    }
    assert_eq!(seen_loadout.len(), 14);

    for stat in BadassStat::ALL {
        let bonus = BadassBonusStat::from_loadout_stat(stat);
        assert_eq!(bonus.to_loadout_stat(), Some(stat));
        assert!(!stat.label().is_empty());
    }
}

#[test]
fn challenge_tracker_syncs_all_14_redeemed_stats_to_badass_profile() {
    let mut tracker = ChallengeTracker::new_vertical_slice("Sanctuary");
    // Grant enough rank for >= 14 Badass Tokens.
    let _ = tracker.award_badass_rank(5_000);
    assert!(
        tracker.badass_tokens_available() >= 14,
        "expected >= 14 tokens at rank 5000, got {}",
        tracker.badass_tokens_available()
    );

    for bonus in BadassBonusStat::ALL {
        let redeemed = tracker
            .redeem_token(bonus)
            .expect("token redemption should succeed");
        assert_eq!(redeemed.stat, bonus);
        assert!(redeemed.new_total_tenths > 0);
    }

    let mut profile = BadassRankProfile::default();
    tracker.sync_to_badass_profile(&mut profile);
    assert!(profile.enabled);
    assert_eq!(profile.rank, 5_000);

    for stat in BadassStat::ALL {
        let bonus = BadassBonusStat::from_loadout_stat(stat);
        let expected_pct = (f64::from(tracker.raw_stat_bonus_tenths(bonus)) / 10.0) as f32;
        let actual_pct = profile.tokens_spent.get_pct(stat);
        assert!(
            actual_pct > 0.0 && (actual_pct - expected_pct).abs() < 1e-4,
            "{stat:?}: expected {expected_pct}%, got {actual_pct}%"
        );
    }

    // Disabling bonuses on the tracker propagates cleanly and neutralizes all 4 new multipliers.
    assert!(!tracker.toggle_bonuses());
    tracker.sync_to_badass_profile(&mut profile);
    assert!(!profile.enabled);
    assert_eq!(profile.shield_recharge_delay_multiplier(), 1.0);
    assert_eq!(profile.gun_accuracy_multiplier(), 1.0);
    assert_eq!(profile.recoil_reduction_multiplier(), 1.0);
    assert_eq!(profile.elemental_effect_damage_multiplier(), 1.0);
}

#[test]
fn four_new_stat_multipliers_are_finite_clamped_and_monotonic() {
    let mut profile = BadassRankProfile::default();

    // Neutral at 0 tokens.
    assert_eq!(profile.shield_recharge_delay_multiplier(), 1.0);
    assert_eq!(profile.gun_accuracy_multiplier(), 1.0);
    assert_eq!(profile.recoil_reduction_multiplier(), 1.0);
    assert_eq!(profile.elemental_effect_damage_multiplier(), 1.0);

    let new_four = [
        BadassStat::ShieldRechargeDelay,
        BadassStat::GunAccuracy,
        BadassStat::RecoilReduction,
        BadassStat::ElementalEffectDamage,
    ];

    for step in 1..=5u32 {
        for stat in new_four {
            let pct = profile.spend_token(stat);
            let expected =
                ow_core::num::pow_f64(f64::from(step), BADASS_DIMINISHING_RETURNS_EXPONENT) as f32;
            assert!((pct - expected).abs() < 1e-4);
        }

        let delay = profile.shield_recharge_delay_multiplier();
        let acc = profile.gun_accuracy_multiplier();
        let recoil = profile.recoil_reduction_multiplier();
        let elem = profile.elemental_effect_damage_multiplier();

        assert!(delay.is_finite() && delay > 0.0 && delay < 1.0);
        assert!(acc.is_finite() && acc > 0.0 && acc < 1.0);
        assert!(recoil.is_finite() && recoil > 0.0 && recoil < 1.0);
        assert!(elem.is_finite() && elem > 1.0 && elem <= 6.0);
    }

    // Gear integration applies ShieldRechargeDelay and ElementalEffectDamage.
    let base_gear = EquippedGearCombatStats {
        shield: EquippedShieldStats {
            capacity: 500.0,
            recharge_rate: 100.0,
            recharge_delay_s: 4.0,
            elemental_resist_name: None,
            special: ShieldSpecialKind::None,
        },
        elemental_damage_bonus: 0.10,
        ..EquippedGearCombatStats::default()
    };
    let boosted = base_gear.with_badass_rank(&profile);
    assert!(boosted.shield.recharge_delay_s < base_gear.shield.recharge_delay_s);
    assert!(boosted.shield.recharge_delay_s > 0.0 && boosted.shield.recharge_delay_s.is_finite());
    assert!(boosted.elemental_damage_bonus > base_gear.elemental_damage_bonus);

    // Extreme / non-finite values sanitize cleanly without NaN or Inf.
    let dirty = BadassRankProfile::new(
        true,
        999,
        BadassStatTokens {
            shield_recharge_delay_pct: f32::NAN,
            gun_accuracy_pct: f32::INFINITY,
            recoil_reduction_pct: -100.0,
            elemental_effect_damage_pct: 99_999.0,
            ..BadassStatTokens::default()
        },
    );
    assert_eq!(dirty.shield_recharge_delay_multiplier(), 1.0);
    assert_eq!(dirty.gun_accuracy_multiplier(), 1.0);
    assert_eq!(dirty.recoil_reduction_multiplier(), 1.0);
    assert!(
        dirty.elemental_effect_damage_multiplier().is_finite()
            && (dirty.elemental_effect_damage_multiplier() - 6.0).abs() < 1e-5
    );
}

#[test]
fn play_world_save_load_round_trips_legacy_10_without_panic_when_all_14_populated() {
    let mut bar = BadassRankProfile::default();
    bar.rank = 420;
    bar.enabled = true;
    for stat in BadassStat::ALL {
        bar.spend_token(stat);
    }
    // Spend an extra token on GunDamage and ShieldRechargeDelay to differentiate values.
    let expected_gun_pct = bar.spend_token(BadassStat::GunDamage);
    let expected_delay_pct = bar.spend_token(BadassStat::ShieldRechargeDelay);
    assert!(expected_delay_pct > 1.0);

    let src = PlayWorld::new(
        synthetic_world(),
        synthetic_mover(),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Sanctuary_P")
    .with_badass_rank(bar);

    let saved = src.export_host_save(1, "Sanctuary_P");
    assert_eq!(saved.world.badass_rank, 420);
    assert!(saved.world.badass_bonuses_enabled);
    assert_eq!(saved.world.badass_stat_bonuses_pct.len(), BADASS_STAT_COUNT);

    let encoded = saved.encode_host_session().expect("encode save");
    let decoded = decode_host_session(&encoded).expect("decode save");

    let mut dst = PlayWorld::new(
        synthetic_world(),
        synthetic_mover(),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Sanctuary_P");
    dst.import_host_save(&decoded);

    assert_eq!(dst.badass_rank().rank, 420);
    assert!(dst.badass_rank().enabled);
    assert!(
        (dst.badass_rank()
            .tokens_spent
            .get_pct(BadassStat::GunDamage)
            - expected_gun_pct)
            .abs()
            < 1e-3
    );
    for stat in BadassStat::LEGACY_ALL {
        if stat != BadassStat::GunDamage {
            assert!(
                (dst.badass_rank().tokens_spent.get_pct(stat) - 1.0).abs() < 1e-3,
                "legacy stat {stat:?} did not round-trip"
            );
        }
    }
}
