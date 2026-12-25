//! Owner: lane IMPL-COPY-ANIM-TREE (decision 2026-11-19-172), extended by lane IMPL-ANIM-TREE-COPY-GAPS
//! (`docs/verification/NATIVE_ANIM_TREE_COPY_GAPS.md`, PR #910 / decision 2026-12-05-37). The animation tree's copy
//! (`CopyAnimTree`, fresh path) and its initialisation on a skeletal mesh component, in `ParityMode::Off`.
//! AI-assisted (Claude Code, Antigravity).
//!
//! **Clean room.** Implemented strictly from `docs/verification/NATIVE_COPY_ANIM_TREE.md`,
//! `docs/verification/NATIVE_ANIM_NODE_LOOKUP.md`, `docs/verification/NATIVE_TREE_INIT_OWNER_EVENT.md`, and
//! `docs/verification/NATIVE_ANIM_TREE_COPY_GAPS.md`; this lane did not read the executable. **Every rule is
//! UNVERIFIED in the running game.** Off only; Reference binds nothing here.
//!
//! **The preflight** ([`plan`]) reads only, writes and loads nothing, and raises every refusal before the first write:
//! 1. an unloaded handle (the template, or any node, control, or morph node the gather reaches) is #543's refusal,
//!    kept unchanged: `NotYet { LayerAbsent }` ([`crate::world::anim_node_lookup::refusal`]);
//! 2. the declared fields the copy and the initialisation use (a missing one is a `VmError::Script` naming it);
//! 3. the link fix-ups across all 59 `Engine.AnimNode` subclasses (54 no-ops, 3 aim-offset classes including
//!    `WillowAnimNodeAimOffset_BoundaryTurret`, 2 `AnimTree` classes) and all 7 `Engine.MorphNodeBase` classes;
//! 4. `ROOT_CHILDREN` (slot 0 remapped, extra slots left as copied), `REBUILD` (`bRebuildAnimTickArray` clearing
//!    `Children[1..].Anim := None` on `Engine.AnimNodeSlot` subclasses), `PARENTS` (`BuildParentNodesArray`), and
//!    `TAG_COLLISION` (pre-tagged nodes skipped as already tagged, matching `build_tick_list`);
//! 5. the component must be a `SkeletalMeshComponent` (`VmError::Script` otherwise);
//! 6. the initialisation runs when `ParentAnimComponent == None` and `bAnimTreeInitialised == false`, planning
//!    `anim_node_init`, `control_arrays`, `InitMorphNodes`, and `PostInitAnimTree` (`Actor`, `Pawn` +
//!    `Pawn.CacheAnimNodes`, `WillowPlayerPawn`, `SVehicle`, `SkeletalMeshActorMAT`, including owners in a state).

use std::rc::Rc;

use ow_core::{DetMap, DetSet, NotYet};
use ow_object::heap::Origin;
use ow_object::ids::{ClassId, NameId, ObjRef, PropAddr};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;

use crate::world::body_composition::{Counters, after_writes, field, set_field};

/// The original analyst note.
pub const RECORD: &str = "docs/verification/NATIVE_COPY_ANIM_TREE.md";
/// The gaps analyst note (PR #910 / decision 2026-12-05-37).
pub const RECORD_GAPS: &str = "docs/verification/NATIVE_ANIM_TREE_COPY_GAPS.md";
const UNIT: &str = "CopyAnimTree";

pub const TREE: &str = "Engine.AnimTree";
pub const NODE: &str = "Engine.AnimNode";
pub const BLEND: &str = "Engine.AnimNodeBlendBase";
pub const SEQUENCE: &str = "Engine.AnimNodeSequence";
pub const SLOT: &str = "Engine.AnimNodeSlot";
pub const SKELETAL: &str = "Engine.SkeletalMeshComponent";
pub const MORPH_BASE: &str = "Engine.MorphNodeBase";
pub const MORPH_POSE: &str = "Engine.MorphNodePose";
pub const MORPH_MULTI_POSE: &str = "Engine.MorphNodeMultiPose";
pub const MORPH_WEIGHT_BASE: &str = "Engine.MorphNodeWeightBase";
pub const SKEL_CONTROL_WHEEL: &str = "Engine.SkelControlWheel";

/// Historical 18-class list kept for reference; all 59 `Engine.AnimNode` subclasses are now covered by section 1.
pub const CHECKED: [&str; 18] = [
    NODE,
    BLEND,
    SEQUENCE,
    SLOT,
    "Engine.AnimNodeAdditiveBlending",
    "Engine.AnimNodeBlendByPhysics",
    "Engine.AnimNodeBlendByPosture",
    "Engine.AnimNodeBlendBySpeed",
    "Engine.AnimNodeBlendDirectional",
    "Engine.AnimNodeBlendPerBone",
    "Engine.AnimNodeScaleRateBySpeed",
    "GearboxFramework.AnimNodeSpecialMoveBlend",
    "WillowGame.WillowAnimNodeBlendInjured",
    "WillowGame.WillowAnimNodeBlendThirdPersonMenu",
    "WillowGame.WillowAnimNodeFeatherBlend",
    "WillowGame.WillowAnimNodeSequenceAdditiveBlend",
    "WillowGame.WillowAnimNode_ClimbLadder",
    "WillowGame.WillowAnimNode_Condition",
];
/// The aim-offset classes, whose fix-up sets `TemplateNode` to the source node and empties `Profiles` when outers
/// differ (`NATIVE_ANIM_NODE_INIT.md` section 1; `NATIVE_ANIM_TREE_COPY_GAPS.md` section 1).
pub const AIM_OFFSET_CLASS: &str = "WillowGame.WillowAnimNodeAimOffset";
pub const AIM_OFFSET_TURRET_CLASS: &str = "WillowGame.WillowAnimNodeAimOffset_BoundaryTurret";
pub const AIM_OFFSET_CLASSES: [&str; 3] = ["Engine.AnimNodeAimOffset", AIM_OFFSET_CLASS, AIM_OFFSET_TURRET_CLASS];

/// Historical refusal texts kept as public constants for reference/tests.
pub const ROOT_CHILDREN: &str = "CopyAnimTree: a root with more than one child";
pub const REBUILD: &str = "the animation tree's rebuild step (the unidentified class whose extra children it drops)";
pub const PARENTS: &str = "the animation tree's parent node array build";
pub const TAG_COLLISION: &str =
    "CopyAnimTree: a template node whose NodeTickTag equals the component's next tick tag (how the game keeps the \
     copies' tags apart was not read)";

/// The owner event's note (lane IMPL-TREE-INIT-OWNER-EVENT; #612).
pub const EVENT_RECORD: &str = "docs/verification/NATIVE_TREE_INIT_OWNER_EVENT.md";
/// The event the initialisation sends to the component's owner, with the component as its argument.
pub const EVENT: &str = "PostInitAnimTree";
pub const ACTOR_EVENT: &str = "Engine.Actor.PostInitAnimTree";
pub const PAWN_EVENT: &str = "Engine.Pawn.PostInitAnimTree";
pub const PLAYER_EVENT: &str = "WillowGame.WillowPlayerPawn.PostInitAnimTree";
pub const MAT_EVENT: &str = "Engine.SkeletalMeshActorMAT.PostInitAnimTree";
pub const SVEHICLE_EVENT: &str = "Engine.SVehicle.PostInitAnimTree";
/// All five `PostInitAnimTree` definitions across the nine cooked code packages (`NATIVE_ANIM_TREE_COPY_GAPS.md` §7.2).
pub const READ_EVENTS: [&str; 5] = [ACTOR_EVENT, PAWN_EVENT, PLAYER_EVENT, MAT_EVENT, SVEHICLE_EVENT];
/// A chain class of the owner whose code is not loaded (finding the event would be a load).
pub const EVENT_NOT_LOADED: &str = "the owner's PostInitAnimTree on a class whose code is not loaded";
/// Historical text kept for reference.
pub const OWN_MESH: &str = "the owner's PostInitAnimTree on its own Mesh: Pawn.CacheAnimNodes (native) is not read";
pub const IN_STATE: &str =
    "the owner's PostInitAnimTree while the owner is in a state (the state chain lookup is not planned read-only)";
/// The native keys checked in Off.
pub const ANIM_NODE_UNBOUND: &str = "SkeletalMeshComponent.FindAnimNode in Off";
pub const SKEL_CONTROL_UNBOUND: &str = "SkeletalMeshComponent.FindSkelControl in Off";
pub const ANIM_NODE_OTHER: &str =
    "SkeletalMeshComponent.FindAnimNode bound to a handler other than the port's read-only lookup";
pub const SKEL_CONTROL_OTHER: &str =
    "SkeletalMeshComponent.FindSkelControl bound to a handler other than the port's read-only lookup";
