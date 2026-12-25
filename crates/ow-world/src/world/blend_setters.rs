//! Owner: lanes IMPL-LINK1-TAIL-SETTERS and IMPL-BLEND-SETTERS-AND-SKELMESH-GAPS. `AnimNode.FindAllAnimNodes`,
//! `AnimNodeBlend.SetBlendTarget` and `AnimNodeBlendList.SetActiveChild` in `ParityMode::Off`. AI-assisted
//! (Claude Code, Antigravity).
//!
//! **Clean room.** Implemented from `docs/verification/NATIVE_LINK1_TAIL_SETTERS.md` sections 2.A to 2.C and
//! `docs/verification/NATIVE_BLEND_SETTERS_AND_SKELMESH_GAPS.md` sections 1 to 3 alone; neither lane read the
//! executable. **Every rule is UNVERIFIED in the running game.** Reference keeps the stub policy.
//!
//! Every preflight is write-free and load-free (no load, no class-code load, nothing interned); class checks walk
//! loaded layouts (`classes.by_path` / `get_layout`).
//!
//! **`FindAllAnimNodes(out Nodes, NodeName)`** (2.A + gaps section 1):
//! - Fast path: with the receiver's `SkelComponent` set and resident, its `AnimTickArray` non-empty and its
//!   `Animations` the receiver, scan `AnimTickArray` in order.
//! - Fallback (`NO_TICK_LIST` closed): otherwise (`SkelComponent == None`, empty `AnimTickArray`, or
//!   `Animations != receiver`), perform pre-order depth-first `GetNodes` traversal from the receiver across
//!   `Engine.AnimNodeBlendBase` `Children[*].Anim` with first-visit deduplication (explicit Off choice: per-call
//!   visited set without mutating transient `SearchTag`, keeping no-match calls write-free).
//! - Unloaded `SkelComponent` or candidate/child node stays [`FIND_NOT_LOADED`] (`NotRead`).
//!
//! **`SetBlendTarget(BlendTarget, BlendTime)`** (2.B + gaps section 2):
//! - Binds all six cooked script declarations (`AnimNodeBlend`, `AnimNodeAdditiveBlending`, `AnimNodeBlendPerBone`,
//!   `WillowAnimNodeFeatherBlend`, `WillowAnimNode_AddCameraBone`, `WillowAnimNode_Simple`) and dispatches across all
//!   nine `AnimNodeBlend` classes (base 4, additive/per-bone 4, conditional-additive `WillowAnimNode_Simple`).
//! - Clamps `BlendTarget` to `0..1` and writes `Child2WeightTarget`. Checks `bSkipBlendWhenNotRendered` before
//!   `BlendTime > 0.0` (with `GIsEditor == false` in shipping game): `SkelComponent == None` is `VmError::Script`;
//!   unloaded `SkelComponent` stays [`NOT_RENDERED_COMPONENT`] (`NotRead`). Immediate path (`BlendTime <= 0.0` or
//!   not-rendered skip) snaps weights (storing `0.0` into `BlendTimeToGo` on not-rendered skip, or `BlendTime`
//!   otherwise). Additive/per-bone classes (and `WillowAnimNode_Simple` with `bAdditive`) then set
//!   `Children[0].Weight = 1.0` on both timed and immediate paths.
//!
//! **`SetActiveChild(ChildIndex, BlendTime)`** (2.C + gaps section 3):
//! - Covers all 20 `Engine.AnimNodeBlendList` classes, clamping out-of-range `ChildIndex` to `0`, computing
//!   `eff = (1.0 - w) * BlendTime` when `BlendTime > 0.0` (subject to becoming-relevant and not-rendered skips, where
//!   `SkelComponent == None` does not skip), updating `TargetWeight`, snapping `Children[i].Weight` when `eff == 0.0`,
//!   committing `BlendTimeToGo` and `ActiveChildIndex`, and when `bPlayActiveChild` is true calling
//!   `AnimNodeSequence.ReplayAnim()` on an `Engine.AnimNodeSequence` (or subclass) child.

use std::collections::BTreeSet;
use std::rc::Rc;

use ow_core::NotYet;
use ow_object::ids::{ClassId, FuncId, NameId, ObjRef, PropAddr};
use ow_object::layout::PropKind;
use ow_object::value::{StructValue, Value};
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;

use super::component_setters::{REATTACH_FIELDS, Slots, Want, after_writes, bad, bool_of, declared, fits, object_of, reattach_check, schemas, write};

