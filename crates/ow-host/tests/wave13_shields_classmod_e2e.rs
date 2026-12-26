//! Synthetic E2E verification for Wave 13 #2:
//! - Class Mod `+Skill` rank boosting (`base_rank >= 1`, capped at `MAX_BOOSTED_SKILL_RANK = 11`)
//!   wired live through `loadout.rs` -> `skill_effects.rs` -> `play/world_impl_b.rs`.
//! - Shield archetypes (`Absorb`, `Spike`, `Booster`) live evaluators & `PlayWorld` helper hooks.
//! - Multi-pellet Amp Shield split guard verification (`eval_amp_shot_for_weapon`).
//!
//! AI-assisted (Antigravity / Gemini Helium).
//! **UNVERIFIED** host shield/booster/cap tunings.

use std::cell::RefCell;
use std::rc::Rc;

use ow_core::units::Rotator;
use ow_host::inventory::{GearItem, GearSlotKind, GearStatRow, InventoryState};
use ow_host::inventory_movie::status_tabs::MayaSkillTreeState;
use ow_host::loadout::{
    DEFAULT_BOOSTER_COOLDOWN_S, DEFAULT_BOOSTER_DROP_CHANCE, DEFAULT_BOOSTER_RESTORE_FRACTION,
    EquippedGearCombatStats, EquippedShieldStats, ShieldSpecialKind, WeaponFamily,
    eval_absorb_incoming_bullet, eval_amp_shot_for_pellets, eval_amp_shot_for_weapon,
    eval_booster_shield_drop, eval_spike_melee_return,
};
use ow_host::movement::collide::{Brush, CollisionWorld};
use ow_host::movement::mover::{MovementParams, Mover};
use ow_host::play::{PlayStats, PlayWorld};
use ow_host::skill_effects::{
    LiveMayaSkillModifiers, MAX_BOOSTED_SKILL_RANK, MayaSkillId,
};
use ow_host::weapon::WeaponStats;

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

