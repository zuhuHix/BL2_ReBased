//! Wave 44 pure-CPU synthetic E2E tests for `Glacial_P` opening Kismet mission-op purity,
//! premature `Ep1_Clap_KillYou` / mission-complete story-state guards, and clean active-only
//! Chapter 1 world mission markers (zero `wgpu`, zero game payloads; AGENTS.md Rule 9).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use ow_attr::AttributeSystem;
use ow_core::units::Rotator;
use ow_core::{PackageName, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_host::doors::DoorsState;
use ow_host::early_campaign::{
    Chapter1RendezvousRole, CookedChapter1Anchors, CookedRendezvousGate, CookedTriggerShape,
    EarlyCampaignController, FLAG_CLAPTRAP_EYE_PICKED_UP, FLAG_EYE_RIP_COMPLETED,
    FLAG_GLACIAL_EXIT_UNLOCKED, FLAG_GLACIAL_GATE_UNLOCKED, FLAG_GOT_FIRST_GUN,
    MISSION_BLINDSIDED, MISSION_MY_FIRST_GUN, OPENING_ACT1_DURATION_SEC,
    OPENING_ACT2_ECHO_HANDOVER_SEC, OpeningCinematicPhase,
};
use ow_host::fast_travel_station::LevelTravelPortalSet;
use ow_host::movement::{Brush, CollisionWorld, MovementParams, Mover};
use ow_host::overlay::WorldMissionMarkerKind;
use ow_host::play::{ActionBridge, PlayDrawReport, PlayDrawer, PlayStats, PlayWorld};
use ow_host::render::Drawer;
use ow_host::sanctuary_slice::{CampaignMissionRunner, NpcMarkerKind, NpcWorldMarker};
use ow_host::sim::{HostCommand, PlayInput, Simulation};
use ow_host::world::kismet_runtime::KismetRuntime;
use ow_host::world::matinee::MatineeRuntime;
use ow_object::heap::ObjectSpace;
use ow_package::testkit::reflect::{toy_array_of, toy_struct};
use ow_package::testkit::script::ScriptToy;
use ow_package::testkit::{Export, PackageBuilder, ints};
use ow_save::campaign::{FLAG_CLAPTRAP_EYE_RETURNED, FLAG_HUD_BOOTED, FLAG_KNUCKLE_DRAGGER_DEFEATED};
use ow_save::{CampaignSaveState, MissionSaveStatus};
use ow_vm::api::Vm;

static NEXT_TMP: AtomicU32 = AtomicU32::new(0);

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn synthetic_mission_engine_pkg() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&[
        "Class",
        "Function",
        "State",
        "ScriptStruct",
        "Enum",
        "IntProperty",
        "FloatProperty",
        "BoolProperty",
        "NameProperty",
        "ByteProperty",
        "ObjectProperty",
        "ClassProperty",
        "ArrayProperty",
        "StructProperty",
        "StrProperty",
    ]);
    let object = t.class("Object", 0);
    let input_link = toy_struct(&mut t, object, "SeqOpOutputInputLink", None);
    let sequence_op = t.class("SequenceOp", object);
    t.prop("Object", input_link, "LinkedOp", 0, sequence_op);
    t.prop("Int", input_link, "InputLinkIdx", 0, 0);
    let output_link = toy_struct(&mut t, object, "SeqOpOutputLink", None);
    toy_array_of(&mut t, output_link, "Links", "Struct", input_link);
    t.prop_tail("Str", output_link, "LinkDesc", 0, &[]);
    toy_array_of(&mut t, sequence_op, "OutputLinks", "Struct", output_link);
    let sequence = t.class("Sequence", sequence_op);
    toy_array_of(&mut t, sequence, "SequenceObjects", "Object", object);
    let condition = t.class("SequenceCondition", sequence_op);
    let action = t.class("SequenceAction", sequence_op);
    t.class("SeqAct_ConsoleCommand", action);

    for (cls_name, super_cls) in [
        ("WillowSeqCond_MissionStatus", condition),
        ("WillowSeqCond_MissionCondition", condition),
        ("WillowSeqAct_UpdateMission", action),
    ] {
        let cls = t.class(cls_name, super_cls);
        t.prop_tail("Str", cls, "EventName", 0, &[]);
        t.prop("Object", cls, "MissionDefinition", 0, object);
    }

    t.p.build()
}

fn output_links_many(p: &mut PackageBuilder, entries: &[(&str, &[i32])]) -> Vec<u8> {
    let mut elements = Vec::new();
    for &(desc, targets) in entries {
        let mut links = Vec::new();
        for &target in targets {
            links.extend(p.object_tag("LinkedOp", target));
            links.extend_from_slice(&p.none());
        }
        elements.extend(p.array_tag(
            "Links",
            i32::try_from(targets.len()).expect("links length fits i32"),
            &links,
        ));
        elements.extend(p.str_tag("LinkDesc", desc));
        elements.extend_from_slice(&p.none());
    }
    p.array_tag(
        "OutputLinks",
        i32::try_from(entries.len()).expect("outputs length fits i32"),
        &elements,
    )
}

