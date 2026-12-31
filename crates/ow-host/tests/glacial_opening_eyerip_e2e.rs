//! Synthetic E2E verification suite for Wave G1-3:
//! Beats 1-6 Opening Revival, Eye-Rip Parity, `StoryActorLayer` Combat/Streaming Upgrade,
//! `hud_movie` Bootup & `LEVEL UP!`, Continuous-`dt` `arms.rs`, and `angel_vog.rs` Consolidation.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! Synthetic fixtures only (no game files, no verbatim dialogue, no config path literals).

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::Duration;

use ow_assets::animation::BoundClip;
use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkeletalMesh, SkinVertex};
use ow_assets::story_cast::{StoryActorArchetype, StoryAnimRole, StoryHeldPropKind};
use ow_core::units::Rotator;
use ow_host::angel_vog::{AngelVogState, VogCaller};
use ow_host::anim::arms::{
    Arms, ArmsAction, ArmsLayer, INTRO_CAMERA_MAX_DOWNWARD_PITCH_DEG,
    INTRO_CAMERA_MIN_FEET_CLEARANCE_UU, MAX_CONTINUOUS_FRAME_DT_SECS, NativeHandsClips,
};
use ow_host::anim::pawns::WorldPawnSnapshot;
use ow_host::anim::pose::{Skeleton, Wrap};
use ow_host::anim::tree::{ClipLibrary, TreeDef};
use ow_host::audio::{
    DIALOG_RECENT_REPLAY_COOLDOWN_SEC, DialogEnqueueOutcome, DialogLineRequest, DialogQueueState,
};
use ow_host::doors::{Door, DoorLockState, DoorsState, StoryInteractableState};
use ow_host::down::{DownConfig, DownConstraints, DownPhase};
use ow_host::early_campaign::{
    BOSS_ID_KNUCKLE_DRAGGER, CLAPTRAP_ESCORT_MAX_SEGMENT_UU, CLAPTRAP_INDOOR_FLOOR_PROBE_UP_UU,
    CLAPTRAP_OUTDOOR_FLOOR_PROBE_UP_UU, Chapter1RendezvousRole, CookedAiMoveNode,
    CookedChapter1Anchors, CookedEyeRipMatinee, CookedMatineeActorGroup, CookedMatineeCameraGroup,
    CookedRendezvousGate, CookedTriggerShape, DOOR_TAG_GLACIAL_BACK_EXIT,
    DOOR_TAG_GLACIAL_COURTYARD_GATE, DOOR_TAG_GLACIAL_CREVASSE_CONTAINER,
    DOOR_TAG_GLACIAL_DOGGY_DOOR, DOOR_TAG_GLACIAL_FRONT_DOOR, EYE_RIP_CLAPTRAP_FINAL_POS_UU,
    EarlyCampaignController, EarlyCampaignInteractKind, FLAG_CLAPTRAP_EYE_PICKED_UP,
    FLAG_EYE_RIP_COMPLETED, FLAG_GLACIAL_EXIT_UNLOCKED, FLAG_GLACIAL_GATE_UNLOCKED,
    FLAG_GOT_FIRST_GUN, INTERACTABLE_CLAPTRAP_EYE, MAX_CHAPTER1_MOVE_NODES, MISSION_BLINDSIDED,
    MISSION_MY_FIRST_GUN, OPENING_ACT1_DURATION_SEC, OPENING_ACT2_DURATION_SEC,
    OPENING_ACT2_ECHO_HANDOVER_SEC, VO_EP1_EYE_RECOVERED, VO_EP1_INTRO_DIG, VO_EP1_WAIT_BECKON,
    steer_escort_step_with_obstacle_avoidance, subdivide_escort_waypoints,
};
use ow_host::fast_travel_station::{LevelTravelPortal, LevelTravelPortalSet};
use ow_host::hud_movie::{
    Bl2HudState, HUD_BOOTUP_HEALTH_SWF_RATE_SCALE, HudBootupHudState, HudBootupModule,
};
use ow_host::movement::Brush;
use ow_host::movement::collide::CollisionWorld;
use ow_host::movement::geom::V3;
use ow_host::movement::mover::{MovementParams, Mover};
use ow_host::play::world_sync::{GameplayStep, GameplayStepReply, GameplayStepRequest};
use ow_host::play::{ActionBridge, PlayDrawReport, PlayDrawer, PlayStats, PlayWorld};
use ow_host::render::Drawer;
use ow_host::sim::{HudSnapshot, Simulation, UiSnapshot};
use ow_host::story_actors::{
    StoryActorDrawInstance, StoryActorLayer, StoryActorPose, StoryCombatAnimRole,
    compute_world_pickup_prop_matrix, prioritize_story_cast_archetypes,
    story_actor_world_matrix, story_actor_world_matrix_with_pitch_roll, story_anim_playback,
};
use ow_host::world::WorldFrame;
use ow_host::world::matinee::track::{
    AkEventKey, AkEventTrack, AnimControlKey, AnimControlTrack, ColorScaleTrack, Curve,
    DirectorCut, DirectorTrack, EventKey, EventTrack, FadeTrack, FloatCurve, FloatKey, Key, Mode,
    MoveFrame, MoveTrack, RotMode, SlomoTrack, VisibilityAction, VisibilityCondition,
    VisibilityKey, VisibilityTrack,
};
use ow_host::world::matinee::{AkEventCommand, MatineePresentationFrame};
use ow_mission::kismet::{KismetDialogCommand, KismetRuntimeDiagnostics};
use ow_save::campaign::CampaignSaveState;

fn make_cooked_eye_rip_matinee_fixture(
    stage_pos: [f32; 3],
    final_ct_pos: [f32; 3],
    with_slomo: bool,
) -> CookedEyeRipMatinee {
    let vec_key = |time: f32, value: [f32; 3]| Key {
        time,
        value,
        arrive: [0.0; 3],
        leave: [0.0; 3],
        mode: Mode::Linear,
    };
    let flt_key = |time: f32, value: f32| FloatKey {
        time,
        value,
        arrive: 0.0,
        leave: 0.0,
        mode: Mode::Linear,
    };
    let slomo_keys = if with_slomo {
        vec![flt_key(0.0, 1.0), flt_key(0.4, 0.15), flt_key(1.2, 1.0)]
    } else {
        vec![flt_key(0.0, 1.0)]
    };
    CookedEyeRipMatinee {
        interp_length_sec: 12.0,
        director_group_name: "DirGroup".to_string(),
        director: DirectorTrack {
            cuts: vec![
                DirectorCut {
                    time: 0.0,
                    transition_time: 0.0,
                    target_cam_group: "Camera".to_string(),
                },
                DirectorCut {
                    time: 3.5,
                    transition_time: 0.0,
                    target_cam_group: "Camera2".to_string(),
                },
                DirectorCut {
                    time: 5.5,
                    transition_time: 0.0,
                    target_cam_group: "Camera3".to_string(),
                },
            ],
            simulate_camera_cuts_on_clients: false,
        },
        events: EventTrack {
            keys: vec![
                EventKey {
                    time: 1.50,
                    event_name: "HideRotatingFan".to_string(),
                },
                EventKey {
                    time: 8.20,
                    event_name: "ToggleEyeOff".to_string(),
                },
            ],
            fire_forwards: true,
            fire_backwards: true,
            fire_jumping_forwards: false,
        },
        slomo: SlomoTrack {
            curve: FloatCurve {
                keys: slomo_keys,
                broken: false,
            },
        },
        fade: FadeTrack {
            curve: FloatCurve {
                keys: vec![flt_key(0.0, 1.0), flt_key(0.5, 0.0)],
                broken: false,
            },
            persist_fade: false,
        },
        color_scale: ColorScaleTrack {
            curve: Curve {
                keys: vec![
                    vec_key(0.0, [1.0, 1.0, 1.0]),
                    vec_key(5.0, [0.85, 0.90, 1.05]),
                    vec_key(12.0, [1.0, 1.0, 1.0]),
                ],
                broken: false,
            },
        },
        cameras: vec![
            CookedMatineeCameraGroup {
                group_name: "Camera".to_string(),
                move_track: MoveTrack {
                    position: Curve {
                        keys: vec![vec_key(
                            0.0,
                            [stage_pos[0] + 220.0, stage_pos[1], stage_pos[2] + 90.0],
                        )],
                        broken: false,
                    },
                    euler: Curve {
                        keys: vec![vec_key(0.0, [0.0, 0.0, 180.0])],
                        broken: false,
                    },
                    frame: MoveFrame::World,
                    rot_mode: RotMode::Keyframed,
                    disable_movement: false,
                    use_quat_interpolation: false,
                },
                fov_curve: FloatCurve {
                    keys: vec![flt_key(0.0, 70.0)],
                    broken: false,
                },
            },
            CookedMatineeCameraGroup {
                group_name: "Camera2".to_string(),
                move_track: MoveTrack {
                    position: Curve {
                        keys: vec![vec_key(
                            0.0,
                            [
                                stage_pos[0] + 180.0,
                                stage_pos[1] + 60.0,
                                stage_pos[2] + 85.0,
                            ],
                        )],
                        broken: false,
                    },
                    euler: Curve {
                        keys: vec![vec_key(0.0, [0.0, 0.0, 180.0])],
                        broken: false,
                    },
                    frame: MoveFrame::World,
                    rot_mode: RotMode::Keyframed,
                    disable_movement: false,
                    use_quat_interpolation: false,
                },
                fov_curve: FloatCurve {
                    keys: vec![flt_key(0.0, 50.0)],
                    broken: false,
                },
            },
            CookedMatineeCameraGroup {
                group_name: "Camera3".to_string(),
                move_track: MoveTrack {
                    position: Curve {
                        keys: vec![vec_key(
                            0.0,
                            [
                                stage_pos[0] + 160.0,
                                stage_pos[1] - 50.0,
                                stage_pos[2] + 80.0,
                            ],
                        )],
                        broken: false,
                    },
                    euler: Curve {
                        keys: vec![vec_key(0.0, [0.0, 0.0, 180.0])],
                        broken: false,
                    },
                    frame: MoveFrame::World,
                    rot_mode: RotMode::Keyframed,
                    disable_movement: false,
                    use_quat_interpolation: false,
                },
                fov_curve: FloatCurve {
                    keys: vec![flt_key(0.0, 50.0)],
                    broken: false,
                },
            },
        ],
        claptrap: CookedMatineeActorGroup {
            group_name: "Claptrap".to_string(),
            move_track: MoveTrack {
                position: Curve {
                    keys: vec![vec_key(0.0, stage_pos), vec_key(10.5, final_ct_pos)],
                    broken: false,
                },
                euler: Curve {
                    keys: vec![
                        vec_key(0.0, [6.0, -12.0, 45.0]),
                        vec_key(10.5, [0.0, 0.0, 90.0]),
                    ],
                    broken: false,
                },
                frame: MoveFrame::World,
                rot_mode: RotMode::Keyframed,
                disable_movement: false,
                use_quat_interpolation: false,
            },
            anim_track: Some(AnimControlTrack {
                keys: vec![AnimControlKey {
                    start_time: 0.5,
                    seq_name: "Titlecard_Knuckledragger_Claptrap".to_string(),
                    start_offset: 0.0,
                    end_offset: 0.0,
                    play_rate: 1.0,
                    looping: false,
                    reverse: false,
                }],
                slot_name: String::new(),
                enable_root_motion: false,
            }),
            visibility_track: Some(VisibilityTrack {
                keys: vec![
                    VisibilityKey {
                        time: 0.0,
                        action: VisibilityAction::Show,
                        active_condition: VisibilityCondition::Always,
                    },
                    VisibilityKey {
                        time: 10.5,
                        action: VisibilityAction::Hide,
                        active_condition: VisibilityCondition::Always,
                    },
                ],
                fire_forwards: true,
                fire_backwards: true,
                fire_jumping_forwards: false,
            }),
            ak_events: vec![AkEventTrack {
                keys: vec![AkEventKey {
                    time: 0.515,
                    event_name: "Ak_Play_Cin_Claptrap_Eye_Stolen".to_string(),
                }],
            }],
        },
        bullymong: CookedMatineeActorGroup {
            group_name: "Bullymong".to_string(),
            move_track: MoveTrack {
                position: Curve {
                    keys: vec![
                        vec_key(0.0, [stage_pos[0], stage_pos[1], stage_pos[2] + 700.0]),
                        vec_key(2.0, stage_pos),
                    ],
                    broken: false,
                },
                euler: Curve {
                    keys: vec![vec_key(0.0, [-8.0, 14.0, 180.0])],
                    broken: false,
                },
                frame: MoveFrame::World,
                rot_mode: RotMode::Keyframed,
                disable_movement: false,
                use_quat_interpolation: false,
            },
            anim_track: Some(AnimControlTrack {
                keys: vec![AnimControlKey {
                    start_time: 0.5,
                    seq_name: "Titlecard_Knuckledragger".to_string(),
                    start_offset: 0.0,
                    end_offset: 0.0,
                    play_rate: 1.0,
                    looping: false,
                    reverse: false,
                }],
                slot_name: String::new(),
                enable_root_motion: false,
            }),
            visibility_track: Some(VisibilityTrack {
                keys: vec![
                    VisibilityKey {
                        time: 0.0,
                        action: VisibilityAction::Show,
                        active_condition: VisibilityCondition::Always,
                    },
                    VisibilityKey {
                        time: 11.5,
                        action: VisibilityAction::Hide,
                        active_condition: VisibilityCondition::Always,
                    },
                ],
                fire_forwards: true,
                fire_backwards: true,
                fire_jumping_forwards: false,
            }),
            ak_events: Vec::new(),
        },
    }
}

