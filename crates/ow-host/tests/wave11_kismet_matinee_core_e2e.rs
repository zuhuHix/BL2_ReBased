//! Wave 11 (`w11-kismet-core`) E2E verification & real-install 4-map Kismet/Matinee op census.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//! - Non-ignored tests use 100% synthetic fixtures (`AGENTS.md` Rule 9).
//! - The `#[ignore = "requires local BL2 install"]` test reads the user's local BL2 install read-only
//!   at runtime with zero game payloads stored in the repository (`AGENTS.md` Rule 1).
//! - All host Kismet/Matinee/MissionBridge behaviors remain `UNVERIFIED` against `Borderlands2.exe`.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;

use ow_attr::AttributeSystem;
use ow_core::units::Rotator;
use ow_core::ParityMode;
use ow_defs::DefStore;
use ow_host::world::kismet_runtime::{KismetRuntime, kismet_runtime_of, take_frame_outputs};
use ow_host::world::matinee::{
    Input as MatineeInput, MatineeRuntime, MatineeSkipReason, Start, eval_look_at_rotator,
};
use ow_host::world::mission_bridge::{
    DiscoveredMissionAsset, MAX_SKIPPED_SAMPLES, MissionBridgeSkipReason, MissionDiscoveryReport,
    WorldMissionBridge,
};
use ow_host::world::{build_installed, take_kismet_frame_outputs};
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_package::package::Package;
use ow_package::props::{NoArrayTypes, PropValue, read_tagged};
use ow_vm::api::Vm;
use ow_vm::error::VmError;

// =================================================================================================
// Shared Synthetic Schema Helpers
// =================================================================================================

fn define_struct(space: &mut ObjectSpace, path: &str, fields: &[(&str, PropKind)]) -> StructId {
    let decls = fields
        .iter()
        .map(|(n, k)| PropertyDecl::new(space.names.intern(n), k.clone()))
        .collect();
    space
        .classes
        .define_struct(path, None, decls)
        .expect("define struct")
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
    space
        .classes
        .define(path, parent, decls)
        .expect("define class")
}

fn set_prop(vm: &mut Vm, o: ObjRef, name: &str, v: Value) {
    let cls = vm.space.heap.get(o).expect("obj").class;
    let p = vm.space.prop(cls, name).expect("prop");
    vm.space.write(o, PropAddr::scalar(p), v).expect("write");
}

fn get_prop(vm: &Vm, o: ObjRef, name: &str) -> Value {
    let cls = vm.space.heap.get(o).expect("obj").class;
    let p = vm.space.prop(cls, name).expect("prop");
    vm.space.read(o, PropAddr::scalar(p)).expect("read").clone()
}

fn read_vec3(vm: &Vm, o: ObjRef, name: &str) -> [f32; 3] {
    let v = get_prop(vm, o, name);
    let s = v.as_struct().expect("vec struct");
    let layout = vm.space.classes.struct_layout(s.ty).expect("layout");
    let mut out = [0.0f32; 3];
    for (i, axis) in ["X", "Y", "Z"].iter().enumerate() {
        let id = vm.space.names.find(axis).expect("axis");
        let (entry, _) = layout.field(id).expect("field");
        let Value::Float(f) = s.fields[entry as usize] else { panic!("expected float"); };
        out[i] = f;
    }
    out
}

fn read_rot(vm: &Vm, o: ObjRef, name: &str) -> Rotator {
    let v = get_prop(vm, o, name);
    let s = v.as_struct().expect("rot struct");
    let layout = vm.space.classes.struct_layout(s.ty).expect("layout");
    let mut out = [0i32; 3];
    for (i, axis) in ["Pitch", "Yaw", "Roll"].iter().enumerate() {
        let id = vm.space.names.find(axis).expect("axis");
        let (entry, _) = layout.field(id).expect("field");
        let Value::Int(n) = s.fields[entry as usize] else { panic!("expected int"); };
        out[i] = n;
    }
    Rotator::new(out[0], out[1], out[2])
}

struct KismetSchema {
    vec_ty: StructId,
    rot_ty: StructId,
    in_link_ty: StructId,
    out_target_ty: StructId,
    out_link_ty: StructId,
    var_link_ty: StructId,
    obj_cls: ClassId,
    actor_cls: ClassId,
    seq_cls: ClassId,
    seq_op_cls: ClassId,
    var_int_cls: ClassId,
    var_float_cls: ClassId,
    var_str_cls: ClassId,
    var_obj_cls: ClassId,
    var_obj_list_cls: ClassId,
    log_cls: ClassId,
}

fn make_kismet_vm() -> (Vm, KismetSchema) {
    let mut space = ObjectSpace::new();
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
    let in_link_ty = define_struct(
        &mut space,
        "Engine.SequenceOp.SeqOpInputLink",
        &[
            ("LinkDesc", PropKind::Str),
            ("bDisabled", PropKind::Bool),
            ("ActivateDelay", PropKind::Float),
        ],
    );
    let out_target_ty = define_struct(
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
            ("LinkDesc", PropKind::Str),
            ("bDisabled", PropKind::Bool),
            ("ActivateDelay", PropKind::Float),
            ("Links", PropKind::Array(Box::new(PropKind::Struct(out_target_ty)))),
        ],
    );
    let var_link_ty = define_struct(
        &mut space,
        "Engine.SequenceOp.SeqVarLink",
        &[
            ("LinkDesc", PropKind::Str),
            ("LinkedVariables", PropKind::Array(Box::new(any_obj.clone()))),
        ],
    );

    let actor_cls = define_class(
        &mut space,
        "Engine.Actor",
        Some(obj_cls),
        &[
            ("Location", PropKind::Struct(vec_ty)),
            ("Rotation", PropKind::Struct(rot_ty)),
            ("Velocity", PropKind::Struct(vec_ty)),
            ("Physics", PropKind::Byte { enum_: None }),
            ("bBlockActors", PropKind::Bool),
        ],
    );

    let seq_obj_cls = define_class(
        &mut space,
        "Engine.SequenceObject",
        Some(obj_cls),
        &[("ObjName", PropKind::Str), ("ObjComment", PropKind::Str)],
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
    let seq_var_cls = define_class(
        &mut space,
        "Engine.SequenceVariable",
        Some(seq_obj_cls),
        &[("VarName", PropKind::Name)],
    );
    let var_int_cls = define_class(
        &mut space,
        "Engine.SeqVar_Int",
        Some(seq_var_cls),
        &[("IntValue", PropKind::Int)],
    );
    let var_float_cls = define_class(
        &mut space,
        "Engine.SeqVar_Float",
        Some(seq_var_cls),
        &[("FloatValue", PropKind::Float)],
    );
    let var_str_cls = define_class(
        &mut space,
        "Engine.SeqVar_String",
        Some(seq_var_cls),
        &[("StrValue", PropKind::Str)],
    );
    let var_obj_cls = define_class(
        &mut space,
        "Engine.SeqVar_Object",
        Some(seq_var_cls),
        &[("ObjValue", any_obj.clone())],
    );
    let var_obj_list_cls = define_class(
        &mut space,
        "Engine.SeqVar_ObjectList",
        Some(var_obj_cls),
        &[("ObjList", PropKind::Array(Box::new(any_obj.clone())))],
    );
    let log_cls = define_class(&mut space, "Engine.SeqAct_Log", Some(seq_op_cls), &[]);

    let sys = Rc::new(AttributeSystem::standard().expect("attr sys"));
    let vm = Vm::new(space, DefStore::new_empty(), sys, ParityMode::Off);
    let schema = KismetSchema {
        vec_ty,
        rot_ty,
        in_link_ty,
        out_target_ty,
        out_link_ty,
        var_link_ty,
        obj_cls,
        actor_cls,
        seq_cls,
        seq_op_cls,
        var_int_cls,
        var_float_cls,
        var_str_cls,
        var_obj_cls,
        var_obj_list_cls,
        log_cls,
    };
    (vm, schema)
}

fn mk_vec(vec_ty: StructId, xyz: [f32; 3]) -> Value {
    Value::structure(
        vec_ty,
        vec![
            Value::Float(xyz[0]),
            Value::Float(xyz[1]),
            Value::Float(xyz[2]),
        ],
    )
}

fn mk_rot(rot_ty: StructId, r: Rotator) -> Value {
    Value::structure(
        rot_ty,
        vec![
            Value::Int(r.pitch),
            Value::Int(r.yaw),
            Value::Int(r.roll),
        ],
    )
}

fn mk_in_links(s: &KismetSchema, descs: &[&str]) -> Value {
    Value::array(
        descs
            .iter()
            .map(|d| {
                Value::structure(
                    s.in_link_ty,
                    vec![Value::Str((*d).into()), Value::Bool(false), Value::Float(0.0)],
                )
            })
            .collect(),
    )
}

