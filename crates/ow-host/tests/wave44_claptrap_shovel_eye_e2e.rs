//! Wave 44 Opening Fix #3 pure-CPU synthetic E2E verification:
//! Claptrap pinpoint emerald-cyan antenna orb, always-clear sighted eye anchor & flare,
//! natural non-snapping `SkelControlLookAt` (`Bone_Body` + `Bone_Lens`), Act 2 `IntroSpeech`
//! `Echo_Communicator` preservation, late-attaching Kismet `InterpActor_30` shovel lockstep,
//! and smooth Act 1 -> Act 2 camera pitch framing that yields immediately to player mouse input.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//! Clean-room synthetic fixtures only (AGENTS.md rules 1, 7, 9; zero `wgpu`, zero game payloads).
//! All host calibrations and framing heuristics remain **`UNVERIFIED`** in the running game.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use ow_assets::animation::BoundClip;
use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkinSection, SkinVertex, SkeletalMesh};
use ow_assets::story_cast::{StoryActorArchetype, StoryAnimRole, StoryHeldPropKind};
use ow_core::DetMap;
use ow_core::num::sqrt_f64;
use ow_core::units::Rotator;
use ow_host::anim::pawns::WorldPawnSnapshot;
use ow_host::anim::pose::Skeleton;
use ow_host::anim::tree::data::{LookAtAxis, SkelControlLookAtSpec};
use ow_host::down::{DownConfig, DownConstraints, DownPhase};
use ow_host::early_campaign::OPENING_ACT1_DURATION_SEC;
use ow_host::movement::collide::{Brush, CollisionWorld};
use ow_host::movement::mover::{MovementParams, Mover};
use ow_host::play::world_sync::{GameplayStep, GameplayStepReply, GameplayStepRequest};
use ow_host::play::{ActionBridge, PlayStats, PlayWorld};
use ow_host::sim::{HostCommand, HudSnapshot, PlayInput, Simulation, Snapshot, UiSnapshot};
use ow_host::story_actors::{
    CLAPTRAP_ANTENNA_BEACON_RADIUS_UU, CLAPTRAP_ANTENNA_FLARE_ALPHA,
    CLAPTRAP_ANTENNA_FLARE_COLOR_RGB, CLAPTRAP_ANTENNA_FLARE_RADIUS_UU, CLAPTRAP_EYE_FLARE_ALPHA,
    CLAPTRAP_EYE_FLARE_RADIUS_UU, StoryActorDrawInstance, StoryActorLayer,
    default_look_at_controls_for_skeleton, locate_claptrap_eye_anchor,
};
use ow_host::world::WorldFrame;
use ow_host::world::kismet_runtime::KismetSwitchCommand;

/// Exact 60 Hz step duration strictly >= `step_seconds()` (`f32(1/60)`) so every `step()` call
/// executes one deterministic fixed simulation tick cleanly.
const FIXED_TICK_DT: Duration = Duration::from_nanos(16_666_668);

fn make_glacial_play_world() -> PlayWorld {
    // Synthetic flat floor slab at Z = 0 so the pawn stands grounded without any game geometry.
    let floor_corners = [
        [-2000.0, -2000.0, -64.0],
        [2000.0, -2000.0, -64.0],
        [2000.0, 2000.0, -64.0],
        [-2000.0, 2000.0, -64.0],
        [-2000.0, -2000.0, 0.0],
        [2000.0, -2000.0, 0.0],
        [2000.0, 2000.0, 0.0],
        [-2000.0, 2000.0, 0.0],
    ];
    let floor = Brush::from_hull(&floor_corners, &[], 0).expect("synthetic floor brush");
    let world = CollisionWorld::new(vec![floor]);
    let mover = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 80.0], Rotator::default());
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    PlayWorld::new(world, mover, None, stats)
        .with_action_bridge(ActionBridge::default())
        .with_map_name("Glacial_P")
}