/// The record of the initial rules.
pub const RECORD: &str = "docs/verification/NATIVE_LINK1_TAIL_SETTERS.md";
/// The record of the closed `NotRead` gaps.
pub const GAPS_RECORD: &str = "docs/verification/NATIVE_BLEND_SETTERS_AND_SKELMESH_GAPS.md";
/// The native keys.
pub const FIND_ALL_ANIM_NODES: &str = "AnimNode.FindAllAnimNodes(array,name)";
pub const SET_BLEND_TARGET: &str = "AnimNodeBlend.SetBlendTarget(float,float)";
pub const ADDITIVE_SET_BLEND_TARGET: &str = "AnimNodeAdditiveBlending.SetBlendTarget(float,float)";
pub const PER_BONE_SET_BLEND_TARGET: &str = "AnimNodeBlendPerBone.SetBlendTarget(float,float)";
/// `WillowAnimNodeFeatherBlend`'s own declaration of the native, which shares `AnimNodeBlend`'s exec (2.B).
pub const FEATHER_SET_BLEND_TARGET: &str = "WillowAnimNodeFeatherBlend.SetBlendTarget(float,float)";
pub const ADD_CAMERA_BONE_SET_BLEND_TARGET: &str = "WillowAnimNode_AddCameraBone.SetBlendTarget(float,float)";
pub const SIMPLE_SET_BLEND_TARGET: &str = "WillowAnimNode_Simple.SetBlendTarget(float,float)";
pub const SET_ACTIVE_CHILD_KEY: &str = "AnimNodeBlendList.SetActiveChild(int,float)";
/// 2.A's component or node not loaded.
pub const FIND_NOT_LOADED: &str = "AnimNode.FindAllAnimNodes: an object the store has not loaded (a load is a write)";
/// 2.B's unidentified flag (retired in `GAPS_RECORD` section 2.2: `GIsEditor == false`).
pub const NOT_RENDERED_FLAG: &str = "AnimNodeBlend.SetBlendTarget: the engine-wide flag of the not-rendered test";
/// 2.B's not-rendered test through an unloaded component (kept as VM loader guard).
pub const NOT_RENDERED_COMPONENT: &str =
    "AnimNodeBlend.SetBlendTarget: the not-rendered test reads through a SkelComponent that is None or not loaded";
/// 2.C defensive fallback for an unknown external subclass outside the 20 cooked `AnimNodeBlendList` classes.
pub const SET_ACTIVE_CHILD: &str = "AnimNodeBlendList.SetActiveChild (its body is not read)";
/// Section 3.3 step 6: camera animation playback layer.
pub const CAMERA_ANIM: &str = "AnimNodeSequence.PlayAnim: non-looping CameraAnim playback";
pub const CAMERA_ANIM_LAYER: &str = "camera animation playback";
/// Section 3.3 step 5: `Owner.OnAnimPlay` on a class whose code is not loaded.
pub const ON_ANIM_PLAY_NOT_LOADED: &str = "AnimNodeSequence.PlayAnim: Owner.OnAnimPlay on a class whose code is not loaded";

const FIND: &str = "AnimNode.FindAllAnimNodes";
const BLEND: &str = "AnimNodeBlend.SetBlendTarget";
const ACTIVE: &str = "AnimNodeBlendList.SetActiveChild";
const BLEND_BASE_CLASS: &str = "Engine.AnimNodeBlendBase";
const SEQUENCE_CLASS: &str = "Engine.AnimNodeSequence";

const BASE_BLEND_CLASSES: [&str; 4] = [
    "Engine.AnimNodeBlend",
    "Engine.AnimNodeCrossfader",
    "Engine.AnimNodePlayCustomAnim",
    "WillowGame.WillowAnimNode_Condition",
];

const ADDITIVE_BLEND_CLASSES: [&str; 4] = [
    "Engine.AnimNodeAdditiveBlending",
    "Engine.AnimNodeBlendPerBone",
    "WillowGame.WillowAnimNodeFeatherBlend",
    "WillowGame.WillowAnimNode_AddCameraBone",
];

const SIMPLE_BLEND_CLASS: &str = "WillowGame.WillowAnimNode_Simple";

const BLEND_LIST_CLASSES: [&str; 20] = [
    "Engine.AnimNodeBlendList",
    "Engine.AnimNodeBlendByBase",
    "Engine.AnimNodeBlendByPhysics",
    "Engine.AnimNodeBlendByPosture",
    "Engine.AnimNodeBlendByProperty",
    "Engine.AnimNodeBlendBySpeed",
    "Engine.AnimNodeRandom",
    "WillowGame.WillowAnimBlendByPosture",
    "WillowGame.WillowAnimNodeBlendByAimState",
    "WillowGame.WillowAnimNodeBlendByRotationSpeed",
    "WillowGame.WillowAnimNodeBlendByStance",
    "WillowGame.WillowAnimNodeBlendInjured",
    "WillowGame.WillowAnimNodeBlendList",
    "WillowGame.WillowAnimNodeBlendSwitch",
    "WillowGame.WillowAnimNodeBlendThirdPersonMenu",
    "WillowGame.WillowAnimNodeBlendTurning",
    "WillowGame.WillowAnimNode_AimState",
    "WillowGame.WillowAnimNode_Falling",
    "WillowGame.WillowAnimNode_MovementTransition",
    "WillowGame.WillowAnimNode_WeaponHold",
];

/// 2.B's refusal for an unknown external class outside the nine cooked `AnimNodeBlend` classes.
pub fn unread_body(class: &str) -> String {
    format!("AnimNodeBlend.SetBlendTarget on a {class} (its body is not read)")
}

/// Whether `o` is resident: neither a handle the store has not loaded (or failed) nor a slotless stand-in.
fn resident(vm: &Vm, o: ObjRef) -> Result<bool, VmError> {
    let x = vm.space.heap.get(o)?;
    let slotless = vm.space.classes.get_layout(x.class).is_some_and(|l| x.slots.len() < l.slot_count() as usize);
    Ok(!(vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || slotless))
}

/// Whether `class` is `base` or a subclass of `base`, walking loaded layouts only (load-free).
fn is_subclass(vm: &Vm, class: ClassId, base_path: &str) -> bool {
    let Some(target) = vm.space.classes.by_path(base_path) else {
        return false;
    };
    let mut cur = Some(class);
    let mut depth = 0;
    while let Some(c) = cur {
        if c == target {
            return true;
        }
        depth += 1;
        if depth > 64 {
            break;
        }
        cur = vm.space.classes.get_layout(c).and_then(|l| l.super_class());
    }
    false
}

