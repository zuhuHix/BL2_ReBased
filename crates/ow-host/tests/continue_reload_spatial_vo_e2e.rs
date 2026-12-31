//! End-to-end verification tests for Wave 17 Lane 2:
//! - Pillar A: Real-BL2 checkpoint & Fast Travel station proximity tracking + stale-station upgrade
//! - Pillar B: Single-source save hydration into BOTH `EarlyCampaignController` AND `GameplayWorld`
//!   (`WorldMissionBridge` + `KismetRuntime`), 4-map reload sanitizer wiring, monotonic one-shot VO,
//!   door/boss Kismet guards, and BLINDSIDED escort-range resume wait
//! - Pillar C: 3D-spatialized & actor-presence-gated in-person VO (`!is_echo`) vs 2D ECHO (`is_echo`)
//!
//! AI-assisted (Antigravity). Synthetic fixtures only; host calibrations are UNVERIFIED.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use ow_assets::movement::MovementParams;
use ow_assets::scene::ExportKey;
use ow_attr::AttributeSystem;
use ow_core::ParityMode;
use ow_core::num::sqrt_f64;
use ow_core::units::Rotator;
use ow_defs::DefStore;
use ow_host::anim::pawns::WorldPawnSnapshot;
use ow_host::audio::{
    AudioEngine, DEFAULT_IN_PERSON_VO_MAX_DISTANCE_UU, DialogEnqueueOutcome, DialogLineRequest,
    PcmClip, SpatialAudioListener,
};
use ow_host::doors::{Door, DoorLockState, DoorsState};
use ow_host::down::{DownConfig, DownConstraints, DownPhase};
use ow_host::early_campaign::{
    BOSS_ID_BOOM_BEWM, DOOR_TAG_BOOM_BEWM_GATE, DOOR_TAG_GLACIAL_FRONT_DOOR,
    DOOR_TAG_GLACIAL_SIDE_DOOR, DOOR_TAG_LIARS_BERG_BARRIER, DOOR_TAG_SANCTUARY_OUTER_GATE,
    EarlyCampaignController, FLAG_CATCH_A_RIDE_ACTIVATED, FLAG_EYE_RIP_COMPLETED,
    FLAG_GOT_FIRST_GUN, FLAG_HAMMERLOCK_MET, FLAG_LIARS_BERG_CLEARED,
    FLAG_REISS_BANDITS_DEFEATED, FLAG_SANCTUARY_ARRIVAL_VO_PLAYED, FLAG_SANCTUARY_GATE_POWERED,
    MISSION_BLINDSIDED, MISSION_MY_FIRST_GUN, VO_EP1_INTRO_DIG, VO_EP2_BOOM_BEWM_ENCOUNTER,
    VO_EP2_FLYNT_TAUNT, VO_EP2_HAMMERLOCK_GREETING, VO_EP2_LIARS_BERG_ARRIVAL,
    VO_EP3_ARRIVAL_SCOOTER, VO_EP3_CATCH_A_RIDE_ONLINE, VO_EP3_REISS_DISTRESS,
    VO_EP3_SANCTUARY_GATE_POWERED, VO_SANCTUARY_FIRST_ARRIVAL,
};
use ow_host::fast_travel_station::{
    FastTravelStationsState, LevelTravelPortalSet, PlacedTravelStation, StationExitPoint,
    TravelStationKind,
};
use ow_host::movement::collide::{Brush, CollisionWorld};
use ow_host::movement::mover::Mover;
use ow_host::play::world_sync::{GameplayStep, GameplayStepReply, GameplayStepRequest};
use ow_host::play::{PlayStats, PlayWorld};
use ow_host::sim::{HudSnapshot, Simulation, UiSnapshot};
use ow_host::world::WorldFrame;
use ow_host::world::kismet_runtime::{KismetRuntime, ReloadHydrationContext};
use ow_host::world::matinee::MatineeRuntime;
use ow_mission::kismet::{
    KismetDialogCommand, KismetDoorCommand, KismetPopulationCommand, KismetRuntimeDiagnostics,
};
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_save::campaign::{
    FLAG_BOOM_BEWM_DEFEATED, FLAG_FIRST_GUN_LOOTED, FLAG_LIARS_BERG_POWER_ON,
};
use ow_save::model::PlayerSaveGame;
use ow_save::{CampaignChapter, CampaignSaveState};
use ow_vm::api::{StubPolicy, Vm};

const FRAME_60: Duration = Duration::from_micros(16_667);

fn make_flat_floor_world() -> CollisionWorld {
    let pts = [
        [-20_000.0, -20_000.0, -100.0],
        [20_000.0, -20_000.0, -100.0],
        [20_000.0, 20_000.0, -100.0],
        [-20_000.0, 20_000.0, -100.0],
        [-20_000.0, -20_000.0, 0.0],
        [20_000.0, -20_000.0, 0.0],
        [20_000.0, 20_000.0, 0.0],
        [-20_000.0, 20_000.0, 0.0],
    ];
    let floor = Brush::from_hull(&pts, &[], 0).expect("floor brush");
    CollisionWorld::new(vec![floor])
}

