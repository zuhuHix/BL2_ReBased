//! Comprehensive synthetic E2E playthrough test for Chapter 2 (`SouthernShelf_P` / Southern Shelf)
//! covering all 5 first-hour beats from `WaterfrontToGlacial` arrival -> Sir Hammerlock -> Boom &
//! Bewm + Big Bertha -> Flynt hoist/elevator + Captain Flynt -> `WaterfrontToIce` departure.
//!
//! Synthetic fixtures only (`AGENTS.md` Rule 9: invented coordinates & synthetic `.upk` packages).
//! AI-assisted (Antigravity / Gemini 4 Neon Medium).

use std::path::PathBuf;

use ow_assets::mesh::{MeshAsset, MeshLod, MeshSection, MeshVertex};
use ow_assets::movement::collide::CollisionWorld;
use ow_assets::scene::{
    ActorPose, ComponentPose, ExportKey, HiddenFlags, MeshStatus, Placement, Pose, Scene,
    SceneAssets, SceneMesh,
};
use ow_core::DetMap;
use ow_core::units::Rotator;
use ow_assets::movement::level::LevelCollision;
use ow_host::doors::{DoorsState, StoryInteractableState};
use ow_host::early_campaign::{
    BOSS_ID_BOOM_BEWM, BOSS_ID_CAPTAIN_FLYNT, BOSS_ID_SIR_HAMMERLOCK, BossSignaturePhase,
    CookedChapter2Anchors, DOOR_TAG_BOOM_BEWM_GATE, DOOR_TAG_FLYNT_ELEVATOR,
    DOOR_TAG_LIARS_BERG_BARRIER, EarlyCampaignController, EarlyCampaignInteractKind,
    FLAG_FLYNT_ELEVATOR_ACTIVATED, FLAG_HAMMERLOCK_MET, FLAG_LIARS_BERG_CLEARED,
    FLAG_SOUTHERN_SHELF_EXIT_UNLOCKED, INTERACTABLE_BIG_BERTHA_TURRET,
    INTERACTABLE_FLYNT_ELEVATOR_LEVER, INTERACTABLE_LIARS_BERG_FUSE_BOX,
    MISSION_BEST_MINION_EVER, MISSION_CLEANING_UP_THE_BERG, StoryDamageElement,
    VO_EP2_FLYNT_DEFEAT, VO_EP2_HAMMERLOCK_BEST_MINION, VO_EP2_HAMMERLOCK_EYE_REPAIR,
    WWISE_CIN_TITLECARD_BOOM_BOOM, WWISE_CIN_TITLECARD_BOOM_BOOM_FLAVORTEXT,
    WWISE_CIN_TITLECARD_FLYNT, WWISE_CIN_TITLECARD_FLYNT_FLAVORTEXT,
    WWISE_CIN_TITLECARD_HAMMERLOCK, WWISE_CIN_TITLECARD_HAMMERLOCK_FLAVORTEXT,
    WWISE_SEQ_EP02_GATEFALL, WWISE_SEQ_EP02_HAMMERLOCK_EYE_FIX, WWISE_SEQ_EP02_LIARSBERG_GEN_ON,
    WWISE_SEQ_EP02_LIARSBERG_REAR_GATE_OPEN, discover_cooked_chapter2_anchors_in_packages,
};
use ow_host::fast_travel_station::{LevelTravelPortal, LevelTravelPortalSet};
use ow_object::prefix::PropertyPrefix;
use ow_package::package::Package;
use ow_package::testkit::{Export, PackageBuilder};
use ow_save::campaign::{
    FLAG_BOOM_BEWM_DEFEATED, FLAG_CAPTAIN_FLYNT_DEFEATED, FLAG_LIARS_BERG_POWER_ON,
};
use ow_save::{CampaignSaveState, MissionSaveStatus, decode_campaign_kv, encode_campaign_kv};

fn vec3_bytes(v: [f32; 3]) -> Vec<u8> {
    v.iter().flat_map(|c| c.to_le_bytes()).collect()
}

fn synthetic_box_mesh(min: [f32; 3], max: [f32; 3]) -> SceneMesh {
    let mut lod = MeshLod::default();
    for i in 0..8 {
        let mut v = MeshVertex::default();
        v.position = [
            if i & 1 == 0 { min[0] } else { max[0] },
            if i & 2 == 0 { min[1] } else { max[1] },
            if i & 4 == 0 { min[2] } else { max[2] },
        ];
        v.normal = [1.0, 0.0, 0.0];
        v.uvs = vec![[0.0, 0.0]];
        lod.vertices.push(v);
    }
    lod.indices = vec![0, 1, 2];
    let mut sec = MeshSection::default();
    sec.face_count = 1;
    sec.max_vertex = 2;
    lod.sections.push(sec);
    let mut asset = MeshAsset::default();
    asset.lods.push(lod);
    SceneMesh {
        holder: None,
        status: MeshStatus::Decoded(asset),
        section_materials: vec![None],
    }
}