fn read_as(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Value, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| bad(what, format!("no {name}")))?;
    let decl = vm
        .space
        .classes
        .decl(p)
        .ok_or_else(|| bad(what, format!("{name} has no declaration")))?;
    if decl.array_dim != 1 {
        return Err(bad(
            what,
            format!("{name} has array_dim {}, expected scalar (1)", decl.array_dim),
        ));
    }
    if vm.defs.is_skipped_or_inherited(&vm.space, o, p) {
        return Err(NotYet::not_read(
            format!("{what}: {}.{name} was skipped during decode", ow_attr::eval::class_path(&vm.space, o)),
            GAPS_RECORD,
        )
        .into());
    }
    Ok(vm.space.read(o, PropAddr::scalar(p))?.clone())
}

fn read(vm: &Vm, o: ObjRef, name: &str) -> Result<Value, VmError> {
    read_as(vm, o, name, FIND)
}

fn int_of(v: &Value, name: &str, what: &str) -> Result<i32, VmError> {
    match v {
        Value::Int(i) => Ok(*i),
        other => Err(bad(what, format!("{name} holds {}, not an int", other.kind_name()))),
    }
}

fn float_of(v: &Value, name: &str, what: &str) -> Result<f32, VmError> {
    match v {
        Value::Float(f) => Ok(*f),
        other => Err(bad(what, format!("{name} holds {}, not a float", other.kind_name()))),
    }
}

/// Validates `Children` as an array of structs with an object `Anim` member and returns each child's `Anim` ref.
fn child_anims(vm: &Vm, node: ObjRef, what: &str) -> Result<Vec<Option<ObjRef>>, VmError> {
    let ty = match declared(vm, node, "Children", what)? {
        PropKind::Array(inner) => match *inner {
            PropKind::Struct(ty) => ty,
            other => return Err(bad(what, format!("Children is declared as an array of {other:?}, not of a struct"))),
        },
        _ => return Err(bad(what, "Children is not declared as an array")),
    };
    let layout = vm.space.classes.struct_layout(ty).ok_or_else(|| bad(what, "the child struct has no layout"))?;
    let (at, decl) = vm
        .space
        .names
        .find("Anim")
        .and_then(|n| layout.field(n))
        .ok_or_else(|| bad(what, "the child struct has no Anim"))?;
    if !matches!(decl.kind, PropKind::Object { .. }) || decl.array_dim != 1 {
        return Err(bad(what, "the child struct's Anim is not an object reference"));
    }
    let children = read_as(vm, node, "Children", what)?;
    let items = children.elements().ok_or_else(|| bad(what, format!("Children holds {}, not an array", children.kind_name())))?;
    let mut out = Vec::with_capacity(items.len());
    for (i, child) in items.iter().enumerate() {
        let Value::Struct(s) = child else {
            return Err(bad(what, format!("Children[{i}] holds {}, not a child struct", child.kind_name())));
        };
        if s.ty != ty {
            return Err(bad(what, format!("Children[{i}] holds a struct of another type")));
        }
        let anim = match s.fields.get(at as usize) {
            Some(Value::Object(o)) | Some(Value::Interface(o)) => *o,
            Some(other) => return Err(bad(what, format!("Children[{i}].Anim holds {}, not an object", other.kind_name()))),
            None => return Err(bad(what, format!("Children[{i}] has no Anim slot"))),
        };
        out.push(anim);
    }
    Ok(out)
}

/// Pre-order depth-first `GetNodes` fallback (gaps section 1) with first-visit deduplication, iterative over a heap
/// stack so arbitrarily deep trees cannot overflow the call stack. Read-only.
fn gather_dfs(vm: &Vm, root: ObjRef, target_name: NameId, visited: &mut BTreeSet<ObjRef>, out: &mut Vec<Value>) -> Result<(), VmError> {
    let mut stack = vec![root];
    while let Some(cur) = stack.pop() {
        if !visited.insert(cur) {
            continue;
        }
        if !resident(vm, cur)? {
            return Err(NotYet::not_read(FIND_NOT_LOADED, RECORD).into());
        }
        if !matches!(declared(vm, cur, "NodeName", FIND)?, PropKind::Name) {
            return Err(bad(FIND, "NodeName is not declared as a name"));
        }
        match read(vm, cur, "NodeName")? {
            Value::Name(x) if x == target_name => out.push(Value::Object(Some(cur))),
            Value::Name(_) => {}
            other => return Err(bad(FIND, format!("NodeName holds {}, not a name", other.kind_name()))),
        }
        let class = vm.space.heap.get(cur)?.class;
        if is_subclass(vm, class, BLEND_BASE_CLASS) {
            for anim in child_anims(vm, cur, FIND)?.into_iter().rev() {
                if let Some(child) = anim {
                    stack.push(child);
                }
            }
        }
    }
    Ok(())
}

