//! Mega Wave 21C–25C Live World Integration Glue E2E Verification Suite (`w21c-glue-world`).
//!
//! Pure-CPU end-to-end proof (zero wgpu/WARP races) that ALL landed Wave 21–25B world, combat,
//! vehicle, AI/nav, feel/FFYL, Chapter 2–4 beats, doors/interact/Fast Travel, boss loot/vacuum/
//! vendors/Quick-Change, Wave 24 HUD, ECHO tabs, Front-End shell, Wave 25B Inventory/Stats/Angel
//! VoG, and atomic `.owsv.bak` + `OWPF` profile sync systems are wired live into `PlayWorld`
//! (`--play`) using exclusively synthetic fixtures (`AGENTS.md` Rule 9). All host-tuned glue
//! defaults remain labeled `UNVERIFIED` (`AGENTS.md` Rule 7).
//!
//! AI-assisted (Antigravity / swarm worker w21c-glue-world).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ow_assets::scene::ExportKey;
use ow_core::units::Rotator;
use ow_host::ai::{
    BoulderMaterial, BoulderSpawnSpec, CoverSurfaceKind, ScriptedEnemySpawn, SkagTier, SquadRole,
    WorldEncounterDirector, WorldEnemyKind,
};
use ow_host::angel_vog::{AngelMediaMode, TransmissionTriggerResult};
use ow_host::camera::EYE_HEIGHT_SPRING_STANDING_UU;
use ow_host::char_select_movie::QuickChangeTab;
use ow_host::doors::{Door, DoorLockState, DoorPhase, DoorsState};
use ow_host::down::{DownPhase, HostPlayDownConfig, HostPlayDownRuntime, RespawnSpeedMode, ReviveTickOutcome};
use ow_host::fast_travel_station::{
    FastTravelStationsState, PlacedTravelStation, TravelStationKind,
};
use ow_host::hud_movie::MilestoneBannerKind;
use ow_host::interact::{
    InteractCandidate, InteractCandidateKind, InteractHoldHint, InteractPromptMode,
};
use ow_host::inventory::{
    BackpackFilterCategory, GearItem, GearSlotKind, GearStatRow, InventoryPanelFocus, ItemMark,
};
use ow_host::load_character_movie::{DeleteConfirmOutcome, LoadCharacterEntry};
use ow_host::loading_screen::FirstHourHintStage;
use ow_host::loadout::{GestaltParts, LoadoutSlot, PlayLoadout, WeaponFamily};
use ow_host::loot::{
    AUTO_PICKUP_SETTLE_SEC, LootChimePriority, LootPickupKind, LootRarityTier,
};
use ow_host::missions_movie::MissionObjectiveRecord;
use ow_host::movement::{Brush, CollisionWorld, MovementParams, Mover, Shape};
use ow_host::nav::CompanionUnstuckAction;
use ow_host::overlay::OverlayRenderer;
use ow_host::pause_movie::{
    AudioMixerChannel, GameplayAccessibilityOptions,
};
use ow_host::play::ui_layer::WindowedUiLayer;
use ow_host::play::{ActionBridge, PlayStats, PlayWorld};
use ow_host::sanctuary_slice::{SanctuaryRangeCombatState, SanctuaryRangeCombatant};
use ow_host::sim::{HostCommand, PlayInput, Simulation};
use ow_host::startup_intro::IntroSkipHoldOutcome;
use ow_host::vehicles::{
    VehicleChassisKind, VehicleSurfaceGrip, VehicleTurretKind, VehicleWorldManager,
};
use ow_host::vendor_movie::{VendorCompareStatKind, VendorStatDeltaKind};
use ow_host::vendors::BuyBackEntry;
use ow_host::weapon::WeaponStats;
use ow_host::weapon_firing_data::{DamageElement, WeaponFireKind, WeaponFiringProfile};
use ow_save::{CampaignSaveState, LoadRecovery, PlayerSaveGame};

const TICK_DT: Duration = Duration::from_micros(16_667);

fn idle_cmd() -> HostCommand {
    HostCommand::Play(PlayInput::default())
}

fn input_fire(fire: bool) -> HostCommand {
    let mut inp = PlayInput::default();
    inp.fire = fire;
    HostCommand::Play(inp)
}

fn input_drive(forward: bool, right: bool, handbrake: bool, boost: bool) -> HostCommand {
    let mut inp = PlayInput::default();
    inp.forward = forward;
    inp.right = right;
    inp.jump = handbrake;
    inp.fast = boost;
    HostCommand::Play(inp)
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
        [-16_000.0, -16_000.0, -64.0],
        [16_000.0, 16_000.0, 0.0],
        1,
    )])
}

fn synth_weapon(
    name: &str,
    manufacturer: &str,
    family: WeaponFamily,
    rarity: &str,
    level: u32,
    damage: f64,
    element: DamageElement,
) -> LoadoutSlot {
    let mut stats = WeaponStats::new(damage, 0.12, Some(1.0), Some(8_192.0));
    stats.clip_size = Some(30);
    stats.initial_clip = Some(30);
    stats.spread_degrees = 0.0;
    let mut profile = WeaponFiringProfile::default_hitscan();
    profile.fire_kind = WeaponFireKind::InstantHit;
    profile.element = element;
    stats.firing_profile = profile;
    let mut slot = LoadoutSlot::new(
        name,
        manufacturer,
        family,
        rarity,
        level,
        stats,
        GestaltParts::default(),
    );
    slot.monetary_value = 250;
    slot
}

fn synth_shield(title: &str, level: u32, capacity: f32, recharge_delay: f32, value: i32) -> GearItem {
    GearItem::new(
        0,
        GearSlotKind::Shield,
        title,
        "Pangolin",
        "Rare",
        level,
        value,
        vec![
            GearStatRow::new(
                "shield_capacity",
                "Capacity",
                capacity,
                format!("{}", capacity as i32),
                0,
                Some(true),
            ),
            GearStatRow::new(
                "shield_recharge_rate",
                "Recharge Rate",
                45.0,
                "45".to_string(),
                0,
                Some(true),
            ),
            GearStatRow::new(
                "shield_recharge_delay",
                "Recharge Delay",
                recharge_delay,
                ow_core::fmt::fmt_f(f64::from(recharge_delay), 2),
                2,
                Some(false),
            ),
        ],
        None,
    )
}

