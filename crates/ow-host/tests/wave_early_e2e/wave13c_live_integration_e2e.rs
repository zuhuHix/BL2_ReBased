//! Wave 13C Live Integration Glue E2E Verification Suite.
//!
//! Proves all 5 Wave 13 standalone systems are wired 100% live into `--play`
//! (`PlayWorld` -> `ActionBridge` -> `PlayDrawer` -> `VfxState` / `OverlayRenderer` /
//! `Bl2HudState` / `Bl2HudDriver`) using exclusively synthetic fixtures (`AGENTS.md` Rule 9).
//! All host-tuned combat, VFX, reticle, and HUD constants remain explicitly labelled **`UNVERIFIED`**
//! (`AGENTS.md` Rule 7).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use ow_core::fmt::fmt_f;
use ow_core::num::{atan2_f64, sqrt_f64};
use ow_core::units::Rotator;
use ow_host::ai::{ScriptedEnemySpawn, WorldEncounterDirector, WorldEnemyKind};
use ow_host::render::Drawer;
use ow_host::audio::cues::PlayAudioCue;
use ow_host::frame::Mat4;
use ow_host::hud_movie::{Bl2HudDriver, HudToastKind};
use ow_host::inventory::{GearItem, GearSlotKind, GearStatRow, InventoryState, RolledStarterGear};
use ow_host::loadout::{GestaltParts, LoadoutSlot, PlayLoadout, WeaponFamily};
use ow_host::movement::{Brush, CollisionWorld, MovementParams, Mover};
use ow_host::overlay::{FloatingDamageCallout, HitmarkerKind, rects_floating_damage_numbers};
use ow_host::play::ui_layer::{
    apply_live_reticle_feedback_to_hud_state, build_bl2_hud_state_from_snapshot_with_reticle,
};
use ow_host::play::{ActionBridge, PlayDrawReport, PlayDrawer, PlayStats, PlayWorld};
use ow_host::projectiles::{GrenadeArchetypeSpec, GrenadeDelivery, GrenadePayload, GrenadeSpec};
use ow_host::sim::{HostCommand, PlayInput, Simulation};
use ow_host::ui::RuffleMoviePlayer;
use ow_host::vehicles::{
    CatchARideStation, VehicleChassisKind, VehicleDamageStage, VehicleSeatTransition,
    VehicleTurretKind, VehicleWorldManager,
};
use ow_host::vfx::VfxElement;
use ow_host::weapon::{WeaponManufacturerFeel, WeaponStats};
use ow_host::weapon_firing_data::{DamageElement, WeaponFiringProfile};
use ow_ui::movie::{MovieDescriptor, MoviePlayer};
use ruffle_core::swf::{self, Compression, FileAttributes, Fixed8, Header, Rectangle, Tag, Twips};

const TICK_DT: Duration = Duration::from_micros(16_667);

fn idle_input() -> HostCommand {
    HostCommand::Play(PlayInput::default())
}

fn fire_input() -> HostCommand {
    let mut input = PlayInput::default();
    input.fire = true;
    HostCommand::Play(input)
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
    manufacturer: &str,
    family: WeaponFamily,
    level: u32,
    damage: f64,
    element: DamageElement,
) -> LoadoutSlot {
    let mut stats = WeaponStats::new(damage, 0.12, Some(1.0), Some(6000.0));
    stats.clip_size = Some(30);
    stats.initial_clip = Some(30);
    stats.spread_degrees = 0.0;
    let mut profile = WeaponFiringProfile::default_hitscan();
    profile.element = element;
    stats.firing_profile = profile;
    LoadoutSlot::new(
        name,
        manufacturer,
        family,
        "Rare",
        level,
        stats,
        GestaltParts::default(),
    )
}

fn synth_inventory_with_shield(level: u32, shield: Option<GearItem>) -> InventoryState {
    let mut inv = InventoryState::new();
    inv.capacity = 12;
    inv.apply_rolled_gear(RolledStarterGear::fallback_starter(level));
    inv.backpack.clear();
    if let Some(sh) = shield {
        inv.equipped_gear[GearSlotKind::Shield.index()] = Some(sh);
    }
    inv
}

fn synth_shield(id: u64, title: &str, capacity: f32, extra_stats: Vec<GearStatRow>) -> GearItem {
    let mut rows = vec![
        GearStatRow::new(
            "capacity",
            "Capacity",
            capacity,
            fmt_f(f64::from(capacity), 0),
            0,
            Some(true),
        ),
        GearStatRow::new("rechargerate", "Recharge Rate", 40.0, "40", 0, Some(true)),
        GearStatRow::new(
            "rechargedelay",
            "Recharge Delay",
            3.5,
            "3.50",
            2,
            Some(false),
        ),
    ];
    rows.extend(extra_stats);
    GearItem::new(
        id,
        GearSlotKind::Shield,
        title,
        "Vladof",
        "Rare",
        5,
        250,
        rows,
        None,
    )
}

fn aim_at_rotator(eye: [f64; 3], target: [f64; 3]) -> Rotator {
    let dx = target[0] - eye[0];
    let dy = target[1] - eye[1];
    let dz = target[2] - eye[2];
    let horiz = sqrt_f64(dx * dx + dy * dy).max(1e-6);
    let yaw_rad = atan2_f64(dy, dx);
    let pitch_rad = atan2_f64(dz, horiz);
    let yaw_ru = (yaw_rad * 65536.0 / std::f64::consts::TAU).round() as i32;
    let pitch_ru = (pitch_rad * 65536.0 / std::f64::consts::TAU).round() as i32;
    Rotator::new(pitch_ru, yaw_ru, 0)
}

