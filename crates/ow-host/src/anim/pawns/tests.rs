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

// --- Wave B Lane WB-4 synthetic unit tests (AGENTS.md rule 9: synthetic fixtures only) ---

fn synthetic_biped_skeleton() -> Skeleton {
    let id = [0.0, 0.0, 0.0, 1.0];
    let bones = vec![
        Bone::new("Root", None, BoneTransform::new(id, [0.0, 0.0, 0.0])),
        Bone::new("Spine", Some(0), BoneTransform::new(id, [0.0, 0.0, 90.0])),
        Bone::new("Head", Some(1), BoneTransform::new(id, [0.0, 0.0, 70.0])),
    ];
    let v = |p: [f32; 3], i: usize| SkinVertex::new(p, [0.0, 0.0], i, vec![Influence::new(1, 1.0)]);
    let mesh = SkeletalMesh::new(
        bones,
        vec![
            v([0.0, -10.0, 0.0], 0),
            v([0.0, 10.0, 0.0], 1),
            v([0.0, 0.0, 160.0], 2),
        ],
        vec![0, 1, 2],
        vec![SkinSection::new(0, 0, 1)],
        vec!["SynthBipedMat".into()],
    );
    Skeleton::new(&mesh).unwrap()
}

#[test]
fn hit_stagger_impulse_decays_tilts_away_boosts_crits_and_throttles_smg_spam() {
    // 1. Directional tilt away from incoming impact & damped-spring decay over ~0.24 s.
    let mut st = HitStaggerState::new();
    assert!(!st.is_active());
    assert!(!st.trigger_hit_stagger([-1.0, 0.0, 0.0], 0.0, false));
    assert!(!st.trigger_hit_stagger([-1.0, 0.0, 0.0], f32::NAN, false));

    // Shot from front travels along -X -> tilts upper torso backward (-X, pitch_rad < 0).
    assert!(st.trigger_hit_stagger([-1.0, 0.0, 0.0], 1.0, false));
    assert!(st.is_active());
    let s0 = st.sample();
    assert!(s0.active && s0.angle_rad.abs() < 1e-6);

    let s_peak = st.tick(0.055);
    assert!(s_peak.active);
    assert!(
        s_peak.pitch_rad < -0.15,
        "frontal hit (-X) must pitch backward (< 0), got {:?}",
        s_peak.pitch_rad
    );
    assert!(s_peak.roll_rad.abs() < 1e-5);
    let tipped_up = crate::anim::math::rotate(s_peak.tilt_quat, [0.0, 0.0, 1.0]);
    assert!(
        tipped_up[0] < -0.15 && tipped_up[1].abs() < 1e-5 && tipped_up[2] > 0.85,
        "quaternion must tilt +Z backward toward -X, got {tipped_up:?}"
    );

    // Impulse decays smoothly past peak and finishes cleanly at 0.24 s.
    let s_mid = st.tick(0.10);
    assert!(s_mid.active && s_mid.angle_rad < s_peak.angle_rad);
    let s_end = st.tick(0.10);
    assert!(!s_end.active);
    assert_eq!(s_end.angle_rad, 0.0);
    assert_eq!(s_end.weight, 0.0);

    // 2. Left-side impact (+Y) tilts right (+Y, roll_rad < 0).
    st.reset();
    assert!(st.trigger_hit_stagger([0.0, 1.0, 0.0], 1.0, false));
    let s_side = st.tick(0.055);
    assert!(s_side.roll_rad < -0.15 && s_side.pitch_rad.abs() < 1e-5);
    let side_up = crate::anim::math::rotate(s_side.tilt_quat, [0.0, 0.0, 1.0]);
    assert!(
        side_up[1] > 0.15 && side_up[0].abs() < 1e-5,
        "side hit (+Y) must tilt +Z toward +Y, got {side_up:?}"
    );

    // 3. Crit boost produces strictly stronger peak tilt than non-crit of equal strength.
    let mut normal_st = HitStaggerState::new();
    let mut crit_st = HitStaggerState::new();
    assert!(normal_st.trigger_hit_stagger([-1.0, 0.0, 0.0], 1.0, false));
    assert!(crit_st.trigger_hit_stagger([-1.0, 0.0, 0.0], 1.0, true));
    let n_peak = normal_st.tick(0.055);
    let c_peak = crit_st.tick(0.055);
    assert!(
        c_peak.angle_rad > n_peak.angle_rad * 1.4,
        "crit peak {:?} must noticeably exceed normal peak {:?}",
        c_peak.angle_rad,
        n_peak.angle_rad
    );
    assert!(c_peak.angle_rad <= HIT_STAGGER_MAX_ANGLE_RAD + 1e-6);

    // 4. Rapid SMG spam throttling (~0.35 s cooldown): rapid hits at 0.08 s intervals do not retrigger.
    let mut smg = HitStaggerState::new();
    assert!(smg.trigger_hit_stagger([-1.0, 0.0, 0.0], 0.8, false));
    let mut accepted = 1usize;
    for _ in 0..4 {
        let _ = smg.tick(0.08);
        if smg.trigger_hit_stagger([-1.0, 0.0, 0.0], 0.8, false) {
            accepted += 1;
        }
    }
    assert_eq!(
        accepted, 1,
        "4 SMG hits over 0.32 s must stay throttled by 0.35 s cooldown"
    );
    // Once past 0.35 s cooldown (0.32 + 0.05 = 0.37 s), next shot retriggers cleanly.
    let _ = smg.tick(0.05);
    assert_eq!(smg.cooldown_remaining_s(), 0.0);
    assert!(smg.trigger_hit_stagger([-1.0, 0.0, 0.0], 0.8, false));

    // 5. Non-finite hit direction degrades safely to backward tilt without NaN.
    smg.reset();
    assert!(smg.trigger_hit_stagger([f32::NAN, f32::INFINITY, 0.0], 1.0, false));
    let s_nan = smg.tick(0.055);
    assert!(s_nan.pitch_rad.is_finite() && s_nan.pitch_rad < 0.0);
    assert!(s_nan.tilt_quat.iter().all(|c| c.is_finite()));
}

