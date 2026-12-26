//! Wave 17 synthetic E2E test suite for `ow-vm` First-Hour UE3 `Core.Object` natives, edge cases,
//! `ParityMode::Reference` preservation, deterministic RNG replay, bytecode execution, and gas/step metering.
//!
//! All packages, classes, structs, functions, and values are synthetic (`AGENTS.md` rule 9).

use std::rc::Rc;

use ow_attr::AttributeSystem;
use ow_core::num::sqrt_f64;
use ow_core::{ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, FuncId, NameId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_package::testkit::script::{Asm, CPF_OUT, FunctionSpec, Param, ScriptToy};
use ow_vm::api::{CallResult, FunctionDecl, NativeCall, Vm};
use ow_vm::error::VmError;
use ow_vm::natives_core;

const WAVE17_KEYS: &[&str] = &[
    "Object.<<(vector,rotator)",
    "Object.>>(vector,rotator)",
    "Object.*=(vector,vector)",
    "Object.+=(rotator,rotator)",
    "Object.-=(rotator,rotator)",
    "Object.*=(rotator,float)",
    "Object./(rotator,float)",
    "Object./=(rotator,float)",
    "Object.VSize2D(vector)",
    "Object.VSizeSq2D(vector)",
    "Object.Normal2D(vector)",
    "Object.NoZDot(vector,vector)",
    "Object.MirrorVectorByNormal(vector,vector)",
    "Object.ProjectOnTo(vector,vector)",
    "Object.ClampLength(vector,float)",
    "Object.VInterpConstantTo(vector,vector,float,float)",
    "Object.VRand()",
    "Object.IsPointInBox(vector,vector,vector)",
    "Object.PointDistToLine(vector,vector,vector,vector)",
    "Object.PointDistToSegment(vector,vector,vector,vector)",
    "Object.TransformVectorByRotation(rotator,vector,bool)",
    "Object.ClockwiseFrom(int,int)",
    "Object.RInterpTo(rotator,rotator,float,float,bool)",
    "Object.RLerp(rotator,rotator,float,bool)",
    "Object.RotRand(bool)",
    "Object.OrthoRotation(vector,vector,vector)",
    "Object.FindDeltaAngle(float,float)",
    "Object.ClampRotAxisFromBase(int,int,int)",
    "Object.ClampRotAxisFromRange(int,int,int)",
    "Object.FInterpEaseIn(float,float,float,float)",
    "Object.FInterpEaseOut(float,float,float,float)",
    "Object.FInterpEaseInOut(float,float,float,float)",
    "Object.FPctByRange(float,float,float)",
    "Object.GetRangePctByValue(vector2d,float)",
    "Object.GetRangeValueByPct(vector2d,float)",
    "Object.Split(string,string,bool)",
    "Object.JoinArray(array,string,string,bool)",
    "Object.ToHex(int)",
    "Object.IsPendingKill()",
    "Object.GetPackageName()",
    "Object.QuatProduct(quat,quat)",
    "Object.QuatDot(quat,quat)",
    "Object.QuatInvert(quat)",
    "Object.QuatRotateVector(quat,vector)",
    "Object.QuatSlerp(quat,quat,float,bool)",
    "Object.QuatFromAxisAndAngle(vector,float)",
    "Object.QuatToRotator(quat)",
    "Object.QuatFromRotator(rotator)",
];

struct Harness {
    vm: Vm,
    next: u32,
    object: ClassId,
    package_class: ClassId,
    actor: ClassId,
    vector: StructId,
    vector2d: StructId,
    rotator: StructId,
    quat: StructId,
}

impl Harness {
    fn new(mode: ParityMode, seed: u64) -> Self {
        let mut space = ObjectSpace::new();
        let object = space.classes.define("Core.Object", None, vec![]).unwrap();
        let package_class = space
            .classes
            .define("Core.Package", Some(object), vec![])
            .unwrap();
        let b_pending = PropertyDecl::new(space.names.intern("bPendingDelete"), PropKind::Bool);
        let b_delete = PropertyDecl::new(space.names.intern("bDeleteMe"), PropKind::Bool);
        let actor = space
            .classes
            .define("Engine.Actor", Some(object), vec![b_pending, b_delete])
            .unwrap();

        let vector = {
            let fields = ["X", "Y", "Z"]
                .iter()
                .map(|n| PropertyDecl::new(space.names.intern(n), PropKind::Float))
                .collect();
            space
                .classes
                .define_struct("Core.Object.Vector", None, fields)
                .unwrap()
        };
        let vector2d = {
            let fields = ["X", "Y"]
                .iter()
                .map(|n| PropertyDecl::new(space.names.intern(n), PropKind::Float))
                .collect();
            space
                .classes
                .define_struct("Core.Object.Vector2D", None, fields)
                .unwrap()
        };
        let rotator = {
            let fields = ["Pitch", "Yaw", "Roll"]
                .iter()
                .map(|n| PropertyDecl::new(space.names.intern(n), PropKind::Int))
                .collect();
            space
                .classes
                .define_struct("Core.Object.Rotator", None, fields)
                .unwrap()
        };
        let quat = {
            let fields = ["X", "Y", "Z", "W"]
                .iter()
                .map(|n| PropertyDecl::new(space.names.intern(n), PropKind::Float))
                .collect();
            space
                .classes
                .define_struct("Core.Object.Quat", None, fields)
                .unwrap()
        };

        let mut vm = Vm::new(
            space,
            DefStore::new_empty(),
            Rc::new(AttributeSystem::new_empty()),
            mode,
        )
        .with_world_seed(seed);
        natives_core::register(&mut vm).unwrap();

        Self {
            vm,
            next: 0,
            object,
            package_class,
            actor,
            vector,
            vector2d,
            rotator,
            quat,
        }
    }

    fn declare(&mut self, key: &str, params: usize, outs: &[usize]) -> FuncId {
        self.next += 1;
        let params = (0..params)
            .map(|i| {
                let n = self.vm.space.names.intern(&format!("P{i}"));
                let flags = PropertyDecl::PARAM
                    | if outs.contains(&i) {
                        PropertyDecl::OUT
                    } else {
                        0
                    };
                PropertyDecl::new(n, PropKind::Int).with_flags(flags)
            })
            .collect();
        let path = ObjectPath::parse(&format!("Core.Object.W17_{}", self.next)).unwrap();
        self.vm
            .declare_function(FunctionDecl::native(path, key).with_params(params))
            .unwrap()
    }

    fn try_call(
        &mut self,
        key: &str,
        this: Option<ObjRef>,
        args: Vec<Value>,
        outs: &[usize],
    ) -> Result<CallResult, VmError> {
        let count = args
            .len()
            .max(outs.iter().map(|o| o + 1).max().unwrap_or(0));
        let id = self.declare(key, count, outs);
        self.vm.call(id, this, args)
    }

    fn call(&mut self, key: &str, args: Vec<Value>) -> Value {
        self.try_call(key, None, args, &[]).unwrap().ret
    }

    fn call_out(&mut self, key: &str, args: Vec<Value>, outs: &[usize]) -> (Value, Vec<Value>) {
        let r = self.try_call(key, None, args, outs).unwrap();
        (r.ret, r.outs)
    }

    fn call_on(&mut self, key: &str, this: Option<ObjRef>, args: Vec<Value>) -> Value {
        self.try_call(key, this, args, &[]).unwrap().ret
    }

    fn vec3(&self, x: f32, y: f32, z: f32) -> Value {
        Value::structure(
            self.vector,
            vec![Value::Float(x), Value::Float(y), Value::Float(z)],
        )
    }

    fn vec2(&self, x: f32, y: f32) -> Value {
        Value::structure(self.vector2d, vec![Value::Float(x), Value::Float(y)])
    }

    fn rot3(&self, p: i32, y: i32, r: i32) -> Value {
        Value::structure(
            self.rotator,
            vec![Value::Int(p), Value::Int(y), Value::Int(r)],
        )
    }

    fn quat4(&self, x: f32, y: f32, z: f32, w: f32) -> Value {
        Value::structure(
            self.quat,
            vec![
                Value::Float(x),
                Value::Float(y),
                Value::Float(z),
                Value::Float(w),
            ],
        )
    }
}

fn as_vec3(v: &Value) -> [f32; 3] {
    let s = v.as_struct().expect("expected Vector struct");
    match s.fields.as_slice() {
        [Value::Float(x), Value::Float(y), Value::Float(z)] => [*x, *y, *z],
        other => panic!("unexpected vector fields: {other:?}"),
    }
}

fn as_rot3(v: &Value) -> [i32; 3] {
    let s = v.as_struct().expect("expected Rotator struct");
    match s.fields.as_slice() {
        [Value::Int(p), Value::Int(y), Value::Int(r)] => [*p, *y, *r],
        other => panic!("unexpected rotator fields: {other:?}"),
    }
}

fn as_quat4(v: &Value) -> [f32; 4] {
    let s = v.as_struct().expect("expected Quat struct");
    match s.fields.as_slice() {
        [Value::Float(x), Value::Float(y), Value::Float(z), Value::Float(w)] => [*x, *y, *z, *w],
        other => panic!("unexpected quat fields: {other:?}"),
    }
}

fn as_f32(v: &Value) -> f32 {
    match v {
        Value::Float(f) => *f,
        other => panic!("expected Float, got {other:?}"),
    }
}

fn assert_vec_close(got: [f32; 3], want: [f32; 3], tol: f32, ctx: &str) {
    for i in 0..3 {
        assert!(
            (got[i] - want[i]).abs() <= tol,
            "{ctx}: axis {i} got {} want {} (tol {tol}); full got={got:?} want={want:?}",
            got[i],
            want[i]
        );
    }
}

fn assert_close(got: f32, want: f32, tol: f32, ctx: &str) {
    assert!(
        (got - want).abs() <= tol,
        "{ctx}: got {got} want {want} (tol {tol})"
    );
}

#[test]
fn parity_mode_reference_keeps_extended_keys_unbound_and_first_wins_in_off() {
    let off = Harness::new(ParityMode::Off, 77);
    let reference = Harness::new(ParityMode::Reference, 77);

    assert_eq!(WAVE17_KEYS.len(), 48);
    for &key in WAVE17_KEYS {
        assert!(off.vm.has_native(key), "Off must bind {key}");
        assert!(
            !reference.vm.has_native(key),
            "Reference must leave {key} unbound for C++ parity"
        );
    }

    // First-wins: a higher-layer binding installed before natives_core::register is preserved.
    let space = ObjectSpace::new();
    let mut vm = Vm::new(
        space,
        DefStore::new_empty(),
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    vm.register_native(
        "Object.ToHex(int)",
        Rc::new(|_c: &mut NativeCall<'_>| Ok(Value::string("CUSTOM"))),
    )
    .unwrap();
    natives_core::register(&mut vm).unwrap();
    let p0 = PropertyDecl::new(vm.space.names.intern("A"), PropKind::Int)
        .with_flags(PropertyDecl::PARAM);
    let f = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse("Core.Object.ToHexCustom").unwrap(),
                "Object.ToHex(int)",
            )
            .with_params(vec![p0]),
        )
        .unwrap();
    let res = vm.call(f, None, vec![Value::Int(255)]).unwrap();
    assert_eq!(res.ret, Value::string("CUSTOM"));
}

#[test]
fn vector_and_rotator_operators_round_trip_and_handle_edge_cases() {
    let mut h = Harness::new(ParityMode::Off, 1);

    // 90-degree yaw (16384): +X -> +Y, +Y -> -X, +Z -> +Z.
    let rot_yaw90 = h.rot3(0, 16384, 0);
    let vx = h.vec3(1.0, 0.0, 0.0);
    let rotated = h.call("Object.<<(vector,rotator)", vec![vx.clone(), rot_yaw90.clone()]);
    assert_vec_close(as_vec3(&rotated), [0.0, 1.0, 0.0], 1e-5, "+X << yaw90");
    let unrotated = h.call("Object.>>(vector,rotator)", vec![rotated, rot_yaw90]);
    assert_vec_close(as_vec3(&unrotated), [1.0, 0.0, 0.0], 1e-5, "inverse >> yaw90");

    // Arbitrary 3D rotation round-trip and exact agreement with GetAxes + TransformVectorByRotation.
    let rot_3d = h.rot3(4096, 12288, -6144);
    let probe = h.vec3(3.5, -2.25, 7.0);
    let fwd = h.call("Object.<<(vector,rotator)", vec![probe.clone(), rot_3d.clone()]);
    let back = h.call("Object.>>(vector,rotator)", vec![fwd.clone(), rot_3d.clone()]);
    assert_vec_close(as_vec3(&back), [3.5, -2.25, 7.0], 1e-4, "3D << then >>");

    let tf_fwd = h.call(
        "Object.TransformVectorByRotation(rotator,vector,bool)",
        vec![rot_3d.clone(), probe.clone()],
    );
    assert_vec_close(as_vec3(&tf_fwd), as_vec3(&fwd), 1e-5, "TransformVectorByRotation fwd");
    let tf_inv = h.call(
        "Object.TransformVectorByRotation(rotator,vector,bool)",
        vec![rot_3d.clone(), fwd, Value::Bool(true)],
    );
    assert_vec_close(as_vec3(&tf_inv), [3.5, -2.25, 7.0], 1e-4, "TransformVectorByRotation inv");

    // Vector *= Vector.
    let (ret, outs) = h.call_out(
        "Object.*=(vector,vector)",
        vec![h.vec3(2.0, -3.0, 4.0), h.vec3(5.0, 2.0, -0.5)],
        &[0],
    );
    assert_vec_close(as_vec3(&ret), [10.0, -6.0, -2.0], 1e-6, "v *= v ret");
    assert_vec_close(as_vec3(&outs[0]), [10.0, -6.0, -2.0], 1e-6, "v *= v out");

    // Rotator +=, -= (with 32-bit wrap), *=, /, /= (including div-by-zero & NaN/Inf).
    let (ret, outs) = h.call_out(
        "Object.+=(rotator,rotator)",
        vec![h.rot3(i32::MAX, 100, -50), h.rot3(1, 250, 75)],
        &[0],
    );
    assert_eq!(as_rot3(&ret), [i32::MIN, 350, 25]);
    assert_eq!(as_rot3(&outs[0]), [i32::MIN, 350, 25]);

    let (ret, outs) = h.call_out(
        "Object.-=(rotator,rotator)",
        vec![h.rot3(1000, 2000, 3000), h.rot3(250, 500, 4000)],
        &[0],
    );
    assert_eq!(as_rot3(&ret), [750, 1500, -1000]);
    assert_eq!(as_rot3(&outs[0]), [750, 1500, -1000]);

    let (ret, outs) = h.call_out(
        "Object.*=(rotator,float)",
        vec![h.rot3(100, -200, 300), Value::Float(1.5)],
        &[0],
    );
    assert_eq!(as_rot3(&ret), [150, -300, 450]);
    assert_eq!(as_rot3(&outs[0]), [150, -300, 450]);

    let div_ok = h.call(
        "Object./(rotator,float)",
        vec![h.rot3(900, -600, 300), Value::Float(3.0)],
    );
    assert_eq!(as_rot3(&div_ok), [300, -200, 100]);

    // Divide by zero logs and returns zero for `/`, keeps A unchanged for `/=`.
    h.vm.log.clear();
    let div_zero = h.call(
        "Object./(rotator,float)",
        vec![h.rot3(900, -600, 300), Value::Float(0.0)],
    );
    assert_eq!(as_rot3(&div_zero), [0, 0, 0]);
    let div_nan = h.call(
        "Object./(rotator,float)",
        vec![h.rot3(900, -600, 300), Value::Float(f32::NAN)],
    );
    assert_eq!(as_rot3(&div_nan), [0, 0, 0]);
    let (ret, outs) = h.call_out(
        "Object./=(rotator,float)",
        vec![h.rot3(900, -600, 300), Value::Float(0.0)],
        &[0],
    );
    assert_eq!(as_rot3(&ret), [900, -600, 300]);
    assert_eq!(as_rot3(&outs[0]), [900, -600, 300]);
    assert_eq!(h.vm.log, ["Divide by zero", "Divide by zero"]);

    let (ret, outs) = h.call_out(
        "Object./=(rotator,float)",
        vec![h.rot3(900, -600, 300), Value::Float(2.0)],
        &[0],
    );
    assert_eq!(as_rot3(&ret), [450, -300, 150]);
    assert_eq!(as_rot3(&outs[0]), [450, -300, 150]);
}

#[test]
fn vector_math_natives_cover_2d_projection_clamping_interp_distance_and_nan() {
    let mut h = Harness::new(ParityMode::Off, 42);

    assert_close(
        as_f32(&h.call("Object.VSize2D(vector)", vec![h.vec3(3.0, 4.0, 999.0)])),
        5.0,
        1e-6,
        "VSize2D",
    );
    assert_close(
        as_f32(&h.call("Object.VSizeSq2D(vector)", vec![h.vec3(3.0, 4.0, 999.0)])),
        25.0,
        1e-6,
        "VSizeSq2D",
    );
    assert_vec_close(
        as_vec3(&h.call("Object.Normal2D(vector)", vec![h.vec3(3.0, 4.0, 50.0)])),
        [0.6, 0.8, 0.0],
        1e-6,
        "Normal2D",
    );
    assert_vec_close(
        as_vec3(&h.call("Object.Normal2D(vector)", vec![h.vec3(0.0, 0.0, 50.0)])),
        [0.0, 0.0, 0.0],
        0.0,
        "Normal2D zero",
    );
    assert_vec_close(
        as_vec3(&h.call("Object.Normal2D(vector)", vec![h.vec3(f32::NAN, 1.0, 0.0)])),
        [0.0, 0.0, 0.0],
        0.0,
        "Normal2D NaN",
    );
    assert_close(
        as_f32(&h.call(
            "Object.NoZDot(vector,vector)",
            vec![h.vec3(2.0, 3.0, 100.0), h.vec3(4.0, -1.0, 200.0)],
        )),
        5.0,
        1e-6,
        "NoZDot",
    );

    // MirrorVectorByNormal: (1, -1, 0) reflected across +Y normal (0, 1, 0) -> (1, 1, 0).
    let mirrored = h.call(
        "Object.MirrorVectorByNormal(vector,vector)",
        vec![h.vec3(1.0, -1.0, 0.0), h.vec3(0.0, 1.0, 0.0)],
    );
    assert_vec_close(as_vec3(&mirrored), [1.0, 1.0, 0.0], 1e-6, "MirrorVectorByNormal");

    // ProjectOnTo: (3, 4, 5) onto (2, 0, 0) -> (3, 0, 0); onto zero/NaN -> zero.
    assert_vec_close(
        as_vec3(&h.call(
            "Object.ProjectOnTo(vector,vector)",
            vec![h.vec3(3.0, 4.0, 5.0), h.vec3(2.0, 0.0, 0.0)],
        )),
        [3.0, 0.0, 0.0],
        1e-6,
        "ProjectOnTo",
    );
    assert_vec_close(
        as_vec3(&h.call(
            "Object.ProjectOnTo(vector,vector)",
            vec![h.vec3(3.0, 4.0, 5.0), h.vec3(0.0, 0.0, 0.0)],
        )),
        [0.0, 0.0, 0.0],
        0.0,
        "ProjectOnTo zero",
    );
    assert_vec_close(
        as_vec3(&h.call(
            "Object.ProjectOnTo(vector,vector)",
            vec![h.vec3(f32::INFINITY, 0.0, 0.0), h.vec3(1.0, 0.0, 0.0)],
        )),
        [0.0, 0.0, 0.0],
        0.0,
        "ProjectOnTo inf",
    );

    // ClampLength.
    assert_vec_close(
        as_vec3(&h.call("Object.ClampLength(vector,float)", vec![h.vec3(3.0, 4.0, 0.0), Value::Float(10.0)])),
        [3.0, 4.0, 0.0],
        1e-6,
        "ClampLength under",
    );
    assert_vec_close(
        as_vec3(&h.call("Object.ClampLength(vector,float)", vec![h.vec3(3.0, 4.0, 0.0), Value::Float(2.5)])),
        [1.5, 2.0, 0.0],
        1e-6,
        "ClampLength over",
    );
    for bad_max in [0.0, -5.0, f32::NAN, f32::INFINITY] {
        assert_vec_close(
            as_vec3(&h.call(
                "Object.ClampLength(vector,float)",
                vec![h.vec3(3.0, 4.0, 0.0), Value::Float(bad_max)],
            )),
            [0.0, 0.0, 0.0],
            0.0,
            "ClampLength non-positive/non-finite",
        );
    }

    // VInterpConstantTo.
    let step_part = h.call(
        "Object.VInterpConstantTo(vector,vector,float,float)",
        vec![h.vec3(0.0, 0.0, 0.0), h.vec3(10.0, 0.0, 0.0), Value::Float(0.25), Value::Float(12.0)],
    );
    assert_vec_close(as_vec3(&step_part), [3.0, 0.0, 0.0], 1e-5, "VInterpConstantTo partial");
    let step_snap = h.call(
        "Object.VInterpConstantTo(vector,vector,float,float)",
        vec![h.vec3(0.0, 0.0, 0.0), h.vec3(10.0, 0.0, 0.0), Value::Float(2.0), Value::Float(12.0)],
    );
    assert_vec_close(as_vec3(&step_snap), [10.0, 0.0, 0.0], 1e-5, "VInterpConstantTo snap");
    let step_nan = h.call(
        "Object.VInterpConstantTo(vector,vector,float,float)",
        vec![h.vec3(1.0, 2.0, 3.0), h.vec3(10.0, 0.0, 0.0), Value::Float(f32::NAN), Value::Float(5.0)],
    );
    assert_vec_close(as_vec3(&step_nan), [1.0, 2.0, 3.0], 1e-6, "VInterpConstantTo NaN");

    // IsPointInBox.
    assert_eq!(
        h.call(
            "Object.IsPointInBox(vector,vector,vector)",
            vec![h.vec3(12.0, 8.0, 0.0), h.vec3(10.0, 10.0, 0.0), h.vec3(2.0, 2.0, 1.0)]
        ),
        Value::Bool(true)
    );
    assert_eq!(
        h.call(
            "Object.IsPointInBox(vector,vector,vector)",
            vec![h.vec3(12.1, 10.0, 0.0), h.vec3(10.0, 10.0, 0.0), h.vec3(2.0, 2.0, 1.0)]
        ),
        Value::Bool(false)
    );
    assert_eq!(
        h.call(
            "Object.IsPointInBox(vector,vector,vector)",
            vec![h.vec3(f32::NAN, 10.0, 0.0), h.vec3(10.0, 10.0, 0.0), h.vec3(2.0, 2.0, 1.0)]
        ),
        Value::Bool(false)
    );

    // PointDistToLine and PointDistToSegment (with & without out ClosestPoint + degenerate lines).
    let (dist, outs) = h.call_out(
        "Object.PointDistToLine(vector,vector,vector,vector)",
        vec![
            h.vec3(5.0, 4.0, 0.0),
            h.vec3(1.0, 0.0, 0.0),
            h.vec3(0.0, 0.0, 0.0),
            h.vec3(0.0, 0.0, 0.0),
        ],
        &[3],
    );
    assert_close(as_f32(&dist), 4.0, 1e-6, "PointDistToLine dist");
    assert_vec_close(as_vec3(&outs[3]), [5.0, 0.0, 0.0], 1e-6, "PointDistToLine closest");

    let dist_no_out = h.call(
        "Object.PointDistToLine(vector,vector,vector,vector)",
        vec![h.vec3(0.0, 3.0, 4.0), h.vec3(0.0, 0.0, 0.0), h.vec3(0.0, 0.0, 0.0)],
    );
    assert_close(as_f32(&dist_no_out), 5.0, 1e-6, "PointDistToLine zero-line fallback");

    // Point (15, 3, 0) to segment [(0,0,0), (10,0,0)] clamps to (10,0,0), dist = sqrt(25+9).
    let (seg_dist, seg_outs) = h.call_out(
        "Object.PointDistToSegment(vector,vector,vector,vector)",
        vec![
            h.vec3(15.0, 3.0, 0.0),
            h.vec3(0.0, 0.0, 0.0),
            h.vec3(10.0, 0.0, 0.0),
            h.vec3(0.0, 0.0, 0.0),
        ],
        &[3],
    );
    assert_close(as_f32(&seg_dist), sqrt_f64(34.0) as f32, 1e-5, "PointDistToSegment dist");
    assert_vec_close(as_vec3(&seg_outs[3]), [10.0, 0.0, 0.0], 1e-6, "PointDistToSegment closest");

    // VRand: unit length and deterministic across identical world seeds.
    let mut h1 = Harness::new(ParityMode::Off, 1337);
    let mut h2 = Harness::new(ParityMode::Off, 1337);
    for idx in 0..8 {
        let v1 = as_vec3(&h1.call("Object.VRand()", vec![]));
        let v2 = as_vec3(&h2.call("Object.VRand()", vec![]));
        assert_eq!(v1, v2, "VRand draw {idx} must be deterministic");
        let len = sqrt_f64(
            f64::from(v1[0]) * f64::from(v1[0])
                + f64::from(v1[1]) * f64::from(v1[1])
                + f64::from(v1[2]) * f64::from(v1[2]),
        ) as f32;
        assert_close(len, 1.0, 1e-4, "VRand unit length");
    }
}

#[test]
fn rotator_and_angle_math_cover_wraparound_gimbal_lock_and_clamping() {
    let mut h = Harness::new(ParityMode::Off, 99);

    // ClockwiseFrom.
    assert_eq!(h.call("Object.ClockwiseFrom(int,int)", vec![Value::Int(100), Value::Int(100)]), Value::Bool(true));
    assert_eq!(h.call("Object.ClockwiseFrom(int,int)", vec![Value::Int(500), Value::Int(100)]), Value::Bool(true));
    assert_eq!(h.call("Object.ClockwiseFrom(int,int)", vec![Value::Int(100), Value::Int(500)]), Value::Bool(false));
    assert_eq!(h.call("Object.ClockwiseFrom(int,int)", vec![Value::Int(100), Value::Int(65500)]), Value::Bool(true));
    assert_eq!(h.call("Object.ClockwiseFrom(int,int)", vec![Value::Int(i32::MIN), Value::Int(i32::MAX)]), Value::Bool(true));

    // RInterpTo shortest-arc across wrap boundary: 65000 (-536) -> 464 (delta = +1000).
    let interp_prop = h.call(
        "Object.RInterpTo(rotator,rotator,float,float,bool)",
        vec![h.rot3(0, 65000, 0), h.rot3(0, 464, 0), Value::Float(0.5), Value::Float(1.0), Value::Bool(false)],
    );
    assert_eq!(as_rot3(&interp_prop), [0, -36, 0]);
    let interp_const = h.call(
        "Object.RInterpTo(rotator,rotator,float,float,bool)",
        vec![h.rot3(0, 65000, 0), h.rot3(0, 464, 0), Value::Float(0.5), Value::Float(400.0), Value::Bool(true)],
    );
    assert_eq!(as_rot3(&interp_const), [0, -336, 0]);
    let interp_nan = h.call(
        "Object.RInterpTo(rotator,rotator,float,float,bool)",
        vec![h.rot3(10, 20, 30), h.rot3(100, 200, 300), Value::Float(f32::NAN), Value::Float(5.0)],
    );
    assert_eq!(as_rot3(&interp_nan), [10, 20, 30]);

    // RLerp shortest-path vs direct path.
    let rlerp_short = h.call(
        "Object.RLerp(rotator,rotator,float,bool)",
        vec![h.rot3(0, 65000, 0), h.rot3(0, 464, 0), Value::Float(0.5), Value::Bool(true)],
    );
    assert_eq!(as_rot3(&rlerp_short), [0, 65500, 0]); // 65000 + 500 = 65500 (-36 mod 65536)
    let rlerp_direct = h.call(
        "Object.RLerp(rotator,rotator,float,bool)",
        vec![h.rot3(0, 0, 0), h.rot3(0, 1000, 0), Value::Float(0.25), Value::Bool(false)],
    );
    assert_eq!(as_rot3(&rlerp_direct), [0, 250, 0]);

    // OrthoRotation round-trip against GetAxes, including +90 degree gimbal lock.
    for [p, y, r] in [
        [0, 0, 0],
        [3000, 12000, -5000],
        [-8192, 24576, 10000],
        [16384, 0, 8192],
        [-16384, 0, -4096],
    ] {
        let rot = h.rot3(p, y, r);
        let (_, outs) = h.call_out(
            "Object.GetAxes(rotator,vector,vector,vector)",
            vec![rot, h.vec3(0.0, 0.0, 0.0), h.vec3(0.0, 0.0, 0.0), h.vec3(0.0, 0.0, 0.0)],
            &[1, 2, 3],
        );
        let recovered = as_rot3(&h.call(
            "Object.OrthoRotation(vector,vector,vector)",
            vec![outs[1].clone(), outs[2].clone(), outs[3].clone()],
        ));
        for axis in 0..3 {
            let expected = [p, y, r][axis];
            assert!(
                (recovered[axis] - expected).abs() <= 2,
                "OrthoRotation round-trip [{p},{y},{r}] axis {axis}: got {} want {expected}",
                recovered[axis]
            );
        }
    }
    assert_eq!(
        as_rot3(&h.call(
            "Object.OrthoRotation(vector,vector,vector)",
            vec![h.vec3(f32::NAN, 0.0, 0.0), h.vec3(0.0, 1.0, 0.0), h.vec3(0.0, 0.0, 1.0)]
        )),
        [0, 0, 0]
    );

    // FindDeltaAngle: wrap-around, huge values (O(1)), NaN/Inf.
    let pi = std::f32::consts::PI;
    assert_close(
        as_f32(&h.call("Object.FindDeltaAngle(float,float)", vec![Value::Float(3.0), Value::Float(-3.0)])),
        2.0 * pi - 6.0,
        1e-5,
        "FindDeltaAngle wrap +",
    );
    assert_close(
        as_f32(&h.call("Object.FindDeltaAngle(float,float)", vec![Value::Float(0.0), Value::Float(1.0e20)])).abs(),
        as_f32(&h.call("Object.FindDeltaAngle(float,float)", vec![Value::Float(0.0), Value::Float(1.0e20)])).abs(),
        0.0,
        "FindDeltaAngle huge O(1) finite",
    );
    assert_eq!(
        as_f32(&h.call("Object.FindDeltaAngle(float,float)", vec![Value::Float(f32::INFINITY), Value::Float(0.0)])),
        0.0
    );
    assert_eq!(
        as_f32(&h.call("Object.FindDeltaAngle(float,float)", vec![Value::Float(f32::NAN), Value::Float(1.0)])),
        0.0
    );

    // ClampRotAxisFromBase & ClampRotAxisFromRange (including wraparound [65000, 536]).
    assert_eq!(
        h.call("Object.ClampRotAxisFromBase(int,int,int)", vec![Value::Int(5000), Value::Int(0), Value::Int(1000)]),
        Value::Int(1000)
    );
    assert_eq!(
        h.call("Object.ClampRotAxisFromBase(int,int,int)", vec![Value::Int(-5000), Value::Int(0), Value::Int(1000)]),
        Value::Int(-1000)
    );
    assert_eq!(
        h.call("Object.ClampRotAxisFromRange(int,int,int)", vec![Value::Int(100), Value::Int(65000), Value::Int(536)]),
        Value::Int(100)
    );
    assert_eq!(
        h.call("Object.ClampRotAxisFromRange(int,int,int)", vec![Value::Int(2000), Value::Int(65000), Value::Int(536)]),
        Value::Int(536)
    );

    // RotRand determinism & bRoll flag.
    let mut r1 = Harness::new(ParityMode::Off, 2026);
    let mut r2 = Harness::new(ParityMode::Off, 2026);
    let no_roll_1 = as_rot3(&r1.call("Object.RotRand(bool)", vec![Value::Bool(false)]));
    let no_roll_2 = as_rot3(&r2.call("Object.RotRand(bool)", vec![Value::Bool(false)]));
    assert_eq!(no_roll_1, no_roll_2);
    assert_eq!(no_roll_1[2], 0, "bRoll=false leaves Roll at 0");
    let with_roll_1 = as_rot3(&r1.call("Object.RotRand(bool)", vec![Value::Bool(true)]));
    let with_roll_2 = as_rot3(&r2.call("Object.RotRand(bool)", vec![Value::Bool(true)]));
    assert_eq!(with_roll_1, with_roll_2);
    assert!((0..65536).contains(&with_roll_1[0]) && (0..65536).contains(&with_roll_1[1]) && (0..65536).contains(&with_roll_1[2]));
}

#[test]
fn float_ease_range_string_array_object_and_quat_natives_work_end_to_end() {
    let mut h = Harness::new(ParityMode::Off, 5);

    // Float ease curves + range helpers + NaN/zero-span guards.
    assert_close(
        as_f32(&h.call("Object.FInterpEaseIn(float,float,float,float)", vec![Value::Float(0.0), Value::Float(10.0), Value::Float(0.5), Value::Float(2.0)])),
        2.5,
        1e-6,
        "FInterpEaseIn",
    );
    assert_close(
        as_f32(&h.call("Object.FInterpEaseOut(float,float,float,float)", vec![Value::Float(0.0), Value::Float(10.0), Value::Float(0.5), Value::Float(2.0)])),
        7.5,
        1e-6,
        "FInterpEaseOut",
    );
    assert_close(
        as_f32(&h.call("Object.FInterpEaseInOut(float,float,float,float)", vec![Value::Float(0.0), Value::Float(10.0), Value::Float(0.25), Value::Float(2.0)])),
        1.25,
        1e-6,
        "FInterpEaseInOut lower half",
    );
    assert_close(
        as_f32(&h.call("Object.FInterpEaseInOut(float,float,float,float)", vec![Value::Float(0.0), Value::Float(10.0), Value::Float(0.75), Value::Float(2.0)])),
        8.75,
        1e-6,
        "FInterpEaseInOut upper half",
    );
    assert_eq!(
        as_f32(&h.call("Object.FInterpEaseIn(float,float,float,float)", vec![Value::Float(0.0), Value::Float(10.0), Value::Float(f32::NAN), Value::Float(2.0)])),
        0.0
    );
    assert_close(
        as_f32(&h.call("Object.FPctByRange(float,float,float)", vec![Value::Float(75.0), Value::Float(50.0), Value::Float(100.0)])),
        0.5,
        1e-6,
        "FPctByRange",
    );
    assert_eq!(
        as_f32(&h.call("Object.FPctByRange(float,float,float)", vec![Value::Float(75.0), Value::Float(50.0), Value::Float(50.0)])),
        0.0
    );
    assert_close(
        as_f32(&h.call("Object.GetRangePctByValue(vector2d,float)", vec![h.vec2(10.0, 30.0), Value::Float(15.0)])),
        0.25,
        1e-6,
        "GetRangePctByValue",
    );
    assert_close(
        as_f32(&h.call("Object.GetRangeValueByPct(vector2d,float)", vec![h.vec2(10.0, 30.0), Value::Float(0.25)])),
        15.0,
        1e-6,
        "GetRangeValueByPct",
    );
    assert_eq!(
        as_f32(&h.call("Object.GetRangePctByValue(vector2d,float)", vec![h.vec2(10.0, 10.0), Value::Float(15.0)])),
        0.0
    );

    // Split, JoinArray, ToHex.
    assert_eq!(
        h.call("Object.Split(string,string,bool)", vec![Value::string("Pkg.Grp.Item"), Value::string("."), Value::Bool(true)]),
        Value::string("Grp.Item")
    );
    assert_eq!(
        h.call("Object.Split(string,string,bool)", vec![Value::string("Pkg.Grp.Item"), Value::string("."), Value::Bool(false)]),
        Value::string(".Grp.Item")
    );
    assert_eq!(
        h.call("Object.Split(string,string,bool)", vec![Value::string("NoMatch"), Value::string(":"), Value::Bool(true)]),
        Value::string("")
    );
    assert_eq!(
        h.call("Object.Split(string,string,bool)", vec![Value::string("Any"), Value::string(""), Value::Bool(true)]),
        Value::string("")
    );

    let arr = Value::array(vec![
        Value::string("Alpha"),
        Value::string(""),
        Value::string("Beta"),
        Value::string("Gamma"),
    ]);
    let (_, outs) = h.call_out(
        "Object.JoinArray(array,string,string,bool)",
        vec![arr.clone(), Value::string("old")],
        &[1],
    );
    assert_eq!(outs[1], Value::string("Alpha,Beta,Gamma"));
    let (_, outs) = h.call_out(
        "Object.JoinArray(array,string,string,bool)",
        vec![arr, Value::string(""), Value::string(" | "), Value::Bool(false)],
        &[1],
    );
    assert_eq!(outs[1], Value::string("Alpha |  | Beta | Gamma"));
    let (_, outs) = h.call_out(
        "Object.JoinArray(array,string,string,bool)",
        vec![Value::array(vec![]), Value::string("cleared")],
        &[1],
    );
    assert_eq!(outs[1], Value::string(""));

    // JoinArray size bound (1 MiB) refuses cleanly without panic/OOM.
    let big_piece = Value::string(&"A".repeat(65_536));
    let huge_arr = Value::array(vec![big_piece; 20]);
    let err = h
        .try_call(
            "Object.JoinArray(array,string,string,bool)",
            None,
            vec![huge_arr, Value::string("")],
            &[1],
        )
        .unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "expected bounded script error, got {err:?}");

    assert_eq!(h.call("Object.ToHex(int)", vec![Value::Int(0)]), Value::string("00000000"));
    assert_eq!(h.call("Object.ToHex(int)", vec![Value::Int(255)]), Value::string("000000FF"));
    assert_eq!(h.call("Object.ToHex(int)", vec![Value::Int(-1)]), Value::string("FFFFFFFF"));
    assert_eq!(h.call("Object.ToHex(int)", vec![Value::Int(0x1234_ABCD)]), Value::string("1234ABCD"));

    // IsPendingKill & GetPackageName.
    assert_eq!(h.call_on("Object.IsPendingKill()", None, vec![]), Value::Bool(true));
    let pkg = h.vm.space.alloc(h.package_class, "SyntheticPkg", None, Origin::Runtime).unwrap();
    let actor = h.vm.space.alloc(h.actor, "Hero_0", Some(pkg), Origin::Runtime).unwrap();
    let loose = h.vm.space.alloc(h.actor, "Loose_0", None, Origin::Runtime).unwrap();
    assert_eq!(h.call_on("Object.IsPendingKill()", Some(actor), vec![]), Value::Bool(false));

    let Value::Name(pkg_name) = h.call_on("Object.GetPackageName()", Some(actor), vec![]) else {
        panic!("expected Name");
    };
    assert_eq!(h.vm.space.names.text(pkg_name), "SyntheticPkg");
    assert_eq!(
        h.call_on("Object.GetPackageName()", Some(loose), vec![]),
        Value::Name(NameId::NONE)
    );
    assert_eq!(
        h.call_on("Object.GetPackageName()", None, vec![]),
        Value::Name(NameId::NONE)
    );

    // Outer cycle must terminate cleanly with NameId::NONE.
    let cyc_a = h.vm.space.alloc(h.object, "CycA", None, Origin::Runtime).unwrap();
    let cyc_b = h.vm.space.alloc(h.object, "CycB", Some(cyc_a), Origin::Runtime).unwrap();
    h.vm.space.heap.get_mut(cyc_a).unwrap().outer = Some(cyc_b);
    assert_eq!(
        h.call_on("Object.GetPackageName()", Some(cyc_a), vec![]),
        Value::Name(NameId::NONE)
    );

    // Flagging bDeleteMe or marking destroyed flips IsPendingKill to true.
    let delete_prop = h.vm.space.prop(h.actor, "bDeleteMe").unwrap();
    h.vm.space
        .write(actor, PropAddr::scalar(delete_prop), Value::Bool(true))
        .unwrap();
    assert_eq!(h.call_on("Object.IsPendingKill()", Some(actor), vec![]), Value::Bool(true));
    h.vm.space.heap.get_mut(loose).unwrap().destroyed = true;
    assert_eq!(h.call_on("Object.IsPendingKill()", Some(loose), vec![]), Value::Bool(true));

    // Quaternions: axis-angle, product, invert, dot, rotate, rotator round-trip, slerp shortest-path.
    let q_z90 = h.call(
        "Object.QuatFromAxisAndAngle(vector,float)",
        vec![h.vec3(0.0, 0.0, 1.0), Value::Float(std::f32::consts::FRAC_PI_2)],
    );
    let q_rot_x = h.call(
        "Object.QuatRotateVector(quat,vector)",
        vec![q_z90.clone(), h.vec3(1.0, 0.0, 0.0)],
    );
    assert_vec_close(as_vec3(&q_rot_x), [0.0, 1.0, 0.0], 1e-5, "QuatRotateVector Z90");

    let q_inv = h.call("Object.QuatInvert(quat)", vec![q_z90.clone()]);
    let q_id = h.call("Object.QuatProduct(quat,quat)", vec![q_z90.clone(), q_inv]);
    let [ix, iy, iz, iw] = as_quat4(&q_id);
    assert_close(ix, 0.0, 1e-5, "Q*Q^-1 X");
    assert_close(iy, 0.0, 1e-5, "Q*Q^-1 Y");
    assert_close(iz, 0.0, 1e-5, "Q*Q^-1 Z");
    assert_close(iw, 1.0, 1e-5, "Q*Q^-1 W");
    assert_close(
        as_f32(&h.call("Object.QuatDot(quat,quat)", vec![q_z90.clone(), q_z90.clone()])),
        1.0,
        1e-5,
        "QuatDot unit",
    );

    // QuatFromRotator <-> QuatRotateVector <-> QuatToRotator agreement across 3D rotations.
    for [p, y, r] in [[0, 16384, 0], [4096, 12288, -6144], [-5000, -14000, 8000]] {
        let rot = h.rot3(p, y, r);
        let q = h.call("Object.QuatFromRotator(rotator)", vec![rot.clone()]);
        let probe = h.vec3(2.0, -3.0, 5.0);
        let via_rot = as_vec3(&h.call("Object.<<(vector,rotator)", vec![probe.clone(), rot]));
        let via_quat = as_vec3(&h.call("Object.QuatRotateVector(quat,vector)", vec![q.clone(), probe]));
        assert_vec_close(via_quat, via_rot, 1e-4, "QuatRotateVector == V << R");
        let back_rot = as_rot3(&h.call("Object.QuatToRotator(quat)", vec![q]));
        for axis in 0..3 {
            let expected = [p, y, r][axis];
            assert!(
                (back_rot[axis] - expected).abs() <= 2,
                "QuatToRotator round-trip [{p},{y},{r}] axis {axis}: got {} want {expected}",
                back_rot[axis]
            );
        }
    }

    // QuatSlerp shortest path on antipodal equivalent quaternions + NaN guard.
    let q_ident = h.quat4(0.0, 0.0, 0.0, 1.0);
    let q_neg_z90 = {
        let [x, y, z, w] = as_quat4(&q_z90);
        h.quat4(-x, -y, -z, -w)
    };
    let mid = h.call(
        "Object.QuatSlerp(quat,quat,float,bool)",
        vec![q_ident.clone(), q_neg_z90, Value::Float(0.5), Value::Bool(true)],
    );
    let mid_rot = as_rot3(&h.call("Object.QuatToRotator(quat)", vec![mid]));
    assert!((mid_rot[1] - 8192).abs() <= 2, "expected ~45 deg yaw, got {mid_rot:?}");
    let nan_slerp = h.call(
        "Object.QuatSlerp(quat,quat,float,bool)",
        vec![q_ident, q_z90, Value::Float(f32::NAN), Value::Bool(true)],
    );
    let [nx, ny, nz, nw] = as_quat4(&nan_slerp);
    assert!(nx.is_finite() && ny.is_finite() && nz.is_finite() && nw.is_finite());
}

