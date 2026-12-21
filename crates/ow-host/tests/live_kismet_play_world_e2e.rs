//! Phase 4A E2E verification: Live VM-native Kismet + Matinee + Dialog wired end-to-end into
//! `PlayWorld` and `PlayDrawer` (all 7 `GameplayStepReply` channels, `VoiceOverBus` 1:1 `ShortId`
//! dispatch, calibrated subtitle pipeline, fullscreen fade overlay, Matinee director camera,
//! `WorldEncounterDirector` population routing, `DoorsState` routing, bounded AI/mission handlers,
//! non-finite clamping, deduplication, and zero double-firing with stand-in `early_campaign`).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Clean-room: zero embedded game payloads, zero
//! verbatim dialogue, zero hardcoded map coordinates (`AGENTS.md` Rules 1, 7, 9). All live runtime
//! integration behaviors remain **UNVERIFIED** against the running `Borderlands2.exe`.

use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use ow_assets::localization::GameTextCatalog;
use ow_assets::mesh::{MeshAsset, MeshLod, MeshVertex};
use ow_assets::movement::level::LevelCollision;
use ow_assets::scene::{
    ActorPose, ComponentPose, ExportKey, HiddenFlags, MeshStatus, Placement, Pose, Scene,
    SceneAssets, SceneMesh,
};
use ow_assets::wwise::WwiseVoCatalog;
use ow_attr::AttributeSystem;
use ow_core::units::Rotator;
use ow_core::{DetMap, NotYet, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_mission::kismet::{
    KismetAiCommand, KismetCameraFadeState, KismetDialogCommand, KismetDoorCommand,
    KismetMissionCommand, KismetPopulationCommand, KismetRuntimeDiagnostics,
};
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_package::store::PackageStore;
use ow_vm::api::Vm;
use ow_world::world::{SequenceBringupEvent, World, notify_level_sequence_bringup};

use ow_host::ai::{WorldEncounterDirector, WorldEnemyKind, WorldEnemySpawnPoint};
use ow_host::anim::pawns::WorldPawnSnapshot;
use ow_host::audio::AudioEngine;
use ow_host::doors::{DoorAudioCue, DoorLockState, DoorsState};
use ow_host::down::{DownConfig, DownConstraints, DownPhase};
use ow_host::early_campaign::VO_EP1_INTRO_DIG;
use ow_host::movement::Brush;
use ow_host::movement::collide::CollisionWorld;
use ow_host::movement::geom::V3;
use ow_host::movement::mover::{MovementParams, Mover};
use ow_host::nav::NavMap;
use ow_host::play::world_sync::{
    GameplayStep, GameplayStepReply, GameplayStepRequest, GameplayWorld, GameplayWorldLink,
    build_installed_gameplay,
};
use ow_host::play::{ActionBridge, PlayDrawReport, PlayDrawer, PlayStats, PlayWorld};
use ow_host::render::Drawer;
use ow_host::sim::{HudSnapshot, Simulation, UiSnapshot};
use ow_host::weapon::Gun;
use ow_host::world::kismet_runtime::{KismetRuntime, install_kismet_runtime, kismet_runtime_of};
use ow_host::world::matinee::{
    AkEventCommand, AnimControlCommand, DirectorCameraState, MatineePresentationFrame,
    MatineeRuntime, MaterialScalarCommand,
};
use ow_host::world::{WorldFrame, build_installed, play_balance};

const FRAME_60: Duration = Duration::from_micros(16_667);

fn box_brush(lo: V3, hi: V3) -> Brush {
    let pts: Vec<V3> = (0..8)
        .map(|i| {
            [
                if i & 1 == 0 { lo[0] } else { hi[0] },
                if i & 2 == 0 { lo[1] } else { hi[1] },
                if i & 4 == 0 { lo[2] } else { hi[2] },
            ]
        })
        .collect();
    Brush::from_hull(&pts, &[], 0).expect("valid synthetic box brush")
}

fn make_flat_floor_world() -> CollisionWorld {
    CollisionWorld::new(vec![box_brush(
        [-20_000.0, -20_000.0, -200.0],
        [20_000.0, 20_000.0, 0.0],
    )])
}

fn make_mover_at(loc: [f64; 3]) -> Mover {
    Mover::spawn(MovementParams::maya(), loc, Rotator::new(0, 0, 0))
}

fn make_headless_drawer(bridge: Option<ActionBridge>) -> PlayDrawer {
    let mut drawer = PlayDrawer::new_headless(Rc::new(RefCell::new(PlayDrawReport::default())));
    if let Some(b) = bridge {
        drawer = drawer.with_action_bridge(b);
    }
    drawer
}

fn make_synth_doors(tag: &str, path: &str, locked: bool) -> DoorsState {
    let mesh_path = "SynthPkg.Meshes.Synth_Security_Door".to_string();
    let corners = [
        [-20.0f32, -80.0, 0.0],
        [20.0, -80.0, 0.0],
        [-20.0, 80.0, 0.0],
        [20.0, 80.0, 0.0],
        [-20.0, -80.0, 200.0],
        [20.0, -80.0, 200.0],
        [-20.0, 80.0, 200.0],
        [20.0, 80.0, 200.0],
    ];
    let mut lod = MeshLod::default();
    for pos in corners {
        let mut v = MeshVertex::default();
        v.position = pos;
        lod.vertices.push(v);
    }
    let mut mesh_asset = MeshAsset::default();
    mesh_asset.path = mesh_path.clone();
    mesh_asset.lods.push(lod);

    let mut scene = Scene::empty("SynthMap_P", SceneAssets::new(PathBuf::new()));
    scene.meshes.insert(
        mesh_path.clone(),
        SceneMesh {
            holder: None,
            status: MeshStatus::Decoded(mesh_asset),
            section_materials: Vec::new(),
        },
    );
    let door_key = ExportKey {
        level: 0,
        export: 401,
    };
    scene.placements.insert(
        door_key,
        Placement {
            path: path.to_string(),
            owner_class: "Engine.InterpActor".to_string(),
            mesh: mesh_path,
            pose: Pose::Attached {
                actor: ActorPose {
                    location: [500.0, 0.0, 0.0],
                    rotation: Rotator::default(),
                    draw_scale: 1.0,
                    draw_scale3d: [1.0, 1.0, 1.0],
                },
                component: ComponentPose {
                    translation: [0.0, 0.0, 0.0],
                    rotation: Rotator::default(),
                    scale: 1.0,
                    scale3d: [1.0, 1.0, 1.0],
                },
            },
            hidden: HiddenFlags::default(),
            materials: Vec::new(),
        },
    );
    let collision = LevelCollision::from_world(make_flat_floor_world(), DetMap::new());
    let mut doors = DoorsState::from_scene(&scene, &collision);
    assert_eq!(doors.len(), 1, "synthetic door scene must produce 1 door");
    let d = &mut doors.doors_mut()[0];
    d.story_tag = Some(tag.to_string());
    d.path = path.to_string();
    d.lock_state = if locked {
        DoorLockState::LockedByStory {
            reason: "Kismet Locked".to_string(),
        }
    } else {
        DoorLockState::Unlocked
    };
    doors
}

fn make_synth_cam_ref() -> ObjRef {
    let mut space = ObjectSpace::new();
    let cls = space
        .classes
        .define("Engine.CameraActor", None, Vec::new())
        .expect("define CameraActor");
    space
        .alloc(cls, "SynthDirectorCam", None, Origin::Runtime)
        .expect("alloc SynthDirectorCam")
}

/// Scripted mock `GameplayStep` feeding deterministic `GameplayStepReply` payloads across ticks.
struct ScriptedKismetGameplayStep {
    kismet_active: bool,
    replies: VecDeque<GameplayStepReply>,
    default_diag: KismetRuntimeDiagnostics,
    ticks: u64,
}

impl ScriptedKismetGameplayStep {
    fn new(kismet_active: bool, replies: Vec<GameplayStepReply>) -> Self {
        let mut default_diag = KismetRuntimeDiagnostics::default();
        if kismet_active {
            default_diag.sequences_indexed = 2;
            default_diag.ops_indexed = 12;
        }
        Self {
            kismet_active,
            replies: VecDeque::from(replies),
            default_diag,
            ticks: 0,
        }
    }
}

impl GameplayStep for ScriptedKismetGameplayStep {
    fn step_gameplay(&mut self, _req: &GameplayStepRequest) -> GameplayStepReply {
        self.ticks += 1;
        if let Some(mut rep) = self.replies.pop_front() {
            rep.world_frame.ticks = self.ticks;
            if self.kismet_active && rep.kismet_diagnostics.sequences_indexed == 0 {
                rep.kismet_diagnostics.sequences_indexed = self.default_diag.sequences_indexed;
                rep.kismet_diagnostics.ops_indexed = self.default_diag.ops_indexed;
            }
            rep
        } else {
            let mut rep = GameplayStepReply::default();
            rep.world_frame.ticks = self.ticks;
            rep.kismet_diagnostics = self.default_diag.clone();
            rep
        }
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
        self.kismet_active
    }
}

// ------------------------------------------------------------------------------------------------
// 1. All 7 live Kismet channels wired through PlayWorld::step + PlayDrawer::snapshot + VoiceOverBus
// ------------------------------------------------------------------------------------------------

#[test]
fn synthetic_play_world_and_drawer_consume_all_seven_live_kismet_channels() {
    let cam_ref = make_synth_cam_ref();
    let bridge = ActionBridge::default();

    // Tick 1: emits dialogs (ShortId + ECHO), camera fade (blue tint), full MatineePresentationFrame,
    // population Spawn + short-token negative test, door Unlock + Open, AI cmd, and Mission cmd.
    let mut tick1 = GameplayStepReply::default();
    tick1.kismet_dialogs = vec![
        KismetDialogCommand {
            ak_event_id: Some(0x1122_3344),
            event_name: "Ak_Synth_Opening_Claptrap".to_string(),
            speaker_hint: Some("DialogName_Claptrap".to_string()),
            is_echo: false,
            output_delay_sec: 1.8,
            group_path: Some("SynthPkg.DialogGroup_Opening".to_string()),
            tag_path: Some("SynthPkg.Tag_Opening_01".to_string()),
        },
        KismetDialogCommand {
            ak_event_id: Some(0x5566_7788),
            event_name: "Ak_Synth_Echo_Angel".to_string(),
            speaker_hint: Some("DialogName_Angel".to_string()),
            is_echo: true,
            output_delay_sec: 2.2,
            group_path: Some("SynthPkg.DialogGroup_Opening".to_string()),
            tag_path: Some("SynthPkg.Tag_Echo_02".to_string()),
        },
    ];
    tick1.kismet_camera_fade = Some(KismetCameraFadeState {
        alpha: 0.65,
        from_alpha: 1.0,
        to_alpha: 0.0,
        color: [0.2, 0.4, 0.8],
        duration_sec: 3.0,
        elapsed_sec: 1.05,
        hold_when_finished: false,
        fade_audio: false,
    });
    tick1.matinee_presentation = MatineePresentationFrame {
        slomo_scale: Some(0.5),
        fade_alpha: Some(0.35),
        color_scale: Some([1.1, 1.0, 0.9]),
        director_camera: Some(DirectorCameraState {
            view_target: cam_ref,
            camera_group: "DirectorCam_0".to_string(),
            transition_time: 0.25,
            location: [250.0, -120.0, 420.0],
            rotation: Rotator::new(-4096, 8192, 0),
            fov_angle_deg: Some(62.0),
            fade_alpha: Some(0.35),
            color_scale: Some([1.1, 1.0, 0.9]),
        }),
        anim_controls: vec![AnimControlCommand {
            actor_key: "SynthMap.Actor_0".to_string(),
            group_anim_sets: vec!["SynthAnimSet".to_string()],
            seq_name: "Intro_Wave".to_string(),
            time_sec: 0.5,
            play_rate: 1.0,
            looping: false,
        }],
        ak_events: vec![AkEventCommand {
            time_sec: 0.25,
            event_name: "Ak_Play_Synth_Matinee_Sting".to_string(),
        }],
        material_scalars: vec![MaterialScalarCommand {
            actor_key: "SynthMap.Actor_0".to_string(),
            param_name: "EmissiveBoost".to_string(),
            value: 2.5,
        }],
    };
    tick1.kismet_population_cmds = vec![
        // Short (< 3 char) and pure numeric tokens ("a", "ab", "01") must NOT match unrelated dens.
        KismetPopulationCommand {
            op_class: "WillowGame.WillowSeqAct_PopulationSpawn".to_string(),
            op_name: "PopSpawn_BadShort".to_string(),
            action: "Spawn".to_string(),
            targets: vec!["a".to_string(), "ab".to_string(), "01".to_string()],
            population_def: None,
        },
        // Exact token match spawns enemies inside WorldEncounterDirector!
        KismetPopulationCommand {
            op_class: "WillowGame.WillowSeqAct_PopulationSpawn".to_string(),
            op_name: "PopSpawn_Alpha".to_string(),
            action: "Spawn".to_string(),
            targets: vec!["SynthMap.Synth_Den_Alpha".to_string()],
            population_def: None,
        },
    ];
    tick1.kismet_door_cmds = vec![
        // Unknown / empty actions must NEVER default to Open or increment door_cmds_applied.
        KismetDoorCommand {
            op_class: "WillowGame.WillowSeqAct_Door".to_string(),
            op_name: "DoorNoop_Empty".to_string(),
            action: "".to_string(),
            targets: vec!["synth_gate".to_string()],
            state: None,
        },
        KismetDoorCommand {
            op_class: "WillowGame.WillowSeqAct_Door".to_string(),
            op_name: "DoorNoop_Init".to_string(),
            action: "Init".to_string(),
            targets: vec!["synth_gate".to_string()],
            state: Some("SetState".to_string()),
        },
        // Open while still locked must be refused cleanly without incrementing door_cmds_applied.
        KismetDoorCommand {
            op_class: "WillowGame.WillowSeqAct_Door".to_string(),
            op_name: "DoorOpen_WhileLocked".to_string(),
            action: "Open".to_string(),
            targets: vec!["synth_gate".to_string()],
            state: None,
        },
        KismetDoorCommand {
            op_class: "WillowGame.WillowSeqAct_Door".to_string(),
            op_name: "DoorUnlock_0".to_string(),
            action: "Unlock".to_string(),
            targets: vec!["synth_gate".to_string()],
            state: None,
        },
        KismetDoorCommand {
            op_class: "WillowGame.WillowSeqAct_Door".to_string(),
            op_name: "DoorOpen_0".to_string(),
            action: "Open".to_string(),
            targets: vec!["SynthMap.InterpActor_Door_0".to_string()],
            state: None,
        },
        // Redundant Open on an already-opening door must NOT overcount door_cmds_applied.
        KismetDoorCommand {
            op_class: "WillowGame.WillowSeqAct_Door".to_string(),
            op_name: "DoorOpen_Redundant".to_string(),
            action: "Open".to_string(),
            targets: vec!["synth_gate".to_string()],
            state: None,
        },
    ];
    tick1.kismet_ai_cmds = vec![KismetAiCommand {
        op_class: "WillowGame.WillowSeqAct_AIScriptedMove".to_string(),
        op_name: "AiMove_0".to_string(),
        action: "Move".to_string(),
        targets: vec!["SynthMap.NPC_0".to_string()],
        destinations: vec!["SynthMap.MoveNode_1".to_string()],
        look_at: Some("SynthMap.PlayerStart_0".to_string()),
        behavior_class: None,
    }];
    tick1.kismet_mission_cmds = vec![KismetMissionCommand {
        op_class: "WillowGame.WillowSeqAct_UpdateMission".to_string(),
        op_name: "MissionUpdate_0".to_string(),
        action: "Update".to_string(),
        mission_path: Some("SynthPkg.M_Synth_01".to_string()),
        objective_name: Some("ReachGate".to_string()),
        event_name: Some("Synth_Mission_Ev".to_string()),
    }];

    // Tick 2: duplicate dialog (must deduplicate!), population Disable, door Close, clear fade & Matinee camera.
    let mut tick2 = GameplayStepReply::default();
    tick2.kismet_dialogs = vec![KismetDialogCommand {
        ak_event_id: Some(0x1122_3344),
        event_name: "Ak_Synth_Opening_Claptrap".to_string(),
        speaker_hint: Some("DialogName_Claptrap".to_string()),
        is_echo: false,
        output_delay_sec: 1.8,
        group_path: Some("SynthPkg.DialogGroup_Opening".to_string()),
        tag_path: Some("SynthPkg.Tag_Opening_01".to_string()),
    }];
    tick2.kismet_population_cmds = vec![KismetPopulationCommand {
        op_class: "WillowGame.WillowSeqAct_PopulationToggle".to_string(),
        op_name: "PopDisable_Alpha".to_string(),
        action: "Disable".to_string(),
        targets: vec!["Synth_Den_Alpha".to_string()],
        population_def: None,
    }];
    // Tick 2: Close door, then send unknown "Reset" action -> closed gate must stay closed!
    tick2.kismet_door_cmds = vec![
        KismetDoorCommand {
            op_class: "WillowGame.WillowSeqAct_Door".to_string(),
            op_name: "DoorClose_0".to_string(),
            action: "Close".to_string(),
            targets: vec!["synth_gate".to_string()],
            state: None,
        },
        KismetDoorCommand {
            op_class: "WillowGame.WillowSeqAct_Door".to_string(),
            op_name: "DoorUnknown_Reset".to_string(),
            action: "Reset".to_string(),
            targets: vec!["synth_gate".to_string()],
            state: None,
        },
    ];

    // Tick 3: ResetCount + Spawn re-enables and respawns den; Toggle re-opens closed door.
    let mut tick3 = GameplayStepReply::default();
    tick3.kismet_population_cmds = vec![
        KismetPopulationCommand {
            op_class: "WillowGame.WillowSeqAct_PopulationReset".to_string(),
            op_name: "PopReset_Alpha".to_string(),
            action: "ResetCount".to_string(),
            targets: vec!["Synth_Den_Alpha".to_string()],
            population_def: None,
        },
        KismetPopulationCommand {
            op_class: "WillowGame.WillowSeqAct_PopulationSpawn".to_string(),
            op_name: "PopRespawn_Alpha".to_string(),
            action: "Spawn".to_string(),
            targets: vec!["Synth_Den_Alpha".to_string()],
            population_def: None,
        },
    ];
    tick3.kismet_door_cmds = vec![KismetDoorCommand {
        op_class: "WillowGame.WillowSeqAct_Door".to_string(),
        op_name: "DoorToggle_0".to_string(),
        action: "Toggle".to_string(),
        targets: vec!["synth_gate".to_string()],
        state: None,
    }];

    let mut text_catalog = GameTextCatalog::default();
    text_catalog
        .subtitles
        .insert("Ak_Synth_Opening_Claptrap", "Synthetic Claptrap Kismet line.");
    text_catalog
        .subtitles
        .insert("Ak_Synth_Echo_Angel", "Synthetic Angel ECHO Kismet line.");

    let mut director = WorldEncounterDirector::new(
        vec![WorldEnemySpawnPoint {
            id: "SynthMap.Synth_Den_Alpha".to_string(),
            level_name: "SynthMap_P".to_string(),
            location: [900.0, 0.0, 90.0],
            yaw_deg: 180.0,
            archetype: WorldEnemyKind::BullymongMonglet,
            is_boss: false,
            den_radius_uu: 150.0,
            max_active: 2,
            respawn_delay_sec: 30.0,
            blueprint: None,
        }],
        1,
    );
    director.set_encounter_enabled("Synth_Den_Alpha", false);
    assert_eq!(director.active_enemy_count(), 0);

    let doors = make_synth_doors("synth_gate", "SynthMap.InterpActor_Door_0", true);

    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(
        make_flat_floor_world(),
        make_mover_at([0.0, 0.0, 90.0]),
        None,
        stats,
    )
    .with_map_name("SynthMap_P")
    .with_action_bridge(bridge.clone())
    .with_text_catalog(text_catalog)
    .with_world_encounters(director)
    .with_doors(doors)
    .with_gameplay_world(Box::new(ScriptedKismetGameplayStep::new(
        true,
        vec![tick1, tick2, tick3],
    )));

    assert!(sim.kismet_live_authority());

    let mut drawer = make_headless_drawer(Some(bridge));
    let mut audio = AudioEngine::new_headless(None, 48_000);

    // --- Tick 1 ---
    let snap1 = sim.step(&[], FRAME_60).expect("tick 1");
    drawer.snapshot(&snap1);

    // Channel 1: Dialogs -> VoiceOverBus 1:1 ak_event_id + bounded subtitle queue.
    assert_eq!(snap1.story_dialog_requests.len(), 2);
    assert_eq!(snap1.story_dialog_requests[0].ak_event_id, Some(0x1122_3344));
    assert_eq!(snap1.story_dialog_requests[0].speaker, "Claptrap");
    assert_eq!(
        snap1.story_dialog_requests[0].subtitle_text,
        "Synthetic Claptrap Kismet line."
    );
    assert!(!snap1.story_dialog_requests[0].is_echo);
    assert_eq!(snap1.story_dialog_requests[1].ak_event_id, Some(0x5566_7788));
    assert_eq!(snap1.story_dialog_requests[1].speaker, "Angel");
    assert!(snap1.story_dialog_requests[1].is_echo);
    for req in &snap1.story_dialog_requests {
        let _ = audio.enqueue_dialog(req.clone());
    }
    let active_vo = audio.active_dialog().expect("VoiceOverBus active dialog");
    assert_eq!(active_vo.ak_event_id, Some(0x1122_3344));
    assert_eq!(active_vo.subtitle_text, "Synthetic Claptrap Kismet line.");
    assert_eq!(
        snap1
            .dialog_subtitle
            .as_ref()
            .map(|s| (s.speaker.as_str(), s.line.as_str())),
        Some(("Claptrap", "Synthetic Claptrap Kismet line."))
    );

    // Channel 2: Camera fade -> PlayWorld + PlayDrawer RGBA `[51, 102, 204, 166]`.
    assert!((snap1.opening_fade_from_white_alpha - 0.65).abs() < 1e-4);
    assert_eq!(drawer.effective_camera_fade_rgba(), Some([51, 102, 204, 166]));

    // Channel 3: Matinee presentation -> PlayWorld + PlayDrawer director camera, FOV & one-shot AkEvents.
    let dir_cam = snap1
        .matinee_director_camera
        .as_ref()
        .expect("live Matinee director camera");
    assert_eq!(dir_cam.camera_group, "DirectorCam_0");
    assert_eq!(dir_cam.location, [250.0, -120.0, 420.0]);
    assert_eq!(dir_cam.fov_angle_deg, Some(62.0));
    assert_eq!(sim.live_matinee_presentation().slomo_scale, Some(0.5));
    assert_eq!(sim.live_matinee_presentation().anim_controls.len(), 1);
    assert_eq!(sim.live_matinee_presentation().material_scalars.len(), 1);
    assert_eq!(
        drawer.last_bridged_matinee_ak_events(),
        &["Ak_Play_Synth_Matinee_Sting".to_string()],
        "one-shot Matinee AkEvent must be drained by PlayDrawer on tick 1"
    );

    // Channel 4: Population Spawn -> WorldEncounterDirector spawned enemies (while short "a" did not).
    assert!(
        sim.world_encounters().unwrap().active_enemy_count() >= 1,
        "Kismet Spawn command must activate WorldEncounterDirector den"
    );

    // Channel 5: Door Unlock + Open -> door is unlocked, opening, emitted audio + transform update.
    assert!(!sim.doors().doors()[0].is_locked());
    assert!(sim.doors().doors()[0].phase.is_open_or_opening());
    assert!(snap1.door_audio_cues.contains(&DoorAudioCue::Open));
    assert!(!snap1.door_updates.is_empty());

    // Channels 6 & 7: AI & Mission bounded logs + telemetry.
    assert_eq!(sim.recent_kismet_ai_cmds().len(), 1);
    assert_eq!(sim.recent_kismet_mission_cmds().len(), 1);
    assert_eq!(sim.kismet_live_telemetry().dialogs_dispatched, 2);
    assert_eq!(sim.kismet_live_telemetry().dialogs_with_short_id, 2);
    assert_eq!(sim.kismet_live_telemetry().camera_fade_frames, 1);
    assert_eq!(sim.kismet_live_telemetry().matinee_director_frames, 1);
    assert_eq!(sim.kismet_live_telemetry().matinee_ak_events_dispatched, 1);
    assert_eq!(sim.kismet_live_telemetry().population_cmds_applied, 1);
    assert_eq!(sim.kismet_live_telemetry().door_cmds_applied, 2);
    assert_eq!(sim.kismet_live_telemetry().ai_cmds_received, 1);
    assert_eq!(sim.kismet_live_telemetry().mission_cmds_received, 1);

    // --- Tick 2: Dedup dialog, Disable den, Close door, clear fade & Matinee camera ---
    let snap2 = sim.step(&[], FRAME_60).expect("tick 2");
    drawer.snapshot(&snap2);
    assert!(
        snap2.story_dialog_requests.is_empty(),
        "duplicate (source, event, short_id) dialog must NOT double-fire"
    );
    assert_eq!(sim.kismet_live_telemetry().dialogs_deduplicated, 1);
    assert_eq!(sim.kismet_live_telemetry().dialogs_dispatched, 2);
    assert_eq!(drawer.effective_camera_fade_rgba(), None);
    assert!(
        drawer.last_bridged_matinee_ak_events().is_empty(),
        "one-shot Matinee AkEvent from tick 1 must NOT replay on tick 2"
    );
    assert!(snap2.matinee_director_camera.is_none());
    assert_eq!(
        sim.world_encounters().unwrap().active_enemy_count(),
        0,
        "Kismet Disable must despawn & disable matching den"
    );
    assert!(
        !sim.doors().doors()[0].phase.is_open_or_opening(),
        "Kismet Close must close the gate"
    );
    assert!(snap2.door_audio_cues.contains(&DoorAudioCue::Close));

    // --- Tick 3: ResetCount + Spawn respawns den; Toggle re-opens door ---
    let snap3 = sim.step(&[], FRAME_60).expect("tick 3");
    assert!(
        sim.world_encounters().unwrap().active_enemy_count() >= 1,
        "Kismet ResetCount + Spawn must respawn matching den"
    );
    assert!(
        sim.doors().doors()[0].phase.is_open_or_opening(),
        "Kismet Toggle must re-open the closed gate"
    );
    assert!(snap3.door_audio_cues.contains(&DoorAudioCue::Open));
}

// ------------------------------------------------------------------------------------------------
// 2. Non-finite clamping, zero double-firing with EarlyCampaignController, and halt fallback
// ------------------------------------------------------------------------------------------------

#[test]
fn synthetic_kismet_non_finite_clamping_and_zero_double_fire_with_early_campaign() {
    let cam_ref = make_synth_cam_ref();
    let bridge = ActionBridge::default();

    // Tick 1: emits non-finite fade + non-finite Matinee director camera + live VO_EP1_INTRO_DIG.
    let mut tick1 = GameplayStepReply::default();
    tick1.kismet_dialogs = vec![KismetDialogCommand {
        ak_event_id: Some(0x9988_7766),
        event_name: VO_EP1_INTRO_DIG.to_string(),
        speaker_hint: Some("DialogName_Claptrap".to_string()),
        is_echo: false,
        output_delay_sec: f32::NAN,
        group_path: None,
        tag_path: Some("Glacial.OpeningDig".to_string()),
    }];
    tick1.kismet_camera_fade = Some(KismetCameraFadeState {
        alpha: f32::INFINITY,
        from_alpha: f32::NAN,
        to_alpha: -3.0,
        color: [f32::INFINITY, -5.0, f32::NAN],
        duration_sec: f32::INFINITY,
        elapsed_sec: f32::NEG_INFINITY,
        hold_when_finished: true,
        fade_audio: false,
    });
    tick1.matinee_presentation = MatineePresentationFrame {
        slomo_scale: Some(f32::INFINITY),
        fade_alpha: Some(f32::NAN),
        color_scale: Some([f32::NAN, 1.0, 1.0]),
        director_camera: Some(DirectorCameraState {
            view_target: cam_ref,
            camera_group: "BadCam".to_string(),
            transition_time: f32::NAN,
            location: [f32::NAN, 0.0, 0.0],
            rotation: Rotator::new(0, 0, 0),
            fov_angle_deg: Some(f32::INFINITY),
            fade_alpha: Some(f32::NAN),
            color_scale: None,
        }),
        anim_controls: Vec::new(),
        ak_events: Vec::new(),
        material_scalars: Vec::new(),
    };

    // Tick 2: NaN fade alpha clamps to 0.0; stand-in early_campaign must still emit 0 fade!
    let mut tick2 = GameplayStepReply::default();
    tick2.kismet_camera_fade = Some(KismetCameraFadeState {
        alpha: f32::NAN,
        from_alpha: 0.0,
        to_alpha: 0.0,
        color: [1.0, 1.0, 1.0],
        duration_sec: 1.0,
        elapsed_sec: 0.5,
        hold_when_finished: false,
        fade_audio: false,
    });

    let mut catalog = GameTextCatalog::default();
    catalog
        .subtitles
        .insert(VO_EP1_INTRO_DIG, "Synthetic live Kismet opening dig line.");

    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(
        make_flat_floor_world(),
        make_mover_at([0.0, 0.0, 90.0]),
        None,
        stats,
    )
    .with_map_name("Glacial_P")
    .with_action_bridge(bridge.clone())
    .with_text_catalog(catalog)
    .with_gameplay_world(Box::new(ScriptedKismetGameplayStep::new(
        true,
        vec![tick1],
    )));

    let mut drawer = make_headless_drawer(Some(bridge.clone()));

    // Tick 1:
    let snap1 = sim.step(&[], FRAME_60).expect("tick 1");
    drawer.snapshot(&snap1);

    // 1. Live Kismet authority suppresses early_campaign's hardcoded stand-in fade & opening VO (ZERO double fire!).
    assert!(sim.kismet_live_authority());
    assert!(
        sim.kismet_live_telemetry().stand_in_dialogs_suppressed >= 1,
        "stand-in opening VO suppression must be reflected in stand_in_dialogs_suppressed telemetry"
    );
    assert_eq!(
        sim.early_campaign().unwrap().fade_from_white_alpha(),
        0.0,
        "early_campaign hardcoded fade timer must return 0.0 while kismet_live_authority is active"
    );
    let dig_count = snap1
        .story_dialog_requests
        .iter()
        .filter(|d| d.event_name.as_deref() == Some(VO_EP1_INTRO_DIG))
        .count();
    assert_eq!(
        dig_count, 1,
        "VO_EP1_INTRO_DIG must fire EXACTLY ONCE (live Kismet only, zero double-fire with early_campaign)"
    );
    assert_eq!(
        snap1.story_dialog_requests[0].ak_event_id,
        Some(0x9988_7766),
        "dispatched opening dialog must come from live Kismet with exact ShortId"
    );

    // 2. Non-finite Kismet fade (+INF alpha, [+INF, -5, NaN] RGB) clamps cleanly to [255, 0, 0, 255].
    let fade1 = sim.live_kismet_camera_fade().expect("sanitized fade");
    assert_eq!(fade1.alpha, 1.0);
    assert_eq!(fade1.color, [1.0, 0.0, 0.0]);
    assert!(fade1.duration_sec.is_finite() && fade1.elapsed_sec.is_finite());
    assert_eq!(drawer.effective_camera_fade_rgba(), Some([255, 0, 0, 255]));

    // 3. Non-finite Matinee director camera & fields are rejected cleanly.
    assert!(snap1.matinee_director_camera.is_none());
    assert!(sim.live_matinee_presentation().slomo_scale.is_none());
    assert!(sim.live_matinee_presentation().color_scale.is_none());
    assert_eq!(sim.live_matinee_presentation().fade_alpha, Some(0.0));

    // 4. Replacing PlayWorld on the SAME ActionBridge + PlayDrawer (with gameplay == None and
    //    old PlayWorld dropped AFTER replacement construction) MUST clear stale drawer fade!
    let replacement = PlayWorld::new(
        make_flat_floor_world(),
        make_mover_at([0.0, 0.0, 90.0]),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("SynthMap_P")
    .with_action_bridge(bridge.clone());
    // Intentionally drop the old PlayWorld AFTER constructing replacement (matches `*sim = new_sim`).
    drop(sim);
    let mut sim_new = replacement;
    let snap_replaced = sim_new.step(&[], FRAME_60).expect("replacement PlayWorld step");
    drawer.snapshot(&snap_replaced);
    assert_eq!(
        drawer.effective_camera_fade_rgba(),
        None,
        "PlayDrawer fade must clear cleanly across PlayWorld/map replacement without a live GameplayWorld"
    );

    // 5. NaN alpha clamps to 0.0 on a fresh live PlayWorld -> drawer emits no fade overlay!
    let mut sim2 = PlayWorld::new(
        make_flat_floor_world(),
        make_mover_at([0.0, 0.0, 90.0]),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("SynthMap_P")
    .with_action_bridge(bridge)
    .with_gameplay_world(Box::new(ScriptedKismetGameplayStep::new(true, vec![tick2])));
    let snap2 = sim2.step(&[], FRAME_60).expect("tick 2");
    drawer.snapshot(&snap2);
    assert_eq!(snap2.opening_fade_from_white_alpha, 0.0);
    assert_eq!(drawer.effective_camera_fade_rgba(), None);
}

#[test]
fn synthetic_early_campaign_retains_one_shot_vo_when_live_kismet_later_releases_authority() {
    let mut ec = ow_host::early_campaign::EarlyCampaignController::for_map(
        "Glacial_P",
        [0.0, 0.0, 0.0],
        ow_save::campaign::CampaignSaveState::default(),
        ow_host::fast_travel_station::LevelTravelPortalSet::default(),
    );
    let mut doors = DoorsState::empty();

    // While live Kismet owns authority, Glacial_P's stand-in opening VO is suppressed WITHOUT
    // permanently locking it out in emitted_one_shot_vo_events.
    ec.set_kismet_live_authority(true);
    let out_suppressed = ec.step(1.0 / 60.0, [0.0, 0.0, 0.0], 0.0, &mut doors);
    assert!(
        !out_suppressed
            .dialog_requests
            .iter()
            .any(|d| d.event_name.as_deref() == Some(VO_EP1_INTRO_DIG)),
        "stand-in VO_EP1_INTRO_DIG must stay suppressed under live Kismet authority"
    );
    assert!(
        ec.take_suppressed_opening_vo_count() >= 1,
        "suppressed opening VO must be counted"
    );

    // If live Kismet later halts / releases authority, fallback opening fade and subsequent
    // opening VO beats must NOT be locked out!
    ec.set_kismet_live_authority(false);
    assert!(
        ec.fade_from_white_alpha() > 0.0,
        "releasing kismet_live_authority during Act 1 must restore fallback fade_from_white_alpha"
    );
    let mut fallback_vo_fired = false;
    for _ in 0..120 {
        let out = ec.step(0.25, [0.0, 0.0, 0.0], 0.0, &mut doors);
        if !out.dialog_requests.is_empty() {
            fallback_vo_fired = true;
            break;
        }
    }
    assert!(
        fallback_vo_fired,
        "releasing kismet_live_authority must allow fallback opening VO to fire cleanly"
    );
}

// ------------------------------------------------------------------------------------------------
// 3. Real ow-world + KismetRuntime + GameplayWorld -> PlayWorld synthetic VM E2E test
// ------------------------------------------------------------------------------------------------

fn define_struct(space: &mut ObjectSpace, path: &str, fields: &[(&str, PropKind)]) -> StructId {
    let decls = fields
        .iter()
        .map(|(n, k)| PropertyDecl::new(space.names.intern(n), k.clone()))
        .collect();
    space.classes.define_struct(path, None, decls).unwrap()
}

fn define_class(
    space: &mut ObjectSpace,
    path: &str,
    super_class: Option<ClassId>,
    props: &[(&str, PropKind)],
) -> ClassId {
    let decls = props
        .iter()
        .map(|(n, k)| PropertyDecl::new(space.names.intern(n), k.clone()))
        .collect();
    space.classes.define(path, super_class, decls).unwrap()
}

fn set_prop(vm: &mut Vm, o: ObjRef, name: &str, v: Value) {
    let cls = vm.space.heap.get(o).unwrap().class;
    let p = vm
        .space
        .prop(cls, name)
        .unwrap_or_else(|| panic!("class missing property {name}"));
    vm.space.write(o, PropAddr::scalar(p), v).unwrap();
}

#[test]
fn synthetic_real_vm_gameplay_world_drives_play_world_kismet_end_to_end() {
    let mut space = ObjectSpace::new();
    let obj_cls = define_class(&mut space, "Core.Object", None, &[]);
    let vec_ty = define_struct(
        &mut space,
        "Core.Object.Vector",
        &[("X", PropKind::Float), ("Y", PropKind::Float), ("Z", PropKind::Float)],
    );
    let rot_ty = define_struct(
        &mut space,
        "Core.Object.Rotator",
        &[("Pitch", PropKind::Int), ("Yaw", PropKind::Int), ("Roll", PropKind::Int)],
    );
    let color_ty = define_struct(
        &mut space,
        "Core.Object.Color",
        &[
            ("R", PropKind::Byte { enum_: None }),
            ("G", PropKind::Byte { enum_: None }),
            ("B", PropKind::Byte { enum_: None }),
            ("A", PropKind::Byte { enum_: None }),
        ],
    );
    let physics_enum = space
        .classes
        .define_enum(
            "Engine.Actor.EPhysics",
            ["PHYS_None", "PHYS_Walking", "PHYS_Falling", "PHYS_Rotating", "PHYS_Interpolating"]
                .into_iter()
                .map(|s| space.names.intern(s))
                .collect(),
        )
        .unwrap();
    let actor_cls = define_class(
        &mut space,
        "Engine.Actor",
        Some(obj_cls),
        &[
            ("Location", PropKind::Struct(vec_ty)),
            ("Rotation", PropKind::Struct(rot_ty)),
            ("bHidden", PropKind::Bool),
            ("bDeleteMe", PropKind::Bool),
            ("TickGroup", PropKind::Byte { enum_: None }),
            ("Physics", PropKind::Byte { enum_: Some(physics_enum) }),
            ("Role", PropKind::Byte { enum_: None }),
            ("RemoteRole", PropKind::Byte { enum_: None }),
            ("LifeSpan", PropKind::Float),
        ],
    );
    let world_info_cls = define_class(
        &mut space,
        "Engine.WorldInfo",
        Some(actor_cls),
        &[
            ("TimeSeconds", PropKind::Float),
            ("RealTimeSeconds", PropKind::Float),
            ("DeltaSeconds", PropKind::Float),
            ("TimeDilation", PropKind::Float),
        ],
    );
    let out_target_ty = define_struct(
        &mut space,
        "Engine.SequenceOp.SeqOpOutputInputLink",
        &[
            ("LinkedOp", PropKind::Object { class: obj_cls }),
            ("InputLinkIdx", PropKind::Int),
        ],
    );
    let out_link_ty = define_struct(
        &mut space,
        "Engine.SequenceOp.SeqOpOutputLink",
        &[
            ("LinkDesc", PropKind::Str),
            ("Links", PropKind::Array(Box::new(PropKind::Struct(out_target_ty)))),
            ("bDisabled", PropKind::Bool),
            ("ActivateDelay", PropKind::Float),
        ],
    );
    let in_link_ty = define_struct(
        &mut space,
        "Engine.SequenceOp.SeqOpInputLink",
        &[
            ("LinkDesc", PropKind::Str),
            ("bDisabled", PropKind::Bool),
            ("ActivateDelay", PropKind::Float),
        ],
    );
    let var_link_ty = define_struct(
        &mut space,
        "Engine.SequenceOp.SeqVarLink",
        &[
            ("LinkDesc", PropKind::Str),
            ("LinkedVariables", PropKind::Array(Box::new(PropKind::Object { class: obj_cls }))),
        ],
    );
    let seq_op_cls = define_class(
        &mut space,
        "Engine.SequenceOp",
        Some(obj_cls),
        &[
            ("InputLinks", PropKind::Array(Box::new(PropKind::Struct(in_link_ty)))),
            ("OutputLinks", PropKind::Array(Box::new(PropKind::Struct(out_link_ty)))),
            ("VariableLinks", PropKind::Array(Box::new(PropKind::Struct(var_link_ty)))),
        ],
    );
    let seq_cls = define_class(
        &mut space,
        "Engine.Sequence",
        Some(seq_op_cls),
        &[("SequenceObjects", PropKind::Array(Box::new(PropKind::Object { class: obj_cls })))],
    );
    let seq_ev_cls = define_class(
        &mut space,
        "Engine.SequenceEvent",
        Some(seq_op_cls),
        &[("bEnabled", PropKind::Bool)],
    );
    let level_loaded_cls = define_class(
        &mut space,
        "Engine.SeqEvent_LevelLoaded",
        Some(seq_ev_cls),
        &[],
    );
    let fade_cls = define_class(
        &mut space,
        "Engine.SeqAct_CameraFade",
        Some(seq_op_cls),
        &[
            ("FadeOpacity", PropKind::Float),
            ("FadeTime", PropKind::Float),
            ("FadeColor", PropKind::Struct(color_ty)),
            ("bPersistFade", PropKind::Bool),
        ],
    );
    let ak_event_cls = define_class(
        &mut space,
        "AkAudio.AkEvent",
        Some(obj_cls),
        &[
            ("ShortId", PropKind::Int),
            ("WwiseName", PropKind::Str),
            ("MaxDuration", PropKind::Float),
        ],
    );
    let ak_op_cls = define_class(
        &mut space,
        "GearboxFramework.SeqAct_AkPostEvent",
        Some(seq_op_cls),
        &[("Event", PropKind::Object { class: ak_event_cls })],
    );
    let var_obj_cls = define_class(
        &mut space,
        "Engine.SeqVar_Object",
        Some(obj_cls),
        &[("ObjValue", PropKind::Object { class: obj_cls })],
    );
    let pop_cls = define_class(
        &mut space,
        "WillowGame.WillowSeqAct_PopulationSpawn",
        Some(seq_op_cls),
        &[],
    );
    let door_cls = define_class(
        &mut space,
        "WillowGame.WillowSeqAct_Door",
        Some(seq_op_cls),
        &[("DoorState", PropKind::Str)],
    );

    let defs = DefStore::new(
        PackageStore::new(PathBuf::new()),
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    );
    let vm = Vm::new(space, defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let mut world = World::new(vm, play_balance().unwrap(), &[]).unwrap();
    let wi = world.vm.space.alloc(world_info_cls, "WorldInfo_0", None, Origin::Runtime).unwrap();
    set_prop(&mut world.vm, wi, "TimeDilation", Value::Float(1.0));
    set_prop(&mut world.vm, wi, "TickGroup", Value::Byte(0));
    set_prop(&mut world.vm, wi, "Physics", Value::Byte(0));
    set_prop(&mut world.vm, wi, "Role", Value::Byte(3));
    set_prop(&mut world.vm, wi, "RemoteRole", Value::Byte(0));
    world.actors().borrow_mut().place_world_info(wi).unwrap();

    let main_seq = world.vm.space.alloc(seq_cls, "Main_Sequence", None, Origin::Runtime).unwrap();
    let ak_ev = world.vm.space.alloc(ak_event_cls, "Ak_Vm_Synth_Intro", None, Origin::Runtime).unwrap();
    set_prop(&mut world.vm, ak_ev, "ShortId", Value::Int(0x00C0_FFEE));
    set_prop(&mut world.vm, ak_ev, "WwiseName", Value::Str("Ak_Vm_Synth_Intro".into()));
    set_prop(&mut world.vm, ak_ev, "MaxDuration", Value::Float(1.5));

    let ak_op = world.vm.space.alloc(ak_op_cls, "PostIntroVo", Some(main_seq), Origin::Runtime).unwrap();
    set_prop(&mut world.vm, ak_op, "Event", Value::Object(Some(ak_ev)));

    let fade_op = world.vm.space.alloc(fade_cls, "IntroWhiteFade", Some(main_seq), Origin::Runtime).unwrap();
    set_prop(&mut world.vm, fade_op, "FadeOpacity", Value::Float(0.8));
    set_prop(&mut world.vm, fade_op, "FadeTime", Value::Float(0.0));
    set_prop(
        &mut world.vm,
        fade_op,
        "FadeColor",
        Value::structure(
            color_ty,
            vec![Value::Byte(255), Value::Byte(255), Value::Byte(255), Value::Byte(255)],
        ),
    );
    set_prop(&mut world.vm, fade_op, "bPersistFade", Value::Bool(true));

    let door_actor = world.vm.space.alloc(actor_cls, "SynthVmGate_0", None, Origin::Runtime).unwrap();
    let door_var = world.vm.space.alloc(var_obj_cls, "DoorVar", Some(main_seq), Origin::Runtime).unwrap();
    set_prop(&mut world.vm, door_var, "ObjValue", Value::Object(Some(door_actor)));
    let door_op = world.vm.space.alloc(door_cls, "OpenVmGate", Some(main_seq), Origin::Runtime).unwrap();
    set_prop(&mut world.vm, door_op, "DoorState", Value::Str("Open".into()));
    set_prop(
        &mut world.vm,
        door_op,
        "VariableLinks",
        Value::array(vec![Value::structure(
            var_link_ty,
            vec![Value::Str("Target".into()), Value::array(vec![Value::Object(Some(door_var))])],
        )]),
    );

    let den_actor = world.vm.space.alloc(actor_cls, "VmDen_Alpha", None, Origin::Runtime).unwrap();
    let den_var = world.vm.space.alloc(var_obj_cls, "DenVar", Some(main_seq), Origin::Runtime).unwrap();
    set_prop(&mut world.vm, den_var, "ObjValue", Value::Object(Some(den_actor)));
    let pop_op = world.vm.space.alloc(pop_cls, "SpawnVmDen", Some(main_seq), Origin::Runtime).unwrap();
    set_prop(
        &mut world.vm,
        pop_op,
        "VariableLinks",
        Value::array(vec![Value::structure(
            var_link_ty,
            vec![Value::Str("Target".into()), Value::array(vec![Value::Object(Some(den_var))])],
        )]),
    );

    let ev_loaded = world.vm.space.alloc(level_loaded_cls, "LevelLoaded_0", Some(main_seq), Origin::Runtime).unwrap();
    set_prop(&mut world.vm, ev_loaded, "bEnabled", Value::Bool(true));
    let link_to = |op: ObjRef| Value::structure(out_target_ty, vec![Value::Object(Some(op)), Value::Int(0)]);
    let loaded_out = Value::structure(
        out_link_ty,
        vec![
            Value::Str("Loaded and Visible".into()),
            Value::array(vec![link_to(ak_op), link_to(fade_op), link_to(door_op), link_to(pop_op)]),
            Value::Bool(false),
            Value::Float(0.0),
        ],
    );
    set_prop(&mut world.vm, ev_loaded, "OutputLinks", Value::array(vec![loaded_out]));
    set_prop(
        &mut world.vm,
        main_seq,
        "SequenceObjects",
        Value::array(vec![
            Value::Object(Some(ev_loaded)),
            Value::Object(Some(ak_op)),
            Value::Object(Some(fade_op)),
            Value::Object(Some(door_op)),
            Value::Object(Some(pop_op)),
            Value::Object(Some(door_var)),
            Value::Object(Some(den_var)),
        ]),
    );
    world.record_game_sequences([main_seq]).unwrap();

    let matinee = Rc::new(RefCell::new(MatineeRuntime::default().with_kismet_driven(true)));
    let kismet = Rc::new(RefCell::new(KismetRuntime::new(matinee, None)));
    install_kismet_runtime(&mut world, Rc::clone(&kismet)).unwrap();
    notify_level_sequence_bringup(&mut world.vm, SequenceBringupEvent::BeginPlay).unwrap();

    let gw = GameplayWorld::new(
        world,
        make_flat_floor_world(),
        NavMap::new(Vec::new()),
        Gun::new(Err(NotYet::not_read("synthetic test gun", "tests"))),
        true,
    )
    .expect("construct GameplayWorld");

    let mut director = WorldEncounterDirector::new(
        vec![WorldEnemySpawnPoint {
            id: "SynthMap.VmDen_Alpha".to_string(),
            level_name: "SynthMap_P".to_string(),
            location: [750.0, 0.0, 90.0],
            yaw_deg: 180.0,
            archetype: WorldEnemyKind::BullymongMonglet,
            is_boss: false,
            den_radius_uu: 150.0,
            max_active: 1,
            respawn_delay_sec: 30.0,
            blueprint: None,
        }],
        1,
    );
    director.set_encounter_enabled("VmDen_Alpha", false);

    let doors = make_synth_doors("vm_gate", "SynthMap.SynthVmGate_0", false);
    let bridge = ActionBridge::default();
    let mut catalog = GameTextCatalog::default();
    catalog.subtitles.insert("Ak_Vm_Synth_Intro", "Synthetic real-VM Kismet subtitle.");

    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(
        make_flat_floor_world(),
        make_mover_at([0.0, 0.0, 90.0]),
        None,
        stats,
    )
    .with_map_name("SynthMap_P")
    .with_action_bridge(bridge.clone())
    .with_text_catalog(catalog)
    .with_world_encounters(director)
    .with_doors(doors)
    .with_gameplay_world(Box::new(gw));

    let mut drawer = make_headless_drawer(Some(bridge));
    let snap = sim.step(&[], FRAME_60).expect("VM-backed PlayWorld step");
    drawer.snapshot(&snap);

    assert!(sim.kismet_live_authority());
    assert_eq!(sim.kismet_live_telemetry().dialogs_dispatched, 1);
    assert_eq!(sim.kismet_live_telemetry().dialogs_with_short_id, 1);
    assert_eq!(snap.story_dialog_requests[0].ak_event_id, Some(0x00C0_FFEE));
    assert_eq!(
        snap.dialog_subtitle.as_ref().map(|s| s.line.as_str()),
        Some("Synthetic real-VM Kismet subtitle.")
    );
    assert_eq!(drawer.effective_camera_fade_rgba(), Some([255, 255, 255, 204]));
    assert!(sim.doors().doors()[0].phase.is_open_or_opening());
    assert!(sim.world_encounters().unwrap().active_enemy_count() >= 1);
    assert!(sim.kismet_live_telemetry().last_diagnostics.impulses_executed > 0);
}

// ------------------------------------------------------------------------------------------------
// 4. Real-Install E2E Proof (`#[ignore]`): live PlayWorld + WorldHost on Glacial_P / SouthernShelf_P / Sanctuary_P
// ------------------------------------------------------------------------------------------------

fn discover_cooked_dir() -> Option<PathBuf> {
    let candidates = [
        std::env::var_os("OW_GAME_DIR").map(PathBuf::from),
        std::env::var_os("OPENWILLOW_BL2").map(PathBuf::from),
        std::env::var_os("OW_BL2_ROOT").map(PathBuf::from),
        Some(PathBuf::from(
            r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2",
        )),
    ];
    for root in candidates.into_iter().flatten() {
        let cooked = if root
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("CookedPCConsole"))
        {
            root
        } else {
            root.join("WillowGame").join("CookedPCConsole")
        };
        if cooked.join("Glacial_P.upk").is_file() {
            return Some(cooked);
        }
    }
    None
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_live_kismet_play_world_glacial_shelf_sanctuary_e2e() {
    let cooked = discover_cooked_dir().expect(
        "BL2 install not found; set OW_BL2_ROOT / OW_GAME_DIR or install under Steam default path",
    );
    let vo_catalog = WwiseVoCatalog::discover(&cooked, Some("English(US)"));
    let text_catalog = GameTextCatalog::load_for_map(&cooked, &[]);

    let mut failures: Vec<String> = Vec::new();

    for map in ["Glacial_P", "SouthernShelf_P", "Sanctuary_P"] {
        let cooked_for_thread = cooked.clone();
        let map_for_thread = map.to_string();
        let (link, summary) = match GameplayWorldLink::spawn(Box::new(move || {
            build_installed_gameplay(
                cooked_for_thread,
                map_for_thread,
                make_flat_floor_world(),
                NavMap::new(Vec::new()),
                Gun::new(Err(NotYet::not_read("real-install test gun", "tests"))),
                false,
                Vec::new(),
            )
        })) {
            Ok(pair) => pair,
            Err(e) => {
                failures.push(format!("{map}: GameplayWorldLink::spawn failed: {e}"));
                continue;
            }
        };

        let bridge = ActionBridge::default();
        let stats = Rc::new(RefCell::new(PlayStats::default()));
        let mut sim = PlayWorld::new(
            make_flat_floor_world(),
            make_mover_at([0.0, 0.0, 90.0]),
            None,
            Rc::clone(&stats),
        )
        .with_map_name(map)
        .with_action_bridge(bridge.clone())
        .with_text_catalog(text_catalog.clone())
        .with_gameplay_world(Box::new(link));

        let mut drawer = make_headless_drawer(Some(bridge));
        let mut emitted_vo_counts: BTreeMap<String, usize> = BTreeMap::new();
        let mut short_id_vo_hits = 0usize;
        let mut max_fade_alpha = 0.0f32;
        let mut halted_error: Option<String> = None;

        for frame_i in 0..180 {
            let snap = match sim.step(&[], FRAME_60) {
                Ok(s) => s,
                Err(e) => {
                    halted_error = Some(format!("step {}: {e}", frame_i + 1));
                    break;
                }
            };
            drawer.snapshot(&snap);
            max_fade_alpha = max_fade_alpha.max(snap.opening_fade_from_white_alpha);
            for req in &snap.story_dialog_requests {
                if let Some(sid) = req.ak_event_id
                    && !vo_catalog.resolve_event_by_id(sid).is_empty()
                {
                    short_id_vo_hits += 1;
                }
                if let Some(ev) = req.event_name.as_ref() {
                    *emitted_vo_counts.entry(ev.clone()).or_insert(0) += 1;
                }
            }
            if let Some(halt) = stats
                .borrow()
                .world
                .as_ref()
                .and_then(|w| w.last.halted.as_ref())
            {
                halted_error = Some(format!("tick {} halted: {}", halt.tick, halt.message));
                break;
            }
        }

        let tel = sim.kismet_live_telemetry().clone();
        let duplicate_vos: Vec<(String, usize)> = emitted_vo_counts
            .iter()
            .filter(|&(_, &cnt)| cnt > 1)
            .map(|(k, &v)| (k.clone(), v))
            .collect();

        println!("================================================================");
        println!(
            "=== Phase 4A Live PlayWorld {map} E2E (load={}ms, seqs={}, ops={}, impulses={}) ===",
            summary.load_time.as_millis(),
            tel.last_diagnostics.sequences_indexed,
            tel.last_diagnostics.ops_indexed,
            tel.last_diagnostics.impulses_executed,
        );
        println!(
            "authority={} ticks_live={} dialogs_dispatched={} short_ids={} wwise_id_hits={} \
             deduped={} standin_suppressed={} fade_frames={} max_fade_u8={} matinee_act={} \
             matinee_cb={} matinee_ak={} pop_rx={} door_rx={} ai_rx={} mis_rx={} dup_vos={:?} halted={:?}",
            tel.authority_active,
            tel.ticks_with_live_kismet,
            tel.dialogs_dispatched,
            tel.dialogs_with_short_id,
            short_id_vo_hits,
            tel.dialogs_deduplicated,
            tel.stand_in_dialogs_suppressed,
            tel.camera_fade_frames,
            (max_fade_alpha.clamp(0.0, 1.0) * 255.0).round() as u8,
            tel.last_diagnostics.matinee_activations,
            tel.last_diagnostics.matinee_event_callbacks,
            tel.matinee_ak_events_dispatched,
            tel.population_cmds_received,
            tel.door_cmds_received,
            tel.ai_cmds_received,
            tel.mission_cmds_received,
            duplicate_vos,
            halted_error,
        );

        if let Some(err) = halted_error {
            failures.push(format!("{map}: {err}"));
        }
        if !tel.authority_active {
            failures.push(format!("{map}: expected kismet_live_authority == true"));
        }
        if tel.last_diagnostics.sequences_indexed == 0 || tel.last_diagnostics.ops_indexed == 0 {
            failures.push(format!("{map}: expected sequences_indexed > 0 and ops_indexed > 0"));
        }
        if !duplicate_vos.is_empty() {
            failures.push(format!("{map}: duplicate VO lines emitted: {duplicate_vos:?}"));
        }
        if let Some(ec) = sim.early_campaign() {
            if ec.fade_from_white_alpha() != 0.0 {
                failures.push(format!(
                    "{map}: stand-in early_campaign fade_from_white_alpha must be 0.0 under live Kismet"
                ));
            }
        }
    }

    // Part B: Direct real-install `Glacial_P` `World` + `KismetRuntime` + `GameplayWorld` wired
    // straight into `PlayWorld` + `PlayDrawer` with cooked `ClaptrapIntro` sub-sequence triggered,
    // proving real cooked `ShortId`-matched dialogs + Matinee director camera/AkEvents flow cleanly
    // into `PlayWorld::step` -> `VoiceOverBus` with 0 duplicate stand-in dialogs!
    match build_installed(cooked.clone(), "Glacial_P".to_string(), ParityMode::Off) {
        Ok((mut world, summary)) => {
            if let Some(kismet_rc) = kismet_runtime_of(&world.vm) {
                let intro_seqs = kismet_rc.borrow().find_subsequences_by_name("ClaptrapIntro");
                for seq in &intro_seqs {
                    kismet_rc.borrow_mut().activate_subsequence(&mut world.vm, *seq, "");
                }
                let intro_ops: Vec<ObjRef> = {
                    let kr = kismet_rc.borrow();
                    kr.indexed_ops()
                        .iter()
                        .copied()
                        .filter(|&op| {
                            let outer = world.vm.space.heap.get(op).ok().and_then(|o| o.outer);
                            if outer.is_some_and(|o| intro_seqs.contains(&o)) {
                                let cls = ow_attr::eval::class_path(&world.vm.space, op);
                                return cls.contains("TriggerDialog")
                                    || cls.ends_with(".SeqAct_Interp")
                                    || cls.ends_with(".SeqAct_CameraFade");
                            }
                            false
                        })
                        .collect()
                };
                for op in intro_ops {
                    kismet_rc.borrow_mut().activate_op(&mut world.vm, op, 0);
                }

                match GameplayWorld::new(
                    world,
                    make_flat_floor_world(),
                    NavMap::new(Vec::new()),
                    Gun::new(Err(NotYet::not_read("real-install test gun", "tests"))),
                    false,
                ) {
                    Ok(gw) => {
                        let bridge = ActionBridge::default();
                        let stats = Rc::new(RefCell::new(PlayStats::default()));
                        let mut sim = PlayWorld::new(
                            make_flat_floor_world(),
                            make_mover_at([0.0, 0.0, 90.0]),
                            None,
                            Rc::clone(&stats),
                        )
                        .with_map_name("Glacial_P")
                        .with_action_bridge(bridge.clone())
                        .with_text_catalog(text_catalog.clone())
                        .with_gameplay_world(Box::new(gw));

                        let mut drawer = make_headless_drawer(Some(bridge));
                        let mut audio = AudioEngine::new_headless(None, 48_000);
                        let mut emitted_vo_counts: BTreeMap<String, usize> = BTreeMap::new();
                        let mut short_id_vo_hits = 0usize;
                        let mut vo_bus_dispatched = 0usize;
                        let mut halted_error: Option<String> = None;

                        for frame_i in 0..180 {
                            let snap = match sim.step(&[], FRAME_60) {
                                Ok(s) => s,
                                Err(e) => {
                                    halted_error = Some(format!("step {}: {e}", frame_i + 1));
                                    break;
                                }
                            };
                            drawer.snapshot(&snap);
                            for req in &snap.story_dialog_requests {
                                if let Some(sid) = req.ak_event_id
                                    && !vo_catalog.resolve_event_by_id(sid).is_empty()
                                {
                                    short_id_vo_hits += 1;
                                }
                                let _ = audio.enqueue_dialog(req.clone());
                                if audio.active_dialog().is_some() {
                                    vo_bus_dispatched += 1;
                                }
                                if let Some(ev) = req.event_name.as_ref() {
                                    *emitted_vo_counts.entry(ev.clone()).or_insert(0) += 1;
                                }
                            }
                            if let Some(halt) = stats
                                .borrow()
                                .world
                                .as_ref()
                                .and_then(|w| w.last.halted.as_ref())
                            {
                                halted_error =
                                    Some(format!("tick {} halted: {}", halt.tick, halt.message));
                                break;
                            }
                        }

                        let tel = sim.kismet_live_telemetry().clone();
                        let duplicate_vos: Vec<(String, usize)> = emitted_vo_counts
                            .iter()
                            .filter(|&(_, &cnt)| cnt > 1)
                            .map(|(k, &v)| (k.clone(), v))
                            .collect();

                        println!("================================================================");
                        println!(
                            "=== Phase 4A Live PlayWorld Glacial_P ClaptrapIntro E2E (load={}ms, intro_seqs={}) ===",
                            summary.load_time.as_millis(),
                            intro_seqs.len(),
                        );
                        println!(
                            "authority={} ticks_live={} dialogs_dispatched={} short_ids={} wwise_id_hits={} \
                             vo_bus_enqueued={} deduped={} standin_suppressed={} fade_frames={} \
                             matinee_dir_frames={} matinee_ak={} pop_rx={} door_rx={} ai_rx={} mis_rx={} \
                             dup_vos={:?} halted={:?}",
                            tel.authority_active,
                            tel.ticks_with_live_kismet,
                            tel.dialogs_dispatched,
                            tel.dialogs_with_short_id,
                            short_id_vo_hits,
                            vo_bus_dispatched,
                            tel.dialogs_deduplicated,
                            tel.stand_in_dialogs_suppressed,
                            tel.camera_fade_frames,
                            tel.matinee_director_frames,
                            tel.matinee_ak_events_dispatched,
                            tel.population_cmds_received,
                            tel.door_cmds_received,
                            tel.ai_cmds_received,
                            tel.mission_cmds_received,
                            duplicate_vos,
                            halted_error,
                        );

                        if let Some(err) = halted_error {
                            failures.push(format!("Glacial_P ClaptrapIntro: {err}"));
                        }
                        if tel.dialogs_dispatched == 0 || tel.dialogs_with_short_id == 0 {
                            failures.push(format!(
                                "Glacial_P ClaptrapIntro: expected live ShortId dialogs dispatched > 0, got dispatched={} short_ids={}",
                                tel.dialogs_dispatched, tel.dialogs_with_short_id
                            ));
                        }
                        if short_id_vo_hits == 0 {
                            failures.push(
                                "Glacial_P ClaptrapIntro: expected >= 1 live dialog ShortId resolved in real WwiseVoCatalog"
                                    .to_string(),
                            );
                        }
                        if vo_bus_dispatched == 0 {
                            failures.push(
                                "Glacial_P ClaptrapIntro: expected vo_bus_dispatched > 0".to_string(),
                            );
                        }
                        if tel.stand_in_dialogs_suppressed == 0 {
                            failures.push(
                                "Glacial_P ClaptrapIntro: expected stand_in_dialogs_suppressed >= 1"
                                    .to_string(),
                            );
                        }
                        if !duplicate_vos.is_empty() {
                            failures.push(format!(
                                "Glacial_P ClaptrapIntro: duplicate VO lines emitted: {duplicate_vos:?}"
                            ));
                        }
                    }
                    Err(e) => failures.push(format!("Glacial_P ClaptrapIntro GameplayWorld::new: {e}")),
                }
            } else {
                failures.push("Glacial_P ClaptrapIntro: KismetRuntime not installed".to_string());
            }
        }
        Err(e) => failures.push(format!("Glacial_P ClaptrapIntro build_installed failed: {e}")),
    }

    assert!(
        failures.is_empty(),
        "Phase 4A real-install PlayWorld Kismet E2E failures:\n{}",
        failures.join("\n")
    );
}
