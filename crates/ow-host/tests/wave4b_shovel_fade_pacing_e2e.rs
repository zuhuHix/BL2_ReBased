//! Wave 4B Live-Playtest E2E Verification Suite:
//! - Bug #2a/2b: Claptrap's shovel lockstep handoff at `22.75 s` (`InterpActor_30 = true` +
//!   `ShovelSwitch = 0`), ignoring late-attach `ShovelSwitch = 1` / `(InterpActor_30, false)`, and
//!   preserving planted shovel state on `GameplayWorld` halt.
//! - Bug #4a: Late-attach `GameplayWorld` white fade continuity (`seed_white_camera_fade` seeded
//!   with current remaining alpha inside `if let Some(gameplay)`, plus `opening_white_fade_alpha_raw`
//!   fallback when `live_kismet_camera_fade` is `None` — zero snap to `0.0`!).
//! - Bug #4c & #4e: Wake camera `INTRO_CAMERA_MIN_FEET_CLEARANCE_UU == 18.0` (shadowed `36.0`
//!   deleted) and zero `Camera` bone `rot_off` camera fight across `27.40..30.07 s` once mouse look
//!   unlocks (`is_opening_look_locked() == false`).
//! - Bug #3b: `Ak_Play_Claptrap_Run_Short_*` AnimNotify suppression (case-insensitive) + per-actor
//!   minimum cooldown on rapid Claptrap servo/pneumatic notifies across looping wraps.
//! - Bug #5: Early-game Beats 1–6 pacing — `VO_EP1_IGLOO_CABINET` uses `_Live_`, `VO_EP1_WAIT_BECKON`
//!   uses `05a_Live`, WEM-matched fallback durations, late-attach VO storm suppression (`T_attach > 0.5 s`),
//!   `12.0 s` Health HUD bootup completing BEFORE Act 2 end (`56.87 s <= 57.25 s`), Act 2 -> Escort
//!   `1.5 s` beckon pause + gentle mid-snowfield player-distance leash (`750 / 1,100 uu`), Angel ECHO
//!   NOT queued on the exact same tick as `VO_EP1_FOLLOW_GO`, and Front Door scan holding through
//!   `VO_EP1_ADDED_SECURITY` (`6.75 s`) before rolling into `ShelterStage`.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon High).
//! Synthetic fixtures only (no game files, no verbatim dialogue, no config path literals).
//! All host pacing/camera/fade/cooldown tunings remain `UNVERIFIED` in the running game.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::Duration;

use ow_assets::animation::BoundClip;
use ow_assets::scene::ExportKey;
use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkeletalMesh, SkinSection, SkinVertex};
use ow_assets::story_cast::{
    StoryActorArchetype, StoryAnimNotifyAkEvent, StoryAnimRole, StoryHeldPropKind,
};
use ow_core::{DetMap, OrderedMap};
use ow_core::units::Rotator;
use ow_host::anim::arms::{
    Arms, ArmsLayer, INTRO_CAMERA_MIN_FEET_CLEARANCE_UU, NativeFireClip, NativeHandsClips,
    NativeWeaponClips,
};
use ow_host::anim::pose::Skeleton;
use ow_host::anim::tree::{Child, ClipLibrary, Kind, Node, TreeDef};
use ow_host::audio::cues::PlayAudioBridge;
use ow_host::doors::{Door, DoorLockState, DoorsState};
use ow_host::down::{DownConfig, DownConstraints, DownPhase};
use ow_host::early_campaign::{
    Chapter1RendezvousRole, CookedChapter1Anchors, CookedRendezvousGate, CookedTriggerShape,
    DOOR_TAG_GLACIAL_FRONT_DOOR, EarlyCampaignController, INTERACTABLE_PISTOL_CABINET,
    OPENING_ACT1_DURATION_SEC, OPENING_ACT1_LOOK_UNLOCK_SEC, OPENING_ACT2_DURATION_SEC,
    OPENING_ACT2_ECHO_HANDOVER_SEC, VO_EP1_INTRO_DIG, VO_EP1_WAIT_BECKON,
};
use ow_host::fast_travel_station::LevelTravelPortalSet;
use ow_host::hud_movie::MissionFanfareKind;
use ow_host::loadout::WeaponFamily;
use ow_host::movement::Brush;
use ow_host::movement::collide::CollisionWorld;
use ow_host::movement::mover::{MovementParams, Mover};
use ow_host::play::world_sync::{GameplayStep, GameplayStepReply, GameplayStepRequest};
use ow_host::play::{
    ActionBridge, PlayDrawReport, PlayDrawer, PlayStats, PlayWorld, synthetic_halted_world_frame,
};
use ow_host::render::Drawer as _;
use ow_host::sim::{HudSnapshot, Simulation as _, Snapshot, UiSnapshot};
use ow_host::story_actors::StoryActorDrawInstance;
use ow_host::world::WorldFrame;
use ow_host::world::kismet_runtime::KismetSwitchCommand;
use ow_mission::kismet::KismetDialogCommand;
use ow_save::campaign::{CampaignSaveState, FLAG_HUD_BOOTED};

const FRAME_60: Duration = Duration::from_micros(16_667);

fn flat_floor_world() -> CollisionWorld {
    let pts: Vec<[f64; 3]> = (0..8)
        .map(|i| {
            [
                if i & 1 == 0 { -10_000.0 } else { 10_000.0 },
                if i & 2 == 0 { -10_000.0 } else { 10_000.0 },
                if i & 4 == 0 { -100.0 } else { 0.0 },
            ]
        })
        .collect();
    let brush = Brush::from_hull(&pts, &[], 0).expect("flat floor hull");
    CollisionWorld::new(vec![brush])
}

fn standing_mover(x: f64, y: f64) -> Mover {
    Mover::spawn(MovementParams::maya(), [x, y, 82.0], Rotator::new(0, 0, 0))
}

struct RecordingScriptedBackend {
    kismet_active: bool,
    replies: VecDeque<GameplayStepReply>,
    seeded_fade_alphas: Rc<RefCell<Vec<f32>>>,
}