#[test]
fn p0_a1_bidirectional_per_event_opening_vo_dedup_and_angel_banner_revival() {
    let origin = [0.0f32, 0.0, 0.0];
    let mut doors = DoorsState::empty();
    let mut ctrl = EarlyCampaignController::for_map(
        "Glacial_P",
        origin,
        CampaignSaveState::new_game_opening(),
        LevelTravelPortalSet::empty(),
    );
    ctrl.set_kismet_live_authority(true);

    // Tick 0: VO_EP1_INTRO_DIG yields during the 0.5 s live-Kismet startup grace window.
    let f0 = ctrl.step(1.0 / 60.0, origin, 0.0, &mut doors);
    assert!(
        !f0.dialog_requests
            .iter()
            .any(|d| d.event_name.as_deref() == Some(VO_EP1_INTRO_DIG)),
        "VO_EP1_INTRO_DIG yields during 0.5 s live-Kismet startup grace"
    );

    let mut saw_dig_fallback = false;
    let mut saw_alive_fallback = false;
    let mut saw_echo_fallback = false;
    let mut saw_handover_fallback = false;
    let mut saw_follow_fallback = false;
    let mut saw_angel_banner = false;

    // Live Kismet marks ONLY Angel's VO event as fired (testing per-event dedup + banner preservation!).
    assert!(
        ctrl.mark_live_kismet_vo_fired("Ak_Play_VO_Ep2_Pt1_01_echo_Angel"),
        "live Kismet marking Angel VO first must return true"
    );
    assert!(ctrl.was_live_kismet_vo_fired("ak_play_vo_ep2_pt1_01_echo_angel"));
    let mut angel_dialog_emitted_by_fallback = false;

    for _ in 0..760 {
        let out = ctrl.step(0.1, origin, 0.0, &mut doors);
        for d in &out.dialog_requests {
            match d.event_name.as_deref() {
                Some(VO_EP1_INTRO_DIG) => saw_dig_fallback = true,
                Some("Ak_Play_VO_Ep2_Pt1_02_live_Claptrap") => saw_alive_fallback = true,
                Some("Ak_Play_VO_Ep2_Pt1_04_Live_Claptrap") => saw_echo_fallback = true,
                Some("Ak_Play_VO_Ep2_Pt1_07b_Live_Claptrap") => saw_handover_fallback = true,
                Some("Ak_Play_VO_Ep2_Pt1_05_Live_Claptrap") => saw_follow_fallback = true,
                Some("Ak_Play_VO_Ep2_Pt1_01_echo_Angel") => {
                    angel_dialog_emitted_by_fallback = true
                }
                _ => {}
            }
        }
        if out
            .echo_caller
            .as_ref()
            .is_some_and(|e| e.caller_name == "Angel")
        {
            saw_angel_banner = true;
        }
    }

    assert!(saw_dig_fallback, "VO_EP1_INTRO_DIG must emit as fallback if live Kismet did not fire it");
    assert!(saw_alive_fallback, "VO_EP1_INTRO_ALIVE must NOT be silenced by coarse kismet_live_authority");
    assert!(saw_echo_fallback, "VO_EP1_INTRO_ECHO must NOT be silenced by coarse kismet_live_authority");
    assert!(saw_handover_fallback, "VO_EP1_ECHO_HANDOVER must NOT be silenced by coarse kismet_live_authority");
    assert!(saw_follow_fallback, "VO_EP1_FOLLOW_GO must NOT be silenced by coarse kismet_live_authority");
    assert!(
        !angel_dialog_emitted_by_fallback,
        "VO_EP1_ANGEL_ECHO audio must be deduplicated once live Kismet marked it fired"
    );
    assert!(
        saw_angel_banner,
        "Angel Beat 4 ActiveEchoBanner must STILL display even when live Kismet played the audio"
    );
    // Reverse direction: live Kismet attempting to fire a line already emitted by fallback gets `false`!
    assert!(
        !ctrl.mark_live_kismet_vo_fired("Ak_Play_VO_Ep2_Pt1_02_live_Claptrap"),
        "live Kismet must not double-play a VO line already emitted by fallback"
    );
    assert!(ctrl.is_vo_already_fired("Ak_Play_VO_Ep2_Pt1_02_live_Claptrap"));
}

#[test]
fn p0_a2_a3_p1_a9_eye_rip_audio_authority_10_5s_handoff_slomo_and_flags() {
    let origin = [0.0f32, 0.0, 0.0];
    let stage_pos = [650.0, 120.0, 0.0];
    let final_ct_pos = EYE_RIP_CLAPTRAP_FINAL_POS_UU;
    let matinee = make_cooked_eye_rip_matinee_fixture(stage_pos, final_ct_pos, true);
    let mut doors = DoorsState::empty();
    let mut ctrl = EarlyCampaignController::for_map(
        "Glacial_P",
        origin,
        CampaignSaveState::new_game_opening(),
        LevelTravelPortalSet::empty(),
    )
    .with_cooked_eye_rip_matinee(matinee);
    ctrl.skip_opening_cinematic();

    for _ in 0..80 {
        let ct = ctrl.actor_position("claptrap").unwrap();
        let _ = ctrl.step(0.1, ct, 0.0, &mut doors);
        if ctrl.active_eye_rip_cutscene().is_some() {
            break;
        }
    }
    assert!(ctrl.has_cooked_eye_rip_audio_authority());

    let mut eye_stolen_sfx_count = 0usize;
    let mut saw_slomo_wall_ahead = false;
    let mut saw_hide_fan = false;
    let mut saw_eye_sparks = false;
    let mut saw_color_scale = false;
    let mut saw_nonzero_pitch_roll = false;
    let mut saw_live_ct_at_10_5_to_12_0 = false;
    let mut saw_unexpected_synthetic_eye_rip_vo = false;

    for _ in 0..300 {
        let out = ctrl.step(0.1, stage_pos, 0.0, &mut doors);
        for s in &out.world_sfx_events {
            if s.event_name == "Ak_Play_Cin_Claptrap_Eye_Stolen" {
                eye_stolen_sfx_count += 1;
            }
        }
        for d in &out.dialog_requests {
            if matches!(
                d.event_name.as_deref(),
                Some("Ak_Play_VO_Ep17_Pt1_09g_EchoX_Claptrap_01")
                    | Some("Ak_Play_VO_Ep2_Pt1_16_live_Claptrap")
            ) {
                saw_unexpected_synthetic_eye_rip_vo = true;
            }
        }
        if let Some(cs) = ctrl.active_eye_rip_cutscene() {
            assert!(cs.cooked_audio_authority);
            if cs.slomo_scale < 0.5 && cs.wall_elapsed_sec > cs.elapsed_sec + 0.05 {
                saw_slomo_wall_ahead = true;
            }
            if out.hide_rotating_fan {
                saw_hide_fan = true;
            }
            if out.eye_sparks_active {
                saw_eye_sparks = true;
            }
            if out.eye_rip_color_scale.is_some() {
                saw_color_scale = true;
            }
            let (cp, cr) = ctrl.actor_pitch_roll_deg("claptrap");
            let (bp, br) = ctrl.actor_pitch_roll_deg("eye_rip_knuckle_dragger_prop");
            if cp.abs() > 1.0 || cr.abs() > 1.0 || bp.abs() > 1.0 || br.abs() > 1.0 {
                saw_nonzero_pitch_roll = true;
            }
            if cs.elapsed_sec >= 10.5 && cs.elapsed_sec < 12.0 {
                let ct = out
                    .actors
                    .iter()
                    .find(|a| a.id == "claptrap")
                    .expect("live Claptrap must unhide immediately during 10.5..12.0 s");
                assert!(!ct.matinee_driven);
                assert_eq!(ct.anim_role, StoryAnimRole::BlindIdle);
                assert!(
                    (ct.feet_pos_uu[0] - final_ct_pos[0]).abs() < 1e-2
                        && (ct.feet_pos_uu[1] - final_ct_pos[1]).abs() < 1e-2
                        && (ct.feet_pos_uu[2] - final_ct_pos[2]).abs() < 1e-2,
                    "live Claptrap must commit to final Matinee pose {final_ct_pos:?}, got {:?}",
                    ct.feet_pos_uu
                );
                saw_live_ct_at_10_5_to_12_0 = true;
            }
        } else {
            break;
        }
    }

    assert_eq!(
        eye_stolen_sfx_count, 1,
        "CookedEyeRipMatinee InterpTrackAkEvent must emit Ak_Play_Cin_Claptrap_Eye_Stolen exactly once"
    );
    assert!(
        !saw_unexpected_synthetic_eye_rip_vo,
        "when CookedEyeRipMatinee owns AkEvents, synthetic fallback VO cues must not layer over it"
    );
    assert!(
        saw_slomo_wall_ahead,
        "0.15x slomo must advance wall_elapsed_sec ahead of Matinee elapsed_sec"
    );
    assert!(saw_hide_fan, "HideRotatingFan flag must assert during Eye-Rip");
    assert!(saw_eye_sparks, "FX_EyeSparks flag must assert at ToggleEyeOff");
    assert!(saw_color_scale, "ColorScaleTrack tint must be exposed during Eye-Rip");
    assert!(saw_nonzero_pitch_roll, "Matinee actor pitch/roll must be decoded and exposed");
    assert!(saw_live_ct_at_10_5_to_12_0, "live Claptrap must appear during 10.5..12.0 s");

    // After 12.0 s completion, Claptrap stays at the committed final Matinee pose (ZERO snap-back!).
    let post_pos = ctrl.actor_position("claptrap").unwrap();
    assert!(
        (post_pos[0] - final_ct_pos[0]).abs() < 1e-2
            && (post_pos[1] - final_ct_pos[1]).abs() < 1e-2
            && (post_pos[2] - final_ct_pos[2]).abs() < 1e-2,
        "post-cutscene Claptrap must stay at committed pose {final_ct_pos:?}, got {post_pos:?}"
    );
}