/// 2.A + gaps section 1: the matches to append, read-only and load-free.
fn find_plan(c: &NativeCall<'_>, node: ObjRef) -> Result<Vec<Value>, VmError> {
    let vm: &Vm = c.vm;
    if !resident(vm, node)? {
        return Err(NotYet::not_read(FIND_NOT_LOADED, RECORD).into());
    }
    let out_ok = vm
        .function(c.function)
        .and_then(|d| d.params.first())
        .is_some_and(|p| matches!(&p.kind, PropKind::Array(inner) if matches!(**inner, PropKind::Object { .. })));
    if !out_ok {
        return Err(bad(FIND, "Nodes is not declared as an array of object references"));
    }
    let name = match c.arg(1)? {
        Value::Name(n) => *n,
        other => return Err(bad(FIND, format!("NodeName holds {}, not a name", other.kind_name()))),
    };
    schemas(vm, node, &[("SkelComponent", Want::Object)], FIND)?;
    if let Some(component) = object_of(&read(vm, node, "SkelComponent")?, FIND)? {
        if !resident(vm, component)? {
            return Err(NotYet::not_read(FIND_NOT_LOADED, RECORD).into());
        }
        schemas(vm, component, &[("AnimTickArray", Want::Array), ("Animations", Want::Object)], FIND)?;
        let tick = read(vm, component, "AnimTickArray")?;
        let items = tick.elements().unwrap_or(&[]);
        let tree = object_of(&read(vm, component, "Animations")?, FIND)?;
        if !items.is_empty() && tree == Some(node) {
            let mut out = Vec::new();
            for item in items {
                let Some(n) = object_of(item, FIND)? else { continue };
                if !resident(vm, n)? {
                    return Err(NotYet::not_read(FIND_NOT_LOADED, RECORD).into());
                }
                if !matches!(declared(vm, n, "NodeName", FIND)?, PropKind::Name) {
                    return Err(bad(FIND, "NodeName is not declared as a name"));
                }
                match read(vm, n, "NodeName")? {
                    Value::Name(x) if x == name => out.push(Value::Object(Some(n))),
                    Value::Name(_) => {}
                    other => return Err(bad(FIND, format!("NodeName holds {}, not a name", other.kind_name()))),
                }
            }
            return Ok(out);
        }
    }
    // Fallback: pre-order depth-first GetNodes traversal (gaps section 1).
    let mut visited = BTreeSet::new();
    let mut out = Vec::new();
    gather_dfs(vm, node, name, &mut visited, &mut out)?;
    Ok(out)
}

/// `AnimNode.FindAllAnimNodes(out array<AnimNode> Nodes, name NodeName)` (module documentation).
pub fn find_all_anim_nodes(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let node = c.this.ok_or_else(|| bad(FIND, "called without a node"))?;
    let matches = find_plan(c, node)?;
    if !matches.is_empty() {
        // Review of #739, item 3: an out argument holding no array is a data error, not an empty list.
        let current = c.arg(0)?;
        let mut nodes = current
            .elements()
            .map(<[Value]>::to_vec)
            .ok_or_else(|| bad(FIND, format!("Nodes holds {}, not an array", current.kind_name())))?;
        nodes.extend(matches);
        c.set_out(0, Value::array(nodes))?;
    }
    Ok(Value::None)
}

/// A float argument. A NaN or an infinity is refused (review of #739, item 2): **the port's choice**, UNVERIFIED.
fn float_arg(c: &NativeCall<'_>, i: usize, name: &str, what: &str) -> Result<f32, VmError> {
    match c.arg(i)? {
        Value::Float(f) if !f.is_finite() => {
            Err(bad(what, format!("{name} is {f}, not finite (the port refuses it; the game's answer is not read)")))
        }
        Value::Float(f) => Ok(*f),
        other => Err(bad(what, format!("{name} holds {}, not a float", other.kind_name()))),
    }
}

/// `Children` with element `i`'s `Weight` set to `w`.
fn with_weight(vm: &Vm, children: &[Value], i: usize, w: f32, what: &str) -> Result<Vec<Value>, VmError> {
    let mut out = children.to_vec();
    let Some(Value::Struct(s)) = out.get(i) else {
        return Err(bad(what, format!("Children[{i}] is not a struct")));
    };
    let layout = vm.space.classes.struct_layout(s.ty).ok_or_else(|| bad(what, "a child struct with no layout"))?;
    let (at, decl) = vm
        .space
        .names
        .find("Weight")
        .and_then(|n| layout.field(n))
        .ok_or_else(|| bad(what, "a child struct with no Weight"))?;
    if !matches!(decl.kind, PropKind::Float) || decl.array_dim != 1 {
        return Err(bad(what, "a child's Weight is not a float"));
    }
    let mut fields = s.fields.clone();
    fields[at as usize] = Value::Float(w);
    out[i] = Value::Struct(Rc::new(StructValue { ty: s.ty, fields }));
    Ok(out)
}

/// `Children`'s declaration (an array of a struct with a float `Weight`, and optionally an object `Anim`) and every
/// element, on every path and before any write. Else `VmError::Script`.
fn check_children(vm: &Vm, node: ObjRef, children: &[Value], require_anim: bool, what: &str) -> Result<(usize, Option<usize>), VmError> {
    let ty = match declared(vm, node, "Children", what)? {
        PropKind::Array(inner) => match *inner {
            PropKind::Struct(ty) => ty,
            other => return Err(bad(what, format!("Children is declared as an array of {other:?}, not of a struct"))),
        },
        _ => return Err(bad(what, "Children is not declared as an array")),
    };
    let layout = vm.space.classes.struct_layout(ty).ok_or_else(|| bad(what, "the child struct has no layout"))?;
    let (w_at, w_decl) = vm
        .space
        .names
        .find("Weight")
        .and_then(|n| layout.field(n))
        .ok_or_else(|| bad(what, "the child struct has no Weight"))?;
    if !matches!(w_decl.kind, PropKind::Float) || w_decl.array_dim != 1 {
        return Err(bad(what, "the child struct's Weight is not a float"));
    }
    let a_at = if require_anim {
        let (at, a_decl) = vm
            .space
            .names
            .find("Anim")
            .and_then(|n| layout.field(n))
            .ok_or_else(|| bad(what, "the child struct has no Anim"))?;
        if !matches!(a_decl.kind, PropKind::Object { .. }) || a_decl.array_dim != 1 {
            return Err(bad(what, "the child struct's Anim is not an object reference"));
        }
        Some(at as usize)
    } else {
        None
    };
    for (i, child) in children.iter().enumerate() {
        let Value::Struct(s) = child else {
            return Err(bad(what, format!("Children[{i}] holds {}, not a child struct with a float Weight", child.kind_name())));
        };
        if s.ty != ty || !matches!(s.fields.get(w_at as usize), Some(Value::Float(_))) {
            return Err(bad(what, format!("Children[{i}] holds {}, not a child struct with a float Weight", child.kind_name())));
        }
        if let Some(ai) = a_at
            && !matches!(s.fields.get(ai), Some(Value::Object(_)) | Some(Value::Interface(_)))
        {
            return Err(bad(what, format!("Children[{i}].Anim is not an object reference")));
        }
    }
    Ok((w_at as usize, a_at))
}