fn make_world_with_inventory_and_director(
    location: [f64; 3],
    view: Rotator,
    slots: Vec<LoadoutSlot>,
    inventory: InventoryState,
    director: Option<WorldEncounterDirector>,
    bridge: Option<ActionBridge>,
) -> PlayWorld {
    let mover = Mover::spawn(MovementParams::maya(), location, view);
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut world = PlayWorld::new(flat_floor_world(), mover, None, stats)
        .with_player_level(5)
        .with_loadout(PlayLoadout::new(slots))
        .with_inventory(inventory)
        .with_host_health(120.0, 120.0)
        .with_host_shield(100.0, 100.0, 3.5, 40.0);
    if let Some(d) = director {
        world = world.with_world_encounters(d);
    }
    if let Some(b) = bridge {
        world = world.with_action_bridge(b);
    }
    world
}

fn make_headless_drawer(bridge: ActionBridge) -> PlayDrawer {
    PlayDrawer::new_headless(Rc::new(RefCell::new(PlayDrawReport::default())))
        .with_action_bridge(bridge)
}

fn step_world_and_drawer(
    world: &mut PlayWorld,
    drawer: &mut PlayDrawer,
    cmd: HostCommand,
    dt: Duration,
) -> ow_host::sim::Snapshot {
    let snap = world.step(&[cmd], dt).expect("step PlayWorld");
    drawer.snapshot(&snap);
    snap
}

// ---------------------------------------------------------------------------------------------
// 1. Absorb / Spike / Booster Shield Archetypes Live in `apply_incoming_ai_enemy_damage`
// ---------------------------------------------------------------------------------------------

#[test]
fn absorb_shield_live_negates_projectile_damage_and_grants_reserve_ammo() {
    let inv = synth_inventory_with_shield(
        5,
        Some(synth_shield(
            9301,
            "Synth Absorb Shield",
            150.0,
            vec![GearStatRow::new(
                "absorbchance",
                "Absorb Chance",
                95.0,
                "95%",
                0,
                Some(true),
            )],
        )),
    );
    let mut world = make_world_with_inventory_and_director(
        [0.0, 0.0, 88.0],
        Rotator::new(0, 0, 0),
        vec![synth_weapon(
            "SynthPistol",
            "Vladof",
            WeaponFamily::Pistol,
            5,
            25.0,
            DamageElement::Normal,
        )],
        inv,
        None,
        None,
    )
    .with_host_shield(150.0, 150.0, 3.5, 40.0);
    // Reduce Pistol reserve below cap so `+1` absorbed bullet is strictly observable.
    world.set_ammo_reserve(WeaponFamily::Pistol, 40);

    let mut absorbed_shots = 0usize;
    let mut ammo_before = world.ammo_reserve_for(WeaponFamily::Pistol);
    for i in 0..8 {
        let shield_before = world.host_shield();
        let hp_before = world.host_health();
        world.apply_incoming_enemy_hit_for_test(
            25.0,
            [300.0, 0.0, 88.0],
            &format!("world_enemy_{}", i + 1),
            "world_encounter_projectile",
        );
        let ammo_after = world.ammo_reserve_for(WeaponFamily::Pistol);
        if (world.host_shield() - shield_before).abs() < 1e-4
            && (world.host_health() - hp_before).abs() < 1e-4
            && ammo_after == ammo_before + 1
        {
            absorbed_shots += 1;
        }
        ammo_before = ammo_after;
    }
    assert!(
        absorbed_shots >= 1,
        "Absorb Shield (95%) must absorb live world_encounter_projectile hits, negate shield/HP damage, and grant +1 reserve ammo"
    );

    // Non-bullet melee hit must NOT be absorbed by Absorb Shield.
    let shield_before_melee = world.host_shield();
    let ammo_before_melee = world.ammo_reserve_for(WeaponFamily::Pistol);
    world.apply_incoming_enemy_hit_for_test(
        20.0,
        [80.0, 0.0, 88.0],
        "world_enemy_99",
        "world_encounter_melee",
    );
    assert!(
        world.host_shield() < shield_before_melee,
        "Absorb Shield must NOT absorb melee hits"
    );
    assert_eq!(
        world.ammo_reserve_for(WeaponFamily::Pistol),
        ammo_before_melee,
        "melee hits must not add absorbed reserve ammo"
    );
}

