//! Wave A1-1 comprehensive synthetic and `#[ignore]`d real-install end-to-end verification suite:
//! - Dynamic `bHidden` `Engine.InterpActor` retention & actor-path resolution (`scene.rs`, `world.rs`);
//! - Cooked `AnimNotify_AkEvent` extraction (`story_cast.rs`), `AnimTree` `NotifyEvent::event_name`
//!   (`anim/tree/eval.rs`), and edge-triggered `StoryActorLayer::take_anim_notify_audio_events`
//!   (`story_actors.rs`);
//! - `SkelControlLookAt` / `WillowSkelControl_LookAtActor` parsing & clamped bone evaluation
//!   (`anim/tree/data.rs`, `eval.rs`) plus Claptrap `Bone_Body` / `Bone_Lens` ±18° smooth look-at
//!   pitch (`story_actors.rs`);
//! - Kismet `SeqAct_AttachToActor`, `SeqAct_ToggleCinematicMode`, `SeqAct_ToggleInput`,
//!   `Behavior_ChangeInstanceDataSwitch`, `SeqAct_ToggleHidden`, and Matinee `InterpTrackVisibility`
//!   exported cleanly on `KismetFrameOutputs` (`world/kismet_runtime.rs`, `world/matinee.rs`,
//!   `world.rs`).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). All non-ignored tests use 100% synthetic fixtures
//! (`AGENTS.md` rule 9).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use ow_assets::animation::BoundClip;
use ow_assets::scene::{
    ActorPose, ComponentPose, ExportKey, HiddenFlags, Placement, Pose, Scene, SceneAssets,
};
use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkinSection, SkinVertex, SkeletalMesh};
use ow_assets::story_cast::{
    StoryActorArchetype, StoryAnimNotifyAkEvent, StoryAnimRole, extract_anim_set_ak_notifies,
    load_story_cast_for_map,
};
use ow_attr::AttributeSystem;
use ow_core::install;
use ow_core::units::Rotator;
use ow_core::{DetMap, OrderedMap, PackageName, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_host::anim::pose::{Local, Skeleton};
use ow_host::anim::tree::data::{
    Child, Kind, LookAtAxis, Node, SequenceParams, SkelControlLookAtSpec, TreeDef,
};
use ow_host::anim::tree::eval::{
    ClipInfo, ClipLibrary, Driver, EvalError, Inputs, Notify, apply_skel_control_look_at,
    extract_look_at_controls_from_package,
};
use ow_host::story_actors::{
    CLAPTRAP_LOOK_AT_MAX_PITCH_DEG, StoryActorDrawInstance, StoryActorLayer, StoryCombatAnimRole,
    apply_claptrap_look_pitch_to_bone, compute_claptrap_look_pitch_rad,
};
use ow_host::world::kismet_runtime::{
    KismetRuntime, install_kismet_runtime, kismet_runtime_of, take_frame_outputs,
};
use ow_host::world::matinee::{MatineeRuntime, Start};
use ow_host::world::{
    build_installed, resolve_visibility_overrides_to_scene_keys, take_kismet_frame_outputs,
};
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_package::PackageStore;
use ow_package::package::Package;
use ow_vm::api::Vm;
use ow_world::world::World;
use ow_host::world::play_balance;

fn set_prop(vm: &mut Vm, obj: ObjRef, name: &str, val: Value) {
    let cls = vm.space.heap.get(obj).unwrap().class;
    let prop = vm
        .space
        .prop(cls, name)
        .unwrap_or_else(|| panic!("missing property {name}"));
    vm.space.write(obj, PropAddr::scalar(prop), val).unwrap();
}

fn add_struct(space: &mut ObjectSpace, path: &str, fields: &[(&str, PropKind)]) -> StructId {
    let decls: Vec<PropertyDecl> = fields
        .iter()
        .map(|(name, kind)| PropertyDecl::new(space.names.intern(name), kind.clone()))
        .collect();
    space.classes.define_struct(path, None, decls).unwrap()
}

fn add_class(
    space: &mut ObjectSpace,
    path: &str,
    super_class: Option<ClassId>,
    props: &[(&str, PropKind)],
) -> ClassId {
    let decls: Vec<PropertyDecl> = props
        .iter()
        .map(|(name, kind)| PropertyDecl::new(space.names.intern(name), kind.clone()))
        .collect();
    space.classes.define(path, super_class, decls).unwrap()
}

fn synthetic_skeleton_and_mesh(bones: Vec<Bone>) -> (SkeletalMesh, Skeleton) {
    let vertices = vec![
        SkinVertex::new([0.0, 0.0, 0.0], [0.0, 0.0], 0, vec![Influence::new(0, 1.0)]),
        SkinVertex::new([10.0, 0.0, 0.0], [1.0, 0.0], 1, vec![Influence::new(0, 1.0)]),
        SkinVertex::new([0.0, 10.0, 50.0], [0.0, 1.0], 2, vec![Influence::new(0, 1.0)]),
    ];
    let mesh = SkeletalMesh::new(
        bones,
        vertices,
        vec![0, 1, 2],
        vec![SkinSection::new(0, 0, 1)],
        vec!["Mat_Synth".to_string()],
    );
    let skel = Skeleton::new(&mesh).expect("valid synthetic skeleton");
    (mesh, skel)
}

fn bone_forward_model_dir(skel: &Skeleton, locals: &[Local], bone_idx: usize, local_axis: [f64; 3]) -> [f64; 3] {
    let pose = skel.pose_from_locals(locals.to_vec()).expect("valid pose");
    let bm = &pose.model[bone_idx];
    [
        local_axis[0] * bm.rows[0][0] + local_axis[1] * bm.rows[1][0] + local_axis[2] * bm.rows[2][0],
        local_axis[0] * bm.rows[0][1] + local_axis[1] * bm.rows[1][1] + local_axis[2] * bm.rows[2][1],
        local_axis[0] * bm.rows[0][2] + local_axis[1] * bm.rows[1][2] + local_axis[2] * bm.rows[2][2],
    ]
}

// =================================================================================================
// 1. Dynamic `bHidden` InterpActor Retention & Resolution (Synthetic)
// =================================================================================================

#[test]
fn scene_retains_dynamic_hidden_interp_actors_and_resolves_visibility_overrides() {
    let mut scene = Scene::empty("SynthMap_P", SceneAssets::new(PathBuf::new()));
    let k_visible = ExportKey { level: 0, export: 1 };
    let k_shovel = ExportKey { level: 0, export: 2 };
    let k_hidden_game = ExportKey { level: 0, export: 3 };

    let mk_pose = || Pose::Attached {
        actor: ActorPose {
            location: [100.0, 200.0, 50.0],
            rotation: Rotator::default(),
            draw_scale: 1.0,
            draw_scale3d: [1.0, 1.0, 1.0],
        },
        component: ComponentPose {
            translation: [0.0; 3],
            rotation: Rotator::default(),
            scale: 1.0,
            scale3d: [1.0; 3],
        },
    };

    scene.placements.insert(
        k_visible,
        Placement {
            path: "TheWorld.PersistentLevel.StaticMeshActor_0.StaticMeshComponent_0".into(),
            owner_class: "Engine.StaticMeshActor".into(),
            mesh: "Env_Synth.Meshes.Crate".into(),
            pose: mk_pose(),
            hidden: HiddenFlags {
                hidden_game: false,
                owner_hidden: false,
            },
            materials: Vec::new(),
        },
    );
    scene.placements.insert(
        k_shovel,
        Placement {
            path: "TheWorld.PersistentLevel.InterpActor_30.StaticMeshComponent_822".into(),
            owner_class: "Engine.InterpActor".into(),
            mesh: "Prop_Tools.Meshes.Shovel_Collision".into(),
            pose: mk_pose(),
            hidden: HiddenFlags {
                hidden_game: false,
                owner_hidden: true,
            },
            materials: Vec::new(),
        },
    );
    scene.placements.insert(
        k_hidden_game,
        Placement {
            path: "TheWorld.PersistentLevel.InterpActor_99.StaticMeshComponent_99".into(),
            owner_class: "Engine.InterpActor".into(),
            mesh: "Prop_Tools.Meshes.Helper".into(),
            pose: mk_pose(),
            hidden: HiddenFlags {
                hidden_game: true,
                owner_hidden: true,
            },
            materials: Vec::new(),
        },
    );

    assert!(!scene.placements.get(&k_visible).unwrap().initially_hidden());
    assert!(scene.placements.get(&k_shovel).unwrap().initially_hidden());
    assert!(scene.placements.get(&k_shovel).unwrap().is_dynamic_initially_hidden());
    assert!(!scene.placements.get(&k_hidden_game).unwrap().is_dynamic_initially_hidden());

    let dyn_hidden = scene.initially_hidden_dynamic_placements();
    assert_eq!(dyn_hidden.len(), 1);
    assert_eq!(dyn_hidden[0].0, k_shovel);

    let resolved = resolve_visibility_overrides_to_scene_keys(
        &scene,
        &[
            ("TheWorld.PersistentLevel.InterpActor_30".to_string(), false),
            ("TheWorld.PersistentLevel.InterpActor_30".to_string(), true),
        ],
    );
    assert_eq!(resolved, vec![(k_shovel, true)]);
}

#[test]
fn scene_find_placements_for_actor_prevents_cross_sublevel_aliasing() {
    let mut scene = Scene::empty("SubLevelTest_P", SceneAssets::new(PathBuf::new()));
    let k_sub_b = ExportKey { level: 1, export: 42 };
    scene.placements.insert(
        k_sub_b,
        Placement {
            path: "TheWorld.SubLevelB.InterpActor_30.StaticMeshComponent_0".into(),
            owner_class: "Engine.InterpActor".into(),
            mesh: "Prop_Tools.Meshes.Shovel_Collision".into(),
            pose: Pose::Attached {
                actor: ActorPose {
                    location: [0.0; 3],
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
            hidden: HiddenFlags {
                hidden_game: false,
                owner_hidden: true,
            },
            materials: Vec::new(),
        },
    );

    // Qualified path from a DIFFERENT sublevel must NOT alias onto SubLevelB's InterpActor_30.
    assert!(
        scene
            .find_placements_for_actor("TheWorld.SubLevelA.InterpActor_30")
            .is_empty(),
        "qualified path in SubLevelA must never alias onto SubLevelB"
    );
    // Exact component path, qualified SubLevelB actor prefix, and bare leaf name MUST match.
    assert_eq!(
        scene
            .find_placements_for_actor("TheWorld.SubLevelB.InterpActor_30.StaticMeshComponent_0")
            .len(),
        1
    );
    assert_eq!(
        scene
            .find_placements_for_actor("TheWorld.SubLevelB.InterpActor_30")
            .len(),
        1
    );
    assert_eq!(scene.find_placements_for_actor("InterpActor_30").len(), 1);
}

// =================================================================================================
// 2. AnimTree NotifyEvent::event_name & StoryActorLayer Edge-Triggered AnimNotify_AkEvent Foley
// =================================================================================================

#[test]
fn anim_tree_notify_event_carries_resolved_event_name_and_bone_name() {
    let (_mesh, skel) = synthetic_skeleton_and_mesh(vec![Bone::new(
        "Root",
        None,
        BoneTransform::IDENTITY,
    )]);
    let clip = BoundClip::new(
        "SynthIntro",
        30.0,
        30,
        vec![Some(vec![BoneTransform::IDENTITY; 30])],
    );
    let mut lib = ClipLibrary::new();
    lib.add_set(
        "SynthSet",
        vec![ClipInfo::new(
            clip,
            1.0,
            vec![
                Notify::new(0.25, "Engine.AnimNotify_AkEvent")
                    .with_event_name("Ak_Play_CT_ServoShort_HighPerc")
                    .with_bone_name("Bone_Arm_R"),
            ],
        )],
    );
    let mut seq_params = SequenceParams::new(Some("SynthIntro".into()), 1.0, false, true);
    seq_params.auto_start = true;
    let mut nodes = OrderedMap::new();
    nodes.insert(
        1,
        Node::new("Tree.Root", "Engine.AnimTree", Kind::Root, vec![Child::new("Child", Some(2))]),
    );
    nodes.insert(
        2,
        Node::new("Tree.Seq", "Engine.AnimNodeSequence", Kind::Sequence(seq_params), Vec::new()),
    );
    let tree = TreeDef::new("Tree", 1, nodes);
    let mut driver = Driver::new(&tree, &lib, &skel, Inputs::default()).expect("driver");
    driver.tick(0.30).expect("tick");

    assert_eq!(driver.log.notifies.len(), 1);
    let ev = &driver.log.notifies[0];
    assert_eq!(
        ev.event_name.as_deref(),
        Some("Ak_Play_CT_ServoShort_HighPerc")
    );
    assert_eq!(ev.notify.bone_name.as_deref(), Some("Bone_Arm_R"));
}

#[test]
fn story_actor_layer_edge_triggers_anim_notify_audio_events_with_wrap_pause_and_clamp() {
    let (mesh, _skel) = synthetic_skeleton_and_mesh(vec![
        Bone::new("Bone_ROOT", None, BoneTransform::IDENTITY),
        Bone::new("Bone_Body", Some(0), BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 40.0])),
    ]);
    let bound_loop = BoundClip::new(
        "Synth_IntroSpeech",
        30.0,
        30,
        vec![
            Some(vec![BoneTransform::IDENTITY; 30]),
            Some(vec![BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 40.0]); 30]),
        ],
    );
    let bound_death = BoundClip::new(
        "Synth_Death",
        30.0,
        30,
        vec![
            Some(vec![BoneTransform::IDENTITY; 30]),
            Some(vec![BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 40.0]); 30]),
        ],
    );
    let mut clips = DetMap::new();
    clips.insert(StoryAnimRole::Idle, bound_loop);
    clips.insert(StoryAnimRole::Death, bound_death);

    let mut layer = StoryActorLayer::new();
    let mut clip_notifies = DetMap::new();
    clip_notifies.insert(
        StoryAnimRole::Idle,
        vec![
            StoryAnimNotifyAkEvent::new(
                0.0,
                "Ak_Play_CT_Start",
                "Ake_Fol.Ak_Play_CT_Start",
                Some("Bone_Body".into()),
            )
            .unwrap(),
            StoryAnimNotifyAkEvent::new(
                0.25,
                "Ak_Play_CT_ServoShort_HighPerc",
                "Ake_Fol.Ak_Play_CT_ServoShort_HighPerc",
                None,
            )
            .unwrap(),
            StoryAnimNotifyAkEvent::new(
                0.75,
                "Ak_Play_CT_Hand",
                "Ake_Fol.Ak_Play_CT_Hand",
                None,
            )
            .unwrap(),
        ],
    );
    clip_notifies.insert(
        StoryAnimRole::Death,
        vec![
            StoryAnimNotifyAkEvent::new(
                0.50,
                "Ak_Play_CT_DeathThud",
                "Ake_Fol.Ak_Play_CT_DeathThud",
                None,
            )
            .unwrap(),
        ],
    );
    assert!(layer.register_mesh_template(
        StoryActorArchetype::Claptrap,
        mesh,
        clips,
        clip_notifies,
        0.0
    ));

    let mut inst = StoryActorDrawInstance::new(
        "ct_synth",
        StoryActorArchetype::Claptrap,
        [100.0, 200.0, 50.0],
        0.0,
    );
    inst.anim_role = StoryAnimRole::Idle;
    inst.anim_time_sec = 0.0;

    // 1. Paused frame (`dt == 0.0`) emits 0 events (zero spam!).
    layer.evaluate_cpu_frame(&[inst.clone()], Some(0.0));
    assert!(layer.take_anim_notify_audio_events().is_empty());

    // 2. Advance 0.0 -> 0.30 s: emits t=0.0 and t=0.25 once each.
    inst.anim_time_sec = 0.30;
    layer.evaluate_cpu_frame(&[inst.clone()], Some(0.30));
    let ev1 = layer.take_anim_notify_audio_events();
    assert_eq!(ev1.len(), 2, "expected t=0.0 and t=0.25 notifies, got {ev1:?}");
    assert_eq!(ev1[0].event_name, "Ak_Play_CT_Start");
    assert_eq!(ev1[1].event_name, "Ak_Play_CT_ServoShort_HighPerc");
    assert!(ev1[0].position_uu.iter().all(|c| c.is_finite()));

    // 3. Frozen anim_time_sec with non-zero dt emits 0 events.
    layer.evaluate_cpu_frame(&[inst.clone()], Some(0.016));
    assert!(layer.take_anim_notify_audio_events().is_empty());

    // 4. Advance 0.30 -> 0.80 s: emits t=0.75 once.
    inst.anim_time_sec = 0.80;
    layer.evaluate_cpu_frame(&[inst.clone()], Some(0.50));
    let ev2 = layer.take_anim_notify_audio_events();
    assert_eq!(ev2.len(), 1);
    assert_eq!(ev2[0].event_name, "Ak_Play_CT_Hand");

    // 5. Looping wrap-around 0.80 -> 1.30 (mod 1.0 = 0.30): emits t=0.0 and t=0.25 cleanly.
    inst.anim_time_sec = 1.30;
    layer.evaluate_cpu_frame(&[inst.clone()], Some(0.50));
    let ev3 = layer.take_anim_notify_audio_events();
    assert_eq!(ev3.len(), 2, "expected wrapped t=0.0 & t=0.25, got {ev3:?}");
    assert_eq!(ev3[0].event_name, "Ak_Play_CT_Start");
    assert_eq!(ev3[1].event_name, "Ak_Play_CT_ServoShort_HighPerc");

    // 6. Clamped Death clip fires once at 0.50 s and never repeats after end.
    inst.anim_role = StoryAnimRole::Death;
    inst.anim_time_sec = 0.0;
    layer.evaluate_cpu_frame(&[inst.clone()], Some(0.0));
    assert!(layer.take_anim_notify_audio_events().is_empty());
    inst.anim_time_sec = 0.60;
    layer.evaluate_cpu_frame(&[inst.clone()], Some(0.60));
    let ev4 = layer.take_anim_notify_audio_events();
    assert_eq!(ev4.len(), 1);
    assert_eq!(ev4[0].event_name, "Ak_Play_CT_DeathThud");
    inst.anim_time_sec = 2.50;
    layer.evaluate_cpu_frame(&[inst.clone()], Some(1.90));
    assert!(layer.take_anim_notify_audio_events().is_empty());
}

