//! Owner: lane H-WORLD. The world thread on invented packages (AGENTS.md rule 9): an `Engine.upk` with `Actor`,
//! `WorldInfo` and `Pawn`, and a map whose level lists a `WorldInfo`, an actor and a pawn.

use std::sync::atomic::{AtomicU32, Ordering};

use ow_object::value::StructValue;
use ow_package::testkit::script::ScriptToy;
use ow_package::testkit::reflect::{toy_array_of, toy_struct};
use ow_package::testkit::{Export, PackageBuilder, ints};

use super::*;

static NEXT: AtomicU32 = AtomicU32::new(0);

/// `Engine.upk`: `Object`, `Vector`, `Rotator`, `Actor` with what the world's tick reads, `WorldInfo` with the time
/// fields, `Pawn`, `World` and `Level`.
fn engine() -> Vec<u8> {
    engine_with(true)
}

/// [`engine`], whose `SeqEvent_RemoteEvent` declares no `EventName` unless `remote_named` (delta review of #436,
/// finding 4: a remote event whose name does not read).
fn engine_with(remote_named: bool) -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&[
        "Class",
        "Function",
        "State",
        "ScriptStruct",
        "Enum",
        "IntProperty",
        "FloatProperty",
        "BoolProperty",
        "NameProperty",
        "ByteProperty",
        "ObjectProperty",
        "ClassProperty",
        "ArrayProperty",
        "StructProperty",
        "StrProperty",
    ]);
    let object = t.class("Object", 0);
    let vector = toy_struct(&mut t, object, "Vector", None);
    for f in ["X", "Y", "Z"] {
        t.prop("Float", vector, f, 0, 0);
    }
    let rotator = toy_struct(&mut t, object, "Rotator", None);
    for f in ["Pitch", "Yaw", "Roll"] {
        t.prop("Int", rotator, f, 0, 0);
    }
    let actor = t.class("Actor", object);
    let mut payload = ints(&[0]);
    payload.extend_from_slice(&t.none);
    let values = ["PHYS_None", "PHYS_Walking", "PHYS_Falling", "PHYS_Rotating", "PHYS_Interpolating"];
    payload.extend(ints(&[0, values.len() as i32]));
    for v in values {
        let bytes = t.p.fname(v, 0);
        payload.extend_from_slice(&bytes);
    }
    let mut e = Export::new(t.import("Enum"), "EPhysics", payload);
    e.outer = actor;
    let physics = t.p.add_export_with(e);
    for b in ["bDeleteMe", "bPendingDelete"] {
        t.prop("Bool", actor, b, 0, 0);
    }
    for b in ["Role", "RemoteRole", "TickGroup"] {
        t.prop("Byte", actor, b, 0, 0);
    }
    t.prop("Byte", actor, "Physics", 0, physics);
    t.prop("Float", actor, "LifeSpan", 0, 0);
    t.prop("Object", actor, "Base", 0, actor);
    t.prop("Struct", actor, "Location", 0, vector);
    t.prop("Struct", actor, "Rotation", 0, rotator);
    let world_info = t.class("WorldInfo", actor);
    for f in ["TimeSeconds", "RealTimeSeconds", "TimeDilation", "DeltaSeconds"] {
        t.prop("Float", world_info, f, 0, 0);
    }
    toy_array_of(&mut t, world_info, "StreamingLevels", "Object", object);
    // The Kismet classes the Matinee scan reads (lane H-PHYSICS-MODES review r1): an op, its link struct, the plain
    // object variable, a subclass of it, a named variable and a scalar one.
    let link = toy_struct(&mut t, object, "SeqVarLink", None);
    toy_array_of(&mut t, link, "LinkedVariables", "Object", object);
    // The Kismet graph's classes (lane H-MATINEE review r1): ops with output links, events, actions, sequences.
    let input_link = toy_struct(&mut t, object, "SeqOpOutputInputLink", None);
    let sequence_op = t.class("SequenceOp", object);
    t.prop("Object", input_link, "LinkedOp", 0, sequence_op);
    let output_link = toy_struct(&mut t, object, "SeqOpOutputLink", None);
    toy_array_of(&mut t, output_link, "Links", "Struct", input_link);
    t.prop_tail("Str", output_link, "LinkDesc", 0, &[]);
    toy_array_of(&mut t, sequence_op, "OutputLinks", "Struct", output_link);
    let event = t.class("SequenceEvent", sequence_op);
    let action = t.class("SequenceAction", sequence_op);
    t.class("Sequence", sequence_op);
    for e in ["SeqEvent_LevelLoaded", "SeqEvent_Touch", "SeqEvent_SequenceActivated", "SeqEvent_Mission"] {
        t.class(e, event);
    }
    let remote = t.class("SeqEvent_RemoteEvent", event);
    if remote_named {
        t.prop("Name", remote, "EventName", 0, 0);
    }
    let activate = t.class("SeqAct_ActivateRemoteEvent", action);
    t.prop("Name", activate, "EventName", 0, 0);
    let finish = t.class("SeqAct_FinishSequence", action);
    t.prop_tail("Str", finish, "OutputLabel", 0, &[]);
    let interp = t.class("SeqAct_Interp", action);
    toy_array_of(&mut t, interp, "VariableLinks", "Struct", link);
    // The movement track's classes: the curve structs, the track and its enums.
    let enum_export = |t: &mut ScriptToy, outer: i32, name: &str, values: &[&str]| {
        let mut payload = ints(&[0]);
        payload.extend_from_slice(&t.none);
        payload.extend(ints(&[0, values.len() as i32]));
        for v in values {
            let bytes = t.p.fname(v, 0);
            payload.extend_from_slice(&bytes);
        }
        let mut e = Export::new(t.import("Enum"), name, payload);
        e.outer = outer;
        t.p.add_export_with(e)
    };
    let curve_mode = enum_export(&mut t, object, "EInterpCurveMode", &[
        "CIM_Linear",
        "CIM_CurveAuto",
        "CIM_Constant",
        "CIM_CurveUser",
        "CIM_CurveBreak",
        "CIM_CurveAutoClamped",
    ]);
    let curve_method = enum_export(&mut t, object, "EInterpCurveMethod", &[
        "IMT_UseFixedTangentEvalAndNewAutoTangents",
        "IMT_UseFixedTangentEval",
        "IMT_UseBrokenTangentEval",
    ]);
    let point = toy_struct(&mut t, object, "InterpCurvePointVector", None);
    t.prop("Float", point, "InVal", 0, 0);
    for v in ["OutVal", "ArriveTangent", "LeaveTangent"] {
        t.prop("Struct", point, v, 0, vector);
    }
    t.prop("Byte", point, "InterpMode", 0, curve_mode);
    let curve = toy_struct(&mut t, object, "InterpCurveVector", None);
    toy_array_of(&mut t, curve, "Points", "Struct", point);
    t.prop("Byte", curve, "InterpMethod", 0, curve_method);
    let track = t.class("InterpTrackMove", object);
    let frame = enum_export(&mut t, track, "EInterpTrackMoveFrame", &["IMF_World", "IMF_RelativeToInitial"]);
    let rot = enum_export(&mut t, track, "EInterpTrackMoveRotMode", &["IMR_Keyframed", "IMR_LookAtGroup", "IMR_Ignore"]);
    for c in ["PosTrack", "EulerTrack"] {
        t.prop("Struct", track, c, 0, curve);
    }
    t.prop("Byte", track, "MoveFrame", 0, frame);
    t.prop("Byte", track, "RotMode", 0, rot);
    for b in ["bUseQuatInterpolation", "bDisableMovement"] {
        t.prop("Bool", track, b, 0, 0);
    }
    let var = t.class("SeqVar_Object", object);
    t.prop("Object", var, "ObjValue", 0, object);
    t.class("SeqVar_ObjectList", var);
    let named = t.class("SeqVar_Named", object);
    t.prop("Name", named, "FindVarName", 0, 0);
    t.class("SeqVar_Float", object);
    let streaming = t.class("LevelStreaming", object);
    t.prop("Name", streaming, "PackageName", 0, 0);
    t.class("Pawn", actor);
    t.class("World", object);
    t.class("Level", object);
    t.p.build()
}

/// What [`map`] holds of Kismet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kismet {
    None,
    /// The Matinee scan's export walk (review r2 of #420).
    Walk,
    /// A remote event `Go` starting a Matinee op whose object variable holds `Pawn_0` (delta review of #436,
    /// finding 5). In [`builder_files`], the streamed level is then [`Kismet::RemoteSource`].
    RemoteTarget,
    /// A level that places no actor (it lists only its `WorldInfo`), with a level-loaded event firing `Go`.
    RemoteSource,
}

/// One output (`desc`) linking to `targets`, as an `OutputLinks` tag.
fn output_links(p: &mut PackageBuilder, desc: &str, targets: &[i32]) -> Vec<u8> {
    let mut links = Vec::new();
    for &t in targets {
        links.extend(p.object_tag("LinkedOp", t));
        links.extend_from_slice(&p.none());
    }
    let mut element = p.array_tag("Links", i32::try_from(targets.len()).unwrap(), &links);
    element.extend(p.str_tag("LinkDesc", desc));
    element.extend_from_slice(&p.none());
    p.array_tag("OutputLinks", 1, &element)
}

/// A map: `TheWorld` (1), `PersistentLevel` (2), `WorldInfo_0` (3, time dilation 1), `Actor_0` (4), `Pawn_0` (5);
/// the level lists 3, a null, 4 and 5 (only 3 for [`Kismet::RemoteSource`]). The pawn's `RemoteRole` is `remote_role`, and its `Physics` is `physics` when
/// given. With `streaming`, the `WorldInfo` names that level through a `LevelStreaming` (6).
fn map(remote_role: u8, physics: Option<&str>, streaming: Option<&str>, kismet: Kismet) -> Vec<u8> {
    let mut p = PackageBuilder::new_empty();
    p.names(["None"]);
    let engine = p.add_import("Core", "Package", 0, "Engine");
    let class = |p: &mut PackageBuilder, name: &str| p.add_import("Core", "Class", engine, name);
    let (world, level, world_info, actor, pawn, level_streaming) = (
        class(&mut p, "World"),
        class(&mut p, "Level"),
        class(&mut p, "WorldInfo"),
        class(&mut p, "Actor"),
        class(&mut p, "Pawn"),
        class(&mut p, "LevelStreaming"),
    );
    let add = |p: &mut PackageBuilder, class: i32, name: &str, outer: i32, prefix: usize, tags: Vec<Vec<u8>>, tail: Vec<u8>| {
        let mut body = vec![0u8; prefix];
        for t in tags {
            body.extend_from_slice(&t);
        }
        body.extend_from_slice(&p.none());
        body.extend(tail);
        let mut export = Export::new(class, name, body);
        export.outer = outer;
        p.add_export_with(export)
    };
    assert_eq!(add(&mut p, world, "TheWorld", 0, 4, Vec::new(), Vec::new()), 1);
    let mut tail = if kismet == Kismet::RemoteSource { ints(&[2, 1, 3]) } else { ints(&[2, 4, 3, 0, 4, 5]) };
    tail.extend(ints(&[7]));
    tail.extend_from_slice(b"unreal\0");
    assert_eq!(add(&mut p, level, "PersistentLevel", 1, 4, Vec::new(), tail), 2);
    let role = p.byte_tag("Role", 3);
    let mut wi_tags = vec![role.clone(), p.float_tag("TimeDilation", 1.0)];
    if streaming.is_some() {
        wi_tags.push(p.array_tag("StreamingLevels", 1, &ints(&[6])));
    }
    assert_eq!(add(&mut p, world_info, "WorldInfo_0", 2, 26, wi_tags, Vec::new()), 3);
    assert_eq!(add(&mut p, actor, "Actor_0", 2, 26, vec![role.clone()], Vec::new()), 4);
    let mut tags = vec![role, p.byte_tag("RemoteRole", remote_role)];
    if let Some(mode) = physics {
        tags.push(p.enum_tag("Physics", "EPhysics", mode));
    }
    assert_eq!(add(&mut p, pawn, "Pawn_0", 2, 26, tags, Vec::new()), 5);
    if let Some(name) = streaming {
        let tags = vec![p.name_tag("PackageName", name)];
        assert_eq!(add(&mut p, level_streaming, "LevelStreaming_0", 3, 4, tags, Vec::new()), 6);
    }
    if kismet == Kismet::Walk {
        // The Matinee scan's export walk (review r2 of #420): one Matinee op, two exports of a class that does not
        // resolve (the second from the walk's cache), and one export of a class on NOT_OP_CLASSES (a package object).
        let core = p.add_import("Core", "Package", 0, "Core");
        let package_class = p.add_import("Core", "Class", core, "Package");
        let interp = class(&mut p, "SeqAct_Interp");
        let unknown = class(&mut p, "NoSuchOp");
        add(&mut p, interp, "SeqAct_Interp_0", 0, 4, Vec::new(), Vec::new());
        add(&mut p, unknown, "NoSuchOp_0", 0, 4, Vec::new(), Vec::new());
        add(&mut p, unknown, "NoSuchOp_1", 0, 4, Vec::new(), Vec::new());
        add(&mut p, package_class, "SomeGroup", 0, 4, Vec::new(), Vec::new());
    }
    if kismet == Kismet::RemoteTarget {
        let (var_class, interp, remote) =
            (class(&mut p, "SeqVar_Object"), class(&mut p, "SeqAct_Interp"), class(&mut p, "SeqEvent_RemoteEvent"));
        let value = p.object_tag("ObjValue", 5);
        let var = add(&mut p, var_class, "SeqVar_Object_0", 0, 4, vec![value], Vec::new());
        let mut link = p.array_tag("LinkedVariables", 1, &ints(&[var]));
        link.extend_from_slice(&p.none());
        let links = p.array_tag("VariableLinks", 1, &link);
        let op = add(&mut p, interp, "SeqAct_Interp_0", 0, 4, vec![links], Vec::new());
        let name = p.name_tag("EventName", "Go");
        let out = output_links(&mut p, "Out", &[op]);
        add(&mut p, remote, "RemoteEvent_Go", 0, 4, vec![name, out], Vec::new());
    }
    if kismet == Kismet::RemoteSource {
        let (loaded, activate) = (class(&mut p, "SeqEvent_LevelLoaded"), class(&mut p, "SeqAct_ActivateRemoteEvent"));
        let name = p.name_tag("EventName", "Go");
        let action = add(&mut p, activate, "Activate_Go", 0, 4, vec![name], Vec::new());
        let out = output_links(&mut p, "Out", &[action]);
        add(&mut p, loaded, "LevelLoaded_0", 0, 4, vec![out], Vec::new());
    }
    p.build()
}

/// The exports of [`kismet_package_with`], by index.
mod k {
    pub const PARENT: i32 = 1;
    pub const CHILD: i32 = 2;
    pub const LOADED: i32 = 3;
    pub const FINISH: i32 = 4;
    pub const EXIT_OP: i32 = 5;
    pub const PING: i32 = 6;
    pub const PING_ACTION: i32 = 7;
    pub const REMOTE_OP: i32 = 8;
    pub const TOUCH: i32 = 9;
    pub const TOUCH_OP: i32 = 10;
    pub const LONE_OP: i32 = 11;
    pub const TRACK: i32 = 12;
    pub const NAN_TRACK: i32 = 13;
    pub const LOAD_ENTRY: i32 = 14;
    pub const GATED: i32 = 15;
    pub const GATE_TOUCH: i32 = 16;
    pub const GATE_FINISH: i32 = 17;
    pub const GATED_OP: i32 = 18;
}

/// A Vector's native body: three floats.
fn vector_bytes(v: [f32; 3]) -> Vec<u8> {
    v.iter().flat_map(|f| f.to_le_bytes()).collect()
}

/// `Test_K.upk` ([`kismet_package_with`]), an invented Kismet package (review r1 of #436), every op read through `read_graph`:
/// - a parent sequence (1) and a child sequence (2) in it; in the child, a level-loaded event (3) linked to a finish op
///   (4) labelled `Out`; the child's output `Out` links to a Matinee op in the parent (5): the exit edge;
/// - a remote event `Ping` (6) linked to an action firing `Ping` (7), which the name edge closes into a cycle, and the
///   event also linked to a Matinee op (8);
/// - a touch event (9) linked to a Matinee op (10), and a Matinee op nothing links to (11);
/// - a movement track (12): position keys at 0 and 2 s with a broken-tangent curve segment, and Euler yaw from 0 to
///   720 degrees (two turns); and a track (13) whose middle key time is NaN;
/// - (delta review of #436, finding 3) a level-loaded event (14) entering a second child sequence (15), in which only a
///   touch (16) reaches the finish op (17) labelled `Done`; the child's output `Done` links to a Matinee op (18).
///
/// The remote event `Ping` (6) has no `EventName` tag unless `remote_named` (for [`engine_with`]`(false)`).
fn kismet_package_with(remote_named: bool) -> Vec<u8> {
    let mut p = PackageBuilder::new_empty();
    p.names(["None"]);
    let engine = p.add_import("Core", "Package", 0, "Engine");
    let class = |p: &mut PackageBuilder, name: &str| p.add_import("Core", "Class", engine, name);
    let classes: Vec<i32> = [
        "Sequence",
        "SeqEvent_LevelLoaded",
        "SeqAct_FinishSequence",
        "SeqAct_Interp",
        "SeqEvent_RemoteEvent",
        "SeqAct_ActivateRemoteEvent",
        "SeqEvent_Touch",
        "InterpTrackMove",
    ]
    .iter()
    .map(|c| class(&mut p, c))
    .collect();
    let (sequence, loaded, finish, interp, remote, activate, touch, track) =
        (classes[0], classes[1], classes[2], classes[3], classes[4], classes[5], classes[6], classes[7]);
    let outputs = output_links;
    let add = |p: &mut PackageBuilder, class: i32, name: &str, outer: i32, tags: Vec<Vec<u8>>| {
        let mut body = vec![0u8; 4];
        for t in tags {
            body.extend_from_slice(&t);
        }
        body.extend_from_slice(&p.none());
        let mut export = Export::new(class, name, body);
        export.outer = outer;
        p.add_export_with(export)
    };
    assert_eq!(add(&mut p, sequence, "Main_Sequence", 0, Vec::new()), k::PARENT);
    let child_out = outputs(&mut p, "Out", &[k::EXIT_OP]);
    assert_eq!(add(&mut p, sequence, "Child", k::PARENT, vec![child_out]), k::CHILD);
    let to_finish = outputs(&mut p, "Out", &[k::FINISH]);
    assert_eq!(add(&mut p, loaded, "LevelLoaded_0", k::CHILD, vec![to_finish]), k::LOADED);
    let label = p.str_tag("OutputLabel", "Out");
    assert_eq!(add(&mut p, finish, "Finish_0", k::CHILD, vec![label]), k::FINISH);
    assert_eq!(add(&mut p, interp, "Interp_Exit", k::PARENT, Vec::new()), k::EXIT_OP);
    let mut ping = if remote_named { vec![p.name_tag("EventName", "Ping")] } else { Vec::new() };
    ping.push(outputs(&mut p, "Out", &[k::PING_ACTION, k::REMOTE_OP]));
    assert_eq!(add(&mut p, remote, "RemoteEvent_0", k::PARENT, ping), k::PING);
    let fire = p.name_tag("EventName", "Ping");
    assert_eq!(add(&mut p, activate, "Activate_0", k::PARENT, vec![fire]), k::PING_ACTION);
    assert_eq!(add(&mut p, interp, "Interp_Remote", k::PARENT, Vec::new()), k::REMOTE_OP);
    let touched = outputs(&mut p, "Touched", &[k::TOUCH_OP]);
    assert_eq!(add(&mut p, touch, "Touch_0", k::PARENT, vec![touched]), k::TOUCH);
    assert_eq!(add(&mut p, interp, "Interp_Touch", k::PARENT, Vec::new()), k::TOUCH_OP);
    assert_eq!(add(&mut p, interp, "Interp_Lone", k::PARENT, Vec::new()), k::LONE_OP);
    // A key: time, value, arrive and leave tangents, mode.
    let key = |p: &mut PackageBuilder, time: f32, value: [f32; 3], leave: [f32; 3], mode: &str| {
        let mut body = p.float_tag("InVal", time);
        body.extend(p.struct_tag("OutVal", "Vector", &vector_bytes(value)));
        body.extend(p.struct_tag("ArriveTangent", "Vector", &vector_bytes([0.0; 3])));
        body.extend(p.struct_tag("LeaveTangent", "Vector", &vector_bytes(leave)));
        body.extend(p.enum_tag("InterpMode", "EInterpCurveMode", mode));
        body.extend_from_slice(&p.none());
        body
    };
    let curve = |p: &mut PackageBuilder, name: &str, keys: Vec<Vec<u8>>, method: &str| {
        let n = i32::try_from(keys.len()).unwrap();
        let mut body = p.array_tag("Points", n, &keys.concat());
        body.extend(p.enum_tag("InterpMethod", "EInterpCurveMethod", method));
        body.extend_from_slice(&p.none());
        p.struct_tag(name, "InterpCurveVector", &body)
    };
    let broken = "IMT_UseBrokenTangentEval";
    let pos_keys = vec![
        key(&mut p, 0.0, [0.0; 3], [1.0, 0.0, 0.0], "CIM_CurveBreak"),
        key(&mut p, 2.0, [0.0; 3], [0.0; 3], "CIM_Linear"),
    ];
    let pos = curve(&mut p, "PosTrack", pos_keys, broken);
    let euler_keys = vec![
        key(&mut p, 0.0, [0.0; 3], [0.0; 3], "CIM_Linear"),
        key(&mut p, 2.0, [0.0, 0.0, 720.0], [0.0; 3], "CIM_Linear"),
    ];
    let euler = curve(&mut p, "EulerTrack", euler_keys, broken);
    let frame = p.enum_tag("MoveFrame", "EInterpTrackMoveFrame", "IMF_RelativeToInitial");
    let rot = p.enum_tag("RotMode", "EInterpTrackMoveRotMode", "IMR_Keyframed");
    assert_eq!(add(&mut p, track, "InterpTrackMove_0", k::PARENT, vec![pos, euler, frame, rot]), k::TRACK);
    let nan_keys = vec![
        key(&mut p, 0.0, [0.0; 3], [0.0; 3], "CIM_Linear"),
        key(&mut p, f32::NAN, [1.0; 3], [0.0; 3], "CIM_Linear"),
        key(&mut p, 2.0, [2.0; 3], [0.0; 3], "CIM_Linear"),
    ];
    let nan_pos = curve(&mut p, "PosTrack", nan_keys, broken);
    let empty = curve(&mut p, "EulerTrack", Vec::new(), broken);
    let frame = p.enum_tag("MoveFrame", "EInterpTrackMoveFrame", "IMF_World");
    let rot = p.enum_tag("RotMode", "EInterpTrackMoveRotMode", "IMR_Keyframed");
    assert_eq!(add(&mut p, track, "InterpTrackMove_NaN", k::PARENT, vec![nan_pos, empty, frame, rot]), k::NAN_TRACK);
    let enter = outputs(&mut p, "Out", &[k::GATED]);
    assert_eq!(add(&mut p, loaded, "LevelLoaded_Entry", k::PARENT, vec![enter]), k::LOAD_ENTRY);
    let done = outputs(&mut p, "Done", &[k::GATED_OP]);
    assert_eq!(add(&mut p, sequence, "Gated", k::PARENT, vec![done]), k::GATED);
    let touched = outputs(&mut p, "Touched", &[k::GATE_FINISH]);
    assert_eq!(add(&mut p, touch, "Touch_Gate", k::GATED, vec![touched]), k::GATE_TOUCH);
    let label = p.str_tag("OutputLabel", "Done");
    assert_eq!(add(&mut p, finish, "Finish_Gate", k::GATED, vec![label]), k::GATE_FINISH);
    assert_eq!(add(&mut p, interp, "Interp_Gated", k::PARENT, Vec::new()), k::GATED_OP);
    p.build()
}

/// A VM over a store of the invented `Engine.upk` and [`kismet_package_with`], whose folder lives as long as the guard
/// (the store opens an object's file again when it loads it).
struct KismetStore {
    vm: Vm,
    package: ow_package::PackageId,
    dir: std::path::PathBuf,
}