fn step_ticks(world: &mut PlayWorld, ticks: usize) -> Snapshot {
    let mut last = world
        .step(&[], FIXED_TICK_DT)
        .expect("initial Glacial_P simulation step");
    for _ in 1..ticks {
        last = world
            .step(&[], FIXED_TICK_DT)
            .expect("Glacial_P simulation step");
    }
    last
}

struct LateKismetShovelMock {
    emitted_conflict: bool,
    emit_hide_interp_30: bool,
    emit_shovel_switch_one: bool,
}

impl LateKismetShovelMock {
    fn new(emit_hide_interp_30: bool, emit_shovel_switch_one: bool) -> Self {
        Self {
            emitted_conflict: false,
            emit_hide_interp_30,
            emit_shovel_switch_one,
        }
    }
}

impl GameplayStep for LateKismetShovelMock {
    fn step_gameplay(&mut self, req: &GameplayStepRequest) -> GameplayStepReply {
        let mut reply = GameplayStepReply::default();
        reply.world_frame.ticks = req.step;
        reply.kismet_diagnostics.sequences_indexed = 1;
        reply.kismet_diagnostics.ops_indexed = 4;
        reply.kismet_diagnostics.impulses_executed = 1;
        if !self.emitted_conflict {
            self.emitted_conflict = true;
            if self.emit_hide_interp_30 {
                reply.visibility_overrides.push((
                    "TheWorld.PersistentLevel.InterpActor_30".to_string(),
                    false,
                ));
            }
            if self.emit_shovel_switch_one {
                let mut cmd = KismetSwitchCommand::default();
                cmd.actor_path = "TheWorld.PersistentLevel.Claptrap".to_string();
                cmd.switch_name = "ShovelSwitch".to_string();
                cmd.new_value = 1;
                reply.switch_commands.push(cmd);
            }
        }
        reply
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

#[test]
fn claptrap_antenna_orb_is_crisp_pinpoint_not_giant_sphere() {
    assert!(
        CLAPTRAP_ANTENNA_FLARE_RADIUS_UU <= 6.5 && CLAPTRAP_ANTENNA_FLARE_RADIUS_UU >= 3.5,
        "antenna flare radius must stay a compact pinpoint (<= 6.5 uu), got {CLAPTRAP_ANTENNA_FLARE_RADIUS_UU}"
    );
    assert!(
        (CLAPTRAP_ANTENNA_FLARE_RADIUS_UU - 5.5).abs() < 1e-5,
        "expected calibrated pinpoint antenna flare radius 5.5 uu, got {CLAPTRAP_ANTENNA_FLARE_RADIUS_UU}"
    );
    assert!(
        CLAPTRAP_ANTENNA_BEACON_RADIUS_UU <= 1.2 && CLAPTRAP_ANTENNA_BEACON_RADIUS_UU >= 0.8,
        "antenna beacon core octahedron must stay compact (<= 1.2 uu), got {CLAPTRAP_ANTENNA_BEACON_RADIUS_UU}"
    );
    assert!(
        (0.75..=0.90).contains(&CLAPTRAP_ANTENNA_FLARE_ALPHA),
        "antenna flare alpha must be crisp without washing out, got {CLAPTRAP_ANTENNA_FLARE_ALPHA}"
    );
    let [r, g, b] = CLAPTRAP_ANTENNA_FLARE_COLOR_RGB;
    assert!(
        g > 2.5 && g > r * 15.0 && g > b * 2.5 && b > r * 4.0,
        "antenna flare RGB must be crisp HDR emerald-cyan, got {CLAPTRAP_ANTENNA_FLARE_COLOR_RGB:?}"
    );
}

#[test]
fn claptrap_eye_anchor_clears_convex_lens_dome_and_flare_is_boosted() {
    // 1. Convex lens dome protruding 1.5 uu toward -X in front of its perimeter ring.
    let inf0 = vec![Influence::new(0, 1.0)];
    let dome_neg_x = SkeletalMesh::new(
        vec![Bone::new("Bone_Lens", None, BoneTransform::IDENTITY)],
        vec![
            SkinVertex::new([0.0, -4.0, -4.0], [0.0, 1.0], 0, inf0.clone()),
            SkinVertex::new([0.0, 4.0, -4.0], [1.0, 1.0], 1, inf0.clone()),
            SkinVertex::new([0.0, 4.0, 4.0], [1.0, 0.0], 2, inf0.clone()),
            SkinVertex::new([0.0, -4.0, 4.0], [0.0, 0.0], 3, inf0.clone()),
            SkinVertex::new([-1.5, 0.0, 0.0], [0.5, 0.5], 4, inf0.clone()),
        ],
        vec![0, 1, 4, 1, 2, 4, 2, 3, 4, 3, 0, 4],
        vec![SkinSection::new(0, 0, 4)],
        vec!["Mati_ClapTrapLensScripted".into()],
    );
    let (bone_neg, anchor_neg) =
        locate_claptrap_eye_anchor(&dome_neg_x).expect("convex -X dome eye anchor");
    assert_eq!(bone_neg, 0);
    let clearance_neg_x = -1.5 - anchor_neg[0];
    assert!(
        clearance_neg_x >= 1.5,
        "eye anchor must clear -1.5 uu convex dome apex by >= 1.5 uu along outward -X normal, got anchor={anchor_neg:?} clearance={clearance_neg_x}"
    );

    // 2. Convex lens dome protruding 2.0 uu toward +X (reversed winding).
    let dome_pos_x = SkeletalMesh::new(
        vec![Bone::new("Bone_Lens", None, BoneTransform::IDENTITY)],
        vec![
            SkinVertex::new([0.0, -4.0, -4.0], [0.0, 1.0], 0, inf0.clone()),
            SkinVertex::new([0.0, 4.0, -4.0], [1.0, 1.0], 1, inf0.clone()),
            SkinVertex::new([0.0, 4.0, 4.0], [1.0, 0.0], 2, inf0.clone()),
            SkinVertex::new([0.0, -4.0, 4.0], [0.0, 0.0], 3, inf0.clone()),
            SkinVertex::new([2.0, 0.0, 0.0], [0.5, 0.5], 4, inf0),
        ],
        vec![0, 4, 1, 1, 4, 2, 2, 4, 3, 3, 4, 0],
        vec![SkinSection::new(0, 0, 4)],
        vec!["Mati_ClapTrapLensScripted".into()],
    );
    let (bone_pos, anchor_pos) =
        locate_claptrap_eye_anchor(&dome_pos_x).expect("convex +X dome eye anchor");
    assert_eq!(bone_pos, 0);
    let clearance_pos_x = anchor_pos[0] - 2.0;
    assert!(
        clearance_pos_x >= 1.5,
        "eye anchor must clear +2.0 uu convex dome apex by >= 1.5 uu along outward +X normal, got anchor={anchor_pos:?} clearance={clearance_pos_x}"
    );

    // 3. Boosted sighted eye flare radius & alpha stay unmistakable inside the dark bezel.
    assert!(
        CLAPTRAP_EYE_FLARE_RADIUS_UU >= 4.0 && CLAPTRAP_EYE_FLARE_RADIUS_UU <= 4.8,
        "boosted eye flare radius must stay compact inside bezel (~4.2 uu), got {CLAPTRAP_EYE_FLARE_RADIUS_UU}"
    );
    assert!(
        CLAPTRAP_EYE_FLARE_ALPHA >= 0.80 && CLAPTRAP_EYE_FLARE_ALPHA <= 0.92,
        "boosted eye flare alpha must stay bright (>= 0.80), got {CLAPTRAP_EYE_FLARE_ALPHA}"
    );
}

#[test]
fn claptrap_look_at_tracks_player_smoothly_without_snapping_or_locking_body() {
    let mesh = SkeletalMesh::new(
        vec![
            Bone::new("Bone_ROOT", None, BoneTransform::IDENTITY),
            Bone::new(
                "Bone_Body",
                Some(0),
                BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 30.0]),
            ),
            Bone::new(
                "Bone_Lens",
                Some(1),
                BoneTransform::new([0.0, 0.0, 0.0, 1.0], [8.0, 0.0, 20.0]),
            ),
        ],
        vec![
            SkinVertex::new([-12.0, -12.0, 0.0], [0.0, 0.0], 0, vec![Influence::new(1, 1.0)]),
            SkinVertex::new([12.0, 12.0, 0.0], [1.0, 0.0], 1, vec![Influence::new(1, 1.0)]),
            SkinVertex::new([8.0, 0.0, 55.0], [0.5, 1.0], 2, vec![Influence::new(2, 1.0)]),
        ],
        vec![0, 1, 2],
        vec![SkinSection::new(0, 0, 1)],
        vec!["Mati_ClapTrapBody".into()],
    );
    let skel = Skeleton::new(&mesh).expect("synthetic Claptrap skeleton");
    let defaults = default_look_at_controls_for_skeleton(StoryActorArchetype::Claptrap, &skel);
    assert_eq!(defaults.len(), 2, "expected Bone_Body + Bone_Lens look-at controls");
    let body_ctrl = defaults
        .iter()
        .find(|c| c.bone.eq_ignore_ascii_case("Bone_Body"))
        .expect("Bone_Body control");
    let lens_ctrl = defaults
        .iter()
        .find(|c| c.bone.eq_ignore_ascii_case("Bone_Lens"))
        .expect("Bone_Lens control");
    assert!(
        !body_ctrl.define_up_axis && body_ctrl.control_strength <= 0.30 && body_ctrl.max_angle_deg <= 24.0,
        "Bone_Body must stay gentle un-locked follow-through, got {body_ctrl:?}"
    );
    assert!(
        lens_ctrl.define_up_axis && lens_ctrl.control_strength >= 0.80 && lens_ctrl.max_angle_deg >= 40.0,
        "Bone_Lens must stay primary upright optic tracker, got {lens_ctrl:?}"
    );

