//! Wave A2-1 Live Engine Core Wire-Up E2E Verification Suite:
//! 1. `GameplayStepReply` -> `PlayWorld` visibility override + `ShovelSwitch` lockstep & reload reset
//! 2. Cooked soundscape active -> legacy `GlacialAmbience` suppressed (no double blizzard wind) + interior crossfade
//! 3. Claptrap smooth player-facing yaw without `25 deg` lock or door-wait freeze + `look_at_target_uu` plumbing
//! 4. `AnimNotify_AkEvent` spatial SFX dispatch on `AudioBus::Sfx` with VO-prefix dedup guard
//! 5. Real-install `#[ignore = "requires local BL2 install"]` proof on `Glacial_P` (`Glacial_Audio.upk` soundscape,
//!    `SceneRenderer::register_dynamic_actors_from_scene` + `InterpActor_30` `UnHide`, 4/4 cooked weather textures
//!    uploaded to `VfxRenderer`, and `AnimTree_PrimalBeastShared` `WillowSkelControl_LookAtActor` registration).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). All non-ignored tests use 100% synthetic fixtures (`AGENTS.md` rule 9).

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use ow_assets::animation::BoundClip;
use ow_assets::scene::{ExportKey, Scene};
use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkinSection, SkinVertex, SkeletalMesh};
use ow_assets::sound_volumes::{
    MapSoundscapeExtraction, ReplicatedAmbientSoundPlacement, SoundVolumeOcclusion,
    WwiseSoundVolumeZone,
};
use ow_assets::story_cast::{
    StoryActorArchetype, StoryAnimNotifyAkEvent, StoryAnimRole, StoryHeldPropKind,
};
use ow_core::DetMap;
use ow_core::units::Rotator;
use ow_host::ambient_vfx::{AmbientVfxState, load_cooked_glacial_weather_textures};
use ow_host::anim::pawns::WorldPawnSnapshot;
use ow_host::anim::tree::data::LookAtAxis;
use ow_host::anim::tree::eval::extract_look_at_controls_from_package;
use ow_host::audio::cues::{PlayAudioBridge, PlayAudioCue};
use ow_host::doors::{Door, DoorLockState, DoorsState};
use ow_host::down::{DownConfig, DownConstraints, DownPhase};
use ow_host::draw::DrawPlan;
use ow_host::early_campaign::{
    CLAPTRAP_TURN_RATE_RAD_PER_SEC, CookedAiMoveNode, CookedChapter1Anchors,
    EarlyCampaignController, OPENING_ACT1_SHOVEL_DETACH_SEC, OpeningCinematicPhase,
    shortest_yaw_delta_rad, slew_yaw_rad,
};
use ow_host::fast_travel_station::LevelTravelPortalSet;
use ow_host::movement::collide::CollisionWorld;
use ow_host::movement::geom::V3;
use ow_host::movement::{Brush, MovementParams, Mover};
use ow_host::play::world_sync::{GameplayStep, GameplayStepReply, GameplayStepRequest};
use ow_host::play::{
    ActionBridge, PlayDrawReport, PlayDrawer, PlayStats, PlayWorld,
    extract_merged_soundscape_from_scene, resolve_and_apply_actor_visibility,
};
use ow_host::render::{Drawer as _, Lighting, SCENE_HDR_FORMAT, SceneRenderer};
use ow_host::sim::{HudSnapshot, Simulation as _, Snapshot, UiSnapshot};
use ow_host::story_actors::{StoryActorDrawInstance, StoryActorLayer};
use ow_host::vfx::VfxRenderer;
use ow_host::world::kismet_runtime::{KismetAttachmentCommand, KismetSwitchCommand};
use ow_host::world::{WorldFrame, build_installed, take_kismet_frame_outputs};
use ow_save::campaign::CampaignSaveState;

const FRAME_60: Duration = Duration::from_micros(16_667);

fn find_cooked_dir() -> Option<PathBuf> {
    if let Ok(env_path) = std::env::var("OW_COOKED_DIR") {
        let p = PathBuf::from(env_path);
        if p.is_dir() {
            return Some(p);
        }
    }
    if let Ok(env_root) = std::env::var("OW_BL2_ROOT") {
        let p = PathBuf::from(env_root)
            .join("WillowGame")
            .join("CookedPCConsole");
        if p.is_dir() {
            return Some(p);
        }
    }
    for candidate in [
        r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
        r"D:\SteamLibrary\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
        r"E:\SteamLibrary\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
    ] {
        let p = PathBuf::from(candidate);
        if p.is_dir() {
            return Some(p);
        }
    }
    None
}

fn box_brush(lo: V3, hi: V3, source: u32) -> Brush {
    let pts: Vec<V3> = (0..8)
        .map(|i| {
            [
                if i & 1 == 0 { lo[0] } else { hi[0] },
                if i & 2 == 0 { lo[1] } else { hi[1] },
                if i & 4 == 0 { lo[2] } else { hi[2] },
            ]
        })
        .collect();
    Brush::from_hull(&pts, &[], source).expect("valid synthetic box brush")
}

