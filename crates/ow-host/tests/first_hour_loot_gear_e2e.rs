//! End-to-end synthetic tests for First-Hour BL2 Boss Dedicated Loot, Hammerlock Starter Shield,
//! Loot Beam Rarity Colours, Safe Ballistic Grounding, and Gear Equip Stat Updates
//! (`Glacial_P` -> `SouthernShelf_P` -> `Ice_P` -> `Sanctuary_P`).
//!
//! AI-assisted (Antigravity / Gemini Helium Medium). All host loot/drop tunings remain `UNVERIFIED`.

use ow_host::inventory::GearSlotKind;
use ow_host::loadout::{EquippedGearCombatStats, WeaponFamily};
use ow_host::loot::{
    BossLootPoolKind, FIRST_HOUR_DEDICATED_LEGENDARY_CHANCE_PCT, LOOT_BEAM_COLOR_AMMO,
    LOOT_BEAM_COLOR_CASH, LOOT_BEAM_COLOR_COMMON, LOOT_BEAM_COLOR_ERIDIUM, LOOT_BEAM_COLOR_HEALTH,
    LOOT_BEAM_COLOR_LEGENDARY, LOOT_BEAM_COLOR_RARE, LOOT_BEAM_COLOR_UNCOMMON,
    LOOT_BEAM_COLOR_VERY_RARE, LOOT_MAX_BALLISTIC_FLIGHT_SEC, LOOT_REST_Z_OFFSET_UU,
    LootPickupKind, LootWorldState, StaticPickupFlavor, beam_color_for_rarity_with,
    cooked_fallback_rarity_linear_color, make_hammerlock_starter_shield,
    roll_boss_signature_drop, roll_first_hour_boss_drops, validate_rolled_weapon_slot,
};
use ow_host::weapon_firing_data::DamageElement;

#[test]
fn knuckle_dragger_first_hour_fountain_and_dedicated_legendary() {
    let mut saw_legendary = 0usize;
    let trials = 120u64;
    for seed in 1..=trials {
        let drops = roll_first_hour_boss_drops(BossLootPoolKind::KnuckleDragger, 2, true, seed * 0x517C);
        assert!(drops.len() >= 5, "expected Knuckle Dragger starter fountain");

        let mut has_pistol = false;
        let mut has_pistol_ammo = false;
        let mut has_cash = false;
        let mut has_health = false;

        for entry in &drops {
            match &entry.kind {
                LootPickupKind::Weapon { slot } => {
                    validate_rolled_weapon_slot(slot).expect("valid Knuckle Dragger weapon");
                    assert_eq!(slot.weapon_type, WeaponFamily::Pistol);
                    if slot.rarity_name == "Legendary" {
                        assert_eq!(slot.manufacturer, "Dahl");
                        assert_eq!(slot.card_element.as_deref(), Some("corrosive"));
                        assert_eq!(slot.stats.automatic_burst_count, 3);
                        assert_eq!(slot.stats.firing_profile.element, DamageElement::Corrosive);
                        saw_legendary += 1;
                    } else {
                        has_pistol = true;
                    }
                }
                LootPickupKind::Gear { item } => {
                    assert_ne!(
                        item.slot,
                        GearSlotKind::Shield,
                        "Knuckle Dragger on Glacial_P must not drop shields before Hammerlock"
                    );
                }
                LootPickupKind::Ammo {
                    family: WeaponFamily::Pistol,
                    amount,
                } if *amount > 0 => {
                    has_pistol_ammo = true;
                }
                LootPickupKind::Cash { amount } if *amount > 0 => {
                    has_cash = true;
                }
                LootPickupKind::Health { amount } if *amount > 0.0 => {
                    has_health = true;
                }
                _ => {}
            }
        }

        assert!(has_pistol, "expected guaranteed starter pistol");
        assert!(has_pistol_ammo, "expected guaranteed pistol ammo");
        assert!(has_cash, "expected cash drop");
        assert!(has_health, "expected health drop");
    }

    assert!(
        FIRST_HOUR_DEDICATED_LEGENDARY_CHANCE_PCT > 0
            && FIRST_HOUR_DEDICATED_LEGENDARY_CHANCE_PCT <= 25
    );
    assert!(
        saw_legendary > 0 && saw_legendary < trials as usize,
        "expected probabilistic Knuckle Dragger legendary drops across {trials} seeds, got {saw_legendary}"
    );
}