    let mk_clip = |name: &str| {
        BoundClip::new(
            name,
            30.0,
            120,
            vec![
                Some(vec![BoneTransform::IDENTITY; 120]),
                Some(vec![BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 30.0]); 120]),
                Some(vec![BoneTransform::new([0.0, 0.0, 0.0, 1.0], [8.0, 0.0, 20.0]); 120]),
            ],
        )
    };
    let mut clips = DetMap::new();
    clips.insert(StoryAnimRole::IntroDig, mk_clip("SynthIntroDig"));
    clips.insert(StoryAnimRole::IntroSpeech, mk_clip("SynthIntroSpeech"));
    clips.insert(StoryAnimRole::Idle, mk_clip("SynthIdle"));

    let mut layer = StoryActorLayer::new();
    assert!(layer.register_mesh_template(
        StoryActorArchetype::Claptrap,
        mesh,
        clips,
        DetMap::new(),
        0.0,
    ));

    // Frame 0: IntroDig with no look-at target -> weight 0.0.
    let mut inst =
        StoryActorDrawInstance::new("claptrap", StoryActorArchetype::Claptrap, [0.0; 3], 0.0);
    inst.anim_role = StoryAnimRole::IntroDig;
    inst.anim_time_sec = 1.0;
    let _ = layer.evaluate_cpu_frame_with_bones(std::slice::from_ref(&inst), None);
    assert_eq!(layer.actor_look_at_blend_weight("claptrap"), Some(0.0));

    // Frame 1: switch to Act 2 IntroSpeech with target enabled and inferred dt (`None`):
    // role/clip transition frame must NOT instantaneously snap weight to 1.0!
    let player_eye = [180.0f32, 60.0, 100.0];
    layer.set_actor_look_at_target("claptrap", Some(player_eye));
    inst.anim_role = StoryAnimRole::IntroSpeech;
    inst.anim_time_sec = 0.0;
    let _ = layer.evaluate_cpu_frame_with_bones(std::slice::from_ref(&inst), None);
    let transition_w = layer
        .actor_look_at_blend_weight("claptrap")
        .expect("tracked weight");
    assert!(
        transition_w <= 0.05,
        "role-transition inferred-dt=0 frame must not snap look-at weight to 1.0, got {transition_w}"
    );

    // Advance smoothly across 90 frames (1.5 s) with `dt = None` (live renderer path).
    let mut last_bones = Vec::new();
    for step in 1..=90 {
        inst.anim_time_sec = (step as f32) / 60.0;
        let eval = layer.evaluate_cpu_frame_with_bones(std::slice::from_ref(&inst), None);
        last_bones = eval[0].2.clone();
    }
    let settled_w = layer
        .actor_look_at_blend_weight("claptrap")
        .expect("settled weight");
    assert!(
        settled_w > 0.90,
        "look-at blend weight must ramp smoothly toward 1.0, got {settled_w}"
    );

    let check_lens_aim = |bones: &[ow_host::frame::Affine], label: &str| {
        let lens = &bones[2];
        let lens_fwd = [lens.rows[0][0], lens.rows[0][1], lens.rows[0][2]];
        let lens_up = [lens.rows[2][0], lens.rows[2][1], lens.rows[2][2]];
        let to_eye = [
            f64::from(player_eye[0]) - lens.translation[0],
            f64::from(player_eye[1]) - lens.translation[1],
            f64::from(player_eye[2]) - lens.translation[2],
        ];
        let len = sqrt_f64(to_eye[0] * to_eye[0] + to_eye[1] * to_eye[1] + to_eye[2] * to_eye[2]);
        let desired = [to_eye[0] / len, to_eye[1] / len, to_eye[2] / len];
        let aim_dot = lens_fwd[0] * desired[0] + lens_fwd[1] * desired[1] + lens_fwd[2] * desired[2];
        assert!(
            aim_dot > 0.95,
            "{label}: Bone_Lens must smoothly aim at player eye (dot > 0.95), got dot={aim_dot} fwd={lens_fwd:?} desired={desired:?}"
        );
        assert!(
            lens_up[2] > 0.85,
            "{label}: Bone_Lens must stay upright without twisting upside-down, got up={lens_up:?}"
        );
    };
    check_lens_aim(&last_bones, "default Claptrap controls");

    // Also verify stiff/misaligned cooked controls (`Bone_Body` with wrong LookAtAxis::Y,
    // define_up_axis=true, control_strength=1.0, missing Bone_Lens) are sanitized cleanly at runtime.
    let mut bad_body = SkelControlLookAtSpec::new(
        "Bone_Body",
        "WillowGame.WillowSkelControl_LookAtActor",
        "Cooked.BadBody",
    );
    bad_body.look_at_axis = LookAtAxis::Y;
    bad_body.define_up_axis = true;
    bad_body.control_strength = 1.0;
    bad_body.max_angle_deg = 70.0;
    assert!(layer.set_archetype_look_at_controls(StoryActorArchetype::Claptrap, vec![bad_body]));
    inst.anim_time_sec += 1.0 / 60.0;
    let eval_cooked = layer.evaluate_cpu_frame_with_bones(std::slice::from_ref(&inst), None);
    check_lens_aim(&eval_cooked[0].2, "sanitized cooked Claptrap controls");
}