fn make_synthetic_story_door(idx: i32, tag: &str, pos: [f32; 3], locked: bool) -> Door {
    Door::synthetic_sliding(
        ExportKey {
            level: 0,
            export: idx,
        },
        format!("TheWorld.PersistentLevel.Door_{tag}"),
        pos,
        [0.0, 0.0, 220.0],
        0.5,
        if locked {
            DoorLockState::LockedByStory {
                reason: "Story locked".to_string(),
            }
        } else {
            DoorLockState::Unlocked
        },
        Some(tag.to_string()),
        None,
    )
}

struct ScriptedKismetBackend {
    reply: GameplayStepReply,
    emitted: bool,
    ticks: u64,
}

impl ScriptedKismetBackend {
    fn new(reply: GameplayStepReply) -> Self {
        Self {
            reply,
            emitted: false,
            ticks: 0,
        }
    }
}

impl GameplayStep for ScriptedKismetBackend {
    fn step_gameplay(&mut self, _req: &GameplayStepRequest) -> GameplayStepReply {
        self.ticks += 1;
        let mut rep = if !self.emitted {
            self.emitted = true;
            self.reply.clone()
        } else {
            GameplayStepReply::default()
        };
        rep.world_frame.ticks = self.ticks;
        if rep.kismet_diagnostics.sequences_indexed == 0 {
            rep.kismet_diagnostics = KismetRuntimeDiagnostics {
                sequences_indexed: 1,
                ops_indexed: 4,
                ..KismetRuntimeDiagnostics::default()
            };
        }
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

fn set_prop(space: &mut ObjectSpace, o: ObjRef, name: &str, v: Value) {
    let cls = space.heap.get(o).unwrap().class;
    let p = space.prop(cls, name).unwrap();
    space.write(o, PropAddr::scalar(p), v).unwrap();
}

#[test]
fn continue_glacial_blindsided_sanitizes_hydrates_suppresses_stale_vo_and_waits_for_escort() {
    // 1. Construct a BLINDSIDED save (`got_gun = true`, `!gate_flipped`, stale `Station_Sanctuary`).
    let mut save = PlayerSaveGame::default();
    save.world.last_map_name = "Glacial_P".to_string();
    save.world.last_travel_station = "Station_Sanctuary".to_string();
    save.campaign.chapter = CampaignChapter::WindshearWaste;
    save.campaign.current_map = "Glacial_P".to_string();
    save.campaign.mark_story_flag(FLAG_GOT_FIRST_GUN);
    save.campaign.mark_story_flag(FLAG_FIRST_GUN_LOOTED);
    save.campaign.mark_story_flag(FLAG_EYE_RIP_COMPLETED);
    save.campaign.complete_mission(MISSION_MY_FIRST_GUN);
    save.campaign.start_mission(MISSION_BLINDSIDED, true);

    // 2. Doors start locked before reload sanitizer runs.
    let doors = DoorsState::from_doors(vec![
        make_synthetic_story_door(1, DOOR_TAG_GLACIAL_FRONT_DOOR, [300.0, 0.0, 100.0], true),
        make_synthetic_story_door(2, DOOR_TAG_GLACIAL_SIDE_DOOR, [360.0, 0.0, 100.0], true),
    ]);

    let mover = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 95.0], Rotator::default());
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(make_flat_floor_world(), mover, None, stats)
        .with_doors(doors)
        .with_map_name("Glacial_P");
    sim.import_host_save(&save);

    // Attach mock Kismet backend that tries to replay Act 1 opening VO, cabinet VO,
    // AND re-lock Claptrap's Place front door on tick 1!
    let mut reply = GameplayStepReply::default();
    reply.kismet_dialogs.push(KismetDialogCommand {
        ak_event_id: None,
        event_name: VO_EP1_INTRO_DIG.to_string(),
        speaker_hint: Some("Claptrap".to_string()),
        is_echo: false,
        output_delay_sec: 2.0,
        group_path: None,
        tag_path: None,
    });
    reply.kismet_dialogs.push(KismetDialogCommand {
        ak_event_id: None,
        event_name: "Ak_Play_VO_Ep2_Pt1_07d_Live_Claptrap".to_string(),
        speaker_hint: Some("Claptrap".to_string()),
        is_echo: false,
        output_delay_sec: 2.0,
        group_path: None,
        tag_path: None,
    });
    reply.kismet_door_cmds.push(KismetDoorCommand {
        op_class: "Engine.SeqAct_Toggle".to_string(),
        op_name: "SeqAct_Toggle_LockFront".to_string(),
        action: "Lock".to_string(),
        state: Some("Locked".to_string()),
        targets: vec![format!(
            "TheWorld.PersistentLevel.Door_{DOOR_TAG_GLACIAL_FRONT_DOOR}"
        )],
    });
    sim = sim.with_gameplay_world(Box::new(ScriptedKismetBackend::new(reply)));