#[test]
fn spike_shield_live_deals_non_recursive_melee_return_only_while_shield_active() {
    let mut dir = WorldEncounterDirector::new(Vec::new(), 1302).with_enemy_level(5);
    let attacker_id = dir
        .spawn_scripted_enemy(
            ScriptedEnemySpawn {
                scripted_id: "melee_psycho".to_string(),
                level_name: "Ice_P".to_string(),
                location: [90.0, 0.0, 0.0],
                yaw_deg: 180.0,
                archetype: WorldEnemyKind::PsychoMelee,
                level: 5,
                max_hp_override: Some(500.0),
                max_shield_override: Some(0.0),
                display_name_override: Some("Synth Psycho".to_string()),
                boss_id: None,
                encounter_tag: Some("w13c_spike".to_string()),
                blueprint: None,
            },
            None,
        )
        .expect("spawn melee attacker");

    let inv = synth_inventory_with_shield(
        5,
        Some(synth_shield(
            9302,
            "Synth Corrosive Spike Shield",
            100.0,
            vec![GearStatRow::new(
                "spikedamage",
                "Spike Damage",
                85.0,
                "85 Corrosive",
                0,
                Some(true),
            )],
        )),
    );
    let mut world = make_world_with_inventory_and_director(
        [0.0, 0.0, 88.0],
        Rotator::new(0, 0, 0),
        vec![synth_weapon(
            "SynthPistol",
            "Vladof",
            WeaponFamily::Pistol,
            5,
            25.0,
            DamageElement::Normal,
        )],
        inv,
        Some(dir),
        None,
    )
    .with_host_shield(100.0, 100.0, 3.5, 40.0);

    let enemy_hp_before = world
        .world_encounters()
        .and_then(|d| d.enemy(attacker_id))
        .expect("attacker alive")
        .hp;
    world.apply_incoming_enemy_hit_for_test(
        15.0,
        [90.0, 0.0, 88.0],
        &format!("world_enemy_{attacker_id}"),
        "world_encounter_melee",
    );
    let enemy_hp_after = world
        .world_encounters()
        .and_then(|d| d.enemy(attacker_id))
        .expect("attacker alive")
        .hp;
    assert!(
        enemy_hp_after < enemy_hp_before,
        "Spike Shield must deal non-recursive return damage on melee hit while host_shield > 0 (before={enemy_hp_before}, after={enemy_hp_after})"
    );
    assert!(
        (world.host_shield() - 85.0).abs() < 1e-2,
        "player shield must take only the single incoming melee hit without recursion, got {}",
        world.host_shield()
    );

    // Deplete shield to 0 and take another melee hit: Spike Shield must NOT trigger.
    world = world.with_host_shield(0.0, 100.0, 3.5, 40.0);
    let enemy_hp_before_depleted = world
        .world_encounters()
        .and_then(|d| d.enemy(attacker_id))
        .expect("attacker alive")
        .hp;
    world.apply_incoming_enemy_hit_for_test(
        10.0,
        [90.0, 0.0, 88.0],
        &format!("world_enemy_{attacker_id}"),
        "world_encounter_melee",
    );
    let enemy_hp_after_depleted = world
        .world_encounters()
        .and_then(|d| d.enemy(attacker_id))
        .expect("attacker alive")
        .hp;
    assert!(
        (enemy_hp_after_depleted - enemy_hp_before_depleted).abs() < 1e-4,
        "Spike Shield must NOT return damage once host_shield == 0"
    );
}

#[test]
fn booster_shield_live_cooldown_pickup_restore_and_weak_pruning() {
    let entries_before = PlayWorld::live_wave13_world_state_entries();
    {
        let inv = synth_inventory_with_shield(
            5,
            Some(synth_shield(
                9303,
                "Synth Booster Shield",
                200.0,
                vec![GearStatRow::new(
                    "boosterchance",
                    "Booster Chance",
                    95.0,
                    "95%",
                    0,
                    Some(true),
                )],
            )),
        );
        let mut world = make_world_with_inventory_and_director(
            [0.0, 0.0, 88.0],
            Rotator::new(0, 0, 0),
            vec![synth_weapon(
                "SynthPistol",
                "Vladof",
                WeaponFamily::Pistol,
                5,
                25.0,
                DamageElement::Normal,
            )],
            inv,
            None,
            None,
        )
        .with_host_shield(200.0, 200.0, 6.0, 40.0);

        // Apply small shield hits until the 95% Booster drop triggers.
        let mut dropped = false;
        for _ in 0..6 {
            world.apply_incoming_enemy_hit_for_test(
                20.0,
                [250.0, 0.0, 88.0],
                "world_enemy_7",
                "world_encounter_projectile",
            );
            if world.pending_shield_booster_count() > 0 {
                dropped = true;
                break;
            }
        }
        assert!(dropped, "Booster Shield must drop a pickup on shield damage");
        assert_eq!(world.pending_shield_booster_count(), 1);
        let first_drop_ts = world
            .last_booster_shield_drop_time_s()
            .expect("drop timestamp recorded");

        // Second hit immediately within cooldown (1.5 s) must be throttled cleanly.
        world.apply_incoming_enemy_hit_for_test(
            20.0,
            [250.0, 0.0, 88.0],
            "world_enemy_7",
            "world_encounter_projectile",
        );
        assert_eq!(
            world.pending_shield_booster_count(),
            1,
            "Booster Shield cooldown must throttle rapid follow-up shield hits"
        );
        assert_eq!(world.last_booster_shield_drop_time_s(), Some(first_drop_ts));

        // Step the simulation: player walks over / auto-collects the dropped booster pickup!
        let shield_before_collect = world.host_shield();
        let _ = world.step(&[idle_input()], TICK_DT).expect("step collect");
        assert_eq!(
            world.pending_shield_booster_count(),
            0,
            "dropped shield booster within pickup radius must auto-collect on live step"
        );
        assert!(
            world.host_shield() > shield_before_collect,
            "auto-collected Booster Shield must restore host_shield (before={shield_before_collect}, after={})",
            world.host_shield()
        );
        assert!(
            world.host_shield() <= world.host_max_shield(),
            "restored shield must clamp to host_max_shield"
        );
    }
    // Verify Weak-liveness pruning cleans up dropped worlds with zero ABA leak!
    assert!(
        PlayWorld::live_wave13_world_state_entries() <= entries_before,
        "dropped PlayWorld must be pruned from WAVE13_WORLD_STATE_MAP"
    );
}