impl Drop for KismetStore {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn kismet_store() -> KismetStore {
    kismet_store_with(true)
}

/// [`kismet_store`] over [`engine_with`] and [`kismet_package_with`] of `remote_named`.
fn kismet_store_with(remote_named: bool) -> KismetStore {
    kismet_store_in(remote_named, ParityMode::Off)
}

/// [`kismet_store_with`] with the VM in `parity`.
fn kismet_store_in(remote_named: bool, parity: ParityMode) -> KismetStore {
    let dir = std::env::temp_dir().join(format!(
        "ow-host-kismet-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let (engine, kismet) = (engine_with(remote_named), kismet_package_with(remote_named));
    let files: [(&str, &[u8]); 2] = [("Engine.upk", &engine), ("Test_K.upk", &kismet)];
    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, parity).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), parity);
    let package = vm.defs.code_mut().1.load(&PackageName::parse("Test_K").unwrap()).unwrap();
    KismetStore { vm, package, dir }
}

/// A builder over a fresh store holding the invented packages, that also moves the pawn to `at` after the load (the
/// invented `Vector` has no tagged form here, so the placement is written, not read).
fn builder(remote_role: u8, at: [f32; 3], yaw: i32) -> Builder {
    builder_with(remote_role, None, false, at, yaw)
}

/// [`builder`] over a map whose `WorldInfo` streams a second level, `Test_Sub`, that places its own `Pawn_0`; the last
/// pawn (the streamed level's) is the one moved to `at`.
fn streaming_builder(at: [f32; 3]) -> Builder {
    builder_files(0, None, false, true, Kismet::None, at, 0)
}

/// [`builder`] over a map that also holds the Kismet exports of [`map`]'s `kismet`.
fn kismet_builder() -> Builder {
    builder_files(0, None, false, false, Kismet::Walk, [0.0; 3], 0)
}

/// [`builder`] with the pawn's `Physics` set to `physics` when given, and the host's physics step installed after
/// the load with Matinee bindings that name the pawn when `bound` (the invented packages hold no Matinee op).
fn builder_with(remote_role: u8, physics: Option<&'static str>, bound: bool, at: [f32; 3], yaw: i32) -> Builder {
    builder_files(remote_role, physics, bound, false, Kismet::None, at, yaw)
}

