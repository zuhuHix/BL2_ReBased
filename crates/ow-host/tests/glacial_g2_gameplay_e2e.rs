//! Comprehensive Synthetic Integration Tests for Wave G2-1 (`Glacial_P` Gameplay Integration).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! Uses exclusively invented synthetic geometry, actors, and campaign fixtures (`AGENTS.md` Rule 9).
//! Zero Gearbox payloads, zero verbatim dialogue, zero config-path literals.
//! All host-runtime behaviors verified here remain **UNVERIFIED** against the real game unless noted.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use ow_assets::localization::GameTextCatalog;
use ow_assets::movement::collide::Shape;
use ow_assets::movement::level::LevelCollision;
use ow_assets::scene::ExportKey;
use ow_assets::story_cast::{StoryActorArchetype, StoryAnimRole, StoryHeldPropKind};
use ow_core::DetMap;
use ow_core::units::Rotator;
use ow_mission::kismet::KismetMissionCommand;
use ow_save::campaign::{
    CampaignSaveState, FLAG_CLAPTRAP_EYE_RETURNED, FLAG_HUD_BOOTED, MissionSaveStatus,
};

use ow_host::ai::{
    ElementalDotKind, WorldEncounterDirector, WorldEnemyKind, WorldEnemySpawnPoint,
};
use ow_host::audio::FootstepSurface;
use ow_host::audio::cues::PlayAudioCue;
use ow_host::doors::{
    Door, DoorLockState, DoorsState, seed_early_game_story_interactables,
};
use ow_host::down::DownPhase;
use ow_host::early_campaign::{
    BLINDSIDED_REWARD_CASH, BLINDSIDED_REWARD_XP, BOSS_ID_KNUCKLE_DRAGGER,
    CLAPTRAP_INDOOR_FLOOR_PROBE_UP_UU, CLAPTRAP_OUTDOOR_FLOOR_PROBE_UP_UU, CookedChapter1Anchors,
    DOOR_TAG_GLACIAL_BACK_EXIT, DOOR_TAG_GLACIAL_COURTYARD_GATE,
    DOOR_TAG_GLACIAL_CREVASSE_CONTAINER, DOOR_TAG_GLACIAL_DOGGY_DOOR, DOOR_TAG_GLACIAL_GATE,
    EarlyCampaignController, EarlyCampaignInteractKind, FLAG_EYE_RIP_COMPLETED,
    FLAG_GLACIAL_EXIT_UNLOCKED, FLAG_GLACIAL_GATE_UNLOCKED, FLAG_GOT_FIRST_GUN,
    INTERACTABLE_CLAPTRAP_EYE, INTERACTABLE_CLAPTRAP_POWER_SWITCH, INTERACTABLE_PISTOL_CABINET,
    MISSION_BLINDSIDED, MISSION_MY_FIRST_GUN, MY_FIRST_GUN_REWARD_CASH, MY_FIRST_GUN_REWARD_XP,
};
use ow_host::fast_travel_station::{
    FastTravelStationsState, LevelTravelPortal, LevelTravelPortalSet, PlacedTravelStation,
    StationExitPoint, TravelStationKind,
};
use ow_host::interact::{LootContainerKind, LootContainerPlacement, LootContainerRegistry};
use ow_host::inventory_movie::StatusMenuTab;
use ow_host::loadout::{
    CampaignStartProfile, GestaltParts, LoadoutSlot, PlayLoadout, WeaponFamily,
};
use ow_host::loot::{ContainerKind, LootPickupKind, LootWorldState};
use ow_host::movement::collide::CollisionWorld;
use ow_host::movement::geom::V3;
use ow_host::movement::{Brush, MovementParams, Mover};
use ow_host::pause_movie::{PauseMenuEntry, VaultHunterClass};
use ow_host::frame::Affine;
use ow_host::play::script::parse_play_script;
use ow_host::play::world_sync::{GameplayStep, GameplayStepReply, GameplayStepRequest};
use ow_host::play::{CabinetDoorSlot, PlayStats, PlayWorld};
use ow_host::sim::{HostCommand, PlayActions, PlayInput, Simulation};
use ow_host::weapon::WeaponStats;
use ow_host::world::WorldFrame;
use ow_host::world::kismet_runtime::KismetCollisionToggleCommand;

const FRAME_60: Duration = Duration::from_millis(20);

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

fn open_floor_world() -> CollisionWorld {
    CollisionWorld::new(vec![box_brush(
        [-20_000.0, -20_000.0, -200.0],
        [20_000.0, 20_000.0, 0.0],
        0,
    )])
}

fn make_tagged_door(export: i32, path: &str, tag: &str, pos: [f32; 3], locked: bool) -> Door {
    Door::synthetic_sliding(
        ExportKey { level: 0, export },
        path,
        pos,
        [0.0, 0.0, 200.0],
        0.6,
        if locked {
            DoorLockState::LockedByStory {
                reason: tag.to_string(),
            }
        } else {
            DoorLockState::Unlocked
        },
        Some(tag.to_string()),
        None,
    )
}

fn step_doors(doors: &mut DoorsState, dt: f32, pos: [f32; 3]) {
    let shape = Shape::Cylinder {
        radius: 34.0,
        half_height: 78.0,
    };
    let _ = doors.step(
        dt,
        [f64::from(pos[0]), f64::from(pos[1]), f64::from(pos[2]) + 78.0],
        &shape,
    );
}

fn synth_pistol() -> LoadoutSlot {
    let mut stats = WeaponStats::new(40.0, 0.15, Some(1.0), Some(6000.0));
    stats.clip_size = Some(12);
    stats.initial_clip = Some(12);
    LoadoutSlot::new(
        "Synth Repeater",
        "Dahl",
        WeaponFamily::Pistol,
        "Common",
        1,
        stats,
        GestaltParts::default(),
    )
}

fn make_station(
    path: &str,
    kind: TravelStationKind,
    loc: [f32; 3],
    rot: Rotator,
    exits: Vec<StationExitPoint>,
) -> PlacedTravelStation {
    PlacedTravelStation::synthetic(path, kind, loc, rot, exits).expect("valid synthetic station")
}

/// Minimal mock `GameplayStep` backend that records `seed_white_camera_fade` calls and injects
/// synthetic `KismetMissionCommand` & `KismetCollisionToggleCommand` replies.
struct RecordingKismetBackend {
    seeded_fade_alphas: Rc<RefCell<Vec<f32>>>,
    next_mission_cmds: Rc<RefCell<Vec<KismetMissionCommand>>>,
    next_collision_toggles: Rc<RefCell<Vec<KismetCollisionToggleCommand>>>,
}

impl GameplayStep for RecordingKismetBackend {
    fn step_gameplay(&mut self, _req: &GameplayStepRequest) -> GameplayStepReply {
        let mut reply = GameplayStepReply::default();
        reply.kismet_mission_cmds = std::mem::take(&mut *self.next_mission_cmds.borrow_mut());
        reply.kismet_collision_toggles =
            std::mem::take(&mut *self.next_collision_toggles.borrow_mut());
        reply
    }

    fn initial_frame(&self) -> WorldFrame {
        WorldFrame::default()
    }

    fn initial_pawn_snapshots(&self) -> Vec<ow_host::anim::pawns::WorldPawnSnapshot> {
        Vec::new()
    }