/// `Engine.Pawn.CacheAnimNodes()` native key and unbound refusal (`NATIVE_ANIM_TREE_COPY_GAPS.md` §7.3).
pub const CACHE_ANIM_NODES: &str = "Pawn.CacheAnimNodes()";
pub const CACHE_ANIM_NODES_UNBOUND: &str = "Pawn.CacheAnimNodes in Off";
/// `Engine.SkeletalMeshComponent.AllAnimNodes` unbound refusal (`NATIVE_ANIM_TREE_COPY_GAPS.md` §7.2).
pub const ALL_ANIM_NODES_UNBOUND: &str = "SkeletalMeshComponent.AllAnimNodes in Off";
/// The three classes `WillowPlayerPawn`'s version casts its finds to.
pub const PER_BONE_CLASS: &str = "Engine.AnimNodeBlendPerBone";
pub const LEFT_HAND_CLASS: &str = "WillowGame.SkelControlLeftHandGripWeapon";
pub const CAST_CLASSES: [&str; 3] = [PER_BONE_CLASS, AIM_OFFSET_CLASS, LEFT_HAND_CLASS];

/// `"the cast class <path> is not defined at set-up"` (rule 7).
pub fn cast_undefined(path: &str) -> String {
    format!("the cast class {path} is not defined at set-up")
}

/// `"an override of PostInitAnimTree that was not read (<path>)"`.
pub fn event_override(path: &str) -> String {
    format!("an override of PostInitAnimTree that was not read ({path})")
}

/// Whose event the preflight plans: the component's own `Owner` (the instance), or the actor the attach attaches the
/// template to (`attach_check`; the template's own `Owner` is not it).
#[derive(Debug, Clone, Copy)]
pub enum EventOwner {
    Component,
    Given(Option<ObjRef>),
}

/// `"CopyAnimTree: the link fix-up of <class>"`.
pub fn fix_up(class: &str) -> String {
    format!("CopyAnimTree: the link fix-up of {class}")
}

thread_local! {
    static ATTACH_CHECK_SKIPPED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
pub(crate) fn skip_attach_check_for_tests(on: bool) {
    ATTACH_CHECK_SKIPPED.with(|c| c.set(on));
}

fn script(message: String) -> VmError {
    VmError::Script { function: UNIT.to_string(), message }
}

pub(crate) fn object_of(v: &Value) -> Option<ObjRef> {
    match v {
        Value::Object(o) | Value::Interface(o) => *o,
        _ => None,
    }
}

pub(crate) fn class_of(vm: &Vm, o: ObjRef) -> Result<ClassId, VmError> {
    Ok(vm.space.heap.get(o)?.class)
}

pub(crate) fn class_path(vm: &Vm, class: ClassId) -> String {
    vm.space.classes.get_layout(class).map_or_else(|| format!("{class:?}"), |l| l.path().as_str().to_string())
}

fn is_a(vm: &Vm, class: ClassId, path: &str) -> bool {
    vm.space.classes.by_path(path).is_some_and(|p| vm.space.classes.is_child_of(class, p))
}

fn has_prop(vm: &Vm, o: ObjRef, name: &str) -> Result<bool, VmError> {
    Ok(vm.space.prop(class_of(vm, o)?, name).is_some())
}

pub(crate) fn read(vm: &Vm, o: ObjRef, name: &str) -> Result<Value, VmError> {
    let class = class_of(vm, o)?;
    let p = vm.space.prop(class, name).ok_or_else(|| script(format!("{} has no {name}", class_path(vm, class))))?;
    if vm.defs.is_skipped_or_inherited(&vm.space, o, p) {
        return Err(
            NotYet::not_read(format!("{UNIT}: {}.{name} was skipped during decode", class_path(vm, class)), RECORD_GAPS)
                .into(),
        );
    }
    Ok(vm.space.read(o, PropAddr::scalar(p))?.clone())
}

pub(crate) fn write(vm: &mut Vm, o: ObjRef, name: &str, v: Value) -> Result<(), VmError> {
    let class = class_of(vm, o)?;
    let p = vm.space.prop(class, name).ok_or_else(|| script(format!("{} has no {name}", class_path(vm, class))))?;
    vm.space.write(o, PropAddr::scalar(p), v)?;
    Ok(())
}

/// Writes a partial or remapped fix-up value into `o.name`, keeping the address/value checks and write count of
/// [`write`] without advancing `Heap`'s whole-property write watermark so inherited skipped-decode taint on untouched
/// fields or remapped defaults is preserved.
pub(crate) fn write_fixup(vm: &mut Vm, o: ObjRef, name: &str, v: Value) -> Result<(), VmError> {
    let class = class_of(vm, o)?;
    let p = vm.space.prop(class, name).ok_or_else(|| script(format!("{} has no {name}", class_path(vm, class))))?;
    let addr = PropAddr::scalar(p);
    vm.space.heap.check_write_in(&vm.space.classes, o, addr, &[], &v)?;
    *vm.space.slot_mut(o, addr)? = v;
    vm.space.heap.note_write();
    Ok(())
}

pub(crate) fn elements(v: &Value, what: &str) -> Result<Vec<Value>, VmError> {
    Ok(v.elements().ok_or_else(|| script(format!("{what} is not an array")))?.to_vec())
}

pub(crate) fn truth(v: &Value) -> bool {
    matches!(v, Value::Bool(true)) || matches!(v, Value::Int(i) if *i != 0) || matches!(v, Value::Byte(b) if *b != 0)
}

fn int(v: &Value) -> i32 {
    match v {
        Value::Int(i) => *i,
        _ => 0,
    }
}

/// #543's refusal for an unloaded (or failed) handle, raised with nothing loaded.
fn unloaded(vm: &Vm, o: ObjRef) -> Result<(), VmError> {
    if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) {
        return Err(crate::world::anim_node_lookup::refusal());
    }
    Ok(())
}

/// `Engine.Pawn.CacheAnimNodes()` (`NATIVE_ANIM_TREE_COPY_GAPS.md` §7.3, UNVERIFIED): iterates `self.Mesh.AnimTickArray`
/// in index order and appends every element whose dynamic class is `Engine.AnimNodeSlot` or a subclass to
/// `self.SlotNodes`.
fn cache_anim_nodes_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let pawn = c.this.ok_or_else(|| script(format!("{CACHE_ANIM_NODES} called without an object")))?;
    unloaded(c.vm, pawn)?;
    let Some(mesh) = object_field(c.vm, pawn, "Mesh")? else {
        return Ok(Value::None);
    };
    unloaded(c.vm, mesh)?;
    let ticks = elements(&read(c.vm, mesh, "AnimTickArray")?, "AnimTickArray")?;
    let mut slot_nodes = elements(&read(c.vm, pawn, "SlotNodes")?, "SlotNodes")?;
    let slot_class = c
        .vm
        .space
        .classes
        .by_path(SLOT)
        .filter(|&sc| c.vm.space.classes.get_layout(sc).is_some_and(|l| l.is_defined()))
        .ok_or_else(|| event_not_read(cast_undefined(SLOT)))?;
    for entry in ticks {
        if let Some(node) = object_of(&entry) {
            unloaded(c.vm, node)?;
            if c.vm.is_child_checked(class_of(c.vm, node)?, slot_class)? {
                slot_nodes.push(Value::Object(Some(node)));
            }
        }
    }
    write(c.vm, pawn, "SlotNodes", Value::array(slot_nodes))?;
    Ok(Value::None)
}

/// Binds `Engine.Pawn.CacheAnimNodes()` in `ParityMode::Off` (keep-existing by key in `Engine`).
pub(crate) fn register(vm: &mut Vm) -> Result<(), VmError> {
    let pkg = crate::world::tree_lookup::PACKAGE;
    if !vm.is_bound_in(pkg, CACHE_ANIM_NODES) {
        vm.register_native_in(pkg, CACHE_ANIM_NODES, Rc::new(cache_anim_nodes_native))?;
    }
    Ok(())
}

/// The attach's check for a made `Mesh` from component template `template`.
pub fn attach_check(vm: &Vm, template: ObjRef, owner: Option<ObjRef>) -> Result<(), VmError> {
    attach_plan(vm, template, owner).map(|_| ())
}

/// [`attach_check`] with its plan: `None` when there is no tree to copy (or the check is switched off in tests).
pub fn attach_plan(vm: &Vm, template: ObjRef, owner: Option<ObjRef>) -> Result<Option<Plan>, VmError> {
    if ATTACH_CHECK_SKIPPED.with(std::cell::Cell::get) {
        return Ok(None);
    }
    unloaded(vm, template)?;
    let Some(tree) = object_of(&read(vm, template, "AnimTreeTemplate")?) else {
        return Ok(None);
    };
    plan_with(vm, template, tree, EventOwner::Given(owner)).map(Some)
}

