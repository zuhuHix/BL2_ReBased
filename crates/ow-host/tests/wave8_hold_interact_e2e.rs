//! Wave 8A E2E & synthetic unit tests: Hold-`[E]` Direct-Equip, Hold-`[E]` Area Vacuum,
//! Hold Progress Bar, Dynamic Prompt Text & Throttled Full-Backpack Denied Feedback.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//! All fixtures are 100% synthetic (no game files, no game assets, no real-game session required).

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use ow_core::units::Rotator;
use ow_host::audio::cues::PlayAudioCue;
use ow_host::interact::{
    HOLD_VACUUM_THRESHOLD_SEC, HoldAimedTarget, HoldInteractOutcome, HoldInteractTracker,
    TAP_INTERACT_MAX_SEC,
};
use ow_host::inventory::{GearItem, GearSlotKind, GearStatRow};
use ow_host::loadout::{GestaltParts, LoadoutSlot, PlayLoadout, WeaponFamily};
use ow_host::loot::LootPickupKind;
use ow_host::movement::{Brush, CollisionWorld, MovementParams, Mover};
use ow_host::play::{ActionBridge, InputCollector, PlayStats, PlayWorld};
use ow_host::weapon::WeaponStats;
use winit::keyboard::KeyCode;

fn synth_collision_world() -> CollisionWorld {
    let lo = [-4000.0_f64, -4000.0, -64.0];
    let hi = [4000.0_f64, 4000.0, 0.0];
    let mut points = Vec::with_capacity(8);
    for i in 0..8 {
        points.push([
            if (i & 4) == 0 { lo[0] } else { hi[0] },
            if (i & 2) == 0 { lo[1] } else { hi[1] },
            if (i & 1) == 0 { lo[2] } else { hi[2] },
        ]);
    }
    let floor = Brush::from_hull(&points, &[], 1).expect("synthetic floor box");
    CollisionWorld::new(vec![floor])
}

