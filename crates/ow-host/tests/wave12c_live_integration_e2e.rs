//! Wave 12C Live Combat & Gameplay Integration E2E Verification Suite.
//!
//! Verifies all 4 Wave 10–12 live `PlayWorld` wires end-to-end using exclusively synthetic
//! fixtures (`AGENTS.md` Rule 9). All host stand-in combat tunings, shield cones, vehicle blast
//! penalties, and hazard bounds remain explicitly labelled **`UNVERIFIED`** (`AGENTS.md` Rule 7).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use ow_core::num::{atan2_f64, cos_f64, sin_f64};
use ow_core::units::Rotator;
use ow_host::ai::{
    BAD_MAW_SHIELD_RICOCHET_SFX, FirstHourEnemySubtype, ScriptedEnemySpawn,
    WorldEncounterDirector, WorldEnemyKind,
};
use ow_host::audio::cues::PlayAudioCue;
use ow_host::down::DownPhase;
use ow_host::early_campaign::{
    BOSS_ID_BOOM_BEWM, BOSS_ID_CAPTAIN_FLYNT, BOSS_ID_SIR_HAMMERLOCK, BossSignaturePhase,
    FlyntDeckGratePhase, MISSION_BEST_MINION_EVER, MISSION_CLEANING_UP_THE_BERG,
};
use ow_host::inventory::{
    GearItem, GearSlotKind, GearStatRow, InventoryState, ItemMark, RolledStarterGear,
};
use ow_host::loadout::{GestaltParts, LoadoutSlot, PlayLoadout, WeaponFamily};
use ow_host::movement::{Brush, CollisionWorld, MovementParams, Mover};
use ow_host::play::{PlayStats, PlayWorld};
use ow_host::sim::{HostCommand, PlayActions, PlayInput, Simulation, WorldAudioCue};
use ow_host::vehicles::{
    CatchARideStation, VehicleChassisKind, VehicleTurretKind, VehicleWorldManager,
};
use ow_host::vendors::{
    BuyBackItemKind, VendorMachine, VendorPage, VendorsState, roll_stock_for_kind,
};
use ow_host::weapon::WeaponStats;
use ow_host::weapon_firing_data::{DamageElement, SplashSpec, WeaponFiringProfile};
use ow_mission::vendors::ShopKind;
use ow_save::CampaignSaveState;
use ow_save::campaign::{FLAG_BOOM_BEWM_DEFEATED, FLAG_LIARS_BERG_POWER_ON};

const TICK_DT: Duration = Duration::from_micros(16_667);

fn fire_input() -> HostCommand {
    let mut input = PlayInput::default();
    input.fire = true;
    HostCommand::Play(input)
}

fn idle_input() -> HostCommand {
    HostCommand::Play(PlayInput::default())
}

fn boost_forward_input() -> HostCommand {
    let mut input = PlayInput::default();
    input.forward = true;
    input.fast = true;
    HostCommand::Play(input)
}

fn ui_unequip_action() -> HostCommand {
    let mut actions = PlayActions::default();
    actions.ui_unequip = true;
    HostCommand::PlayActions(actions)
}

fn slot_select_action(slot: u8) -> HostCommand {
    let mut actions = PlayActions::default();
    actions.slot_select = Some(slot);
    HostCommand::PlayActions(actions)
}

fn box_brush(lo: [f64; 3], hi: [f64; 3], source: u32) -> Brush {
    let mut points = Vec::with_capacity(8);
    for i in 0..8 {
        points.push([
            if (i & 4) == 0 { lo[0] } else { hi[0] },
            if (i & 2) == 0 { lo[1] } else { hi[1] },
            if (i & 1) == 0 { lo[2] } else { hi[2] },
        ]);
    }
    Brush::from_hull(&points, &[], source).expect("synthetic floor brush")
}

fn flat_floor_world() -> CollisionWorld {
    CollisionWorld::new(vec![box_brush(
        [-8000.0, -8000.0, -64.0],
        [8000.0, 8000.0, 0.0],
        1,
    )])
}

fn synth_weapon(
    name: &str,
    family: WeaponFamily,
    level: u32,
    damage: f64,
    pellets: f64,
    monetary_value: i32,
) -> LoadoutSlot {
    let mut stats = WeaponStats::new(damage, 0.15, Some(pellets), Some(6000.0));
    stats.clip_size = Some(16);
    stats.initial_clip = Some(16);
    stats.spread_degrees = 0.0;
    let mut slot = LoadoutSlot::new(
        name,
        "Vladof",
        family,
        "Common",
        level,
        stats,
        GestaltParts::default(),
    );
    slot.monetary_value = monetary_value;
    slot
}

fn synth_instant_splash_weapon(level: u32, damage: f64, splash_radius: f64) -> LoadoutSlot {
    let mut stats = WeaponStats::new(damage, 0.15, Some(1.0), Some(6000.0));
    stats.clip_size = Some(16);
    stats.initial_clip = Some(16);
    stats.spread_degrees = 0.0;
    let mut profile = WeaponFiringProfile::default_hitscan();
    profile.element = DamageElement::Explosive;
    profile.impact_splash = Some(SplashSpec {
        radius: splash_radius,
        damage_scale: 1.0,
        full_damage: true,
        falloff: ow_combat::firing::Falloff::default(),
        momentum: 0.0,
        element: DamageElement::Explosive,
    });
    stats.firing_profile = profile;
    let mut slot = LoadoutSlot::new(
        "SynthSplashCannon",
        "Vladof",
        WeaponFamily::AssaultRifle,
        "Common",
        level,
        stats,
        GestaltParts::default(),
    );
    slot.monetary_value = 250;
    slot
}

