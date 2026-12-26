//! Wave 36 verification: Kismet Runtime, Matinee Tracks, MissionBridge, PhysicsCollision & 4-Map
//! StoryKismet Extraction Hardening.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Clean-room: synthetic fixtures only (`AGENTS.md` Rules 1, 7, 9),
//! zero `wgpu`, zero raw `.sin()`/`.cos()`, zero embedded game payloads. All live host tunings and runtime
//! behaviors remain **UNVERIFIED** against the running `Borderlands2.exe`.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use ow_assets::movement::collide::{Brush, CollisionWorld};
use ow_attr::AttributeSystem;
use ow_core::units::Rotator;
use ow_core::{NotYet, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::{StructValue, Value};
use ow_package::package::Package;
use ow_package::store::PackageStore;
use ow_package::testkit::{Export, PackageBuilder, ints};
use ow_vm::api::Vm;
use ow_vm::error::VmError;
use ow_world::world::World;
use ow_world::world::physics::WorldCollisionProvider;

use ow_host::story_kismet::{
    FIRST_HOUR_MAPS, KismetNode, KismetNodeKind, KismetOutputEdge, MAX_EDGES_PER_NODE, MAX_KISMET_EDGES,
    MAX_KISMET_NODES, MAX_KISMET_STEPS_PER_TICK, MAX_MATINEE_TRACKS, MAX_TRIGGER_VOLUMES, MapKismetGraph,
    StoryKismetCommand, StoryKismetRunner, StoryKismetSignal, audit_first_hour_kismet_graphs,
    extract_map_kismet_graph, summarize_stand_in_first_hour_kismet_graphs,
};
use ow_host::world::play_balance;
use ow_host::world::kismet_runtime::{KismetRuntime, install_kismet_runtime, kismet_runtime_of};
use ow_host::world::matinee::track::{
    AkEventKey, AkEventTrack, AkEventTrackInst, AnimControlKey, AnimControlTrack, ColorScaleTrack, Curve,
    DirectorCut, DirectorTrack, EventKey, EventTrack, EventTrackInst, FadeTrack, FloatCurve, FloatKey, Key,
    Mode, MoveFrame, MoveTrack, RotMode, SLOMO_MAX_SCALE, SLOMO_MIN_SCALE, SlomoTrack, ToggleAction, ToggleKey,
    ToggleTrack, ToggleTrackInst, VisibilityAction, VisibilityCondition, VisibilityKey, VisibilityTrack,
    VisibilityTrackInst,
};
use ow_host::world::matinee::{Input as MatineeInput, MatineeRuntime, eval_look_at_rotator};
use ow_host::world::mission_bridge::{
    DiscoveredMissionAsset, MAX_SKIPPED_SAMPLES, MissionBridgeSkipReason, MissionDiscoveryReport,
    WorldMissionBridge, install_world_mission_bridge, world_mission_bridge,
};
use ow_host::world::physics_collision::{
    LevelCollisionProvider, MAX_CAPSULE_EXTENT_UU, MIN_CAPSULE_EXTENT_UU, sanitize_surface_normal,
};

// ---------------------------------------------------------------------------------------------------------------
// Synthetic Helpers (Rule 9: invented values only)
// ---------------------------------------------------------------------------------------------------------------

fn make_empty_world(parity: ParityMode) -> World {
    let mut space = ObjectSpace::new();
    let obj_cls = define_class(&mut space, "Core.Object", None, &[]);
    let _actor_cls = define_class(&mut space, "Engine.Actor", Some(obj_cls), &[]);
    let defs = DefStore::new(
        PackageStore::new_empty(),
        IdentityPolicy::FirstInScanOrder,
        parity,
    );
    let vm = Vm::new(
        space,
        defs,
        Rc::new(AttributeSystem::new_empty()),
        parity,
    );
    World::new(vm, play_balance().expect("play balance"), &[]).expect("synthetic empty world")
}

fn aabb_brush(lo: [f64; 3], hi: [f64; 3], source: u32) -> Brush {
    let corners = [
        [lo[0], lo[1], lo[2]],
        [hi[0], lo[1], lo[2]],
        [lo[0], hi[1], lo[2]],
        [hi[0], hi[1], lo[2]],
        [lo[0], lo[1], hi[2]],
        [hi[0], lo[1], hi[2]],
        [lo[0], hi[1], hi[2]],
        [hi[0], hi[1], hi[2]],
    ];
    Brush::from_hull(&corners, &[], source).expect("valid AABB brush")
}

fn define_struct(space: &mut ObjectSpace, path: &str, fields: &[(&str, PropKind)]) -> StructId {
    let decls = fields
        .iter()
        .map(|(n, k)| PropertyDecl::new(space.names.intern(n), k.clone()))
        .collect();
    space.classes.define_struct(path, None, decls).unwrap()
}

fn define_class(
    space: &mut ObjectSpace,
    path: &str,
    super_class: Option<ClassId>,
    props: &[(&str, PropKind)],
) -> ClassId {
    let decls = props
        .iter()
        .map(|(n, k)| PropertyDecl::new(space.names.intern(n), k.clone()))
        .collect();
    space.classes.define(path, super_class, decls).unwrap()
}

fn set_prop(vm: &mut Vm, o: ObjRef, name: &str, v: Value) {
    let cls = vm.space.heap.get(o).unwrap().class;
    let p = vm.space.prop(cls, name).unwrap();
    vm.space.write(o, PropAddr::scalar(p), v).unwrap();
}

fn discover_cooked_dir() -> Option<PathBuf> {
    let candidates = [
        std::env::var_os("OW_BL2_ROOT").map(PathBuf::from),
        std::env::var_os("OW_GAME_DIR").map(PathBuf::from),
        Some(PathBuf::from(
            r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2",
        )),
    ];
    for root in candidates.into_iter().flatten() {
        let cooked = if root
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("CookedPCConsole"))
        {
            root
        } else {
            root.join("WillowGame").join("CookedPCConsole")
        };
        if cooked.is_dir() {
            return Some(cooked);
        }
    }
    None
}

