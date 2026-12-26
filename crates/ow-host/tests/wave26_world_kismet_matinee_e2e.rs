//! Wave 26 #1 E2E Verification: `ow-host/src/world/**` Matinee edge-case hardening, Kismet runtime
//! cycle/burst cap & clean reset, 3D stair/ramp capsule sweep polish, mission-bridge bounded overflow
//! drop counters, and an optional 4-map real-install (`Glacial_P`, `SouthernShelf_P`, `Ice_P`,
//! `Sanctuary_P`) Kismet/Matinee load & tick sanity check.
//!
//! AI-assisted (Antigravity / remote zuhuPC worker).
//! - All synthetic tests use invented packages, geometry, and classes only (`AGENTS.md` Rule 9).
//! - The optional 4-map test is `#[ignore = "requires local BL2 install"]` and reads the player's local
//!   installed `.upk` files read-only without embedding any game payload (`AGENTS.md` Rule 1).
//! - All new host edge-case guards remain `UNVERIFIED` against `Borderlands2.exe` (`AGENTS.md` Rule 7).

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_assets::movement::collide::{Brush, CollisionWorld};
use ow_attr::AttributeSystem;
use ow_core::units::Rotator;
use ow_core::{PackageName, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_mission::kismet::KismetCameraFadeState;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::prefix::PropertyPrefix;
use ow_object::value::Value;
use ow_package::package::Package;
use ow_package::testkit::PackageBuilder;
use ow_package::testkit::reflect::{Declarations, PropSpec};
use ow_vm::api::{NativePack, Vm};
use ow_world::world::physics::WorldCollisionProvider;

use ow_host::world::kismet_runtime::{
    KismetRuntime, MAX_PENDING_INPUTS_PER_OP, kismet_runtime_of, reset_kismet_runtime_state,
    take_frame_outputs as take_kismet_frame_outputs,
};
use ow_host::world::matinee::track::{
    VisibilityAction, VisibilityCondition, VisibilityKey, VisibilityTrack, VisibilityTrackInst,
};
use ow_host::world::matinee::{
    Input as MatineeInput, MAX_MATINEE_VISIBILITY_OVERRIDES, MatineeRuntime, MatineeSkipReason,
    Start as MatineeStart,
};
use ow_host::world::mission_bridge::{
    MAX_BEHAVIOR_EFFECTS, MAX_BRIDGE_EVENTS, WorldMissionBridge,
};
use ow_host::world::physics_collision::{
    LevelCollisionProvider, MAX_CAPSULE_EXTENT_UU, MIN_CAPSULE_EXTENT_UU, sanitize_surface_normal,
};
use ow_host::world::build_installed;

static NEXT_TMP: AtomicU32 = AtomicU32::new(1);

// =================================================================================================
// Shared Synthetic Schema & Helpers (strictly invented classes/objects, zero game payloads)
// =================================================================================================

struct SynthSchema {
    vec_ty: StructId,
    rot_ty: StructId,
    vpt_ty: StructId,
    vcv_ty: StructId,
    var_link_ty: StructId,
    out_link_ty: StructId,
    out_input_ty: StructId,
    in_link_ty: StructId,
    vis_key_ty: StructId,
    ev_key_ty: StructId,
    seq_cls: ClassId,
    actor_cls: ClassId,
    interp_cls: ClassId,
    data_cls: ClassId,
    group_cls: ClassId,
    move_cls: ClassId,
    vis_cls: ClassId,
    ev_track_cls: ClassId,
    var_obj_cls: ClassId,
    var_bool_cls: ClassId,
    remote_ev_cls: ClassId,
    set_bool_cls: ClassId,
    delay_cls: ClassId,
    gate_cls: ClassId,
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
    parent: Option<ClassId>,
    fields: &[(&str, PropKind)],
) -> ClassId {
    let decls = fields
        .iter()
        .map(|(n, k)| PropertyDecl::new(space.names.intern(n), k.clone()))
        .collect();
    space.classes.define(path, parent, decls).unwrap()
}

fn make_synth_vm(parity: ParityMode) -> (Vm, SynthSchema) {
    let mut space = ObjectSpace::new();
    let mode_enum = space
        .classes
        .define_enum(
            "Core.Object.EInterpCurveMode",
            [
                "CIM_Linear",
                "CIM_CurveAuto",
                "CIM_Constant",
                "CIM_CurveUser",
                "CIM_CurveBreak",
                "CIM_CurveAutoClamped",
            ]
            .into_iter()
            .map(|s| space.names.intern(s))
            .collect(),
        )
        .unwrap();
    let move_frame_enum = space
        .classes
        .define_enum(
            "Engine.InterpTrackMove.EInterpTrackMoveFrame",
            ["IMF_World", "IMF_RelativeToInitial"]
                .into_iter()
                .map(|s| space.names.intern(s))
                .collect(),
        )
        .unwrap();
    let rot_mode_enum = space
        .classes
        .define_enum(
            "Engine.InterpTrackMove.EInterpTrackMoveRotMode",
            ["IMR_Keyframed", "IMR_LookAtGroup", "IMR_Ignore"]
                .into_iter()
                .map(|s| space.names.intern(s))
                .collect(),
        )
        .unwrap();
    let vis_act_enum = space
        .classes
        .define_enum(
            "Engine.InterpTrackVisibility.EVisibilityTrackAction",
            ["EVTA_Hide", "EVTA_Show", "EVTA_Toggle"]
                .into_iter()
                .map(|s| space.names.intern(s))
                .collect(),
        )
        .unwrap();
    let vis_cond_enum = space
        .classes
        .define_enum(
            "Engine.InterpTrackVisibility.EVisibilityTrackCondition",
            ["EVTC_Always", "EVTC_GoreEnabled", "EVTC_GoreDisabled"]
                .into_iter()
                .map(|s| space.names.intern(s))
                .collect(),
        )
        .unwrap();

    let obj_cls = define_class(&mut space, "Core.Object", None, &[]);
    let any_obj = PropKind::Object { class: obj_cls };

    let vec_ty = define_struct(
        &mut space,
        "Core.Object.Vector",
        &[
            ("X", PropKind::Float),
            ("Y", PropKind::Float),
            ("Z", PropKind::Float),
        ],
    );
    let rot_ty = define_struct(
        &mut space,
        "Core.Object.Rotator",
        &[
            ("Pitch", PropKind::Int),
            ("Yaw", PropKind::Int),
            ("Roll", PropKind::Int),
        ],
    );
    let vpt_ty = define_struct(
        &mut space,
        "Core.Object.InterpCurvePointVector",
        &[
            ("InVal", PropKind::Float),
            ("OutVal", PropKind::Struct(vec_ty)),
            ("ArriveTangent", PropKind::Struct(vec_ty)),
            ("LeaveTangent", PropKind::Struct(vec_ty)),
            ("InterpMode", PropKind::Byte { enum_: Some(mode_enum) }),
        ],
    );
    let vcv_ty = define_struct(
        &mut space,
        "Core.Object.InterpCurveVector",
        &[("Points", PropKind::Array(Box::new(PropKind::Struct(vpt_ty))))],
    );
    let var_link_ty = define_struct(
        &mut space,
        "Engine.SequenceOp.SeqVarLink",
        &[
            ("LinkDesc", PropKind::Str),
            ("LinkedVariables", PropKind::Array(Box::new(any_obj.clone()))),
        ],
    );
    let out_input_ty = define_struct(
        &mut space,
        "Engine.SequenceOp.SeqOpOutputInputLink",
        &[
            ("LinkedOp", any_obj.clone()),
            ("InputLinkIdx", PropKind::Int),
        ],
    );
    let out_link_ty = define_struct(
        &mut space,
        "Engine.SequenceOp.SeqOpOutputLink",
        &[
            ("Links", PropKind::Array(Box::new(PropKind::Struct(out_input_ty)))),
            ("LinkDesc", PropKind::Str),
            ("bDisabled", PropKind::Bool),
            ("ActivateDelay", PropKind::Float),
        ],
    );
    let in_link_ty = define_struct(
        &mut space,
        "Engine.SequenceOp.SeqOpInputLink",
        &[
            ("LinkDesc", PropKind::Str),
            ("bDisabled", PropKind::Bool),
            ("ActivateDelay", PropKind::Float),
        ],
    );
    let vis_key_ty = define_struct(
        &mut space,
        "Engine.InterpTrackVisibility.VisibilityTrackKey",
        &[
            ("Time", PropKind::Float),
            ("Action", PropKind::Byte { enum_: Some(vis_act_enum) }),
            ("ActiveCondition", PropKind::Byte { enum_: Some(vis_cond_enum) }),
        ],
    );
    let ev_key_ty = define_struct(
        &mut space,
        "Engine.InterpTrackEvent.EventTrackKey",
        &[("Time", PropKind::Float), ("EventName", PropKind::Name)],
    );

    let actor_cls = define_class(
        &mut space,
        "Engine.Actor",
        Some(obj_cls),
        &[
            ("Location", PropKind::Struct(vec_ty)),
            ("Rotation", PropKind::Struct(rot_ty)),
            ("bHidden", PropKind::Bool),
            ("bNetDirty", PropKind::Bool),
        ],
    );
    let seq_obj_cls = define_class(
        &mut space,
        "Engine.SequenceObject",
        Some(obj_cls),
        &[("ObjName", PropKind::Str)],
    );
    let seq_op_cls = define_class(
        &mut space,
        "Engine.SequenceOp",
        Some(seq_obj_cls),
        &[
            ("InputLinks", PropKind::Array(Box::new(PropKind::Struct(in_link_ty)))),
            ("OutputLinks", PropKind::Array(Box::new(PropKind::Struct(out_link_ty)))),
            ("VariableLinks", PropKind::Array(Box::new(PropKind::Struct(var_link_ty)))),
        ],
    );
    let seq_cls = define_class(
        &mut space,
        "Engine.Sequence",
        Some(seq_op_cls),
        &[("SequenceObjects", PropKind::Array(Box::new(any_obj.clone())))],
    );
    let interp_cls = define_class(
        &mut space,
        "Engine.SeqAct_Interp",
        Some(seq_op_cls),
        &[
            ("Position", PropKind::Float),
            ("PlayRate", PropKind::Float),
            ("ForceStartPosition", PropKind::Float),
            ("bIsPlaying", PropKind::Bool),
            ("bPaused", PropKind::Bool),
            ("bReversePlayback", PropKind::Bool),
            ("bLooping", PropKind::Bool),
            ("bRewindOnPlay", PropKind::Bool),
            ("bClientSideOnly", PropKind::Bool),
        ],
    );
    let data_cls = define_class(
        &mut space,
        "Engine.InterpData",
        Some(seq_obj_cls),
        &[
            ("InterpLength", PropKind::Float),
            ("InterpGroups", PropKind::Array(Box::new(any_obj.clone()))),
        ],
    );
    let group_cls = define_class(
        &mut space,
        "Engine.InterpGroup",
        Some(obj_cls),
        &[
            ("GroupName", PropKind::Name),
            ("InterpTracks", PropKind::Array(Box::new(any_obj.clone()))),
        ],
    );
    let move_cls = define_class(
        &mut space,
        "Engine.InterpTrackMove",
        Some(obj_cls),
        &[
            ("PosTrack", PropKind::Struct(vcv_ty)),
            ("EulerTrack", PropKind::Struct(vcv_ty)),
            ("MoveFrame", PropKind::Byte { enum_: Some(move_frame_enum) }),
            ("RotMode", PropKind::Byte { enum_: Some(rot_mode_enum) }),
        ],
    );
    let vis_cls = define_class(
        &mut space,
        "Engine.InterpTrackVisibility",
        Some(obj_cls),
        &[
            ("VisibilityTrack", PropKind::Array(Box::new(PropKind::Struct(vis_key_ty)))),
            ("bFireEventsWhenForwards", PropKind::Bool),
            ("bFireEventsWhenBackwards", PropKind::Bool),
            ("bFireEventsWhenJumpingForwards", PropKind::Bool),
        ],
    );
    let ev_track_cls = define_class(
        &mut space,
        "Engine.InterpTrackEvent",
        Some(obj_cls),
        &[
            ("EventTrack", PropKind::Array(Box::new(PropKind::Struct(ev_key_ty)))),
            ("bFireEventsWhenForwards", PropKind::Bool),
            ("bFireEventsWhenBackwards", PropKind::Bool),
            ("bFireEventsWhenJumpingForwards", PropKind::Bool),
        ],
    );
    let var_obj_cls = define_class(
        &mut space,
        "Engine.SeqVar_Object",
        Some(seq_obj_cls),
        &[("VarName", PropKind::Name), ("ObjValue", any_obj.clone())],
    );
    let var_bool_cls = define_class(
        &mut space,
        "Engine.SeqVar_Bool",
        Some(seq_obj_cls),
        &[("VarName", PropKind::Name), ("bValue", PropKind::Int)],
    );
    let seq_ev_cls = define_class(
        &mut space,
        "Engine.SequenceEvent",
        Some(seq_op_cls),
        &[
            ("bEnabled", PropKind::Bool),
            ("MaxTriggerCount", PropKind::Int),
            ("TriggerCount", PropKind::Int),
            ("ReTriggerDelay", PropKind::Float),
        ],
    );
    let remote_ev_cls = define_class(
        &mut space,
        "Engine.SeqEvent_RemoteEvent",
        Some(seq_ev_cls),
        &[("EventName", PropKind::Name)],
    );
    let set_bool_cls = define_class(
        &mut space,
        "Engine.SeqAct_SetBool",
        Some(seq_op_cls),
        &[("DefaultValue", PropKind::Bool)],
    );
    let delay_cls = define_class(
        &mut space,
        "Engine.SeqAct_Delay",
        Some(seq_op_cls),
        &[("Duration", PropKind::Float)],
    );
    let gate_cls = define_class(
        &mut space,
        "Engine.SeqAct_Gate",
        Some(seq_op_cls),
        &[
            ("bOpen", PropKind::Bool),
            ("AutoCloseCount", PropKind::Int),
        ],
    );

    let sys = Rc::new(AttributeSystem::standard().unwrap());
    let vm = Vm::new(space, DefStore::new_empty(), sys, parity);
    let schema = SynthSchema {
        vec_ty,
        rot_ty,
        vpt_ty,
        vcv_ty,
        var_link_ty,
        out_link_ty,
        out_input_ty,
        in_link_ty,
        vis_key_ty,
        ev_key_ty,
        seq_cls,
        actor_cls,
        interp_cls,
        data_cls,
        group_cls,
        move_cls,
        vis_cls,
        ev_track_cls,
        var_obj_cls,
        var_bool_cls,
        remote_ev_cls,
        set_bool_cls,
        delay_cls,
        gate_cls,
    };
    (vm, schema)
}

fn set_prop(vm: &mut Vm, o: ObjRef, name: &str, v: Value) {
    let cls = vm.space.heap.get(o).unwrap().class;
    let p = vm.space.prop(cls, name).unwrap();
    vm.space.write(o, PropAddr::scalar(p), v).unwrap();
}

fn read_bool_prop(vm: &Vm, o: ObjRef, name: &str) -> bool {
    let cls = vm.space.heap.get(o).unwrap().class;
    let p = vm.space.prop(cls, name).unwrap();
    match vm.space.read(o, PropAddr::scalar(p)).unwrap() {
        Value::Bool(b) => *b,
        Value::Int(i) => *i != 0,
        other => panic!("expected bool/int for {name}, got {other:?}"),
    }
}

fn read_loc_x(vm: &Vm, actor: ObjRef) -> f32 {
    let cls = vm.space.heap.get(actor).unwrap().class;
    let p = vm.space.prop(cls, "Location").unwrap();
    let v = vm.space.read(actor, PropAddr::scalar(p)).unwrap();
    let s = v.as_struct().unwrap();
    match s.fields[0] {
        Value::Float(x) => x,
        _ => panic!("Location.X is not float"),
    }
}

fn mk_vec(s: &SynthSchema, xyz: [f32; 3]) -> Value {
    Value::structure(
        s.vec_ty,
        vec![Value::Float(xyz[0]), Value::Float(xyz[1]), Value::Float(xyz[2])],
    )
}

fn mk_rot(s: &SynthSchema, r: Rotator) -> Value {
    Value::structure(
        s.rot_ty,
        vec![Value::Int(r.pitch), Value::Int(r.yaw), Value::Int(r.roll)],
    )
}

fn mk_vcurve(s: &SynthSchema, keys: &[(f32, [f32; 3], u8)]) -> Value {
    let pts = keys
        .iter()
        .map(|&(t, v, mode)| {
            Value::structure(
                s.vpt_ty,
                vec![
                    Value::Float(t),
                    mk_vec(s, v),
                    mk_vec(s, [0.0; 3]),
                    mk_vec(s, [0.0; 3]),
                    Value::Byte(mode),
                ],
            )
        })
        .collect();
    Value::structure(s.vcv_ty, vec![Value::array(pts)])
}

fn mk_var_link(s: &SynthSchema, desc: &str, vars: Vec<ObjRef>) -> Value {
    Value::structure(
        s.var_link_ty,
        vec![
            Value::Str(desc.into()),
            Value::array(vars.into_iter().map(|r| Value::Object(Some(r))).collect()),
        ],
    )
}

fn mk_out_link(s: &SynthSchema, desc: &str, targets: &[(ObjRef, i32)], delay: f32) -> Value {
    let links = targets
        .iter()
        .map(|&(op, idx)| {
            Value::structure(
                s.out_input_ty,
                vec![Value::Object(Some(op)), Value::Int(idx)],
            )
        })
        .collect();
    Value::structure(
        s.out_link_ty,
        vec![
            Value::array(links),
            Value::Str(desc.into()),
            Value::Bool(false),
            Value::Float(delay),
        ],
    )
}

fn mk_in_link(s: &SynthSchema, desc: &str) -> Value {
    Value::structure(
        s.in_link_ty,
        vec![
            Value::Str(desc.into()),
            Value::Bool(false),
            Value::Float(0.0),
        ],
    )
}

fn make_box_brush(lo: [f64; 3], hi: [f64; 3], source: u32) -> Brush {
    let mut points = Vec::with_capacity(8);
    for i in 0..8 {
        points.push([
            if i & 4 == 0 { lo[0] } else { hi[0] },
            if i & 2 == 0 { lo[1] } else { hi[1] },
            if i & 1 == 0 { lo[2] } else { hi[2] },
        ]);
    }
    Brush::from_hull(&points, &[], source).expect("synthetic box brush")
}

fn make_wedge_ramp_brush(
    x0: f64,
    x1: f64,
    y0: f64,
    y1: f64,
    z_base: f64,
    z_top: f64,
    source: u32,
) -> Brush {
    // Wedge rising from (x0, z_base) to (x1, z_top).
    let points = vec![
        [x0, y0, z_base],
        [x0, y1, z_base],
        [x1, y0, z_base],
        [x1, y1, z_base],
        [x1, y0, z_top],
        [x1, y1, z_top],
    ];
    Brush::from_hull(&points, &[], source).expect("synthetic wedge ramp brush")
}

// =================================================================================================
// 1. Matinee Edge-Case Hardening Tests (`UNVERIFIED` host guards)
// =================================================================================================

#[test]
fn matinee_zero_length_track_completes_forward_and_reverses_without_spurious_wrap() {
    let (mut vm, s) = make_synth_vm(ParityMode::Off);
    let actor = vm.space.alloc(s.actor_cls, "SynthZeroActor", None, Origin::Runtime).unwrap();
    set_prop(&mut vm, actor, "Location", mk_vec(&s, [0.0; 3]));
    set_prop(&mut vm, actor, "Rotation", mk_rot(&s, Rotator::default()));
    set_prop(&mut vm, actor, "bHidden", Value::Bool(false));

    let vis_t = vm.space.alloc(s.vis_cls, "VisZero", None, Origin::Runtime).unwrap();
    let vkey = Value::structure(
        s.vis_key_ty,
        vec![Value::Float(0.0), Value::Byte(0), Value::Byte(0)], // EVTA_Hide at t=0.0
    );
    set_prop(&mut vm, vis_t, "VisibilityTrack", Value::array(vec![vkey]));
    set_prop(&mut vm, vis_t, "bFireEventsWhenForwards", Value::Bool(true));
    set_prop(&mut vm, vis_t, "bFireEventsWhenBackwards", Value::Bool(true));

    let ev_t = vm.space.alloc(s.ev_track_cls, "EvZero", None, Origin::Runtime).unwrap();
    let ev_name = vm.space.names.intern("ZeroPulse");
    let ekey = Value::structure(s.ev_key_ty, vec![Value::Float(0.0), Value::Name(ev_name)]);
    set_prop(&mut vm, ev_t, "EventTrack", Value::array(vec![ekey]));
    set_prop(&mut vm, ev_t, "bFireEventsWhenForwards", Value::Bool(true));
    set_prop(&mut vm, ev_t, "bFireEventsWhenBackwards", Value::Bool(true));

    let grp = vm.space.alloc(s.group_cls, "ZeroGroup", None, Origin::Runtime).unwrap();
    let gname = vm.space.names.intern("ZeroGroup");
    set_prop(&mut vm, grp, "GroupName", Value::Name(gname));
    set_prop(
        &mut vm,
        grp,
        "InterpTracks",
        Value::array(vec![Value::Object(Some(vis_t)), Value::Object(Some(ev_t))]),
    );

    let data = vm.space.alloc(s.data_cls, "ZeroData", None, Origin::Runtime).unwrap();
    set_prop(&mut vm, data, "InterpLength", Value::Float(0.0));
    set_prop(&mut vm, data, "InterpGroups", Value::array(vec![Value::Object(Some(grp))]));

    let var_a = vm.space.alloc(s.var_obj_cls, "VarZeroActor", None, Origin::Runtime).unwrap();
    set_prop(&mut vm, var_a, "ObjValue", Value::Object(Some(actor)));

    let op = vm.space.alloc(s.interp_cls, "InterpZero", None, Origin::Runtime).unwrap();
    set_prop(&mut vm, op, "PlayRate", Value::Float(1.0));
    set_prop(
        &mut vm,
        op,
        "VariableLinks",
        Value::array(vec![
            mk_var_link(&s, "Data", vec![data]),
            mk_var_link(&s, "ZeroGroup", vec![var_a]),
        ]),
    );
    set_prop(
        &mut vm,
        op,
        "OutputLinks",
        Value::array(vec![
            mk_out_link(&s, "Completed", &[], 0.0),
            mk_out_link(&s, "Reversed", &[], 0.0),
            mk_out_link(&s, "ZeroPulse", &[], 0.0),
        ]),
    );

    let mut rt = MatineeRuntime::default();
    rt.register_op(op, MatineeStart::Outside(vec![]), 0);

    // 1. Forward non-looping zero-length track: must complete and fire "Completed", NOT "Reversed".
    rt.activate(&mut vm, op, MatineeInput::Play).unwrap();
    rt.tick(&mut vm, 0.016).unwrap();
    assert!(read_bool_prop(&vm, actor, "bHidden"), "EVTA_Hide at t=0.0 must hide actor");
    assert_eq!(rt.op_state(op).unwrap().position, 0.0);
    assert!(!rt.op_state(op).unwrap().playing, "non-looping zero-length track must stop after first tick");
    rt.tick(&mut vm, 0.016).unwrap(); // Deactivates and fires Completed
    let fired_fwd = rt.drain_fired_outputs();
    assert!(
        fired_fwd.iter().any(|(o, desc)| *o == op && desc == "Completed"),
        "zero-length forward Matinee must fire Completed, got {fired_fwd:?}"
    );
    assert!(
        !fired_fwd.iter().any(|(_, desc)| desc == "Reversed"),
        "zero-length forward Matinee must NOT mis-fire Reversed, got {fired_fwd:?}"
    );

    // 2. Reverse non-looping zero-length track: must fire "Reversed" cleanly.
    rt.activate(&mut vm, op, MatineeInput::Reverse).unwrap();
    rt.tick(&mut vm, 0.016).unwrap();
    rt.tick(&mut vm, 0.016).unwrap();
    let fired_rev = rt.drain_fired_outputs();
    assert!(
        fired_rev.iter().any(|(o, desc)| *o == op && desc == "Reversed"),
        "zero-length reverse Matinee must fire Reversed, got {fired_rev:?}"
    );

    // 3. Looping zero-length track: must stay at 0.0 without NaN or panics across ticks.
    set_prop(&mut vm, op, "bLooping", Value::Bool(true));
    rt.activate(&mut vm, op, MatineeInput::Play).unwrap();
    for _ in 0..5 {
        rt.tick(&mut vm, 0.25).unwrap();
        let st = rt.op_state(op).unwrap();
        assert!(st.position.is_finite() && st.position == 0.0, "looping zero-length pos={}", st.position);
    }
}

#[test]
fn matinee_reverse_loop_wrap_and_hitch_dt_stay_bounded_and_finite() {
    let (mut vm, s) = make_synth_vm(ParityMode::Off);
    let actor = vm.space.alloc(s.actor_cls, "SynthDoor", None, Origin::Runtime).unwrap();
    set_prop(&mut vm, actor, "Location", mk_vec(&s, [0.0; 3]));
    set_prop(&mut vm, actor, "Rotation", mk_rot(&s, Rotator::default()));

    let move_t = vm.space.alloc(s.move_cls, "DoorMove", None, Origin::Runtime).unwrap();
    set_prop(
        &mut vm,
        move_t,
        "PosTrack",
        mk_vcurve(&s, &[(0.0, [0.0; 3], 0), (2.0, [200.0, 0.0, 0.0], 0)]),
    );
    set_prop(&mut vm, move_t, "EulerTrack", mk_vcurve(&s, &[(0.0, [0.0; 3], 0)]));
    set_prop(&mut vm, move_t, "MoveFrame", Value::Byte(0)); // IMF_World
    set_prop(&mut vm, move_t, "RotMode", Value::Byte(2)); // IMR_Ignore

    let grp = vm.space.alloc(s.group_cls, "DoorGrp", None, Origin::Runtime).unwrap();
    let gname = vm.space.names.intern("DoorGrp");
    set_prop(&mut vm, grp, "GroupName", Value::Name(gname));
    set_prop(&mut vm, grp, "InterpTracks", Value::array(vec![Value::Object(Some(move_t))]));

    let data = vm.space.alloc(s.data_cls, "DoorData", None, Origin::Runtime).unwrap();
    set_prop(&mut vm, data, "InterpLength", Value::Float(2.0));
    set_prop(&mut vm, data, "InterpGroups", Value::array(vec![Value::Object(Some(grp))]));

    let var_a = vm.space.alloc(s.var_obj_cls, "VarDoor", None, Origin::Runtime).unwrap();
    set_prop(&mut vm, var_a, "ObjValue", Value::Object(Some(actor)));

    let op = vm.space.alloc(s.interp_cls, "InterpDoor", None, Origin::Runtime).unwrap();
    set_prop(&mut vm, op, "PlayRate", Value::Float(1.0));
    set_prop(&mut vm, op, "Position", Value::Float(0.5));
    set_prop(&mut vm, op, "bLooping", Value::Bool(true));
    set_prop(
        &mut vm,
        op,
        "VariableLinks",
        Value::array(vec![
            mk_var_link(&s, "Data", vec![data]),
            mk_var_link(&s, "DoorGrp", vec![var_a]),
        ]),
    );

    let mut rt = MatineeRuntime::default();
    rt.register_op(op, MatineeStart::Outside(vec![]), 0);
    rt.activate(&mut vm, op, MatineeInput::Reverse).unwrap();

    // Step 1: Reverse wrap across 0.0 (0.5 - 0.75 = -0.25 -> wraps cleanly to 1.75, X=175.0).
    rt.tick(&mut vm, 0.75).unwrap();
    let pos1 = rt.op_state(op).unwrap().position;
    assert!((pos1 - 1.75).abs() < 1e-4, "expected wrapped pos 1.75, got {pos1}");
    assert!((read_loc_x(&vm, actor) - 175.0).abs() < 1e-2);

    // Step 2: Tiny reverse overshoot past 0.0 (1.75 - 1.7500001 -> must stay finite in [0.0, 2.0]).
    rt.tick(&mut vm, 1.750_000_1).unwrap();
    let pos2 = rt.op_state(op).unwrap().position;
    assert!(pos2.is_finite() && (0.0..=2.0).contains(&pos2), "pos2={pos2}");

    // Step 3: Massive frame hitch dt=10_000.5s in reverse and forward must remain finite & bounded.
    rt.tick(&mut vm, 10_000.5).unwrap();
    let pos3 = rt.op_state(op).unwrap().position;
    let x3 = read_loc_x(&vm, actor);
    assert!(pos3.is_finite() && (0.0..=2.0).contains(&pos3), "hitch reverse pos3={pos3}");
    assert!(x3.is_finite() && (0.0..=200.0).contains(&x3), "hitch reverse x3={x3}");

    rt.activate(&mut vm, op, MatineeInput::ChangeDir).unwrap();
    rt.tick(&mut vm, 12_345.25).unwrap();
    let pos4 = rt.op_state(op).unwrap().position;
    let x4 = read_loc_x(&vm, actor);
    assert!(pos4.is_finite() && (0.0..=2.0).contains(&pos4), "hitch forward pos4={pos4}");
    assert!(x4.is_finite() && (0.0..=200.0).contains(&x4), "hitch forward x4={x4}");
}

#[test]
fn matinee_non_finite_dt_and_play_rate_are_guarded() {
    let (mut vm, s) = make_synth_vm(ParityMode::Off);
    let actor = vm.space.alloc(s.actor_cls, "SynthGuardActor", None, Origin::Runtime).unwrap();
    set_prop(&mut vm, actor, "Location", mk_vec(&s, [10.0, 0.0, 0.0]));
    set_prop(&mut vm, actor, "Rotation", mk_rot(&s, Rotator::default()));

    let move_t = vm.space.alloc(s.move_cls, "GuardMove", None, Origin::Runtime).unwrap();
    set_prop(
        &mut vm,
        move_t,
        "PosTrack",
        mk_vcurve(&s, &[(0.0, [10.0, 0.0, 0.0], 0), (1.0, [110.0, 0.0, 0.0], 0)]),
    );
    set_prop(&mut vm, move_t, "EulerTrack", mk_vcurve(&s, &[(0.0, [0.0; 3], 0)]));
    set_prop(&mut vm, move_t, "MoveFrame", Value::Byte(0));
    set_prop(&mut vm, move_t, "RotMode", Value::Byte(2));

    let grp = vm.space.alloc(s.group_cls, "GuardGrp", None, Origin::Runtime).unwrap();
    let gname = vm.space.names.intern("GuardGrp");
    set_prop(&mut vm, grp, "GroupName", Value::Name(gname));
    set_prop(&mut vm, grp, "InterpTracks", Value::array(vec![Value::Object(Some(move_t))]));

    let data = vm.space.alloc(s.data_cls, "GuardData", None, Origin::Runtime).unwrap();
    set_prop(&mut vm, data, "InterpLength", Value::Float(1.0));
    set_prop(&mut vm, data, "InterpGroups", Value::array(vec![Value::Object(Some(grp))]));

    let var_a = vm.space.alloc(s.var_obj_cls, "VarGuard", None, Origin::Runtime).unwrap();
    set_prop(&mut vm, var_a, "ObjValue", Value::Object(Some(actor)));

    let op = vm.space.alloc(s.interp_cls, "InterpGuard", None, Origin::Runtime).unwrap();
    set_prop(&mut vm, op, "PlayRate", Value::Float(1.0));
    set_prop(
        &mut vm,
        op,
        "VariableLinks",
        Value::array(vec![
            mk_var_link(&s, "Data", vec![data]),
            mk_var_link(&s, "GuardGrp", vec![var_a]),
        ]),
    );

    // 1. Non-finite and negative dt_sec must be refused write-free.
    let mut rt_strict = MatineeRuntime::default();
    rt_strict.register_op(op, MatineeStart::Outside(vec![]), 0);
    rt_strict.activate(&mut vm, op, MatineeInput::Play).unwrap();
    for bad_dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -0.016] {
        assert!(rt_strict.tick(&mut vm, bad_dt).is_err(), "bad dt {bad_dt} must fail");
    }
    assert_eq!(rt_strict.op_state(op).unwrap().position, 0.0);
    assert_eq!(read_loc_x(&vm, actor), 10.0);

    // 2. Non-finite PlayRate (NaN / INF): strict refuses, live_play_diagnostics records NonFinitePlayRate cleanly.
    for bad_rate in [f32::NAN, f32::INFINITY] {
        set_prop(&mut vm, op, "PlayRate", Value::Float(bad_rate));
        let mut strict = MatineeRuntime::default();
        strict.register_op(op, MatineeStart::Outside(vec![]), 0);
        assert!(
            strict.activate(&mut vm, op, MatineeInput::Play).is_err(),
            "strict mode must refuse PlayRate={bad_rate}"
        );

        let mut live = MatineeRuntime::default().with_live_play_diagnostics(true);
        live.register_op(op, MatineeStart::Outside(vec![]), 0);
        live.activate(&mut vm, op, MatineeInput::Play).unwrap();
        assert!(
            live.skip_reason_count(MatineeSkipReason::NonFinitePlayRate) >= 1,
            "live diagnostics must count NonFinitePlayRate for {bad_rate}"
        );
    }

    // 3. Overflowing PlayRate * dt in StepInterp: strict refuses, live_play_diagnostics degrades cleanly.
    set_prop(&mut vm, op, "PlayRate", Value::Float(1.0e35));
    let mut strict_ov = MatineeRuntime::default();
    strict_ov.register_op(op, MatineeStart::Outside(vec![]), 0);
    strict_ov.activate(&mut vm, op, MatineeInput::Play).unwrap();
    assert!(strict_ov.tick(&mut vm, 1.0e10).is_err());

    let mut live_ov = MatineeRuntime::default().with_live_play_diagnostics(true);
    live_ov.register_op(op, MatineeStart::Outside(vec![]), 0);
    live_ov.activate(&mut vm, op, MatineeInput::Play).unwrap();
    live_ov.tick(&mut vm, 1.0e10).unwrap();
    assert_eq!(live_ov.skip_reason_count(MatineeSkipReason::NonFiniteStepDelta), 1);
    assert!(read_loc_x(&vm, actor).is_finite());

    // 4. ParityMode::Reference remains strictly refused write-free.
    let (mut ref_vm, ref_s) = make_synth_vm(ParityMode::Reference);
    let ref_op = ref_vm.space.alloc(ref_s.interp_cls, "RefInterp", None, Origin::Runtime).unwrap();
    let mut ref_rt = MatineeRuntime::default();
    ref_rt.register_op(ref_op, MatineeStart::Outside(vec![]), 0);
    assert!(ref_rt.activate(&mut ref_vm, ref_op, MatineeInput::Play).is_err());
    assert!(ref_rt.tick(&mut ref_vm, 0.016).is_err());
}