#[derive(Clone, Copy)]
enum BlendGroup {
    Base,
    Additive,
    Simple,
}

fn blend_group(vm: &Vm, class: ClassId) -> Option<BlendGroup> {
    let path = vm.space.classes.get_layout(class)?.path().as_str();
    if BASE_BLEND_CLASSES.iter().any(|p| p.eq_ignore_ascii_case(path)) {
        Some(BlendGroup::Base)
    } else if ADDITIVE_BLEND_CLASSES.iter().any(|p| p.eq_ignore_ascii_case(path)) {
        Some(BlendGroup::Additive)
    } else if SIMPLE_BLEND_CLASS.eq_ignore_ascii_case(path) {
        Some(BlendGroup::Simple)
    } else {
        None
    }
}

/// 2.B + gaps section 2: the writes, in order, decided before any of them.
fn blend_plan(vm: &Vm, node: ObjRef, target: f32, time: f32) -> Result<Vec<(&'static str, Value)>, VmError> {
    if !resident(vm, node)? {
        return Err(NotYet::not_read(FIND_NOT_LOADED, RECORD).into());
    }
    let class = vm.space.heap.get(node)?.class;
    let path = vm.space.classes.get_layout(class).map(|l| l.path().as_str().to_string()).unwrap_or_default();
    let Some(group) = blend_group(vm, class) else {
        return Err(NotYet::not_read(unread_body(&path), RECORD).into());
    };
    schemas(
        vm,
        node,
        &[
            ("Child2Weight", Want::Float),
            ("Child2WeightTarget", Want::Float),
            ("BlendTimeToGo", Want::Float),
            ("bSkipBlendWhenNotRendered", Want::Bool),
            ("Children", Want::Array),
        ],
        BLEND,
    )?;
    let additive = match group {
        BlendGroup::Base => false,
        BlendGroup::Additive => true,
        BlendGroup::Simple => {
            schemas(vm, node, &[("bAdditive", Want::Bool)], BLEND)?;
            bool_of(&read_as(vm, node, "bAdditive", BLEND)?, "bAdditive", BLEND)?
        }
    };
    let children = read_as(vm, node, "Children", BLEND)?.elements().map(<[Value]>::to_vec).unwrap_or_default();
    check_children(vm, node, &children, false, BLEND)?;
    let t = target.clamp(0.0, 1.0);
    // Check bSkipBlendWhenNotRendered BEFORE BlendTime > 0.0 (gaps section 2.4):
    // even when BlendTime <= 0.0, the native reads SkelComponent.bRecentlyRendered to decide whether a negative
    // BlendTime gets forced to 0.0, and dereferences SkelComponent without a null check.
    let skip_not_rendered = if bool_of(&read_as(vm, node, "bSkipBlendWhenNotRendered", BLEND)?, "bSkipBlendWhenNotRendered", BLEND)? {
        schemas(vm, node, &[("SkelComponent", Want::Object)], BLEND)?;
        let component = match object_of(&read_as(vm, node, "SkelComponent", BLEND)?, BLEND)? {
            None => return Err(bad(BLEND, "bSkipBlendWhenNotRendered requires a non-null SkelComponent")),
            Some(c) if !resident(vm, c)? => return Err(NotYet::not_read(NOT_RENDERED_COMPONENT, RECORD).into()),
            Some(c) => c,
        };
        schemas(vm, component, &[("bRecentlyRendered", Want::Bool)], BLEND)?;
        // GIsEditor is false in the shipping game (gaps section 2.2).
        !bool_of(&read_as(vm, component, "bRecentlyRendered", BLEND)?, "bRecentlyRendered", BLEND)?
    } else {
        false
    };
    let mut writes = vec![("Child2WeightTarget", Value::Float(t))];
    let mut current = children;
    if !skip_not_rendered && time > 0.0 {
        writes.push(("BlendTimeToGo", Value::Float(time)));
    } else {
        if current.len() < 2 {
            return Err(bad(BLEND, format!("the immediate blend needs two children, the node has {}", current.len())));
        }
        let eff_time = if skip_not_rendered { 0.0 } else { time };
        current = with_weight(vm, &current, 0, 1.0 - t, BLEND)?;
        current = with_weight(vm, &current, 1, t, BLEND)?;
        writes.push(("Child2Weight", Value::Float(t)));
        writes.push(("Children", Value::array(current.clone())));
        writes.push(("BlendTimeToGo", Value::Float(eff_time)));
    }
    if additive {
        if current.is_empty() {
            return Err(bad(BLEND, "the additive blend's step needs a child"));
        }
        writes.push(("Children", Value::array(with_weight(vm, &current, 0, 1.0, BLEND)?)));
    }
    for (name, v) in &writes {
        fits(vm, node, name, v, BLEND)?;
    }
    Ok(writes)
}