#[test]
fn p1_a8_escort_subdivision_obstacle_deflection_probe_up_beckon_and_front_door_scan() {
    // 1. Long 3,167 uu chord subdivides into <= 350 uu segments.
    let subdivided = subdivide_escort_waypoints(
        [0.0, 0.0, 0.0],
        &[[3_167.0, 0.0, 0.0]],
        CLAPTRAP_ESCORT_MAX_SEGMENT_UU,
    );
    assert!(
        subdivided.len() >= 10,
        "3,167 uu chord must subdivide into >= 10 waypoints"
    );
    let mut prev = [0.0f32, 0.0, 0.0];
    for wp in &subdivided {
        let dx = f64::from(wp[0] - prev[0]);
        let dy = f64::from(wp[1] - prev[1]);
        let seg = ow_core::num::sqrt_f64(dx * dx + dy * dy);
        assert!(
            seg <= CLAPTRAP_ESCORT_MAX_SEGMENT_UU + 1e-3,
            "segment too long: {seg}"
        );
        prev = *wp;
    }

    // 2. Local horizontal obstacle deflection steers around a rock blocking +X.
    let (steered, _sign) = steer_escort_step_with_obstacle_avoidance(
        [0.0, 0.0, 0.0],
        [45.0, 0.0, 0.0],
        1.0,
        |_from, to| to[0] > 10.0 && to[1].abs() < 15.0,
    );
    assert!(
        steered[1].abs() >= 15.0,
        "obstacle deflection must steer laterally around rock: {steered:?}"
    );

    // 3. Escort speed (~450 uu/s leading), outdoor vs indoor probe_up, beckon VO, Front Door ID-scan flag.
    let origin = [0.0f32, 0.0, 0.0];
    let signpost_pos = [1_200.0f32, 0.0, 0.0];
    let door_pos = [1_700.0f32, 0.0, 0.0];
    let mut gates: [Option<CookedRendezvousGate>; 5] = [None, None, None, None, None];
    gates[Chapter1RendezvousRole::Signpost.index()] = Some(CookedRendezvousGate {
        role: Chapter1RendezvousRole::Signpost,
        trigger: CookedTriggerShape::Cylinder {
            center_uu: signpost_pos,
            radius_uu: 180.0,
            half_height_uu: 150.0,
        },
        secondary_trigger: None,
        claptrap_wait_node_uu: signpost_pos,
        claptrap_action_node_uu: None,
    });
    gates[Chapter1RendezvousRole::FrontDoor.index()] = Some(CookedRendezvousGate {
        role: Chapter1RendezvousRole::FrontDoor,
        trigger: CookedTriggerShape::Cylinder {
            center_uu: door_pos,
            radius_uu: 180.0,
            half_height_uu: 150.0,
        },
        secondary_trigger: None,
        claptrap_wait_node_uu: [door_pos[0] - 80.0, 0.0, 0.0],
        claptrap_action_node_uu: None,
    });
    let mut anchors = CookedChapter1Anchors::default();
    anchors.rendezvous_gates = gates;

    let mut doors = DoorsState::empty();

    let mut ctrl = EarlyCampaignController::for_map(
        "Glacial_P",
        origin,
        CampaignSaveState::new_game_opening(),
        LevelTravelPortalSet::empty(),
    )
    .with_cooked_chapter1_anchors(anchors);
    ctrl.skip_opening_cinematic();

    assert_eq!(
        ctrl.recommended_claptrap_floor_probe_up_uu(),
        CLAPTRAP_OUTDOOR_FLOOR_PROBE_UP_UU
    );
    // Turn Claptrap cleanly onto the escort heading, then measure straight-line leading speed (~450 uu/s).
    for _ in 0..8 {
        let _ = ctrl.step(0.1, origin, 0.0, &mut doors);
    }
    let start_x = ctrl.actor_position("claptrap").unwrap()[0];
    let _ = ctrl.step(0.5, origin, 0.0, &mut doors);
    let mid_x = ctrl.actor_position("claptrap").unwrap()[0];
    assert!(
        (mid_x - start_x) >= 200.0,
        "Claptrap leading speed must approach ~450 uu/s (moved {} uu in 0.5 s)",
        mid_x - start_x
    );

    // Wait while player lags behind at origin -> wait-beckon VO fires cleanly after >= 12.0 s of silence!
    let mut saw_beckon = false;
    for _ in 0..320 {
        let out = ctrl.step(0.1, origin, 0.0, &mut doors);
        if out
            .dialog_requests
            .iter()
            .any(|d| d.event_name.as_deref() == Some(VO_EP1_WAIT_BECKON))
        {
            saw_beckon = true;
            break;
        }
    }
    assert!(saw_beckon, "waiting Claptrap must emit throttled wait-beckon VO");

    // Enter Signpost trigger -> advances to FrontDoor stage -> indoor probe_up drops to 32 uu!
    let _ = ctrl.step(0.1, signpost_pos, 0.0, &mut doors);
    assert_eq!(
        ctrl.recommended_claptrap_floor_probe_up_uu(),
        CLAPTRAP_INDOOR_FLOOR_PROBE_UP_UU
    );

    // Let Claptrap reach FrontDoor and player approach -> Front Door ID-scan flag activates!
    let mut saw_scan_flag = false;
    for _ in 0..40 {
        let out = ctrl.step(0.1, door_pos, 0.0, &mut doors);
        if out.front_door_id_scan_active && ctrl.is_front_door_id_scan_active() {
            assert!(ctrl.front_door_id_scan_progress().is_some());
            saw_scan_flag = true;
            break;
        }
    }
    assert!(saw_scan_flag, "Front Door ID-scan state flag must assert during scan");
}

#[test]
fn p2_a10_p0_b1_p1_b6_story_actors_streaming_combat_roles_pitch_roll_and_clamp() {
    // 1. One-shot animations clamp cleanly (`Wrap::Clamp`).
    for role in [
        StoryAnimRole::IntroDig,
        StoryAnimRole::IntroSpeech,
        StoryAnimRole::DoorEnter,
        StoryAnimRole::Death,
        StoryAnimRole::HitReact,
        StoryAnimRole::TitleCard,
        StoryAnimRole::EyeRip,
        StoryAnimRole::EyeRipVictim,
    ] {
        assert_eq!(
            story_anim_playback(role, 99.0).1,
            Wrap::Clamp,
            "{role:?} must use Wrap::Clamp"
        );
    }
    for role in [
        StoryAnimRole::Idle,
        StoryAnimRole::Move,
        StoryAnimRole::Attack,
        StoryAnimRole::Talk,
    ] {
        assert_eq!(story_anim_playback(role, 2.0).1, Wrap::Loop);
    }

    // 2. Frame-0 streaming priority always puts Claptrap FIRST!
    let ordered = prioritize_story_cast_archetypes(&[
        StoryActorArchetype::BullymongMonglet,
        StoryActorArchetype::BossKnuckleDragger,
        StoryActorArchetype::Claptrap,
        StoryActorArchetype::BullymongAdult,
        StoryActorArchetype::Claptrap,
    ]);
    assert_eq!(ordered[0], StoryActorArchetype::Claptrap);
    assert_eq!(ordered.len(), 4);

    // 3. Combat roles (`ThrowRock`, `Leap`, `PhaselockLifted`) matching & fallback.
    assert!(StoryCombatAnimRole::ThrowRock.matches_clip_name("Attack_ThrowRock_Var1"));
    assert!(StoryCombatAnimRole::Leap.matches_clip_name("Attack_Leap_Strike"));
    assert!(StoryCombatAnimRole::PhaselockLifted.matches_clip_name("PhaseLock_Loop"));
    assert_eq!(
        StoryCombatAnimRole::ThrowRock.fallback_story_role(),
        StoryAnimRole::Attack
    );
    assert_eq!(
        StoryCombatAnimRole::Leap.fallback_story_role(),
        StoryAnimRole::Attack
    );
    assert_eq!(
        StoryCombatAnimRole::PhaselockLifted.fallback_story_role(),
        StoryAnimRole::HitReact
    );
    assert!(StoryCombatAnimRole::ThrowRock.clamps_at_end());
    assert!(StoryCombatAnimRole::Leap.clamps_at_end());
    assert!(!StoryCombatAnimRole::PhaselockLifted.clamps_at_end());

    // 4. Pitch/roll world matrix matches upright matrix at (0,0) and tilts cleanly for non-zero angles.
    let m_flat = story_actor_world_matrix([100.0, 200.0, 30.0], 0.5, 1.0, 10.0).unwrap();
    let m_pr0 =
        story_actor_world_matrix_with_pitch_roll([100.0, 200.0, 30.0], 0.5, 0.0, 0.0, 1.0, 10.0)
            .unwrap();
    assert_eq!(m_flat, m_pr0);
    let m_tilted =
        story_actor_world_matrix_with_pitch_roll([100.0, 200.0, 30.0], 0.5, -18.0, 12.0, 1.0, 10.0)
            .unwrap();
    assert!(m_tilted.is_finite());
    assert_ne!(m_tilted, m_flat);

    // 5. High-level StoryActorPose carries anim_time_override, pitch/roll, combat_role, and ClaptrapEye.
    let mut layer = StoryActorLayer::new();
    assert_eq!(layer.claptrap_pool_rebuild_count(), 0);
    let pose = StoryActorPose {
        id: "knuckle_dragger".to_string(),
        archetype: StoryActorArchetype::BossKnuckleDragger,
        feet_pos_uu: [500.0, 100.0, 20.0],
        yaw_rad: 0.25,
        pitch_deg: -10.0,
        roll_deg: 5.0,
        scale_mul: 1.0,
        anim_role: StoryAnimRole::Attack,
        combat_role: Some(StoryCombatAnimRole::ThrowRock),
        anim_time_sec: 0.0,
        anim_time_override: Some(1.35),
        visible: true,
        emissive_tint: [0.0; 3],
        matinee_driven: false,
        held_prop: Some(StoryHeldPropKind::ClaptrapEye),
    };
    let inst: StoryActorDrawInstance = pose.to_draw_instance();
    assert!((inst.anim_time_sec - 1.35).abs() < 1e-6);
    pose.apply_overrides_to_layer(&mut layer);

    // 6. Dropped 3D ClaptrapEye world pickup matrix animates smoothly.
    let p0 = compute_world_pickup_prop_matrix([10.0, 20.0, 30.0], 0.0, 0.0, 1.0).unwrap();
    let p1 = compute_world_pickup_prop_matrix([10.0, 20.0, 30.0], 0.0, 0.5, 1.0).unwrap();
    assert_ne!(p0, p1);
}

#[test]
fn p1_a7_p1_c9_hud_bootup_alignment_and_level_up_state_contract() {
    // Default unscaled 24 fps duration stays safe at 15.35 s so live main never clips F368 early;
    // opt-in 30 fps scaled duration (12.39 s) aligns with Act 2 end (14.80 + 12.39 = 27.19 s).
    assert!((HudBootupModule::Health.duration_sec() - 15.35).abs() < 1e-4);
    let total_end = OPENING_ACT2_ECHO_HANDOVER_SEC + HudBootupModule::Health.scaled_duration_sec();
    assert!(
        (total_end - OPENING_ACT2_DURATION_SEC).abs() <= 0.05,
        "scaled p1.init Health must align with Act 2 end ({OPENING_ACT2_DURATION_SEC}s), got {total_end}s"
    );
    assert!((HUD_BOOTUP_HEALTH_SWF_RATE_SCALE - 1.25).abs() < 1e-5);
    assert!(OPENING_ACT1_DURATION_SEC > 30.0);

    // Bl2HudState::record_level_up and trigger_objective_bootup helpers.
    let mut hud = Bl2HudState::default();
    hud.level = 1;
    hud.level_up_count = 0;
    hud.record_level_up(2);
    assert_eq!(hud.level, 2);
    assert_eq!(hud.level_up_count, 1);

    hud.trigger_objective_bootup(7);
    assert_eq!(
        hud.hud_bootup,
        Some(HudBootupHudState::for_module(HudBootupModule::Objective, 7))
    );
}