/// [`builder_with`], with the streamed level `Test_Sub` when `streamed`, and `kismet` in the persistent map (the
/// streamed level holds [`Kismet::RemoteSource`] when it is [`Kismet::RemoteTarget`], else none).
fn builder_files(
    remote_role: u8,
    physics: Option<&'static str>,
    bound: bool,
    streamed: bool,
    kismet: Kismet,
    at: [f32; 3],
    yaw: i32,
) -> Builder {
    Box::new(move || {
        let dir = std::env::temp_dir().join(format!(
            "ow-host-world-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let engine = engine();
        let map_p = map(remote_role, physics, streamed.then_some("Test_Sub"), kismet);
        let sub_kismet = if kismet == Kismet::RemoteTarget { Kismet::RemoteSource } else { Kismet::None };
        let map_sub = map(remote_role, physics, None, sub_kismet);
        let mut files: Vec<(&str, &[u8])> = vec![("Engine.upk", &engine), ("Test_P.upk", &map_p)];
        if streamed {
            files.push(("Test_Sub.upk", &map_sub));
        }
        let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, ParityMode::Off)
            .map_err(|e| e.to_string())?;
        let vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
        let mut world = World::new(vm, play_balance()?, &[]).map_err(|e| e.to_string())?;
        let report = load_map(&mut world, &PackageName::parse("Test_P").unwrap()).map_err(|e| e.to_string())?;
        let _ = std::fs::remove_dir_all(&dir);
        let list = world.actors().borrow().list().to_vec();
        let pawn = *list.last().unwrap();
        let summary = LoadSummary::from_report("Test_P", ParityMode::Off, &report, list.len());
        let packages = level_packages(&mut world.vm, &summary)?;
        let mut bindings = matinee_bound(&mut world.vm, &packages)?;
        if kismet == Kismet::None {
            assert_eq!(bindings.ops, 0, "the invented packages hold no Matinee op");
        }
        if bound {
            bindings.bound.insert(pawn);
        }
        install_physics(&mut world, bindings)?;
        let space = &mut world.vm.space;
        let names = [("Location", ["X", "Y", "Z"]), ("Rotation", ["Pitch", "Yaw", "Roll"])];
        let values = [at.map(Value::Float), [Value::Int(0), Value::Int(yaw), Value::Int(0)]];
        for ((name, axes), values) in names.into_iter().zip(values) {
            let class = space.heap.get(pawn).unwrap().class;
            let p = space.prop(class, name).unwrap();
            let old = read(space, pawn, name).unwrap();
            let s = old.as_struct().unwrap();
            let layout = space.classes.struct_layout(s.ty).unwrap();
            let mut fields = s.fields.clone();
            for (axis, v) in axes.into_iter().zip(values) {
                let (entry, _) = layout.field(space.names.find(axis).unwrap()).unwrap();
                fields[usize::try_from(entry).unwrap()] = v;
            }
            let ty = s.ty;
            space.write(pawn, PropAddr::scalar(p), Value::Struct(Rc::new(StructValue { ty, fields }))).unwrap();
        }
        let actors = list.len();
        Ok((world, LoadSummary::from_report("Test_P", ParityMode::Off, &report, actors)))
    })
}

#[test]
fn the_loaded_world_ticks_on_its_thread_and_reports_its_pawns() {
    let (mut link, summary) = WorldLink::spawn(builder(0, [10.0, -20.0, 30.5], 16384)).unwrap();
    assert_eq!(summary.actors, 3, "{}", summary.text());
    assert_eq!(summary.levels, vec![("Test_P".to_string(), 4, 3, 0)]);
    assert_eq!(summary.pending.len(), 3, "the map load's three NotYets are carried");
    assert_eq!(summary.pawns.len(), 1);
    let pawn = &summary.pawns[0];
    assert_eq!((pawn.path.as_str(), pawn.class.as_str()), ("Test_P.TheWorld.PersistentLevel.Pawn_0", "Engine.Pawn"));
    assert_eq!(pawn.location, [10.0, -20.0, 30.5]);
    assert_eq!(pawn.rotation.yaw, 16384);
    assert_eq!(pawn.archetype, None);

    let dt = 1.0 / 60.0;
    let mut last = WorldFrame::default();
    for _ in 0..6 {
        last = link.tick(dt);
    }
    assert_eq!(last.halted, None);
    assert_eq!(last.ticks, 6);
    // The WorldInfo's time is the clock's f32 sum of six steps, its delta the last step's.
    let mut sum = 0.0f32;
    for _ in 0..6 {
        sum += dt;
    }
    assert_eq!(last.time_seconds, Some(sum));
    assert_eq!(last.delta_seconds, Some(dt));
    assert_eq!(last.pawns, summary.pawns, "nothing moves the placed pawn");
}

#[test]
fn a_tick_that_fails_halts_the_world_and_names_the_not_yet() {
    // RemoteRole 2 takes a tick variant the record did not read: the world's tick answers NotYet.
    let (mut link, _) = WorldLink::spawn(builder(2, [0.0; 3], 0)).unwrap();
    let first = link.tick(1.0 / 60.0);
    let halt = first.halted.clone().expect("the first tick halts");
    assert_eq!(halt.tick, 1);
    assert!(halt.not_yet, "{}", halt.message);
    assert!(halt.message.contains("RemoteRole"), "{}", halt.message);
    assert_eq!((first.ticks, first.time_seconds), (0, Some(1.0 / 60.0)));
    // A halted world runs no further tick and keeps its answer.
    assert_eq!(link.tick(1.0 / 60.0), first);
}

#[test]
fn a_walking_pawn_halts_the_tick_with_the_walking_step_s_not_yet() {
    let (mut link, _) = WorldLink::spawn(builder_with(0, Some("PHYS_Walking"), false, [0.0; 3], 0)).unwrap();
    let frame = link.tick(0.5);
    let halt = frame.halted.clone().expect("the walking pawn halts the tick");
    assert!(halt.not_yet, "{}", halt.message);
    assert!(halt.message.contains("the PHYS_Walking physics of a placed Engine.Pawn"), "{}", halt.message);
    assert!(halt.message.contains(PHYSICS_RECORD), "{}", halt.message);
    // The clock advanced before the actor pass, and the read-back shows it.
    assert_eq!((frame.ticks, frame.time_seconds, frame.delta_seconds), (0, Some(0.5), Some(0.5)));
}

#[test]
fn an_interpolating_actor_no_matinee_names_ticks_and_stays_put() {
    let at = [5.0, 6.0, 7.0];
    let (mut link, summary) = WorldLink::spawn(builder_with(0, Some("PHYS_Interpolating"), false, at, 0)).unwrap();
    let mut frame = WorldFrame::default();
    for _ in 0..3 {
        frame = link.tick(0.25);
    }
    assert_eq!((frame.halted.clone(), frame.ticks, frame.time_seconds), (None, 3, Some(0.75)));
    assert_eq!(frame.pawns, summary.pawns);
}

#[test]
fn an_interpolating_actor_a_matinee_names_waits_for_the_playback() {
    let (mut link, _) = WorldLink::spawn(builder_with(0, Some("PHYS_Interpolating"), true, [0.0; 3], 0)).unwrap();
    let halt = link.tick(0.25).halted.expect("the bound actor halts the tick");
    assert!(halt.not_yet, "{}", halt.message);
    assert!(halt.message.contains("the Matinee playback that moves a bound interpolating Engine.Pawn"), "{}", halt.message);
    assert!(halt.message.contains(KISMET_RECORD), "{}", halt.message);
}

#[test]
fn each_physics_mode_s_rule() {
    use ow_core::notyet::Missing;
    let c = "Engine.InterpActor";
    let off = ParityMode::Off;
    assert_eq!(physics_rule("PHYS_None", c, &Driver::Bound, off), Ok(()));
    assert_eq!(physics_rule("PHYS_Interpolating", c, &Driver::Unbound, off), Ok(()));
    // R3: the no-op is Off's; the C++ reference has no host physics to stand in.
    let reference = physics_rule("PHYS_Interpolating", c, &Driver::Unbound, ParityMode::Reference).unwrap_err();
    assert!(matches!(reference.missing, Missing::NotPorted), "{reference}");
    // An op the graph does not start at load still answers NotYet (review r1 of #436): the startup paths outside the
    // graph, SetPosition from a script and a touch from a spawn overlap, are not ruled out.
    for touch in [false, true] {
        let n = physics_rule("PHYS_Interpolating", c, &Driver::StartupUnknown { touch }, off).unwrap_err();
        assert!(matches!(n.missing, Missing::NotRead), "{n}");
        assert!(n.to_string().contains("a script calling its SetPosition"), "{n}");
        assert_eq!(n.to_string().contains("a touch from an actor spawned overlapping"), touch, "{n}");
    }
    let incomplete = physics_rule("PHYS_Interpolating", c, &Driver::Incomplete("a reason (x1)".into()), off).unwrap_err();
    assert!(incomplete.to_string().contains("the Kismet graph is incomplete (a reason (x1))"), "{incomplete}");
    let missing = |mode: &str, driver: Driver| physics_rule(mode, c, &driver, off).unwrap_err();
    let at_load = missing("PHYS_Interpolating", Driver::AtLoad("Engine.SeqEvent_LevelLoaded".into()));
    assert!(matches!(at_load.missing, Missing::LayerAbsent(_)), "{at_load}");
    assert!(at_load.to_string().contains("the level-load event (Engine.SeqEvent_LevelLoaded)"), "{at_load}");
    assert!(matches!(missing("PHYS_Interpolating", Driver::Bound).missing, Missing::LayerAbsent(_)));
    for (mode, driver, record, words) in [
        ("PHYS_Interpolating", Driver::Unknown, KISMET_RECORD, "whether a Matinee op names an interpolating"),
        (
            "PHYS_Interpolating",
            Driver::Outside("WillowGame.WillowSeqEvent_MissionRemoteEvent".into()),
            KISMET_RECORD,
            "whether WillowGame.WillowSeqEvent_MissionRemoteEvent, fired from outside the Kismet graph",
        ),
        ("PHYS_Walking", Driver::Unbound, PHYSICS_RECORD, "the PHYS_Walking physics of a placed"),
        ("PHYS_Falling", Driver::Unbound, PHYSICS_RECORD, "the PHYS_Falling physics of a placed"),
        ("PHYS_NavMeshWalking", Driver::Unbound, ENGINE_RECORD, "nav-mesh walking physics (a Gearbox mode)"),
        ("PHYS_Rotating", Driver::Unbound, ENGINE_RECORD, "how RotationRate x DeltaTime becomes rotator units"),
        ("PHYS_Spider", Driver::Unbound, ENGINE_RECORD, "the PHYS_Spider physics of a placed"),
    ] {
        let n = missing(mode, driver);
        assert!(matches!(n.missing, Missing::NotRead), "{mode}: {n}");
        assert_eq!(n.record, record, "{mode}");
        assert!(n.to_string().contains(words), "{mode}: {n}");
    }
}

#[test]
fn two_levels_pawns_of_one_name_keep_their_own_paths_and_places() {
    let (mut link, summary) = WorldLink::spawn(streaming_builder([1.0, 2.0, 3.0])).unwrap();
    assert_eq!(summary.levels.len(), 2, "{}", summary.text());
    let paths: Vec<&str> = summary.pawns.iter().map(|p| p.path.as_str()).collect();
    assert_eq!(paths, ["Test_P.TheWorld.PersistentLevel.Pawn_0", "Test_Sub.TheWorld.PersistentLevel.Pawn_0"]);
    assert_eq!(summary.pawns[0].location, [0.0; 3]);
    assert_eq!(summary.pawns[1].location, [1.0, 2.0, 3.0]);
    let frame = link.tick(1.0 / 60.0);
    assert_eq!(frame.pawns, summary.pawns);
    assert!(frame.unplaced.is_empty());
}

#[test]
fn a_transform_that_cannot_be_read_is_refused_not_zeroed() {
    let (mut world, _) = streaming_builder([1.0, 2.0, 3.0])().unwrap();
    let streaming_class = world.vm.find_class("Engine.LevelStreaming").unwrap();
    let space = &world.vm.space;
    let list = world.actors().borrow().list().to_vec();
    let pawn = *list.last().unwrap();
    assert_eq!(transform(space, pawn), Ok(([1.0, 2.0, 3.0], Rotator::new(0, 0, 0))));
    // A rotator is not a vector, nor a vector a rotator.
    let rotation = read(space, pawn, "Rotation").unwrap();
    let location = read(space, pawn, "Location").unwrap();
    assert_eq!(vector_of(space, &rotation), None);
    assert_eq!(rotator_of(space, &location), None);
    // An object with no Location (the persistent level's LevelStreaming) has no transform.
    let streaming = space.live(streaming_class).next();
    assert_eq!(transform(space, streaming.expect("the LevelStreaming is loaded")), Err("no Location"));
}

#[test]
fn a_world_thread_panic_is_reported_with_its_message() {
    let err = WorldLink::spawn(Box::new(|| panic!("an invented failure"))).unwrap_err();
    assert_eq!(err, "the world thread panicked before loading the map: an invented failure");
}

/// The Matinee scan's reading of one op's variables, on objects of the invented Kismet classes (review r1 of #420):
/// a plain object variable binds its actor, an empty one is counted as empty, and a subclass of it or a named
/// variable makes the scan incomplete, so every actor's driver is Unknown.
#[test]
fn the_scan_reads_each_variable_kind_and_flags_what_it_cannot_see() {
    let (mut world, _) = builder(0, [0.0; 3], 0)().unwrap();
    let pawn = *world.actors().borrow().list().last().unwrap();
    let vm = &mut world.vm;
    let link_ty = vm.space.classes.struct_by_path("Engine.Object.SeqVarLink").expect("the invented link struct");
    let object = |vm: &mut Vm, class: &str, name: &str| {
        let c = vm.find_class(class).unwrap();
        vm.space.alloc(c, name, None, ow_object::heap::Origin::Runtime).unwrap()
    };
    let set = |vm: &mut Vm, o: ObjRef, name: &str, v: Value| {
        let class = vm.space.heap.get(o).unwrap().class;
        let p = vm.space.prop(class, name).unwrap();
        vm.space.write(o, PropAddr::scalar(p), v).unwrap();
    };
    // One op linking `vars` through one link.
    let op_over = |vm: &mut Vm, vars: Vec<ObjRef>| {
        let op = object(vm, "Engine.SeqAct_Interp", "Interp");
        let layout = vm.space.classes.struct_layout(link_ty).unwrap();
        let (entry, _) = layout.field(vm.space.names.find("LinkedVariables").unwrap()).unwrap();
        let Value::Struct(zero) = layout.zero().clone() else { panic!("the link is a struct") };
        let mut fields = zero.fields.clone();
        fields[usize::try_from(entry).unwrap()] = Value::array(vars.into_iter().map(|v| Value::Object(Some(v))).collect());
        set(vm, op, "VariableLinks", Value::array(vec![Value::structure(link_ty, fields)]));
        op
    };
    let plain = object(vm, "Engine.SeqVar_Object", "Plain");
    set(vm, plain, "ObjValue", Value::Object(Some(pawn)));
    let empty = object(vm, "Engine.SeqVar_Object", "Empty");
    let scalar = object(vm, "Engine.SeqVar_Float", "Scalar");
    let op = op_over(vm, vec![plain, empty, scalar]);
    let mut out = MatineeBindings::default();
    read_op_variables(vm, op, &mut out).unwrap();
    assert_eq!((out.bound.iter().copied().collect::<Vec<_>>(), out.empty), (vec![pawn], 1));
    assert!(out.complete(), "{out:?}");
    assert_eq!(Driver::of(&out, pawn), Driver::Bound);
    assert_eq!(Driver::of(&out, plain), Driver::Unbound);
    // A subclass of the object variable with no value (an object list, say): incomplete, every driver Unknown.
    let list = object(vm, "Engine.SeqVar_ObjectList", "List");
    let op = op_over(vm, vec![list]);
    let mut out = MatineeBindings::default();
    read_op_variables(vm, op, &mut out).unwrap();
    assert_eq!((out.empty, out.unreadable), (0, 1));
    assert_eq!(Driver::of(&out, pawn), Driver::Unknown);
    // A named variable (no ObjValue, not a class known to hold no actor): incomplete too.
    let named = object(vm, "Engine.SeqVar_Named", "Named");
    let op = op_over(vm, vec![named]);
    let mut out = MatineeBindings::default();
    read_op_variables(vm, op, &mut out).unwrap();
    assert_eq!(out.unreadable, 1);
    assert_eq!(Driver::of(&out, pawn), Driver::Unknown);
    // An op whose VariableLinks is not an array of links is counted, and makes the scan incomplete.
    let bare = object(vm, "Engine.SeqVar_Float", "NotAnOp");
    let mut out = MatineeBindings::default();
    read_op_variables(vm, bare, &mut out).unwrap();
    assert_eq!(out.unreadable_ops, 1);
    assert!(!out.complete());
    // An export class that does not resolve makes it incomplete as well.
    let mut out = MatineeBindings::default();
    out.unresolved_classes.insert("Nowhere.Unknown".into(), 1);
    assert_eq!(Driver::of(&out, pawn), Driver::Unknown);
}

/// The export walk of [`matinee_bound`] over an invented map (review r2 of #420): the Matinee op export is read, the
/// class on `NOT_OP_CLASSES` is skipped, and the class that does not resolve is counted once per export, so the scan
/// is incomplete and the placed pawn's driver is Unknown.
#[test]
fn the_export_walk_reads_ops_skips_listed_classes_and_counts_unresolved_ones() {
    let (mut world, summary) = kismet_builder()().unwrap();
    let pawn = *world.actors().borrow().list().last().unwrap();
    let packages = level_packages(&mut world.vm, &summary).unwrap();
    let bindings = matinee_bound(&mut world.vm, &packages).unwrap();
    assert_eq!(bindings.ops, 1, "{bindings:?}");
    assert_eq!(
        bindings.unresolved_classes.iter().map(|(c, n)| (c.as_str(), *n)).collect::<Vec<_>>(),
        [("Engine.NoSuchOp", 2)],
        "Core.Package is on NOT_OP_CLASSES; the unresolved class is counted for each export"
    );
    assert!(!bindings.complete());
    assert_eq!(Driver::of(&bindings, pawn), Driver::Unknown);
}

/// `n` distinct objects to stand for Kismet ops in a hand-made graph (the invented packages hold no Kismet).
fn op_refs(n: usize) -> Vec<ObjRef> {
    let (mut world, _) = builder(0, [0.0; 3], 0)().unwrap();
    let class = world.vm.find_class("Engine.Actor").unwrap();
    (0..n)
        .map(|i| world.vm.space.alloc(class, &format!("Op_{i}"), None, ow_object::heap::Origin::Runtime).unwrap())
        .collect()
}

/// A graph over `ops` with `classes` (index, class path), `sources` (op, its sources), and the event sets.
fn graph(
    ops: &[ObjRef],
    classes: &[(usize, &str)],
    sources: &[(usize, &[usize])],
    load: &[usize],
    events: &[usize],
    gameplay: &[usize],
) -> matinee::KismetGraph {
    let mut g = matinee::KismetGraph::default();
    for &(i, c) in classes {
        g.ops.insert(ops[i], c.to_string());
    }
    for &(i, from) in sources {
        g.sources.insert(ops[i], from.iter().map(|&f| ops[f]).collect());
    }
    g.load_events = load.iter().map(|&i| ops[i]).collect();
    g.events = events.iter().map(|&i| ops[i]).collect();
    g.gameplay_events = gameplay.iter().map(|&i| ops[i]).collect();
    // The hand-made graphs' gameplay events are touches.
    g.touch_events = g.gameplay_events.clone();
    g
}

#[test]
fn an_op_starts_at_load_only_if_a_level_load_event_reaches_it() {
    use matinee::{Start, start_of};
    let o = op_refs(8);
    let (load, mission, touch, dead, action, op) = (0, 1, 2, 3, 4, 5);
    let classes = [
        (load, "Engine.SeqEvent_LevelLoaded"),
        (mission, "WillowGame.WillowSeqEvent_MissionRemoteEvent"),
        (touch, "Engine.SeqEvent_Touch"),
        (dead, "Engine.SeqAct_Toggle"),
        (action, "Engine.SeqAct_Delay"),
        (op, "Engine.SeqAct_Interp"),
    ];
    let events = [load, mission, touch];
    // Nothing links to the op: the graph does not start it, but a script's SetPosition might (delta review of #436).
    let g = graph(&o, &classes, &[], &[load], &events, &[touch]);
    assert_eq!(start_of(&g, o[op]), Start::StartupUnknown { touch: false });
    // A load event two links up (through an action): it starts at load, and the load event wins over the others.
    let g = graph(&o, &classes, &[(op, &[action, touch]), (action, &[load, mission])], &[load], &events, &[touch]);
    assert_eq!(start_of(&g, o[op]), Start::AtLoad(vec!["Engine.SeqEvent_LevelLoaded".into()]));
    // A mission remote event (fired from outside the graph): named, not assumed quiet.
    let g = graph(&o, &classes, &[(op, &[action]), (action, &[mission])], &[load], &events, &[touch]);
    assert_eq!(start_of(&g, o[op]), Start::Outside(vec!["WillowGame.WillowSeqEvent_MissionRemoteEvent".into()]));
    // Only a touch and an action no link reaches: not at load through the graph, and the start unknown.
    let g = graph(&o, &classes, &[(op, &[touch, dead])], &[load], &events, &[touch]);
    assert_eq!(start_of(&g, o[op]), Start::StartupUnknown { touch: true });
    // A remote event whose action a load event fires (the name edge read_graph adds): at load.
    let (remote, activate) = (6, 7);
    let classes2 = [
        (load, "Engine.SeqEvent_LevelLoaded"),
        (remote, "Engine.SeqEvent_RemoteEvent"),
        (activate, "Engine.SeqAct_ActivateRemoteEvent"),
        (op, "Engine.SeqAct_Interp"),
    ];
    let g = graph(&o, &classes2, &[(op, &[remote]), (remote, &[activate]), (activate, &[load])], &[load], &[load, remote], &[]);
    assert_eq!(start_of(&g, o[op]), Start::AtLoad(vec!["Engine.SeqEvent_LevelLoaded".into()]));
    // The same remote event with no action in the graph: fired from outside.
    let g = graph(&o, &classes2, &[(op, &[remote])], &[load], &[load, remote], &[]);
    assert_eq!(start_of(&g, o[op]), Start::Outside(vec!["Engine.SeqEvent_RemoteEvent".into()]));
    // A cycle with no event in it: nothing starts it.
    let g = graph(&o, &classes, &[(op, &[action]), (action, &[dead]), (dead, &[action])], &[load], &events, &[touch]);
    assert_eq!(start_of(&g, o[op]), Start::StartupUnknown { touch: false });
    // A remote event whose only action has no source (a dead sender): still firable from outside (review r1).
    let g = graph(&o, &classes2, &[(op, &[remote]), (remote, &[activate])], &[load], &[load, remote], &[]);
    assert_eq!(start_of(&g, o[op]), Start::Outside(vec!["Engine.SeqEvent_RemoteEvent".into()]));
    // An incomplete graph answers Incomplete for every op, naming its reasons.
    let mut g = graph(&o, &classes, &[], &[load], &events, &[touch]);
    g.incomplete.insert("a link's LinkedOp is missing or not an object".into(), 2);
    assert_eq!(
        start_of(&g, o[op]),
        Start::Incomplete("a link's LinkedOp is missing or not an object (x2)".into())
    );
}

#[test]
fn an_actor_s_driver_combines_the_ops_that_bind_it() {
    use matinee::Start;
    let o = op_refs(4);
    let (actor, a, b, c) = (o[0], o[1], o[2], o[3]);
    let mut bindings = MatineeBindings::default();
    bindings.bound.insert(actor);
    bindings.by_actor.insert(actor, [a, b].into_iter().collect());
    // A start not worked out: the playback NotYet, as before this lane.
    assert_eq!(Driver::of(&bindings, actor), Driver::Bound);
    bindings.starts.insert(a, Start::StartupUnknown { touch: false });
    bindings.starts.insert(b, Start::StartupUnknown { touch: true });
    assert_eq!(Driver::of(&bindings, actor), Driver::StartupUnknown { touch: true });
    bindings.starts.insert(b, Start::Outside(vec!["X.Mission".into()]));
    assert_eq!(Driver::of(&bindings, actor), Driver::Outside("X.Mission".into()));
    bindings.by_actor.insert(actor, [a, b, c].into_iter().collect());
    bindings.starts.insert(c, Start::AtLoad(vec!["Engine.SeqEvent_LevelLoaded".into()]));
    assert_eq!(Driver::of(&bindings, actor), Driver::AtLoad("Engine.SeqEvent_LevelLoaded".into()));
    // An actor no op binds, and an unreadable scan.
    assert_eq!(Driver::of(&bindings, a), Driver::Unbound);
    bindings.unreadable = 1;
    assert_eq!(Driver::of(&bindings, actor), Driver::Unknown);
}

/// The invented Kismet package through `read_graph` (review r1 of #436): the exit out of a subsequence, a remote
/// cycle that stays externally firable, a touch, and an op nothing links to; and an unresolved class elsewhere makes
/// every start Incomplete.
#[test]
fn read_graph_follows_exits_and_keeps_remote_events_external() {
    use matinee::{Start, read_graph, start_of};
    let mut store = kismet_store();
    let package = store.package;
    let vm = &mut store.vm;
    let packages: ow_core::DetSet<_> = [package].into_iter().collect();
    let graph = read_graph(vm, &packages).unwrap();
    assert!(graph.incomplete.is_empty(), "{:?}", graph.incomplete);
    assert_eq!(graph.matinee.len(), 5);
    let op = |vm: &mut Vm, index: i32| vm.defs.resolve_ref(&mut vm.space, package, index).unwrap().unwrap();
    let (exit, remote, touch, lone) = (op(vm, k::EXIT_OP), op(vm, k::REMOTE_OP), op(vm, k::TOUCH_OP), op(vm, k::LONE_OP));
    // The level-loaded event inside the child reaches the parent's op through the finish op and the child's output.
    assert_eq!(start_of(&graph, exit), Start::AtLoad(vec!["Engine.SeqEvent_LevelLoaded".into()]));
    assert!(graph.sources[&exit].contains(&op(vm, k::FINISH)));
    // The remote event has a source in the graph (its own action, a cycle), and stays firable from outside.
    assert!(graph.sources[&op(vm, k::PING)].contains(&op(vm, k::PING_ACTION)));
    assert_eq!(start_of(&graph, remote), Start::Outside(vec!["Engine.SeqEvent_RemoteEvent".into()]));
    assert_eq!(start_of(&graph, touch), Start::StartupUnknown { touch: true });
    assert_eq!(start_of(&graph, lone), Start::StartupUnknown { touch: false });
    // Delta review of #436, finding 3: a load event enters the gated child, but only a touch inside it reaches the
    // finish op, so the op behind the child's output is not started at load. An impulse into a sequence is not one
    // out of it: the sequence is no source of its output's targets, only the finish op is.
    let (gated, gated_op) = (op(vm, k::GATED), op(vm, k::GATED_OP));
    assert_eq!(start_of(&graph, gated_op), Start::StartupUnknown { touch: true });
    assert!(!graph.sources[&gated_op].contains(&gated));
    assert!(graph.sources[&gated_op].contains(&op(vm, k::GATE_FINISH)));
    assert!(graph.sources[&gated].contains(&op(vm, k::LOAD_ENTRY)));
    // Over the map that holds exports of a class that does not resolve, the graph is incomplete.
    let (mut world, summary) = kismet_builder()().unwrap();
    let levels = level_packages(&mut world.vm, &summary).unwrap();
    let graph = read_graph(&mut world.vm, &levels).unwrap();
    assert_eq!(graph.incomplete.get("the export class Engine.NoSuchOp does not resolve"), Some(&2));
    let any = graph.matinee[0];
    assert!(matches!(start_of(&graph, any), Start::Incomplete(_)));
}

/// Delta review of #436, finding 4: a remote event whose `EventName` does not read makes the graph incomplete, by name,
/// as an action's does.
#[test]
fn a_remote_event_whose_name_does_not_read_makes_the_graph_incomplete() {
    use matinee::{Start, read_graph, start_of};
    let mut store = kismet_store_with(false);
    let package = store.package;
    let vm = &mut store.vm;
    let graph = read_graph(vm, &[package].into_iter().collect()).unwrap();
    assert_eq!(graph.incomplete.len(), 1, "{:?}", graph.incomplete);
    assert_eq!(graph.incomplete.get("a remote event with no EventName"), Some(&1));
    let remote = vm.defs.resolve_ref(&mut vm.space, package, k::REMOTE_OP).unwrap().unwrap();
    assert_eq!(start_of(&graph, remote), Start::Incomplete("a remote event with no EventName (x1)".into()));
}

/// Review r3 of #436, finding 1: the delta review's graph rules are Off's. On the gated child (a load event enters
/// it, only a touch reaches its finish op), Off answers the op behind its output `StartupUnknown` (not read), and
/// Reference keeps the pre-delta `AtLoad` (layer absent); an unnamed remote event is a fault in Off only.
#[test]
fn the_delta_graph_rules_are_off_s_and_reference_keeps_the_old_answers() {
    use matinee::{Start, read_graph, start_of};
    use ow_core::notyet::Missing;
    let c = "Engine.InterpActor";
    for parity in [ParityMode::Off, ParityMode::Reference] {
        let mut store = kismet_store_in(true, parity);
        let package = store.package;
        let vm = &mut store.vm;
        let graph = read_graph(vm, &[package].into_iter().collect()).unwrap();
        assert!(graph.incomplete.is_empty(), "{parity:?}: {:?}", graph.incomplete);
        let gated_op = vm.defs.resolve_ref(&mut vm.space, package, k::GATED_OP).unwrap().unwrap();
        let start = start_of(&graph, gated_op);
        let mut bindings = MatineeBindings::default();
        let actor = vm.defs.resolve_ref(&mut vm.space, package, k::TOUCH).unwrap().unwrap();
        bindings.bound.insert(actor);
        bindings.by_actor.insert(actor, [gated_op].into_iter().collect());
        bindings.starts.insert(gated_op, start.clone());
        let refusal = physics_rule("PHYS_Interpolating", c, &Driver::of(&bindings, actor), parity).unwrap_err();
        if parity == ParityMode::Off {
            assert_eq!(start, Start::StartupUnknown { touch: true });
            assert!(matches!(refusal.missing, Missing::NotRead), "{refusal}");
        } else {
            assert_eq!(start, Start::AtLoad(vec!["Engine.SeqEvent_LevelLoaded".into()]));
            assert!(matches!(refusal.missing, Missing::LayerAbsent(_)), "{refusal}");
        }
        let mut unnamed = kismet_store_in(false, parity);
        let package = unnamed.package;
        let graph = read_graph(&mut unnamed.vm, &[package].into_iter().collect()).unwrap();
        assert_eq!(graph.incomplete.is_empty(), parity == ParityMode::Reference, "{parity:?}: {:?}", graph.incomplete);
    }
}

/// Delta review of #436, finding 5: a streamed level that places no actor holds the load event that starts the
/// persistent level's Matinee op (through the remote event `Go`), so the scans must read the loader's levels, not the
/// placed actors' packages.
#[test]
fn a_streamed_level_with_no_placed_actor_changes_the_persistent_level_s_matinee_start() {
    let build = builder_files(0, Some("PHYS_Interpolating"), false, true, Kismet::RemoteTarget, [0.0; 3], 0);
    let (mut world, summary) = build().unwrap();
    assert_eq!(summary.levels.len(), 2, "{}", summary.text());
    assert_eq!((summary.levels[1].0.as_str(), summary.levels[1].2), ("Test_Sub", 0), "the streamed level places nothing");
    let pawn = *world.actors().borrow().list().last().unwrap();
    let levels = level_packages(&mut world.vm, &summary).unwrap();
    assert_eq!(levels.len(), 2);
    let bindings = scan_matinee(&mut world.vm, &levels).unwrap();
    assert!(bindings.complete(), "{bindings:?}");
    assert_eq!(Driver::of(&bindings, pawn), Driver::AtLoad("Engine.SeqEvent_LevelLoaded".into()));
    // Over the persistent level alone (the placed actors' package), the same op reads as fired from outside.
    let persistent = world.vm.defs.code_mut().1.load(&PackageName::parse("Test_P").unwrap()).unwrap();
    let alone = scan_matinee(&mut world.vm, &[persistent].into_iter().collect()).unwrap();
    assert_eq!(Driver::of(&alone, pawn), Driver::Outside("Engine.SeqEvent_RemoteEvent".into()));
}

/// Delta review of #436, finding 2 (the hub's ruling: no rollback): a Matinee refusal mid-tick is terminal. The failed
/// tick's writes stay as they were made (the clock and the `WorldInfo` time fields; the actors' state untouched), the
/// halt says it stopped after partial writes, and the world itself runs no later tick.
#[test]
fn a_matinee_refusal_mid_tick_stops_the_world_after_its_partial_writes() {
    let at = [5.0, 6.0, 7.0];
    let (mut world, _) = builder_with(0, Some("PHYS_Interpolating"), true, at, 0)().unwrap();
    let pawn = *world.actors().borrow().list().last().unwrap();
    let wi = world.actors().borrow().world_info().unwrap();
    let state = |world: &World| {
        let space = &world.vm.space;
        let times = ["TimeSeconds", "RealTimeSeconds", "DeltaSeconds"].map(|f| float(space, wi, f));
        (times, transform(space, pawn).unwrap())
    };
    let mut frame = WorldFrame::default();
    step(&mut world, &mut frame, 0.25);
    let halt = frame.halted.clone().expect("the bound actor's Matinee refusal halts the tick");
    assert!(halt.not_yet && halt.partial_writes, "{halt:?}");
    assert_eq!(halt.tick, 1);
    assert!(halt.message.contains("the Matinee playback that moves a bound interpolating Engine.Pawn"), "{halt:?}");
    // The clock ran and the time fields were written before the actor pass reached the refusal.
    assert_eq!((frame.ticks, frame.time_seconds, frame.delta_seconds), (0, Some(0.25), Some(0.25)));
    let at_stop = state(&world);
    assert_eq!((at_stop.0[0], at_stop.0[2]), (Some(0.25), Some(0.25)));
    assert!(at_stop.0[1].is_some());
    assert_eq!(at_stop.1.0, at, "the refused actor did not move");
    // A later step does nothing: the frame and the world stay as the stop left them.
    let stopped = frame.clone();
    step(&mut world, &mut frame, 0.25);
    assert_eq!(frame, stopped);
    assert_eq!(state(&world), at_stop, "no later tick ran");
}

/// Review r3 of #436, finding 2: a tick refused before it writes (a NaN delta) halts the world for good too, but
/// without the partial-writes mark, and the clock and the time fields are as the load left them.
#[test]
fn a_tick_refused_before_it_writes_halts_without_partial_writes() {
    let at = [5.0, 6.0, 7.0];
    let (mut world, _) = builder_with(0, Some("PHYS_Interpolating"), true, at, 0)().unwrap();
    let pawn = *world.actors().borrow().list().last().unwrap();
    let wi = world.actors().borrow().world_info().unwrap();
    let state = |world: &World| {
        let space = &world.vm.space;
        let times = ["TimeSeconds", "RealTimeSeconds", "DeltaSeconds"].map(|f| float(space, wi, f));
        (world.vm.clock.tick(), times, transform(space, pawn).unwrap())
    };
    let loaded = state(&world);
    let mut frame = WorldFrame::default();
    step(&mut world, &mut frame, f32::NAN);
    let halt = frame.halted.clone().expect("a NaN delta halts the tick");
    assert!(!halt.partial_writes && !halt.not_yet, "{halt:?}");
    assert!(halt.message.contains("the delta must be finite"), "{halt:?}");
    assert_eq!(frame.ticks, 0);
    assert_eq!(state(&world), loaded, "nothing was written");
    // Terminal all the same: a good delta afterwards runs nothing.
    let stopped = frame.clone();
    step(&mut world, &mut frame, 0.25);
    assert_eq!(frame, stopped);
    assert_eq!(state(&world), loaded);
    // Through the link, and in the report: no partial-writes wording.
    let (mut link, _) = WorldLink::spawn(builder(0, [0.0; 3], 0)).unwrap();
    let first = link.tick(f32::NAN);
    let halt = first.halted.clone().expect("the link's first tick halts");
    assert!(!halt.partial_writes, "{halt:?}");
    assert_eq!(link.tick(1.0 / 60.0), first);
    let stats = crate::play::WorldStats { last: first, ..Default::default() };
    let text = crate::play::world_text(&stats);
    assert!(text.contains("play world halted at tick 1 (error): world tick: the delta must be finite"), "{text}");
    assert!(!text.contains("partial writes"), "{text}");
}

/// The invented movement tracks through `read_move` (review r1 of #436): a broken-tangent segment and yaw wound past
/// one turn, and a NaN key time refused while decoding.
#[test]
fn read_move_decodes_the_package_and_refuses_a_nan_key() {
    use matinee::track::{MoveFrame, read_move};
    let mut store = kismet_store();
    let package = store.package;
    let vm = &mut store.vm;
    let track = vm.defs.resolve_ref(&mut vm.space, package, k::TRACK).unwrap().unwrap();
    let m = read_move(&vm.space, track).unwrap();
    assert_eq!(m.frame, MoveFrame::RelativeToInitial);
    assert!(m.position.broken);
    // From 0 to 0 over 2 s with leave tangent 1, broken (not scaled by the 2 s): at 1 s, h10 = 0.125.
    assert_eq!(m.key_pose(1.0).0, [0.125, 0.0, 0.0]);
    // Yaw 720 degrees at 2 s: two turns, 131072 units, not wrapped.
    assert_eq!(m.key_pose(2.0).1.yaw, 131_072);
    assert_eq!(m.key_pose(1.0).1.yaw, 65_536);
    let nan = vm.defs.resolve_ref(&mut vm.space, package, k::NAN_TRACK).unwrap().unwrap();
    let refused = read_move(&vm.space, nan).unwrap_err();
    assert!(refused.to_string().contains("InVal is not finite"), "{refused}");
}

#[test]
fn a_builder_error_comes_back_from_spawn() {
    let err = WorldLink::spawn(Box::new(|| Err("no store".to_string()))).unwrap_err();
    assert_eq!(err, "no store");
}

// ----------------------------------------------------------------------------------------- H-WORLD-TICK1 tests

/// Builds a synthetic `Engine.upk` declaring the Matinee playback classes (`InterpData`, `InterpGroup`,
/// `InterpGroupDirector`, `InterpTrackEvent`, `InterpTrackFloatProp`, full `SeqAct_Interp` flags, `SeqVarLink.LinkDesc`,
/// `SeqOpOutputLink.bDisabled`, `Actor.Attached`, `Actor.RotationRate`, `Actor.bRotateToDesired`) plus the
/// map-bring-up / local-player classes (`GameInfo`, `ToyGame`, `PlayerController`, `LocalPlayer`).
fn engine_tick1() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&[
        "Class",
        "Function",
        "State",
        "ScriptStruct",
        "Enum",
        "IntProperty",
        "FloatProperty",
        "BoolProperty",
        "NameProperty",
        "ByteProperty",
        "ObjectProperty",
        "ClassProperty",
        "ArrayProperty",
        "StructProperty",
        "StrProperty",
    ]);
    let enum_export = |t: &mut ScriptToy, outer: i32, name: &str, values: &[&str]| {
        let mut payload = ints(&[0]);
        payload.extend_from_slice(&t.none);
        payload.extend(ints(&[0, values.len() as i32]));
        for v in values {
            let bytes = t.p.fname(v, 0);
            payload.extend_from_slice(&bytes);
        }
        let mut e = Export::new(t.import("Enum"), name, payload);
        e.outer = outer;
        t.p.add_export_with(e)
    };

    let object = t.class("Object", 0);
    let vector = toy_struct(&mut t, object, "Vector", None);
    for f in ["X", "Y", "Z"] {
        t.prop("Float", vector, f, 0, 0);
    }
    let rotator = toy_struct(&mut t, object, "Rotator", None);
    for f in ["Pitch", "Yaw", "Roll"] {
        t.prop("Int", rotator, f, 0, 0);
    }
    let color = toy_struct(&mut t, object, "Color", None);
    for c in ["B", "G", "R", "A"] {
        t.prop("Byte", color, c, 0, 0);
    }
    let actor = t.class("Actor", object);
    let physics = enum_export(&mut t, actor, "EPhysics", &[
        "PHYS_None",
        "PHYS_Walking",
        "PHYS_Falling",
        "PHYS_Rotating",
        "PHYS_Interpolating",
    ]);
    for b in [
        "bDeleteMe",
        "bPendingDelete",
        "bStatic",
        "bMovable",
        "bNoDelete",
        "bRouteBeginPlayEvenIfStatic",
        "bScriptInitialized",
        "bExchangedRoles",
        "bLoadIfPhysXLevel0",
        "bLoadIfPhysXLevel1",
        "bLoadIfPhysXLevel2",
        "bHidden",
        "bNetDirty",
        "bCollideActors",
        "bCollideAsEncroacher",
        "bNoEncroachCheck",
        "bCollideWorld",
        "bCollideWhenPlacing",
        "bShouldBaseAtStartup",
        "bNetTemporary",
        "bTicked",
        "bRotateToDesired",
    ] {
        t.prop("Bool", actor, b, 0, 0);
    }
    for b in ["Role", "RemoteRole", "TickGroup", "CollisionType"] {
        t.prop("Byte", actor, b, 0, 0);
    }
    t.prop("Byte", actor, "Physics", 0, physics);
    for f in ["LifeSpan", "LastRenderTime", "CreationTime", "DrawScale"] {
        t.prop("Float", actor, f, 0, 0);
    }
    for o in ["Base", "Owner", "Instigator", "WorldInfo", "PhysicsVolume", "CollisionComponent"] {
        t.prop("Object", actor, o, 0, actor);
    }
    t.prop("Struct", actor, "Location", 0, vector);
    t.prop("Struct", actor, "Rotation", 0, rotator);
    t.prop("Struct", actor, "RotationRate", 0, rotator);
    t.prop("Struct", actor, "AngularVelocity", 0, vector);
    t.prop("Struct", actor, "Velocity", 0, vector);
    t.prop("Struct", actor, "Acceleration", 0, vector);
    t.prop("Struct", actor, "OffsetVec", 0, vector);
    t.prop("Struct", actor, "TintColor", 0, color);
    toy_array_of(&mut t, actor, "Attached", "Object", actor);
    toy_array_of(&mut t, actor, "Touching", "Object", actor);
    toy_array_of(&mut t, actor, "Components", "Object", object);
    toy_array_of(&mut t, actor, "AllComponents", "Object", object);

    let toy_comp = t.class("ToyComponent", object);
    t.prop("Float", toy_comp, "CompFloat", 0, 0);
    t.prop("Struct", toy_comp, "CompVec", 0, vector);
    t.prop("Struct", toy_comp, "CompColor", 0, color);

    let interp_actor = t.class("InterpActor", actor);
    let _ = interp_actor;
    let emitter = t.class("Emitter", actor);
    t.prop("Bool", emitter, "bCurrentlyActive", 0, 0);
    t.class("Light", actor);
    t.class("LensFlareSource", actor);

    let world_info = t.class("WorldInfo", actor);
    for f in ["TimeSeconds", "RealTimeSeconds", "AudioTimeSeconds", "TimeDilation", "DeltaSeconds"] {
        t.prop("Float", world_info, f, 0, 0);
    }
    for b in ["bBegunPlay", "bStartup"] {
        t.prop("Bool", world_info, b, 0, 0);
    }
    t.prop("Byte", world_info, "NetMode", 0, 0);
    t.prop("Object", world_info, "Game", 0, actor);
    let class_ref = t.import("Class");
    t.prop_tail("Class", world_info, "DefaultGameType", 0, &ints(&[class_ref, actor]));
    toy_array_of(&mut t, world_info, "StreamingLevels", "Object", object);

    let pawn = t.class("Pawn", actor);
    let controller = t.class("Controller", actor);
    t.prop("Object", pawn, "Controller", 0, controller);
    t.prop("Bool", pawn, "bRunPhysicsWithNoController", 0, 0);
    t.prop("Object", controller, "Pawn", 0, pawn);
    let player_controller = t.class("PlayerController", controller);
    t.prop("Byte", player_controller, "NetPlayerIndex", 0, 0);
    t.prop("Object", player_controller, "Player", 0, object);
    t.prop("Object", player_controller, "ViewTarget", 0, actor);

    let local_player = t.class("LocalPlayer", object);
    t.prop("Object", local_player, "Actor", 0, player_controller);
    t.prop("Bool", local_player, "bSentSplitJoin", 0, 0);

    let game_info = t.class("GameInfo", actor);
    let toy_game = t.class("ToyGame", game_info);
    // `Login(string Portal, string Options, int UniqueId, out string ErrorMessage) -> PlayerController`
    use ow_package::testkit::script::{CPF_OUT, FunctionSpec, Param};
    const FUNC_NATIVE: u32 = 0x0400;
    t.function(
        toy_game,
        "Login",
        &[
            Param::new("Str", "Portal"),
            Param::new("Str", "Options"),
            Param::new("Int", "UniqueId"),
            Param { kind: "Str".into(), name: "ErrorMessage".into(), flags: CPF_OUT, type_ref: 0 },
        ],
        Some(("Object", player_controller)),
        &[],
        &FunctionSpec::new(FUNC_NATIVE, "Login"),
        |_| None,
    );
    t.function(
        toy_game,
        "PostLogin",
        &[Param { kind: "Object".into(), name: "NewPlayer".into(), flags: 0, type_ref: player_controller }],
        None,
        &[],
        &FunctionSpec::new(FUNC_NATIVE, "PostLogin"),
        |_| None,
    );

    // Kismet & Matinee classes.
    let var_link = toy_struct(&mut t, object, "SeqVarLink", None);
    t.prop_tail("Str", var_link, "LinkDesc", 0, &[]);
    toy_array_of(&mut t, var_link, "LinkedVariables", "Object", object);

    let input_link = toy_struct(&mut t, object, "SeqOpOutputInputLink", None);
    let sequence_op = t.class("SequenceOp", object);
    t.prop("Object", input_link, "LinkedOp", 0, sequence_op);
    t.prop("Int", input_link, "InputLinkIdx", 0, 0);

    let output_link = toy_struct(&mut t, object, "SeqOpOutputLink", None);
    toy_array_of(&mut t, output_link, "Links", "Struct", input_link);
    t.prop_tail("Str", output_link, "LinkDesc", 0, &[]);
    t.prop("Bool", output_link, "bDisabled", 0, 0);
    toy_array_of(&mut t, sequence_op, "OutputLinks", "Struct", output_link);

    let event = t.class("SequenceEvent", sequence_op);
    let action = t.class("SequenceAction", sequence_op);
    t.class("Sequence", sequence_op);
    for e in ["SeqEvent_LevelLoaded", "SeqEvent_Touch", "SeqEvent_SequenceActivated", "SeqEvent_Mission"] {
        t.class(e, event);
    }
    let remote = t.class("SeqEvent_RemoteEvent", event);
    t.prop("Name", remote, "EventName", 0, 0);
    let activate = t.class("SeqAct_ActivateRemoteEvent", action);
    t.prop("Name", activate, "EventName", 0, 0);
    let finish = t.class("SeqAct_FinishSequence", action);
    t.prop_tail("Str", finish, "OutputLabel", 0, &[]);

    let interp = t.class("SeqAct_Interp", action);
    toy_array_of(&mut t, interp, "VariableLinks", "Struct", var_link);
    for f in ["Position", "PlayRate", "ForceStartPosition"] {
        t.prop("Float", interp, f, 0, 0);
    }
    for b in [
        "bIsPlaying",
        "bPaused",
        "bReversePlayback",
        "bLooping",
        "bRewindOnPlay",
        "bNoResetOnRewind",
        "bRewindIfAlreadyPlaying",
        "bForceStartPos",
        "bIsSkipped",
        "bSkipNextUpdate",
        "bLastFrameEventFired",
        "bFireCompleteEventWhenJumpToLastFrame",
        "bInterpForPathBuilding",
        "bClientSideOnly",
    ] {
        t.prop("Bool", interp, b, 0, 0);
    }

    // Native hooks for InterpTrackToggle (`OnInterpToggle`) and InterpTrackDirector (`SetViewTarget` /
    // `NotifyDirectorControl`) synthetic tests.
    t.function(
        actor,
        "OnInterpToggle",
        &[Param::new("Bool", "bActive")],
        None,
        &[],
        &FunctionSpec::new(FUNC_NATIVE, "OnInterpToggle"),
        |_| None,
    );
    t.function(
        player_controller,
        "NotifyDirectorControl",
        &[
            Param::new("Bool", "bNowControlling"),
            Param { kind: "Object".into(), name: "CurrentMatinee".into(), flags: 0, type_ref: interp },
        ],
        None,
        &[],
        &FunctionSpec::new(FUNC_NATIVE, "NotifyDirectorControl"),
        |_| None,
    );
    t.function(
        player_controller,
        "SetViewTarget",
        &[Param { kind: "Object".into(), name: "NewViewTarget".into(), flags: 0, type_ref: actor }],
        None,
        &[],
        &FunctionSpec::new(FUNC_NATIVE, "SetViewTarget"),
        |_| None,
    );

    let interp_data = t.class("InterpData", object);
    t.prop("Float", interp_data, "InterpLength", 0, 0);
    toy_array_of(&mut t, interp_data, "InterpGroups", "Object", object);

    let interp_group = t.class("InterpGroup", object);
    t.prop("Name", interp_group, "GroupName", 0, 0);
    t.prop("Bool", interp_group, "bIsFolder", 0, 0);
    t.prop("Bool", interp_group, "bRunTracksWhenSkippingToLastFrame", 0, 0);
    toy_array_of(&mut t, interp_group, "InterpTracks", "Object", object);
    let dir_group = t.class("InterpGroupDirector", interp_group);
    t.prop("Name", dir_group, "AttachedGroupName", 0, 0);

    let active_cond = enum_export(&mut t, object, "ETrackActiveCondition", &[
        "ETAC_Always",
        "ETAC_GoreEnabled",
        "ETAC_GoreDisabled",
    ]);
    let play_dir = enum_export(&mut t, object, "ETrackPlayDirection", &[
        "ETPD_PlayBoth",
        "ETPD_PlayOnlyForward",
        "ETPD_PlayOnlyReverse",
    ]);
    let interp_track = t.class("InterpTrack", object);
    t.prop("Bool", interp_track, "bDisableTrack", 0, 0);
    t.prop("Bool", interp_track, "bIsRecording", 0, 0);
    t.prop("Byte", interp_track, "ActiveCondition", 0, active_cond);
    t.prop("Byte", interp_track, "TrackPlayDirection", 0, play_dir);

    let curve_mode = enum_export(&mut t, object, "EInterpCurveMode", &[
        "CIM_Linear",
        "CIM_CurveAuto",
        "CIM_Constant",
        "CIM_CurveUser",
        "CIM_CurveBreak",
        "CIM_CurveAutoClamped",
    ]);
    let curve_method = enum_export(&mut t, object, "EInterpCurveMethod", &[
        "IMT_UseFixedTangentEvalAndNewAutoTangents",
        "IMT_UseFixedTangentEval",
        "IMT_UseBrokenTangentEval",
    ]);
    let point = toy_struct(&mut t, object, "InterpCurvePointVector", None);
    t.prop("Float", point, "InVal", 0, 0);
    for v in ["OutVal", "ArriveTangent", "LeaveTangent"] {
        t.prop("Struct", point, v, 0, vector);
    }
    t.prop("Byte", point, "InterpMode", 0, curve_mode);
    let curve = toy_struct(&mut t, object, "InterpCurveVector", None);
    toy_array_of(&mut t, curve, "Points", "Struct", point);
    t.prop("Byte", curve, "InterpMethod", 0, curve_method);

    let move_track = t.class("InterpTrackMove", interp_track);
    let frame_enum = enum_export(&mut t, move_track, "EInterpTrackMoveFrame", &["IMF_World", "IMF_RelativeToInitial"]);
    let rot_enum = enum_export(&mut t, move_track, "EInterpTrackMoveRotMode", &[
        "IMR_Keyframed",
        "IMR_LookAtGroup",
        "IMR_Ignore",
    ]);
    for c in ["PosTrack", "EulerTrack"] {
        t.prop("Struct", move_track, c, 0, curve);
    }
    t.prop("Byte", move_track, "MoveFrame", 0, frame_enum);
    t.prop("Byte", move_track, "RotMode", 0, rot_enum);
    for b in ["bUseQuatInterpolation", "bDisableMovement"] {
        t.prop("Bool", move_track, b, 0, 0);
    }

    let event_key = toy_struct(&mut t, object, "EventTrackKey", None);
    t.prop("Float", event_key, "Time", 0, 0);
    t.prop("Name", event_key, "EventName", 0, 0);
    let event_track = t.class("InterpTrackEvent", interp_track);
    toy_array_of(&mut t, event_track, "EventTrack", "Struct", event_key);
    for b in ["bFireEventsWhenForwards", "bFireEventsWhenBackwards", "bFireEventsWhenJumpingForwards"] {
        t.prop("Bool", event_track, b, 0, 0);
    }

    let fpoint = toy_struct(&mut t, object, "InterpCurvePointFloat", None);
    for f in ["InVal", "OutVal", "ArriveTangent", "LeaveTangent"] {
        t.prop("Float", fpoint, f, 0, 0);
    }
    t.prop("Byte", fpoint, "InterpMode", 0, curve_mode);
    let fcurve = toy_struct(&mut t, object, "InterpCurveFloat", None);
    toy_array_of(&mut t, fcurve, "Points", "Struct", fpoint);
    t.prop("Byte", fcurve, "InterpMethod", 0, curve_method);

    // Section 5 track classes (§5.1–§5.7).
    let vis_act = enum_export(&mut t, object, "EVisibilityTrackAction", &["EVTA_Hide", "EVTA_Show", "EVTA_Toggle"]);
    let vis_cond = enum_export(&mut t, object, "EVisibilityTrackCondition", &[
        "EVTC_Always",
        "EVTC_GoreEnabled",
        "EVTC_GoreDisabled",
    ]);
    let vis_key = toy_struct(&mut t, object, "VisibilityTrackKey", None);
    t.prop("Float", vis_key, "Time", 0, 0);
    t.prop("Byte", vis_key, "Action", 0, vis_act);
    t.prop("Byte", vis_key, "ActiveCondition", 0, vis_cond);
    let vis_track = t.class("InterpTrackVisibility", interp_track);
    toy_array_of(&mut t, vis_track, "VisibilityTrack", "Struct", vis_key);
    for b in ["bFireEventsWhenForwards", "bFireEventsWhenBackwards", "bFireEventsWhenJumpingForwards"] {
        t.prop("Bool", vis_track, b, 0, 0);
    }

    let tog_act = enum_export(&mut t, object, "ETrackToggleAction", &[
        "ETTA_Off",
        "ETTA_On",
        "ETTA_Toggle",
        "ETTA_Trigger",
    ]);
    let tog_key = toy_struct(&mut t, object, "ToggleTrackKey", None);
    t.prop("Float", tog_key, "Time", 0, 0);
    t.prop("Byte", tog_key, "ToggleAction", 0, tog_act);
    let tog_track = t.class("InterpTrackToggle", interp_track);
    toy_array_of(&mut t, tog_track, "ToggleTrack", "Struct", tog_key);
    for b in [
        "bFireEventsWhenForwards",
        "bFireEventsWhenBackwards",
        "bFireEventsWhenJumpingForwards",
        "bActivateSystemEachUpdate",
    ] {
        t.prop("Bool", tog_track, b, 0, 0);
    }

    let float_prop = t.class("InterpTrackFloatProp", interp_track);
    t.prop("Name", float_prop, "PropertyName", 0, 0);
    t.prop("Struct", float_prop, "FloatTrack", 0, fcurve);

    let vec_prop = t.class("InterpTrackVectorProp", interp_track);
    t.prop("Name", vec_prop, "PropertyName", 0, 0);
    t.prop("Struct", vec_prop, "VectorTrack", 0, curve);

    let col_prop = t.class("InterpTrackColorProp", interp_track);
    t.prop("Name", col_prop, "PropertyName", 0, 0);
    t.prop("Struct", col_prop, "VectorTrack", 0, curve);

    t.class("InterpTrackFloatMaterialParam", interp_track);
    t.class("InterpTrackVectorMaterialParam", interp_track);
    t.class("InterpTrackAkEvent", interp_track);
    let anim_ctrl = t.class("InterpTrackAnimControl", interp_track);
    t.prop("Bool", anim_ctrl, "bEnableRootMotion", 0, 0);

    let dir_cut = toy_struct(&mut t, object, "DirectorTrackCut", None);
    t.prop("Float", dir_cut, "Time", 0, 0);
    t.prop("Float", dir_cut, "TransitionTime", 0, 0);
    t.prop("Name", dir_cut, "TargetCamGroup", 0, 0);
    let dir_track = t.class("InterpTrackDirector", interp_track);
    toy_array_of(&mut t, dir_track, "CutTrack", "Struct", dir_cut);
    t.prop("Bool", dir_track, "bSimulateCameraCutsOnClients", 0, 0);

    // Unread track class for NotYet regression tests.
    t.class("InterpTrackFaceFX", interp_track);

    let var = t.class("SeqVar_Object", object);
    t.prop("Object", var, "ObjValue", 0, object);
    let streaming = t.class("LevelStreaming", object);
    t.prop("Name", streaming, "PackageName", 0, 0);
    t.class("World", object);
    t.class("Level", object);
    t.p.build()
}