fn mk_out_links(s: &KismetSchema, outputs: &[(&str, Vec<(ObjRef, i32)>)]) -> Value {
    Value::array(
        outputs
            .iter()
            .map(|(desc, targets)| {
                let links = targets
                    .iter()
                    .map(|&(op, idx)| {
                        Value::structure(
                            s.out_target_ty,
                            vec![Value::Object(Some(op)), Value::Int(idx)],
                        )
                    })
                    .collect();
                Value::structure(
                    s.out_link_ty,
                    vec![
                        Value::Str((*desc).into()),
                        Value::Bool(false),
                        Value::Float(0.0),
                        Value::array(links),
                    ],
                )
            })
            .collect(),
    )
}

fn mk_var_links(s: &KismetSchema, links: &[(&str, Vec<ObjRef>)]) -> Value {
    Value::array(
        links
            .iter()
            .map(|(desc, vars)| {
                Value::structure(
                    s.var_link_ty,
                    vec![
                        Value::Str((*desc).into()),
                        Value::array(vars.iter().map(|&r| Value::Object(Some(r))).collect()),
                    ],
                )
            })
            .collect(),
    )
}

fn make_log_sentinel(vm: &mut Vm, s: &KismetSchema, seq: ObjRef, name: &str, tag: &str) -> ObjRef {
    let op = vm
        .space
        .alloc(s.log_cls, name, Some(seq), Origin::Runtime)
        .expect("alloc log");
    set_prop(vm, op, "ObjComment", Value::Str(tag.into()));
    op
}

// =================================================================================================
// Test 1: Synthetic E2E — Float/Int Math, CompareString, ModifyObjectList, SetPhysics, SetVelocity,
// ToggleGodMode, SetBlockRigidBody
// =================================================================================================