#[test]
fn p1_a4_p0_c2_arms_wakeup_single_advance_single_blendout_and_240hz_continuous_dt() {
    assert!((INTRO_CAMERA_MAX_DOWNWARD_PITCH_DEG - 15.0).abs() < 1e-6);
    assert!((INTRO_CAMERA_MIN_FEET_CLEARANCE_UU - 18.0).abs() < 1e-6);

    let id = [0.0f32, 0.0, 0.0, 1.0];
    let mesh = SkeletalMesh::new(
        vec![
            Bone::new("Camera", None, BoneTransform::new(id, [0.0, 0.0, 144.0])),
            Bone::new("R_Hand", Some(0), BoneTransform::new(id, [20.0, 8.0, -10.0])),
        ],
        vec![SkinVertex::new(
            [0.0, 0.0, 0.0],
            [0.0, 0.0],
            0,
            vec![Influence::new(0, 1.0)],
        )],
        Vec::new(),
        Vec::new(),
        Vec::new(),
    );
    let skeleton = Skeleton::new(&mesh).unwrap();
    // 10-second linear ramp on R_Hand X from 10.0 -> 110.0 (10 uu/s) so every 1/240 s frame is distinct!
    let idle_frames = 101usize;
    let idle_cam = vec![BoneTransform::new(id, [0.0, 0.0, 144.0]); idle_frames];
    let idle_hand: Vec<BoneTransform> = (0..idle_frames)
        .map(|i| BoneTransform::new(id, [10.0 + i as f32, 8.0, -10.0]))
        .collect();
    let idle_clip = BoundClip::new(
        "1st_Person_Unarmed_Idle",
        10.0,
        idle_frames,
        vec![Some(idle_cam), Some(idle_hand)],
    );

    // 30-second wake-up clip moving Camera smoothly from z=24 -> z=144 and R_Hand from y=0 -> y=30.
    let wake_frames = 301usize;
    let wake_cam: Vec<BoneTransform> = (0..wake_frames)
        .map(|i| {
            let u = i as f32 / (wake_frames - 1) as f32;
            BoneTransform::new(id, [0.0, 0.0, 24.0 + 120.0 * u])
        })
        .collect();
    let wake_hand: Vec<BoneTransform> = (0..wake_frames)
        .map(|i| {
            let u = i as f32 / (wake_frames - 1) as f32;
            BoneTransform::new(id, [20.0, 30.0 * u, -10.0])
        })
        .collect();
    let wake_clip = BoundClip::new(
        "ClaptrapIntro",
        10.0,
        wake_frames,
        vec![Some(wake_cam), Some(wake_hand)],
    );

    let arms = Arms::from_native_clips(
        mesh,
        skeleton,
        TreeDef::empty("Syn.ContinuousDt"),
        ClipLibrary::new(),
        vec![[0.0, 0.0, 1.0]],
        0,
        NativeHandsClips {
            unarmed_idle: Some(idle_clip),
            anim_set_count: 1,
            sequence_count: 1,
            ..NativeHandsClips::default()
        },
    )
    .unwrap();
    let mut layer = ArmsLayer::new(arms).with_unarmed_intro_clip(Some(wake_clip));
    layer.set_unarmed(true);

    // 1. P1-A4: Sync wake-up hands to t=10.0 s, then advance_dt(1/60) MUST NOT double-advance!
    layer.sync_unarmed_intro_time(10.0);
    let p_sync = layer.advance_for_render_dt(1.0 / 60.0).unwrap();
    assert!(
        (p_sync.model[1].translation[1] - 10.0).abs() < 1e-3,
        "sync_unarmed_intro_time + advance_dt must not double-advance wake-up clock, got {:?}",
        p_sync.model[1].translation[1]
    );

    // 2. P1-A4: Single tail blend-out in active_intro_camera_delta_6dof (linear at t=29.5 s -> dZ = -2.0 uu,
    //    NOT squared to -1.0 uu by a double blend-out!).
    layer.sync_unarmed_intro_time(29.5);
    let (dpos_tail, _) = layer.active_intro_camera_delta_6dof().unwrap();
    assert!(
        (dpos_tail[2] - (-2.0)).abs() < 0.05,
        "animated intro clip must NOT apply double tail blend-out at t=29.5s (expected -2.0, got {})",
        dpos_tail[2]
    );

    // 3. P0-C2: Exit wake-up into Idle and verify 4 consecutive 240 Hz (1/240 s) frames advance smoothly
    //    on EVERY SINGLE FRAME (zero 60 Hz step-quantization stalls!).
    layer.sync_unarmed_intro_time(30.5);
    assert_eq!(layer.action(), ArmsAction::Idle);
    let mut xs = Vec::new();
    for _ in 0..4 {
        let pose = layer.advance_for_render_dt(1.0 / 240.0).unwrap();
        xs.push(pose.model[1].translation[0]);
    }
    for w in xs.windows(2) {
        assert!(
            w[1] > w[0] + 0.01,
            "240 Hz continuous dt must advance every frame without 60 Hz stalling: {xs:?}"
        );
    }

    // 4. Huge hitch dt (e.g. 5.0 s) clamps safely to MAX_CONTINUOUS_FRAME_DT_SECS (0.25 s = +2.5 uu).
    let before_hitch = xs[3];
    let after_hitch = layer.advance_for_render_dt(5.0).unwrap().model[1].translation[0];
    let hitch_delta = after_hitch - before_hitch;
    let expected_clamped = MAX_CONTINUOUS_FRAME_DT_SECS * 10.0;
    assert!(
        (hitch_delta - expected_clamped).abs() < 0.05,
        "huge hitch must clamp to {MAX_CONTINUOUS_FRAME_DT_SECS}s ({expected_clamped} uu), got {hitch_delta}"
    );
}

#[test]
fn p1_a6_angel_vog_movie_voice_rms_flipbook_and_rgb_bridge() {
    let mut vog = AngelVogState::new();
    vog.begin_call_with_movie(VogCaller::Angel, Some("Normal"), "VO_Ep2_Pt1_01_echo_Angel");
    assert_eq!(vog.active_caller(), Some(VogCaller::Angel));
    assert_eq!(vog.active_movie(), Some("VO_Ep2_Pt1_01_echo_Angel"));

    // Drive with silence (rms = 0.0) vs loud speech (rms = 0.9) and confirm dynamic flipbook acceleration.
    let mut silent = vog.clone();
    let mut speaking = vog.clone();
    for _ in 0..10 {
        silent.advance_with_voice_rms(0.05, 0.0);
        speaking.advance_with_voice_rms(0.05, 0.9);
    }
    assert!(silent.is_using_flipbook_fallback());
    assert!(speaking.is_using_flipbook_fallback());
    assert!(speaking.voice_rms() > 0.75);
    assert!(silent.voice_rms() < 0.05);
    assert!(
        speaking.flipbook_frame_pos(6) != silent.flipbook_frame_pos(6),
        "voice RMS must dynamically drive the 6-frame flipbook cursor"
    );

    // NaN/Inf RMS inputs stay strictly finite.
    speaking.advance_with_voice_rms(0.05, f32::NAN);
    assert!(speaking.voice_rms().is_finite());
    assert!(speaking.flipbook_frame_pos(6).is_finite());

    // Wave G2 RGB24 Bink 2 bridge: push_rgb_video_frame expands RGB -> RGBA and disables fallback.
    let rgb = vec![120u8, 200, 255, 80, 140, 220, 40, 90, 180, 255, 255, 255];
    assert!(speaking.push_rgb_video_frame(2, 2, &rgb));
    assert!(speaking.has_live_video_frame());
    assert!(!speaking.is_using_flipbook_fallback());
    assert_eq!(speaking.live_video_frame().unwrap().rgba.len(), 16);
    assert_eq!(speaking.live_video_frame().unwrap().rgba[3], 255);

    // Clearing live video frame reverts seamlessly back to cooked flipbook fallback.
    speaking.clear_video_frame();
    assert!(!speaking.has_live_video_frame());
    assert!(speaking.is_using_flipbook_fallback());

    // Invalid RGB lengths are rejected cleanly.
    assert!(!speaking.push_rgb_video_frame(2, 2, &[0u8; 5]));

    // Starting a new call via begin_call resets voice_rms & flipbook_phase cleanly.
    speaking.begin_call(VogCaller::Lilith, None);
    assert_eq!(speaking.voice_rms(), 0.0);
}

#[test]
fn review_regressions_short_id_vo_eye_rip_slomo_dup_pose_obstacle_wall_and_overrides() {
    let origin = [0.0f32, 0.0, 0.0];
    let mut doors = DoorsState::empty();

    // Finding 1: Wwise ShortId <-> EventName VO correlation (both canonical FNV-1 & custom pair).
    let mut vo_ctrl = EarlyCampaignController::for_map(
        "Glacial_P",
        origin,
        CampaignSaveState::new_game_opening(),
        LevelTravelPortalSet::empty(),
    );
    vo_ctrl.set_kismet_live_authority(true);
    let dig_short_id = ow_assets::wwise::fnv1_32("Play_VO_Ep2_Pt1_01a_live_Claptrap");
    assert!(vo_ctrl.mark_live_kismet_vo_short_id_fired(dig_short_id));
    assert!(
        vo_ctrl.was_live_kismet_vo_fired(VO_EP1_INTRO_DIG),
        "ShortId mark must correlate with VO_EP1_INTRO_DIG event name"
    );
    assert!(vo_ctrl.is_vo_already_fired(VO_EP1_INTRO_DIG));
    assert!(
        !vo_ctrl.mark_live_kismet_vo_fired(VO_EP1_INTRO_DIG),
        "marking VO_EP1_INTRO_DIG again by name after ShortId must return false"
    );
    // Custom pair mapping correlates in both directions.
    assert!(vo_ctrl.mark_live_kismet_vo_pair(
        Some(0x1234_5678),
        Some("Ak_Play_VO_Ep2_Pt1_02_live_Claptrap"),
    ));
    assert!(vo_ctrl.was_live_kismet_vo_fired("Ak_Play_VO_Ep2_Pt1_02_live_Claptrap"));
    assert!(vo_ctrl.was_live_kismet_vo_fired("id:305419896"));
    assert!(!vo_ctrl.mark_live_kismet_vo_short_id_fired(0x1234_5678));

    // Finding 2 & 3: Cooked Eye-Rip with empty AkEvents, no HideRotatingFan, heavy 0.15x slomo,
    // and re-show visibility key after 10.5 s!
    let stage_pos = [650.0, 120.0, 0.0];
    let mut empty_ak_matinee =
        make_cooked_eye_rip_matinee_fixture(stage_pos, EYE_RIP_CLAPTRAP_FINAL_POS_UU, false);
    empty_ak_matinee.claptrap.ak_events.clear();
    empty_ak_matinee.bullymong.ak_events.clear();
    empty_ak_matinee.events.keys.retain(|k| !k.event_name.eq_ignore_ascii_case("HideRotatingFan"));
    // Heavy 0.15x slomo from t=0..7.5 so wall_elapsed_sec > 9.0 s while elapsed_sec < 8.20 s!
    empty_ak_matinee.slomo.curve.keys = vec![
        FloatKey {
            time: 0.0,
            value: 0.15,
            arrive: 0.0,
            leave: 0.0,
            mode: Mode::Constant,
        },
        FloatKey {
            time: 7.5,
            value: 1.0,
            arrive: 0.0,
            leave: 0.0,
            mode: Mode::Constant,
        },
    ];
    // Add an adversarial VisibilityAction::Show at 11.0 s to verify NO duplicate "claptrap" pose!
    if let Some(ref mut vis) = empty_ak_matinee.claptrap.visibility_track {
        vis.keys.push(VisibilityKey {
            time: 11.0,
            action: VisibilityAction::Show,
            active_condition: VisibilityCondition::Always,
        });
    }
    let mut er_ctrl = EarlyCampaignController::for_map(
        "Glacial_P",
        origin,
        CampaignSaveState::new_game_opening(),
        LevelTravelPortalSet::empty(),
    )
    .with_cooked_eye_rip_matinee(empty_ak_matinee);
    er_ctrl.skip_opening_cinematic();
    for _ in 0..80 {
        let ct = er_ctrl.actor_position("claptrap").unwrap();
        let _ = er_ctrl.step(0.1, ct, 0.0, &mut doors);
        if er_ctrl.active_eye_rip_cutscene().is_some() {
            break;
        }
    }
    assert!(
        !er_ctrl.has_cooked_eye_rip_audio_authority(),
        "cooked Matinee with zero AkEvents must NOT claim cooked_audio_authority"
    );
    let mut saw_blind_vo = false;
    for _ in 0..700 {
        let out = er_ctrl.step(0.1, stage_pos, 0.0, &mut doors);
        let ct_pose_count = out.actors.iter().filter(|a| a.id == "claptrap").count();
        assert!(
            ct_pose_count <= 1,
            "must never emit duplicate claptrap poses on the same frame (got {ct_pose_count})"
        );
        assert!(
            !out.hide_rotating_fan,
            "cooked Matinee without HideRotatingFan event must NOT fabricate hide_rotating_fan at 1.50 s"
        );
        if out
            .dialog_requests
            .iter()
            .any(|d| d.event_name.as_deref() == Some("Ak_Play_VO_Ep2_Pt1_16_live_Claptrap"))
        {
            saw_blind_vo = true;
            let cs = er_ctrl.active_eye_rip_cutscene();
            assert!(
                cs.is_none_or(|c| c.eye_toggled_off && c.elapsed_sec >= 8.20),
                "VO_EP1_EYE_RIP_BLIND must NEVER fire before ToggleEyeOff under 0.15x slomo"
            );
        }
        if er_ctrl.active_eye_rip_cutscene().is_none() {
            break;
        }
    }
    assert!(saw_blind_vo, "fallback VO_EP1_EYE_RIP_BLIND must still fire after ToggleEyeOff");

    // Empty MoveTrack handoff falls back safely to EYE_RIP_CLAPTRAP_FINAL_POS_UU.
    let mut empty_move = make_cooked_eye_rip_matinee_fixture(stage_pos, [1.0, 2.0, 3.0], false);
    empty_move.claptrap.move_track.position.keys.clear();
    assert_eq!(empty_move.claptrap_handoff_pose_at(10.5).0, EYE_RIP_CLAPTRAP_FINAL_POS_UU);

    // Finding 4: Impassable obstacle must NOT trigger waypoint arrival or teleport through wall;
    // NaN inputs return cleanly; 10,000 uu chords subdivide cleanly up to 64 segments.
    let (nan_pos, _) = steer_escort_step_with_obstacle_avoidance(
        [10.0, 20.0, 30.0],
        [f32::NAN, 0.0, 0.0],
        1.0,
        |_, _| panic!("non-finite input must short-circuit before calling obstacle probe"),
    );
    assert_eq!(nan_pos, [10.0, 20.0, 30.0]);
    let big_sub = subdivide_escort_waypoints([0.0, 0.0, 0.0], &[[10_000.0, 0.0, 0.0]], 350.0);
    assert!(big_sub.len() >= 28 && big_sub.len() <= 64);

    let mut obs_ctrl = EarlyCampaignController::for_map(
        "Glacial_P",
        origin,
        CampaignSaveState::new_game_opening(),
        LevelTravelPortalSet::empty(),
    );
    obs_ctrl.skip_opening_cinematic();
    let start_pos = obs_ctrl.actor_position("claptrap").unwrap();
    for _ in 0..10 {
        let _ = obs_ctrl.step_with_obstacle_probe(0.5, origin, 0.0, &mut doors, |_, _| true);
    }
    let blocked_pos = obs_ctrl.actor_position("claptrap").unwrap();
    assert_eq!(
        blocked_pos, start_pos,
        "completely blocked obstacle must hold Claptrap in place and never teleport to waypoint"
    );

    // Finding 5: StoryActorLayer pose override sanitizes NaN anim_time_override & clears cleanly.
    let mut layer = StoryActorLayer::new();
    layer.set_actor_anim_time_override("boss_kd", Some(f32::NAN));
    assert_eq!(
        layer.actor_pose_override("boss_kd").and_then(|o| o.anim_time_override),
        None
    );
    layer.set_actor_anim_time_override("boss_kd", Some(-2.0));
    assert_eq!(
        layer.actor_pose_override("boss_kd").and_then(|o| o.anim_time_override),
        None
    );
    layer.set_actor_pose_override(
        "boss_kd",
        ow_host::story_actors::StoryActorPoseOverride {
            anim_time_override: Some(1.5),
            pitch_deg: f32::INFINITY,
            roll_deg: -5.0,
            combat_role: Some(StoryCombatAnimRole::Leap),
            held_prop: Some(StoryHeldPropKind::ClaptrapEye),
        },
    );
    let ov = layer.actor_pose_override("boss_kd").unwrap();
    assert_eq!(ov.anim_time_override, Some(1.5));
    assert_eq!(ov.pitch_deg, 0.0);
    assert_eq!(ov.held_prop, Some(StoryHeldPropKind::ClaptrapEye));
    layer.clear_actor_pose_override("boss_kd");
    assert!(layer.actor_pose_override("boss_kd").is_none());
}