/// The `Anim` of each set child slot of node `o` (none when its class is not a blend node), in slot order.
fn children(vm: &Vm, o: ObjRef) -> Result<Vec<ObjRef>, VmError> {
    if !is_a(vm, class_of(vm, o)?, BLEND) {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for slot in elements(&read(vm, o, "Children")?, "Children")? {
        match field(vm, &slot, "Anim", "AnimBlendChild")? {
            Value::Object(Some(a)) => out.push(a),
            Value::Object(None) => {}
            other => {
                return Err(script(format!(
                    "{}: a child link holds {}, not an object reference",
                    class_path(vm, class_of(vm, o)?),
                    other.kind_name()
                )));
            }
        }
    }
    Ok(out)
}

/// The preflight's result: the template's objects in the order the copy makes them.
#[derive(Debug, Clone)]
pub struct Plan {
    pub template: ObjRef,
    /// The nodes in gather order (section 1.3), the root excluded.
    pub nodes: Vec<ObjRef>,
    /// The controls in `SkelControlLists` order, each list's head then its `NextControl` chain (section 1.4).
    pub controls: Vec<ObjRef>,
    /// The morph nodes gathered from `RootMorphNodes` (`NATIVE_ANIM_TREE_COPY_GAPS.md` §2).
    pub morph_nodes: Vec<ObjRef>,
    /// Whether `bRebuildAnimTickArray` was set on the template (`§4`).
    rebuild: bool,
    /// Whether `ParentNodes` must be rebuilt (`rebuild || !bParentNodeArrayBuilt`, `§5`).
    build_parents: bool,
    /// The initialisation runs (the component's `ParentAnimComponent == None` and `bAnimTreeInitialised` was clear).
    pub initialise: bool,
    /// The initialisation's planned steps, on template nodes.
    pub steps: Vec<crate::world::anim_node_init::Step>,
    /// The planned tick list, on template nodes.
    pub order: Vec<ObjRef>,
    /// Parallel to [`Plan::order`]: `true` when that tick-list position refers to an uncopied external/template node
    /// (for example reached through unmapped `root.Children[1..]`), distinguishing it cleanly from a copied occurrence
    /// of the same template node reached through `root.Children[0]`.
    order_is_external: Vec<bool>,
    /// The F heads' planned builds, which their steps index.
    pub builds: Vec<crate::world::per_bone_weights::Build>,
    /// Step 5's planned arrays, on template controls.
    pub arrays: crate::world::control_arrays::Arrays,
    /// The owner's `PostInitAnimTree` to run after step 5: the owner and the event.
    pub event: Option<(ObjRef, ow_object::ids::FuncId)>,
}

/// The gather order (section 1.3): depth first from the root, a node taken the first time it is reached, then its
/// children in slot order; empty slots skipped. Each reached handle must be loaded (rule 1).
fn gather(vm: &Vm, root: ObjRef) -> Result<Vec<ObjRef>, VmError> {
    let mut seen = DetSet::new();
    let mut out = Vec::new();
    seen.insert(root);
    out.push(root);
    let mut stack: Vec<std::vec::IntoIter<ObjRef>> = vec![children(vm, root)?.into_iter()];
    while let Some(top) = stack.last_mut() {
        let Some(c) = top.next() else {
            stack.pop();
            continue;
        };
        if !seen.insert(c) {
            continue;
        }
        unloaded(vm, c)?;
        out.push(c);
        stack.push(children(vm, c)?.into_iter());
    }
    Ok(out)
}

/// Gathers morph nodes uniquely from `tree.RootMorphNodes` (`AnimTree.GetMorphNodes` -> `MorphNodeBase.GetNodes`,
/// `NATIVE_ANIM_TREE_COPY_GAPS.md` §2). Checks `unloaded` on every reached morph node.
fn gather_morph_nodes(vm: &Vm, tree: ObjRef) -> Result<Vec<ObjRef>, VmError> {
    let mut seen = DetSet::new();
    let mut out = Vec::new();
    let roots: Vec<ObjRef> = elements(&read(vm, tree, "RootMorphNodes")?, "RootMorphNodes")?
        .into_iter()
        .filter_map(|v| object_of(&v))
        .collect();
    let mut stack: Vec<std::vec::IntoIter<ObjRef>> = vec![roots.into_iter()];
    while let Some(top) = stack.last_mut() {
        let Some(m) = top.next() else {
            stack.pop();
            continue;
        };
        unloaded(vm, m)?;
        if !seen.insert(m) {
            continue;
        }
        out.push(m);
        if is_a(vm, class_of(vm, m)?, MORPH_WEIGHT_BASE) {
            let mut kids = Vec::new();
            for conn in elements(&read(vm, m, "NodeConns")?, "NodeConns")? {
                for ch in elements(&field(vm, &conn, "ChildNodes", "MorphNodeConn")?, "ChildNodes")? {
                    if let Some(child) = object_of(&ch) {
                        kids.push(child);
                    }
                }
            }
            stack.push(kids.into_iter());
        }
    }
    Ok(out)
}

/// The controls of `SkelControlLists`, in order (section 1.4).
fn controls(vm: &Vm, tree: ObjRef) -> Result<Vec<ObjRef>, VmError> {
    let mut seen = DetSet::new();
    let mut out = Vec::new();
    for list in elements(&read(vm, tree, "SkelControlLists")?, "SkelControlLists")? {
        let mut chain = DetSet::new();
        let mut next = object_of(&field(vm, &list, "ControlHead", "SkelControlListHead")?);
        while let Some(c) = next {
            if !chain.insert(c) {
                return Err(script("a skeletal control list that loops back on itself".into()));
            }
            unloaded(vm, c)?;
            if seen.insert(c) {
                out.push(c);
            }
            next = object_of(&read(vm, c, "NextControl")?);
        }
    }
    Ok(out)
}

/// The fields a node of class `c` must declare (`Children` for a blend node).
fn node_fields(vm: &Vm, o: ObjRef) -> Result<(), VmError> {
    for name in ["ParentNodes", "SkelComponent", "NodeTickTag", "TickArrayIndex"] {
        read(vm, o, name)?;
    }
    for p in elements(&read(vm, o, "ParentNodes")?, "ParentNodes")? {
        if !matches!(p, Value::Object(_)) {
            return Err(script("ParentNodes holds a value that is not an object".into()));
        }
    }
    Ok(())
}

/// Node identity in the planned post-copy graph: `Copy(t)` is a copied node in `tree`, `External(o)` is an uncopied
/// node (either outside `tree` or reached through unmapped `root.Children[1..]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum PlannedNode {
    Copy(ObjRef),
    External(ObjRef),
}

impl PlannedNode {
    fn raw(self) -> ObjRef {
        match self {
            PlannedNode::Copy(o) | PlannedNode::External(o) => o,
        }
    }
}

/// Children of `node` in the planned post-copy graph (modeling `root.Children[0]` mapped vs `1..` unmapped, and
/// `REBUILD` clearing `Children[1..]` on `Engine.AnimNodeSlot` subclasses).
fn planned_children(
    vm: &Vm,
    node: PlannedNode,
    template_root: ObjRef,
    tree: &DetSet<ObjRef>,
    rebuild: bool,
) -> Result<Vec<PlannedNode>, VmError> {
    let raw = node.raw();
    if !is_a(vm, class_of(vm, raw)?, BLEND) {
        return Ok(Vec::new());
    }
    let slots = elements(&read(vm, raw, "Children")?, "Children")?;
    let drop_extra_slots = rebuild && is_a(vm, class_of(vm, raw)?, SLOT);
    let mut out = Vec::new();
    for (i, slot) in slots.iter().enumerate() {
        if drop_extra_slots && i > 0 {
            break;
        }
        if let Some(a) = object_of(&field(vm, slot, "Anim", "AnimBlendChild")?) {
            let child = match node {
                PlannedNode::Copy(t) if t == template_root => {
                    if i == 0 && tree.contains(&a) {
                        PlannedNode::Copy(a)
                    } else {
                        PlannedNode::External(a)
                    }
                }
                PlannedNode::Copy(_) => {
                    if tree.contains(&a) {
                        PlannedNode::Copy(a)
                    } else {
                        PlannedNode::External(a)
                    }
                }
                PlannedNode::External(_) => PlannedNode::External(a),
            };
            out.push(child);
        }
    }
    Ok(out)
}

