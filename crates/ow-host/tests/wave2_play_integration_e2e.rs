//! Wave 2 Live PlayWorld / PlayDrawer / Combat Integration E2E Verification Suite:
//! Exercises all 4 Wave 2 live-wiring pillars end-to-end across `PlayWorld`, `play/combat.rs`,
//! and `PlayDrawer` using 100% synthetic fixtures (`AGENTS.md` rule 9; all unverified host
//! runtime tunings remain labeled `UNVERIFIED`):
//! 1. 4-map music & weather switch (`Glacial_P` -> `SouthernShelf_P` -> `Ice_P` -> `Sanctuary_P`)
//!    + preserved `reset_actor_visibility: true` across `world_frame.halted`
//! 2. Boom's Big Bertha cannon shells, Bewm's Bonus Package MIRV grenades, Captain Flynt's
//!    `FlameCloakActive` fire immunity & incendiary DoT aura, Maya Lv 5 `activate_phaselock_detailed`
//!    (boss instant blast, whiff ~3s refund, smooth hover lift via `evaluate_phaselock_orb_position`),
//!    and manufacturer gun feel (`apply_manufacturer_feel_profile`, `MuzzleKickSpring`,
//!    `FiringGlowImpulse::for_manufacturer`, `evaluate_reload_phase_pose`, `evaluate_ads_viewmodel_lerp`)
//! 3. Captain Flynt's `WillowElevator_1` vertical rider carry (`doors.step_with_rider_carry`),
//!    `Ice_P` Catch-A-Ride Power Core lock/unlock + Outrunner turbo-boost chase FOV kick,
//!    and Vendor Refill All Ammo (`confirm_refill_all_ammo`)
//! 4. Live `Bl2HudState::with_vehicle(...)` Outrunner HUD, `action_skill_hud_cue`,
//!    `MissionTurnInBanner`, `VendorAmmoRefillCue`, `format_unspent_points_badge`,
//!    `resolve_compare_equipped_cell_index`, and Favorite-star drop guard (`format_drop_feedback`).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use ow_assets::scene::ExportKey;
use ow_core::units::Rotator;
use ow_host::ai::{
    FirstHourEnemySubtype, WorldEncounterDirector, WorldEnemyKind, WorldEnemySpawnPoint,
};
use ow_host::ambient_vfx::{
    AmbientVfxState, AmbientWeatherPreset, load_cooked_map_weather_textures,
};
use ow_host::anim::pawns::WorldPawnSnapshot;
use ow_host::audio::cues::PlayAudioBridge;
use ow_host::doors::{Door, DoorsState};
use ow_host::down::{DownConfig, DownConstraints, DownPhase};
use ow_host::hud_movie::VehicleSeatKind;
use ow_host::inventory::{GearItem, GearSlotKind, GearStatRow, InventoryPanelFocus};
use ow_host::loadout::{GestaltParts, LoadoutSlot, PlayLoadout, WeaponFamily};
use ow_host::movement::collide::CollisionWorld;
use ow_host::movement::geom::V3;
use ow_host::movement::{Brush, MovementParams, Mover};
use ow_host::play::world_sync::{GameplayStep, GameplayStepReply, GameplayStepRequest};
use ow_host::play::{
    ActionBridge, PlayDrawReport, PlayDrawer, PlayStats, PlayWorld, has_pending_visibility_reset,
    synthetic_halted_world_frame,
};
use ow_host::render::Drawer as _;
use ow_host::sanctuary_slice::{SanctuaryFireMissionStage, SanctuaryFireMissionState};
use ow_host::sim::{
    HostCommand, HudSnapshot, PlayActions, PlayInput, Simulation as _, UiSnapshot,
};
use ow_host::skill_effects::{
    PHASELOCK_WHIFF_COOLDOWN_SEC, PhaselockActivationOutcome,
};
use ow_host::vehicles::{VehicleChassisKind, VehicleInstance, VehicleTurretKind};
use ow_host::vendors::{
    VendorCurrency, VendorItemKind, VendorMachine, VendorStockItem, VendorsState,
};
use ow_host::viewmodel::ReloadAnimPhase;
use ow_host::weapon::{WeaponManufacturerFeel, WeaponStats};
use ow_host::weapon_firing_data::{DamageElement, WeaponFireKind};
use ow_host::world::WorldFrame;
use ow_mission::vendors::ShopKind;

const FRAME_60: Duration = Duration::from_micros(16_667);

fn box_brush(lo: V3, hi: V3, source: u32) -> Brush {
    let pts: Vec<V3> = (0..8)
        .map(|i| {
            [
                if i & 1 == 0 { lo[0] } else { hi[0] },
                if i & 2 == 0 { lo[1] } else { hi[1] },
                if i & 4 == 0 { lo[2] } else { hi[2] },
            ]
        })
        .collect();
    Brush::from_hull(&pts, &[], source).expect("valid synthetic box brush")
}

fn flat_floor_world() -> CollisionWorld {
    CollisionWorld::new(vec![box_brush(
        [-20_000.0, -20_000.0, -200.0],
        [20_000.0, 20_000.0, 0.0],
        0,
    )])
}

fn standing_mover(x: f64, y: f64) -> Mover {
    let params = MovementParams::maya();
    let z = params.shape.half_height() + 2.0;
    let mut mover = Mover::spawn(params, [x, y, z], Rotator::new(0, 0, 0));
    mover.velocity = [0.0; 3];
    mover
}

fn synthetic_weapon_slot(
    title: &str,
    manufacturer: &str,
    family: WeaponFamily,
    element: DamageElement,
    damage: f64,
) -> LoadoutSlot {
    let mut stats = WeaponStats::new(damage, 0.16, Some(1.0), Some(6000.0));
    stats.clip_size = Some(16);
    stats.initial_clip = Some(16);
    stats.reload_time = Some(1.4);
    stats.spread_degrees = 1.2;
    stats.firing_profile.fire_kind = WeaponFireKind::InstantHit;
    stats.firing_profile.element = element;
    LoadoutSlot::new(
        title,
        manufacturer,
        family,
        "Uncommon",
        5,
        stats,
        GestaltParts::default(),
    )
}