#[test]
fn matinee_overlapping_visibility_overrides_coalesce_and_never_double_toggle_across_ticks() {
    // Part A: VisibilityTrackInst boundary dedup prevents EVTA_Toggle from double-firing across consecutive ticks
    // or 0-dt hitches while still allowing reverse playback to undo the boundary key.
    let mut vis_inst = VisibilityTrackInst::new(VisibilityTrack {
        keys: vec![
            VisibilityKey {
                time: 0.5,
                action: VisibilityAction::Toggle,
                active_condition: VisibilityCondition::Always,
            },
            VisibilityKey {
                time: 1.0,
                action: VisibilityAction::Hide,
                active_condition: VisibilityCondition::Always,
            },
        ],
        fire_forwards: true,
        fire_backwards: true,
        fire_jumping_forwards: false,
    });
    // Tick 1 lands right on t=0.5 -> fires Toggle once.
    let s1 = vis_inst.eval_step(0.5, 1.0, false, true, false, true);
    assert_eq!(s1, vec![(VisibilityAction::Toggle, VisibilityCondition::Always, false)]);
    // 0-dt hitch at t=0.5 -> must NOT re-fire Toggle!
    let s_zero = vis_inst.eval_step(0.5, 1.0, false, true, false, true);
    assert!(s_zero.is_empty(), "0-dt hitch at boundary must not double-toggle: {s_zero:?}");
    // Tick 2 moves 0.5 -> 0.8 -> must NOT re-fire Toggle at t=0.5!
    let s2 = vis_inst.eval_step(0.8, 1.0, false, true, false, true);
    assert!(s2.is_empty(), "consecutive tick leaving t=0.5 must not double-toggle: {s2:?}");
    // Reverse back across t=0.5 (0.8 -> 0.2) -> fires Toggle once in reverse.
    let s_rev = vis_inst.eval_step(0.2, 1.0, true, true, false, true);
    assert_eq!(s_rev, vec![(VisibilityAction::Toggle, VisibilityCondition::Always, true)]);
    // Non-finite step returns empty without corrupting last_update_position.
    assert!(vis_inst.eval_step(f32::NAN, 1.0, false, true, false, true).is_empty());
    assert_eq!(vis_inst.last_update_position, 0.2);

    // Part B: MatineeRuntime coalesces overlapping visibility overrides for the same actor across hitch/ticks
    // without evicting unrelated actors, and counts dropped entries if > MAX_MATINEE_VISIBILITY_OVERRIDES distinct actors fire.
    let (mut vm, s) = make_synth_vm(ParityMode::Off);
    let shovel = vm.space.alloc(s.actor_cls, "SynthShovel", None, Origin::Runtime).unwrap();
    let door = vm.space.alloc(s.actor_cls, "SynthDoorProp", None, Origin::Runtime).unwrap();
    set_prop(&mut vm, shovel, "bHidden", Value::Bool(false));
    set_prop(&mut vm, door, "bHidden", Value::Bool(true));

    // Shovel visibility track has Hide@0.1, Show@0.4, Hide@0.7 -> hitch tick dt=1.0 crosses all three!
    let vis_shovel = vm.space.alloc(s.vis_cls, "VisShovel", None, Origin::Runtime).unwrap();
    set_prop(
        &mut vm,
        vis_shovel,
        "VisibilityTrack",
        Value::array(vec![
            Value::structure(s.vis_key_ty, vec![Value::Float(0.1), Value::Byte(0), Value::Byte(0)]),
            Value::structure(s.vis_key_ty, vec![Value::Float(0.4), Value::Byte(1), Value::Byte(0)]),
            Value::structure(s.vis_key_ty, vec![Value::Float(0.7), Value::Byte(0), Value::Byte(0)]),
        ]),
    );
    set_prop(&mut vm, vis_shovel, "bFireEventsWhenForwards", Value::Bool(true));

    let vis_door = vm.space.alloc(s.vis_cls, "VisDoor", None, Origin::Runtime).unwrap();
    set_prop(
        &mut vm,
        vis_door,
        "VisibilityTrack",
        Value::array(vec![Value::structure(
            s.vis_key_ty,
            vec![Value::Float(0.2), Value::Byte(1), Value::Byte(0)], // EVTA_Show
        )]),
    );
    set_prop(&mut vm, vis_door, "bFireEventsWhenForwards", Value::Bool(true));

    let grp_shovel = vm.space.alloc(s.group_cls, "GrpShovel", None, Origin::Runtime).unwrap();
    let n_shovel = vm.space.names.intern("GrpShovel");
    set_prop(&mut vm, grp_shovel, "GroupName", Value::Name(n_shovel));
    set_prop(&mut vm, grp_shovel, "InterpTracks", Value::array(vec![Value::Object(Some(vis_shovel))]));

    let grp_door = vm.space.alloc(s.group_cls, "GrpDoor", None, Origin::Runtime).unwrap();
    let n_door = vm.space.names.intern("GrpDoor");
    set_prop(&mut vm, grp_door, "GroupName", Value::Name(n_door));
    set_prop(&mut vm, grp_door, "InterpTracks", Value::array(vec![Value::Object(Some(vis_door))]));

    let data = vm.space.alloc(s.data_cls, "VisData", None, Origin::Runtime).unwrap();
    set_prop(&mut vm, data, "InterpLength", Value::Float(1.0));
    set_prop(
        &mut vm,
        data,
        "InterpGroups",
        Value::array(vec![Value::Object(Some(grp_shovel)), Value::Object(Some(grp_door))]),
    );

    let var_shovel = vm.space.alloc(s.var_obj_cls, "VarShovel", None, Origin::Runtime).unwrap();
    set_prop(&mut vm, var_shovel, "ObjValue", Value::Object(Some(shovel)));
    let var_door = vm.space.alloc(s.var_obj_cls, "VarDoor", None, Origin::Runtime).unwrap();
    set_prop(&mut vm, var_door, "ObjValue", Value::Object(Some(door)));

    let op = vm.space.alloc(s.interp_cls, "InterpVis", None, Origin::Runtime).unwrap();
    set_prop(&mut vm, op, "PlayRate", Value::Float(1.0));
    set_prop(
        &mut vm,
        op,
        "VariableLinks",
        Value::array(vec![
            mk_var_link(&s, "Data", vec![data]),
            mk_var_link(&s, "GrpShovel", vec![var_shovel]),
            mk_var_link(&s, "GrpDoor", vec![var_door]),
        ]),
    );

    let mut rt = MatineeRuntime::default();
    rt.register_op(op, MatineeStart::Outside(vec![]), 0);
    rt.activate(&mut vm, op, MatineeInput::Play).unwrap();
    rt.tick(&mut vm, 1.0).unwrap();

    // Shovel hit 3 keys (Hide -> Show -> Hide) -> 2 coalesced onto final state (visible=false).
    assert_eq!(rt.visibility_overrides_coalesced(), 2);
    assert_eq!(rt.visibility_overrides_dropped(), 0);
    let overrides = rt.drain_visibility_overrides();
    assert_eq!(overrides.len(), 2, "expected 1 coalesced entry per actor, got {overrides:?}");
    assert!(overrides.iter().any(|(p, v)| p == "SynthShovel" && !*v));
    assert!(overrides.iter().any(|(p, v)| p == "SynthDoorProp" && *v));
    assert!(read_bool_prop(&vm, shovel, "bHidden"));
    assert!(!read_bool_prop(&vm, door, "bHidden"));

    // Sanity check cap constant & reset_runtime_state.
    assert_eq!(MAX_MATINEE_VISIBILITY_OVERRIDES, 256);
    rt.reset_runtime_state();
    assert_eq!(rt.active_op_count(), 0);
    assert_eq!(rt.visibility_overrides_coalesced(), 0);
    assert_eq!(rt.visibility_overrides_dropped(), 0);
}