// ================================================================================================
// Claptrap VO Deduplication & Repeat-Guard Regression Tests (Bugs #1-#5)
// ================================================================================================

fn vo_test_flat_world() -> CollisionWorld {
    let lo: V3 = [-20_000.0, -20_000.0, -200.0];
    let hi: V3 = [20_000.0, 20_000.0, 0.0];
    let pts: Vec<V3> = (0..8)
        .map(|i| {
            [
                if i & 1 == 0 { lo[0] } else { hi[0] },
                if i & 2 == 0 { lo[1] } else { hi[1] },
                if i & 4 == 0 { lo[2] } else { hi[2] },
            ]
        })
        .collect();
    CollisionWorld::new(vec![
        Brush::from_hull(&pts, &[], 0).expect("valid synthetic floor brush"),
    ])
}

struct ScheduledKismetStep {
    scheduled: VecDeque<(u64, GameplayStepReply)>,
    ticks: u64,
}

impl ScheduledKismetStep {
    fn new(scheduled: Vec<(u64, GameplayStepReply)>) -> Self {
        Self {
            scheduled: VecDeque::from(scheduled),
            ticks: 0,
        }
    }
}

impl GameplayStep for ScheduledKismetStep {
    fn step_gameplay(&mut self, _req: &GameplayStepRequest) -> GameplayStepReply {
        self.ticks += 1;
        let mut rep = if self
            .scheduled
            .front()
            .is_some_and(|(t, _)| *t == self.ticks)
        {
            self.scheduled.pop_front().unwrap().1
        } else {
            GameplayStepReply::default()
        };
        rep.world_frame.ticks = self.ticks;
        if rep.kismet_diagnostics.sequences_indexed == 0 {
            rep.kismet_diagnostics = KismetRuntimeDiagnostics {
                sequences_indexed: 2,
                ops_indexed: 12,
                ..KismetRuntimeDiagnostics::default()
            };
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
        true
    }
}

#[test]
fn bug1_fallback_intro_dig_followed_by_live_kismet_trigger_dispatches_only_once() {
    // Fallback `VO_EP1_INTRO_DIG` fires after the 0.5 s startup grace window; then at t = 9.0 s
    // (tick 540 at 60 Hz), live Kismet emits `GearboxSeqAct_TriggerDialog_1` with the same event
    // (`Ak_Play_VO_Ep2_Pt1_01a_live_Claptrap`). `PlayWorld` must honor `mark_live_kismet_vo_pair`
    // returning `false`, increment `dialogs_deduplicated`, and NEVER dispatch a duplicate line!
    let bridge = ActionBridge::default();
    let mut delayed_reply = GameplayStepReply::default();
    let short_id = ow_assets::wwise::fnv1_32("play_vo_ep2_pt1_01a_live_claptrap");
    delayed_reply.kismet_dialogs.push(KismetDialogCommand {
        ak_event_id: Some(short_id),
        event_name: VO_EP1_INTRO_DIG.to_string(),
        speaker_hint: Some("DialogName_Claptrap".to_string()),
        is_echo: false,
        output_delay_sec: 4.5,
        group_path: Some("Glacial_Dynamic.Main_Sequence.GearboxSeqAct_TriggerDialog_1".to_string()),
        tag_path: Some("Glacial_Dynamic.Tag_IntroDig".to_string()),
    });

    let origin_f32 = [0.0f32, 0.0, 90.0];
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(
        vo_test_flat_world(),
        Mover::spawn(MovementParams::maya(), [0.0, 0.0, 90.0], Rotator::new(0, 0, 0)),
        None,
        stats,
    )
    .with_map_name("Glacial_P")
    .with_action_bridge(bridge)
    .with_campaign_save(CampaignSaveState::new_game_opening())
    .with_gameplay_world(Box::new(ScheduledKismetStep::new(vec![(540, delayed_reply)])));

    let dt = Duration::from_micros(16_667);
    let mut intro_dig_dispatches = 0usize;
    for _ in 0..560 {
        let snap = sim.step(&[], dt).expect("step PlayWorld");
        for req in &snap.story_dialog_requests {
            let matches_name = req
                .event_name
                .as_deref()
                .is_some_and(|n| n.eq_ignore_ascii_case(VO_EP1_INTRO_DIG));
            let matches_id = req.ak_event_id == Some(short_id);
            if matches_name || matches_id {
                intro_dig_dispatches += 1;
            }
        }
    }

    assert_eq!(
        intro_dig_dispatches, 1,
        "VO_EP1_INTRO_DIG must dispatch ONLY ONCE across fallback + delayed live Kismet"
    );
    assert!(
        sim.kismet_live_telemetry().dialogs_deduplicated >= 1,
        "delayed live Kismet duplicate must increment dialogs_deduplicated (got {})",
        sim.kismet_live_telemetry().dialogs_deduplicated
    );

    // Also verify ShortId <-> event-name correlation covers newly added Ep1 KNOWN_VO entries.
    let mut ec_corr = EarlyCampaignController::for_map(
        "Glacial_P",
        origin_f32,
        CampaignSaveState::new_game_opening(),
        LevelTravelPortalSet::empty(),
    );
    let eye_rec_sid = ow_assets::wwise::fnv1_32("play_vo_ep2_pt1_38_echox_claptrap");
    assert!(ec_corr.mark_live_kismet_vo_pair(Some(eye_rec_sid), None));
    assert!(
        !ec_corr.mark_live_kismet_vo_pair(None, Some(VO_EP1_EYE_RECOVERED)),
        "ShortId-only firing of VO_EP1_EYE_RECOVERED must deduplicate subsequent name-based trigger"
    );
}

#[test]
fn bug2_matinee_ak_event_vo_deduplicates_and_routes_new_vo_to_voice_over_bus() {
    let bridge = ActionBridge::default();

    // Tick 1: Live Kismet fires `VO_EP1_INTRO_DIG` cleanly on VoiceOverBus.
    let mut tick1 = GameplayStepReply::default();
    tick1.kismet_dialogs.push(KismetDialogCommand {
        ak_event_id: Some(ow_assets::wwise::fnv1_32("play_vo_ep2_pt1_01a_live_claptrap")),
        event_name: VO_EP1_INTRO_DIG.to_string(),
        speaker_hint: Some("DialogName_Claptrap".to_string()),
        is_echo: false,
        output_delay_sec: 3.0,
        group_path: Some("Synth.DialogGroup_0".to_string()),
        tag_path: Some("Synth.Tag_0".to_string()),
    });

    // Tick 2: Matinee `InterpTrackAkEvent` emits:
    //  (a) already-fired `VO_EP1_INTRO_DIG` -> MUST be skipped (never on SFX bus or VoiceOverBus),
    //  (b) unfired VO `Ak_Play_VO_Ep2_Pt1_02_live_Claptrap` -> MUST route to `story_dialog_requests`
    //      (`VoiceOverBus`) and NEVER into `matinee_ak_events` (SFX bus),
    //  (c) non-VO Matinee SFX `Ak_Play_Cin_Claptrap_Eye_Stolen` -> MUST flow into `matinee_ak_events`.
    let mut tick2 = GameplayStepReply::default();
    tick2.matinee_presentation = MatineePresentationFrame {
        ak_events: vec![
            AkEventCommand {
                time_sec: 0.1,
                event_name: VO_EP1_INTRO_DIG.to_string(),
            },
            AkEventCommand {
                time_sec: 0.2,
                event_name: "Ak_Play_VO_Ep2_Pt1_02_live_Claptrap".to_string(),
            },
            AkEventCommand {
                time_sec: 0.3,
                event_name: "Ak_Play_Cin_Claptrap_Eye_Stolen".to_string(),
            },
        ],
        ..MatineePresentationFrame::default()
    };

    // Tick 3: Re-emitting the Matinee VO from tick 2 must be deduplicated cleanly.
    let mut tick3 = GameplayStepReply::default();
    tick3.matinee_presentation = MatineePresentationFrame {
        ak_events: vec![AkEventCommand {
            time_sec: 0.4,
            event_name: "Ak_Play_VO_Ep2_Pt1_02_live_Claptrap".to_string(),
        }],
        ..MatineePresentationFrame::default()
    };

    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(
        vo_test_flat_world(),
        Mover::spawn(MovementParams::maya(), [0.0, 0.0, 90.0], Rotator::new(0, 0, 0)),
        None,
        stats,
    )
    .with_map_name("Glacial_P")
    .with_action_bridge(bridge.clone())
    .with_campaign_save(CampaignSaveState::new_game_opening())
    .with_gameplay_world(Box::new(ScheduledKismetStep::new(vec![
        (1, tick1),
        (2, tick2),
        (3, tick3),
    ])));
    let mut drawer = PlayDrawer::new_headless(Rc::new(RefCell::new(PlayDrawReport::default())))
        .with_action_bridge(bridge);

    let dt = Duration::from_micros(16_667);
    let snap1 = sim.step(&[], dt).expect("tick 1");
    drawer.snapshot(&snap1);
    assert_eq!(snap1.story_dialog_requests.len(), 1);
    assert_eq!(
        snap1.story_dialog_requests[0].event_name.as_deref(),
        Some(VO_EP1_INTRO_DIG)
    );

    let snap2 = sim.step(&[], dt).expect("tick 2");
    drawer.snapshot(&snap2);
    // Already-fired VO skipped; new Matinee VO routed to VoiceOverBus (`story_dialog_requests`).
    assert!(
        !snap2
            .story_dialog_requests
            .iter()
            .any(|d| d.event_name.as_deref() == Some(VO_EP1_INTRO_DIG)),
        "already-fired Matinee VO must NOT re-enter story_dialog_requests"
    );
    assert!(
        snap2
            .story_dialog_requests
            .iter()
            .any(|d| d.event_name.as_deref() == Some("Ak_Play_VO_Ep2_Pt1_02_live_Claptrap")),
        "unfired Matinee VO must route through VoiceOverBus (story_dialog_requests)"
    );
    // Neither VO event may enter `matinee_ak_events` (SFX bus); non-VO cinematic SFX still does!
    assert_eq!(
        drawer.last_bridged_matinee_ak_events(),
        &["Ak_Play_Cin_Claptrap_Eye_Stolen".to_string()],
        "only non-VO Matinee SFX should reach PlayDrawer's bridged_matinee_ak_events"
    );
    assert!(sim.kismet_live_telemetry().dialogs_deduplicated >= 1);

    let snap3 = sim.step(&[], dt).expect("tick 3");
    drawer.snapshot(&snap3);
    assert!(
        !snap3
            .story_dialog_requests
            .iter()
            .any(|d| d.event_name.as_deref() == Some("Ak_Play_VO_Ep2_Pt1_02_live_Claptrap")),
        "second Matinee emission of same VO must be deduplicated"
    );
    assert!(drawer.last_bridged_matinee_ak_events().is_empty());
    assert!(sim.kismet_live_telemetry().dialogs_deduplicated >= 2);
}

#[test]
fn bug3_wait_beckon_respects_silence_12s_delay_30s_cooldown_cap2_and_resets_at_next_stop() {
    let origin = [0.0f32, 0.0, 0.0];
    let signpost_pos = [400.0f32, 0.0, 0.0];
    let door_pos = [900.0f32, 0.0, 0.0];

    let mut gates: [Option<CookedRendezvousGate>; 5] = Default::default();
    gates[Chapter1RendezvousRole::Signpost.index()] = Some(CookedRendezvousGate {
        role: Chapter1RendezvousRole::Signpost,
        trigger: CookedTriggerShape::Cylinder {
            center_uu: signpost_pos,
            radius_uu: 180.0,
            half_height_uu: 150.0,
        },
        secondary_trigger: None,
        claptrap_wait_node_uu: [signpost_pos[0] - 40.0, 0.0, 0.0],
        claptrap_action_node_uu: None,
    });
    gates[Chapter1RendezvousRole::FrontDoor.index()] = Some(CookedRendezvousGate {
        role: Chapter1RendezvousRole::FrontDoor,
        trigger: CookedTriggerShape::Cylinder {
            center_uu: door_pos,
            radius_uu: 180.0,
            half_height_uu: 150.0,
        },
        secondary_trigger: None,
        claptrap_wait_node_uu: [door_pos[0] - 40.0, 0.0, 0.0],
        claptrap_action_node_uu: None,
    });
    let mut anchors = CookedChapter1Anchors::default();
    anchors.rendezvous_gates = gates;

    let mut doors = DoorsState::empty();
    let mut ctrl = EarlyCampaignController::for_map(
        "Glacial_P",
        origin,
        CampaignSaveState::new_game_opening(),
        LevelTravelPortalSet::empty(),
    )
    .with_cooked_chapter1_anchors(anchors);
    ctrl.skip_opening_cinematic();

    // Let Claptrap walk to the Signpost wait node and stay lagging behind at origin for 180 s.
    let mut beckon_times_stop1 = Vec::new();
    let mut elapsed_sec = 0.0f32;
    for _ in 0..1800 {
        let out = ctrl.step(0.1, origin, 0.0, &mut doors);
        elapsed_sec += 0.1;
        if out
            .dialog_requests
            .iter()
            .any(|d| d.event_name.as_deref() == Some(VO_EP1_WAIT_BECKON))
        {
            beckon_times_stop1.push(elapsed_sec);
        }
    }

    assert_eq!(
        beckon_times_stop1.len(),
        2,
        "VO_EP1_WAIT_BECKON must be capped at at most 2 per rendezvous stop (got {:?})",
        beckon_times_stop1
    );
    assert!(
        beckon_times_stop1[0] >= 12.0,
        "first beckon must wait at least 12.0 s after silence (fired at {} s)",
        beckon_times_stop1[0]
    );
    let gap = beckon_times_stop1[1] - beckon_times_stop1[0];
    assert!(
        gap >= 30.0,
        "second beckon must respect >= 30.0 s cooldown after first beckon (gap was {} s)",
        gap
    );

    // Move player into Signpost trigger -> Claptrap advances to FrontDoor stop, resetting the cap!
    let _ = ctrl.step(0.1, signpost_pos, 0.0, &mut doors);
    let mut beckon_count_stop2 = 0usize;
    for _ in 0..1200 {
        // Stay at signpost_pos while Claptrap waits at FrontDoor (`door_pos`).
        let out = ctrl.step(0.1, signpost_pos, 0.0, &mut doors);
        if out
            .dialog_requests
            .iter()
            .any(|d| d.event_name.as_deref() == Some(VO_EP1_WAIT_BECKON))
        {
            beckon_count_stop2 += 1;
        }
    }
    assert_eq!(
        beckon_count_stop2, 2,
        "beckon cap must reset cleanly at the next rendezvous stop and still cap at 2 (got {})",
        beckon_count_stop2
    );
}

#[test]
fn bug4_knuckle_dragger_defeat_plus_eye_pickup_emits_eye_recovered_vo_only_once() {
    let origin = [0.0f32, 0.0, 0.0];
    let kd_pos = [300.0f32, 0.0, 0.0];
    let mut doors = DoorsState::empty();

    let mut ctrl = EarlyCampaignController::for_map(
        "Glacial_P",
        origin,
        CampaignSaveState::new_game_opening(),
        LevelTravelPortalSet::empty(),
    );
    ctrl.skip_opening_cinematic();
    // Advance past the 16 s HUD bootup sequence so subsequent ECHO lines emit immediately.
    for _ in 0..170 {
        let _ = ctrl.step(0.1, origin, 0.0, &mut doors);
    }

    let mut eye_recovered_emits = 0usize;

    // 1. Defeating Knuckle Dragger triggers `VO_EP1_EYE_RECOVERED` and spawns Claptrap's Eye.
    let _ = ctrl.notify_external_boss_defeated(BOSS_ID_KNUCKLE_DRAGGER, None, kd_pos, &mut doors);
    let eye_pos = ctrl
        .interactables()
        .get_by_id(INTERACTABLE_CLAPTRAP_EYE)
        .expect("Knuckle Dragger defeat must spawn INTERACTABLE_CLAPTRAP_EYE")
        .position_uu;
    let out_after_defeat = ctrl.step(0.1, eye_pos, 0.0, &mut doors);
    eye_recovered_emits += out_after_defeat
        .dialog_requests
        .iter()
        .filter(|d| d.event_name.as_deref() == Some(VO_EP1_EYE_RECOVERED))
        .count();

    // 2. Picking up `INTERACTABLE_CLAPTRAP_EYE` must NOT re-emit `VO_EP1_EYE_RECOVERED`!
    let pickup_out = ctrl
        .interact(eye_pos, [1.0, 0.0, 0.0], &mut doors)
        .expect("interacting at eye_pos must collect Claptrap's Eye");
    assert_eq!(pickup_out.target_id, INTERACTABLE_CLAPTRAP_EYE);
    for _ in 0..20 {
        let out_after_pickup = ctrl.step(0.1, eye_pos, 0.0, &mut doors);
        eye_recovered_emits += out_after_pickup
            .dialog_requests
            .iter()
            .filter(|d| d.event_name.as_deref() == Some(VO_EP1_EYE_RECOVERED))
            .count();
    }

    assert_eq!(
        eye_recovered_emits, 1,
        "VO_EP1_EYE_RECOVERED must emit ONLY ONCE across boss defeat + eye pickup"
    );
}

#[test]
fn bug5_dialog_queue_rejects_duplicate_in_flight_queued_and_recent_replay_events() {
    let mut q = DialogQueueState::new();
    let make_vo = |id: u64, event_name: Option<&str>, ak_event_id: Option<u32>, prio: u8| {
        DialogLineRequest {
            line_id: id,
            speaker: "Claptrap".to_string(),
            subtitle_text: format!("Synthetic line {id}"),
            portrait_hint: Some("Claptrap".to_string()),
            wem_source_id: None,
            ak_event_id,
            event_name: event_name.map(str::to_string),
            is_echo: false,
            priority: prio,
            fallback_duration_sec: 2.0,
            ..Default::default()
        }
    };

    let sid = ow_assets::wwise::fnv1_32("play_vo_ep2_pt1_01a_live_claptrap");
    assert_eq!(
        q.enqueue(make_vo(1, Some(VO_EP1_INTRO_DIG), None, 90), None),
        DialogEnqueueOutcome::StartedImmediately
    );
    // Duplicate active by exact name, stripped Ak_ name, or matching ShortId -> Deduplicated!
    assert_eq!(
        q.enqueue(make_vo(2, Some(VO_EP1_INTRO_DIG), None, 95), None),
        DialogEnqueueOutcome::Deduplicated
    );
    assert_eq!(
        q.enqueue(make_vo(3, Some("Play_VO_Ep2_Pt1_01a_live_Claptrap"), None, 95), None),
        DialogEnqueueOutcome::Deduplicated
    );
    assert_eq!(
        q.enqueue(make_vo(4, None, Some(sid), 95), None),
        DialogEnqueueOutcome::Deduplicated
    );

    // Distinct second line queues normally, and a duplicate of the queued line is also rejected!
    assert_eq!(
        q.enqueue(make_vo(5, Some("Ak_Play_VO_Ep2_Pt1_02_live_Claptrap"), None, 90), None),
        DialogEnqueueOutcome::Queued
    );
    assert_eq!(
        q.enqueue(make_vo(6, Some("Ak_Play_VO_Ep2_Pt1_02_live_Claptrap"), None, 90), None),
        DialogEnqueueOutcome::Deduplicated
    );
    assert_eq!(q.pending_count(), 1);

    // Finish line 1 (2.0 s) and line 2 (2.0 s) -> line 1 enters recent-replay cooldown (10.0 s).
    assert!(q.advance(2.0).is_some());
    assert!(q.advance(2.0).is_none());
    assert!(!q.is_active());

    // Still within 10.0 s of line 1 completion (only 2.0 s elapsed since line 1 finished) -> Deduplicated!
    assert_eq!(
        q.enqueue(make_vo(7, Some(VO_EP1_INTRO_DIG), None, 90), None),
        DialogEnqueueOutcome::Deduplicated
    );
    assert_eq!(
        q.enqueue(make_vo(8, None, Some(sid), 90), None),
        DialogEnqueueOutcome::Deduplicated
    );

    // Advance past the 10.0 s cooldown -> identical event is accepted again cleanly!
    let _ = q.advance(DIALOG_RECENT_REPLAY_COOLDOWN_SEC + 0.1);
    assert_eq!(
        q.enqueue(make_vo(9, Some(VO_EP1_INTRO_DIG), None, 90), None),
        DialogEnqueueOutcome::StartedImmediately
    );
}

// ================================================================================================
// Wave 2B Chapter 1 (`Glacial_P`) Polish Regressions:
// Beat 12 `GlacialToWaterfront` Exit Alignment, Smooth Beats 1-12 Pacing, & Save/Reload Resilience
// ================================================================================================

fn make_synth_sliding_door(
    export: i32,
    path: &str,
    mesh: &str,
    pos: [f32; 3],
) -> Door {
    let mut door = Door::synthetic_sliding(
        ow_assets::scene::ExportKey { level: 0, export },
        path,
        pos,
        [0.0, 180.0, 0.0],
        0.5,
        DoorLockState::Unlocked,
        None,
        None,
    );
    door.mesh = mesh.to_string();
    door
}

fn step_synth_doors(doors: &mut DoorsState, dt: f32, player_pos: [f32; 3]) {
    let shape = ow_assets::movement::collide::Shape::Cylinder {
        radius: 34.0,
        half_height: 78.0,
    };
    let _ = doors.step(
        dt,
        [
            f64::from(player_pos[0]),
            f64::from(player_pos[1]),
            f64::from(player_pos[2]) + 78.0,
        ],
        &shape,
    );
}

#[test]
fn w2b_beat12_glacial_to_waterfront_exit_anchor_alignment_and_barge_boarding() {
    // Deliberately use a non-zero spawn yaw (`-2.60 rad`, pointing SW) while placing the barge
    // gate + `GlacialToWaterfront` exit portal oriented ENE (`+26.5 deg`) so we verify Claptrap's
    // Beat 12 barge-boarding stand-point aligns with the actual gate -> portal axis (NEVER rotated
    // arbitrarily by `spawn_yaw_rad`).
    let spawn_origin = [4_000.0f32, 3_000.0, 500.0];
    let spawn_yaw_rad = -2.60f32;
    let kd_pos = [1_200.0f32, -400.0, 300.0];
    let barge_gate_pos = [1_600.0f32, -200.0, 300.0];
    let portal_pos = [1_900.0f32, -50.0, 300.0];

    let portals = LevelTravelPortalSet::new(vec![LevelTravelPortal::new(
        "GlacialToWaterfront",
        "Travel to Southern Shelf",
        "Glacial_P",
        "SouthernShelf_P",
        "SouthernShelfFromGlacial",
        portal_pos,
        240.0,
        true,
        Some(FLAG_GLACIAL_EXIT_UNLOCKED.to_string()),
    )]);

    let mut anchors = CookedChapter1Anchors::default();
    anchors.knuckle_dragger = Some(kd_pos);
    let mut move_nodes = [CookedAiMoveNode::default(); MAX_CHAPTER1_MOVE_NODES];
    move_nodes[0] = CookedAiMoveNode {
        location_uu: kd_pos,
        is_ai_move_node: true,
        ..Default::default()
    };
    move_nodes[1] = CookedAiMoveNode {
        location_uu: [1_400.0, -300.0, 300.0],
        is_ai_move_node: true,
        ..Default::default()
    };
    anchors.move_nodes = move_nodes;
    anchors.move_node_count = 2;

    let mut save = CampaignSaveState::new_game_opening();
    save.mark_story_flag(ow_save::campaign::FLAG_HUD_BOOTED);
    save.mark_story_flag(FLAG_EYE_RIP_COMPLETED);
    save.mark_story_flag(FLAG_GOT_FIRST_GUN);
    save.mark_story_flag(FLAG_GLACIAL_GATE_UNLOCKED);

    let mut doors = DoorsState::from_doors(vec![make_synth_sliding_door(
        901,
        "Glacial_P.PersistentLevel.BargeExitDoor_0",
        "Prop_Ship.Meshes.DropshipDoorFront",
        barge_gate_pos,
    )]);

    let mut ctrl = EarlyCampaignController::for_map_with_yaw(
        "Glacial_P",
        spawn_origin,
        spawn_yaw_rad,
        save,
        portals,
    )
    .with_cooked_chapter1_anchors(anchors);
    let _ = ctrl.step(0.05, kd_pos, 0.0, &mut doors);
    assert!(
        doors
            .door_by_tag("windshear_exit_gate")
            .expect("barge gate bound")
            .is_locked()
    );

    // Beat 10: Defeat Knuckle Dragger and pick up Claptrap's Eye.
    let _ = ctrl.apply_weapon_damage_at(kd_pos, 150.0, 9_999.0, &mut doors);
    let eye_pos = ctrl
        .interactables()
        .get_by_id(INTERACTABLE_CLAPTRAP_EYE)
        .expect("eye spawned")
        .position_uu;
    let _ = ctrl
        .interact(eye_pos, [1.0, 0.0, 0.0], &mut doors)
        .expect("collect eye");

    // Let Claptrap walk organically to the barge wait node outside `windshear_exit_gate`
    // (keep the player 400 uu behind him so `waiting_for_eye_return` does not pause his walk).
    for _ in 0..220 {
        let ct_now = ctrl.actor_position("claptrap").unwrap();
        let follow_pos = [ct_now[0] - 400.0, ct_now[1], ct_now[2]];
        let _ = ctrl.step(0.1, follow_pos, 0.0, &mut doors);
        step_synth_doors(&mut doors, 0.1, follow_pos);
    }
    let ct_wait = ctrl.actor_position("claptrap").unwrap();

    // Beat 11 -> 12: Return eye -> 5.5 s barge gate hack -> gate opens -> Claptrap boards barge!
    let ret = ctrl
        .interact([ct_wait[0] - 40.0, ct_wait[1], ct_wait[2]], [1.0, 0.0, 0.0], &mut doors)
        .expect("return eye");
    assert_eq!(ret.kind, EarlyCampaignInteractKind::TalkedToNpc);
    assert!(
        doors.door_by_tag("windshear_exit_gate").unwrap().is_locked(),
        "barge gate stays locked during 5.5 s hacking sequence"
    );

    for _ in 0..120 {
        let ct_now = ctrl.actor_position("claptrap").unwrap();
        let _ = ctrl.step(0.1, ct_now, 0.0, &mut doors);
        step_synth_doors(&mut doors, 0.1, ct_now);
    }

    assert!(ctrl.save_state().has_story_flag(FLAG_GLACIAL_EXIT_UNLOCKED));
    let gate = doors.door_by_tag("windshear_exit_gate").unwrap();
    assert!(!gate.is_locked() && gate.phase.is_open_or_opening());

    // Claptrap must board cleanly onto the barge deck beside `GlacialToWaterfront` (within ~115 uu
    // of `portal_pos`, on the barge side of `barge_gate_pos`, and not blocking `[E]` center).
    let ct_boarded = ctrl.actor_position("claptrap").unwrap();
    let dx = f64::from(ct_boarded[0] - portal_pos[0]);
    let dy = f64::from(ct_boarded[1] - portal_pos[1]);
    let dist_to_portal = ow_core::num::sqrt_f64(dx * dx + dy * dy);
    assert!(
        (45.0..=140.0).contains(&dist_to_portal),
        "Claptrap should stand cleanly beside GlacialToWaterfront on the barge deck (dist={dist_to_portal}, pos={ct_boarded:?})"
    );
    // Projection along gate -> portal axis must place Claptrap past the gate (inside the barge).
    let gx = f64::from(portal_pos[0] - barge_gate_pos[0]);
    let gy = f64::from(portal_pos[1] - barge_gate_pos[1]);
    let cx = f64::from(ct_boarded[0] - barge_gate_pos[0]);
    let cy = f64::from(ct_boarded[1] - barge_gate_pos[1]);
    assert!(
        cx * gx + cy * gy > 0.0,
        "Claptrap must board through the opened gate onto the barge deck side, got {ct_boarded:?}"
    );

    // Activate `GlacialToWaterfront` -> clean travel target to `SouthernShelf_P`.
    let travel = ctrl
        .interact(portal_pos, [1.0, 0.0, 0.0], &mut doors)
        .expect("activate GlacialToWaterfront");
    assert_eq!(travel.kind, EarlyCampaignInteractKind::ActivatedLevelTravel);
    assert_eq!(
        travel.level_travel.as_ref().map(|t| t.destination_map.as_str()),
        Some("SouthernShelf_P")
    );
}

#[test]
fn w2b_full_beats_1_to_12_pacing_including_subdivided_front_door_and_crevasse_gates() {
    let origin = [0.0f32, 0.0, 0.0];
    let ridge1_pos = [600.0f32, 0.0, 0.0];
    let front_door_wait = [1_600.0f32, 0.0, 0.0];
    let front_door_pos = [1_680.0f32, 0.0, 0.0];
    let stage_pos = [2_000.0f32, 0.0, 0.0];
    let cabinet_pos = [2_120.0f32, 60.0, 0.0];
    let doggy_pos = [2_350.0f32, 0.0, 0.0];
    let courtyard_pos = [2_650.0f32, 0.0, 0.0];
    let back_exit_pos = [2_950.0f32, 0.0, 0.0];
    let crevasse_container_pos = [3_450.0f32, 0.0, 0.0];
    let kd_pos = [3_900.0f32, 0.0, 0.0];
    let barge_gate_pos = [4_450.0f32, 0.0, 0.0];
    let portal_pos = [4_700.0f32, 0.0, 0.0];

    let mut gates: [Option<CookedRendezvousGate>; 5] = Default::default();
    gates[Chapter1RendezvousRole::SnowfieldRidge1.index()] = Some(CookedRendezvousGate {
        role: Chapter1RendezvousRole::SnowfieldRidge1,
        trigger: CookedTriggerShape::Cylinder {
            center_uu: ridge1_pos,
            radius_uu: 180.0,
            half_height_uu: 150.0,
        },
        secondary_trigger: None,
        claptrap_wait_node_uu: ridge1_pos,
        claptrap_action_node_uu: None,
    });
    gates[Chapter1RendezvousRole::FrontDoor.index()] = Some(CookedRendezvousGate {
        role: Chapter1RendezvousRole::FrontDoor,
        trigger: CookedTriggerShape::Cylinder {
            center_uu: front_door_wait,
            radius_uu: 220.0,
            half_height_uu: 150.0,
        },
        secondary_trigger: None,
        claptrap_wait_node_uu: front_door_wait,
        claptrap_action_node_uu: None,
    });
    gates[Chapter1RendezvousRole::ShelterStage.index()] = Some(CookedRendezvousGate {
        role: Chapter1RendezvousRole::ShelterStage,
        trigger: CookedTriggerShape::Cylinder {
            center_uu: stage_pos,
            radius_uu: 260.0,
            half_height_uu: 150.0,
        },
        secondary_trigger: None,
        claptrap_wait_node_uu: stage_pos,
        claptrap_action_node_uu: None,
    });

    let mut anchors = CookedChapter1Anchors::default();
    anchors.pistol_cabinet = Some(cabinet_pos);
    anchors.knuckle_dragger = Some(kd_pos);
    anchors.rendezvous_gates = gates;

    let portals = LevelTravelPortalSet::new(vec![LevelTravelPortal::new(
        "GlacialToWaterfront",
        "Travel to Southern Shelf",
        "Glacial_P",
        "SouthernShelf_P",
        "SouthernShelfFromGlacial",
        portal_pos,
        240.0,
        true,
        Some(FLAG_GLACIAL_EXIT_UNLOCKED.to_string()),
    )]);

    let mut doors = DoorsState::from_doors(vec![
        make_synth_sliding_door(101, "Glacial_P.FrontDoor", "BanditDoorVar2Door", front_door_pos),
        make_synth_sliding_door(102, "Glacial_P.DoggyDoor", "DoggyDoor", doggy_pos),
        make_synth_sliding_door(103, "Glacial_P.CourtyardGate", "FlyntMainGate", courtyard_pos),
        make_synth_sliding_door(104, "Glacial_P.BackExit", "BanditDoorVar2Door", back_exit_pos),
        make_synth_sliding_door(
            105,
            "Glacial_P.CrevasseContainer",
            "HyperionContainerDoor",
            crevasse_container_pos,
        ),
        make_synth_sliding_door(106, "Glacial_P.BargeGate", "DropshipDoorFront", barge_gate_pos),
    ]);

    let matinee = make_cooked_eye_rip_matinee_fixture(stage_pos, [2_040.0, 20.0, 0.0], false);
    let mut ctrl = EarlyCampaignController::for_map(
        "Glacial_P",
        origin,
        CampaignSaveState::new_game_opening(),
        portals,
    )
    .with_cooked_chapter1_anchors(anchors)
    .with_cooked_eye_rip_matinee(matinee);

    // Beat 1-2: Complete Act 1 + Act 2 opening smoothly (no skip!).
    let total_opening = OPENING_ACT1_DURATION_SEC + OPENING_ACT2_DURATION_SEC + 0.5;
    let steps = (total_opening / 0.25).ceil() as usize;
    for _ in 0..steps {
        let _ = ctrl.step(0.25, origin, 0.0, &mut doors);
        step_synth_doors(&mut doors, 0.25, origin);
    }
    assert!(ctrl.is_hud_booted(), "ECHO handover must boot HUD by end of Act 2");
    assert!(
        doors.door_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR).unwrap().is_locked(),
        "Front door must stay locked before Claptrap arrives and scans it"
    );