struct HaltingReplyBackend {
    replies: VecDeque<GameplayStepReply>,
    ticks: u64,
}

impl HaltingReplyBackend {
    fn new(replies: Vec<GameplayStepReply>) -> Self {
        Self {
            replies: replies.into(),
            ticks: 0,
        }
    }
}

impl GameplayStep for HaltingReplyBackend {
    fn step_gameplay(&mut self, _req: &GameplayStepRequest) -> GameplayStepReply {
        self.ticks += 1;
        let mut rep = self.replies.pop_front().unwrap_or_default();
        rep.world_frame.ticks = self.ticks;
        rep
    }

    fn initial_frame(&self) -> WorldFrame {
        WorldFrame::default()
    }

    fn initial_pawn_snapshots(&self) -> Vec<WorldPawnSnapshot> {
        Vec::new()
    }

    fn initial_down_constraints(&self) -> DownConstraints {
        DownConstraints::for_phase(DownPhase::Alive, &DownConfig::default(), false)
    }

    fn initial_hud(&self) -> HudSnapshot {
        HudSnapshot::default()
    }

    fn initial_ui(&self) -> Option<UiSnapshot> {
        None
    }

    fn initial_kismet_active(&self) -> bool {
        true
    }
}

// ====================================================================================================
// PILLAR 1: 4-Map Music/Weather Switch + Preserved `reset_actor_visibility` Across `world_frame.halted`
// ====================================================================================================