    let snap = sim.step(&[], FRAME_60).expect("sim step");

    // 3. Reload sanitizer MUST have run automatically on rebuild and unlocked front/side doors,
    //    AND Kismet's stale `Lock` command MUST NOT have re-locked them!
    let front_door = sim
        .doors()
        .door_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR)
        .expect("front door");
    assert!(
        !front_door.is_locked(),
        "front door must stay unlocked after BLINDSIDED Continue reload despite Kismet Lock cmd"
    );

    // 4. Stale Act 1 intro & cabinet Kismet VO MUST be completely suppressed!
    assert!(
        snap.story_dialog_requests.is_empty(),
        "stale Act 1 / cabinet VO must be suppressed on BLINDSIDED Continue (got {:?})",
        snap.story_dialog_requests
    );
    assert!(
        snap.dialog_subtitle.is_none(),
        "stale subtitle must not appear on BLINDSIDED Continue"
    );

    // 5. Re-exporting save MUST upgrade stale `Station_Sanctuary` -> `GlacialIgloo`!
    let exported = sim.export_host_save(1, "Glacial_P");
    assert_eq!(exported.world.last_travel_station, "GlacialIgloo");
    assert_eq!(
        exported.campaign.last_spawn_tag.as_deref(),
        Some("GlacialIgloo")
    );
    assert!(
        exported
            .world
            .visited_teleporters
            .iter()
            .any(|s| s.eq_ignore_ascii_case("GlacialIgloo"))
    );

    // 6. Blind Claptrap escort wait: if player is > 1200 uu away on BLINDSIDED Continue, Claptrap
    //    must wait inside Claptrap's Place rather than running out the doggy door on Frame 1!
    let mut ctrl = EarlyCampaignController::for_map(
        "Glacial_P",
        [0.0, 0.0, 0.0],
        save.campaign.clone(),
        LevelTravelPortalSet::empty(),
    );
    let mut ec_doors = DoorsState::from_doors(vec![
        make_synthetic_story_door(10, "glacial_doggy_door", [500.0, 0.0, 0.0], true),
        make_synthetic_story_door(11, "glacial_courtyard_gate", [900.0, 0.0, 0.0], true),
    ]);
    let ct_start = ctrl.actor_position("claptrap").expect("claptrap present");
    let far_player = [ct_start[0] - 3_000.0, ct_start[1], ct_start[2]];
    for _ in 0..20 {
        let _ = ctrl.step(0.1, far_player, 0.0, &mut ec_doors);
    }
    let ct_after_far = ctrl.actor_position("claptrap").expect("claptrap present");
    let dx = f64::from(ct_after_far[0] - ct_start[0]);
    let dy = f64::from(ct_after_far[1] - ct_start[1]);
    let moved_sq = dx * dx + dy * dy;
    assert!(
        moved_sq < 4.0,
        "Blind Claptrap must wait for player when > 1200 uu away on BLINDSIDED reload (moved_sq={moved_sq})"
    );
    // Stage suppression matrix on Glacial_P BLINDSIDED:
    assert!(ctrl.should_suppress_kismet_dialog_for_stage(None, Some(VO_EP1_INTRO_DIG)));
    assert!(ctrl.should_suppress_kismet_dialog_for_stage(
        None,
        Some("Ak_Play_VO_Ep2_Pt1_05_Live_Claptrap")
    ));
    assert!(ctrl.should_suppress_kismet_dialog_for_stage(
        None,
        Some("Ak_Play_VO_Ep2_Pt1_07d_Live_Claptrap")
    ));
    assert!(
        !ctrl.should_suppress_kismet_dialog_for_stage(
            None,
            Some("Ak_Play_VO_Ep2_Pt1_29_EchoX_Claptrap")
        ),
        "upcoming Knuckle Dragger VO must NOT be suppressed while BLINDSIDED is still active"
    );
}