// ---------------------------------------------------------------------------------------------------------------
// 1. Matinee Track Interpolation Hardening (NaN / negative / huge dt / overflow tangents)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn matinee_tracks_survive_nan_negative_huge_and_degenerate_inputs() {
    // Curves with huge Hermite tangents that could overflow f32, plus NaN/Inf/negative/huge evaluation times.
    let vcurve = Curve {
        keys: vec![
            Key {
                time: 0.0,
                value: [1.0, 2.0, 3.0],
                arrive: [0.0; 3],
                leave: [1e38, -1e38, 1e38],
                mode: Mode::Curve,
            },
            Key {
                time: 2.0,
                value: [4.0, 5.0, 6.0],
                arrive: [1e38, 1e38, -1e38],
                leave: [0.0; 3],
                mode: Mode::Linear,
            },
        ],
        broken: false,
    };
    for t in [f32::NAN, f32::NEG_INFINITY, f32::INFINITY, -10.0, 0.0, 1.0, 2.0, 1e30] {
        let v = vcurve.eval_or(t, [0.0; 3]);
        assert!(v.iter().all(|c| c.is_finite()), "vcurve.eval_or({t}) = {v:?}");
    }

    let fcurve = FloatCurve {
        keys: vec![
            FloatKey {
                time: 0.0,
                value: 0.5,
                arrive: 0.0,
                leave: 1e38,
                mode: Mode::Curve,
            },
            FloatKey {
                time: 2.0,
                value: 1.5,
                arrive: 1e38,
                leave: 0.0,
                mode: Mode::Linear,
            },
        ],
        broken: false,
    };
    for t in [f32::NAN, f32::NEG_INFINITY, f32::INFINITY, -5.0, 0.0, 1.0, 1e30] {
        let v = fcurve.eval_or(t, 1.0);
        assert!(v.is_finite(), "fcurve.eval_or({t}) = {v}");
    }

    // Slomo, Fade, ColorScale tracks under degenerate times.
    let slomo = SlomoTrack { curve: fcurve.clone() };
    let fade = FadeTrack { curve: fcurve, persist_fade: true };
    let color_scale = ColorScaleTrack { curve: vcurve.clone() };
    for t in [f32::NAN, f32::NEG_INFINITY, f32::INFINITY, -100.0, 1.0, 1e30] {
        let s = slomo.eval_scale(t);
        assert!(s.is_finite() && (SLOMO_MIN_SCALE..=SLOMO_MAX_SCALE).contains(&s));
        let a = fade.eval_alpha(t);
        assert!(a.is_finite() && (0.0..=1.0).contains(&a));
        let c = color_scale.eval_scale(t);
        assert!(c.iter().all(|x| x.is_finite()));
    }

    // Director track under NaN, negative, huge times, and negative/NaN transition times.
    let dir = DirectorTrack {
        cuts: vec![
            DirectorCut {
                time: 0.0,
                transition_time: -2.0,
                target_cam_group: "CamA".to_string(),
            },
            DirectorCut {
                time: 2.0,
                transition_time: f32::NAN,
                target_cam_group: "CamB".to_string(),
            },
        ],
        simulate_camera_cuts_on_clients: false,
    };
    let (grp_nan, tt_nan) = dir.cut_at_time(f32::NAN, "DirGroup");
    assert_eq!(grp_nan, "DirGroup");
    assert_eq!(tt_nan, 0.0);
    let (grp_neg, tt_neg) = dir.cut_at_time(-1.0, "DirGroup");
    assert_eq!(grp_neg, "DirGroup");
    assert_eq!(tt_neg, 0.0);
    let (grp_a, tt_a) = dir.cut_at_time(1.0, "DirGroup");
    assert_eq!(grp_a, "CamA");
    assert_eq!(tt_a, 0.0, "negative transition_time must sanitize to 0.0");
    let (grp_b, tt_b) = dir.cut_at_time(1e30, "DirGroup");
    assert_eq!(grp_b, "CamB");
    assert_eq!(tt_b, 0.0, "NaN transition_time must sanitize to 0.0");

    // MoveTrack (Euler & quaternion slerp) under NaN / negative / huge time.
    for use_quat in [false, true] {
        let mt = MoveTrack {
            position: vcurve.clone(),
            euler: Curve {
                keys: vec![
                    Key {
                        time: 0.0,
                        value: [0.0, 0.0, 0.0],
                        arrive: [0.0; 3],
                        leave: [0.0; 3],
                        mode: Mode::Linear,
                    },
                    Key {
                        time: 2.0,
                        value: [0.0, 0.0, 180.0],
                        arrive: [0.0; 3],
                        leave: [0.0; 3],
                        mode: Mode::Linear,
                    },
                ],
                broken: false,
            },
            frame: MoveFrame::World,
            rot_mode: RotMode::Keyframed,
            disable_movement: false,
            use_quat_interpolation: use_quat,
        };
        for t in [f32::NAN, f32::NEG_INFINITY, f32::INFINITY, -3.0, 1.0, 1e30] {
            let (loc, _rot) = mt.key_pose(t);
            assert!(loc.iter().all(|c| c.is_finite()));
        }
        let inst = mt.init_inst(0.0, [0.0; 3], Rotator::new(0, 0, 0), None).unwrap();
        assert!(inst.eval_pose(f32::NAN, Rotator::new(0, 0, 0), None).is_err());
        assert!(inst.eval_pose(f32::INFINITY, Rotator::new(0, 0, 0), None).is_err());
    }

    // AnimControlTrack under NaN / negative / huge t and negative/NaN start_offset.
    let anim = AnimControlTrack {
        keys: vec![
            AnimControlKey {
                start_time: f32::NAN,
                seq_name: "BadKey".to_string(),
                start_offset: 0.0,
                end_offset: 0.0,
                play_rate: 1.0,
                looping: false,
                reverse: false,
            },
            AnimControlKey {
                start_time: 1.0,
                seq_name: "Idle".to_string(),
                start_offset: -5.0,
                end_offset: 0.0,
                play_rate: 1.0,
                looping: true,
                reverse: false,
            },
        ],
        slot_name: "FullBody".to_string(),
        enable_root_motion: false,
    };
    assert!(anim.eval_at(f32::NAN).is_none());
    assert!(anim.eval_at(0.5).is_none());
    let (seq, t_sec, rate, looping) = anim.eval_at(2.5).expect("valid key at t=2.5");
    assert_eq!(seq, "Idle");
    assert!((t_sec - 1.5).abs() < 1e-5, "negative start_offset must clamp to 0.0");
    assert_eq!(rate, 1.0);
    assert!(looping);
    assert!(anim.eval_at(f32::INFINITY).is_none());

    // Event / Visibility / Toggle / AkEvent tracks must never poison last_update_position on NaN/Inf.
    let mut ev = EventTrackInst::new(
        EventTrack {
            keys: vec![
                EventKey { time: f32::NAN, event_name: "Bad".to_string() },
                EventKey { time: 0.5, event_name: "Half".to_string() },
            ],
            fire_forwards: true,
            fire_backwards: true,
            fire_jumping_forwards: false,
        },
        0.0,
    );
    assert!(ev.eval_step(f32::NAN, 1.0, false, true, false).is_empty());
    assert_eq!(ev.last_update_position, 0.0);
    assert_eq!(ev.eval_step(1.0, 1.0, false, true, false), vec!["Half".to_string()]);

    let mut vis = VisibilityTrackInst::new(VisibilityTrack {
        keys: vec![VisibilityKey {
            time: 0.5,
            action: VisibilityAction::Hide,
            active_condition: VisibilityCondition::Always,
        }],
        fire_forwards: true,
        fire_backwards: true,
        fire_jumping_forwards: false,
    });
    assert!(vis.eval_step(f32::NAN, 1.0, false, true, false, true).is_empty());
    assert_eq!(vis.last_update_position, 0.0);

    let mut tog = ToggleTrackInst::new(
        ToggleTrack {
            keys: vec![ToggleKey { time: 0.5, action: ToggleAction::On }],
            fire_forwards: true,
            fire_backwards: true,
            fire_jumping_forwards: false,
            activate_system_each_update: false,
        },
        0.0,
    );
    assert!(tog.eval_step(f32::INFINITY, 1.0, false, true, false).is_none());
    assert_eq!(tog.last_update_position, 0.0);

    let mut ak = AkEventTrackInst::new(
        AkEventTrack {
            keys: vec![
                AkEventKey { time: f32::NAN, event_name: "Bad".to_string() },
                AkEventKey { time: 0.5, event_name: "Play_Cue".to_string() },
            ],
        },
        0.0,
    );
    assert!(ak.eval_step(f32::NAN, 1.0, false, true, false).is_empty());
    assert_eq!(ak.last_update_position, 0.0);
    assert_eq!(
        ak.eval_step(1.0, 1.0, false, true, false),
        vec![(0.5, "Play_Cue".to_string())]
    );
}