#[test]
fn hit_stagger_layers_procedural_torso_tilt_and_drives_cooked_clip_when_present() {
    // 1. Procedural upper-torso/head layering on a 3-bone Root -> Spine -> Head skeleton.
    let skel = synthetic_biped_skeleton();
    let bind = skel.bind_pose();
    let mut st = HitStaggerState::new();
    assert!(st.trigger_hit_stagger([-1.0, 0.0, 0.0], 1.0, true));
    let peak = st.tick(0.055);
    let flinched = apply_hit_stagger_to_pose(&skel, &bind, &peak).unwrap();
    assert!(flinched.model.iter().all(|m| m.is_finite()));
    // Head sits above Spine; tilting backward (-X) moves Head.x strictly negative.
    assert!(
        flinched.model[2].translation[0] < -5.0,
        "flinched Head.x must recoil backward (< -5 uu), got {:?}",
        flinched.model[2].translation[0]
    );
    // Root stays grounded at origin.
    assert!(flinched.model[0].translation[2].abs() < 1e-6);

    // 2. Pawn without a cooked HitStagger clip falls back to procedural stagger in advance_steps.
    let mut no_clip_pawn = synthetic_injured_pawn(
        Some("Map.Bandit_NoHitClip"),
        actor_placement([0.0; 3], 0.0).unwrap(),
    );
    assert!(!no_clip_pawn.has_direct_enemy_clip(EnemyAnimClipKind::HitStagger));
    assert!(no_clip_pawn.trigger_hit_stagger([-1.0, 0.0, 0.0], 1.0, true));
    let pose_peak = no_clip_pawn.advance_steps(1, 0.055).unwrap();
    assert!(pose_peak.model.iter().all(|m| m.is_finite()));
    assert!(no_clip_pawn.reaction().stagger.is_active());
    // Advancing past 0.24 s returns stagger cleanly to inactive.
    let _ = no_clip_pawn.advance_steps(5, 0.05).unwrap();
    assert!(!no_clip_pawn.reaction().stagger.is_active());

    // 3. Pawn with a cooked Hit_React clip plays it during stagger and restores prior clip after.
    let mut cooked_pawn = synthetic_injured_pawn(
        Some("Map.Bandit_WithHitClip"),
        actor_placement([0.0; 3], 0.0).unwrap(),
    );
    let id = [0.0, 0.0, 0.0, 1.0];
    let root_k = vec![BoneTransform::new(id, [0.0; 3]); 4];
    let hit_torso = vec![BoneTransform::new(id, [77.0, 0.0, 0.0]); 4];
    let idle_torso = vec![BoneTransform::new(id, [12.0, 0.0, 0.0]); 4];
    cooked_pawn.clips.add_set(
        "HitExtras",
        vec![
            crate::anim::tree::ClipInfo::new(
                ow_assets::animation::BoundClip::new(
                    "Hit_React_F",
                    20.0,
                    4,
                    vec![Some(root_k.clone()), Some(hit_torso)],
                ),
                1.0,
                Vec::new(),
            ),
            crate::anim::tree::ClipInfo::new(
                ow_assets::animation::BoundClip::new(
                    "Idle_Combat",
                    10.0,
                    4,
                    vec![Some(root_k), Some(idle_torso)],
                ),
                1.0,
                Vec::new(),
            ),
        ],
    );
    cooked_pawn.set_available_clips(vec!["Idle_Combat".into(), "Hit_React_F".into()]);
    cooked_pawn.set_enemy_clip(Some(EnemyAnimClipKind::Idle), 0.0);
    assert!(cooked_pawn.has_direct_enemy_clip(EnemyAnimClipKind::HitStagger));
    assert!(cooked_pawn.trigger_hit_stagger([-1.0, 0.0, 0.0], 1.0, false));
    assert_eq!(cooked_pawn.enemy_clip(), Some(EnemyAnimClipKind::HitStagger));
    assert_eq!(cooked_pawn.resolved_clip_name(), Some("Hit_React_F"));
    let _ = cooked_pawn.advance_steps(1, 0.1).unwrap();
    assert_eq!(cooked_pawn.enemy_clip(), Some(EnemyAnimClipKind::HitStagger));
    // Once 0.24 s elapses, prior Idle clip is restored cleanly.
    let _ = cooked_pawn.advance_steps(3, 0.1).unwrap();
    assert_eq!(cooked_pawn.enemy_clip(), Some(EnemyAnimClipKind::Idle));
    assert_eq!(cooked_pawn.resolved_clip_name(), Some("Idle_Combat"));
}

