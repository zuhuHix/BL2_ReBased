//! Owner: lane H-PAWNS. Synthetic tests (invented values, AGENTS.md rule 9); a drawn test of the depth test inside
//! the scene pass (needs a GPU adapter, `#[ignore]`d as `crate::render::tests` are); and the installed-game check of
//! the bullymong and Maya's body (needs the install and UModel exports under `local/`).

use std::fmt::Write as _;
use std::path::PathBuf;

use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkeletalMesh, SkinSection, SkinVertex};
use ow_core::units::Rotator;
use ow_core::{OrderedMap, ParityMode};

use super::*;
use crate::anim::gpu::tests::{GPU_TOLERANCE, headless};
use crate::anim::skin::skin;
use crate::anim::tree::{Child, Node};
use crate::draw::{Batch, BatchKey, DrawPlan, Instance, MeshData, SectionRange, Vertex};
use crate::render::SceneRenderer;

#[test]
fn kinds_are_found_by_name() {
    assert_eq!(
        kind("Bullymong").map(|k| k.archetype),
        Some("GD_PrimalBeastAdult.Character.Pawn_PrimalBeastAdult")
    );
    assert_eq!(
        kind("maya").map(|k| k.archetype),
        Some("GD_Siren_Streaming.Pawn_Siren")
    );
    assert!(kind("skag").is_none());
}

#[test]
fn the_pawn_yaw_is_rounded_to_rotator_units() {
    let p = actor_placement([1.0, 2.0, 3.0], 90.0).unwrap();
    assert_eq!(
        (p.location, p.rotation),
        ([1.0, 2.0, 3.0], Rotator::new(0, 16384, 0))
    );
    assert_eq!(
        actor_placement([0.0; 3], 225.0).unwrap().rotation.yaw,
        40960
    );
    assert_eq!(
        actor_placement([0.0; 3], -90.0).unwrap().rotation.yaw,
        49152
    );
    assert_eq!(actor_placement([0.0; 3], 0.01).unwrap().rotation.yaw, 2);
    assert!(actor_placement([f32::NAN, 0.0, 0.0], 0.0).is_none());
    assert!(actor_placement([0.0; 3], f64::INFINITY).is_none());
}

#[test]
fn the_census_counts_not_yet_classes() {
    let node = |path: &str, class: &str, kind: Kind, children: &[(&str, Option<i32>)]| {
        Node::new(
            path,
            class,
            kind,
            children.iter().map(|(n, c)| Child::new(*n, *c)).collect(),
        )
    };
    let nodes: OrderedMap<i32, Node> = [
        (
            1,
            node("T", "Engine.AnimTree", Kind::Root, &[("Child", Some(2))]),
        ),
        (
            2,
            node(
                "T.A",
                "Test.Unread",
                Kind::NotYet { reason: "x" },
                &[("In", Some(3))],
            ),
        ),
        (
            3,
            node(
                "T.B",
                "Test.Unread",
                Kind::NotYet { reason: "x" },
                &[("In", Some(4))],
            ),
        ),
        (
            4,
            node("T.C", "Test.Other", Kind::NotYet { reason: "y" }, &[]),
        ),
    ]
    .into_iter()
    .collect();
    let c = census(&TreeDef::new("T", 1, nodes));
    assert_eq!((c.nodes, c.evaluated), (4, 1));
    assert_eq!(c.not_yet.get("Test.Unread"), Some(&2));
    assert_eq!(c.not_yet.get("Test.Other"), Some(&1));
}

/// A 40 x 40 uu quad in its local YZ plane on one bone, facing -X (towards a camera at the origin looking +X).
fn quad() -> SkeletalMesh {
    let bones = vec![Bone::new(
        "Root",
        None,
        BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0; 3]),
    )];
    let v = |p: [f32; 3], i: usize| SkinVertex::new(p, [0.0, 0.0], i, vec![Influence::new(0, 1.0)]);
    SkeletalMesh::new(
        bones,
        vec![
            v([0.0, -20.0, -20.0], 0),
            v([0.0, 20.0, -20.0], 1),
            v([0.0, 20.0, 20.0], 2),
            v([0.0, -20.0, 20.0], 3),
        ],
        vec![0, 1, 2, 0, 2, 3],
        vec![SkinSection::new(0, 0, 2)],
        vec!["M".into()],
    )
}