// ---------------------------------------------------------------------------------------------------------------
// 2. MatineeRuntime ParityMode::Reference Invariance & Invalid dt Guards
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn matinee_runtime_reference_invariance_and_invalid_dt_rejection() {
    let mut ref_world = make_empty_world(ParityMode::Reference);
    let obj_cls = ref_world.vm.space.classes.by_path("Core.Object").unwrap();
    let op = ref_world
        .vm
        .space
        .alloc(obj_cls, "SeqAct_Interp_0", None, Origin::Runtime)
        .unwrap();

    let mut rt = MatineeRuntime::default();
    assert!(matches!(
        rt.activate(&mut ref_world.vm, op, MatineeInput::Play),
        Err(VmError::NotYet(NotYet { .. }))
    ));
    assert!(matches!(
        rt.tick(&mut ref_world.vm, 0.016),
        Err(VmError::NotYet(NotYet { .. }))
    ));

    let mut off_world = make_empty_world(ParityMode::Off);
    for bad_dt in [f32::NAN, -0.01, f32::INFINITY, f32::NEG_INFINITY] {
        assert!(rt.tick(&mut off_world.vm, bad_dt).is_err(), "expected Err for dt={bad_dt}");
    }
    assert!(rt.tick(&mut off_world.vm, 0.016).is_ok());

    // Look-at helper rejects degenerate / non-finite vectors and resolves valid cardinal directions.
    assert!(eval_look_at_rotator([0.0, 0.0, 0.0], [0.0, 0.0, 0.0]).is_none());
    assert!(eval_look_at_rotator([f32::NAN, 0.0, 0.0], [100.0, 0.0, 0.0]).is_none());
    assert!(eval_look_at_rotator([0.0, 0.0, 0.0], [f32::INFINITY, 0.0, 0.0]).is_none());
    let rot_x = eval_look_at_rotator([0.0, 0.0, 0.0], [100.0, 0.0, 0.0]).expect("valid +X look-at");
    assert_eq!(rot_x.pitch, 0);
    assert_eq!(rot_x.yaw, 0);
    assert_eq!(rot_x.roll, 0);
}