fn make_world(inv: InventoryState) -> PlayWorld {
    PlayWorld::new(
        synthetic_world(),
        synthetic_mover(),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_inventory(inv)
}

fn make_stat(key: &str, label: &str, value: f32, display: &str) -> GearStatRow {
    GearStatRow::new(key, label, value, display, 0, Some(true))
}

fn make_gear_item(
    id: u64,
    slot: GearSlotKind,
    title: &str,
    manufacturer: &str,
    element: Option<&str>,
    stats: Vec<GearStatRow>,
) -> GearItem {
    let mut item = GearItem::new(
        id,
        slot,
        title,
        manufacturer,
        "Blue",
        25,
        1500,
        stats,
        None,
    );
    item.element = element.map(str::to_string);
    item
}

#[test]
fn class_mod_plus_six_boosts_invested_skill_to_eleven_and_ignores_uninvested() {
    let bonuses = vec![
        ("Ward".to_string(), 6u8),
        ("Accelerate".to_string(), 6u8),
    ];
    let base_ranks = vec![
        (MayaSkillId::Ward, 5u8),
        (MayaSkillId::Accelerate, 0u8),
    ];

    let without_com = LiveMayaSkillModifiers::from_maya_ranks(true, &base_ranks);
    let with_com = LiveMayaSkillModifiers::from_maya_ranks_with_bonuses(true, &base_ranks, &bonuses);

    assert_eq!(without_com.skill_ranks[MayaSkillId::Ward.index()], 5);
    assert_eq!(with_com.skill_ranks[MayaSkillId::Ward.index()], MAX_BOOSTED_SKILL_RANK);
    assert_eq!(MAX_BOOSTED_SKILL_RANK, 11);

    // Uninvested skill stays at 0 even with a +6 COM bonus.
    assert_eq!(with_com.skill_ranks[MayaSkillId::Accelerate.index()], 0);
    assert_eq!(with_com.gun_damage_bonus, 0.0);

    // Ward 11/5 scales shield capacity & recharge delay past 5/5 (0.05 * 11 = 0.55 vs 0.25).
    assert!(
        (without_com.shield_capacity_bonus - 0.25).abs() < 1e-5,
        "expected Ward 5/5 capacity +25%, got {}",
        without_com.shield_capacity_bonus
    );
    assert!(
        (with_com.shield_capacity_bonus - 0.55).abs() < 1e-5,
        "expected Ward 11/5 capacity +55%, got {}",
        with_com.shield_capacity_bonus
    );
    assert!(with_com.shield_capacity_multiplier() > without_com.shield_capacity_multiplier());

    // Extreme bonuses clamp cleanly at 11/5.
    let extreme = LiveMayaSkillModifiers::from_maya_ranks_with_bonuses(
        true,
        &[(MayaSkillId::Ward, 5)],
        &[("Ward".to_string(), 20)],
    );
    assert_eq!(extreme.skill_ranks[MayaSkillId::Ward.index()], MAX_BOOSTED_SKILL_RANK);
}

#[test]
fn play_world_wires_class_mod_bonuses_on_equip_unequip_and_respec() {
    let mut inv = InventoryState::default();
    inv.equipped_gear[GearSlotKind::Shield.index()] = Some(make_gear_item(
        10,
        GearSlotKind::Shield,
        "Synth Standard Shield",
        "Pangolin",
        None,
        vec![
            make_stat("capacity", "Capacity", 1000.0, "1000"),
            make_stat("rechargerate", "Recharge Rate", 150.0, "150"),
            make_stat("rechargedelay", "Recharge Delay", 3.0, "3.0"),
        ],
    ));
    inv.equipped_gear[GearSlotKind::ClassMod.index()] = Some(make_gear_item(
        20,
        GearSlotKind::ClassMod,
        "Blue Ward Matriarch",
        "Anshin",
        None,
        vec![
            make_stat("skill1", "Ward Skill", 6.0, "+6"),
            make_stat("skill2", "Accelerate Skill", 6.0, "+6"),
        ],
    ));

    let mut world = make_world(inv);
    assert_eq!(world.equipped_gear_stats().class_mod_skill_bonuses.len(), 2);

    // Sync invested tree: unlock Phaselock, put 5/5 in Ward, leave Accelerate at 0/5.
    let mut tree = MayaSkillTreeState::new_maya_fallback(20);
    tree.allocate_action_skill().expect("unlock Phaselock");
    let ward_idx = tree.branches()[0]
        .nodes
        .iter()
        .position(|n| n.tier == 0 && n.column == 0)
        .expect("Motion tier 0 col 0 (Ward) node in fallback branch");
    for _ in 0..5 {
        tree.allocate_node(0, ward_idx).expect("allocate Ward rank");
    }

    let mods = world.sync_skill_modifiers_from_tree(&tree);
    assert_eq!(mods.skill_ranks[MayaSkillId::Ward.index()], 11);
    assert_eq!(mods.skill_ranks[MayaSkillId::Accelerate.index()], 0);
    assert!(
        (world.host_max_shield() - 1550.0).abs() < 1.0,
        "expected Ward 11/5 to boost 1000 shield to 1550, got {}",
        world.host_max_shield()
    );

    // Unequip Class Mod and trigger gear recompute via set_badass_rank -> Ward drops cleanly back to 5/5.
    world.inventory_mut().equipped_gear[GearSlotKind::ClassMod.index()] = None;
    world.set_badass_rank(world.badass_rank().clone());
    assert_eq!(
        world.live_skill_modifiers().skill_ranks[MayaSkillId::Ward.index()],
        5
    );
    assert!(
        (world.host_max_shield() - 1250.0).abs() < 1.0,
        "expected Ward 5/5 shield 1250 after COM unequip, got {}",
        world.host_max_shield()
    );

    // Respec clears all invested ranks cleanly back to neutral.
    world.respec_maya_skills();
    assert_eq!(
        world.live_skill_modifiers().skill_ranks[MayaSkillId::Ward.index()],
        0
    );
    assert!(
        (world.host_max_shield() - 1000.0).abs() < 1.0,
        "expected base shield 1000 after respec, got {}",
        world.host_max_shield()
    );

    // Re-equipping Class Mod after respec must NOT grant bonuses to 0/5 skills.
    world.inventory_mut().equipped_gear[GearSlotKind::ClassMod.index()] = Some(make_gear_item(
        21,
        GearSlotKind::ClassMod,
        "Blue Ward Matriarch",
        "Anshin",
        None,
        vec![make_stat("skill1", "Ward Skill", 6.0, "+6")],
    ));
    world.set_badass_rank(world.badass_rank().clone());
    assert_eq!(
        world.live_skill_modifiers().skill_ranks[MayaSkillId::Ward.index()],
        0
    );
}

#[test]
fn absorb_shield_negates_bullet_and_adds_clamped_reserve_ammo() {
    let shield = EquippedShieldStats {
        capacity: 500.0,
        recharge_rate: 80.0,
        recharge_delay_s: 3.0,
        elemental_resist_name: None,
        special: ShieldSpecialKind::Absorb { absorb_chance: 0.40 },
    };

    // Active bullet hit below chance absorbs and grants +1 matching ammo.
    let hit = eval_absorb_incoming_bullet(&shield, 200.0, true, WeaponFamily::Pistol, 0.25);
    assert!(hit.absorbed);
    assert_eq!(hit.ammo_added, 1);
    assert_eq!(hit.weapon_family, Some(WeaponFamily::Pistol));

    // Depleted shield, non-bullet hit, roll >= chance, or NaN/Inf roll never absorb.
    assert!(!eval_absorb_incoming_bullet(&shield, 0.0, true, WeaponFamily::Pistol, 0.01).absorbed);
    assert!(!eval_absorb_incoming_bullet(&shield, 200.0, false, WeaponFamily::Pistol, 0.01).absorbed);
    assert!(!eval_absorb_incoming_bullet(&shield, 200.0, true, WeaponFamily::Pistol, 0.40).absorbed);
    assert!(!eval_absorb_incoming_bullet(&shield, 200.0, true, WeaponFamily::Pistol, f32::NAN).absorbed);
    assert!(!eval_absorb_incoming_bullet(&shield, f32::INFINITY, true, WeaponFamily::Pistol, 0.01).absorbed);

    // Live PlayWorld wiring adds +1 reserve ammo clamped to ammo_cap.
    let mut inv = InventoryState::default();
    inv.equipped_gear[GearSlotKind::Shield.index()] = Some(make_gear_item(
        30,
        GearSlotKind::Shield,
        "Synth Absorb Shield",
        "Vladof",
        None,
        vec![
            make_stat("capacity", "Capacity", 500.0, "500"),
            make_stat("absorbchance", "Absorb Chance", 50.0, "50%"),
        ],
    ));
    let mut world = make_world(inv);
    let cap = world.ammo_cap(WeaponFamily::Smg);
    world.set_ammo_reserve(WeaponFamily::Smg, cap - 1);

    let r1 = world.try_absorb_incoming_bullet(true, WeaponFamily::Smg, 0.10);
    assert!(r1.absorbed);
    assert_eq!(world.ammo_reserve_for(WeaponFamily::Smg), cap);

    // Already at cap: still absorbs bullet without overflowing reserve cap.
    let r2 = world.try_absorb_incoming_bullet(true, WeaponFamily::Smg, 0.10);
    assert!(r2.absorbed);
    assert_eq!(world.ammo_reserve_for(WeaponFamily::Smg), cap);
}

#[test]
fn spike_shield_returns_non_recursive_damage_only_when_shield_positive() {
    let shield = EquippedShieldStats {
        capacity: 600.0,
        recharge_rate: 90.0,
        recharge_delay_s: 3.5,
        elemental_resist_name: None,
        special: ShieldSpecialKind::Spike {
            damage: 180.0,
            element_name: "Corrosive".to_string(),
        },
    };

    let ret = eval_spike_melee_return(100.0, &shield).expect("spike should trigger while shield > 0");
    assert!((ret.damage - 180.0).abs() < 1e-4);
    assert_eq!(ret.element_name, "Corrosive");
    assert!(ret.non_recursive);

    assert!(eval_spike_melee_return(0.0, &shield).is_none());
    assert!(eval_spike_melee_return(-5.0, &shield).is_none());
    assert!(eval_spike_melee_return(f32::NAN, &shield).is_none());

    // Live PlayWorld wiring.
    let mut inv = InventoryState::default();
    inv.equipped_gear[GearSlotKind::Shield.index()] = Some(make_gear_item(
        40,
        GearSlotKind::Shield,
        "Synth Acid Spike Shield",
        "Maliwan",
        Some("Corrosive"),
        vec![
            make_stat("capacity", "Capacity", 600.0, "600"),
            make_stat("spikedamage", "Spike Damage", 180.0, "180"),
        ],
    ));
    let mut world = make_world(inv);
    let live = world.try_spike_melee_return().expect("live spike active");
    assert!((live.damage - 180.0).abs() < 1e-4);
    assert!(live.non_recursive);

    world.damage_host_shield(600.0);
    assert!(world.try_spike_melee_return().is_none());
}

#[test]
fn booster_shield_throttles_drops_and_guards_non_finite_inputs() {
    let shield = EquippedShieldStats {
        capacity: 1000.0,
        recharge_rate: 100.0,
        recharge_delay_s: 3.0,
        elemental_resist_name: None,
        special: ShieldSpecialKind::Booster {
            drop_chance: DEFAULT_BOOSTER_DROP_CHANCE,
            restore_fraction: DEFAULT_BOOSTER_RESTORE_FRACTION,
            cooldown_s: DEFAULT_BOOSTER_COOLDOWN_S,
        },
    };

    // First eligible hit triggers (~20% of 1000 = 200).
    let d1 = eval_booster_shield_drop(500.0, &shield, 0.05, -1.0, 10.0)
        .expect("booster should drop on first eligible hit");
    assert!((d1.restore_amount - 200.0).abs() < 1e-3);
    assert!((d1.cooldown_s - DEFAULT_BOOSTER_COOLDOWN_S).abs() < 1e-4);

    // Within cooldown: throttled.
    assert!(eval_booster_shield_drop(500.0, &shield, 0.05, 10.0, 10.5).is_none());
    // After cooldown: triggers again.
    assert!(eval_booster_shield_drop(500.0, &shield, 0.05, 10.0, 11.6).is_some());

    // Depleted shield, high roll, or non-finite inputs return None.
    assert!(eval_booster_shield_drop(0.0, &shield, 0.05, -1.0, 10.0).is_none());
    assert!(eval_booster_shield_drop(500.0, &shield, 0.90, -1.0, 10.0).is_none());
    assert!(eval_booster_shield_drop(f32::NAN, &shield, 0.05, -1.0, 10.0).is_none());
    assert!(eval_booster_shield_drop(500.0, &shield, f32::INFINITY, -1.0, 10.0).is_none());
    assert!(eval_booster_shield_drop(500.0, &shield, 0.05, -1.0, f64::NAN).is_none());

    // Card parser recognizes Booster shields + PlayWorld instant restore clamps cleanly.
    let mut inv = InventoryState::default();
    inv.equipped_gear[GearSlotKind::Shield.index()] = Some(make_gear_item(
        50,
        GearSlotKind::Shield,
        "Synth Booster Shield",
        "Dahl",
        None,
        vec![
            make_stat("capacity", "Capacity", 1000.0, "1000"),
            make_stat("boosterchance", "Booster Chance", 30.0, "30%"),
        ],
    ));
    let stats = EquippedGearCombatStats::from_equipped_cards(&inv.equipped_gear);
    assert!(matches!(stats.shield.special, ShieldSpecialKind::Booster { .. }));

    let mut world = make_world(inv);
    world.damage_host_shield(900.0);
    let (desc, last_t) = world
        .try_booster_shield_drop(0.05, -1.0)
        .expect("live booster drop should trigger");
    let restored = world.apply_booster_shield_restore(desc.restore_amount);
    assert!((restored - 200.0).abs() < 1e-3);
    assert!((world.host_shield() - 300.0).abs() < 1e-3);
    // Throttled at the same sim_time_sec.
    assert!(world.try_booster_shield_drop(0.05, last_t).is_none());
    // NaN / oversized restore clamped safely to host_max_shield.
    assert_eq!(world.apply_booster_shield_restore(f32::NAN), 0.0);
    let capped = world.apply_booster_shield_restore(99_999.0);
    assert!((world.host_shield() - world.host_max_shield()).abs() < 1e-3);
    assert!((capped - 700.0).abs() < 1e-3);
}

#[test]
fn amp_shot_for_weapon_splits_bonus_across_shotgun_pellets() {
    let amp = EquippedShieldStats {
        capacity: 500.0,
        recharge_rate: 100.0,
        recharge_delay_s: 4.0,
        elemental_resist_name: None,
        special: ShieldSpecialKind::Amp {
            amp_damage: 800.0,
            amp_drain: 120.0,
        },
    };

    // Single-pellet weapon gets full Amp bonus; x8 shotgun splits 800 / 8 = 100 per pellet.
    let (single_dmg, single_drain) = eval_amp_shot_for_pellets(500.0, 500.0, &amp, 1);
    assert!((single_dmg - 800.0).abs() < 1e-3);
    assert!((single_drain - 120.0).abs() < 1e-3);

    let (pellet_dmg, pellet_drain) = eval_amp_shot_for_pellets(500.0, 500.0, &amp, 8);
    assert!((pellet_dmg - 100.0).abs() < 1e-3);
    assert!((pellet_drain - 120.0).abs() < 1e-3);

    // Zero / non-full shield returns (0, 0).
    assert_eq!(eval_amp_shot_for_pellets(499.0, 500.0, &amp, 8), (0.0, 0.0));
    assert_eq!(eval_amp_shot_for_pellets(f32::NAN, 500.0, &amp, 8), (0.0, 0.0));

    // Verify eval_amp_shot_for_weapon reads listed_pellet_count cleanly on an x8 WeaponStats.
    let shotgun_stats = WeaponStats::new(50.0, 0.5, Some(8.0), Some(2000.0));
    let (ws_dmg, ws_drain) = eval_amp_shot_for_weapon(500.0, 500.0, &amp, &shotgun_stats);
    assert!((ws_dmg - 100.0).abs() < 1e-3);
    assert!((ws_drain - 120.0).abs() < 1e-3);
}