/// A scene of one grey wall at x = 200, 200 x 200 uu around the view axis, as `crate::render::tests` places its
/// probe.
fn wall() -> DrawPlan {
    let normal = [-1.0, 0.0, 0.0];
    let vertices = [
        [0.0, -100.0, -100.0],
        [0.0, 100.0, -100.0],
        [0.0, 100.0, 100.0],
        [0.0, -100.0, 100.0],
    ]
    .map(|position| Vertex {
        position,
        normal,
        uv: [0.0, 0.0],
        lightmap_uv: [0.0, 0.0],
    })
    .to_vec();
    let affine = Placement::new([200.0, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
        .affine()
        .unwrap();
    DrawPlan {
        meshes: vec![MeshData {
            path: "Meshes.Wall".into(),
            vertices,
            indices: vec![0, 1, 2, 0, 2, 3],
            sections: vec![SectionRange {
                first_index: 0,
                index_count: 6,
            }],
            lightmap_uvs: false,
        }],
        slots: Vec::new(),
        lightings: Vec::new(),
        batches: vec![Batch {
            key: BatchKey {
                mesh: 0,
                section: 0,
                material: None,
                lighting: None,
                two_sided: true,
                mirrored: false,
            },
            instances: vec![Instance::new(&affine)],
            bounds: None,
        }],
        dynamic_placements: ow_core::DetMap::new(),
        stats: Default::default(),
    }
}

#[test]
#[ignore = "needs a GPU adapter or the software fallback"]
fn pawns_are_depth_tested_inside_the_scene_pass() {
    // The quad drawn inside the scene pass, in front of the wall (x = 100) and behind it (x = 300). In front its
    // colour shows at the centre; behind, the wall's grey does, because the quad is tested against the scene's depth.
    let Some((device, queue, errors)) = headless() else {
        panic!("no adapter, not even the software fallback");
    };
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let lighting = Lighting::viewer();
    let mut none =
        |_: &str| -> Result<ow_assets::texture::TextureAsset, String> { Err("no texture".into()) };
    let mut scene =
        SceneRenderer::new(&device, &queue, format, &wall(), lighting, &mut none).unwrap();
    let mesh = quad();
    let skeleton = Skeleton::new(&mesh).unwrap();
    let mut gpu = SkinnedMesh::new(&device, scene.scene_color_format(), &mesh, &bind_normals(&mesh)).unwrap();
    gpu.set_color([0.9, 0.1, 0.1]);
    let palette: Vec<Mat4> = skin_matrices(&skeleton, &skeleton.bind_pose())
        .iter()
        .map(Affine::to_engine)
        .collect();
    let camera = crate::camera::FlyCamera::at([0.0; 3], Rotator::default());
    let vp = camera.view_projection(32, 32).unwrap();
    let mut centre_at = |x: f32| {
        let place = Placement::new([x, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
            .affine()
            .unwrap()
            .to_engine();
        let rgba = crate::anim::arms::capture_with(
            &device,
            &queue,
            format,
            (32, 32),
            &mut |encoder, target| {
                gpu.skin(&queue, encoder, &palette, &place)?;
                gpu.set_view(&queue, &vp, &lighting);
                scene.encode_with(
                    &device,
                    &queue,
                    encoder,
                    target,
                    (32, 32),
                    &vp,
                    [0.0; 3],
                    &mut |pass| gpu.draw_in(pass),
                );
                Ok(())
            },
        )
        .unwrap();
        let px = &rgba[(16 * 32 + 16) * 4..][..3];
        [px[0], px[1], px[2]]
    };
    let front = centre_at(100.0);
    assert!(
        i32::from(front[0]) - i32::from(front[2]) > 40,
        "in front: {front:?}"
    );
    let behind = centre_at(300.0);
    assert!(
        (i32::from(behind[0]) - i32::from(behind[2])).abs() < 20,
        "behind: {behind:?}"
    );
    assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
}

fn worst(a: &[[f32; 3]], b: &[[f32; 3]]) -> f32 {
    a.iter()
        .zip(b)
        .flat_map(|(p, q)| (0..3).map(move |k| (p[k] - q[k]).abs()))
        .fold(0.0, f32::max)
}

/// The installed-game check: `OW_HP_COOKED` (CookedPCConsole), `OW_HP_EXPORTS` (`;`-separated UModel package export
/// folders, holding the bullymong's and Maya's meshes and sets), `OW_HP_OUT` (a file under `local/`). Loads both
/// pawns through the store, reports their trees' censuses, and compares the bullymong's GPU skinning with the CPU
/// reference along its idle (fails above 1e-4 uu in model space).
#[test]
#[ignore = "needs the installed game, UModel exports under local/ and a GPU adapter"]
fn installed_pawns_load_and_gpu_matches_cpu() {
    let cooked = PathBuf::from(std::env::var_os("OW_HP_COOKED").expect("set OW_HP_COOKED"));
    let roots: Vec<PathBuf> = std::env::var("OW_HP_EXPORTS")
        .expect("set OW_HP_EXPORTS")
        .split(';')
        .map(PathBuf::from)
        .collect();
    let out = std::env::var_os("OW_HP_OUT").expect("set OW_HP_OUT");
    let mut defs = DefStore::open(
        cooked,
        ow_defs::identity::IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut space = ObjectSpace::new();
    let mut text = String::new();
    let mut pawns = Vec::new();
    for k in KINDS {
        let mut pawn = load(
            &mut defs,
            &mut space,
            k,
            &roots,
            actor_placement([0.0; 3], 0.0).unwrap(),
        )
        .unwrap();
        pawn.advance_steps(60, 1.0 / 60.0).unwrap();
        let _ = writeln!(
            text,
            "{}: archetype {}, component {}, mesh {}, sets {:?}, tree {}, component placement {:?}",
            k.name,
            pawn.def.archetype,
            pawn.def.component,
            pawn.def.mesh,
            pawn.def.anim_sets,
            pawn.def.tree,
            pawn.def.component_placement
        );
        let _ = writeln!(
            text,
            "  {} bones, {} vertices, {} triangles; tree {} nodes, {} evaluated, NotYet {:?}; NotYet evaluations \
             passed to the first child after 1 s: {}",
            pawn.skeleton.bone_count(),
            pawn.mesh.vertices.len(),
            pawn.mesh.triangle_count(),
            pawn.census.nodes,
            pawn.census.evaluated,
            pawn.census.not_yet,
            pawn.passed_through
        );
        // Which clips the idle path plays, and which the tree names but no set has.
        let mut d = Driver::new(&pawn.tree, &pawn.clips, &pawn.skeleton, inputs()).unwrap();
        d.unsupported = Unsupported::PassFirstChild;
        d.tick(1.0 / 60.0).unwrap();
        let _ = d.locals().unwrap();
        let weighted: Vec<String> = d
            .effective_weights()
            .iter()
            .filter_map(|(id, w)| match &pawn.tree.nodes.get(id)?.kind {
                Kind::Sequence(p) if *w > 1e-6 => Some(format!(
                    "{} x{}",
                    p.clip.as_deref().unwrap_or("None"),
                    ow_core::fmt::fmt_g(*w, 3)
                )),
                _ => None,
            })
            .collect();
        let _ = writeln!(
            text,
            "  idle path plays {weighted:?}; clips no set has: {:?}",
            d.log.missing_clips
        );
        pawns.push(pawn);
    }
    let (device, queue, errors) = headless().expect("no adapter");
    let bully = &mut pawns[0];
    let gpu = SkinnedMesh::new(
        &device,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &bully.mesh,
        &bully.normals,
    )
    .unwrap();
    let mut model_worst: f32 = 0.0;
    let mut palette = Vec::new();
    for _ in 0..6 {
        let pose = bully.advance_steps(30, 1.0 / 60.0).unwrap();
        let matrices = skin_matrices(&bully.skeleton, &pose);
        let cpu = skin(&bully.mesh, &matrices).unwrap();
        bully.palette_into(&pose, &mut palette);
        let got = gpu
            .read_back(&device, &queue, &palette, &Mat4::IDENTITY)
            .unwrap();
        model_worst = model_worst.max(worst(&got, &cpu));
        let far = pose
            .model
            .iter()
            .map(|m| m.translation)
            .fold(0.0f64, |a, t| {
                a.max(ow_core::num::sqrt_f64(
                    t[0] * t[0] + t[1] * t[1] + t[2] * t[2],
                ))
            });
        let _ = writeln!(
            text,
            "bullymong pose: farthest bone {} uu from the mesh origin",
            ow_core::fmt::fmt_g(far, 5)
        );
    }
    let _ = writeln!(
        text,
        "bullymong GPU against CPU, six idle times: worst {} uu",
        ow_core::fmt::fmt_g(f64::from(model_worst), 3)
    );
    std::fs::write(out, &text).unwrap();
    assert!(model_worst <= GPU_TOLERANCE, "{text}");
    assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
}

fn synthetic_pawn_mesh() -> SkeletalMesh {
    let id = [0.0, 0.0, 0.0, 1.0];
    let bones = vec![
        Bone::new("Root", None, BoneTransform::new(id, [0.0; 3])),
        Bone::new("Torso", Some(0), BoneTransform::new(id, [10.0, 0.0, 0.0])),
    ];
    let v = |p: [f32; 3], i: usize| SkinVertex::new(p, [0.0, 0.0], i, vec![Influence::new(1, 1.0)]);
    SkeletalMesh::new(
        bones,
        vec![
            v([0.0, -5.0, 0.0], 0),
            v([0.0, 5.0, 0.0], 1),
            v([0.0, 0.0, 10.0], 2),
        ],
        vec![0, 1, 2],
        vec![SkinSection::new(0, 0, 1)],
        vec!["M".into()],
    )
}

fn synthetic_injured_pawn(world_path: Option<&str>, actor: Placement) -> Pawn {
    use crate::anim::tree::{ClipInfo, Selector, SequenceParams};
    use ow_assets::animation::BoundClip;

    let id = [0.0, 0.0, 0.0, 1.0];
    let mesh = synthetic_pawn_mesh();
    let skeleton = Skeleton::new(&mesh).unwrap();
    let normals = bind_normals(&mesh);

    // Alive slides Torso.x from 10 to 19 over 10 frames at 10 fps; Downed holds Torso.x at 50.
    let root_10 = vec![BoneTransform::new(id, [0.0; 3]); 10];
    let alive_torso: Vec<BoneTransform> = (0..10)
        .map(|k| BoneTransform::new(id, [10.0 + f32::from(u16::try_from(k).unwrap()), 0.0, 0.0]))
        .collect();
    let downed_torso = vec![BoneTransform::new(id, [50.0, 0.0, 0.0]); 4];
    let root_4 = vec![BoneTransform::new(id, [0.0; 3]); 4];

    let mut clips = ClipLibrary::new();
    clips.add_set(
        "SyntheticPawn",
        vec![
            ClipInfo::new(
                BoundClip::new("AliveWalk", 10.0, 10, vec![Some(root_10), Some(alive_torso)]),
                1.0,
                Vec::new(),
            ),
            ClipInfo::new(
                BoundClip::new("DownedIdle", 10.0, 4, vec![Some(root_4), Some(downed_torso)]),
                1.0,
                Vec::new(),
            ),
        ],
    );

    let nodes: OrderedMap<i32, Node> = [
        (
            1,
            Node::new("P.Root", "Engine.AnimTree", Kind::Root, vec![Child::new("Child", Some(2))]),
        ),
        (
            2,
            Node::new(
                "P.Injured",
                "WillowGame.WillowAnimNodeBlendInjured",
                Kind::List {
                    selector: Selector::Injured,
                    blend_time: Some(0.0),
                },
                vec![Child::new("Healthy", Some(3)), Child::new("Injured", Some(4))],
            ),
        ),
        (
            3,
            Node::new(
                "P.Alive",
                "Engine.AnimNodeSequence",
                Kind::Sequence(SequenceParams::new(Some("AliveWalk".into()), 1.0, true, true)),
                Vec::new(),
            ),
        ),
        (
            4,
            Node::new(
                "P.Downed",
                "Engine.AnimNodeSequence",
                Kind::Sequence(SequenceParams::new(Some("DownedIdle".into()), 1.0, true, true)),
                Vec::new(),
            ),
        ),
    ]
    .into_iter()
    .collect();
    let tree = TreeDef::new("P.Tree", 1, nodes);
    let def = PawnDef {
        archetype: "Test.Pawn".into(),
        component: "Test.Mesh".into(),
        mesh: "Test.Skel".into(),
        anim_sets: vec!["SyntheticPawn".into()],
        tree: "P.Tree".into(),
        component_placement: Placement::new([0.0; 3], Rotator::default(), 1.0, [1.0; 3]),
    };
    Pawn::from_parts(
        WORLD_KIND,
        def,
        mesh,
        skeleton,
        tree,
        clips,
        normals,
        actor,
        world_path.map(str::to_string),
    )
    .unwrap()
}

fn pawn_actor(path: &str, class: &str, archetype: Option<&str>, loc: [f32; 3], yaw: i32) -> crate::world::PawnActor {
    // Construct via WorldFrame/serde-free direct fields; PawnActor is in the same crate.
    crate::world::PawnActor {
        path: path.into(),
        class: class.into(),
        archetype: archetype.map(str::to_string),
        location: loc,
        rotation: Rotator::new(0, yaw, 0),
    }
}

#[test]
fn dynamic_world_sync_spawns_updates_despawns_and_orders_deterministically() {
    let static_pawn = synthetic_injured_pawn(None, actor_placement([0.0, 0.0, 0.0], 0.0).unwrap());
    let mut layer = PawnLayer::new(vec![static_pawn]);

    let spawn = |snap: &WorldPawnSnapshot, place: Placement| -> Result<Pawn, String> {
        if snap.role == PawnRole::LootMarker {
            loot_marker_pawn(&snap.actor.path, place)
        } else {
            Ok(synthetic_injured_pawn(Some(&snap.actor.path), place))
        }
    };

    // Frame 1: unsorted actors, a duplicate path, and a non-finite location.
    let frame1 = vec![
        pawn_actor("Map.WillowAIPawn_2", "WillowGame.WillowAIPawn", None, [200.0, 0.0, 0.0], 100),
        pawn_actor("Map.WillowPickup_1", "WillowGame.WillowPickup", None, [50.0, 10.0, 0.0], 0),
        pawn_actor("Map.WillowAIPawn_1", "WillowGame.WillowAIPawn", None, [100.0, 0.0, 0.0], 50),
        // Duplicate of WillowAIPawn_1 with a different location: first-wins must keep x = 100.
        pawn_actor("Map.WillowAIPawn_1", "WillowGame.WillowAIPawn", None, [999.0, 0.0, 0.0], 50),
        pawn_actor("Map.BadLoc", "WillowGame.WillowAIPawn", None, [f32::NAN, 0.0, 0.0], 0),
    ];
    let r1 = layer.sync_world(&frame1, spawn);
    assert_eq!(
        r1.spawned,
        vec![
            "Map.WillowAIPawn_1".to_string(),
            "Map.WillowAIPawn_2".to_string(),
            "Map.WillowPickup_1".to_string(),
        ]
    );
    assert!(r1.updated.is_empty());
    assert!(r1.despawned.is_empty());
    assert_eq!(r1.invalid_placement, vec!["Map.BadLoc".to_string()]);
    assert_eq!(r1.duplicates_ignored, 1);
    assert_eq!(layer.len(), 4); // 1 static + 3 world pawns
    assert_eq!(
        layer.world_paths(),
        vec!["Map.WillowAIPawn_1", "Map.WillowAIPawn_2", "Map.WillowPickup_1"]
    );
    assert_eq!(layer.pawn("Map.WillowAIPawn_1").unwrap().actor.location, [100.0, 0.0, 0.0]);
    assert_eq!(layer.pawn("Map.WillowAIPawn_1").unwrap().role, PawnRole::Enemy);
    assert_eq!(layer.pawn("Map.WillowPickup_1").unwrap().role, PawnRole::LootMarker);
    // Static pawn stays untouched at the front.
    assert!(layer.pawns().next().unwrap().world_path.is_none());

    // Frame 2: WillowAIPawn_2 moves, WillowPickup_1 despawns, WillowAIPawn_0 spawns.
    let frame2 = vec![
        pawn_actor("Map.WillowAIPawn_2", "WillowGame.WillowAIPawn", None, [250.0, 5.0, 0.0], 200),
        pawn_actor("Map.WillowAIPawn_1", "WillowGame.WillowAIPawn", None, [100.0, 0.0, 0.0], 50),
        pawn_actor("Map.WillowAIPawn_0", "WillowGame.WillowAIPawn", None, [10.0, 0.0, 0.0], 0),
    ];
    let r2 = layer.sync_world(&frame2, spawn);
    assert_eq!(r2.spawned, vec!["Map.WillowAIPawn_0".to_string()]);
    assert_eq!(
        r2.updated,
        vec!["Map.WillowAIPawn_1".to_string(), "Map.WillowAIPawn_2".to_string()]
    );
    assert_eq!(r2.despawned, vec!["Map.WillowPickup_1".to_string()]);
    assert_eq!(
        layer.world_paths(),
        vec!["Map.WillowAIPawn_0", "Map.WillowAIPawn_1", "Map.WillowAIPawn_2"]
    );
    assert_eq!(layer.pawn("Map.WillowAIPawn_2").unwrap().actor.location, [250.0, 5.0, 0.0]);

    // Determinism across input permutations: reversed input order produces the exact same state.
    let mut layer_rev = PawnLayer::new(vec![synthetic_injured_pawn(
        None,
        actor_placement([0.0, 0.0, 0.0], 0.0).unwrap(),
    )]);
    let mut frame2_rev = frame2.clone();
    frame2_rev.reverse();
    layer_rev.sync_world(&frame2_rev, spawn);
    assert_eq!(layer.world_paths(), layer_rev.world_paths());
    for path in layer.world_paths() {
        let a = layer.pawn(path).unwrap();
        let b = layer_rev.pawn(path).unwrap();
        assert_eq!((a.actor, a.role, a.pose_state, a.visible), (b.actor, b.role, b.pose_state, b.visible));
    }
}

#[test]
fn downed_and_dead_pawns_update_pose_and_visibility_deterministically() {
    let mut layer = PawnLayer::new(Vec::new());
    let spawn = |snap: &WorldPawnSnapshot, place: Placement| -> Result<Pawn, String> {
        Ok(synthetic_injured_pawn(Some(&snap.actor.path), place))
    };
    let base_actor = pawn_actor("Map.Enemy_1", "WillowGame.WillowAIPawn", None, [100.0, 20.0, 0.0], 0);

    // Alive: slides Torso.x forward.
    layer.sync_snapshots(&[WorldPawnSnapshot::from_actor(base_actor.clone())], spawn);
    assert_eq!(layer.visible_count(), 1);
    assert_eq!(layer.advance_all(3, 0.1).unwrap(), 1);
    let alive_x = layer.pawn("Map.Enemy_1").unwrap().last_pose().unwrap().model[1].translation[0];
    assert!((alive_x - 13.0).abs() < 1e-6, "alive x={alive_x}");

    // Downed: switches injured selector to 1 -> Torso.x jumps to 50 and remains visible.
    let downed_snap = WorldPawnSnapshot::from_actor(base_actor.clone())
        .with_role(PawnRole::Downed)
        .with_pose_state(PawnPoseState::Downed);
    layer.sync_snapshots(&[downed_snap], spawn);
    assert_eq!(layer.visible_count(), 1);
    assert_eq!(layer.pawn("Map.Enemy_1").unwrap().effective_inputs().select.get("injured"), Some(&1));
    assert_eq!(layer.advance_all(1, 0.1).unwrap(), 1);
    let downed_x = layer.pawn("Map.Enemy_1").unwrap().last_pose().unwrap().model[1].translation[0];
    assert!((downed_x - 50.0).abs() < 1e-6, "downed x={downed_x}");

    // Dead with default DeadVisibility::Hide: hidden and skipped by advance_all.
    let dead_snap = WorldPawnSnapshot::from_actor(base_actor.clone()).with_pose_state(PawnPoseState::Dead);
    layer.sync_snapshots(&[dead_snap.clone()], spawn);
    assert_eq!(layer.visible_count(), 0);
    assert!(!layer.pawn("Map.Enemy_1").unwrap().visible);
    assert_eq!(layer.advance_all(5, 0.1).unwrap(), 0);

    // Dead with DeadVisibility::KeepFrozen: stays visible and freezes at the last evaluated pose (x = 50).
    layer.set_dead_visibility(DeadVisibility::KeepFrozen);
    layer.sync_snapshots(&[dead_snap], spawn);
    assert_eq!(layer.visible_count(), 1);
    assert!(layer.pawn("Map.Enemy_1").unwrap().visible);
    assert_eq!(layer.advance_all(10, 0.1).unwrap(), 1);
    let frozen_x = layer.pawn("Map.Enemy_1").unwrap().last_pose().unwrap().model[1].translation[0];
    assert!((frozen_x - 50.0).abs() < 1e-6, "frozen x={frozen_x}");

    // Reviving back to Alive restores animated advancement on Healthy branch.
    layer.sync_snapshots(&[WorldPawnSnapshot::from_actor(base_actor)], spawn);
    assert_eq!(layer.visible_count(), 1);
    assert_eq!(layer.advance_all(1, 0.1).unwrap(), 1);
    let revived_x = layer.pawn("Map.Enemy_1").unwrap().last_pose().unwrap().model[1].translation[0];
    assert!(revived_x < 20.0, "back on healthy walk clip: {revived_x}");
}

#[test]
fn loot_marker_pawn_builds_valid_synthetic_marker() {
    let place = actor_placement([10.0, 20.0, 30.0], 45.0).unwrap();
    let mut marker = loot_marker_pawn("Map.WillowPickup_7", place).unwrap();
    assert_eq!(marker.role, PawnRole::LootMarker);
    assert_eq!(marker.kind, LOOT_MARKER_KIND);
    assert_eq!(marker.world_path.as_deref(), Some("Map.WillowPickup_7"));
    assert!(marker.visible);
    assert_eq!(marker.mesh.vertices.len(), 6);
    assert_eq!(marker.mesh.triangle_count(), 8);
    let pose = marker.advance_steps(5, 1.0 / 60.0).unwrap();
    assert!(pose.model.iter().all(|m| m.is_finite()));
    assert!(marker.placement().unwrap().is_finite());
}