// =================================================================================================
// 2. Kismet Runtime Cycle/Burst Cap & Clean Reset Tests (`UNVERIFIED` host guards)
// =================================================================================================

#[test]
fn kismet_runtime_cycle_and_pulse_cap_breaks_loop_without_starving_unrelated_ops() {
    let run_once = || {
        let (mut vm, s) = make_synth_vm(ParityMode::Off);
        let seq = vm.space.alloc(s.seq_cls, "CycleSeq", None, Origin::Runtime).unwrap();

        let ev = vm.space.alloc(s.remote_ev_cls, "EvCycle", Some(seq), Origin::Runtime).unwrap();
        let ev_name = vm.space.names.intern("StartCycle");
        set_prop(&mut vm, ev, "EventName", Value::Name(ev_name));
        set_prop(&mut vm, ev, "bEnabled", Value::Bool(true));

        let op_a = vm.space.alloc(s.set_bool_cls, "OpCycleA", Some(seq), Origin::Runtime).unwrap();
        let op_b = vm.space.alloc(s.set_bool_cls, "OpCycleB", Some(seq), Origin::Runtime).unwrap();
        let op_safe = vm.space.alloc(s.set_bool_cls, "OpSafe", Some(seq), Origin::Runtime).unwrap();

        let safe_var = vm.space.alloc(s.var_bool_cls, "SafeFlag", Some(seq), Origin::Runtime).unwrap();
        set_prop(&mut vm, safe_var, "bValue", Value::Int(0));
        set_prop(&mut vm, op_safe, "DefaultValue", Value::Bool(true));
        set_prop(
            &mut vm,
            op_safe,
            "VariableLinks",
            Value::array(vec![mk_var_link(&s, "Target", vec![safe_var])]),
        );

        // Wire EvCycle -> [OpCycleA, OpSafe], and 0-delay cycle OpCycleA <-> OpCycleB.
        set_prop(
            &mut vm,
            ev,
            "OutputLinks",
            Value::array(vec![mk_out_link(&s, "Out", &[(op_a, 0), (op_safe, 0)], 0.0)]),
        );
        set_prop(
            &mut vm,
            op_a,
            "OutputLinks",
            Value::array(vec![mk_out_link(&s, "Out", &[(op_b, 0)], 0.0)]),
        );
        set_prop(
            &mut vm,
            op_b,
            "OutputLinks",
            Value::array(vec![mk_out_link(&s, "Out", &[(op_a, 0)], 0.0)]),
        );
        set_prop(
            &mut vm,
            seq,
            "SequenceObjects",
            Value::array(vec![
                Value::Object(Some(ev)),
                Value::Object(Some(op_a)),
                Value::Object(Some(op_b)),
                Value::Object(Some(op_safe)),
                Value::Object(Some(safe_var)),
            ]),
        );

        let mat = Rc::new(RefCell::new(MatineeRuntime::default()));
        let mut rt = KismetRuntime::new(mat, None).with_max_op_pulses_per_tick(8);
        rt.index_sequences(&mut vm, &[seq]);

        // Also inject an i32::MIN input sentinel to prove zero arithmetic panic.
        rt.activate_op(&mut vm, op_safe, i32::MIN);
        assert_eq!(rt.fire_remote_event(&mut vm, "StartCycle", None), 1);
        rt.tick(&mut vm, 0.016).unwrap();

        let safe_flag = read_bool_prop(&vm, safe_var, "bValue");
        let pulse_hits = rt.op_pulse_cap_hits();
        let executed = rt.diagnostics().impulses_executed;
        let has_err = rt
            .diagnostics()
            .error_counts
            .contains_key("kismet_op_pulse_cap_exceeded");
        let trace: Vec<String> = rt.trace().iter().cloned().collect();
        (safe_flag, pulse_hits, executed, has_err, trace)
    };

    let (safe1, hits1, exec1, err1, trace1) = run_once();
    let (safe2, hits2, exec2, err2, trace2) = run_once();

    assert!(safe1, "per-op pulse cap must break OpA<->OpB cycle without starving OpSafe");
    assert!(hits1 >= 1, "expected op_pulse_cap_hits >= 1, got {hits1}");
    assert!(err1, "expected kismet_op_pulse_cap_exceeded diagnostic");
    assert!(exec1 < 64, "cycle should terminate well under global budget, executed={exec1}");
    // Strict deterministic replay across runs.
    assert_eq!((safe1, hits1, exec1, err1), (safe2, hits2, exec2, err2));
    assert_eq!(trace1, trace2, "Kismet execution trace must be 100% deterministic");

    // Verify dispatch depth cap & per-op pending input cap counters.
    let (mut vm, s) = make_synth_vm(ParityMode::Off);
    let op_burst = vm.space.alloc(s.gate_cls, "BurstGate", None, Origin::Runtime).unwrap();
    set_prop(&mut vm, op_burst, "bOpen", Value::Bool(true));
    let mat = Rc::new(RefCell::new(MatineeRuntime::default()));
    let mut rt = KismetRuntime::new(mat, None).with_max_dispatch_depth(2);
    for _ in 0..(MAX_PENDING_INPUTS_PER_OP + 12) {
        rt.activate_op(&mut vm, op_burst, 0);
    }
    assert_eq!(rt.pending_inputs_dropped(), 12);

    let extra_a = vm.space.alloc(s.gate_cls, "DepthA", None, Origin::Runtime).unwrap();
    let extra_b = vm.space.alloc(s.gate_cls, "DepthB", None, Origin::Runtime).unwrap();
    let extra_c = vm.space.alloc(s.gate_cls, "DepthC", None, Origin::Runtime).unwrap();
    rt.activate_op(&mut vm, extra_a, 0);
    rt.activate_op(&mut vm, extra_b, 0);
    rt.activate_op(&mut vm, extra_c, 0);
    assert!(rt.dispatch_depth_cap_hits() >= 1, "expected dispatch_depth_cap_hits >= 1");
}