#[test]
fn kismet_math_string_list_physics_velocity_and_state_ops_e2e() {
    let (mut vm, s) = make_kismet_vm();
    let seq = vm
        .space
        .alloc(s.seq_cls, "MainSeq", None, Origin::Runtime)
        .expect("seq");

    // Define op classes
    let cmp_str_cls = define_class(
        &mut vm.space,
        "Engine.SeqCond_CompareString",
        Some(s.seq_op_cls),
        &[("ValueA", PropKind::Str), ("ValueB", PropKind::Str)],
    );
    let add_f_cls = define_class(&mut vm.space, "Engine.SeqAct_AddFloat", Some(s.seq_op_cls), &[]);
    let sub_f_cls = define_class(&mut vm.space, "Engine.SeqAct_SubtractFloat", Some(s.seq_op_cls), &[]);
    let mul_f_cls = define_class(&mut vm.space, "Engine.SeqAct_MultiplyFloat", Some(s.seq_op_cls), &[]);
    let div_f_cls = define_class(&mut vm.space, "Engine.SeqAct_DivideFloat", Some(s.seq_op_cls), &[]);
    let add_i_cls = define_class(&mut vm.space, "Engine.SeqAct_AddInt", Some(s.seq_op_cls), &[]);
    let sub_i_cls = define_class(&mut vm.space, "Engine.SeqAct_SubtractInt", Some(s.seq_op_cls), &[]);
    let mul_i_cls = define_class(&mut vm.space, "Engine.SeqAct_MultiplyInt", Some(s.seq_op_cls), &[]);
    let div_i_cls = define_class(&mut vm.space, "Engine.SeqAct_DivideInt", Some(s.seq_op_cls), &[]);
    let mod_list_cls = define_class(&mut vm.space, "Engine.SeqAct_ModifyObjectList", Some(s.seq_op_cls), &[]);
    let set_phys_cls = define_class(
        &mut vm.space,
        "Engine.SeqAct_SetPhysics",
        Some(s.seq_op_cls),
        &[("NewPhysics", PropKind::Byte { enum_: None })],
    );
    let set_vel_cls = define_class(
        &mut vm.space,
        "Engine.SeqAct_SetVelocity",
        Some(s.seq_op_cls),
        &[
            ("VelocityDir", PropKind::Struct(s.vec_ty)),
            ("VelocityMag", PropKind::Float),
            ("bVelocityRelativeToActorRotation", PropKind::Bool),
        ],
    );
    let god_cls = define_class(&mut vm.space, "Engine.SeqAct_ToggleGodMode", Some(s.seq_op_cls), &[]);
    let block_rb_cls = define_class(&mut vm.space, "Engine.SeqAct_SetBlockRigidBody", Some(s.seq_op_cls), &[]);

    let mut rt = KismetRuntime::new(Rc::new(RefCell::new(MatineeRuntime::default())), None);

    // 1. SeqCond_CompareString (equal & unequal)
    let log_eq = make_log_sentinel(&mut vm, &s, seq, "LogEq", "STR_EQ");
    let log_neq = make_log_sentinel(&mut vm, &s, seq, "LogNeq", "STR_NEQ");
    let str_a = vm.space.alloc(s.var_str_cls, "VarStrA", Some(seq), Origin::Runtime).expect("var");
    let str_b = vm.space.alloc(s.var_str_cls, "VarStrB", Some(seq), Origin::Runtime).expect("var");
    set_prop(&mut vm, str_a, "StrValue", Value::Str("Sanctuary".into()));
    set_prop(&mut vm, str_b, "StrValue", Value::Str("Sanctuary".into()));
    let cmp_op = vm.space.alloc(cmp_str_cls, "CmpStr_0", Some(seq), Origin::Runtime).expect("op");
    set_prop(&mut vm, cmp_op, "VariableLinks", mk_var_links(&s, &[("A", vec![str_a]), ("B", vec![str_b])]));
    set_prop(&mut vm, cmp_op, "OutputLinks", mk_out_links(&s, &[("A == B", vec![(log_eq, 0)]), ("A != B", vec![(log_neq, 0)])]));
    rt.activate_op(&mut vm, cmp_op, 0);
    rt.flush_impulses(&mut vm);
    assert!(vm.log.iter().any(|l| l.contains("STR_EQ")));
    assert!(!vm.log.iter().any(|l| l.contains("STR_NEQ")));

    set_prop(&mut vm, str_b, "StrValue", Value::Str("Glacial".into()));
    rt.activate_op(&mut vm, cmp_op, 0);
    rt.flush_impulses(&mut vm);
    assert!(vm.log.iter().any(|l| l.contains("STR_NEQ")));

    // 2. Float arithmetic (+, -, *, / including divide-by-zero guard)
    let fa = vm.space.alloc(s.var_float_cls, "FA", Some(seq), Origin::Runtime).expect("var");
    let fb = vm.space.alloc(s.var_float_cls, "FB", Some(seq), Origin::Runtime).expect("var");
    let fres = vm.space.alloc(s.var_float_cls, "FRes", Some(seq), Origin::Runtime).expect("var");
    let ires = vm.space.alloc(s.var_int_cls, "IRes", Some(seq), Origin::Runtime).expect("var");
    set_prop(&mut vm, fa, "FloatValue", Value::Float(12.5));
    set_prop(&mut vm, fb, "FloatValue", Value::Float(2.5));
    let flinks = mk_var_links(&s, &[("A", vec![fa]), ("B", vec![fb]), ("FloatResult", vec![fres]), ("IntResult", vec![ires])]);

    for (cls, expected) in [
        (add_f_cls, 15.0_f32),
        (sub_f_cls, 10.0_f32),
        (mul_f_cls, 31.25_f32),
        (div_f_cls, 5.0_f32),
    ] {
        let op = vm.space.alloc(cls, "FMath", Some(seq), Origin::Runtime).expect("op");
        set_prop(&mut vm, op, "VariableLinks", flinks.clone());
        rt.activate_op(&mut vm, op, 0);
        rt.flush_impulses(&mut vm);
        let Value::Float(got) = get_prop(&vm, fres, "FloatValue") else { panic!("expected float"); };
        assert!((got - expected).abs() < 1e-4, "expected {expected}, got {got}");
    }
    // Divide-by-zero float guard -> 0.0 (never NaN/Inf!)
    set_prop(&mut vm, fb, "FloatValue", Value::Float(0.0));
    let div_zero_f = vm.space.alloc(div_f_cls, "FDivZero", Some(seq), Origin::Runtime).expect("op");
    set_prop(&mut vm, div_zero_f, "VariableLinks", flinks);
    rt.activate_op(&mut vm, div_zero_f, 0);
    rt.flush_impulses(&mut vm);
    assert_eq!(get_prop(&vm, fres, "FloatValue"), Value::Float(0.0));

    // 3. Int arithmetic (+, -, *, / including div-by-zero and i32::MIN / -1 overflow guard)
    let ia = vm.space.alloc(s.var_int_cls, "IA", Some(seq), Origin::Runtime).expect("var");
    let ib = vm.space.alloc(s.var_int_cls, "IB", Some(seq), Origin::Runtime).expect("var");
    set_prop(&mut vm, ia, "IntValue", Value::Int(20));
    set_prop(&mut vm, ib, "IntValue", Value::Int(4));
    let ilinks = mk_var_links(&s, &[("A", vec![ia]), ("B", vec![ib]), ("IntResult", vec![ires]), ("FloatResult", vec![fres])]);

    for (cls, expected) in [
        (add_i_cls, 24),
        (sub_i_cls, 16),
        (mul_i_cls, 80),
        (div_i_cls, 5),
    ] {
        let op = vm.space.alloc(cls, "IMath", Some(seq), Origin::Runtime).expect("op");
        set_prop(&mut vm, op, "VariableLinks", ilinks.clone());
        rt.activate_op(&mut vm, op, 0);
        rt.flush_impulses(&mut vm);
        assert_eq!(get_prop(&vm, ires, "IntValue"), Value::Int(expected));
    }
    set_prop(&mut vm, ib, "IntValue", Value::Int(0));
    let idiv0 = vm.space.alloc(div_i_cls, "IDivZero", Some(seq), Origin::Runtime).expect("op");
    set_prop(&mut vm, idiv0, "VariableLinks", ilinks.clone());
    rt.activate_op(&mut vm, idiv0, 0);
    rt.flush_impulses(&mut vm);
    assert_eq!(get_prop(&vm, ires, "IntValue"), Value::Int(0));
    // Saturating i32::MIN / -1 guard
    set_prop(&mut vm, ia, "IntValue", Value::Int(i32::MIN));
    set_prop(&mut vm, ib, "IntValue", Value::Int(-1));
    rt.activate_op(&mut vm, idiv0, 0);
    rt.flush_impulses(&mut vm);
    assert_eq!(get_prop(&vm, ires, "IntValue"), Value::Int(i32::MAX));

    // 4. SeqAct_ModifyObjectList (Add / deduplicate / Remove / Empty + count write)
    let a1 = vm.space.alloc(s.actor_cls, "ActorA", None, Origin::Runtime).expect("actor");
    let a2 = vm.space.alloc(s.actor_cls, "ActorB", None, Origin::Runtime).expect("actor");
    let list_var = vm.space.alloc(s.var_obj_list_cls, "ListVar", Some(seq), Origin::Runtime).expect("list");
    let ref_var = vm.space.alloc(s.var_obj_cls, "RefVar", Some(seq), Origin::Runtime).expect("ref");
    let count_var = vm.space.alloc(s.var_int_cls, "CountVar", Some(seq), Origin::Runtime).expect("cnt");
    set_prop(&mut vm, ref_var, "ObjValue", Value::Object(Some(a1)));
    let mod_op = vm.space.alloc(mod_list_cls, "ModList_0", Some(seq), Origin::Runtime).expect("op");
    set_prop(&mut vm, mod_op, "InputLinks", mk_in_links(&s, &["Add To List", "Remove From List", "Empty List"]));
    set_prop(
        &mut vm,
        mod_op,
        "VariableLinks",
        mk_var_links(
            &s,
            &[
                ("Object List", vec![list_var]),
                ("Object Ref", vec![ref_var]),
                ("List Entries Count", vec![count_var]),
            ],
        ),
    );
    // Add a1 twice (dedup) then add a2 -> count = 2
    rt.activate_op(&mut vm, mod_op, 0);
    rt.activate_op(&mut vm, mod_op, 0);
    rt.flush_impulses(&mut vm);
    assert_eq!(get_prop(&vm, count_var, "IntValue"), Value::Int(1));
    set_prop(&mut vm, ref_var, "ObjValue", Value::Object(Some(a2)));
    rt.activate_op(&mut vm, mod_op, 0);
    rt.flush_impulses(&mut vm);
    assert_eq!(get_prop(&vm, count_var, "IntValue"), Value::Int(2));
    // Remove a2 -> count = 1
    rt.activate_op(&mut vm, mod_op, 1);
    rt.flush_impulses(&mut vm);
    assert_eq!(get_prop(&vm, count_var, "IntValue"), Value::Int(1));
    // Empty List -> count = 0
    rt.activate_op(&mut vm, mod_op, 2);
    rt.flush_impulses(&mut vm);
    assert_eq!(get_prop(&vm, count_var, "IntValue"), Value::Int(0));

    // 5. SeqAct_SetPhysics + SeqAct_SetVelocity (with relative rotation & NaN guard)
    let tgt_var = vm.space.alloc(s.var_obj_cls, "TgtVar", Some(seq), Origin::Runtime).expect("var");
    set_prop(&mut vm, tgt_var, "ObjValue", Value::Object(Some(a1)));
    set_prop(&mut vm, a1, "Rotation", mk_rot(s.rot_ty, Rotator::new(0, 16384, 0))); // +90 deg yaw (+X -> +Y)
    set_prop(&mut vm, a1, "Velocity", mk_vec(s.vec_ty, [0.0; 3]));

    let phys_op = vm.space.alloc(set_phys_cls, "SetPhys_0", Some(seq), Origin::Runtime).expect("op");
    set_prop(&mut vm, phys_op, "NewPhysics", Value::Byte(2)); // PHYS_Falling
    set_prop(&mut vm, phys_op, "VariableLinks", mk_var_links(&s, &[("Target", vec![tgt_var])]));
    rt.activate_op(&mut vm, phys_op, 0);
    rt.flush_impulses(&mut vm);
    assert_eq!(get_prop(&vm, a1, "Physics"), Value::Byte(2));

    let vel_op = vm.space.alloc(set_vel_cls, "SetVel_0", Some(seq), Origin::Runtime).expect("op");
    set_prop(&mut vm, vel_op, "VelocityDir", mk_vec(s.vec_ty, [1.0, 0.0, 0.0]));
    set_prop(&mut vm, vel_op, "VelocityMag", Value::Float(250.0));
    set_prop(&mut vm, vel_op, "bVelocityRelativeToActorRotation", Value::Bool(true));
    set_prop(&mut vm, vel_op, "VariableLinks", mk_var_links(&s, &[("Target", vec![tgt_var])]));
    rt.activate_op(&mut vm, vel_op, 0);
    rt.flush_impulses(&mut vm);
    let vy = read_vec3(&vm, a1, "Velocity");
    assert!(vy[0].abs() < 1e-2 && (vy[1] - 250.0).abs() < 1e-2 && vy[2].abs() < 1e-2, "vel={vy:?}");

    // NaN velocity magnitude must not corrupt existing Velocity
    set_prop(&mut vm, vel_op, "VelocityMag", Value::Float(f32::NAN));
    rt.activate_op(&mut vm, vel_op, 0);
    rt.flush_impulses(&mut vm);
    let vel_after_nan = read_vec3(&vm, a1, "Velocity");
    assert!((vel_after_nan[1] - 250.0).abs() < 1e-2);

    // 6. SeqAct_ToggleGodMode + SeqAct_SetBlockRigidBody
    let god_op = vm.space.alloc(god_cls, "God_0", Some(seq), Origin::Runtime).expect("op");
    set_prop(&mut vm, god_op, "InputLinks", mk_in_links(&s, &["Enable", "Disable", "Toggle"]));
    rt.activate_op(&mut vm, god_op, 0);
    rt.flush_impulses(&mut vm);
    assert_eq!(rt.god_mode(), Some(true));
    rt.activate_op(&mut vm, god_op, 2);
    rt.flush_impulses(&mut vm);
    assert_eq!(rt.god_mode(), Some(false));

    let rb_op = vm.space.alloc(block_rb_cls, "RB_0", Some(seq), Origin::Runtime).expect("op");
    set_prop(&mut vm, rb_op, "InputLinks", mk_in_links(&s, &["Turn On", "Turn Off"]));
    set_prop(&mut vm, rb_op, "VariableLinks", mk_var_links(&s, &[("Target", vec![tgt_var])]));
    rt.activate_op(&mut vm, rb_op, 1);
    rt.flush_impulses(&mut vm);
    assert_eq!(get_prop(&vm, a1, "bBlockActors"), Value::Bool(false));

    let out = rt.take_frame_outputs();
    assert_eq!(out.god_mode, Some(false));
    assert_eq!(out.collision_toggles.len(), 1);
    assert!(!out.collision_toggles[0].enabled);
    assert!(
        out.diagnostics.unhandled_op_classes.is_empty(),
        "expected 0 unhandled ops, got {:?}",
        out.diagnostics.unhandled_op_classes
    );
}

// =================================================================================================
// Test 2: Synthetic E2E — All 4-Map Census Top-Frequency Kismet Ops (AI, Material, Movie, Shake,
// Challenge, Elevator, Switch, Language, Attribute, Presentation No-Ops)
// =================================================================================================