fn flat_floor_world() -> CollisionWorld {
    CollisionWorld::new(vec![box_brush(
        [-20_000.0, -20_000.0, -200.0],
        [20_000.0, 20_000.0, 0.0],
        0,
    )])
}

fn standing_mover(x: f64, y: f64) -> Mover {
    let params = MovementParams::maya();
    let mut mover = Mover::spawn(params, [x, y, 80.0], Rotator::new(0, 0, 0));
    mover.velocity = [0.0; 3];
    mover
}

fn snapshot_with_eye(eye: [f32; 3], sim_time: Duration) -> Snapshot {
    let mut sim = PlayWorld::new(
        flat_floor_world(),
        standing_mover(f64::from(eye[0]), f64::from(eye[1])),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    );
    let mut snap = sim.step(&[], FRAME_60).expect("seed snapshot");
    snap.sim_time = sim_time;
    if let Some(view) = snap.view.as_mut() {
        view.eye = eye;
        view.rotation = Rotator::new(0, 0, 0);
        view.fly = false;
    }
    snap
}

struct ScriptedRepliesBackend {
    kismet_active: bool,
    replies: VecDeque<GameplayStepReply>,
    ticks: u64,
}

impl ScriptedRepliesBackend {
    fn new(kismet_active: bool, replies: Vec<GameplayStepReply>) -> Self {
        Self {
            kismet_active,
            replies: replies.into(),
            ticks: 0,
        }
    }
}

impl GameplayStep for ScriptedRepliesBackend {
    fn step_gameplay(&mut self, _req: &GameplayStepRequest) -> GameplayStepReply {
        self.ticks += 1;
        let mut rep = self.replies.pop_front().unwrap_or_default();
        rep.world_frame.ticks = self.ticks;
        if self.kismet_active && rep.kismet_diagnostics.sequences_indexed == 0 {
            rep.kismet_diagnostics.sequences_indexed = 1;
        }
        rep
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
        self.kismet_active
    }
}

fn synthetic_two_bone_mesh() -> SkeletalMesh {
    let bones = vec![
        Bone::new("Bone_ROOT", None, BoneTransform::IDENTITY),
        Bone::new(
            "Bone_Body",
            Some(0),
            BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 40.0]),
        ),
    ];
    let vertices = vec![
        SkinVertex::new([0.0, 0.0, 0.0], [0.0, 0.0], 0, vec![Influence::new(0, 1.0)]),
        SkinVertex::new([10.0, 0.0, 0.0], [1.0, 0.0], 1, vec![Influence::new(1, 1.0)]),
        SkinVertex::new([0.0, 10.0, 40.0], [0.0, 1.0], 2, vec![Influence::new(1, 1.0)]),
    ];
    SkeletalMesh::new(
        bones,
        vertices,
        vec![0, 1, 2],
        vec![SkinSection::new(0, 0, 1)],
        vec!["Synth.Mat".into()],
    )
}

// ====================================================================================================
// Synthetic Test 1: GameplayStepReply -> PlayWorld visibility overrides + ShovelSwitch lockstep & reset
// ====================================================================================================