#[test]
fn kismet_runtime_reset_runtime_state_and_map_travel_clear_all_transient_state() {
    let (mut vm, s) = make_synth_vm(ParityMode::Off);
    let seq = vm.space.alloc(s.seq_cls, "ReloadSeq", None, Origin::Runtime).unwrap();

    let ev = vm.space.alloc(s.remote_ev_cls, "EvOneShot", Some(seq), Origin::Runtime).unwrap();
    let ev_name = vm.space.names.intern("OneShotTrigger");
    set_prop(&mut vm, ev, "EventName", Value::Name(ev_name));
    set_prop(&mut vm, ev, "bEnabled", Value::Bool(true));
    set_prop(&mut vm, ev, "MaxTriggerCount", Value::Int(1));

    let delay = vm.space.alloc(s.delay_cls, "PendingDelay", Some(seq), Origin::Runtime).unwrap();
    set_prop(&mut vm, delay, "Duration", Value::Float(5.0));
    set_prop(&mut vm, delay, "InputLinks", Value::array(vec![mk_in_link(&s, "Start")]));
    set_prop(&mut vm, delay, "OutputLinks", Value::array(vec![mk_out_link(&s, "Finished", &[], 0.0)]));

    let flag = vm.space.alloc(s.var_bool_cls, "ReloadFlag", Some(seq), Origin::Runtime).unwrap();
    set_prop(&mut vm, flag, "bValue", Value::Int(0));
    let set_b = vm.space.alloc(s.set_bool_cls, "SetReloadFlag", Some(seq), Origin::Runtime).unwrap();
    set_prop(&mut vm, set_b, "DefaultValue", Value::Bool(true));
    set_prop(
        &mut vm,
        set_b,
        "VariableLinks",
        Value::array(vec![mk_var_link(&s, "Target", vec![flag])]),
    );

    set_prop(
        &mut vm,
        ev,
        "OutputLinks",
        Value::array(vec![mk_out_link(&s, "Out", &[(set_b, 0), (delay, 0)], 0.0)]),
    );
    set_prop(
        &mut vm,
        seq,
        "SequenceObjects",
        Value::array(vec![
            Value::Object(Some(ev)),
            Value::Object(Some(delay)),
            Value::Object(Some(set_b)),
            Value::Object(Some(flag)),
        ]),
    );

    let mat = Rc::new(RefCell::new(MatineeRuntime::default()));
    let mut rt = KismetRuntime::new(mat, None);
    rt.index_sequences(&mut vm, &[seq]);

    // Seed non-finite fade to confirm sanitization, then run ticks + one-shot event.
    rt.seed_camera_fade(KismetCameraFadeState {
        alpha: f32::NAN,
        from_alpha: 1.5,
        to_alpha: -0.2,
        color: [f32::INFINITY, 0.5, 0.5],
        duration_sec: f32::NAN,
        elapsed_sec: -1.0,
        hold_when_finished: true,
        fade_audio: false,
    });
    let fade = rt.active_camera_fade().unwrap();
    assert!(fade.alpha.is_finite() && fade.color[0].is_finite() && fade.duration_sec == 0.0);

    assert_eq!(rt.fire_remote_event(&mut vm, "OneShotTrigger", None), 1);
    rt.tick(&mut vm, 0.5).unwrap();
    assert!(read_bool_prop(&vm, flag, "bValue"));
    assert_eq!(rt.fire_remote_event(&mut vm, "OneShotTrigger", None), 0, "MaxTriggerCount=1 must block re-fire");
    assert!(rt.now() > 0.0);
    assert!(!rt.trace().is_empty());

    // Clean map-reload reset: clears clock, fade, triggers, pending delays, trace, diagnostics,
    // while keeping indexed sequences so the same map can immediately run again.
    rt.reset_runtime_state();
    assert_eq!(rt.now(), 0.0);
    assert!(rt.active_camera_fade().is_none());
    assert!(rt.cinematic_mode().is_none());
    assert!(rt.input_locked().is_none());
    assert!(rt.god_mode().is_none());
    assert!(rt.trace().is_empty());
    assert_eq!(rt.diagnostics().impulses_executed, 0);
    assert_eq!(rt.op_pulse_cap_hits(), 0);
    assert!(!rt.indexed_sequences().is_empty());

    // Reset heap TriggerCount/flag as a map reload would, then confirm OneShotTrigger fires again!
    set_prop(&mut vm, ev, "TriggerCount", Value::Int(0));
    set_prop(&mut vm, flag, "bValue", Value::Int(0));
    assert_eq!(rt.fire_remote_event(&mut vm, "OneShotTrigger", None), 1);
    rt.tick(&mut vm, 0.016).unwrap();
    assert!(read_bool_prop(&vm, flag, "bValue"));

    // Full map-travel reset also clears static sequence/op caches.
    rt.reset_for_map_travel();
    assert!(rt.indexed_sequences().is_empty());
    assert!(rt.indexed_ops().is_empty());
    assert_eq!(rt.now(), 0.0);
}