// ---------------------------------------------------------------------------------------------------------------
// 3. KismetRuntime ParityMode::Reference Invariance & Cycle Protection
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn kismet_runtime_reference_invariance_and_cycle_caps() {
    // ParityMode::Reference refuses installation and tick write-free.
    let mut ref_world = make_empty_world(ParityMode::Reference);
    let matinee_ref = Rc::new(RefCell::new(MatineeRuntime::default()));
    let kismet_ref = Rc::new(RefCell::new(KismetRuntime::new(matinee_ref, None)));
    assert!(matches!(
        install_kismet_runtime(&mut ref_world, Rc::clone(&kismet_ref)),
        Err(VmError::NotYet(NotYet { .. }))
    ));
    assert!(kismet_runtime_of(&ref_world.vm).is_none());
    assert!(matches!(
        kismet_ref.borrow_mut().tick(&mut ref_world.vm, 0.016),
        Err(VmError::NotYet(NotYet { .. }))
    ));

    // ParityMode::Off rejects non-finite/negative dt and bounds cyclic SequenceOp graphs cleanly.
    let mut off_world = make_empty_world(ParityMode::Off);
    let obj_cls = off_world.vm.space.classes.by_path("Core.Object").unwrap();
    let link_struct = define_struct(
        &mut off_world.vm.space,
        "Engine.SeqOpOutputInputLink",
        &[
            ("LinkedOp", PropKind::Object { class: obj_cls }),
            ("InputLinkIdx", PropKind::Int),
        ],
    );
    let out_link_struct = define_struct(
        &mut off_world.vm.space,
        "Engine.SeqOpOutputLink",
        &[
            ("Links", PropKind::Array(Box::new(PropKind::Struct(link_struct)))),
            ("LinkDesc", PropKind::Str),
            ("bDisabled", PropKind::Bool),
            ("ActivateDelay", PropKind::Float),
        ],
    );
    let seq_op_cls = define_class(
        &mut off_world.vm.space,
        "Engine.SequenceOp",
        Some(obj_cls),
        &[(
            "OutputLinks",
            PropKind::Array(Box::new(PropKind::Struct(out_link_struct))),
        )],
    );

    let seq_log_cls = define_class(
        &mut off_world.vm.space,
        "Engine.SeqAct_Log",
        Some(seq_op_cls),
        &[],
    );

    let op_a = off_world
        .vm
        .space
        .alloc(seq_log_cls, "CycleOp_A", None, Origin::Runtime)
        .unwrap();
    let op_b = off_world
        .vm
        .space
        .alloc(seq_log_cls, "CycleOp_B", None, Origin::Runtime)
        .unwrap();

    let make_out_link = |target: ObjRef| {
        let link = Value::Struct(Rc::new(StructValue {
            ty: link_struct,
            fields: vec![Value::Object(Some(target)), Value::Int(0)],
        }));
        Value::array(vec![Value::Struct(Rc::new(StructValue {
            ty: out_link_struct,
            fields: vec![
                Value::array(vec![link]),
                Value::Str("Out".into()),
                Value::Bool(false),
                Value::Float(0.0),
            ],
        }))])
    };
    set_prop(&mut off_world.vm, op_a, "OutputLinks", make_out_link(op_b));
    set_prop(&mut off_world.vm, op_b, "OutputLinks", make_out_link(op_a));

    let matinee_off = Rc::new(RefCell::new(MatineeRuntime::default()));
    let mut rt = KismetRuntime::new(matinee_off, None).with_max_op_pulses_per_tick(4);

    for bad_dt in [f32::NAN, -1.0, f32::INFINITY] {
        assert!(rt.tick(&mut off_world.vm, bad_dt).is_err());
    }

    rt.activate_op(&mut off_world.vm, op_a, 0);
    rt.tick(&mut off_world.vm, 0.016).expect("cyclic graph must terminate cleanly");
    assert!(rt.op_pulse_cap_hits() >= 1, "per-op cycle cap must trigger");
    assert!(
        rt.diagnostics().budget_exceeded_ticks >= 1,
        "budget_exceeded_ticks must record cycle cap"
    );
}