/// `AnimNodeBlend.SetBlendTarget(float BlendTarget, float BlendTime)` (module documentation).
pub fn set_blend_target(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let node = c.this.ok_or_else(|| bad(BLEND, "called without a node"))?;
    let target = float_arg(c, 0, "BlendTarget", BLEND)?;
    let time = float_arg(c, 1, "BlendTime", BLEND)?;
    let writes = blend_plan(c.vm, node, target, time)?;
    for (i, (name, v)) in writes.into_iter().enumerate() {
        let done = write(c.vm, node, name, v, BLEND);
        if i > 0 {
            done.map_err(after_writes)?;
        } else {
            done?;
        }
    }
    Ok(Value::None)
}

/// Resolves `owner`'s `OnAnimPlay` event read-only without loading class code.
fn resolve_on_anim_play(vm: &Vm, owner: ObjRef) -> Result<Option<FuncId>, VmError> {
    let (class, state) = {
        let o = vm.space.heap.get(owner)?;
        (o.class, o.state)
    };
    let found = if state.is_none_or(|s| s == NameId::NONE) {
        vm.find_loaded_method(class, "OnAnimPlay", None)
    } else {
        ow_vm::states::find_loaded_event(vm, owner, "OnAnimPlay")?
    };
    match found {
        Some(f) => Ok(f),
        None => Err(NotYet::not_read(ON_ANIM_PLAY_NOT_LOADED, GAPS_RECORD).into()),
    }
}

