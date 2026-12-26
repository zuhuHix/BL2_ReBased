//! Owner: lane I1 (`lane/i1-sanctuary-doors`). Unit tests on synthetic doors plus an `#[ignore]` real-install
//! Sanctuary test verifying actual Sanctuary door discovery and animation.

use std::path::Path;

use ow_assets::movement::collide::{Brush, CollisionWorld, Shape};
use ow_assets::movement::level::LevelCollision;
use ow_assets::scene::{ActorPose, ComponentPose, ExportKey, HiddenFlags, Placement, Pose, Scene, SceneAssets, SceneMesh, MeshStatus};
use ow_assets::mesh::{MeshAsset, MeshLod, MeshSection, MeshVertex};
use ow_core::DetMap;
use ow_core::units::Rotator;

use super::*;

fn synthetic_door_mesh(min: [f32; 3], max: [f32; 3]) -> SceneMesh {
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

fn synthetic_scene_and_collision() -> (Scene, LevelCollision, ExportKey, ExportKey) {
    let mut scene = Scene::empty("Test_P", SceneAssets::new("."));
    scene.meshes.insert("Prop_Doors.Meshes.MetalDoor_01".into(), synthetic_door_mesh([0.0, 0.0, 0.0], [16.0, 100.0, 200.0]));
    scene.meshes.insert("Prop_Doors.Meshes.GarageShutter_01".into(), synthetic_door_mesh([-10.0, -100.0, 0.0], [10.0, 100.0, 220.0]));
    scene.meshes.insert("Prop_Sky.Meshes.WindmillBlade_01".into(), synthetic_door_mesh([-5.0, -200.0, -200.0], [5.0, 200.0, 200.0]));

    let hinged_key = ExportKey { level: 0, export: 10 };
    let shutter_key = ExportKey { level: 0, export: 11 };
    let fan_key = ExportKey { level: 0, export: 12 };

    let make_pose = |loc: [f32; 3]| Pose::Attached {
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
    };

    scene.placements.insert(
        hinged_key,
        Placement {
            path: "TheWorld.PersistentLevel.InterpActor_1.StaticMeshComponent_0".into(),
            owner_class: "Engine.InterpActor".into(),
            mesh: "Prop_Doors.Meshes.MetalDoor_01".into(),
            pose: make_pose([200.0, -50.0, 0.0]),
            hidden: HiddenFlags::default(),
            materials: Vec::new(),
        },
    );
    scene.placements.insert(
        shutter_key,
        Placement {
            path: "TheWorld.PersistentLevel.InterpActor_2.StaticMeshComponent_0".into(),
            owner_class: "Engine.InterpActor".into(),
            mesh: "Prop_Doors.Meshes.GarageShutter_01".into(),
            pose: make_pose([500.0, 0.0, 0.0]),
            hidden: HiddenFlags::default(),
            materials: Vec::new(),
        },
    );
    scene.placements.insert(
        fan_key,
        Placement {
            path: "TheWorld.PersistentLevel.InterpActor_3.StaticMeshComponent_0".into(),
            owner_class: "Engine.InterpActor".into(),
            mesh: "Prop_Sky.Meshes.WindmillBlade_01".into(),
            pose: make_pose([800.0, 0.0, 300.0]),
            hidden: HiddenFlags::default(),
            materials: Vec::new(),
        },
    );

    let door_brush = Brush::from_hull(
        &[
            [200.0, -50.0, 0.0],
            [216.0, -50.0, 0.0],
            [200.0, 50.0, 0.0],
            [216.0, 50.0, 0.0],
            [200.0, -50.0, 200.0],
            [216.0, -50.0, 200.0],
            [200.0, 50.0, 200.0],
            [216.0, 50.0, 200.0],
        ],
        &[],
        0,
    )
    .unwrap();
    let mut placement_sources = DetMap::new();
    placement_sources.insert(hinged_key, 0);
    placement_sources.insert(shutter_key, 1);

    let collision = LevelCollision::from_world(CollisionWorld::new(vec![door_brush]), placement_sources);
    (scene, collision, hinged_key, shutter_key)
}

#[test]
fn synthetic_doors_discover_aim_toggle_animate_and_respect_player_overlap() {
    let (scene, collision, hinged_key, shutter_key) = synthetic_scene_and_collision();
    let mut state = DoorsState::from_scene(&scene, &collision);
    assert_eq!(state.len(), 2, "windmill excluded, hinged + shutter discovered");
    assert_eq!(state.doors()[0].key, hinged_key);
    assert_eq!(state.doors()[0].collision_source, Some(0));
    assert!(matches!(state.doors()[0].motion, DoorMotion::Hinged { .. }));
    assert_eq!(state.doors()[1].key, shutter_key);
    assert!(matches!(state.doors()[1].motion, DoorMotion::Slide { .. }));

    // Aim at the hinged door from 150 uu away along +X.
    let prompt = state.update_aim(&collision.world, [50.0, 0.0, 100.0], Rotator::default());
    assert_eq!(prompt.as_deref(), Some("[E] Open Door"));

    // Out of range (450 uu away) clears the prompt.
    assert_eq!(state.update_aim(&collision.world, [-250.0, 0.0, 100.0], Rotator::default()), None);

    // Re-aim and press E.
    assert_eq!(
        state.update_aim(&collision.world, [50.0, 0.0, 100.0], Rotator::default()).as_deref(),
        Some("[E] Open Door")
    );
    assert_eq!(state.toggle_aimed(), Some(DoorAudioCue::Open));
    assert_eq!(state.active_prompt(), Some("[E] Close Door"));

    let player_shape = Shape::Cylinder {
        radius: 42.0,
        half_height: 80.0,
    };
    let rest_mat = state.doors()[0].world_matrix_at(0.0);

    // Step to halfway open (0.45 s > 0.35 * 0.85 s): collision disables and transform moves.
    let mut last_update = None;
    for _ in 0..30 {
        let updates = state.step(1.0 / 60.0, [50.0, 0.0, 80.0], &player_shape);
        if let Some(u) = updates.into_iter().find(|u| u.key == hinged_key) {
            last_update = Some(u);
        }
    }
    let mid = last_update.expect("door emitted updates while opening");
    assert!(!mid.collision_enabled, "collision must disable once progress >= 0.35");
    assert_ne!(mid.world_matrix, rest_mat, "door transform must animate");

    // Finish opening.
    for _ in 0..40 {
        state.step(1.0 / 60.0, [50.0, 0.0, 80.0], &player_shape);
    }
    assert_eq!(state.doors()[0].phase, DoorPhase::Open);

    // Toggle close while player is standing right inside the doorway (x = 208, y = 0).
    assert_eq!(state.toggle_index(0), Some(DoorAudioCue::Close));
    for _ in 0..60 {
        state.step(1.0 / 60.0, [208.0, 0.0, 80.0], &player_shape);
    }
    assert_eq!(state.doors()[0].phase, DoorPhase::Closed);
    assert!(
        !state.doors()[0].collision_enabled,
        "collision must NOT re-enable while player overlaps the closed doorway"
    );

    // Once player steps clear of the doorway, collision re-enables cleanly.
    let clear_updates = state.step(1.0 / 60.0, [50.0, 0.0, 80.0], &player_shape);
    assert!(
        clear_updates
            .iter()
            .any(|u| u.key == hinged_key && u.collision_enabled),
        "collision must re-enable once player steps out of doorway"
    );
    assert!(state.doors()[0].collision_enabled);
}

#[test]
fn wall_occlusion_inside_pad_direction_and_malformed_door_guards() {
    let (scene, mut collision, _hinged_key, _shutter_key) = synthetic_scene_and_collision();
    // Place an opaque wall brush (source = 99) at x = 120..130 between eye (50, 0, 100) and hinged door (x = 200).
    let wall = ow_assets::movement::collide::Brush::from_hull(
        &[
            [120.0, -200.0, 0.0],
            [130.0, -200.0, 0.0],
            [130.0, 200.0, 0.0],
            [120.0, 200.0, 0.0],
            [120.0, -200.0, 300.0],
            [130.0, -200.0, 300.0],
            [130.0, 200.0, 300.0],
            [120.0, 200.0, 300.0],
        ],
        &[
            [0, 2, 1],
            [0, 3, 2],
            [4, 5, 6],
            [4, 6, 7],
            [0, 1, 5],
            [0, 5, 4],
            [2, 3, 7],
            [2, 7, 6],
            [0, 4, 7],
            [0, 7, 3],
            [1, 2, 6],
            [1, 6, 5],
        ],
        99,
    )
    .expect("wall brush");
    let mut brushes = collision.world.brushes().to_vec();
    brushes.push(wall);
    collision.world = ow_assets::movement::collide::CollisionWorld::new(brushes);

    let mut state = DoorsState::from_scene(&scene, &collision);
    // Wall blocks aim through it.
    assert_eq!(
        state.update_aim(&collision.world, [50.0, 0.0, 100.0], Rotator::default()),
        None,
        "wall between player and door must occlude door aim"
    );
    // Standing inside the door's padded AABB while facing away (-X, yaw = 32768) must NOT select the door.
    assert_eq!(
        state.update_aim(&collision.world, [196.0, 0.0, 100.0], Rotator::new(0, 32768, 0)),
        None,
        "facing away while inside AABB pad must not steal aim"
    );
    // Non-finite smoothstep and pivot stay finite.
    assert_eq!(smoothstep(f32::NAN), 0.0);
    assert_eq!(smoothstep(f32::INFINITY), 0.0);
}

#[test]
#[ignore = "reads the installed game (OW_BL2_ROOT or default Steam path)"]
fn sanctuary_real_install_doors_discover_and_animate() {
    let root = std::env::var_os("OW_BL2_ROOT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
        });
    let install = crate::find_install(Path::new(&root)).expect("Borderlands 2 install");
    let loaded = ow_assets::movement::sanctuary::load(&install.cooked, "Sanctuary_P")
        .expect("load Sanctuary_P");

    let interp_total = loaded
        .scene
        .placements
        .values()
        .filter(|p| p.owner_class == "Engine.InterpActor")
        .count();
    let mut state = DoorsState::from_scene(&loaded.scene, &loaded.collision);
    println!(
        "Sanctuary_P summary: {interp_total} InterpActor placements, {} interactive doors discovered",
        state.len()
    );
    for (i, d) in state.doors().iter().enumerate() {
        println!(
            "  DOOR[{i}]: name={:?} col={:?} motion={:?}",
            d.display_name, d.collision_source, d.motion
        );
    }
    assert!(
        !state.is_empty(),
        "expected at least one interactive door discovered in Sanctuary_P"
    );

    // Animate every discovered door open and closed cleanly and verify finite transforms.
    let player_shape = Shape::Cylinder {
        radius: 42.0,
        half_height: 80.0,
    };
    let far_player = [1_000_000.0, 1_000_000.0, 1_000_000.0];
    let rest_mats: Vec<[[f32; 4]; 4]> = state.doors().iter().map(|d| d.current_world_matrix()).collect();
    for i in 0..state.len() {
        assert_eq!(state.toggle_index(i), Some(DoorAudioCue::Open));
    }
    for _ in 0..60 {
        let updates = state.step(1.0 / 60.0, far_player, &player_shape);
        for u in &updates {
            assert!(
                u.world_matrix.iter().flatten().all(|v| v.is_finite()),
                "non-finite door matrix for {:?}",
                u.key
            );
        }
    }
    for (i, d) in state.doors().iter().enumerate() {
        assert_eq!(d.phase, DoorPhase::Open, "door {i} ({}) failed to finish opening", d.mesh);
        assert!(!d.collision_enabled, "door {i} collision should be disabled when open");
        assert_ne!(
            d.current_world_matrix(),
            rest_mats[i],
            "door {i} ({}) transform must change when opened",
            d.mesh
        );
    }
    for i in 0..state.len() {
        assert_eq!(state.toggle_index(i), Some(DoorAudioCue::Close));
    }
    for _ in 0..60 {
        state.step(1.0 / 60.0, far_player, &player_shape);
    }
    for (i, d) in state.doors().iter().enumerate() {
        assert_eq!(d.phase, DoorPhase::Closed, "door {i} ({}) failed to finish closing", d.mesh);
        assert!(d.collision_enabled, "door {i} collision should be re-enabled when closed");
    }
}