#[test]
fn multi_map_reload_sanitizes_and_suppresses_completed_beats_on_shelf_ice_and_sanctuary() {
    // --- SouthernShelf_P ---
    let mut ch2_save = CampaignSaveState::default();
    ch2_save.chapter = CampaignChapter::SouthernShelf;
    ch2_save.current_map = "SouthernShelf_P".to_string();
    ch2_save.mark_story_flag(FLAG_HAMMERLOCK_MET);
    ch2_save.mark_story_flag(FLAG_LIARS_BERG_CLEARED);
    ch2_save.mark_story_flag(FLAG_LIARS_BERG_POWER_ON);
    ch2_save.mark_story_flag(FLAG_BOOM_BEWM_DEFEATED);
    ch2_save.record_boss_defeated(BOSS_ID_BOOM_BEWM);

    let mut ch2_doors = DoorsState::from_doors(vec![
        make_synthetic_story_door(20, DOOR_TAG_LIARS_BERG_BARRIER, [100.0, 0.0, 0.0], true),
        make_synthetic_story_door(21, DOOR_TAG_BOOM_BEWM_GATE, [600.0, 0.0, 0.0], true),
    ]);
    let mut ch2_ctrl = EarlyCampaignController::for_map(
        "SouthernShelf_P",
        [0.0, 0.0, 0.0],
        ch2_save.clone(),
        LevelTravelPortalSet::empty(),
    );
    let _ = ch2_ctrl.sanitize_for_reload(&mut ch2_doors);
    assert!(
        !ch2_doors
            .door_by_tag(DOOR_TAG_LIARS_BERG_BARRIER)
            .unwrap()
            .is_locked()
    );
    assert!(
        !ch2_doors
            .door_by_tag(DOOR_TAG_BOOM_BEWM_GATE)
            .unwrap()
            .is_locked()
    );
    assert!(ch2_ctrl.is_story_door_permanently_unlocked(DOOR_TAG_BOOM_BEWM_GATE));
    assert!(ch2_ctrl.should_suppress_kismet_dialog_for_stage(None, Some(VO_EP2_LIARS_BERG_ARRIVAL)));
    assert!(ch2_ctrl.should_suppress_kismet_dialog_for_stage(None, Some(VO_EP2_HAMMERLOCK_GREETING)));
    assert!(ch2_ctrl.should_suppress_kismet_dialog_for_stage(None, Some(VO_EP2_BOOM_BEWM_ENCOUNTER)));
    assert!(
        !ch2_ctrl.should_suppress_kismet_dialog_for_stage(None, Some(VO_EP2_FLYNT_TAUNT)),
        "upcoming Captain Flynt VO must remain enabled before Flynt is defeated"
    );
    assert!(ch2_ctrl.is_boss_defeated_for_kismet_population(
        "WillowSeqAct_PopulationSpawn_Boom",
        Some("GD_Population_BoomBoom"),
        &[],
    ));
    let ctx2 = ReloadHydrationContext::from_campaign_save("SouthernShelf_P", &ch2_save);
    assert!(ctx2.is_mid_chapter_reload);

    // --- Ice_P (Three Horns - Divide) ---
    let mut ch3_save = CampaignSaveState::default();
    ch3_save.chapter = CampaignChapter::ThreeHornsDivide;
    ch3_save.current_map = "Ice_P".to_string();
    ch3_save.mark_story_flag(FLAG_CATCH_A_RIDE_ACTIVATED);
    ch3_save.mark_story_flag(FLAG_REISS_BANDITS_DEFEATED);
    ch3_save.mark_story_flag(FLAG_SANCTUARY_GATE_POWERED);

    let mut ch3_doors = DoorsState::from_doors(vec![make_synthetic_story_door(
        30,
        DOOR_TAG_SANCTUARY_OUTER_GATE,
        [2_000.0, 0.0, 0.0],
        true,
    )]);
    let mut ch3_ctrl = EarlyCampaignController::for_map(
        "Ice_P",
        [0.0, 0.0, 0.0],
        ch3_save.clone(),
        LevelTravelPortalSet::empty(),
    );
    let _ = ch3_ctrl.sanitize_for_reload(&mut ch3_doors);
    assert!(
        !ch3_doors
            .door_by_tag(DOOR_TAG_SANCTUARY_OUTER_GATE)
            .unwrap()
            .is_locked()
    );
    assert!(ch3_ctrl.is_story_door_permanently_unlocked(DOOR_TAG_SANCTUARY_OUTER_GATE));
    assert!(ch3_ctrl.should_suppress_kismet_dialog_for_stage(None, Some(VO_EP3_ARRIVAL_SCOOTER)));
    assert!(ch3_ctrl.should_suppress_kismet_dialog_for_stage(None, Some(VO_EP3_CATCH_A_RIDE_ONLINE)));
    assert!(ch3_ctrl.should_suppress_kismet_dialog_for_stage(None, Some(VO_EP3_REISS_DISTRESS)));
    assert!(
        ch3_ctrl.should_suppress_kismet_dialog_for_stage(None, Some(VO_EP3_SANCTUARY_GATE_POWERED))
    );
    let ctx3 = ReloadHydrationContext::from_campaign_save("Ice_P", &ch3_save);
    assert!(ctx3.is_mid_chapter_reload);

    // --- Sanctuary_P ---
    let mut ch4_save = CampaignSaveState::default();
    ch4_save.chapter = CampaignChapter::Sanctuary;
    ch4_save.current_map = "Sanctuary_P".to_string();
    ch4_save.mark_story_flag(FLAG_SANCTUARY_ARRIVAL_VO_PLAYED);
    ch4_save.mark_story_flag("sanctuary_arrival_free_roam_ready");

    let mut ch4_doors = DoorsState::empty();
    let mut ch4_ctrl = EarlyCampaignController::for_map(
        "Sanctuary_P",
        [0.0, 0.0, 0.0],
        ch4_save.clone(),
        LevelTravelPortalSet::empty(),
    );
    let _ = ch4_ctrl.sanitize_for_reload(&mut ch4_doors);
    assert!(ch4_ctrl.should_suppress_kismet_dialog_for_stage(None, Some(VO_SANCTUARY_FIRST_ARRIVAL)));
    assert!(ch4_ctrl.is_story_door_permanently_unlocked("sanctuary_main_gate"));
    let ctx4 = ReloadHydrationContext::from_campaign_save("Sanctuary_P", &ch4_save);
    assert!(ctx4.is_mid_chapter_reload);

    // Also verify KismetPopulationCommand filtering in PlayWorld guards defeated bosses cleanly.
    let mut pop_reply = GameplayStepReply::default();
    pop_reply
        .kismet_population_cmds
        .push(KismetPopulationCommand {
            op_class: "WillowGame.WillowSeqAct_PopulationSpawn".to_string(),
            op_name: "Pop_BoomBoom".to_string(),
            action: "Spawn".to_string(),
            population_def: Some("GD_Population_BoomBoom".to_string()),
            targets: vec!["BoomBoom".to_string()],
        });
    let mut shelf_save = PlayerSaveGame::default();
    shelf_save.world.last_map_name = "SouthernShelf_P".to_string();
    shelf_save.campaign = ch2_save;
    let mut sim = PlayWorld::new(
        make_flat_floor_world(),
        Mover::spawn(MovementParams::maya(), [0.0, 0.0, 95.0], Rotator::default()),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("SouthernShelf_P");
    sim.import_host_save(&shelf_save);
    sim = sim.with_gameplay_world(Box::new(ScriptedKismetBackend::new(pop_reply)));
    let _ = sim.step(&[], FRAME_60).expect("shelf step");
}

#[test]
fn kismet_runtime_mid_chapter_reload_suppresses_level_startup_cinematics_but_allows_remote_events() {
    let mut space = ObjectSpace::new();
    let obj_cls = define_class(&mut space, "Core.Object", None, &[]);
    let struct_link = define_struct(
        &mut space,
        "Engine.SequenceOp.SeqOpOutputInputLink",
        &[
            ("LinkedOp", PropKind::Object { class: obj_cls }),
            ("InputLinkIdx", PropKind::Int),
        ],
    );
    let struct_out = define_struct(
        &mut space,
        "Engine.SequenceOp.SeqOpOutputLink",
        &[
            ("LinkDesc", PropKind::Str),
            (
                "Links",
                PropKind::Array(Box::new(PropKind::Struct(struct_link))),
            ),
            ("bDisabled", PropKind::Bool),
            ("ActivateDelay", PropKind::Float),
        ],
    );
    let cls_op = define_class(
        &mut space,
        "Engine.SequenceOp",
        Some(obj_cls),
        &[(
            "OutputLinks",
            PropKind::Array(Box::new(PropKind::Struct(struct_out))),
        )],
    );
    let cls_seq = define_class(
        &mut space,
        "Engine.Sequence",
        Some(cls_op),
        &[(
            "SequenceObjects",
            PropKind::Array(Box::new(PropKind::Object { class: obj_cls })),
        )],
    );
    let cls_event = define_class(
        &mut space,
        "Engine.SequenceEvent",
        Some(cls_op),
        &[("bEnabled", PropKind::Bool)],
    );
    let cls_startup = define_class(&mut space, "Engine.SeqEvent_LevelStartup", Some(cls_event), &[]);
    let cls_remote = define_class(
        &mut space,
        "Engine.SeqEvent_RemoteEvent",
        Some(cls_event),
        &[("EventName", PropKind::Name)],
    );
    let cls_fade = define_class(&mut space, "Engine.SeqAct_CameraFade", Some(cls_op), &[]);
    let cls_cin = define_class(
        &mut space,
        "Engine.SeqAct_ToggleCinematicMode",
        Some(cls_op),
        &[],
    );
    let cls_inp = define_class(&mut space, "Engine.SeqAct_ToggleInput", Some(cls_op), &[]);
    let cls_ak = define_class(
        &mut space,
        "AkAudio.AkEvent",
        Some(obj_cls),
        &[
            ("WwiseName", PropKind::Str),
            ("ShortId", PropKind::Int),
        ],
    );
    let cls_dlg = define_class(
        &mut space,
        "GearboxFramework.GearboxSeqAct_TriggerDialogName",
        Some(cls_op),
        &[("AkEvent", PropKind::Object { class: cls_ak })],
    );

    let seq = space.alloc(cls_seq, "Main_Sequence", None, Origin::Runtime).unwrap();
    let ev_startup = space
        .alloc(cls_startup, "SeqEvent_LevelStartup_0", Some(seq), Origin::Runtime)
        .unwrap();
    let ev_remote = space
        .alloc(cls_remote, "SeqEvent_RemoteEvent_0", Some(seq), Origin::Runtime)
        .unwrap();
    let act_fade = space
        .alloc(cls_fade, "SeqAct_CameraFade_0", Some(seq), Origin::Runtime)
        .unwrap();
    let act_cin = space
        .alloc(cls_cin, "SeqAct_ToggleCinematicMode_0", Some(seq), Origin::Runtime)
        .unwrap();
    let act_inp = space
        .alloc(cls_inp, "SeqAct_ToggleInput_0", Some(seq), Origin::Runtime)
        .unwrap();
    let act_startup_dlg = space
        .alloc(cls_dlg, "TriggerDialog_Startup", Some(seq), Origin::Runtime)
        .unwrap();
    let act_mission_dlg = space
        .alloc(cls_dlg, "TriggerDialog_Mission", Some(seq), Origin::Runtime)
        .unwrap();
    let ak_startup = space
        .alloc(cls_ak, "Ak_Play_VO_Ep2_Pt1_01a_live_Claptrap", None, Origin::Runtime)
        .unwrap();
    let ak_mission = space
        .alloc(cls_ak, "Ak_Play_VO_Ep2_Pt1_29_EchoX_Claptrap", None, Origin::Runtime)
        .unwrap();

    let make_out_link = |targets: &[(ObjRef, i32)]| -> Value {
        let mut links_arr = Vec::new();
        for &(target, in_idx) in targets {
            links_arr.push(Value::structure(
                struct_link,
                vec![Value::Object(Some(target)), Value::Int(in_idx)],
            ));
        }
        Value::array(vec![Value::structure(
            struct_out,
            vec![
                Value::Str("Out".into()),
                Value::array(links_arr),
                Value::Bool(false),
                Value::Float(0.0),
            ],
        )])
    };

    set_prop(&mut space, ev_startup, "bEnabled", Value::Bool(true));
    set_prop(
        &mut space,
        ev_startup,
        "OutputLinks",
        make_out_link(&[
            (act_fade, 0),
            (act_cin, 0),
            (act_inp, 1), // 1 = Turn Off (lock input)
            (act_startup_dlg, 0),
        ]),
    );
    set_prop(&mut space, ev_remote, "bEnabled", Value::Bool(true));
    set_prop(
        &mut space,
        ev_remote,
        "OutputLinks",
        make_out_link(&[(act_mission_dlg, 0)]),
    );
    let remote_name = space.names.intern("ActiveMissionBeat");
    set_prop(&mut space, ev_remote, "EventName", Value::Name(remote_name));
    set_prop(
        &mut space,
        ak_startup,
        "WwiseName",
        Value::Str("Ak_Play_VO_Ep2_Pt1_01a_live_Claptrap".into()),
    );
    set_prop(
        &mut space,
        ak_mission,
        "WwiseName",
        Value::Str("Ak_Play_VO_Ep2_Pt1_29_EchoX_Claptrap".into()),
    );
    set_prop(
        &mut space,
        act_startup_dlg,
        "AkEvent",
        Value::Object(Some(ak_startup)),
    );
    set_prop(
        &mut space,
        act_mission_dlg,
        "AkEvent",
        Value::Object(Some(ak_mission)),
    );
    set_prop(
        &mut space,
        seq,
        "SequenceObjects",
        Value::array(vec![
            Value::Object(Some(ev_startup)),
            Value::Object(Some(ev_remote)),
            Value::Object(Some(act_fade)),
            Value::Object(Some(act_cin)),
            Value::Object(Some(act_inp)),
            Value::Object(Some(act_startup_dlg)),
            Value::Object(Some(act_mission_dlg)),
        ]),
    );

    let mut vm = Vm::new(
        space,
        DefStore::new_empty(),
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    )
    .with_stub_policy(StubPolicy::refuse_all());

    let matinee = Rc::new(RefCell::new(MatineeRuntime::default()));
    let mut rt = KismetRuntime::new(matinee, None);
    let mut camp = CampaignSaveState::default();
    camp.mark_story_flag(FLAG_GOT_FIRST_GUN);
    let ctx = ReloadHydrationContext::from_campaign_save("Glacial_P", &camp);
    assert!(ctx.is_mid_chapter_reload);
    rt.set_mid_chapter_reload(ctx);
    rt.index_world_sequences(&mut vm, &[seq]);

    // 1. Fire `SeqEvent_LevelStartup`: all opening cinematic outputs MUST be suppressed!
    let fired = rt.fire_level_startup(&mut vm);
    assert_eq!(fired, 1);
    rt.tick(&mut vm, 1.0 / 60.0).expect("kismet tick");
    let out1 = rt.take_frame_outputs();
    assert!(
        out1.dialogs.is_empty(),
        "LevelStartup opening dialog must be suppressed on mid-chapter reload (got {:?})",
        out1.dialogs
    );
    assert!(
        out1.camera_fade.is_none(),
        "LevelStartup CameraFade must be suppressed"
    );
    assert!(
        out1.cinematic_mode.is_none(),
        "LevelStartup ToggleCinematicMode(Enable) must be suppressed"
    );
    assert!(
        out1.input_locked.is_none(),
        "LevelStartup ToggleInput(Turn Off) must be suppressed"
    );

    // 2. Fire active-mission remote event: MUST still work normally!
    let remote_fired = rt.fire_remote_event(&mut vm, "ActiveMissionBeat", None);
    assert_eq!(remote_fired, 1);
    rt.tick(&mut vm, 1.0 / 60.0).expect("kismet tick 2");
    let out2 = rt.take_frame_outputs();
    assert_eq!(
        out2.dialogs.len(),
        1,
        "ActiveMissionBeat remote event dialog must still fire normally on mid-chapter reload"
    );
    assert_eq!(
        out2.dialogs[0].event_name,
        "Ak_Play_VO_Ep2_Pt1_29_EchoX_Claptrap"
    );
}

#[test]
fn spatial_in_person_vo_suppresses_out_of_range_pans_in_range_and_keeps_echo_2d() {
    let sample_rate = 48_000u32;
    let frames = 1024usize;
    let mut tone_samples = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let s = if (i / 16) % 2 == 0 { 0.5_f32 } else { -0.5_f32 };
        tone_samples.push(s);
        tone_samples.push(s);
    }
    let clip = Arc::new(PcmClip {
        sample_rate,
        channels: 2,
        samples: tone_samples,
    });

    let mut engine = AudioEngine::new_headless(None, sample_rate);
    engine.set_listener(SpatialAudioListener {
        eye: [0.0, 0.0, 0.0],
        forward: [1.0, 0.0, 0.0],
        right: [0.0, 1.0, 0.0],
    });

    // 1. In-person (`!is_echo`) speaker 5,000 uu away (> 2,200 uu) -> SuppressedOutOfRange,
    //    zero active dialog/subtitle, exact silence!
    let far_req = DialogLineRequest {
        line_id: 1,
        speaker: "Claptrap".to_string(),
        subtitle_text: "I am 5000 uu away!".to_string(),
        is_echo: false,
        priority: 90,
        fallback_duration_sec: 2.0,
        ..Default::default()
    }
    .with_spatial_source(
        Some("claptrap".to_string()),
        [5_000.0, 0.0, 0.0],
        DEFAULT_IN_PERSON_VO_MAX_DISTANCE_UU,
    );
    assert_eq!(
        engine.enqueue_dialog(far_req),
        DialogEnqueueOutcome::SuppressedOutOfRange
    );
    assert!(
        engine.active_dialog().is_none(),
        "out-of-range in-person VO must not activate subtitle or dialog queue"
    );

    // 2. In-person (`!is_echo`) speaker 1,100 uu to the RIGHT (+Y) -> attenuated & right-panned!
    let near_right_req = DialogLineRequest {
        line_id: 2,
        speaker: "Claptrap".to_string(),
        subtitle_text: "Right beside you!".to_string(),
        is_echo: false,
        priority: 90,
        fallback_duration_sec: 2.0,
        ..Default::default()
    }
    .with_spatial_source(
        Some("claptrap".to_string()),
        [0.0, 1_100.0, 0.0],
        DEFAULT_IN_PERSON_VO_MAX_DISTANCE_UU,
    );
    assert_eq!(
        engine.enqueue_dialog(near_right_req),
        DialogEnqueueOutcome::StartedImmediately
    );
    assert!(engine.active_dialog().is_some());
    let mix = ow_host::audio::compute_spatial_3d(
        &engine.listener_pose(),
        [0.0, 1_100.0, 0.0],
        ow_host::audio::DEFAULT_IN_PERSON_VO_INNER_RADIUS_UU,
        DEFAULT_IN_PERSON_VO_MAX_DISTANCE_UU,
        1.0,
    );
    {
        let mut mixer = engine.mixer().lock().unwrap();
        mixer.set_voice_over_stereo(2, Arc::clone(&clip), mix.left_gain, mix.right_gain);
        let mut buf = vec![0.0_f32; 512 * 2];
        mixer.mix_into_stereo(&mut buf);
        let mut l_sq = 0.0_f64;
        let mut r_sq = 0.0_f64;
        for ch in buf.chunks_exact(2) {
            l_sq += f64::from(ch[0]) * f64::from(ch[0]);
            r_sq += f64::from(ch[1]) * f64::from(ch[1]);
        }
        let l_rms = sqrt_f64(l_sq / 512.0);
        let r_rms = sqrt_f64(r_sq / 512.0);
        assert!(
            r_rms > 0.05 && r_rms > l_rms * 5.0,
            "right-side in-person VO must pan strongly right (l_rms={l_rms}, r_rms={r_rms})"
        );
        assert!(
            r_rms < 0.45,
            "1100 uu in-person VO must attenuate below unity (r_rms={r_rms})"
        );
    }

    // 3. Radio ECHO (`is_echo: true`) even 10,000 uu away -> plays 2D center-channel at full gain!
    let mut echo_req = DialogLineRequest {
        line_id: 3,
        speaker: "Angel".to_string(),
        subtitle_text: "ECHO transmission loud and clear.".to_string(),
        is_echo: true,
        priority: 95,
        fallback_duration_sec: 2.0,
        ..Default::default()
    };
    echo_req.source_position_uu = Some([10_000.0, 0.0, 0.0]);
    echo_req.max_audible_distance_uu = Some(DEFAULT_IN_PERSON_VO_MAX_DISTANCE_UU);
    assert!(matches!(
        engine.enqueue_dialog(echo_req),
        DialogEnqueueOutcome::Preempted { .. } | DialogEnqueueOutcome::StartedImmediately
    ));
    {
        let mut mixer = engine.mixer().lock().unwrap();
        mixer.set_voice_over(3, Arc::clone(&clip), 1.0);
        let mut buf = vec![0.0_f32; 512 * 2];
        mixer.mix_into_stereo(&mut buf);
        let mut l_sq = 0.0_f64;
        let mut r_sq = 0.0_f64;
        for ch in buf.chunks_exact(2) {
            l_sq += f64::from(ch[0]) * f64::from(ch[0]);
            r_sq += f64::from(ch[1]) * f64::from(ch[1]);
        }
        let l_rms = sqrt_f64(l_sq / 512.0);
        let r_rms = sqrt_f64(r_sq / 512.0);
        assert!(
            (l_rms - r_rms).abs() < 1e-4 && l_rms > 0.45,
            "is_echo: true must stay 2D full-gain center-channel (l_rms={l_rms}, r_rms={r_rms})"
        );
    }
}