#[test]
fn kismet_four_map_census_top_ops_emit_structured_commands_with_zero_unhandled() {
    let (mut vm, s) = make_kismet_vm();
    let any_obj = PropKind::Object { class: s.obj_cls };
    let seq = vm.space.alloc(s.seq_cls, "CensusSeq", None, Origin::Runtime).expect("seq");
    let actor = vm.space.alloc(s.actor_cls, "TargetPawn", None, Origin::Runtime).expect("actor");
    let tgt_var = vm.space.alloc(s.var_obj_cls, "TgtVar", Some(seq), Origin::Runtime).expect("var");
    set_prop(&mut vm, tgt_var, "ObjValue", Value::Object(Some(actor)));

    let mat_scalar_cls = define_class(
        &mut vm.space,
        "Engine.SeqAct_SetMatInstScalarParam",
        Some(s.seq_op_cls),
        &[
            ("ParamName", PropKind::Name),
            ("ScalarValue", PropKind::Float),
            ("MatInst", any_obj.clone()),
        ],
    );
    let bink_cls = define_class(
        &mut vm.space,
        "WillowGame.SeqAct_PlayBinkMovie",
        Some(s.seq_op_cls),
        &[("MovieName", PropKind::Str)],
    );
    let movie_tex_cls = define_class(&mut vm.space, "Engine.SeqAct_ControlMovieTexture", Some(s.seq_op_cls), &[]);
    let shake_cls = define_class(
        &mut vm.space,
        "GearboxFramework.GearboxSeqAct_CameraShake",
        Some(s.seq_op_cls),
        &[("Scale", PropKind::Float)],
    );
    let cam_anim_cls = define_class(
        &mut vm.space,
        "Engine.SeqAct_PlayCameraAnim",
        Some(s.seq_op_cls),
        &[("Scale", PropKind::Float)],
    );
    let challenge_cls = define_class(
        &mut vm.space,
        "WillowGame.SeqAct_SetChallengeCompleted",
        Some(s.seq_op_cls),
        &[("ChallengeName", PropKind::Str)],
    );
    let physx_cls = define_class(&mut vm.space, "Engine.SeqAct_PhysXSwitch", Some(s.seq_op_cls), &[]);
    let lang_cls = define_class(&mut vm.space, "GearboxFramework.SeqCond_GetLanguage", Some(s.seq_op_cls), &[]);
    let attr_cls = define_class(
        &mut vm.space,
        "WillowGame.SeqAct_GetAttributeValue",
        Some(s.seq_op_cls),
        &[("DefaultValue", PropKind::Float)],
    );

    let mut rt = KismetRuntime::new(Rc::new(RefCell::new(MatineeRuntime::default())), None);

    // 1. SetMatInstScalarParam
    let mat_op = vm.space.alloc(mat_scalar_cls, "MatScalar_0", Some(seq), Origin::Runtime).expect("op");
    let glow_nm = vm.space.names.intern("EmissiveGlow");
    set_prop(&mut vm, mat_op, "ParamName", Value::Name(glow_nm));
    set_prop(&mut vm, mat_op, "ScalarValue", Value::Float(0.75));
    set_prop(&mut vm, mat_op, "VariableLinks", mk_var_links(&s, &[("Target", vec![tgt_var])]));
    rt.activate_op(&mut vm, mat_op, 0);

    // 2. SeqAct_PlayBinkMovie (fires BOTH Out and Finished!)
    let bink_out = make_log_sentinel(&mut vm, &s, seq, "BinkOut", "BINK_OUT");
    let bink_fin = make_log_sentinel(&mut vm, &s, seq, "BinkFin", "BINK_FIN");
    let bink_op = vm.space.alloc(bink_cls, "PlayBink_0", Some(seq), Origin::Runtime).expect("op");
    set_prop(&mut vm, bink_op, "MovieName", Value::Str("SynthIntro.bik".into()));
    set_prop(
        &mut vm,
        bink_op,
        "OutputLinks",
        mk_out_links(&s, &[("Out", vec![(bink_out, 0)]), ("Finished", vec![(bink_fin, 0)])]),
    );
    rt.activate_op(&mut vm, bink_op, 0);

    // 3. ControlMovieTexture
    let mtex_op = vm.space.alloc(movie_tex_cls, "MovieTex_0", Some(seq), Origin::Runtime).expect("op");
    set_prop(&mut vm, mtex_op, "InputLinks", mk_in_links(&s, &["Play"]));
    rt.activate_op(&mut vm, mtex_op, 0);

    // 4. CameraShake + PlayCameraAnim (with negative/NaN scale guard)
    let shake_op = vm.space.alloc(shake_cls, "Shake_0", Some(seq), Origin::Runtime).expect("op");
    set_prop(&mut vm, shake_op, "Scale", Value::Float(2.5));
    set_prop(&mut vm, shake_op, "VariableLinks", mk_var_links(&s, &[("Target", vec![tgt_var])]));
    rt.activate_op(&mut vm, shake_op, 0);

    let cam_op = vm.space.alloc(cam_anim_cls, "CamAnim_0", Some(seq), Origin::Runtime).expect("op");
    set_prop(&mut vm, cam_op, "Scale", Value::Float(f32::NAN));
    rt.activate_op(&mut vm, cam_op, 0);

    // 5. Challenge + Elevator
    let chal_op = vm.space.alloc(challenge_cls, "Chal_0", Some(seq), Origin::Runtime).expect("op");
    set_prop(&mut vm, chal_op, "ChallengeName", Value::Str("Synth_Challenge_1".into()));
    rt.activate_op(&mut vm, chal_op, 0);

    let elev_cls = define_class(&mut vm.space, "WillowGame.WillowSeqAct_ElevatorFinished", Some(s.seq_op_cls), &[]);
    let elev_op = vm.space.alloc(elev_cls, "Elev_0", Some(seq), Origin::Runtime).expect("op");
    rt.activate_op(&mut vm, elev_op, 0);

    // 6. PhysXSwitch -> Low, GetLanguage -> INT, GetAttributeValue -> writes float/int var
    let physx_low = make_log_sentinel(&mut vm, &s, seq, "PhysXLow", "PHYSX_LOW");
    let physx_op = vm.space.alloc(physx_cls, "PhysX_0", Some(seq), Origin::Runtime).expect("op");
    set_prop(&mut vm, physx_op, "OutputLinks", mk_out_links(&s, &[("High", vec![]), ("Low", vec![(physx_low, 0)])]));
    rt.activate_op(&mut vm, physx_op, 0);

    let lang_int = make_log_sentinel(&mut vm, &s, seq, "LangInt", "LANG_INT");
    let lang_op = vm.space.alloc(lang_cls, "Lang_0", Some(seq), Origin::Runtime).expect("op");
    set_prop(&mut vm, lang_op, "OutputLinks", mk_out_links(&s, &[("FRA", vec![]), ("INT", vec![(lang_int, 0)])]));
    rt.activate_op(&mut vm, lang_op, 0);

    let attr_out_f = vm.space.alloc(s.var_float_cls, "AttrF", Some(seq), Origin::Runtime).expect("var");
    let attr_op = vm.space.alloc(attr_cls, "Attr_0", Some(seq), Origin::Runtime).expect("op");
    set_prop(&mut vm, attr_op, "DefaultValue", Value::Float(42.0));
    set_prop(&mut vm, attr_op, "VariableLinks", mk_var_links(&s, &[("Float Value", vec![attr_out_f])]));
    rt.activate_op(&mut vm, attr_op, 0);

    // 7. All remaining AI & presentation/world ops from 4-map census
    let extra_classes = [
        "WillowGame.WillowSeqAct_AIProvoke",
        "WillowGame.WillowSeqAct_AICombatVolume",
        "Engine.SeqAct_AIAbortMoveToActor",
        "WillowGame.WillowSeqAct_AILookAt",
        "WillowGame.WillowSeqAct_AISetItemTossTarget",
        "WillowGame.WillowSeqAct_ExitVehicle",
        "WillowGame.WillowSeqAct_InterpPawn",
        "Engine.SeqAct_ForceFeedback",
        "WillowGame.WillowSeqAct_TurnOffCombatMusic",
        "Engine.SeqAct_SetMaterial",
        "Engine.SeqAct_SetParticleSysParam",
        "Engine.SeqAct_ConsoleCommand",
        "Engine.SeqAct_LevelVisibility",
        "GearboxFramework.SeqAct_AllPlayersInVolume",
    ];
    for (i, path) in extra_classes.iter().enumerate() {
        let cls = define_class(&mut vm.space, path, Some(s.seq_op_cls), &[]);
        let op = vm
            .space
            .alloc(cls, &format!("ExtraOp_{i}"), Some(seq), Origin::Runtime)
            .expect("op");
        set_prop(&mut vm, op, "VariableLinks", mk_var_links(&s, &[("Target", vec![tgt_var])]));
        rt.activate_op(&mut vm, op, 0);
    }

    rt.flush_impulses(&mut vm);
    let out = rt.take_frame_outputs();

    assert_eq!(out.material_scalar_cmds.len(), 1);
    assert_eq!(out.material_scalar_cmds[0].param_name, "EmissiveGlow");
    assert!((out.material_scalar_cmds[0].value - 0.75).abs() < 1e-5);
    assert_eq!(out.movie_cmds.len(), 2);
    assert!(
        out.movie_cmds
            .iter()
            .any(|m| m.movie_name.as_deref() == Some("SynthIntro.bik")),
        "expected PlayBinkMovie command for SynthIntro.bik, got {:?}",
        out.movie_cmds
    );
    assert!(vm.log.iter().any(|l| l.contains("BINK_OUT")));
    assert!(vm.log.iter().any(|l| l.contains("BINK_FIN")));
    assert!(vm.log.iter().any(|l| l.contains("PHYSX_LOW")));
    assert!(vm.log.iter().any(|l| l.contains("LANG_INT")));
    assert_eq!(get_prop(&vm, attr_out_f, "FloatValue"), Value::Float(42.0));
    assert_eq!(out.camera_shake_cmds.len(), 2);
    assert!(
        out.camera_shake_cmds
            .iter()
            .any(|c| c.op_name == "Shake_0" && (c.scale - 2.5).abs() < 1e-5),
        "{:?}",
        out.camera_shake_cmds
    );
    assert!(
        out.camera_shake_cmds
            .iter()
            .any(|c| c.op_name == "CamAnim_0" && (c.scale - 1.0).abs() < 1e-5),
        "NaN scale must sanitize to 1.0: {:?}",
        out.camera_shake_cmds
    );
    assert_eq!(out.mission_cmds.len(), 1);
    assert_eq!(out.mission_cmds[0].action, "SetChallengeCompleted");
    assert_eq!(out.door_cmds.len(), 1);
    assert_eq!(out.door_cmds[0].action, "ElevatorFinished");
    assert_eq!(out.ai_cmds.len(), 7, "all 7 AI ops must emit KismetAiCommand");
    assert!(
        out.diagnostics.unhandled_op_classes.is_empty(),
        "all census ops must be handled, got {:?}",
        out.diagnostics.unhandled_op_classes
    );
}