#[test]
fn attached_door_window_moves_and_toggles_collision_with_parent_door() {
    let (mut scene, _base_collision, hinged_key, _) = synthetic_scene_and_collision();
    scene.meshes.insert(
        "Prop_Glass.Meshes.PortholeGlass_01".into(),
        synthetic_door_mesh([-12.0, -18.0, -18.0], [12.0, 18.0, 18.0]),
    );
    scene.meshes.insert(
        "Prop_Walls.Meshes.DoorFrame_01".into(),
        synthetic_door_mesh([-8.0, -60.0, 0.0], [24.0, 60.0, 210.0]),
    );

    let porthole_key = ExportKey { level: 0, export: 20 };
    let frame_key = ExportKey { level: 0, export: 21 };

    let make_pose = |loc: [f32; 3]| Pose::Attached {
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
    };

    // Porthole glass inset inside the hinged door (door world AABB is [200..216, -50..50, 0..200]).
    scene.placements.insert(
        porthole_key,
        Placement {
            path: "TheWorld.PersistentLevel.StaticMeshActor_9.StaticMeshComponent_0".into(),
            owner_class: "Engine.StaticMeshActor".into(),
            mesh: "Prop_Glass.Meshes.PortholeGlass_01".into(),
            pose: make_pose([208.0, 0.0, 130.0]),
            hidden: HiddenFlags::default(),
            materials: Vec::new(),
        },
    );
    // Structural frame surrounding the doorway must NEVER attach to the door.
    scene.placements.insert(
        frame_key,
        Placement {
            path: "TheWorld.PersistentLevel.StaticMeshActor_10.StaticMeshComponent_0".into(),
            owner_class: "Engine.StaticMeshActor".into(),
            mesh: "Prop_Walls.Meshes.DoorFrame_01".into(),
            pose: make_pose([200.0, 0.0, 0.0]),
            hidden: HiddenFlags::default(),
            materials: Vec::new(),
        },
    );

    let door_brush = Brush::from_hull(
        &[
            [200.0, -50.0, 0.0],
            [216.0, -50.0, 0.0],
            [200.0, 50.0, 0.0],
            [216.0, 50.0, 0.0],
            [200.0, -50.0, 200.0],
            [216.0, -50.0, 200.0],
            [200.0, 50.0, 200.0],
            [216.0, 50.0, 200.0],
        ],
        &[],
        10,
    )
    .unwrap();
    let porthole_brush = Brush::from_hull(
        &[
            [196.0, -18.0, 112.0],
            [220.0, -18.0, 112.0],
            [196.0, 18.0, 112.0],
            [220.0, 18.0, 112.0],
            [196.0, -18.0, 148.0],
            [220.0, -18.0, 148.0],
            [196.0, 18.0, 148.0],
            [220.0, 18.0, 148.0],
        ],
        &[],
        20,
    )
    .unwrap();

    let mut map = DetMap::new();
    map.insert(hinged_key, 10);
    map.insert(porthole_key, 20);
    let collision = LevelCollision::from_world(CollisionWorld::new(vec![door_brush, porthole_brush]), map);

    let att_keys = door_attachment_keys(&scene);
    assert!(att_keys.contains(&porthole_key), "porthole glass must be marked dynamic for GPU updates");
    assert!(!att_keys.contains(&frame_key), "door frame must not attach");

    let mut state = DoorsState::from_scene(&scene, &collision);
    let door_idx = state
        .doors()
        .iter()
        .position(|d| d.key == hinged_key)
        .expect("hinged door discovered");
    assert_eq!(state.doors()[door_idx].attachments.len(), 1);
    assert_eq!(state.doors()[door_idx].attachments[0].key, porthole_key);
    assert_eq!(state.doors()[door_idx].attachments[0].collision_source, Some(20));

    // Aiming directly at the porthole glass does not occlude its parent door.
    let prompt = state.update_aim(&collision.world, [100.0, 0.0, 130.0], Rotator::default());
    assert_eq!(prompt.as_deref(), Some("[E] Open Door"));

    // Open the door and step to completion: the porthole moves in lockstep and disables collision.
    let att_rest_mat = world_affine(&scene.placements.get(&porthole_key).unwrap().pose)
        .unwrap()
        .to_engine()
        .cols;
    assert_eq!(state.toggle_index(door_idx), Some(DoorAudioCue::Open));
    let player_shape = Shape::Cylinder {
        radius: 42.0,
        half_height: 80.0,
    };
    let mut last_att_update = None;
    for _ in 0..60 {
        let updates = state.step(1.0 / 60.0, [50.0, 0.0, 80.0], &player_shape);
        if let Some(u) = updates.into_iter().find(|u| u.key == porthole_key) {
            last_att_update = Some(u);
        }
    }
    let open_att = last_att_update.expect("porthole must emit transform updates when parent door opens");
    assert_ne!(open_att.world_matrix, att_rest_mat, "porthole transform must swing with the door");
    assert_eq!(open_att.collision_source, Some(20));
    assert!(!open_att.collision_enabled, "porthole collision must disable when door opens");

    // Closing the door swings the porthole back to rest and re-enables its collision.
    assert_eq!(state.toggle_index(door_idx), Some(DoorAudioCue::Close));
    let mut closed_att_update = None;
    for _ in 0..60 {
        let updates = state.step(1.0 / 60.0, [50.0, 0.0, 80.0], &player_shape);
        if let Some(u) = updates.into_iter().find(|u| u.key == porthole_key) {
            closed_att_update = Some(u);
        }
    }
    let closed_att = closed_att_update.expect("porthole must emit updates when closing");
    assert!(closed_att.collision_enabled, "porthole collision must re-enable when door closes");
    for col in 0..4 {
        for row in 0..4 {
            assert!(
                (closed_att.world_matrix[col][row] - att_rest_mat[col][row]).abs() < 1e-3,
                "porthole did not return to rest matrix at [{col}][{row}]"
            );
        }
    }
}