// =================================================================================================
// 3. 3D Collision Sweep & Stair/Ramp Polish Tests (`UNVERIFIED` host guards)
// =================================================================================================

#[test]
fn collision_degenerate_capsules_non_finite_sweeps_and_steep_normal_sanitization() {
    let floor = make_box_brush([-500.0, -500.0, -40.0], [500.0, 500.0, 0.0], 1);
    let ceiling = make_box_brush([-500.0, -500.0, 220.0], [500.0, 500.0, 260.0], 2);
    let world = CollisionWorld::new(vec![floor, ceiling]);
    let provider = LevelCollisionProvider::from_collision_world(world);

    // 1. Degenerate / zero-extent / subnormal / huge capsules must never panic or report bogus hits.
    let bad_capsules = [
        (0.0, 80.0),
        (42.0, 0.0),
        (-10.0, 80.0),
        (MIN_CAPSULE_EXTENT_UU * 0.1, 80.0),
        (42.0, MIN_CAPSULE_EXTENT_UU * 0.1),
        (MAX_CAPSULE_EXTENT_UU * 2.0, 80.0),
        (f32::NAN, 80.0),
        (42.0, f32::INFINITY),
    ];
    for (r, hh) in bad_capsules {
        let hit = provider.sweep_capsule([0.0, 0.0, 100.0], [0.0, 0.0, -200.0], r, hh);
        assert!(!hit.hit && hit.fraction == 1.0 && hit.end.iter().all(|c| c.is_finite()));
        assert!(provider.find_floor([0.0, 0.0, 100.0], r, hh, 200.0).is_none());
        assert!(!provider.encroaches_world([0.0, 0.0, 0.0], r, hh));
        let step = provider.sweep_step_up([0.0, 0.0, 100.0], [50.0, 0.0, 0.0], r, hh, 32.0);
        assert!(!step.hit && !step.stepped_up && !step.slid_ramp);
    }

    // 2. Non-finite sweep origins / deltas / overflow-prone start+delta must stay finite & panic-free.
    for (start, delta) in [
        ([f32::NAN, 0.0, 100.0], [10.0, 0.0, 0.0]),
        ([0.0, 0.0, 100.0], [f32::INFINITY, 0.0, 0.0]),
        ([0.0, 0.0, 100.0], [0.0, f32::NEG_INFINITY, 0.0]),
        ([f32::MAX, 0.0, 100.0], [1000.0, 0.0, 0.0]),
    ] {
        let hit = provider.sweep_capsule(start, delta, 40.0, 80.0);
        assert!(!hit.hit && hit.end.iter().all(|c| c.is_finite()));
    }
    assert!(provider.find_floor([f32::NAN, 0.0, 100.0], 40.0, 80.0, 100.0).is_none());
    assert!(provider.find_floor([0.0, 0.0, 100.0], 40.0, 80.0, f32::NAN).is_none());
    assert!(provider.find_floor([0.0, 0.0, 100.0], 40.0, 80.0, -5.0).is_none());

    // 3. Stubby capsule (half_height < radius): effective vertical half-height is radius=40, so floor_z == 0.0.
    let stubby_floor = provider
        .find_floor([0.0, 0.0, 90.0], 40.0, 20.0, 120.0)
        .expect("stubby capsule must still find floor");
    assert!(
        stubby_floor.floor_z.abs() < 0.5,
        "stubby capsule floor_z should match top of floor (0.0), got {}",
        stubby_floor.floor_z
    );
    assert!(stubby_floor.walkable);

    // 4. Steep-wall & degenerate normal sanitization.
    let (snapped, ok_wall) = sanitize_surface_normal([0.99999999, 0.0, 5e-5]);
    assert!(ok_wall);
    assert_eq!(snapped[2], 0.0, "near-vertical riser Z noise must snap cleanly to 0.0");
    assert!((snapped[0] - 1.0).abs() < 1e-6);

    let (deg, ok_deg) = sanitize_surface_normal([0.0, 0.0, 0.0]);
    assert!(!ok_deg && deg == [0.0, 0.0, 0.0]);
    let (nan_n, ok_nan) = sanitize_surface_normal([f64::NAN, 0.0, 1.0]);
    assert!(!ok_nan && nan_n == [0.0, 0.0, 0.0]);
}