fn spawn_bad_maw(dir: &mut WorldEncounterDirector, location: [f64; 3], yaw_deg: f32) -> u64 {
    let id = dir
        .spawn_scripted_enemy(
            ScriptedEnemySpawn {
                scripted_id: "bad_maw".to_string(),
                level_name: "Ice_P".to_string(),
                location,
                yaw_deg,
                archetype: WorldEnemyKind::MarauderRanged,
                level: 7,
                max_hp_override: Some(1_000.0),
                max_shield_override: Some(0.0),
                display_name_override: Some("Bad Maw".to_string()),
                boss_id: Some("bad_maw".to_string()),
                encounter_tag: Some("bloodshot_gate".to_string()),
                blueprint: None,
            },
            None,
        )
        .expect("spawn synthetic Bad Maw");
    let e = dir.enemy(id).expect("Bad Maw instance");
    assert_eq!(e.subtype, FirstHourEnemySubtype::BadMaw);
    id
}

fn spawn_psycho(
    dir: &mut WorldEncounterDirector,
    scripted_id: &str,
    location: [f64; 3],
    level: u32,
    hp: f32,
) -> u64 {
    dir.spawn_scripted_enemy(
        ScriptedEnemySpawn {
            scripted_id: scripted_id.to_string(),
            level_name: "Ice_P".to_string(),
            location,
            yaw_deg: 0.0,
            archetype: WorldEnemyKind::PsychoMelee,
            level,
            max_hp_override: Some(hp),
            max_shield_override: Some(0.0),
            display_name_override: Some("Synth Psycho".to_string()),
            boss_id: None,
            encounter_tag: Some("w12c_squad".to_string()),
            blueprint: None,
        },
        None,
    )
    .expect("spawn synthetic Psycho")
}

/// Positions the player at `dist_uu` from `(target_loc, target_yaw_deg)` at `angle_offset_deg`
/// relative to the target's facing direction (`0` = dead front, `90` = flank, `180` = rear),
/// aiming straight at the target's center torso (`target_loc[2]`, non-crit body hit).
fn aim_player_at_enemy_relative(
    world: &mut PlayWorld,
    target_loc: [f64; 3],
    target_yaw_deg: f32,
    angle_offset_deg: f64,
    dist_uu: f64,
) {
    let dir_rad = (f64::from(target_yaw_deg) + angle_offset_deg).to_radians();
    let px = target_loc[0] + dist_uu * cos_f64(dir_rad);
    let py = target_loc[1] + dist_uu * sin_f64(dir_rad);
    let pz = target_loc[2] + 82.0;
    let aim_rad = atan2_f64(target_loc[1] - py, target_loc[0] - px);
    let aim_yaw_ru = (aim_rad * 65536.0 / std::f64::consts::TAU).round() as i32;
    let m = world.mover_mut();
    m.location = [px, py, pz];
    m.velocity = [0.0, 0.0, 0.0];
    let eye_z = m.eye()[2];
    let dz = target_loc[2] - eye_z;
    let aim_pitch_rad = atan2_f64(dz, dist_uu);
    let aim_pitch_ru = (aim_pitch_rad * 65536.0 / std::f64::consts::TAU).round() as i32;
    m.view = Rotator::new(aim_pitch_ru, aim_yaw_ru, 0);
}

// ------------------------------------------------------------------------------------------------
// 1. Vendor `[Delete]` (`ui_unequip`) Sell All Trash Live Wire
// ------------------------------------------------------------------------------------------------