#[test]
fn synthetic_bytecode_e2e_runs_wave17_natives_dynamic_arrays_and_step_limit() {
    const NATIVE: u32 = 0x400 | 0x20000 | 0x1;
    const SCRIPT: u32 = 0x1 | 0x2 | 0x20000;

    let mut t = ScriptToy::with_imports(&[
        "Class",
        "Function",
        "IntProperty",
        "FloatProperty",
        "BoolProperty",
        "StrProperty",
        "ArrayProperty",
    ]);
    let object = t.class("Object", 0);

    // Declare native ToHex(int) -> string, Split(string, string, bool) -> string, and
    // JoinArray(array, out string, string, bool) in synthetic Core.upk.
    let to_hex = t.function(
        object,
        "ToHex",
        &[Param::new("Int", "A")],
        Some(("Str", 0)),
        &[],
        &FunctionSpec::new(NATIVE | 0x2000, "ToHex"),
        |_| None,
    );
    let split = t.function(
        object,
        "Split",
        &[
            Param::new("Str", "Text"),
            Param::new("Str", "Sep"),
            Param::new("Bool", "bOmit"),
        ],
        Some(("Str", 0)),
        &[],
        &FunctionSpec::new(NATIVE | 0x2000, "Split"),
        |_| None,
    );
    let join_inner = t.prop("Str", 0, "JoinInner", 0, 0);
    let mut join_arr_param = Param::new("Array", "Items");
    join_arr_param.type_ref = join_inner;
    let mut out_str = Param::new("Str", "OutResult");
    out_str.flags = CPF_OUT;
    let join_array = t.function(
        object,
        "JoinArray",
        &[
            join_arr_param,
            out_str,
            Param::new("Str", "Delim"),
            Param::new("Bool", "bIgnoreBlanks"),
        ],
        None,
        &[],
        &FunctionSpec::new(NATIVE | 0x2000, "JoinArray"),
        |_| None,
    );
    t.p.set_outer(join_inner, join_array.get("Items"));

    // Script function: calls ToHex(0x0000002A) then Split("0000002A", "000000", true) -> "2A".
    t.function(
        object,
        "RunHexSplit",
        &[],
        Some(("Str", 0)),
        &[],
        &FunctionSpec::new(SCRIPT, "RunHexSplit"),
        |_| {
            let mut a = Asm::new();
            a.stmt().raw(&[0x04]); // Return
            a.final_function(split.function, |a| {
                a.final_function(to_hex.function, |a| {
                    a.int_const(0x2A);
                });
                a.raw(&[0x1F]).raw(b"000000\0");
                a.raw(&[0x27]); // True
            });
            a.end();
            Some(a)
        },
    );

    // Script function: exercises empty/negative/OOB dynamic array reads, AddItem, and JoinArray out-param aliasing.
    let items_inner = t.prop("Str", 0, "ItemsInner", 0, 0);
    let mut items_param = Param::new("Array", "Items");
    items_param.type_ref = items_inner;
    let arr_fn = t.function(
        object,
        "RunDynArrayAndJoin",
        &[items_param],
        Some(("Str", 0)),
        &[("Str", "Joined")],
        &FunctionSpec::new(SCRIPT, "RunDynArrayAndJoin"),
        |ids| {
            let items = ids.get("Items");
            let joined = ids.get("Joined");
            let mut a = Asm::new();
            // OOB read on empty array (-1 and 5): must not panic.
            a.stmt().raw(&[0x10]).int_const(-1).local(items);
            a.stmt().raw(&[0x10]).int_const(5).local(items);
            // AddItem("First"), AddItem(""), AddItem("Second").
            for text in [b"First\0".as_slice(), b"\0".as_slice(), b"Second\0".as_slice()] {
                a.stmt().raw(&[0x55]).local(items).w(0);
                a.raw(&[0x1F]).raw(text);
                a.raw(&[0x16]);
            }
            // JoinArray(Items, Joined, "-", true) -> Joined = "First-Second".
            a.stmt().final_function(join_array.function, |a| {
                a.local(items);
                a.local(joined);
                a.raw(&[0x1F]).raw(b"-\0");
                a.raw(&[0x27]); // True (ignore blanks)
            });
            // Return Joined.
            a.stmt().raw(&[0x04]).local(joined);
            a.end();
            Some(a)
        },
    );
    t.p.set_outer(items_inner, arr_fn.get("Items"));

    // Script function with deliberate infinite loop to verify gas / step metering stops cleanly.
    t.function(
        object,
        "SpinForever",
        &[],
        None,
        &[],
        &FunctionSpec::new(SCRIPT, "SpinForever"),
        |_| {
            let mut a = Asm::new();
            let loop_start = a.here() as u16;
            a.stmt().raw(&[0x06]).w(loop_start); // Jump loop_start
            a.end();
            Some(a)
        },
    );

    let bytes = t.build();
    let dir = std::env::temp_dir().join(format!("ow-vm-w17-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);

    let defs = DefStore::from_synthetic(
        &dir,
        &[("Core.upk", bytes.as_slice())],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    natives_core::register(&mut vm).unwrap();

    let run_fn = vm.find_function("Core.Object.RunHexSplit").unwrap();
    let out = vm.call(run_fn, None, vec![]).unwrap();
    assert_eq!(out.ret, Value::string("2A"));

    let join_fn = vm.find_function("Core.Object.RunDynArrayAndJoin").unwrap();
    let joined_out = vm.call(join_fn, None, vec![]).unwrap();
    assert_eq!(joined_out.ret, Value::string("First-Second"));

    // Verify bounded step metering stops infinite bytecode loop with VmError::StepLimit.
    vm.limits.step_limit = 50;
    let spin_fn = vm.find_function("Core.Object.SpinForever").unwrap();
    let err = vm.call(spin_fn, None, vec![]).unwrap_err();
    assert_eq!(err, VmError::StepLimit);

    drop(vm);
    let _ = std::fs::remove_dir_all(&dir);
}