/// Pure in-memory `BuildParentNodesArray` over the planned post-copy graph (`NATIVE_ANIM_TREE_COPY_GAPS.md` §5),
/// iterative to match the rest of this module without Rust call-stack depth risk.
fn planned_build_parents(
    vm: &Vm,
    template_root: ObjRef,
    tree: &DetSet<ObjRef>,
    rebuild: bool,
) -> Result<DetMap<PlannedNode, Vec<PlannedNode>>, VmError> {
    enum Frame {
        Enter(PlannedNode),
        Attach { parent: PlannedNode, child: PlannedNode },
    }
    let mut seen: DetSet<PlannedNode> = DetSet::new();
    let mut parents: DetMap<PlannedNode, Vec<PlannedNode>> = DetMap::new();
    let mut stack = vec![Frame::Enter(PlannedNode::Copy(template_root))];
    while let Some(frame) = stack.pop() {
        match frame {
            Frame::Enter(cur) => {
                if !seen.insert(cur) {
                    continue;
                }
                parents.insert(cur, Vec::new());
                let kids = planned_children(vm, cur, template_root, tree, rebuild)?;
                for child in kids.into_iter().rev() {
                    stack.push(Frame::Attach { parent: cur, child });
                    stack.push(Frame::Enter(child));
                }
            }
            Frame::Attach { parent, child } => {
                let list = parents.entry(child).or_default();
                if !list.contains(&parent) {
                    list.push(parent);
                }
            }
        }
    }
    Ok(parents)
}

/// Planned tick order matching `build_tick_list` across `ROOT_CHILDREN`, `REBUILD`, `PARENTS`, and `TAG_COLLISION`.
fn planned_tick_order(
    vm: &Vm,
    template_root: ObjRef,
    tree: &DetSet<ObjRef>,
    next_tag: i32,
    rebuild: bool,
    build_parents: bool,
) -> Result<(Vec<ObjRef>, Vec<bool>), VmError> {
    let rebuilt = if build_parents {
        Some(planned_build_parents(vm, template_root, tree, rebuild)?)
    } else {
        None
    };
    let root_node = PlannedNode::Copy(template_root);
    let mut list = vec![template_root];
    let mut order_is_external = vec![false];
    let mut listed: DetSet<PlannedNode> = DetSet::new();
    listed.insert(root_node);
    // Section 6 (`TAG_COLLISION`): any copied node whose NodeTickTag already equals next_tag counts as already tagged.
    for &n in tree {
        if n != template_root && int(&read(vm, n, "NodeTickTag")?) == next_tag {
            listed.insert(PlannedNode::Copy(n));
        }
    }
    let mut stack: Vec<std::vec::IntoIter<PlannedNode>> =
        vec![planned_children(vm, root_node, template_root, tree, rebuild)?.into_iter()];
    while let Some(top) = stack.last_mut() {
        let Some(c) = top.next() else {
            stack.pop();
            continue;
        };
        if listed.contains(&c) {
            continue;
        }
        if let PlannedNode::External(o) = c {
            unloaded(vm, o)?;
            if int(&read(vm, o, "NodeTickTag")?) == next_tag {
                continue;
            }
        }
        let mut ready = true;
        let p_list: Vec<PlannedNode> = match &rebuilt {
            Some(map) => map.get(&c).cloned().unwrap_or_default(),
            None => elements(&read(vm, c.raw(), "ParentNodes")?, "ParentNodes")?
                .into_iter()
                .filter_map(|v| object_of(&v))
                .map(|p| match c {
                    PlannedNode::Copy(_) if tree.contains(&p) => PlannedNode::Copy(p),
                    _ => PlannedNode::External(p),
                })
                .collect(),
        };
        for p in p_list {
            let in_list = match p {
                PlannedNode::Copy(_) => listed.contains(&p),
                PlannedNode::External(o) => {
                    if listed.contains(&p) {
                        true
                    } else {
                        unloaded(vm, o)?;
                        int(&read(vm, o, "NodeTickTag")?) == next_tag
                    }
                }
            };
            if !in_list {
                ready = false;
            }
        }
        if !ready {
            continue;
        }
        listed.insert(c);
        list.push(c.raw());
        order_is_external.push(matches!(c, PlannedNode::External(_)));
        stack.push(planned_children(vm, c, template_root, tree, rebuild)?.into_iter());
    }
    Ok((list, order_is_external))
}

/// The preflight (module documentation) for copying `template` onto `component` and initialising it; the event goes to
/// the component's own `Owner`.
pub fn plan(vm: &Vm, component: ObjRef, template: ObjRef) -> Result<Plan, VmError> {
    plan_with(vm, component, template, EventOwner::Component)
}

/// [`plan`] with the event's owner chosen by `owner`.
pub fn plan_with(vm: &Vm, component: ObjRef, template: ObjRef, owner: EventOwner) -> Result<Plan, VmError> {
    // 1. The template must be loaded (#543's refusal), and an AnimTree.
    unloaded(vm, template)?;
    let tree_class = class_of(vm, template)?;
    if !is_a(vm, tree_class, TREE) {
        return Err(script(format!("the template is a {}, not an AnimTree", class_path(vm, tree_class))));
    }
    // 2. The declared fields; the component is a skeletal mesh component.
    let component_class = class_of(vm, component)?;
    if !is_a(vm, component_class, SKELETAL) {
        return Err(script(format!(
            "the component is a {}, not a SkeletalMeshComponent",
            class_path(vm, component_class)
        )));
    }
    for name in ["AnimTreeTemplate", "Animations", "AnimTickArray", "TickTag", "bAnimTreeInitialised"] {
        read(vm, component, name)?;
    }
    let parent = object_field(vm, component, "ParentAnimComponent")?;
    for name in [
        "AnimTreeTemplate",
        "bParentNodeArrayBuilt",
        "bRebuildAnimTickArray",
        "AnimGroups",
        "RootMorphNodes",
        "SkelControlLists",
        "AnimTickArray",
        "Children",
    ] {
        read(vm, template, name)?;
    }
    node_fields(vm, template)?;
    for group in elements(&read(vm, template, "AnimGroups")?, "AnimGroups")? {
        for name in ["SeqNodes", "SynchMaster", "NotifyMaster"] {
            field(vm, &group, name, "AnimGroup")?;
        }
    }
    // Rule 1 on each handle the gather reaches, then section 1 link fix-ups (all 59 AnimNode classes covered).
    let mut nodes = gather(vm, template)?;
    nodes.remove(0);
    let controls = controls(vm, template)?;
    for &n in &nodes {
        node_fields(vm, n)?;
        let node_class = class_of(vm, n)?;
        let path = class_path(vm, node_class);
        if AIM_OFFSET_CLASSES.contains(&path.as_str()) {
            let needs_fixup = vm.space.heap.get(n)?.outer != Some(component);
            if needs_fixup && !is_a(vm, node_class, "Engine.AnimNodeAimOffset") {
                return Err(script(format!("{path} is not an Engine.AnimNodeAimOffset (the fix-up's checked cast)")));
            }
            // `TemplateNode` and `Profiles` are overwritten on the copy (never read from `n`), and cooked
            // `AnimNodeAimOffset.Profiles` is decode-skipped (binary struct array read via `aim_profiles` on the
            // template). Validate schema & write compatibility without triggering `is_skipped_or_inherited`.
            let p_tpl = vm
                .space
                .prop(node_class, "TemplateNode")
                .ok_or_else(|| script(format!("{path} has no TemplateNode")))?;
            vm.space.heap.check_write_in(
                &vm.space.classes,
                n,
                PropAddr::scalar(p_tpl),
                &[],
                &Value::Object(needs_fixup.then_some(n)),
            )?;
            let p_prof = vm
                .space
                .prop(node_class, "Profiles")
                .ok_or_else(|| script(format!("{path} has no Profiles")))?;
            if !vm
                .space
                .classes
                .decl(p_prof)
                .is_some_and(|d| d.array_dim == 1 && matches!(d.kind, ow_object::layout::PropKind::Array(_)))
            {
                return Err(script("Profiles is not an array".into()));
            }
            vm.space.heap.check_write_in(
                &vm.space.classes,
                n,
                PropAddr::scalar(p_prof),
                &[],
                &Value::array(Vec::new()),
            )?;
        }
    }
    for &c in &controls {
        read(vm, c, "NextControl")?;
    }
    // Section 2 (`RootMorphNodes`): gather and validate all 7 MorphNodeBase classes.
    object_array_field(vm, template, "RootMorphNodes")?;
    let morph_nodes = gather_morph_nodes(vm, template)?;
    let rebuild = truth(&read(vm, template, "bRebuildAnimTickArray")?);
    let build_parents = rebuild || !truth(&read(vm, template, "bParentNodeArrayBuilt")?);
    let initialise = parent.is_none() && !truth(&read(vm, component, "bAnimTreeInitialised")?);
    if initialise {
        for &m in &morph_nodes {
            let mc = class_of(vm, m)?;
            if has_prop(vm, m, "SkelComponent")? {
                object_field(vm, m, "SkelComponent")?;
            }
            if is_a(vm, mc, MORPH_POSE) {
                object_field(vm, m, "Target")?;
                let mn = name_of(vm, m, "MorphName")?;
                if mn != NameId::NONE {
                    // Preflight `FindMorphTarget` load-free so unloaded `MorphSets`/`Targets` refuse write-free.
                    let _ = find_morph_target(vm, component, mn)?;
                }
            } else if is_a(vm, mc, MORPH_MULTI_POSE) {
                object_array_field(vm, m, "Targets")?;
                for nv in elements(&read(vm, m, "MorphNames")?, "MorphNames")? {
                    match nv {
                        Value::Name(mn) if mn != NameId::NONE => {
                            let _ = find_morph_target(vm, component, mn)?;
                        }
                        Value::Name(_) | Value::None => {}
                        other => {
                            return Err(script(format!(
                                "MorphNames holds {}, not a name",
                                other.kind_name()
                            )));
                        }
                    }
                }
            }
        }
    }
    let mut order = Vec::new();
    let mut order_is_external = Vec::new();
    let mut steps = Vec::new();
    let mut builds = Vec::new();
    let mut arrays = crate::world::control_arrays::Arrays::default();
    let mut event = None;
    if initialise {
        let next = int(&read(vm, component, "TickTag")?).wrapping_add(1);
        let tree: DetSet<ObjRef> = std::iter::once(template).chain(nodes.iter().copied()).collect();
        let (planned_order, ext) = planned_tick_order(vm, template, &tree, next, rebuild, build_parents)?;
        let h_owner = match owner {
            EventOwner::Component => object_of(&read(vm, component, "Owner")?),
            EventOwner::Given(o) => o,
        };
        let (planned_steps, planned_builds) =
            crate::world::anim_node_init::plan_with_rebuild(vm, component, &planned_order, h_owner, rebuild)?;
        order = planned_order;
        order_is_external = ext;
        steps = planned_steps;
        builds = planned_builds;
        let tick_tag = int(&read(vm, component, "TickTag")?);
        arrays = crate::world::control_arrays::plan(vm, component, template, tick_tag, order.len())?;
        event = owner_event(vm, component, template, &order, &controls, owner)?;
    }
    Ok(Plan {
        template,
        nodes,
        controls,
        morph_nodes,
        rebuild,
        build_parents,
        initialise,
        steps,
        order,
        order_is_external,
        builds,
        arrays,
        event,
    })
}