fn synthetic_southern_shelf_doors(
    barrier_pos: [f32; 3],
    bb_gate_pos: [f32; 3],
    elevator_pos: [f32; 3],
) -> DoorsState {
    let mut scene = Scene::empty("SynSouthernShelf_P", SceneAssets::new("."));
    let specs = [
        (
            501i32,
            "SynSS.PersistentLevel.InterpActor_19.StaticMeshComponent_0",
            "prop_gates.Meshes.CorrugatedGateHoles",
            barrier_pos,
            [-40.0f32, -180.0, 0.0],
            [40.0f32, 180.0, 220.0],
        ),
        (
            502i32,
            "SynSS.PersistentLevel.InterpActor_182.StaticMeshComponent_0",
            "prop_gates.Meshes.FlyntMainGateDestroyed",
            bb_gate_pos,
            [-45.0f32, -200.0, 0.0],
            [45.0f32, 200.0, 280.0],
        ),
        (
            503i32,
            "SynSS.PersistentLevel.WillowElevator_1.StaticMeshComponent_0",
            "Prop_Ship.Meshes.FlyntShipElevator",
            elevator_pos,
            [-120.0f32, -120.0, 0.0],
            [120.0f32, 120.0, CookedChapter2Anchors::FLYNT_ELEVATOR_Z_TRAVEL_UU],
        ),
    ];
    for (export, path, mesh, loc, lmin, lmax) in specs {
        scene
            .meshes
            .insert(mesh.to_string(), synthetic_box_mesh(lmin, lmax));
        scene.placements.insert(
            ExportKey { level: 0, export },
            Placement {
                path: path.to_string(),
                owner_class: "Engine.InterpActor".to_string(),
                mesh: mesh.to_string(),
                pose: Pose::Attached {
                    actor: ActorPose {
                        location: loc,
                        rotation: Rotator::default(),
                        draw_scale: 1.0,
                        draw_scale3d: [1.0; 3],
                    },
                    component: ComponentPose {
                        translation: [0.0; 3],
                        rotation: Rotator::default(),
                        scale: 1.0,
                        scale3d: [1.0; 3],
                    },
                },
                hidden: HiddenFlags::default(),
                materials: Vec::new(),
            },
        );
    }
    let collision = LevelCollision::from_world(CollisionWorld::new(Vec::new()), DetMap::new());
    DoorsState::from_scene(&scene, &collision)
}