fn synth_play_world() -> PlayWorld {
    let mover = Mover::spawn(
        MovementParams::maya(),
        [0.0, 0.0, 96.0],
        Rotator::new(0, 0, 0),
    );
    PlayWorld::new(
        synth_collision_world(),
        mover,
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Sanctuary_P")
}

fn synth_weapon_slot(name: &str, family: WeaponFamily, damage: f64) -> LoadoutSlot {
    let mut stats = WeaponStats::new(damage, 0.2, Some(1.0), Some(8000.0));
    stats.spread_degrees = 1.5;
    stats.clip_size = Some(12);
    stats.shot_cost = 1;
    stats.reload_time = Some(1.6);
    LoadoutSlot::new(
        name,
        "SynthCorp",
        family,
        "Uncommon",
        8,
        stats,
        GestaltParts::default(),
    )
}

fn synth_gear_item(id: u64, title: &str, slot: GearSlotKind, capacity: f32) -> GearItem {
    GearItem::new(
        id,
        slot,
        title,
        "SynthCorp",
        "Rare",
        8,
        240,
        vec![GearStatRow::new(
            "capacity",
            "Capacity",
            capacity,
            format!("{}", capacity.round() as i32),
            0,
            Some(true),
        )],
        None,
    )
}

fn fill_backpack_to_capacity(world: &mut PlayWorld) {
    let mut seq = 9000_u64;
    while !world.inventory().is_full() {
        seq += 1;
        let filler = synth_gear_item(seq, &format!("Filler Relic {seq}"), GearSlotKind::Relic, 5.0);
        let res = world.inventory_mut().add_gear_to_backpack(filler);
        assert!(res.is_ok(), "filling backpack should succeed until full");
    }
    assert!(world.inventory().is_full());
}

#[test]
fn tap_interact_stows_gear_in_backpack_without_equipping() {
    let mut world = synth_play_world();
    let starter_shield = synth_gear_item(101, "Starter Shield", GearSlotKind::Shield, 120.0);
    world.inventory_mut().equipped_gear[GearSlotKind::Shield.index()] = Some(starter_shield);
    let initial_bp_used = world.inventory().used();

    // Place a ground shield directly in front of the player's crosshair (eye is at [0, 0, ~166]).
    let ground_shield = synth_gear_item(202, "Upgraded Shield", GearSlotKind::Shield, 260.0);
    let pickup_id = world.loot_mut().spawn_pickup(
        [120.0, 0.0, 150.0],
        LootPickupKind::Gear {
            item: Box::new(ground_shield),
        },
        None,
    );
    assert!(world.refresh_ground_loot_aim().is_some());

    // Verify dynamic ground loot prompt + card action prompt.
    let (prompt, progress) = world.aimed_ground_loot_prompt_and_progress();
    assert_eq!(prompt.as_deref(), Some("[E] Pick Up | Hold [E] Equip"));
    assert_eq!(progress, 0.0);
    let card = world
        .aimed_ground_loot_card()
        .expect("aimed ground shield must produce a comparison card");
    assert_eq!(
        card.action_prompt.as_deref(),
        Some("[E] Pick Up | Hold [E] Equip")
    );

    // Quick tap (< 0.25 s): hold for 0.12 s then release.
    let mid = world.step_hold_interact(0.12, true);
    assert!(mid.hold_progress > 0.4 && mid.hold_progress < 0.5);
    assert!(mid.picked_up_id.is_none());
    assert!(mid.direct_equipped_id.is_none());

    let done = world.step_hold_interact(0.016, false);
    assert_eq!(done.picked_up_id, Some(pickup_id));
    assert!(done.direct_equipped_id.is_none());
    assert_eq!(done.hold_progress, 0.0);

    // Equipped shield MUST remain unchanged; new shield is stowed in backpack.
    let eq = world.inventory().equipped_gear[GearSlotKind::Shield.index()]
        .as_ref()
        .expect("equipped shield still present");
    assert_eq!(eq.title, "Starter Shield");
    assert_eq!(world.inventory().used(), initial_bp_used + 1);
    assert!(
        world
            .inventory()
            .backpack
            .iter()
            .any(|b| b.title() == "Upgraded Shield"),
        "tapped gear must be stowed in backpack"
    );
    assert!(
        !world.loot().pickups().iter().any(|p| p.id == pickup_id),
        "picked up shield must be removed from ground"
    );
}

#[test]
fn hold_interact_direct_equips_gear_and_swaps_old_safely_with_space_and_when_full() {
    // --- Case A: Backpack has free space -> old shield moves to backpack ---
    let mut world = synth_play_world();
    let old_shield = synth_gear_item(301, "Alpha Shield", GearSlotKind::Shield, 100.0);
    world.inventory_mut().equipped_gear[GearSlotKind::Shield.index()] = Some(old_shield);

    let new_shield = synth_gear_item(302, "Beta Shield", GearSlotKind::Shield, 280.0);
    let id_a = world.loot_mut().spawn_pickup(
        [120.0, 0.0, 150.0],
        LootPickupKind::Gear {
            item: Box::new(new_shield),
        },
        None,
    );
    assert!(world.refresh_ground_loot_aim().is_some());

    // Hold [E] across >= 0.28 s (two 0.15 s steps).
    let step1 = world.step_hold_interact(0.15, true);
    assert!(step1.hold_progress > 0.5 && step1.hold_progress < 0.6);
    assert!(step1.direct_equipped_id.is_none());

    let step2 = world.step_hold_interact(0.15, true);
    assert_eq!(step2.direct_equipped_id, Some(id_a));
    assert!(step2.swapped_to_backpack);
    assert!(!step2.swapped_dropped_to_ground);
    assert_eq!(step2.hold_progress, 1.0);

    // Release must NOT double-trigger or emit a tap pickup.
    let rel = world.step_hold_interact(0.016, false);
    assert!(rel.picked_up_id.is_none());
    assert!(rel.direct_equipped_id.is_none());
    assert_eq!(rel.hold_progress, 0.0);

    let eq = world.inventory().equipped_gear[GearSlotKind::Shield.index()]
        .as_ref()
        .expect("new shield equipped");
    assert_eq!(eq.title, "Beta Shield");
    assert!(
        world
            .inventory()
            .backpack
            .iter()
            .any(|b| b.title() == "Alpha Shield"),
        "displaced shield must be safely stowed in backpack"
    );
    assert!(
        world
            .drain_pending_audio_cues()
            .contains(&PlayAudioCue::InventoryEquip)
    );

    // --- Case B: Backpack is FULL -> old shield drops safely to ground (never deleted!) ---
    fill_backpack_to_capacity(&mut world);
    let bp_used_before = world.inventory().used();

    let gamma_shield = synth_gear_item(303, "Gamma Shield", GearSlotKind::Shield, 420.0);
    let id_b = world.loot_mut().spawn_pickup(
        [120.0, 0.0, 150.0],
        LootPickupKind::Gear {
            item: Box::new(gamma_shield),
        },
        None,
    );
    assert!(world.refresh_ground_loot_aim().is_some());

    let rep = world.step_hold_interact(HOLD_VACUUM_THRESHOLD_SEC + 0.02, true);
    assert_eq!(rep.direct_equipped_id, Some(id_b));
    assert!(!rep.swapped_to_backpack);
    assert!(rep.swapped_dropped_to_ground);
    assert_eq!(world.inventory().used(), bp_used_before);

    let eq_now = world.inventory().equipped_gear[GearSlotKind::Shield.index()]
        .as_ref()
        .expect("gamma shield equipped");
    assert_eq!(eq_now.title, "Gamma Shield");
    assert!(
        world.loot().pickups().iter().any(|p| match &p.kind {
            LootPickupKind::Gear { item } => item.title == "Beta Shield",
            _ => false,
        }),
        "displaced Beta Shield must be dropped safely on ground when backpack is full"
    );
}

#[test]
fn hold_interact_direct_equips_weapon_and_swaps_active_slot_safely() {
    let mut world = synth_play_world();
    world.inventory_mut().set_slots_unlocked(2);
    let w1 = synth_weapon_slot("Starter Pistol", WeaponFamily::Pistol, 30.0);
    let w2 = synth_weapon_slot("Backup SMG", WeaponFamily::Smg, 22.0);
    let mut loadout = PlayLoadout::empty();
    loadout.slots.push(w1);
    loadout.slots.push(w2);
    loadout.select_slot(0);
    world = world.with_loadout(loadout);

    // Spawn a shotgun in front of the player.
    let ground_sg = synth_weapon_slot("Heavy Shotgun", WeaponFamily::Shotgun, 95.0);
    let sg_id = world.loot_mut().spawn_pickup(
        [120.0, 0.0, 150.0],
        LootPickupKind::Weapon {
            slot: Box::new(ground_sg),
        },
        None,
    );
    assert!(world.refresh_ground_loot_aim().is_some());

    // Fill backpack so direct-equip MUST drop Starter Pistol to ground instead of deleting it!
    fill_backpack_to_capacity(&mut world);
    let rev_before = world.loadout_revision();

    let rep = world.step_hold_interact(0.30, true);
    assert_eq!(rep.direct_equipped_id, Some(sg_id));
    assert!(rep.swapped_dropped_to_ground);
    assert!(world.loadout_revision() > rev_before);

    let active_title = world
        .loadout()
        .and_then(PlayLoadout::active_slot)
        .map(LoadoutSlot::formatted_title)
        .unwrap_or_default();
    assert!(
        active_title.contains("Heavy Shotgun"),
        "active weapon slot must now hold Heavy Shotgun, got {active_title}"
    );
    assert!(
        world.loot().pickups().iter().any(|p| match &p.kind {
            LootPickupKind::Weapon { slot } => slot.formatted_title().contains("Starter Pistol"),
            _ => false,
        }),
        "displaced Starter Pistol must drop safely to ground when backpack is full"
    );
}

#[test]
fn hold_interact_on_consumable_vacuums_nearby_eligible_and_skips_out_of_range_and_full() {
    let mut world = synth_play_world();
    // Set Pistol reserve near cap (200/210) and Shotgun reserve FULL (80/80).
    world.set_ammo_reserve(WeaponFamily::Pistol, 200);
    world.set_ammo_reserve(WeaponFamily::Shotgun, 80);

    // Aimed cash directly in front of player (110 uu away).
    let cash_near = world
        .loot_mut()
        .spawn_pickup([110.0, 0.0, 150.0], LootPickupKind::Cash { amount: 45 }, None);
    // Nearby Pistol ammo (+18 -> caps at 210): ELIGIBLE.
    let pistol_near = world.loot_mut().spawn_pickup(
        [150.0, 20.0, 96.0],
        LootPickupKind::Ammo {
            family: WeaponFamily::Pistol,
            amount: 18,
        },
        None,
    );
    // Farther Pistol ammo (still in radius, but pool fills mid-sweep): SKIPPED.
    let pistol_second = world.loot_mut().spawn_pickup(
        [210.0, -10.0, 96.0],
        LootPickupKind::Ammo {
            family: WeaponFamily::Pistol,
            amount: 18,
        },
        None,
    );
    // Nearby Shotgun ammo (already FULL 80/80): SKIPPED.
    let shotgun_full = world.loot_mut().spawn_pickup(
        [90.0, 30.0, 96.0],
        LootPickupKind::Ammo {
            family: WeaponFamily::Shotgun,
            amount: 8,
        },
        None,
    );
    // Nearby Eridium bar: ELIGIBLE.
    let eridium_near = world
        .loot_mut()
        .spawn_pickup([130.0, -30.0, 96.0], LootPickupKind::Eridium { amount: 2 }, None);
    // Health vial while player is at FULL HP: SKIPPED!
    let health_full = world
        .loot_mut()
        .spawn_pickup([80.0, -20.0, 96.0], LootPickupKind::Health { amount: 25.0 }, None);
    // Out-of-range Cash (360 uu > 300 uu radius): SKIPPED!
    let cash_far = world
        .loot_mut()
        .spawn_pickup([360.0, 0.0, 96.0], LootPickupKind::Cash { amount: 500 }, None);
    // Nearby ground weapon right beside player: NEVER vacuumed!
    let weapon_near = world.loot_mut().spawn_pickup(
        [60.0, 40.0, 96.0],
        LootPickupKind::Weapon {
            slot: Box::new(synth_weapon_slot("Floor SMG", WeaponFamily::Smg, 18.0)),
        },
        None,
    );

    assert!(world.refresh_ground_loot_aim().is_some());
    let (prompt, _) = world.aimed_ground_loot_prompt_and_progress();
    assert_eq!(prompt.as_deref(), Some("[E] Pick Up | Hold [E] Take All"));

    let money_before = world.player_money();
    let eridium_before = world.player_eridium();

    let rep = world.step_hold_interact(0.30, true);
    assert!(rep.vacuumed_ids.contains(&cash_near));
    assert!(rep.vacuumed_ids.contains(&pistol_near));
    assert!(rep.vacuumed_ids.contains(&eridium_near));
    assert!(
        !rep.vacuumed_ids.contains(&pistol_second),
        "second pistol box must stay on ground once reserve hits cap mid-sweep"
    );
    assert!(
        !rep.vacuumed_ids.contains(&shotgun_full),
        "full shotgun ammo must stay on ground"
    );
    assert!(
        !rep.vacuumed_ids.contains(&health_full),
        "health vial must stay on ground when player HP is full"
    );
    assert!(
        !rep.vacuumed_ids.contains(&cash_far),
        "out-of-range cash must stay on ground"
    );
    assert!(
        !rep.vacuumed_ids.contains(&weapon_near),
        "weapons must NEVER be vacuumed"
    );

    assert_eq!(world.player_money(), money_before + 45);
    assert_eq!(world.player_eridium(), eridium_before + 2);
    assert_eq!(world.ammo_reserve_for(WeaponFamily::Pistol), 210);
    assert!(world.loot().pickups().iter().any(|p| p.id == pistol_second));
    assert!(world.loot().pickups().iter().any(|p| p.id == shotgun_full));
    assert!(world.loot().pickups().iter().any(|p| p.id == health_full));
    assert!(world.loot().pickups().iter().any(|p| p.id == cash_far));
    assert!(world.loot().pickups().iter().any(|p| p.id == weapon_near));
}

#[test]
fn hold_progress_clamped_nan_safe_and_resets_on_target_change_release_modal_and_focus_loss() {
    // 1. Unit-level HoldInteractTracker: NaN/Inf dt safety & target-change reset.
    let mut tracker = HoldInteractTracker::new();
    let w1 = HoldAimedTarget::GroundWeapon { id: 1 };
    let w2 = HoldAimedTarget::GroundWeapon { id: 2 };

    assert_eq!(tracker.update(f32::NAN, true, w1, true), HoldInteractOutcome::None);
    assert!(tracker.hold_progress().is_finite());
    assert_eq!(tracker.hold_progress(), 0.0);

    assert_eq!(tracker.update(f32::INFINITY, true, w1, true), HoldInteractOutcome::None);
    assert_eq!(tracker.update(f32::NEG_INFINITY, true, w1, true), HoldInteractOutcome::None);
    assert_eq!(tracker.update(-5.0, true, w1, true), HoldInteractOutcome::None);
    assert_eq!(tracker.hold_progress(), 0.0);

    // Build partial progress on w1, then switch aim to w2 mid-hold -> progress MUST reset to 0.0!
    assert_eq!(tracker.update(0.18, true, w1, true), HoldInteractOutcome::None);
    assert!(tracker.hold_progress() > 0.6 && tracker.hold_progress() < 0.7);
    assert_eq!(tracker.update(0.15, true, w2, true), HoldInteractOutcome::None);
    assert_eq!(
        tracker.hold_progress(),
        0.0,
        "switching target mid-hold must reset progress cleanly"
    );
    assert_eq!(tracker.aimed_target(), w2);

    // Release clears progress cleanly.
    assert_eq!(tracker.update(0.016, false, w2, true), HoldInteractOutcome::PickUp { target_id: 2 });
    assert_eq!(tracker.hold_progress(), 0.0);

    // 2. PlayWorld modal pause reset & NaN dt safety.
    let mut world = synth_play_world();
    let bridge = ActionBridge::default();
    world = world.with_action_bridge(bridge.clone());
    let _id = world.loot_mut().spawn_pickup(
        [120.0, 0.0, 150.0],
        LootPickupKind::Cash { amount: 10 },
        None,
    );
    assert!(world.refresh_ground_loot_aim().is_some());

    let r1 = world.step_hold_interact(0.14, true);
    assert!(r1.hold_progress >= 0.49 && r1.hold_progress <= 0.51);
    let r_nan = world.step_hold_interact(f32::NAN, true);
    assert!(r_nan.hold_progress.is_finite() && (0.0..=1.0).contains(&r_nan.hold_progress));

    // Opening a modal menu immediately resets hold progress to 0.0!
    bridge.set_modal_open(true);
    assert_eq!(bridge.interact_hold_progress(), 0.0);
    let r_modal = world.step_hold_interact(0.20, true);
    assert_eq!(r_modal.hold_progress, 0.0);
    assert_eq!(world.interact_hold_progress(), 0.0);

    // 3. InputCollector + ActionBridge focus loss & modal open reset.
    bridge.set_modal_open(false);
    let mut input = InputCollector::new(true).with_action_bridge(bridge.clone());
    input.key(KeyCode::KeyE, true, false, false);
    let _ = input.take_with_dt(Duration::from_millis(70));
    let _ = input.take_with_dt(Duration::from_millis(70));
    let p_in = input.interact_hold_progress();
    let p_br = bridge.interact_hold_progress();
    assert!(p_in > 0.45 && p_in <= 1.0, "expected ~0.5 progress, got {p_in}");
    assert!((p_in - p_br).abs() < 0.02);

    // Focus loss resets both collector and bridge to 0.0!
    input.focus_lost();
    assert_eq!(input.interact_hold_progress(), 0.0);
    assert_eq!(bridge.interact_hold_progress(), 0.0);
}

#[test]
fn full_backpack_tap_emits_throttled_denied_feedback_and_preserves_ground_item() {
    let mut world = synth_play_world();
    fill_backpack_to_capacity(&mut world);

    let ground_relic = synth_gear_item(777, "Overflow Relic", GearSlotKind::Relic, 15.0);
    let pickup_id = world.loot_mut().spawn_pickup(
        [120.0, 0.0, 150.0],
        LootPickupKind::Gear {
            item: Box::new(ground_relic),
        },
        None,
    );
    assert!(world.refresh_ground_loot_aim().is_some());

    // First tap (< 0.25 s) with full backpack -> denied toast + VendorDenied audio + ground item preserved.
    let _ = world.step_hold_interact(0.08, true);
    let tap1 = world.step_hold_interact(0.016, false);
    assert!(tap1.backpack_full_denied);
    assert!(tap1.denied_audio_emitted);
    assert!(tap1.picked_up_id.is_none());
    assert!(
        world.loot().pickups().iter().any(|p| p.id == pickup_id),
        "ground item MUST remain on the floor when backpack is full"
    );
    assert!(
        world
            .status_toast_text()
            .is_some_and(|t| t.contains("BACKPACK FULL")),
        "HUD status toast must report BACKPACK FULL"
    );
    let cues1 = world.drain_pending_audio_cues();
    assert_eq!(
        cues1
            .iter()
            .filter(|c| **c == PlayAudioCue::VendorDenied)
            .count(),
        1
    );

    // Rapid second tap within throttle window (< 0.45 s) -> denied feedback still set, audio throttled!
    let _ = world.step_hold_interact(0.05, true);
    let tap2 = world.step_hold_interact(0.016, false);
    assert!(tap2.backpack_full_denied);
    assert!(
        !tap2.denied_audio_emitted,
        "rapid mashing must throttle VendorDenied audio spam"
    );
    assert!(world.drain_pending_audio_cues().is_empty());

    // After throttle window elapses (>= 0.45 s), next tap emits VendorDenied again cleanly.
    let _ = world.step_hold_interact(0.50, false);
    let _ = world.step_hold_interact(TAP_INTERACT_MAX_SEC * 0.4, true);
    let tap3 = world.step_hold_interact(0.016, false);
    assert!(tap3.backpack_full_denied);
    assert!(tap3.denied_audio_emitted);
    assert_eq!(
        world
            .drain_pending_audio_cues()
            .iter()
            .filter(|c| **c == PlayAudioCue::VendorDenied)
            .count(),
        1
    );
    assert!(world.loot().pickups().iter().any(|p| p.id == pickup_id));
}