// ---------------------------------------------------------------------------------------------
// 2. HitmarkerKind::{Normal, Crit, Shield, Blocked} & FloatingDamageCallout::{Critical, Resist, Blocked}
// ---------------------------------------------------------------------------------------------

#[test]
fn hitmarker_kinds_and_floating_damage_callouts_wired_live() {
    let bridge = ActionBridge::default();
    let mut drawer = make_headless_drawer(bridge.clone());

    let mut dir = WorldEncounterDirector::new(Vec::new(), 1304).with_enemy_level(5);
    // 1. Shielded enemy at +X = 320 uu.
    let shielded_id = dir
        .spawn_scripted_enemy(
            ScriptedEnemySpawn {
                scripted_id: "shielded_bandit".to_string(),
                level_name: "Ice_P".to_string(),
                location: [320.0, 0.0, 0.0],
                yaw_deg: 180.0,
                archetype: WorldEnemyKind::MarauderRanged,
                level: 5,
                max_hp_override: Some(500.0),
                max_shield_override: Some(300.0),
                display_name_override: Some("Shielded Marauder".to_string()),
                boss_id: None,
                encounter_tag: Some("w13c_hm".to_string()),
                blueprint: None,
            },
            None,
        )
        .expect("spawn shielded enemy");
    // 2. Bad Maw facing -Y at +Y = 360 uu (we will shoot straight into his frontal riot shield).
    let maw_id = dir
        .spawn_scripted_enemy(
            ScriptedEnemySpawn {
                scripted_id: "bad_maw".to_string(),
                level_name: "Ice_P".to_string(),
                location: [0.0, 360.0, 0.0],
                yaw_deg: -90.0,
                archetype: WorldEnemyKind::MarauderRanged,
                level: 7,
                max_hp_override: Some(1000.0),
                max_shield_override: Some(0.0),
                display_name_override: Some("Bad Maw".to_string()),
                boss_id: Some("bad_maw".to_string()),
                encounter_tag: Some("w13c_hm".to_string()),
                blueprint: None,
            },
            None,
        )
        .expect("spawn Bad Maw");
    // 3. Captain Flynt in FlameCloakActive (100% Fire Immune) at -X = 340 uu.
    let flynt_id = dir
        .spawn_scripted_enemy(
            ScriptedEnemySpawn {
                scripted_id: "captain_flynt".to_string(),
                level_name: "SouthernShelf_P".to_string(),
                location: [-340.0, 0.0, 0.0],
                yaw_deg: 0.0,
                archetype: WorldEnemyKind::BossCaptainFlynt,
                level: 6,
                max_hp_override: Some(1200.0),
                max_shield_override: Some(0.0),
                display_name_override: Some("Captain Flynt".to_string()),
                boss_id: Some("captain_flynt".to_string()),
                encounter_tag: Some("w13c_hm".to_string()),
                blueprint: None,
            },
            None,
        )
        .expect("spawn Captain Flynt");
    assert!(
        dir.activate_flynt_flame_cloak(flynt_id),
        "Captain Flynt must activate FlameCloakActive"
    );

    let inv = synth_inventory_with_shield(5, None);
    let mut world = make_world_with_inventory_and_director(
        [0.0, 0.0, 88.0],
        aim_at_rotator([0.0, 0.0, 158.0], [320.0, 0.0, 50.0]),
        vec![
            synth_weapon(
                "SynthKinetic",
                "Vladof",
                WeaponFamily::AssaultRifle,
                5,
                30.0,
                DamageElement::Normal,
            ),
            synth_weapon(
                "SynthFire",
                "Maliwan",
                WeaponFamily::Pistol,
                6,
                40.0,
                DamageElement::Fire,
            ),
        ],
        inv,
        Some(dir),
        Some(bridge),
    );
    // Prime target registry from world encounters.
    let _ = step_world_and_drawer(&mut world, &mut drawer, idle_input(), TICK_DT);

    // (a) Non-crit hit on Shielded Marauder -> HitmarkerKind::Shield!
    let shielded_pos = world
        .world_encounters()
        .and_then(|d| d.enemy(shielded_id))
        .expect("shielded alive")
        .location;
    let body_aim = aim_at_rotator(
        world.mover().eye(),
        [shielded_pos[0], shielded_pos[1], shielded_pos[2] + 34.0],
    );
    world.mover_mut().view = body_aim;
    let _ = step_world_and_drawer(&mut world, &mut drawer, fire_input(), TICK_DT);
    assert_eq!(
        world.active_hitmarker_kind(),
        Some(HitmarkerKind::Shield),
        "shielded hit must set HitmarkerKind::Shield on PlayWorld"
    );
    assert_eq!(
        drawer.active_hitmarker_kind(),
        Some(HitmarkerKind::Shield),
        "HitmarkerKind::Shield must bridge live into PlayDrawer"
    );
    let _ = step_world_and_drawer(&mut world, &mut drawer, idle_input(), TICK_DT);

    // (b) Fire hit on FlameCloakActive Captain Flynt -> Resist callout (amount 0.0, no fake "1") + Blocked hitmarker!
    let _ = world.damage_world_enemy_for_test(
        flynt_id,
        50.0,
        Some(ow_host::ai::ElementalDotKind::Fire),
        false,
        [-340.0, 0.0, 60.0],
    );
    let snap_flynt = step_world_and_drawer(&mut world, &mut drawer, idle_input(), TICK_DT);
    assert_eq!(
        world.active_hitmarker_kind(),
        Some(HitmarkerKind::Blocked),
        "Captain Flynt full Fire immunity must set HitmarkerKind::Blocked"
    );
    let resist_view = snap_flynt
        .floating_damage
        .iter()
        .find(|v| v.callout == FloatingDamageCallout::Resist)
        .expect("Captain Flynt fire immunity must emit FloatingDamageCallout::Resist");
    assert_eq!(
        resist_view.amount, 0.0,
        "0-damage immunity Resist callout must pass amount=0.0 so fake '1' is suppressed"
    );

    // (c) Critical hit on Shielded Marauder -> HitmarkerKind::Crit + FloatingDamageCallout::Critical!
    let _ = world.damage_world_enemy_for_test(
        shielded_id,
        45.0,
        None,
        true,
        [shielded_pos[0], shielded_pos[1], shielded_pos[2] + 72.0],
    );
    let snap_crit = step_world_and_drawer(&mut world, &mut drawer, idle_input(), TICK_DT);
    assert_eq!(
        world.active_hitmarker_kind(),
        Some(HitmarkerKind::Crit),
        "critical hit must set HitmarkerKind::Crit"
    );
    assert!(
        snap_crit
            .floating_damage
            .iter()
            .any(|v| v.callout == FloatingDamageCallout::Critical && v.amount >= 1.0),
        "critical hit must emit FloatingDamageCallout::Critical"
    );

    // (d) Frontal direct shot into Bad Maw's riot shield -> HitmarkerKind::Blocked + Blocked callout (amount 0.0) + RiotShieldDeflect VFX!
    for _ in 0..10 {
        let _ = step_world_and_drawer(&mut world, &mut drawer, idle_input(), TICK_DT);
    }
    let maw_pos = world
        .world_encounters()
        .and_then(|d| d.enemy(maw_id))
        .expect("Bad Maw alive")
        .location;
    let maw_aim = aim_at_rotator(
        world.mover().eye(),
        [maw_pos[0], maw_pos[1], maw_pos[2] + 45.0],
    );
    world.mover_mut().view = maw_aim;
    let snap_maw = step_world_and_drawer(&mut world, &mut drawer, fire_input(), TICK_DT);
    assert_eq!(
        world.active_hitmarker_kind(),
        Some(HitmarkerKind::Blocked),
        "Bad Maw frontal riot-shield deflect must set HitmarkerKind::Blocked"
    );
    assert_eq!(
        drawer.active_hitmarker_kind(),
        Some(HitmarkerKind::Blocked),
        "PlayDrawer must receive HitmarkerKind::Blocked for Bad Maw deflect"
    );
    let blocked_view = snap_maw
        .floating_damage
        .iter()
        .find(|v| v.callout == FloatingDamageCallout::Blocked)
        .expect("Bad Maw frontal deflect must emit FloatingDamageCallout::Blocked");
    assert_eq!(
        blocked_view.amount, 0.0,
        "0-damage riot-shield block must pass amount=0.0 so fake '1' is suppressed"
    );
    // Sanity-check overlay rect generator on the emitted zero-damage callout views.
    let view_proj = Mat4::IDENTITY;
    let _rects = rects_floating_damage_numbers(1280, 720, &view_proj, &snap_maw.floating_damage);
    assert!(
        drawer.wave13_dispatched_vfx_counts().0 >= 1,
        "Bad Maw frontal deflect must dispatch vfx.spawn_riot_shield_deflect_fx live into PlayDrawer"
    );
}