// ---------------------------------------------------------------------------------------------------------------
// 4. MissionBridge Bounded Queues, Reference No-Op & Invalid dt Guards
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn mission_bridge_bounded_queues_reference_noop_and_invalid_dt() {
    // ParityMode::Reference install/lookup are strict no-ops.
    let mut ref_world = make_empty_world(ParityMode::Reference);
    let bridge = Rc::new(RefCell::new(WorldMissionBridge::new()));
    assert!(install_world_mission_bridge(&mut ref_world, Rc::clone(&bridge)).is_ok());
    assert!(world_mission_bridge(&ref_world.vm).is_none());

    // ParityMode::Off install/lookup succeed and invalid dt is rejected cleanly.
    let mut off_world = make_empty_world(ParityMode::Off);
    assert!(install_world_mission_bridge(&mut off_world, Rc::clone(&bridge)).is_ok());
    assert!(world_mission_bridge(&off_world.vm).is_some());
    for bad_dt in [f32::NAN, -0.5, f32::INFINITY, f32::NEG_INFINITY] {
        assert!(bridge.borrow_mut().tick(&mut off_world.vm, bad_dt).is_err());
    }
    assert!(bridge.borrow_mut().tick(&mut off_world.vm, 0.016).is_ok());

    // MissionDiscoveryReport bounds detailed skip samples while keeping exact per-reason counts.
    let mut report = MissionDiscoveryReport::default();
    for i in 0..(MAX_SKIPPED_SAMPLES + 25) {
        report.record_skip(
            MissionBridgeSkipReason::RegistryCapReached,
            format!("Synth.M_{i}"),
            "cap reached".to_string(),
        );
    }
    assert_eq!(report.skipped.len(), MAX_SKIPPED_SAMPLES);
    assert_eq!(report.total_skipped(), MAX_SKIPPED_SAMPLES + 25);
    assert_eq!(
        report.skipped_count(MissionBridgeSkipReason::RegistryCapReached),
        MAX_SKIPPED_SAMPLES + 25
    );
    assert_eq!(report.skipped_samples_omitted(), 25);

    // Registering discovered assets with invalid/missing packages never panics and classifies reasons.
    let discovered = vec![
        DiscoveredMissionAsset::new("", "M_Invalid", ".M_Invalid", 1, false),
        DiscoveredMissionAsset::new("MissingPkg", "M_Missing", "MissingPkg.M_Missing", 2, false),
    ];
    let disc_report = bridge
        .borrow_mut()
        .register_discovered_assets(&mut off_world.vm, &discovered);
    assert_eq!(disc_report.registered, 0);
    assert_eq!(disc_report.total_skipped(), 2);
    assert_eq!(
        disc_report.skipped_count(MissionBridgeSkipReason::InvalidPackageName),
        1
    );
}