#[test]
fn vendor_delete_key_sells_all_trash_and_protects_favorites_live() {
    let mover = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 96.0], Rotator::new(0, 0, 0));
    let stock_pool = vec![synth_weapon("StockPistol", WeaponFamily::Pistol, 6, 20.0, 1.0, 90)];
    let machine = VendorMachine::synthetic(
        "SynthWeaponsVendor_0",
        ShopKind::Weapons,
        [100.0, 0.0, 0.0],
        roll_stock_for_kind(ShopKind::Weapons, 6, 0, &stock_pool),
    );
    let mut vendors = VendorsState::from_machines(vec![machine], 20.0, 6, Vec::new());
    assert_eq!(vendors.open_index(0), Some(WorldAudioCue::VendorOpen));
    vendors.set_page(VendorPage::Sell);

    let equipped_wpn = synth_weapon("EquippedKeepPistol", WeaponFamily::Pistol, 6, 24.0, 1.0, 400);
    let starter_gear = RolledStarterGear::fallback_starter(6);
    let mut inv = InventoryState::new();
    inv.capacity = 12;
    let starter_shield = starter_gear.equipped_slot(GearSlotKind::Shield).clone();
    inv.apply_rolled_gear(starter_gear);
    inv.backpack.clear();
    // Mark equipped weapon as Junk too — equipped items must NEVER be sold.
    inv.equipped_weapon_marks[0] = ItemMark::Junk;

    assert!(inv
        .add_weapon_to_backpack(synth_weapon("TrashSmg", WeaponFamily::Smg, 6, 18.0, 1.0, 125))
        .is_ok());
    let mut trash_shield = starter_shield;
    trash_shield.id = 8801;
    trash_shield.title = "TrashShield".to_string();
    trash_shield.monetary_value = 75;
    trash_shield.mark = ItemMark::Junk;
    assert!(inv.add_gear_to_backpack(trash_shield).is_ok());
    assert!(inv
        .add_weapon_to_backpack(synth_weapon("FavShotgun", WeaponFamily::Shotgun, 6, 32.0, 6.0, 310))
        .is_ok());
    assert!(inv
        .add_weapon_to_backpack(synth_weapon(
            "PlainRifle",
            WeaponFamily::AssaultRifle,
            6,
            22.0,
            1.0,
            95,
        ))
        .is_ok());
    inv.backpack[0].set_mark(ItemMark::Junk);
    inv.backpack[1].set_mark(ItemMark::Junk);
    inv.backpack[2].set_mark(ItemMark::Favorite);
    inv.backpack[3].set_mark(ItemMark::None);

    let mut world = PlayWorld::new(
        CollisionWorld::new(Vec::new()),
        mover,
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Synth_VendorDelete_P")
    .with_vendors(vendors)
    .with_loadout(PlayLoadout::new(vec![equipped_wpn]))
    .with_inventory(inv);
    world.set_player_money(500);

    // Press `[Delete]` (`PlayActions { ui_unequip: true }`) live through `Simulation::step`.
    let snap = world.step(&[ui_unequip_action()], TICK_DT).expect("step sell trash");

    assert_eq!(
        world.player_money(),
        700,
        "expected +$200 ($125 + $75) from Trash items"
    );
    assert_eq!(
        world.inventory().backpack.len(),
        2,
        "Favorite + Unmarked must stay protected"
    );
    assert_eq!(world.inventory().backpack[0].mark(), ItemMark::Favorite);
    assert_eq!(world.inventory().backpack[1].mark(), ItemMark::None);
    assert_eq!(
        world.loadout().map(|lo| lo.slots.len()),
        Some(1),
        "equipped weapon must stay protected even when marked Junk"
    );
    assert_eq!(world.vendors().buy_back_entries().len(), 2);
    assert!(world.vendors().buy_back_entries().iter().any(|entry| matches!(
        &entry.kind,
        BuyBackItemKind::Weapon(s) if s.display_name == "TrashSmg"
    )));
    assert_eq!(
        world.status_toast_text(),
        Some("Sold 2 Trash Items for $200")
    );
    assert!(
        snap.extra_audio_cues.contains(&PlayAudioCue::VendorSell),
        "expected VendorSell audio cue on snapshot; got {:?}",
        snap.extra_audio_cues
    );

    // Pressing `[Delete]` again with zero Trash remaining emits VendorDenied cleanly.
    let snap2 = world
        .step(&[ui_unequip_action()], TICK_DT)
        .expect("step empty sell trash");
    assert_eq!(world.player_money(), 700);
    assert_eq!(world.status_toast_text(), Some("No Trash Items to Sell"));
    assert!(
        snap2.extra_audio_cues.contains(&PlayAudioCue::VendorDenied),
        "expected VendorDenied audio cue when no trash remains; got {:?}",
        snap2.extra_audio_cues
    );
}

// ------------------------------------------------------------------------------------------------
// 2a. Bad Maw Frontal Riot-Shield Live Deflection + Flank / Rear / Splash / Phaselock Bypass
// ------------------------------------------------------------------------------------------------