/// Helper: writes a scalar property on `o` in `vm.space`.
fn set_prop(vm: &mut Vm, o: ObjRef, name: &str, v: Value) {
    let class = vm.space.heap.get(o).unwrap().class;
    let p = vm.space.prop(class, name).unwrap_or_else(|| panic!("missing prop {name}"));
    vm.space.write(o, PropAddr::scalar(p), v).unwrap();
}

/// Helper: writes `Location` and `Rotation` on `actor`.
fn set_pose(vm: &mut Vm, actor: ObjRef, at: [f32; 3], rot: Rotator) {
    let space = &mut vm.space;
    let names = [("Location", ["X", "Y", "Z"]), ("Rotation", ["Pitch", "Yaw", "Roll"])];
    let values = [
        at.map(Value::Float),
        [Value::Int(rot.pitch), Value::Int(rot.yaw), Value::Int(rot.roll)],
    ];
    for ((name, axes), values) in names.into_iter().zip(values) {
        let class = space.heap.get(actor).unwrap().class;
        let p = space.prop(class, name).unwrap();
        let old = read(space, actor, name).unwrap();
        let s = old.as_struct().unwrap();
        let layout = space.classes.struct_layout(s.ty).unwrap();
        let mut fields = s.fields.clone();
        for (axis, v) in axes.into_iter().zip(values) {
            let (entry, _) = layout.field(space.names.find(axis).unwrap()).unwrap();
            fields[usize::try_from(entry).unwrap()] = v;
        }
        let ty = s.ty;
        space.write(actor, PropAddr::scalar(p), Value::Struct(Rc::new(StructValue { ty, fields }))).unwrap();
    }
}

/// Helper: builds a synthetic map over [`engine_tick1`] with `WorldInfo_0`, `Pawn_0` (`physics`), and optional
/// `bRotateToDesired` + `RotationRate` tags.
fn tick1_map(physics: &str, rotate_to_desired: bool, yaw_rate: i32) -> Vec<u8> {
    let mut p = PackageBuilder::new_empty();
    p.names(["None"]);
    let engine = p.add_import("Core", "Package", 0, "Engine");
    let class = |p: &mut PackageBuilder, name: &str| p.add_import("Core", "Class", engine, name);
    let (world, level, world_info, pawn) = (
        class(&mut p, "World"),
        class(&mut p, "Level"),
        class(&mut p, "WorldInfo"),
        class(&mut p, "Pawn"),
    );
    let add = |p: &mut PackageBuilder, class: i32, name: &str, outer: i32, prefix: usize, tags: Vec<Vec<u8>>, tail: Vec<u8>| {
        let mut body = vec![0u8; prefix];
        for t in tags {
            body.extend_from_slice(&t);
        }
        body.extend_from_slice(&p.none());
        body.extend(tail);
        let mut export = Export::new(class, name, body);
        export.outer = outer;
        p.add_export_with(export)
    };
    assert_eq!(add(&mut p, world, "TheWorld", 0, 4, Vec::new(), Vec::new()), 1);
    let mut tail = ints(&[2, 2, 3, 4]);
    tail.extend(ints(&[7]));
    tail.extend_from_slice(b"unreal\0");
    assert_eq!(add(&mut p, level, "PersistentLevel", 1, 4, Vec::new(), tail), 2);
    let role = p.byte_tag("Role", 3);
    let wi_tags = vec![
        role.clone(),
        p.float_tag("TimeDilation", 1.0),
        p.bool_tag("bLoadIfPhysXLevel0", true),
    ];
    assert_eq!(add(&mut p, world_info, "WorldInfo_0", 2, 26, wi_tags, Vec::new()), 3);
    let mut pawn_tags = vec![
        role,
        p.enum_tag("Physics", "EPhysics", physics),
        p.bool_tag("bLoadIfPhysXLevel0", true),
        p.bool_tag("bRotateToDesired", rotate_to_desired),
    ];
    if yaw_rate != 0 {
        let mut rot_bytes = Vec::new();
        rot_bytes.extend_from_slice(&0i32.to_le_bytes());
        rot_bytes.extend_from_slice(&yaw_rate.to_le_bytes());
        rot_bytes.extend_from_slice(&0i32.to_le_bytes());
        pawn_tags.push(p.struct_tag("RotationRate", "Rotator", &rot_bytes));
    }
    assert_eq!(add(&mut p, pawn, "Pawn_0", 2, 26, pawn_tags, Vec::new()), 4);
    p.build()
}

/// Builds a fresh synthetic [`World`] over [`engine_tick1`] + [`tick1_map`] in `parity`.
fn tick1_world(parity: ParityMode, physics: &str, rotate_to_desired: bool, yaw_rate: i32) -> (World, LoadSummary, ObjRef) {
    let dir = std::env::temp_dir().join(format!(
        "ow-host-tick1-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let eng = engine_tick1();
    let mp = tick1_map(physics, rotate_to_desired, yaw_rate);
    let files: [(&str, &[u8]); 2] = [("Engine.upk", &eng), ("Tick1_P.upk", &mp)];
    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, parity).unwrap();
    let vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), parity);
    let mut world = World::new(vm, play_balance().unwrap(), &[]).unwrap();
    let report = load_map(&mut world, &PackageName::parse("Tick1_P").unwrap()).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let list = world.actors().borrow().list().to_vec();
    let pawn = *list.last().unwrap();
    let summary = LoadSummary::from_report("Tick1_P", parity, &report, list.len());
    (world, summary, pawn)
}

/// Helper: builds an `InterpCurveVector` struct value with linear keys.
fn make_vec_curve(vm: &Vm, keys: &[(f32, [f32; 3])]) -> Value {
    let vec_ty = vm.space.classes.struct_by_path("Engine.Object.Vector").unwrap();
    let pt_ty = vm.space.classes.struct_by_path("Engine.Object.InterpCurvePointVector").unwrap();
    let curve_ty = vm.space.classes.struct_by_path("Engine.Object.InterpCurveVector").unwrap();
    let make_vec = |v: [f32; 3]| -> Value {
        let layout = vm.space.classes.struct_layout(vec_ty).unwrap();
        let Value::Struct(zero) = layout.zero().clone() else { panic!() };
        let mut fields = zero.fields.clone();
        for (axis, val) in ["X", "Y", "Z"].iter().zip(v) {
            let (entry, _) = layout.field(vm.space.names.find(axis).unwrap()).unwrap();
            fields[usize::try_from(entry).unwrap()] = Value::Float(val);
        }
        Value::structure(vec_ty, fields)
    };
    let pt_layout = vm.space.classes.struct_layout(pt_ty).unwrap();
    let mut pts = Vec::new();
    for &(time, val) in keys {
        let Value::Struct(zero) = pt_layout.zero().clone() else { panic!() };
        let mut fields = zero.fields.clone();
        let (e_t, _) = pt_layout.field(vm.space.names.find("InVal").unwrap()).unwrap();
        let (e_v, _) = pt_layout.field(vm.space.names.find("OutVal").unwrap()).unwrap();
        let (e_m, _) = pt_layout.field(vm.space.names.find("InterpMode").unwrap()).unwrap();
        fields[usize::try_from(e_t).unwrap()] = Value::Float(time);
        fields[usize::try_from(e_v).unwrap()] = make_vec(val);
        fields[usize::try_from(e_m).unwrap()] = Value::Byte(0); // CIM_Linear
        pts.push(Value::structure(pt_ty, fields));
    }
    let c_layout = vm.space.classes.struct_layout(curve_ty).unwrap();
    let Value::Struct(zero) = c_layout.zero().clone() else { panic!() };
    let mut fields = zero.fields.clone();
    let (e_p, _) = c_layout.field(vm.space.names.find("Points").unwrap()).unwrap();
    fields[usize::try_from(e_p).unwrap()] = Value::array(pts);
    Value::structure(curve_ty, fields)
}

/// Helper: constructs a runtime `InterpTrackMove` with linear keys `pos_keys` and `euler_keys` (in degrees).
fn make_move_track(
    vm: &mut Vm,
    pos_keys: &[(f32, [f32; 3])],
    euler_keys: &[(f32, [f32; 3])],
    frame: u8,
    rot_mode: u8,
    quat: bool,
) -> ObjRef {
    let cls = vm.find_class("Engine.InterpTrackMove").unwrap();
    let track = vm.space.alloc(cls, "MoveTrack_0", None, Origin::Runtime).unwrap();
    let pos_val = make_vec_curve(vm, pos_keys);
    let euler_val = make_vec_curve(vm, euler_keys);
    set_prop(vm, track, "PosTrack", pos_val);
    set_prop(vm, track, "EulerTrack", euler_val);
    set_prop(vm, track, "MoveFrame", Value::Byte(frame));
    set_prop(vm, track, "RotMode", Value::Byte(rot_mode));
    set_prop(vm, track, "bUseQuatInterpolation", Value::Bool(quat));
    track
}

/// Helper: constructs a runtime `InterpTrackEvent` with `(time, name)` keys.
fn make_event_track(vm: &mut Vm, keys: &[(f32, &str)], fwd: bool, bwd: bool, jump_fwd: bool) -> ObjRef {
    let cls = vm.find_class("Engine.InterpTrackEvent").unwrap();
    let track = vm.space.alloc(cls, "EventTrack_0", None, Origin::Runtime).unwrap();
    let key_ty = vm.space.classes.struct_by_path("Engine.Object.EventTrackKey").unwrap();
    let mut items = Vec::new();
    for &(time, name) in keys {
        let name_id = vm.space.names.intern(name);
        let layout = vm.space.classes.struct_layout(key_ty).unwrap();
        let Value::Struct(zero) = layout.zero().clone() else { panic!() };
        let mut fields = zero.fields.clone();
        let (e_t, _) = layout.field(vm.space.names.find("Time").unwrap()).unwrap();
        let (e_n, _) = layout.field(vm.space.names.find("EventName").unwrap()).unwrap();
        fields[usize::try_from(e_t).unwrap()] = Value::Float(time);
        fields[usize::try_from(e_n).unwrap()] = Value::Name(name_id);
        items.push(Value::structure(key_ty, fields));
    }
    set_prop(vm, track, "EventTrack", Value::array(items));
    set_prop(vm, track, "bFireEventsWhenForwards", Value::Bool(fwd));
    set_prop(vm, track, "bFireEventsWhenBackwards", Value::Bool(bwd));
    set_prop(vm, track, "bFireEventsWhenJumpingForwards", Value::Bool(jump_fwd));
    track
}

/// Helper: constructs a runtime `SeqAct_Interp` bound to `actor` under group `group_name` with `tracks`, `length`,
/// and output link descriptions `outputs`.
fn make_matinee_op(
    vm: &mut Vm,
    actor: ObjRef,
    group_name: &str,
    tracks: Vec<ObjRef>,
    length: f32,
    outputs: &[&str],
) -> ObjRef {
    let group_cls = vm.find_class("Engine.InterpGroup").unwrap();
    let group = vm.space.alloc(group_cls, "InterpGroup_0", None, Origin::Runtime).unwrap();
    let gname = vm.space.names.intern(group_name);
    set_prop(vm, group, "GroupName", Value::Name(gname));
    set_prop(vm, group, "bRunTracksWhenSkippingToLastFrame", Value::Bool(true));
    set_prop(vm, group, "InterpTracks", Value::array(tracks.into_iter().map(|t| Value::Object(Some(t))).collect()));

    let data_cls = vm.find_class("Engine.InterpData").unwrap();
    let data = vm.space.alloc(data_cls, "InterpData_0", None, Origin::Runtime).unwrap();
    set_prop(vm, data, "InterpLength", Value::Float(length));
    set_prop(vm, data, "InterpGroups", Value::array(vec![Value::Object(Some(group))]));

    let var_cls = vm.find_class("Engine.SeqVar_Object").unwrap();
    let var = vm.space.alloc(var_cls, "SeqVar_Object_0", None, Origin::Runtime).unwrap();
    set_prop(vm, var, "ObjValue", Value::Object(Some(actor)));

    let op_cls = vm.find_class("Engine.SeqAct_Interp").unwrap();
    let op = vm.space.alloc(op_cls, "SeqAct_Interp_0", None, Origin::Runtime).unwrap();
    set_prop(vm, op, "PlayRate", Value::Float(1.0));

    let link_ty = vm.space.classes.struct_by_path("Engine.Object.SeqVarLink").unwrap();
    let make_var_link = |vm: &Vm, desc: &str, obj: ObjRef| -> Value {
        let layout = vm.space.classes.struct_layout(link_ty).unwrap();
        let Value::Struct(zero) = layout.zero().clone() else { panic!() };
        let mut fields = zero.fields.clone();
        let (e_d, _) = layout.field(vm.space.names.find("LinkDesc").unwrap()).unwrap();
        let (e_v, _) = layout.field(vm.space.names.find("LinkedVariables").unwrap()).unwrap();
        fields[usize::try_from(e_d).unwrap()] = Value::Str(desc.into());
        fields[usize::try_from(e_v).unwrap()] = Value::array(vec![Value::Object(Some(obj))]);
        Value::structure(link_ty, fields)
    };
    let links = vec![make_var_link(vm, "Data", data), make_var_link(vm, group_name, var)];
    set_prop(vm, op, "VariableLinks", Value::array(links));

    let out_ty = vm.space.classes.struct_by_path("Engine.Object.SeqOpOutputLink").unwrap();
    let out_links: Vec<Value> = outputs
        .iter()
        .map(|&desc| {
            let layout = vm.space.classes.struct_layout(out_ty).unwrap();
            let Value::Struct(zero) = layout.zero().clone() else { panic!() };
            let mut fields = zero.fields.clone();
            let (e_d, _) = layout.field(vm.space.names.find("LinkDesc").unwrap()).unwrap();
            fields[usize::try_from(e_d).unwrap()] = Value::Str(desc.into());
            Value::structure(out_ty, fields)
        })
        .collect();
    set_prop(vm, op, "OutputLinks", Value::array(out_links));
    op
}