fn event_not_read(what: impl Into<String>) -> VmError {
    NotYet::not_read(what.into(), EVENT_RECORD).into()
}

/// `name` declared on `o` as a scalar object reference, else a `VmError::Script` naming it.
fn object_field(vm: &Vm, o: ObjRef, name: &str) -> Result<Option<ObjRef>, VmError> {
    let class = class_of(vm, o)?;
    let declared = vm.space.prop(class, name).and_then(|p| vm.space.classes.decl(p)).map(|d| (d.kind.clone(), d.array_dim));
    match declared {
        Some((PropKind::Object { .. }, 1)) => Ok(object_of(&read(vm, o, name)?)),
        other => Err(script(format!("{} declares {name} as {other:?}, not a scalar object reference", class_path(vm, class)))),
    }
}

/// `name` declared on `o` as a scalar dynamic array of object references, else a `VmError::Script` naming it.
fn object_array_field(vm: &Vm, o: ObjRef, name: &str) -> Result<Vec<Value>, VmError> {
    let class = class_of(vm, o)?;
    let declared = vm.space.prop(class, name).and_then(|p| vm.space.classes.decl(p)).map(|d| (d.kind.clone(), d.array_dim));
    match declared {
        Some((PropKind::Array(inner), 1)) if matches!(*inner, PropKind::Object { .. }) => {
            elements(&read(vm, o, name)?, name)
        }
        other => Err(script(format!(
            "{} declares {name} as {other:?}, not a scalar array of object references",
            class_path(vm, class)
        ))),
    }
}

/// Resolves `owner`'s `PostInitAnimTree` method read-only, supporting owners currently in a state (§7.1).
fn resolve_post_init_event(vm: &Vm, owner: ObjRef, class: ClassId, state: Option<NameId>) -> Result<Option<ow_object::ids::FuncId>, VmError> {
    if state.is_some_and(|s| s != NameId::NONE) {
        if let Some(found) = ow_vm::states::find_loaded_event(vm, owner, EVENT)? {
            return Ok(found);
        }
    }
    match vm.find_loaded_method(class, EVENT, state.filter(|&s| s != NameId::NONE)) {
        Some(found) => Ok(found),
        None => Err(event_not_read(EVENT_NOT_LOADED)),
    }
}

/// Preflights `Pawn.CacheAnimNodes` when `instance && mesh == Some(component)` (§7.3).
fn check_pawn_own_mesh(vm: &Vm, owner: ObjRef) -> Result<(), VmError> {
    let pkg = crate::world::tree_lookup::PACKAGE;
    if !vm.is_bound_in(pkg, CACHE_ANIM_NODES) {
        return Err(NotYet::not_ported(CACHE_ANIM_NODES_UNBOUND, RECORD_GAPS).into());
    }
    object_array_field(vm, owner, "SlotNodes")?;
    let slot_defined = vm
        .space
        .classes
        .by_path(SLOT)
        .is_some_and(|c| vm.space.classes.get_layout(c).is_some_and(|l| l.is_defined()));
    if !slot_defined {
        return Err(event_not_read(cast_undefined(SLOT)));
    }
    Ok(())
}