impl RecordingScriptedBackend {
    fn new(
        kismet_active: bool,
        replies: Vec<GameplayStepReply>,
        seeded_fade_alphas: Rc<RefCell<Vec<f32>>>,
    ) -> Self {
        Self {
            kismet_active,
            replies: VecDeque::from(replies),
            seeded_fade_alphas,
        }
    }
}

impl GameplayStep for RecordingScriptedBackend {
    fn step_gameplay(&mut self, _req: &GameplayStepRequest) -> GameplayStepReply {
        self.replies.pop_front().unwrap_or_default()
    }

    fn initial_frame(&self) -> WorldFrame {
        WorldFrame::default()
    }

    fn initial_pawn_snapshots(&self) -> Vec<ow_host::anim::pawns::WorldPawnSnapshot> {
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
        self.kismet_active
    }

    fn seed_white_camera_fade(&mut self, alpha: f32) {
        self.seeded_fade_alphas.borrow_mut().push(alpha);
    }
}

fn step_sim_seconds(sim: &mut PlayWorld, seconds: f32) -> Snapshot {
    let ticks = ((seconds * 60.0).round() as usize).max(1);
    let mut last = Snapshot::default();
    for _ in 0..ticks {
        last = sim.step(&[], FRAME_60).expect("sim step");
    }
    last
}

// ====================================================================================================
// 1. BUG #2a/2b — Claptrap's Shovel Lockstep Handoff, Late ShovelSwitch=1 Ignore, Halt Preservation
// ====================================================================================================