/// `MoveTrackInst` pose composition (world, relative-to-initial, whole-turn winding, `RotMode::Ignore`, base transform,
/// `rebaseline`) and `EventTrackInst` interval firing (`NATIVE_KISMET_MATINEE.md`).
#[test]
fn move_track_inst_composes_relative_world_winding_base_and_rebaseline() {
    use matinee::track::{Curve, EventKey, EventTrack, EventTrackInst, Key, Mode, MoveFrame, MoveTrack, RigidTransform, RotMode};

    let key = |time: f32, value: [f32; 3]| Key { time, value, arrive: [0.0; 3], leave: [0.0; 3], mode: Mode::Linear };
    let track = MoveTrack {
        position: Curve { keys: vec![key(0.0, [0.0; 3]), key(1.0, [100.0, 0.0, 0.0])], broken: false },
        euler: Curve { keys: vec![key(0.0, [0.0; 3]), key(1.0, [0.0, 0.0, 90.0])], broken: false },
        frame: MoveFrame::RelativeToInitial,
        rot_mode: RotMode::Keyframed,
        disable_movement: false,
        use_quat_interpolation: false,
    };

    // Actor starts at (10, 20, 30) facing +Y (yaw 16384 = 90 deg).
    let mut inst = track.init_inst(0.0, [10.0, 20.0, 30.0], Rotator::new(0, 16384, 0), None).unwrap();
    let (loc0, rot0) = inst.eval_pose(0.0, Rotator::new(0, 16384, 0), None).unwrap();
    for i in 0..3 {
        assert!((loc0[i] - [10.0, 20.0, 30.0][i]).abs() < 1e-3, "{loc0:?}");
    }
    assert_eq!(rot0.yaw, 16384);

    // At t=1: +100 along actor's initial forward (+Y) -> (10, 120, 30), yaw 180 deg (-32768 normalized).
    let (loc1, rot1) = inst.eval_pose(1.0, rot0, None).unwrap();
    for i in 0..3 {
        assert!((loc1[i] - [10.0, 120.0, 30.0][i]).abs() < 1e-3, "{loc1:?}");
    }
    assert_eq!(rot1.yaw.abs(), 32768);

    // Rebaseline from (10, 120, 30) yaw 0 at t=0 -> t=0 holds (10, 120, 30), t=1 moves to (110, 120, 30).
    inst.rebaseline([10.0, 120.0, 30.0], Rotator::new(0, 0, 0), None).unwrap();
    let (loc_rb, rot_rb) = inst.eval_pose(1.0, Rotator::new(0, 0, 0), None).unwrap();
    for i in 0..3 {
        assert!((loc_rb[i] - [110.0, 120.0, 30.0][i]).abs() < 1e-3, "{loc_rb:?}");
    }
    assert_eq!(rot_rb.yaw, 16384);

    // Whole-turn winding preserved (720 deg = 131_072 units).
    let winding_track = MoveTrack {
        position: Curve { keys: vec![key(0.0, [0.0; 3]), key(2.0, [0.0; 3])], broken: false },
        euler: Curve { keys: vec![key(0.0, [0.0; 3]), key(2.0, [0.0, 0.0, 720.0])], broken: false },
        frame: MoveFrame::World,
        rot_mode: RotMode::Keyframed,
        disable_movement: false,
        use_quat_interpolation: false,
    };
    let w_inst = winding_track.init_inst(0.0, [99.0, 99.0, 99.0], Rotator::default(), None).unwrap();
    let (w_loc, w_rot) = w_inst.eval_pose(2.0, Rotator::default(), None).unwrap();
    assert_eq!(w_loc, [0.0; 3]);
    assert_eq!(w_rot.yaw, 131_072);

    // RotMode::Ignore preserves caller's current rotation.
    let mut ignore_track = track.clone();
    ignore_track.rot_mode = RotMode::Ignore;
    let i_inst = ignore_track.init_inst(0.0, [0.0; 3], Rotator::new(0, 0, 0), None).unwrap();
    let (_, i_rot) = i_inst.eval_pose(1.0, Rotator::new(100, 200, 300), None).unwrap();
    assert_eq!(i_rot, Rotator::new(100, 200, 300));

    // Base transform composition: actor at (15, 0, 0) on base at (10, 0, 0), then base moves to (50, 0, 0).
    let base0 = RigidTransform::from_pose([10.0, 0.0, 0.0], Rotator::default()).unwrap();
    let base1 = RigidTransform::from_pose([50.0, 0.0, 0.0], Rotator::default()).unwrap();
    let b_inst = track.init_inst(0.0, [15.0, 0.0, 0.0], Rotator::default(), Some(base0)).unwrap();
    let (b_loc, _) = b_inst.eval_pose(0.0, Rotator::default(), Some(base1)).unwrap();
    assert!((b_loc[0] - 55.0).abs() < 1e-3, "{b_loc:?}");

    // EventTrackInst: half-open forward/backward intervals with 0.0001 end nudges.
    let ev = EventTrack {
        keys: vec![
            EventKey { time: 0.0, event_name: "AtZero".into() },
            EventKey { time: 1.0, event_name: "AtMid".into() },
            EventKey { time: 2.0, event_name: "AtEnd".into() },
        ],
        fire_forwards: true,
        fire_backwards: true,
        fire_jumping_forwards: false,
    };
    let mut ev_inst = EventTrackInst::new(ev, 0.0);
    assert_eq!(ev_inst.eval_step(0.5, 2.0, false, true, false), vec!["AtZero"]);
    assert_eq!(ev_inst.eval_step(1.0, 2.0, false, true, false), Vec::<String>::new());
    assert_eq!(ev_inst.eval_step(2.0, 2.0, false, true, false), vec!["AtMid", "AtEnd"]);
    // Jump backwards does not fire events.
    assert_eq!(ev_inst.eval_step(1.5, 2.0, true, true, true), Vec::<String>::new());
    // Backward play fires AtMid on crossing 1.0, then AtZero at 0.0 (nudged to -0.0001).
    assert_eq!(ev_inst.eval_step(0.5, 2.0, true, true, false), vec!["AtMid"]);
    assert_eq!(ev_inst.eval_step(0.0, 2.0, true, true, false), vec!["AtZero"]);
}

/// Inactive Matinee ops do not block `PHYS_Interpolating` physics until activated; once activated they advance
/// `Position`, apply `MoveTrack` poses, handle `Pause`/`Stop`/`ChangeDir`/`Loop`/`LastFrame`, fire `Completed` /
/// `Reversed` one tick after finish, and return to inactive.
#[test]
fn inactive_matinee_ops_do_not_block_physics_until_activated_then_play_and_reverse() {
    use matinee::{Input, MatineeRuntime, Start};

    let (mut world, _summary, pawn) = tick1_world(ParityMode::Off, "PHYS_Interpolating", false, 0);
    set_pose(&mut world.vm, pawn, [10.0, 20.0, 30.0], Rotator::new(0, 0, 0));

    let move_t = make_move_track(
        &mut world.vm,
        &[(0.0, [0.0, 0.0, 0.0]), (1.0, [40.0, 0.0, 0.0])],
        &[(0.0, [0.0; 3]), (1.0, [0.0, 0.0, 90.0])],
        1, // IMF_RelativeToInitial
        0, // IMR_Keyframed
        false,
    );
    let op = make_matinee_op(&mut world.vm, pawn, "Door", vec![move_t], 1.0, &["Completed", "Reversed"]);

    let mut bindings = MatineeBindings::default();
    bindings.ops = 1;
    bindings.bound.insert(pawn);
    bindings.by_actor.entry(pawn).or_default().insert(op);
    bindings.starts.insert(op, Start::Outside(vec!["Engine.SeqEvent_Mission".into()]));

    let mut rt = MatineeRuntime::default();
    rt.register_op(op, Start::Outside(vec!["Engine.SeqEvent_Mission".into()]), 0);
    let rt = Rc::new(RefCell::new(rt));
    install_physics_with_matinee(&mut world, bindings, Rc::clone(&rt)).unwrap();

    // Inactive op: ticks 1..3 pass without halting and actor stays at (10, 20, 30).
    for _ in 0..3 {
        world.tick(0.25).unwrap();
    }
    assert_eq!(transform(&world.vm.space, pawn).unwrap(), ([10.0, 20.0, 30.0], Rotator::new(0, 0, 0)));
    assert!(!rt.borrow().op_state(op).unwrap().active);

    // Stop / Pause while inactive are ignored.
    rt.borrow_mut().activate(&mut world.vm, op, Input::Stop).unwrap();
    rt.borrow_mut().activate(&mut world.vm, op, Input::Pause).unwrap();
    assert!(!rt.borrow().op_state(op).unwrap().active);

    // Activate Play -> tick 0.5 s -> Position 0.5, Location (30, 20, 30), yaw 8192 (45 deg).
    rt.borrow_mut().activate(&mut world.vm, op, Input::Play).unwrap();
    world.tick(0.5).unwrap();
    let (loc, rot) = transform(&world.vm.space, pawn).unwrap();
    assert!((loc[0] - 30.0).abs() < 1e-3 && (loc[1] - 20.0).abs() < 1e-3, "{loc:?}");
    assert_eq!(rot.yaw, 8192);
    assert!(rt.borrow().op_state(op).unwrap().playing);

    // Pause while playing holds position.
    rt.borrow_mut().activate(&mut world.vm, op, Input::Pause).unwrap();
    world.tick(0.5).unwrap();
    assert_eq!(rt.borrow().op_state(op).unwrap().position, 0.5);
    assert!(rt.borrow().op_state(op).unwrap().paused);

    // Unpause and finish forward run (Position clamps to 1.0, playing becomes false, still active for 1 frame).
    rt.borrow_mut().activate(&mut world.vm, op, Input::Pause).unwrap();
    world.tick(0.75).unwrap();
    let (loc_end, rot_end) = transform(&world.vm.space, pawn).unwrap();
    assert!((loc_end[0] - 50.0).abs() < 1e-3, "{loc_end:?}");
    assert_eq!(rot_end.yaw, 16384);
    {
        let st = rt.borrow();
        let s = st.op_state(op).unwrap();
        assert_eq!(s.position, 1.0);
        assert!(!s.playing);
        assert!(s.active, "Deactivated runs one frame after reaching InterpLength");
        assert!(s.fired_outputs.is_empty());
    }

    // Next tick runs Deactivated -> fires Completed and deactivates.
    world.tick(0.25).unwrap();
    {
        let st = rt.borrow();
        let s = st.op_state(op).unwrap();
        assert!(!s.active);
        assert_eq!(s.fired_outputs, vec!["Completed"]);
    }

    // Reverse from stopped keeps Position = 1.0, captures initial at 1.0, returns actor to (10, 20, 30) yaw 0.
    rt.borrow_mut().activate(&mut world.vm, op, Input::Reverse).unwrap();
    // Landing on exactly 0.0 keeps playing (NATIVE_KISMET_MATINEE.md: finishes when new < 0.0).
    world.tick(1.0).unwrap();
    let (loc_back, rot_back) = transform(&world.vm.space, pawn).unwrap();
    for i in 0..3 {
        assert!((loc_back[i] - [10.0, 20.0, 30.0][i]).abs() < 1e-3, "{loc_back:?}");
    }
    assert_eq!(rot_back.yaw, 0);
    assert!(rt.borrow().op_state(op).unwrap().playing);
    // Next tick crosses below 0.0 -> clamps to 0.0 and clears playing; one tick later Deactivated fires Reversed.
    world.tick(0.1).unwrap();
    assert!(!rt.borrow().op_state(op).unwrap().playing);
    assert!(rt.borrow().op_state(op).unwrap().active);
    world.tick(0.25).unwrap();
    assert!(!rt.borrow().op_state(op).unwrap().active);
    assert_eq!(rt.borrow().op_state(op).unwrap().fired_outputs, vec!["Completed", "Reversed"]);

    // Mid-run Stop fires neither Completed nor Reversed.
    rt.borrow_mut().activate(&mut world.vm, op, Input::Play).unwrap();
    world.tick(0.4).unwrap();
    rt.borrow_mut().activate(&mut world.vm, op, Input::Stop).unwrap();
    world.tick(0.25).unwrap(); // Stop clears playing
    world.tick(0.25).unwrap(); // Deactivated sees Position 0.4 -> fires neither
    assert!(!rt.borrow().op_state(op).unwrap().active);
    assert_eq!(rt.borrow().op_state(op).unwrap().fired_outputs, vec!["Completed", "Reversed"]);

    // LastFrame jumps to end, skips next update, and suppresses Completed when bFireCompleteEventWhenJumpToLastFrame=false.
    rt.borrow_mut().activate(&mut world.vm, op, Input::LastFrame).unwrap();
    assert_eq!(rt.borrow().op_state(op).unwrap().position, 1.0);
    world.tick(0.25).unwrap(); // clears bSkipNextUpdate
    assert!(rt.borrow().op_state(op).unwrap().active);
    world.tick(0.25).unwrap(); // Deactivated suppresses Completed
    assert!(!rt.borrow().op_state(op).unwrap().active);
    assert_eq!(rt.borrow().op_state(op).unwrap().fired_outputs, vec!["Completed", "Reversed"]);
}

/// A level-load Matinee op (`Start::AtLoad`) activates on tick 1 inside [`WorldLink`], advances `Position`, moves its
/// bound `PHYS_Interpolating` actor in [`WorldFrame::pawns`], and fires its `InterpTrackEvent` + `Completed` outputs.
#[test]
fn level_load_matinee_op_activates_advances_position_and_fires_events() {
    use matinee::{MatineeRuntime, Start};

    let build: Builder = Box::new(|| {
        let (mut world, summary, pawn) = tick1_world(ParityMode::Off, "PHYS_Interpolating", false, 0);
        set_pose(&mut world.vm, pawn, [0.0, 0.0, 0.0], Rotator::default());
        let move_t = make_move_track(
            &mut world.vm,
            &[(0.0, [0.0; 3]), (1.0, [100.0, 0.0, 0.0])],
            &[(0.0, [0.0; 3]), (1.0, [0.0; 3])],
            0, // IMF_World
            0, // IMR_Keyframed
            false,
        );
        let ev_t = make_event_track(&mut world.vm, &[(0.5, "Halfway"), (1.0, "MissingOutput")], true, true, false);
        let op = make_matinee_op(&mut world.vm, pawn, "Lift", vec![move_t, ev_t], 1.0, &["Completed", "Reversed", "Halfway"]);

        let mut bindings = MatineeBindings::default();
        bindings.ops = 1;
        bindings.bound.insert(pawn);
        bindings.by_actor.entry(pawn).or_default().insert(op);
        bindings.starts.insert(op, Start::AtLoad(vec!["Engine.SeqEvent_LevelLoaded".into()]));

        let mut rt = MatineeRuntime::default();
        rt.register_op(op, Start::AtLoad(vec!["Engine.SeqEvent_LevelLoaded".into()]), 0);
        install_physics_with_matinee(&mut world, bindings, Rc::new(RefCell::new(rt)))?;
        Ok((world, summary))
    });

    let (mut link, summary) = WorldLink::spawn(build).unwrap();
    assert_eq!(summary.pawns[0].location, [0.0; 3]);
    let f1 = link.tick(0.25);
    assert_eq!(f1.halted, None);
    assert_eq!(f1.ticks, 1);
    assert!((f1.pawns[0].location[0] - 25.0).abs() < 1e-3, "{:?}", f1.pawns[0].location);
    let f2 = link.tick(0.75);
    assert_eq!(f2.halted, None);
    assert!((f2.pawns[0].location[0] - 100.0).abs() < 1e-3, "{:?}", f2.pawns[0].location);
    // Tick 3 runs Deactivated cleanly with no halt.
    let f3 = link.tick(0.25);
    assert_eq!(f3.halted, None);
    assert_eq!(f3.ticks, 3);
}

/// Unread Matinee features (unread track class, director group, quaternion move track, `bIsSkipped`, negative
/// `PlayRate`, non-empty `Actor.Attached`, incomplete graph, and external `bIsPlaying`) stay strictly `NotYet::not_read`
/// with zero writes to the actor or op.
#[test]
fn matinee_runtime_refuses_unread_track_features_without_partial_writes() {
    use matinee::{Input, MatineeRuntime, Start};
    use ow_core::notyet::Missing;

    let assert_refused_write_free = |world: &mut World, op: ObjRef, pawn: ObjRef, expected_substr: &str| {
        let mut rt = MatineeRuntime::default();
        rt.register_op(op, Start::AtLoad(vec!["Engine.SeqEvent_LevelLoaded".into()]), 0);
        let pose_before = transform(&world.vm.space, pawn).unwrap();
        let writes_before = world.vm.space.heap.committed_writes();
        let err = rt.activate(&mut world.vm, op, Input::Play).unwrap_err();
        let VmError::NotYet(ny) = err else { panic!("expected NotYet, got {err:?}") };
        assert!(matches!(ny.missing, Missing::NotRead), "{ny}");
        assert!(ny.what.contains(expected_substr), "{ny}");
        assert!(!ow_core::notyet::is_partial_writes(&ny.what), "resident preflight must be write-free: {ny}");
        assert_eq!(world.vm.space.heap.committed_writes(), writes_before, "zero heap writes on preflight refusal");
        assert_eq!(transform(&world.vm.space, pawn).unwrap(), pose_before);
        assert!(!rt.op_state(op).unwrap().active);
    };

    // 1. Unread track class (`InterpTrackFaceFX`).
    {
        let (mut world, _, pawn) = tick1_world(ParityMode::Off, "PHYS_Interpolating", false, 0);
        let cls = world.vm.find_class("Engine.InterpTrackFaceFX").unwrap();
        let bad_track = world.vm.space.alloc(cls, "FaceFXTrack_0", None, Origin::Runtime).unwrap();
        let op = make_matinee_op(&mut world.vm, pawn, "G", vec![bad_track], 1.0, &["Completed", "Reversed"]);
        assert_refused_write_free(&mut world, op, pawn, "InterpTrackFaceFX");
    }

    // 2. Unread `RotMode = IMR_LookAtGroup` (`1`) on `InterpTrackMove`.
    {
        let (mut world, _, pawn) = tick1_world(ParityMode::Off, "PHYS_Interpolating", false, 0);
        let look_track = make_move_track(&mut world.vm, &[(0.0, [0.0; 3])], &[(0.0, [0.0; 3])], 0, 1, false);
        let op = make_matinee_op(&mut world.vm, pawn, "G", vec![look_track], 1.0, &["Completed", "Reversed"]);
        assert_refused_write_free(&mut world, op, pawn, "IMR_LookAtGroup");
    }

    // 3. `bIsSkipped = true` and negative `PlayRate`.
    {
        let (mut world, _, pawn) = tick1_world(ParityMode::Off, "PHYS_Interpolating", false, 0);
        let move_t = make_move_track(&mut world.vm, &[(0.0, [0.0; 3])], &[(0.0, [0.0; 3])], 0, 0, false);
        let op = make_matinee_op(&mut world.vm, pawn, "G", vec![move_t], 1.0, &["Completed", "Reversed"]);
        set_prop(&mut world.vm, op, "bIsSkipped", Value::Bool(true));
        assert_refused_write_free(&mut world, op, pawn, "bIsSkipped");
        set_prop(&mut world.vm, op, "bIsSkipped", Value::Bool(false));
        set_prop(&mut world.vm, op, "PlayRate", Value::Float(-1.0));
        assert_refused_write_free(&mut world, op, pawn, "negative PlayRate");
    }

    // 4. Actor with live `Attached` entry on active `MoveTrack`.
    {
        let (mut world, _, pawn) = tick1_world(ParityMode::Off, "PHYS_Interpolating", false, 0);
        let wi = world.actors().borrow().world_info().unwrap();
        set_prop(&mut world.vm, pawn, "Attached", Value::array(vec![Value::Object(Some(wi))]));
        let move_t = make_move_track(&mut world.vm, &[(0.0, [0.0; 3]), (1.0, [5.0, 0.0, 0.0])], &[(0.0, [0.0; 3])], 0, 0, false);
        let op = make_matinee_op(&mut world.vm, pawn, "G", vec![move_t], 1.0, &["Completed", "Reversed"]);
        assert_refused_write_free(&mut world, op, pawn, "Actor.Attached");
    }
}

/// `PHYS_Rotating` in `ParityMode::Off` executes `Actor.performPhysics` / `Actor.physicsRotation` on non-`Pawn`
/// actors (`NATIVE_HOST_TICK1_PHYSICS_AND_MATINEE.md` §2, UNVERIFIED in game), while `ParityMode::Reference` keeps
/// the strict write-free `NotYet::not_read` refusal (rule R3).
#[test]
fn phys_rotating_runs_in_off_for_interp_actor_and_stays_not_yet_in_reference() {
    use matinee::MatineeRuntime;
    use ow_core::notyet::Missing;

    // 1. ParityMode::Reference invariance: refuses write-free with NotRead for both bRotateToDesired values.
    for rotate_to_desired in [false, true] {
        let (mut world, _, pawn) = tick1_world(ParityMode::Reference, "PHYS_Rotating", rotate_to_desired, 1820);
        set_pose(&mut world.vm, pawn, [1.0, 2.0, 3.0], Rotator::new(0, 4096, 0));
        let rt = Rc::new(RefCell::new(MatineeRuntime::default()));
        install_physics_with_matinee(&mut world, MatineeBindings::default(), rt).unwrap();
        let err = world.tick(0.25).unwrap_err();
        let WorldError::Vm(VmError::NotYet(ny)) = err else {
            panic!("expected NotYet for PHYS_Rotating in Reference, got {err:?}");
        };
        assert!(matches!(ny.missing, Missing::NotRead), "{ny}");
        assert_eq!(ny.record, ENGINE_RECORD);
        assert!(ny.what.contains("the rotating physics"), "{ny}");
        assert_eq!(transform(&world.vm.space, pawn).unwrap().1, Rotator::new(0, 4096, 0));
    }

    // 2. ParityMode::Off: InterpActor rotates unmasked via run_physics_step_with_matinee, and controller-less
    //    PHYS_Walking Pawn zeroes velocity and ticks cleanly.
    let (mut world, _, pawn) = tick1_world(ParityMode::Off, "PHYS_Walking", false, 0);
    let interp_cls = world.vm.find_class("Engine.InterpActor").unwrap();
    let rotor = world.vm.space.alloc(interp_cls, "InterpActor_0", None, Origin::Runtime).unwrap();
    let wi = world.actors().borrow().world_info().unwrap();
    set_prop(&mut world.vm, rotor, "WorldInfo", Value::Object(Some(wi)));
    set_prop(&mut world.vm, rotor, "Role", Value::Byte(3));
    set_prop(&mut world.vm, rotor, "Physics", Value::Byte(3)); // PHYS_Rotating in engine_tick1 enum
    set_prop(&mut world.vm, rotor, "bMovable", Value::Bool(true));
    set_pose(&mut world.vm, rotor, [0.0; 3], Rotator::new(0, 65500, 0));
    {
        let rot_val = read(&world.vm.space, rotor, "RotationRate").unwrap();
        let s = rot_val.as_struct().unwrap();
        let layout = world.vm.space.classes.struct_layout(s.ty).unwrap();
        let mut fields = s.fields.clone();
        let (yi, _) = layout.field(world.vm.space.names.find("Yaw").unwrap()).unwrap();
        fields[usize::try_from(yi).unwrap()] = Value::Int(1820);
        set_prop(&mut world.vm, rotor, "RotationRate", Value::Struct(Rc::new(StructValue { ty: s.ty, fields })));
    }
    world.actors().borrow_mut().place(rotor).unwrap();
    let rt = Rc::new(RefCell::new(MatineeRuntime::default()));
    install_physics_with_matinee(&mut world, MatineeBindings::default(), rt).unwrap();
    world.tick(0.25).unwrap();
    assert_eq!(transform(&world.vm.space, rotor).unwrap().1, Rotator::new(0, 65955, 0));
    let _ = pawn;
}