#[test]
fn story_actor_notify_combat_fallback_pause_preservation_and_multibone_dedup() {
    let (mesh, _skel) = synthetic_skeleton_and_mesh(vec![
        Bone::new("Root", None, BoneTransform::IDENTITY),
        Bone::new("Bone_L", Some(0), BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, -10.0, 40.0])),
        Bone::new("Bone_R", Some(0), BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 10.0, 40.0])),
    ]);
    let mk_clip = |name: &str| {
        BoundClip::new(
            name,
            30.0,
            30,
            vec![
                Some(vec![BoneTransform::IDENTITY; 30]),
                Some(vec![BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, -10.0, 40.0]); 30]),
                Some(vec![BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 10.0, 40.0]); 30]),
            ],
        )
    };
    let mut clips = DetMap::new();
    clips.insert(StoryAnimRole::Idle, mk_clip("Idle_Loop"));
    clips.insert(StoryAnimRole::Attack, mk_clip("Melee_Attack"));

    let mut clip_notifies = DetMap::new();
    clip_notifies.insert(
        StoryAnimRole::Idle,
        vec![
            StoryAnimNotifyAkEvent::new(0.20, "Ak_Idle_Breath", "Ake.Ak_Idle_Breath", None)
                .unwrap(),
            // Same event & timestamp on two distinct bones must NOT be merged; duplicate on Bone_L is deduped.
            StoryAnimNotifyAkEvent::new(
                0.60,
                "Ak_Footstep",
                "Ake.Ak_Footstep",
                Some("Bone_L".into()),
            )
            .unwrap(),
            StoryAnimNotifyAkEvent::new(
                0.60,
                "Ak_Footstep",
                "Ake.Ak_Footstep",
                Some("Bone_L".into()),
            )
            .unwrap(),
            StoryAnimNotifyAkEvent::new(
                0.60,
                "Ak_Footstep",
                "Ake.Ak_Footstep",
                Some("Bone_R".into()),
            )
            .unwrap(),
        ],
    );
    clip_notifies.insert(
        StoryAnimRole::Attack,
        vec![
            StoryAnimNotifyAkEvent::new(0.40, "Ak_RockThrow_Fallback", "Ake.Ak_RockThrow_Fallback", None)
                .unwrap(),
        ],
    );

    let mut layer = StoryActorLayer::new();
    assert!(layer.register_mesh_template(
        StoryActorArchetype::BullymongAdult,
        mesh,
        clips,
        clip_notifies,
        0.0
    ));

    // 1. Missing combat clip (`ThrowRock`) falls back to `ThrowRock.fallback_story_role()` (`Attack`)
    //    with `clamps_at_end()` (never emits `Idle`'s notify, never wraps past end).
    layer.set_actor_combat_role("bm_1", Some(StoryCombatAnimRole::ThrowRock));
    let mut inst = StoryActorDrawInstance::new(
        "bm_1",
        StoryActorArchetype::BullymongAdult,
        [0.0, 0.0, 0.0],
        0.0,
    );
    inst.anim_role = StoryAnimRole::Idle;
    inst.anim_time_sec = 0.0;
    layer.evaluate_cpu_frame(&[inst.clone()], Some(0.016));
    assert!(layer.take_anim_notify_audio_events().is_empty());

    inst.anim_time_sec = 0.50;
    layer.evaluate_cpu_frame(&[inst.clone()], Some(0.50));
    let fb_events = layer.take_anim_notify_audio_events();
    assert_eq!(fb_events.len(), 1);
    assert_eq!(fb_events[0].event_name, "Ak_RockThrow_Fallback");

    // Past end (2.5 s) stays clamped: zero wrap-around repeat!
    inst.anim_time_sec = 2.50;
    layer.evaluate_cpu_frame(&[inst.clone()], Some(2.00));
    assert!(layer.take_anim_notify_audio_events().is_empty());

    // 2. Paused frames (`dt == 0.0`) must NOT advance `last_notify_time_sec` or swallow notifies;
    //    and same-name same-time notifies on Bone_L & Bone_R both emit while duplicates dedup.
    layer.set_actor_combat_role("bm_1", None);
    inst.anim_role = StoryAnimRole::Idle;
    inst.anim_time_sec = 0.10;
    layer.evaluate_cpu_frame(&[inst.clone()], Some(0.016));
    assert!(layer.take_anim_notify_audio_events().is_empty());

    // Jump anim_time_sec across 0.20 s WHILE paused (`dt == 0.0`): emits 0 and must NOT swallow 0.20!
    inst.anim_time_sec = 0.30;
    layer.evaluate_cpu_frame(&[inst.clone()], Some(0.0));
    assert!(layer.take_anim_notify_audio_events().is_empty());

    // Resume (`dt > 0`) at 0.65 s: BOTH 0.20 (`Ak_Idle_Breath`) and BOTH Bone_L + Bone_R `Ak_Footstep` fire!
    inst.anim_time_sec = 0.65;
    layer.evaluate_cpu_frame(&[inst.clone()], Some(0.05));
    let resumed = layer.take_anim_notify_audio_events();
    assert_eq!(resumed.len(), 3, "expected 1 breath + 2 distinct-bone footsteps, got {resumed:?}");
    assert_eq!(resumed[0].event_name, "Ak_Idle_Breath");
    assert_eq!(resumed[1].event_name, "Ak_Footstep");
    assert_eq!(resumed[1].bone_name.as_deref(), Some("Bone_L"));
    assert_eq!(resumed[2].event_name, "Ak_Footstep");
    assert_eq!(resumed[2].bone_name.as_deref(), Some("Bone_R"));
}