// =================================================================================================
// Test 3: Synthetic E2E — Matinee `IMR_LookAtGroup` Look-At Evaluation, Zero/NaN Guards &
// `MatineeSkipReason` Breakdown Counters
// =================================================================================================

#[test]
fn matinee_look_at_rotator_math_and_degenerate_guards() {
    // +X forward -> pitch=0, yaw=0
    assert_eq!(eval_look_at_rotator([0.0, 0.0, 0.0], [100.0, 0.0, 0.0]), Some(Rotator::new(0, 0, 0)));
    // +Y right -> pitch=0, yaw=+16384 (+90 deg)
    assert_eq!(eval_look_at_rotator([0.0, 0.0, 0.0], [0.0, 100.0, 0.0]), Some(Rotator::new(0, 16384, 0)));
    // -Y left -> pitch=0, yaw=-16384 (-90 deg)
    assert_eq!(eval_look_at_rotator([0.0, 0.0, 0.0], [0.0, -100.0, 0.0]), Some(Rotator::new(0, -16384, 0)));
    // Straight up (+Z) -> pitch=+16384 (+90 deg)
    let up = eval_look_at_rotator([10.0, 20.0, 0.0], [10.0, 20.0, 50.0]).expect("straight up");
    assert_eq!(up.pitch, 16384);
    assert_eq!(up.roll, 0);
    // Straight down (-Z) -> pitch=-16384 (-90 deg)
    let down = eval_look_at_rotator([10.0, 20.0, 50.0], [10.0, 20.0, 0.0]).expect("straight down");
    assert_eq!(down.pitch, -16384);
    // +45 deg yaw & +45 deg pitch (dx=100, dy=100 -> horiz=141.421356, dz=141.421356)
    let diag = eval_look_at_rotator([0.0, 0.0, 0.0], [100.0, 100.0, 141.42136]).expect("diag");
    assert!((diag.yaw - 8192).abs() <= 2, "yaw={}", diag.yaw);
    assert!((diag.pitch - 8192).abs() <= 2, "pitch={}", diag.pitch);

    // Zero-length, sub-epsilon, NaN, and Inf guards must all return None cleanly
    assert_eq!(eval_look_at_rotator([5.0, 5.0, 5.0], [5.0, 5.0, 5.0]), None);
    assert_eq!(eval_look_at_rotator([0.0, 0.0, 0.0], [1e-8, 0.0, 0.0]), None);
    assert_eq!(eval_look_at_rotator([f32::NAN, 0.0, 0.0], [10.0, 0.0, 0.0]), None);
    assert_eq!(eval_look_at_rotator([0.0, 0.0, 0.0], [f32::INFINITY, 0.0, 0.0]), None);
    assert_eq!(eval_look_at_rotator([f32::NEG_INFINITY, 0.0, 0.0], [0.0, 1.0, 0.0]), None);
}