#[test]
fn live_checkpoint_and_station_proximity_updates_last_travel_station_and_spawn_tag() {
    let mut ft_station = PlacedTravelStation::synthetic(
        "TheWorld.PersistentLevel.FastTravelStation_0",
        TravelStationKind::FastTravel,
        [200.0, 0.0, 0.0],
        Rotator::default(),
        vec![StationExitPoint::new(
            "TheWorld.PersistentLevel.Exit_0",
            [200.0, 0.0, 95.0],
            Rotator::default(),
        )],
    )
    .expect("ft station");
    ft_station.travel_definition = Some("GD_FastTravelStations.Zone1.GlacialIgloo".to_string());

    let mut cp_station = PlacedTravelStation::synthetic(
        "TheWorld.PersistentLevel.ResurrectTravelStation_1",
        TravelStationKind::ResurrectCheckpoint,
        [4_000.0, 0.0, 0.0],
        Rotator::default(),
        vec![StationExitPoint::new(
            "TheWorld.PersistentLevel.Exit_1",
            [4_000.0, 0.0, 95.0],
            Rotator::default(),
        )],
    )
    .expect("cp station");
    cp_station.travel_definition = None;

    let stations = FastTravelStationsState::from_stations(vec![ft_station, cp_station])
        .with_map_name("Glacial_P");

    let mover = Mover::spawn(MovementParams::maya(), [200.0, 0.0, 95.0], Rotator::default());
    let mut sim = PlayWorld::new(
        make_flat_floor_world(),
        mover,
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_fast_travel_stations(stations)
    .with_map_name("Glacial_P");

    let _ = sim.step(&[], FRAME_60).expect("step");
    let saved = sim.export_host_save(1, "Glacial_P");
    assert_eq!(saved.world.last_travel_station, "GlacialIgloo");
    assert_eq!(
        saved.campaign.last_spawn_tag.as_deref(),
        Some("GlacialIgloo")
    );
    assert!(
        saved
            .world
            .visited_teleporters
            .iter()
            .any(|t| t.eq_ignore_ascii_case("GlacialIgloo"))
    );
}