#[test]
fn death_collapse_falls_monotonically_clamps_without_floor_sinking_and_dissolves() {
    let mut death = DeathCollapseState::with_timings(0.55, 2.0, 1.0);
    assert!(!death.is_active());
    assert_eq!(death.dissolve_alpha(), 1.0);

    assert!(death.trigger_death_collapse([-1.0, 0.0, 0.0]));
    // Duplicate trigger while already collapsing must not reset back to standing.
    assert!(!death.trigger_death_collapse([1.0, 0.0, 0.0]));

    let height = 160.0f32;
    let radius = 14.0f32;
    let mut prev_progress = -1.0f32;
    let mut prev_angle = -1.0f32;
    let mut prev_drop = -1.0f32;
    for step in 0..=20 {
        if step > 0 {
            let _ = death.tick(0.05);
        }
        let s = death.sample(height, radius);
        assert!(s.active);
        assert!(s.progress.is_finite() && s.fall_angle_rad.is_finite());
        assert!(s.fall_quat.iter().all(|c| c.is_finite()));
        assert!(
            s.progress >= prev_progress - 1e-6,
            "collapse progress must be monotonic: prev={prev_progress:?}, cur={:?}",
            s.progress
        );
        assert!(
            s.fall_angle_rad >= prev_angle - 1e-6,
            "fall angle must be monotonic: prev={prev_angle:?}, cur={:?}",
            s.fall_angle_rad
        );
        assert!(
            s.center_drop_uu >= prev_drop - 1e-5,
            "center drop must be monotonic: prev={prev_drop:?}, cur={:?}",
            s.center_drop_uu
        );
        assert!(
            s.center_height_uu >= radius - 1e-4,
            "center height must never sink below ground radius: {:?}",
            s.center_height_uu
        );
        prev_progress = s.progress;
        prev_angle = s.fall_angle_rad;
        prev_drop = s.center_drop_uu;
    }

    // Past 0.55 s (at t = 1.0 s): permanently clamped at 1.0 & ~85 deg, still opaque during linger.
    let settled = death.sample(height, radius);
    assert!(settled.collapsed);
    assert!((settled.progress - 1.0).abs() < 1e-6);
    assert!((settled.fall_angle_rad - DEATH_COLLAPSE_TARGET_ANGLE_RAD).abs() < 1e-5);
    assert!((settled.dissolve_alpha - 1.0).abs() < 1e-6);
    assert!(!settled.fully_dissolved);

    // Pose transform on a 3-bone standing biped drops Head near ground with zero floor sinking.
    let skel = synthetic_biped_skeleton();
    let bind = skel.bind_pose();
    let collapsed_pose = apply_death_collapse_to_pose(&skel, &bind, &settled).unwrap();
    assert!(collapsed_pose.model.iter().all(|m| m.is_finite()));
    for (idx, m) in collapsed_pose.model.iter().enumerate() {
        assert!(
            m.translation[2] >= -1e-6,
            "bone {idx} must never sink below floor z=0, got {:?}",
            m.translation[2]
        );
    }
    assert!(
        collapsed_pose.model[2].translation[2] < 35.0,
        "fallen Head.z must drop near ground radius, got {:?}",
        collapsed_pose.model[2].translation[2]
    );
    assert!(
        collapsed_pose.model[2].translation[0] < -140.0,
        "backward collapse must lay Head out along -X, got {:?}",
        collapsed_pose.model[2].translation[0]
    );

    // Advance into dissolve window (t = 1.0 + 2.05 = 3.05 s; linger ends at 2.55 s, dissolve over 1.0 s -> alpha = 0.5).
    let _ = death.tick(2.05);
    let mid_dissolve = death.sample(height, radius);
    assert!(
        (mid_dissolve.dissolve_alpha - 0.5).abs() < 1e-4,
        "midpoint dissolve alpha must be ~0.5, got {:?}",
        mid_dissolve.dissolve_alpha
    );
    // Angle stays clamped during dissolve (never snaps back upright).
    assert!((mid_dissolve.fall_angle_rad - DEATH_COLLAPSE_TARGET_ANGLE_RAD).abs() < 1e-5);

    // Advance past full dissolve (t = 4.55 s) -> alpha == 0.0, fully_dissolved == true.
    let _ = death.tick(1.5);
    let gone = death.sample(height, radius);
    assert_eq!(gone.dissolve_alpha, 0.0);
    assert!(gone.fully_dissolved);
    assert!((gone.fall_angle_rad - DEATH_COLLAPSE_TARGET_ANGLE_RAD).abs() < 1e-5);

    // Procedural death collapse on a Pawn without a cooked Death clip never compounds rotation.
    let mut proc_pawn = synthetic_injured_pawn(
        Some("Map.Bandit_NoDeathClip"),
        actor_placement([0.0; 3], 0.0).unwrap(),
    );
    assert!(!proc_pawn.has_direct_enemy_clip(EnemyAnimClipKind::Death));
    assert!(proc_pawn.trigger_death_collapse([-1.0, 0.0, 0.0]));
    // Hit stagger after death must be rejected cleanly.
    assert!(!proc_pawn.trigger_hit_stagger([-1.0, 0.0, 0.0], 1.0, true));
    let pose_after_fall = proc_pawn.advance_steps(10, 0.1).unwrap();
    let pose_later = proc_pawn.advance_steps(10, 0.1).unwrap();
    // Both poses past 0.55 s must match identically (clamped, no helicopter compounding).
    assert!(
        crate::anim::math::max_difference(&pose_after_fall.model[1], &pose_later.model[1]) < 1e-6
    );
    assert!(pose_later.model.iter().all(|m| m.translation[2] >= -1e-6));
}