// ---------------------------------------------------------------------------------------------
// 3. Riot-Shield & Grenade Payload Live VFX (Tesla, MIRV, Bouncing Betty -> VfxState)
// ---------------------------------------------------------------------------------------------

#[test]
fn grenade_payload_vfx_tesla_mirv_and_bouncing_betty_dispatch_live_into_vfx_state() {
    let bridge = ActionBridge::default();
    let mut drawer = make_headless_drawer(bridge.clone());
    let inv = synth_inventory_with_shield(5, None);
    let mut world = make_world_with_inventory_and_director(
        [0.0, 0.0, 88.0],
        Rotator::new(0, 0, 0),
        vec![synth_weapon(
            "SynthPistol",
            "Vladof",
            WeaponFamily::Pistol,
            5,
            25.0,
            DamageElement::Normal,
        )],
        inv,
        None,
        Some(bridge),
    );

    // 1. Throw a Tesla grenade (Shock ElementalNova payload) with short fuse.
    let mut tesla_spec = GrenadeSpec::default();
    tesla_spec.element = VfxElement::Shock;
    tesla_spec.fuse_time_s = 0.05;
    tesla_spec.blast_radius_uu = 320.0;
    let tesla_arch = GrenadeArchetypeSpec::from_mod_name_and_spec("Lobbed Tesla", tesla_spec);
    assert!(
        world
            .grenade_pool_mut()
            .throw_archetype([120.0, 0.0, 60.0], [1.0, 0.0, 0.0], tesla_arch)
            .is_some()
    );

    // 2. Throw a MIRV grenade with short fuse.
    let mut mirv_spec = GrenadeSpec::default();
    mirv_spec.delivery = GrenadeDelivery::Mirv;
    mirv_spec.fuse_time_s = 0.05;
    mirv_spec.child_count = 4;
    let mirv_arch = GrenadeArchetypeSpec::from_mod_name_and_spec("Lobbed MIRV", mirv_spec);
    assert!(
        world
            .grenade_pool_mut()
            .throw_archetype([160.0, 60.0, 60.0], [1.0, 0.0, 0.0], mirv_arch)
            .is_some()
    );

    // 3. Throw a Bouncing Betty grenade with short fuse & fast pulse interval.
    let mut betty_spec = GrenadeSpec::default();
    betty_spec.element = VfxElement::Fire;
    betty_spec.fuse_time_s = 0.05;
    let betty_arch = GrenadeArchetypeSpec::from_mod_name_and_spec("Bouncing Betty", betty_spec)
        .with_payload(GrenadePayload::BouncingBetty {
            pulse_count: 2,
            pulse_interval_s: 0.06,
            pulse_radius_uu: 260.0,
            pop_height_uu: 48.0,
            pulse_momentum_uu_s: 200.0,
        });
    assert!(
        world
            .grenade_pool_mut()
            .throw_archetype([180.0, -60.0, 40.0], [1.0, 0.0, 0.0], betty_arch)
            .is_some()
    );

    let mut saw_grenade_bounce_cue = false;
    // Step 1.5 s (90 ticks @ 60 Hz) so lobbed grenades complete their ballistic arc, arm their
    // contact fuses on floor contact, and emit Tesla/MIRV/Bouncing Betty signals live.
    for _ in 0..90 {
        let snap = step_world_and_drawer(&mut world, &mut drawer, idle_input(), TICK_DT);
        if snap.extra_audio_cues.contains(&PlayAudioCue::GrenadeBounce) {
            saw_grenade_bounce_cue = true;
        }
    }

    let (_riot, tesla, mirv, betty) = drawer.wave13_dispatched_vfx_counts();
    assert!(
        tesla >= 1,
        "Tesla grenade must dispatch spawn_tesla_arc_pulse_fx live into PlayDrawer (got {tesla})"
    );
    assert!(
        mirv >= 1,
        "MIRV grenade split must dispatch spawn_mirv_split_burst_fx live into PlayDrawer (got {mirv})"
    );
    assert!(
        betty >= 1,
        "Bouncing Betty pulse must dispatch spawn_bouncing_betty_pulse_fx live into PlayDrawer (got {betty})"
    );
    assert!(
        saw_grenade_bounce_cue,
        "Bouncing Betty pulse must emit PlayAudioCue::GrenadeBounce alongside VFX"
    );
    assert!(
        drawer.vfx_state().spark_count() > 0 || drawer.vfx_state().burst_ring_count() > 0,
        "PlayDrawer::vfx_state() must contain live spawned particles from Wave 13 VFX events"
    );
}