fn build_synthetic_southern_shelf_package() -> (Package, CookedChapter2Anchors) {
    let mut b = PackageBuilder::new_empty();
    let core_pkg = b.add_import("Core", "Package", 0, "WillowGame");
    let cls_io = b.add_import("Core", "Class", core_pkg, "WillowInteractiveObject");
    let cls_ai = b.add_import("Core", "Class", core_pkg, "WillowAIPawn");
    let cls_den = b.add_import("Core", "Class", core_pkg, "PopulationOpportunityDen");
    let cls_pt = b.add_import("Core", "Class", core_pkg, "PopulationOpportunityPoint");
    let def_pkg = b.add_import("Core", "Package", 0, "SynSSFirstHour");
    let arch_hl = b.add_import("WillowGame", "WillowAIPawn", def_pkg, "Pawn_Hammerlock");
    let arch_ct = b.add_import("WillowGame", "WillowAIPawn", def_pkg, "Pawn_ClapTrap_Ep2");
    let def_boom = b.add_import("WillowGame", "PopulationDefinition", def_pkg, "PopDef_Boom");
    let def_bewm = b.add_import("WillowGame", "PopulationDefinition", def_pkg, "PopDef_BoomBoom");
    let def_turret = b.add_import("WillowGame", "PopulationDefinition", def_pkg, "PopDef_CannonTurret");
    let def_flynt = b.add_import("WillowGame", "PopulationDefinition", def_pkg, "PopDef_Flynt");
    let def_fuse = b.add_import("WillowGame", "InteractiveObjectDefinition", def_pkg, "MO_Ep2_FuseBox");
    let def_lever = b.add_import("WillowGame", "InteractiveObjectDefinition", def_pkg, "GenericFloorLever");

    // Purely synthetic invented coordinates representing the 5 Chapter 2 beats.
    let expected = CookedChapter2Anchors {
        hammerlock: Some([1200.0, -400.0, 120.0]),
        claptrap_ep2: Some([260.0, -80.0, 100.0]),
        boom_bewm_arena: Some([4200.0, -1800.0, 220.0]),
        bewm_arena: Some([4340.0, -1690.0, 240.0]),
        big_bertha_turret: Some([4520.0, -2100.0, 180.0]),
        captain_flynt_arena: Some([7800.0, -3200.0, 620.0]),
        liars_berg_switch: Some([1850.0, -760.0, 140.0]),
        flynt_elevator_lever: Some([7100.0, -2900.0, 340.0]),
    };

    // 1. Default__ export must be ignored.
    let mut def_pl = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    def_pl.extend(b.struct_tag("Location", "Vector", &vec3_bytes([99_999.0, 0.0, 0.0])));
    def_pl.extend(b.object_tag("InteractiveObjectDefinition", def_fuse));
    def_pl.extend(b.none());
    b.add_export_with(Export::new(cls_io, "Default__WillowInteractiveObject", def_pl));

    // 2. Non-finite Hammerlock duplicate must be skipped in favor of valid pawn.
    let mut nan_hl_pl = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    nan_hl_pl.extend(b.struct_tag("Location", "Vector", &vec3_bytes([f32::NAN, 0.0, 0.0])));
    nan_hl_pl.extend(b.none());
    let mut nan_hl = Export::new(cls_ai, "WillowAIPawn_0_Bad", nan_hl_pl);
    nan_hl.archetype = arch_hl;
    b.add_export_with(nan_hl);

    let mut add_pawn = |name: &str, arch: i32, loc: [f32; 3]| {
        let mut pl = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        pl.extend(b.struct_tag("Location", "Vector", &vec3_bytes(loc)));
        pl.extend(b.none());
        let mut exp = Export::new(cls_ai, name, pl);
        exp.archetype = arch;
        b.add_export_with(exp);
    };
    add_pawn("WillowAIPawn_64", arch_hl, expected.hammerlock.unwrap());
    add_pawn("WillowAIPawn_1", arch_ct, expected.claptrap_ep2.unwrap());

    let mut add_pop = |cls: i32, name: &str, def: i32, loc: [f32; 3]| {
        let mut pl = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        pl.extend(b.struct_tag("Location", "Vector", &vec3_bytes(loc)));
        pl.extend(b.object_tag("PopulationDef", def));
        pl.extend(b.none());
        b.add_export_with(Export::new(cls, name, pl));
    };
    add_pop(cls_den, "PopulationOpportunityDen_3", def_boom, expected.boom_bewm_arena.unwrap());
    add_pop(cls_den, "PopulationOpportunityDen_34", def_bewm, expected.bewm_arena.unwrap());
    add_pop(cls_pt, "PopulationOpportunityPoint_114", def_turret, expected.big_bertha_turret.unwrap());
    add_pop(cls_den, "PopulationOpportunityDen_15", def_flynt, expected.captain_flynt_arena.unwrap());

    let mut add_io = |name: &str, def: i32, loc: [f32; 3]| {
        let mut pl = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        pl.extend(b.struct_tag("Location", "Vector", &vec3_bytes(loc)));
        pl.extend(b.object_tag("InteractiveObjectDefinition", def));
        pl.extend(b.none());
        b.add_export_with(Export::new(cls_io, name, pl));
    };
    add_io("WillowInteractiveObject_19", def_fuse, expected.liars_berg_switch.unwrap());
    // Distant side-quest GenericFloorLever sorts alphabetically BEFORE Flynt's hoist lever;
    // proximity to Captain Flynt must select Flynt's hoist lever!
    add_io("AA_SideQuestLever_0", def_lever, [150.0, 2500.0, 100.0]);
    add_io("WillowInteractiveObject_4", def_lever, expected.flynt_elevator_lever.unwrap());

    let bytes = b.build();
    let pkg = Package::from_bytes(
        PathBuf::from("SynSouthernShelf_Dynamic.upk"),
        "SynSouthernShelf_Dynamic".to_string(),
        &bytes,
    )
    .expect("build synthetic SouthernShelf package");
    (pkg, expected)
}

#[test]
fn chapter2_cooked_anchor_discovery_and_hoist_lever_disambiguation() {
    let (pkg, expected) = build_synthetic_southern_shelf_package();
    let discovered = discover_cooked_chapter2_anchors_in_packages(&[&pkg]);

    assert_eq!(discovered, expected);
    assert!(discovered.has_any());
    assert!(discovered.is_complete());
    assert_eq!(discovered.anchor_count(), 8);

    // Verify cooked Kismet timing / elevator constants are finite and positive.
    assert!(CookedChapter2Anchors::LIARS_BERG_GATE_INTERP_SEC > 0.0);
    assert!(CookedChapter2Anchors::HAMMERLOCK_GATE_INTERP_SEC > 0.0);
    assert!(CookedChapter2Anchors::BOOM_DRAWBRIDGE_INTERP_SEC > 0.0);
    assert!(CookedChapter2Anchors::BOOM_ARENA_GATE_INTERP_SEC > 0.0);
    assert!(CookedChapter2Anchors::FLYNT_HOIST_INTERP_SEC > 0.0);
    assert!(CookedChapter2Anchors::FLYNT_ELEVATOR_INTERP_SEC > 0.0);
    assert_eq!(CookedChapter2Anchors::FLYNT_ELEVATOR_Z_TRAVEL_UU, 292.0);
}