#[test]
fn collision_stair_step_up_and_walkable_ramp_sweep_polish() {
    // Ground floor (z=0), 24-uu climbable stair tread at x in [120, 300], 120-uu un-climbable wall at x in [-300, -120],
    // 25-deg walkable ramp at y in [200, 400] (x: 120..320, rises 0 -> 93 uu; tan(25°) ≈ 0.466),
    // and 70-deg steep cliff at y in [-400, -200] (x: 120..180, rises 0 -> 165 uu; tan(70°) ≈ 2.75).
    let floor = make_box_brush([-600.0, -600.0, -40.0], [600.0, 600.0, 0.0], 1);
    let stair = make_box_brush([120.0, -80.0, 0.0], [300.0, 80.0, 24.0], 2);
    let tall_wall = make_box_brush([-300.0, -80.0, 0.0], [-120.0, 80.0, 120.0], 3);
    let walkable_ramp = make_wedge_ramp_brush(120.0, 320.0, 200.0, 400.0, 0.0, 93.0, 4);
    let steep_cliff = make_wedge_ramp_brush(120.0, 180.0, -400.0, -200.0, 0.0, 165.0, 5);

    let world = CollisionWorld::new(vec![floor, stair, tall_wall, walkable_ramp, steep_cliff]);
    let provider = LevelCollisionProvider::from_collision_world(world);
    let (r, hh) = (32.0f32, 64.0f32);

    // 1. Climb 24-uu stair with max_step_height=36 -> succeeds!
    let stair_res = provider.sweep_step_up([60.0, 0.0, hh + 0.5], [140.0, 0.0, 0.0], r, hh, 36.0);
    assert!(stair_res.stepped_up, "expected stair step-up to succeed: {stair_res:?}");
    assert!(stair_res.end[0] > 140.0, "expected forward progress onto stair tread, got {:?}", stair_res.end);
    assert!(
        stair_res.end[2] >= hh + 23.0,
        "expected resting Z >= {} on 24-uu stair, got {}",
        hh + 23.0,
        stair_res.end[2]
    );
    assert!(stair_res.normal[2] >= 0.99);

    // 2. Hit 120-uu tall wall with max_step_height=36 -> rejected cleanly (no wall climbing!).
    let wall_res = provider.sweep_step_up([-60.0, 0.0, hh + 0.5], [-140.0, 0.0, 0.0], r, hh, 36.0);
    assert!(wall_res.hit && !wall_res.stepped_up && !wall_res.slid_ramp, "tall wall must not step up: {wall_res:?}");
    assert_eq!(wall_res.normal[2], 0.0, "vertical wall normal Z must be sanitized to 0.0");

    // 3. Walk onto 25-deg walkable ramp -> smoothly slides upward along the ramp plane!
    let ramp_res = provider.sweep_step_up([60.0, 300.0, hh + 0.5], [160.0, 0.0, 0.0], r, hh, 36.0);
    assert!(
        ramp_res.slid_ramp || ramp_res.stepped_up,
        "expected walkable 25-deg ramp glide/climb: {ramp_res:?}"
    );
    assert!(ramp_res.end[0] > 140.0 && ramp_res.end[2] > hh + 5.0, "ramp_res={ramp_res:?}");

    // 4. Hit 70-deg steep cliff -> rejected (not walkable, too tall to step over!).
    let cliff_res = provider.sweep_step_up([60.0, -300.0, hh + 0.5], [120.0, 0.0, 0.0], r, hh, 36.0);
    assert!(
        cliff_res.hit && !cliff_res.slid_ramp && !cliff_res.stepped_up,
        "70-deg steep cliff must reject slide/step-up: {cliff_res:?}"
    );
}