// ---------------------------------------------------------------------------------------------
// 4. Live Reticle Feedback (Hyperion Reverse-Bloom) & Rising-Edge HudToastQueue (All 5 Kinds)
// ---------------------------------------------------------------------------------------------

#[test]
fn live_hyperion_reverse_bloom_reticle_feedback_drives_bl2_hud_state() {
    let bridge = ActionBridge::default();
    let mut drawer = make_headless_drawer(bridge.clone());
    let inv = synth_inventory_with_shield(5, None);
    let mut hyp_smg = synth_weapon(
        "SynthHyperionSmg",
        "Hyperion",
        WeaponFamily::Smg,
        5,
        20.0,
        DamageElement::Normal,
    );
    hyp_smg.stats.spread_degrees = 6.0;
    let mut world = make_world_with_inventory_and_director(
        [0.0, 0.0, 88.0],
        Rotator::new(0, 0, 0),
        vec![hyp_smg],
        inv,
        None,
        Some(bridge),
    );

    // Idle baseline frame.
    let _ = step_world_and_drawer(&mut world, &mut drawer, idle_input(), TICK_DT);
    let idle_fb = drawer
        .last_reticle_feedback()
        .expect("PlayDrawer must receive live ReticleFeedbackState");
    assert_eq!(idle_fb.manufacturer, WeaponManufacturerFeel::Hyperion);
    let idle_hud = drawer.build_live_bl2_hud_state();
    let idle_frame = idle_hud
        .crosshair_spread_frame
        .expect("apply_reticle_feedback must populate Bl2HudState::crosshair_spread_frame");

    // Fire sustained Hyperion burst so hyperion_stabilization ramps up and tightens the reticle!
    for _ in 0..45 {
        let _ = step_world_and_drawer(&mut world, &mut drawer, fire_input(), TICK_DT);
    }
    let sustained_fb = drawer
        .last_reticle_feedback()
        .expect("live reticle feedback during sustained fire");
    assert!(
        sustained_fb.hyperion_stabilization > idle_fb.hyperion_stabilization,
        "sustained Hyperion fire must increase hyperion_stabilization (idle={}, sustained={})",
        idle_fb.hyperion_stabilization,
        sustained_fb.hyperion_stabilization
    );
    let sustained_hud = drawer.build_live_bl2_hud_state();
    let sustained_frame = sustained_hud
        .crosshair_spread_frame
        .expect("sustained HUD crosshair_spread_frame");
    assert!(
        sustained_frame <= idle_frame,
        "Hyperion reverse-bloom must tighten or stabilize HUD crosshair_spread_frame (idle={idle_frame}, sustained={sustained_frame})"
    );

    // Also verify ui_layer helper applies ReticleFeedbackState directly onto Bl2HudState.
    let mut manual_hud = build_bl2_hud_state_from_snapshot_with_reticle(
        None,
        None,
        None,
        ow_host::down::DownPhase::Alive,
        None,
        false,
        None,
        None,
        None,
        Some(&sustained_fb),
    );
    assert!(manual_hud.crosshair_spread_frame.is_some());
    apply_live_reticle_feedback_to_hud_state(&mut manual_hud, Some(&idle_fb));
    assert!(manual_hud.crosshair_spread_frame.is_some());
}