#[test]
fn chapter2_electrical_box_pop_point_fallback_when_fuse_box_io_absent() {
    let mut b = PackageBuilder::new_empty();
    let core_pkg = b.add_import("Core", "Package", 0, "WillowGame");
    let cls_pt = b.add_import("Core", "Class", core_pkg, "PopulationOpportunityPoint");
    let def_pkg = b.add_import("Core", "Package", 0, "GD_Episode02Data");
    let def_elec = b.add_import("WillowGame", "PopulationDefinition", def_pkg, "Pop_ElectricalBox");

    let syn_elec = [1910.0f32, -810.0, 145.0];
    let mut pl = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    pl.extend(b.struct_tag("Location", "Vector", &vec3_bytes(syn_elec)));
    pl.extend(b.object_tag("PopulationDef", def_elec));
    pl.extend(b.none());
    b.add_export_with(Export::new(cls_pt, "PopulationOpportunityPoint_Elec", pl));

    let bytes = b.build();
    let pkg = Package::from_bytes(
        PathBuf::from("SynSSElecFallback.upk"),
        "SynSSElecFallback".to_string(),
        &bytes,
    )
    .expect("build synthetic electrical box package");
    let discovered = discover_cooked_chapter2_anchors_in_packages(&[&pkg]);
    assert_eq!(discovered.liars_berg_switch, Some(syn_elec));
    assert_eq!(discovered.anchor_count(), 1);
    assert!(!discovered.is_complete());
}