    // Beat 5: Ridge 1 -> Front Door (1,000 uu subdivided leg ending right at locked door threshold!)
    for _ in 0..40 {
        let _ = ctrl.step(0.1, ridge1_pos, 0.0, &mut doors);
        step_synth_doors(&mut doors, 0.1, ridge1_pos);
    }
    let mut saw_front_door_scan = false;
    for _ in 0..120 {
        let out = ctrl.step(0.1, front_door_wait, 0.0, &mut doors);
        step_synth_doors(&mut doors, 0.1, front_door_wait);
        if out.front_door_id_scan_active {
            saw_front_door_scan = true;
        }
        if !doors.door_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR).unwrap().is_locked()
            && !out.front_door_id_scan_active
        {
            break;
        }
    }
    assert!(
        saw_front_door_scan,
        "Front Door subdivided arrival must NOT deadlock; ID scan must trigger cleanly"
    );
    assert!(
        !doors.door_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR).unwrap().is_locked(),
        "Front Door must unlock after ID scan"
    );

    // Beat 6-7: Enter ShelterStage -> Eye-Rip ambush plays & unlocks Pistol Cabinet.
    let mut saw_eye_rip = false;
    for _ in 0..220 {
        let _ = ctrl.step(0.1, stage_pos, 0.0, &mut doors);
        step_synth_doors(&mut doors, 0.1, stage_pos);
        if ctrl.active_eye_rip_cutscene().is_some() {
            saw_eye_rip = true;
        }
        if saw_eye_rip && ctrl.active_eye_rip_cutscene().is_none() {
            break;
        }
    }
    assert!(saw_eye_rip, "Eye-Rip ambush must play at ShelterStage");
    assert!(ctrl.save_state().has_story_flag(FLAG_EYE_RIP_COMPLETED));
    assert!(ctrl.is_pistol_cabinet_unlocked());

    // Beat 8: 2-step Pistol Cabinet open + pickup.
    let step1 = ctrl
        .interact(cabinet_pos, [1.0, 0.0, 0.0], &mut doors)
        .expect("open cabinet");
    assert!(!step1.grant_starter_pistol);
    let step2 = ctrl
        .interact(cabinet_pos, [1.0, 0.0, 0.0], &mut doors)
        .expect("loot pistol");
    assert!(step2.grant_starter_pistol);
    assert!(ctrl.save_state().has_story_flag(FLAG_GOT_FIRST_GUN));
    assert_eq!(
        ctrl.save_state().mission_status(MISSION_MY_FIRST_GUN),
        ow_save::MissionSaveStatus::Completed
    );
    assert_eq!(
        ctrl.save_state().mission_status(MISSION_BLINDSIDED),
        ow_save::MissionSaveStatus::Active
    );

    // Beat 9: Follow Blind Claptrap through DoggyDoor -> CourtyardGate -> BackExit -> CrevasseContainer.
    for _ in 0..260 {
        let ct_now = ctrl.actor_position("claptrap").unwrap();
        let _ = ctrl.step(0.1, ct_now, 0.0, &mut doors);
        step_synth_doors(&mut doors, 0.1, ct_now);
        if !doors
            .door_by_tag(DOOR_TAG_GLACIAL_CREVASSE_CONTAINER)
            .unwrap()
            .is_locked()
        {
            break;
        }
    }
    for tag in [
        DOOR_TAG_GLACIAL_DOGGY_DOOR,
        DOOR_TAG_GLACIAL_COURTYARD_GATE,
        DOOR_TAG_GLACIAL_BACK_EXIT,
        DOOR_TAG_GLACIAL_CREVASSE_CONTAINER,
    ] {
        assert!(
            !doors.door_by_tag(tag).unwrap().is_locked(),
            "Blind Claptrap must unlock {tag} cleanly in sequence"
        );
    }

    // Beat 10-12: Defeat Knuckle Dragger -> Pick up Eye -> Return Eye -> Barge Hack -> Travel!
    let _ = ctrl.apply_weapon_damage_at(kd_pos, 150.0, 9_999.0, &mut doors);
    let eye_pos = ctrl
        .interactables()
        .get_by_id(INTERACTABLE_CLAPTRAP_EYE)
        .expect("eye dropped")
        .position_uu;
    let _ = ctrl
        .interact(eye_pos, [1.0, 0.0, 0.0], &mut doors)
        .expect("pick up eye");
    let ct_eye_pos = ctrl.actor_position("claptrap").unwrap();
    let _ = ctrl
        .interact([ct_eye_pos[0] - 40.0, ct_eye_pos[1], ct_eye_pos[2]], [1.0, 0.0, 0.0], &mut doors)
        .expect("return eye");
    for _ in 0..100 {
        let ct_now = ctrl.actor_position("claptrap").unwrap();
        let _ = ctrl.step(0.1, ct_now, 0.0, &mut doors);
        step_synth_doors(&mut doors, 0.1, ct_now);
    }
    let travel = ctrl
        .interact(portal_pos, [1.0, 0.0, 0.0], &mut doors)
        .expect("board barge to SouthernShelf_P");
    assert_eq!(travel.kind, EarlyCampaignInteractKind::ActivatedLevelTravel);
    assert_eq!(
        travel.level_travel.as_ref().map(|t| t.destination_map.as_str()),
        Some("SouthernShelf_P")
    );
}