fn synthetic_mission_kismet_pkg() -> Vec<u8> {
    let mut p = PackageBuilder::new_empty();
    p.names(["None"]);
    let engine = p.add_import("Core", "Package", 0, "Engine");
    let class = |p: &mut PackageBuilder, name: &str| p.add_import("Core", "Class", engine, name);
    let seq_cls = class(&mut p, "Sequence");
    let status_cls = class(&mut p, "WillowSeqCond_MissionStatus");
    let cond_cls = class(&mut p, "WillowSeqCond_MissionCondition");
    let update_cls = class(&mut p, "WillowSeqAct_UpdateMission");
    let console_cls = class(&mut p, "SeqAct_ConsoleCommand");

    let add = |p: &mut PackageBuilder, class: i32, name: &str, outer: i32, tags: Vec<Vec<u8>>| {
        let mut body = vec![0u8; 4];
        for tag in tags {
            body.extend_from_slice(&tag);
        }
        body.extend_from_slice(&p.none());
        let mut export = Export::new(class, name, body);
        export.outer = outer;
        p.add_export_with(export)
    };

    // 1: Main_Sequence containing exports 2..=7
    let seq_objs = p.array_tag("SequenceObjects", 6, &ints(&[2, 3, 4, 5, 6, 7]));
    assert_eq!(add(&mut p, seq_cls, "Main_Sequence", 0, vec![seq_objs]), 1);

    // 2: WillowSeqCond_MissionStatus ("Complete" -> 5, "Not Started" -> 6)
    let status_tags = vec![
        p.str_tag("EventName", "Ep1_Clap_KillYou"),
        output_links_many(&mut p, &[("Complete", &[5]), ("Not Started", &[6])]),
    ];
    assert_eq!(add(&mut p, status_cls, "CondStatus_0", 1, status_tags), 2);

    // 3: WillowSeqCond_MissionCondition ("True" -> 5, "False" -> 6)
    let cond_tags = vec![
        p.str_tag("EventName", "Ep1_Clap_KillYou"),
        output_links_many(&mut p, &[("True", &[5]), ("False", &[6])]),
    ];
    assert_eq!(add(&mut p, cond_cls, "CondCheck_0", 1, cond_tags), 3);

    // 4: WillowSeqAct_UpdateMission ("Out" -> 7)
    let update_tags = vec![
        p.str_tag("EventName", "Synth_RealUpdate"),
        output_links_many(&mut p, &[("Out", &[7])]),
    ];
    assert_eq!(add(&mut p, update_cls, "UpdateMission_0", 1, update_tags), 4);

    // 5..=7: Downstream trace sentinels
    assert_eq!(add(&mut p, console_cls, "BranchCompleteOrTrue", 1, Vec::new()), 5);
    assert_eq!(
        add(&mut p, console_cls, "BranchNotStartedOrFalse", 1, Vec::new()),
        6
    );
    assert_eq!(add(&mut p, console_cls, "BranchUpdated", 1, Vec::new()), 7);

    p.build()
}

fn synthetic_rendezvous_anchors() -> CookedChapter1Anchors {
    let mut anchors = CookedChapter1Anchors::default();
    let make_gate = |role: Chapter1RendezvousRole, x: f32| CookedRendezvousGate {
        role,
        trigger: CookedTriggerShape::Cylinder {
            center_uu: [x, 0.0, 0.0],
            radius_uu: 120.0,
            half_height_uu: 120.0,
        },
        secondary_trigger: None,
        claptrap_wait_node_uu: [x, 0.0, 0.0],
        claptrap_action_node_uu: None,
    };
    anchors.rendezvous_gates[Chapter1RendezvousRole::Signpost.index()] =
        Some(make_gate(Chapter1RendezvousRole::Signpost, 2_500.0));
    anchors.rendezvous_gates[Chapter1RendezvousRole::FrontDoor.index()] =
        Some(make_gate(Chapter1RendezvousRole::FrontDoor, 5_000.0));
    anchors.rendezvous_gates[Chapter1RendezvousRole::ShelterStage.index()] =
        Some(make_gate(Chapter1RendezvousRole::ShelterStage, 6_000.0));
    anchors
}