/// The owner event's preflight (NATIVE_TREE_INIT_OWNER_EVENT.md section 3 + NATIVE_ANIM_TREE_COPY_GAPS.md section 7),
/// write-free and load-free.
fn owner_event(
    vm: &Vm,
    component: ObjRef,
    template: ObjRef,
    order: &[ObjRef],
    controls: &[ObjRef],
    owner: EventOwner,
) -> Result<Option<(ObjRef, ow_object::ids::FuncId)>, VmError> {
    // 1. The owner: `Owner` declared as an object reference on the component (or its template).
    let own = object_field(vm, component, "Owner")?;
    let (owner, instance) = match owner {
        EventOwner::Component => (own, true),
        EventOwner::Given(o) => (o, false),
    };
    let Some(owner) = owner else {
        return Ok(None);
    };
    // 2. Resident.
    unloaded(vm, owner)?;
    // 3 & 4. Resolve PostInitAnimTree read-only (including owners in a state, §7.1).
    let (class, state) = {
        let o = vm.space.heap.get(owner)?;
        (o.class, o.state)
    };
    let Some(f) = resolve_post_init_event(vm, owner, class, state)? else {
        return Ok(None);
    };
    let path = vm.function(f).map(|d| d.path.as_str().to_string()).unwrap_or_default();
    let Some(read_path) = READ_EVENTS.iter().find(|p| p.eq_ignore_ascii_case(&path)) else {
        return Err(event_not_read(event_override(&path)));
    };
    // 5. The call's entry: the same binding and entry checks as `Vm::call`, without the call.
    vm.check_call(f, vec![Value::Object(Some(component))])?;
    if *read_path == ACTOR_EVENT {
        return Ok(Some((owner, f)));
    }
    // 5b. SkeletalMeshActorMAT.PostInitAnimTree (§7.2): validates fields and AllAnimNodes iterator binding.
    if *read_path == MAT_EVENT {
        object_field(vm, owner, "SkeletalMeshComponent")?;
        object_array_field(vm, owner, "SlotNodes")?;
        let iter_bound = vm
            .space
            .classes
            .by_path(SKELETAL)
            .and_then(|c| vm.find_loaded_method(c, "AllAnimNodes", None))
            .flatten()
            .is_some_and(|iter_f| vm.iterator_for(iter_f).is_some());
        if !iter_bound {
            return Err(NotYet::not_ported(ALL_ANIM_NODES_UNBOUND, RECORD_GAPS).into());
        }
        return Ok(Some((owner, f)));
    }
    // 6. Pawn's branch (shared by Pawn, WillowPlayerPawn, and SVehicle): on its own Mesh, runs ClearAnimNodes + CacheAnimNodes (§7.3).
    let mesh = object_field(vm, owner, "Mesh")?;
    if instance && mesh == Some(component) {
        check_pawn_own_mesh(vm, owner)?;
    }
    if *read_path == PAWN_EVENT {
        return Ok(Some((owner, f)));
    }
    // 6b. SVehicle.PostInitAnimTree (§7.2): when on own Mesh, validates Wheels, FindSkelControl, and SkelControlWheel.
    if *read_path == SVEHICLE_EVENT {
        if instance && mesh == Some(component) {
            use crate::world::tree_lookup::{FIND_SKEL_CONTROL, PACKAGE};
            if !vm.is_bound_in(PACKAGE, FIND_SKEL_CONTROL) {
                return Err(NotYet::not_ported(SKEL_CONTROL_UNBOUND, EVENT_RECORD).into());
            }
            if !crate::world::tree_lookup::bound_to_ours(vm, FIND_SKEL_CONTROL)? {
                return Err(NotYet::not_ported(SKEL_CONTROL_OTHER, EVENT_RECORD).into());
            }
            let wheel_ctrl_cls = vm
                .space
                .classes
                .by_path(SKEL_CONTROL_WHEEL)
                .filter(|&c| vm.space.classes.get_layout(c).is_some_and(|l| l.is_defined()))
                .ok_or_else(|| event_not_read(cast_undefined(SKEL_CONTROL_WHEEL)))?;
            let tree_is_tree = is_a(vm, class_of(vm, template)?, TREE);
            for w_val in object_array_field(vm, owner, "Wheels")? {
                let Some(w) = object_of(&w_val) else { continue };
                unloaded(vm, w)?;
                let cname = name_of(vm, w, "SkelControlName")?;
                object_field(vm, w, "WheelControl")?;
                if tree_is_tree
                    && cname != NameId::NONE
                    && let Some(found) = first_named(vm, controls, "ControlName", Some(cname))?
                {
                    vm.is_child_checked(class_of(vm, found)?, wheel_ctrl_cls)?;
                }
            }
        }
        return Ok(Some((owner, f)));
    }
    // 7. WillowPlayerPawn's lookups.
    let arm = object_field(vm, owner, "ArmBoneBlend")?;
    let aim = object_field(vm, owner, "AimOffset")?;
    let left = object_field(vm, owner, "LeftHandIK")?;
    let mut aim_name = None;
    if let Some(body) = object_field(vm, owner, "BodyClass")? {
        unloaded(vm, body)?;
        let class = class_of(vm, body)?;
        let declared = vm.space.prop(class, "AimOffsetNodeName").and_then(|p| vm.space.classes.decl(p)).map(|d| (d.kind.clone(), d.array_dim));
        if !matches!(declared, Some((PropKind::Name, 1))) {
            return Err(script(format!("{} declares AimOffsetNodeName as {declared:?}, not a scalar name", class_path(vm, class))));
        }
        aim_name = Some(name_of(vm, body, "AimOffsetNodeName")?);
    }
    use crate::world::tree_lookup::{FIND_ANIM_NODE, FIND_SKEL_CONTROL, PACKAGE};
    if !vm.is_bound_in(PACKAGE, FIND_ANIM_NODE) {
        return Err(NotYet::not_ported(ANIM_NODE_UNBOUND, EVENT_RECORD).into());
    }
    if !vm.is_bound_in(PACKAGE, FIND_SKEL_CONTROL) {
        return Err(NotYet::not_ported(SKEL_CONTROL_UNBOUND, EVENT_RECORD).into());
    }
    if !crate::world::tree_lookup::bound_to_ours(vm, FIND_ANIM_NODE)? {
        return Err(NotYet::not_ported(ANIM_NODE_OTHER, EVENT_RECORD).into());
    }
    if !crate::world::tree_lookup::bound_to_ours(vm, FIND_SKEL_CONTROL)? {
        return Err(NotYet::not_ported(SKEL_CONTROL_OTHER, EVENT_RECORD).into());
    }
    let casts = CAST_CLASSES
        .iter()
        .map(|path| {
            vm.space
                .classes
                .by_path(path)
                .filter(|&c| vm.space.classes.get_layout(c).is_some_and(|l| l.is_defined()))
                .ok_or_else(|| event_not_read(cast_undefined(path)))
        })
        .collect::<Result<Vec<_>, VmError>>()?;
    let arm_name = vm.space.names.find("ArmBoneBlend");
    let grip_name = vm.space.names.find("LeftHandGrip");
    let tree_is_tree = is_a(vm, class_of(vm, template)?, TREE);
    let mut finds: Vec<(Option<ObjRef>, ClassId)> = Vec::new();
    if arm.is_none() {
        finds.push((first_named(vm, order, "NodeName", arm_name)?, casts[0]));
    }
    if aim.is_none()
        && let Some(n) = aim_name
    {
        finds.push((first_named(vm, order, "NodeName", Some(n))?, casts[1]));
    }
    if left.is_none() && tree_is_tree {
        finds.push((first_named(vm, controls, "ControlName", grip_name)?, casts[2]));
    }
    for (found, want) in finds {
        if let Some(t) = found {
            vm.is_child_checked(class_of(vm, t)?, want)?;
        }
    }
    Ok(Some((owner, f)))
}

/// The name `prop` of `o`, else a `VmError::Script`.
fn name_of(vm: &Vm, o: ObjRef, prop: &str) -> Result<NameId, VmError> {
    match read(vm, o, prop)? {
        Value::Name(n) => Ok(n),
        other => Err(script(format!("{}'s {prop} holds {}, not a name", class_path(vm, class_of(vm, o)?), other.kind_name()))),
    }
}

/// The first of `objects` whose `prop` is `name` (a whole name), as the lookups answer.
fn first_named(vm: &Vm, objects: &[ObjRef], prop: &str, name: Option<NameId>) -> Result<Option<ObjRef>, VmError> {
    for &o in objects {
        if Some(name_of(vm, o, prop)?) == name {
            return Ok(Some(o));
        }
    }
    Ok(None)
}

/// A copy of `t` with outer `outer`: its class and name, and its values.
fn duplicate(vm: &mut Vm, t: ObjRef, outer: ObjRef) -> Result<ObjRef, VmError> {
    let (class, name, slots) = {
        let o = vm.space.heap.get(t)?;
        (o.class, o.name, o.slots.clone())
    };
    let name = vm.space.names.text(name).to_string();
    let made = vm.space.alloc(class, &name, Some(outer), Origin::Runtime)?;
    vm.space.heap.get_mut(made)?.slots = slots;
    vm.space.heap.note_write();
    vm.defs.inherit_skipped_taints(&vm.space, made, t);
    Ok(made)
}

fn mapped(map: &DetMap<ObjRef, ObjRef>, v: &Value) -> Value {
    match v {
        Value::Object(Some(o)) => Value::Object(Some(map.get(o).copied().unwrap_or(*o))),
        other => other.clone(),
    }
}

fn map_array(vm: &mut Vm, o: ObjRef, name: &str, map: &DetMap<ObjRef, ObjRef>, from: Value) -> Result<(), VmError> {
    let mut v = from;
    if let Some(items) = v.array_mut() {
        for item in items.iter_mut() {
            *item = mapped(map, item);
        }
    } else {
        return Err(script(format!("{name} is not an array")));
    }
    write_fixup(vm, o, name, v)
}

/// The `Children[i].Anim` links of `o` mapped; with `first_only`, only slot 0's.
fn map_children(vm: &mut Vm, o: ObjRef, map: &DetMap<ObjRef, ObjRef>, first_only: bool) -> Result<(), VmError> {
    let mut v = read(vm, o, "Children")?;
    let Some(items) = v.array_mut() else {
        return Err(script("Children is not an array".into()));
    };
    let mut slots = std::mem::take(items);
    for (i, slot) in slots.iter_mut().enumerate() {
        if first_only && i > 0 {
            break;
        }
        let a = field(vm, slot, "Anim", "AnimBlendChild")?;
        set_field(vm, slot, "Anim", mapped(map, &a), "AnimBlendChild")?;
    }
    if let Some(items) = v.array_mut() {
        *items = slots;
    }
    write_fixup(vm, o, "Children", v)
}