// =================================================================================================
// 4. Mission Bridge Bounded Queue Eviction & Drop Counters (`UNVERIFIED` host guards)
// =================================================================================================

fn obj_imp(p: &mut PackageBuilder) -> i32 {
    let core = p.add_import("Core", "Package", 0, "Core");
    p.add_import("Core", "Class", core, "Object")
}

fn synth_core_pkg() -> Vec<u8> {
    let mut d = Declarations::new(&[]);
    let obj = d.cls("Object", 0);
    d.cls("Package", obj);
    d.build()
}

fn synth_engine_mission_pkg() -> Vec<u8> {
    let mut d = Declarations::new(&[]);
    let object = obj_imp(&mut d.p);
    let targetable = d.cls("ITargetable", object);
    d.enum_(targetable, "EChangeStatus", &["CHANGE_Toggle", "CHANGE_Enable", "CHANGE_Disable"]);
    d.build()
}

fn synth_gearbox_bpd_pkg() -> Vec<u8> {
    let mut d = Declarations::new(&["Float", "Object", "Struct", "Bool", "Array", "Int", "Name", "Str", "Byte"]);
    let object = obj_imp(&mut d.p);
    let bpd = d.cls("BehaviorProviderDefinition", object);
    let var_types = d.enum_(bpd, "EBehaviorVariableType", &["BVAR_None", "BVAR_Object", "BVAR_Int"]);
    let link_types = d.enum_(
        bpd,
        "EBehaviorVariableLinkType",
        &["BVARLINK_Unknown", "BVARLINK_Input", "BVARLINK_Output"],
    );
    let sub = d.struct_("SubarrayData", None);
    d.prop("Int", sub, "ArrayIndexAndLength", 0);
    let defaults = {
        let mut t = d.p.bool_tag("bEnabled", true);
        t.extend_from_slice(&d.none);
        t
    };
    let user = d.struct_("BehaviorEventUserData", Some(&defaults));
    d.prop("Name", user, "EventName", 0);
    d.prop("Bool", user, "bEnabled", 0);
    d.prop("Int", user, "MaxTriggerCount", 0);
    d.prop("Float", user, "ReTriggerDelay", 0);
    let event = d.struct_("BehaviorEventData2", None);
    d.prop("Struct", event, "UserData", user);
    d.prop("Struct", event, "OutputVariables", sub);
    d.prop("Struct", event, "OutputLinks", sub);
    let data = d.struct_("BehaviorData2", None);
    d.prop("Object", data, "Behavior", object);
    d.prop("Struct", data, "LinkedVariables", sub);
    d.prop("Struct", data, "OutputLinks", sub);
    let link = d.struct_("BehaviorOutputLinkData", None);
    d.prop("Int", link, "LinkIdAndLinkedBehavior", 0);
    d.prop("Float", link, "ActivateDelay", 0);
    let var = d.struct_("BehaviorVariableData", None);
    d.prop("Name", var, "Name", 0);
    d.prop("Byte", var, "Type", var_types);
    let vlink = d.struct_("BehaviorVariableLinkData2", None);
    d.prop("Name", vlink, "PropertyName", 0);
    d.prop("Byte", vlink, "VariableLinkType", link_types);
    d.prop("Byte", vlink, "ConnectionIndex", 0);
    d.prop("Struct", vlink, "LinkedVariables", sub);
    let seq = d.struct_("BehaviorSequenceData", None);
    d.prop("Name", seq, "BehaviorSequenceName", 0);
    d.prop("Bool", seq, "bEnabledOnSpawn", 0);
    d.prop("Bool", seq, "bSequenceEnabledMutex", 0);
    d.prop("Object", seq, "CustomEnableCondition", object);
    d.array_of(seq, "EventData2", "Struct", event);
    d.array_of(seq, "BehaviorData2", "Struct", data);
    d.array_of(seq, "VariableData", "Struct", var);
    d.array_of(seq, "ConsolidatedOutputLinkData", "Struct", link);
    d.array_of(seq, "ConsolidatedVariableLinkData", "Struct", vlink);
    d.array_of(seq, "ConsolidatedLinkedVariables", "Int", 0);
    d.array_of(bpd, "BehaviorSequences", "Struct", seq);

    let path = d.struct_("NameBasedObjectPath", None);
    let mut slots = PropSpec::new("Name", path, "PathComponentNames");
    slots.dim = 3;
    d.prop_with(&slots);
    let change = d.cls("Behavior_ChangeRemoteBehaviorSequenceState", object);
    d.prop("Struct", change, "ProviderDefinitionPathName", path);
    d.prop("Name", change, "SequenceName", 0);
    d.prop("Byte", change, "Action", 0);

    let trig_kismet = d.cls("Behavior_TriggerKismetEvent", object);
    d.prop("Name", trig_kismet, "EventName", 0);
    d.build()
}

fn synth_willow_mission_pkg() -> Vec<u8> {
    let mut d = Declarations::new(&["Float", "Object", "Struct", "Bool", "Array", "Int", "Name", "Str", "Byte"]);
    let object = obj_imp(&mut d.p);
    let mission = d.cls("MissionDefinition", object);
    d.array_of(mission, "ObjectiveSetDefs", "Object", object);
    d.array_of(mission, "ObjectiveDefs", "Object", object);
    d.prop("Object", mission, "InitialObjectiveSet", object);
    d.prop("Object", mission, "BehaviorProvider", object);
    d.prop("Bool", mission, "bActivateInitialObjectiveSet", 0);
    d.prop("Str", mission, "MissionName", 0);
    d.prop("Str", mission, "MissionSummary", 0);
    d.prop("Str", mission, "MissionDescription", 0);
    d.prop("Bool", mission, "bPlotCritical", 0);
    d.prop("Bool", mission, "bRepeatable", 0);
    d.array_of(mission, "Dependencies", "Object", object);
    let set = d.cls("MissionObjectiveSetDefinition", object);
    d.array_of(set, "ObjectiveDefinitions", "Object", object);
    d.prop("Object", set, "NextSet", object);
    d.prop("Bool", set, "bCanCompleteMission", 0);
    d.prop("Bool", set, "bAutoEnableNextSet", 0);
    let objective = d.cls("MissionObjectiveDefinition", object);
    d.prop("Int", objective, "ObjectiveCount", 0);
    d.prop("Bool", objective, "bRememberItemsWithinObjective", 0);
    d.prop("Bool", objective, "bObjectiveIsOptional", 0);
    d.prop("Str", objective, "ProgressMessage", 0);
    d.prop("Name", objective, "StatId", 0);
    d.build()
}

fn synth_overflow_data_pkg() -> Vec<u8> {
    let mut p = PackageBuilder::new_empty();
    let none = p.none();
    let willow = p.add_import("Core", "Package", 0, "WillowGame");
    let gearbox = p.add_import("Core", "Package", 0, "GearboxFramework");
    let c_mission = p.add_import("Core", "Class", willow, "MissionDefinition");
    let c_set = p.add_import("Core", "Class", willow, "MissionObjectiveSetDefinition");
    let c_obj = p.add_import("Core", "Class", willow, "MissionObjectiveDefinition");
    let c_bpd = p.add_import("Core", "Class", gearbox, "BehaviorProviderDefinition");
    let c_kismet = p.add_import("Core", "Class", gearbox, "Behavior_TriggerKismetEvent");

    let mission = p.add_export(c_mission, "M_OverflowSynth", Vec::new());
    let mut obj_pl = 0i32.to_le_bytes().to_vec();
    obj_pl.extend(p.int_tag("ObjectiveCount", 1000));
    obj_pl.extend(p.str_tag("ProgressMessage", "Stress counter"));
    obj_pl.extend_from_slice(&none);
    let obj = p.add_export(c_obj, "ObjCounter", obj_pl);
    p.set_outer(obj, mission);

    let set = p.add_export(c_set, "SetCounter", Vec::new());
    p.set_outer(set, mission);
    let mut set_pl = 0i32.to_le_bytes().to_vec();
    set_pl.extend(p.array_tag("ObjectiveDefinitions", 1, &obj.to_le_bytes()));
    set_pl.extend(p.bool_tag("bCanCompleteMission", true));
    set_pl.extend_from_slice(&none);
    p.set_payload(set, set_pl);

    let mut m_pl = 0i32.to_le_bytes().to_vec();
    m_pl.extend(p.array_tag("ObjectiveSetDefs", 1, &set.to_le_bytes()));
    m_pl.extend(p.array_tag("ObjectiveDefs", 1, &obj.to_le_bytes()));
    m_pl.extend(p.object_tag("InitialObjectiveSet", set));
    m_pl.extend(p.bool_tag("bActivateInitialObjectiveSet", true));
    m_pl.extend(p.str_tag("MissionName", "Overflow Mission"));
    m_pl.extend_from_slice(&none);
    p.set_payload(mission, m_pl);

    // Interactive BehaviorProviderDefinition emitting 1 KismetRemoteEvent per OnUsedBy.
    let bpd = p.add_export(c_bpd, "BPD_OverflowSwitch", Vec::new());
    let mut beh_pl = 0i32.to_le_bytes().to_vec();
    beh_pl.extend(p.name_tag("EventName", "RE_SwitchPulse"));
    beh_pl.extend_from_slice(&none);
    let beh = p.add_export(c_kismet, "BehPulse", beh_pl);
    p.set_outer(beh, bpd);

    let sub_tag = |p: &mut PackageBuilder, name: &str, first: usize, length: usize| {
        let mut body = p.int_tag("ArrayIndexAndLength", ((first << 16) | length) as i32);
        body.extend_from_slice(&none);
        p.struct_tag(name, "SubarrayData", &body)
    };
    let mut user = p.name_tag("EventName", "OnUsedBy");
    user.extend_from_slice(&none);
    let mut ev = p.struct_tag("UserData", "BehaviorEventUserData", &user);
    ev.extend(sub_tag(&mut p, "OutputVariables", 0, 0));
    ev.extend(sub_tag(&mut p, "OutputLinks", 0, 1));
    ev.extend_from_slice(&none);

    let mut bdata = p.object_tag("Behavior", beh);
    bdata.extend(sub_tag(&mut p, "LinkedVariables", 0, 0));
    bdata.extend(sub_tag(&mut p, "OutputLinks", 0, 0));
    bdata.extend_from_slice(&none);

    let mut ldata = p.int_tag("LinkIdAndLinkedBehavior", 0 | (-1i32 << 24));
    ldata.extend(p.float_tag("ActivateDelay", 0.0));
    ldata.extend_from_slice(&none);

    let mut seq = p.name_tag("BehaviorSequenceName", "Main");
    seq.extend(p.bool_tag("bEnabledOnSpawn", true));
    seq.extend(p.array_tag("EventData2", 1, &ev));
    seq.extend(p.array_tag("BehaviorData2", 1, &bdata));
    seq.extend(p.array_tag("ConsolidatedOutputLinkData", 1, &ldata));
    seq.extend_from_slice(&none);

    let mut bpd_pl = 0i32.to_le_bytes().to_vec();
    bpd_pl.extend(p.array_tag("BehaviorSequences", 1, &seq));
    bpd_pl.extend_from_slice(&none);
    p.set_payload(bpd, bpd_pl);

    p.build()
}