#[test]
fn bad_maw_frontal_shield_deflects_live_gunfire_while_flank_rear_splash_phaselock_hit() {
    let mut dir = WorldEncounterDirector::new(Vec::new(), 1210).with_enemy_level(7);
    let maw_id = spawn_bad_maw(&mut dir, [0.0, 0.0, 0.0], 0.0);

    let rifle = synth_weapon("SynthRifle", WeaponFamily::AssaultRifle, 7, 100.0, 1.0, 120);
    let splash_cannon = synth_instant_splash_weapon(7, 100.0, 260.0);

    // Start player directly in front of Bad Maw (+X = 350 uu) looking -X.
    let mover = Mover::spawn(
        MovementParams::maya(),
        [350.0, 0.0, 82.0],
        Rotator::new(0, 32768, 0),
    );
    let mut world = PlayWorld::new(
        flat_floor_world(),
        mover,
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Ice_P")
    .with_player_level(7)
    .with_loadout(PlayLoadout::new(vec![rifle, splash_cannon]))
    .with_world_encounters(dir);

    // Sync world enemy into TargetRegistry before firing.
    let _ = world.step(&[], TICK_DT).expect("warmup tick");
    let (maw_loc, maw_yaw, hp_start) = {
        let e = world
            .world_encounters()
            .and_then(|d| d.enemy(maw_id))
            .expect("Bad Maw alive");
        (e.location, e.yaw_deg, e.hp)
    };
    aim_player_at_enemy_relative(&mut world, maw_loc, maw_yaw, 0.0, 320.0);

    // 1. Frontal direct shot must bounce off Bad Maw's riot shield (0 HP dmg + metallic ricochet cues).
    let frontal_snap = world.step(&[fire_input()], TICK_DT).expect("frontal shot tick");
    let hp_after_frontal = world
        .world_encounters()
        .and_then(|d| d.enemy(maw_id))
        .expect("Bad Maw alive")
        .hp;
    assert_eq!(
        hp_after_frontal, hp_start,
        "frontal direct gunfire must be deflected by Bad Maw's riot shield"
    );
    assert!(
        frontal_snap
            .extra_audio_cues
            .contains(&PlayAudioCue::BulletImpactMetal),
        "expected metallic ricochet cue on frontal shield deflection; got {:?}",
        frontal_snap.extra_audio_cues
    );
    assert!(
        frontal_snap
            .story_world_sfx_events
            .iter()
            .any(|ev| ev.event_name == BAD_MAW_SHIELD_RICOCHET_SFX),
        "expected BAD_MAW_SHIELD_RICOCHET_SFX world SFX event; got {:?}",
        frontal_snap.story_world_sfx_events
    );
    let blocks = world
        .world_encounters_mut()
        .expect("director")
        .drain_pending_shield_blocks();
    assert!(
        !blocks.is_empty(),
        "frontal deflected shot must record a RiotShieldBlockEvent"
    );

    // Release trigger & wait out refire interval (24 ticks = 0.40 s, clearing Vladof spin-up cooldown).
    for _ in 0..24 {
        let _ = world.step(&[idle_input()], TICK_DT);
    }

    // 2. Flank shot (90 deg off Bad Maw's live facing) must bypass shield for full damage.
    let (maw_loc, maw_yaw) = {
        let e = world
            .world_encounters()
            .and_then(|d| d.enemy(maw_id))
            .expect("Bad Maw");
        (e.location, e.yaw_deg)
    };
    aim_player_at_enemy_relative(&mut world, maw_loc, maw_yaw, 90.0, 300.0);
    let _ = world.step(&[fire_input()], TICK_DT).expect("flank shot");
    let hp_after_flank = world
        .world_encounters()
        .and_then(|d| d.enemy(maw_id))
        .expect("Bad Maw")
        .hp;
    assert!(
        hp_after_flank < hp_after_frontal - 50.0,
        "flanking shot must deal full damage (before={hp_after_frontal}, after={hp_after_flank})"
    );

    for _ in 0..24 {
        let _ = world.step(&[idle_input()], TICK_DT);
    }

    // 3. Rear shot (180 deg behind Bad Maw's live facing) must bypass shield for full damage.
    let (maw_loc, maw_yaw) = {
        let e = world
            .world_encounters()
            .and_then(|d| d.enemy(maw_id))
            .expect("Bad Maw");
        (e.location, e.yaw_deg)
    };
    aim_player_at_enemy_relative(&mut world, maw_loc, maw_yaw, 180.0, 300.0);
    let _ = world.step(&[fire_input()], TICK_DT).expect("rear shot");
    let hp_after_rear = world
        .world_encounters()
        .and_then(|d| d.enemy(maw_id))
        .expect("Bad Maw")
        .hp;
    assert!(
        hp_after_rear < hp_after_flank - 50.0,
        "rear shot must deal full damage (before={hp_after_flank}, after={hp_after_rear})"
    );

    for _ in 0..24 {
        let _ = world.step(&[idle_input()], TICK_DT);
    }

    // 4. Frontal splash/explosive hit (slot 2 explosive splash rifle) bypasses shield cleanly.
    let (maw_loc, maw_yaw) = {
        let e = world
            .world_encounters()
            .and_then(|d| d.enemy(maw_id))
            .expect("Bad Maw");
        (e.location, e.yaw_deg)
    };
    aim_player_at_enemy_relative(&mut world, maw_loc, maw_yaw, 0.0, 300.0);
    let _ = world
        .step(&[slot_select_action(2), fire_input()], TICK_DT)
        .expect("frontal splash shot");
    let hp_after_splash = world
        .world_encounters()
        .and_then(|d| d.enemy(maw_id))
        .expect("Bad Maw")
        .hp;
    assert!(
        hp_after_splash < hp_after_rear - 50.0,
        "frontal splash/explosive hit must bypass Bad Maw's riot shield (before={hp_after_rear}, after={hp_after_splash})"
    );

    for _ in 0..24 {
        let _ = world.step(&[idle_input()], TICK_DT);
    }

    // 5. Frontal rifle shot while Bad Maw is Phaselocked bypasses riot shield for full damage.
    assert!(
        world
            .world_encounters_mut()
            .expect("director")
            .apply_phaselock(maw_id, 4.0, 0.0),
        "apply_phaselock must lock Bad Maw"
    );
    let (maw_loc, maw_yaw) = {
        let e = world
            .world_encounters()
            .and_then(|d| d.enemy(maw_id))
            .expect("Bad Maw");
        (e.location, e.yaw_deg)
    };
    aim_player_at_enemy_relative(&mut world, maw_loc, maw_yaw, 0.0, 300.0);
    let _ = world
        .step(&[slot_select_action(1), fire_input()], TICK_DT)
        .expect("phaselocked frontal shot");
    let hp_after_phaselock = world
        .world_encounters()
        .and_then(|d| d.enemy(maw_id))
        .expect("Bad Maw")
        .hp;
    assert!(
        hp_after_phaselock < hp_after_splash - 50.0,
        "Phaselock must suspend Bad Maw's frontal riot shield (before={hp_after_splash}, after={hp_after_phaselock})"
    );
}

// ------------------------------------------------------------------------------------------------
// 2b. Multi-Pellet Shotgun Amp Split (`eval_amp_shot_for_weapon`) Live Wire
// ------------------------------------------------------------------------------------------------

#[test]
fn multi_pellet_shotgun_splits_amp_bonus_across_pellets_live() {
    let mut dir = WorldEncounterDirector::new(Vec::new(), 1211).with_enemy_level(5);
    // Regular non-boss Psycho at (260, 0, 0) with 600 HP so all 8 pellets hit cleanly without killing.
    let psycho_id = spawn_psycho(&mut dir, "amp_target_psycho", [260.0, 0.0, 0.0], 5, 600.0);

    // 8-pellet instant-hit shotgun: 10.0 base damage per pellet, 0 spread so every pellet lands.
    let shotgun = synth_weapon(
        "SynthEightPelletShotgun",
        WeaponFamily::Shotgun,
        5,
        10.0,
        8.0,
        180,
    );

    // Equip a synthetic Amp Shield: Capacity 200, Amp Shot Damage +160, Amp Shot Drain 40.
    // With `eval_amp_shot_for_weapon`, +160 splits across 8 pellets -> +20 per pellet ->
    // 8 * (10 + 20) = 240 total damage (NEVER 8 * (10 + 160) = 1360!).
    let amp_shield = GearItem::new(
        7701,
        GearSlotKind::Shield,
        "Synth Amp Shield",
        "Hyperion",
        "Rare",
        5,
        220,
        vec![
            GearStatRow::new("capacity", "Capacity", 200.0, "200", 0, Some(true)),
            GearStatRow::new("rechargerate", "Recharge Rate", 40.0, "40", 0, Some(true)),
            GearStatRow::new("rechargedelay", "Recharge Delay", 4.0, "4.0", 1, Some(false)),
            GearStatRow::new("ampdamage", "Amp Shot Damage", 160.0, "+160", 0, Some(true)),
            GearStatRow::new("ampdrain", "Amp Shot Drain", 40.0, "40", 0, Some(false)),
        ],
        None,
    );
    let mut inv = InventoryState::new();
    inv.equipped_gear[GearSlotKind::Shield.index()] = Some(amp_shield);

    let mover = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 82.0], Rotator::new(0, 0, 0));
    let mut world = PlayWorld::new(
        flat_floor_world(),
        mover,
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Ice_P")
    .with_player_level(5)
    .with_loadout(PlayLoadout::new(vec![shotgun]))
    .with_inventory(inv)
    .with_host_shield(200.0, 200.0, 4.0, 40.0)
    .with_world_encounters(dir);

    let _ = world.step(&[], TICK_DT).expect("warmup tick");
    let (psycho_loc, hp_before) = {
        let e = world
            .world_encounters()
            .and_then(|d| d.enemy(psycho_id))
            .expect("psycho alive");
        (e.location, e.hp)
    };
    aim_player_at_enemy_relative(&mut world, psycho_loc, 0.0, 180.0, 260.0);
    assert_eq!(world.host_shield(), 200.0);

    // Shot 1 at full shield (200/200): Amp triggers ONCE, split across 8 pellets -> 240 total dmg.
    let _ = world.step(&[fire_input()], TICK_DT).expect("shotgun amp shot");

    let hp_after_shot1 = world
        .world_encounters()
        .and_then(|d| d.enemy(psycho_id))
        .expect("psycho must survive (not overkilled by 8x full amp!)")
        .hp;
    let dmg_shot1 = hp_before - hp_after_shot1;
    assert!(
        (dmg_shot1 - 240.0).abs() < 1.5,
        "expected 8*(10 base + 160/8 amp) = 240.0 total damage, got {dmg_shot1}"
    );
    assert!(
        (world.host_shield() - 160.0).abs() < 1e-3,
        "amp drain must deduct 40.0 ONCE per shot (200 -> 160), got {}",
        world.host_shield()
    );

    // Release trigger and wait refire interval (24 ticks = 0.40 s, staying inside 4.0 s shield recharge delay).
    for _ in 0..24 {
        let _ = world.step(&[idle_input()], TICK_DT);
    }

    // Shot 2 at partial shield (160/200): 0 Amp bonus -> 8 * 10 = 80 total damage.
    let (psycho_loc, hp_before_shot2) = {
        let e = world
            .world_encounters()
            .and_then(|d| d.enemy(psycho_id))
            .expect("psycho alive");
        (e.location, e.hp)
    };
    aim_player_at_enemy_relative(&mut world, psycho_loc, 0.0, 180.0, 260.0);
    let _ = world
        .step(&[fire_input()], TICK_DT)
        .expect("non-amp follow-up shot");
    let hp_after_shot2 = world
        .world_encounters()
        .and_then(|d| d.enemy(psycho_id))
        .expect("psycho alive")
        .hp;
    let dmg_shot2 = hp_before_shot2 - hp_after_shot2;
    assert!(
        (dmg_shot2 - 80.0).abs() < 1.5,
        "partial-shield shotgun shot must deal base 8*10 = 80.0 damage, got {dmg_shot2}"
    );
    assert!(
        (world.host_shield() - 160.0).abs() < 1e-3,
        "partial-shield shot must not drain additional shield"
    );
}