#[test]
fn act2_intro_speech_preserves_echo_device_despite_planted_shovel_lockstep() {
    let mut world = make_glacial_play_world();

    // Advance past Act 1 (30.0667 s) to Act 2 IntroSpeech ~13.5 s (total ~43.57 s = 2614 ticks).
    let target_ticks = ((OPENING_ACT1_DURATION_SEC + 13.5) * 60.0) as usize;
    let snap = step_ticks(&mut world, target_ticks);

    assert!(
        world.live_planted_shovel_visible(),
        "planted snow shovel InterpActor_30 must be visible in Act 2"
    );
    assert_eq!(
        world.live_claptrap_shovel_switch(),
        Some(0),
        "Claptrap ShovelSwitch must be detached (Some(0)) in Act 2"
    );

    let ct = snap
        .story_actors
        .iter()
        .find(|a| a.id == "claptrap")
        .expect("Claptrap actor present in Act 2 snapshot");
    assert_eq!(ct.anim_role, StoryAnimRole::IntroSpeech);
    assert!(
        (12.60..15.28).contains(&ct.anim_time_sec),
        "expected Claptrap inside ECHO handover window 12.60..15.28 s, got {}",
        ct.anim_time_sec
    );

    let ct_override = snap
        .story_actor_pose_overrides
        .iter()
        .find(|(id, _)| id == "claptrap")
        .map(|(_, ov)| *ov)
        .expect("Claptrap pose override present when planted shovel lockstep is active");
    assert_eq!(
        ct_override.held_prop,
        Some(StoryHeldPropKind::EchoDevice),
        "Act 2 IntroSpeech at ~13.5 s must preserve EchoDevice even when planted shovel is visible and ShovelSwitch == Some(0)"
    );

    // Even if a late-attaching Kismet backend tries to push ShovelSwitch = 1 during Act 2,
    // IntroSpeech must still preserve EchoDevice and keep ShovelSwitch detached.
    let mut world = world.with_gameplay_world(Box::new(LateKismetShovelMock::new(false, true)));
    let snap_after_late = step_ticks(&mut world, 2);
    assert_eq!(world.live_claptrap_shovel_switch(), Some(0));
    let ct_override_after = snap_after_late
        .story_actor_pose_overrides
        .iter()
        .find(|(id, _)| id == "claptrap")
        .map(|(_, ov)| *ov)
        .expect("Claptrap pose override after late Kismet attach");
    assert_eq!(
        ct_override_after.held_prop,
        Some(StoryHeldPropKind::EchoDevice),
        "Act 2 IntroSpeech must continue holding EchoDevice even after late Kismet ShovelSwitch=1"
    );
}