#[test]
fn w2b_mid_chapter_save_reload_resilience_eye_pickup_and_barge_checkpoints() {
    let origin = [0.0f32, 0.0, 0.0];
    let kd_pos = [2_400.0f32, 0.0, 0.0];
    let barge_gate_pos = [3_100.0f32, 0.0, 0.0];
    let portal_pos = [3_350.0f32, 0.0, 0.0];

    let make_portals = || {
        LevelTravelPortalSet::new(vec![LevelTravelPortal::new(
            "GlacialToWaterfront",
            "Travel to Southern Shelf",
            "Glacial_P",
            "SouthernShelf_P",
            "SouthernShelfFromGlacial",
            portal_pos,
            240.0,
            true,
            Some(FLAG_GLACIAL_EXIT_UNLOCKED.to_string()),
        )])
    };
    let make_doors = || {
        DoorsState::from_doors(vec![
            make_synth_sliding_door(201, "Glacial_P.DoggyDoor", "DoggyDoor", [800.0, 0.0, 0.0]),
            make_synth_sliding_door(202, "Glacial_P.BargeGate", "DropshipDoorFront", barge_gate_pos),
        ])
    };
    let mut anchors = CookedChapter1Anchors::default();
    anchors.knuckle_dragger = Some(kd_pos);

    // Checkpoint C: Knuckle Dragger defeated AND Claptrap's Eye ALREADY picked up, before returning!
    let mut save_eye_picked = CampaignSaveState::new_game_opening();
    save_eye_picked.mark_story_flag(ow_save::campaign::FLAG_HUD_BOOTED);
    save_eye_picked.mark_story_flag(FLAG_EYE_RIP_COMPLETED);
    save_eye_picked.mark_story_flag(FLAG_GOT_FIRST_GUN);
    save_eye_picked.mark_story_flag(FLAG_GLACIAL_GATE_UNLOCKED);
    save_eye_picked.record_boss_defeated(BOSS_ID_KNUCKLE_DRAGGER);
    save_eye_picked.mark_story_flag(FLAG_CLAPTRAP_EYE_PICKED_UP);

    let mut doors_c = make_doors();
    let mut ctrl_c = EarlyCampaignController::for_map(
        "Glacial_P",
        origin,
        save_eye_picked,
        make_portals(),
    )
    .with_cooked_chapter1_anchors(anchors);
    let _ = ctrl_c.step(0.05, kd_pos, 0.0, &mut doors_c);

    // Eye pickup must NOT respawn on reload after FLAG_CLAPTRAP_EYE_PICKED_UP!
    let eye_item = ctrl_c
        .interactables()
        .get_by_id(INTERACTABLE_CLAPTRAP_EYE)
        .expect("eye entry present");
    assert_eq!(
        eye_item.state,
        StoryInteractableState::Collected,
        "reloading with FLAG_CLAPTRAP_EYE_PICKED_UP must keep Claptrap's Eye Collected (no duplicate pickup)"
    );
    assert_eq!(
        ctrl_c.save_state().mission_status(MISSION_BLINDSIDED),
        ow_save::MissionSaveStatus::ReadyToTurnIn,
        "MISSION_BLINDSIDED must restore ReadyToTurnIn when eye was already picked up"
    );
    assert!(
        doors_c.door_by_tag("windshear_exit_gate").unwrap().is_locked(),
        "barge gate must remain locked until eye is actually returned"
    );
    assert!(
        !doors_c.door_by_tag(DOOR_TAG_GLACIAL_DOGGY_DOOR).unwrap().is_locked(),
        "already-unlocked shelter doors must remain open on reload"
    );
    // Claptrap must be positioned near the barge wait area (not back inside the shelter at origin!).
    let ct_c = ctrl_c.actor_position("claptrap").unwrap();
    assert!(
        ct_c[0] > kd_pos[0],
        "reloading after eye pickup should position Claptrap near the barge exit, got {ct_c:?}"
    );

    // Checkpoint D: Eye returned -> barge unlocked -> reload lands Claptrap on the barge deck
    // beside `GlacialToWaterfront` and portal is immediately activatable!
    let mut save_eye_returned = ctrl_c.save_state().clone();
    save_eye_returned.mark_story_flag(ow_save::campaign::FLAG_CLAPTRAP_EYE_RETURNED);
    let mut doors_d = make_doors();
    let mut ctrl_d = EarlyCampaignController::for_map(
        "Glacial_P",
        origin,
        save_eye_returned,
        make_portals(),
    )
    .with_cooked_chapter1_anchors(anchors);
    for _ in 0..15 {
        let _ = ctrl_d.step(0.1, portal_pos, 0.0, &mut doors_d);
        step_synth_doors(&mut doors_d, 0.1, portal_pos);
    }
    assert!(ctrl_d.save_state().has_story_flag(FLAG_GLACIAL_EXIT_UNLOCKED));
    assert!(!doors_d.door_by_tag("windshear_exit_gate").unwrap().is_locked());
    let ct_d = ctrl_d.actor_position("claptrap").unwrap();
    let dx = f64::from(ct_d[0] - portal_pos[0]);
    let dy = f64::from(ct_d[1] - portal_pos[1]);
    let dist_d = ow_core::num::sqrt_f64(dx * dx + dy * dy);
    assert!(
        dist_d <= 140.0,
        "reloading after eye return must place Claptrap beside GlacialToWaterfront (dist={dist_d})"
    );
    let travel_d = ctrl_d
        .interact(portal_pos, [1.0, 0.0, 0.0], &mut doors_d)
        .expect("activate portal on reload");
    assert_eq!(travel_d.kind, EarlyCampaignInteractKind::ActivatedLevelTravel);
}
