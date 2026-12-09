//! Owner: lane I2 (`lane/i2-sanctuary-loot-vendors`). Synthetic unit tests for `ow_host::loot` (AGENTS.md rule 9:
//! invented fixtures only) plus an `#[ignore]` real-install Sanctuary test verifying actual Sanctuary loot
//! container discovery, opening, 3D pickup spawning, rarity beams, and collection.

use std::path::{Path, PathBuf};

use ow_assets::mesh::{MeshAsset, MeshLod, MeshSection, MeshVertex};
use ow_assets::movement::collide::{Brush, CollisionWorld};
use ow_assets::scene::{
    ActorPose, ComponentPose, ExportKey, HiddenFlags, MeshStatus, Placement, Pose, Scene, SceneAssets, SceneMesh,
};
use ow_core::ParityMode;
use ow_core::units::Rotator;
use ow_mission::vendors::MapView;

use super::*;
use crate::loadout::{GestaltParts, LoadoutSlot, WeaponFamily};
use crate::weapon::WeaponStats;

fn synthetic_box_mesh(min: [f32; 3], max: [f32; 3]) -> SceneMesh {
    let mut lod = MeshLod::default();
    for i in 0..8 {
        let mut v = MeshVertex::default();
        v.position = [
            if i & 1 == 0 { min[0] } else { max[0] },
            if i & 2 == 0 { min[1] } else { max[1] },
            if i & 4 == 0 { min[2] } else { max[2] },
        ];
        v.normal = [0.0, 0.0, 1.0];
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

fn synthetic_weapon(title: &str, rarity: &str, family: WeaponFamily) -> LoadoutSlot {
    let mut stats = WeaponStats::new(42.0, 0.16, Some(1.0), Some(6000.0));
    stats.clip_size = Some(16);
    stats.initial_clip = Some(16);
    LoadoutSlot::new(title, "Vladof", family, rarity, 8, stats, GestaltParts::default())
}

fn synthetic_scene() -> (Scene, ExportKey, ExportKey) {
    let mut scene = Scene::empty("Synth_P", SceneAssets::new("."));
    scene
        .meshes
        .insert("Prop_Loot.Meshes.WeaponChest_01".into(), synthetic_box_mesh([-40.0, -25.0, 0.0], [40.0, 25.0, 40.0]));
    scene
        .meshes
        .insert("Prop_Loot.Meshes.StorageLocker_01".into(), synthetic_box_mesh([-20.0, -20.0, 0.0], [20.0, 20.0, 96.0]));
    // Non-lootable exclusions: vending machine, Claptrap stash, Quick Change, vault symbol, door, switch.
    scene
        .meshes
        .insert("Prop_Shops.Meshes.VendingMachine_01".into(), synthetic_box_mesh([-30.0, -30.0, 0.0], [30.0, 30.0, 110.0]));
    scene
        .meshes
        .insert("Prop_Lootables_02.Textures.ClapStash".into(), synthetic_box_mesh([-20.0, -20.0, 0.0], [20.0, 20.0, 60.0]));
    scene
        .meshes
        .insert("Prop_CustomizationMachine.Meshes.CustomizationMachine".into(), synthetic_box_mesh([-30.0, -30.0, 0.0], [30.0, 30.0, 110.0]));
    scene
        .meshes
        .insert("Common_Meshes.BasePlane_256x128_Col".into(), synthetic_box_mesh([-30.0, -30.0, 0.0], [30.0, 30.0, 30.0]));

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

    let chest_key = ExportKey { level: 0, export: 1 };
    let locker_key = ExportKey { level: 0, export: 2 };
    scene.placements.insert(
        chest_key,
        Placement {
            path: "TheWorld.PersistentLevel.WillowInteractiveObject_1.StaticMeshComponent_0".into(),
            owner_class: "WillowGame.WillowInteractiveObject".into(),
            mesh: "Prop_Loot.Meshes.WeaponChest_01".into(),
            pose: make_pose([180.0, 0.0, 0.0]),
            hidden: HiddenFlags::default(),
            materials: Vec::new(),
        },
    );
    scene.placements.insert(
        locker_key,
        Placement {
            path: "TheWorld.PersistentLevel.WillowInteractiveObject_2.StaticMeshComponent_0".into(),
            owner_class: "WillowGame.WillowInteractiveObject".into(),
            mesh: "Prop_Loot.Meshes.StorageLocker_01".into(),
            pose: make_pose([500.0, 0.0, 0.0]),
            hidden: HiddenFlags::default(),
            materials: Vec::new(),
        },
    );
    for (exp, mesh) in [
        (3, "Prop_Shops.Meshes.VendingMachine_01"),
        (4, "Prop_Lootables_02.Textures.ClapStash"),
        (5, "Prop_CustomizationMachine.Meshes.CustomizationMachine"),
        (6, "Common_Meshes.BasePlane_256x128_Col"),
    ] {
        scene.placements.insert(
            ExportKey { level: 0, export: exp },
            Placement {
                path: format!("TheWorld.PersistentLevel.WillowInteractiveObject_{exp}.StaticMeshComponent_0"),
                owner_class: "WillowGame.WillowInteractiveObject".into(),
                mesh: mesh.into(),
                pose: make_pose([800.0, 0.0, 0.0]),
                hidden: HiddenFlags::default(),
                materials: Vec::new(),
            },
        );
    }

    (scene, chest_key, locker_key)
}

#[test]
fn synthetic_loot_discovers_filters_opens_spawns_beams_and_prioritizes_pickups() {
    let (scene, chest_key, locker_key) = synthetic_scene();
    let mut state = LootWorldState::from_scene(&scene).with_weapon_pool(vec![
        synthetic_weapon("Anarchist", "Rare", WeaponFamily::Pistol),
        synthetic_weapon("Plasma Caster", "Epic", WeaponFamily::Smg),
    ]);

    assert_eq!(
        state.container_count(),
        2,
        "only chest + locker discovered; vending/stash/customization/vault symbol excluded"
    );
    assert_eq!(state.containers()[0].placement_key, Some(chest_key));
    assert_eq!(state.containers()[0].display_name, "Weapon Chest");
    assert_eq!(state.containers()[1].placement_key, Some(locker_key));
    assert_eq!(state.containers()[1].display_name, "Locker");

    let empty_world = CollisionWorld::new(Vec::new());
    // Aim at weapon chest from 140 uu away.
    let (target, prompt) = state
        .update_aim(&empty_world, [40.0, 0.0, 50.0], Rotator::default())
        .expect("chest aimed");
    assert_eq!(target, LootAimTarget::Container(0));
    assert_eq!(prompt, "[E] Open Weapon Chest");

    // Out of range (> 350 uu) clears aim.
    assert!(
        state
            .update_aim(&empty_world, [-350.0, 0.0, 50.0], Rotator::default())
            .is_none()
    );

    // Re-aim and open weapon chest -> spawns weapon + ammo/cash pickups with rarity beams!
    state.update_aim(&empty_world, [40.0, 0.0, 50.0], Rotator::default());
    let opened = state.open_aimed_container().expect("opened chest");
    assert_eq!(opened.audio_cue, WorldAudioCue::ChestOpen);
    assert!((1..=3).contains(&opened.spawned_pickup_ids.len()));
    assert!(
        state
            .pickups()
            .iter()
            .any(|p| matches!(p.kind, LootPickupKind::Weapon { .. })),
        "weapon chest must spawn a rolled weapon"
    );
    let beams = state.loot_beams();
    assert_eq!(beams.len(), opened.spawned_pickup_ids.len());
    assert!(beams.iter().all(LootBeamVisual::is_valid));

    // Step opening animation -> emits GPU placement transform update and finishes Open.
    let mut moved = false;
    for _ in 0..40 {
        let updates = state.step(1.0 / 60.0);
        if updates.iter().any(|u| u.key == chest_key) {
            moved = true;
        }
    }
    assert!(moved, "dynamic placed chest must emit GPU transform updates while opening");
    assert_eq!(state.containers()[0].phase, ContainerPhase::Open);

    // Spawn a pickup right in front of the closed locker -> pickup MUST take aim priority over closed locker!
    let pickup_id = state.spawn_pickup(
        [450.0, 0.0, 10.0],
        LootPickupKind::Cash { amount: 30 },
        None,
    );
    let (aim_t, aim_p) = state
        .update_aim(&empty_world, [350.0, 0.0, 40.0], Rotator::default())
        .expect("aim target");
    assert_eq!(aim_t, LootAimTarget::Pickup(pickup_id));
    assert_eq!(aim_p, "[E] Pick up $30 Cash");

    let collected = state.collect_aimed_pickup().expect("collected cash");
    assert_eq!(collected.audio_cue, WorldAudioCue::PickupCash);
    assert_eq!(collected.kind, LootPickupKind::Cash { amount: 30 });
    assert_eq!(state.loot_beams().len(), opened.spawned_pickup_ids.len());

    // Now the closed locker behind it is targetable!
    let (next_t, next_p) = state
        .update_aim(&empty_world, [350.0, 0.0, 40.0], Rotator::default())
        .expect("locker aimed after pickup collected");
    assert_eq!(next_t, LootAimTarget::Container(1));
    assert_eq!(next_p, "[E] Open Locker");
}

#[test]
fn wall_occludes_loot_container_and_pickup_aim() {
    let (scene, _, _) = synthetic_scene();
    let mut state = LootWorldState::from_scene(&scene);
    state.spawn_pickup([160.0, 0.0, 10.0], LootPickupKind::Health { amount: 25.0 }, None);

    // Solid wall between eye (x=40) and chest/pickup (x=160..180).
    let wall = Brush::from_hull(
        &[
            [100.0, -200.0, 0.0],
            [110.0, -200.0, 0.0],
            [110.0, 200.0, 0.0],
            [100.0, 200.0, 0.0],
            [100.0, -200.0, 200.0],
            [110.0, -200.0, 200.0],
            [110.0, 200.0, 200.0],
            [100.0, 200.0, 200.0],
        ],
        &[],
        99,
    )
    .expect("wall brush");
    let world = CollisionWorld::new(vec![wall]);
    assert!(
        state
            .update_aim(&world, [40.0, 0.0, 40.0], Rotator::default())
            .is_none(),
        "wall must occlude both ground pickups and loot containers"
    );
}

#[test]
fn spawn_dropped_weapon_projects_to_floor_and_clamps_before_wall() {
    let floor = Brush::from_hull(
        &[
            [-400.0, -400.0, -20.0],
            [400.0, -400.0, -20.0],
            [400.0, 400.0, -20.0],
            [-400.0, 400.0, -20.0],
            [-400.0, -400.0, 0.0],
            [400.0, -400.0, 0.0],
            [400.0, 400.0, 0.0],
            [-400.0, 400.0, 0.0],
        ],
        &[],
        1,
    )
    .expect("floor brush");
    let wall = Brush::from_hull(
        &[
            [60.0, -200.0, 0.0],
            [70.0, -200.0, 0.0],
            [70.0, 200.0, 0.0],
            [60.0, 200.0, 0.0],
            [60.0, -200.0, 200.0],
            [70.0, -200.0, 200.0],
            [70.0, 200.0, 200.0],
            [60.0, 200.0, 200.0],
        ],
        &[],
        2,
    )
    .expect("wall brush");

    let open_floor = CollisionWorld::new(vec![floor.clone()]);
    let mut state = LootWorldState::empty();
    let pid = state.spawn_dropped_weapon(
        synthetic_weapon("Dropped Pistol", "Rare", WeaponFamily::Pistol),
        [0.0, 0.0, 70.0],
        [1.0, 0.0, 0.0],
        &open_floor,
    );
    let dropped = state.pickups().iter().find(|p| p.id == pid).expect("dropped pickup");
    assert!((dropped.position[0] - 95.0).abs() < 1.0, "expected ~95 uu ahead, got {:?}", dropped.position);
    assert!((dropped.position[2] - 6.0).abs() < 1.0, "expected floor z+6, got {:?}", dropped.position);
    assert_eq!(state.loot_beams().len(), 1);
    assert_eq!(state.loot_beams()[0].rarity_label, "Rare");

    // Wall at x=60 must clamp the drop point before the wall (~44 uu).
    let walled = CollisionWorld::new(vec![floor, wall]);
    let pid2 = state.spawn_dropped_weapon(
        synthetic_weapon("Walled Gun", "Epic", WeaponFamily::Smg),
        [0.0, 0.0, 70.0],
        [1.0, 0.0, 0.0],
        &walled,
    );
    let dropped2 = state.pickups().iter().find(|p| p.id == pid2).expect("walled pickup");
    assert!(
        dropped2.position[0] < 60.0 && dropped2.position[0] >= 20.0,
        "drop must clamp cleanly before wall at x=60, got {:?}",
        dropped2.position
    );

    // Very close wall at x=12 (< margin 16 uu) must clamp to x=0 rather than pushing through the wall!
    let close_wall = Brush::from_hull(
        &[
            [12.0, -200.0, 0.0],
            [22.0, -200.0, 0.0],
            [22.0, 200.0, 0.0],
            [12.0, 200.0, 0.0],
            [12.0, -200.0, 200.0],
            [22.0, -200.0, 200.0],
            [22.0, 200.0, 200.0],
            [12.0, 200.0, 200.0],
        ],
        &[],
        3,
    )
    .expect("close wall brush");
    let close_walled = CollisionWorld::new(vec![close_wall]);
    let pid3 = state.spawn_dropped_weapon(
        synthetic_weapon("Close Wall Gun", "Rare", WeaponFamily::Pistol),
        [0.0, 0.0, 70.0],
        [1.0, 0.0, 0.0],
        &close_walled,
    );
    let dropped3 = state.pickups().iter().find(|p| p.id == pid3).expect("close-wall pickup");
    assert!(
        dropped3.position[0] >= 0.0 && dropped3.position[0] < 12.0,
        "drop must never clip through a very close wall at x=12, got {:?}",
        dropped3.position
    );
}

#[test]
#[ignore = "reads the installed game (OW_BL2_ROOT or default Steam path)"]
fn sanctuary_real_install_loot_containers_discover_open_and_spawn_beams() {
    let root = std::env::var_os("OW_BL2_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
        });
    let install = crate::find_install(Path::new(&root)).expect("Borderlands 2 install");
    let loaded = ow_assets::movement::sanctuary::load(&install.cooked, "Sanctuary_P")
        .expect("load Sanctuary_P");

    let level_names: Vec<&str> = loaded.scene.levels.iter().map(|l| l.name.as_str()).collect();
    let census = build_scoped_map_census(&install.cooked, &level_names);
    let map_view = MapView::open_for_mode(&census, &install.root, "Sanctuary_P", ParityMode::Off)
        .expect("MapView Sanctuary_P");
    let weapon_pool = crate::loadout::roll_weapon_pool(
        &install.cooked,
        DEFAULT_LOOT_SEED,
        crate::loadout::DEFAULT_LOADOUT_LEVEL,
        8,
        &[],
    );
    assert!(!weapon_pool.is_empty(), "expected rolled BL2 weapons from Startup.upk");

    let mut state = LootWorldState::from_scene_and_map(&loaded.scene, Some(&loaded.collision), &map_view)
        .with_weapon_pool(weapon_pool);

    let mut by_kind: std::collections::BTreeMap<ContainerKind, usize> = std::collections::BTreeMap::new();
    for c in state.containers() {
        *by_kind.entry(c.kind).or_insert(0) += 1;
    }
    println!(
        "Sanctuary_P loot containers discovered: {} total (from {} levels)",
        state.container_count(),
        map_view.levels.len()
    );
    for (kind, count) in &by_kind {
        println!("  {:3}x {}", count, kind.display_name());
    }
    assert!(
        state.container_count() >= 90,
        "expected ~96 Sanctuary treasure containers, got {}",
        state.container_count()
    );
    assert!(by_kind.contains_key(&ContainerKind::GoldenChest));
    assert!(by_kind.contains_key(&ContainerKind::WeaponChest));
    assert!(by_kind.contains_key(&ContainerKind::AmmoCrate));
    assert!(by_kind.contains_key(&ContainerKind::Locker));
    assert!(by_kind.contains_key(&ContainerKind::Safe));
    assert!(by_kind.contains_key(&ContainerKind::CardboardBox));

    // Open one Golden Chest, one Weapon Chest, one Ammo Crate, and one Locker -> verify drops + beams + collection!
    for target_kind in [
        ContainerKind::GoldenChest,
        ContainerKind::WeaponChest,
        ContainerKind::AmmoCrate,
        ContainerKind::Locker,
    ] {
        let idx = state
            .containers()
            .iter()
            .position(|c| c.kind == target_kind)
            .expect("target container kind present");
        let opened = state.open_container(idx).expect("open container");
        println!(
            "  Opened {} ({}): spawned {} pickup(s)",
            opened.container_name,
            state.containers()[idx].id,
            opened.spawned_pickup_ids.len()
        );
        for &pid in &opened.spawned_pickup_ids {
            let p = state.pickups().iter().find(|p| p.id == pid).expect("pickup exists");
            let beam = p.beam_visual();
            assert!(beam.is_valid());
            println!(
                "    -> {} [beam={} h={} rgb={:?}]",
                p.kind.display_label(),
                beam.rarity_label,
                beam.height,
                beam.color_rgb
            );
        }
    }
    assert!(!state.loot_beams().is_empty());
    let first_id = state.pickups()[0].id;
    let picked = state.collect_pickup(first_id).expect("collect pickup");
    println!("  Collected first pickup: {} ({:?})", picked.label, picked.audio_cue);
}