#[test]
fn hammerlock_starter_shield_cycles_brands_and_equips_live_stats() {
    let expected = ["Tediore", "Anshin", "Pangolin"];
    for (idx, brand) in expected.iter().enumerate() {
        let shield = make_hammerlock_starter_shield(2 + (idx as u32 % 2), idx as u64, 900 + idx as u64);
        assert_eq!(shield.slot, GearSlotKind::Shield);
        assert_eq!(shield.manufacturer, *brand);
        assert!((2..=3).contains(&shield.level));
        assert!(shield.visual.has_3d_asset(), "shield must carry a valid 3D visual spec");

        let stats = EquippedGearCombatStats::from_equipped_slots(Some(&shield), None, None, None);
        assert!(stats.shield.capacity.is_finite() && stats.shield.capacity > 0.0);
        assert!(stats.shield.recharge_rate.is_finite() && stats.shield.recharge_rate > 0.0);
        assert!(stats.shield.recharge_delay_s.is_finite() && stats.shield.recharge_delay_s > 0.0);
    }

    // Spawning via LootWorldState keeps the shield grounded above floor origin.
    let mut world = LootWorldState::empty().with_seed(42);
    let id = world.spawn_hammerlock_starter_shield([100.0, 200.0, 50.0], 3, 0);
    world.step(1.0);
    let pickup = world.pickups().iter().find(|p| p.id == id).expect("spawned shield");
    assert!(!pickup.is_airborne());
    assert!((pickup.position[2] - (50.0 + LOOT_REST_Z_OFFSET_UU)).abs() < 1e-3);
}

#[test]
fn boom_bewm_guarantees_first_grenade_mod_and_rolls_mirv_legendary() {
    let mut saw_mirv = 0usize;
    let trials = 120u64;
    for seed in 1..=trials {
        let drops = roll_first_hour_boss_drops(BossLootPoolKind::BoomBewm, 4, true, seed * 0x243F);
        let mut starter_grenade = None;
        let mut has_grenade_pickup = false;
        let mut has_ammo = false;
        let mut has_cash = false;

        for entry in &drops {
            match &entry.kind {
                LootPickupKind::Gear { item } if item.slot == GearSlotKind::GrenadeMod => {
                    if item.rarity_name == "Legendary" {
                        assert_eq!(item.manufacturer, "Torgue");
                        assert_eq!(item.element.as_deref(), Some("explosive"));
                        assert!(item.stats.iter().any(|r| r.key == "mirvchildren" && r.value >= 4.0));
                        saw_mirv += 1;
                    } else {
                        starter_grenade = Some(item.as_ref());
                    }
                }
                LootPickupKind::Grenade { amount } if *amount > 0 => {
                    has_grenade_pickup = true;
                }
                LootPickupKind::Ammo { amount, .. } if *amount > 0 => {
                    has_ammo = true;
                }
                LootPickupKind::Cash { amount } if *amount > 0 => {
                    has_cash = true;
                }
                _ => {}
            }
        }

        let gren = starter_grenade.expect("Boom & Bewm must guarantee first grenade mod even at Lv 4");
        assert!(has_grenade_pickup, "Boom & Bewm must drop a real Grenade ammo pickup");
        assert!(has_ammo && has_cash, "Boom & Bewm must drop ammo and cash");

        let equipped = EquippedGearCombatStats::from_equipped_slots(None, Some(gren), None, None);
        assert!(equipped.grenade.damage.is_finite() && equipped.grenade.damage > 0.0);
        assert!(equipped.grenade.blast_radius_uu.is_finite() && equipped.grenade.blast_radius_uu > 0.0);
        assert!(equipped.grenade.fuse_time_s.is_finite() && equipped.grenade.fuse_time_s >= 0.0);
    }

    assert!(
        saw_mirv > 0 && saw_mirv < trials as usize,
        "expected probabilistic Boom & Bewm legendary MIRV drops across {trials} seeds, got {saw_mirv}"
    );

    // Direct Boom & Bewm signature MIRV equips cleanly into EquippedGearCombatStats.
    let (kind, _) =
        roll_boss_signature_drop(BossLootPoolKind::BoomBewm, 5, 777).expect("Boom & Bewm signature");
    let LootPickupKind::Gear { item } = kind else {
        panic!("expected Gear grenade mod");
    };
    let stats = EquippedGearCombatStats::from_equipped_slots(None, Some(&item), None, None);
    assert!(stats.grenade.damage > 0.0);
    assert_eq!(stats.grenade.element_name, "Explosive");
}