#[test]
fn wave4b_bug2_shovel_lockstep_late_attach_ignores_switch1_and_halt_preserves() {
    let bridge = ActionBridge::default();
    let mut sim = PlayWorld::new(
        flat_floor_world(),
        standing_mover(0.0, 0.0),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Glacial_P")
    .with_action_bridge(bridge)
    .with_campaign_save(CampaignSaveState::new_game_opening());

    // Advance to t = 22.0 s (< 22.75 s): shovel is still in Claptrap's hand, InterpActor_30 hidden.
    let _snap_pre = step_sim_seconds(&mut sim, 22.0);
    assert!(
        !sim.live_planted_shovel_visible(),
        "planted shovel InterpActor_30 must remain hidden before 22.75 s"
    );

    // Cross t = 22.75 s (to ~22.90 s) WITHOUT any GameplayWorld attached (simulating slow async
    // `ow-world-bringup` or `--no-world`): lockstep handoff MUST immediately unhide InterpActor_30
    // and set ShovelSwitch = 0 so the shovel never disappears!
    let snap_post = step_sim_seconds(&mut sim, 0.90);
    assert!(
        sim.live_planted_shovel_visible(),
        "animation clock >= 22.75 s must unhide planted shovel InterpActor_30 even without GameplayWorld"
    );
    assert_eq!(
        sim.live_claptrap_shovel_switch(),
        Some(0),
        "animation clock >= 22.75 s must set ShovelSwitch = 0 in lockstep"
    );
    let overrides = sim.take_pending_visibility_overrides();
    assert!(
        overrides
            .iter()
            .any(|(p, vis)| p == "TheWorld.PersistentLevel.InterpActor_30" && *vis),
        "lockstep handoff must queue (InterpActor_30, true), got {overrides:?}"
    );
    let ct_prop = snap_post
        .story_actor_pose_overrides
        .iter()
        .find(|(id, _)| id == "claptrap")
        .and_then(|(_, ov)| ov.held_prop);
    assert_eq!(
        ct_prop,
        Some(StoryHeldPropKind::None),
        "Claptrap's held hand shovel must hide once planted shovel is visible"
    );

    // Now simulate late async `ow-world-bringup` attaching at t = 22.90 s and firing
    // `SeqAct_ApplyBehavior_3` (`ShovelSwitch = 1`) + hiding `InterpActor_30`, followed by halt!
    let mut late_attach_reply = GameplayStepReply::default();
    late_attach_reply.switch_commands.push(KismetSwitchCommand {
        actor_path: "TheWorld.PersistentLevel.WillowAIPawn_0".into(),
        switch_name: "ShovelSwitch".into(),
        new_value: 1,
    });
    late_attach_reply
        .visibility_overrides
        .push(("TheWorld.PersistentLevel.InterpActor_30".into(), false));

    let mut halt_reply = GameplayStepReply::default();
    halt_reply.world_frame = synthetic_halted_world_frame(2, "synthetic halt after 22.75 s");

    let seeded = Rc::new(RefCell::new(Vec::new()));
    let mut sim = sim.with_gameplay_world(Box::new(RecordingScriptedBackend::new(
        true,
        vec![late_attach_reply, halt_reply],
        Rc::clone(&seeded),
    )));

    // Tick 1 after late attach: late `ShovelSwitch = 1` & `(InterpActor_30, false)` MUST be ignored!
    let snap_late = sim.step(&[], FRAME_60).expect("late attach step");
    assert!(
        sim.live_planted_shovel_visible(),
        "late Kismet ShovelSwitch=1 after 22.75 s must NEVER re-hide InterpActor_30"
    );
    assert_eq!(
        sim.live_claptrap_shovel_switch(),
        Some(0),
        "late Kismet ShovelSwitch=1 after 22.75 s must NEVER re-attach hand shovel"
    );
    let ct_prop_late = snap_late
        .story_actor_pose_overrides
        .iter()
        .find(|(id, _)| id == "claptrap")
        .and_then(|(_, ov)| ov.held_prop);
    assert_eq!(ct_prop_late, Some(StoryHeldPropKind::None));
    assert!(
        !sim.take_pending_visibility_overrides()
            .iter()
            .any(|(p, vis)| p.ends_with("InterpActor_30") && !*vis),
        "late attach must not queue (InterpActor_30, false)"
    );

    // Tick 2 after late attach: GameplayWorld halts -> planted shovel MUST stay visible!
    let _snap_halt = sim.step(&[], FRAME_60).expect("halt step");
    assert!(
        sim.live_planted_shovel_visible(),
        "GameplayWorld halt past 22.75 s must NOT wipe live_planted_shovel_visible"
    );
    assert_eq!(
        sim.live_claptrap_shovel_switch(),
        Some(0),
        "GameplayWorld halt past 22.75 s must keep live_claptrap_shovel_switch == Some(0)"
    );
    // Late attach past 5.0 s must also NOT re-seed a stale white fade flash!
    assert!(
        seeded.borrow().is_empty(),
        "attaching GameplayWorld past 5.0 s must not seed a stale white fade: {:?}",
        *seeded.borrow()
    );
}

// ====================================================================================================
// 2. BUG #4a — Late-Attach Opening White Fade Continuity (Zero Snap to 0.0)
// ====================================================================================================

#[test]
fn wave4b_bug4a_late_attach_white_fade_continuity_no_snap_to_zero() {
    let mut sim = PlayWorld::new(
        flat_floor_world(),
        standing_mover(0.0, 0.0),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Glacial_P")
    .with_campaign_save(CampaignSaveState::new_game_opening());

    // Step 2.0 s WITHOUT GameplayWorld (`ow-world-bringup` still loading): fade smoothly 1.0 -> ~0.60.
    let snap_t0 = sim.step(&[], FRAME_60).expect("tick 0");
    assert!(
        snap_t0.opening_fade_from_white_alpha > 0.95,
        "tick 0 white fade should start near 1.0, got {:?}",
        snap_t0.opening_fade_from_white_alpha
    );
    let snap_t2 = step_sim_seconds(&mut sim, 2.0);
    assert!(
        (snap_t2.opening_fade_from_white_alpha - 0.60).abs() < 0.05,
        "at t=2.0 s white fade should be ~0.60, got {:?}",
        snap_t2.opening_fade_from_white_alpha
    );

    // Attach GameplayWorld late at t = 2.0 s (`initial_kismet_active = true`, `kismet_camera_fade = None`):
    // 1. `seed_white_camera_fade` MUST receive the remaining ~0.60 alpha (not 1.0, and not skipped!).
    // 2. `opening_fade_from_white_alpha` MUST stay continuous (~0.60) with ZERO snap to 0.0!
    let seeded_alphas = Rc::new(RefCell::new(Vec::new()));
    let mut sim = sim.with_gameplay_world(Box::new(RecordingScriptedBackend::new(
        true,
        vec![GameplayStepReply::default(), GameplayStepReply::default()],
        Rc::clone(&seeded_alphas),
    )));

    let snap_attach = sim.step(&[], FRAME_60).expect("post-attach tick 1");
    assert_eq!(
        seeded_alphas.borrow().len(),
        1,
        "late attach must seed white camera fade exactly once"
    );
    let seeded_val = seeded_alphas.borrow()[0];
    assert!(
        (seeded_val - 0.60).abs() < 0.05,
        "late attach at t=2.0 s must seed current remaining alpha (~0.60, not 1.0), got {:?}",
        seeded_val
    );
    assert!(
        (snap_attach.opening_fade_from_white_alpha - snap_t2.opening_fade_from_white_alpha).abs()
            < 0.05
            && snap_attach.opening_fade_from_white_alpha > 0.50,
        "attaching GameplayWorld with live_kismet_camera_fade=None must NEVER snap fade to 0.0 (pre={:?}, post={:?})",
        snap_t2.opening_fade_from_white_alpha,
        snap_attach.opening_fade_from_white_alpha
    );

    // Second step must not re-seed, and advancing past t = 5.0 s fades cleanly to 0.0.
    let _ = sim.step(&[], FRAME_60).expect("post-attach tick 2");
    assert_eq!(seeded_alphas.borrow().len(), 1);
    let snap_t5 = step_sim_seconds(&mut sim, 3.2);
    assert_eq!(
        snap_t5.opening_fade_from_white_alpha, 0.0,
        "fade must reach 0.0 cleanly after 5.0 s"
    );
}

// ====================================================================================================
// 3. BUG #4c & #4e — 18 uu Wake Eye Clearance & Zero 27.40..30.07 s Camera Rotation Fight
// ====================================================================================================

#[test]
fn wave4b_bug4c_4e_wake_eye_clearance_18uu_and_zero_rot_fight_after_27_40s() {
    assert!(
        (INTRO_CAMERA_MIN_FEET_CLEARANCE_UU - 18.0).abs() < 1e-6,
        "canonical INTRO_CAMERA_MIN_FEET_CLEARANCE_UU must be 18.0 uu"
    );

    // Build synthetic ArmsLayer with a 30.0667 s `ClaptrapIntro` clip whose Camera bone drops
    // -145 uu in Z AND holds a strong non-zero orientation across 0..29.8 s before standing at 30.0667 s.
    let id = [0.0, 0.0, 0.0, 1.0];
    // ~20 deg pitch quaternion around Y axis (x, y, z, w) for strong Camera bone rot_off.
    let tilted = [0.0, 0.1736_f32, 0.0, 0.9848_f32];
    let mesh = SkeletalMesh::new(
        vec![
            Bone::new("Camera", None, BoneTransform::new(id, [0.0; 3])),
            Bone::new("R_Hand", Some(0), BoneTransform::new(id, [10.0, 0.0, 0.0])),
        ],
        vec![
            SkinVertex::new([0.0, 0.0, 0.0], [0.0, 0.0], 0, vec![Influence::new(1, 1.0)]),
            SkinVertex::new([1.0, 0.0, 0.0], [1.0, 0.0], 1, vec![Influence::new(1, 1.0)]),
            SkinVertex::new([0.0, 1.0, 0.0], [0.0, 1.0], 2, vec![Influence::new(1, 1.0)]),
        ],
        vec![0, 1, 2],
        vec![SkinSection::new(0, 0, 1)],
        vec!["Mat".to_string()],
    );
    let skeleton = Skeleton::new(&mesh).expect("synthetic skeleton");
    let mut nodes = OrderedMap::new();
    nodes.insert(
        1,
        Node::new("Root", "Engine.AnimTree", Kind::Root, vec![Child::new("Child", None)]),
    );
    let tree = TreeDef::new("Syn.Tree", 1, nodes);
    let make_flat = |name: &str| {
        BoundClip::new(
            name,
            10.0,
            4,
            vec![
                Some(vec![BoneTransform::new(id, [0.0; 3]); 4]),
                Some(vec![BoneTransform::new(id, [12.0, 0.0, 0.0]); 4]),
            ],
        )
    };
    let frames = 902usize;
    let mut cam_keys = vec![BoneTransform::new(tilted, [15.0, 0.0, -145.0]); frames];
    if let Some(last) = cam_keys.last_mut() {
        *last = BoneTransform::new(id, [0.0, 0.0, 0.0]);
    }
    let wake_clip = BoundClip::new(
        "ClaptrapIntro",
        30.0,
        frames,
        vec![
            Some(cam_keys),
            Some(vec![BoneTransform::new(id, [12.0, 0.0, 0.0]); frames]),
        ],
    );
    let mut by_family = DetMap::new();
    by_family.insert(
        WeaponFamily::Pistol,
        NativeWeaponClips {
            idle: Some(make_flat("Pistol_Idle")),
            fire: Some(NativeFireClip::Full(make_flat("Pistol_Fire"))),
            reload: Some(make_flat("Pistol_Reload")),
            equip: Some(make_flat("Pistol_Draw")),
        },
    );
    let native_clips = NativeHandsClips {
        by_family,
        unarmed_idle: Some(make_flat("Unarmed_Idle")),
        unarmed_sprint: Some(make_flat("Unarmed_Sprint")),
        melee: Some(make_flat("Melee")),
        phaselock_cast: None,
        phaselock_miss: None,
        anim_set_count: 1,
        sequence_count: 7,
    };
    let arms = Arms::from_native_clips(
        mesh,
        skeleton,
        tree,
        ClipLibrary::new(),
        vec![[0.0, 0.0, 1.0]; 3],
        0,
        native_clips,
    )
    .expect("native arms");
    let arms_layer = ArmsLayer::new(arms).with_unarmed_intro_clip(Some(wake_clip));

    let mut drawer =
        PlayDrawer::new_headless(Rc::new(RefCell::new(PlayDrawReport::default())))
            .with_arms(Some(arms_layer));

    // Standing eye at feet_z (200.0) + capsule half_h (80.0) + Maya eye_height (70.0) = 350.0.
    let feet_z = 200.0_f32;
    let standing_eye_z = feet_z + 80.0 + (ow_host::down::STANDING_EYE_HEIGHT as f32);
    let player_rot = Rotator::new(1_200, -8_500, 0);

    let mut seed_sim = PlayWorld::new(
        flat_floor_world(),
        standing_mover(0.0, 0.0),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    );
    let base_snap = seed_sim.step(&[], FRAME_60).expect("seed view snapshot");

    let make_snap = |wake_t: f32| {
        let mut s = base_snap.clone();
        s.sim_time = Duration::from_secs_f32(wake_t);
        s.down_camera.eye_height_uu = ow_host::down::STANDING_EYE_HEIGHT;
        if let Some(view) = s.view.as_mut() {
            view.eye = [0.0, 0.0, standing_eye_z];
            view.rotation = player_rot;
            view.fly = false;
        }
        let mut ct = StoryActorDrawInstance::new(
            "claptrap",
            StoryActorArchetype::Claptrap,
            [200.0, 0.0, feet_z],
            0.0,
        );
        ct.visible = true;
        ct.anim_role = StoryAnimRole::IntroDig;
        ct.anim_time_sec = wake_t;
        s.story_actors = vec![ct];
        s
    };

    // Bug #4c: at t = 5.0 s, camera drops genuinely low into the snow (~feet_z + 18 uu, NOT 36 uu!).
    let s5 = make_snap(5.0);
    drawer.snapshot(&s5);
    let v5 = drawer.last_view().expect("resolved view at t=5s");
    assert!(
        v5.eye[2] >= feet_z + 17.9 && v5.eye[2] < feet_z + 24.0,
        "wake camera eye_z ({:?}) must sit near feet_z + 18 uu (not shadowed 36 uu); feet_z={:?}",
        v5.eye[2],
        feet_z
    );
    assert_ne!(
        v5.rotation, player_rot,
        "at t=5.0 s while look is locked, cooked Camera bone rotation offset must apply"
    );

    // Bug #4e: at t = 27.40 s, 28.50 s, and 29.50 s (mouse look unlocked!), `rot_off` MUST be
    // strictly zero so player mouse look NEVER fights `Camera` bone rotation!
    for &t_unlocked in &[OPENING_ACT1_LOOK_UNLOCK_SEC, 28.50_f32, 29.50_f32] {
        let s_u = make_snap(t_unlocked);
        drawer.snapshot(&s_u);
        let v_u = drawer.last_view().expect("resolved view after look unlock");
        assert_eq!(
            v_u.rotation, player_rot,
            "at t={:?} s (>= 27.40 s look unlock), view.rotation must equal player mouse rotation with ZERO rot_off fight",
            t_unlocked
        );
    }
}

// ====================================================================================================
// 4. BUG #3b — Claptrap Repeating `Run_Short_point5` AnimNotify Suppressed & Servo Cooldown
// ====================================================================================================

#[test]
fn wave4b_bug3b_claptrap_run_short_anim_notify_suppressed_and_servo_cooldown() {
    let report = Rc::new(RefCell::new(PlayDrawReport::default()));
    let audio = PlayAudioBridge::new_headless(None, 48_000, "Glacial_P");
    let mut drawer = PlayDrawer::new_headless(report).with_audio(audio);

    let id = [0.0, 0.0, 0.0, 1.0];
    let mesh = SkeletalMesh::new(
        vec![Bone::new("Root", None, BoneTransform::new(id, [0.0; 3]))],
        vec![
            SkinVertex::new([0.0, 0.0, 0.0], [0.0, 0.0], 0, vec![Influence::new(0, 1.0)]),
            SkinVertex::new([1.0, 0.0, 0.0], [1.0, 0.0], 1, vec![Influence::new(0, 1.0)]),
            SkinVertex::new([0.0, 1.0, 0.0], [0.0, 1.0], 2, vec![Influence::new(0, 1.0)]),
        ],
        vec![0, 1, 2],
        vec![SkinSection::new(0, 0, 1)],
        vec!["Mat".to_string()],
    );
    let clip = BoundClip::new(
        "Idle_Loop",
        10.0,
        11,
        vec![Some(vec![BoneTransform::new(id, [0.0; 3]); 11])],
    );
    let mut clips = DetMap::new();
    clips.insert(StoryAnimRole::Idle, clip);
    let mut clip_notifies = DetMap::new();
    clip_notifies.insert(
        StoryAnimRole::Idle,
        vec![
            StoryAnimNotifyAkEvent::new(
                0.15,
                "Ak_Play_Claptrap_Run_Short_point5",
                "Ake_Fol.Ak_Play_Claptrap_Run_Short_point5",
                None,
            )
            .expect("run short notify"),
            StoryAnimNotifyAkEvent::new(
                0.25,
                "play_claptrap_run_short_1a",
                "Ake_Fol.play_claptrap_run_short_1a",
                None,
            )
            .expect("run short 1a notify"),
            StoryAnimNotifyAkEvent::new(
                0.40,
                "Ak_Play_CT_ServoLight_SingleShort",
                "Ake_Fol.Ak_Play_CT_ServoLight_SingleShort",
                None,
            )
            .expect("servo notify"),
            StoryAnimNotifyAkEvent::new(
                0.55,
                "Ak_Play_Obj_Button_Success",
                "Ake_Fol.Ak_Play_Obj_Button_Success",
                None,
            )
            .expect("button notify"),
        ],
    );
    assert!(drawer.story_actors_mut().register_mesh_template(
        StoryActorArchetype::Claptrap,
        mesh,
        clips,
        clip_notifies,
        0.0
    ));

    let mut seed_sim = PlayWorld::new(
        flat_floor_world(),
        standing_mover(0.0, 0.0),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    );
    let base_snap = seed_sim.step(&[], FRAME_60).expect("seed view snapshot");
    let make_snap = |ms: u64| {
        let mut s = base_snap.clone();
        s.sim_time = Duration::from_millis(ms);
        if let Some(view) = s.view.as_mut() {
            view.eye = [0.0, 0.0, 80.0];
            view.rotation = Rotator::new(0, 0, 0);
            view.fly = false;
        }
        s
    };

    // Cycle 1 at t = 0.5 s: both Run_Short notifies MUST be suppressed; 1 servo + 1 button fire = 2.
    drawer.snapshot(&make_snap(500));
    let mut inst = StoryActorDrawInstance::new(
        "claptrap",
        StoryActorArchetype::Claptrap,
        [200.0, 0.0, 0.0],
        0.0,
    );
    inst.anim_role = StoryAnimRole::Idle;
    inst.anim_time_sec = 0.0;
    let _ = drawer.story_actors_mut().evaluate_cpu_frame(&[inst.clone()], Some(0.016));
    inst.anim_time_sec = 0.80;
    let _ = drawer.story_actors_mut().evaluate_cpu_frame(&[inst.clone()], Some(0.80));
    let d1 = drawer.drain_and_dispatch_story_anim_notifies();
    assert_eq!(
        d1, 2,
        "Run_Short_* notifies must be suppressed while 1 servo + 1 non-servo foley fire"
    );

    // Cycle 2 rapid loop wrap at t = 1.2 s (< 2.0 s cooldown): Run_Short still suppressed AND
    // rapid servo notify suppressed -> ONLY non-servo button foley dispatches (1)!
    drawer.snapshot(&make_snap(1_200));
    inst.anim_time_sec = 0.05;
    let _ = drawer.story_actors_mut().evaluate_cpu_frame(&[inst.clone()], Some(0.25));
    inst.anim_time_sec = 0.80;
    let _ = drawer.story_actors_mut().evaluate_cpu_frame(&[inst.clone()], Some(0.75));
    let d2 = drawer.drain_and_dispatch_story_anim_notifies();
    assert_eq!(
        d2, 1,
        "rapid servo notify on looping wrap within < 2.0 s cooldown must be suppressed"
    );

    // Cycle 3 after cooldown expires at t = 3.5 s (>= 2.0 s since 0.5 s): servo fires again (2)!
    drawer.snapshot(&make_snap(3_500));
    inst.anim_time_sec = 0.05;
    let _ = drawer.story_actors_mut().evaluate_cpu_frame(&[inst.clone()], Some(0.25));
    inst.anim_time_sec = 0.80;
    let _ = drawer.story_actors_mut().evaluate_cpu_frame(&[inst], Some(0.75));
    let d3 = drawer.drain_and_dispatch_story_anim_notifies();
    assert_eq!(
        d3, 2,
        "after >= 2.0 s cooldown, servo notify is allowed again while Run_Short_* stays suppressed"
    );
}

// ====================================================================================================
// 5. BUG #5 — Early-Game Pacing Across Beats 1–6 (VO Names, WEM Durations, Late-Attach VO Storm,
//    12 s HUD Bootup, Act 2 -> Escort Beckon + Leash, Delayed Angel ECHO, Front Door Scan Hold)
// ====================================================================================================

#[test]
fn wave4b_bug5_early_game_pacing_vo_names_durations_bootup_angel_leash_front_door() {
    // 5a. Verified VO event names: VO_EP1_WAIT_BECKON uses `05a_Live`, and cabinet pickup emits
    //     `VO_EP1_IGLOO_CABINET` with `_Live_` (NOT broken `_EchoX_`).
    assert_eq!(VO_EP1_WAIT_BECKON, "Ak_Play_VO_Ep2_Pt1_05a_Live_Claptrap");
    {
        let mut save = CampaignSaveState::new_game_opening();
        save.mark_story_flag(FLAG_HUD_BOOTED);
        save.mark_story_flag(ow_host::early_campaign::FLAG_EYE_RIP_COMPLETED);
        let mut doors = DoorsState::empty();
        let mut ctrl = EarlyCampaignController::for_map(
            "Glacial_P",
            [0.0; 3],
            save,
            LevelTravelPortalSet::empty(),
        );
        let _ = ctrl.step(0.05, [0.0; 3], 0.0, &mut doors);
        let cab_pos = ctrl
            .interactables()
            .get_by_id(INTERACTABLE_PISTOL_CABINET)
            .expect("cabinet")
            .position_uu;
        let _ = ctrl.interact(cab_pos, [1.0, 0.0, 0.0], &mut doors);
        let _ = ctrl.interact(cab_pos, [1.0, 0.0, 0.0], &mut doors);
        let out = ctrl.step(0.05, cab_pos, 0.0, &mut doors);
        assert!(
            out.dialog_requests
                .iter()
                .any(|d| d.event_name.as_deref() == Some("Ak_Play_VO_Ep2_Pt1_07d_Live_Claptrap")),
            "VO_EP1_IGLOO_CABINET must use real cooked `_Live_` event name, got {:?}",
            out.dialog_requests
        );
    }

    // 5b. Full Act 1 -> Act 2 -> Escort pacing audit: accurate WEM durations, Health bootup
    //     completing BEFORE Act 2 ends, beckon pause + mid-snowfield leash, and Angel ECHO NOT
    //     queued on the same tick as `VO_EP1_FOLLOW_GO`!
    let origin = [0.0_f32, 0.0, 0.0];
    let ridge1_pos = [2_500.0_f32, 0.0, 0.0];
    let front_door_pos = [3_400.0_f32, 0.0, 0.0];
    let mut gates: [Option<CookedRendezvousGate>; 5] = Default::default();
    gates[Chapter1RendezvousRole::SnowfieldRidge1.index()] = Some(CookedRendezvousGate {
        role: Chapter1RendezvousRole::SnowfieldRidge1,
        trigger: CookedTriggerShape::Cylinder {
            center_uu: ridge1_pos,
            radius_uu: 250.0,
            half_height_uu: 150.0,
        },
        secondary_trigger: None,
        claptrap_wait_node_uu: ridge1_pos,
        claptrap_action_node_uu: None,
    });
    gates[Chapter1RendezvousRole::FrontDoor.index()] = Some(CookedRendezvousGate {
        role: Chapter1RendezvousRole::FrontDoor,
        trigger: CookedTriggerShape::Cylinder {
            center_uu: front_door_pos,
            radius_uu: 250.0,
            half_height_uu: 150.0,
        },
        secondary_trigger: None,
        claptrap_wait_node_uu: [front_door_pos[0] - 80.0, 0.0, 0.0],
        claptrap_action_node_uu: None,
    });
    let mut anchors = CookedChapter1Anchors::default();
    anchors.rendezvous_gates = gates;

    let mut doors = DoorsState::from_doors(vec![Door::synthetic_sliding(
        ExportKey { level: 0, export: 10 },
        "Glacial_P.FrontDoor",
        front_door_pos,
        [0.0, 0.0, 220.0],
        0.5,
        DoorLockState::LockedByStory {
            reason: DOOR_TAG_GLACIAL_FRONT_DOOR.to_string(),
        },
        Some(DOOR_TAG_GLACIAL_FRONT_DOOR.to_string()),
        None,
    )]);

    let mut ctrl = EarlyCampaignController::for_map(
        "Glacial_P",
        origin,
        CampaignSaveState::new_game_opening(),
        LevelTravelPortalSet::empty(),
    )
    .with_cooked_chapter1_anchors(anchors);

    let mut seen_durations: DetMap<String, f32> = DetMap::new();
    let mut bootup_completed_before_act2_end = false;
    let mut discovery_before_escort = false;
    let mut accepted_before_escort = false;
    let mut follow_go_tick_had_angel = false;
    let mut act2_end_time = None;
    let mut elapsed = 0.0_f32;

    for _ in 0..600 {
        let out = ctrl.step(0.1, origin, 0.0, &mut doors);
        elapsed += 0.1;
        for d in &out.dialog_requests {
            if let Some(ev) = d.event_name.as_ref() {
                seen_durations.insert(ev.clone(), d.fallback_duration_sec);
            }
        }
        let in_act2 = matches!(
            ctrl.opening_phase(),
            ow_host::early_campaign::OpeningCinematicPhase::Act2WelcomeEcho { .. }
        );
        if in_act2 && ctrl.is_hud_booted() && out.hud_bootup.is_none() {
            bootup_completed_before_act2_end = true;
        }
        if out.world_discovery.as_ref().map(|w| w.area_name.as_str()) == Some("WINDSHEAR WASTE")
            && act2_end_time.is_none()
        {
            discovery_before_escort = true;
        }
        if out.mission_fanfare.as_ref().map(|m| m.kind) == Some(MissionFanfareKind::Accepted)
            && act2_end_time.is_none()
        {
            accepted_before_escort = true;
        }
        if out
            .dialog_requests
            .iter()
            .any(|d| d.event_name.as_deref() == Some("Ak_Play_VO_Ep2_Pt1_05_Live_Claptrap"))
        {
            act2_end_time = Some(elapsed);
            follow_go_tick_had_angel = out
                .dialog_requests
                .iter()
                .any(|d| d.event_name.as_deref() == Some("Ak_Play_VO_Ep2_Pt1_01_echo_Angel"));
            break;
        }
    }

    // Assert WEM-matched Act 1/Act 2/Escort durations!
    assert_eq!(
        seen_durations.get(VO_EP1_INTRO_DIG).copied(),
        Some(4.7),
        "01a fallback duration must be 4.7 s (not 30.0667 s)"
    );
    assert_eq!(
        seen_durations.get("Ak_Play_VO_Ep2_Pt1_02_live_Claptrap").copied(),
        Some(9.2)
    );
    assert_eq!(
        seen_durations.get("Ak_Play_VO_Ep2_Pt1_04_Live_Claptrap").copied(),
        Some(13.4)
    );
    assert_eq!(
        seen_durations.get("Ak_Play_VO_Ep2_Pt1_07b_Live_Claptrap").copied(),
        Some(12.0)
    );
    assert_eq!(
        seen_durations.get("Ak_Play_VO_Ep2_Pt1_05_Live_Claptrap").copied(),
        Some(14.7)
    );
    assert!(
        act2_end_time.is_some(),
        "Act 2 must complete around {:?} s",
        OPENING_ACT1_DURATION_SEC + OPENING_ACT2_DURATION_SEC
    );
    assert!(
        bootup_completed_before_act2_end,
        "12.0 s Health HUD bootup (starting at {:?} s) must finish BEFORE Act 2 ends",
        OPENING_ACT1_DURATION_SEC + OPENING_ACT2_ECHO_HANDOVER_SEC
    );
    assert!(
        discovery_before_escort && accepted_before_escort,
        "WINDSHEAR WASTE discovery & MY FIRST GUN accepted fanfare must fire BEFORE escort begins"
    );
    assert!(
        !follow_go_tick_had_angel,
        "VO_EP1_ANGEL_ECHO must NOT be queued on the exact same tick as VO_EP1_FOLLOW_GO"
    );

    // Check Act 2 -> Escort brief ~1.5 s beckon pause: during first 1.0 s Claptrap holds position
    // and waves rather than immediately bolting into the snowstorm!
    let ct_at_escort_start = ctrl.actor_position("claptrap").expect("claptrap");
    let f_beckon = ctrl.step(0.5, origin, 0.0, &mut doors);
    let ct_after_half = ctrl.actor_position("claptrap").expect("claptrap");
    let dx = f64::from(ct_after_half[0] - ct_at_escort_start[0]);
    let dy = f64::from(ct_after_half[1] - ct_at_escort_start[1]);
    let moved_during_beckon = ow_core::num::sqrt_f64(dx * dx + dy * dy);
    assert!(
        moved_during_beckon < 1.0,
        "Claptrap must pause briefly (~1.5 s beckon) before bolting at Act 2 -> Escort (moved {:?} uu)",
        moved_during_beckon
    );
    let ct_pose_beckon = f_beckon
        .actors
        .iter()
        .find(|a| a.id == "claptrap")
        .expect("claptrap pose");
    assert_eq!(ct_pose_beckon.anim_role, StoryAnimRole::Wave);

    // After the 1.5 s beckon pause expires, player stands at origin while Claptrap rolls ahead:
    // gentle mid-snowfield leash MUST pause Claptrap around ~1,100 uu instead of bolting 2,500 uu!
    for _ in 0..100 {
        let _ = ctrl.step(0.1, origin, 0.0, &mut doors);
    }
    let ct_leashed = ctrl.actor_position("claptrap").expect("claptrap");
    let lx = f64::from(ct_leashed[0]);
    let ly = f64::from(ct_leashed[1]);
    let dist_from_origin = ow_core::num::sqrt_f64(lx * lx + ly * ly);
    assert!(
        dist_from_origin > 800.0 && dist_from_origin < 1_300.0,
        "mid-snowfield player-distance leash must hold Claptrap around ~1,100 uu instead of bolting to 2,500 uu (dist={:?} uu)",
        dist_from_origin
    );

    // Walking forward >= 350 uu up the first ridge triggers Angel's ECHO cleanly with 7.1 s duration!
    let mut angel_dur = None;
    for step_i in 0..20 {
        let player_x = 400.0 + (step_i as f32) * 10.0;
        let out = ctrl.step(0.1, [player_x, 0.0, 0.0], 0.0, &mut doors);
        if let Some(req) = out
            .dialog_requests
            .iter()
            .find(|d| d.event_name.as_deref() == Some("Ak_Play_VO_Ep2_Pt1_01_echo_Angel"))
        {
            angel_dur = Some(req.fallback_duration_sec);
            break;
        }
    }
    assert_eq!(
        angel_dur,
        Some(7.1),
        "Angel ECHO must trigger cleanly when walking up the first ridge with 7.1 s WEM duration"
    );

    // 5c. Front Door scan hold: walk with Claptrap to FrontDoor until the scan starts, then verify
    //     VO_EP1_ADDED_SECURITY has 5.2 s duration, door unlocks at 3.20 s, scan beam clears at
    //     3.51 s, and Claptrap HOLDS at the doorway past t = 5.5 s until t >= 6.75 s before rolling
    //     into ShelterStage!
    let mut saw_added_security_dur = None;
    let mut scan_started = false;
    for _ in 0..220 {
        let ct_now = ctrl.actor_position("claptrap").expect("claptrap");
        let out = ctrl.step(0.1, ct_now, 0.0, &mut doors);
        if out.front_door_id_scan_active {
            scan_started = true;
            break;
        }
    }
    if !scan_started {
        for _ in 0..80 {
            let out = ctrl.step(0.1, front_door_pos, 0.0, &mut doors);
            if out.front_door_id_scan_active {
                scan_started = true;
                break;
            }
        }
    }
    assert!(scan_started, "Front Door scan must start when Claptrap and player reach FrontDoor");
    let mut door_pos_at_start = ctrl.actor_position("claptrap").expect("claptrap");
    let mut held_at_5_5s = false;
    let mut released_after_6_75s = false;
    let mut scan_t = 0.0_f32;
    for _ in 0..80 {
        let out = ctrl.step(0.1, front_door_pos, 0.0, &mut doors);
        scan_t += 0.1;
        if let Some(req) = out
            .dialog_requests
            .iter()
            .find(|d| d.event_name.as_deref() == Some("Ak_Play_VO_Ep2_Pt1_06_Live_Claptrap"))
        {
            saw_added_security_dur = Some(req.fallback_duration_sec);
            door_pos_at_start = ctrl.actor_position("claptrap").expect("claptrap");
        }
        if (scan_t - 5.5).abs() < 0.06 {
            let ct_now = ctrl.actor_position("claptrap").expect("claptrap");
            let mx = f64::from(ct_now[0] - door_pos_at_start[0]);
            let my = f64::from(ct_now[1] - door_pos_at_start[1]);
            let moved = ow_core::num::sqrt_f64(mx * mx + my * my);
            held_at_5_5s = ctrl.is_front_door_hold_active()
                && !ctrl.is_front_door_id_scan_active()
                && moved < 5.0;
        }
        if scan_t >= 7.0 && !ctrl.is_front_door_hold_active() {
            released_after_6_75s = true;
            break;
        }
    }
    assert_eq!(
        saw_added_security_dur,
        Some(5.2),
        "VO_EP1_ADDED_SECURITY must have 5.2 s WEM duration"
    );
    assert!(
        held_at_5_5s,
        "at t=5.5 s (after 3.51 s scan beam, mid VO_EP1_ADDED_SECURITY), Claptrap must STILL hold at FrontDoor"
    );
    assert!(
        released_after_6_75s,
        "after 6.75 s (once VO_EP1_ADDED_SECURITY finishes), Claptrap must release from FrontDoor hold"
    );

    // 5d. Eye-Rip scream fallback durations (`09g` & `16` = 1.5 s, NOT 4.5 s).
    let mut eye_rip_doors = DoorsState::empty();
    let mut eye_rip_ctrl = EarlyCampaignController::for_map(
        "Glacial_P",
        origin,
        CampaignSaveState::new_game_opening(),
        LevelTravelPortalSet::empty(),
    );
    eye_rip_ctrl.skip_opening_cinematic();
    let mut saw_09g_dur = None;
    let mut saw_16_dur = None;
    for _ in 0..250 {
        let ct_pos = eye_rip_ctrl.actor_position("claptrap").expect("claptrap");
        let out = eye_rip_ctrl.step(0.1, ct_pos, 0.0, &mut eye_rip_doors);
        for d in &out.dialog_requests {
            match d.event_name.as_deref() {
                Some("Ak_Play_VO_Ep17_Pt1_09g_EchoX_Claptrap_01") => {
                    saw_09g_dur = Some(d.fallback_duration_sec);
                }
                Some("Ak_Play_VO_Ep2_Pt1_16_live_Claptrap") => {
                    saw_16_dur = Some(d.fallback_duration_sec);
                }
                _ => {}
            }
        }
        if saw_09g_dur.is_some() && saw_16_dur.is_some() {
            break;
        }
    }
    assert_eq!(
        saw_09g_dur,
        Some(1.5),
        "VO_EP1_EYE_RIP_ECHO (09g) must use 1.5 s WEM duration"
    );
    assert_eq!(
        saw_16_dur,
        Some(1.5),
        "VO_EP1_EYE_RIP_BLIND (16) must use 1.5 s WEM duration"
    );
}

#[test]
fn wave4b_bug5_late_attach_gameplay_world_suppresses_shifted_act1_vo_storm() {
    let mut sim = PlayWorld::new(
        flat_floor_world(),
        standing_mover(0.0, 0.0),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Glacial_P")
    .with_campaign_save(CampaignSaveState::new_game_opening());

    // Advance 4.0 s (> 0.5 s grace) without GameplayWorld: `EarlyCampaignController` already played 01a.
    let _ = step_sim_seconds(&mut sim, 4.0);

    // Late async `ow-world-bringup` attaches at t = 4.0 s and fires shifted-late 01a, 02, 04 dialogs!
    let mut late_vo_reply = GameplayStepReply::default();
    for ev in [
        "Ak_Play_VO_Ep2_Pt1_01a_live_Claptrap",
        "Ak_Play_VO_Ep2_Pt1_02_live_Claptrap",
        "Ak_Play_VO_Ep2_Pt1_04_Live_Claptrap",
    ] {
        late_vo_reply.kismet_dialogs.push(KismetDialogCommand {
            ak_event_id: None,
            event_name: ev.into(),
            speaker_hint: Some("DialogName_Claptrap".into()),
            is_echo: false,
            output_delay_sec: 0.0,
            group_path: None,
            tag_path: None,
        });
    }
    let seeded = Rc::new(RefCell::new(Vec::new()));
    let mut sim = sim.with_gameplay_world(Box::new(RecordingScriptedBackend::new(
        true,
        vec![late_vo_reply],
        seeded,
    )));

    let snap_late = sim.step(&[], FRAME_60).expect("late attach VO tick");
    assert!(
        snap_late.story_dialog_requests.is_empty(),
        "late-attached Kismet Act 1 intro dialogs (01a/02/04) must be suppressed, got {:?}",
        snap_late.story_dialog_requests
    );
    assert!(
        sim.kismet_live_telemetry().dialogs_deduplicated >= 3,
        "all 3 late-shifted Act 1 intro dialogs must be accounted as deduplicated"
    );

    // Meanwhile `EarlyCampaignController`'s own synced clock MUST still fire `02` on time at t = 15.0 s!
    let mut saw_on_time_02 = false;
    for _ in 0..720 {
        let s = sim.step(&[], FRAME_60).expect("step toward t=15s");
        if s.story_dialog_requests
            .iter()
            .any(|d| d.event_name.as_deref() == Some("Ak_Play_VO_Ep2_Pt1_02_live_Claptrap"))
        {
            saw_on_time_02 = true;
            break;
        }
    }
    assert!(
        saw_on_time_02,
        "EarlyCampaignController must still fire 02 on beat at t=15.0 s after suppressing late Kismet VO"
    );
}