// ---------------------------------------------------------------------------------------------------------------
// 5. PhysicsCollision Degenerate Inputs, Huge Delta Clamping & Step-Up Safety
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn physics_collision_degenerate_capsule_huge_delta_and_step_up_safety() {
    // Synthetic flat floor at z = 0 plus a 24uu step starting at x = 200.
    let floor = aabb_brush([-1000.0, -1000.0, -100.0], [1000.0, 1000.0, 0.0], 1);
    let step = aabb_brush([200.0, -500.0, 0.0], [600.0, 500.0, 24.0], 2);
    let world = CollisionWorld::new(vec![floor, step]);
    let provider = LevelCollisionProvider::from_collision_world(world);

    // Degenerate capsule sizes, non-finite starts/deltas, and huge deltas never panic or emit NaN.
    for &(r, hh) in &[
        (0.0, 80.0),
        (-5.0, 80.0),
        (MIN_CAPSULE_EXTENT_UU * 0.1, 80.0),
        (MAX_CAPSULE_EXTENT_UU * 2.0, 80.0),
        (f32::NAN, 80.0),
        (42.0, f32::INFINITY),
    ] {
        let h = provider.sweep_capsule([0.0, 0.0, 100.0], [50.0, 0.0, 0.0], r, hh);
        assert!(!h.hit && h.end.iter().all(|c| c.is_finite()));
        assert!(provider.find_floor([0.0, 0.0, 100.0], r, hh, 200.0).is_none());
        assert!(!provider.encroaches_world([0.0, 0.0, 100.0], r, hh));
    }

    for bad_start in [
        [f32::NAN, 0.0, 100.0],
        [0.0, f32::INFINITY, 100.0],
        [0.0, 0.0, f32::NEG_INFINITY],
    ] {
        let h = provider.sweep_capsule(bad_start, [10.0, 0.0, 0.0], 42.0, 80.0);
        assert!(h.end.iter().all(|c| c.is_finite()));
        assert!(provider.find_floor(bad_start, 42.0, 80.0, 200.0).is_none());
        assert!(!provider.encroaches_world(bad_start, 42.0, 80.0));
    }

    // Huge delta in both sweep_capsule and sweep_step_up clamps cleanly without NaN/Inf.
    let huge_sweep = provider.sweep_capsule([0.0, 0.0, 82.0], [1e38, 0.0, 0.0], 42.0, 80.0);
    assert!(huge_sweep.end.iter().all(|c| c.is_finite()));
    assert!(huge_sweep.normal.iter().all(|c| c.is_finite()));
    assert!(huge_sweep.fraction.is_finite() && (0.0..=1.0).contains(&huge_sweep.fraction));

    let huge_step = provider.sweep_step_up([0.0, 0.0, 82.0], [1e38, 0.0, 0.0], 42.0, 80.0, 32.0);
    assert!(huge_step.end.iter().all(|c| c.is_finite()));
    assert!(huge_step.normal.iter().all(|c| c.is_finite()));

    // Normal valid floor probe and stair step-up work cleanly.
    let floor_hit = provider
        .find_floor([0.0, 0.0, 120.0], 42.0, 80.0, 200.0)
        .expect("floor below origin");
    assert!(floor_hit.walkable);
    assert!(floor_hit.floor_z.abs() < 1.0, "floor_z={}", floor_hit.floor_z);

    let (snapped, ok) = sanitize_surface_normal([1.0, 0.0, 1e-6]);
    assert!(ok);
    assert_eq!(snapped[2], 0.0, "near-vertical riser Z dust snaps to 0.0");
}