/// Full Off-mode map bring-up (`bring_up_play_world`) and local-player spawn expose the spawned controller and
/// possessed pawn in [`LoadSummary::player`] and [`WorldFrame::player`] across [`WorldLink`] ticks, and
/// [`register_host_off_packs`] succeeds cleanly in Off.
#[test]
fn off_map_bringup_and_player_spawn_expose_player_in_summary_and_frames() {
    use ow_vm::api::NativeCall;

    let build: Builder = Box::new(|| {
        let (mut world, report_summary, placed_pawn) = tick1_world(ParityMode::Off, "PHYS_None", false, 0);
        register_host_off_packs(&mut world.vm).map_err(|e| e.to_string())?;
        world.set_state_step(Rc::new(ow_vm::states::process_state)).map_err(|e| e.to_string())?;

        // Synthetic `ToyGame.Login` spawns a PlayerController and a player Pawn at (100, -50, 25) yaw 8192.
        world
            .vm
            .register_native(
                "ToyGame.Login(string,string,int,string)",
                Rc::new(|c: &mut NativeCall<'_>| {
                    let this = c.this.expect("Login on ToyGame");
                    let pc_cls = c.vm.find_class("Engine.PlayerController")?;
                    let pc = ow_world::actors::spawn(c.vm, this, &ow_world::actors::SpawnRequest::new(Some(pc_cls)))?
                        .expect("PlayerController spawned");
                    let pawn_cls = c.vm.find_class("Engine.Pawn")?;
                    let pawn = ow_world::actors::spawn(c.vm, pc, &ow_world::actors::SpawnRequest::new(Some(pawn_cls)))?
                        .expect("Player Pawn spawned");
                    set_pose(c.vm, pawn, [100.0, -50.0, 25.0], Rotator::new(0, 8192, 0));
                    set_prop(c.vm, pc, "Pawn", Value::Object(Some(pawn)));
                    Ok(Value::Object(Some(pc)))
                }),
            )
            .map_err(|e| e.to_string())?;
        world
            .vm
            .register_native("ToyGame.PostLogin(object)", Rc::new(|_c: &mut NativeCall<'_>| Ok(Value::None)))
            .map_err(|e| e.to_string())?;

        // Keep placed pawn at a distinct coordinate so we can tell it apart from the spawned player pawn.
        set_pose(&mut world.vm, placed_pawn, [1.0, 2.0, 3.0], Rotator::default());

        let player = make_local_player(&mut world, LOCAL_PLAYER_CLASS).map_err(|e| e.to_string())?;
        let mut harness_notes = Vec::new();
        let brought = bring_up_play_world(&mut world, "Tick1_P", Some("Engine.ToyGame"), player, &mut harness_notes)
            .map_err(|e| e.to_string())?;
        assert_eq!(brought.play_actor.index, 0);

        let mut summary = report_summary;
        summary.actors = world.actors().borrow().list().len();
        summary.pending = brought
            .map_bring_up
            .bring_up
            .pending
            .iter()
            .chain(&brought.map_bring_up.pending)
            .map(ToString::to_string)
            .collect();
        summary.harness_notes = harness_notes;
        install_physics(&mut world, MatineeBindings::default())?;
        Ok((world, summary))
    });

    let (mut link, summary) = WorldLink::spawn(build).unwrap();
    let player = summary.player.as_ref().expect("spawned player exposed in LoadSummary");
    assert_eq!(player.index, 0);
    assert_eq!(player.controller_class, "Engine.PlayerController");
    let pawn = player.pawn.as_ref().expect("possessed player pawn exposed");
    assert_eq!(pawn.class, "Engine.Pawn");
    assert_eq!(pawn.location, [100.0, -50.0, 25.0]);
    assert_eq!(pawn.rotation.yaw, 8192);
    assert!(!summary.harness_notes.is_empty());
    let text = summary.text();
    assert!(text.contains("world harness input: host map bring-up Tick1_P"), "{text}");
    assert!(text.contains("world player index 0 controller"), "{text}");

    let f1 = link.tick(1.0 / 60.0);
    assert_eq!(f1.halted, None);
    assert_eq!(f1.ticks, 1);
    assert_eq!(f1.player.as_ref(), Some(player));
    assert_eq!(f1.pawns.len(), 2, "placed pawn plus spawned player pawn");
}

/// `ParityMode::Reference` invariance across all new H-WORLD-TICK1 surfaces: `register_host_off_packs` is a no-op,
/// `bring_up_play_world` and `MatineeRuntime` refuse with `NotYet::not_ported` write-free, and
/// `install_physics_with_matinee` matches `physics_rule` without activating or advancing any Matinee op.
#[test]
fn parity_mode_reference_stays_invariant_for_bringup_packs_and_matinee_runtime() {
    use matinee::{Input, MatineeRuntime, Start};
    use ow_core::notyet::Missing;

    let (mut world, _, pawn) = tick1_world(ParityMode::Reference, "PHYS_Interpolating", false, 0);
    let writes_0 = world.vm.space.heap.committed_writes();

    // 1. `register_host_off_packs` is a no-op in Reference.
    register_host_off_packs(&mut world.vm).unwrap();
    assert_eq!(world.vm.space.heap.committed_writes(), writes_0);

    // 2. `bring_up_play_world` refuses with NotPorted write-free in Reference.
    let lp_cls = world.vm.find_class(LOCAL_PLAYER_CLASS).unwrap();
    let player = world.vm.space.alloc(lp_cls, "LP_Ref", None, Origin::Runtime).unwrap();
    let writes_1 = world.vm.space.heap.committed_writes();
    let mut notes = Vec::new();
    let err = bring_up_play_world(&mut world, "Tick1_P", Some("Engine.ToyGame"), player, &mut notes).unwrap_err();
    let VmError::NotYet(ny) = err else { panic!("expected NotYet, got {err:?}") };
    assert!(matches!(ny.missing, Missing::NotPorted), "{ny}");
    assert_eq!(world.vm.space.heap.committed_writes(), writes_1);
    assert!(notes.is_empty());

    // 3. `MatineeRuntime::activate` and `tick` refuse with NotPorted write-free in Reference.
    let move_t = make_move_track(&mut world.vm, &[(0.0, [0.0; 3]), (1.0, [50.0, 0.0, 0.0])], &[(0.0, [0.0; 3])], 0, 0, false);
    let op = make_matinee_op(&mut world.vm, pawn, "G", vec![move_t], 1.0, &["Completed", "Reversed"]);
    let mut rt = MatineeRuntime::default();
    rt.register_op(op, Start::AtLoad(vec!["Engine.SeqEvent_LevelLoaded".into()]), 0);
    let writes_2 = world.vm.space.heap.committed_writes();
    let err_a = rt.activate(&mut world.vm, op, Input::Play).unwrap_err();
    assert!(matches!(err_a, VmError::NotYet(ref n) if matches!(n.missing, Missing::NotPorted)), "{err_a:?}");
    let err_t = rt.tick(&mut world.vm, 0.25).unwrap_err();
    assert!(matches!(err_t, VmError::NotYet(ref n) if matches!(n.missing, Missing::NotPorted)), "{err_t:?}");
    assert_eq!(world.vm.space.heap.committed_writes(), writes_2);

    // 4. `physics_step_with_matinee` matches `physics_rule` in Reference (unbound -> NotPorted, bound AtLoad -> LayerAbsent).
    let unbound = physics_step_with_matinee(&world.vm, pawn, &MatineeBindings::default(), &rt).unwrap_err();
    assert!(matches!(unbound.missing, Missing::NotPorted), "{unbound}");

    let mut bindings = MatineeBindings::default();
    bindings.ops = 1;
    bindings.bound.insert(pawn);
    bindings.by_actor.entry(pawn).or_default().insert(op);
    bindings.starts.insert(op, Start::AtLoad(vec!["Engine.SeqEvent_LevelLoaded".into()]));
    let bound_ref = physics_step_with_matinee(&world.vm, pawn, &bindings, &rt).unwrap_err();
    assert!(matches!(bound_ref.missing, Missing::LayerAbsent(_)), "{bound_ref}");
}

/// Review r1 finding 1 (updated for `H-WORLD-TICK2`): an unloaded `InterpGroupDirector` export loads cleanly and
/// binds zero director groups when no `PlayerController` is present (§5.7), while an unloaded unread track class
/// (`InterpTrackFaceFX`) whose class was not yet loaded before `activate()` is still caught as `NotYet::not_read`
/// after `ensure_loaded`.
#[test]
fn unloaded_director_group_loads_cleanly_and_unloaded_unread_track_is_refused() {
    use matinee::{Input, MatineeRuntime, Start};
    use ow_core::notyet::Missing;

    let dir = std::env::temp_dir().join(format!(
        "ow-host-r1-dir-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let eng = engine_tick1();

    // Package with SeqAct_Interp (1) -> InterpData (2) -> unloaded InterpGroupDirector (3),
    // and SeqAct_Interp (4) -> InterpData (5) -> InterpGroup (6) -> unloaded InterpTrackFaceFX (7).
    let mut p = PackageBuilder::new_empty();
    p.names(["None"]);
    let engine = p.add_import("Core", "Package", 0, "Engine");
    let cls = |p: &mut PackageBuilder, name: &str| p.add_import("Core", "Class", engine, name);
    let (interp_c, data_c, dir_c, grp_c, ffx_c) = (
        cls(&mut p, "SeqAct_Interp"),
        cls(&mut p, "InterpData"),
        cls(&mut p, "InterpGroupDirector"),
        cls(&mut p, "InterpGroup"),
        cls(&mut p, "InterpTrackFaceFX"),
    );
    let add = |p: &mut PackageBuilder, class: i32, name: &str, tags: Vec<Vec<u8>>| {
        let mut body = vec![0u8; 4];
        for t in tags {
            body.extend_from_slice(&t);
        }
        body.extend_from_slice(&p.none());
        p.add_export_with(Export::new(class, name, body))
    };
    let mut link = p.str_tag("LinkDesc", "Data");
    link.extend(p.array_tag("LinkedVariables", 1, &ints(&[2])));
    link.extend_from_slice(&p.none());
    let links = p.array_tag("VariableLinks", 1, &link);
    let play_rate = p.float_tag("PlayRate", 1.0);
    assert_eq!(add(&mut p, interp_c, "SeqAct_Interp_0", vec![links, play_rate]), 1);
    let interp_len = p.float_tag("InterpLength", 1.0);
    let groups = p.array_tag("InterpGroups", 1, &ints(&[3]));
    assert_eq!(add(&mut p, data_c, "InterpData_0", vec![interp_len, groups]), 2);
    assert_eq!(add(&mut p, dir_c, "InterpGroupDirector_0", Vec::new()), 3);

    let mut link2 = p.str_tag("LinkDesc", "Data");
    link2.extend(p.array_tag("LinkedVariables", 1, &ints(&[5])));
    link2.extend_from_slice(&p.none());
    let links2 = p.array_tag("VariableLinks", 1, &link2);
    let play_rate2 = p.float_tag("PlayRate", 1.0);
    assert_eq!(add(&mut p, interp_c, "SeqAct_Interp_1", vec![links2, play_rate2]), 4);
    let interp_len2 = p.float_tag("InterpLength", 1.0);
    let groups2 = p.array_tag("InterpGroups", 1, &ints(&[6]));
    assert_eq!(add(&mut p, data_c, "InterpData_1", vec![interp_len2, groups2]), 5);
    let tracks2 = p.array_tag("InterpTracks", 1, &ints(&[7]));
    assert_eq!(add(&mut p, grp_c, "InterpGroup_0", vec![tracks2]), 6);
    assert_eq!(add(&mut p, ffx_c, "InterpTrackFaceFX_0", Vec::new()), 7);
    let map_bytes = p.build();

    let files: [(&str, &[u8]); 2] = [("Engine.upk", &eng), ("DirTest_P.upk", &map_bytes)];
    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let pkg = vm.defs.code_mut().1.load(&PackageName::parse("DirTest_P").unwrap()).unwrap();
    let op_dir = vm.defs.resolve_ref(&mut vm.space, pkg, 1).unwrap().unwrap();
    let op_ffx = vm.defs.resolve_ref(&mut vm.space, pkg, 4).unwrap().unwrap();
    assert!(vm.space.classes.by_path("Engine.InterpTrackFaceFX").is_none());

    let mut rt = MatineeRuntime::default();
    rt.register_op(op_dir, Start::AtLoad(vec!["Engine.SeqEvent_LevelLoaded".into()]), 0);
    rt.register_op(op_ffx, Start::AtLoad(vec!["Engine.SeqEvent_LevelLoaded".into()]), 0);
    // Director group with 0 local PlayerControllers succeeds cleanly with 0 bound groups.
    rt.activate(&mut vm, op_dir, Input::Play).unwrap();
    assert!(rt.op_state(op_dir).unwrap().groups.is_empty());
    // Unloaded unread track class (`InterpTrackFaceFX`) still refuses with NotRead.
    let err = rt.activate(&mut vm, op_ffx, Input::Play).unwrap_err();
    let _ = std::fs::remove_dir_all(&dir);
    let VmError::NotYet(ny) = err else { panic!("expected NotYet for InterpTrackFaceFX, got {err:?}") };
    assert!(matches!(ny.missing, Missing::NotRead), "{ny}");
    assert!(ny.what.contains("InterpTrackFaceFX"), "{ny}");
}

/// Sanctuary `AtLoad` Matinee tracks (§5.1–§5.8): `Visibility`, `Toggle` (`OnInterpToggle` + presentation classes),
/// `FloatProp` / `VectorProp` / `ColorProp` (actor + owned component + restore on inactive gate), pure presentation
/// tracks (`FloatMaterialParam`, `VectorMaterialParam`, `AkEvent`, ambient `AnimControl`, and `bEnableRootMotion`
/// `LayerAbsent`), `InterpGroupDirector` + `InterpTrackDirector`, and `InterpTrackMove.bUseQuatInterpolation`.
#[test]
fn sanctuary_at_load_matinee_tracks_and_director_group_runtime() {
    use matinee::{Input, MatineeRuntime, Start};
    use ow_core::notyet::Missing;
    use ow_vm::api::NativeCall;

    let (mut world, _, actor) = tick1_world(ParityMode::Off, "PHYS_Interpolating", false, 0);
    let wi = world.actors().borrow().world_info().unwrap();
    let comp_cls = world.vm.find_class("Engine.ToyComponent").unwrap();
    let comp = world.vm.space.alloc(comp_cls, "ToyComp_0", Some(actor), Origin::Runtime).unwrap();
    set_prop(&mut world.vm, actor, "Components", Value::array(vec![Value::Object(Some(comp))]));
    set_prop(&mut world.vm, actor, "DrawScale", Value::Float(1.0));
    set_prop(&mut world.vm, comp, "CompFloat", Value::Float(2.0));

    // Bind native hooks to observe OnInterpToggle, NotifyDirectorControl, and SetViewTarget.
    let toggles: Rc<RefCell<Vec<bool>>> = Rc::new(RefCell::new(Vec::new()));
    let toggles_cb = Rc::clone(&toggles);
    world
        .vm
        .register_native(
            "Actor.OnInterpToggle(bool)",
            Rc::new(move |c: &mut NativeCall<'_>| {
                if let Value::Bool(b) = c.arg(0)? {
                    toggles_cb.borrow_mut().push(*b);
                }
                Ok(Value::None)
            }),
        )
        .unwrap();
    let director_notifies: Rc<RefCell<Vec<bool>>> = Rc::new(RefCell::new(Vec::new()));
    let dir_cb = Rc::clone(&director_notifies);
    world
        .vm
        .register_native(
            "PlayerController.NotifyDirectorControl(bool,object)",
            Rc::new(move |c: &mut NativeCall<'_>| {
                if let Value::Bool(b) = c.arg(0)? {
                    dir_cb.borrow_mut().push(*b);
                }
                Ok(Value::None)
            }),
        )
        .unwrap();
    let view_targets: Rc<RefCell<Vec<ObjRef>>> = Rc::new(RefCell::new(Vec::new()));
    let vt_cb = Rc::clone(&view_targets);
    world
        .vm
        .register_native(
            "PlayerController.SetViewTarget(object)",
            Rc::new(move |c: &mut NativeCall<'_>| {
                if let Value::Object(Some(target)) = c.arg(0)? {
                    vt_cb.borrow_mut().push(*target);
                }
                Ok(Value::None)
            }),
        )
        .unwrap();

    // 1. Visibility track: Hide at 0.25, Show at 0.75.
    let vis_cls = world.vm.find_class("Engine.InterpTrackVisibility").unwrap();
    let vis_t = world.vm.space.alloc(vis_cls, "Vis_0", None, Origin::Runtime).unwrap();
    set_prop(&mut world.vm, vis_t, "bFireEventsWhenForwards", Value::Bool(true));
    set_prop(&mut world.vm, vis_t, "bFireEventsWhenBackwards", Value::Bool(true));
    let vis_key_ty = world.vm.space.classes.struct_by_path("Engine.Object.VisibilityTrackKey").unwrap();
    let mk_vis = |vm: &Vm, time: f32, action: u8| {
        let layout = vm.space.classes.struct_layout(vis_key_ty).unwrap();
        let Value::Struct(z) = layout.zero().clone() else { panic!() };
        let mut f = z.fields.clone();
        f[usize::try_from(layout.field(vm.space.names.find("Time").unwrap()).unwrap().0).unwrap()] = Value::Float(time);
        f[usize::try_from(layout.field(vm.space.names.find("Action").unwrap()).unwrap().0).unwrap()] = Value::Byte(action);
        Value::structure(vis_key_ty, f)
    };
    let vk0 = mk_vis(&world.vm, 0.25, 0); // EVTA_Hide
    let vk1 = mk_vis(&world.vm, 0.75, 1); // EVTA_Show
    set_prop(&mut world.vm, vis_t, "VisibilityTrack", Value::array(vec![vk0, vk1]));

    // 2. Toggle track: On at 0.25, Off at 0.75.
    let tog_cls = world.vm.find_class("Engine.InterpTrackToggle").unwrap();
    let tog_t = world.vm.space.alloc(tog_cls, "Tog_0", None, Origin::Runtime).unwrap();
    set_prop(&mut world.vm, tog_t, "bFireEventsWhenForwards", Value::Bool(true));
    let tog_key_ty = world.vm.space.classes.struct_by_path("Engine.Object.ToggleTrackKey").unwrap();
    let mk_tog = |vm: &Vm, time: f32, action: u8| {
        let layout = vm.space.classes.struct_layout(tog_key_ty).unwrap();
        let Value::Struct(z) = layout.zero().clone() else { panic!() };
        let mut f = z.fields.clone();
        f[usize::try_from(layout.field(vm.space.names.find("Time").unwrap()).unwrap().0).unwrap()] = Value::Float(time);
        f[usize::try_from(layout.field(vm.space.names.find("ToggleAction").unwrap()).unwrap().0).unwrap()] = Value::Byte(action);
        Value::structure(tog_key_ty, f)
    };
    let tk0 = mk_tog(&world.vm, 0.25, 1); // ETTA_On
    let tk1 = mk_tog(&world.vm, 0.75, 0); // ETTA_Off
    set_prop(&mut world.vm, tog_t, "ToggleTrack", Value::array(vec![tk0, tk1]));

    // 3. FloatProp targeting owned component property `CompFloat` (linear 2.0 -> 10.0 over 1.0s).
    let fp_cls = world.vm.find_class("Engine.InterpTrackFloatProp").unwrap();
    let fp_t = world.vm.space.alloc(fp_cls, "FloatProp_0", None, Origin::Runtime).unwrap();
    let comp_float_name = world.vm.space.names.intern("CompFloat");
    set_prop(&mut world.vm, fp_t, "PropertyName", Value::Name(comp_float_name));
    let fpt_ty = world.vm.space.classes.struct_by_path("Engine.Object.InterpCurvePointFloat").unwrap();
    let fcv_ty = world.vm.space.classes.struct_by_path("Engine.Object.InterpCurveFloat").unwrap();
    let mk_fpt = |vm: &Vm, t: f32, v: f32| {
        let l = vm.space.classes.struct_layout(fpt_ty).unwrap();
        let Value::Struct(z) = l.zero().clone() else { panic!() };
        let mut f = z.fields.clone();
        f[usize::try_from(l.field(vm.space.names.find("InVal").unwrap()).unwrap().0).unwrap()] = Value::Float(t);
        f[usize::try_from(l.field(vm.space.names.find("OutVal").unwrap()).unwrap().0).unwrap()] = Value::Float(v);
        Value::structure(fpt_ty, f)
    };
    let fpts = Value::array(vec![mk_fpt(&world.vm, 0.0, 2.0), mk_fpt(&world.vm, 1.0, 10.0)]);
    {
        let l = world.vm.space.classes.struct_layout(fcv_ty).unwrap();
        let Value::Struct(z) = l.zero().clone() else { panic!() };
        let mut f = z.fields.clone();
        f[usize::try_from(l.field(world.vm.space.names.find("Points").unwrap()).unwrap().0).unwrap()] = fpts;
        set_prop(&mut world.vm, fp_t, "FloatTrack", Value::structure(fcv_ty, f));
    }

    // 4. VectorProp targeting actor `OffsetVec` & ColorProp targeting actor `TintColor`.
    let vp_cls = world.vm.find_class("Engine.InterpTrackVectorProp").unwrap();
    let vp_t = world.vm.space.alloc(vp_cls, "VecProp_0", None, Origin::Runtime).unwrap();
    let off_name = world.vm.space.names.intern("OffsetVec");
    set_prop(&mut world.vm, vp_t, "PropertyName", Value::Name(off_name));
    let vcurve = make_vec_curve(&world.vm, &[(0.0, [0.0, 0.0, 0.0]), (1.0, [10.0, 20.0, 30.0])]);
    set_prop(&mut world.vm, vp_t, "VectorTrack", vcurve);

    let cp_cls = world.vm.find_class("Engine.InterpTrackColorProp").unwrap();
    let cp_t = world.vm.space.alloc(cp_cls, "ColProp_0", None, Origin::Runtime).unwrap();
    let tint_name = world.vm.space.names.intern("TintColor");
    set_prop(&mut world.vm, cp_t, "PropertyName", Value::Name(tint_name));
    let ccurve = make_vec_curve(&world.vm, &[(0.0, [1.0, 0.5, 0.0]), (1.0, [1.0, 0.5, 0.0])]);
    set_prop(&mut world.vm, cp_t, "VectorTrack", ccurve);

    let alloc_cls = |vm: &mut Vm, path: &str, name: &str| -> ObjRef {
        let c = vm.find_class(path).unwrap();
        vm.space.alloc(c, name, None, Origin::Runtime).unwrap()
    };
    // 5. Quaternion MoveTrack (350 deg -> 10 deg across 1.0s) + 4 pure presentation tracks.
    let q_move = make_move_track(&mut world.vm, &[(0.0, [0.0; 3]), (1.0, [0.0; 3])], &[(0.0, [0.0, 0.0, 350.0]), (1.0, [0.0, 0.0, 10.0])], 0, 0, true);
    let fmp_t = alloc_cls(&mut world.vm, "Engine.InterpTrackFloatMaterialParam", "FMP_0");
    let vmp_t = alloc_cls(&mut world.vm, "Engine.InterpTrackVectorMaterialParam", "VMP_0");
    let ak_t = alloc_cls(&mut world.vm, "Engine.InterpTrackAkEvent", "Ak_0");
    let anim_t = alloc_cls(&mut world.vm, "Engine.InterpTrackAnimControl", "Anim_0");

    // 6. Director group + track cutting to group "G" at t=0.1, with a live local PlayerController.
    let pc = alloc_cls(&mut world.vm, "Engine.PlayerController", "PC_0");
    set_prop(&mut world.vm, pc, "Role", Value::Byte(3));
    set_prop(&mut world.vm, pc, "ViewTarget", Value::Object(Some(pc)));
    world.actors().borrow_mut().place(pc).unwrap();
    world.actors().borrow_mut().add_local_player(pc).unwrap();

    let dir_t = alloc_cls(&mut world.vm, "Engine.InterpTrackDirector", "Dir_0");
    let cut_ty = world.vm.space.classes.struct_by_path("Engine.Object.DirectorTrackCut").unwrap();
    let cut_val = {
        let l = world.vm.space.classes.struct_layout(cut_ty).unwrap();
        let Value::Struct(z) = l.zero().clone() else { panic!() };
        let mut f = z.fields.clone();
        let g_name = world.vm.space.names.intern("G");
        f[usize::try_from(l.field(world.vm.space.names.find("Time").unwrap()).unwrap().0).unwrap()] = Value::Float(0.1);
        f[usize::try_from(l.field(world.vm.space.names.find("TargetCamGroup").unwrap()).unwrap().0).unwrap()] = Value::Name(g_name);
        Value::structure(cut_ty, f)
    };
    set_prop(&mut world.vm, dir_t, "CutTrack", Value::array(vec![cut_val]));

    let dir_grp = alloc_cls(&mut world.vm, "Engine.InterpGroupDirector", "DirGroup");
    let dir_name = world.vm.space.names.intern("DirGroup");
    set_prop(&mut world.vm, dir_grp, "GroupName", Value::Name(dir_name));
    set_prop(&mut world.vm, dir_grp, "InterpTracks", Value::array(vec![Value::Object(Some(dir_t))]));

    let op = make_matinee_op(
        &mut world.vm,
        actor,
        "G",
        vec![vis_t, tog_t, fp_t, vp_t, cp_t, q_move, fmp_t, vmp_t, ak_t, anim_t],
        1.0,
        &["Completed", "Reversed"],
    );
    // Append the director group to op's InterpData.InterpGroups.
    let Value::Array(links) = read(&world.vm.space, op, "VariableLinks").unwrap() else { panic!() };
    let Value::Array(vars) = field(&world.vm.space, &links[0], "LinkedVariables").unwrap() else { panic!() };
    let Value::Object(Some(data)) = vars[0] else { panic!() };
    let Value::Array(grps) = read(&world.vm.space, data, "InterpGroups").unwrap() else { panic!() };
    let mut grps = (*grps).clone();
    grps.push(Value::Object(Some(dir_grp)));
    set_prop(&mut world.vm, data, "InterpGroups", Value::array(grps));

    let mut rt = MatineeRuntime::default();
    rt.register_op(op, Start::AtLoad(vec!["Engine.SeqEvent_LevelLoaded".into()]), 0);
    rt.activate(&mut world.vm, op, Input::Play).unwrap();
    assert_eq!(rt.op_state(op).unwrap().presentation_tracks.len(), 4);

    // Tick to t = 0.5: Hide fired, Toggle On fired, CompFloat = 6.0, OffsetVec = (5, 10, 15), TintColor = (255, 186, 0, 255),
    // quaternion slerp yaw ~0, Director cut to `actor`.
    rt.tick(&mut world.vm, 0.5).unwrap();
    assert_eq!(read(&world.vm.space, actor, "bHidden"), Some(Value::Bool(true)));
    assert_eq!(read(&world.vm.space, actor, "bNetDirty"), Some(Value::Bool(true)));
    assert_eq!(*toggles.borrow(), vec![true]);
    assert_eq!(read(&world.vm.space, comp, "CompFloat"), Some(Value::Float(6.0)));
    assert_eq!(vector_of(&world.vm.space, &read(&world.vm.space, actor, "OffsetVec").unwrap()), Some([5.0, 10.0, 15.0]));
    let tint = read(&world.vm.space, actor, "TintColor").unwrap();
    let ch = |name: &str| match field(&world.vm.space, &tint, name) {
        Some(Value::Byte(b)) => *b,
        other => panic!("{name}: {other:?}"),
    };
    assert_eq!((ch("R"), ch("G"), ch("B"), ch("A")), (255, 186, 0, 255));
    assert!(transform(&world.vm.space, actor).unwrap().1.yaw.abs() <= 2);
    assert_eq!(*director_notifies.borrow(), vec![true]);
    assert_eq!(*view_targets.borrow(), vec![actor]);

    // Tick past end (t = 1.0) and one more tick to trigger Deactivated -> Show + Toggle Off + Director restore!
    rt.tick(&mut world.vm, 0.6).unwrap();
    assert_eq!(read(&world.vm.space, actor, "bHidden"), Some(Value::Bool(false)));
    assert_eq!(*toggles.borrow(), vec![true, false]);
    rt.tick(&mut world.vm, 0.1).unwrap();
    assert_eq!(*director_notifies.borrow(), vec![true, false]);
    assert_eq!(*view_targets.borrow(), vec![actor, actor, pc]);

    // 7. AnimControl with bEnableRootMotion == true refuses write-free with LayerAbsent.
    let anim_rm = alloc_cls(&mut world.vm, "Engine.InterpTrackAnimControl", "AnimRM_0");
    set_prop(&mut world.vm, anim_rm, "bEnableRootMotion", Value::Bool(true));
    let op_rm = make_matinee_op(&mut world.vm, actor, "G", vec![anim_rm], 1.0, &["Completed", "Reversed"]);
    let mut rt_rm = MatineeRuntime::default();
    rt_rm.register_op(op_rm, Start::StartupUnknown { touch: false }, 0);
    let err_rm = rt_rm.activate(&mut world.vm, op_rm, Input::Play).unwrap_err();
    assert!(matches!(err_rm, VmError::NotYet(ref n) if matches!(n.missing, Missing::LayerAbsent(_))), "{err_rm:?}");
    let _ = wi;
}