#[test]
fn pillar1_four_map_music_weather_switch_and_halted_visibility_reset_preserved() {
    let report = Rc::new(RefCell::new(PlayDrawReport::default()));
    let audio = PlayAudioBridge::new_headless(None, 48_000, "Glacial_P");
    let mut drawer = PlayDrawer::new_headless(report)
        .with_map_name("Glacial_P")
        .with_ambient_vfx(AmbientVfxState::arctic_blizzard(1.0))
        .with_audio(audio);

    // 1a. Switch cleanly across all 4 first-hour maps without overlapping music beds;
    //     Glacial_P / SouthernShelf_P / Ice_P stay ArcticBlizzard, Sanctuary_P clears to SunlitDust!
    let expected = [
        ("Glacial_P", AmbientWeatherPreset::ArcticBlizzard, "Glacial"),
        ("SouthernShelf_P", AmbientWeatherPreset::ArcticBlizzard, "Southern_Shelf"),
        ("Ice_P", AmbientWeatherPreset::ArcticBlizzard, "Ak_Play_Music_Act1_Ice"),
        ("Sanctuary_P", AmbientWeatherPreset::SunlitDust, "Sanctuary"),
    ];
    for (map, want_preset, expected_token) in expected {
        let _ = drawer.switch_map_audio(map);
        let ambient = drawer.ambient_vfx().expect("ambient vfx attached");
        assert_eq!(
            ambient.weather_preset(),
            want_preset,
            "weather preset mismatch after switching to {map}"
        );
        let audio_ref = drawer.audio().expect("audio attached");
        let ms = audio_ref.engine().music_state();
        assert_eq!(ms.combat_blend(), 0.0, "map switch must reset combat music blend on {map}");
        let amb_ev = ms.ambient_event().unwrap_or("");
        assert!(
            amb_ev.to_ascii_lowercase().contains(&expected_token.to_ascii_lowercase()),
            "expected ambient music event containing '{expected_token}' on {map}, got '{amb_ev}'"
        );
    }

    // 1b. Non-arctic Sanctuary_P returns 0 snow textures cleanly via load_cooked_map_weather_textures.
    let missing_dir = PathBuf::from("nonexistent_synth_cooked_dir");
    assert_eq!(
        load_cooked_map_weather_textures(&missing_dir, "Sanctuary_P").loaded_count(),
        0
    );

    // 1c. Helium A2-1 polish fix: queued `reset_actor_visibility: true` MUST survive a subsequent
    //     `world_frame.halted` tick before `PlayDrawer` drains `ActionBridge`!
    let mut tick1_vis = GameplayStepReply::default();
    tick1_vis
        .visibility_overrides
        .push(("TheWorld.PersistentLevel.InterpActor_30".into(), true));
    let mut tick2_halt = GameplayStepReply::default();
    tick2_halt.world_frame = synthetic_halted_world_frame(2, "synthetic VM halt");

    let bridge = ActionBridge::default();
    let mut sim = PlayWorld::new(
        flat_floor_world(),
        standing_mover(0.0, 0.0),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Glacial_P")
    .with_action_bridge(bridge.clone())
    .with_gameplay_world(Box::new(HaltingReplyBackend::new(vec![
        tick1_vis, tick2_halt,
    ])));
    let mut vis_drawer = PlayDrawer::new_headless(Rc::new(RefCell::new(PlayDrawReport::default())))
        .with_action_bridge(bridge.clone());

    // Step 1 applies visibility override and drawer records it.
    let s1 = sim.step(&[], FRAME_60).expect("step 1");
    vis_drawer.snapshot(&s1);
    assert!(!has_pending_visibility_reset(&bridge));

    // Queue map reload reset (`reset_actor_visibility: true`), then hit `world_frame.halted`
    // BEFORE `vis_drawer` gets a chance to drain `ActionBridge`!
    sim.reset_kismet_dynamic_actor_state();
    assert!(
        has_pending_visibility_reset(&bridge),
        "reset_kismet_dynamic_actor_state must queue reset_actor_visibility"
    );
    let s2 = sim.step(&[], FRAME_60).expect("step 2 halted");
    assert!(
        has_pending_visibility_reset(&bridge),
        "queued reset_actor_visibility: true MUST survive world_frame.halted before PlayDrawer drains it"
    );
    vis_drawer.snapshot(&s2);
    assert!(
        !has_pending_visibility_reset(&bridge),
        "PlayDrawer::snapshot must drain the preserved reset_actor_visibility flag"
    );
    assert!(
        !sim.live_planted_shovel_visible(),
        "reset state remains cleared after halt"
    );
}

// ====================================================================================================
// PILLAR 2: Boom & Bewm Cannon/MIRV, Captain Flynt Flame Cloak, Lv 5 Phaselock & Manufacturer Gun Feel
// ====================================================================================================

#[test]
fn pillar2_boom_bewm_cannon_mirv_flynt_fire_immunity_phaselock_and_gun_feel() {
    // --- 2a. Boom's Big Bertha cannon shell & Bewm's Bonus Package MIRV grenade live ---
    let bridge = ActionBridge::default();
    let boom_bewm_director = WorldEncounterDirector::new(
        vec![
            WorldEnemySpawnPoint {
                id: "synth.shelf.boom".to_string(),
                level_name: "SouthernShelf_P".to_string(),
                location: [950.0, 0.0, 82.0],
                yaw_deg: 180.0,
                archetype: WorldEnemyKind::BossBoomBewm,
                is_boss: true,
                den_radius_uu: 120.0,
                max_active: 1,
                respawn_delay_sec: 999.0,
                blueprint: None,
            },
            WorldEnemySpawnPoint {
                id: "synth.shelf.bewm".to_string(),
                level_name: "SouthernShelf_P".to_string(),
                location: [680.0, 120.0, 82.0],
                yaw_deg: 180.0,
                archetype: WorldEnemyKind::BossBoomBewm,
                is_boss: true,
                den_radius_uu: 120.0,
                max_active: 1,
                respawn_delay_sec: 999.0,
                blueprint: None,
            },
        ],
        0xB00B_E111,
    );
    let mut bb_sim = PlayWorld::new(
        flat_floor_world(),
        standing_mover(0.0, 0.0),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_action_bridge(bridge.clone())
    .with_world_encounters(boom_bewm_director);
    let mut bb_drawer =
        PlayDrawer::new_headless(Rc::new(RefCell::new(PlayDrawReport::default())))
            .with_action_bridge(bridge);

    // Step initial spawn, then tag subtypes explicitly to guarantee BoomTurret + BewmGrenadier.
    let _ = bb_sim.step(&[], FRAME_60).expect("seed boom/bewm");
    if let Some(dir) = bb_sim.world_encounters_mut() {
        let ids: Vec<(u64, bool)> = dir
            .enemies()
            .iter()
            .map(|(&id, e)| (id, e.spawn_id.contains("boom")))
            .collect();
        for (id, is_boom) in ids {
            let sub = if is_boom {
                FirstHourEnemySubtype::BoomTurret
            } else {
                FirstHourEnemySubtype::BewmGrenadier
            };
            let _ = dir.set_enemy_subtype(id, sub);
        }
    }

    let mut saw_cannon_shell = false;
    let mut saw_grenade_warning = false;
    let mut sim_cannon_max = 0usize;
    let mut drw_cannon_max = 0usize;
    let mut sim_gren_max = 0usize;
    let mut drw_gren_max = 0usize;
    for _ in 0..240 {
        let snap = bb_sim.step(&[], FRAME_60).expect("boom/bewm tick");
        bb_drawer.snapshot(&snap);
        sim_cannon_max = sim_cannon_max.max(bb_sim.active_cannon_shell_visuals().len());
        drw_cannon_max = drw_cannon_max.max(bb_drawer.pending_cannon_shells().len());
        sim_gren_max = sim_gren_max.max(bb_sim.active_grenade_warning_indicators().len());
        drw_gren_max = drw_gren_max.max(bb_drawer.pending_grenade_warnings().len());
        if !bb_sim.active_cannon_shell_visuals().is_empty()
            && !bb_drawer.pending_cannon_shells().is_empty()
        {
            saw_cannon_shell = true;
        }
        if !bb_sim.active_grenade_warning_indicators().is_empty()
            && !bb_drawer.pending_grenade_warnings().is_empty()
        {
            saw_grenade_warning = true;
        }
        if saw_cannon_shell && saw_grenade_warning {
            break;
        }
    }
    let diag: Vec<String> = bb_sim
        .world_encounters()
        .map(|d| {
            d.enemies()
                .values()
                .map(|e| {
                    format!(
                        "{}(sub={:?},mounted={},state={:?},action={:?},los={})",
                        e.spawn_id,
                        e.subtype,
                        e.boom_turret_mounted,
                        e.state,
                        e.combat_action,
                        e.has_los_to_player
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    assert!(
        saw_cannon_shell,
        "Boom's Big Bertha cannon shell must spawn via ProjectileWorld::spawn_from_enemy_shot and bridge active_cannon_shell_visuals to PlayDrawer (sim_cannon_max={sim_cannon_max}, drw_cannon_max={drw_cannon_max}, sim_gren_max={sim_gren_max}, drw_gren_max={drw_gren_max}, enemies={diag:?})"
    );
    assert!(
        saw_grenade_warning,
        "Bewm's Bonus Package MIRV grenade must spawn via GrenadePool::spawn_from_enemy_shot and bridge active_warning_indicators to PlayDrawer (sim_gren_max={sim_gren_max}, drw_gren_max={drw_gren_max}, enemies={diag:?})"
    );

    // --- 2b. Captain Flynt FlameCloakActive fire immunity & incendiary DoT aura ---
    let flynt_dir = WorldEncounterDirector::new(
        vec![WorldEnemySpawnPoint {
            id: "synth.shelf.flynt".to_string(),
            level_name: "SouthernShelf_P".to_string(),
            location: [180.0, 0.0, 82.0],
            yaw_deg: 180.0,
            archetype: WorldEnemyKind::BossCaptainFlynt,
            is_boss: true,
            den_radius_uu: 80.0,
            max_active: 1,
            respawn_delay_sec: 999.0,
            blueprint: None,
        }],
        0xF1A3_1234,
    );
    let fire_gun = synthetic_weapon_slot(
        "Hellfire Repeater",
        "Maliwan",
        WeaponFamily::Pistol,
        DamageElement::Fire,
        45.0,
    );
    let shock_gun = synthetic_weapon_slot(
        "Spark Repeater",
        "Jakobs",
        WeaponFamily::Pistol,
        DamageElement::Shock,
        45.0,
    );
    let mut flynt_sim = PlayWorld::new(
        flat_floor_world(),
        standing_mover(0.0, 0.0),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_world_encounters(flynt_dir)
    .with_loadout(PlayLoadout::new(vec![fire_gun, shock_gun]));

    let _ = flynt_sim.step(&[], FRAME_60).expect("spawn flynt");
    let flynt_id = *flynt_sim
        .world_encounters()
        .expect("director")
        .enemies()
        .keys()
        .next()
        .expect("flynt spawned");
    assert!(
        flynt_sim
            .world_encounters_mut()
            .is_some_and(|d| d.activate_flynt_flame_cloak(flynt_id)),
        "Captain Flynt must enter FlameCloakActive cleanly"
    );
    let flynt_ehp = |sim: &PlayWorld| {
        let e = sim
            .world_encounters()
            .expect("dir")
            .enemy(flynt_id)
            .expect("flynt");
        e.hp + e.shield
    };
    let ehp_before_fire = flynt_ehp(&flynt_sim);
    let player_shield_before = flynt_sim.host_shield();
    let player_hp_before = flynt_sim.host_health();

    let aim_at_flynt = |sim: &mut PlayWorld| {
        if let Some(target_loc) = sim
            .world_encounters()
            .and_then(|d| d.enemy(flynt_id))
            .map(|e| e.location)
        {
            let eye = sim.mover_mut().eye();
            let dx = target_loc[0] - eye[0];
            let dy = target_loc[1] - eye[1];
            let yaw_rad = ow_core::num::atan2_f64(dy, dx);
            let yaw_u = (yaw_rad * (65536.0 / std::f64::consts::TAU)).round() as i32;
            sim.mover_mut().view = Rotator::new(0, yaw_u, 0);
        }
    };

    // Fire Maliwan incendiary pistol directly at Flynt during FlameCloakActive -> 0 fire damage!
    let mut fire_in = PlayInput::default();
    fire_in.fire = true;
    for _ in 0..40 {
        aim_at_flynt(&mut flynt_sim);
        let _ = flynt_sim
            .step(&[HostCommand::Play(fire_in)], FRAME_60)
            .expect("fire at cloaked flynt");
    }
    let ehp_after_fire = flynt_ehp(&flynt_sim);
    assert!(
        (ehp_after_fire - ehp_before_fire).abs() < 1e-3,
        "Captain Flynt FlameCloakActive must enforce 100% Fire immunity (before={ehp_before_fire}, after={ehp_after_fire})"
    );
    assert!(
        flynt_sim.host_shield() < player_shield_before || flynt_sim.host_health() < player_hp_before,
        "standing inside Captain Flynt's FlameCloakActive aura (<= 260 uu) must damage the player"
    );

    // Switch to slot 2 (Shock pistol, 1-indexed `slot_select = Some(2)`), complete equip, and shoot cloaked Flynt -> non-fire damage lands cleanly!
    let mut swap_act = PlayActions::default();
    swap_act.slot_select = Some(2);
    let _ = flynt_sim
        .step(&[HostCommand::PlayActions(swap_act)], FRAME_60)
        .expect("swap to shock pistol");
    for _ in 0..40 {
        let _ = flynt_sim.step(&[], FRAME_60).expect("complete equip");
    }
    // Pulse trigger on/off to satisfy Jakobs semi-auto trigger cadence (`Gun::apply_manufacturer_feel_profile`).
    let idle_in = PlayInput::default();
    for tick in 0..30 {
        aim_at_flynt(&mut flynt_sim);
        let cmd = if tick % 3 == 0 { fire_in } else { idle_in };
        let _ = flynt_sim
            .step(&[HostCommand::Play(cmd)], FRAME_60)
            .expect("shoot shock at flynt");
    }
    let ehp_after_shock = flynt_ehp(&flynt_sim);
    assert!(
        ehp_after_shock < ehp_after_fire,
        "non-fire shots must damage Captain Flynt during FlameCloakActive (before={ehp_after_fire}, after={ehp_after_shock})"
    );

    // --- 2c. Maya Lv 5 `activate_maya_phaselock_detailed` + `evaluate_phaselock_orb_position` ---
    // Below Lv 5 -> locked (`NotReady`)!
    let mut pl_sim = PlayWorld::new(
        flat_floor_world(),
        standing_mover(0.0, 0.0),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("SouthernShelf_P")
    .with_player_level(4);
    assert_eq!(
        pl_sim.activate_maya_phaselock_detailed(),
        PhaselockActivationOutcome::NotReady,
        "Maya Phaselock must stay locked below MAYA_ACTION_SKILL_UNLOCK_LEVEL (Lv 5)"
    );
    assert_eq!(pl_sim.active_action_skill_hud_cue().prompt_label, "LOCKED (LV 5)");

    // At Lv 5 with NO enemies -> Whiffed (~3s cooldown refund)!
    let mut pl_whiff = PlayWorld::new(
        flat_floor_world(),
        standing_mover(0.0, 0.0),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("SouthernShelf_P")
    .with_player_level(5);
    match pl_whiff.activate_maya_phaselock_detailed() {
        PhaselockActivationOutcome::Whiffed {
            cooldown_sec,
            refunded_frac,
        } => {
            assert!(
                cooldown_sec <= PHASELOCK_WHIFF_COOLDOWN_SEC + 0.1,
                "whiff cooldown must be ~3s, got {cooldown_sec}"
            );
            assert!(refunded_frac > 0.5, "whiff must refund >50% cooldown, got {refunded_frac}");
        }
        other => panic!("expected Whiffed with no enemies in range, got {other:?}"),
    }

    // At Lv 5 against immune boss Captain Flynt -> BossInstantBlast + immediate boss damage!
    let boss_only_dir = WorldEncounterDirector::new(
        vec![WorldEnemySpawnPoint {
            id: "synth.pl.flynt".to_string(),
            level_name: "SouthernShelf_P".to_string(),
            location: [400.0, 0.0, 82.0],
            yaw_deg: 180.0,
            archetype: WorldEnemyKind::BossCaptainFlynt,
            is_boss: true,
            den_radius_uu: 80.0,
            max_active: 1,
            respawn_delay_sec: 999.0,
            blueprint: None,
        }],
        0x51A1_0001,
    );
    let mut pl_boss = PlayWorld::new(
        flat_floor_world(),
        standing_mover(0.0, 0.0),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_player_level(5)
    .with_world_encounters(boss_only_dir);
    let _ = pl_boss.step(&[], FRAME_60).expect("spawn boss");
    let boss_eid = *pl_boss
        .world_encounters()
        .expect("dir")
        .enemies()
        .keys()
        .next()
        .expect("boss id");
    let boss_hp_before = pl_boss
        .world_encounters()
        .expect("dir")
        .enemy(boss_eid)
        .expect("boss")
        .hp;
    match pl_boss.activate_maya_phaselock_detailed() {
        PhaselockActivationOutcome::BossInstantBlast(plan) => {
            assert!(plan.direct_burst_damage > 0.0);
        }
        other => panic!("expected BossInstantBlast against Captain Flynt, got {other:?}"),
    }
    let boss_hp_after = pl_boss
        .world_encounters()
        .expect("dir")
        .enemy(boss_eid)
        .expect("boss")
        .hp;
    assert!(
        boss_hp_after < boss_hp_before,
        "BossInstantBlast must deal immediate damage to immune boss"
    );

    // At Lv 5 against standard Bandit Marauder -> Lifted + smooth `evaluate_phaselock_orb_position`!
    let lift_dir = WorldEncounterDirector::new(
        vec![WorldEnemySpawnPoint {
            id: "synth.pl.marauder".to_string(),
            level_name: "SouthernShelf_P".to_string(),
            location: [420.0, 0.0, 82.0],
            yaw_deg: 180.0,
            archetype: WorldEnemyKind::MarauderRanged,
            is_boss: false,
            den_radius_uu: 80.0,
            max_active: 1,
            respawn_delay_sec: 999.0,
            blueprint: None,
        }],
        0x51A1_0002,
    );
    let mut pl_lift = PlayWorld::new(
        flat_floor_world(),
        standing_mover(0.0, 0.0),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_player_level(5)
    .with_world_encounters(lift_dir);
    let _ = pl_lift.step(&[], FRAME_60).expect("spawn marauder");
    match pl_lift.activate_maya_phaselock_detailed() {
        PhaselockActivationOutcome::Lifted(plan) => {
            assert!(plan.hold_duration_sec >= 1.0);
        }
        other => panic!("expected Lifted on standard Marauder, got {other:?}"),
    }
    for _ in 0..20 {
        let _ = pl_lift.step(&[], FRAME_60).expect("step phaselock lift");
    }
    let orb_motion = pl_lift
        .last_phaselock_orb_motion()
        .expect("active Phaselock must evaluate orb motion via evaluate_phaselock_orb_position");
    assert!(
        orb_motion.lift_offset_z_uu > 60.0 && orb_motion.rise_progress_0_to_1 > 0.5,
        "Phaselock orb must smoothly lift target into midair, got {orb_motion:?}"
    );

    // --- 2d. Manufacturer Gun Feel + MuzzleKickSpring + FiringGlowImpulse + Reload + ADS Lerp ---
    let maliwan_slot = synthetic_weapon_slot(
        "Corrosive Maliwan",
        "Maliwan",
        WeaponFamily::Pistol,
        DamageElement::Corrosive,
        30.0,
    );
    let tediore_slot = synthetic_weapon_slot(
        "Quick Tediore",
        "Tediore",
        WeaponFamily::Smg,
        DamageElement::Normal,
        24.0,
    );
    let gf_bridge = ActionBridge::default();
    let mut gf_sim = PlayWorld::new(
        flat_floor_world(),
        standing_mover(0.0, 0.0),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_action_bridge(gf_bridge.clone())
    .with_loadout(PlayLoadout::new(vec![maliwan_slot, tediore_slot]));
    let mut gf_drawer =
        PlayDrawer::new_headless(Rc::new(RefCell::new(PlayDrawReport::default())))
            .with_action_bridge(gf_bridge.clone());

    let s_init = gf_sim.step(&[], FRAME_60).expect("init gun feel");
    gf_drawer.snapshot(&s_init);
    assert_eq!(
        gf_sim.active_gun().manufacturer_feel(),
        WeaponManufacturerFeel::Maliwan,
        "PlayWorld must apply Gun::apply_manufacturer_feel_profile on active weapon"
    );

    // Fire Maliwan -> MuzzleKickSpring kicks & PlayDrawer FiringGlowImpulse::for_manufacturer rises!
    let mut fire_cmd = PlayInput::default();
    fire_cmd.fire = true;
    let s_fire = gf_sim
        .step(&[HostCommand::Play(fire_cmd)], FRAME_60)
        .expect("fire maliwan");
    gf_drawer.snapshot(&s_fire);
    let (kick_pos, kick_rot) = gf_sim.last_muzzle_kick_offset();
    assert!(
        kick_pos[0].abs() > 1e-4 || kick_rot[0].abs() > 1e-4,
        "MuzzleKickSpring must produce non-zero kick on shot, got pos={kick_pos:?} rot={kick_rot:?}"
    );
    assert!(
        gf_drawer.firing_glow_impulse().emissive_scale() > 1.30,
        "Maliwan FiringGlowImpulse::for_manufacturer must boost emissive scale on shot, got {}",
        gf_drawer.firing_glow_impulse().emissive_scale()
    );

    // Aim down sights -> evaluate_ads_viewmodel_lerp narrows FOV & damps sway!
    gf_bridge.set_ads_held(true);
    let mut ads_act = PlayActions::default();
    ads_act.ads_held = Some(true);
    for _ in 0..12 {
        let _ = gf_sim
            .step(&[HostCommand::PlayActions(ads_act)], FRAME_60)
            .expect("ads step");
    }
    let ads_sample = gf_sim
        .last_ads_viewmodel_sample()
        .expect("evaluate_ads_viewmodel_lerp sample");
    assert!(ads_sample.smooth_blend > 0.5);
    assert!(ads_sample.effective_fov_deg < 85.0);
    assert!(ads_sample.sway_damp_scale < 0.6);
    gf_bridge.set_ads_held(false);
    let mut ads_rel = PlayActions::default();
    ads_rel.ads_held = Some(false);
    let _ = gf_sim
        .step(&[HostCommand::PlayActions(ads_rel)], FRAME_60)
        .expect("ads release");

    // Switch to Tediore SMG (slot 2 -> 1-indexed `Some(2)`), fire 1 shot, then reload -> evaluate_reload_phase_pose emits TedioreThrowPrep!
    let mut slot2 = PlayActions::default();
    slot2.slot_select = Some(2);
    let _ = gf_sim
        .step(&[HostCommand::PlayActions(slot2)], FRAME_60)
        .expect("swap to tediore");
    let _ = gf_sim
        .step(&[HostCommand::Play(fire_cmd)], FRAME_60)
        .expect("fire tediore");
    let mut reload_act = PlayActions::default();
    reload_act.reload = true;
    let _ = gf_sim
        .step(&[HostCommand::PlayActions(reload_act)], FRAME_60)
        .expect("reload tediore");
    let rel_pose = gf_sim
        .last_reload_phase_pose()
        .expect("evaluate_reload_phase_pose must populate during reload");
    assert_eq!(
        rel_pose.phase,
        ReloadAnimPhase::TedioreThrowPrep,
        "Tediore reload must begin in TedioreThrowPrep phase"
    );
}

// ====================================================================================================
// PILLAR 3: Flynt Elevator Carry, Catch-A-Ride Power Core + Boost FOV Kick & Vendor Refill All
// ====================================================================================================

#[test]
fn pillar3_flynt_elevator_carry_power_core_boost_fov_and_vendor_refill_all() {
    // --- 3a. Captain Flynt's WillowElevator_1 rider carry (`doors.step_with_rider_carry`) ---
    let elev = Door::synthetic_elevator(
        ExportKey { level: 0, export: 1 },
        "TheWorld.PersistentLevel.WillowElevator_1",
        [0.0, 0.0, 0.0],
        [160.0, 160.0,][..].try_into().expect("xy"),
        20.0,
        240.0,
        1.0,
        Some("flynt_elevator".to_string()),
        None,
    );
    let mut doors = DoorsState::from_doors(vec![elev]);
    let _ = doors.set_open_by_tag("flynt_elevator", true);
    // Floor matches the elevator start height (`z = 0.0`), player stands cleanly on top (`feet = 0.0`).
    let mut elev_sim = PlayWorld::new(
        CollisionWorld::new(Vec::new()),
        standing_mover(0.0, 0.0),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("SouthernShelf_P")
    .with_doors(doors);
    // Pin player feet right at deck top (z = 0.0 -> center z = half_height).
    let half_h = elev_sim.mover_mut().params.shape.half_height();
    elev_sim.mover_mut().location = [0.0, 0.0, half_h];
    let z_start = elev_sim.mover_mut().location[2];

    for _ in 0..65 {
        let _ = elev_sim.step(&[], FRAME_60).expect("elevator carry tick");
    }
    let z_end = elev_sim.mover_mut().location[2];
    assert!(
        z_end >= z_start + 220.0,
        "standing on Flynt's WillowElevator_1 must carry player smoothly upward by ~240 uu (start={z_start}, end={z_end})"
    );

    // --- 3b. Ice_P Catch-A-Ride Power Core lock -> unlock -> Outrunner boost FOV kick ---
    let station_mover = standing_mover(320.0, 0.0);
    let mut ice_sim = PlayWorld::new(
        flat_floor_world(),
        station_mover,
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Ice_P");
    ice_sim.lock_catch_a_ride_for_power_core("Power Core Required");

    let s_locked = ice_sim.step(&[], FRAME_60).expect("locked prompt");
    assert!(
        s_locked
            .interact_prompt
            .as_deref()
            .is_some_and(|p| p.to_ascii_uppercase().contains("LOCKED") || p.contains("Power Core")),
        "locked Catch-A-Ride station must surface locked Power Core prompt, got {:?}",
        s_locked.interact_prompt
    );
    // Pressing [E] while locked refuses deployment!
    let _ = ice_sim
        .step(&[HostCommand::PlayActions(PlayActions::new(true, false, false))], FRAME_60)
        .expect("locked interact");
    assert!(
        ice_sim.vehicles().vehicles.is_empty(),
        "locked Catch-A-Ride station must refuse vehicle deploy before Power Core is socketed"
    );

    // Socket Reiss Power Core -> unlocks station -> deploy & enter Outrunner -> turbo boost FOV kicks!
    assert_eq!(ice_sim.socket_catch_a_ride_power_core(), 1);
    let _ = ice_sim
        .step(&[HostCommand::PlayActions(PlayActions::new(true, false, false))], FRAME_60)
        .expect("deploy outrunner");
    assert_eq!(ice_sim.vehicles().vehicles.len(), 1);

    let pad = ice_sim.vehicles().vehicles[0].position;
    ice_sim.mover_mut().location = [pad[0], pad[1], pad[2] + half_h];
    let _ = ice_sim
        .step(&[HostCommand::PlayActions(PlayActions::new(true, false, false))], FRAME_60)
        .expect("enter outrunner");
    assert!(ice_sim.vehicles().is_driving());

    let mut drive_boost = PlayInput::default();
    drive_boost.forward = true;
    drive_boost.fast = true;
    let mut max_boost_fov = 0.0_f32;
    for _ in 0..45 {
        let snap = ice_sim
            .step(&[HostCommand::Play(drive_boost)], FRAME_60)
            .expect("boost drive");
        if let Some(fov) = snap.effective_fov_deg {
            max_boost_fov = max_boost_fov.max(fov);
        }
    }
    assert!(
        max_boost_fov > 92.0,
        "Outrunner turbo boost must kick chase FOV above base 90 deg via VehicleWorldManager::active_chase_fov_deg, got max={max_boost_fov}"
    );

    // --- 3c. Vendor Refill All Ammo (`confirm_refill_all_ammo`) ---
    let ammo_stock = vec![
        VendorStockItem::synthetic(
            "Pistol Ammo",
            "48 Rounds",
            "Common",
            [1.0, 1.0, 1.0],
            5,
            20,
            20,
            VendorCurrency::Credits,
            false,
            true,
            VendorItemKind::Ammo {
                family: WeaponFamily::Pistol,
                amount: 48,
            },
        ),
        VendorStockItem::synthetic(
            "SMG Ammo",
            "60 Rounds",
            "Common",
            [1.0, 1.0, 1.0],
            5,
            25,
            25,
            VendorCurrency::Credits,
            false,
            true,
            VendorItemKind::Ammo {
                family: WeaponFamily::Smg,
                amount: 60,
            },
        ),
    ];
    let ammo_machine = VendorMachine::synthetic(
        "ammo_dump_shelf",
        ShopKind::Items,
        [200.0, 0.0, 82.0],
        ammo_stock,
    );
    let mut vendors = VendorsState::from_machines(vec![ammo_machine], 300.0, 5, Vec::new());
    let _ = vendors.open_index(0);

    let mut vend_sim = PlayWorld::new(
        flat_floor_world(),
        standing_mover(0.0, 0.0),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_vendors(vendors);

    // Regression check: missing grenades + unstocked Assault Rifle + 1 stocked missing Pistol pack ($20)
    // with $25 cash must quote exact $20 & affordable=true (never inflated by grenades/unstocked pools
    // or integer-truncated across multi-pool packs).
    let pistol_cap = vend_sim.ammo_cap(WeaponFamily::Pistol);
    let smg_cap = vend_sim.ammo_cap(WeaponFamily::Smg);
    vend_sim.set_ammo_reserve(WeaponFamily::Pistol, (pistol_cap - 10).max(0));
    vend_sim.set_ammo_reserve(WeaponFamily::Smg, smg_cap);
    vend_sim.set_ammo_reserve(WeaponFamily::AssaultRifle, 0);
    vend_sim.set_player_money(25);
    vend_sim.set_grenade_count(0, 3);
    let one_pool_cue = vend_sim
        .open_vendor_ammo_refill_cue()
        .expect("single-pool ammo refill cue");
    assert_eq!(one_pool_cue.pools_needing_refill, 1);
    assert_eq!(one_pool_cue.estimated_cost, 20);
    assert!(one_pool_cue.affordable);
    assert_eq!(one_pool_cue.label, "[R] Refill All Ammo ($20)");

    // Multi-pool non-divisible total: Pistol ($20) + SMG ($25) = exact $45 (never truncated to $44).
    vend_sim.set_ammo_reserve(WeaponFamily::Smg, (smg_cap - 10).max(0));
    vend_sim.set_player_money(45);
    let two_pool_cue = vend_sim
        .open_vendor_ammo_refill_cue()
        .expect("two-pool exact-total ammo refill cue");
    assert_eq!(two_pool_cue.pools_needing_refill, 2);
    assert_eq!(two_pool_cue.estimated_cost, 45);
    assert!(two_pool_cue.affordable);
    assert_eq!(two_pool_cue.label, "[R] Refill All Ammo ($45)");

    // Now test full multi-pack Refill All Ammo with ample cash.
    vend_sim.set_player_money(1250);
    vend_sim.set_ammo_reserve(WeaponFamily::Pistol, 10);
    vend_sim.set_ammo_reserve(WeaponFamily::Smg, 20);
    let cue_before = vend_sim
        .open_vendor_ammo_refill_cue()
        .expect("ammo refill cue while open");
    assert!(cue_before.pools_needing_refill >= 2);
    assert!(cue_before.total_missing_rounds > 0);
    assert!(cue_before.affordable);

    let outcome = vend_sim
        .trigger_vendor_refill_all_ammo()
        .expect("confirm_refill_all_ammo outcome");
    assert!(outcome.succeeded, "Refill All Ammo must succeed with sufficient funds");
    assert!(
        outcome.toast.contains("REFILLED ALL AMMO"),
        "expected Refill All toast, got {}",
        outcome.toast
    );
    let cue_after = vend_sim
        .open_vendor_ammo_refill_cue()
        .expect("ammo refill cue after top-up");
    assert!(
        cue_after.total_missing_rounds < cue_before.total_missing_rounds,
        "missing rounds must drop after Refill All Ammo"
    );
}

// ====================================================================================================
// PILLAR 4: Live Vehicle HUD, Action Skill HUD Cue, Turn-In Banner, Compare Cell & Favorite Drop Guard
// ====================================================================================================

#[test]
fn pillar4_vehicle_hud_action_skill_cue_turn_in_banner_compare_and_favorite_drop_guard() {
    let bridge = ActionBridge::default();
    let mut sim = PlayWorld::new(
        flat_floor_world(),
        standing_mover(320.0, 0.0),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Ice_P")
    .with_player_level(5)
    .with_action_bridge(bridge.clone());
    let mut drawer = PlayDrawer::new_headless(Rc::new(RefCell::new(PlayDrawReport::default())))
        .with_action_bridge(bridge);

    // 4a. Spawn & enter cooked-calibrated Outrunner, fire turret + boost -> Bl2HudState::with_vehicle populates live!
    sim.vehicles_mut()
        .vehicles
        .push(VehicleInstance::new_cooked_calibrated(
            VehicleChassisKind::LightRunner,
            VehicleTurretKind::MachineGun,
            0,
            5,
            [320.0, 0.0, 84.0],
            0.0,
        ));
    let vpos = sim.vehicles().vehicles[0].position;
    let _ = sim.vehicles_mut().toggle_enter_exit(vpos);
    let mut drive_fire = PlayInput::default();
    drive_fire.forward = true;
    drive_fire.fast = true;
    drive_fire.fire = true;
    let mut snap = sim
        .step(&[HostCommand::Play(drive_fire)], FRAME_60)
        .expect("drive & fire");
    for _ in 0..8 {
        snap = sim
            .step(&[HostCommand::Play(drive_fire)], FRAME_60)
            .expect("drive & fire loop");
    }
    drawer.snapshot(&snap);

    let bl2_hud = drawer.build_live_bl2_hud_state();
    let veh_hud = bl2_hud
        .vehicle
        .as_ref()
        .expect("Bl2HudState::with_vehicle must be populated while driving Outrunner");
    assert!(veh_hud.max_health > 0.0 && veh_hud.health > 0.0);
    assert_eq!(veh_hud.seat, VehicleSeatKind::Driver);
    assert!(veh_hud.turret_heat_frac > 0.0, "firing turret must populate turret heat");
    assert!(!veh_hud.exit_prompt.is_empty());
    assert!(!veh_hud.switch_seat_prompt.is_empty());

    // Action Skill HUD cue at Lv 5 -> "[F] Phaselock" and Unspent Points badge -> "1 UNSPENT POINT"!
    let skill_cue = drawer
        .last_action_skill_hud_cue()
        .expect("action skill hud cue bridged to PlayDrawer");
    assert!(skill_cue.unlocked && skill_cue.ready);
    assert_eq!(skill_cue.prompt_label, "[F] Phaselock");
    assert_eq!(drawer.last_unspent_points_badge(), Some("1 UNSPENT POINT"));

    // Exit vehicle -> Bl2HudState::vehicle clears cleanly to None!
    let _ = sim.vehicles_mut().toggle_enter_exit([0.0; 3]);
    let snap_foot = sim.step(&[], FRAME_60).expect("on foot");
    drawer.snapshot(&snap_foot);
    assert!(
        drawer.build_live_bl2_hud_state().vehicle.is_none(),
        "exiting vehicle must clear Bl2HudState::vehicle"
    );

    // 4b. MissionTurnInBanner when Sanctuary mission reaches TurnIn status!
    let mut fire_mission =
        SanctuaryFireMissionState::new(None, [0.0, 0.0, 0.0], [500.0, 0.0, 0.0], 250.0);
    fire_mission.force_stage(SanctuaryFireMissionStage::ReadyToTurnIn);
    let m_sim = PlayWorld::new(
        flat_floor_world(),
        standing_mover(0.0, 0.0),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_sanctuary_mission(fire_mission);
    let banner = m_sim
        .active_mission_turn_in_banner()
        .expect("TurnIn mission must build MissionTurnInBanner");
    assert!(banner.ready_to_turn_in);
    assert_eq!(banner.status_label, "READY TO TURN IN");

    // 4c. Inventory Compare gear cell index + Favorite-star drop guard (`format_drop_feedback`)!
    let pistol = synthetic_weapon_slot(
        "Starter Pistol",
        "Dahl",
        WeaponFamily::Pistol,
        DamageElement::Normal,
        15.0,
    );
    let mut inv_sim = PlayWorld::new(
        flat_floor_world(),
        standing_mover(0.0, 0.0),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_loadout(PlayLoadout::new(vec![pistol]));
    let shield = GearItem::new(
        101,
        GearSlotKind::Shield,
        "Anshin Shield",
        "Anshin",
        "Uncommon",
        5,
        120,
        vec![GearStatRow::new(
            "capacity",
            "Capacity",
            120.0,
            "120",
            0,
            Some(true),
        )],
        None,
    );
    let grenade_mod = GearItem::new(
        102,
        GearSlotKind::GrenadeMod,
        "Torgue MIRV",
        "Torgue",
        "Rare",
        5,
        200,
        vec![GearStatRow::new(
            "damage",
            "Damage",
            180.0,
            "180",
            0,
            Some(true),
        )],
        None,
    );
    let _ = inv_sim.inventory_mut().add_gear_to_backpack(shield);
    let _ = inv_sim.inventory_mut().add_gear_to_backpack(grenade_mod);
    let _ = inv_sim.inventory_mut().open(Some(0));
    inv_sim.inventory_mut().focus = InventoryPanelFocus::Backpack;
    inv_sim.inventory_mut().backpack_cursor = 0;

    // Resolve equipped compare cell index for Shield (4 = cell5) and GrenadeMod (5 = cell6).
    let first_cell = inv_sim.resolve_inventory_compare_equipped_cell();
    inv_sim.inventory_mut().backpack_cursor = 1;
    let second_cell = inv_sim.resolve_inventory_compare_equipped_cell();
    let mut cells = vec![first_cell, second_cell];
    cells.sort();
    assert_eq!(
        cells,
        vec![Some(4), Some(5)],
        "Shield and GrenadeMod must resolve to canonical equipped cell indices 4 (cell5) and 5 (cell6)"
    );

    // Mark item Favorite -> format_drop_feedback blocks drop with FAVORITE_PROTECTED!
    inv_sim.inventory_mut().backpack_cursor = 0;
    inv_sim.inventory_mut().cycle_mark(true, 1);
    let used_before = inv_sim.inventory().used();
    let blocked = inv_sim
        .try_drop_selected_inventory_item()
        .expect("drop feedback for Favorite item");
    assert!(!blocked.allowed, "Favorite-starred item must be protected from drop");
    assert_eq!(blocked.blocked_reason, Some("FAVORITE_PROTECTED"));
    assert_eq!(
        inv_sim.inventory().used(),
        used_before,
        "Favorite-starred item must remain in backpack when drop is blocked"
    );

    // Unmark Favorite -> drop succeeds cleanly!
    inv_sim.inventory_mut().cycle_mark(true, 1);
    let allowed = inv_sim
        .try_drop_selected_inventory_item()
        .expect("drop feedback for unmarked item");
    assert!(allowed.allowed, "unmarked item must drop cleanly");
    assert_eq!(allowed.blocked_reason, None);
    assert_eq!(inv_sim.inventory().used(), used_before - 1);
}