#[test]
fn matinee_imr_look_at_group_runtime_and_structured_skip_reasons_e2e() {
    let mut space = ObjectSpace::new();
    let mode_enum = space
        .classes
        .define_enum(
            "Core.Object.EInterpCurveMode",
            ["CIM_Linear", "CIM_CurveAuto", "CIM_Constant", "CIM_CurveUser", "CIM_CurveBreak", "CIM_CurveAutoClamped"]
                .into_iter()
                .map(|s| space.names.intern(s))
                .collect(),
        )
        .expect("mode enum");
    let frame_enum = space
        .classes
        .define_enum(
            "Engine.InterpTrackMove.EInterpTrackMoveFrame",
            ["IMF_World", "IMF_RelativeToInitial"].into_iter().map(|s| space.names.intern(s)).collect(),
        )
        .expect("frame enum");
    let rot_enum = space
        .classes
        .define_enum(
            "Engine.InterpTrackMove.EInterpTrackMoveRotMode",
            ["IMR_Keyframed", "IMR_LookAtGroup", "IMR_Ignore"].into_iter().map(|s| space.names.intern(s)).collect(),
        )
        .expect("rot enum");

    let obj_cls = define_class(&mut space, "Core.Object", None, &[]);
    let any_obj = PropKind::Object { class: obj_cls };
    let vec_ty = define_struct(&mut space, "Core.Object.Vector", &[("X", PropKind::Float), ("Y", PropKind::Float), ("Z", PropKind::Float)]);
    let rot_ty = define_struct(&mut space, "Core.Object.Rotator", &[("Pitch", PropKind::Int), ("Yaw", PropKind::Int), ("Roll", PropKind::Int)]);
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
    let vcv_ty = define_struct(&mut space, "Core.Object.InterpCurveVector", &[("Points", PropKind::Array(Box::new(PropKind::Struct(vpt_ty))))]);
    let var_link_ty = define_struct(&mut space, "Engine.SequenceOp.SeqVarLink", &[("LinkDesc", PropKind::Str), ("LinkedVariables", PropKind::Array(Box::new(any_obj.clone())))]);
    let cut_ty = define_struct(&mut space, "Engine.Object.DirectorTrackCut", &[("Time", PropKind::Float), ("TransitionTime", PropKind::Float), ("TargetCamGroup", PropKind::Name)]);

    let actor_cls = define_class(&mut space, "Engine.Actor", Some(obj_cls), &[("Location", PropKind::Struct(vec_ty)), ("Rotation", PropKind::Struct(rot_ty))]);
    let cam_cls = define_class(&mut space, "Engine.CameraActor", Some(actor_cls), &[("FOVAngle", PropKind::Float)]);
    let op_cls = define_class(
        &mut space,
        "Engine.SeqAct_Interp",
        Some(obj_cls),
        &[
            ("Position", PropKind::Float),
            ("PlayRate", PropKind::Float),
            ("bIsPlaying", PropKind::Bool),
            ("bPaused", PropKind::Bool),
            ("bReversePlayback", PropKind::Bool),
            ("bLooping", PropKind::Bool),
            ("bIsSkipped", PropKind::Bool),
            ("bInterpForPathBuilding", PropKind::Bool),
            ("VariableLinks", PropKind::Array(Box::new(PropKind::Struct(var_link_ty)))),
        ],
    );
    let data_cls = define_class(&mut space, "Engine.InterpData", Some(obj_cls), &[("InterpLength", PropKind::Float), ("InterpGroups", PropKind::Array(Box::new(any_obj.clone())))]);
    let group_cls = define_class(&mut space, "Engine.InterpGroup", Some(obj_cls), &[("GroupName", PropKind::Name), ("InterpTracks", PropKind::Array(Box::new(any_obj.clone())))]);
    let dir_group_cls = define_class(&mut space, "Engine.InterpGroupDirector", Some(group_cls), &[]);
    let dir_track_cls = define_class(&mut space, "Engine.InterpTrackDirector", Some(obj_cls), &[("CutTrack", PropKind::Array(Box::new(PropKind::Struct(cut_ty))))]);
    let move_cls = define_class(
        &mut space,
        "Engine.InterpTrackMove",
        Some(obj_cls),
        &[
            ("PosTrack", PropKind::Struct(vcv_ty)),
            ("EulerTrack", PropKind::Struct(vcv_ty)),
            ("MoveFrame", PropKind::Byte { enum_: Some(frame_enum) }),
            ("RotMode", PropKind::Byte { enum_: Some(rot_enum) }),
            ("LookAtGroupName", PropKind::Name),
            ("SubTracks", PropKind::Array(Box::new(any_obj.clone()))),
        ],
    );
    let facefx_cls = define_class(&mut space, "Engine.InterpTrackFaceFX", Some(obj_cls), &[]);
    let var_obj_cls = define_class(&mut space, "Engine.SeqVar_Object", Some(obj_cls), &[("ObjValue", any_obj.clone())]);

    let sys = Rc::new(AttributeSystem::standard().expect("attr sys"));
    let mut vm = Vm::new(space, DefStore::new_empty(), sys, ParityMode::Off);

    let mk_vcurve = |keys: &[(f32, [f32; 3])]| {
        let pts = keys
            .iter()
            .map(|&(t, v)| {
                Value::structure(
                    vpt_ty,
                    vec![
                        Value::Float(t),
                        mk_vec(vec_ty, v),
                        mk_vec(vec_ty, [0.0; 3]),
                        mk_vec(vec_ty, [0.0; 3]),
                        Value::Byte(0),
                    ],
                )
            })
            .collect();
        Value::structure(vcv_ty, vec![Value::array(pts)])
    };
    let mk_vlink = |desc: &str, vars: Vec<ObjRef>| {
        Value::structure(
            var_link_ty,
            vec![
                Value::Str(desc.into()),
                Value::array(vars.into_iter().map(|r| Value::Object(Some(r))).collect()),
            ],
        )
    };

    // --- Part A: Live IMR_LookAtGroup camera tracking a moving target group ---
    let cam = vm.space.alloc(cam_cls, "LookAtCam", None, Origin::Runtime).expect("cam");
    set_prop(&mut vm, cam, "Location", mk_vec(vec_ty, [0.0, 0.0, 0.0]));
    set_prop(&mut vm, cam, "Rotation", mk_rot(rot_ty, Rotator::new(0, 0, 0)));
    set_prop(&mut vm, cam, "FOVAngle", Value::Float(60.0));

    let target = vm.space.alloc(actor_cls, "TargetActor", None, Origin::Runtime).expect("target");
    set_prop(&mut vm, target, "Location", mk_vec(vec_ty, [100.0, 0.0, 0.0]));
    set_prop(&mut vm, target, "Rotation", mk_rot(rot_ty, Rotator::new(0, 0, 0)));

    let cam_grp_nm = vm.space.names.intern("Camera");
    let tgt_grp_nm = vm.space.names.intern("TargetGroup");
    let dir_grp_nm = vm.space.names.intern("DirGroup");

    // Camera stays at [0,0,0] while TargetGroup moves from [100,0,0] at t=0 -> [0,100,0] at t=1 -> [0,0,0] (coincident!) at t=2.
    let cam_move = vm.space.alloc(move_cls, "Move_Cam", None, Origin::Runtime).expect("move");
    set_prop(&mut vm, cam_move, "PosTrack", mk_vcurve(&[(0.0, [0.0, 0.0, 0.0]), (2.0, [0.0, 0.0, 0.0])]));
    set_prop(&mut vm, cam_move, "EulerTrack", mk_vcurve(&[(0.0, [0.0; 3])]));
    set_prop(&mut vm, cam_move, "MoveFrame", Value::Byte(0));
    set_prop(&mut vm, cam_move, "RotMode", Value::Byte(1)); // IMR_LookAtGroup
    set_prop(&mut vm, cam_move, "LookAtGroupName", Value::Name(tgt_grp_nm));

    let tgt_move = vm.space.alloc(move_cls, "Move_Tgt", None, Origin::Runtime).expect("move");
    set_prop(
        &mut vm,
        tgt_move,
        "PosTrack",
        mk_vcurve(&[(0.0, [100.0, 0.0, 0.0]), (1.0, [0.0, 100.0, 0.0]), (2.0, [0.0, 0.0, 0.0])]),
    );
    set_prop(&mut vm, tgt_move, "EulerTrack", mk_vcurve(&[(0.0, [0.0; 3])]));
    set_prop(&mut vm, tgt_move, "MoveFrame", Value::Byte(0));
    set_prop(&mut vm, tgt_move, "RotMode", Value::Byte(0));

    let dir_t = vm.space.alloc(dir_track_cls, "Dir_0", None, Origin::Runtime).expect("dir");
    set_prop(
        &mut vm,
        dir_t,
        "CutTrack",
        Value::array(vec![Value::structure(cut_ty, vec![Value::Float(0.0), Value::Float(0.0), Value::Name(cam_grp_nm)])]),
    );

    let dir_grp = vm.space.alloc(dir_group_cls, "DirGrp", None, Origin::Runtime).expect("grp");
    set_prop(&mut vm, dir_grp, "GroupName", Value::Name(dir_grp_nm));
    set_prop(&mut vm, dir_grp, "InterpTracks", Value::array(vec![Value::Object(Some(dir_t))]));

    let cam_grp = vm.space.alloc(group_cls, "CamGrp", None, Origin::Runtime).expect("grp");
    set_prop(&mut vm, cam_grp, "GroupName", Value::Name(cam_grp_nm));
    set_prop(&mut vm, cam_grp, "InterpTracks", Value::array(vec![Value::Object(Some(cam_move))]));

    // TargetGroup placed AFTER CamGrp to verify deferred post-move LookAt resolution!
    let tgt_grp = vm.space.alloc(group_cls, "TgtGrp", None, Origin::Runtime).expect("grp");
    set_prop(&mut vm, tgt_grp, "GroupName", Value::Name(tgt_grp_nm));
    set_prop(&mut vm, tgt_grp, "InterpTracks", Value::array(vec![Value::Object(Some(tgt_move))]));

    let data = vm.space.alloc(data_cls, "InterpData_LookAt", None, Origin::Runtime).expect("data");
    set_prop(&mut vm, data, "InterpLength", Value::Float(2.0));
    set_prop(
        &mut vm,
        data,
        "InterpGroups",
        Value::array(vec![Value::Object(Some(dir_grp)), Value::Object(Some(cam_grp)), Value::Object(Some(tgt_grp))]),
    );

    let var_cam = vm.space.alloc(var_obj_cls, "VarCam", None, Origin::Runtime).expect("var");
    set_prop(&mut vm, var_cam, "ObjValue", Value::Object(Some(cam)));
    let var_tgt = vm.space.alloc(var_obj_cls, "VarTgt", None, Origin::Runtime).expect("var");
    set_prop(&mut vm, var_tgt, "ObjValue", Value::Object(Some(target)));

    let op = vm.space.alloc(op_cls, "Matinee_LookAt", None, Origin::Runtime).expect("op");
    set_prop(&mut vm, op, "PlayRate", Value::Float(1.0));
    set_prop(
        &mut vm,
        op,
        "VariableLinks",
        Value::array(vec![
            mk_vlink("Data", vec![data]),
            mk_vlink("Camera", vec![var_cam]),
            mk_vlink("TargetGroup", vec![var_tgt]),
        ]),
    );

    let mut rt = MatineeRuntime::default().with_live_play_diagnostics(true);
    rt.register_op(op, Start::AtLoad(vec!["Engine.SeqEvent_LevelLoaded".into()]), 0);
    rt.activate(&mut vm, op, MatineeInput::Play).expect("activate");

    // Tick to t=1.0 -> TargetGroup is at [0, 100, 0], so LookAtCam aims at +Y (yaw = +16384)!
    rt.tick(&mut vm, 1.0).expect("tick 1.0");
    let cam_rot = read_rot(&vm, cam, "Rotation");
    assert_eq!(cam_rot, Rotator::new(0, 16384, 0), "camera must look at TargetGroup at +Y");
    let dir_state = rt.active_director_camera_state().expect("director camera state");
    assert_eq!(dir_state.rotation, Rotator::new(0, 16384, 0), "director camera state must carry LookAt rotation");
    assert_eq!(rt.total_skips(), 0, "valid IMR_LookAtGroup must not record any skip: {:?}", rt.skip_reason_counts());
    assert!(
        !rt.skipped_diagnostics().contains_key("InterpTrackMove.RotMode(IMR_LookAtGroup)"),
        "IMR_LookAtGroup must not degrade into skipped_diagnostics"
    );

    // Tick to t=2.0 -> TargetGroup reaches [0, 0, 0] (coincident with camera!) -> zero-length delta guard keeps
    // previous yaw (+16384) and records MatineeSkipReason::LookAtGroupDegenerateDelta!
    rt.tick(&mut vm, 1.0).expect("tick 2.0");
    let cam_rot_2 = read_rot(&vm, cam, "Rotation");
    assert_eq!(cam_rot_2, Rotator::new(0, 16384, 0), "degenerate zero-length delta must preserve prior rotation");
    assert_eq!(rt.skip_reason_count(MatineeSkipReason::LookAtGroupDegenerateDelta), 1);

    // --- Part B: Structured MatineeSkipReason counters for SubTracks, MissingTarget, UnsupportedTrack, bIsSkipped ---
    let sub_dummy = vm.space.alloc(obj_cls, "SubAxis_0", None, Origin::Runtime).expect("sub");
    let sub_move = vm.space.alloc(move_cls, "Move_Sub_Missing", None, Origin::Runtime).expect("move");
    set_prop(&mut vm, sub_move, "PosTrack", mk_vcurve(&[(0.0, [0.0; 3]), (1.0, [50.0, 0.0, 0.0])]));
    set_prop(&mut vm, sub_move, "EulerTrack", mk_vcurve(&[(0.0, [0.0; 3])]));
    set_prop(&mut vm, sub_move, "MoveFrame", Value::Byte(0));
    set_prop(&mut vm, sub_move, "RotMode", Value::Byte(1)); // IMR_LookAtGroup with missing group
    let missing_nm = vm.space.names.intern("NonExistentGroup");
    set_prop(&mut vm, sub_move, "LookAtGroupName", Value::Name(missing_nm));
    set_prop(&mut vm, sub_move, "SubTracks", Value::array(vec![Value::Object(Some(sub_dummy))]));
    let facefx = vm.space.alloc(facefx_cls, "FaceFX_0", None, Origin::Runtime).expect("facefx");

    let grp2 = vm.space.alloc(group_cls, "Grp2", None, Origin::Runtime).expect("grp");
    let g2_nm = vm.space.names.intern("Grp2");
    set_prop(&mut vm, grp2, "GroupName", Value::Name(g2_nm));
    set_prop(&mut vm, grp2, "InterpTracks", Value::array(vec![Value::Object(Some(sub_move)), Value::Object(Some(facefx))]));
    let data2 = vm.space.alloc(data_cls, "Data2", None, Origin::Runtime).expect("data");
    set_prop(&mut vm, data2, "InterpLength", Value::Float(1.0));
    set_prop(&mut vm, data2, "InterpGroups", Value::array(vec![Value::Object(Some(grp2))]));
    let actor2 = vm.space.alloc(actor_cls, "Actor2", None, Origin::Runtime).expect("actor");
    set_prop(&mut vm, actor2, "Location", mk_vec(vec_ty, [0.0; 3]));
    set_prop(&mut vm, actor2, "Rotation", mk_rot(rot_ty, Rotator::new(0, 0, 0)));
    let var_a2 = vm.space.alloc(var_obj_cls, "VarA2", None, Origin::Runtime).expect("var");
    set_prop(&mut vm, var_a2, "ObjValue", Value::Object(Some(actor2)));

    let op2 = vm.space.alloc(op_cls, "Matinee_SubAndMissing", None, Origin::Runtime).expect("op");
    set_prop(&mut vm, op2, "PlayRate", Value::Float(1.0));
    set_prop(&mut vm, op2, "VariableLinks", Value::array(vec![mk_vlink("Data", vec![data2]), mk_vlink("Grp2", vec![var_a2])]));

    let op_skipped = vm.space.alloc(op_cls, "Matinee_Skipped", None, Origin::Runtime).expect("op");
    set_prop(&mut vm, op_skipped, "bIsSkipped", Value::Bool(true));

    rt.register_op(op2, Start::StartupUnknown { touch: false }, 0);
    rt.register_op(op_skipped, Start::StartupUnknown { touch: false }, 0);
    rt.activate(&mut vm, op2, MatineeInput::Play).expect("activate op2");
    rt.activate(&mut vm, op_skipped, MatineeInput::Play).expect("activate skipped");
    rt.tick(&mut vm, 0.5).expect("tick op2");

    // Actor2 moved via legacy PosTrack despite SubTracks, and every skip reason was counted accurately!
    let a2_loc = read_vec3(&vm, actor2, "Location");
    assert!((a2_loc[0] - 25.0).abs() < 1e-3, "SubTracks fallback must still evaluate PosTrack: {a2_loc:?}");
    assert_eq!(rt.skip_reason_count(MatineeSkipReason::MoveSubTracks), 1);
    assert_eq!(rt.skip_reason_count(MatineeSkipReason::UnsupportedTrackClass), 1);
    assert_eq!(rt.skip_reason_count(MatineeSkipReason::LookAtGroupMissingTarget), 1);
    assert_eq!(rt.skip_reason_count(MatineeSkipReason::OpMarkedSkipped), 1);
    assert!(rt.skip_reason_count(MatineeSkipReason::LookAtGroupDegenerateDelta) >= 1);
    let expected_total: usize = rt.skip_reason_counts().values().sum();
    assert_eq!(rt.total_skips(), expected_total, "total_skips must equal exact sum across all reasons: {:?}", rt.skip_reason_counts());

    // Strict mode (live_play_diagnostics == false) still refuses IMR_LookAtGroup write-free!
    let mut strict_rt = MatineeRuntime::default();
    strict_rt.register_op(op, Start::StartupUnknown { touch: false }, 0);
    let err = strict_rt.activate(&mut vm, op, MatineeInput::Play).unwrap_err();
    assert!(matches!(err, VmError::NotYet(_)), "strict mode must keep NotYet refusal: {err:?}");
}

