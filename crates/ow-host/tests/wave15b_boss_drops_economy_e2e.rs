//! Wave 15B E2E tests: First-Hour Dedicated Boss Drop Pools, Maya Siren Class Mod & Relic
//! Archetype Generators (`#1368` `<= 11/5` cap integration), and Vendor Item-of-the-Day & Lv 1–80
//! economy scaling.
//!
//! AI-assisted (Antigravity / remote zuhuPC worker).

use ow_host::loadout::{
    EquippedGearCombatStats, FirstHourRelicArchetype, GestaltParts, LoadoutSlot,
    MayaClassModArchetype, WeaponFamily, build_first_hour_relic_archetype,
    build_maya_class_mod_archetype, maya_class_mod_skill_rank_bonus,
};
use ow_host::loot::{
    BossSpecialTrait, DedicatedRarityBadge, FirstHourBossId, LootPickupKind,
    roll_first_hour_boss_dedicated_drop, roll_first_hour_boss_dedicated_drop_with_story_flag,
};
use ow_host::skill_effects::{LiveMayaSkillModifiers, MAX_BOOSTED_SKILL_RANK, MayaSkillId};
use ow_host::vendors::{
    VENDOR_IOTD_MIN_RARITY_RANK, ensure_iotd_min_rarity_name, roll_stock_for_kind,
    vendor_countdown_remaining_secs, vendor_level_scaled_price_u32, vendor_rarity_rank,
};
use ow_host::weapon::WeaponStats;
use ow_mission::vendors::ShopKind;

#[test]
fn first_hour_all_seven_bosses_deterministic_and_bounded() {
    assert_eq!(FirstHourBossId::ALL.len(), 7);
    for boss in FirstHourBossId::ALL {
        let a = roll_first_hour_boss_dedicated_drop(boss, 12, 0xCAFE_BABE_1234);
        let b = roll_first_hour_boss_dedicated_drop(boss, 12, 0xCAFE_BABE_1234);
        assert_eq!(a.boss, boss);
        assert_eq!(b.boss, boss);
        assert_eq!(a.archetype_tag, b.archetype_tag);
        assert_eq!(a.rarity, b.rarity);
        assert_eq!(a.trait_flag, b.trait_flag);
        assert_eq!(a.guaranteed_first_kill, b.guaranteed_first_kill);
        assert_eq!(a.level, 12);
        assert!(!a.trait_flag.summary().is_empty());

        // Level clamping 0 -> 1 and 999 -> 80.
        let low = roll_first_hour_boss_dedicated_drop(boss, 0, 7);
        let high = roll_first_hour_boss_dedicated_drop(boss, 999, 7);
        assert_eq!(low.level, 1);
        assert_eq!(high.level, 80);

        match &a.drop {
            LootPickupKind::Weapon { slot } => {
                assert_eq!(slot.level, 12);
                assert!(slot.stats.damage.is_finite() && slot.stats.damage > 0.0);
                assert!(slot.stats.firing_profile.max_range_uu.is_finite() && slot.stats.firing_profile.max_range_uu > 0.0);
            }
            LootPickupKind::Gear { item } => {
                assert_eq!(item.level, 12);
                assert!(item.monetary_value > 0);
            }
            other => panic!("unexpected dedicated drop variant for {boss:?}: {other:?}"),
        }
    }
}

