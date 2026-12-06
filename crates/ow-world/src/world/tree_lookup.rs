//! Owner: lane IMPL-TREE-INIT-OWNER-EVENT (decision 2026-11-19-254, number pending). The script natives
//! `SkeletalMeshComponent.FindAnimNode(name)` and `FindSkelControl(name)` in `ParityMode::Off`, read-only, on the
//! component's own (instanced) tree. AI-assisted (Claude Code).
//!
//! **Clean room.** From `docs/verification/NATIVE_ANIM_NODE_LOOKUP.md` section 1 (#543), scoped as
//! NATIVE_TREE_INIT_OWNER_EVENT.md (#612) section 3 binds it; this lane did not read the executable. **Every rule is
//! UNVERIFIED in the running game.** Reference binds neither (the stub policy decides there). The binding is global in
//! Off (every script caller gets it), so it answers only on the path #543 read:
//!
//! - **The component's own tree:** `Animations` is set, its class derives from `Engine.AnimTree`, and its heap outer is
//!   the component (the copy's outer, #561).
//! - **Animation node by name:** None when `Animations` is None. Fast path scans `SkelComponent.AnimTickArray` in
//!   order when `SkelComponent != None && SkelComponent.Animations == Animations && !AnimTickArray.is_empty()` for the
//!   first node whose `NodeName` equals the name (whole name). Otherwise falls back to the cycle-guarded `GetNodes`
//!   pre-order walk over `Children[*].Anim` from `Animations` (`NATIVE_COMPONENT_ATTACH_SKELETAL_AND_TREE_GAPS.md`
//!   §5.3; UNVERIFIED).
//! - **Skeletal control by name:** None at once for a None name; None when there is no tree or the tree is not an
//!   `AnimTree`. Otherwise walks `SkelControlLists` in array order, each list's `ControlHead`, then the `NextControl`
//!   chain directly with no `Outer`/copy filter (`NATIVE_COMPONENT_ATTACH_SKELETAL_AND_TREE_GAPS.md` §5.3; UNVERIFIED);
//!   the first control whose `ControlName` equals the name (a whole name). A chain that loops is a `VmError::Script`.
//! - An unloaded or failed handle met on the way is #543's refusal ([`crate::world::anim_node_lookup::refusal`]),
//!   raised with nothing loaded. Nothing is written.
//!
//! A tick-list entry whose heap outer is not the component is the gather path too (review r1 of #631, item 2).
//!
//! **The current copy** (review r2 of #631, item 3). The heap outer alone does not tell the current copy's objects
//! from a stale node or control of an earlier copy on the same component, so the world keeps a record
//! ([`TreeLookups`], a VM service the binding adds): each copy's root and the objects the copy made
//! ([`record_copy`], called by the copy). A root with no record, a tick-list entry outside the root's record, or a
//! control reached through `ControlHead` or `NextControl` outside it, is the lookup's refusal: [`GATHER`] for nodes,
//! [`FOREIGN`] for controls. This record is a port device, not a game structure.
//!
//! **Which handlers the owner event may predict** (review r2 of #631, item 1). The event's preflight predicts the two
//! lookups' answers from its own scan, which holds only for this module's handlers. The record keeps the two this
//! module bound; [`bound_to_ours`] tells whether a call would run them.
//!
//! Both are bound under their package-qualified identity, `Engine` plus the key ([`ow_vm::api::Vm::register_native_in`],
//! review r1 of #631, item 4): a binding of the same key in another package does not stand for Engine's. A key already
//! bound for Engine, or VM-wide, keeps its binding (keep-existing).

use std::rc::Rc;

use ow_core::{DetMap, DetSet};
use ow_object::ids::{NameId, ObjRef};
use ow_object::value::Value;
use ow_vm::api::{NativeCall, NativeFn, Vm};
use ow_vm::error::VmError;

use crate::world::anim_tree_copy::{elements, object_of, read};
use crate::world::body_composition::field;