// =================================================================================================
// 3. SkelControlLookAt & Claptrap Bone_Body/Bone_Lens Look-At Pitch (Synthetic)
// =================================================================================================

#[test]
fn skel_control_look_at_and_claptrap_pitch_clamp_cleanly_and_reject_nan() {
    // 1. Humanoid/Bullymong SkelControlLookAt (`Head` with `AXIS_X`, deadzone 5°, max 35°, outer 80°).
    let (_mesh, skel) = synthetic_skeleton_and_mesh(vec![
        Bone::new("Root", None, BoneTransform::IDENTITY),
        Bone::new("Head", Some(0), BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 100.0])),
    ]);
    let mut ctrl = SkelControlLookAtSpec::new(
        "Head",
        "WillowGame.WillowSkelControl_LookAtActor",
        "AnimTree.LookAtHead",
    );
    ctrl.look_at_axis = LookAtAxis::X;
    ctrl.dead_zone_angle_deg = 5.0;
    ctrl.max_angle_deg = 35.0;
    ctrl.outer_max_angle_deg = 80.0;

    // Inside dead zone (2 deg off +X): 0 bones rotated.
    let mut locals = skel.bind.clone();
    let dz_target = [100.0, 3.0, 100.0];
    assert_eq!(apply_skel_control_look_at(&skel, &mut locals, &[ctrl.clone()], dz_target, 1.0), 0);

    // At 60 deg yaw off +X: rotated toward +Y and clamped to <= 35 deg.
    let mut locals = skel.bind.clone();
    let target_60 = [50.0, 86.60254, 100.0];
    let rotated = apply_skel_control_look_at(&skel, &mut locals, &[ctrl.clone()], target_60, 1.0);
    assert_eq!(rotated, 1);
    let fwd = bone_forward_model_dir(&skel, &locals, 1, [1.0, 0.0, 0.0]);
    assert!(fwd[1] > 0.4, "Head must turn toward +Y target, got fwd={fwd:?}");
    let angle_deg = ow_core::num::acos_f64(fwd[0].clamp(-1.0, 1.0)).to_degrees();
    assert!(
        (angle_deg - 35.0).abs() < 1.0,
        "Head deflection must clamp to MaxAngle 35 deg, got {angle_deg:?} deg"
    );

    // Beyond OuterMaxAngle (behind actor, 140 deg): disabled cleanly.
    let mut locals = skel.bind.clone();
    let behind_target = [-80.0, 60.0, 100.0];
    assert_eq!(
        apply_skel_control_look_at(&skel, &mut locals, &[ctrl.clone()], behind_target, 1.0),
        0
    );

    // When `enable_limit == false` and `max_angle_deg == 0.0`, the bone MUST still rotate (unlimited).
    let mut unlimited = ctrl.clone();
    unlimited.enable_limit = false;
    unlimited.max_angle_deg = 0.0;
    unlimited.dead_zone_angle_deg = 0.0;
    let mut locals_unlim = skel.bind.clone();
    assert_eq!(
        apply_skel_control_look_at(&skel, &mut locals_unlim, &[unlimited], target_60, 1.0),
        1
    );
    let fwd_unlim = bone_forward_model_dir(&skel, &locals_unlim, 1, [1.0, 0.0, 0.0]);
    let angle_unlim = ow_core::num::acos_f64(fwd_unlim[0].clamp(-1.0, 1.0)).to_degrees();
    assert!(
        (angle_unlim - 60.0).abs() < 1.0,
        "unlimited LookAt with max_angle_deg=0 must still rotate to 60 deg, got {angle_unlim:?}"
    );

    // NaN / Inf target: rejected cleanly, locals untouched.
    let mut locals = skel.bind.clone();
    let before = locals.clone();
    assert_eq!(
        apply_skel_control_look_at(&skel, &mut locals, &[ctrl.clone()], [f32::NAN, 0.0, 100.0], 1.0),
        0
    );
    assert_eq!(locals, before);

    // Driver::new also rejects NaN look_at_target_model_uu.
    let mut nodes = OrderedMap::new();
    nodes.insert(1, Node::new("Tree.Root", "Engine.AnimTree", Kind::Root, Vec::new()));
    let mut tree = TreeDef::new("Tree", 1, nodes);
    tree.look_at_controls.push(ctrl);
    let lib = ClipLibrary::new();
    let mut bad_inputs = Inputs::default();
    bad_inputs.look_at_target_model_uu = Some([0.0, f32::INFINITY, 0.0]);
    assert_eq!(
        Driver::new(&tree, &lib, &skel, bad_inputs).err(),
        Some(EvalError::BadInput("look_at_target_model_uu"))
    );

    // 2. Claptrap `Bone_Body` / `Bone_Lens` ±18° clamped look-at pitch.
    let (_ct_mesh, ct_skel) = synthetic_skeleton_and_mesh(vec![
        Bone::new("Bone_ROOT", None, BoneTransform::IDENTITY),
        Bone::new("Bone_Body", Some(0), BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 35.0])),
        Bone::new("Bone_Lens", Some(1), BoneTransform::new([0.0, 0.0, 0.0, 1.0], [15.0, 0.0, 15.0])),
    ]);
    let pitch_high = compute_claptrap_look_pitch_rad([0.0, 0.0, 0.0], 0.0, 1.0, [100.0, 0.0, 300.0]);
    assert!(
        (pitch_high.to_degrees() - f64::from(CLAPTRAP_LOOK_AT_MAX_PITCH_DEG)).abs() < 1e-4,
        "steep upward look must clamp to +18 deg, got {:?}",
        pitch_high.to_degrees()
    );
    assert_eq!(
        compute_claptrap_look_pitch_rad([0.0, 0.0, 0.0], 0.0, 1.0, [-100.0, 0.0, 200.0]),
        0.0,
        "target behind Claptrap must yield 0 pitch"
    );
    assert_eq!(
        compute_claptrap_look_pitch_rad([0.0, 0.0, 0.0], 0.0, 1.0, [f32::NAN, 0.0, 150.0]),
        0.0,
        "NaN target must yield 0 pitch"
    );

    let mut ct_locals = ct_skel.bind.clone();
    assert!(apply_claptrap_look_pitch_to_bone(&ct_skel, 1, &mut ct_locals, pitch_high * 0.65));
    assert!(apply_claptrap_look_pitch_to_bone(&ct_skel, 2, &mut ct_locals, pitch_high * 0.35));
    let lens_fwd = bone_forward_model_dir(&ct_skel, &ct_locals, 2, [1.0, 0.0, 0.0]);
    assert!(
        lens_fwd[2] > 0.25,
        "positive pitch must tilt Claptrap's lens forward (+X) UPWARD (+Z), got {lens_fwd:?}"
    );
}