#[test]
fn captain_flynt_guarantees_unique_incendiary_pistol_on_first_kill() {
    for seed in 1..=25u64 {
        let drops = roll_first_hour_boss_drops(BossLootPoolKind::CaptainFlynt, 5, true, seed * 0x1337);
        let weapons: Vec<_> = drops
            .iter()
            .filter_map(|e| match &e.kind {
                LootPickupKind::Weapon { slot } => Some(slot.as_ref()),
                _ => None,
            })
            .collect();
        assert!(
            weapons.len() >= 2,
            "Captain Flynt first kill must drop chest-tier weapon + guaranteed unique pistol"
        );
        for w in &weapons {
            validate_rolled_weapon_slot(w).expect("valid Captain Flynt weapon");
        }
        assert!(
            weapons.iter().any(|w| {
                w.rarity_name == "Rare"
                    && w.manufacturer == "Bandit"
                    && w.weapon_type == WeaponFamily::Pistol
                    && w.card_element.as_deref() == Some("fire")
                    && w.stats.firing_profile.element == DamageElement::Fire
            }),
            "Captain Flynt first kill must guarantee unique Rare Bandit incendiary pistol"
        );
        assert!(
            drops
                .iter()
                .any(|e| matches!(e.kind, LootPickupKind::Eridium { amount } if amount > 0)),
            "Captain Flynt must drop Eridium"
        );
    }

    // Repeat kills are probabilistic (~10%) rather than 100% guaranteed.
    let mut repeat_uniques = 0usize;
    for seed in 1..=80u64 {
        let drops =
            roll_first_hour_boss_drops(BossLootPoolKind::CaptainFlynt, 5, false, seed * 0x9E37);
        if drops.iter().any(|e| match &e.kind {
            LootPickupKind::Weapon { slot } => {
                slot.display_name == "Captains Ember Repeater" && slot.rarity_name == "Rare"
            }
            _ => false,
        }) {
            repeat_uniques += 1;
        }
    }
    assert!(repeat_uniques < 80, "repeat kills must not always drop the first-kill unique");
}

#[test]
fn startup_upk_rarity_beam_colors_and_ballistic_floor_clamp_hold() {
    // 1. Exact Startup.upk linear RGB fallback colors across all first-hour tiers.
    assert_eq!(cooked_fallback_rarity_linear_color("Common"), LOOT_BEAM_COLOR_COMMON);
    assert_eq!(cooked_fallback_rarity_linear_color("Uncommon"), LOOT_BEAM_COLOR_UNCOMMON);
    assert_eq!(cooked_fallback_rarity_linear_color("Rare"), LOOT_BEAM_COLOR_RARE);
    assert_eq!(cooked_fallback_rarity_linear_color("Epic"), LOOT_BEAM_COLOR_VERY_RARE);
    assert_eq!(cooked_fallback_rarity_linear_color("Legendary"), LOOT_BEAM_COLOR_LEGENDARY);
    assert_eq!(cooked_fallback_rarity_linear_color("Eridium"), LOOT_BEAM_COLOR_ERIDIUM);
    assert_eq!(cooked_fallback_rarity_linear_color("Cash"), LOOT_BEAM_COLOR_CASH);
    assert_eq!(cooked_fallback_rarity_linear_color("Health"), LOOT_BEAM_COLOR_HEALTH);
    assert_eq!(cooked_fallback_rarity_linear_color("Ammo"), LOOT_BEAM_COLOR_AMMO);

    assert_eq!(StaticPickupFlavor::EridiumBar.rarity_color(), LOOT_BEAM_COLOR_ERIDIUM);
    assert_eq!(StaticPickupFlavor::CashStack.rarity_color(), LOOT_BEAM_COLOR_CASH);
    assert_eq!(StaticPickupFlavor::HealthVial.rarity_color(), LOOT_BEAM_COLOR_HEALTH);
    assert_eq!(
        StaticPickupFlavor::AmmoBox(WeaponFamily::Pistol).rarity_color(),
        LOOT_BEAM_COLOR_AMMO
    );
    assert_eq!(StaticPickupFlavor::GrenadePickup.rarity_color(), LOOT_BEAM_COLOR_AMMO);

    // Legendary beam color is brighter/boosted above base linear color.
    let leg_beam = beam_color_for_rarity_with(None, "Legendary");
    assert!(leg_beam[0] >= LOOT_BEAM_COLOR_LEGENDARY[0]);
    assert!(leg_beam[1] >= LOOT_BEAM_COLOR_LEGENDARY[1]);

    // 2. First-hour boss fountain drops settle safely onto/above the floor and emit valid beams.
    let floor_z = 120.0_f32;
    let mut world = LootWorldState::empty().with_seed(2026);
    let ids = world.spawn_first_hour_boss_loot(
        BossLootPoolKind::CaptainFlynt,
        [10.0, 20.0, floor_z],
        0.0,
        5,
        true,
    );
    assert!(!ids.is_empty());

    // Step past the max ballistic flight timeout in bounded increments.
    for _ in 0..8 {
        world.step(LOOT_MAX_BALLISTIC_FLIGHT_SEC * 0.25);
    }
    for pickup in world.pickups() {
        assert!(!pickup.is_airborne(), "pickup {} must settle", pickup.id);
        assert!(pickup.position.iter().all(|c| c.is_finite()));
        assert!(
            pickup.position[2] >= floor_z + LOOT_REST_Z_OFFSET_UU - 1e-3,
            "pickup {} fell below floor: {} < {}",
            pickup.id,
            pickup.position[2],
            floor_z + LOOT_REST_Z_OFFSET_UU
        );
    }
    let beams = world.loot_beams();
    assert_eq!(beams.len(), world.pickups().len());
    for beam in &beams {
        assert!(beam.is_valid(), "invalid loot beam: {beam:?}");
    }
}