/// The copy (module documentation, write step 1): the new tree.
fn copy(vm: &mut Vm, component: ObjRef, plan: &Plan) -> Result<(ObjRef, DetMap<ObjRef, ObjRef>), VmError> {
    let t = plan.template;
    // 1. The root, and the original it names.
    let root = duplicate(vm, t, component)?;
    let original = object_of(&read(vm, t, "AnimTreeTemplate")?).unwrap_or(t);
    write_fixup(vm, root, "AnimTreeTemplate", Value::Object(Some(original)))?;
    let mut map = DetMap::new();
    map.insert(t, root);
    // 2. The nodes, then the blend nodes' child links.
    let mut made = Vec::with_capacity(plan.nodes.len());
    for &n in &plan.nodes {
        let c = duplicate(vm, n, component)?;
        map.insert(n, c);
        made.push((n, c));
    }
    for &(_, c) in &made {
        if is_a(vm, class_of(vm, c)?, BLEND) {
            map_children(vm, c, &map, false)?;
        }
    }
    // 3. The root's first child only (`NATIVE_ANIM_TREE_COPY_GAPS.md` §3).
    map_children(vm, root, &map, true)?;
    // 4. Each node's ParentNodes from its template node's, plus AimOffset fix-up (3 classes).
    for &(n, c) in &made {
        let parents = read(vm, n, "ParentNodes")?;
        map_array(vm, c, "ParentNodes", &map, parents)?;
        let path = class_path(vm, class_of(vm, c)?);
        if AIM_OFFSET_CLASSES.contains(&path.as_str()) && vm.space.heap.get(c)?.outer != vm.space.heap.get(n)?.outer {
            write(vm, c, "TemplateNode", Value::Object(Some(n)))?;
            write(vm, c, "Profiles", Value::array(Vec::new()))?;
        }
    }
    // 5. The tree's fix-up (§1 item 3): AnimGroups cleared, AnimTickArray mapped (or emptied when rebuilding),
    // bParentNodeArrayBuilt and bRebuildAnimTickArray copied.
    let mut groups = read(vm, root, "AnimGroups")?;
    if let Some(items) = groups.array_mut() {
        let mut list = std::mem::take(items);
        for g in &mut list {
            let empty = field(vm, g, "SeqNodes", "AnimGroup")?.elements().map(|_| Value::array(Vec::new()));
            set_field(vm, g, "SeqNodes", empty.unwrap_or(Value::array(Vec::new())), "AnimGroup")?;
            set_field(vm, g, "SynchMaster", Value::Object(None), "AnimGroup")?;
            set_field(vm, g, "NotifyMaster", Value::Object(None), "AnimGroup")?;
        }
        if let Some(items) = groups.array_mut() {
            *items = list;
        }
    }
    write_fixup(vm, root, "AnimGroups", groups)?;
    if truth(&read(vm, root, "bRebuildAnimTickArray")?) {
        write_fixup(vm, root, "AnimTickArray", Value::array(Vec::new()))?;
    } else {
        let cached = read(vm, t, "AnimTickArray")?;
        map_array(vm, root, "AnimTickArray", &map, cached)?;
    }
    let built = read(vm, t, "bParentNodeArrayBuilt")?;
    write_fixup(vm, root, "bParentNodeArrayBuilt", built)?;
    let flag = read(vm, t, "bRebuildAnimTickArray")?;
    write_fixup(vm, root, "bRebuildAnimTickArray", flag)?;
    // The controls (section 1.4), their chain, and the list heads.
    let mut cmap = DetMap::new();
    let mut cmade = Vec::with_capacity(plan.controls.len());
    for &c in &plan.controls {
        let n = duplicate(vm, c, component)?;
        cmap.insert(c, n);
        cmade.push(n);
    }
    for &n in &cmade {
        let next = read(vm, n, "NextControl")?;
        write_fixup(vm, n, "NextControl", mapped(&cmap, &next))?;
    }
    let mut lists = read(vm, root, "SkelControlLists")?;
    if let Some(items) = lists.array_mut() {
        let mut list = std::mem::take(items);
        for l in &mut list {
            let head = field(vm, l, "ControlHead", "SkelControlListHead")?;
            set_field(vm, l, "ControlHead", mapped(&cmap, &head), "SkelControlListHead")?;
        }
        if let Some(items) = lists.array_mut() {
            *items = list;
        }
    }
    write_fixup(vm, root, "SkelControlLists", lists)?;
    // Section 2 (`CopyMorphNodes`): duplicate gathered morph nodes, remap NodeConns[*].ChildNodes and RootMorphNodes.
    let mut mmap = DetMap::new();
    let mut mmade = Vec::with_capacity(plan.morph_nodes.len());
    for &m in &plan.morph_nodes {
        let c = duplicate(vm, m, component)?;
        mmap.insert(m, c);
        mmade.push(c);
    }
    for &mc in &mmade {
        if is_a(vm, class_of(vm, mc)?, MORPH_WEIGHT_BASE) {
            let mut conns = elements(&read(vm, mc, "NodeConns")?, "NodeConns")?;
            for conn in &mut conns {
                let mut kids = elements(&field(vm, conn, "ChildNodes", "MorphNodeConn")?, "ChildNodes")?;
                for ch in &mut kids {
                    *ch = mapped(&mmap, ch);
                }
                set_field(vm, conn, "ChildNodes", Value::array(kids), "MorphNodeConn")?;
            }
            write_fixup(vm, mc, "NodeConns", Value::array(conns))?;
        }
    }
    if !plan.morph_nodes.is_empty() {
        let roots = read(vm, root, "RootMorphNodes")?;
        map_array(vm, root, "RootMorphNodes", &mmap, roots)?;
    }
    // The controls' and morph nodes' copies join the map, so step 5 and tree_lookup see them.
    for (t, c) in cmap {
        map.insert(t, c);
    }
    for (t, c) in mmap {
        map.insert(t, c);
    }
    crate::world::tree_lookup::record_copy(vm, root, map.values().copied())?;
    Ok((root, map))
}

/// The tick order of tree `root` by the same rule as [`build_tick_list`], read only (the preflight's order). A node of
/// `tree` counts as listed once this walk lists it (its copy's tag is `next_tag` only then: the tag collision check
/// rules out an earlier match); a parent outside `tree` is not copied, so the writes read its own tag, and it counts as
/// listed exactly when that tag is `next_tag` (review r1 of #575, item 1).
pub fn tick_order(vm: &Vm, root: ObjRef, tree: &DetSet<ObjRef>, next_tag: i32) -> Result<Vec<ObjRef>, VmError> {
    let mut list = vec![root];
    let mut listed = DetSet::new();
    listed.insert(root);
    let mut stack: Vec<std::vec::IntoIter<ObjRef>> = vec![children(vm, root)?.into_iter()];
    while let Some(top) = stack.last_mut() {
        let Some(c) = top.next() else {
            stack.pop();
            continue;
        };
        if listed.contains(&c) {
            continue;
        }
        let mut ready = true;
        for p in elements(&read(vm, c, "ParentNodes")?, "ParentNodes")? {
            let Some(p) = object_of(&p) else { continue };
            let in_list = if tree.contains(&p) {
                listed.contains(&p)
            } else {
                int(&read(vm, p, "NodeTickTag")?) == next_tag
            };
            if !in_list {
                ready = false;
            }
        }
        if !ready {
            continue;
        }
        listed.insert(c);
        list.push(c);
        stack.push(children(vm, c)?.into_iter());
    }
    Ok(list)
}

/// `SkeletalMeshComponent.FindMorphTarget(MorphTargetName)` (`NATIVE_ANIM_TREE_COPY_GAPS.md` §2): returns `None` when
/// `name == NameId::NONE` or `MorphSets` is empty/unmatched; otherwise matches by `MorphTarget` object name.
fn find_morph_target(vm: &Vm, component: ObjRef, name: NameId) -> Result<Option<ObjRef>, VmError> {
    if name == NameId::NONE || !has_prop(vm, component, "MorphSets")? {
        return Ok(None);
    }
    let want = vm.space.names.text(name);
    for mset_val in elements(&read(vm, component, "MorphSets")?, "MorphSets")? {
        let Some(mset) = object_of(&mset_val) else { continue };
        unloaded(vm, mset)?;
        if !has_prop(vm, mset, "Targets")? {
            continue;
        }
        for mt_val in elements(&read(vm, mset, "Targets")?, "Targets")? {
            let Some(mt) = object_of(&mt_val) else { continue };
            unloaded(vm, mt)?;
            let mt_name = vm.space.heap.get(mt)?.name;
            if mt_name == name || vm.space.names.text(mt_name).eq_ignore_ascii_case(&want) {
                return Ok(Some(mt));
            }
        }
    }
    Ok(None)
}

/// `AnimTree.InitMorphNodes(SkelComp)` (`NATIVE_ANIM_TREE_COPY_GAPS.md` §2 item 3).
fn init_morph_nodes(
    vm: &mut Vm,
    component: ObjRef,
    plan: &Plan,
    map: &DetMap<ObjRef, ObjRef>,
) -> Result<(), VmError> {
    for &t_m in &plan.morph_nodes {
        let m = map.get(&t_m).copied().unwrap_or(t_m);
        if has_prop(vm, m, "SkelComponent")? {
            write(vm, m, "SkelComponent", Value::Object(Some(component)))?;
        }
        let mc = class_of(vm, m)?;
        if is_a(vm, mc, MORPH_POSE) {
            write(vm, m, "Target", Value::Object(None))?;
            if let Value::Name(mn) = read(vm, m, "MorphName")?
                && mn != NameId::NONE
            {
                let found = find_morph_target(vm, component, mn)?;
                write(vm, m, "Target", Value::Object(found))?;
            }
        } else if is_a(vm, mc, MORPH_MULTI_POSE) {
            let names = elements(&read(vm, m, "MorphNames")?, "MorphNames")?;
            if !names.is_empty() {
                let mut targets = Vec::with_capacity(names.len());
                for nv in names {
                    let found = match nv {
                        Value::Name(mn) if mn != NameId::NONE => find_morph_target(vm, component, mn)?,
                        _ => None,
                    };
                    targets.push(Value::Object(found));
                }
                write(vm, m, "Targets", Value::array(targets))?;
            }
        }
    }
    Ok(())
}