#[test]
fn chapter2_full_five_beat_first_hour_playthrough_e2e() {
    let (pkg, anchors) = build_synthetic_southern_shelf_package();
    let discovered = discover_cooked_chapter2_anchors_in_packages(&[&pkg]);
    assert_eq!(discovered, anchors);

    let arrival_origin = [0.0f32, 0.0, 100.0];
    let ship_exit_pos = [8400.0f32, -3400.0, 120.0];

    let portals = LevelTravelPortalSet::new(vec![
        LevelTravelPortal::new(
            "WaterfrontToGlacial",
            "Travel to Windshear Waste",
            "SouthernShelf_P",
            "Glacial_P",
            "GlacialToWaterfront",
            arrival_origin,
            300.0,
            true,
            None,
        ),
        LevelTravelPortal::new(
            "WaterfrontToIce",
            "Travel to Three Horns - Divide",
            "SouthernShelf_P",
            "Ice_P",
            "IceToWaterfront",
            ship_exit_pos,
            320.0,
            true,
            Some(FLAG_CAPTAIN_FLYNT_DEFEATED.to_string()),
        ),
    ]);

    let hl_pos = anchors.hammerlock.unwrap();
    let ct_pos = anchors.claptrap_ep2.unwrap();
    let fuse_pos = anchors.liars_berg_switch.unwrap();
    let boom_pos = anchors.boom_bewm_arena.unwrap();
    let bewm_pos = anchors.bewm_arena.unwrap();
    let bertha_pos = anchors.big_bertha_turret.unwrap();
    let lever_pos = anchors.flynt_elevator_lever.unwrap();
    let flynt_pos = anchors.captain_flynt_arena.unwrap();

    // Synthetic doors matching the cooked SouthernShelf_P gate/elevator archetypes.
    let mut doors = synthetic_southern_shelf_doors(
        [fuse_pos[0] + 120.0, fuse_pos[1], fuse_pos[2]],
        [boom_pos[0] + 350.0, boom_pos[1], boom_pos[2]],
        [lever_pos[0] + 180.0, lever_pos[1], lever_pos[2]],
    );

    let mut ctrl = EarlyCampaignController::for_map(
        "SouthernShelf_P",
        arrival_origin,
        CampaignSaveState::default(),
        portals,
    )
    .with_cooked_chapter2_anchors(discovered);

    // ------------------------------------------------------------------------
    // BEAT 1: Arrival from Glacial_P -> Claptrap -> Clear Liar's Berg Bandits
    // ------------------------------------------------------------------------
    assert_eq!(ctrl.chapter2_beat_index(), 1);
    assert!(!ctrl.chapter2_liars_berg_vendors_unlocked());
    assert!(!ctrl.chapter2_flynt_elevator_activated());
    assert!(!ctrl.chapter2_ship_exit_unlocked());
    assert_eq!(
        ctrl.save_state().mission_status(MISSION_CLEANING_UP_THE_BERG),
        MissionSaveStatus::Active
    );
    assert_eq!(ctrl.actor_position("claptrap"), Some(ct_pos));
    assert_eq!(ctrl.actor_position("sir_hammerlock"), Some(hl_pos));
    // Boom, Bewm, and Captain Flynt stay hidden until their respective beats unlock.
    assert_eq!(ctrl.actor_position("boom"), None);
    assert_eq!(ctrl.actor_position("bewm"), None);
    assert_eq!(ctrl.actor_position("captain_flynt"), None);
    assert_eq!(
        ctrl.interactables().get_by_id(INTERACTABLE_LIARS_BERG_FUSE_BOX).unwrap().position_uu,
        fuse_pos
    );
    assert_eq!(
        ctrl.interactables().get_by_id(INTERACTABLE_BIG_BERTHA_TURRET).unwrap().position_uu,
        bertha_pos
    );
    assert_eq!(
        ctrl.interactables().get_by_id(INTERACTABLE_FLYNT_ELEVATOR_LEVER).unwrap().position_uu,
        lever_pos
    );

    // Initial tick binds all 3 Chapter 2 gates/elevators as locked & closed.
    let f0 = ctrl.step(0.05, arrival_origin, 0.0, &mut doors);
    assert!(f0.world_discovery.is_some(), "Southern Shelf world discovery banner expected");
    assert!(doors.door_by_tag(DOOR_TAG_LIARS_BERG_BARRIER).expect("Liar's Berg gate bound").is_locked());
    assert!(doors.door_by_tag(DOOR_TAG_BOOM_BEWM_GATE).expect("Boom & Bewm gate bound").is_locked());
    assert!(doors.door_by_tag(DOOR_TAG_FLYNT_ELEVATOR).expect("Flynt elevator bound").is_locked());

    // Ship portal to Ice_P must stay locked before Captain Flynt is defeated.
    let early_ship = ctrl
        .interact([ship_exit_pos[0] - 40.0, ship_exit_pos[1], ship_exit_pos[2]], [1.0, 0.0, 0.0], &mut doors)
        .expect("ship portal returns PortalLocked");
    assert_eq!(early_ship.kind, EarlyCampaignInteractKind::PortalLocked);

    // Defeat all 3 raiding bandits in Liar's Berg.
    let bandit_positions: Vec<[f32; 3]> = f0
        .actors
        .iter()
        .filter(|a| a.id.starts_with("liars_berg_bandit_"))
        .map(|a| a.feet_pos_uu)
        .collect();
    assert_eq!(bandit_positions.len(), 3, "expected 3 Liar's Berg raiding bandits");
    for bp in bandit_positions {
        let dmg = ctrl.apply_weapon_damage_at(bp, 140.0, 5_000.0, &mut doors);
        assert!(!dmg.defeated_actor_ids.is_empty());
    }
    assert!(ctrl.save_state().has_story_flag(FLAG_LIARS_BERG_CLEARED));
    assert_eq!(
        ctrl.save_state().mission_status(MISSION_CLEANING_UP_THE_BERG),
        MissionSaveStatus::ReadyToTurnIn
    );
    assert_eq!(ctrl.chapter2_beat_index(), 2);

    // ------------------------------------------------------------------------
    // BEAT 2: Sir Hammerlock Title Card -> Eye Repair -> Shield -> Fuse Box
    // ------------------------------------------------------------------------
    let mut hl_title_sfx_count = 0usize;
    let mut hl_flavor_sfx_count = 0usize;
    let mut saw_hl_card = false;
    for _ in 0..80 {
        let f = ctrl.step(0.05, [hl_pos[0] - 120.0, hl_pos[1], hl_pos[2]], 0.0, &mut doors);
        if f.boss_intro_card.is_some() {
            saw_hl_card = true;
        }
        for sfx in &f.world_sfx_events {
            if sfx.event_name == WWISE_CIN_TITLECARD_HAMMERLOCK {
                hl_title_sfx_count += 1;
            }
            if sfx.event_name == WWISE_CIN_TITLECARD_HAMMERLOCK_FLAVORTEXT {
                hl_flavor_sfx_count += 1;
            }
        }
    }
    assert!(saw_hl_card, "Sir Hammerlock title card must display on approach");
    assert_eq!(hl_title_sfx_count, 1, "Hammerlock titlecard sting must fire exactly once");
    assert_eq!(hl_flavor_sfx_count, 1, "Hammerlock flavortext sting must fire exactly once");
    assert!(ctrl.save_state().has_shown_boss_intro(BOSS_ID_SIR_HAMMERLOCK));

    // Turn in Cleaning Up the Berg -> starter shield + eye repair + vendors unlocked.
    let turn_in = ctrl
        .interact([hl_pos[0] - 80.0, hl_pos[1], hl_pos[2]], [1.0, 0.0, 0.0], &mut doors)
        .expect("turn in Cleaning Up the Berg to Sir Hammerlock");
    assert_eq!(turn_in.kind, EarlyCampaignInteractKind::TalkedToNpc);
    assert!(turn_in.grant_starter_shield, "Hammerlock turn-in must grant starter shield");
    assert_eq!(turn_in.xp_reward, 250);
    assert_eq!(turn_in.cash_reward, 120);
    assert!(ctrl.save_state().has_story_flag(FLAG_HAMMERLOCK_MET));
    assert!(ctrl.chapter2_liars_berg_vendors_unlocked());
    assert_eq!(
        ctrl.save_state().mission_status(MISSION_CLEANING_UP_THE_BERG),
        MissionSaveStatus::Completed
    );

    let f_repair = ctrl.step(0.05, [hl_pos[0] - 80.0, hl_pos[1], hl_pos[2]], 0.0, &mut doors);
    assert!(
        f_repair
            .world_sfx_events
            .iter()
            .any(|s| s.event_name == WWISE_SEQ_EP02_HAMMERLOCK_EYE_FIX),
        "eye repair Wwise cue must fire once"
    );
    assert!(
        f_repair
            .dialog_requests
            .iter()
            .any(|d| d.event_name.as_deref() == Some(VO_EP2_HAMMERLOCK_EYE_REPAIR)),
        "Hammerlock eye repair VO must fire"
    );

    // Accept Best Minion Ever from Sir Hammerlock.
    let accept = ctrl
        .interact([hl_pos[0] - 80.0, hl_pos[1], hl_pos[2]], [1.0, 0.0, 0.0], &mut doors)
        .expect("accept Best Minion Ever from Sir Hammerlock");
    assert_eq!(accept.kind, EarlyCampaignInteractKind::TalkedToNpc);
    assert_eq!(
        ctrl.save_state().mission_status(MISSION_BEST_MINION_EVER),
        MissionSaveStatus::Active
    );
    let f_accept = ctrl.step(0.05, [hl_pos[0] - 80.0, hl_pos[1], hl_pos[2]], 0.0, &mut doors);
    assert!(
        f_accept
            .dialog_requests
            .iter()
            .any(|d| d.event_name.as_deref() == Some(VO_EP2_HAMMERLOCK_BEST_MINION)),
        "Hammerlock Best Minion Ever briefing VO must fire"
    );
    // Eye-fix SFX must NOT replay on second Hammerlock talk.
    assert!(
        !f_accept
            .world_sfx_events
            .iter()
            .any(|s| s.event_name == WWISE_SEQ_EP02_HAMMERLOCK_EYE_FIX)
    );

    // Destroy Liar's Berg fuse box -> unlocks & opens barrier gate + spawns Boom & Bewm.
    let fuse_hit = ctrl.apply_weapon_damage_at(fuse_pos, 120.0, 250.0, &mut doors);
    assert!(fuse_hit.destroyed_interactable_ids.iter().any(|id| id == INTERACTABLE_LIARS_BERG_FUSE_BOX));
    assert!(fuse_hit.unlocked_door_tags.iter().any(|t| t == DOOR_TAG_LIARS_BERG_BARRIER));
    assert!(ctrl.save_state().has_story_flag(FLAG_LIARS_BERG_POWER_ON));
    let berg_gate = doors.door_by_tag(DOOR_TAG_LIARS_BERG_BARRIER).expect("Liar's Berg gate");
    assert!(!berg_gate.is_locked() && berg_gate.phase.is_open_or_opening());
    let f_fuse = ctrl.step(0.05, fuse_pos, 0.0, &mut doors);
    assert!(f_fuse.world_sfx_events.iter().any(|s| s.event_name == WWISE_SEQ_EP02_LIARSBERG_GEN_ON));
    assert!(f_fuse.world_sfx_events.iter().any(|s| s.event_name == WWISE_SEQ_EP02_LIARSBERG_REAR_GATE_OPEN));
    assert_eq!(ctrl.chapter2_beat_index(), 3);
    assert_eq!(ctrl.actor_position("boom"), Some(boom_pos));
    assert_eq!(ctrl.actor_position("bewm"), Some(bewm_pos));

    // ------------------------------------------------------------------------
    // BEAT 3: Boom & Bewm Dual-Boss Arena + Big Bertha Turret
    // ------------------------------------------------------------------------
    let mut bb_title_count = 0usize;
    let mut bb_flavor_count = 0usize;
    for _ in 0..80 {
        let f = ctrl.step(0.05, [boom_pos[0] - 250.0, boom_pos[1], boom_pos[2]], 0.0, &mut doors);
        for sfx in &f.world_sfx_events {
            if sfx.event_name == WWISE_CIN_TITLECARD_BOOM_BOOM {
                bb_title_count += 1;
            }
            if sfx.event_name == WWISE_CIN_TITLECARD_BOOM_BOOM_FLAVORTEXT {
                bb_flavor_count += 1;
            }
        }
    }
    assert_eq!(bb_title_count, 1, "Boom & Bewm titlecard sting must fire once");
    assert_eq!(bb_flavor_count, 1, "Boom & Bewm flavortext sting must fire once");
    assert!(ctrl.save_state().has_shown_boss_intro(BOSS_ID_BOOM_BEWM));
    assert_eq!(ctrl.boss_signature_phase("boom"), Some(BossSignaturePhase::BoomCannonMounted));
    assert_eq!(ctrl.boss_signature_phase("bewm"), Some(BossSignaturePhase::BewmClusterFlanker));

    // Destroy Big Bertha -> Boom dismounts onto arena floor.
    let _ = ctrl.apply_weapon_damage_at(bertha_pos, 150.0, 1_000.0, &mut doors);
    let _ = ctrl.step(0.05, [boom_pos[0] - 200.0, boom_pos[1], boom_pos[2]], 0.0, &mut doors);
    assert_eq!(
        ctrl.interactables().get_by_id(INTERACTABLE_BIG_BERTHA_TURRET).unwrap().state,
        StoryInteractableState::Destroyed
    );
    assert_eq!(ctrl.boss_signature_phase("boom"), Some(BossSignaturePhase::BoomDismounted));

    // Defeat Boom, then Bewm -> unlocks Boom & Bewm gate + activates Captain Flynt wave.
    let boom_kill = ctrl.apply_weapon_damage_to_actor("boom", boom_pos, 140.0, 20_000.0, &mut doors);
    assert!(boom_kill.defeated_actor_ids.iter().any(|id| id == "boom"));
    assert!(boom_kill.defeated_boss_ids.is_empty(), "dual boss must wait for both Boom and Bewm");

    let bewm_kill = ctrl.apply_weapon_damage_to_actor("bewm", bewm_pos, 140.0, 20_000.0, &mut doors);
    assert!(bewm_kill.defeated_boss_ids.iter().any(|b| b == BOSS_ID_BOOM_BEWM));
    assert!(bewm_kill.unlocked_door_tags.iter().any(|t| t == DOOR_TAG_BOOM_BEWM_GATE));
    assert!(!bewm_kill.loot_drop_positions.is_empty(), "Boom & Bewm must drop boss loot");
    assert!(bewm_kill.xp_reward > 0);
    assert!(ctrl.save_state().has_story_flag(FLAG_BOOM_BEWM_DEFEATED));
    let bb_gate = doors.door_by_tag(DOOR_TAG_BOOM_BEWM_GATE).expect("Boom & Bewm gate");
    assert!(!bb_gate.is_locked() && bb_gate.phase.is_open_or_opening());
    let f_bb_done = ctrl.step(0.05, bewm_pos, 0.0, &mut doors);
    assert!(f_bb_done.world_sfx_events.iter().any(|s| s.event_name == WWISE_SEQ_EP02_GATEFALL));
    assert_eq!(ctrl.chapter2_beat_index(), 4);
    assert_eq!(ctrl.actor_position("captain_flynt"), Some(flynt_pos));

    // ------------------------------------------------------------------------
    // BEAT 4: Flynt Hoist/Elevator Lever -> Captain Flynt Flame-Cloak Fight
    // ------------------------------------------------------------------------
    let pull = ctrl
        .interact([lever_pos[0] - 40.0, lever_pos[1], lever_pos[2]], [1.0, 0.0, 0.0], &mut doors)
        .expect("pull Flynt ship elevator lever");
    assert_eq!(pull.kind, EarlyCampaignInteractKind::FlippedPowerSwitch);
    assert!(pull.unlocked_door_tags.iter().any(|t| t == DOOR_TAG_FLYNT_ELEVATOR));
    assert!(ctrl.chapter2_flynt_elevator_activated());
    assert!(ctrl.save_state().has_story_flag(FLAG_FLYNT_ELEVATOR_ACTIVATED));
    let elev = doors.door_by_tag(DOOR_TAG_FLYNT_ELEVATOR).expect("Flynt elevator");
    assert!(!elev.is_locked() && elev.phase.is_open_or_opening());

    // Approach Captain Flynt -> title card plays once.
    let mut flynt_title_count = 0usize;
    let mut flynt_flavor_count = 0usize;
    for _ in 0..80 {
        let f = ctrl.step(0.05, [flynt_pos[0] - 250.0, flynt_pos[1], flynt_pos[2]], 0.0, &mut doors);
        for sfx in &f.world_sfx_events {
            if sfx.event_name == WWISE_CIN_TITLECARD_FLYNT {
                flynt_title_count += 1;
            }
            if sfx.event_name == WWISE_CIN_TITLECARD_FLYNT_FLAVORTEXT {
                flynt_flavor_count += 1;
            }
        }
    }
    assert_eq!(flynt_title_count, 1, "Captain Flynt titlecard sting must fire once");
    assert_eq!(flynt_flavor_count, 1, "Captain Flynt flavortext sting must fire once");
    assert!(ctrl.save_state().has_shown_boss_intro(BOSS_ID_CAPTAIN_FLYNT));

    // Chip Flynt below 60% HP to trigger his flame phase, verify fire immunity during flame cloak.
    let chip = ctrl.apply_elemental_weapon_damage_to_actor(
        "captain_flynt",
        flynt_pos,
        140.0,
        1_200.0,
        StoryDamageElement::Kinetic,
        &mut doors,
    );
    assert!(chip.total_damage_dealt > 0.0);
    let mut saw_flame_cloak = false;
    for _ in 0..40 {
        let _ = ctrl.step(0.1, [flynt_pos[0] - 250.0, flynt_pos[1], flynt_pos[2]], 0.0, &mut doors);
        if ctrl.boss_signature_phase("captain_flynt") == Some(BossSignaturePhase::FlyntFlameCloakEnraged) {
            saw_flame_cloak = true;
            let fire_hit = ctrl.apply_elemental_weapon_damage_to_actor(
                "captain_flynt",
                flynt_pos,
                140.0,
                500.0,
                StoryDamageElement::Fire,
                &mut doors,
            );
            assert_eq!(
                fire_hit.total_damage_dealt, 0.0,
                "Captain Flynt must be fire-immune during flame cloak"
            );
            break;
        }
    }
    assert!(saw_flame_cloak, "Captain Flynt must enter FlyntFlameCloakEnraged below 60% HP");

    // Finish Captain Flynt with kinetic damage.
    let flynt_kill = ctrl.apply_elemental_weapon_damage_to_actor(
        "captain_flynt",
        flynt_pos,
        140.0,
        50_000.0,
        StoryDamageElement::Kinetic,
        &mut doors,
    );
    assert!(flynt_kill.defeated_boss_ids.iter().any(|b| b == BOSS_ID_CAPTAIN_FLYNT));
    assert_eq!(flynt_kill.loot_drop_positions.len(), 2, "Captain Flynt drops 2 celebratory boss loot piles");
    assert!(ctrl.save_state().has_story_flag(FLAG_CAPTAIN_FLYNT_DEFEATED));
    assert!(ctrl.save_state().has_story_flag(FLAG_SOUTHERN_SHELF_EXIT_UNLOCKED));
    assert_eq!(
        ctrl.save_state().mission_status(MISSION_BEST_MINION_EVER),
        MissionSaveStatus::Completed
    );
    assert!(ctrl.chapter2_ship_exit_unlocked());
    assert_eq!(ctrl.chapter2_beat_index(), 5);

    let f_flynt_done = ctrl.step(0.05, flynt_pos, 0.0, &mut doors);
    assert!(
        f_flynt_done
            .dialog_requests
            .iter()
            .any(|d| d.event_name.as_deref() == Some(VO_EP2_FLYNT_DEFEAT)),
        "Captain Flynt defeat VO must fire"
    );

    // ------------------------------------------------------------------------
    // BEAT 5: Zero VO Loops -> Board Claptrap's Ship -> Travel to Ice_P
    // ------------------------------------------------------------------------
    for _ in 0..20 {
        let f_idle = ctrl.step(0.1, ship_exit_pos, 0.0, &mut doors);
        assert!(f_idle.dialog_requests.is_empty(), "idle ticks after Flynt defeat must not loop VO");
        assert!(f_idle.boss_intro_card.is_none(), "no duplicate boss title cards after completion");
    }

    let travel = ctrl
        .interact([ship_exit_pos[0] - 40.0, ship_exit_pos[1], ship_exit_pos[2]], [1.0, 0.0, 0.0], &mut doors)
        .expect("board Claptrap's ship to Three Horns Divide");
    assert_eq!(travel.kind, EarlyCampaignInteractKind::ActivatedLevelTravel);
    let target = travel.level_travel.expect("level travel target emitted");
    assert_eq!(target.portal_id, "WaterfrontToIce");
    assert_eq!(target.destination_map, "Ice_P");

    let decoded = decode_campaign_kv(&target.serialized_campaign_kv).expect("decode travel carryover KV");
    assert!(decoded.is_boss_defeated(BOSS_ID_CAPTAIN_FLYNT));
    assert!(decoded.has_story_flag(FLAG_SOUTHERN_SHELF_EXIT_UNLOCKED));
}