#[test]
fn mission_bridge_bounded_queue_overflow_tracks_exact_drop_counters_and_resets() {
    let dir = std::env::temp_dir().join(format!(
        "ow_w26_mission_{}_{}",
        std::process::id(),
        NEXT_TMP.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let core = synth_core_pkg();
    let eng = synth_engine_mission_pkg();
    let gbx = synth_gearbox_bpd_pkg();
    let wil = synth_willow_mission_pkg();
    let syn = synth_overflow_data_pkg();
    let files: [(&str, &[u8]); 5] = [
        ("Core.upk", &core),
        ("Engine.upk", &eng),
        ("GearboxFramework.upk", &gbx),
        ("WillowGame.upk", &wil),
        ("SynthOverflow.upk", &syn),
    ];

    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    ow_behavior::handlers::Pack.register(&mut vm).unwrap();

    let mut bridge = WorldMissionBridge::new();
    let pkg_name = PackageName::parse("SynthOverflow").unwrap();
    let pkg_id = vm.defs.code_mut().1.load(&pkg_name).unwrap();
    let key = bridge.register_mission(&mut vm, &pkg_name, "M_OverflowSynth").unwrap();
    assert!(bridge.start_mission(&mut vm, &key).unwrap());

    // Push > MAX_BRIDGE_EVENTS objective updates without draining.
    for _ in 0..(MAX_BRIDGE_EVENTS + 40) {
        assert!(bridge.update_objective(&mut vm, &key, "ObjCounter", -1).unwrap());
    }
    let stats_ev = bridge.queue_stats();
    assert_eq!(stats_ev.pending_events, MAX_BRIDGE_EVENTS);
    assert!(stats_ev.events_pushed_total >= (MAX_BRIDGE_EVENTS + 40) as u64);
    assert_eq!(
        stats_ev.events_dropped_total,
        stats_ev.events_pushed_total - MAX_BRIDGE_EVENTS as u64,
        "events_dropped_total must exactly match evicted count"
    );
    assert_eq!(bridge.events_dropped_total(), stats_ev.events_dropped_total);

    // Push > MAX_BEHAVIOR_EFFECTS behavior effects without draining.
    let bpd_idx = vm
        .defs
        .packages()
        .get(pkg_id)
        .find_export("BPD_OverflowSwitch")
        .unwrap()
        .unwrap();
    let bpd_ref = vm
        .defs
        .load_export(&mut vm.space, pkg_id, bpd_idx, PropertyPrefix::Ordinary)
        .unwrap();
    bridge
        .register_behavior_provider(&mut vm, "SynthSwitch_0", bpd_ref)
        .unwrap();
    for _ in 0..(MAX_BEHAVIOR_EFFECTS + 30) {
        let produced = bridge
            .evaluate_registered_interactive_use(&mut vm, "SynthSwitch_0", None)
            .unwrap();
        assert_eq!(produced.len(), 1);
    }
    let stats_eff = bridge.queue_stats();
    assert_eq!(stats_eff.pending_effects, MAX_BEHAVIOR_EFFECTS);
    assert_eq!(stats_eff.effects_pushed_total, (MAX_BEHAVIOR_EFFECTS + 30) as u64);
    assert_eq!(stats_eff.effects_dropped_total, 30);
    assert_eq!(bridge.effects_dropped_total(), 30);

    // Non-finite / negative dt rejected cleanly without mutating queues.
    assert!(bridge.tick(&mut vm, f32::NAN).is_err());
    assert!(bridge.tick(&mut vm, -0.5).is_err());

    // Reset clears all queues, missions, providers, and drop counters cleanly.
    bridge.reset_runtime_state();
    let cleared = bridge.queue_stats();
    assert_eq!(cleared.pending_events, 0);
    assert_eq!(cleared.pending_effects, 0);
    assert_eq!(cleared.events_pushed_total, 0);
    assert_eq!(cleared.events_dropped_total, 0);
    assert_eq!(cleared.effects_pushed_total, 0);
    assert_eq!(cleared.effects_dropped_total, 0);
    assert!(bridge.registered_missions().is_empty());
    assert_eq!(bridge.behavior_provider_count(), 0);

    let _ = std::fs::remove_dir_all(&dir);
}

// =================================================================================================
// 5. Optional 4-Map Real-Install Audit (`#[ignore = "requires local BL2 install"]`)
// =================================================================================================

fn discover_bl2_cooked_dir() -> Option<PathBuf> {
    let env_vars = [
        "OW_COOKED_DIR",
        "BL2_COOKED",
        "OW_BL2_ROOT",
        "OPENWILLOW_BL2",
        "BL2_ROOT",
        "OW_GAME_DIR",
        "BL2_GAME_DIR",
    ];
    let mut roots: Vec<PathBuf> = env_vars
        .iter()
        .filter_map(std::env::var_os)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .collect();
    roots.push(PathBuf::from("/mnt/games/SteamLibrary/steamapps/common/Borderlands 2"));
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        roots.push(home.join(".local/share/Steam/steamapps/common/Borderlands 2"));
        roots.push(home.join(".steam/steam/steamapps/common/Borderlands 2"));
    }
    roots.push(PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"));

    for root in roots {
        for candidate in [
            root.clone(),
            root.join("WillowGame/CookedPCConsole"),
            root.join("steamassets/willowgame/cookedpcconsole"),
        ] {
            if candidate.join("Glacial_P.upk").is_file() || candidate.join("glacial_p.upk").is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn _verify_package_readable(cooked: &Path, map_stem: &str) -> bool {
    let filename = format!("{map_stem}.upk");
    ow_core::install::resolve(cooked, &filename)
        .ok()
        .flatten()
        .and_then(|p| Package::load(&p).ok())
        .is_some()
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_4map_kismet_matinee_load_tick_and_reset_audit() {
    let cooked = discover_bl2_cooked_dir().expect("local BL2 CookedPCConsole not found");
    let maps = ["Glacial_P", "SouthernShelf_P", "Ice_P", "Sanctuary_P"];

    for map in maps {
        assert!(_verify_package_readable(&cooked, map), "{map}.upk must be readable");
        let (mut world, summary) = build_installed(cooked.clone(), map.to_string(), ParityMode::Off)
            .unwrap_or_else(|e| panic!("build_installed({map}): {e}"));

        // Run 14 normal 60 Hz ticks + 1 simulated 0.5s frame hitch tick.
        for i in 0..15 {
            let dt = if i == 10 { 0.5 } else { 1.0 / 60.0 };
            world
                .tick(dt)
                .unwrap_or_else(|e| panic!("{map} tick {i} (dt={dt}) failed: {e}"));
            let out = take_kismet_frame_outputs(&world.vm);
            if let Some(fade) = &out.camera_fade {
                assert!(fade.alpha.is_finite(), "{map} camera_fade alpha must stay finite");
            }
        }

        let kismet = kismet_runtime_of(&world.vm).expect("KismetRuntime must be installed in Off mode");
        {
            let rt = kismet.borrow();
            assert!(rt.now().is_finite() && rt.now() > 0.7, "{map} kismet clock did not advance");
            let mat = rt.matinee();
            let mat_ref = mat.borrow();
            for &op in mat_ref.op_order() {
                if let Some(st) = mat_ref.op_state(op) {
                    assert!(
                        st.position.is_finite() && st.interp_length.is_finite(),
                        "{map} Matinee op {op:?} has non-finite position/length"
                    );
                }
            }
            eprintln!(
                "[wave26-4map-audit] {map}: levels={} kismet_seqs={} kismet_ops={} matinee_ops={} impulses={} pulse_cap_hits={} depth_cap_hits={}",
                summary.levels.len(),
                rt.indexed_sequences().len(),
                rt.indexed_ops().len(),
                mat_ref.op_count(),
                rt.diagnostics().impulses_executed,
                rt.op_pulse_cap_hits(),
                rt.dispatch_depth_cap_hits(),
            );
        }

        // Verify clean reset_runtime_state() on each real map.
        assert!(reset_kismet_runtime_state(&world.vm));
        {
            let rt = kismet.borrow();
            assert_eq!(rt.now(), 0.0, "{map} reset_runtime_state must zero clock");
            assert_eq!(rt.diagnostics().impulses_executed, 0, "{map} reset_runtime_state must zero diagnostics");
            assert_eq!(rt.matinee().borrow().active_op_count(), 0, "{map} reset_runtime_state must deactivate Matinee ops");
        }
    }
}
