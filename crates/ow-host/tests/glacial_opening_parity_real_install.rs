//! Real-install parity verification for Wave 5 Lane `W5-4-STORY-CHOREOGRAPHY-OPENING-CLAPTRAP`.
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! Reads the user's locally installed `Glacial_P.upk` / `Glacial_Dynamic.upk` at runtime with ZERO
//! hardcoded map coordinates, verbatim dialogue, or embedded game payloads (`AGENTS.md` Rule 1).
//! Run manually with:
//! `cargo test -p ow-host --test glacial_opening_parity_real_install -- --ignored --nocapture`

use std::path::PathBuf;

use ow_assets::story_cast::{StoryActorArchetype, StoryAnimRole, load_story_cast_for_map};
use ow_object::prefix::PropertyPrefix;
use ow_package::package::Package;
use ow_package::props::{self, NoArrayTypes, PropValue};
use ow_save::CampaignSaveState;

use ow_host::doors::DoorsState;
use ow_host::early_campaign::{
    Chapter1RendezvousRole, CookedTriggerShape, DOOR_TAG_GLACIAL_FRONT_DOOR,
    EarlyCampaignController, MISSION_MY_FIRST_GUN, OpeningCinematicPhase,
    discover_cooked_chapter1_anchors_in_packages, reconstruct_move_node_path,
};
use ow_host::fast_travel_station::LevelTravelPortalSet;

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
        if cooked.join("Glacial_Dynamic.upk").is_file() {
            return Some(cooked);
        }
    }
    None
}

fn read_actor_location(pkg: &Package, export_idx: i32) -> Option<[f32; 3]> {
    for prefix in [PropertyPrefix::PlacedActor, PropertyPrefix::Ordinary] {
        let Ok(stream) = props::read_tagged(pkg, export_idx, prefix.bytes(), &NoArrayTypes) else {
            continue;
        };
        if let Some(PropValue::Struct { fields, .. }) = stream
            .entries
            .iter()
            .find(|e| e.name == "Location")
            .map(|e| &e.value)
        {
            let axis = |k: &str| match fields.iter().find(|f| f.name == k).map(|f| &f.value) {
                Some(PropValue::Float(v)) if v.is_finite() => Some(*v),
                _ => None,
            };
            if let (Some(x), Some(y), Some(z)) = (axis("X"), axis("Y"), axis("Z")) {
                return Some([x, y, z]);
            }
        }
    }
    None
}

fn open_upk(path: &std::path::Path) -> Package {
    let raw = std::fs::read(path).expect("read upk bytes");
    let name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Package")
        .to_string();
    Package::from_bytes(path.to_path_buf(), name, &raw).expect("decode upk package")
}

fn find_export_location_by_leaf(pkg: &Package, leaf_name: &str) -> Option<(String, [f32; 3])> {
    for idx in 1..=(pkg.exports.len() as i32) {
        let Ok(path) = pkg.path_of(idx) else {
            continue;
        };
        let leaf = path.rsplit('.').next().unwrap_or(&path);
        if leaf.eq_ignore_ascii_case(leaf_name)
            && let Some(loc) = read_actor_location(pkg, idx)
        {
            return Some((path, loc));
        }
    }
    None
}

fn xy_dist(a: [f32; 3], b: [f32; 3]) -> f64 {
    let dx = f64::from(a[0]) - f64::from(b[0]);
    let dy = f64::from(a[1]) - f64::from(b[1]);
    ow_core::num::sqrt_f64(dx * dx + dy * dy)
}