#[test]
#[ignore = "requires local Borderlands 2 installation (Glacial_P.upk)"]
fn glacial_p_door_attachments_real_install() {
    let cooked = Path::new(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole");
    if !cooked.is_dir() {
        return;
    }
    let loaded = ow_assets::movement::sanctuary::load(cooked, "Glacial_P")
        .expect("load Glacial_P");
    let state = DoorsState::from_scene(&loaded.scene, &loaded.collision);
    println!("Glacial_P: {} doors discovered", state.len());
    for (i, d) in state.doors().iter().enumerate() {
        println!(
            "  DOOR[{i}]: mesh={} path={} col={:?} attachments={}",
            d.mesh,
            d.path,
            d.collision_source,
            d.attachments.len()
        );
        for att in &d.attachments {
            let p = loaded.scene.placements.get(&att.key);
            println!(
                "    ATT: key={:?} owner={} mesh={} col={:?}",
                att.key,
                p.map(|x| x.owner_class.as_str()).unwrap_or("?"),
                p.map(|x| x.mesh.as_str()).unwrap_or("?"),
                att.collision_source
            );
        }
    }
    assert!(!state.is_empty());
}

#[test]
fn toggle_by_tag_ignores_locks_and_affine_sanitizes_non_finite_eased() {
    let locked_door = Door::synthetic_sliding(
        ExportKey {
            level: 0,
            export: 77,
        },
        "Test.TheWorld:PersistentLevel.InterpActor_LockedLever",
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 292.0],
        1.0,
        DoorLockState::LockedByStory {
            reason: "Lever override".to_string(),
        },
        Some("repeatable_lift".to_string()),
        Some(77),
    );
    let mut state = DoorsState::from_doors(vec![locked_door]);
    assert_eq!(state.toggle_by_tag("repeatable_lift"), vec![DoorAudioCue::Open]);
    assert!(matches!(state.doors()[0].phase, DoorPhase::Opening(_)));
    assert!(state.doors()[0].is_locked());
    assert_eq!(state.toggle_by_tag("repeatable_lift"), vec![DoorAudioCue::Close]);
    assert!(matches!(state.doors()[0].phase, DoorPhase::Closing(_)));
    assert!(state.doors()[0].affine_at(f32::NAN).is_finite());
    assert!(state.doors()[0].affine_at(f32::INFINITY).is_finite());
    assert!(state.doors()[0].affine_at_with_bounce(f32::NAN, 0.5).is_finite());
}