struct ActiveChildPlan {
    writes: Vec<(ObjRef, &'static str, Value)>,
    on_anim_play: Option<(ObjRef, FuncId, ObjRef)>,
}

/// Gaps section 3: full write-free and load-free preflight for `AnimNodeBlendList.SetActiveChild`.
fn active_child_plan(vm: &Vm, node: ObjRef, raw_index: i32, time: f32) -> Result<ActiveChildPlan, VmError> {
    if !time.is_finite() {
        return Err(bad(ACTIVE, format!("BlendTime is not finite ({time})")));
    }
    if !resident(vm, node)? {
        return Err(NotYet::not_read(FIND_NOT_LOADED, GAPS_RECORD).into());
    }
    let class = vm.space.heap.get(node)?.class;
    let path = vm.space.classes.get_layout(class).map(|l| l.path().as_str()).unwrap_or("");
    if !BLEND_LIST_CLASSES.iter().any(|p| p.eq_ignore_ascii_case(path)) {
        return Err(NotYet::not_read(SET_ACTIVE_CHILD, RECORD).into());
    }
    schemas(
        vm,
        node,
        &[
            ("Children", Want::Array),
            ("TargetWeight", Want::Array),
            ("BlendTimeToGo", Want::Float),
            ("ActiveChildIndex", Want::Int),
            ("bPlayActiveChild", Want::Bool),
            ("bForceChildFullWeightWhenBecomingRelevant", Want::Bool),
            ("bSkipBlendWhenNotRendered", Want::Bool),
            ("bJustBecameRelevant", Want::Bool),
            ("SkelComponent", Want::Object),
        ],
        ACTIVE,
    )?;
    let children_val = read_as(vm, node, "Children", ACTIVE)?;
    let mut children = children_val.elements().map(<[Value]>::to_vec).unwrap_or_default();
    let (w_at, a_at) = check_children(vm, node, &children, true, ACTIVE)?;
    let a_at = a_at.ok_or_else(|| bad(ACTIVE, "AnimBlendChild has no Anim field"))?;
    if !matches!(declared(vm, node, "TargetWeight", ACTIVE)?, PropKind::Array(inner) if matches!(*inner, PropKind::Float)) {
        return Err(bad(ACTIVE, "TargetWeight is not declared as an array of floats"));
    }
    let tw_val = read_as(vm, node, "TargetWeight", ACTIVE)?;
    let mut target_weight = tw_val.elements().map(<[Value]>::to_vec).unwrap_or_default();
    for (i, v) in target_weight.iter().enumerate() {
        if !matches!(v, Value::Float(_)) {
            return Err(bad(ACTIVE, format!("TargetWeight[{i}] holds {}, not a float", v.kind_name())));
        }
    }
    let play_active = bool_of(&read_as(vm, node, "bPlayActiveChild", ACTIVE)?, "bPlayActiveChild", ACTIVE)?;
    let n = children.len();
    if n == 0 && (time > 0.0 || play_active) {
        return Err(bad(ACTIVE, "Children is empty"));
    }
    if target_weight.len() < n {
        return Err(bad(ACTIVE, format!("TargetWeight has {} entries, fewer than Children ({n})", target_weight.len())));
    }
    let child_index: usize = if raw_index < 0 || (raw_index as usize) >= n { 0 } else { raw_index as usize };

    let mut eff = time;
    if time > 0.0 {
        let active_raw = int_of(&read_as(vm, node, "ActiveChildIndex", ACTIVE)?, "ActiveChildIndex", ACTIVE)?;
        let clamped_active: usize = if active_raw < 0 { 0 } else { (active_raw as usize).min(n - 1) };
        let becoming_relevant = bool_of(
            &read_as(vm, node, "bForceChildFullWeightWhenBecomingRelevant", ACTIVE)?,
            "bForceChildFullWeightWhenBecomingRelevant",
            ACTIVE,
        )? && bool_of(&read_as(vm, node, "bJustBecameRelevant", ACTIVE)?, "bJustBecameRelevant", ACTIVE)?;
        let not_rendered = if !becoming_relevant
            && bool_of(&read_as(vm, node, "bSkipBlendWhenNotRendered", ACTIVE)?, "bSkipBlendWhenNotRendered", ACTIVE)?
        {
            // Unlike SetBlendTarget, SetActiveChild explicitly checks SkelComponent != None (gaps section 3.2).
            match object_of(&read_as(vm, node, "SkelComponent", ACTIVE)?, ACTIVE)? {
                None => false,
                Some(comp) if !resident(vm, comp)? => {
                    return Err(NotYet::not_read(NOT_RENDERED_COMPONENT, GAPS_RECORD).into());
                }
                Some(comp) => {
                    schemas(vm, comp, &[("bRecentlyRendered", Want::Bool)], ACTIVE)?;
                    !bool_of(&read_as(vm, comp, "bRecentlyRendered", ACTIVE)?, "bRecentlyRendered", ACTIVE)?
                }
            }
        } else {
            false
        };
        if becoming_relevant || not_rendered {
            eff = 0.0;
        } else {
            let child_anim = |idx: usize| -> Option<ObjRef> {
                match children.get(idx).and_then(Value::as_struct).and_then(|s| s.fields.get(a_at)) {
                    Some(Value::Object(o) | Value::Interface(o)) => *o,
                    _ => None,
                }
            };
            let child_weight = |idx: usize| -> f32 {
                match children.get(idx).and_then(Value::as_struct).and_then(|s| s.fields.get(w_at)) {
                    Some(Value::Float(f)) => *f,
                    _ => 0.0,
                }
            };
            let w = if child_anim(clamped_active) == child_anim(child_index) {
                child_weight(clamped_active)
            } else {
                child_weight(child_index)
            };
            if !w.is_finite() {
                return Err(bad(ACTIVE, format!("child Weight is not finite ({w})")));
            }
            eff = (1.0 - w) * time;
            if !eff.is_finite() {
                return Err(bad(ACTIVE, format!("BlendTimeToGo is not finite ({eff})")));
            }
        }
    }

    let mut writes: Vec<(ObjRef, &'static str, Value)> = Vec::new();
    if n > 0 {
        for (i, slot) in target_weight.iter_mut().enumerate().take(n) {
            *slot = Value::Float(if i == child_index { 1.0 } else { 0.0 });
        }
        writes.push((node, "TargetWeight", Value::array(target_weight)));
        if eff == 0.0 {
            for i in 0..n {
                children = with_weight(vm, &children, i, if i == child_index { 1.0 } else { 0.0 }, ACTIVE)?;
            }
            writes.push((node, "Children", Value::array(children.clone())));
        }
    }
    writes.push((node, "BlendTimeToGo", Value::Float(eff)));
    writes.push((node, "ActiveChildIndex", Value::Int(child_index as i32)));

    let mut on_anim_play = None;
    if play_active {
        let child_anim = match children
            .get(child_index)
            .and_then(Value::as_struct)
            .and_then(|s| s.fields.get(a_at))
        {
            Some(Value::Object(o) | Value::Interface(o)) => *o,
            _ => None,
        };
        if let Some(seq) = child_anim {
            let seq_class = vm.space.heap.get(seq)?.class;
            if !vm.space.classes.get_layout(seq_class).is_some_and(|l| l.is_defined()) {
                return Err(NotYet::not_read(
                    format!("{ACTIVE}: child {} has an undefined class layout", ow_attr::eval::class_path(&vm.space, seq)),
                    GAPS_RECORD,
                )
                .into());
            }
            if is_subclass(vm, seq_class, SEQUENCE_CLASS) {
                if !resident(vm, seq)? {
                    return Err(NotYet::not_read(FIND_NOT_LOADED, GAPS_RECORD).into());
                }
                schemas(
                    vm,
                    seq,
                    &[
                        ("Rate", Want::Float),
                        ("bPlaying", Want::Bool),
                        ("bLooping", Want::Bool),
                        ("CurrentTime", Want::Float),
                        ("PreviousTime", Want::Float),
                        ("AnimSeq", Want::Object),
                        ("CachedBoneAtoms", Want::Array),
                        ("CachedCurveKeys", Want::Array),
                        ("bForceRefposeWhenNotPlaying", Want::Bool),
                        ("bCauseActorAnimPlay", Want::Bool),
                        ("CameraAnim", Want::Object),
                        ("SkelComponent", Want::Object),
                    ],
                    ACTIVE,
                )?;
                if !matches!(declared(vm, seq, "CachedNumDesiredBones", ACTIVE)?, PropKind::Byte { .. }) {
                    return Err(bad(ACTIVE, "CachedNumDesiredBones is not declared as a byte"));
                }
                let rate = float_of(&read_as(vm, seq, "Rate", ACTIVE)?, "Rate", ACTIVE)?;
                let looping = bool_of(&read_as(vm, seq, "bLooping", ACTIVE)?, "bLooping", ACTIVE)?;
                let anim_seq = object_of(&read_as(vm, seq, "AnimSeq", ACTIVE)?, ACTIVE)?;
                let force_refpose =
                    bool_of(&read_as(vm, seq, "bForceRefposeWhenNotPlaying", ACTIVE)?, "bForceRefposeWhenNotPlaying", ACTIVE)?;
                let cause_play = bool_of(&read_as(vm, seq, "bCauseActorAnimPlay", ACTIVE)?, "bCauseActorAnimPlay", ACTIVE)?;
                let camera_anim = object_of(&read_as(vm, seq, "CameraAnim", ACTIVE)?, ACTIVE)?;

                let start = if rate < 0.0
                    && let Some(aseq) = anim_seq
                {
                    if !resident(vm, aseq)? {
                        return Err(NotYet::not_read(FIND_NOT_LOADED, GAPS_RECORD).into());
                    }
                    schemas(vm, aseq, &[("SequenceLength", Want::Float)], ACTIVE)?;
                    float_of(&read_as(vm, aseq, "SequenceLength", ACTIVE)?, "SequenceLength", ACTIVE)?
                } else {
                    0.0
                };

                // Steps 1-3 of PlayAnim(bLooping, Rate, 0.0).
                writes.push((seq, "CurrentTime", Value::Float(start)));
                writes.push((seq, "PreviousTime", Value::Float(start)));
                writes.push((seq, "bPlaying", Value::Bool(true)));
                writes.push((seq, "bLooping", Value::Bool(looping)));
                writes.push((seq, "Rate", Value::Float(rate)));
                writes.push((seq, "CachedBoneAtoms", Value::array(Vec::new())));
                writes.push((seq, "CachedCurveKeys", Value::array(Vec::new())));
                writes.push((seq, "CachedNumDesiredBones", Value::Byte(0)));

                // Steps 4-5 require SkelComponent (not null-checked in native); validated before step 6's
                // CameraAnim LayerAbsent refusal so script/schema errors are never masked by an unported layer.
                if force_refpose || cause_play {
                    let sc = match object_of(&read_as(vm, seq, "SkelComponent", ACTIVE)?, ACTIVE)? {
                        None => return Err(bad(ACTIVE, "AnimNodeSequence.ReplayAnim requires a non-null SkelComponent")),
                        Some(sc) if !resident(vm, sc)? => {
                            return Err(NotYet::not_read(FIND_NOT_LOADED, GAPS_RECORD).into());
                        }
                        Some(sc) => sc,
                    };
                    if force_refpose {
                        schemas(vm, sc, &[("bForceRefpose", Want::Int)], ACTIVE)?;
                        if int_of(&read_as(vm, sc, "bForceRefpose", ACTIVE)?, "bForceRefpose", ACTIVE)? != 0 {
                            schemas(vm, sc, &REATTACH_FIELDS, ACTIVE)?;
                            reattach_check(vm, Slots::of(sc), ACTIVE)?;
                            writes.push((sc, "bForceRefpose", Value::Int(0)));
                            writes.push((sc, "bNeedsReattach", Value::Bool(true)));
                        }
                    }
                    if cause_play {
                        schemas(vm, sc, &[("Owner", Want::Object)], ACTIVE)?;
                        if let Some(owner) = object_of(&read_as(vm, sc, "Owner", ACTIVE)?, ACTIVE)? {
                            if !resident(vm, owner)? {
                                return Err(NotYet::not_read(FIND_NOT_LOADED, GAPS_RECORD).into());
                            }
                            if let Some(f) = resolve_on_anim_play(vm, owner)? {
                                vm.check_call(f, vec![Value::Object(Some(seq))])?;
                                on_anim_play = Some((owner, f, seq));
                            }
                        }
                    }
                }

                // Step 6: CameraAnim layer refusal before any write (gaps section 3.3).
                if camera_anim.is_some() && !looping {
                    return Err(NotYet::layer_absent(CAMERA_ANIM, CAMERA_ANIM_LAYER, GAPS_RECORD).into());
                }
            }
        }
    }

    for (obj, name, v) in &writes {
        fits(vm, *obj, name, v, ACTIVE)?;
    }
    Ok(ActiveChildPlan { writes, on_anim_play })
}

/// `AnimNodeBlendList.SetActiveChild(int ChildIndex, float BlendTime)` (module documentation).
pub fn set_active_child(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let node = c.this.ok_or_else(|| bad(ACTIVE, "called without a node"))?;
    let raw_index = match c.arg(0)? {
        Value::Int(i) => *i,
        other => return Err(bad(ACTIVE, format!("ChildIndex holds {}, not an int", other.kind_name()))),
    };
    let time = float_arg(c, 1, "BlendTime", ACTIVE)?;
    let plan = active_child_plan(c.vm, node, raw_index, time)?;
    for (i, (obj, name, v)) in plan.writes.into_iter().enumerate() {
        let done = write(c.vm, obj, name, v, ACTIVE);
        if i > 0 {
            done.map_err(after_writes)?;
        } else {
            done?;
        }
    }
    if let Some((owner, f, seq)) = plan.on_anim_play {
        c.vm.call(f, Some(owner), vec![Value::Object(Some(seq))]).map_err(after_writes)?;
    }
    Ok(Value::None)
}

/// Binds the eight keys (Off only; the caller checks the mode). A key bound first keeps its binding.
pub(crate) fn register(vm: &mut Vm) -> Result<(), VmError> {
    for (key, f) in [
        (FIND_ALL_ANIM_NODES, find_all_anim_nodes as fn(&mut NativeCall<'_>) -> Result<Value, VmError>),
        (SET_BLEND_TARGET, set_blend_target),
        (ADDITIVE_SET_BLEND_TARGET, set_blend_target),
        (PER_BONE_SET_BLEND_TARGET, set_blend_target),
        (FEATHER_SET_BLEND_TARGET, set_blend_target),
        (ADD_CAMERA_BONE_SET_BLEND_TARGET, set_blend_target),
        (SIMPLE_SET_BLEND_TARGET, set_blend_target),
        (SET_ACTIVE_CHILD_KEY, set_active_child),
    ] {
        if !vm.has_native(key) {
            vm.register_native(key, Rc::new(f))?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "blend_setters_tests.rs"]
mod tests;