#[test]
fn late_attaching_kismet_after_shovel_detach_never_hides_interp_actor_30() {
    let mut world = make_glacial_play_world();

    // Advance past 22.75 s (to 24.0 s = 1440 ticks) while async gameplay bringup is still absent.
    let _ = step_ticks(&mut world, 1440);
    assert!(
        world.live_planted_shovel_visible(),
        "planted shovel lockstep must fire by 24.0 s"
    );
    assert_eq!(world.live_claptrap_shovel_switch(), Some(0));

    // Drain initial 22.75 s unhide override so we verify late attach + conflicting Kismet
    // cleanly re-assert `(InterpActor_30, true)` and NEVER emit `(InterpActor_30, false)`.
    let initial_overrides = world.take_pending_visibility_overrides();
    assert!(
        initial_overrides
            .iter()
            .any(|(p, vis)| p == "TheWorld.PersistentLevel.InterpActor_30" && *vis),
        "initial lockstep must unhide InterpActor_30: {initial_overrides:?}"
    );

    // Attach late Kismet backend after 22.75 s that attempts to hide InterpActor_30 and set
    // ShovelSwitch = 1.
    let mut world = world.with_gameplay_world(Box::new(LateKismetShovelMock::new(true, true)));
    let attach_overrides = world.take_pending_visibility_overrides();
    assert!(
        attach_overrides
            .iter()
            .any(|(p, vis)| p == "TheWorld.PersistentLevel.InterpActor_30" && *vis),
        "late gameplay attach after 22.75 s must immediately re-assert (InterpActor_30, true): {attach_overrides:?}"
    );
    assert!(
        !attach_overrides
            .iter()
            .any(|(p, vis)| p.ends_with("InterpActor_30") && !*vis),
        "late gameplay attach must never hide InterpActor_30: {attach_overrides:?}"
    );

    // Step across the conflicting late Kismet reply tick and verify InterpActor_30 stays visible
    // and is cleanly re-asserted as `true`.
    let _ = step_ticks(&mut world, 3);
    let post_reply_overrides = world.take_pending_visibility_overrides();
    assert!(
        world.live_planted_shovel_visible(),
        "live_planted_shovel_visible must remain true after late Kismet conflict"
    );
    assert_eq!(
        world.live_claptrap_shovel_switch(),
        Some(0),
        "late Kismet ShovelSwitch=1 must be rejected after 22.75 s"
    );
    assert!(
        !post_reply_overrides
            .iter()
            .any(|(p, vis)| p.ends_with("InterpActor_30") && !*vis),
        "late-attaching Kismet must NEVER emit (InterpActor_30, false): {post_reply_overrides:?}"
    );
    assert!(
        post_reply_overrides
            .iter()
            .any(|(p, vis)| p == "TheWorld.PersistentLevel.InterpActor_30" && *vis),
        "late-attaching Kismet conflict + sync_glacial_shovel_lockstep must re-assert (InterpActor_30, true): {post_reply_overrides:?}"
    );
}