// =================================================================================================
// 4. Kismet & Matinee Visibility, Attachment, Switch, CinematicMode, ToggleInput (Synthetic)
// =================================================================================================

#[test]
fn kismet_and_matinee_export_visibility_attachments_switches_cinematic_and_input() {
    let mut space = ObjectSpace::new();
    let obj_cls = add_class(&mut space, "Core.Object", None, &[]);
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
    let actor_cls = add_class(
        &mut space,
        "Engine.Actor",
        Some(obj_cls),
        &[
            ("bHidden", PropKind::Bool),
            ("bNetDirty", PropKind::Bool),
            ("bDeleteMe", PropKind::Bool),
            ("LifeSpan", PropKind::Float),
            ("TickGroup", PropKind::Byte { enum_: None }),
            ("Physics", PropKind::Byte { enum_: Some(physics_enum) }),
            ("Role", PropKind::Byte { enum_: None }),
            ("RemoteRole", PropKind::Byte { enum_: None }),
        ],
    );
    let world_info_cls = add_class(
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
    let seq_obj_cls = add_class(&mut space, "Engine.SequenceObject", Some(obj_cls), &[]);
    let out_target_ty = add_struct(
        &mut space,
        "Engine.SequenceOp.SeqOpOutputInputLink",
        &[
            ("LinkedOp", PropKind::Object { class: obj_cls }),
            ("InputLinkIdx", PropKind::Int),
        ],
    );
    let out_link_ty = add_struct(
        &mut space,
        "Engine.SequenceOp.SeqOpOutputLink",
        &[
            ("LinkDesc", PropKind::Str),
            ("Links", PropKind::Array(Box::new(PropKind::Struct(out_target_ty)))),
            ("bDisabled", PropKind::Bool),
            ("ActivateDelay", PropKind::Float),
        ],
    );
    let in_link_ty = add_struct(
        &mut space,
        "Engine.SequenceOp.SeqOpInputLink",
        &[("LinkDesc", PropKind::Str), ("bDisabled", PropKind::Bool)],
    );
    let var_link_ty = add_struct(
        &mut space,
        "Engine.SequenceOp.SeqVarLink",
        &[
            ("LinkDesc", PropKind::Str),
            (
                "LinkedVariables",
                PropKind::Array(Box::new(PropKind::Object { class: obj_cls })),
            ),
        ],
    );
    let seq_op_cls = add_class(
        &mut space,
        "Engine.SequenceOp",
        Some(seq_obj_cls),
        &[
            ("InputLinks", PropKind::Array(Box::new(PropKind::Struct(in_link_ty)))),
            ("OutputLinks", PropKind::Array(Box::new(PropKind::Struct(out_link_ty)))),
            ("VariableLinks", PropKind::Array(Box::new(PropKind::Struct(var_link_ty)))),
        ],
    );
    let seq_cls = add_class(
        &mut space,
        "Engine.Sequence",
        Some(seq_op_cls),
        &[(
            "SequenceObjects",
            PropKind::Array(Box::new(PropKind::Object { class: obj_cls })),
        )],
    );
    let var_obj_cls = add_class(
        &mut space,
        "Engine.SeqVar_Object",
        Some(seq_obj_cls),
        &[("ObjValue", PropKind::Object { class: obj_cls })],
    );
    let toggle_hidden_cls = add_class(&mut space, "Engine.SeqAct_ToggleHidden", Some(seq_op_cls), &[]);
    let attach_cls = add_class(
        &mut space,
        "Engine.SeqAct_AttachToActor",
        Some(seq_op_cls),
        &[("BoneName", PropKind::Name), ("bDetach", PropKind::Bool)],
    );
    let cine_cls = add_class(&mut space, "Engine.SeqAct_ToggleCinematicMode", Some(seq_op_cls), &[]);
    let input_cls = add_class(&mut space, "Engine.SeqAct_ToggleInput", Some(seq_op_cls), &[]);
    let behavior_switch_cls = add_class(
        &mut space,
        "WillowGame.Behavior_ChangeInstanceDataSwitch",
        Some(obj_cls),
        &[("SwitchName", PropKind::Name), ("NewValue", PropKind::Int)],
    );
    let apply_behavior_cls = add_class(
        &mut space,
        "WillowGame.SeqAct_ApplyBehavior",
        Some(seq_op_cls),
        &[(
            "Behaviors",
            PropKind::Array(Box::new(PropKind::Object { class: obj_cls })),
        )],
    );

    // Minimal Matinee InterpTrackVisibility classes for Matinee visibility export check.
    let vis_key_ty = add_struct(
        &mut space,
        "Engine.InterpTrackVisibility.VisibilityTrackKey",
        &[
            ("Time", PropKind::Float),
            ("Action", PropKind::Byte { enum_: None }),
            ("ActiveCondition", PropKind::Byte { enum_: None }),
        ],
    );
    let vis_track_cls = add_class(
        &mut space,
        "Engine.InterpTrackVisibility",
        Some(obj_cls),
        &[
            ("VisibilityTrack", PropKind::Array(Box::new(PropKind::Struct(vis_key_ty)))),
            ("bFireEventsWhenForwards", PropKind::Bool),
            ("bFireEventsWhenBackwards", PropKind::Bool),
            ("bFireEventsWhenJumpingForwards", PropKind::Bool),
            ("bIsDisabled", PropKind::Bool),
        ],
    );
    let interp_group_cls = add_class(
        &mut space,
        "Engine.InterpGroup",
        Some(obj_cls),
        &[
            ("GroupName", PropKind::Name),
            (
                "InterpTracks",
                PropKind::Array(Box::new(PropKind::Object { class: obj_cls })),
            ),
        ],
    );
    let interp_data_cls = add_class(
        &mut space,
        "Engine.InterpData",
        Some(seq_obj_cls),
        &[
            ("InterpLength", PropKind::Float),
            (
                "InterpGroups",
                PropKind::Array(Box::new(PropKind::Object { class: obj_cls })),
            ),
        ],
    );
    let matinee_cls = add_class(
        &mut space,
        "Engine.SeqAct_Interp",
        Some(seq_op_cls),
        &[
            ("PlayRate", PropKind::Float),
            ("Position", PropKind::Float),
            ("bIsPlaying", PropKind::Bool),
            ("bPaused", PropKind::Bool),
            ("bReversePlayback", PropKind::Bool),
            ("bLooping", PropKind::Bool),
            ("bRewindOnPlay", PropKind::Bool),
        ],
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
    world.actors().borrow_mut().place_world_info(wi).unwrap();

    let main_seq = world.vm.space.alloc(seq_cls, "Main_Sequence", None, Origin::Runtime).unwrap();
    let shovel_actor = world.vm.space.alloc(actor_cls, "InterpActor_30", None, Origin::Runtime).unwrap();
    set_prop(&mut world.vm, shovel_actor, "bHidden", Value::Bool(true));
    let parent_actor = world.vm.space.alloc(actor_cls, "WillowAIPawn_0", None, Origin::Runtime).unwrap();
    let snow_actor = world.vm.space.alloc(actor_cls, "InterpActor_38", None, Origin::Runtime).unwrap();
    set_prop(&mut world.vm, snow_actor, "bHidden", Value::Bool(true));

    let shovel_var = world.vm.space.alloc(var_obj_cls, "ShovelVar", Some(main_seq), Origin::Runtime).unwrap();
    set_prop(&mut world.vm, shovel_var, "ObjValue", Value::Object(Some(shovel_actor)));
    let parent_var = world.vm.space.alloc(var_obj_cls, "ParentVar", Some(main_seq), Origin::Runtime).unwrap();
    set_prop(&mut world.vm, parent_var, "ObjValue", Value::Object(Some(parent_actor)));
    let snow_var = world.vm.space.alloc(var_obj_cls, "SnowVar", Some(main_seq), Origin::Runtime).unwrap();
    set_prop(&mut world.vm, snow_var, "ObjValue", Value::Object(Some(snow_actor)));

    // 1. SeqAct_ToggleHidden (UnHide InterpActor_30)
    let toggle_hidden_op = world
        .vm
        .space
        .alloc(toggle_hidden_cls, "SeqAct_ToggleHidden_0", Some(main_seq), Origin::Runtime)
        .unwrap();
    set_prop(
        &mut world.vm,
        toggle_hidden_op,
        "InputLinks",
        Value::array(vec![
            Value::structure(in_link_ty, vec![Value::Str("Hide".into()), Value::Bool(false)]),
            Value::structure(in_link_ty, vec![Value::Str("UnHide".into()), Value::Bool(false)]),
        ]),
    );
    set_prop(
        &mut world.vm,
        toggle_hidden_op,
        "VariableLinks",
        Value::array(vec![Value::structure(
            var_link_ty,
            vec![Value::Str("Target".into()), Value::array(vec![Value::Object(Some(shovel_var))])],
        )]),
    );

    // 2. SeqAct_AttachToActor (attach InterpActor_30 to WillowAIPawn_0 on Bone_Hand_R)
    let attach_op = world
        .vm
        .space
        .alloc(attach_cls, "SeqAct_AttachToActor_0", Some(main_seq), Origin::Runtime)
        .unwrap();
    let bone_name_id = world.vm.space.names.intern("Bone_Hand_R");
    set_prop(&mut world.vm, attach_op, "BoneName", Value::Name(bone_name_id));
    set_prop(
        &mut world.vm,
        attach_op,
        "VariableLinks",
        Value::array(vec![
            Value::structure(
                var_link_ty,
                vec![Value::Str("Target".into()), Value::array(vec![Value::Object(Some(parent_var))])],
            ),
            Value::structure(
                var_link_ty,
                vec![Value::Str("Attachment".into()), Value::array(vec![Value::Object(Some(shovel_var))])],
            ),
        ]),
    );

    // 3. SeqAct_ToggleCinematicMode & SeqAct_ToggleInput
    let cine_op = world
        .vm
        .space
        .alloc(cine_cls, "SeqAct_ToggleCinematicMode_0", Some(main_seq), Origin::Runtime)
        .unwrap();
    set_prop(
        &mut world.vm,
        cine_op,
        "InputLinks",
        Value::array(vec![
            Value::structure(in_link_ty, vec![Value::Str("Enable".into()), Value::Bool(false)]),
            Value::structure(in_link_ty, vec![Value::Str("Disable".into()), Value::Bool(false)]),
            Value::structure(in_link_ty, vec![Value::Str("Toggle".into()), Value::Bool(false)]),
        ]),
    );
    let input_op = world
        .vm
        .space
        .alloc(input_cls, "SeqAct_ToggleInput_0", Some(main_seq), Origin::Runtime)
        .unwrap();
    set_prop(
        &mut world.vm,
        input_op,
        "InputLinks",
        Value::array(vec![
            Value::structure(in_link_ty, vec![Value::Str("Turn On".into()), Value::Bool(false)]),
            Value::structure(in_link_ty, vec![Value::Str("Turn Off".into()), Value::Bool(false)]),
            Value::structure(in_link_ty, vec![Value::Str("Toggle".into()), Value::Bool(false)]),
        ]),
    );

    // 4. SeqAct_ApplyBehavior with Behavior_ChangeInstanceDataSwitch (ShovelSwitch = 1 -> 0)
    let sw_on = world
        .vm
        .space
        .alloc(behavior_switch_cls, "Behavior_ChangeInstanceDataSwitch_On", None, Origin::Runtime)
        .unwrap();
    let sw_name_id = world.vm.space.names.intern("ShovelSwitch");
    set_prop(&mut world.vm, sw_on, "SwitchName", Value::Name(sw_name_id));
    set_prop(&mut world.vm, sw_on, "NewValue", Value::Int(1));
    let sw_off = world
        .vm
        .space
        .alloc(behavior_switch_cls, "Behavior_ChangeInstanceDataSwitch_Off", None, Origin::Runtime)
        .unwrap();
    set_prop(&mut world.vm, sw_off, "SwitchName", Value::Name(sw_name_id));
    set_prop(&mut world.vm, sw_off, "NewValue", Value::Int(0));

    let apply_op = world
        .vm
        .space
        .alloc(apply_behavior_cls, "SeqAct_ApplyBehavior_0", Some(main_seq), Origin::Runtime)
        .unwrap();
    set_prop(
        &mut world.vm,
        apply_op,
        "Behaviors",
        Value::array(vec![Value::Object(Some(sw_on)), Value::Object(Some(sw_off))]),
    );
    set_prop(
        &mut world.vm,
        apply_op,
        "VariableLinks",
        Value::array(vec![Value::structure(
            var_link_ty,
            vec![Value::Str("Target".into()), Value::array(vec![Value::Object(Some(parent_var))])],
        )]),
    );

    // 5. Matinee InterpTrackVisibility unhiding InterpActor_38 at t = 0.25 s.
    let vis_track = world
        .vm
        .space
        .alloc(vis_track_cls, "InterpTrackVisibility_0", None, Origin::Runtime)
        .unwrap();
    set_prop(&mut world.vm, vis_track, "bFireEventsWhenForwards", Value::Bool(true));
    set_prop(
        &mut world.vm,
        vis_track,
        "VisibilityTrack",
        Value::array(vec![Value::structure(
            vis_key_ty,
            vec![
                Value::Float(0.25),
                Value::Byte(1), // EVTA_Show
                Value::Byte(0), // EVTC_Always
            ],
        )]),
    );
    let grp = world
        .vm
        .space
        .alloc(interp_group_cls, "InterpGroup_Snow", None, Origin::Runtime)
        .unwrap();
    let grp_name_id = world.vm.space.names.intern("SnowClump");
    set_prop(&mut world.vm, grp, "GroupName", Value::Name(grp_name_id));
    set_prop(&mut world.vm, grp, "InterpTracks", Value::array(vec![Value::Object(Some(vis_track))]));
    let idata = world
        .vm
        .space
        .alloc(interp_data_cls, "InterpData_Snow", Some(main_seq), Origin::Runtime)
        .unwrap();
    set_prop(&mut world.vm, idata, "InterpLength", Value::Float(1.0));
    set_prop(&mut world.vm, idata, "InterpGroups", Value::array(vec![Value::Object(Some(grp))]));
    let matinee_op = world
        .vm
        .space
        .alloc(matinee_cls, "SeqAct_Interp_Snow", Some(main_seq), Origin::Runtime)
        .unwrap();
    set_prop(&mut world.vm, matinee_op, "PlayRate", Value::Float(1.0));
    set_prop(&mut world.vm, matinee_op, "bRewindOnPlay", Value::Bool(true));
    set_prop(
        &mut world.vm,
        matinee_op,
        "VariableLinks",
        Value::array(vec![
            Value::structure(
                var_link_ty,
                vec![Value::Str("Data".into()), Value::array(vec![Value::Object(Some(idata))])],
            ),
            Value::structure(
                var_link_ty,
                vec![Value::Str("SnowClump".into()), Value::array(vec![Value::Object(Some(snow_var))])],
            ),
        ]),
    );

    set_prop(
        &mut world.vm,
        main_seq,
        "SequenceObjects",
        Value::array(vec![
            Value::Object(Some(toggle_hidden_op)),
            Value::Object(Some(attach_op)),
            Value::Object(Some(cine_op)),
            Value::Object(Some(input_op)),
            Value::Object(Some(apply_op)),
            Value::Object(Some(matinee_op)),
            Value::Object(Some(idata)),
            Value::Object(Some(shovel_var)),
            Value::Object(Some(parent_var)),
            Value::Object(Some(snow_var)),
        ]),
    );
    world.record_game_sequences([main_seq]).unwrap();

    let mut matinee_inner = MatineeRuntime::default().with_kismet_driven(true);
    matinee_inner.register_op(matinee_op, Start::StartupUnknown { touch: false }, 0);
    let matinee = Rc::new(RefCell::new(matinee_inner));
    let kismet = Rc::new(RefCell::new(KismetRuntime::new(Rc::clone(&matinee), None)));
    kismet.borrow_mut().index_world_sequences(&mut world.vm, &[]);
    install_kismet_runtime(&mut world, Rc::clone(&kismet)).unwrap();

    // Activate all Kismet ops + Matinee Play.
    {
        let mut kr = kismet.borrow_mut();
        kr.activate_op(&mut world.vm, toggle_hidden_op, 1); // UnHide InterpActor_30
        kr.activate_op(&mut world.vm, attach_op, 0);
        kr.activate_op(&mut world.vm, cine_op, 0); // Enable cinematic mode
        kr.activate_op(&mut world.vm, input_op, 1); // Turn Off input -> input_locked = true
        kr.activate_op(&mut world.vm, apply_op, 0); // ShovelSwitch 1 then 0
        kr.activate_op(&mut world.vm, matinee_op, 0); // Play Matinee
    }
    world.tick(0.5).unwrap();

    let out = take_kismet_frame_outputs(&world.vm);
    assert!(
        out.visibility_overrides
            .iter()
            .any(|(p, vis)| p.ends_with("InterpActor_30") && *vis),
        "expected SeqAct_ToggleHidden to export (InterpActor_30, true), got {:?}",
        out.visibility_overrides
    );
    assert!(
        out.visibility_overrides
            .iter()
            .any(|(p, vis)| p.ends_with("InterpActor_38") && *vis),
        "expected Matinee InterpTrackVisibility to export (InterpActor_38, true), got {:?}",
        out.visibility_overrides
    );
    assert_eq!(out.attachment_cmds.len(), 1);
    assert!(out.attachment_cmds[0].target_actor.ends_with("InterpActor_30"));
    assert!(out.attachment_cmds[0].parent_actor.ends_with("WillowAIPawn_0"));
    assert_eq!(
        out.attachment_cmds[0].bone_or_socket.as_deref(),
        Some("Bone_Hand_R")
    );
    assert!(!out.attachment_cmds[0].detach);
    assert_eq!(out.switch_cmds.len(), 2);
    assert_eq!(out.switch_cmds[0].switch_name, "ShovelSwitch");
    assert_eq!(out.switch_cmds[0].new_value, 1);
    assert_eq!(out.switch_cmds[1].switch_name, "ShovelSwitch");
    assert_eq!(out.switch_cmds[1].new_value, 0);
    assert_eq!(out.cinematic_mode, Some(true));
    assert_eq!(out.input_locked, Some(true));

    // Toggle cinematic off & input back on.
    {
        let mut kr = kismet.borrow_mut();
        kr.activate_op(&mut world.vm, cine_op, 1); // Disable
        kr.activate_op(&mut world.vm, input_op, 0); // Turn On -> input_locked = false
    }
    world.tick(0.05).unwrap();
    let out2 = take_frame_outputs(&world.vm);
    assert_eq!(out2.cinematic_mode, Some(false));
    assert_eq!(out2.input_locked, Some(false));
}

#[test]
fn kismet_matinee_visibility_preserves_same_tick_causality_and_multi_tick_buffering() {
    let mut space = ObjectSpace::new();
    let obj_cls = add_class(&mut space, "Core.Object", None, &[]);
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
    let actor_cls = add_class(
        &mut space,
        "Engine.Actor",
        Some(obj_cls),
        &[
            ("bHidden", PropKind::Bool),
            ("bNetDirty", PropKind::Bool),
            ("bDeleteMe", PropKind::Bool),
            ("LifeSpan", PropKind::Float),
            ("TickGroup", PropKind::Byte { enum_: None }),
            ("Physics", PropKind::Byte { enum_: Some(physics_enum) }),
            ("Role", PropKind::Byte { enum_: None }),
            ("RemoteRole", PropKind::Byte { enum_: None }),
        ],
    );
    let world_info_cls = add_class(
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
    let seq_obj_cls = add_class(&mut space, "Engine.SequenceObject", Some(obj_cls), &[]);
    let out_target_ty = add_struct(
        &mut space,
        "Engine.SequenceOp.SeqOpOutputInputLink",
        &[
            ("LinkedOp", PropKind::Object { class: obj_cls }),
            ("InputLinkIdx", PropKind::Int),
        ],
    );
    let out_link_ty = add_struct(
        &mut space,
        "Engine.SequenceOp.SeqOpOutputLink",
        &[
            ("LinkDesc", PropKind::Str),
            ("Links", PropKind::Array(Box::new(PropKind::Struct(out_target_ty)))),
            ("bDisabled", PropKind::Bool),
            ("ActivateDelay", PropKind::Float),
        ],
    );
    let in_link_ty = add_struct(
        &mut space,
        "Engine.SequenceOp.SeqOpInputLink",
        &[("LinkDesc", PropKind::Str), ("bDisabled", PropKind::Bool)],
    );
    let var_link_ty = add_struct(
        &mut space,
        "Engine.SequenceOp.SeqVarLink",
        &[
            ("LinkDesc", PropKind::Str),
            (
                "LinkedVariables",
                PropKind::Array(Box::new(PropKind::Object { class: obj_cls })),
            ),
        ],
    );
    let seq_op_cls = add_class(
        &mut space,
        "Engine.SequenceOp",
        Some(seq_obj_cls),
        &[
            ("InputLinks", PropKind::Array(Box::new(PropKind::Struct(in_link_ty)))),
            ("OutputLinks", PropKind::Array(Box::new(PropKind::Struct(out_link_ty)))),
            ("VariableLinks", PropKind::Array(Box::new(PropKind::Struct(var_link_ty)))),
        ],
    );
    let seq_cls = add_class(
        &mut space,
        "Engine.Sequence",
        Some(seq_op_cls),
        &[(
            "SequenceObjects",
            PropKind::Array(Box::new(PropKind::Object { class: obj_cls })),
        )],
    );
    let var_obj_cls = add_class(
        &mut space,
        "Engine.SeqVar_Object",
        Some(seq_obj_cls),
        &[("ObjValue", PropKind::Object { class: obj_cls })],
    );
    let toggle_hidden_cls = add_class(&mut space, "Engine.SeqAct_ToggleHidden", Some(seq_op_cls), &[]);
    let vis_key_ty = add_struct(
        &mut space,
        "Engine.InterpTrackVisibility.VisibilityTrackKey",
        &[
            ("Time", PropKind::Float),
            ("Action", PropKind::Byte { enum_: None }),
            ("ActiveCondition", PropKind::Byte { enum_: None }),
        ],
    );
    let vis_track_cls = add_class(
        &mut space,
        "Engine.InterpTrackVisibility",
        Some(obj_cls),
        &[
            ("VisibilityTrack", PropKind::Array(Box::new(PropKind::Struct(vis_key_ty)))),
            ("bFireEventsWhenForwards", PropKind::Bool),
            ("bFireEventsWhenBackwards", PropKind::Bool),
            ("bFireEventsWhenJumpingForwards", PropKind::Bool),
            ("bIsDisabled", PropKind::Bool),
        ],
    );
    let ev_key_ty = add_struct(
        &mut space,
        "Engine.InterpTrackEvent.EventTrackKey",
        &[("Time", PropKind::Float), ("EventName", PropKind::Name)],
    );
    let ev_track_cls = add_class(
        &mut space,
        "Engine.InterpTrackEvent",
        Some(obj_cls),
        &[
            ("EventTrack", PropKind::Array(Box::new(PropKind::Struct(ev_key_ty)))),
            ("bFireEventsWhenForwards", PropKind::Bool),
            ("bFireEventsWhenBackwards", PropKind::Bool),
            ("bFireEventsWhenJumpingForwards", PropKind::Bool),
            ("bIsDisabled", PropKind::Bool),
        ],
    );
    let interp_group_cls = add_class(
        &mut space,
        "Engine.InterpGroup",
        Some(obj_cls),
        &[
            ("GroupName", PropKind::Name),
            (
                "InterpTracks",
                PropKind::Array(Box::new(PropKind::Object { class: obj_cls })),
            ),
        ],
    );
    let interp_data_cls = add_class(
        &mut space,
        "Engine.InterpData",
        Some(seq_obj_cls),
        &[
            ("InterpLength", PropKind::Float),
            (
                "InterpGroups",
                PropKind::Array(Box::new(PropKind::Object { class: obj_cls })),
            ),
        ],
    );
    let matinee_cls = add_class(
        &mut space,
        "Engine.SeqAct_Interp",
        Some(seq_op_cls),
        &[
            ("PlayRate", PropKind::Float),
            ("Position", PropKind::Float),
            ("bIsPlaying", PropKind::Bool),
            ("bPaused", PropKind::Bool),
            ("bReversePlayback", PropKind::Bool),
            ("bLooping", PropKind::Bool),
            ("bRewindOnPlay", PropKind::Bool),
        ],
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
    world.actors().borrow_mut().place_world_info(wi).unwrap();

    let main_seq = world.vm.space.alloc(seq_cls, "Main_Sequence", None, Origin::Runtime).unwrap();
    let prop_actor = world.vm.space.alloc(actor_cls, "InterpActor_Causal", None, Origin::Runtime).unwrap();
    set_prop(&mut world.vm, prop_actor, "bHidden", Value::Bool(false));
    let delay_actor = world.vm.space.alloc(actor_cls, "InterpActor_Tick1", None, Origin::Runtime).unwrap();
    set_prop(&mut world.vm, delay_actor, "bHidden", Value::Bool(true));

    let prop_var = world.vm.space.alloc(var_obj_cls, "PropVar", Some(main_seq), Origin::Runtime).unwrap();
    set_prop(&mut world.vm, prop_var, "ObjValue", Value::Object(Some(prop_actor)));
    let delay_var = world.vm.space.alloc(var_obj_cls, "DelayVar", Some(main_seq), Origin::Runtime).unwrap();
    set_prop(&mut world.vm, delay_var, "ObjValue", Value::Object(Some(delay_actor)));

    // (a) Matinee 1 fires Hide at t = 0.02 AND an InterpTrackEvent("AfterHide") at t = 0.02
    //     whose OutputLink triggers Kismet `SeqAct_ToggleHidden` (`UnHide`) in the EXACT SAME TICK!
    let vis_hide = world.vm.space.alloc(vis_track_cls, "VisHideAt002", None, Origin::Runtime).unwrap();
    set_prop(&mut world.vm, vis_hide, "bFireEventsWhenForwards", Value::Bool(true));
    set_prop(
        &mut world.vm,
        vis_hide,
        "VisibilityTrack",
        Value::array(vec![Value::structure(
            vis_key_ty,
            vec![
                Value::Float(0.02),
                Value::Byte(0), // EVTA_Hide
                Value::Byte(0), // EVTC_Always
            ],
        )]),
    );
    let ev_after_hide = world.vm.space.alloc(ev_track_cls, "EvAfterHide", None, Origin::Runtime).unwrap();
    let ev_name_id = world.vm.space.names.intern("AfterHide");
    set_prop(&mut world.vm, ev_after_hide, "bFireEventsWhenForwards", Value::Bool(true));
    set_prop(
        &mut world.vm,
        ev_after_hide,
        "EventTrack",
        Value::array(vec![Value::structure(
            ev_key_ty,
            vec![Value::Float(0.02), Value::Name(ev_name_id)],
        )]),
    );
    let grp1 = world.vm.space.alloc(interp_group_cls, "GrpCausal", None, Origin::Runtime).unwrap();
    let grp1_name = world.vm.space.names.intern("CausalProp");
    set_prop(&mut world.vm, grp1, "GroupName", Value::Name(grp1_name));
    set_prop(
        &mut world.vm,
        grp1,
        "InterpTracks",
        Value::array(vec![Value::Object(Some(vis_hide)), Value::Object(Some(ev_after_hide))]),
    );
    let idata1 = world.vm.space.alloc(interp_data_cls, "IData1", Some(main_seq), Origin::Runtime).unwrap();
    set_prop(&mut world.vm, idata1, "InterpLength", Value::Float(1.0));
    set_prop(&mut world.vm, idata1, "InterpGroups", Value::array(vec![Value::Object(Some(grp1))]));
    let unhide_op = world.vm.space.alloc(toggle_hidden_cls, "KismetUnHide", Some(main_seq), Origin::Runtime).unwrap();
    set_prop(
        &mut world.vm,
        unhide_op,
        "InputLinks",
        Value::array(vec![
            Value::structure(in_link_ty, vec![Value::Str("Hide".into()), Value::Bool(false)]),
            Value::structure(in_link_ty, vec![Value::Str("UnHide".into()), Value::Bool(false)]),
        ]),
    );
    set_prop(
        &mut world.vm,
        unhide_op,
        "VariableLinks",
        Value::array(vec![Value::structure(
            var_link_ty,
            vec![Value::Str("Target".into()), Value::array(vec![Value::Object(Some(prop_var))])],
        )]),
    );
    let matinee_hide_op = world.vm.space.alloc(matinee_cls, "MatineeHide", Some(main_seq), Origin::Runtime).unwrap();
    set_prop(&mut world.vm, matinee_hide_op, "PlayRate", Value::Float(1.0));
    set_prop(&mut world.vm, matinee_hide_op, "bRewindOnPlay", Value::Bool(true));
    set_prop(
        &mut world.vm,
        matinee_hide_op,
        "OutputLinks",
        Value::array(vec![Value::structure(
            out_link_ty,
            vec![
                Value::Str("AfterHide".into()),
                Value::array(vec![Value::structure(
                    out_target_ty,
                    vec![Value::Object(Some(unhide_op)), Value::Int(1)],
                )]),
                Value::Bool(false),
                Value::Float(0.0),
            ],
        )]),
    );
    set_prop(
        &mut world.vm,
        matinee_hide_op,
        "VariableLinks",
        Value::array(vec![
            Value::structure(
                var_link_ty,
                vec![Value::Str("Data".into()), Value::array(vec![Value::Object(Some(idata1))])],
            ),
            Value::structure(
                var_link_ty,
                vec![Value::Str("CausalProp".into()), Value::array(vec![Value::Object(Some(prop_var))])],
            ),
        ]),
    );

    // (b) Matinee 2 fires Show at t = 0.25 on tick 1; tick 2 runs before `take_frame_outputs()`.
    let vis_show = world.vm.space.alloc(vis_track_cls, "VisShowTick1", None, Origin::Runtime).unwrap();
    set_prop(&mut world.vm, vis_show, "bFireEventsWhenForwards", Value::Bool(true));
    set_prop(
        &mut world.vm,
        vis_show,
        "VisibilityTrack",
        Value::array(vec![Value::structure(
            vis_key_ty,
            vec![
                Value::Float(0.25),
                Value::Byte(1), // EVTA_Show
                Value::Byte(0), // EVTC_Always
            ],
        )]),
    );
    let grp2 = world.vm.space.alloc(interp_group_cls, "GrpTick1", None, Origin::Runtime).unwrap();
    let grp2_name = world.vm.space.names.intern("Tick1Prop");
    set_prop(&mut world.vm, grp2, "GroupName", Value::Name(grp2_name));
    set_prop(&mut world.vm, grp2, "InterpTracks", Value::array(vec![Value::Object(Some(vis_show))]));
    let idata2 = world.vm.space.alloc(interp_data_cls, "IData2", Some(main_seq), Origin::Runtime).unwrap();
    set_prop(&mut world.vm, idata2, "InterpLength", Value::Float(1.0));
    set_prop(&mut world.vm, idata2, "InterpGroups", Value::array(vec![Value::Object(Some(grp2))]));
    let matinee_show_op = world.vm.space.alloc(matinee_cls, "MatineeShow", Some(main_seq), Origin::Runtime).unwrap();
    set_prop(&mut world.vm, matinee_show_op, "PlayRate", Value::Float(1.0));
    set_prop(&mut world.vm, matinee_show_op, "bRewindOnPlay", Value::Bool(true));
    set_prop(
        &mut world.vm,
        matinee_show_op,
        "VariableLinks",
        Value::array(vec![
            Value::structure(
                var_link_ty,
                vec![Value::Str("Data".into()), Value::array(vec![Value::Object(Some(idata2))])],
            ),
            Value::structure(
                var_link_ty,
                vec![Value::Str("Tick1Prop".into()), Value::array(vec![Value::Object(Some(delay_var))])],
            ),
        ]),
    );

    set_prop(
        &mut world.vm,
        main_seq,
        "SequenceObjects",
        Value::array(vec![
            Value::Object(Some(matinee_hide_op)),
            Value::Object(Some(unhide_op)),
            Value::Object(Some(matinee_show_op)),
            Value::Object(Some(idata1)),
            Value::Object(Some(idata2)),
            Value::Object(Some(prop_var)),
            Value::Object(Some(delay_var)),
        ]),
    );
    world.record_game_sequences([main_seq]).unwrap();

    let mut matinee_inner = MatineeRuntime::default().with_kismet_driven(true);
    matinee_inner.register_op(matinee_hide_op, Start::StartupUnknown { touch: false }, 0);
    matinee_inner.register_op(matinee_show_op, Start::StartupUnknown { touch: false }, 0);
    let matinee = Rc::new(RefCell::new(matinee_inner));
    let kismet = Rc::new(RefCell::new(KismetRuntime::new(Rc::clone(&matinee), None)));
    kismet.borrow_mut().index_world_sequences(&mut world.vm, &[]);
    install_kismet_runtime(&mut world, Rc::clone(&kismet)).unwrap();

    // Activate Matinee Hide: on tick(0.05), Matinee crosses t=0.02 -> emits Hide (false) AND
    // fires AfterHide -> KismetUnHide emits UnHide (true) in the EXACT SAME TICK!
    kismet.borrow_mut().activate_op(&mut world.vm, matinee_hide_op, 0);
    world.tick(0.05).unwrap();
    let out_causal = take_kismet_frame_outputs(&world.vm);
    let causal_seq: Vec<bool> = out_causal
        .visibility_overrides
        .iter()
        .filter(|(p, _)| p.ends_with("InterpActor_Causal"))
        .map(|(_, v)| *v)
        .collect();
    assert_eq!(
        causal_seq,
        vec![false, true],
        "same-tick Matinee Hide then Kismet UnHide must preserve [false, true] causality, got {:?}",
        out_causal.visibility_overrides
    );
    let mut scene = Scene::empty("Causal_P", SceneAssets::new(PathBuf::new()));
    let k_causal = ExportKey { level: 0, export: 1 };
    scene.placements.insert(
        k_causal,
        Placement {
            path: "TheWorld.PersistentLevel.InterpActor_Causal.StaticMeshComponent_0".into(),
            owner_class: "Engine.InterpActor".into(),
            mesh: "Prop.Mesh".into(),
            pose: Pose::Attached {
                actor: ActorPose {
                    location: [0.0; 3],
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
            hidden: HiddenFlags {
                hidden_game: false,
                owner_hidden: false,
            },
            materials: Vec::new(),
        },
    );
    assert_eq!(
        resolve_visibility_overrides_to_scene_keys(&scene, &out_causal.visibility_overrides),
        vec![(k_causal, true)],
        "final resolved visibility after Matinee Hide -> Kismet UnHide must be visible == true"
    );

    // (b) Activate Matinee Show (fires at t=0.25), run TWO ticks before draining `take_frame_outputs()`.
    kismet.borrow_mut().activate_op(&mut world.vm, matinee_show_op, 0);
    world.tick(0.30).unwrap(); // Tick 1 crosses t=0.25 -> emits (InterpActor_Tick1, true)
    world.tick(0.30).unwrap(); // Tick 2 must NOT drop Tick 1's undrained visibility override!
    let out_multi = take_kismet_frame_outputs(&world.vm);
    assert!(
        out_multi
            .visibility_overrides
            .iter()
            .any(|(p, vis)| p.ends_with("InterpActor_Tick1") && *vis),
        "calling tick() twice before take_frame_outputs() must preserve tick 1's Matinee visibility override, got {:?}",
        out_multi.visibility_overrides
    );
}

// =================================================================================================
// 5. Real-Install Proofs (`#[ignore = "requires local BL2 install"]`)
// =================================================================================================

fn find_installed_cooked() -> PathBuf {
    if let Ok(env_dir) = std::env::var("BL2_COOKED") {
        let p = PathBuf::from(env_dir);
        if p.is_dir() {
            return p;
        }
    }
    let candidates = [
        r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
        r"D:\SteamLibrary\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
    ];
    for c in candidates {
        let p = PathBuf::from(c);
        if p.is_dir() {
            return p;
        }
    }
    panic!("local BL2 CookedPCConsole install required (set BL2_COOKED)");
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_glacial_p_interp_actor_30_retention_and_claptrap_intro_switches_and_unhide() {
    let cooked = find_installed_cooked();

    // 1. Verify Scene::load retains InterpActor_30 (Prop_Tools.Meshes.Shovel_Collision) with initially_hidden == true.
    let mut defs = DefStore::open(
        cooked.clone(),
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .expect("DefStore::open");
    let mut space = ObjectSpace::new();
    let map = PackageName::parse("Glacial_P").unwrap();
    let scene = Scene::load(&mut defs, &mut space, &SceneAssets::new(&cooked), &map)
        .expect("Glacial_P Scene::load");

    let shovel_matches = scene.find_placements_for_actor("TheWorld.PersistentLevel.InterpActor_30");
    assert!(
        !shovel_matches.is_empty(),
        "Glacial_P must retain TheWorld.PersistentLevel.InterpActor_30 in scene.placements"
    );
    let (shovel_key, shovel_placement) = shovel_matches[0];
    assert!(
        shovel_placement.initially_hidden(),
        "InterpActor_30 must start initially_hidden == true"
    );
    assert!(
        shovel_placement.is_dynamic_initially_hidden(),
        "InterpActor_30 must be flagged is_dynamic_initially_hidden == true"
    );
    assert!(
        shovel_placement.mesh.to_ascii_lowercase().contains("shovel_collision"),
        "expected Prop_Tools.Meshes.Shovel_Collision on InterpActor_30, got {}",
        shovel_placement.mesh
    );

    // 2. Run real Glacial_P World + KismetRuntime ClaptrapIntro and verify ShovelSwitch 1 -> 0
    //    AND SeqAct_ToggleHidden_0 unhiding InterpActor_30!
    let (mut world, _summary) =
        build_installed(cooked.clone(), "Glacial_P".to_string(), ParityMode::Off)
            .expect("Glacial_P build_installed");
    let kismet_rc = kismet_runtime_of(&world.vm).expect("KismetRuntime installed on Glacial_P");

    let intro_seqs = kismet_rc.borrow().find_subsequences_by_name("ClaptrapIntro");
    assert!(
        !intro_seqs.is_empty(),
        "Glacial_P must index ClaptrapIntro subsequence"
    );
    for &seq in &intro_seqs {
        kismet_rc
            .borrow_mut()
            .activate_subsequence(&mut world.vm, seq, "");
    }
    // Trigger any ops inside ClaptrapIntro that start the shovel switch / toggle hidden chain
    // as well as stepping the full sequence timeline cleanly through t = 30.0 s.
    let mut all_switches = Vec::new();
    let mut all_vis = Vec::new();
    let mut saw_cinematic = false;

    for _step in 0..600 {
        world.tick(0.05).expect("Glacial_P tick");
        let out = take_kismet_frame_outputs(&world.vm);
        if out.cinematic_mode.is_some() {
            saw_cinematic = true;
        }
        all_switches.extend(out.switch_cmds);
        all_vis.extend(out.visibility_overrides);
    }

    println!(
        "[real_install Glacial_P] shovel_key={shovel_key:?} mesh={} switches={} vis_overrides={} saw_cinematic={}",
        shovel_placement.mesh,
        all_switches.len(),
        all_vis.len(),
        saw_cinematic
    );
    for sw in &all_switches {
        println!("  switch: actor={} {}={}", sw.actor_path, sw.switch_name, sw.new_value);
    }
    for (p, vis) in &all_vis {
        println!("  vis: actor={p} visible={vis}");
    }

    let has_shovel_on = all_switches
        .iter()
        .any(|s| s.switch_name.eq_ignore_ascii_case("ShovelSwitch") && s.new_value == 1);
    let has_shovel_off = all_switches
        .iter()
        .any(|s| s.switch_name.eq_ignore_ascii_case("ShovelSwitch") && s.new_value == 0);
    let has_interp30_unhide = all_vis
        .iter()
        .any(|(p, vis)| p.to_ascii_lowercase().ends_with("interpactor_30") && *vis);

    assert!(
        has_shovel_on,
        "ClaptrapIntro must emit Behavior_ChangeInstanceDataSwitch ShovelSwitch = 1"
    );
    assert!(
        has_shovel_off,
        "ClaptrapIntro must emit Behavior_ChangeInstanceDataSwitch ShovelSwitch = 0 at shovel plant"
    );
    assert!(
        has_interp30_unhide,
        "ClaptrapIntro must unhide InterpActor_30 via SeqAct_ToggleHidden_0"
    );
    let resolved = resolve_visibility_overrides_to_scene_keys(&scene, &all_vis);
    assert!(
        resolved.contains(&(shovel_key, true)),
        "resolved scene keys must contain (InterpActor_30 key, true)"
    );
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_glacial_dynamic_anim_notify_ak_events_and_look_at_controls() {
    let cooked = find_installed_cooked();
    let pkg_path = install::resolve_or_join(&cooked, "Glacial_Dynamic.upk")
        .expect("Glacial_Dynamic.upk required");
    let pkg = Package::load(&pkg_path).expect("load Glacial_Dynamic.upk");

    // 1. Extract cooked AnimNotify_AkEvents from Anim_Glacial.Anim_Glacial_Claptrap.
    let notify_map = extract_anim_set_ak_notifies(&pkg, "Anim_Glacial.Anim_Glacial_Claptrap");
    let intro_speech = notify_map
        .get("claptrap_introduction")
        .expect("Claptrap_Introduction notifies present");
    let intro_dig = notify_map
        .get("claptrapintro")
        .expect("ClaptrapIntro notifies present");

    println!(
        "[real_install Glacial_Dynamic] Claptrap_Introduction notifies={} ClaptrapIntro notifies={}",
        intro_speech.len(),
        intro_dig.len()
    );
    assert_eq!(
        intro_speech.len(),
        14,
        "expected all 14 AnimNotify_AkEvents on Claptrap_Introduction, got {:?}",
        intro_speech
    );
    assert_eq!(
        intro_dig.len(),
        5,
        "expected all 5 shovel-hit AnimNotify_AkEvents on ClaptrapIntro, got {:?}",
        intro_dig
    );

    // 2. Load real Glacial_P story cast into StoryActorLayer and prove edge-triggered playback!
    let cast = load_story_cast_for_map(&cooked, "Glacial_P", &[StoryActorArchetype::Claptrap]);
    let claptrap = cast.get(&StoryActorArchetype::Claptrap).expect("Claptrap loaded");
    let dig_clip = claptrap.clips.get(&StoryAnimRole::IntroDig).expect("IntroDig clip");
    let speech_clip = claptrap
        .clips
        .get(&StoryAnimRole::IntroSpeech)
        .expect("IntroSpeech clip");
    assert_eq!(dig_clip.ak_notifies.len(), 5);
    assert_eq!(speech_clip.ak_notifies.len(), 14);
    let dig_dur = dig_clip.duration_sec;
    let speech_dur = speech_clip.duration_sec;

    let mut layer = StoryActorLayer::new();
    layer.ingest_loaded_cast(cast);

    // Step ClaptrapIntro (IntroDig) from t=0 to end: must emit all 5 shovel hits cleanly!
    let mut inst = StoryActorDrawInstance::new(
        "claptrap_intro",
        StoryActorArchetype::Claptrap,
        [43990.0, 31220.0, 7660.0],
        0.0,
    );
    inst.anim_role = StoryAnimRole::IntroDig;
    inst.anim_time_sec = 0.0;
    layer.evaluate_cpu_frame(&[inst.clone()], Some(0.0));
    assert!(
        layer.take_anim_notify_audio_events().is_empty(),
        "dt == 0 must emit 0 events"
    );

    let mut dig_events = Vec::new();
    let step = 0.05f32;
    let mut t = 0.0f32;
    while t < dig_dur - 0.01 {
        t = (t + step).min(dig_dur - 0.001);
        inst.anim_time_sec = t;
        layer.evaluate_cpu_frame(&[inst.clone()], Some(step));
        dig_events.extend(layer.take_anim_notify_audio_events());
    }
    assert_eq!(
        dig_events.len(),
        5,
        "StoryActorLayer must edge-trigger all 5 ClaptrapIntro shovel hits, got {:?}",
        dig_events
    );

    // Switch to Claptrap_Introduction (IntroSpeech): must emit all 14 notifies!
    inst.anim_role = StoryAnimRole::IntroSpeech;
    inst.anim_time_sec = 0.0;
    layer.evaluate_cpu_frame(&[inst.clone()], Some(0.0));
    assert!(layer.take_anim_notify_audio_events().is_empty());

    let mut speech_events = Vec::new();
    let mut t2 = 0.0f32;
    while t2 < speech_dur - 0.01 {
        t2 = (t2 + step).min(speech_dur - 0.001);
        inst.anim_time_sec = t2;
        layer.evaluate_cpu_frame(&[inst.clone()], Some(step));
        speech_events.extend(layer.take_anim_notify_audio_events());
    }
    assert_eq!(
        speech_events.len(),
        14,
        "StoryActorLayer must edge-trigger all 14 Claptrap_Introduction notifies, got {:?}",
        speech_events
    );

    // 3. Extract cooked WillowSkelControl_LookAtActor from AnimTree_PrimalBeastShared!
    let controls = extract_look_at_controls_from_package(&pkg, Some("AnimTree_PrimalBeastShared"));
    println!("[real_install Glacial_Dynamic] PrimalBeast LookAt controls={controls:?}");
    assert!(
        !controls.is_empty(),
        "expected cooked WillowSkelControl_LookAtActor on AnimTree_PrimalBeastShared"
    );
    assert_eq!(controls[0].look_at_axis, LookAtAxis::Z);
    assert!(controls[0].invert_look_at_axis);
}