// =================================================================================================
// Test 4: Synthetic E2E — `mission_bridge.rs` Bounded Per-Reason Skip Aggregation
// =================================================================================================

#[test]
fn mission_bridge_skip_reason_aggregation_is_exact_and_memory_bounded() {
    // Part A: Direct MissionDiscoveryReport stress test beyond MAX_SKIPPED_SAMPLES (64)
    let mut direct = MissionDiscoveryReport::default();
    for i in 0..100 {
        direct.record_skip(
            MissionBridgeSkipReason::RegistryCapReached,
            format!("Pkg.CapMission_{i}"),
            "cap reached".to_string(),
        );
    }
    for i in 0..45 {
        direct.record_skip(
            MissionBridgeSkipReason::InvalidPackageName,
            format!("BadPkg!.Invalid_{i}"),
            "invalid pkg".to_string(),
        );
    }
    for i in 0..30 {
        direct.record_skip(
            MissionBridgeSkipReason::PackageOrExportMissing,
            format!("MissingPkg.Miss_{i}"),
            "not found".to_string(),
        );
    }
    for i in 0..25 {
        direct.record_skip(
            MissionBridgeSkipReason::DecodeOrInitFailed,
            format!("BrokenPkg.Bad_{i}"),
            "decode failed".to_string(),
        );
    }

    assert_eq!(direct.skipped.len(), MAX_SKIPPED_SAMPLES, "sample list must stay bounded at MAX_SKIPPED_SAMPLES");
    assert_eq!(direct.total_skipped(), 200, "exact total must never silently truncate");
    assert_eq!(direct.skipped_samples_omitted(), 200 - MAX_SKIPPED_SAMPLES);
    assert_eq!(direct.skipped_count(MissionBridgeSkipReason::RegistryCapReached), 100);
    assert_eq!(direct.skipped_count(MissionBridgeSkipReason::InvalidPackageName), 45);
    assert_eq!(direct.skipped_count(MissionBridgeSkipReason::PackageOrExportMissing), 30);
    assert_eq!(direct.skipped_count(MissionBridgeSkipReason::DecodeOrInitFailed), 25);
    assert_eq!(direct.skipped_by_reason.len(), 4);

    // Part B: Live WorldMissionBridge::register_discovered_assets across > MAX_SKIPPED_SAMPLES synthetic assets
    let (mut vm, _) = make_kismet_vm();
    let mut bridge = WorldMissionBridge::new();
    let mut assets = Vec::new();
    for i in 0..50 {
        assets.push(DiscoveredMissionAsset::new(
            "Invalid Pkg/Name!",
            format!("M_Invalid_{i}"),
            format!("Invalid Pkg/Name!.M_Invalid_{i}"),
            i + 1,
            false,
        ));
    }
    for i in 0..40 {
        assets.push(DiscoveredMissionAsset::new(
            "NonExistentPkg",
            format!("M_Missing_{i}"),
            format!("NonExistentPkg.M_Missing_{i}"),
            i + 1,
            false,
        ));
    }
    let report = bridge.register_discovered_assets(&mut vm, &assets);
    assert_eq!(report.registered, 0);
    assert_eq!(report.discovered.len(), 90);
    assert_eq!(report.skipped.len(), MAX_SKIPPED_SAMPLES);
    assert_eq!(report.total_skipped(), 90);
    assert_eq!(report.skipped_samples_omitted(), 90 - MAX_SKIPPED_SAMPLES);
    assert_eq!(report.skipped_count(MissionBridgeSkipReason::InvalidPackageName), 50);
    assert_eq!(
        report.skipped_count(MissionBridgeSkipReason::PackageOrExportMissing)
            + report.skipped_count(MissionBridgeSkipReason::DecodeOrInitFailed),
        40
    );
}