/// Review r1 finding 2: `load_input_of` and `MatineeRuntime::from_graph` only pick `InputLinkIdx` from edges whose
/// source is a level-load event or reachable from one, so an unrelated earlier `Touch -> Stop` link cannot hijack
/// `AtLoad` activation.
#[test]
fn unrelated_input_link_cannot_hijack_at_load_input_index() {
    use matinee::{MatineeRuntime, read_graph};

    let dir = std::env::temp_dir().join(format!(
        "ow-host-r1-inp-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let eng = engine_tick1();

    let mut p = PackageBuilder::new_empty();
    p.names(["None"]);
    let engine = p.add_import("Core", "Package", 0, "Engine");
    let cls = |p: &mut PackageBuilder, name: &str| p.add_import("Core", "Class", engine, name);
    let (touch_c, loaded_c, action_c, interp_c) = (
        cls(&mut p, "SeqEvent_Touch"),
        cls(&mut p, "SeqEvent_LevelLoaded"),
        cls(&mut p, "SequenceAction"),
        cls(&mut p, "SeqAct_Interp"),
    );
    let output_link_idx = |p: &mut PackageBuilder, desc: &str, targets: &[(i32, i32)]| -> Vec<u8> {
        let mut links = Vec::new();
        for &(t, idx) in targets {
            links.extend(p.object_tag("LinkedOp", t));
            links.extend(p.int_tag("InputLinkIdx", idx));
            links.extend_from_slice(&p.none());
        }
        let mut element = p.array_tag("Links", i32::try_from(targets.len()).unwrap(), &links);
        element.extend(p.str_tag("LinkDesc", desc));
        element.extend_from_slice(&p.none());
        p.array_tag("OutputLinks", 1, &element)
    };
    let add = |p: &mut PackageBuilder, class: i32, name: &str, tags: Vec<Vec<u8>>| {
        let mut body = vec![0u8; 4];
        for t in tags {
            body.extend_from_slice(&t);
        }
        body.extend_from_slice(&p.none());
        p.add_export_with(Export::new(class, name, body))
    };
    // Export 1: Touch_0 (earlier in graph.ops) links to Interp_0 (4) with InputLinkIdx=2 (Stop) and Interp_1 (5) with 2.
    let touch_out = output_link_idx(&mut p, "Touched", &[(4, 2), (5, 2)]);
    assert_eq!(add(&mut p, touch_c, "Touch_0", vec![touch_out]), 1);
    // Export 2: LevelLoaded_0 links directly to Interp_0 (4) with InputLinkIdx=0 (Play) and to Relay (3).
    let load_out = output_link_idx(&mut p, "Out", &[(4, 0), (3, 0)]);
    assert_eq!(add(&mut p, loaded_c, "LevelLoaded_0", vec![load_out]), 2);
    // Export 3: Relay action links to Interp_1 (5) with InputLinkIdx=1 (Reverse).
    let relay_out = output_link_idx(&mut p, "Out", &[(5, 1)]);
    assert_eq!(add(&mut p, action_c, "Relay_0", vec![relay_out]), 3);
    assert_eq!(add(&mut p, interp_c, "Interp_0", Vec::new()), 4);
    assert_eq!(add(&mut p, interp_c, "Interp_1", Vec::new()), 5);
    let map_bytes = p.build();

    let files: [(&str, &[u8]); 2] = [("Engine.upk", &eng), ("InpTest_P.upk", &map_bytes)];
    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let pkg = vm.defs.code_mut().1.load(&PackageName::parse("InpTest_P").unwrap()).unwrap();
    let graph = read_graph(&mut vm, &[pkg].into_iter().collect()).unwrap();
    let interp_0 = vm.defs.resolve_ref(&mut vm.space, pkg, 4).unwrap().unwrap();
    let interp_1 = vm.defs.resolve_ref(&mut vm.space, pkg, 5).unwrap().unwrap();
    let _ = std::fs::remove_dir_all(&dir);

    assert!(graph.incomplete.is_empty(), "{:?}", graph.incomplete);
    assert_eq!(matinee::load_input_of(&graph, interp_0), 0, "LevelLoaded->Play must not be hijacked by Touch->Stop");
    assert_eq!(matinee::load_input_of(&graph, interp_1), 1, "LevelLoaded->Relay->Reverse must not be hijacked by Touch->Stop");
    let rt = MatineeRuntime::from_graph(&graph);
    assert_eq!(rt.op_state(interp_0).unwrap().load_input_idx, 0);
    assert_eq!(rt.op_state(interp_1).unwrap().load_input_idx, 1);
}

/// Review r1 finding 3: looping `step_interp` with a tiny `InterpLength` (`1e-10`) where `dt / length >> 2^24` must
/// terminate immediately with a finite wrapped position in `[0.0, length]` in both forward and reverse directions.
#[test]
fn looping_matinee_with_tiny_length_wraps_without_hanging() {
    use matinee::{Input, MatineeRuntime, Start};

    let (mut world, _, pawn) = tick1_world(ParityMode::Off, "PHYS_Interpolating", false, 0);
    set_pose(&mut world.vm, pawn, [0.0; 3], Rotator::default());
    let tiny = 1.0e-10f32;
    let move_t = make_move_track(
        &mut world.vm,
        &[(0.0, [0.0; 3]), (tiny, [10.0, 0.0, 0.0])],
        &[(0.0, [0.0; 3])],
        0,
        0,
        false,
    );
    let op = make_matinee_op(&mut world.vm, pawn, "Tiny", vec![move_t], tiny, &["Completed", "Reversed"]);
    set_prop(&mut world.vm, op, "bLooping", Value::Bool(true));

    let mut rt = MatineeRuntime::default();
    rt.register_op(op, Start::Outside(vec!["Engine.SeqEvent_Mission".into()]), 0);
    let rt = Rc::new(RefCell::new(rt));
    let mut bindings = MatineeBindings::default();
    bindings.ops = 1;
    bindings.bound.insert(pawn);
    bindings.by_actor.entry(pawn).or_default().insert(op);
    install_physics_with_matinee(&mut world, bindings, Rc::clone(&rt)).unwrap();

    // Forward wrap with ratio 1.0 / 1e-10 = 1e10 >> 2^24.
    rt.borrow_mut().activate(&mut world.vm, op, Input::Play).unwrap();
    world.tick(1.0).unwrap();
    let pos_fwd = rt.borrow().op_state(op).unwrap().position;
    assert!(pos_fwd.is_finite() && (0.0..=tiny).contains(&pos_fwd), "pos_fwd={pos_fwd}");

    // Reverse wrap with ratio -1.0 / 1e-10.
    rt.borrow_mut().activate(&mut world.vm, op, Input::Reverse).unwrap();
    world.tick(1.0).unwrap();
    let pos_rev = rt.borrow().op_state(op).unwrap().position;
    assert!(pos_rev.is_finite() && (0.0..=tiny).contains(&pos_rev), "pos_rev={pos_rev}");
}

/// Sanctuary on the installed game (`OW_BL2_ROOT`): the map loads into a world on the world thread and is ticked for
/// a second of play steps. Writes `local/p2/h-world/installed.txt`.
#[test]
#[ignore = "reads the installed game (OW_BL2_ROOT); writes local/p2/h-world/"]
fn sanctuary_world_ticks_on_the_installed_game() {
    let root = std::env::var_os("OW_BL2_ROOT").expect("set OW_BL2_ROOT to the install folder");
    let cooked = std::path::Path::new(&root).join("WillowGame/CookedPCConsole");
    let (mut link, summary) =
        WorldLink::spawn(Box::new(move || build_installed(cooked, "Sanctuary_P".into(), ParityMode::Off))).unwrap();
    let mut text = summary.text();
    let mut frame = WorldFrame::default();
    for _ in 0..60 {
        frame = link.tick(1.0 / 60.0);
    }
    text.push_str(&format!(
        "after 60 requests: {} ticks, TimeSeconds {:?}, DeltaSeconds {:?}, halted {:?}\n",
        frame.ticks, frame.time_seconds, frame.delta_seconds, frame.halted
    ));
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../local/p2/h-world");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("installed.txt"), &text).unwrap();
    print!("{text}");
}

/// The physics-mode census of the installed Sanctuary world (lane H-PHYSICS-MODES): for every placed actor whose
/// `Physics` is not `PHYS_None`, its mode by name, class, whether it has a `Base`, and for `PHYS_Interpolating` whether
/// a loaded Matinee op (`SeqAct_Interp`) binds it through an object-variable link; for `PHYS_Rotating`, its
/// `RotationRate` and `bRotateToDesired`. Counts only; writes `local/p2/h-physics-modes/census.txt`.
#[test]
#[ignore = "reads the installed game (OW_BL2_ROOT); writes local/p2/h-physics-modes/"]
fn sanctuary_physics_census() {
    let root = std::env::var_os("OW_BL2_ROOT").expect("set OW_BL2_ROOT to the install folder");
    let cooked = std::path::Path::new(&root).join("WillowGame/CookedPCConsole");
    let text = ow_vm::interp::on_vm_stack(move || {
        let (mut world, summary) = build_installed(cooked, "Sanctuary_P".into(), ParityMode::Off).unwrap();
        let list = world.actors().borrow().list().to_vec();
        let packages = level_packages(&mut world.vm, &summary).unwrap();
        let bindings = scan_matinee(&mut world.vm, &packages).unwrap();
        let bound = bindings.bound.clone();
        let space = &world.vm.space;
        let mut census: std::collections::BTreeMap<String, usize> = Default::default();
        let mut modes: std::collections::BTreeMap<String, usize> = Default::default();
        // What the tick meets per physics actor, in list order: the world's Base NotYet before physics, else the
        // host's rule. The first entry is where tick 1 stops.
        let mut outcomes: std::collections::BTreeMap<String, usize> = Default::default();
        let mut first_stop: Option<String> = None;
        for &o in &list {
            let mode = physics_name(space, o);
            *modes.entry(mode.clone()).or_default() += 1;
            if mode == "PHYS_None" {
                continue;
            }
            let class = ow_attr::eval::class_path(space, o);
            let base = matches!(read(space, o, "Base"), Some(Value::Object(Some(_))));
            let mut extra = String::new();
            if mode == "PHYS_Interpolating" {
                extra = format!(" matinee-bound {}", bound.contains(&o));
            }
            if mode == "PHYS_Rotating" {
                let rate = read(space, o, "RotationRate").map(|v| {
                    ["Pitch", "Yaw", "Roll"].map(|a| match field(space, &v, a) {
                        Some(Value::Int(n)) => *n,
                        _ => i32::MIN,
                    })
                });
                extra = format!(" RotationRate {rate:?} bRotateToDesired {:?}", read(space, o, "bRotateToDesired"));
            }
            *census.entry(format!("{mode} {class} base {base}{extra}")).or_default() += 1;
            let driver = Driver::of(&bindings, o);
            let outcome = if base {
                "the world's Base NotYet".to_string()
            } else {
                match physics_rule(&mode, &class, &driver, ParityMode::Off) {
                    Ok(()) => "passes (no-op)".to_string(),
                    Err(n) => format!("NotYet: {}", n.what),
                }
            };
            if first_stop.is_none() && outcome != "passes (no-op)" {
                first_stop = Some(format!("{class}: {outcome}"));
            }
            *outcomes.entry(outcome).or_default() += 1;
        }
        let mut out = format!(
            "actors {}; {} matinee ops bind {} actors; {} empty object variables; other linked variables {:?}; \
             unreadable variables {}, unreadable ops {}, unresolved export classes {:?}; complete {}\n",
            list.len(),
            bindings.ops,
            bound.len(),
            bindings.empty,
            bindings.unresolved,
            bindings.unreadable,
            bindings.unreadable_ops,
            bindings.unresolved_classes,
            bindings.complete()
        );
        out.push_str(&format!("first stop in list order: {first_stop:?}
"));
        for (k, n) in &outcomes {
            out.push_str(&format!("outcome x{n}: {k}
"));
        }
        for (m, n) in &modes {
            out.push_str(&format!("mode {m}: {n}\n"));
        }
        for (k, n) in &census {
            out.push_str(&format!("{n:5} {k}\n"));
        }
        out
    })
    .unwrap();
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../local/p2/h-physics-modes");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("census.txt"), &text).unwrap();
    print!("{text}");
}

/// H-MATINEE's census of Sanctuary's Matinee ops: how each can start, the op's flags, its tracks by class, and the
/// physics of the actors it binds. Counts only; writes `local/p2/h-matinee/census.txt`.
#[test]
#[ignore = "reads the installed game (OW_BL2_ROOT); writes local/p2/h-matinee/"]
fn sanctuary_matinee_census() {
    use matinee::{Start, read_graph, start_of};
    let root = std::env::var_os("OW_BL2_ROOT").expect("set OW_BL2_ROOT to the install folder");
    let cooked = std::path::Path::new(&root).join("WillowGame/CookedPCConsole");
    let text = ow_vm::interp::on_vm_stack(move || {
        let (mut world, summary) = build_installed(cooked, "Sanctuary_P".into(), ParityMode::Off).unwrap();
        let packages = level_packages(&mut world.vm, &summary).unwrap();
        let graph = read_graph(&mut world.vm, &packages).unwrap();
        let mut out = format!("graph incomplete: {:?}\n", graph.incomplete);
        out.push_str(&format!(
            "ops {}, matinee {}, load events {}\n",
            graph.ops.len(),
            graph.matinee.len(),
            graph.load_events.len()
        ));
        let mut classes: std::collections::BTreeMap<String, usize> = Default::default();
        for c in graph.ops.values() {
            *classes.entry(c.clone()).or_default() += 1;
        }
        for (c, n) in &classes {
            if c.contains("Event") {
                out.push_str(&format!("event class {c}: {n}\n"));
            }
        }
        // The op class's boolean flags by name.
        if let Some(&op) = graph.matinee.first() {
            let class = world.vm.space.heap.get(op).unwrap().class;
            let mut flags = Vec::new();
            for name in ["bLooping", "bRewindOnPlay", "bForceStartPos", "bIsPlaying", "bClientSideOnly", "bAutoPlay", "bPlayOnLoad"] {
                flags.push(format!("{name}={}", world.vm.space.prop(class, name).is_some()));
            }
            out.push_str(&format!("op class props: {}\n", flags.join(" ")));
        }
        let mut starts: std::collections::BTreeMap<String, usize> = Default::default();
        let mut tracks: std::collections::BTreeMap<String, usize> = Default::default();
        for &op in &graph.matinee.clone() {
            let start = start_of(&graph, op);
            let key = match &start {
                Start::StartupUnknown { touch } => format!("startup unknown, not at load through the graph (touch {touch})"),
                Start::Incomplete(why) => format!("incomplete: {why}"),
                Start::AtLoad(e) => format!("at load via {e:?}"),
                Start::Outside(e) => format!("from outside the graph via {e:?}"),
            };
            let playing = read(&world.vm.space, op, "bIsPlaying");
            let looping = read(&world.vm.space, op, "bLooping");
            *starts.entry(format!("{key}; bIsPlaying {playing:?} bLooping {looping:?}")).or_default() += 1;
            if matches!(start, Start::StartupUnknown { .. }) {
                let up = matinee::upstream(&graph, op);
                let mut roots: Vec<String> = up
                    .iter()
                    .filter(|o| graph.sources.get(o).is_none_or(|s| s.is_empty()))
                    .map(|o| graph.ops[o].clone())
                    .collect();
                roots.sort();
                roots.dedup();
                *starts.entry(format!("  roots of a startup-unknown op: {roots:?}")).or_default() += 1;
            }
            let kind = match &start {
                Start::StartupUnknown { .. } => "startup-unknown",
                Start::Incomplete(_) => "incomplete",
                Start::AtLoad(_) => "load-started",
                Start::Outside(_) => "outside-started",
            };
            {
                // Its InterpData: a linked variable of class InterpData; its groups' tracks.
                let Some(Value::Array(links)) = read(&world.vm.space, op, "VariableLinks") else { continue };
                let mut vars = Vec::new();
                for l in links.iter() {
                    if let Some(Value::Array(v)) = field(&world.vm.space, l, "LinkedVariables") {
                        vars.extend(v.iter().filter_map(|x| if let Value::Object(Some(r)) = x { Some(*r) } else { None }));
                    }
                }
                let mut op_tracks: Vec<String> = Vec::new();
                for var in vars {
                    world.vm.defs.ensure_loaded(&mut world.vm.space, var).unwrap();
                    if !ow_attr::eval::class_path(&world.vm.space, var).ends_with("InterpData") {
                        continue;
                    }
                    let length = match read(&world.vm.space, var, "InterpLength") {
                        Some(Value::Float(f)) => f,
                        _ => f32::NAN,
                    };
                    let Some(Value::Array(groups)) = read(&world.vm.space, var, "InterpGroups") else { continue };
                    for g in groups.iter() {
                        let Value::Object(Some(g)) = g else { continue };
                        world.vm.defs.ensure_loaded(&mut world.vm.space, *g).unwrap();
                        let Some(Value::Array(ts)) = read(&world.vm.space, *g, "InterpTracks") else { continue };
                        for t in ts.iter() {
                            let Value::Object(Some(t)) = t else { continue };
                            world.vm.defs.ensure_loaded(&mut world.vm.space, *t).unwrap();
                            let class = ow_attr::eval::class_path(&world.vm.space, *t);
                            *tracks.entry(format!("{kind} {class}")).or_default() += 1;
                            op_tracks.push(class.rsplit('.').next().unwrap_or("").to_string());
                            if class.ends_with(".InterpTrackMove") {
                                // The reader, and the oracle that the keys end within the op's InterpLength.
                                let outcome = match matinee::track::read_move(&world.vm.space, *t) {
                                    Ok(m) => format!(
                                        "read: {:?} {:?}, keys {} + {}, ends within InterpLength {}",
                                        m.frame,
                                        m.rot_mode,
                                        m.position.keys.len(),
                                        m.euler.keys.len(),
                                        m.length() <= length + 1.0e-4
                                    ),
                                    Err(n) => format!("NotYet: {}", n.what),
                                };
                                *tracks.entry(format!("{kind} move track {outcome}")).or_default() += 1;
                            }
                        }
                    }
                }
                op_tracks.sort();
                op_tracks.dedup();
                if kind == "load-started" {
                    *starts.entry(format!("  tracks of a load-started op: {op_tracks:?}")).or_default() += 1;
                }
            }
        }
        for (k, n) in &starts {
            out.push_str(&format!("start x{n}: {k}\n"));
        }
        for (k, n) in &tracks {
            out.push_str(&format!("track {k}: {n}\n"));
        }
        out
    })
    .unwrap();
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../local/p2/h-matinee");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("census.txt"), &text).unwrap();
    print!("{text}");
}

#[test]
fn register_host_off_packs_is_off_only_and_host_spawn_collision_indexes_bounds() {
    use ow_vm::api::FunctionDecl;
    let make_world = |mode: ParityMode| {
        let defs = DefStore::new(ow_package::store::PackageStore::new_empty(), IdentityPolicy::FirstInScanOrder, mode);
        let attrs = AttributeSystem::standard().unwrap();
        let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(attrs), mode);
        let obj = vm.space.classes.define("Core.Object", None, vec![]).unwrap();
        vm.space.classes.define("Engine.Actor", Some(obj), vec![]).unwrap();
        (World::new(vm, play_balance().unwrap(), &[]).unwrap(), obj)
    };

    // Reference mode: register_host_off_packs is a strict no-op (zero bindings, zero services).
    let (mut ref_w, _) = make_world(ParityMode::Reference);
    register_host_off_packs(&mut ref_w.vm).unwrap();
    assert!(!ref_w.vm.is_bound_in("WillowGame", "WillowGFxUIManager.GetPlayingMovie()"));
    assert!(!ref_w.vm.is_bound_in("GearboxFramework", "GFxMovieDefinition.SpawnPlayerMovie(object,interface,object)"));
    assert!(!ref_w.vm.is_bound_in("Engine", "Trigger.TriggerDetachSprites()"));
    assert!(!ref_w.vm.is_bound_in("WillowGame", "WillowPlayerPawn.GetAwesomeLevel()"));
    assert!(!ref_w.vm.is_bound_in("WillowGame", "WillowPlayerController.ReloadDefaultSaveGame()"));
    assert!(!ref_w.vm.is_bound_in("GearboxFramework", "GearboxPlayerController.GenerateNewSessionGuid()"));
    assert!(!ref_w.vm.is_bound_in("WillowGame", "WillowLeviathanService.NewPlaySession(object)"));
    assert!(!ref_w.vm.is_bound_in("WillowGame", "MissionTracker.IsDataValid()"));
    assert!(!ref_w.vm.is_bound_in("WillowGame", "MissionTracker.ValidateData()"));
    assert!(ref_w.vm.service::<Rc<HostSpawnCollision>>().is_none());
    assert!(ref_w.vm.service::<ow_vm::mission_conditions::MissionConditions>().is_none());

    // Off mode: registers host Off bindings + HostSpawnCollision + MissionConditions, and MissionTracker
    // IsDataValid / ValidateData round-trip cleanly.
    let (mut off_w, obj_cls) = make_world(ParityMode::Off);
    register_host_off_packs(&mut off_w.vm).unwrap();
    assert!(off_w.vm.is_bound_in("WillowGame", "WillowGFxUIManager.GetPlayingMovie()"));
    assert!(off_w.vm.is_bound_in("GearboxFramework", "GFxMovieDefinition.SpawnPlayerMovie(object,interface,object)"));
    assert!(off_w.vm.is_bound_in("Engine", "Trigger.TriggerDetachSprites()"));
    assert!(off_w.vm.is_bound_in("WillowGame", "WillowPlayerPawn.GetAwesomeLevel()"));
    assert!(off_w.vm.is_bound_in("WillowGame", "MissionTracker.IsDataValid()"));
    assert!(off_w.vm.is_bound_in("WillowGame", "MissionTracker.ValidateData()"));
    assert!(off_w.vm.service::<Rc<HostSpawnCollision>>().is_some());
    assert!(off_w.vm.service::<ow_vm::mission_conditions::MissionConditions>().is_some());

    let vm = &mut off_w.vm;
    let tracker_cls = vm
        .space
        .classes
        .define(
            "WillowGame.MissionTracker",
            Some(obj_cls),
            vec![ow_object::layout::PropertyDecl::new(
                vm.space.names.intern("bDataValidated"),
                PropKind::Bool,
            )],
        )
        .unwrap();
    let f_valid_id = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse("WillowGame.MissionTracker.IsDataValid").unwrap(),
                "MissionTracker.IsDataValid()",
            )
            .with_owner(tracker_cls),
        )
        .unwrap();
    let f_val_id = vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse("WillowGame.MissionTracker.ValidateData").unwrap(),
                "MissionTracker.ValidateData()",
            )
            .with_owner(tracker_cls),
        )
        .unwrap();
    let tr = vm.instantiate(tracker_cls, "MT_0").unwrap();
    assert_eq!(vm.call(f_valid_id, Some(tr), vec![]).unwrap().ret, Value::Bool(false));
    vm.call(f_val_id, Some(tr), vec![]).unwrap();
    assert_eq!(vm.call(f_valid_id, Some(tr), vec![]).unwrap().ret, Value::Bool(true));

    // Destroyed receiver safely rejected.
    vm.space.heap.get_mut(tr).unwrap().destroyed = true;
    assert!(matches!(vm.call(f_valid_id, Some(tr), vec![]).unwrap_err(), VmError::Script { .. }));
}

#[test]
fn mover_driven_player_pawn_skips_headless_walking_in_off_only() {
    let (mut world, _, pawn) = tick1_world(ParityMode::Off, "PHYS_Walking", false, 0);
    let pc_cls = world.vm.find_class("Engine.PlayerController").unwrap();
    let pc = world.vm.space.alloc(pc_cls, "PC_0", None, Origin::Runtime).unwrap();
    let pawn_prop = world.vm.space.prop(pc_cls, "Pawn").unwrap();
    world.vm.space.write(pc, PropAddr::scalar(pawn_prop), Value::Object(Some(pawn))).unwrap();
    let ctrl_cls = world.vm.space.heap.get(pawn).unwrap().class;
    let ctrl_prop = world.vm.space.prop(ctrl_cls, "Controller").unwrap();
    world.vm.space.write(pawn, PropAddr::scalar(ctrl_prop), Value::Object(Some(pc))).unwrap();
    world.actors().borrow_mut().add_local_player(pc).unwrap();

    // Without NoLevelBaseSearch, helper returns false.
    assert!(!is_host_mover_driven_player_pawn(&world.vm, pawn));
    // With NoLevelBaseSearch + Base == None, helper returns true and run_physics_step_with_matinee returns Ok(()).
    ow_world::world::set_physics::enable_no_level_base_search(&mut world.vm).unwrap();
    assert!(is_host_mover_driven_player_pawn(&world.vm, pawn));
    let rt = matinee::MatineeRuntime::from_graph(&matinee::KismetGraph::default());
    run_physics_step_with_matinee(&mut world.vm, pawn, 1.0 / 60.0, &MatineeBindings::default(), &rt).unwrap();
}

/// Installed-game verification of Sanctuary `GameplayWorld::new` + live Maya (`Health`, `Shield`, `XP`, `Level`, pawns).
#[test]
#[ignore = "reads the installed game (OW_BL2_ROOT)"]
fn sanctuary_gameplay_world_brings_up_live_maya() {
    use crate::play::world_sync::{GameplayStep, GameplayWorld};
    let root = std::env::var_os("OW_BL2_ROOT").expect("set OW_BL2_ROOT to the install folder");
    let cooked = std::path::Path::new(&root).join("WillowGame/CookedPCConsole");
    ow_vm::interp::on_vm_stack(move || {
        let (world, summary) = build_installed(cooked, "Sanctuary_P".into(), ParityMode::Off).unwrap();
        let player = summary.player.as_ref().expect("Sanctuary must bring up local player");
        assert_eq!(player.controller_class, "WillowGame.WillowPlayerController");
        let pawn = player.pawn.as_ref().expect("Sanctuary must spawn and possess Maya pawn");
        assert_eq!(pawn.class, "WillowGame.WillowPlayerPawn");

        // Read Maya's live HealthPool, ShieldPool, and PRI ExpLevel directly from the VM.
        let ctrl = world.actors().borrow().local_players()[0];
        let pawn_ref = read_scalar_object(&world.vm.space, ctrl, "Pawn")
            .expect("WillowPlayerController must possess Maya pawn");
        let pri = read_scalar_object(&world.vm.space, ctrl, "PlayerReplicationInfo")
            .expect("WillowPlayerController must have a live PlayerReplicationInfo");
        let exp_level = read(&world.vm.space, pri, "ExpLevel");
        let read_pool = |space: &ObjectSpace, pool_field: &str| -> Option<(f32, f32)> {
            let val = read(space, pawn_ref, pool_field)?;
            let r = ow_world::pools::read_ref(space, &val).ok()?;
            let (_, Some(pool)) = ow_world::pools::resolve(space, r).ok()? else {
                return None;
            };
            let cur = match read(space, pool, "CurrentValue")? {
                Value::Float(f) => f,
                _ => return None,
            };
            let max = match read(space, pool, "MaxValue")? {
                Value::Float(f) => f,
                _ => return None,
            };
            Some((cur, max))
        };
        let health_pool = read_pool(&world.vm.space, "HealthPool");
        let shield_pool = read_pool(&world.vm.space, "ShieldPool");
        let exp_pool = read(&world.vm.space, ctrl, "ResourcePoolManager");

        let gw = GameplayWorld::new(
            world,
            crate::movement::collide::CollisionWorld::new(Vec::new()),
            crate::nav::NavMap::new(Vec::new()),
            crate::weapon::Gun::new(Err(crate::weapon::equipped_weapon())),
            false,
        )
        .expect("GameplayWorld::new on Sanctuary must succeed");
        let pawns = gw.initial_pawn_snapshots();
        println!(
            "Sanctuary GameplayWorld live Maya: health_pool={health_pool:?}, shield_pool={shield_pool:?}, \
             exp_level={exp_level:?}, rpm_present={}, pawns={}",
            matches!(exp_pool, Some(Value::Object(Some(_)))),
            pawns.len()
        );
        assert!(
            health_pool.is_some_and(|(cur, max)| cur > 0.0 && max > 0.0),
            "live Maya HealthPool must be > 0: {health_pool:?}"
        );
        assert!(matches!(exp_level, Some(Value::Int(l)) if l >= 1), "live Maya ExpLevel must be >= 1: {exp_level:?}");
        assert!(pawns.len() >= 12, "expected Maya + 11 Sanctuary NPC pawns, got {}", pawns.len());
    })
    .unwrap();
}

// ------------------------------------------------------------ WE-5: parallel sublevel extraction & package reuse

/// Builds a persistent map streaming multiple named sublevels (with `LevelStreaming_0..N` attached to `WorldInfo_0`).
fn multi_streaming_map(streaming: &[&str], kismet: Kismet) -> Vec<u8> {
    let mut p = PackageBuilder::new_empty();
    p.names(["None"]);
    let engine = p.add_import("Core", "Package", 0, "Engine");
    let class = |p: &mut PackageBuilder, name: &str| p.add_import("Core", "Class", engine, name);
    let (world, level, world_info, actor, pawn, level_streaming) = (
        class(&mut p, "World"),
        class(&mut p, "Level"),
        class(&mut p, "WorldInfo"),
        class(&mut p, "Actor"),
        class(&mut p, "Pawn"),
        class(&mut p, "LevelStreaming"),
    );
    let add = |p: &mut PackageBuilder,
               class: i32,
               name: &str,
               outer: i32,
               prefix: usize,
               tags: Vec<Vec<u8>>,
               tail: Vec<u8>| {
        let mut body = vec![0u8; prefix];
        for t in tags {
            body.extend_from_slice(&t);
        }
        body.extend_from_slice(&p.none());
        body.extend(tail);
        let mut export = Export::new(class, name, body);
        export.outer = outer;
        p.add_export_with(export)
    };
    assert_eq!(add(&mut p, world, "TheWorld", 0, 4, Vec::new(), Vec::new()), 1);
    let mut tail = ints(&[2, 4, 3, 0, 4, 5]);
    tail.extend(ints(&[7]));
    tail.extend_from_slice(b"unreal\0");
    assert_eq!(add(&mut p, level, "PersistentLevel", 1, 4, Vec::new(), tail), 2);
    let role = p.byte_tag("Role", 3);
    let mut wi_tags = vec![role.clone(), p.float_tag("TimeDilation", 1.0)];
    if !streaming.is_empty() {
        let refs: Vec<i32> = (0..streaming.len()).map(|i| 6 + i32::try_from(i).unwrap()).collect();
        wi_tags.push(p.array_tag(
            "StreamingLevels",
            i32::try_from(streaming.len()).unwrap(),
            &ints(&refs),
        ));
    }
    assert_eq!(add(&mut p, world_info, "WorldInfo_0", 2, 26, wi_tags, Vec::new()), 3);
    assert_eq!(add(&mut p, actor, "Actor_0", 2, 26, vec![role.clone()], Vec::new()), 4);
    let pawn_tags = vec![role, p.byte_tag("RemoteRole", 0)];
    assert_eq!(add(&mut p, pawn, "Pawn_0", 2, 26, pawn_tags, Vec::new()), 5);
    for (i, &sub_name) in streaming.iter().enumerate() {
        let tags = vec![p.name_tag("PackageName", sub_name)];
        let expected = 6 + i32::try_from(i).unwrap();
        assert_eq!(
            add(&mut p, level_streaming, &format!("LevelStreaming_{i}"), 3, 4, tags, Vec::new()),
            expected
        );
    }
    if kismet == Kismet::Walk {
        let core = p.add_import("Core", "Package", 0, "Core");
        let package_class = p.add_import("Core", "Class", core, "Package");
        let interp = class(&mut p, "SeqAct_Interp");
        let unknown = class(&mut p, "NoSuchOp");
        add(&mut p, interp, "SeqAct_Interp_0", 0, 4, Vec::new(), Vec::new());
        add(&mut p, unknown, "NoSuchOp_0", 0, 4, Vec::new(), Vec::new());
        add(&mut p, unknown, "NoSuchOp_1", 0, 4, Vec::new(), Vec::new());
        add(&mut p, package_class, "SomeGroup", 0, 4, Vec::new(), Vec::new());
    }
    p.build()
}

/// Writes an invented multi-sublevel cooked tree (`Engine.upk`, `MultiMap_P.upk`, 6 streaming sublevels) plus a
/// missing streaming level reference (`MultiMap_Missing`) to a temp folder.
fn write_multi_sublevel_tree() -> (std::path::PathBuf, Vec<&'static str>) {
    let dir = std::env::temp_dir().join(format!(
        "ow-host-multi-sub-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let existing_subs = vec![
        "MultiMap_Art",
        "MultiMap_Design",
        "MultiMap_Dynamic",
        "MultiMap_Combat",
        "MultiMap_Lights",
        "MultiMap_Audio",
    ];
    let mut streaming_refs = existing_subs.clone();
    streaming_refs.push("MultiMap_Missing");

    std::fs::write(dir.join("Engine.upk"), engine()).unwrap();
    std::fs::write(
        dir.join("MultiMap_P.upk"),
        multi_streaming_map(&streaming_refs, Kismet::Walk),
    )
    .unwrap();
    for (idx, &sub) in existing_subs.iter().enumerate() {
        let kismet = if idx % 2 == 0 { Kismet::Walk } else { Kismet::None };
        std::fs::write(dir.join(format!("{sub}.upk")), map(0, None, None, kismet)).unwrap();
    }
    (dir, existing_subs)
}

#[test]
fn parallel_matinee_bound_across_sublevels_is_bit_identical_to_sequential() {
    let (dir, subs) = write_multi_sublevel_tree();
    let load_one = |dir: &std::path::Path| -> (World, LoadSummary, ow_core::DetSet<PackageId>) {
        let defs = DefStore::open(dir.to_path_buf(), IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
        let vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
        let mut world = World::new(vm, play_balance().unwrap(), &[]).unwrap();
        let report = load_map(&mut world, &PackageName::parse("MultiMap_P").unwrap()).unwrap();
        let actors = world.actors().borrow().list().len();
        let summary = LoadSummary::from_report("MultiMap_P", ParityMode::Off, &report, actors);
        let pkgs = level_packages(&mut world.vm, &summary).unwrap();
        (world, summary, pkgs)
    };

    let (mut world_seq, summary_seq, pkgs_seq) = load_one(&dir);
    let (mut world_par, summary_par, pkgs_par) = load_one(&dir);
    let (mut world_def, _summary_def, pkgs_def) = load_one(&dir);
    let _ = std::fs::remove_dir_all(&dir);

    assert_eq!(summary_seq.levels.len(), 1 + subs.len());
    assert_eq!(summary_seq.missing_levels, vec!["MultiMap_Missing".to_string()]);
    assert_eq!(summary_par.levels, summary_seq.levels);

    let seq = matinee_bound_with_threshold(&mut world_seq.vm, &pkgs_seq, usize::MAX).unwrap();
    let par = matinee_bound_with_threshold(&mut world_par.vm, &pkgs_par, 1).unwrap();
    let def = matinee_bound(&mut world_def.vm, &pkgs_def).unwrap();

    // Persistent map + 3 even sublevels each hold 1 SeqAct_Interp and 2 NoSuchOp exports.
    assert_eq!(seq.ops, 4);
    assert_eq!(seq.unresolved_classes.get("Engine.NoSuchOp"), Some(&8));
    assert_eq!(par.ops, seq.ops);
    assert_eq!(par.empty, seq.empty);
    assert_eq!(par.unreadable, seq.unreadable);
    assert_eq!(par.unreadable_ops, seq.unreadable_ops);
    assert_eq!(par.unresolved, seq.unresolved);
    assert_eq!(par.unresolved_classes, seq.unresolved_classes);
    assert_eq!(par.bound.len(), seq.bound.len());
    assert_eq!(def.ops, seq.ops);
    assert_eq!(def.unresolved_classes, seq.unresolved_classes);
}

#[test]
fn parallel_sublevel_actor_extraction_preserves_exact_deterministic_order() {
    let (dir, subs) = write_multi_sublevel_tree();
    let defs = DefStore::open(dir.clone(), IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let mut world = World::new(vm, play_balance().unwrap(), &[]).unwrap();
    let report = load_map(&mut world, &PackageName::parse("MultiMap_P").unwrap()).unwrap();
    let actors = world.actors().borrow().list().len();
    let summary = LoadSummary::from_report("MultiMap_P", ParityMode::Off, &report, actors);
    let loaded = world.loaded_level_packages(&summary);
    let _ = std::fs::remove_dir_all(&dir);

    let seq = extract_sublevel_actors_with_threshold(&loaded, usize::MAX);
    let expected_levels: Vec<String> = std::iter::once("MultiMap_P".to_string())
        .chain(subs.iter().map(|s| (*s).to_string()))
        .collect();
    assert_eq!(
        seq.iter().map(|l| l.level.clone()).collect::<Vec<_>>(),
        expected_levels
    );
    for (idx, level) in seq.iter().enumerate() {
        assert_eq!(level.error, None, "level {idx}: {:?}", level.error);
        assert_eq!(level.listed, 4);
        assert_eq!(
            level.actors.iter().map(|a| a.path.as_str()).collect::<Vec<_>>(),
            vec![
                format!("{}.TheWorld.PersistentLevel.WorldInfo_0", level.level),
                format!("{}.TheWorld.PersistentLevel.Actor_0", level.level),
                format!("{}.TheWorld.PersistentLevel.Pawn_0", level.level),
            ]
        );
    }

    // Repeated parallel runs with forced multi-threading must match sequential ordering identically.
    for _ in 0..6 {
        let par = extract_sublevel_actors_with_threshold(&loaded, 1);
        assert_eq!(par, seq);
        let def = extract_sublevel_actors(&loaded);
        assert_eq!(def, seq);
    }

    // A partial/malformed sublevel without `TheWorld.PersistentLevel` must return an error entry without panicking.
    let mut partial_store = PackageStore::new_empty();
    let empty_pkg = Package::from_decoded(
        std::path::PathBuf::from("synthetic/Partial_Sub.upk"),
        "Partial_Sub".to_string(),
        PackageBuilder::new_empty().build(),
    )
    .unwrap();
    partial_store.adopt(Arc::new(empty_pkg)).unwrap();
    let partial = LoadedLevelPackages::from_store(&partial_store, &["Partial_Sub", "NotLoaded_Sub"]);
    assert_eq!(partial.len(), 1);
    let extracted = extract_sublevel_actors(&partial);
    assert_eq!(extracted.len(), 1);
    assert!(extracted[0].error.is_some());
    assert!(extracted[0].actors.is_empty());
}

#[test]
fn prewarm_streaming_sublevels_and_world_package_reuse_share_arc_handles() {
    let (dir, subs) = write_multi_sublevel_tree();
    let map_name = PackageName::parse("MultiMap_P").unwrap();

    // Verify parallel and sequential prewarming discover and load the exact same sublevels in exact StreamingLevels order.
    let store_a = PackageStore::open(dir.clone()).unwrap();
    let pre_seq = prewarm_streaming_sublevels_with_threshold(&store_a, &map_name, usize::MAX);
    let pre_par = prewarm_streaming_sublevels_with_threshold(&store_a, &map_name, 1);
    let expected_names: Vec<String> = std::iter::once("MultiMap_P".to_string())
        .chain(subs.iter().map(|s| (*s).to_string()))
        .collect();
    assert_eq!(
        pre_seq.iter().map(|p| p.name.clone()).collect::<Vec<_>>(),
        expected_names
    );
    assert_eq!(
        pre_par.iter().map(|p| p.name.clone()).collect::<Vec<_>>(),
        expected_names
    );
    // Because WA-2's weak cache is live while `pre_seq` holds strong Arcs, `pre_par` shares the exact same allocations!
    for (a, b) in pre_seq.iter().zip(pre_par.iter()) {
        assert!(Arc::ptr_eq(a, b), "expected zero-copy Arc reuse for {}", a.name);
    }

    // Build a World using `build_installed_with_packages` with a pre-opened PackageStore (ParityMode::Reference):
    // verifies zero redundant file opens and exact LoadSummary equivalence with `build_installed`.
    let mut pre_store = PackageStore::open(dir.clone()).unwrap();
    let pre_art_id = pre_store.load(&PackageName::parse("MultiMap_Art").unwrap()).unwrap();
    let pre_art_arc = pre_store.shared(pre_art_id);

    let (world_reused, summary_reused) = build_installed_with_packages(
        dir.clone(),
        pre_store.preview_clone(),
        "MultiMap_P".to_string(),
        ParityMode::Reference,
    )
    .unwrap();
    let (world_fresh, summary_fresh) =
        build_installed(dir.clone(), "MultiMap_P".to_string(), ParityMode::Reference).unwrap();

    assert_eq!(summary_reused.levels, summary_fresh.levels);
    assert_eq!(summary_reused.missing_levels, summary_fresh.missing_levels);
    assert_eq!(summary_reused.actors, summary_fresh.actors);

    // WorldPackageAccess exposes shared Arc<Package> handles (case-insensitive & optional .upk suffix).
    let art_via_trait = world_reused
        .sublevel_package("multimap_art")
        .expect("sublevel_package finds MultiMap_Art case-insensitively");
    let art_via_ext = world_reused
        .sublevel_package("MultiMap_Art.upk")
        .expect("sublevel_package strips .upk extension");
    assert!(Arc::ptr_eq(&pre_art_arc, &art_via_trait));
    assert!(Arc::ptr_eq(&pre_art_arc, &art_via_ext));
    assert!(world_reused.sublevel_package("MultiMap_Missing").is_none());

    let loaded_levels = world_reused.loaded_level_packages(&summary_reused);
    assert_eq!(loaded_levels.len(), 1 + subs.len());
    assert!(Arc::ptr_eq(
        &pre_art_arc,
        &loaded_levels.sublevel_package("MultiMap_Art").unwrap()
    ));

    // Adopting into a fresh downstream PackageStore shares the exact same Arc<Package> handles.
    let mut downstream = PackageStore::open(dir.clone()).unwrap();
    let adopted = loaded_levels.adopt_into(&mut downstream);
    assert_eq!(adopted, 1 + subs.len());
    let downstream_art = downstream
        .loaded_named(&PackageName::parse("MultiMap_Art").unwrap())
        .unwrap()
        .expect("MultiMap_Art must be adopted");
    assert!(Arc::ptr_eq(&pre_art_arc, &downstream.shared(downstream_art)));

    // shared_package_store shares all opened packages with zero disk I/O.
    let shared_store = world_reused.shared_package_store();
    let shared_lights = shared_store
        .loaded_named(&PackageName::parse("MultiMap_Lights").unwrap())
        .unwrap()
        .expect("MultiMap_Lights must be loaded in shared store");
    assert!(Arc::ptr_eq(
        &world_reused.sublevel_package("MultiMap_Lights").unwrap(),
        &shared_store.shared(shared_lights)
    ));

    // WorldLink exposes open_packages / sublevel_package / into_loaded_packages across the thread boundary.
    let dir_for_link = dir.clone();
    let (link, link_summary) = WorldLink::spawn(Box::new(move || {
        build_installed(dir_for_link, "MultiMap_P".to_string(), ParityMode::Reference)
    }))
    .unwrap();
    assert_eq!(link_summary.levels.len(), 1 + subs.len());
    assert_eq!(link.open_packages().len(), 1 + subs.len());
    let link_art = link.sublevel_package("MultiMap_Art").unwrap();
    assert!(Arc::ptr_eq(&pre_art_arc, &link_art));
    let owned_map = link.into_loaded_packages();
    assert_eq!(owned_map.len(), 1 + subs.len());
    assert!(Arc::ptr_eq(&pre_art_arc, owned_map.get("multimap_art").unwrap()));

    let all_from_world = world_fresh.into_loaded_packages();
    assert!(all_from_world.contains_key("multimap_p"));
    assert!(all_from_world.contains_key("multimap_audio"));
    drop(pre_seq);
    drop(pre_par);
    let _ = std::fs::remove_dir_all(&dir);
}