#[test]
fn gameplay_reply_propagates_visibility_overrides_shovel_switch_lockstep_and_resets_on_reload() {
    // Tick 1: Claptrap equips held shovel (`ShovelSwitch = 1`), cinematic mode & input lock active.
    let mut tick1 = GameplayStepReply::default();
    tick1.switch_commands.push(KismetSwitchCommand {
        actor_path: "TheWorld.PersistentLevel.WillowAIPawn_0".into(),
        switch_name: "ShovelSwitch".into(),
        new_value: 1,
    });
    tick1.attachment_commands.push(KismetAttachmentCommand {
        target_actor: "TheWorld.PersistentLevel.InterpActor_30".into(),
        parent_actor: "TheWorld.PersistentLevel.WillowAIPawn_0".into(),
        bone_or_socket: Some("Bone_FingerR_A".into()),
        detach: false,
    });
    tick1.cinematic_mode = Some(true);
    tick1.input_locked = Some(true);

    // Tick 2: `t = 22.75 s` shovel plant: `ShovelSwitch = 0` AND `InterpActor_30` unhides in lockstep!
    let mut tick2 = GameplayStepReply::default();
    tick2.switch_commands.push(KismetSwitchCommand {
        actor_path: "TheWorld.PersistentLevel.WillowAIPawn_0".into(),
        switch_name: "ShovelSwitch".into(),
        new_value: 0,
    });
    tick2.visibility_overrides.push((
        "TheWorld.PersistentLevel.InterpActor_30".into(),
        true,
    ));
    tick2.visibility_overrides.push((
        "TheWorld.PersistentLevel.InterpActor_SnowClump1".into(),
        false,
    ));
    tick2.cinematic_mode = Some(false);
    tick2.input_locked = Some(false);

    // Tick 3: `ShovelSwitch = 0` alone (without explicit visibility override) after reset must
    // synthesize lockstep `InterpActor_30 = true` so Claptrap's held shovel NEVER disappears while
    // the planted snow shovel is still hidden.
    let mut tick3 = GameplayStepReply::default();
    tick3.switch_commands.push(KismetSwitchCommand {
        actor_path: "TheWorld.PersistentLevel.WillowAIPawn_0".into(),
        switch_name: "ShovelSwitch".into(),
        new_value: 0,
    });

    let bridge = ActionBridge::default();
    let mut sim = PlayWorld::new(
        flat_floor_world(),
        standing_mover(0.0, 0.0),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Glacial_P")
    .with_action_bridge(bridge)
    .with_campaign_save(CampaignSaveState::new_game_opening())
    .with_gameplay_world(Box::new(ScriptedRepliesBackend::new(
        true,
        vec![tick1, tick2, tick3],
    )));

    // Step 1: ShovelSwitch = 1 keeps Claptrap's hand shovel active (`StoryHeldPropKind::Shovel`).
    let snap1 = sim.step(&[], FRAME_60).expect("step 1");
    assert_eq!(sim.live_claptrap_shovel_switch(), Some(1));
    assert!(!sim.live_planted_shovel_visible());
    assert_eq!(sim.live_kismet_cinematic_mode(), Some(true));
    assert_eq!(sim.live_kismet_input_locked(), Some(true));
    assert_eq!(sim.recent_kismet_attachment_cmds().len(), 1);
    let ct_ov1 = snap1
        .story_actor_pose_overrides
        .iter()
        .find(|(id, _)| id == "claptrap")
        .map(|(_, ov)| ov.held_prop);
    assert_eq!(
        ct_ov1,
        Some(Some(StoryHeldPropKind::Shovel)),
        "live Kismet ShovelSwitch=1 must hold Claptrap's shovel while InterpActor_30 is hidden"
    );

    // Step 2: ShovelSwitch = 0 + InterpActor_30 unhide drop held shovel in exact lockstep & queue overrides.
    let snap2 = sim.step(&[], FRAME_60).expect("step 2");
    assert_eq!(sim.live_claptrap_shovel_switch(), Some(0));
    assert!(sim.live_planted_shovel_visible());
    assert_eq!(sim.live_kismet_cinematic_mode(), Some(false));
    assert_eq!(sim.live_kismet_input_locked(), Some(false));
    let ct_ov2 = snap2
        .story_actor_pose_overrides
        .iter()
        .find(|(id, _)| id == "claptrap")
        .map(|(_, ov)| ov.held_prop);
    assert_eq!(
        ct_ov2,
        Some(Some(StoryHeldPropKind::None)),
        "once InterpActor_30 unhides and ShovelSwitch=0, Claptrap's held shovel must hide in lockstep"
    );
    let drained = sim.take_pending_visibility_overrides();
    assert_eq!(
        drained,
        vec![
            ("TheWorld.PersistentLevel.InterpActor_30".to_string(), true),
            ("TheWorld.PersistentLevel.InterpActor_SnowClump1".to_string(), false),
        ]
    );
    assert!(
        sim.take_pending_visibility_overrides().is_empty(),
        "second drain must be empty"
    );

    // Reload / reset clears dynamic visibility & ShovelSwitch lockstep state cleanly.
    sim.reset_kismet_dynamic_actor_state();
    assert_eq!(sim.live_claptrap_shovel_switch(), None);
    assert!(!sim.live_planted_shovel_visible());
    assert_eq!(sim.live_kismet_cinematic_mode(), None);
    assert_eq!(sim.live_kismet_input_locked(), None);
    assert!(sim.pending_visibility_overrides().is_empty());

    // Step 3: `ShovelSwitch = 0` alone synthesizes lockstep `InterpActor_30 = true` so the shovel
    // never vanishes from both Claptrap's hand and the snowbank.
    let _snap3 = sim.step(&[], FRAME_60).expect("step 3");
    assert!(sim.live_planted_shovel_visible());
    let lockstep_overrides = sim.take_pending_visibility_overrides();
    assert!(
        lockstep_overrides
            .iter()
            .any(|(p, vis)| p.ends_with("InterpActor_30") && *vis),
        "ShovelSwitch=0 without prior unhide must synthesize InterpActor_30=true in lockstep: {lockstep_overrides:?}"
    );
}

// ====================================================================================================
// Synthetic Test 2: Cooked soundscape suppresses legacy GlacialAmbience + drives interior crossfade
// ====================================================================================================

#[test]
fn cooked_soundscape_suppresses_legacy_glacial_ambience_and_crossfades_interior_volume() {
    let report = Rc::new(RefCell::new(PlayDrawReport::default()));
    let mut audio = PlayAudioBridge::new_headless(None, 48_000, "Glacial_P");
    // Simulate legacy ambience having been triggered before the cooked soundscape loaded.
    let _ = audio.trigger(PlayAudioCue::GlacialAmbience);

    let soundscape = MapSoundscapeExtraction {
        replicated_ambient_sounds: vec![ReplicatedAmbientSoundPlacement {
            level: "Glacial_Audio".into(),
            actor_path: "TheWorld.PersistentLevel.WillowReplicatedAmbientSound_2".into(),
            name: "WillowReplicatedAmbientSound_2".into(),
            location: [0.0, 0.0, 0.0],
            play_event: Some("Ak_Play_Map_Glacial_Wind_Blizzard_Start".into()),
            play_event_path: None,
            stop_event: None,
            enabled: true,
            max_attenuation_radius: Some(125_000.0),
            min_duration_sec: None,
            max_duration_sec: None,
        }],
        sound_volumes: vec![
            WwiseSoundVolumeZone {
                level: "Glacial_Audio".into(),
                actor_path: "TheWorld.PersistentLevel.WwiseSoundVolume_0".into(),
                name: "WwiseSoundVolume_0".into(),
                location: [0.0, 0.0, 0.0],
                midpoint_uu: [0.0, 0.0, 0.0],
                radius_uu: 50_000.0,
                bounds_min: None,
                bounds_max: None,
                convex_hulls: Vec::new(),
                ambient_sound_event: Some("Ak_Play_Map_Glacial_Wind_Blizzard_Start".into()),
                ambient_sound_event_path: None,
                reverb_effect: None,
                effect_sound_bank: None,
                auto_play: true,
                occluded_volumes: Vec::new(),
                suppressed_environments: Vec::new(),
            },
            WwiseSoundVolumeZone {
                level: "Glacial_Audio".into(),
                actor_path: "TheWorld.PersistentLevel.WwiseSoundVolume_1".into(),
                name: "WwiseSoundVolume_1".into(),
                location: [1_000.0, 0.0, 0.0],
                midpoint_uu: [1_000.0, 0.0, 0.0],
                radius_uu: 400.0,
                bounds_min: None,
                bounds_max: None,
                convex_hulls: Vec::new(),
                ambient_sound_event: Some("Ak_Play_Map_Glacial_Interior_Igloo".into()),
                ambient_sound_event_path: None,
                reverb_effect: Some("Interior_Igloo".into()),
                effect_sound_bank: None,
                auto_play: true,
                occluded_volumes: vec![SoundVolumeOcclusion {
                    sound_volume_path: Some("TheWorld.PersistentLevel.WwiseSoundVolume_0".into()),
                    max_occlusion: 1.0,
                    fade_distance: 200.0,
                    fade_in: true,
                    external_fade: true,
                }],
                suppressed_environments: vec![
                    "TheWorld.PersistentLevel.WwiseSoundVolume_0".into(),
                ],
            },
        ],
    };

    let mut drawer = PlayDrawer::new_headless(report)
        .with_map_name("Glacial_P")
        .with_ambient_vfx(AmbientVfxState::arctic_blizzard(1.0))
        .with_audio(audio)
        .with_soundscape(soundscape);

    assert!(drawer.is_soundscape_active());
    assert!(
        !drawer.audio().expect("audio").stats().ambience_active,
        "legacy GlacialAmbience must be stopped immediately when cooked soundscape is active"
    );

    // Tick outdoors (`eye = [0, 0, 80]`, `weather_exposure = 1.0`): exterior blizzard active,
    // interior blend = 0.0, and even an extra `PlayAudioCue::GlacialAmbience` cue stays suppressed!
    let mut snap_out = snapshot_with_eye([0.0, 0.0, 80.0], Duration::from_millis(100));
    snap_out.weather_exposure = 1.0;
    snap_out.extra_audio_cues.push(PlayAudioCue::GlacialAmbience);
    drawer.snapshot(&snap_out);
    {
        let audio_ref = drawer.audio().expect("audio");
        assert!(
            !audio_ref.stats().ambience_active,
            "legacy GlacialAmbience must remain suppressed while cooked soundscape is active"
        );
        let svm = audio_ref.sound_volume_manager();
        assert_eq!(svm.replicated_sound_count(), 1);
        assert_eq!(svm.volume_count(), 2);
        assert!(svm.interior_blend() < 0.05);
        assert!(svm.exterior_blend() > 0.95);
    }

    // Walk inside `WwiseSoundVolume_1` (`eye = [1000, 0, 80]`, `weather_exposure = 0.0`) over 2.5 s:
    // interior blend smoothly ramps toward 1.0 and exterior blizzard ducks cleanly.
    for step in 1..=25 {
        let mut snap_in =
            snapshot_with_eye([1_000.0, 0.0, 80.0], Duration::from_millis(100 + step * 100));
        snap_in.weather_exposure = 0.0;
        drawer.snapshot(&snap_in);
    }
    let svm_in = drawer.audio().expect("audio").sound_volume_manager();
    assert!(
        svm_in.interior_blend() > 0.85,
        "interior blend must ramp smoothly inside WwiseSoundVolume_1, got {}",
        svm_in.interior_blend()
    );
    assert!(
        svm_in.active_interior_volume_count() >= 1,
        "interior igloo volume must be active inside WwiseSoundVolume_1"
    );
    assert!(
        svm_in.exterior_blend() < 0.40,
        "exterior blizzard must duck smoothly indoors, got {}",
        svm_in.exterior_blend()
    );

    // Also verify camera velocity & viewport aspect plumbing into `AmbientVfxState`.
    let mut snap_sprint = snapshot_with_eye([1_060.0, 0.0, 80.0], Duration::from_millis(2_700));
    snap_sprint.weather_exposure = 1.0;
    drawer.snapshot(&snap_sprint);
    let cam_vel = drawer.ambient_vfx().expect("ambient").camera_velocity();
    assert!(
        (cam_vel[0] - 600.0).abs() < 25.0,
        "camera velocity must feed into AmbientVfxState for PSA_Velocity streaks, got {cam_vel:?}"
    );
}

// ====================================================================================================
// Synthetic Test 3: Claptrap smooth player-facing yaw (no 25 deg lock / door freeze) + look-at plumbing
// ====================================================================================================

#[test]
fn claptrap_tracks_player_yaw_smoothly_without_25_deg_lock_or_door_freeze_and_plumbs_look_at() {
    // 3a. Verify frame-rate-invariant exponential yaw slew matches `RotationRate.Yaw = 40000`.
    let big_step = slew_yaw_rad(0.0, 1.0, CLAPTRAP_TURN_RATE_RAD_PER_SEC, 0.10);
    let mut small_steps = 0.0f32;
    for _ in 0..10 {
        small_steps = slew_yaw_rad(small_steps, 1.0, CLAPTRAP_TURN_RATE_RAD_PER_SEC, 0.01);
    }
    assert!(
        (big_step - small_steps).abs() < 0.02,
        "slew_yaw_rad must be frame-rate-invariant (1x0.1s={big_step}, 10x0.01s={small_steps})"
    );
    assert!(
        CLAPTRAP_TURN_RATE_RAD_PER_SEC <= 3.85 && CLAPTRAP_TURN_RATE_RAD_PER_SEC >= 3.80,
        "CLAPTRAP_TURN_RATE_RAD_PER_SEC must match RotationRate.Yaw=40000 (~3.835 rad/s)"
    );

    // 3b. Act 1 digging (`t < 22.75 s`) preserves authored `stage_yaw`, then Act 2 (`IntroSpeech`)
    // smoothly tracks the player's position even for small angles (< 25 deg!) without locking to `stage_yaw`.
    let origin = [0.0f32, 0.0, 0.0];
    let stage_node = CookedAiMoveNode {
        location_uu: [320.0, 0.0, 0.0],
        yaw_rad: 2.90, // ~166 deg, ~14 deg off from directly facing origin (pi = 3.14159) — inside old 25 deg deadband!
        is_ai_move_node: true,
        next_indices: [u16::MAX; 4],
        next_count: 0,
        prev_indices: [u16::MAX; 4],
        prev_count: 0,
    };
    let mut anchors = CookedChapter1Anchors::default();
    anchors.move_nodes[0] = stage_node;
    anchors.move_node_count = 1;

    let mut doors = DoorsState::empty();
    let mut ctrl = EarlyCampaignController::for_map(
        "Glacial_P",
        origin,
        CampaignSaveState::new_game_opening(),
        LevelTravelPortalSet::empty(),
    )
    .with_cooked_chapter1_anchors(anchors);

    // During Act 1 snow digging (`t = 5 s < 22.75 s`), authored prop-facing `stage_yaw` is preserved.
    let f_dig = ctrl.step(5.0, origin, 0.0, &mut doors);
    let ct_dig = f_dig
        .actors
        .iter()
        .find(|a| a.id == "claptrap")
        .expect("claptrap");
    assert!(
        shortest_yaw_delta_rad(ct_dig.yaw_rad, stage_node.yaw_rad).abs() < 1e-3,
        "Act 1 digging (< {OPENING_ACT1_SHOVEL_DETACH_SEC} s) must preserve authored stage_yaw"
    );

    // Advance past Act 1 into Act 2 (`IntroSpeech`) and move the player to +Y side from Claptrap:
    // Claptrap MUST smoothly turn to face the player instead of staying locked to `stage_yaw`!
    for _ in 0..55 {
        let _ = ctrl.step(0.5, origin, 0.0, &mut doors);
    }
    assert!(matches!(
        ctrl.opening_phase(),
        OpeningCinematicPhase::Act2WelcomeEcho { .. }
    ));
    let player_side = [320.0 - 280.0, 140.0, 0.0];
    let expected_yaw = ow_core::num::atan2_f64(
        f64::from(player_side[1]),
        f64::from(player_side[0] - 320.0),
    ) as f32;
    let mut last_yaw = 0.0f32;
    for _ in 0..30 {
        let f = ctrl.step(0.05, player_side, 0.0, &mut doors);
        last_yaw = f
            .actors
            .iter()
            .find(|a| a.id == "claptrap")
            .expect("claptrap")
            .yaw_rad;
    }
    assert!(
        shortest_yaw_delta_rad(last_yaw, expected_yaw).abs() < 0.05,
        "Act 2 Claptrap must smoothly track player yaw (got {last_yaw}, expected {expected_yaw})"
    );

    // 3c. Blocked at a closed door (sighted, not scanning/hacking): Claptrap must turn smoothly
    // toward the player instead of freezing on the closed door's heading.
    let closed_door = Door::synthetic_sliding(
        ExportKey { level: 0, export: 1 },
        "TestClosedDoor",
        [400.0, 0.0, 0.0],
        [0.0, 0.0, 200.0],
        1.0,
        DoorLockState::LockedByStory {
            reason: "test_door".into(),
        },
        Some("test_door".into()),
        None,
    );
    let mut closed_doors = DoorsState::from_doors(vec![closed_door]);
    let mut wait_ctrl = EarlyCampaignController::for_map(
        "Glacial_P",
        [0.0, 0.0, 0.0],
        CampaignSaveState::new_game_opening(),
        LevelTravelPortalSet::empty(),
    );
    wait_ctrl.skip_opening_cinematic();
    // Place sighted Claptrap waiting near the closed door, with player off to +Y.
    let player_beside_door = [240.0, 260.0, 0.0];
    let mut ct_wait_yaw = 0.0f32;
    let mut ct_wait_pos = [0.0f32; 3];
    for _ in 0..40 {
        let f = wait_ctrl.step(0.05, player_beside_door, 0.0, &mut closed_doors);
        if let Some(ct) = f.actors.iter().find(|a| a.id == "claptrap") {
            ct_wait_yaw = ct.yaw_rad;
            ct_wait_pos = ct.feet_pos_uu;
        }
    }
    let expected_wait_yaw = ow_core::num::atan2_f64(
        f64::from(player_beside_door[1] - ct_wait_pos[1]),
        f64::from(player_beside_door[0] - ct_wait_pos[0]),
    ) as f32;
    assert!(
        shortest_yaw_delta_rad(ct_wait_yaw, expected_wait_yaw).abs() < 0.08,
        "sighted Claptrap waiting near door must face player smoothly (got {ct_wait_yaw}, expected {expected_wait_yaw})"
    );

    // 3d. Verify `PlayDrawer::snapshot` plumbs `look_at_target_uu = Some(player_eye)` into
    // `StoryActorLayer` for Claptrap (when sighted & not digging) AND Bullymongs, and clears it
    // when blinded or departed.
    let mut drawer = PlayDrawer::new_headless(Rc::new(RefCell::new(PlayDrawReport::default())));
    let player_eye = [120.0f32, 45.0, 140.0];
    let mut snap = snapshot_with_eye(player_eye, Duration::from_millis(100));
    let mut ct_inst = StoryActorDrawInstance::new(
        "claptrap",
        StoryActorArchetype::Claptrap,
        [240.0, 45.0, 0.0],
        std::f32::consts::PI,
    );
    ct_inst.anim_role = StoryAnimRole::IntroSpeech;
    let mut bm_inst = StoryActorDrawInstance::new(
        "bullymong_1",
        StoryActorArchetype::BullymongAdult,
        [400.0, 0.0, 0.0],
        std::f32::consts::PI,
    );
    bm_inst.anim_role = StoryAnimRole::Idle;
    snap.story_actors = vec![ct_inst, bm_inst];
    drawer.snapshot(&snap);

    assert_eq!(
        drawer.story_actors().actor_look_at_target("claptrap"),
        Some(player_eye),
        "PlayDrawer must plumb player eye into StoryActorLayer look_at_target for Claptrap"
    );
    assert_eq!(
        drawer.story_actors().actor_look_at_target("bullymong_1"),
        Some(player_eye),
        "PlayDrawer must plumb player eye into StoryActorLayer look_at_target for Bullymong"
    );

    // Blinded Claptrap clears look-at target cleanly.
    snap.claptrap_blinded = true;
    drawer.snapshot(&snap);
    assert_eq!(
        drawer.story_actors().actor_look_at_target("claptrap"),
        None,
        "blinded Claptrap must not receive a look-at target"
    );
}

// ====================================================================================================
// Synthetic Test 4: AnimNotify_AkEvent SFX dispatch on AudioBus::Sfx with VO-prefix dedup guard
// ====================================================================================================

#[test]
fn story_actor_anim_notify_dispatches_sfx_and_blocks_vo_prefix_events() {
    let report = Rc::new(RefCell::new(PlayDrawReport::default()));
    let audio = PlayAudioBridge::new_headless(None, 48_000, "Glacial_P");
    let mut drawer = PlayDrawer::new_headless(report).with_audio(audio);

    let mesh = synthetic_two_bone_mesh();
    let clip = BoundClip::new(
        "Claptrap_Introduction",
        30.0,
        30,
        vec![
            Some(vec![BoneTransform::IDENTITY; 30]),
            Some(vec![
                BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 40.0]);
                30
            ]),
        ],
    );
    let mut clips = DetMap::new();
    clips.insert(StoryAnimRole::IntroSpeech, clip);

    let mut clip_notifies = DetMap::new();
    clip_notifies.insert(
        StoryAnimRole::IntroSpeech,
        vec![
            StoryAnimNotifyAkEvent::new(
                0.20,
                "Ak_Play_CT_ServoShort_HighPerc",
                "Ake_Fol.Ak_Play_CT_ServoShort_HighPerc",
                Some("Bone_Body".into()),
            )
            .expect("servo notify"),
            StoryAnimNotifyAkEvent::new(
                0.35,
                "Ak_Play_VO_Ep2_Pt1_04_Live_Claptrap",
                "Ake_VO.Ak_Play_VO_Ep2_Pt1_04_Live_Claptrap",
                None,
            )
            .expect("vo notify"),
            StoryAnimNotifyAkEvent::new(
                0.40,
                "VO_Repeat_Guard_Test",
                "Ake_VO.VO_Repeat_Guard_Test",
                None,
            )
            .expect("vo prefix notify"),
            StoryAnimNotifyAkEvent::new(
                0.45,
                "Ak_Play_Seq_Ep01_Claptrap_Shovel_In",
                "Ake_Seq.Ak_Play_Seq_Ep01_Claptrap_Shovel_In",
                None,
            )
            .expect("shovel notify"),
        ],
    );

    assert!(drawer.story_actors_mut().register_mesh_template(
        StoryActorArchetype::Claptrap,
        mesh,
        clips,
        clip_notifies,
        0.0
    ));

    // Seed listener pose via Snapshot.
    let snap = snapshot_with_eye([0.0, 0.0, 80.0], Duration::from_millis(100));
    drawer.snapshot(&snap);

    // Advance CPU frame from t=0.0 -> t=0.60 crossing all 4 notifies (2 SFX + 2 VO-prefixed).
    let mut inst = StoryActorDrawInstance::new(
        "claptrap",
        StoryActorArchetype::Claptrap,
        [200.0, 0.0, 0.0],
        0.0,
    );
    inst.anim_role = StoryAnimRole::IntroSpeech;
    inst.anim_time_sec = 0.0;
    let _ = drawer.story_actors_mut().evaluate_cpu_frame(&[inst.clone()], Some(0.016));
    inst.anim_time_sec = 0.60;
    let _ = drawer.story_actors_mut().evaluate_cpu_frame(&[inst], Some(0.60));

    let dispatched = drawer.drain_and_dispatch_story_anim_notifies();
    assert_eq!(dispatched, 2, "must dispatch exactly the 2 non-VO foley notifies");
    assert_eq!(
        drawer.anim_notify_dispatch_counts(),
        (2, 2),
        "must record 2 SFX foley dispatches and 2 VO-prefix suppressions"
    );
    assert_eq!(
        drawer.drain_and_dispatch_story_anim_notifies(),
        0,
        "draining twice without advancing must emit 0 duplicate notifies"
    );
}