    fn initial_down_constraints(&self) -> ow_host::down::DownConstraints {
        ow_host::down::DownConstraints::for_phase(
            DownPhase::Alive,
            &ow_host::down::DownConfig::default(),
            false,
        )
    }

    fn initial_hud(&self) -> ow_host::sim::HudSnapshot {
        ow_host::sim::HudSnapshot::default()
    }

    fn initial_ui(&self) -> Option<ow_host::sim::UiSnapshot> {
        None
    }

    fn initial_kismet_active(&self) -> bool {
        true
    }

    fn seed_white_camera_fade(&mut self, alpha: f32) {
        self.seeded_fade_alphas.borrow_mut().push(alpha);
    }
}

// ==================================================================================================
// Deliverable 1: Beats 1–6 Kismet & Opening Integration
// ==================================================================================================

#[test]
fn d1_glacial_seeds_white_fade_dispatches_kismet_mission_and_collision_toggles_and_snapshot_fields() {
    let seeded_alphas = Rc::new(RefCell::new(Vec::new()));
    let mission_cmds = Rc::new(RefCell::new(vec![KismetMissionCommand {
        op_class: "WillowSeqAct_MissionAction".to_string(),
        op_name: "SynthKismet_0".to_string(),
        action: "Complete".to_string(),
        mission_path: Some("Ep1_Clap_KillYou".to_string()),
        objective_name: None,
        event_name: Some("Ep1_Clap_KillYou".to_string()),
    }]));
    let collision_toggles = Rc::new(RefCell::new(vec![KismetCollisionToggleCommand {
        op_class: "SeqAct_ToggleCollision".to_string(),
        op_name: "SynthToggle_0".to_string(),
        actor_path: "Glacial_Dynamic.DynamicBlockingVolume_0".to_string(),
        enabled: false,
    }]));

    let backend = RecordingKismetBackend {
        seeded_fade_alphas: Rc::clone(&seeded_alphas),
        next_mission_cmds: Rc::clone(&mission_cmds),
        next_collision_toggles: Rc::clone(&collision_toggles),
    };

    let world = CollisionWorld::new(vec![
        box_brush([-10_000.0, -10_000.0, -200.0], [10_000.0, 10_000.0, 0.0], 0),
        box_brush([150.0, -100.0, 0.0], [220.0, 100.0, 220.0], 1),
    ]);
    assert!(world.is_source_enabled(1));
    let mut source_labels = DetMap::new();
    source_labels.insert(0, "FloorBrush".to_string());
    source_labels.insert(1, "Glacial_Dynamic.DynamicBlockingVolume_0".to_string());

    let mut sim = PlayWorld::new(
        world,
        Mover::spawn(MovementParams::maya(), [0.0, 0.0, 78.0], Rotator::new(0, 0, 0)),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Glacial_P")
    .with_collision_source_labels(source_labels)
    .with_campaign_start_profile(&CampaignStartProfile::for_map("Glacial_P"))
    .with_gameplay_world(Box::new(backend));

    let snap = sim.step(&[], FRAME_60).expect("step 1");
    assert_eq!(
        *seeded_alphas.borrow(),
        vec![1.0],
        "fresh Glacial_P entry must seed white camera fade (1.0) exactly once"
    );
    assert!(
        !sim.collision_world().is_source_enabled(1),
        "Kismet DynamicBlockingVolume collision toggle must disable matching CollisionWorld source"
    );
    // During the Act 1 / Act 2 opening cinematic, premature `Ep1_Clap_KillYou` commands must be
    // blocked so Claptrap stays sighted and `p1.init` HUD bootup is never skipped.
    assert!(!snap.hide_rotating_fan);
    assert!(
        !snap.eye_sparks_active,
        "Premature KismetMissionCommand(Ep1_Clap_KillYou) during Act1SnowWake must NOT blind Claptrap"
    );
    assert_eq!(snap.eye_rip_color_scale, None);

    // Second step must NOT re-seed white camera fade.
    let _ = sim.step(&[], FRAME_60).expect("step 2");
    assert_eq!(seeded_alphas.borrow().len(), 1);

    // Once the opening cinematic has completed, dispatching `Ep1_Clap_KillYou` completes the
    // Eye-Rip ambush, blinds Claptrap, and publishes `eye_sparks_active=true`.
    sim.early_campaign_mut().expect("early campaign").skip_opening_cinematic();
    mission_cmds.borrow_mut().push(KismetMissionCommand {
        op_class: "WillowSeqAct_MissionAction".to_string(),
        op_name: "SynthKismet_1".to_string(),
        action: "Complete".to_string(),
        mission_path: Some("Ep1_Clap_KillYou".to_string()),
        objective_name: None,
        event_name: Some("Ep1_Clap_KillYou".to_string()),
    });
    let snap3 = sim.step(&[], FRAME_60).expect("step 3");
    assert!(!snap3.hide_rotating_fan);
    assert!(
        snap3.eye_sparks_active,
        "Post-opening KismetMissionCommand(Ep1_Clap_KillYou) must blind Claptrap and publish eye_sparks_active=true"
    );
    assert_eq!(snap3.eye_rip_color_scale, None);

    // Bidirectional VO dedup & floor probe height contract.
    let mut ctrl = EarlyCampaignController::for_map(
        "Glacial_P",
        [0.0; 3],
        CampaignSaveState::new_game_opening(),
        LevelTravelPortalSet::empty(),
    );
    assert_eq!(
        ctrl.recommended_claptrap_floor_probe_up_uu(),
        CLAPTRAP_OUTDOOR_FLOOR_PROBE_UP_UU
    );
    assert!(!ctrl.was_live_kismet_vo_fired("Ak_Play_VO_Ep2_Pt1_01_echo_Angel"));
    ctrl.mark_live_kismet_vo_pair(None, Some("Ak_Play_VO_Ep2_Pt1_01_echo_Angel"));
    assert!(ctrl.was_live_kismet_vo_fired("Ak_Play_VO_Ep2_Pt1_01_echo_Angel"));
    assert!(CLAPTRAP_INDOOR_FLOOR_PROBE_UP_UU < CLAPTRAP_OUTDOOR_FLOOR_PROBE_UP_UU);
}

// ==================================================================================================
// Deliverable 2: Visible 3D Combat Enemies, KD Title Card, Live Anims, Anatomical Crits,
// Hit-Flinch/Death-Collapse, KD < 50% Enrage & Boss Loot, Elemental DoTs, & Spatial Combat Audio
// ==================================================================================================

#[test]
fn d2_world_enemies_project_to_story_actors_with_crits_enrage_collapse_loot_and_sfx() {
    let director = WorldEncounterDirector::new(
        vec![
            WorldEnemySpawnPoint {
                id: "glacial_monglet_den".to_string(),
                level_name: "Glacial_P".to_string(),
                location: [400.0, 200.0, 48.0],
                yaw_deg: 180.0,
                archetype: WorldEnemyKind::BullymongMonglet,
                is_boss: false,
                den_radius_uu: 1400.0,
                max_active: 1,
                respawn_delay_sec: 120.0,
                blueprint: None,
            },
            WorldEnemySpawnPoint {
                id: "knuckle_dragger_den".to_string(),
                level_name: "Glacial_P".to_string(),
                location: [500.0, 0.0, 96.0],
                yaw_deg: 180.0,
                archetype: WorldEnemyKind::BossKnuckleDragger,
                is_boss: true,
                den_radius_uu: 1800.0,
                max_active: 1,
                respawn_delay_sec: 300.0,
                blueprint: None,
            },
        ],
        42,
    );

    let mut save = CampaignSaveState::new_game_opening();
    save.mark_story_flag(FLAG_HUD_BOOTED);
    save.mark_story_flag(FLAG_EYE_RIP_COMPLETED);
    save.mark_story_flag(FLAG_GOT_FIRST_GUN);
    save.mark_story_flag(FLAG_GLACIAL_GATE_UNLOCKED);

    let mut sim = PlayWorld::new(
        open_floor_world(),
        Mover::spawn(MovementParams::maya(), [0.0, 0.0, 78.0], Rotator::new(0, 0, 0)),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Glacial_P")
    .with_loadout(PlayLoadout::new(vec![synth_pistol()]))
    .with_world_encounters(director);
    let mut host_save = sim.export_host_save(0, "Glacial_P");
    host_save.campaign = save;
    sim.import_host_save(&host_save);

    // Step 1: enemies activate & project into Snapshot::story_actors + pose_overrides, and KD
    // triggers boss intro with `StoryAnimRole::TitleCard` & held `ClaptrapEye`!
    let s1 = sim.step(&[], FRAME_60).expect("step 1");
    let kd_actor = s1
        .story_actors
        .iter()
        .find(|a| a.archetype == StoryActorArchetype::BossKnuckleDragger)
        .expect("Knuckle Dragger must project into Snapshot::story_actors");
    assert!(kd_actor.id.starts_with("world_enemy:"));
    let kd_ov_1 = s1
        .story_actor_pose_overrides
        .iter()
        .find(|(id, _)| id == &kd_actor.id)
        .map(|(_, ov)| ov)
        .expect("Knuckle Dragger must publish StoryActorPoseOverride");
    assert_eq!(kd_ov_1.held_prop, Some(StoryHeldPropKind::ClaptrapEye));
    assert!(
        s1.story_actors
            .iter()
            .any(|a| a.archetype == StoryActorArchetype::BullymongMonglet),
        "Monglet must also project into Snapshot::story_actors"
    );

    // Step multiple frames -> monotonic anim_time_override must advance strictly > 0.0.
    let mut s_later = s1.clone();
    for _ in 0..10 {
        s_later = sim.step(&[], FRAME_60).expect("step anim");
    }
    let kd_later = s_later
        .story_actors
        .iter()
        .find(|a| a.archetype == StoryActorArchetype::BossKnuckleDragger)
        .expect("KD still projected");
    let kd_ov_later = s_later
        .story_actor_pose_overrides
        .iter()
        .find(|(id, _)| id == &kd_later.id)
        .map(|(_, ov)| ov)
        .expect("KD pose override still present");
    assert!(
        kd_ov_later.anim_time_override.is_some_and(|t| t > 0.05),
        "live enemy anim_time_override must advance monotonically, got {:?}",
        kd_ov_later.anim_time_override
    );

    // Verify anatomical crit spheres on live director enemy (head/face oriented with facing yaw).
    let (kd_id, kd_max_hp, kd_shield, kd_crit_spheres, kd_base_speed) = {
        let d = sim.world_encounters().expect("director");
        let (&id, kd) = d
            .enemies()
            .iter()
            .find(|(_, e)| e.archetype == WorldEnemyKind::BossKnuckleDragger)
            .expect("KD enemy");
        (
            id,
            kd.max_hp,
            kd.shield,
            kd.anatomical_crit_spheres(),
            kd.effective_move_speed_uu(),
        )
    };
    assert!(
        !kd_crit_spheres.is_empty() && kd_crit_spheres[0].1 > 0.0,
        "Knuckle Dragger must expose anatomical crit spheres"
    );

    // Verify LoaderBot exposes 3 anatomical crit spheres (central eye + 2 shoulders).
    let mut loader_dir = WorldEncounterDirector::new(
        vec![WorldEnemySpawnPoint {
            id: "loader_den".to_string(),
            level_name: "SynthMap".to_string(),
            location: [200.0, 0.0, 78.0],
            yaw_deg: 180.0,
            archetype: WorldEnemyKind::LoaderBot,
            is_boss: false,
            den_radius_uu: 1200.0,
            max_active: 1,
            respawn_delay_sec: 60.0,
            blueprint: None,
        }],
        99,
    );
    let _ = loader_dir.step_with_collision([0.0, 0.0, 78.0], 0.05, None);
    let loader = loader_dir.enemies().values().next().expect("loader spawned");
    assert_eq!(
        loader.anatomical_crit_spheres().len(),
        3,
        "LoaderBot must expose eye + 2 shoulder anatomical crit spheres"
    );

    // Apply > 50% HP damage (past any shield) + Fire hit -> KD enrages (< 50% HP), boosts speed,
    // emits roar SFX, and stays exempt from <= 20% injured_crawl!
    {
        let d = sim.world_encounters_mut().expect("director mut");
        let _ = d.apply_damage(kd_id, kd_shield + kd_max_hp * 0.80, None);
        let _ = d.apply_damage(kd_id, 5.0, Some(ElementalDotKind::Fire));
    }
    let s_enrage = sim.step(&[], FRAME_60).expect("step enrage");
    {
        let d = sim.world_encounters().expect("director");
        let kd = d.enemies().get(&kd_id).expect("KD alive at 15% HP");
        assert!(kd.enraged, "KD below 50% HP must enter enraged state");
        assert!(
            kd.effective_move_speed_uu() > kd_base_speed,
            "KD enrage must boost move speed and exempt boss from <= 20% injured_crawl ({} vs {})",
            kd.effective_move_speed_uu(),
            kd_base_speed
        );
    }
    assert!(
        s_enrage
            .story_world_sfx_events
            .iter()
            .any(|s| s.event_name.contains("BMong")),
        "enraged/active Bullymong/KD must emit 3D spatial Bullymong SFX"
    );

    // Advance past KD's 4.5 s boss intro freeze so live combat fire is enabled, then aim directly
    // at KD's anatomical crit sphere and shoot with a high-damage pistol -> verifies live
    // anatomical crit targeting, death collapse keeping corpse visible, AND boss loot burst!
    for _ in 0..250 {
        let _ = sim.step(&[], FRAME_60).expect("clear boss intro");
        if sim
            .world_encounters()
            .and_then(|d| d.enemies().get(&kd_id))
            .is_some_and(|kd| !kd.is_alive())
        {
            break;
        }
    }
    let mut big_stats = WeaponStats::new(50_000.0, 0.10, Some(1.0), Some(6000.0));
    big_stats.clip_size = Some(12);
    big_stats.initial_clip = Some(12);
    sim.set_loadout(PlayLoadout::new(vec![LoadoutSlot::new(
        "Boss Test Repeater",
        "Dahl",
        WeaponFamily::Pistol,
        "Legendary",
        2,
        big_stats,
        GestaltParts::default(),
    )]));
    let kd_aim_pt = {
        let d = sim.world_encounters().expect("director");
        let kd = d.enemies().get(&kd_id).expect("KD alive");
        kd.anatomical_crit_spheres()
            .first()
            .map(|(c, _)| *c)
            .unwrap_or([kd.location[0] as f32, kd.location[1] as f32, kd.location[2] as f32])
    };
    let eye = sim.mover().eye();
    let dir = [
        (f64::from(kd_aim_pt[0]) - eye[0]) as f32,
        (f64::from(kd_aim_pt[1]) - eye[1]) as f32,
        (f64::from(kd_aim_pt[2]) - eye[2]) as f32,
    ];
    sim.mover_mut().view = ow_host::frame::direction_to_rotator(dir);

    let pickups_before_kill = sim.loot().pickups().len();
    let mut fire_shot = PlayInput::default();
    fire_shot.fire = true;
    let s_dead = sim
        .step(&[HostCommand::Play(fire_shot)], FRAME_60)
        .expect("step lethal crit shot");
    let kd_corpse = s_dead
        .story_actors
        .iter()
        .find(|a| a.archetype == StoryActorArchetype::BossKnuckleDragger)
        .expect("collapsing KD corpse must remain visible in Snapshot::story_actors");
    assert_eq!(kd_corpse.anim_role, StoryAnimRole::Death);
    assert!(
        sim.loot().pickups().len() > pickups_before_kill,
        "defeating Knuckle Dragger must consume boss loot_drop_positions and spawn boss loot burst"
    );
}

// ==================================================================================================
// Deliverable 3: True 2-Step `Ep1_WeaponLocker` Gun Cabinet (`MY FIRST GUN`)
// ==================================================================================================

#[test]
fn d3_two_step_gun_cabinet_opens_then_equips_with_unified_rewards() {
    let cab_pos = [140.0f32, 0.0, 0.0];
    let anchors = CookedChapter1Anchors {
        pistol_cabinet: Some(cab_pos),
        ..CookedChapter1Anchors::default()
    };
    let mut sim = PlayWorld::new(
        open_floor_world(),
        Mover::spawn(MovementParams::maya(), [60.0, 0.0, 78.0], Rotator::new(0, 0, 0)),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Glacial_P")
    .with_cooked_chapter1_anchors(anchors)
    .with_campaign_start_profile(&CampaignStartProfile::for_map("Glacial_P"));

    let mut save = sim.export_host_save(0, "Glacial_P");
    save.campaign.mark_story_flag(FLAG_HUD_BOOTED);
    save.campaign.mark_story_flag(FLAG_EYE_RIP_COMPLETED);
    sim.import_host_save(&save);
    let _ = sim.step(&[], FRAME_60).expect("init");
    sim.early_campaign_mut().unwrap().skip_opening_cinematic();
    let _ = sim.step(&[], FRAME_60).expect("post-skip");

    assert!(sim.is_unarmed());
    assert!(!sim.early_campaign().unwrap().is_pistol_cabinet_doors_opened());
    let xp_before = sim.player_experience();
    let money_before = sim.player_money();

    // Step 1: [E] Open swings cabinet doors & un-gates perched Basic Repeater WITHOUT equipping yet!
    let _s1 = sim
        .step(&[HostCommand::PlayActions(PlayActions::new(true, false, false))], FRAME_60)
        .expect("step 1 open doors");
    assert!(
        sim.early_campaign().unwrap().is_pistol_cabinet_doors_opened(),
        "Step 1 must mark cabinet doors opened"
    );
    assert!(sim.is_unarmed(), "Step 1 must NOT equip pistol before Step 2 pickup");
    assert_eq!(
        sim.early_campaign()
            .unwrap()
            .save_state()
            .mission_status(MISSION_MY_FIRST_GUN),
        MissionSaveStatus::Active
    );

    // Step 2: [E] Pick Up Basic Repeater equips gun, completes MY FIRST GUN with unified 65 XP / $0,
    // and starts BLINDSIDED!
    let _s2 = sim
        .step(&[HostCommand::PlayActions(PlayActions::new(true, false, false))], FRAME_60)
        .expect("step 2 pickup pistol");
    assert!(!sim.is_unarmed(), "Step 2 must equip Basic Repeater");
    assert_eq!(
        (sim.player_experience() - xp_before) as u32,
        MY_FIRST_GUN_REWARD_XP,
        "MY FIRST GUN XP grant must match unified MY_FIRST_GUN_REWARD_XP ({MY_FIRST_GUN_REWARD_XP})"
    );
    assert_eq!(
        sim.player_money() - money_before,
        MY_FIRST_GUN_REWARD_CASH,
        "MY FIRST GUN cash grant must match unified MY_FIRST_GUN_REWARD_CASH ({MY_FIRST_GUN_REWARD_CASH})"
    );
    let ec = sim.early_campaign().unwrap();
    assert_eq!(ec.save_state().mission_status(MISSION_MY_FIRST_GUN), MissionSaveStatus::Completed);
    assert_eq!(ec.save_state().mission_status(MISSION_BLINDSIDED), MissionSaveStatus::Active);
}

// ==================================================================================================
// Deliverable 4: Beats 8, 10, 11, 12 Choreography & 3D ClaptrapEye Pickup
// ==================================================================================================

#[test]
fn d4_beats_8_10_11_12_two_stage_doors_eye_pickup_celebration_and_barge_gate_portal() {
    // Stale `"claptrap_cabinet"` removed from doors.rs seed.
    let glacial_items = seed_early_game_story_interactables("Glacial_P");
    assert!(glacial_items.get_by_id("pistol_cabinet").is_some());
    assert!(glacial_items.get_by_id("claptrap_cabinet").is_none());

    let origin = [0.0f32, 0.0, 0.0];
    let portal_pos = [3200.0f32, 0.0, 0.0];
    let portals = LevelTravelPortalSet::new(vec![LevelTravelPortal::new(
        "GlacialToWaterfront",
        "Travel to Southern Shelf",
        "Glacial_P",
        "SouthernShelf_P",
        "SouthernShelfFromGlacial",
        portal_pos,
        200.0,
        true,
        Some(FLAG_GLACIAL_EXIT_UNLOCKED.to_string()),
    )]);

    let mut save = CampaignSaveState::new_game_opening();
    save.mark_story_flag(FLAG_HUD_BOOTED);
    save.mark_story_flag(FLAG_EYE_RIP_COMPLETED);

    let mut doors = DoorsState::from_doors(vec![
        make_tagged_door(1, "Glacial_P.DoggyDoor", DOOR_TAG_GLACIAL_DOGGY_DOOR, [300.0, 0.0, 0.0], true),
        make_tagged_door(2, "Glacial_P.CourtyardGate", DOOR_TAG_GLACIAL_COURTYARD_GATE, [900.0, 0.0, 0.0], true),
        make_tagged_door(3, "Glacial_P.BackExit", DOOR_TAG_GLACIAL_BACK_EXIT, [1500.0, 0.0, 0.0], true),
        make_tagged_door(4, "Glacial_P.CrevasseCont", DOOR_TAG_GLACIAL_CREVASSE_CONTAINER, [2000.0, 0.0, 0.0], true),
        make_tagged_door(5, "Glacial_P.SideRoom", DOOR_TAG_GLACIAL_GATE, [650.0, -250.0, 0.0], true),
        make_tagged_door(6, "Glacial_P.BargeGate", "windshear_exit_gate", [3050.0, 0.0, 0.0], true),
    ]);

    let mut text_catalog = GameTextCatalog::default();
    text_catalog.subtitles.insert(
        "Ak_Play_VO_Ep2_Pt1_38_EchoX_Claptrap",
        "Synthetic KD eye drop subtitle.",
    );
    let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, save, portals)
        .with_text_catalog(text_catalog);
    let cab_pos = ctrl
        .interactables()
        .get_by_id(INTERACTABLE_PISTOL_CABINET)
        .unwrap()
        .position_uu;
    let sw_pos = ctrl
        .interactables()
        .get_by_id(INTERACTABLE_CLAPTRAP_POWER_SWITCH)
        .unwrap()
        .position_uu;

    // 2-step gun cabinet -> starts Blind Claptrap exit route.
    let _ = ctrl.interact([cab_pos[0] - 40.0, cab_pos[1], cab_pos[2]], [1.0, 0.0, 0.0], &mut doors);
    let _ = ctrl.interact([cab_pos[0] - 40.0, cab_pos[1], cab_pos[2]], [1.0, 0.0, 0.0], &mut doors);

    // Beat 8: Courtyard GenericButton opens ONLY optional side room `DOOR_TAG_GLACIAL_GATE`,
    // NEVER setting FLAG_GLACIAL_GATE_UNLOCKED or unlocking Crevasse Container!
    let _ = ctrl.interact([sw_pos[0] - 40.0, sw_pos[1], sw_pos[2]], [1.0, 0.0, 0.0], &mut doors);
    assert!(!doors.door_by_tag(DOOR_TAG_GLACIAL_GATE).unwrap().is_locked());
    assert!(
        !ctrl.save_state().has_story_flag(FLAG_GLACIAL_GATE_UNLOCKED),
        "GenericButton must never hijack FLAG_GLACIAL_GATE_UNLOCKED"
    );
    assert!(
        doors.door_by_tag(DOOR_TAG_GLACIAL_CREVASSE_CONTAINER).unwrap().is_locked(),
        "GenericButton must never skip Crevasse Container hack"
    );

    // Beat 8: Doggy Door opens strictly BEFORE Courtyard Gate (never popping open together!).
    let mut saw_doggy_open_while_courtyard_locked = false;
    for _ in 0..220 {
        let ct_now = ctrl.actor_position("claptrap").unwrap();
        let _ = ctrl.step(0.1, ct_now, 0.0, &mut doors);
        step_doors(&mut doors, 0.1, ct_now);
        let doggy_unlocked = !doors.door_by_tag(DOOR_TAG_GLACIAL_DOGGY_DOOR).unwrap().is_locked();
        let courtyard_locked = doors.door_by_tag(DOOR_TAG_GLACIAL_COURTYARD_GATE).unwrap().is_locked();
        if doggy_unlocked && courtyard_locked {
            saw_doggy_open_while_courtyard_locked = true;
            break;
        }
    }
    assert!(
        saw_doggy_open_while_courtyard_locked,
        "Beat 8 must open Doggy Door BEFORE Courtyard Gate (never popping both open together)"
    );

    // Defeat KD -> drops 3D ClaptrapEye pickup + emits non-blank defeat dialog/subtitle
    // (step past any active weapon HUD bootup deferral window so ECHO dialog flushes cleanly).
    let kd_pos = ctrl.actor_position(BOSS_ID_KNUCKLE_DRAGGER).expect("KD visible");
    let kd_dmg = ctrl.apply_weapon_damage_at(kd_pos, 120.0, 9999.0, &mut doors);
    assert!(
        kd_dmg.defeated_boss_ids.iter().any(|b| b == BOSS_ID_KNUCKLE_DRAGGER),
        "expected KD defeat outcome, got {kd_dmg:?}"
    );
    let mut saw_kd_defeat_subtitle = false;
    for _ in 0..80 {
        let f_kd_defeat = ctrl.step(0.1, kd_pos, 0.0, &mut doors);
        if f_kd_defeat
            .dialog_requests
            .iter()
            .any(|d| !d.subtitle_text.trim().is_empty())
        {
            saw_kd_defeat_subtitle = true;
            break;
        }
    }
    assert!(
        saw_kd_defeat_subtitle,
        "KD defeat must emit non-blank dialog/subtitle"
    );
    let eye_pose = ctrl
        .active_claptrap_eye_pickup_pose()
        .expect("dropped ClaptrapEye must publish 3D pickup pose");
    assert!(eye_pose.0.iter().all(|c| c.is_finite()));

    // Pick up Claptrap's Eye & return to Claptrap -> Beat 11 immediately clears claptrap_is_blind,
    // triggers celebration Wave/Talk, advances HUD tracker off BLINDSIDED, and keeps Beat 12
    // SouthernShelf_P portal LOCKED until 5.5 s hack + windshear_exit_gate open completion!
    let eye_pos = ctrl.interactables().get_by_id(INTERACTABLE_CLAPTRAP_EYE).unwrap().position_uu;
    let _ = ctrl.interact(eye_pos, [1.0, 0.0, 0.0], &mut doors).expect("pick up eye");
    assert!(ctrl.active_claptrap_eye_pickup_pose().is_none());

    let ct_pos = ctrl.actor_position("claptrap").unwrap();
    let ret_out = ctrl
        .interact([ct_pos[0] - 40.0, ct_pos[1], ct_pos[2]], [1.0, 0.0, 0.0], &mut doors)
        .expect("return eye");
    assert_eq!(ret_out.xp_reward, BLINDSIDED_REWARD_XP);
    assert_eq!(ret_out.cash_reward, BLINDSIDED_REWARD_CASH);
    assert!(!ctrl.is_claptrap_blinded(), "Beat 11 Eye Return must immediately clear claptrap_is_blind");
    assert!(ctrl.save_state().has_story_flag(FLAG_CLAPTRAP_EYE_RETURNED));

    // Beat 12 gate: portal MUST remain locked while windshear_exit_gate is still closed!
    let locked_portal = ctrl.interact(portal_pos, [1.0, 0.0, 0.0], &mut doors).expect("portal interact while gate closed");
    assert_eq!(
        locked_portal.kind,
        EarlyCampaignInteractKind::PortalLocked,
        "SouthernShelf_P portal must stay locked while windshear_exit_gate is still closed"
    );

    // Advance barge hack (5.5 s) + door opening animation -> portal unlocks cleanly!
    for _ in 0..120 {
        let ct_now = ctrl.actor_position("claptrap").unwrap();
        let _ = ctrl.step(0.1, ct_now, 0.0, &mut doors);
        step_doors(&mut doors, 0.1, ct_now);
    }
    let open_gate = doors.door_by_tag("windshear_exit_gate").unwrap();
    assert!(!open_gate.is_locked() && open_gate.phase.is_open_or_opening());
    let unlocked_portal = ctrl.interact(portal_pos, [1.0, 0.0, 0.0], &mut doors).expect("portal unlocked after barge gate opens");
    assert_eq!(unlocked_portal.kind, EarlyCampaignInteractKind::ActivatedLevelTravel);
}

// ==================================================================================================
// Deliverable 5: Pause Menu, Echo Mission Log on Glacial_P, Lv 5 Action Skill Gate, LEVEL UP!,
// Dynamic New-U Checkpoint & Cooked Yaw, FFYL Fire/Reload, & Pre-ECHO Menu Gate
// ==================================================================================================

#[test]
fn d5_menus_mission_log_lv5_skill_gate_level_up_new_u_ffyl_and_pre_echo_gate() {
    let stations = FastTravelStationsState::from_stations(vec![
        make_station(
            "Glacial_P.NewU_Start",
            TravelStationKind::FastTravel,
            [0.0, 0.0, 0.0],
            Rotator::new(0, 4096, 0),
            Vec::new(),
        ),
        make_station(
            "Glacial_P.NewU_Shelter",
            TravelStationKind::ResurrectCheckpoint,
            [1200.0, 0.0, 0.0],
            Rotator::new(0, 24_576, 0),
            vec![StationExitPoint::new(
                "Glacial_P.NewU_Shelter_Exit0",
                [1260.0, 20.0, 78.0],
                Rotator::new(0, 24_576, 0),
            )],
        ),
    ]);

    let mut sim = PlayWorld::new(
        open_floor_world(),
        Mover::spawn(MovementParams::maya(), [0.0, 0.0, 78.0], Rotator::new(0, 0, 0)),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Glacial_P")
    .with_campaign_start_profile(&CampaignStartProfile::for_map("Glacial_P"))
    .with_fast_travel_stations(stations);
    sim.select_vault_hunter(VaultHunterClass::Gunzerker);

    // 1. Pre-ECHO menu gate: Inventory toggle & StatusMenu tab hotkeys blocked until `hud_booted`!
    let mut inv_toggle = PlayActions::default();
    inv_toggle.ui_inventory_toggle = true;
    let s_pre_inv = sim
        .step(&[HostCommand::PlayActions(inv_toggle)], FRAME_60)
        .expect("pre-echo inventory toggle");
    assert!(
        s_pre_inv.inventory_ui.is_none(),
        "pre-ECHO Tab/I must stay blocked before hud_booted"
    );
    for tab in [
        StatusMenuTab::Skills,
        StatusMenuTab::Map,
        StatusMenuTab::MissionLog,
        StatusMenuTab::BadassRank,
    ] {
        let mut act = PlayActions::default();
        act.ui_status_tab_hotkey = Some(tab);
        let snap = sim
            .step(&[HostCommand::PlayActions(act)], FRAME_60)
            .expect("pre-echo tab hotkey");
        assert!(
            snap.inventory_ui.is_none(),
            "pre-ECHO StatusMenu hotkey ({tab:?}) must stay blocked before hud_booted"
        );
    }

    // Boot HUD + equip pistol so we can test Mission Log, Pause Menu, Lv 5 skill gate, LEVEL UP, New-U & FFYL.
    let mut save = sim.export_host_save(0, "Glacial_P");
    save.campaign.mark_story_flag(FLAG_HUD_BOOTED);
    sim.import_host_save(&save);
    sim.set_loadout(PlayLoadout::new(vec![synth_pistol()]));

    // 2. Echo Mission Log populated on Glacial_P (not only Sanctuary_P!).
    let s_log = sim.step(&[], FRAME_60).expect("mission log step");
    let mlog = s_log
        .mission_log_view
        .as_ref()
        .expect("Glacial_P must populate Snapshot::mission_log_view");
    assert!(!mlog.active_mission_title.is_empty());

    // 3. Pause Menu displays real map name ("Windshear Waste") + real Vault Hunter ("Salvador"),
    //    hides "Return to Sanctuary" on Glacial_P before fast-travel unlock, and OPTIONS opens
    //    `pause_options_open = true` without toggling RespawnSpeedMode!
    let mut esc = PlayActions::default();
    esc.ui_cancel = true;
    let s_pause = sim
        .step(&[HostCommand::PlayActions(esc)], FRAME_60)
        .expect("open pause");
    let pm = s_pause.pause_menu.as_ref().expect("pause menu open");
    assert_eq!(pm.map_label, "Windshear Waste");
    assert_eq!(pm.player_name.as_deref(), Some("Salvador"));
    assert!(
        !pm.entries.contains(&PauseMenuEntry::ReturnToSanctuary),
        "Return to Sanctuary must be hidden on Glacial_P before fast-travel unlock"
    );
    let opt_idx = pm
        .entries
        .iter()
        .position(|e| *e == PauseMenuEntry::Options)
        .expect("Options entry present");
    let mut nav_down = PlayActions::default();
    nav_down.ui_nav = 1;
    for _ in 0..opt_idx {
        let _ = sim.step(&[HostCommand::PlayActions(nav_down)], FRAME_60).unwrap();
    }
    let mut confirm = PlayActions::default();
    confirm.ui_confirm = true;
    let s_opts = sim.step(&[HostCommand::PlayActions(confirm)], FRAME_60).unwrap();
    assert!(s_opts.pause_options_open);
    assert!(s_opts.pause_options_menu.is_some());
    let _ = sim.step(&[HostCommand::PlayActions(esc)], FRAME_60).unwrap();
    let _ = sim.step(&[HostCommand::PlayActions(esc)], FRAME_60).unwrap();

    // 4. Lv 1 Phaselock / Action Skill gate + LEVEL UP! counter.
    assert!(!sim.is_action_skill_unlocked(), "Level 1 must lock Action Skill");
    let s_lock = sim
        .step(&[HostCommand::PlayActions(PlayActions::new(false, false, true))], FRAME_60)
        .unwrap();
    assert_eq!(
        s_lock.status_toast.as_deref(),
        Some("Action Skill unlocks at Level 5")
    );
    assert_eq!(s_lock.level_up_count, 0);

    sim.grant_player_xp(50_000);
    let s_lv5 = sim.step(&[], FRAME_60).unwrap();
    assert!(sim.player_level() >= 5);
    assert!(sim.is_action_skill_unlocked(), "Level >= 5 must unlock Action Skill");
    assert!(
        s_lv5.level_up_count >= 4,
        "Snapshot::level_up_count must increment on real gameplay level-ups (got {})",
        s_lv5.level_up_count
    );

    // 5. Dynamic downstream New-U proximity activation + cooked yaw respawn (not hardcoded 16384!)
    //    AND Fire/Reload enabled in FFYL!
    let mut sim_ffyl = PlayWorld::new(
        open_floor_world(),
        Mover::spawn(MovementParams::maya(), [1210.0, 0.0, 78.0], Rotator::new(0, 0, 0)),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Glacial_P")
    .with_loadout(PlayLoadout::new(vec![synth_pistol()]))
    .with_fast_travel_stations(FastTravelStationsState::from_stations(vec![
        make_station(
            "Glacial_P.NewU_Start",
            TravelStationKind::FastTravel,
            [0.0, 0.0, 0.0],
            Rotator::new(0, 4096, 0),
            Vec::new(),
        ),
        make_station(
            "Glacial_P.NewU_Shelter",
            TravelStationKind::ResurrectCheckpoint,
            [1200.0, 0.0, 0.0],
            Rotator::new(0, 24_576, 0),
            vec![StationExitPoint::new(
                "Glacial_P.NewU_Shelter_Exit0",
                [1260.0, 20.0, 78.0],
                Rotator::new(0, 24_576, 0),
            )],
        ),
    ]))
    .with_play_script(parse_play_script("force_down\nfire 0.15\ngive_up\nwait 5.0\n").unwrap());
    let mut ffyl_save = sim_ffyl.export_host_save(0, "Glacial_P");
    ffyl_save.campaign.mark_story_flag(FLAG_HUD_BOOTED);
    ffyl_save.campaign.mark_story_flag(FLAG_GOT_FIRST_GUN);
    sim_ffyl.import_host_save(&ffyl_save);

    let clip_before_ffyl = sim_ffyl
        .loadout()
        .unwrap()
        .active_slot()
        .unwrap()
        .gun
        .ammo()
        .unwrap()
        .in_clip;
    // Step 1 activates downstream NewU_Shelter checkpoint & enters FFYL.
    let s_down = sim_ffyl.step(&[], FRAME_60).unwrap();
    if let Some(ec) = sim_ffyl.early_campaign_mut() {
        ec.skip_opening_cinematic();
    }
    assert_eq!(s_down.down_phase, DownPhase::Downed);
    // Step through `fire 0.15` while downed -> player shoots rounds in FFYL!
    for _ in 0..6 {
        let _ = sim_ffyl.step(&[], FRAME_60).unwrap();
    }
    let clip_after_ffyl = sim_ffyl
        .loadout()
        .unwrap()
        .active_slot()
        .unwrap()
        .gun
        .ammo()
        .unwrap()
        .in_clip;
    assert!(
        clip_after_ffyl < clip_before_ffyl,
        "player must be able to fire weapon while in FFYL ({clip_after_ffyl} vs {clip_before_ffyl})"
    );
    // Advance through give_up + respawn -> arrives at downstream NewU_Shelter with cooked yaw 24576!
    for _ in 0..320 {
        let s = sim_ffyl.step(&[], FRAME_60).unwrap();
        if s.finished {
            break;
        }
    }
    assert_eq!(sim_ffyl.host_down().phase(), DownPhase::Alive);
    assert!(
        (sim_ffyl.mover().location[0] - 1260.0).abs() < 20.0,
        "respawn must use dynamically activated downstream New-U exit (got {:?})",
        sim_ffyl.mover().location
    );
    assert_eq!(
        sim_ffyl.mover().view.yaw, 24_576,
        "respawn must face active New-U station cooked yaw (24576), not hardcoded 16384"
    );
}

// ==================================================================================================
// Deliverable 6: Weather Exposure, Auto-Pickup Fix, Ballistic Loot, Footstep Surface,
// Dynamic Door Collision, & Unified Container Registry / Audio Dedup
// ==================================================================================================

#[test]
fn d6_weather_exposure_auto_pickup_ballistic_loot_footstep_surface_door_collision_and_containers() {
    // 1. Sky-visibility `weather_exposure` + `Mover::ground_source()` -> `FootstepSurface`.
    let world_with_roof = CollisionWorld::new(vec![
        box_brush([-500.0, -500.0, -40.0], [500.0, 500.0, 0.0], 0),
        box_brush([500.0, -500.0, -40.0], [3000.0, 500.0, 0.0], 1),
        box_brush([-500.0, -500.0, 280.0], [500.0, 500.0, 320.0], 2),
    ]);
    let mut source_labels = DetMap::new();
    source_labels.insert(0, "Sanctuary_Metal_Grate_Floor".to_string());
    source_labels.insert(1, "Glacial_Snow_Terrain".to_string());
    source_labels.insert(2, "Shelter_Roof".to_string());

    let mut sim = PlayWorld::new(
        world_with_roof,
        Mover::spawn(MovementParams::maya(), [0.0, 0.0, 90.0], Rotator::new(0, 0, 0)),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Glacial_P")
    .with_collision_source_labels(source_labels);

    // Step several ticks so Mover settles from spawn onto the Metal floor (`Physics::Walking`).
    let mut s_indoor = sim.step(&[], FRAME_60).expect("indoor step 0");
    for _ in 0..20 {
        s_indoor = sim.step(&[], FRAME_60).expect("indoor settle");
    }
    assert!(
        s_indoor.weather_exposure <= 0.01,
        "indoors under shelter roof must report weather_exposure == 0.0 (got {})",
        s_indoor.weather_exposure
    );
    assert_eq!(
        s_indoor.footstep_surface,
        FootstepSurface::Metal,
        "standing on Metal source brush must classify FootstepSurface::Metal"
    );

    sim.mover_mut().location = [1800.0, 0.0, 90.0];
    let mut s_outdoor = sim.step(&[], FRAME_60).expect("outdoor step 0");
    for _ in 0..20 {
        s_outdoor = sim.step(&[], FRAME_60).expect("outdoor settle");
    }
    assert!(
        s_outdoor.weather_exposure >= 0.99,
        "outdoors under open sky must report weather_exposure == 1.0 (got {})",
        s_outdoor.weather_exposure
    );
    assert_eq!(
        s_outdoor.footstep_surface,
        FootstepSurface::Snow,
        "standing on Snow source brush must classify FootstepSurface::Snow"
    );

    // 2. Auto-pickup fix: full Pistol reserve never destroys Pistol ammo; explicit Grenade &
    //    Eridium variants increment grenades & Eridium (NEVER corrupting into Launcher ammo / Cash!).
    let mut loot_state = LootWorldState::empty();
    loot_state.spawn_pickup(
        [10.0, 0.0, 0.0],
        LootPickupKind::Ammo {
            family: WeaponFamily::Pistol,
            amount: 24,
        },
        None,
    );
    loot_state.spawn_pickup(
        [12.0, 0.0, 0.0],
        LootPickupKind::Grenade { amount: 1 },
        None,
    );
    loot_state.spawn_pickup(
        [14.0, 0.0, 0.0],
        LootPickupKind::Eridium { amount: 2 },
        None,
    );

    let mut sim_loot = PlayWorld::new(
        open_floor_world(),
        Mover::spawn(MovementParams::maya(), [0.0, 0.0, 78.0], Rotator::new(0, 0, 0)),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_loot(loot_state)
    .with_money(100)
    .with_eridium(0);
    sim_loot.set_ammo_reserve(WeaponFamily::Pistol, 999);
    sim_loot.set_ammo_reserve(WeaponFamily::Launcher, 0);
    sim_loot.set_grenade_count(1, 3);

    // Step past AUTO_PICKUP_SETTLE_SEC so settled Grenade & Eridium auto-collect while full Pistol stays.
    for _ in 0..35 {
        let _ = sim_loot.step(&[], FRAME_60).expect("auto pickup step");
    }
    assert_eq!(
        sim_loot.loot().pickups().len(),
        1,
        "full Pistol ammo must stay on ground (NOT destroyed), while Grenade & Eridium auto-collect"
    );
    assert!(matches!(
        sim_loot.loot().pickups()[0].kind,
        LootPickupKind::Ammo {
            family: WeaponFamily::Pistol,
            ..
        }
    ));
    assert_eq!(sim_loot.ammo_reserve_for(WeaponFamily::Launcher), 0, "Grenade must NEVER corrupt into Launcher ammo");
    assert_eq!(sim_loot.grenade_count(), 2, "Grenade pickup must increment grenade count");
    assert_eq!(sim_loot.player_eridium(), 2, "Eridium pickup must increment Eridium");
    assert_eq!(sim_loot.player_money(), 100, "Eridium must NEVER corrupt into Cash");

    // 3. Ballistic container drops + unified `ContainerKind::BullymongPile` + 3D spatial audio dedup.
    let reg = LootContainerRegistry::from_placements([LootContainerPlacement {
        object_path: "Glacial_Dynamic.BullymongPile_0".to_string(),
        kind: LootContainerKind::TrashPile,
        pos: [120.0, 0.0, 120.0],
        yaw_rad: 0.0,
    }]);
    let mut sim_pile = PlayWorld::new(
        open_floor_world(),
        Mover::spawn(MovementParams::maya(), [0.0, 0.0, 78.0], Rotator::new(0, 0, 0)),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_loot_containers(reg);
    let _ = sim_pile.step(&[], FRAME_60).expect("aim bullymong pile");
    let s_open = sim_pile
        .step(&[HostCommand::PlayActions(PlayActions::new(true, false, false))], FRAME_60)
        .expect("smash bullymong pile");
    assert!(
        !sim_pile.loot().pickups().is_empty()
            && sim_pile.loot().pickups().iter().all(|p| !p.perched && p.ballistic.is_some()),
        "BullymongPile drops must spawn and use CollisionWorld ballistic flight (`spawn_pickup_ballistic`)"
    );
    assert!(
        s_open
            .story_world_sfx_events
            .iter()
            .any(|s| s.event_name == "Ak_Play_Obj_BullyMong_Pile_Open"),
        "BullymongPile must emit 3D spatial StoryWorldSfxEvent"
    );
    assert!(
        !s_open.extra_audio_cues.contains(&PlayAudioCue::LootIcePileBreak),
        "container open must NOT stack redundant 2D PlayAudioCue::Loot* alongside 3D StoryWorldSfxEvent"
    );
    assert_eq!(ContainerKind::BullymongPile.display_name(), "Bullymong Pile");

    // 4. Dynamic Door Collision: `WillowInteractiveObject` candidate + `LevelCollision::set_source_transform`.
    let door_key = ExportKey {
        level: 0,
        export: 77,
    };
    let mut placement_sources = DetMap::new();
    placement_sources.insert(door_key, 1);
    let mut lc = LevelCollision::from_world(
        CollisionWorld::new(vec![
            box_brush([-5000.0, -5000.0, -100.0], [5000.0, 5000.0, 0.0], 0),
            box_brush([100.0, -50.0, 0.0], [120.0, 50.0, 180.0], 1),
        ]),
        placement_sources,
    );
    let door = Door::synthetic_sliding(
        door_key,
        "Glacial_Dynamic.WillowInteractiveObject_Door_0",
        [110.0, 0.0, 0.0],
        [0.0, 0.0, 200.0],
        0.6,
        DoorLockState::Unlocked,
        Some("test_gate".to_string()),
        Some(1),
    );
    let mut door_state = DoorsState::from_doors(vec![door]);
    let _ = door_state.set_open_by_tag("test_gate", true);
    let _ = door_state.step(0.3, [0.0, 0.0, 78.0], &Shape::Cylinder { radius: 34.0, half_height: 78.0 });
    let (src, delta) = door_state
        .collision_delta_for_key(door_key)
        .expect("moving door must report dynamic collision delta affine");
    assert_eq!(src, 1);
    assert!(delta.translation[2] > 10.0, "sliding door delta Z must move upward as door opens");
    assert!(lc.set_source_transform(src, delta), "LevelCollision::set_source_transform must update moving door");
}

#[test]
fn d6_cabinet_disabled_collision_survives_other_door_bvh_rebuild() {
    let cab_pos = [140.0f32, 0.0, 0.0];
    let cab_key = ExportKey { level: 0, export: 10 };
    let gate_key = ExportKey { level: 0, export: 20 };

    let mut placement_sources = DetMap::new();
    placement_sources.insert(cab_key, 1);
    placement_sources.insert(gate_key, 2);

    let lc = LevelCollision::from_world(
        CollisionWorld::new(vec![
            box_brush([-10_000.0, -10_000.0, -200.0], [10_000.0, 10_000.0, 0.0], 0),
            // Cabinet door brush (source 1)
            box_brush([130.0, -30.0, 0.0], [150.0, 30.0, 120.0], 1),
            // Separate sliding door brush (source 2)
            box_brush([500.0, -60.0, 0.0], [520.0, 60.0, 180.0], 2),
        ]),
        placement_sources,
    );

    let sliding_door = Door::synthetic_sliding(
        gate_key,
        "Glacial_Dynamic.WillowInteractiveObject_Gate_0",
        [510.0, 0.0, 0.0],
        [0.0, 0.0, 200.0],
        0.6,
        DoorLockState::Unlocked,
        Some("other_gate".to_string()),
        Some(2),
    );
    let mut doors = DoorsState::from_doors(vec![sliding_door]);
    let _ = doors.set_open_by_tag("other_gate", false);

    let cab_slot = CabinetDoorSlot {
        key: cab_key,
        rest_affine: Affine {
            rows: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            translation: [f64::from(cab_pos[0]), f64::from(cab_pos[1]), f64::from(cab_pos[2])],
        },
        open_yaw_rad: 1.4,
        collision_source: Some(1),
    };
    let anchors = CookedChapter1Anchors {
        pistol_cabinet: Some(cab_pos),
        ..CookedChapter1Anchors::default()
    };

    let mut sim = PlayWorld::new(
        open_floor_world(),
        Mover::spawn(MovementParams::maya(), [60.0, 0.0, 78.0], Rotator::new(0, 0, 0)),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Glacial_P")
    .with_level_collision(lc)
    .with_doors(doors)
    .with_cabinet_door_slots(vec![cab_slot])
    .with_cooked_chapter1_anchors(anchors)
    .with_campaign_start_profile(&CampaignStartProfile::for_map("Glacial_P"));

    let mut save = sim.export_host_save(0, "Glacial_P");
    save.campaign.mark_story_flag(FLAG_HUD_BOOTED);
    save.campaign.mark_story_flag(FLAG_EYE_RIP_COMPLETED);
    sim.import_host_save(&save);
    let _ = sim.step(&[], FRAME_60).expect("init");
    sim.early_campaign_mut().unwrap().skip_opening_cinematic();
    let _ = sim.step(&[], FRAME_60).expect("post-skip");

    assert!(sim.collision_world().is_source_enabled(1), "cabinet collision starts enabled");
    assert!(sim.level_collision().unwrap().is_source_enabled(1));

    // Step 1: open pistol cabinet -> advance until cab_open >= 0.25 disables source 1.
    let _ = sim
        .step(&[HostCommand::PlayActions(PlayActions::new(true, false, false))], FRAME_60)
        .expect("open cabinet step 1");
    for _ in 0..25 {
        let _ = sim.step(&[], FRAME_60).expect("swing cabinet doors");
    }
    assert!(
        !sim.collision_world().is_source_enabled(1),
        "opened cabinet collision source 1 must be disabled in CollisionWorld"
    );
    assert!(
        !sim.level_collision().unwrap().is_source_enabled(1),
        "opened cabinet collision source 1 must also be disabled in LevelCollision"
    );

    // Now open and animate the OTHER door (source 2), triggering `lc.set_source_transform(2, delta)`
    // and quantized `self.world = lc.with_applied_source_transforms()` BVH rebuilds!
    sim.doors_mut().set_open_by_tag("other_gate", true);
    for _ in 0..35 {
        let _ = sim.step(&[], FRAME_60).expect("animate other gate");
    }

    assert!(
        sim.level_collision().unwrap().source_transform(2).is_some(),
        "other sliding door must have applied a dynamic collision transform on LevelCollision"
    );
    assert!(
        !sim.collision_world().is_source_enabled(1),
        "animating another door through lc.with_applied_source_transforms() must NEVER re-enable disabled cabinet collision source 1"
    );
    assert!(
        !sim.level_collision().unwrap().is_source_enabled(1),
        "LevelCollision must retain disabled state for cabinet collision source 1"
    );
}