#[test]
fn chapter2_monotonic_save_reload_consistency_prevents_stuck_states() {
    // Reload a save that only recorded Captain Flynt defeated: initializer must normalize all
    // earlier mandatory flags so Liar's Berg bandits, fuse box, and Boom & Bewm do not respawn.
    let mut late_save = CampaignSaveState::default();
    late_save.record_boss_defeated(BOSS_ID_CAPTAIN_FLYNT);
    let kv = encode_campaign_kv(&late_save);
    let decoded = decode_campaign_kv(&kv).expect("decode late Chapter 2 save");

    let ctrl = EarlyCampaignController::for_map(
        "SouthernShelf_P",
        [0.0, 0.0, 0.0],
        decoded,
        LevelTravelPortalSet::empty(),
    );
    assert_eq!(ctrl.chapter2_beat_index(), 5);
    assert!(ctrl.chapter2_liars_berg_vendors_unlocked());
    assert!(ctrl.chapter2_flynt_elevator_activated());
    assert!(ctrl.chapter2_ship_exit_unlocked());
    assert!(ctrl.save_state().has_story_flag(FLAG_LIARS_BERG_CLEARED));
    assert!(ctrl.save_state().has_story_flag(FLAG_HAMMERLOCK_MET));
    assert!(ctrl.save_state().has_story_flag(FLAG_LIARS_BERG_POWER_ON));
    assert!(ctrl.save_state().has_story_flag(FLAG_BOOM_BEWM_DEFEATED));
    assert!(ctrl.save_state().has_story_flag(FLAG_FLYNT_ELEVATOR_ACTIVATED));
    assert!(ctrl.save_state().has_story_flag(FLAG_SOUTHERN_SHELF_EXIT_UNLOCKED));
    assert_eq!(
        ctrl.interactables().get_by_id(INTERACTABLE_LIARS_BERG_FUSE_BOX).unwrap().state,
        StoryInteractableState::Destroyed
    );
    assert_eq!(
        ctrl.interactables().get_by_id(INTERACTABLE_BIG_BERTHA_TURRET).unwrap().state,
        StoryInteractableState::Destroyed
    );
    assert_eq!(
        ctrl.interactables().get_by_id(INTERACTABLE_FLYNT_ELEVATOR_LEVER).unwrap().state,
        StoryInteractableState::Activated
    );
}