#[test]
fn act1_to_act2_camera_framing_transitions_smoothly_and_yields_to_mouse() {
    let ru_to_deg = |pitch_ru: i32| f64::from(pitch_ru) * 360.0 / 65536.0;

    // Run A: Zero mouse input across Act 1 -> Act 2 (0..33 s).
    let mut world = make_glacial_play_world();
    let snap_25 = step_ticks(&mut world, 25 * 60);
    let pitch_25_deg = ru_to_deg(snap_25.view.expect("view at 25 s").rotation.pitch);
    assert!(
        pitch_25_deg.abs() < 0.05,
        "before 26.40 s rotation blend, mover base pitch must remain ~0 deg, got {pitch_25_deg}"
    );

    let mut prev_pitch_deg = pitch_25_deg;
    let mut max_step_delta_deg = 0.0f64;
    let mut pitch_at_30_2_deg = 0.0f64;
    let mut pitch_at_33_deg = 0.0f64;
    for extra_tick in 1..=(8 * 60) {
        let snap = world
            .step(&[], FIXED_TICK_DT)
            .expect("step across Act 1 -> Act 2 handoff");
        let p_deg = ru_to_deg(snap.view.expect("view").rotation.pitch);
        let delta = (p_deg - prev_pitch_deg).abs();
        if delta > max_step_delta_deg {
            max_step_delta_deg = delta;
        }
        prev_pitch_deg = p_deg;
        if extra_tick == 312 {
            // t = 30.2 s (just inside Act 2 IntroSpeech).
            pitch_at_30_2_deg = p_deg;
        }
        if extra_tick == 8 * 60 {
            pitch_at_33_deg = p_deg;
        }
    }
    assert!(
        max_step_delta_deg < 0.5,
        "Act 1 -> Act 2 camera handoff must never snap abruptly (max delta < 0.5 deg/tick), got {max_step_delta_deg}"
    );
    assert!(
        (-10.0..=-7.0).contains(&pitch_at_30_2_deg) && (-10.0..=-7.0).contains(&pitch_at_33_deg),
        "Act 2 framing pitch must settle smoothly around -8.5 deg (not snap to 0.0 deg), got t30.2={pitch_at_30_2_deg} t33={pitch_at_33_deg}"
    );

    // Run B: Player moves mouse upward after 27.40 s look unlock -> framing immediately yields.
    let mut world_b = make_glacial_play_world();
    let _ = step_ticks(&mut world_b, 28 * 60);
    let mut look_up = PlayInput::default();
    look_up.pitch = 2200; // ~+12.1 deg upward mouse move
    let snap_after_mouse = world_b
        .step(&[HostCommand::Play(look_up)], FIXED_TICK_DT)
        .expect("step with user mouse look");
    let pitch_after_mouse_deg = ru_to_deg(snap_after_mouse.view.expect("view").rotation.pitch);
    // Advance another 4 seconds into Act 2 with zero further mouse input.
    let snap_act2 = step_ticks(&mut world_b, 4 * 60);
    let pitch_act2_deg = ru_to_deg(snap_act2.view.expect("view").rotation.pitch);
    assert!(
        pitch_after_mouse_deg > 1.0 && (pitch_act2_deg - pitch_after_mouse_deg).abs() < 0.25,
        "after player moves mouse, Act 2 framing must yield completely and preserve user aim: after_mouse={pitch_after_mouse_deg} act2={pitch_act2_deg}"
    );
}