/// The binding's note (its rules from NATIVE_ANIM_NODE_LOOKUP.md section 1).
pub const RECORD: &str = "docs/verification/NATIVE_TREE_INIT_OWNER_EVENT.md";
pub const FIND_ANIM_NODE: &str = "SkeletalMeshComponent.FindAnimNode(name)";
pub const FIND_SKEL_CONTROL: &str = "SkeletalMeshComponent.FindSkelControl(name)";
/// The node lookup's other path (the tree's gather step), not read.
pub const GATHER: &str = "the animation-node lookup's gather path (no tick list, or not the component's own tree)";
/// The control lookup on a tree that is not the component's own (review r1 of #631, item 2).
pub const FOREIGN: &str = "the skeletal-control lookup on a tree that is not the component's own (not read)";
/// The package both natives are declared in (their package-qualified identity).
pub const PACKAGE: &str = "Engine";

/// The world's record of the binding and of each copy (module documentation).
#[derive(Default)]
pub struct TreeLookups {
    /// The handlers this module bound (None: a key that kept an earlier binding).
    anim_node: Option<NativeFn>,
    skel_control: Option<NativeFn>,
    /// Each copy's root and the objects the copy made, the root included.
    copies: DetMap<ObjRef, DetSet<ObjRef>>,
}

fn borrowed() -> VmError {
    VmError::ServiceBorrowed("TreeLookups")
}

/// Records the copy rooted at `root` with its `members` (the copy's own objects). A world without the binding keeps
/// no record.
pub fn record_copy(vm: &Vm, root: ObjRef, members: impl IntoIterator<Item = ObjRef>) -> Result<(), VmError> {
    if let Some(s) = vm.service::<TreeLookups>() {
        let mut set: DetSet<ObjRef> = members.into_iter().collect();
        set.insert(root);
        s.try_borrow_mut().map_err(|_| borrowed())?.copies.insert(root, set);
    }
    Ok(())
}

/// Whether a call of `key` (Engine's) runs the handler this module bound: false for a binding kept from before, or
/// with no record.
pub fn bound_to_ours(vm: &Vm, key: &str) -> Result<bool, VmError> {
    let Some(s) = vm.service::<TreeLookups>() else {
        return Ok(false);
    };
    let s = s.try_borrow().map_err(|_| borrowed())?;
    let ours = if key == FIND_ANIM_NODE { s.anim_node.clone() } else { s.skel_control.clone() };
    Ok(match (ours, vm.native_in(PACKAGE, key)) {
        (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(&a), Rc::as_ptr(&b)),
        _ => false,
    })
}

fn script(message: String) -> VmError {
    VmError::Script { function: "SkeletalMeshComponent.FindAnimNode / FindSkelControl".to_string(), message }
}

fn readable(vm: &Vm, o: ObjRef) -> Result<ObjRef, VmError> {
    if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) {
        return Err(crate::world::anim_node_lookup::refusal());
    }
    Ok(o)
}

fn read_checked(vm: &Vm, o: ObjRef, prop: &str) -> Result<Value, VmError> {
    super::component_setters::check_not_skipped(
        vm,
        o,
        prop,
        "SkeletalMeshComponent.FindAnimNode / FindSkelControl",
        RECORD,
    )?;
    read(vm, o, prop)
}

fn name_in(vm: &Vm, o: ObjRef, prop: &str) -> Result<NameId, VmError> {
    match read_checked(vm, o, prop)? {
        Value::Name(n) => Ok(n),
        other => Err(script(format!("{prop} holds {}, not a name", other.kind_name()))),
    }
}

fn animations_of_raw(vm: &Vm, component: ObjRef) -> Result<Option<ObjRef>, VmError> {
    Ok(object_of(&read_checked(vm, component, "Animations")?))
}

fn tree_of(vm: &Vm, component: ObjRef) -> Result<Option<ObjRef>, VmError> {
    match animations_of_raw(vm, component)? {
        Some(t) => readable(vm, t).map(Some),
        None => Ok(None),
    }
}