// ------------------------------------------------------------------------------------------------
// 3. Live Vehicle Damage Stages, Boost FOV Kick & 512 uu Detonation / Eject Penalty
// ------------------------------------------------------------------------------------------------

fn synth_vehicle_world(
    player_hp: f32,
    player_max_hp: f32,
    player_shield: f32,
    enemies: Option<WorldEncounterDirector>,
) -> PlayWorld {
    let station = CatchARideStation::new([0.0, 0.0, 0.0], [200.0, 0.0, 0.0], 0.0, "Ice_P", 260.0);
    let mut vehicles = VehicleWorldManager::for_map_with_stations("Ice_P", true, vec![station]);
    let deployed = vehicles
        .spawn_and_enter_at_station(
            0,
            VehicleChassisKind::LightRunner,
            VehicleTurretKind::MachineGun,
            0,
            7,
        )
        .expect("deploy and enter synthetic Light Runner");
    assert!(matches!(
        deployed,
        ow_host::vehicles::VehicleSeatTransition::Entered(0)
    ));

    let veh_pos = vehicles.active_vehicle().expect("active vehicle").position;
    let mover = Mover::spawn(MovementParams::maya(), veh_pos, Rotator::new(0, 0, 0));
    let mut world = PlayWorld::new(
        flat_floor_world(),
        mover,
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Ice_P")
    .with_player_level(7)
    .with_host_health(player_hp, player_max_hp)
    .with_host_shield(player_shield, player_shield.max(1.0), 4.0, 40.0)
    .with_vehicles(vehicles);
    if let Some(dir) = enemies {
        world = world.with_world_encounters(dir);
    }
    world
}

#[test]
fn vehicle_boost_fov_kick_and_detonation_eject_penalty_and_radial_blast_live() {
    let mut dir = WorldEncounterDirector::new(Vec::new(), 1212).with_enemy_level(7);
    let mut world = synth_vehicle_world(100.0, 100.0, 150.0, None);
    let base_snap = world.step(&[], TICK_DT).expect("idle drive tick");
    let base_fov = base_snap
        .effective_fov_deg
        .expect("driving emits effective_fov_deg");
    assert_eq!(world.active_vehicle_boost_fov_kick_deg(), 0.0);

    // 1. Boost while driving -> boost_fov_kick_deg > 0 and effective_fov_deg increases cleanly.
    let mut boosted_fov = base_fov;
    for _ in 0..20 {
        let snap = world
            .step(&[boost_forward_input()], TICK_DT)
            .expect("boost drive tick");
        if let Some(fov) = snap.effective_fov_deg {
            boosted_fov = boosted_fov.max(fov);
        }
    }
    assert!(
        world.active_vehicle_boost_fov_kick_deg() > 0.5,
        "boosting vehicle must report positive boost_fov_kick_deg; got {}",
        world.active_vehicle_boost_fov_kick_deg()
    );
    assert!(
        boosted_fov > base_fov + 0.5,
        "boosting vehicle must widen snapshot effective_fov_deg (base={base_fov}, boosted={boosted_fov})"
    );

    // 2. Place a near enemy (within 512 uu) and far enemy (outside 512 uu) relative to current vehicle pos.
    let veh_pos = world
        .vehicles()
        .active_vehicle()
        .expect("still driving")
        .position;
    let near_id = spawn_psycho(
        &mut dir,
        "det_near_psycho",
        [veh_pos[0] + 220.0, veh_pos[1], veh_pos[2]],
        7,
        500.0,
    );
    let far_id = spawn_psycho(
        &mut dir,
        "det_far_psycho",
        [veh_pos[0] + 900.0, veh_pos[1], veh_pos[2]],
        7,
        500.0,
    );
    world = world.with_world_encounters(dir);
    let _ = world.step(&[idle_input()], TICK_DT).expect("sync enemies");

    // 3. Drop vehicle into CriticalEjectWarning stage -> drains transition + shows warning toast.
    {
        let veh = world
            .vehicles_mut()
            .active_vehicle_mut()
            .expect("active vehicle");
        let dmg_to_critical = veh.shield() + veh.max_health * 0.85;
        assert!(!veh.apply_damage(dmg_to_critical));
    }
    let _ = world.step(&[], TICK_DT).expect("critical stage tick");
    assert_eq!(
        world.status_toast_text(),
        Some("VEHICLE CRITICAL — EJECT!")
    );

    // 4. Destroy occupied vehicle -> 512 uu detonation, safe eject, 100% shield strip, 40% max-HP penalty.
    let wreck_pos = world
        .vehicles()
        .active_vehicle()
        .expect("active vehicle")
        .position;
    let near_hp_before = world
        .world_encounters()
        .and_then(|d| d.enemy(near_id))
        .expect("near enemy")
        .hp;
    let far_hp_before = world
        .world_encounters()
        .and_then(|d| d.enemy(far_id))
        .expect("far enemy")
        .hp;
    {
        let veh = world
            .vehicles_mut()
            .active_vehicle_mut()
            .expect("active vehicle");
        assert!(veh.apply_damage(10_000.0), "lethal hit destroys vehicle");
    }
    let det_snap = world.step(&[], TICK_DT).expect("detonation tick");

    assert!(
        !world.vehicles().is_driving(),
        "destroyed vehicle must eject player"
    );
    assert_eq!(world.active_vehicle_boost_fov_kick_deg(), 0.0);
    assert_eq!(
        world.host_shield(),
        0.0,
        "vehicle detonation must strip 100% of occupant shield"
    );
    assert!(
        (world.host_health() - 60.0).abs() < 1e-3,
        "vehicle detonation must apply cooked 40% max-HP penalty (100 -> 60), got {}",
        world.host_health()
    );
    assert_eq!(det_snap.down_phase, DownPhase::Alive);
    let dx = world.mover().location[0] - wreck_pos[0];
    let dy = world.mover().location[1] - wreck_pos[1];
    let eject_dist_sq = dx * dx + dy * dy;
    assert!(
        eject_dist_sq >= 50.0 * 50.0 && eject_dist_sq <= 400.0 * 400.0,
        "player must eject cleanly out of the wreck to safe_eject_pos: wreck={wreck_pos:?}, player={:?}",
        world.mover().location
    );
    assert!(
        det_snap
            .extra_audio_cues
            .contains(&PlayAudioCue::GrenadeExplosion),
        "expected explosion audio cue on vehicle detonation"
    );

    let near_hp_after = world
        .world_encounters()
        .and_then(|d| d.enemy(near_id))
        .map_or(0.0, |e| e.hp);
    let far_hp_after = world
        .world_encounters()
        .and_then(|d| d.enemy(far_id))
        .expect("far enemy intact")
        .hp;
    assert!(
        near_hp_after < near_hp_before,
        "enemy within 512 uu blast radius must take detonation damage (before={near_hp_before}, after={near_hp_after})"
    );
    assert_eq!(
        far_hp_after, far_hp_before,
        "enemy outside 512 uu blast radius must take 0 detonation damage"
    );

    // 5. Lethal vehicle detonation when occupant has <= 40% HP transitions cleanly into FFYL.
    let mut lethal_world = synth_vehicle_world(30.0, 100.0, 120.0, None);
    let _ = lethal_world.step(&[], TICK_DT).expect("warmup lethal vehicle");
    {
        let veh = lethal_world
            .vehicles_mut()
            .active_vehicle_mut()
            .expect("active vehicle");
        assert!(veh.apply_damage(10_000.0));
    }
    let lethal_snap = lethal_world.step(&[], TICK_DT).expect("lethal detonation tick");
    assert!(!lethal_world.vehicles().is_driving());
    assert_eq!(lethal_world.host_shield(), 0.0);
    assert_eq!(lethal_world.host_health(), 0.0);
    assert_eq!(
        lethal_snap.down_phase,
        DownPhase::Downed,
        "lethal vehicle detonation must transition occupant cleanly into FFYL"
    );
}

// ------------------------------------------------------------------------------------------------
// 4. Live Captain Flynt Burning Deck-Grate Floor Hazard + Zero Leaks on Dropped Worlds
// ------------------------------------------------------------------------------------------------

fn synth_flynt_play_world() -> PlayWorld {
    let mut save = CampaignSaveState::default();
    save.start_mission(MISSION_CLEANING_UP_THE_BERG, false);
    save.complete_mission(MISSION_CLEANING_UP_THE_BERG);
    save.start_mission(MISSION_BEST_MINION_EVER, true);
    save.mark_story_flag(FLAG_LIARS_BERG_POWER_ON);
    save.mark_story_flag(FLAG_BOOM_BEWM_DEFEATED);
    save.record_boss_intro_shown(BOSS_ID_SIR_HAMMERLOCK);
    save.record_boss_intro_shown(BOSS_ID_BOOM_BEWM);
    save.record_boss_defeated(BOSS_ID_BOOM_BEWM);
    save.record_boss_intro_shown(BOSS_ID_CAPTAIN_FLYNT);

    let mover = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 82.0], Rotator::new(0, 0, 0));
    PlayWorld::new(
        flat_floor_world(),
        mover,
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("SouthernShelf_P")
    .with_campaign_save(save)
    .with_host_health(500.0, 500.0)
    .with_host_shield(0.0, 100.0, 4.0, 20.0)
}