#[test]
fn first_hour_boss_specific_archetypes_and_flynt_story_flag() {
    let kd = roll_first_hour_boss_dedicated_drop(FirstHourBossId::KnuckleDragger, 2, 1);
    assert_eq!(kd.archetype_tag, "hornet");
    assert_eq!(kd.rarity, DedicatedRarityBadge::Legendary);
    assert_eq!(kd.trait_flag, BossSpecialTrait::CorrosiveBurst);
    if let LootPickupKind::Weapon { slot } = kd.drop {
        assert_eq!(slot.manufacturer, "Dahl");
        assert_eq!(slot.card_element.as_deref(), Some("corrosive"));
        assert_eq!(slot.stats.automatic_burst_count, 3);
    } else {
        panic!("Knuckle Dragger must drop a weapon");
    }

    let bb = roll_first_hour_boss_dedicated_drop(FirstHourBossId::BoomBewm, 4, 2);
    assert_eq!(bb.archetype_tag, "bonus_package");
    assert_eq!(bb.trait_flag, BossSpecialTrait::DoubleMirv);
    assert!(matches!(bb.drop, LootPickupKind::Gear { .. }));

    // Captain Flynt first kill guarantees Tinderbox story drop.
    let flynt_story =
        roll_first_hour_boss_dedicated_drop_with_story_flag(FirstHourBossId::CaptainFlynt, 6, true, 0);
    assert_eq!(flynt_story.archetype_tag, "tinderbox");
    assert_eq!(flynt_story.rarity, DedicatedRarityBadge::Unique);
    assert_eq!(flynt_story.trait_flag, BossSpecialTrait::GuaranteedStoryFire);
    assert!(flynt_story.guaranteed_first_kill);

    // Across seeds, Captain Flynt exposes both Tinderbox and Thunderball Fists.
    let mut saw_tinderbox = false;
    let mut saw_thunderball = false;
    for seed in 0..64 {
        let d = roll_first_hour_boss_dedicated_drop(FirstHourBossId::CaptainFlynt, 6, seed);
        if d.archetype_tag == "tinderbox" {
            saw_tinderbox = true;
        }
        if d.archetype_tag == "thunderball_fists" {
            saw_thunderball = true;
            assert_eq!(d.rarity, DedicatedRarityBadge::Legendary);
            assert_eq!(d.trait_flag, BossSpecialTrait::DelayedShockOrb);
        }
    }
    assert!(saw_tinderbox && saw_thunderball);

    let mg = roll_first_hour_boss_dedicated_drop(FirstHourBossId::Midgemong, 7, 3);
    assert_eq!(mg.archetype_tag, "kerblaster");
    assert_eq!(mg.trait_flag, BossSpecialTrait::RocketAssaultRifle);

    let sl = roll_first_hour_boss_dedicated_drop(FirstHourBossId::SavageLee, 9, 4);
    assert_eq!(sl.archetype_tag, "unkempt_harold");
    assert_eq!(sl.trait_flag, BossSpecialTrait::MultiPelletExplosive);
    if let LootPickupKind::Weapon { slot } = sl.drop {
        assert_eq!(slot.manufacturer, "Torgue");
        assert!(slot.stats.projectiles.unwrap_or(1.0) >= 5.0);
    } else {
        panic!("Savage Lee must drop a weapon");
    }

    let boll = roll_first_hour_boss_dedicated_drop(FirstHourBossId::Boll, 9, 5);
    assert_eq!(boll.archetype_tag, "fastball");
    assert_eq!(boll.trait_flag, BossSpecialTrait::HighVelocityImpact);
    assert!(matches!(boll.drop, LootPickupKind::Gear { .. }));

    let dm = roll_first_hour_boss_dedicated_drop(FirstHourBossId::DocMercy, 10, 6);
    assert_eq!(dm.archetype_tag, "infinity");
    assert_eq!(dm.trait_flag, BossSpecialTrait::InfiniteMagazine);
    if let LootPickupKind::Weapon { slot } = dm.drop {
        assert_eq!(slot.manufacturer, "Vladof");
        assert_eq!(slot.stats.clip_size, Some(1));
    } else {
        panic!("Doc Mercy must drop a weapon");
    }
}

#[test]
fn maya_class_mod_archetypes_wire_into_1368_skill_cap() {
    assert_eq!(MayaClassModArchetype::ALL.len(), 6);
    for rarity in ["Common", "Uncommon", "Rare", "Epic", "Legendary"] {
        let b_low = maya_class_mod_skill_rank_bonus(rarity, 10);
        let b_high = maya_class_mod_skill_rank_bonus(rarity, 80);
        assert!((1..=5).contains(&b_low));
        assert!((1..=5).contains(&b_high));
        assert!(b_high >= b_low);
    }

    for archetype in MayaClassModArchetype::ALL {
        let com = build_maya_class_mod_archetype(archetype, "Legendary", 60, 0xABCD);
        assert_eq!(com.level, 60);
        let stats = EquippedGearCombatStats::from_equipped_slots(None, None, Some(&com), None);
        assert_eq!(stats.class_mod_skill_bonuses.len(), 3);
        for (skill_name, bonus) in &stats.class_mod_skill_bonuses {
            assert!((1..=5).contains(bonus));
            assert!(
                MayaSkillId::from_node_id_or_name(skill_name, skill_name).is_some(),
                "unrecognized Maya skill name {skill_name:?} on {archetype:?}"
            );
        }

        // Verify integration with #1368's MAX_BOOSTED_SKILL_RANK (11/5) cap.
        let (first_name, first_bonus) = &stats.class_mod_skill_bonuses[0];
        let skill_id = MayaSkillId::from_node_id_or_name(first_name, first_name)
            .unwrap_or(MayaSkillId::Wreck);
        let mods_trained = LiveMayaSkillModifiers::from_maya_ranks_with_bonuses(
            true,
            &[(skill_id, 5)],
            &stats.class_mod_skill_bonuses,
        );
        let eff = mods_trained.effective_rank(skill_id);
        assert_eq!(eff, (5u8.saturating_add(*first_bonus)).min(MAX_BOOSTED_SKILL_RANK));
        assert!(eff <= 11);

        // Stack extreme bonuses to prove the <= 11/5 ceiling holds.
        let mods_capped = LiveMayaSkillModifiers::from_maya_ranks_with_bonuses(
            true,
            &[(skill_id, 5)],
            &[(first_name.to_string(), 20)],
        );
        assert_eq!(mods_capped.effective_rank(skill_id), MAX_BOOSTED_SKILL_RANK);

        // Untrained skill (base_rank == 0) receives zero bonus even with a Class Mod equipped.
        let mods_untrained = LiveMayaSkillModifiers::from_maya_ranks_with_bonuses(
            true,
            &[(skill_id, 0)],
            &stats.class_mod_skill_bonuses,
        );
        assert_eq!(mods_untrained.effective_rank(skill_id), 0);
    }
}