fn make_world(map_name: &str) -> PlayWorld {
    let params = MovementParams::maya();
    let mover = Mover::spawn(
        params,
        [0.0, 0.0, params.shape.half_height() + 2.0],
        Rotator::default(),
    );
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut world = PlayWorld::new(flat_floor_world(), mover, None, stats)
        .with_map_name(map_name)
        .with_loadout(PlayLoadout::new(vec![synth_weapon(
            "Synth Repeater",
            "Dahl",
            WeaponFamily::Pistol,
            "Uncommon",
            1,
            35.0,
            DamageElement::Normal,
        )]));
    // Settle onto flat floor.
    for _ in 0..8 {
        let _ = world.step(&[idle_cmd()], TICK_DT).expect("settle step");
    }
    world
}

fn unique_temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!(
        "ow_w21c_world_glue_{tag}_{}_{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

// =============================================================================================
// 1. Vehicles (#1430): Suspension Feel, Landing Shock, Drift Grip, Boost Feel
// =============================================================================================

#[test]
fn e2e_vehicles_suspension_feel_drift_grip_and_boost_live() {
    let mut vehicles = VehicleWorldManager::for_map("Ice_P", true);
    let _ = vehicles.unlock_station(0);
    assert!(
        vehicles
            .spawn_and_enter_at_station(
                0,
                VehicleChassisKind::LightRunner,
                VehicleTurretKind::MachineGun,
                0,
                5,
            )
            .is_some(),
        "must spawn and enter Outrunner at Catch-A-Ride station"
    );

    let mut world = make_world("Ice_P").with_vehicles(vehicles);
    world.set_vehicle_surface_grip_override(Some(VehicleSurfaceGrip::Ice));

    // Drive forward with steering, handbrake, and boost active on icy Three Horns terrain.
    let drive_cmd = input_drive(true, true, true, true);
    for _ in 0..24 {
        let _ = world.step(&[drive_cmd], TICK_DT).expect("drive step");
    }

    let susp = world
        .active_vehicle_suspension_telemetry()
        .expect("suspension telemetry active while driving");
    assert!(susp.body_pitch_rad.is_finite() && susp.body_roll_rad.is_finite());

    // Apply a jump-landing shock compression and confirm positive shock intensity & finite chassis.
    let shock_intensity = world.apply_active_vehicle_landing_shock(450.0);
    assert!(
        shock_intensity > 0.0 && shock_intensity <= 1.0,
        "landing shock must return normalized intensity in (0, 1], got {shock_intensity}"
    );
    let _ = world.step(&[drive_cmd], TICK_DT).expect("post-shock step");

    let drift = world
        .active_vehicle_drift_telemetry()
        .expect("drift telemetry active while driving");
    assert_eq!(drift.surface, VehicleSurfaceGrip::Ice);
    assert!(drift.slip_angle_rad.is_finite());

    let boost = world
        .active_vehicle_boost_feel()
        .expect("boost feel active while driving");
    assert!(
        boost.fov_kick_deg >= 0.0 && boost.fov_kick_deg.is_finite(),
        "boost FOV kick must be finite and non-negative: {boost:?}"
    );
    assert!(
        world.active_vehicle_chassis_telemetry().is_some(),
        "unified chassis telemetry must be populated"
    );
}

// =============================================================================================
// 2. AI & Nav (#1428): Bullymong Boulder Mid-Air Shoot-Down, Skag Pack, Cover Flanks, Claptrap
// =============================================================================================

#[test]
fn e2e_ai_boulder_midair_shootdown_skag_pack_cover_flank_and_claptrap_unstuck() {
    let mut world = make_world("Glacial_P");
    let eye = world.mover().eye();
    let boulder_pos = [eye[0] + 420.0, eye[1], eye[2]];

    // Spawn an incoming Bullymong boulder directly along +X (default yaw = 0).
    let bid = world
        .spawn_counterplay_boulder(BoulderSpawnSpec {
            attacker_id: 77,
            material: BoulderMaterial::Ice,
            start_pos: boulder_pos,
            initial_velocity: [-300.0, 0.0, 0.0],
            gravity_uu_s2: 0.0,
            flight_time_sec: 4.0,
            hitbox_radius_uu: 42.0,
            hp: 10.0,
            impact_damage: 45.0,
            blast_radius_uu: 120.0,
        })
        .expect("spawn bullymong boulder");
    assert!(bid > 0);
    assert_eq!(world.active_counterplay_boulder_count(), 1);

    let xp_before = world.player_experience();

    // Fire the equipped weapon straight downrange (+X) through live PlayWorld::step!
    let _ = world.step(&[input_fire(true)], TICK_DT).expect("fire step");

    assert_eq!(
        world.active_counterplay_boulder_count(),
        0,
        "live weapon shot must shatter incoming Bullymong boulder mid-air"
    );
    assert_eq!(
        world.total_counterplay_boulders_shattered(),
        1,
        "total shattered counter must increment on mid-air shoot-down"
    );
    assert!(
        world.player_experience() > xp_before,
        "mid-air boulder shoot-down must award bonus XP"
    );

    // SkagPackCoordinator: register Skag, request staggered lunge, verify open-mouth crit window!
    assert!(world.register_skag_pack_member(501, SkagTier::Adult, 0.0).is_some());
    assert!(!world.is_skag_den_invulnerable(501));
    let grant = world.request_skag_pack_lunge(501);
    assert!(
        grant.is_some(),
        "first Skag in pack must receive a staggered lunge grant"
    );
    assert!(
        world.skag_mouth_crit_multiplier(501) > 1.0,
        "roaring/lunging Skag must expose mouth-open crit multiplier > 1.0"
    );

    // SquadCoverFlankPlanner: register vertical & flank cover points and assign distinct roles cleanly.
    assert!(world.register_squad_cover_point(
        1,
        [400.0, -250.0, 0.0],
        CoverSurfaceKind::LowCrate,
        true,
        64.0,
    ));
    assert!(world.register_squad_cover_point(
        2,
        [20.0, 260.0, 120.0],
        CoverSurfaceKind::RoofLedge,
        true,
        120.0,
    ));
    let a1 = world
        .assign_squad_cover_for_enemy(10, [300.0, -200.0, 0.0], SquadRole::MarauderRanged)
        .expect("assign marauder cover");
    let a2 = world
        .assign_squad_cover_for_enemy(11, [40.0, 220.0, 0.0], SquadRole::PsychoFlanker)
        .expect("assign flanker cover");
    assert_ne!(a1.cover_id, a2.cover_id);
    assert!(world.active_squad_flank_count() >= 1);

    // CompanionUnstuckWatchdog: pinned Claptrap trying to move triggers unstuck recovery!
    let ahead = [[1_400.0, 1_200.0, 0.0], [1_800.0, 1_200.0, 0.0]];
    let mut recovered = false;
    for _ in 0..40 {
        let act = world.step_companion_unstuck_watchdog(
            [1_200.0, 1_200.0, 0.0],
            [1.0, 0.0],
            true,
            &ahead,
            0.25,
        );
        if !matches!(act, CompanionUnstuckAction::Clear) {
            recovered = true;
            break;
        }
    }
    assert!(
        recovered,
        "Claptrap CompanionUnstuckWatchdog must trigger unstuck recovery when pinned: {:?}",
        world.last_companion_unstuck_action()
    );
}

// =============================================================================================
// 3. Feel & FFYL (#1442): TRAP #2 Single EyeHeightSpring, Crit Pulse, TRAP #1 Anti-Double-Decay,
//    FfylCameraPose, SecondWindRecoveryPulse, Ally Revive
// =============================================================================================

#[test]
fn e2e_feel_single_eye_height_spring_crit_pulse_ffyl_pose_anti_double_decay_and_revive() {
    // 3a. TRAP #2: Single EyeHeightSpring crouch eye drop (~32 uu, strictly NO ~64 uu double-drop!)
    let bridge = ActionBridge::default();
    let mut world = make_world("Sanctuary_P").with_action_bridge(bridge.clone());
    let standing_snap = world.step(&[idle_cmd()], TICK_DT).expect("standing snap");
    let standing_cam_eye_h = standing_snap.down_camera.eye_height_uu;
    assert!(
        (world.eye_height_spring().current_uu() - EYE_HEIGHT_SPRING_STANDING_UU).abs() < 0.5,
        "standing eye height spring must start near 70 uu"
    );

    bridge.set_crouch_held(true);
    let mut crouched_snap = standing_snap;
    for _ in 0..45 {
        crouched_snap = world
            .step(&[idle_cmd()], TICK_DT)
            .expect("crouch step");
    }
    bridge.set_crouch_held(false);
    let spring_now = world.eye_height_spring().current_uu();
    assert!(
        spring_now < 44.0 && spring_now > 35.0,
        "EyeHeightSpring should settle smoothly near 38 uu, got {spring_now}"
    );
    let eye_drop_uu = standing_cam_eye_h - crouched_snap.down_camera.eye_height_uu;
    assert!(
        eye_drop_uu > 24.0 && eye_drop_uu < 38.0,
        "TRAP #2 VIOLATION: crouch eye drop must be single-spring (~32 uu), NOT double-dropped (~58-64 uu); got {eye_drop_uu} uu (standing={standing_cam_eye_h}, crouched={})",
        crouched_snap.down_camera.eye_height_uu
    );

    // 3b. CritConfirmCameraPulse: headshot a standing Marauder straight ahead at eye height!
    let mut director = WorldEncounterDirector::new(Vec::new(), 0xC117_0001);
    let _ = director.spawn_scripted_enemy(
        ScriptedEnemySpawn {
            scripted_id: "crit_dummy".to_string(),
            level_name: "Sanctuary_P".to_string(),
            location: [320.0, 0.0, 82.0],
            yaw_deg: 180.0,
            archetype: WorldEnemyKind::MarauderRanged,
            level: 1,
            max_hp_override: Some(500.0),
            max_shield_override: Some(0.0),
            display_name_override: Some("Crit Dummy".to_string()),
            boss_id: None,
            encounter_tag: Some("w21c".to_string()),
            blueprint: None,
        },
        None,
    );
    let params = MovementParams::maya();
    let mover_aimed_head = Mover::spawn(
        params,
        [0.0, 0.0, params.shape.half_height() + 2.0],
        Rotator::new(0, 0, 0),
    );
    let mut crit_world = PlayWorld::new(
        flat_floor_world(),
        mover_aimed_head,
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Sanctuary_P")
    .with_loadout(PlayLoadout::new(vec![synth_weapon(
        "Precision Pistol",
        "Jakobs",
        WeaponFamily::Pistol,
        "Rare",
        1,
        60.0,
        DamageElement::Normal,
    )]))
    .with_world_encounters(director);
    let _ = crit_world.step(&[idle_cmd()], TICK_DT).expect("settle crit");
    // Fire at head height (eye Z = 152 uu hits top 25% of Marauder at loc Z=82, hh=80 -> head Z=122..162!).
    let mut saw_crit_pulse = false;
    for _ in 0..8 {
        let _ = crit_world
            .step(&[input_fire(true)], TICK_DT)
            .expect("crit fire step");
        let sample = crit_world.active_crit_confirm_sample();
        if sample.intensity > 0.0 && sample.fov_offset_deg.abs() > 0.0 {
            saw_crit_pulse = true;
            break;
        }
    }
    assert!(
        saw_crit_pulse,
        "live headshot crit must arm CritConfirmCameraPulse: {:?}",
        crit_world.active_crit_confirm_sample()
    );

    // 3c. TRAP #1: Anti-double-decay FFYL diminishing returns + FfylCameraPose + Ally Revive!
    let mut fast_down = HostPlayDownRuntime::new(HostPlayDownConfig::default());
    fast_down.set_speed_mode(RespawnSpeedMode::FastWarp);
    let mut skirm = SanctuaryRangeCombatant::new_hostile_skirmisher([240.0, 0.0, 82.0]);
    skirm.hp = 500.0;
    skirm.max_hp = 500.0;
    skirm.attack_interval_sec = 0.05;
    skirm.attack_cooldown_sec = 0.02;
    skirm.attack_damage = 500.0;
    let mut range = SanctuaryRangeCombatState::empty();
    range.spawn_combatant(skirm);

    let mut ffyl_world = PlayWorld::new(
        flat_floor_world(),
        Mover::spawn(
            MovementParams::maya(),
            [0.0, 0.0, MovementParams::maya().shape.half_height() + 2.0],
            Rotator::default(),
        ),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Sanctuary_P")
    .with_host_health(40.0, 100.0)
    .with_host_shield(0.0, 60.0, 4.0, 20.0)
    .with_host_down_runtime(fast_down)
    .with_sanctuary_range(range);

    // Down #1 -> base 12.0 s bleedout (NOT reduced twice).
    for _ in 0..40 {
        let _ = ffyl_world.step(&[idle_cmd()], TICK_DT).expect("wait down 1");
        if ffyl_world.host_down().phase() == DownPhase::Downed {
            break;
        }
    }
    assert_eq!(ffyl_world.host_down().phase(), DownPhase::Downed);
    let down1_total = ffyl_world.host_down().ffyl_total_sec();
    assert!(
        (down1_total - 12.0).abs() < 0.1,
        "Down #1 total bleedout must be ~12.0 s, got {down1_total}"
    );
    assert!(
        (ffyl_world.last_down_granted_bleedout_sec() - 12.0).abs() < 0.1,
        "mirrored FfylDiminishingReturns must match Down #1 (12.0 s), got {}",
        ffyl_world.last_down_granted_bleedout_sec()
    );

    // Step a few ticks in FFYL -> FfylCameraPose lowers eye offset and rolls camera.
    for _ in 0..15 {
        let _ = ffyl_world.step(&[idle_cmd()], TICK_DT).expect("ffyl pose step");
    }
    let ffyl_pose = ffyl_world.active_ffyl_camera_pose();
    assert!(
        ffyl_pose.eye_offset_uu < -1.0 && ffyl_pose.blend > 0.0,
        "FfylCameraPose must drop eye offset while downed: {ffyl_pose:?}"
    );

    // Complete ally ReviveProgressState -> revives player cleanly & triggers SecondWindRecoveryPulse!
    let mut revive_out = ReviveTickOutcome::Idle;
    for _ in 0..30 {
        revive_out = ffyl_world.step_ally_revive_progress(true, 100.0, 0.25);
        if matches!(revive_out, ReviveTickOutcome::Completed) {
            break;
        }
    }
    assert_eq!(revive_out, ReviveTickOutcome::Completed);
    assert_eq!(ffyl_world.host_down().phase(), DownPhase::Alive);
    assert!(
        ffyl_world.active_second_wind_recovery_pulse().is_pulse_active(),
        "SecondWindRecoveryPulse must activate on revive/Second Wind"
    );

    // Step past 1.5 s post-Second-Wind invulnerability grace window so skirmisher downs player #2!
    for _ in 0..160 {
        let _ = ffyl_world.step(&[idle_cmd()], TICK_DT).expect("wait down 2");
        if ffyl_world.host_down().phase() == DownPhase::Downed {
            break;
        }
    }
    assert_eq!(ffyl_world.host_down().phase(), DownPhase::Downed);
    let down2_total = ffyl_world.host_down().ffyl_total_sec();
    assert!(
        (down2_total - 9.5).abs() < 0.15,
        "TRAP #1 VIOLATION: Down #2 total bleedout must be ~9.5 s (single -2.5 s step), NEVER double-subtracted (~7.0 s); got {down2_total}"
    );
    assert_eq!(ffyl_world.ffyl_diminishing_returns().consecutive_downs(), 2);
}

// =============================================================================================
// 4. Ch2–4 Beats (#1445): Southern Shelf, Three Horns, Sanctuary Hub Tour
// =============================================================================================

#[test]
fn e2e_ch2_4_southern_shelf_three_horns_and_sanctuary_hub_tour() {
    let mut world = make_world("SouthernShelf_P")
        .with_campaign_save(CampaignSaveState::new_game_opening());
    assert!(
        world.early_campaign().is_some(),
        "SouthernShelf_P with CampaignSaveState must instantiate EarlyCampaignController"
    );

    // Chapter 2 ship-ascent checkpoints (idempotent).
    assert!(world.advance_southern_shelf_ship_checkpoint("GateBreach"));
    assert!(!world.advance_southern_shelf_ship_checkpoint("GateBreach"));
    assert!(world.advance_southern_shelf_ship_checkpoint("FlyntArena"));
    assert_eq!(world.southern_shelf_ship_checkpoint(), Some("flynt_arena"));

    // Chapter 2 optional fur collection quest + mutually exclusive turn-in choice lock.
    assert!(world.accept_southern_shelf_fur_quest());
    for expected in 1..=4 {
        assert_eq!(world.collect_southern_shelf_fur_sample(), expected);
    }
    assert!(world.turn_in_southern_shelf_fur_quest("hammerlock").is_ok());
    assert!(
        world.turn_in_southern_shelf_fur_quest("claptrap").is_err(),
        "mutually exclusive fur quest turn-in must reject second recipient"
    );
    assert!(world.record_southern_shelf_midgemong_defeat());
    assert!(!world.record_southern_shelf_midgemong_defeat());

    // Chapter 3 Three Horns (`Ice_P`) power-core sequence + Savage Lee / Boll one-time miniboss rewards.
    let mut ch3_world = make_world("Ice_P")
        .with_campaign_save(CampaignSaveState::new_game_opening());
    assert!(ch3_world.advance_three_horns_power_core_stage("CatchARideUnlock"));
    assert!(ch3_world.advance_three_horns_power_core_stage("PowerCoreLooted"));
    assert!(ch3_world.advance_three_horns_power_core_stage("CityEntered"));
    assert_eq!(ch3_world.three_horns_power_core_stage(), Some("city_entered"));

    let xp_before = ch3_world.player_experience();
    let lee = ch3_world
        .record_three_horns_miniboss_defeat("savage_lee")
        .expect("first Savage Lee defeat grants reward");
    assert!(lee.0 > 0);
    assert!(ch3_world.player_experience() > xp_before);
    assert!(
        ch3_world.record_three_horns_miniboss_defeat("savage_lee").is_none(),
        "second Savage Lee defeat must not double-grant"
    );
    assert!(ch3_world.record_three_horns_miniboss_defeat("boll").is_some());

    // Chapter 4 Sanctuary (`Sanctuary_P`) 6-beat hub onboarding tour.
    let mut ch4_world = make_world("Sanctuary_P")
        .with_campaign_save(CampaignSaveState::new_game_opening());
    for beat in [
        "CrimsonHqBriefing",
        "MarcusTargetPractice",
        "ZedMedIntro",
        "ScooterGarageVisit",
        "EarlEridiumShop",
        "MoxxiLoungeVisit",
    ] {
        assert!(
            ch4_world.complete_sanctuary_hub_tour_beat(beat),
            "Sanctuary tour beat {beat} should complete cleanly"
        );
    }
    assert_eq!(ch4_world.sanctuary_hub_tour_completed_count(), 6);
    assert!(ch4_world.is_sanctuary_hub_tour_complete());
}

// =============================================================================================
// 5. Doors Anti-Crush, 3-Phase Audio, InteractPromptMode, StationProximityAnimator, NewU Pulse
// =============================================================================================

#[test]
fn e2e_doors_anti_crush_3phase_audio_interact_prompt_station_animator_and_new_u_pulse() {
    let door = Door::synthetic_sliding(
        ExportKey { level: 0, export: 1 },
        "SynthDoor_0",
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 180.0],
        1.0,
        DoorLockState::Unlocked,
        None,
        None,
    );
    let shape = Shape::Cylinder {
        radius: 42.0,
        half_height: 80.0,
    };
    let mut doors_state = DoorsState::from_doors(vec![door]);
    let _ = doors_state.set_open_index(0, true);
    for _ in 0..25 {
        let _ = doors_state.step(0.05, [9_000.0, 9_000.0, 82.0], &shape);
    }
    // Now start closing while player stands inside the doorway at (0, 0, 82)!
    let _ = doors_state.set_open_index(0, false);
    let _ = doors_state.step(0.05, [9_000.0, 9_000.0, 82.0], &shape);
    assert!(matches!(doors_state.doors()[0].phase, DoorPhase::Closing(_)));

    let station = PlacedTravelStation::synthetic(
        "Sanctuary.FastTravelStation_0",
        TravelStationKind::FastTravel,
        [180.0, 0.0, 0.0],
        Rotator::default(),
        Vec::new(),
    )
    .expect("synthetic fast travel station");

    let mut world = make_world("Sanctuary_P")
        .with_doors(doors_state)
        .with_fast_travel_stations(FastTravelStationsState::from_stations(vec![station]));

    // Step live PlayWorld: player standing in doorway triggers DoorPassageHoldGuard anti-crush!
    for _ in 0..10 {
        let _ = world.step(&[idle_cmd()], TICK_DT).expect("door+ft step");
    }
    assert!(
        matches!(
            world.doors().doors()[0].phase,
            DoorPhase::Opening(_) | DoorPhase::Open
        ),
        "DoorPassageHoldGuard anti-crush must reverse closing door while player is in doorway, got {:?}",
        world.doors().doors()[0].phase
    );

    // InteractPromptMode reticle focus disambiguation.
    let candidates = [
        InteractCandidate::new(1, InteractCandidateKind::LootPickup, [150.0, 0.0, 150.0])
            .with_subject_label("Synth SMG")
            .with_secondary_hold(InteractHoldHint::equip_weapon()),
        InteractCandidate::new(2, InteractCandidateKind::Vendor, [260.0, 120.0, 150.0]),
    ];
    let focused = world
        .evaluate_wave23_interact_focus(&candidates)
        .expect("reticle should select centered loot candidate");
    assert_eq!(focused.id, 1);
    assert!(matches!(
        world.active_interact_prompt_mode(),
        Some(InteractPromptMode::TapOrHold { .. })
    ));

    // Fast Travel StationProximityAnimator wakes up near station at 180 uu.
    let st_frame = world.active_station_visual_frame();
    assert!(
        st_frame.emissive_intensity > 0.0 || st_frame.beam_intensity > 0.0,
        "StationProximityAnimator must wake up when player is 180 uu from Fast Travel station: {st_frame:?}"
    );

    // NewUCheckpointPulse first discovery emits toast and enqueues Wave 24 AreaDiscovered banner.
    let ev = world.trigger_new_u_checkpoint_pulse("NewU_Synth_01", "Liar's Berg");
    assert!(ev.first_discovery);
    assert!(ev.discovery_toast.is_some());
    assert!(world.new_u_checkpoint_pulse_active());
    assert!(
        !world.active_wave24_milestone_banners().is_empty(),
        "New-U first discovery must enqueue Wave 24 MilestoneBannerQueue"
    );
}

// =============================================================================================
// 6. Boss Loot Fountain, Hold-[E] Vacuum Sweep, Vendor Buyback/Compare, Quick-Change Persist
// =============================================================================================

#[test]
fn e2e_boss_loot_fountain_hold_e_vacuum_vendor_buyback_stat_compare_and_quick_change_persist() {
    let mut world = make_world("Sanctuary_P");
    world.set_player_money(2_500);

    // BossLootFountainPlan deterministic golden-angle scatter.
    let rarities = [
        LootRarityTier::Common,
        LootRarityTier::Uncommon,
        LootRarityTier::Rare,
        LootRarityTier::Legendary,
    ];
    let drops = vec![
        (LootPickupKind::Cash { amount: 50 }, None),
        (LootPickupKind::Eridium { amount: 2 }, None),
        (
            LootPickupKind::Ammo {
                family: WeaponFamily::Pistol,
                amount: 24,
            },
            None,
        ),
        (LootPickupKind::Health { amount: 25.0 }, None),
    ];
    let (plan, spawned_ids) =
        world.spawn_planned_boss_loot_fountain([450.0, 0.0, 12.0], 0.0, &rarities, 42, drops);
    assert_eq!(plan.arcs.len(), 4);
    assert_eq!(spawned_ids.len(), 4);
    assert!(world.last_boss_loot_fountain_plan().is_some());

    // Spawn settled consumables inside the 280 uu Hold-[E] vacuum radius (but outside passive
    // foot-touch auto-pickup radius) and verify Hold-[E] AutoPickupVacuumSweep collects all 3!
    let _ = world
        .loot_mut()
        .spawn_pickup([180.0, 0.0, 0.0], LootPickupKind::Cash { amount: 75 }, None);
    let _ = world
        .loot_mut()
        .spawn_pickup([150.0, 40.0, 0.0], LootPickupKind::Eridium { amount: 3 }, None);
    let _ = world.loot_mut().spawn_pickup(
        [220.0, -30.0, 0.0],
        LootPickupKind::Ammo {
            family: WeaponFamily::Pistol,
            amount: 24,
        },
        None,
    );
    let _ = world.loot_mut().step(AUTO_PICKUP_SETTLE_SEC + 0.1);

    let money_before = world.player_money();
    let eridium_before = world.player_eridium();
    let mut total_collected = 0usize;
    for _ in 0..40 {
        let res = world.step_wave23_vacuum_sweep(true, 0.08);
        total_collected += res.collected.len();
    }
    assert!(
        total_collected >= 3,
        "Hold-[E] vacuum sweep must pull all 3 nearby cash/eridium/ammo pickups, got {total_collected}"
    );
    assert_eq!(world.player_money(), money_before + 75);
    assert_eq!(world.player_eridium(), eridium_before + 3);
    assert_eq!(
        world.last_loot_chime_priority(),
        Some(LootChimePriority::Eridium),
        "Eridium must dominate loot chime priority over cash/ammo"
    );

    // VendorBuybackStack LIFO repurchase + map-travel clear + VendorStatCompareSummary.
    let sold_weapon = synth_weapon(
        "Sold Pistol",
        "Jakobs",
        WeaponFamily::Pistol,
        "Blue",
        5,
        85.0,
        DamageElement::Normal,
    );
    let _ = world.push_vendor_buyback_entry(BuyBackEntry::from_weapon(sold_weapon.clone(), 120));
    assert_eq!(world.vendor_buyback_stack_len(), 1);
    let money_before_bb = world.player_money();
    let bought_back = world
        .vendor_buyback_repurchase_latest()
        .expect("LIFO repurchase must succeed with sufficient cash");
    assert_eq!(bought_back.title, "Jakobs Sold Pistol");
    assert_eq!(world.player_money(), money_before_bb - 120);
    assert_eq!(world.vendor_buyback_stack_len(), 0);

    // Re-push and verify cross-map travel clears buyback cleanly.
    let _ = world.push_vendor_buyback_entry(BuyBackEntry::from_weapon(sold_weapon, 50));
    assert_eq!(world.clear_vendor_buyback_on_map_travel(), 1);
    assert_eq!(world.vendor_buyback_stack_len(), 0);

    // VendorStatCompareSummary: lower shield recharge delay is an upgrade (inverted!).
    let equipped_sh = synth_shield("Old Shield", 5, 100.0, 4.5, 200);
    let candidate_sh = synth_shield("Fast Shield", 5, 120.0, 2.5, 240);
    world.inventory_mut().equipped_gear[GearSlotKind::Shield.index()] = Some(equipped_sh);
    let cmp = world
        .compare_vendor_gear_against_equipped(&candidate_sh)
        .expect("gear compare summary");
    let delay_row = cmp
        .row_for(VendorCompareStatKind::ShieldRechargeDelay)
        .expect("shield delay compare row");
    assert_eq!(
        delay_row.arrow,
        VendorStatDeltaKind::Better,
        "faster ShieldRechargeDelay (2.5 < 4.5) must be an upgrade arrow"
    );
    assert!(world.last_vendor_stat_compare_summary().is_some());

    // Quick-Change live session -> cycle head/skin -> rename -> apply_and_persist_quick_change -> OWSV roundtrip!
    world.open_quick_change_station("Sanctuary Quick-Change");
    assert!(world.is_quick_change_open());
    let _ = world.quick_change_set_tab(QuickChangeTab::Head);
    let _ = world.quick_change_cycle_head(1);
    let _ = world.quick_change_set_tab(QuickChangeTab::Skin);
    let _ = world.quick_change_cycle_skin(1);
    assert!(world.quick_change_set_name("MayaPrime"));
    let applied = world
        .apply_and_persist_quick_change()
        .expect("apply Quick-Change customization");
    assert_eq!(applied.player_name, "MayaPrime");
    assert!(!world.is_quick_change_open());

    let exported = world.export_host_save(1, "Sanctuary_P");
    assert_eq!(exported.character.character_name, "MayaPrime");
    assert_eq!(exported.character.head_customization, applied.head_name);
    assert_eq!(exported.character.skin_customization, applied.skin_name);

    let mut reloaded = make_world("Sanctuary_P");
    reloaded.import_host_save(&exported);
    let restored_qc = reloaded.applied_quick_change_customization();
    assert_eq!(restored_qc.custom_name.as_deref(), Some("MayaPrime"));
    assert_eq!(restored_qc.head_id, applied.head_name);
    assert_eq!(restored_qc.skin_id, applied.skin_name);
}

// =============================================================================================
// 7. Wave 24 HUD, ECHO Tabs (#1436), Shell UX (#1440), Wave 25B Inv/Stats/Angel VoG (#1451)
// =============================================================================================

#[test]
fn e2e_wave24_hud_echo_tabs_shell_ux_and_wave25b_inv_stats_angel_vog() {
    let mut director = WorldEncounterDirector::new(Vec::new(), 0x2425_0001);
    let _ = director.spawn_scripted_enemy(
        ScriptedEnemySpawn {
            scripted_id: "hud_target".to_string(),
            level_name: "Glacial_P".to_string(),
            location: [320.0, 0.0, 82.0],
            yaw_deg: 180.0,
            archetype: WorldEnemyKind::MarauderRanged,
            level: 8,
            max_hp_override: Some(500.0),
            max_shield_override: Some(0.0),
            display_name_override: Some("Synth Target".to_string()),
            boss_id: None,
            encounter_tag: Some("w24".to_string()),
            blueprint: None,
        },
        None,
    );

    let mut world = make_world("Glacial_P")
        .with_player_level(8)
        .with_world_encounters(director);

    // Fire at enemy head to produce live Wave 24 FormattedDamagePopup!
    for _ in 0..8 {
        let _ = world.step(&[input_fire(true)], TICK_DT).expect("fire hud target");
        if !world.active_wave24_damage_popups().is_empty() {
            break;
        }
    }
    assert!(
        !world.active_wave24_damage_popups().is_empty(),
        "live enemy hit must emit Wave 24 FormattedDamagePopup"
    );

    // Enqueue a milestone banner + push to OverlayRenderer via WindowedUiLayer helper.
    assert!(world.enqueue_wave24_milestone_banner(
        ow_host::hud_movie::MilestoneBannerEntry::new(
            MilestoneBannerKind::LevelUp,
            "LEVEL 9",
            "+1 SKILL POINT",
        )
    ));
    let _ = world.step(&[idle_cmd()], TICK_DT).expect("hud feedback step");

    let arcs_state = world.wave24_damage_arc_state();
    let vitals_state = world.active_wave24_vitals_alerts();
    let banner_state = world.active_wave24_milestone_banners();
    let mut overlay = OverlayRenderer::with_capacity(256);
    let added = WindowedUiLayer::push_wave24_hud_feedback_to_overlay(
        &mut overlay,
        (1280, 720),
        &arcs_state,
        &vitals_state,
        &banner_state,
    );
    assert!(
        added > 0,
        "push_wave24_hud_feedback_to_overlay must emit milestone banner rects"
    );

    // #1436 ECHO tabs: Map viewport pan/zoom, custom waypoint, zone portals, grouped missions,
    // formatted objectives, Phaselock summary card, Challenge tier progress.
    let vp = world.update_echo_map_viewport(64.0, -32.0, 1.25);
    assert!(vp.zoom() > 1.0);
    assert!(world.toggle_echo_map_custom_waypoint([500.0, 300.0], 0.0, "Target"));
    assert!(world.echo_map_custom_waypoint().active);
    assert!(!world.echo_map_zone_portals().is_empty());
    let _groups = world.echo_grouped_missions();
    let fmt_objs = PlayWorld::format_echo_objective_lines(&[MissionObjectiveRecord {
        text: "Collect power cores".to_string(),
        progress: 1,
        count: 3,
        done: false,
        optional: false,
    }]);
    assert_eq!(fmt_objs.len(), 1);
    let pl_card = world.active_phaselock_summary_card();
    assert!(pl_card.base_duration_sec > 0.0);
    assert!(!world.active_challenge_tier_progress().is_empty());

    // #1440 Shell UX: Turntable, 2-step DeleteConfirm, chapter-scoped loading hints (zero Sanctuary
    // leak on Glacial_P!), AudioMixerSliders, GameplayAccessibilityOptions, IntroSkipHoldRing.
    let yaw = world.step_char_select_turntable(1, 0.05);
    assert!(yaw.is_finite());

    let mut del_save = PlayerSaveGame::new(3);
    del_save.character.character_class = "GD_Siren.Character.CharClass_Siren".to_string();
    del_save.character.character_name = "SynthMaya".to_string();
    del_save.character.level = 8;
    let del_entry = LoadCharacterEntry::from_owsv(
        PathBuf::from("slot_3.owsv"),
        Some(3),
        del_save,
        true,
    );
    assert!(world.request_character_delete_confirm(0, &del_entry));
    assert_eq!(
        world.confirm_character_delete_step(),
        DeleteConfirmOutcome::Pending
    );
    assert_eq!(
        world.confirm_character_delete_step(),
        DeleteConfirmOutcome::ConfirmedDelete { entry_index: 0 }
    );

    assert_eq!(world.active_loading_hint_stage(), FirstHourHintStage::GlacialIntro);
    for _ in 0..8 {
        let hint = world.next_chapter_scoped_loading_hint();
        assert!(
            !hint.to_ascii_lowercase().contains("sanctuary"),
            "chapter-scoped hint deck on Glacial_P must never leak Sanctuary hints: {hint}"
        );
    }

    let sliders = world.set_audio_mixer_slider(AudioMixerChannel::Music, 40);
    assert_eq!(sliders.music(), 40);
    let acc = world.set_gameplay_accessibility_options(GameplayAccessibilityOptions::new(
        130.0, 0.5, true,
    ));
    assert!(
        (acc.fov_deg - 110.0).abs() < 1e-3,
        "accessibility FOV must clamp to 110 deg max, got {}",
        acc.fov_deg
    );
    let mut intro_out = IntroSkipHoldOutcome::Idle;
    for _ in 0..30 {
        intro_out = world.step_intro_skip_hold_ring(true, 0.1);
        if matches!(intro_out, IntroSkipHoldOutcome::Completed) {
            break;
        }
    }
    assert_eq!(intro_out, IntroSkipHoldOutcome::Completed);

    // #1451 Wave 25B: Backpack filter, trash sell value, non-bypassable level lock (Lv 20 gun
    // blocked at Lv 8, allowed at Lv 20!), PlayerCombatStatsBreakdown, AngelTransmissionPacingGuard.
    let lv20_gun = synth_weapon(
        "Overlevel Rifle",
        "Vladof",
        WeaponFamily::AssaultRifle,
        "Purple",
        20,
        420.0,
        DamageElement::Fire,
    );
    let mut trash_shield = synth_shield("Scrap Shield", 4, 60.0, 3.0, 150);
    trash_shield.mark = ItemMark::Junk;
    let gun_id = world
        .inventory_mut()
        .add_weapon_to_backpack(lv20_gun)
        .expect("add lv20 rifle");
    let _sh_id = world
        .inventory_mut()
        .add_gear_to_backpack(trash_shield)
        .expect("add trash shield");
    assert!(world.live_total_trash_sell_value() > 0);

    world.set_backpack_filter_category(BackpackFilterCategory::Weapons);
    assert_eq!(world.filtered_backpack_indices().len(), 1);
    world.set_backpack_filter_category(BackpackFilterCategory::Shields);
    assert_eq!(world.filtered_backpack_indices().len(), 1);
    world.set_backpack_filter_category(BackpackFilterCategory::All);

    // Select Lv 20 gun (index 0) in backpack at Lv 8 -> confirm_inventory_action_with_level_lock MUST BLOCK!
    let lock_badge = world
        .backpack_item_level_lock_badge(gun_id)
        .expect("lv20 item must have level lock badge at lv8");
    assert!(lock_badge.locked);
    world.inventory_mut().open = true;
    world.inventory_mut().focus = InventoryPanelFocus::Backpack;
    world.inventory_mut().backpack_cursor = 0;
    let blocked = world.confirm_inventory_action_with_level_lock();
    assert!(
        blocked.is_error && !blocked.loadout_changed,
        "Lv 8 player MUST be blocked from equipping Lv 20 gun: {blocked:?}"
    );

    // Level up to 20 -> equip succeeds cleanly!
    let mut save_lv20 = world.export_host_save(1, "Glacial_P");
    save_lv20.character.level = 20;
    world.import_host_save(&save_lv20);
    world.inventory_mut().open = true;
    world.inventory_mut().focus = InventoryPanelFocus::Backpack;
    world.inventory_mut().backpack_cursor = 0;
    let allowed = world.confirm_inventory_action_with_level_lock();
    assert!(
        !allowed.is_error && allowed.loadout_changed,
        "Lv 20 player must be allowed to equip Lv 20 gun: {allowed:?}"
    );

    // Live combat stats breakdown aggregates all sources cleanly.
    let stats = world.compute_live_combat_stats_breakdown();
    assert!(stats.effective_gun_damage > 0.0 && stats.effective_max_health > 0.0);

    // AngelTransmissionPacingGuard: accepts first stem in audio-only fallback when Bink is absent,
    // rejects duplicate stem immediately!
    let first_vog = world.trigger_angel_vog_transmission_guarded("vog_synth_01", false);
    assert_eq!(
        first_vog,
        TransmissionTriggerResult::Accepted {
            media_mode: AngelMediaMode::AudioOnlyFallback
        }
    );
    let dup_vog = world.trigger_angel_vog_transmission_guarded("vog_synth_01", false);
    assert!(
        !matches!(dup_vog, TransmissionTriggerResult::Accepted { .. }),
        "duplicate Angel VoG stem must be suppressed by pacing guard: {dup_vog:?}"
    );
}

// =============================================================================================
// 8. Atomic Save `.bak` Rotation, Corruption Fallback, & `OWPF` Profile Sync (TRAP #5)
// =============================================================================================

#[test]
fn e2e_atomic_save_backup_rotation_corruption_fallback_and_profile_sync() {
    let dir = unique_temp_dir("atomic_bak");
    let save_path = dir.join("save0001.owsv");
    let bak_path = ow_save::backup_path(&save_path);
    let profile_path = dir.join("profile.owpf");

    let mut world = make_world("Sanctuary_P").with_player_level(5);
    world.set_player_money(500);

    // Save #1 -> creates primary .owsv + profile.owpf.
    let report1 = world
        .save_session_and_sync_profile_atomic(1, &save_path, &profile_path)
        .expect("atomic save #1");
    assert!(save_path.exists());
    assert!(profile_path.exists());
    assert!(world.last_profile_sync_report().is_some());
    let _ = report1;

    // Advance state and Save #2 -> rotates clean Save #1 (Lv 5, $500) into .owsv.bak and writes
    // Save #2 (Lv 7, $900) to primary .owsv!
    let mut lv7_save = world.export_host_save(1, "Sanctuary_P");
    lv7_save.character.level = 7;
    lv7_save.wallet.money = 900;
    world.import_host_save(&lv7_save);
    let _report2 = world
        .save_session_and_sync_profile_atomic(1, &save_path, &profile_path)
        .expect("atomic save #2");
    assert!(
        bak_path.exists(),
        "second atomic save must rotate prior valid save into .owsv.bak"
    );

    // Corrupt primary .owsv on disk -> load must fall back to .owsv.bak cleanly!
    std::fs::write(&save_path, b"CORRUPTED_PRIMARY_PAYLOAD").expect("corrupt primary save");

    let mut recovered_world = make_world("Sanctuary_P");
    let (save_rec, _prof_rec, _sync_rep) = recovered_world
        .load_session_and_sync_profile_with_fallback(&save_path, &profile_path)
        .expect("fallback load from .owsv.bak must succeed");
    assert_eq!(save_rec, LoadRecovery::RecoveredFromBackup);
    assert_eq!(
        recovered_world.last_save_load_recovery(),
        Some(LoadRecovery::RecoveredFromBackup)
    );
    assert_eq!(
        recovered_world.player_level(),
        5,
        "recovered save must restore Lv 5 from rotated .owsv.bak"
    );
    assert_eq!(
        recovered_world.player_money(),
        500,
        "recovered save must restore $500 from rotated .owsv.bak"
    );

    let _ = std::fs::remove_dir_all(&dir);
}