/// Checks `Engine.AnimTree` ancestry on `o` without loading. Preserves the write-free refusal when `o`'s class or any
/// ancestor along its super chain is an undefined stub or a marked engine-native stand-in class
/// (`ClassTable::is_native`, whose intermediate super classes are unknown), rather than treating unknown ancestry as a
/// miss.
fn is_tree(vm: &Vm, o: ObjRef) -> Result<bool, VmError> {
    let mut cursor = Some(vm.space.heap.get(o)?.class);
    while let Some(c) = cursor {
        let Some(layout) = vm.space.classes.get_layout(c) else {
            return Err(crate::world::anim_node_lookup::refusal());
        };
        if layout.path().as_str().eq_ignore_ascii_case(crate::world::anim_tree_copy::TREE) {
            return Ok(true);
        }
        if !layout.is_defined() || vm.space.classes.is_native(c) {
            return Err(crate::world::anim_node_lookup::refusal());
        }
        cursor = layout.super_class();
    }
    Ok(false)
}

/// Maximum animation nodes visited by `FindAnimNode`'s `GetNodes` walk (cycle-guarded safety cap).
const MAX_ANIM_NODES: usize = 4096;

/// Depth-first pre-order, cycle-guarded `AnimNode.GetNodes` walk over `root` and `Children[*].Anim`
/// (`NATIVE_COMPONENT_ATTACH_SKELETAL_AND_TREE_GAPS.md` §5.3; UNVERIFIED in game). Read-only, load-free.
fn gather_anim_nodes(vm: &Vm, root: ObjRef) -> Result<Vec<ObjRef>, VmError> {
    let mut seen = DetSet::new();
    let mut nodes = Vec::new();
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        if !seen.insert(node) {
            continue;
        }
        if nodes.len() >= MAX_ANIM_NODES {
            return Err(script(format!("animation tree exceeded {MAX_ANIM_NODES} nodes")));
        }
        readable(vm, node)?;
        nodes.push(node);
        let class = vm.space.heap.get(node)?.class;
        if vm.space.prop(class, "Children").is_some() {
            let children = elements(&read_checked(vm, node, "Children")?, "Children")?;
            let mut child_anims = Vec::with_capacity(children.len());
            for entry in &children {
                if let Some(child) = object_of(&field(vm, entry, "Anim", "AnimBlendChild")?) {
                    child_anims.push(child);
                }
            }
            for child in child_anims.into_iter().rev() {
                stack.push(child);
            }
        }
    }
    Ok(nodes)
}

/// `FindAnimNode(name)` on `component` (`NATIVE_COMPONENT_ATTACH_SKELETAL_AND_TREE_GAPS.md` §5.3; UNVERIFIED in game):
/// fast path scans `SkelComponent.AnimTickArray` when `SkelComponent != None && SkelComponent.Animations == Animations
/// && !AnimTickArray.is_empty()`; otherwise runs the pre-order cycle-guarded `GetNodes` walk over `Animations`
/// (`Children[*].Anim`). No `Outer` or copy-membership filter.
pub fn find_anim_node(vm: &Vm, component: ObjRef, name: NameId) -> Result<Option<ObjRef>, VmError> {
    let component = readable(vm, component)?;
    let Some(root) = tree_of(vm, component)? else {
        return Ok(None);
    };
    let root_cls = vm.space.heap.get(root)?.class;
    let fast_owner = if vm.space.prop(root_cls, "SkelComponent").is_some() {
        object_of(&read_checked(vm, root, "SkelComponent")?)
    } else {
        None
    };
    if let Some(skel) = fast_owner {
        let skel = if skel == component { skel } else { readable(vm, skel)? };
        if tree_of(vm, skel)? == Some(root) {
            let ticks = elements(&read_checked(vm, skel, "AnimTickArray")?, "AnimTickArray")?;
            if !ticks.is_empty() {
                for t in &ticks {
                    let Some(node) = object_of(t) else { continue };
                    let node = readable(vm, node)?;
                    if name_in(vm, node, "NodeName")? == name {
                        return Ok(Some(node));
                    }
                }
                return Ok(None);
            }
        }
    }
    for node in gather_anim_nodes(vm, root)? {
        if name_in(vm, node, "NodeName")? == name {
            return Ok(Some(node));
        }
    }
    Ok(None)
}