// ---------------------------------------------------------------------------------------------------------------
// 6. StoryKismet Bounded Extraction, Cycle Detection & 4-Map Stand-In Summary
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn story_kismet_bounded_extraction_cycle_detection_and_stand_in_4map_summary() {
    // 6a. Synthetic package extraction produces valid bounded graph.
    let mut b = PackageBuilder::new_empty();
    let engine = b.add_import("Core", "Package", 0, "Engine");
    let seq_loaded_cls = b.add_import("Core", "Class", engine, "SeqEvent_LevelLoaded");
    let delay_cls = b.add_import("Core", "Class", engine, "SeqAct_Delay");
    let mut loaded_payload = ints(&[0]);
    loaded_payload.extend(b.none());
    let mut delay_payload = ints(&[0]);
    delay_payload.extend(b.none());
    b.add_export_with(Export::new(seq_loaded_cls, "SeqEvent_LevelLoaded_0", loaded_payload));
    b.add_export_with(Export::new(delay_cls, "SeqAct_Delay_0", delay_payload));
    let raw = b.build();
    let pkg = Package::from_bytes(
        PathBuf::from("SynthKismet_P.upk"),
        "SynthKismet_P".to_string(),
        &raw,
    )
    .expect("synthetic package parses");

    let extracted = extract_map_kismet_graph(&pkg);
    assert_eq!(extracted.map_stem, "SynthKismet_P");
    assert_eq!(extracted.nodes.len(), 2);
    assert!(!extracted.truncated);
    assert_eq!(extracted.level_loaded_count(), 1);
    let ext_sum = extracted.summary();
    assert_eq!(ext_sum.node_count, 2);
    assert_eq!(ext_sum.level_loaded_count, 1);
    assert_eq!(ext_sum.delay_count, 1);
    assert_eq!(ext_sum.self_loop_count, 0);
    assert_eq!(ext_sum.cycle_back_edge_count, 0);

    // 6b. Cyclic graph summary (iterative DFS) + bounded StoryKismetRunner execution.
    let mut cyclic = MapKismetGraph::default();
    cyclic.map_stem = "CyclicSynth_P".to_string();
    cyclic.nodes = vec![
        KismetNode::new(1, "Start", "Engine.SeqEvent_LevelLoaded", KismetNodeKind::LevelLoaded)
            .with_outputs(vec![KismetOutputEdge::to(2)]),
        KismetNode::new(
            2,
            "NodeA",
            "Engine.SeqAct_PassThrough",
            KismetNodeKind::EmitCommand(StoryKismetCommand::SetFlag {
                flag: "cycle_flag".to_string(),
                value: true,
            }),
        )
        .with_outputs(vec![KismetOutputEdge::to(3), KismetOutputEdge::to(2)]),
        KismetNode::new(3, "NodeB", "Engine.SeqAct_PassThrough", KismetNodeKind::PassThrough)
            .with_outputs(vec![KismetOutputEdge::to(2)]),
    ];
    let cyc_sum = cyclic.summary();
    assert_eq!(cyc_sum.self_loop_count, 1, "NodeA -> NodeA self-loop");
    assert!(
        cyc_sum.cycle_back_edge_count >= 2,
        "must detect both self-loop and NodeB -> NodeA back-edge"
    );

    let mut runner = StoryKismetRunner::new(cyclic);
    let _cmds = runner.step(f32::NAN, [f32::NAN, 0.0, 0.0], &[StoryKismetSignal::PulseNode {
        node_id: 2,
        input_idx: 0,
    }]);
    assert!(runner.step_budget_exceeded_count() >= 1);
    assert!(runner.total_steps_executed() <= MAX_KISMET_STEPS_PER_TICK as u64);
    assert!(runner.non_finite_timers_sanitized_count() >= 1);

    // 6c. Deep 2000-node chain exercises iterative DFS without stack overflow.
    let mut deep_nodes = Vec::with_capacity(2000);
    for i in 1..=2000u32 {
        let mut n = KismetNode::new(i, format!("N_{i}"), "Engine.Sequence", KismetNodeKind::PassThrough);
        if i < 2000 {
            n.outputs.push(KismetOutputEdge::to(i + 1));
        } else {
            n.outputs.push(KismetOutputEdge::to(1));
        }
        deep_nodes.push(n);
    }
    let mut deep_graph = MapKismetGraph::default();
    deep_graph.map_stem = "DeepChain_P".to_string();
    deep_graph.nodes = deep_nodes;
    let deep_sum = deep_graph.summary();
    assert_eq!(deep_sum.node_count, 2000);
    assert_eq!(deep_sum.edge_count, 2000);
    assert_eq!(deep_sum.cycle_back_edge_count, 1);

    // 6d. 4-map First-Hour stand-in summary & missing-dir audit.
    let stand_in_audit = summarize_stand_in_first_hour_kismet_graphs();
    assert!(stand_in_audit.missing_maps.is_empty());
    assert_eq!(stand_in_audit.maps.len(), FIRST_HOUR_MAPS.len());
    let sum_nodes: usize = stand_in_audit.maps.iter().map(|m| m.node_count).sum();
    assert_eq!(stand_in_audit.total_nodes, sum_nodes);
    for m in &stand_in_audit.maps {
        assert!(m.node_count > 0, "{} must have nodes", m.map_stem);
        assert!(m.level_loaded_count >= 1, "{} must have LevelLoaded", m.map_stem);
        assert!(m.is_stand_in);
    }

    let missing_audit = audit_first_hour_kismet_graphs(Path::new("__nonexistent_wave36_cooked_dir__"));
    assert!(missing_audit.maps.is_empty());
    assert_eq!(missing_audit.missing_maps.len(), 4);
}