#[test]
#[ignore = "requires local installed Borderlands 2 packages (OW_GAME_DIR / OPENWILLOW_BL2 / Steam default)"]
fn glacial_opening_move_nodes_doors_and_clips_real_install_parity() {
    let Some(cooked) = discover_cooked_dir() else {
        eprintln!("Skipping real-install test: Borderlands 2 CookedPCConsole not found.");
        return;
    };

    let dynamic_path = cooked.join("Glacial_Dynamic.upk");
    let persistent_path = cooked.join("Glacial_P.upk");
    let dynamic_pkg = open_upk(&dynamic_path);
    let persistent_pkg = open_upk(&persistent_path);

    // 1. Dynamically extract Chapter 1 anchors & `WillowAIMoveNode` graph (`NextNodes` + `PreviousNodes`).
    let anchors = discover_cooked_chapter1_anchors_in_packages(&[&persistent_pkg, &dynamic_pkg]);
    let nodes = anchors.move_nodes_slice();
    let total_next_links: usize = nodes.iter().map(|n| n.next_indices_slice().len()).sum();
    let total_prev_links: usize = nodes.iter().map(|n| n.prev_indices_slice().len()).sum();
    eprintln!(
        "Glacial_Dynamic move graph: {} nodes, {} forward NextNodes links, {} PreviousNodes links",
        nodes.len(),
        total_next_links,
        total_prev_links
    );
    assert!(
        nodes.len() >= 80,
        "expected >= 80 WillowAIMoveNode/WillowWaypoint exports in Glacial_Dynamic.upk, got {}",
        nodes.len()
    );
    assert!(
        total_next_links > 30,
        "AIMoveNodeLink NextNodes struct decoding must recover > 30 forward links, got {total_next_links}"
    );

    // 2. Dynamically verify key cooked landmarks resolve without hardcoded coordinates.
    let (stage_path, stage_pos) = find_export_location_by_leaf(&dynamic_pkg, "WillowAIMoveNode_18")
        .expect("WillowAIMoveNode_18 intro stage mark must resolve");
    let (front_path, front_door_pos) = find_export_location_by_leaf(&dynamic_pkg, "InterpActor_15")
        .expect("InterpActor_15 front door must resolve");
    let (rear_path, rear_exit_pos) = find_export_location_by_leaf(&dynamic_pkg, "InterpActor_18")
        .expect("InterpActor_18 rear exit must resolve");
    let cabinet_pos = anchors
        .pistol_cabinet
        .expect("Ep1_WeaponLocker pistol cabinet anchor must resolve");
    let (_, player_start_pos) =
        find_export_location_by_leaf(&persistent_pkg, "WillowCoopPlayerStart_1")
            .or_else(|| find_export_location_by_leaf(&dynamic_pkg, "WillowCoopPlayerStart_1"))
            .unwrap_or_else(|| (stage_path.clone(), stage_pos));
    let spawn_stage_uu = xy_dist(player_start_pos, stage_pos);
    eprintln!(
        "Resolved landmarks: stage={stage_path}, front={front_path}, rear={rear_path}, spawn->stage={spawn_stage_uu:?} uu"
    );
    assert!(
        xy_dist(player_start_pos, stage_pos) <= 600.0,
        "WillowAIMoveNode_18 stage mark must sit within 600 uu of spawn"
    );
    assert!(
        xy_dist(front_door_pos, rear_exit_pos) > 1_000.0,
        "front and rear shelter doors must be distinct placed actors"
    );

    // 3. Reconstruct Claptrap's spawn -> Front Door and spawn -> Shelter paths and assert ZERO
    //    multi-thousand-uu air-bridge jumps across the frozen pond (every hop <= 2,500 uu)!
    let path_to_front = reconstruct_move_node_path(nodes, stage_pos, front_door_pos);
    let path_to_shelter = reconstruct_move_node_path(nodes, stage_pos, cabinet_pos);
    eprintln!(
        "Spawn -> Front Door path: {} waypoints; Spawn -> Shelter path: {} waypoints",
        path_to_front.len(),
        path_to_shelter.len()
    );
    assert!(
        path_to_front.len() >= 6,
        "spawn -> Front Door path must traverse the grounded snow/road chain, got {} waypoints",
        path_to_front.len()
    );
    assert!(
        path_to_shelter.len() >= 10,
        "spawn -> Shelter path must traverse the full grounded chain into Claptrap's Place, got {} waypoints",
        path_to_shelter.len()
    );

    for (label, path) in [
        ("spawn->front_door", &path_to_front),
        ("spawn->shelter", &path_to_shelter),
    ] {
        let mut prev = stage_pos;
        let mut max_hop = 0.0_f64;
        for (i, &wp) in path.iter().enumerate() {
            let hop = xy_dist(prev, wp);
            if hop > max_hop {
                max_hop = hop;
            }
            assert!(
                hop <= 2_500.0,
                "{label} hop {i} exceeded 2,500 uu ({hop:?} uu) — air-bridge shortcut leaked!"
            );
            prev = wp;
        }
        eprintln!("{label} max consecutive horizontal hop = {max_hop:?} uu (<= 2500.0 uu OK)");
    }

    // 4. Verify cooked `Claptrap` & `BossKnuckleDragger` animation clips resolve to exact roles!
    let cast = load_story_cast_for_map(
        &cooked,
        "Glacial_P",
        &[
            StoryActorArchetype::Claptrap,
            StoryActorArchetype::BossKnuckleDragger,
        ],
    );
    let claptrap = cast
        .get(&StoryActorArchetype::Claptrap)
        .expect("Claptrap story cast asset loaded");
    let kd = cast
        .get(&StoryActorArchetype::BossKnuckleDragger)
        .expect("Knuckle Dragger story cast asset loaded");

    assert_eq!(
        claptrap
            .clips
            .get(&StoryAnimRole::IntroDig)
            .map(|c| c.name.as_str()),
        Some("ClaptrapIntro"),
        "Claptrap IntroDig must bind ClaptrapIntro"
    );
    assert_eq!(
        claptrap
            .clips
            .get(&StoryAnimRole::IntroSpeech)
            .map(|c| c.name.as_str()),
        Some("Claptrap_Introduction"),
        "Claptrap IntroSpeech must bind Claptrap_Introduction"
    );
    assert!(
        claptrap.clips.contains_key(&StoryAnimRole::DoorEnter),
        "Claptrap must bind DoorEnter"
    );
    assert_eq!(
        claptrap
            .clips
            .get(&StoryAnimRole::EyeRipVictim)
            .map(|c| c.name.as_str()),
        Some("Titlecard_Knuckledragger_Claptrap"),
        "Claptrap EyeRipVictim must bind Titlecard_Knuckledragger_Claptrap"
    );
    assert!(
        claptrap.clips.contains_key(&StoryAnimRole::BlindIdle),
        "Claptrap must bind BlindIdle"
    );
    assert!(
        claptrap.clips.contains_key(&StoryAnimRole::BlindMove),
        "Claptrap must bind BlindMove"
    );
    assert_eq!(
        kd.clips
            .get(&StoryAnimRole::EyeRip)
            .map(|c| c.name.as_str()),
        Some("Titlecard_Knuckledragger"),
        "Knuckle Dragger EyeRip must bind Titlecard_Knuckledragger"
    );
    assert_eq!(
        kd.clips
            .get(&StoryAnimRole::TitleCard)
            .map(|c| c.name.as_str()),
        Some("Shot_1"),
        "Knuckle Dragger Arena Boss TitleCard must bind Shot_1 (InterpData_1)"
    );

    // 5. Dynamic Trigger & Kismet Rendezvous Extraction Parity (all 5 Chapter 1 roles, zero
    //    hardcoded coordinates or export indices!).
    let ridge1 = anchors
        .rendezvous_gate(Chapter1RendezvousRole::SnowfieldRidge1)
        .expect("SnowfieldRidge1 cooked rendezvous gate must resolve dynamically");
    let ridge2 = anchors
        .rendezvous_gate(Chapter1RendezvousRole::SnowfieldRidge2)
        .expect("SnowfieldRidge2 cooked rendezvous gate must resolve dynamically");
    let signpost = anchors
        .rendezvous_gate(Chapter1RendezvousRole::Signpost)
        .expect("Signpost cooked rendezvous gate must resolve dynamically");
    let front_door = anchors
        .rendezvous_gate(Chapter1RendezvousRole::FrontDoor)
        .expect("FrontDoor cooked rendezvous gate must resolve dynamically");
    let shelter_stage = anchors
        .rendezvous_gate(Chapter1RendezvousRole::ShelterStage)
        .expect("ShelterStage cooked rendezvous gate must resolve dynamically");

    eprintln!(
        "Resolved 5/5 cooked Chapter 1 rendezvous gates: ridge1={:?}, ridge2={:?}, signpost={:?}, front_door={:?}, shelter_stage={:?}",
        ridge1.trigger, ridge2.trigger, signpost.trigger, front_door.trigger, shelter_stage.trigger
    );

    assert!(
        matches!(ridge1.trigger, CookedTriggerShape::Aabb { .. })
            && ridge1.contains_player_feet(ridge1.claptrap_wait_node_uu),
        "SnowfieldRidge1 TriggerVolume AABB must contain its cooked WillowAIMoveNode wait point"
    );
    assert!(
        matches!(ridge2.trigger, CookedTriggerShape::Aabb { .. })
            && ridge2.contains_player_feet(ridge2.claptrap_wait_node_uu),
        "SnowfieldRidge2 TriggerVolume AABB must contain its cooked WillowAIMoveNode wait point"
    );
    match signpost.trigger {
        CookedTriggerShape::Cylinder {
            center_uu,
            radius_uu,
            ..
        } => {
            assert!(
                radius_uu > 1_000.0,
                "Signpost primary WillowTrigger radius must exceed 1000 uu, got {radius_uu:?}"
            );
            assert!(
                xy_dist(signpost.claptrap_wait_node_uu, center_uu) <= 50.0,
                "Signpost wait node must sit within 50 uu of primary WillowTrigger center"
            );
        }
        other => panic!("expected Signpost Cylinder trigger, got {other:?}"),
    }
    match signpost.secondary_trigger {
        Some(CookedTriggerShape::Cylinder { radius_uu, .. }) => {
            assert!(
                radius_uu > 1_500.0,
                "Signpost backup WillowTrigger radius must exceed 1500 uu, got {radius_uu:?}"
            );
        }
        other => panic!("expected Signpost secondary backup Cylinder trigger, got {other:?}"),
    }
    match front_door.trigger {
        CookedTriggerShape::Cylinder { radius_uu, .. } => {
            assert!(
                radius_uu > 600.0 && radius_uu < 700.0,
                "FrontDoor WillowTrigger radius must match ~650.9 uu, got {radius_uu:?}"
            );
        }
        other => panic!("expected FrontDoor Cylinder trigger, got {other:?}"),
    }
    assert!(
        front_door.claptrap_action_node_uu.is_some(),
        "FrontDoor must resolve its facing WillowAIMoveNode action node"
    );
    assert!(
        xy_dist(front_door.trigger.center_uu(), front_door_pos) <= 300.0,
        "FrontDoor WillowTrigger must sit within 300 uu of InterpActor_15 (got {:?} uu)",
        xy_dist(front_door.trigger.center_uu(), front_door_pos)
    );
    assert!(
        xy_dist(front_door.claptrap_wait_node_uu, front_door.trigger.center_uu()) <= 150.0,
        "FrontDoor wait node must sit within 150 uu of WillowTrigger center (got {:?} uu)",
        xy_dist(front_door.claptrap_wait_node_uu, front_door.trigger.center_uu())
    );
    match shelter_stage.trigger {
        CookedTriggerShape::Cylinder { radius_uu, .. } => {
            assert!(
                radius_uu > 600.0 && radius_uu < 700.0,
                "ShelterStage WillowTrigger radius must match ~658.75 uu, got {radius_uu:?}"
            );
        }
        other => panic!("expected ShelterStage Cylinder trigger, got {other:?}"),
    }
    assert!(
        shelter_stage.claptrap_action_node_uu.is_some(),
        "ShelterStage must resolve its stage-edge WillowAIMoveNode action node"
    );
    assert!(
        xy_dist(shelter_stage.claptrap_wait_node_uu, cabinet_pos) > 1_000.0,
        "ShelterStage wait node must be the fireplace/stage (> 1000 uu from Ep1_WeaponLocker)"
    );

    // 6. End-to-End Real-Install Anti-Premature-Completion Proof:
    //    Load the real `Glacial_P` scene doors (`InterpActor_15` bound as
    //    `DOOR_TAG_GLACIAL_FRONT_DOOR`), step through Act 1 + Act 2, stand right beside Claptrap
    //    + press [E] at spawn and at every mid-road stop, asserting `follow_claptrap` stays
    //    INCOMPLETE until reaching `ShelterStage` (`WillowTrigger_18`) + finishing `EyeRipAmbush`
    //    (`12.0 s`, `Ep1_NewPlan`).
    let (_, map_file) = ow_host::movement::sanctuary::resolve_map(&cooked, "Glacial_P")
        .expect("resolve Glacial_P");
    let loaded = ow_host::movement::sanctuary::load_for_play_at(
        &cooked,
        "Glacial_P",
        map_file.as_deref(),
    )
    .expect("load Glacial_P scene and collision for doors");
    let mut doors = DoorsState::from_scene(&loaded.scene, &loaded.collision);
    let mut ctrl = EarlyCampaignController::for_map_with_yaw(
        "Glacial_P",
        player_start_pos,
        0.0,
        CampaignSaveState::new_game_opening(),
        LevelTravelPortalSet::empty(),
    )
    .with_cooked_chapter1_anchors(anchors);

    // Step through Act 1 (`30.0667 s`) + Act 2 (`27.1857 s`) -> `Complete` (`60 s`).
    for _ in 0..120 {
        let _ = ctrl.step(0.5, player_start_pos, 0.0, &mut doors);
    }
    assert_eq!(
        ctrl.opening_phase(),
        OpeningCinematicPhase::Complete,
        "Act 1 + Act 2 must finish within 60 s"
    );
    assert!(
        doors
            .door_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR)
            .expect("InterpActor_15 bound as front door")
            .is_locked(),
        "Front Door must stay locked after opening cinematic"
    );

    // Standing right on Claptrap at spawn and pressing [E] MUST NOT complete `follow_claptrap`.
    let ct_spawn = ctrl.actor_position("claptrap").expect("claptrap present");
    let _ = ctrl.step(0.05, ct_spawn, 0.0, &mut doors);
    let _ = ctrl.interact(ct_spawn, [1.0, 0.0, 0.0], &mut doors);
    assert!(
        !ctrl.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap"),
        "approaching or talking to Claptrap at spawn MUST NOT complete follow_claptrap"
    );
    assert!(!ctrl.is_pistol_cabinet_unlocked());

    // Helper: advance Claptrap to a rendezvous wait node while player lingers behind, verify
    // `follow_claptrap` stays incomplete even when standing right on Claptrap + pressing [E],
    // then enter the cooked trigger volume.
    let advance_to_gate = |ctrl: &mut EarlyCampaignController,
                           doors: &mut DoorsState,
                           wait_pos: [f32; 3],
                           hold_player_pos: [f32; 3]| {
        for _ in 0..800 {
            let _ = ctrl.step(0.1, hold_player_pos, 0.0, doors);
            let ct = ctrl.actor_position("claptrap").unwrap();
            if xy_dist(ct, wait_pos) <= 40.0 {
                break;
            }
        }
        let ct = ctrl.actor_position("claptrap").unwrap();
        assert!(
            xy_dist(ct, wait_pos) <= 160.0,
            "Claptrap must reach cooked wait node (dist={:?} uu)",
            xy_dist(ct, wait_pos)
        );
    };

    // Stop 1: SnowfieldRidge1 (`TriggerVolume_1` + `Node_29`)
    advance_to_gate(&mut ctrl, &mut doors, ridge1.claptrap_wait_node_uu, player_start_pos);
    assert!(!ctrl.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap"));
    let _ = ctrl.step(0.1, ridge1.claptrap_wait_node_uu, 0.0, &mut doors);
    let _ = ctrl.interact(ridge1.claptrap_wait_node_uu, [1.0, 0.0, 0.0], &mut doors);
    assert!(!ctrl.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap"));
    assert!(!ctrl.is_pistol_cabinet_unlocked());

    // Stop 2: SnowfieldRidge2 (`TriggerVolume_0` + `Node_63`)
    advance_to_gate(
        &mut ctrl,
        &mut doors,
        ridge2.claptrap_wait_node_uu,
        ridge1.claptrap_wait_node_uu,
    );
    let _ = ctrl.step(0.1, ridge2.claptrap_wait_node_uu, 0.0, &mut doors);
    let _ = ctrl.interact(ridge2.claptrap_wait_node_uu, [1.0, 0.0, 0.0], &mut doors);
    assert!(!ctrl.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap"));
    assert!(!ctrl.is_pistol_cabinet_unlocked());

    // Stop 3: Signpost (`WillowTrigger_7`/`3` + `Node_71`)
    advance_to_gate(
        &mut ctrl,
        &mut doors,
        signpost.claptrap_wait_node_uu,
        ridge2.claptrap_wait_node_uu,
    );
    let _ = ctrl.step(0.1, signpost.claptrap_wait_node_uu, 0.0, &mut doors);
    let _ = ctrl.interact(signpost.claptrap_wait_node_uu, [1.0, 0.0, 0.0], &mut doors);
    assert!(!ctrl.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap"));
    assert!(!ctrl.is_pistol_cabinet_unlocked());
    assert!(
        doors.door_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR).unwrap().is_locked(),
        "Front Door must stay locked at Signpost"
    );

    // Stop 4: FrontDoor (`WillowTrigger_29` + `Node_16` -> `Node_114` -> `InterpData_2`)
    advance_to_gate(
        &mut ctrl,
        &mut doors,
        front_door.claptrap_wait_node_uu,
        signpost.claptrap_wait_node_uu,
    );
    assert!(
        doors.door_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR).unwrap().is_locked(),
        "Front Door must stay locked until player enters WillowTrigger_29"
    );
    for _ in 0..80 {
        let _ = ctrl.step(0.1, front_door.trigger.center_uu(), 0.0, &mut doors);
    }
    let front = doors.door_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR).unwrap();
    assert!(!front.is_locked(), "Front Door must unlock after WillowTrigger_29 scan");
    assert!(front.phase.is_open_or_opening(), "Front Door must open after WillowTrigger_29 scan");
    assert!(!ctrl.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap"));
    assert!(!ctrl.is_pistol_cabinet_unlocked());

    // Stop 5: ShelterStage (`WillowTrigger_18` + `Node_54` -> `Node_19` -> `InterpData_11` Eye-Rip)
    advance_to_gate(
        &mut ctrl,
        &mut doors,
        shelter_stage.claptrap_wait_node_uu,
        front_door.trigger.center_uu(),
    );
    assert!(
        ctrl.active_eye_rip_cutscene().is_none(),
        "Eye-Rip must NOT start before player enters WillowTrigger_18"
    );
    assert!(!ctrl.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap"));

    // Enter `WillowTrigger_18` -> Claptrap steps to `Node_19` and starts `EyeRipAmbush`!
    for _ in 0..40 {
        let _ = ctrl.step(0.1, shelter_stage.trigger.center_uu(), 0.0, &mut doors);
        if ctrl.active_eye_rip_cutscene().is_some() {
            break;
        }
    }
    assert!(
        ctrl.active_eye_rip_cutscene().is_some(),
        "EyeRipAmbush must start once Claptrap & player meet in WillowTrigger_18"
    );
    assert!(
        !ctrl.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap"),
        "follow_claptrap must stay incomplete while EyeRipAmbush is still running"
    );

    // Step `12.5 s` to finish `EyeRipAmbush` (`Ep1_NewPlan`) -> ONLY NOW completes `follow_claptrap`!
    let mut last_frame = ctrl.step(0.1, shelter_stage.trigger.center_uu(), 0.0, &mut doors);
    for _ in 0..125 {
        last_frame = ctrl.step(0.1, shelter_stage.trigger.center_uu(), 0.0, &mut doors);
    }
    assert!(ctrl.active_eye_rip_cutscene().is_none());
    assert!(
        ctrl.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap"),
        "follow_claptrap must complete once EyeRipAmbush finishes (Ep1_NewPlan)"
    );
    assert!(
        ctrl.is_pistol_cabinet_unlocked(),
        "Ep1_WeaponLocker must unlock once EyeRipAmbush finishes"
    );
    assert_eq!(
        last_frame
            .mission_tracker
            .as_ref()
            .and_then(|t| t.lines.first())
            .map(|l| l.text.as_str()),
        Some("Open cabinet"),
        "mission tracker must switch to Open cabinet after Ep1_NewPlan"
    );
}