// =================================================================================================
// Test 5: Real-Install 4-Map Read-Only Kismet/Matinee Census (`#[ignore]`)
// =================================================================================================

fn discover_cooked_dir() -> PathBuf {
    let env_candidates = [
        std::env::var_os("BL2_COOKED").map(PathBuf::from),
        std::env::var_os("OW_GAME_DIR").map(PathBuf::from),
        std::env::var_os("OPENWILLOW_BL2").map(PathBuf::from),
        std::env::var_os("OW_BL2_ROOT").map(PathBuf::from),
    ];
    let mut candidates: Vec<PathBuf> = env_candidates.into_iter().flatten().collect();
    candidates.push(PathBuf::from(
        r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2",
    ));
    candidates.push(PathBuf::from(
        r"D:\SteamLibrary\steamapps\common\Borderlands 2",
    ));
    for root in candidates {
        let cooked = if root
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("CookedPCConsole"))
        {
            root
        } else {
            root.join("WillowGame").join("CookedPCConsole")
        };
        if cooked.join("Glacial_Dynamic.upk").is_file()
            && cooked.join("SouthernShelf_Dynamic.upk").is_file()
            && cooked.join("Ice_Dynamic.upk").is_file()
            && cooked.join("Sanctuary_Dynamic.upk").is_file()
        {
            return cooked;
        }
    }
    panic!("local BL2 CookedPCConsole install with 4 First-Hour *_Dynamic.upk packages required");
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_four_map_kismet_matinee_unhandled_op_census() {
    let cooked = discover_cooked_dir();

    // Part A: Read-only static export census across all 4 First-Hour *_Dynamic.upk packages.
    let dyn_pkgs = [
        "Glacial_Dynamic",
        "SouthernShelf_Dynamic",
        "Ice_Dynamic",
        "Sanctuary_Dynamic",
    ];
    let mut static_kismet_classes: BTreeMap<String, usize> = BTreeMap::new();
    let mut static_track_classes: BTreeMap<String, usize> = BTreeMap::new();
    let mut move_track_total = 0usize;
    let mut move_track_lookat = 0usize;
    let mut move_track_subtracks = 0usize;

    for pkg_name in dyn_pkgs {
        let path = cooked.join(format!("{pkg_name}.upk"));
        let pkg = Package::load(&path).expect("load dynamic package");
        let mut pkg_kismet = 0usize;
        for (idx, exp) in pkg.exports.iter().enumerate() {
            if exp.class == 0 {
                continue;
            }
            let Ok(cls) = pkg.path_of(exp.class) else {
                continue;
            };
            let leaf = cls.rsplit('.').next().unwrap_or(&cls);
            if leaf.contains("SeqAct_") || leaf.contains("SeqCond_") || leaf.contains("SeqEvent_") {
                *static_kismet_classes.entry(cls.clone()).or_insert(0) += 1;
                pkg_kismet += 1;
            }
            if leaf.starts_with("InterpTrack") {
                *static_track_classes.entry(cls.clone()).or_insert(0) += 1;
                if leaf == "InterpTrackMove" {
                    move_track_total += 1;
                    if let Ok(exp_i32) = i32::try_from(idx + 1)
                        && let Ok(tagged) = read_tagged(&pkg, exp_i32, 4, &NoArrayTypes)
                    {
                        for p in &tagged.entries {
                            if p.name == "RotMode" {
                                match &p.value {
                                    PropValue::Byte(1) => move_track_lookat += 1,
                                    PropValue::Enum(e) | PropValue::Name(e)
                                        if e.eq_ignore_ascii_case("IMR_LookAtGroup") =>
                                    {
                                        move_track_lookat += 1;
                                    }
                                    _ => {}
                                }
                            }
                            if p.name == "SubTracks" {
                                let has_subs = match &p.value {
                                    PropValue::Raw(b) => !b.is_empty(),
                                    PropValue::Array(a) => !a.is_empty(),
                                    _ => false,
                                };
                                if has_subs {
                                    move_track_subtracks += 1;
                                }
                            }
                        }
                    }
                }
            }
        }
        println!("[STATIC-CENSUS] {pkg_name}: kismet_op_exports={pkg_kismet}");
    }

    let total_static_ops: usize = static_kismet_classes.values().sum();
    println!(
        "[STATIC-CENSUS] Total across 4 *_Dynamic packages: {} exports across {} distinct Kismet op classes (InterpTrackMove={}, lookat={}, subtracks={})",
        total_static_ops,
        static_kismet_classes.len(),
        move_track_total,
        move_track_lookat,
        move_track_subtracks
    );
    assert!(total_static_ops > 2000, "expected >2000 Kismet op exports across 4 dynamic packages");

    // Part B: Live KismetRuntime + MatineeRuntime census across all 4 maps!
    let maps = ["Glacial_P", "SouthernShelf_P", "Ice_P", "Sanctuary_P"];
    let mut live_unhandled_total: BTreeMap<String, usize> = BTreeMap::new();
    let mut matinee_skip_reasons_total: BTreeMap<MatineeSkipReason, usize> = BTreeMap::new();
    let mut total_impulses = 0u64;
    let mut total_matinee_acts = 0u64;

    for map in maps {
        let (mut world, _summary) =
            build_installed(cooked.clone(), map.to_string(), ParityMode::Off)
                .expect("build_installed");
        let kismet_rc = kismet_runtime_of(&world.vm).expect("KismetRuntime");

        // Tick natural startup for 2 s (40 ticks @ 0.05s)
        for _ in 0..40 {
            world.tick(0.05).expect("startup tick");
            let _ = take_kismet_frame_outputs(&world.vm);
        }

        // Activate up to 30 Matinee ops per map to exercise MatineeRuntime & skip_reason_counts.
        let matinee_ops: Vec<_> = {
            let k = kismet_rc.borrow();
            let m = k.matinee();
            let mb = m.borrow();
            mb.op_order().iter().copied().take(30).collect()
        };
        for op in matinee_ops {
            kismet_rc.borrow_mut().activate_op(&mut world.vm, op, 0);
        }
        for _ in 0..40 {
            world.tick(0.05).expect("matinee probe tick");
            let _ = take_frame_outputs(&world.vm);
        }

        let (diag, mat_reasons) = {
            let k = kismet_rc.borrow();
            let d = k.diagnostics().clone();
            let mr = k.matinee().borrow().skip_reason_counts().clone();
            (d, mr)
        };
        let unhandled_sum: usize = diag.unhandled_op_classes.values().sum();
        total_impulses += diag.impulses_executed;
        total_matinee_acts += diag.matinee_activations;
        println!(
            "[LIVE-CENSUS] {map}: seqs={} ops={} impulses={} matinee_acts={} unhandled_classes={} unhandled_hits={unhandled_sum} errors={} matinee_skip_reasons={mat_reasons:?}",
            diag.sequences_indexed,
            diag.ops_indexed,
            diag.impulses_executed,
            diag.matinee_activations,
            diag.unhandled_op_classes.len(),
            diag.error_counts.values().sum::<usize>(),
        );
        for (cls, n) in &diag.unhandled_op_classes {
            println!("  [{map}] unhandled x{n}: {cls}");
            *live_unhandled_total.entry(cls.clone()).or_insert(0) += *n;
        }
        for (reason, &n) in &mat_reasons {
            *matinee_skip_reasons_total.entry(*reason).or_insert(0) += n;
        }
        assert_eq!(diag.budget_exceeded_ticks, 0, "{map} must not exceed impulse budget");
        assert!(diag.error_counts.is_empty(), "{map} errors: {:?}", diag.error_counts);
    }

    let total_unhandled: usize = live_unhandled_total.values().sum();
    println!(
        "[LIVE-CENSUS SUMMARY] 4 maps total: impulses={total_impulses}, matinee_acts={total_matinee_acts}, unhandled_classes={}, unhandled_hits={total_unhandled}, matinee_skip_reasons={matinee_skip_reasons_total:?}",
        live_unhandled_total.len()
    );
    assert!(total_impulses > 0, "4-map live census must execute Kismet impulses");
    assert!(total_matinee_acts > 0, "4-map live census must execute Matinee activations");
    assert_eq!(
        total_unhandled, 0,
        "Wave 11 Kismet handlers must eliminate live 4-map unhandled ops (remaining: {live_unhandled_total:?})"
    );
}