/// `AnimNode.BuildParentNodesArray()` on runtime tree `root` (`NATIVE_ANIM_TREE_COPY_GAPS.md` §5), iterative.
fn build_parent_nodes_array(vm: &mut Vm, root: ObjRef) -> Result<(), VmError> {
    enum Frame {
        Enter(ObjRef),
        Attach { parent: ObjRef, child: ObjRef },
    }
    let mut seen: DetSet<ObjRef> = DetSet::new();
    let mut stack = vec![Frame::Enter(root)];
    while let Some(frame) = stack.pop() {
        match frame {
            Frame::Enter(cur) => {
                if !seen.insert(cur) {
                    continue;
                }
                write(vm, cur, "ParentNodes", Value::array(Vec::new()))?;
                if is_a(vm, class_of(vm, cur)?, BLEND) {
                    let kids = children(vm, cur)?;
                    for child in kids.into_iter().rev() {
                        stack.push(Frame::Attach { parent: cur, child });
                        stack.push(Frame::Enter(child));
                    }
                }
            }
            Frame::Attach { parent, child } => {
                let mut parents = elements(&read(vm, child, "ParentNodes")?, "ParentNodes")?;
                let parent_val = Value::Object(Some(parent));
                if !parents.contains(&parent_val) {
                    parents.push(parent_val);
                    write(vm, child, "ParentNodes", Value::array(parents))?;
                }
            }
        }
    }
    write(vm, root, "bParentNodeArrayBuilt", Value::Bool(true))
}

/// `REBUILD` step (`NATIVE_ANIM_TREE_COPY_GAPS.md` §4): gathers nodes from `root`, clears `Children[1..].Anim := None`
/// on every `Engine.AnimNodeSlot` (or subclass), and clears `root.bRebuildAnimTickArray := false`.
fn run_rebuild(vm: &mut Vm, root: ObjRef) -> Result<(), VmError> {
    let gathered = gather(vm, root)?;
    for n in gathered {
        if is_a(vm, class_of(vm, n)?, SLOT) {
            let mut ch = elements(&read(vm, n, "Children")?, "Children")?;
            if ch.len() > 1 {
                for slot in ch.iter_mut().skip(1) {
                    set_field(vm, slot, "Anim", Value::Object(None), "AnimBlendChild")?;
                }
                write(vm, n, "Children", Value::array(ch))?;
            }
        }
    }
    write(vm, root, "bRebuildAnimTickArray", Value::Bool(false))
}

/// The tick list of the tree `root` (section 2, step 3), with `tag` the component's new counter.
pub fn build_tick_list(vm: &mut Vm, component: ObjRef, root: ObjRef, tag: i32) -> Result<Vec<ObjRef>, VmError> {
    let mut list = vec![root];
    write(vm, root, "TickArrayIndex", Value::Int(0))?;
    write(vm, root, "SkelComponent", Value::Object(Some(component)))?;
    write(vm, root, "NodeTickTag", Value::Int(tag))?;
    let mut stack: Vec<std::vec::IntoIter<ObjRef>> = vec![children(vm, root)?.into_iter()];
    while let Some(top) = stack.last_mut() {
        let Some(c) = top.next() else {
            stack.pop();
            continue;
        };
        if int(&read(vm, c, "NodeTickTag")?) == tag {
            continue;
        }
        write(vm, c, "SkelComponent", Value::Object(Some(component)))?;
        let mut ready = true;
        for p in elements(&read(vm, c, "ParentNodes")?, "ParentNodes")? {
            match object_of(&p) {
                Some(p) if int(&read(vm, p, "NodeTickTag")?) == tag => {}
                Some(_) => ready = false,
                None => {}
            }
        }
        if !ready {
            continue;
        }
        let index = i32::try_from(list.len()).map_err(|_| script("the tick list is past an int".into()))?;
        write(vm, c, "TickArrayIndex", Value::Int(index))?;
        write(vm, c, "NodeTickTag", Value::Int(tag))?;
        list.push(c);
        stack.push(children(vm, c)?.into_iter());
    }
    Ok(list)
}

/// The initialisation (module documentation, write step 3) of `component`'s tree `root`.
fn initialise(
    vm: &mut Vm,
    component: ObjRef,
    root: ObjRef,
    plan: &Plan,
    map: &DetMap<ObjRef, ObjRef>,
) -> Result<(), VmError> {
    // Step 1 (`REBUILD`, §4) and Step 2 (`PARENTS`, §5).
    if plan.rebuild {
        run_rebuild(vm, root)?;
    }
    if plan.build_parents {
        build_parent_nodes_array(vm, root)?;
    }
    // Step 3 (tick list, §6).
    let tag = int(&read(vm, component, "TickTag")?).wrapping_add(1);
    write(vm, component, "TickTag", Value::Int(tag))?;
    write(vm, component, "AnimTickArray", Value::array(Vec::new()))?;
    let list = build_tick_list(vm, component, root, tag)?;
    let values: Vec<Value> = list.iter().map(|o| Value::Object(Some(*o))).collect();
    write(vm, root, "AnimTickArray", Value::array(values.clone()))?;
    write(vm, component, "AnimTickArray", Value::array(values))?;
    let resolve = |t: ObjRef, external: bool| {
        if external {
            t
        } else {
            map.get(&t).copied().unwrap_or(t)
        }
    };
    let planned: Vec<ObjRef> = plan
        .order
        .iter()
        .zip(&plan.order_is_external)
        .map(|(&t, &ext)| resolve(t, ext))
        .collect();
    if planned != list {
        return Err(script("the built tick list differs from the planned one".into()));
    }
    // The init tag and the two per-node arrays, before the per-node loop.
    crate::world::control_arrays::write_init(vm, component, &plan.arrays)?;
    // Step 4, the planned steps replayed in order, iteratively.
    use crate::world::anim_node_init::{Step, write_head, write_tail};
    let mut tick_idx = 0usize;
    let mut cur_ext = false;
    for step in &plan.steps {
        match *step {
            Step::Tick(t) => {
                cur_ext = plan.order_is_external.get(tick_idx).copied().unwrap_or(false);
                tick_idx += 1;
                let n = resolve(t, cur_ext);
                write(vm, n, "SkelComponent", Value::Object(Some(component)))?;
                write(vm, n, "NodeTickTag", Value::Int(tag))?;
            }
            Step::Child(t) => write(vm, resolve(t, cur_ext), "SkelComponent", Value::Object(Some(component)))?,
            Step::Head(t, b) => write_head(vm, component, resolve(t, cur_ext), b.map(|i| &plan.builds[i]))?,
            Step::Tail(t) => write_tail(vm, component, resolve(t, cur_ext))?,
        }
    }
    // Step 4.5 (`InitMorphNodes`, §2 item 3): after InitAnim and before per-bone control arrays.
    init_morph_nodes(vm, component, plan, map)?;
    // Step 5: the component pass and per-bone control arrays.
    crate::world::control_arrays::write_arrays(vm, component, &plan.arrays, |t| map.get(&t).copied().unwrap_or(t))?;
    // Step 6: the owner's event, as planned.
    if let Some((owner, f)) = plan.event {
        vm.call(f, Some(owner), vec![Value::Object(Some(component))])?;
    }
    write(vm, component, "bAnimTreeInitialised", Value::Bool(true))
}

/// Copies `template` onto `component`, sets the component's `Animations` and initialises the tree.
pub fn instance(vm: &mut Vm, component: ObjRef, template: ObjRef) -> Result<ObjRef, VmError> {
    instance_with_map(vm, component, template).map(|(root, _)| root)
}

/// [`instance`] with the copy's map from each template object to its copy.
pub fn instance_with_map(
    vm: &mut Vm,
    component: ObjRef,
    template: ObjRef,
) -> Result<(ObjRef, DetMap<ObjRef, ObjRef>), VmError> {
    let before = Counters::read(vm);
    let plan = plan(vm, component, template)?;
    let run = |vm: &mut Vm| -> Result<(ObjRef, DetMap<ObjRef, ObjRef>), VmError> {
        let (root, map) = copy(vm, component, &plan)?;
        write(vm, component, "Animations", Value::Object(Some(root)))?;
        if plan.initialise {
            initialise(vm, component, root, &plan, &map)?;
        }
        Ok((root, map))
    };
    run(vm).map_err(|e| after_writes(vm, before, e))
}

#[cfg(test)]
#[path = "anim_tree_copy_tests.rs"]
mod tests;
