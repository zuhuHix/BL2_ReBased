//! Wave 44 pure-CPU synthetic E2E tests for `Glacial_P` opening Kismet mission-op purity,
//! premature `Ep1_Clap_KillYou` / mission-complete story-state guards, and clean active-only
//! Chapter 1 world mission markers (zero `wgpu`, zero game payloads; AGENTS.md Rule 9).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::AttributeSystem;
use ow_core::{PackageName, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_host::doors::DoorsState;
use ow_host::early_campaign::{
    Chapter1RendezvousRole, CookedChapter1Anchors, CookedRendezvousGate, CookedTriggerShape,
    EarlyCampaignController, FLAG_CLAPTRAP_EYE_PICKED_UP, FLAG_EYE_RIP_COMPLETED,
    FLAG_GLACIAL_EXIT_UNLOCKED, FLAG_GLACIAL_GATE_UNLOCKED, FLAG_GOT_FIRST_GUN,
    MISSION_BLINDSIDED, MISSION_MY_FIRST_GUN, OPENING_ACT1_DURATION_SEC,
    OPENING_ACT2_ECHO_HANDOVER_SEC,
};
use ow_host::fast_travel_station::LevelTravelPortalSet;
use ow_host::overlay::WorldMissionMarkerKind;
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