#[test]
fn first_hour_relic_archetypes_apply_expected_combat_bonuses() {
    assert_eq!(FirstHourRelicArchetype::ALL.len(), 5);
    for archetype in FirstHourRelicArchetype::ALL {
        let relic = build_first_hour_relic_archetype(archetype, "Rare", 15, 0x999);
        let stats = EquippedGearCombatStats::from_equipped_slots(None, None, None, Some(&relic));
        match archetype {
            FirstHourRelicArchetype::Vitality => assert!(stats.max_health_bonus > 0.0),
            FirstHourRelicArchetype::Stockpile => {
                assert!(stats.ammo_pool_bonus > 0.0);
                assert!(stats.grenade.max_grenades_bonus >= 2);
            }
            FirstHourRelicArchetype::Proficiency => assert!(stats.cooldown_rate_bonus > 0.0),
            FirstHourRelicArchetype::Aggression => assert!(stats.gun_damage_bonus > 0.0),
            FirstHourRelicArchetype::Elemental => assert!(stats.elemental_damage_bonus > 0.0),
            other => panic!("unexpected relic archetype: {other:?}"),
        }
    }
}

#[test]
fn vendor_iotd_guarantees_rare_plus_and_lv80_pricing_never_overflows() {
    assert_eq!(ensure_iotd_min_rarity_name("Common"), "Rare");
    assert_eq!(ensure_iotd_min_rarity_name("Uncommon"), "Rare");
    assert_eq!(ensure_iotd_min_rarity_name("Rare"), "Rare");
    assert_eq!(ensure_iotd_min_rarity_name("Epic"), "Epic");
    assert_eq!(ensure_iotd_min_rarity_name("Legendary"), "Legendary");

    // Weapons vendor upgrades a Common featured pool item to Rare+.
    let common_pistol = LoadoutSlot::new(
        "Test Repeater",
        "Dahl",
        WeaponFamily::Pistol,
        "Common",
        8,
        WeaponStats::new(22.0, 0.2, Some(1.0), Some(4000.0)),
        GestaltParts::default(),
    );
    let weapons_stock = roll_stock_for_kind(ShopKind::Weapons, 8, 0, &[common_pistol]);
    let w_iotd = weapons_stock.iter().find(|it| it.featured).expect("weapon IOTD");
    assert!(vendor_rarity_rank(&w_iotd.rarity_name) >= VENDOR_IOTD_MIN_RARITY_RANK);

    let items_stock = roll_stock_for_kind(ShopKind::Items, 8, 0, &[]);
    let i_iotd = items_stock.iter().find(|it| it.featured).expect("items IOTD");
    assert!(vendor_rarity_rank(&i_iotd.rarity_name) >= VENDOR_IOTD_MIN_RARITY_RANK);

    let health_stock = roll_stock_for_kind(ShopKind::Health, 8, 0, &[]);
    let h_iotd = health_stock.iter().find(|it| it.featured).expect("health IOTD");
    assert!(vendor_rarity_rank(&h_iotd.rarity_name) >= VENDOR_IOTD_MIN_RARITY_RANK);

    // Exponential Lv 1..=80 pricing: strictly monotonic for modest base, saturates cleanly for huge base.
    assert_eq!(vendor_level_scaled_price_u32(0, 80), 0);
    assert_eq!(vendor_level_scaled_price_u32(100, 0), 100);
    assert_eq!(vendor_level_scaled_price_u32(100, 1), 100);
    let mut prev = 0u32;
    for lvl in 1..=80 {
        let p = vendor_level_scaled_price_u32(100, lvl);
        assert!(p >= prev, "price regressed at lvl {lvl}");
        prev = p;
    }
    assert_eq!(vendor_level_scaled_price_u32(u32::MAX / 2, 80), u32::MAX);
    assert_eq!(vendor_level_scaled_price_u32(u32::MAX, 999), u32::MAX);

    // Deterministic refresh timer countdown.
    assert_eq!(vendor_countdown_remaining_secs(1200.0, 15.5), 1184.5);
    assert_eq!(vendor_countdown_remaining_secs(10.0, 25.0), 0.0);
    assert_eq!(vendor_countdown_remaining_secs(f32::NAN, 1.0), 0.0);
    assert_eq!(vendor_countdown_remaining_secs(120.0, f32::NAN), 120.0);
}