/// `FindSkelControl(name)` on `component` (`NATIVE_COMPONENT_ATTACH_SKELETAL_AND_TREE_GAPS.md` §5.3; UNVERIFIED in
/// game): walks `SkelControlLists[*].ControlHead` -> `NextControl` directly on any resident `AnimTree`, with no
/// `Outer` or copy-membership filter.
pub fn find_skel_control(vm: &Vm, component: ObjRef, name: NameId) -> Result<Option<ObjRef>, VmError> {
    if name == NameId::NONE {
        return Ok(None);
    }
    let component = readable(vm, component)?;
    let Some(root) = animations_of_raw(vm, component)? else {
        return Ok(None);
    };
    // Check `AnimTree` class ancestry strictly BEFORE residency so non-`AnimTree` roots return `Ok(None)`.
    if !is_tree(vm, root)? {
        return Ok(None);
    }
    let root = readable(vm, root)?;
    for list in elements(&read_checked(vm, root, "SkelControlLists")?, "SkelControlLists")? {
        let mut seen = DetSet::new();
        let mut next = object_of(&field(vm, &list, "ControlHead", "SkelControlListHead")?);
        while let Some(c) = next {
            if !seen.insert(c) {
                return Err(script("a skeletal control list that loops back on itself".into()));
            }
            let c = readable(vm, c)?;
            if name_in(vm, c, "ControlName")? == name {
                return Ok(Some(c));
            }
            next = object_of(&read_checked(vm, c, "NextControl")?);
        }
    }
    Ok(None)
}

fn args(c: &NativeCall<'_>, what: &str) -> Result<(ObjRef, NameId), VmError> {
    let component = c.this.ok_or_else(|| script(format!("{what} called without an object")))?;
    match c.arg(0)? {
        Value::Name(n) => Ok((component, *n)),
        other => Err(script(format!("{what}'s argument is {}, not a name", other.kind_name()))),
    }
}

fn anim_node_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let (component, name) = args(c, FIND_ANIM_NODE)?;
    Ok(Value::Object(find_anim_node(c.vm, component, name)?))
}

fn skel_control_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let (component, name) = args(c, FIND_SKEL_CONTROL)?;
    Ok(Value::Object(find_skel_control(c.vm, component, name)?))
}

/// Binds both natives for [`PACKAGE`] (Off only; the caller checks the mode). A key bound first for Engine, or
/// VM-wide, keeps its binding; one bound only in another package does not count.
pub(crate) fn register(vm: &mut Vm) -> Result<(), VmError> {
    let bind = |vm: &mut Vm, key: &str, f: NativeFn| -> Result<Option<NativeFn>, VmError> {
        if vm.is_bound_in(PACKAGE, key) {
            return Ok(None);
        }
        vm.register_native_in(PACKAGE, key, f.clone())?;
        Ok(Some(f))
    };
    let anim_node = bind(vm, FIND_ANIM_NODE, Rc::new(anim_node_native))?;
    let skel_control = bind(vm, FIND_SKEL_CONTROL, Rc::new(skel_control_native))?;
    match vm.service::<TreeLookups>() {
        Some(s) => {
            let mut s = s.try_borrow_mut().map_err(|_| borrowed())?;
            s.anim_node = s.anim_node.take().or(anim_node);
            s.skel_control = s.skel_control.take().or(skel_control);
        }
        None => {
            vm.add_service(TreeLookups { anim_node, skel_control, copies: DetMap::new() })?;
        }
    }
    Ok(())
}