#[test]
fn flynt_deck_grate_hazard_live_fire_ticks_jump_avoidance_boss_death_and_no_leaks() {
    let mut world = synth_flynt_play_world();
    let _ = world.step(&[], TICK_DT).expect("init SouthernShelf_P");

    let flynt_pos = world
        .early_campaign()
        .and_then(|ec| ec.actor_position("captain_flynt"))
        .expect("Captain Flynt spawned on SouthernShelf_P");

    let half_h = world.mover().params.shape.half_height();
    let place_player_feet = |w: &mut PlayWorld, feet: [f32; 3]| {
        let m = w.mover_mut();
        m.location = [
            f64::from(feet[0]),
            f64::from(feet[1]),
            f64::from(feet[2]) + half_h,
        ];
        m.velocity = [0.0, 0.0, 0.0];
    };

    // Drop Flynt below 60% HP to enter `FlyntDeckBurstTelegraph`.
    for _ in 0..40 {
        let mut dummy_doors = ow_host::doors::DoorsState::empty();
        if let Some(ec) = world.early_campaign_mut() {
            let _ = ec.apply_weapon_damage_to_actor(
                "captain_flynt",
                flynt_pos,
                100.0,
                200.0,
                &mut dummy_doors,
            );
            if ec.boss_signature_phase("captain_flynt")
                == Some(BossSignaturePhase::FlyntDeckBurstTelegraph)
            {
                break;
            }
        }
    }
    assert_eq!(
        world
            .early_campaign()
            .and_then(|ec| ec.boss_signature_phase("captain_flynt")),
        Some(BossSignaturePhase::FlyntDeckBurstTelegraph),
        "Flynt must enter FlyntDeckBurstTelegraph below 60% HP"
    );

    // Keep player far away during telegraph so melee/attacks don't interfere, then advance until ActiveBurning.
    place_player_feet(&mut world, [flynt_pos[0] + 1500.0, flynt_pos[1], flynt_pos[2]]);
    let mut entered_burning = false;
    for _ in 0..240 {
        let _ = world.step(&[], TICK_DT).expect("advance telegraph");
        if world
            .flynt_deck_grate_hazard_eval()
            .is_some_and(|ev| ev.phase == FlyntDeckGratePhase::ActiveBurning)
        {
            entered_burning = true;
            break;
        }
    }
    assert!(
        entered_burning,
        "PlayWorld must transition Flynt deck grate into ActiveBurning live"
    );

    // 1. Standing OUTSIDE grate XY bounds while burning -> 0 Fire hazard ticks / 0 grate damage.
    let ticks_outside_before = world
        .flynt_deck_grate_hazard_state()
        .map_or(0, |s| s.total_ticks_emitted);
    for _ in 0..40 {
        let cur_flynt = world
            .early_campaign()
            .and_then(|ec| ec.actor_position("captain_flynt"))
            .unwrap_or(flynt_pos);
        place_player_feet(&mut world, [cur_flynt[0] + 600.0, cur_flynt[1], cur_flynt[2]]);
        let _ = world.step(&[], TICK_DT).expect("outside bounds tick");
        let ev = world
            .flynt_deck_grate_hazard_eval()
            .expect("grate eval present");
        assert_eq!(
            ev.fire_damage_this_tick, 0.0,
            "outside grate bounds must emit 0.0 fire_damage_this_tick"
        );
        assert!(
            !ev.player_in_grate_bounds,
            "player 600 uu away must be outside 260 uu grate bounds"
        );
    }
    assert_eq!(
        world
            .flynt_deck_grate_hazard_state()
            .map_or(0, |s| s.total_ticks_emitted),
        ticks_outside_before,
        "standing outside Flynt deck-grate XY bounds must emit 0 Fire hazard ticks"
    );
    assert!(
        world
            .flynt_deck_grate_hazard_eval()
            .is_some_and(|ev| ev.is_burning && !ev.player_in_grate_bounds),
        "grate must remain burning while player is outside bounds"
    );

    // 2. Jumping clear ABOVE the floor band (+95 uu > +56 uu) inside XY bounds -> 0 Fire hazard ticks.
    let ticks_jump_before = world
        .flynt_deck_grate_hazard_state()
        .map_or(0, |s| s.total_ticks_emitted);
    for _ in 0..40 {
        let cur_flynt = world
            .early_campaign()
            .and_then(|ec| ec.actor_position("captain_flynt"))
            .unwrap_or(flynt_pos);
        place_player_feet(
            &mut world,
            [cur_flynt[0] + 200.0, cur_flynt[1], cur_flynt[2] + 95.0],
        );
        let _ = world.step(&[], TICK_DT).expect("jumping clear tick");
        assert_eq!(
            world
                .flynt_deck_grate_hazard_eval()
                .map_or(0.0, |ev| ev.fire_damage_this_tick),
            0.0,
            "jumping clear above deck grates must emit 0.0 fire_damage_this_tick"
        );
    }
    assert_eq!(
        world
            .flynt_deck_grate_hazard_state()
            .map_or(0, |s| s.total_ticks_emitted),
        ticks_jump_before,
        "jumping clear above Flynt's burning deck grate must emit 0 Fire hazard ticks"
    );

    // 3. Standing GROUNDED inside the burning deck grate -> takes real Fire hazard tick damage!
    let hp_grounded_before = world.host_health();
    let ticks_before = world
        .flynt_deck_grate_hazard_state()
        .map_or(0, |s| s.total_ticks_emitted);
    for _ in 0..45 {
        let cur_flynt = world
            .early_campaign()
            .and_then(|ec| ec.actor_position("captain_flynt"))
            .unwrap_or(flynt_pos);
        place_player_feet(
            &mut world,
            [cur_flynt[0] + 220.0, cur_flynt[1], cur_flynt[2]],
        );
        let _ = world.step(&[], TICK_DT).expect("grounded burn tick");
    }
    let ticks_after = world
        .flynt_deck_grate_hazard_state()
        .map_or(0, |s| s.total_ticks_emitted);
    assert!(
        ticks_after > ticks_before,
        "standing grounded in active burning grates must emit Fire hazard ticks (before={ticks_before}, after={ticks_after})"
    );
    assert!(
        world.host_health() < hp_grounded_before,
        "grounded Fire hazard ticks must reduce player health live (before={hp_grounded_before}, after={})",
        world.host_health()
    );

    // 4. Kill Captain Flynt -> grate shuts off immediately (Inactive, 0 damage even grounded on grate).
    for _ in 0..120 {
        let cur_flynt = world
            .early_campaign()
            .and_then(|ec| ec.actor_position("captain_flynt"))
            .unwrap_or(flynt_pos);
        let mut dummy_doors = ow_host::doors::DoorsState::empty();
        if let Some(ec) = world.early_campaign_mut() {
            let _ = ec.apply_weapon_damage_to_actor(
                "captain_flynt",
                cur_flynt,
                500.0,
                200.0,
                &mut dummy_doors,
            );
            if ec.save_state().is_boss_defeated(BOSS_ID_CAPTAIN_FLYNT) {
                break;
            }
        }
    }
    assert!(
        world
            .early_campaign()
            .is_some_and(|ec| ec.save_state().is_boss_defeated(BOSS_ID_CAPTAIN_FLYNT)),
        "Captain Flynt must be defeated"
    );
    let ticks_after_death_before = world
        .flynt_deck_grate_hazard_state()
        .map_or(0, |s| s.total_ticks_emitted);
    for _ in 0..45 {
        place_player_feet(&mut world, [flynt_pos[0] + 100.0, flynt_pos[1], flynt_pos[2]]);
        let _ = world.step(&[], TICK_DT).expect("post-death grate tick");
        let ev = world
            .flynt_deck_grate_hazard_eval()
            .expect("grate eval present after Flynt death");
        assert_eq!(
            ev.phase,
            FlyntDeckGratePhase::Inactive,
            "deck-grate hazard must report Inactive after Flynt dies"
        );
        assert!(!ev.is_burning);
        assert_eq!(
            ev.fire_damage_this_tick, 0.0,
            "deck-grate hazard must emit 0.0 Fire damage once Captain Flynt is defeated"
        );
    }
    assert_eq!(
        world
            .flynt_deck_grate_hazard_state()
            .map_or(0, |s| s.total_ticks_emitted),
        ticks_after_death_before,
        "deck-grate hazard must emit 0 Fire ticks once Captain Flynt is defeated"
    );

    // 5. Dropping PlayWorld instances must prune Weak thread-local entries cleanly (zero leaks, no ABA reuse).
    drop(world);
    assert_eq!(
        PlayWorld::live_flynt_deck_grate_hazard_entries(),
        0,
        "dropping PlayWorld must leave zero live Flynt deck-grate entries"
    );
    for _ in 0..6 {
        let mut ephemeral = synth_flynt_play_world();
        assert!(
            ephemeral.flynt_deck_grate_hazard_eval().is_none(),
            "fresh world at reused stack address must never inherit stale hazard state"
        );
        let _ = ephemeral.step(&[], TICK_DT).expect("ephemeral step");
        assert!(ephemeral.flynt_deck_grate_hazard_eval().is_some());
    }
    assert_eq!(
        PlayWorld::live_flynt_deck_grate_hazard_entries(),
        0,
        "loop of dropped PlayWorld instances must leak 0 thread-local hazard entries"
    );
}
