//! Synthetic E2E verification suite for Wave G1-3:
//! Beats 1-6 Opening Revival, Eye-Rip Parity, `StoryActorLayer` Combat/Streaming Upgrade,
//! `hud_movie` Bootup & `LEVEL UP!`, Continuous-`dt` `arms.rs`, and `angel_vog.rs` Consolidation.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! Synthetic fixtures only (no game files, no verbatim dialogue, no config path literals).

use ow_assets::animation::BoundClip;
use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkeletalMesh, SkinVertex};
use ow_assets::story_cast::{StoryActorArchetype, StoryAnimRole, StoryHeldPropKind};
use ow_host::angel_vog::{AngelVogState, VogCaller};
use ow_host::anim::arms::{
    Arms, ArmsAction, ArmsLayer, INTRO_CAMERA_MAX_DOWNWARD_PITCH_DEG,
    INTRO_CAMERA_MIN_FEET_CLEARANCE_UU, MAX_CONTINUOUS_FRAME_DT_SECS, NativeHandsClips,
};
use ow_host::anim::pose::{Skeleton, Wrap};
use ow_host::anim::tree::{ClipLibrary, TreeDef};
use ow_host::doors::DoorsState;
use ow_host::early_campaign::{
    CLAPTRAP_ESCORT_MAX_SEGMENT_UU, CLAPTRAP_INDOOR_FLOOR_PROBE_UP_UU,
    CLAPTRAP_OUTDOOR_FLOOR_PROBE_UP_UU, Chapter1RendezvousRole, CookedChapter1Anchors,
    CookedEyeRipMatinee, CookedMatineeActorGroup, CookedMatineeCameraGroup, CookedRendezvousGate,
    CookedTriggerShape, EYE_RIP_CLAPTRAP_FINAL_POS_UU, EarlyCampaignController,
    OPENING_ACT1_DURATION_SEC, OPENING_ACT2_DURATION_SEC, OPENING_ACT2_ECHO_HANDOVER_SEC,
    VO_EP1_INTRO_DIG, VO_EP1_WAIT_BECKON, steer_escort_step_with_obstacle_avoidance,
    subdivide_escort_waypoints,
};
use ow_host::fast_travel_station::LevelTravelPortalSet;
use ow_host::hud_movie::{
    Bl2HudState, HUD_BOOTUP_HEALTH_SWF_RATE_SCALE, HudBootupHudState, HudBootupModule,
};
use ow_host::story_actors::{
    StoryActorDrawInstance, StoryActorLayer, StoryActorPose, StoryCombatAnimRole,
    compute_world_pickup_prop_matrix, prioritize_story_cast_archetypes,
    story_actor_world_matrix, story_actor_world_matrix_with_pitch_roll, story_anim_playback,
};
use ow_host::world::matinee::track::{
    AkEventKey, AkEventTrack, AnimControlKey, AnimControlTrack, ColorScaleTrack, Curve,
    DirectorCut, DirectorTrack, EventKey, EventTrack, FadeTrack, FloatCurve, FloatKey, Key, Mode,
    MoveFrame, MoveTrack, RotMode, SlomoTrack, VisibilityAction, VisibilityCondition,
    VisibilityKey, VisibilityTrack,
};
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

    // Wait while player lags behind at origin -> wait-beckon VO fires cleanly after >= 8.0 s!
    let mut saw_beckon = false;
    for _ in 0..120 {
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