// ====================================================================================================
// Real-Install Test: Glacial_P full Wave A2-1 live wire-up proof
// ====================================================================================================

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_glacial_p_wave_a2_1_soundscape_shovel_unhide_weather_and_look_at() {
    let cooked_dir = find_cooked_dir().expect("local BL2 CookedPCConsole directory not found");

    // 1. Load Glacial_P Scene + extract merged soundscape (including Glacial_Audio.upk) into
    //    PlayAudioBridge, verifying WillowReplicatedAmbientSound_2 + 3 WwiseSoundVolumes AND
    //    suppression of legacy GlacialAmbience.
    let (scene, defs, _space) =
        Scene::load_at_cached(&cooked_dir, "Glacial_P", None).expect("Scene::load_at_cached Glacial_P");
    let soundscape =
        extract_merged_soundscape_from_scene(&defs, &scene, Some(&cooked_dir), "Glacial_P");
    assert!(
        soundscape
            .replicated_ambient_sounds
            .iter()
            .any(|r| r.name == "WillowReplicatedAmbientSound_2"),
        "expected WillowReplicatedAmbientSound_2 in merged Glacial_P soundscape"
    );
    assert_eq!(
        soundscape.sound_volumes.len(),
        3,
        "expected all 3 WwiseSoundVolume zones from Glacial_Audio.upk"
    );

    let audio = PlayAudioBridge::new_headless(Some(&cooked_dir), 48_000, "Glacial_P");
    let drawer = PlayDrawer::new_headless(Rc::new(RefCell::new(PlayDrawReport::default())))
        .with_map_name("Glacial_P")
        .with_audio(audio)
        .with_soundscape(soundscape);
    assert!(drawer.is_soundscape_active());
    assert!(
        !drawer.audio().expect("audio").stats().ambience_active,
        "legacy GlacialAmbience must be suppressed once Glacial_Audio soundscape loads"
    );
    let svm = drawer.audio().expect("audio").sound_volume_manager();
    assert_eq!(svm.volume_count(), 3);
    assert!(svm.replicated_sound_count() >= 1);

    // 2. Verify SceneRenderer::register_dynamic_actors_from_scene registers InterpActor_30
    //    (initially_hidden == true), and resolving real ClaptrapIntro's UnHide via
    //    scene.find_placements_for_actor flips is_actor_visible == true cleanly!
    let shovel_matches = scene.find_placements_for_actor("TheWorld.PersistentLevel.InterpActor_30");
    assert!(
        !shovel_matches.is_empty(),
        "Glacial_P scene must retain TheWorld.PersistentLevel.InterpActor_30"
    );
    assert!(
        shovel_matches.iter().all(|(_, p)| p.is_hidden()),
        "InterpActor_30 must start initially_hidden == true"
    );

    // Run real Glacial_P World + KismetRuntime ClaptrapIntro until InterpActor_30 unhides.
    let (mut world, _summary) =
        build_installed(cooked_dir.clone(), "Glacial_P".into(), ow_core::ParityMode::Off)
            .expect("build_installed Glacial_P");
    let mut all_vis: Vec<(String, bool)> = Vec::new();
    let mut all_switches: Vec<KismetSwitchCommand> = Vec::new();
    for _ in 0..260 {
        let _ = world.tick(0.1);
        let out = take_kismet_frame_outputs(&world.vm);
        all_vis.extend(out.visibility_overrides);
        all_switches.extend(out.switch_cmds);
    }
    let unhide_override = all_vis
        .iter()
        .find(|(p, vis)| p.to_ascii_lowercase().ends_with("interpactor_30") && *vis)
        .cloned()
        .expect("ClaptrapIntro must emit InterpActor_30 UnHide override");
    assert!(
        all_switches
            .iter()
            .any(|s| s.switch_name.eq_ignore_ascii_case("ShovelSwitch") && s.new_value == 1),
        "ClaptrapIntro must emit ShovelSwitch = 1"
    );
    assert!(
        all_switches
            .iter()
            .any(|s| s.switch_name.eq_ignore_ascii_case("ShovelSwitch") && s.new_value == 0),
        "ClaptrapIntro must emit ShovelSwitch = 0"
    );

    let instance = wgpu::Instance::default();
    let adapter = ow_host::executor::block_on(
        instance.request_adapter(&wgpu::RequestAdapterOptions::default()),
    )
    .expect("wgpu adapter");
    let (device, queue) = ow_host::executor::block_on(
        adapter.request_device(&wgpu::DeviceDescriptor::default()),
    )
    .expect("wgpu device");

    let plan = DrawPlan::build(&scene);
    let mut dummy_tex = |_path: &str| Err("no texture needed for visibility test".to_string());
    let mut renderer = SceneRenderer::new(
        &device,
        &queue,
        wgpu::TextureFormat::Bgra8UnormSrgb,
        &plan,
        Lighting::viewer(),
        &mut dummy_tex,
    )
    .expect("SceneRenderer::new");
    let registered = renderer.register_dynamic_actors_from_scene(&scene);
    renderer.reset_actor_visibility();
    assert!(registered >= 1, "expected InterpActor_30 registered as dynamic actor");
    let exact_shovel_path = &shovel_matches[0].1.path;
    assert_eq!(
        renderer.is_actor_initially_hidden(exact_shovel_path),
        Some(true),
        "InterpActor_30 must register with initially_hidden == true"
    );
    assert_eq!(
        renderer.is_actor_visible(exact_shovel_path),
        Some(false),
        "InterpActor_30 must start hidden before UnHide"
    );
    assert!(
        resolve_and_apply_actor_visibility(
            &mut renderer,
            Some(&scene),
            &unhide_override.0,
            unhide_override.1
        ),
        "resolving ClaptrapIntro's UnHide via scene.find_placements_for_actor must succeed"
    );
    assert_eq!(
        renderer.is_actor_visible(exact_shovel_path),
        Some(true),
        "InterpActor_30 must flip to is_actor_visible == true after UnHide"
    );

    // 3. Decode & upload all 4/4 Glacial_P.upk cooked weather textures into VfxRenderer.
    let weather_tex = load_cooked_glacial_weather_textures(&cooked_dir);
    assert_eq!(
        weather_tex.loaded_count(),
        4,
        "Glacial_P.upk must decode all 4/4 cooked weather textures"
    );
    let mut vfx = VfxRenderer::new(&device, SCENE_HDR_FORMAT).expect("VfxRenderer::new");
    let uploaded = vfx.upload_cooked_weather_textures(&device, &queue, &weather_tex);
    assert_eq!(uploaded, 4);
    assert!(vfx.has_cooked_weather_textures());
    assert!(vfx.has_cooked_screen_textures());

    // 4. Extract AnimTree_PrimalBeastShared LookAt controls from Glacial_Dynamic.upk and register
    //    them onto StoryActorLayer.
    let mut primal_controls = Vec::new();
    for level in &scene.levels {
        let pkg = defs.packages().shared(level.package);
        let found = extract_look_at_controls_from_package(&pkg, Some("AnimTree_PrimalBeastShared"));
        if !found.is_empty() {
            primal_controls = found;
            break;
        }
    }
    assert!(
        !primal_controls.is_empty(),
        "expected cooked WillowSkelControl_LookAtActor on AnimTree_PrimalBeastShared"
    );
    assert_eq!(primal_controls[0].look_at_axis, LookAtAxis::Z);
    assert!(primal_controls[0].invert_look_at_axis);

    let mut story_layer = StoryActorLayer::new();
    assert!(story_layer.register_mesh_template(
        StoryActorArchetype::BullymongAdult,
        synthetic_two_bone_mesh(),
        DetMap::new(),
        DetMap::new(),
        0.0
    ));
    assert!(
        story_layer
            .set_archetype_look_at_controls(StoryActorArchetype::BullymongAdult, primal_controls),
        "AnimTree_PrimalBeastShared LookAt controls must register cleanly on StoryActorLayer"
    );
}