#[test]
fn select_enemy_clip_prefers_grounded_death_collapse_and_rejects_hit_stagger_loops() {
    let death_pool = [
        "Death_Vaporize",
        "Death_Gib",
        "Explode_01",
        "Death_Back",
        "Idle_Combat",
    ];
    assert_eq!(
        select_enemy_clip_direct_name(EnemyAnimClipKind::Death, &death_pool),
        Some(3),
        "grounded Death_Back must outrank vaporize/gib/explode"
    );
    assert_eq!(
        select_enemy_clip_name(EnemyAnimClipKind::Death, &death_pool),
        Some(3)
    );

    let gib_only = ["Idle_Combat", "Death_Gib"];
    assert_eq!(
        select_enemy_clip_direct_name(EnemyAnimClipKind::Death, &gib_only),
        Some(1),
        "gib clip still serves as last-resort death fallback when no collapse exists"
    );

    let noisy_flinch = [
        "Idle_Flinch",
        "Flinch_Loop",
        "Walk_Pain",
        "ADD_Flinch_Head",
        "Paint_Wall",
        "HardFlinch_Crit_Head",
    ];
    assert_eq!(
        select_enemy_clip_direct_name(EnemyAnimClipKind::HitStagger, &noisy_flinch),
        Some(5),
        "only full-body HardFlinch_Crit_Head should match HitStagger"
    );
}