// ---------------------------------------------------------------------------------------------------------------
// 7. Real-Install 4-Map StoryKismet Extraction Audit (Glacial_P, SouthernShelf_P, Ice_P, Sanctuary_P)
// ---------------------------------------------------------------------------------------------------------------

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_4map_story_kismet_extraction_audit() {
    let cooked = discover_cooked_dir().expect(
        "BL2 install not found; set OW_BL2_ROOT / OW_GAME_DIR or install under Steam default path",
    );
    let audit = audit_first_hour_kismet_graphs(&cooked);
    assert!(
        audit.missing_maps.is_empty(),
        "expected all 4 First-Hour maps in {}: missing {:?}",
        cooked.display(),
        audit.missing_maps
    );
    assert_eq!(audit.maps.len(), 4);

    for summary in &audit.maps {
        assert!(
            summary.node_count <= MAX_KISMET_NODES,
            "{} exceeded MAX_KISMET_NODES",
            summary.map_stem
        );
        assert!(
            summary.edge_count <= MAX_KISMET_EDGES.saturating_mul(64),
            "{} edge count unexpectedly large",
            summary.map_stem
        );
        assert!(
            summary.trigger_count <= MAX_TRIGGER_VOLUMES,
            "{} exceeded MAX_TRIGGER_VOLUMES",
            summary.map_stem
        );
        assert!(
            summary.matinee_track_count <= MAX_MATINEE_TRACKS,
            "{} exceeded MAX_MATINEE_TRACKS",
            summary.map_stem
        );
        // Keep MAX_EDGES_PER_NODE referenced so the bound stays verified alongside extraction.
        assert!(MAX_EDGES_PER_NODE > 0);
        assert!(summary.node_count > 0, "{} extracted 0 Kismet nodes", summary.map_stem);
        eprintln!(
            "[wave36-audit] {}: nodes={}, edges={}, triggers={}, matinee={}, level_loaded={}, \
             remote_events={}, gates={}, delays={}, self_loops={}, cycle_back_edges={}, truncated={}",
            summary.map_stem,
            summary.node_count,
            summary.edge_count,
            summary.trigger_count,
            summary.matinee_track_count,
            summary.level_loaded_count,
            summary.remote_event_count,
            summary.gate_count,
            summary.delay_count,
            summary.self_loop_count,
            summary.cycle_back_edge_count,
            summary.truncated,
        );
    }
}