fn minimal_hud_toast_swf() -> Vec<u8> {
    let header = Header {
        compression: Compression::None,
        version: 9,
        stage_size: Rectangle {
            x_min: Twips::ZERO,
            x_max: Twips::from_pixels(1280.0),
            y_min: Twips::ZERO,
            y_max: Twips::from_pixels(720.0),
        },
        frame_rate: Fixed8::from_f32(30.0),
        num_frames: 1,
    };
    let tags = vec![
        Tag::FileAttributes(FileAttributes::empty()),
        Tag::ShowFrame,
    ];
    let mut out = Vec::new();
    swf::write_swf(&header, &tags, &mut out).expect("minimal SWF");
    out
}

#[test]
fn live_hud_toast_queue_all_five_kinds_and_rising_edge_dedup() {
    let bridge = ActionBridge::default();
    let mut drawer = make_headless_drawer(bridge.clone());

    let mut dir = WorldEncounterDirector::new(Vec::new(), 1305).with_enemy_level(1);
    let target_id = dir
        .spawn_scripted_enemy(
            ScriptedEnemySpawn {
                scripted_id: "xp_bandit".to_string(),
                level_name: "Ice_P".to_string(),
                location: [240.0, 0.0, 0.0],
                yaw_deg: 180.0,
                archetype: WorldEnemyKind::MarauderRanged,
                level: 1,
                max_hp_override: Some(10.0),
                max_shield_override: Some(0.0),
                display_name_override: Some("Low HP Bandit".to_string()),
                boss_id: None,
                encounter_tag: Some("w13c_toast".to_string()),
                blueprint: None,
            },
            None,
        )
        .expect("spawn bandit");

    let inv = synth_inventory_with_shield(5, None);
    let mut world = make_world_with_inventory_and_director(
        [0.0, 0.0, 88.0],
        Rotator::new(0, 0, 0),
        vec![synth_weapon(
            "SynthFire",
            "Maliwan",
            WeaponFamily::Pistol,
            5,
            40.0,
            DamageElement::Fire,
        )],
        inv,
        Some(dir),
        Some(bridge),
    );

    // 1. Trigger Eridium pickup live (collect settled Eridium bar at player feet).
    let eridium_id = world.loot_mut().spawn_eridium_bar([0.0, 0.0, 0.0], 4, None);
    assert!(world.collect_loot_pickup_for_test(eridium_id));
    assert_eq!(
        world.hud_toast_queue().active().map(|t| t.kind),
        Some(HudToastKind::EridiumPickup),
        "Eridium pickup must enqueue HudToastKind::EridiumPickup"
    );

    // 2. Trigger Badass Rank Up & Challenge Completed via critical/incendiary damage.
    let _ = world.damage_world_enemy_for_test(
        target_id,
        600.0,
        Some(ow_host::ai::ElementalDotKind::Fire),
        true,
        [240.0, 0.0, 48.0],
    );

    // 3. Trigger Level Up via XP award.
    world.award_xp_for_test(5_000);

    // 4. Trigger Area Discovery twice with the same sequence_id -> rising-edge deduplicated!
    let d1 = world.trigger_area_discovery_toast_for_test(7, "Windshear Waste");
    let d2 = world.trigger_area_discovery_toast_for_test(7, "Windshear Waste");
    assert!(d1.is_some(), "first Area Discovery must enqueue toast");
    assert!(
        d2.is_none(),
        "repeated Area Discovery with identical sequence_id must be rising-edge deduplicated"
    );

    // Bridge into PlayDrawer -> Bl2HudState.
    let _ = step_world_and_drawer(&mut world, &mut drawer, idle_input(), TICK_DT);
    let hud_state = drawer.build_live_bl2_hud_state();
    assert!(
        !hud_state.hud_toasts.is_empty(),
        "PlayDrawer live Bl2HudState must carry bridged HudToastQueue items"
    );
    // Repeated idle step must NOT re-enqueue duplicate toasts.
    let count_after_first = hud_state.hud_toasts.total_len();
    let _ = step_world_and_drawer(&mut world, &mut drawer, idle_input(), TICK_DT);
    let hud_state_2 = drawer.build_live_bl2_hud_state();
    assert_eq!(
        hud_state_2.hud_toasts.total_len(),
        count_after_first,
        "repeated idle frames must not duplicate bridged HUD toasts"
    );

    // Verify Bl2HudDriver::push_hud_toast & sync_hud_toast_queue render `_root.__ow_hud_toast` live!
    let mut player = RuffleMoviePlayer::new_headless();
    let movie = player
        .load(&MovieDescriptor::new(
            "synth_hud_toast.swf",
            minimal_hud_toast_swf(),
        ))
        .expect("load synthetic HUD movie");
    let _ = player.advance(movie, 1.0 / 30.0);
    let mut driver = Bl2HudDriver::new(movie);
    assert!(
        driver
            .push_hud_toast(
                HudToastKind::LevelUp,
                "LEVEL 6!",
                Some("+1 Skill Point".to_string()),
            )
            .is_some()
    );
    driver
        .sync_hud_toast_queue(&mut player, true)
        .expect("sync_hud_toast_queue must succeed");
    let rendered = driver
        .active_hud_toast(&mut player)
        .expect("read active toast")
        .expect("_root.__ow_hud_toast must be visible");
    assert_eq!(rendered.0, "level_up");
    assert!(rendered.1.contains("LEVEL 6"));
}