#[test]
fn elemental_and_slag_aura_tinting_priority_burst_cadence_and_timer_expiry() {
    // Verify From<ElementalDotKind> conversion.
    assert_eq!(ElementalAuraKind::from(crate::ai::ElementalDotKind::Fire), ElementalAuraKind::Burn);
    assert_eq!(ElementalAuraKind::from(crate::ai::ElementalDotKind::Shock), ElementalAuraKind::Shock);
    assert_eq!(ElementalAuraKind::from(crate::ai::ElementalDotKind::Corrosive), ElementalAuraKind::Corrosive);
    assert_eq!(ElementalAuraKind::from(crate::ai::ElementalDotKind::Slag), ElementalAuraKind::Slag);

    // 1. Burn: fiery orange (R > G > B), flickering across time.
    let mut burn = ElementalAuraState::new();
    burn.apply(ElementalAuraKind::Burn, 2.0);
    let b0 = burn.tick(0.016);
    assert_eq!(b0.dominant_element, Some(ElementalAuraKind::Burn));
    assert!(b0.particle_burst_due, "onset tick must fire initial particle burst");
    assert!(
        b0.emissive_tint_rgb[0] > b0.emissive_tint_rgb[1]
            && b0.emissive_tint_rgb[1] > b0.emissive_tint_rgb[2],
        "Burn must be fiery orange: {:?}",
        b0.emissive_tint_rgb
    );
    let b1 = burn.tick(0.05);
    assert!(!b1.particle_burst_due, "frame inside burst interval should not spam bursts");
    assert!(
        (b1.emissive_strength - b0.emissive_strength).abs() > 1e-3,
        "Burn emissive must flicker across frames"
    );
    // Advancing past ELEMENTAL_AURA_BURST_INTERVAL_S (0.18 s) triggers next particle burst.
    let b_burst = burn.tick(0.15);
    assert!(b_burst.particle_burst_due);

    // 2. Shock: crackling electric blue-white (B > R).
    let mut shock = ElementalAuraState::new();
    shock.apply(ElementalAuraKind::Shock, 2.0);
    let sh = shock.tick(0.02);
    assert_eq!(sh.dominant_element, Some(ElementalAuraKind::Shock));
    assert!(
        sh.emissive_tint_rgb[2] > sh.emissive_tint_rgb[0],
        "Shock must be electric blue-white: {:?}",
        sh.emissive_tint_rgb
    );

    // 3. Corrosive: bubbling toxic green (G > R && G > B).
    let mut corr = ElementalAuraState::new();
    corr.apply(ElementalAuraKind::Corrosive, 2.0);
    let co = corr.tick(0.02);
    assert_eq!(co.dominant_element, Some(ElementalAuraKind::Corrosive));
    assert!(
        co.emissive_tint_rgb[1] > co.emissive_tint_rgb[0]
            && co.emissive_tint_rgb[1] > co.emissive_tint_rgb[2],
        "Corrosive must be toxic green: {:?}",
        co.emissive_tint_rgb
    );

    // 4. Slag: iconic glowing saturated purple (B > R > G) and stronger visual intensity.
    let mut slag = ElementalAuraState::new();
    slag.apply(ElementalAuraKind::Slag, 5.0);
    let sl = slag.tick(0.02);
    assert_eq!(sl.dominant_element, Some(ElementalAuraKind::Slag));
    assert!(
        sl.emissive_tint_rgb[2] > sl.emissive_tint_rgb[0]
            && sl.emissive_tint_rgb[0] > sl.emissive_tint_rgb[1] * 3.0,
        "Slag must be saturated glowing purple: {:?}",
        sl.emissive_tint_rgb
    );
    assert!(sl.emissive_strength > co.emissive_strength);

    // 5. Priority: Slag purple remains unmistakably visible alongside Burn / Shock / Corrosive DoTs.
    for dot in [
        ElementalAuraKind::Burn,
        ElementalAuraKind::Shock,
        ElementalAuraKind::Corrosive,
    ] {
        let mut combo = ElementalAuraState::new();
        combo.apply(ElementalAuraKind::Slag, 5.0);
        combo.apply(dot, 3.0);
        let c = combo.tick(0.02);
        assert_eq!(
            c.dominant_element,
            Some(ElementalAuraKind::Slag),
            "Slag must hold dominant visual coating alongside {dot:?}"
        );
        assert!(
            c.emissive_tint_rgb[2] > c.emissive_tint_rgb[1]
                && c.emissive_tint_rgb[0] > c.emissive_tint_rgb[1],
            "Slag + {dot:?} must retain clear purple coating (R & B > G): {:?}",
            c.emissive_tint_rgb
        );
        let (rgb, str_v, burst) = c.to_tuple();
        assert_eq!(rgb, c.emissive_tint_rgb);
        assert_eq!(str_v, c.emissive_strength);
        assert_eq!(burst, c.particle_burst_due);
    }

    // 6. Timer expiry & NaN safety: expired aura returns exact zero tint, strength, and no bursts.
    let mut expiring = ElementalAuraState::new();
    expiring.apply(ElementalAuraKind::Burn, f32::NAN);
    expiring.apply(ElementalAuraKind::Burn, -1.0);
    assert!(!expiring.any_active());

    expiring.apply(ElementalAuraKind::Slag, 1.0);
    // Refreshing with a shorter timer must never shorten the existing remaining duration.
    expiring.apply(ElementalAuraKind::Slag, 0.2);
    assert!((expiring.remaining_s(ElementalAuraKind::Slag) - 1.0).abs() < 1e-6);

    let _ = expiring.tick(f32::NAN);
    assert!(expiring.is_slagged());
    let done = expiring.tick(1.5);
    assert!(!expiring.any_active());
    assert_eq!(done.emissive_tint_rgb, [0.0, 0.0, 0.0]);
    assert_eq!(done.emissive_strength, 0.0);
    assert!(!done.particle_burst_due);
    assert_eq!(done.dominant_element, None);
}