#[test]
fn kismet_mission_condition_ops_emit_zero_mission_commands_while_routing_outputs() {
    let dir = std::env::temp_dir().join(format!(
        "ow-host-wave44-kismet-{}-{}",
        std::process::id(),
        NEXT_TMP.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let _guard = TempDirGuard(dir.clone());

    let engine = synthetic_mission_engine_pkg();
    let kismet = synthetic_mission_kismet_pkg();
    let files: [(&str, &[u8]); 2] = [("Engine.upk", &engine), ("Test_W44.upk", &kismet)];
    let defs = DefStore::from_synthetic(
        &dir,
        &files,
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .expect("synthetic DefStore");
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let pkg = vm
        .defs
        .code_mut()
        .1
        .load(&PackageName::parse("Test_W44").expect("valid package name"))
        .expect("load synthetic Kismet package");
    let resolve = |vm: &mut Vm, idx: i32| {
        vm.defs
            .resolve_ref(&mut vm.space, pkg, idx)
            .expect("resolve export")
            .expect("export object exists")
    };
    let seq = resolve(&mut vm, 1);
    let cond_status = resolve(&mut vm, 2);
    let cond_check = resolve(&mut vm, 3);
    let update_op = resolve(&mut vm, 4);

    let mut rt = KismetRuntime::new(Rc::new(RefCell::new(MatineeRuntime::default())), None);
    rt.index_sequences(&mut vm, &[seq]);

    // 1. Read-only `WillowSeqCond_MissionStatus` branches to "Not Started" with 0 mission_cmds.
    rt.activate_op(&mut vm, cond_status, 0);
    rt.flush_impulses(&mut vm);
    let out_status = rt.take_frame_outputs();
    assert!(
        out_status.mission_cmds.is_empty(),
        "SeqCond_MissionStatus must never emit KismetMissionCommand, got {:?}",
        out_status.mission_cmds
    );
    assert!(
        rt.trace()
            .iter()
            .any(|line| line.contains("BranchNotStartedOrFalse")),
        "SeqCond_MissionStatus must still route its 'Not Started' output; trace={:?}",
        rt.trace()
    );
    assert!(
        !rt.trace()
            .iter()
            .any(|line| line.contains("BranchCompleteOrTrue")),
        "SeqCond_MissionStatus must not fire 'Complete' when mission is not complete"
    );

    // 2. Read-only `WillowSeqCond_MissionCondition` branches to "False" with 0 mission_cmds.
    rt.activate_op(&mut vm, cond_check, 0);
    rt.flush_impulses(&mut vm);
    let out_cond = rt.take_frame_outputs();
    assert!(
        out_cond.mission_cmds.is_empty(),
        "MissionCondition must never emit KismetMissionCommand, got {:?}",
        out_cond.mission_cmds
    );

    // 3. Mutating `WillowSeqAct_UpdateMission` still emits its KismetMissionCommand and routes "Out".
    rt.activate_op(&mut vm, update_op, 0);
    rt.flush_impulses(&mut vm);
    let out_update = rt.take_frame_outputs();
    assert_eq!(out_update.mission_cmds.len(), 1);
    assert_eq!(
        out_update.mission_cmds[0].event_name.as_deref(),
        Some("Synth_RealUpdate")
    );
    assert!(
        rt.trace().iter().any(|line| line.contains("BranchUpdated")),
        "UpdateMission must still route its 'Out' link; trace={:?}",
        rt.trace()
    );
}

#[test]
fn premature_ep1_clap_killyou_is_blocked_during_opening_and_pre_shelter_escort() {
    let origin = [0.0_f32, 0.0, 0.0];
    let mut doors = DoorsState::empty();

    // 1. Fresh `Glacial_P` during `Act1SnowWake`: blocked cleanly.
    let mut ctl = EarlyCampaignController::for_map(
        "Glacial_P",
        origin,
        CampaignSaveState::default(),
        LevelTravelPortalSet::empty(),
    );
    assert!(!ctl.apply_kismet_mission_command(
        "Update",
        None,
        None,
        Some("Ep1_Clap_KillYou"),
        &mut doors,
    ));
    assert!(!ctl.is_claptrap_blinded());
    assert!(!ctl.save_state().has_story_flag(FLAG_HUD_BOOTED));
    assert!(!ctl.is_pistol_cabinet_unlocked());
    assert!(!ctl.save_state().has_story_flag(FLAG_EYE_RIP_COMPLETED));

    // 2. Step into `Act2WelcomeEcho` (past `OPENING_ACT1_DURATION_SEC`, before handover): still blocked.
    let steps_into_act2 = ((OPENING_ACT1_DURATION_SEC + 2.0) / 0.25) as usize;
    for _ in 0..steps_into_act2 {
        ctl.step(0.25, origin, 0.0, &mut doors);
    }
    assert!(ctl.is_opening_movement_locked());
    assert!(!ctl.apply_kismet_mission_command(
        "Update",
        None,
        None,
        Some("Ep1_Clap_KillYou"),
        &mut doors,
    ));
    assert!(!ctl.is_claptrap_blinded());
    assert!(!ctl.save_state().has_story_flag(FLAG_HUD_BOOTED));
    assert!(!ctl.is_pistol_cabinet_unlocked());

    // 3. Cooked rendezvous gates loaded (`Signpost` < `ShelterStage`): blocked even after opening completes.
    let mut cooked_ctl = EarlyCampaignController::for_map(
        "Glacial_P",
        origin,
        CampaignSaveState::default(),
        LevelTravelPortalSet::empty(),
    )
    .with_cooked_chapter1_anchors(synthetic_rendezvous_anchors());
    cooked_ctl.skip_opening_cinematic();
    assert!(!cooked_ctl.apply_kismet_mission_command(
        "Update",
        None,
        None,
        Some("Ep1_Clap_KillYou"),
        &mut doors,
    ));
    assert!(!cooked_ctl.is_claptrap_blinded());
    assert!(!cooked_ctl.is_pistol_cabinet_unlocked());
    assert!(!cooked_ctl.save_state().has_story_flag(FLAG_EYE_RIP_COMPLETED));

    // 4. Read-only condition action strings are always rejected even in synthetic mode post-opening.
    let mut synth_ctl = EarlyCampaignController::for_map(
        "Glacial_P",
        origin,
        CampaignSaveState::default(),
        LevelTravelPortalSet::empty(),
    );
    synth_ctl.skip_opening_cinematic();
    for readonly_action in [
        "SeqCond_MissionStatus",
        "WillowSeqCond_MissionCondition",
        "MissionStatus",
    ] {
        assert!(!synth_ctl.apply_kismet_mission_command(
            readonly_action,
            Some("M_Ep1_Champion"),
            None,
            Some("Ep1_Clap_KillYou"),
            &mut doors,
        ));
    }
    assert!(!synth_ctl.is_claptrap_blinded());
    assert!(!synth_ctl.is_pistol_cabinet_unlocked());
}

#[test]
fn premature_mission_complete_blocked_during_opening_and_synthetic_killyou_still_works() {
    let origin = [0.0_f32, 0.0, 0.0];
    let mut doors = DoorsState::empty();
    let mut ctl = EarlyCampaignController::for_map(
        "Glacial_P",
        origin,
        CampaignSaveState::default(),
        LevelTravelPortalSet::empty(),
    );

    // During `Act1SnowWake`, spurious mission completes are blocked.
    assert!(!ctl.apply_kismet_mission_command(
        "Complete",
        Some("M_Ep1_Champion"),
        None,
        None,
        &mut doors,
    ));
    assert_ne!(
        ctl.save_state().mission_status(MISSION_MY_FIRST_GUN),
        MissionSaveStatus::Completed
    );
    assert!(!ctl.apply_kismet_mission_command(
        "Complete",
        Some("M_Ep2_Henchman"),
        None,
        None,
        &mut doors,
    ));
    assert_ne!(
        ctl.save_state().mission_status(MISSION_BLINDSIDED),
        MissionSaveStatus::Completed
    );
    assert!(!ctl.save_state().has_story_flag(FLAG_GLACIAL_EXIT_UNLOCKED));

    // After `skip_opening_cinematic()` in synthetic (no-rendezvous-gate) mode, valid `Ep1_Clap_KillYou`
    // remains allowed so synthetic harnesses keep working.
    ctl.skip_opening_cinematic();
    assert!(ctl.apply_kismet_mission_command(
        "Update",
        None,
        None,
        Some("Ep1_Clap_KillYou"),
        &mut doors,
    ));
    assert!(ctl.is_claptrap_blinded());
    assert!(ctl.is_pistol_cabinet_unlocked());
    assert!(ctl.save_state().has_story_flag(FLAG_EYE_RIP_COMPLETED));
}

#[test]
fn chapter1_world_markers_are_empty_before_hud_boot_during_opening_and_during_bootup() {
    let origin = [0.0_f32, 0.0, 0.0];
    let mut doors = DoorsState::empty();

    // 1. Fresh start (`Act1SnowWake`, `!FLAG_HUD_BOOTED`): 0 markers.
    let mut ctl = EarlyCampaignController::for_map(
        "Glacial_P",
        origin,
        CampaignSaveState::default(),
        LevelTravelPortalSet::empty(),
    )
    .with_cooked_chapter1_anchors(synthetic_rendezvous_anchors());
    assert!(
        ctl.chapter1_world_mission_markers(origin, 0.0).is_empty(),
        "fresh Act1SnowWake must emit 0 world markers"
    );

    // 2. Step into `Act2WelcomeEcho` past ECHO handover (`FLAG_HUD_BOOTED` set, `opening_phase != Complete`):
    //    still 0 markers until opening finishes AND `p1.init` bootup completes.
    let steps_past_handover =
        ((OPENING_ACT1_DURATION_SEC + OPENING_ACT2_ECHO_HANDOVER_SEC + 1.0) / 0.25) as usize;
    for _ in 0..steps_past_handover {
        ctl.step(0.25, origin, 0.0, &mut doors);
    }
    assert!(ctl.save_state().has_story_flag(FLAG_HUD_BOOTED));
    assert!(ctl.is_opening_movement_locked());
    assert!(
        ctl.chapter1_world_mission_markers(origin, 0.0).is_empty(),
        "Act2WelcomeEcho after ECHO handover must still emit 0 world markers"
    );

    // 3. `skip_opening_cinematic()` marks opening Complete and starts `p1.init` bootup (`hud_bootup_remaining_sec > 0`):
    //    must emit 0 markers while bootup is still running.
    let mut skip_ctl = EarlyCampaignController::for_map(
        "Glacial_P",
        origin,
        CampaignSaveState::default(),
        LevelTravelPortalSet::empty(),
    )
    .with_cooked_chapter1_anchors(synthetic_rendezvous_anchors());
    skip_ctl.skip_opening_cinematic();
    assert!(skip_ctl.save_state().has_story_flag(FLAG_HUD_BOOTED));
    assert!(!skip_ctl.is_opening_movement_locked());
    assert!(
        skip_ctl.chapter1_world_mission_markers(origin, 0.0).is_empty(),
        "world markers must stay hidden during active p1.init HUD bootup"
    );

    // 4. Once bootup finishes (~15 s), `"Follow Claptrap"` shows ONLY Claptrap (zero future spoilers).
    for _ in 0..60 {
        skip_ctl.step(0.25, origin, 0.0, &mut doors);
    }
    let markers = skip_ctl.chapter1_world_mission_markers(origin, 0.0);
    let labels: Vec<&str> = markers
        .iter()
        .filter_map(|m| m.label.as_deref())
        .collect();
    assert_eq!(
        labels,
        vec!["Claptrap"],
        "Follow Claptrap must show only Claptrap with zero future spoiler markers"
    );
    assert_eq!(markers[0].kind, WorldMissionMarkerKind::ActiveObjective);
}

#[test]
fn chapter1_world_markers_track_only_the_single_active_objective_across_all_stages() {
    let origin = [0.0_f32, 0.0, 0.0];
    let labels_for = |save: CampaignSaveState| -> Vec<(String, WorldMissionMarkerKind)> {
        let ctl = EarlyCampaignController::for_map(
            "Glacial_P",
            origin,
            save,
            LevelTravelPortalSet::empty(),
        );
        ctl.chapter1_world_mission_markers(origin, 0.0)
            .into_iter()
            .map(|m| (m.label.unwrap_or_default(), m.kind))
            .collect()
    };

    // Stage A: Post-opening Follow Claptrap (booted, pre-Eye-Rip).
    let mut s = CampaignSaveState::default();
    s.mark_story_flag(FLAG_HUD_BOOTED);
    assert_eq!(
        labels_for(s.clone()),
        vec![("Claptrap".to_string(), WorldMissionMarkerKind::ActiveObjective)]
    );

    // Stage B: Post-Eye-Rip unlocked Pistol Cabinet (pre-gun).
    s.mark_story_flag(FLAG_EYE_RIP_COMPLETED);
    assert_eq!(
        labels_for(s.clone()),
        vec![(
            "Pistol Cabinet".to_string(),
            WorldMissionMarkerKind::ActiveObjective
        )]
    );

    // Stage C: Pistol looted, gate not yet flipped -> Power Switch only.
    s.mark_story_flag(FLAG_GOT_FIRST_GUN);
    assert_eq!(
        labels_for(s.clone()),
        vec![(
            "Power Switch".to_string(),
            WorldMissionMarkerKind::ActiveObjective
        )]
    );

    // Stage D: Gate unlocked, Knuckle Dragger alive -> Knuckle Dragger only.
    s.mark_story_flag(FLAG_GLACIAL_GATE_UNLOCKED);
    assert_eq!(
        labels_for(s.clone()),
        vec![(
            "Knuckle Dragger".to_string(),
            WorldMissionMarkerKind::ActiveObjective
        )]
    );

    // Stage E: Knuckle Dragger defeated, eye dropped -> Claptrap's Eye only.
    s.mark_story_flag(FLAG_KNUCKLE_DRAGGER_DEFEATED);
    assert_eq!(
        labels_for(s.clone()),
        vec![(
            "Claptrap's Eye".to_string(),
            WorldMissionMarkerKind::ActiveObjective
        )]
    );

    // Stage F: Eye picked up -> Claptrap (Return Eye) turn-in only.
    s.mark_story_flag(FLAG_CLAPTRAP_EYE_PICKED_UP);
    assert_eq!(
        labels_for(s.clone()),
        vec![(
            "Claptrap (Return Eye)".to_string(),
            WorldMissionMarkerKind::ReadyTurnIn
        )]
    );

    // Stage G: Eye returned / exit unlocked -> Southern Shelf Exit only.
    s.mark_story_flag(FLAG_CLAPTRAP_EYE_RETURNED);
    s.mark_story_flag(FLAG_GLACIAL_EXIT_UNLOCKED);
    assert_eq!(
        labels_for(s),
        vec![(
            "Southern Shelf Exit".to_string(),
            WorldMissionMarkerKind::ActiveObjective
        )]
    );
}

fn synthetic_glacial_floor_world() -> CollisionWorld {
    // Wide synthetic floor spanning realistic cooked `Glacial_P` spawn coordinates (~546 m from
    // world XY origin `[0, 0, 0]`) so phantom origin markers stand out unambiguously.
    let lo = [-60_000.0_f64, -60_000.0, -64.0];
    let hi = [10_000.0_f64, 10_000.0, 0.0];
    let mut points = Vec::with_capacity(8);
    for i in 0..8 {
        points.push([
            if (i & 4) == 0 { lo[0] } else { hi[0] },
            if (i & 2) == 0 { lo[1] } else { hi[1] },
            if (i & 1) == 0 { lo[2] } else { hi[2] },
        ]);
    }
    CollisionWorld::new(vec![
        Brush::from_hull(&points, &[], 1).expect("synthetic floor brush"),
    ])
}

fn synthetic_glacial_anchors_near(origin: [f32; 3]) -> CookedChapter1Anchors {
    let mut anchors = CookedChapter1Anchors::default();
    let make_gate = |role: Chapter1RendezvousRole, dx: f32| CookedRendezvousGate {
        role,
        trigger: CookedTriggerShape::Cylinder {
            center_uu: [origin[0] + dx, origin[1], origin[2]],
            radius_uu: 120.0,
            half_height_uu: 120.0,
        },
        secondary_trigger: None,
        claptrap_wait_node_uu: [origin[0] + dx, origin[1], origin[2]],
        claptrap_action_node_uu: None,
    };
    anchors.rendezvous_gates[Chapter1RendezvousRole::Signpost.index()] =
        Some(make_gate(Chapter1RendezvousRole::Signpost, 1_200.0));
    anchors.rendezvous_gates[Chapter1RendezvousRole::FrontDoor.index()] =
        Some(make_gate(Chapter1RendezvousRole::FrontDoor, 2_500.0));
    anchors.rendezvous_gates[Chapter1RendezvousRole::ShelterStage.index()] =
        Some(make_gate(Chapter1RendezvousRole::ShelterStage, 3_500.0));
    anchors
}

fn make_glacial_play_world_and_drawer() -> (PlayWorld, PlayDrawer, ActionBridge) {
    let bridge = ActionBridge::default();
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    // Spawn ~546 m from `[0, 0, 0]` (matching cooked `Glacial_P` spawn offset from world origin).
    let spawn = [-40_700.0_f64, -36_500.0, 90.0];
    let spawn_f32 = [spawn[0] as f32, spawn[1] as f32, 0.0];
    let mover = Mover::spawn(MovementParams::maya(), spawn, Rotator::new(0, 0, 0));
    let world = PlayWorld::new(synthetic_glacial_floor_world(), mover, None, stats)
        .with_map_name("Glacial_P")
        .with_cooked_chapter1_anchors(synthetic_glacial_anchors_near(spawn_f32))
        .with_campaign_missions(CampaignMissionRunner::new())
        .with_action_bridge(bridge.clone());
    let drawer = PlayDrawer::new_headless(Rc::new(RefCell::new(PlayDrawReport::default())))
        .with_map_name("Glacial_P")
        .with_action_bridge(bridge.clone());
    (world, drawer, bridge)
}

#[test]
fn glacial_play_world_suppresses_world_and_campaign_markers_through_opening_and_bootup() {
    let (mut world, mut drawer, _bridge) = make_glacial_play_world_and_drawer();
    let tick_dt = Duration::from_millis(20);
    let idle = [HostCommand::Play(PlayInput::default())];

    // 1. Fresh `Act1SnowWake` with default `CampaignMissionRunner::new()`: 0 world & 0 campaign markers.
    let snap_act1 = world.step(&idle, tick_dt).expect("step Act1");
    drawer.snapshot(&snap_act1);
    assert!(
        world
            .early_campaign()
            .expect("Glacial_P early_campaign")
            .should_suppress_world_mission_markers(),
        "Act1SnowWake must suppress world mission markers"
    );
    assert!(
        world.last_world_mission_markers().is_empty(),
        "Act1SnowWake must emit 0 world_mission_markers, got {:?}",
        world.last_world_mission_markers()
    );
    assert!(
        snap_act1.campaign_npc_markers.is_empty(),
        "Act1SnowWake must emit 0 campaign_npc_markers, got {:?}",
        snap_act1.campaign_npc_markers
    );
    assert!(drawer.active_world_mission_markers().is_empty());

    // 2. Advance into `Act2WelcomeEcho` (before ECHO handover finishes): still 0 markers.
    let mut doors = DoorsState::empty();
    let spawn_f32 = [-40_700.0_f32, -36_500.0, 0.0];
    {
        let ec = world.early_campaign_mut().expect("early_campaign");
        let steps_into_act2 = ((OPENING_ACT1_DURATION_SEC + 2.0) / 0.25) as usize;
        for _ in 0..steps_into_act2 {
            ec.step(0.25, spawn_f32, 0.0, &mut doors);
        }
        assert!(matches!(
            ec.opening_phase(),
            OpeningCinematicPhase::Act2WelcomeEcho { .. }
        ));
        assert!(ec.should_suppress_world_mission_markers());
    }
    let snap_act2 = world.step(&idle, tick_dt).expect("step Act2");
    drawer.snapshot(&snap_act2);
    assert!(
        world.last_world_mission_markers().is_empty(),
        "Act2WelcomeEcho must emit 0 world_mission_markers, got {:?}",
        world.last_world_mission_markers()
    );
    assert!(
        snap_act2.campaign_npc_markers.is_empty(),
        "Act2WelcomeEcho must emit 0 campaign_npc_markers, got {:?}",
        snap_act2.campaign_npc_markers
    );
    assert!(drawer.active_world_mission_markers().is_empty());

    // 3. `skip_opening_cinematic()` marks opening Complete & `FLAG_HUD_BOOTED`, while `p1.init`
    //    bootup (`hud_bootup_remaining_sec > 0.0`) is still running: STILL 0 markers everywhere!
    {
        let ec = world.early_campaign_mut().expect("early_campaign");
        ec.skip_opening_cinematic();
        assert_eq!(ec.opening_phase(), OpeningCinematicPhase::Complete);
        assert!(ec.save_state().has_story_flag(FLAG_HUD_BOOTED));
        assert!(
            ec.should_suppress_world_mission_markers(),
            "active p1.init HUD bootup must still suppress world mission markers"
        );
    }
    let snap_bootup = world.step(&idle, tick_dt).expect("step p1.init bootup");
    drawer.snapshot(&snap_bootup);
    assert!(
        world.last_world_mission_markers().is_empty(),
        "active p1.init bootup must emit 0 world_mission_markers, got {:?}",
        world.last_world_mission_markers()
    );
    assert!(
        snap_bootup.campaign_npc_markers.is_empty(),
        "active p1.init bootup must emit 0 campaign_npc_markers, got {:?}",
        snap_bootup.campaign_npc_markers
    );
    assert!(drawer.active_world_mission_markers().is_empty());
}

#[test]
fn post_boot_glacial_play_world_emits_only_real_anchor_markers_never_origin_phantom() {
    let (mut world, mut drawer, _bridge) = make_glacial_play_world_and_drawer();
    let tick_dt = Duration::from_millis(20);
    let idle = [HostCommand::Play(PlayInput::default())];

    // Step once to lazily attach `EarlyCampaignController`, then finish opening + 15 s bootup.
    let _ = world.step(&idle, tick_dt).expect("initial step");
    let mut doors = DoorsState::empty();
    let spawn_f32 = [-40_700.0_f32, -36_500.0, 0.0];
    {
        let ec = world.early_campaign_mut().expect("early_campaign");
        ec.skip_opening_cinematic();
        for _ in 0..64 {
            ec.step(0.25, spawn_f32, 0.0, &mut doors);
        }
        assert!(!ec.should_suppress_world_mission_markers());
    }

    let snap = world.step(&idle, tick_dt).expect("post-boot step");
    drawer.snapshot(&snap);

    assert!(
        snap.campaign_npc_markers.is_empty(),
        "post-boot Glacial_P snapshot must never carry unhydrated origin/duplicate campaign_npc_markers, got {:?}",
        snap.campaign_npc_markers
    );
    let world_markers = world.last_world_mission_markers();
    let drawer_markers = drawer.active_world_mission_markers();
    assert_eq!(world_markers.len(), 1, "expected exactly 1 live marker, got {world_markers:?}");
    assert_eq!(drawer_markers.len(), 1);
    assert_eq!(world_markers[0].label.as_deref(), Some("Claptrap"));
    assert_eq!(world_markers[0].kind, WorldMissionMarkerKind::ActiveObjective);
    // Real Claptrap anchor is right next to spawn (~3 m), NEVER the 546 m phantom at `[0, 0, *]`!
    assert!(
        world_markers[0].distance_uu < 2_000.0,
        "post-boot Claptrap marker must sit near real spawn, not 546m away at origin: {:?}",
        world_markers[0]
    );
    assert!(
        !(world_markers[0].world_pos[0].abs() <= 1.0 && world_markers[0].world_pos[1].abs() <= 1.0),
        "post-boot marker must never sit at world XY origin: {:?}",
        world_markers[0]
    );

    // Also verify an explicit `[0.0, 0.0, 0.0]` unhydrated origin marker on a non-story map
    // (`self.early_campaign.is_none()`) is never emitted into `world_mission_markers`.
    let mut origin_missions = CampaignMissionRunner::new().missions().to_vec();
    if let Some(first) = origin_missions.first_mut() {
        first.giver_map = "Cove_P".to_string();
        first.giver_location_uu = [0.0, 0.0, 0.0];
    }
    let stats2 = Rc::new(RefCell::new(PlayStats::default()));
    let mover2 = Mover::spawn(MovementParams::maya(), [-500.0, -500.0, 90.0], Rotator::new(0, 0, 0));
    let mut cove_world = PlayWorld::new(synthetic_glacial_floor_world(), mover2, None, stats2)
        .with_map_name("Cove_P")
        .with_campaign_missions(CampaignMissionRunner::from_missions(origin_missions));
    let _ = cove_world.step(&idle, tick_dt).expect("step Cove_P origin test");
    assert!(
        cove_world.last_world_mission_markers().is_empty(),
        "unhydrated [0, 0, 0] origin marker must be skipped even without early_campaign, got {:?}",
        cove_world.last_world_mission_markers()
    );
}

#[test]
fn play_drawer_with_action_bridge_preserves_world_markers_on_intermediate_render_frames() {
    let (mut world, mut drawer, _bridge) = make_glacial_play_world_and_drawer();
    let tick_dt = Duration::from_millis(20);
    let idle = [HostCommand::Play(PlayInput::default())];

    // Part A: Suppressed opening frame delivers 0 markers across ActionBridge. An intermediate
    // render frame (`take_wave14_bridge_frame == None`) carrying a phantom fallback marker on
    // `snapshot.campaign_npc_markers` MUST NOT inject that phantom marker into `PlayDrawer`.
    let snap_suppressed = world.step(&idle, tick_dt).expect("step suppressed");
    drawer.snapshot(&snap_suppressed);
    assert!(drawer.active_world_mission_markers().is_empty());

    let mut polluted = snap_suppressed.clone();
    polluted.campaign_npc_markers.push(NpcWorldMarker {
        mission_id: "synth_phantom".to_string(),
        npc_name: "Claptrap".to_string(),
        location_uu: [0.0, 0.0, 120.0],
        map_name: "Glacial_P".to_string(),
        kind: NpcMarkerKind::AvailableExclamation,
    });
    // Intermediate render frame (bridge already drained -> `take_wave14_bridge_frame` is `None`).
    drawer.snapshot(&polluted);
    assert!(
        drawer.active_world_mission_markers().is_empty(),
        "PlayDrawer with active ActionBridge must NOT overwrite markers with fallback snapshot markers on intermediate frames"
    );

    // Part B: Post-boot frame delivers 1 real Claptrap marker. An intermediate render frame with
    // polluted fallback markers MUST preserve the real bridge marker untouched.
    let mut doors = DoorsState::empty();
    let spawn_f32 = [-40_700.0_f32, -36_500.0, 0.0];
    {
        let ec = world.early_campaign_mut().expect("early_campaign");
        ec.skip_opening_cinematic();
        for _ in 0..64 {
            ec.step(0.25, spawn_f32, 0.0, &mut doors);
        }
    }
    let snap_post_boot = world.step(&idle, tick_dt).expect("step post-boot");
    drawer.snapshot(&snap_post_boot);
    let live_markers = drawer.active_world_mission_markers();
    assert_eq!(live_markers.len(), 1);
    assert_eq!(live_markers[0].kind, WorldMissionMarkerKind::ActiveObjective);

    drawer.snapshot(&polluted);
    let preserved = drawer.active_world_mission_markers();
    assert_eq!(
        preserved.len(),
        1,
        "intermediate render frame must preserve existing bridge markers, got {preserved:?}"
    );
    assert_eq!(preserved[0].world_pos, live_markers[0].world_pos);
    assert_eq!(preserved[0].kind, live_markers[0].kind);
    assert_eq!(preserved[0].label, live_markers[0].label);

    // Part C: When NO ActionBridge is attached, fallback extraction from `snapshot` still works.
    let mut bridge_less = PlayDrawer::new_headless(Rc::new(RefCell::new(PlayDrawReport::default())))
        .with_map_name("Cove_P");
    bridge_less.snapshot(&polluted);
    assert_eq!(
        bridge_less.active_world_mission_markers().len(),
        1,
        "PlayDrawer without ActionBridge should still extract fallback markers from snapshot"
    );
}