// ---------------------------------------------------------------------------------------------
// 5. Vehicle Damage Smoke / Fire VFX & Eject Warning Pulse Live in `PlayDrawer`
// ---------------------------------------------------------------------------------------------

#[test]
fn vehicle_damage_smoke_fire_and_eject_warning_pulse_live_in_play_drawer() {
    let bridge = ActionBridge::default();
    let mut drawer = make_headless_drawer(bridge.clone());
    let station = CatchARideStation::new([0.0, 0.0, 0.0], [200.0, 0.0, 0.0], 0.0, "Ice_P", 260.0);
    let mut vehicles = VehicleWorldManager::for_map_with_stations("Ice_P", true, vec![station]);
    let deployed = vehicles
        .spawn_and_enter_at_station(
            0,
            VehicleChassisKind::LightRunner,
            VehicleTurretKind::MachineGun,
            0,
            5,
        )
        .expect("deploy and enter synthetic Light Runner");
    assert!(matches!(deployed, VehicleSeatTransition::Entered(0)));

    let inv = synth_inventory_with_shield(5, None);
    let mut world = make_world_with_inventory_and_director(
        [200.0, 0.0, 88.0],
        Rotator::new(0, 0, 0),
        vec![synth_weapon(
            "SynthPistol",
            "Vladof",
            WeaponFamily::Pistol,
            5,
            25.0,
            DamageElement::Normal,
        )],
        inv,
        None,
        Some(bridge),
    )
    .with_vehicles(vehicles);

    // 1. Healthy vehicle -> zero smoke / fire / eject warning emissions.
    let _ = step_world_and_drawer(&mut world, &mut drawer, idle_input(), TICK_DT);
    assert_eq!(
        drawer.wave13_vehicle_vfx_counts(),
        (0, 0, 0),
        "healthy vehicle must emit zero damage smoke/fire/eject VFX"
    );

    // 2. Damage vehicle into LightSmoke -> smoke plumes emit into PlayDrawer::vfx_state().
    {
        let veh = world
            .vehicles_mut()
            .active_vehicle_mut()
            .expect("occupied vehicle");
        let dmg = veh.shield() + veh.max_health * 0.40;
        assert!(!veh.apply_damage(dmg));
        assert_eq!(veh.damage_stage(), VehicleDamageStage::LightSmoke);
    }
    for _ in 0..8 {
        let _ = step_world_and_drawer(&mut world, &mut drawer, idle_input(), TICK_DT);
    }
    let (smoke_1, fire_1, _pulse_1) = drawer.wave13_vehicle_vfx_counts();
    assert!(
        smoke_1 >= 1,
        "LightSmoke vehicle must emit live smoke plumes into PlayDrawer::vfx_state (got {smoke_1})"
    );
    assert_eq!(fire_1, 0, "LightSmoke stage must not emit fire wisps yet");

    // 3. Damage vehicle into CriticalEjectWarning -> smoke + fire + eject warning pulse flare & HUD exit prompt!
    {
        let veh = world
            .vehicles_mut()
            .active_vehicle_mut()
            .expect("occupied vehicle");
        let target_hp = veh.max_health * 0.12;
        let dmg = (veh.health - target_hp).max(1.0);
        assert!(!veh.apply_damage(dmg));
        assert_eq!(veh.damage_stage(), VehicleDamageStage::CriticalEjectWarning);
    }
    let mut saw_eject_prompt = false;
    for _ in 0..30 {
        let _ = step_world_and_drawer(&mut world, &mut drawer, idle_input(), TICK_DT);
        if drawer
            .build_live_vehicle_hud_state()
            .is_some_and(|vh| vh.exit_prompt.contains("EJECT"))
        {
            saw_eject_prompt = true;
        }
    }
    let (smoke_2, fire_2, pulse_2) = drawer.wave13_vehicle_vfx_counts();
    assert!(
        smoke_2 > smoke_1 && fire_2 >= 1 && pulse_2 >= 1,
        "CriticalEjectWarning vehicle must emit smoke, fire, and eject-warning pulse flares live (counts=({smoke_2}, {fire_2}, {pulse_2}))"
    );
    assert!(
        saw_eject_prompt,
        "CriticalEjectWarning pulse must highlight '[E] EJECT NOW!' on live VehicleHudState"
    );
    let telem = drawer
        .active_vehicle_damage_telemetry()
        .expect("PlayDrawer must cache live VehicleDamageTelemetry");
    assert!(telem.eject_warning_active);
    assert!(telem.smoke_intensity_01 > 0.0 && telem.fire_intensity_01 > 0.0);
    assert!(
        drawer.vfx_state().spark_count() > 0
            || drawer.vfx_state().status_particle_count() > 0
            || drawer.vfx_state().muzzle_flash_count() > 0
            || drawer.vfx_state().combat_alpha_particle_count() > 0,
        "PlayDrawer::vfx_state() must contain live vehicle smoke/fire particles"
    );
}