#[test]
fn roll_elemental_proc_is_unbiased_and_never_forces_100_percent() {
    // 1. Strict boundary invariants: 0.0 / negative / NaN -> never; 1.0 / >1.0 -> always.
    for rng in [0u32, 1, 0x7FFF_FFFF, 0x8000_0000, u32::MAX - 1, u32::MAX] {
        assert!(!roll_elemental_proc(0.0, rng), "0.0 must never proc for rng={rng}");
        assert!(!roll_elemental_proc(-0.25, rng));
        assert!(!roll_elemental_proc(f32::NAN, rng));
        assert!(!roll_elemental_proc(f32::NEG_INFINITY, rng));
        assert!(roll_elemental_proc(1.0, rng), "1.0 must always proc for rng={rng}");
        assert!(roll_elemental_proc(1.5, rng));
    }

    // 2. Deterministic reproducibility.
    assert_eq!(
        roll_elemental_proc(0.15, 0x1234_5678),
        roll_elemental_proc(0.15, 0x1234_5678)
    );

    // 3. Unbiased empirical distribution over 10,000 deterministic xorshift32 draws.
    let sample_rate = |p: f32| -> f64 {
        let mut state: u32 = 0x9E37_79B9;
        let mut hits = 0u32;
        let trials = 10_000u32;
        for _ in 0..trials {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            if roll_elemental_proc(p, state) {
                hits += 1;
            }
        }
        f64::from(hits) / f64::from(trials)
    };

    for p in [0.08f32, 0.15, 0.25, 0.50] {
        let rate = sample_rate(p);
        assert!(
            (rate - f64::from(p)).abs() < 0.015,
            "proc chance {p:?} produced biased empirical rate {rate:?}"
        );
        assert!(rate > 0.0 && rate < 1.0, "intermediate chance {p:?} must never force 0% or 100%");
    }
}
