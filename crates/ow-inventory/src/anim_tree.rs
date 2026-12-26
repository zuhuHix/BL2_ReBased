//! Owner: lane IMPL-SETANIMTREETEMPLATE, closed by lane IMPL-INVENTORY-EQUIP-AND-ANIM-TREE from
//! `NATIVE_INVENTORY_EQUIP_AND_ANIM_TREE.md` section 6 (clean room). `SkeletalMeshComponent.SetAnimTreeTemplate` in
//! `ParityMode::Off`. Every rule is **UNVERIFIED in the running game.**
//!
//! **Teardown (`ClearAnimTree`, sections 6.1-6.3):**
//! 1. **`AnimTickArray` camera-anim stop (`TICK_NODES` retired):** walks `AnimTickArray` in ascending index order; for
//!    each `Engine.AnimNodeSequence` subclass whose `ActiveCameraAnimInstance` is non-`None`, stops the instance
//!    (`bFinished = true`, clears `MoveTrack`/`MoveInst`/`SourceAnimNode`, sets `bAutoReleaseWhenFinished = true`,
//!    clears `node.ActiveCameraAnimInstance = None`). An `InterpGroupInst` with non-`None` `Group` returns a narrow
//!    `NotYet { LayerAbsent }` (`CAMERA_INTERP_GROUP`) before any write.
//! 2. **Pooled `AnimNodeSequence` registry (`REGISTRY_ENTRY` retired):** requires the [`ComponentRegistry`] service on
//!    the VM (else `NotYet { LayerAbsent }`), then runs Pass 1 (`state == 2` matching `component`: unlinks first
//!    matching child in each `Engine.AnimNodeSlot` parent's `Children`, clearing `Anim`/`bMirrorSkeleton`/`bIsAdditive`,
//!    and transitions `2 -> 3`) followed immediately by Pass 2 (`state == 3` matching `component`: sets `state = 0`,
//!    resets sequence node fields, and clears matching `AnimGroups` `SynchMaster`/`NotifyMaster` with
//!    `SynchPctPosition = 0.0`).
//! 3. **`Animations` tree hook (`CURRENT_TREE` retired):** `GetAnimTree()`'s teardown hook is a pure no-op. Teardown
//!    clears `bAnimTreeInitialised = false`, `Animations = None`, empties `LISTS`, and leaves `MorphTargetIndexMap`
//!    untouched.
//!
//! **Post-teardown & template install (`WITH_TEMPLATE`, section 6.4):**
//! 1. Unconditionally clears `component.bForceNonThreadedSkelUpdate = false`.
//! 2. When `NewTemplate == None`: sets `component.AnimTreeTemplate = None`.
//! 3. When `NewTemplate != None`: checks [`AnimTreePool`] when `bEnablePooling == true` (reusing a matching pooled
//!    tree whose node/morph/skel-control counts match `NewTemplate`) or duplicates `NewTemplate` and all reachable
//!    `AnimNode` / `MorphNodeBase` / `SkelControlBase` objects, remapping internal links; sets `component.Animations`
//!    and `component.AnimTreeTemplate = NewTemplate`; runs `InitAnimTree(bForceReinit = true)` (clearing
//!    `AnimNodeSlot.Children[1..]` if `bRebuildAnimTickArray`, rebuilding `ParentNodes`, rebuilding `AnimTickArray` and
//!    `SkelControlTickArray`, dispatching `Owner.PostInitAnimTree(component)`, and setting `bAnimTreeInitialised =
//!    true`).
//! 4. Finally, if `component.Owner != None`, dispatches `Owner.AnimTreeUpdated(component)`.
//!
//! **Only in `ParityMode::Off`.** `ParityMode::Reference` binds nothing (unchanged).

use std::rc::Rc;

use ow_core::{DetMap, DetSet, NotYet, ParityMode};
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{NameId, ObjRef, PropId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;

use crate::equip::{bad, field, object_of, read, required, write};

/// The original teardown record.
pub const RECORD: &str = "docs/verification/NATIVE_SET_ANIM_TREE_TEMPLATE.md";
/// The updated clean-room record closing all remaining `SetAnimTreeTemplate` gaps.
pub const RECORD_GAPS: &str = "docs/verification/NATIVE_INVENTORY_EQUIP_AND_ANIM_TREE.md";

/// The native key [`register`] binds in Off.
pub const SET_ANIM_TREE_TEMPLATE: &str = "SkeletalMeshComponent.SetAnimTreeTemplate(object)";

/// Narrow `NotYet { LayerAbsent }` for an active `CameraAnimInst` carrying a non-`None` Matinee `InterpGroupInst.Group`.
pub const CAMERA_INTERP_GROUP: &str =
    "SkeletalMeshComponent.SetAnimTreeTemplate: terminating CameraAnimInst.InterpGroupInst with a non-None Group requires Matinee teardown";
/// Narrow `NotYet { NotPorted }` for `AnimTree.RootMorphNodes` initialization (`NATIVE_INVENTORY_EQUIP_AND_ANIM_TREE.md`
/// section 6.6).
pub const MORPH_NODE_INIT: &str =
    "SkeletalMeshComponent.SetAnimTreeTemplate: morph node initialization (RootMorphNodes) is not ported";
/// The absent layer the registry walk names, for a world without a [`ComponentRegistry`].
pub const REGISTRY: &str = "the engine's registry of entries that name a skeletal mesh component";
pub const REGISTRY_LAYER: &str = "an engine-wide registry of component entries (the port holds none)";
/// An owner whose class chain declares no `AnimTreeUpdated` event: a data error.
pub const NO_EVENT: &str = "SetAnimTreeTemplate's owner event on a class that declares no AnimTreeUpdated";
/// An owner whose class chain declares no `PostInitAnimTree` event: a data error.
pub const NO_POST_INIT_EVENT: &str =
    "SetAnimTreeTemplate's owner event on a class that declares no PostInitAnimTree";

/// The events sent to the owner.
pub const POST_INIT_EVENT: &str = "PostInitAnimTree";
pub const EVENT: &str = "AnimTreeUpdated";

const ANIM_TREE_CLASS: &str = "Engine.AnimTree";
const ANIM_NODE_SEQUENCE_CLASS: &str = "Engine.AnimNodeSequence";
const ANIM_NODE_SLOT_CLASS: &str = "Engine.AnimNodeSlot";

/// The lists the teardown empties, in the note's order.
const LISTS: [&str; 5] = [
    "AnimTickArray",
    "AnimAlwaysTickArray",
    "SkelControlTickArray",
    "ActiveMorphs",
    "ActiveCurveMorphs",
];
const MORPH_MAP: &str = "MorphTargetIndexMap";

/// One entry in the engine-wide pooled `AnimNodeSequence` registry (`NATIVE_INVENTORY_EQUIP_AND_ANIM_TREE.md`
/// section 6.2; UNVERIFIED in game): `state == 0` free in pool, `state == 2` active in an `AnimNodeSlot`, `state == 3`
/// detached / pending return to pool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PooledSequenceEntry {
    pub node: ObjRef,
    pub state: u8,
}

/// The engine-wide pooled `AnimNodeSequence` registry walked during `ClearAnimTree` (section 6.2), as an explicit VM
/// service. A world without it returns `NotYet { LayerAbsent }`.
#[derive(Debug, Default)]
pub struct ComponentRegistry {
    pub entries: Vec<PooledSequenceEntry>,
}

/// Optional world-level `AnimTreePool` service for `SetAnimTreeTemplate` when `NewTemplate.bEnablePooling` is true
/// (`NATIVE_INVENTORY_EQUIP_AND_ANIM_TREE.md` section 6.4; UNVERIFIED in game).
#[derive(Debug, Default)]
pub struct AnimTreePool {
    pub trees: Vec<ObjRef>,
}

/// Adds an empty [`ComponentRegistry`] to `vm`'s world unless one is there (world set-up).
pub fn add_empty_registry(vm: &mut Vm) -> Result<(), VmError> {
    if vm.service::<ComponentRegistry>().is_none() {
        vm.add_service(ComponentRegistry::default())?;
    }
    Ok(())
}

/// Adds an empty [`AnimTreePool`] to `vm`'s world unless one is there.
pub fn add_empty_anim_tree_pool(vm: &mut Vm) -> Result<(), VmError> {
    if vm.service::<AnimTreePool>().is_none() {
        vm.add_service(AnimTreePool::default())?;
    }
    Ok(())
}

/// Opt-in `ParityMode::Off` policy enabling clean, deterministic First-Hour fallbacks for `SetAnimTreeTemplate`:
/// missing `ComponentRegistry` layer, active `CameraAnimInst` with Matinee `InterpGroupInst.Group`, unported
/// `RootMorphNodes` init ([`MORPH_NODE_INIT`]), unported per-node `InitAnim` subclass overrides, and non-empty
/// `MorphSets`. Every fallback rule is **UNVERIFIED** in the running game. Default `Off` and `Reference` remain strict.
#[derive(Debug, Clone, Copy, Default)]
pub struct AnimTreeFallbackPolicy;

/// Installs [`AnimTreeFallbackPolicy`] on `vm` (idempotent; strictly no-op outside `ParityMode::Off`).
pub fn enable_anim_tree_fallback(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    if vm.service::<AnimTreeFallbackPolicy>().is_none() {
        vm.add_service(AnimTreeFallbackPolicy)?;
    }
    Ok(())
}

fn fallback_enabled(vm: &Vm) -> bool {
    vm.parity == ParityMode::Off && vm.service::<AnimTreeFallbackPolicy>().is_some()
}

const WHAT: &str = "SkeletalMeshComponent.SetAnimTreeTemplate";

fn is_not_resident(vm: &Vm, o: ObjRef) -> Result<bool, VmError> {
    let x = vm.space.heap.get(o)?;
    let stand_in = vm
        .space
        .classes
        .get_layout(x.class)
        .is_none_or(|l| !l.is_defined() || x.slots.len() < l.slot_count() as usize);
    Ok(stand_in || vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o))
}

fn require_resident(vm: &Vm, o: ObjRef, label: &str) -> Result<(), VmError> {
    if is_not_resident(vm, o)? {
        return Err(NotYet::not_read(
            format!("{WHAT}: {label} ({}) is not loaded (a load is a write)", ow_attr::eval::class_path(&vm.space, o)),
            RECORD_GAPS,
        )
        .into());
    }
    Ok(())
}

fn is_a_path(space: &ObjectSpace, o: ObjRef, target: &str) -> Result<bool, VmError> {
    let class = space.heap.get(o)?.class;
    if !space.classes.get_layout(class).is_some_and(|l| l.is_defined()) {
        return Err(NotYet::not_read(
            format!("{WHAT}: class of {} is an undefined stub", ow_attr::eval::class_path(space, o)),
            RECORD_GAPS,
        )
        .into());
    }
    Ok(match space.classes.by_path(target) {
        Some(base) => space.classes.is_child_of(class, base),
        None => false,
    })
}

fn declared_scalar(vm: &Vm, o: ObjRef, name: &str) -> Result<(PropId, PropKind), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm
        .space
        .prop(class, name)
        .ok_or_else(|| bad(WHAT, format!("{} declares no {name}", ow_attr::eval::class_path(&vm.space, o))))?;
    let decl = vm
        .space
        .classes
        .decl(p)
        .ok_or_else(|| bad(WHAT, format!("{name} has no declaration")))?;
    if decl.array_dim != 1 {
        return Err(bad(
            WHAT,
            format!("{}.{name} is not scalar (array_dim {})", ow_attr::eval::class_path(&vm.space, o), decl.array_dim),
        ));
    }
    Ok((p, decl.kind.clone()))
}

fn want_scalar(vm: &Vm, o: ObjRef, name: &str, ok: fn(&PropKind) -> bool, as_: &str) -> Result<PropId, VmError> {
    let (p, kind) = declared_scalar(vm, o, name)?;
    if ok(&kind) {
        Ok(p)
    } else {
        Err(bad(
            WHAT,
            format!("{}.{name} is declared as {kind:?}, not {as_}", ow_attr::eval::class_path(&vm.space, o)),
        ))
    }
}

fn set_struct_field(space: &ObjectSpace, v: &mut Value, name: &str, x: Value) -> Result<(), VmError> {
    let kind = v.kind_name();
    let s = v
        .struct_mut()
        .ok_or_else(|| bad(WHAT, format!("expected a struct setting {name}, found {kind}")))?;
    let layout = space
        .classes
        .struct_layout(s.ty)
        .ok_or_else(|| bad(WHAT, format!("struct {:?} has no layout", s.ty)))?;
    let (i, decl) = space
        .names
        .find(name)
        .and_then(|id| layout.field(id))
        .ok_or_else(|| bad(WHAT, format!("struct {} declares no {name}", layout.path().as_str())))?;
    if decl.array_dim != 1 {
        return Err(bad(
            WHAT,
            format!("struct {} field {name} is not scalar (array_dim {})", layout.path().as_str(), decl.array_dim),
        ));
    }
    let slot = s
        .fields
        .get_mut(usize::try_from(i).map_err(|_| bad(WHAT, "struct field index past usize"))?)
        .ok_or_else(|| bad(WHAT, format!("struct {} lacks field {name}", layout.path().as_str())))?;
    *slot = x;
    Ok(())
}

/// Component declarations checked before any write.
fn schemas(vm: &Vm, component: ObjRef) -> Result<(), VmError> {
    for name in ["AnimTreeTemplate", "Animations", "Owner"] {
        want_scalar(vm, component, name, |k| matches!(k, PropKind::Object { .. }), "a scalar object reference")?;
    }
    want_scalar(vm, component, "bAnimTreeInitialised", |k| matches!(k, PropKind::Bool), "a scalar bool")?;
    want_scalar(vm, component, "bForceNonThreadedSkelUpdate", |k| matches!(k, PropKind::Bool), "a scalar bool")?;
    for name in LISTS {
        want_scalar(vm, component, name, |k| matches!(k, PropKind::Array(_)), "a dynamic array")?;
    }
    want_scalar(vm, component, MORPH_MAP, |k| matches!(k, PropKind::Map { .. }), "a map")?;
    Ok(())
}

/// Reachable graph gathered from an `AnimTree` (template or pooled tree) without modifying the heap.
struct GatheredTree {
    /// All reachable `AnimNode`s in DFS order, starting with `root` at index 0.
    nodes: Vec<ObjRef>,
    /// All reachable `MorphNodeBase`s in DFS order.
    morphs: Vec<ObjRef>,
    /// All reachable `SkelControlBase`s in `SkelControlLists` order (walking `ControlHead` -> `NextControl`).
    controls: Vec<ObjRef>,
}

fn child_anims(vm: &Vm, node: ObjRef) -> Result<Vec<ObjRef>, VmError> {
    let Some(v) = read(vm, node, "Children")? else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for entry in ow_attr::eval::elements("Children", &v)? {
        if let Some(child) = object_of(&field(vm, entry, "Anim")?, WHAT)? {
            out.push(child);
        }
    }
    Ok(out)
}

fn gather_tree(vm: &Vm, root: ObjRef) -> Result<GatheredTree, VmError> {
    require_resident(vm, root, "AnimTree root")?;
    let mut nodes = Vec::new();
    let mut seen_nodes = DetSet::new();
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        if !seen_nodes.insert(n) {
            continue;
        }
        require_resident(vm, n, "AnimNode")?;
        nodes.push(n);
        let children = child_anims(vm, n)?;
        for c in children.into_iter().rev() {
            if !seen_nodes.contains(&c) {
                stack.push(c);
            }
        }
    }

    let mut morphs = Vec::new();
    let mut seen_morphs = DetSet::new();
    if let Some(v) = read(vm, root, "RootMorphNodes")? {
        let mut mstack = Vec::new();
        for elem in ow_attr::eval::elements("RootMorphNodes", &v)?.iter().rev() {
            if let Some(m) = object_of(elem, WHAT)? {
                mstack.push(m);
            }
        }
        while let Some(m) = mstack.pop() {
            if !seen_morphs.insert(m) {
                continue;
            }
            require_resident(vm, m, "MorphNodeBase")?;
            morphs.push(m);
            if let Some(conns) = read(vm, m, "NodeConns")? {
                for conn in ow_attr::eval::elements("NodeConns", &conns)?.iter().rev() {
                    if let Ok(cn) = field(vm, conn, "ChildNodes") {
                        for child in ow_attr::eval::elements("ChildNodes", &cn)?.iter().rev() {
                            if let Some(cm) = object_of(child, WHAT)? {
                                if !seen_morphs.contains(&cm) {
                                    mstack.push(cm);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    let mut controls = Vec::new();
    let mut seen_controls = DetSet::new();
    if let Some(v) = read(vm, root, "SkelControlLists")? {
        for head_entry in ow_attr::eval::elements("SkelControlLists", &v)? {
            let mut chain_seen = DetSet::new();
            let mut cur = object_of(&field(vm, head_entry, "ControlHead")?, WHAT)?;
            while let Some(ctrl) = cur {
                if !chain_seen.insert(ctrl) {
                    return Err(bad(WHAT, "a skeletal control list that loops back on itself"));
                }
                require_resident(vm, ctrl, "SkelControlBase")?;
                if seen_controls.insert(ctrl) {
                    controls.push(ctrl);
                }
                cur = match read(vm, ctrl, "NextControl")? {
                    Some(nv) => object_of(&nv, WHAT)?,
                    None => None,
                };
            }
        }
    }

    Ok(GatheredTree { nodes, morphs, controls })
}

/// Planned camera-anim stops from `AnimTickArray` (`TICK_NODES`, section 6.1).
struct PlannedCameraStop {
    node: ObjRef,
    cam: ObjRef,
}

/// Planned teardown & optional template install, fully validated before any write.
struct Plan {
    camera_stops: Vec<PlannedCameraStop>,
    has_registry_matches: bool,
    template: Option<TemplatePlan>,
}

struct TemplatePlan {
    template: ObjRef,
    pooling: bool,
    gathered: GatheredTree,
    /// Pool index if a matching pooled tree was found and validated in `AnimTreePool`.
    pool_hit: Option<(usize, ObjRef, GatheredTree)>,
}

fn validate_sequence_reset_schema(vm: &Vm, node: ObjRef) -> Result<(), VmError> {
    want_scalar(vm, node, "SkelComponent", |k| matches!(k, PropKind::Object { .. }), "a scalar object reference")?;
    want_scalar(vm, node, "ParentNodes", |k| matches!(k, PropKind::Array(_)), "a dynamic array")?;
    want_scalar(vm, node, "AnimSeqName", |k| matches!(k, PropKind::Name), "a scalar name")?;
    want_scalar(vm, node, "AnimSeq", |k| matches!(k, PropKind::Object { .. }), "a scalar object reference")?;
    want_scalar(vm, node, "MetaDataSkelControlList", |k| matches!(k, PropKind::Array(_)), "a dynamic array")?;
    for b in ["bPlaying", "bRelevant", "bJustBecameRelevant", "bTickDuringPausedAnims", "bDisableCaching"] {
        want_scalar(vm, node, b, |k| matches!(k, PropKind::Bool), "a scalar bool")?;
    }
    want_scalar(vm, node, "ActiveCameraAnimInstance", |k| matches!(k, PropKind::Object { .. }), "a scalar object reference")?;
    for f in ["CurrentTime", "PreviousTime", "NodeTotalWeight"] {
        want_scalar(vm, node, f, |k| matches!(k, PropKind::Float | PropKind::FloatAttribute), "a scalar float")?;
    }
    Ok(())
}

fn validate_anim_groups_schema(vm: &Vm, tree: ObjRef) -> Result<(), VmError> {
    let Some(v) = read(vm, tree, "AnimGroups")? else {
        return Ok(());
    };
    for g in ow_attr::eval::elements("AnimGroups", &v)? {
        let _ = object_of(&field(vm, g, "SynchMaster")?, WHAT)?;
        let _ = object_of(&field(vm, g, "NotifyMaster")?, WHAT)?;
        match field(vm, g, "SynchPctPosition")? {
            Value::Float(_) => {}
            other => return Err(bad(WHAT, format!("AnimGroups.SynchPctPosition holds {}, not float", other.kind_name()))),
        }
    }
    Ok(())
}

/// Write-free, load-free preflight of `SetAnimTreeTemplate(NewTemplate)`.
fn preflight(vm: &Vm, component: ObjRef, template: Option<ObjRef>) -> Result<Plan, VmError> {
    let fallback = fallback_enabled(vm);
    require_resident(vm, component, "component")?;
    schemas(vm, component)?;

    // 1. Registry layer presence (must exist even if empty unless Off fallback is enabled).
    let reg_entries: Vec<PooledSequenceEntry> = match vm.service::<ComponentRegistry>() {
        Some(registry) => registry
            .try_borrow()
            .map_err(|_| VmError::ServiceBorrowed("ComponentRegistry"))?
            .entries
            .clone(),
        None if fallback => Vec::new(),
        None => return Err(NotYet::layer_absent(REGISTRY, REGISTRY_LAYER, RECORD).into()),
    };

    // 2. Preflight TICK_NODES (section 6.1): AnimNodeSequence elements in AnimTickArray with ActiveCameraAnimInstance.
    let mut camera_stops = Vec::new();
    let tick_array = required(vm, component, "AnimTickArray", WHAT)?;
    for elem in ow_attr::eval::elements("AnimTickArray", &tick_array)? {
        let Some(node) = object_of(elem, WHAT)? else {
            continue;
        };
        if !is_a_path(&vm.space, node, ANIM_NODE_SEQUENCE_CLASS)? {
            continue;
        }
        require_resident(vm, node, "AnimTickArray sequence node")?;
        want_scalar(vm, node, "ActiveCameraAnimInstance", |k| matches!(k, PropKind::Object { .. }), "a scalar object reference")?;
        let Some(cam) = object_of(&required(vm, node, "ActiveCameraAnimInstance", WHAT)?, WHAT)? else {
            continue;
        };
        require_resident(vm, cam, "ActiveCameraAnimInstance")?;
        for b in ["bFinished", "bAutoReleaseWhenFinished"] {
            want_scalar(vm, cam, b, |k| matches!(k, PropKind::Bool), "a scalar bool")?;
        }
        for o in ["MoveTrack", "MoveInst", "SourceAnimNode", "InterpGroupInst"] {
            want_scalar(vm, cam, o, |k| matches!(k, PropKind::Object { .. }), "a scalar object reference")?;
        }
        if let Some(igi) = object_of(&required(vm, cam, "InterpGroupInst", WHAT)?, WHAT)? {
            require_resident(vm, igi, "InterpGroupInst")?;
            want_scalar(vm, igi, "Group", |k| matches!(k, PropKind::Object { .. }), "a scalar object reference")?;
            if object_of(&required(vm, igi, "Group", WHAT)?, WHAT)?.is_some() {
                if fallback {
                    // UNVERIFIED Off-mode First-Hour fallback: skip Matinee camera-track teardown.
                    continue;
                }
                return Err(NotYet::layer_absent(CAMERA_INTERP_GROUP, "Matinee camera-track teardown", RECORD_GAPS).into());
            }
        }
        camera_stops.push(PlannedCameraStop { node, cam });
    }

    // 3. Preflight REGISTRY_ENTRY (section 6.2): validate matching state 2 / state 3 pooled entries.
    let mut has_registry_matches = false;
    for entry in &reg_entries {
        if entry.state != 2 && entry.state != 3 {
            continue;
        }
        require_resident(vm, entry.node, "pooled AnimNodeSequence")?;
        want_scalar(vm, entry.node, "SkelComponent", |k| matches!(k, PropKind::Object { .. }), "a scalar object reference")?;
        if object_of(&required(vm, entry.node, "SkelComponent", WHAT)?, WHAT)? != Some(component) {
            continue;
        }
        has_registry_matches = true;
        validate_sequence_reset_schema(vm, entry.node)?;
        if entry.state == 2 {
            let parents = required(vm, entry.node, "ParentNodes", WHAT)?;
            for pe in ow_attr::eval::elements("ParentNodes", &parents)? {
                let Some(parent) = object_of(pe, WHAT)? else {
                    continue;
                };
                if !is_a_path(&vm.space, parent, ANIM_NODE_SLOT_CLASS)? {
                    continue;
                }
                require_resident(vm, parent, "AnimNodeSlot parent")?;
                let children = required(vm, parent, "Children", WHAT)?;
                for ch in ow_attr::eval::elements("Children", &children)? {
                    let _ = object_of(&field(vm, ch, "Anim")?, WHAT)?;
                    match field(vm, ch, "bMirrorSkeleton")? {
                        Value::Bool(_) => {}
                        other => return Err(bad(WHAT, format!("Children.bMirrorSkeleton holds {}, not bool", other.kind_name()))),
                    }
                    match field(vm, ch, "bIsAdditive")? {
                        Value::Bool(_) => {}
                        other => return Err(bad(WHAT, format!("Children.bIsAdditive holds {}, not bool", other.kind_name()))),
                    }
                }
            }
        }
    }
    if has_registry_matches
        && let Some(anim) = object_of(&required(vm, component, "Animations", WHAT)?, WHAT)?
        && is_a_path(&vm.space, anim, ANIM_TREE_CLASS)?
    {
        require_resident(vm, anim, "current AnimTree")?;
        validate_anim_groups_schema(vm, anim)?;
    }

    // 4. Preflight WITH_TEMPLATE (section 6.4).
    let template_plan = if let Some(t) = template {
        if !is_a_path(&vm.space, t, ANIM_TREE_CLASS)? {
            return Err(bad(
                WHAT,
                format!("NewTemplate {} is not an {ANIM_TREE_CLASS}", ow_attr::eval::class_path(&vm.space, t)),
            ));
        }
        require_resident(vm, t, "NewTemplate")?;
        let pooling = match read(vm, t, "bEnablePooling")? {
            Some(Value::Bool(b)) => b,
            Some(other) => return Err(bad(WHAT, format!("bEnablePooling holds {}, not bool", other.kind_name()))),
            None => false,
        };
        let gathered = gather_tree(vm, t)?;
        let mut pool_hit = None;
        if pooling
            && let Some(pool_svc) = vm.service::<AnimTreePool>()
        {
            let pool_trees = pool_svc
                .try_borrow()
                .map_err(|_| VmError::ServiceBorrowed("AnimTreePool"))?
                .trees
                .clone();
            for (idx, pt) in pool_trees.into_iter().enumerate() {
                require_resident(vm, pt, "pooled AnimTree")?;
                if let Some(v) = read(vm, pt, "AnimTreeTemplate")?
                    && object_of(&v, WHAT)? == Some(t)
                {
                    let pg = gather_tree(vm, pt)?;
                    let same_classes = |a: &[ObjRef], b: &[ObjRef]| -> Result<bool, VmError> {
                        if a.len() != b.len() {
                            return Ok(false);
                        }
                        for (&x, &y) in a.iter().zip(b.iter()) {
                            if vm.space.heap.get(x)?.class != vm.space.heap.get(y)?.class {
                                return Ok(false);
                            }
                        }
                        Ok(true)
                    };
                    if same_classes(&pg.nodes, &gathered.nodes)?
                        && same_classes(&pg.morphs, &gathered.morphs)?
                        && same_classes(&pg.controls, &gathered.controls)?
                    {
                        pool_hit = Some((idx, pt, pg));
                        break;
                    }
                }
            }
        }
        Some(TemplatePlan {
            template: t,
            pooling,
            gathered,
            pool_hit,
        })
    } else {
        None
    };

    Ok(Plan {
        camera_stops,
        has_registry_matches,
        template: template_plan,
    })
}

/// Resolves and entry-checks post-write owner event dispatches (`PostInitAnimTree` and `AnimTreeUpdated`)
/// before `ClearAnimTree` or `install_template` mutates any heap state.
fn preflight_owner_events(vm: &mut Vm, component: ObjRef, has_template: bool) -> Result<(), VmError> {
    let Some(owner) = object_of(&required(vm, component, "Owner", WHAT)?, WHAT)? else {
        return Ok(());
    };
    let (class, state) = {
        let x = vm.space.heap.get(owner)?;
        (x.class, x.state)
    };
    let has_parent_anim = match read(vm, component, "ParentAnimComponent")? {
        Some(v) => object_of(&v, WHAT)?.is_some(),
        None => false,
    };
    if has_template && !has_parent_anim {
        let found = match vm.find_loaded_method(class, POST_INIT_EVENT, state) {
            Some(f) => f,
            None => vm.find_method(class, POST_INIT_EVENT, state)?,
        };
        let Some(f) = found else {
            return Err(bad(WHAT, NO_POST_INIT_EVENT));
        };
        vm.check_call(f, vec![Value::Object(Some(component))])?;
    }
    let found = match vm.find_loaded_method(class, EVENT, state) {
        Some(f) => f,
        None => vm.find_method(class, EVENT, state)?,
    };
    let Some(f) = found else {
        return Err(bad(WHAT, NO_EVENT));
    };
    vm.check_call(f, vec![Value::Object(Some(component))])?;
    Ok(())
}

/// Runs `ClearAnimTree` teardown writes (sections 6.1-6.3).
fn clear_anim_tree(vm: &mut Vm, component: ObjRef, plan: &Plan) -> Result<(), VmError> {
    // 1. StopCameraAnim on AnimTickArray AnimNodeSequence entries (section 6.1).
    for stop in &plan.camera_stops {
        write(vm, stop.cam, "bFinished", Value::Bool(true), WHAT)?;
        write(vm, stop.cam, "MoveTrack", Value::Object(None), WHAT)?;
        write(vm, stop.cam, "MoveInst", Value::Object(None), WHAT)?;
        write(vm, stop.cam, "SourceAnimNode", Value::Object(None), WHAT)?;
        write(vm, stop.cam, "bAutoReleaseWhenFinished", Value::Bool(true), WHAT)?;
        write(vm, stop.node, "ActiveCameraAnimInstance", Value::Object(None), WHAT)?;
    }

    // 2. Pooled AnimNodeSequence registry Pass 1 (state 2 -> 3) and Pass 2 (state 3 -> 0) (section 6.2).
    if plan.has_registry_matches {
        let current_tree = match object_of(&required(vm, component, "Animations", WHAT)?, WHAT)? {
            Some(a) if is_a_path(&vm.space, a, ANIM_TREE_CLASS)? => Some(a),
            _ => None,
        };
        let len = vm
            .service::<ComponentRegistry>()
            .ok_or_else(|| bad(WHAT, "ComponentRegistry disappeared"))?
            .try_borrow()
            .map_err(|_| VmError::ServiceBorrowed("ComponentRegistry"))?
            .entries
            .len();

        // Pass 1: state == 2 matching component.
        for i in 0..len {
            let Some(entry) = vm
                .service::<ComponentRegistry>()
                .ok_or_else(|| bad(WHAT, "ComponentRegistry disappeared"))?
                .try_borrow()
                .map_err(|_| VmError::ServiceBorrowed("ComponentRegistry"))?
                .entries
                .get(i)
                .copied()
            else {
                break;
            };
            if entry.state != 2 {
                continue;
            }
            if object_of(&required(vm, entry.node, "SkelComponent", WHAT)?, WHAT)? != Some(component) {
                continue;
            }
            let parent_val = required(vm, entry.node, "ParentNodes", WHAT)?;
            let mut parents = Vec::new();
            for v in ow_attr::eval::elements("ParentNodes", &parent_val)? {
                if let Some(p) = object_of(v, WHAT)? {
                    parents.push(p);
                }
            }
            for parent in parents {
                if !is_a_path(&vm.space, parent, ANIM_NODE_SLOT_CLASS)? {
                    continue;
                }
                let mut children = ow_attr::eval::elements("Children", &required(vm, parent, "Children", WHAT)?)?.to_vec();
                let mut changed = false;
                for ch in &mut children {
                    if object_of(&field(vm, ch, "Anim")?, WHAT)? == Some(entry.node) {
                        set_struct_field(&vm.space, ch, "Anim", Value::Object(None))?;
                        set_struct_field(&vm.space, ch, "bMirrorSkeleton", Value::Bool(false))?;
                        set_struct_field(&vm.space, ch, "bIsAdditive", Value::Bool(false))?;
                        changed = true;
                        break;
                    }
                }
                if changed {
                    write(vm, parent, "Children", Value::array(children), WHAT)?;
                }
            }
            if let Some(slot) = vm
                .service::<ComponentRegistry>()
                .ok_or_else(|| bad(WHAT, "ComponentRegistry disappeared"))?
                .try_borrow_mut()
                .map_err(|_| VmError::ServiceBorrowed("ComponentRegistry"))?
                .entries
                .get_mut(i)
            {
                slot.state = 3;
            }
        }

        // Pass 2: state == 3 matching component (including entries transitioned 2 -> 3 in Pass 1).
        for i in 0..len {
            let Some(entry) = vm
                .service::<ComponentRegistry>()
                .ok_or_else(|| bad(WHAT, "ComponentRegistry disappeared"))?
                .try_borrow()
                .map_err(|_| VmError::ServiceBorrowed("ComponentRegistry"))?
                .entries
                .get(i)
                .copied()
            else {
                break;
            };
            if entry.state != 3 {
                continue;
            }
            if object_of(&required(vm, entry.node, "SkelComponent", WHAT)?, WHAT)? != Some(component) {
                continue;
            }
            if let Some(slot) = vm
                .service::<ComponentRegistry>()
                .ok_or_else(|| bad(WHAT, "ComponentRegistry disappeared"))?
                .try_borrow_mut()
                .map_err(|_| VmError::ServiceBorrowed("ComponentRegistry"))?
                .entries
                .get_mut(i)
            {
                slot.state = 0;
            }
            write(vm, entry.node, "AnimSeqName", Value::Name(NameId::NONE), WHAT)?;
            write(vm, entry.node, "AnimSeq", Value::Object(None), WHAT)?;
            write(vm, entry.node, "SkelComponent", Value::Object(None), WHAT)?;
            write(vm, entry.node, "ParentNodes", Value::array(Vec::new()), WHAT)?;
            write(vm, entry.node, "MetaDataSkelControlList", Value::array(Vec::new()), WHAT)?;
            for b in ["bPlaying", "bRelevant", "bJustBecameRelevant", "bTickDuringPausedAnims", "bDisableCaching"] {
                write(vm, entry.node, b, Value::Bool(false), WHAT)?;
            }
            write(vm, entry.node, "ActiveCameraAnimInstance", Value::Object(None), WHAT)?;
            for f in ["CurrentTime", "PreviousTime", "NodeTotalWeight"] {
                write(vm, entry.node, f, Value::Float(0.0), WHAT)?;
            }
            if let Some(tree) = current_tree
                && let Some(groups_val) = read(vm, tree, "AnimGroups")?
            {
                let mut groups = ow_attr::eval::elements("AnimGroups", &groups_val)?.to_vec();
                let mut any_matched = false;
                for g in &mut groups {
                    let mut matched = false;
                    if object_of(&field(vm, g, "SynchMaster")?, WHAT)? == Some(entry.node) {
                        set_struct_field(&vm.space, g, "SynchMaster", Value::Object(None))?;
                        matched = true;
                    }
                    if object_of(&field(vm, g, "NotifyMaster")?, WHAT)? == Some(entry.node) {
                        set_struct_field(&vm.space, g, "NotifyMaster", Value::Object(None))?;
                        matched = true;
                    }
                    if matched {
                        set_struct_field(&vm.space, g, "SynchPctPosition", Value::Float(0.0))?;
                        any_matched = true;
                    }
                }
                if any_matched {
                    write(vm, tree, "AnimGroups", Value::array(groups), WHAT)?;
                }
            }
        }
    }

    // 3. GetAnimTree() teardown hook is a pure no-op (section 6.3). Clear component fields.
    write(vm, component, "bAnimTreeInitialised", Value::Bool(false), WHAT)?;
    write(vm, component, "Animations", Value::Object(None), WHAT)?;
    for name in LISTS {
        write(vm, component, name, Value::array(Vec::new()), WHAT)?;
    }
    // MORPH_MAP: no write (port's layout gives a native map no script-visible value).
    Ok(())
}

/// Duplicates `src` with `outer`, copying its slot values (fresh instantiation).
fn duplicate_object(vm: &mut Vm, src: ObjRef, outer: Option<ObjRef>) -> Result<ObjRef, VmError> {
    let (class, slots) = {
        let x = vm.space.heap.get(src)?;
        (x.class, x.slots.clone())
    };
    let copy = vm.space.heap.alloc(&vm.space.classes, class, NameId::NONE, outer, Origin::Runtime)?;
    vm.space.heap.get_mut(copy)?.slots = slots;
    Ok(copy)
}

/// Remaps internal tree references (`Children`, `ParentNodes`, `SkelControlLists` / `NextControl`, `RootMorphNodes` /
/// `NodeConns.ChildNodes`) on the duplicated or re-initialized tree according to `map`.
fn remap_tree_links(vm: &mut Vm, root: ObjRef, gathered_copies: &GatheredTree, map: &DetMap<ObjRef, ObjRef>) -> Result<(), VmError> {
    let remap_ref = |o: Option<ObjRef>| o.map(|x| map.get(&x).copied().unwrap_or(x));
    for &n in &gathered_copies.nodes {
        if let Some(ch_v) = read(vm, n, "Children")? {
            let mut ch = ow_attr::eval::elements("Children", &ch_v)?.to_vec();
            for entry in &mut ch {
                let anim = object_of(&field(vm, entry, "Anim")?, WHAT)?;
                set_struct_field(&vm.space, entry, "Anim", Value::Object(remap_ref(anim)))?;
            }
            write(vm, n, "Children", Value::array(ch), WHAT)?;
        }
        if let Some(pv) = read(vm, n, "ParentNodes")? {
            let parents: Vec<Value> = ow_attr::eval::elements("ParentNodes", &pv)?
                .iter()
                .map(|e| Ok(Value::Object(remap_ref(object_of(e, WHAT)?))))
                .collect::<Result<_, VmError>>()?;
            write(vm, n, "ParentNodes", Value::array(parents), WHAT)?;
        }
    }
    if let Some(rm_v) = read(vm, root, "RootMorphNodes")? {
        let roots: Vec<Value> = ow_attr::eval::elements("RootMorphNodes", &rm_v)?
            .iter()
            .map(|e| Ok(Value::Object(remap_ref(object_of(e, WHAT)?))))
            .collect::<Result<_, VmError>>()?;
        write(vm, root, "RootMorphNodes", Value::array(roots), WHAT)?;
    }
    for &m in &gathered_copies.morphs {
        if let Some(conns_v) = read(vm, m, "NodeConns")? {
            let mut conns = ow_attr::eval::elements("NodeConns", &conns_v)?.to_vec();
            for conn in &mut conns {
                if let Ok(cn) = field(vm, conn, "ChildNodes") {
                    let remapped: Vec<Value> = ow_attr::eval::elements("ChildNodes", &cn)?
                        .iter()
                        .map(|e| Ok(Value::Object(remap_ref(object_of(e, WHAT)?))))
                        .collect::<Result<_, VmError>>()?;
                    set_struct_field(&vm.space, conn, "ChildNodes", Value::array(remapped))?;
                }
            }
            write(vm, m, "NodeConns", Value::array(conns), WHAT)?;
        }
    }
    if let Some(scl_v) = read(vm, root, "SkelControlLists")? {
        let mut scl = ow_attr::eval::elements("SkelControlLists", &scl_v)?.to_vec();
        for entry in &mut scl {
            let head = object_of(&field(vm, entry, "ControlHead")?, WHAT)?;
            set_struct_field(&vm.space, entry, "ControlHead", Value::Object(remap_ref(head)))?;
        }
        write(vm, root, "SkelControlLists", Value::array(scl), WHAT)?;
    }
    for &c in &gathered_copies.controls {
        if let Some(nv) = read(vm, c, "NextControl")? {
            let next = object_of(&nv, WHAT)?;
            write(vm, c, "NextControl", Value::Object(remap_ref(next)), WHAT)?;
        }
    }
    Ok(())
}

/// Instantiates or reuses a pooled `AnimTree` from `tp` and runs `InitAnimTree(bForceReinit = true)` (section 6.4).
fn install_template(vm: &mut Vm, component: ObjRef, tp: TemplatePlan) -> Result<(), VmError> {
    let template_ref = match read(vm, tp.template, "AnimTreeTemplate")? {
        Some(v) => object_of(&v, WHAT)?.unwrap_or(tp.template),
        None => tp.template,
    };

    let (tree, copies) = if let Some((pool_idx, pooled_tree, pooled_gathered)) = tp.pool_hit {
        // Pop from AnimTreePool and re-initialize every node/morph/control from the template.
        {
            let pool_svc = vm
                .service::<AnimTreePool>()
                .ok_or_else(|| bad(WHAT, "AnimTreePool disappeared"))?;
            let mut pool = pool_svc
                .try_borrow_mut()
                .map_err(|_| VmError::ServiceBorrowed("AnimTreePool"))?;
            if pool_idx >= pool.trees.len() {
                return Err(bad(WHAT, "AnimTreePool index out of bounds"));
            }
            pool.trees.remove(pool_idx);
        }
        let mut map = DetMap::new();
        for (&src, &dst) in tp.gathered.nodes.iter().zip(&pooled_gathered.nodes) {
            let slots = vm.space.heap.get(src)?.slots.clone();
            vm.space.heap.get_mut(dst)?.slots = slots;
            map.insert(src, dst);
        }
        for (&src, &dst) in tp.gathered.morphs.iter().zip(&pooled_gathered.morphs) {
            let slots = vm.space.heap.get(src)?.slots.clone();
            vm.space.heap.get_mut(dst)?.slots = slots;
            map.insert(src, dst);
        }
        for (&src, &dst) in tp.gathered.controls.iter().zip(&pooled_gathered.controls) {
            let slots = vm.space.heap.get(src)?.slots.clone();
            vm.space.heap.get_mut(dst)?.slots = slots;
            map.insert(src, dst);
        }
        remap_tree_links(vm, pooled_tree, &pooled_gathered, &map)?;
        if read(vm, pooled_tree, "AnimTreeTemplate")?.is_some() {
            write(vm, pooled_tree, "AnimTreeTemplate", Value::Object(Some(template_ref)), WHAT)?;
        }
        (pooled_tree, pooled_gathered)
    } else {
        // Fresh instantiation: outer is WorldInfo if bEnablePooling (world-scoped pool), else component.
        let tree_outer = if tp.pooling {
            vm.service::<ow_world::actors::Actors>()
                .and_then(|a| a.try_borrow().ok().and_then(|a| a.world_info()))
        } else {
            Some(component)
        };
        let tree = duplicate_object(vm, tp.template, tree_outer)?;
        let mut map = DetMap::new();
        map.insert(tp.template, tree);
        let mut node_copies = vec![tree];
        for &n in tp.gathered.nodes.iter().skip(1) {
            let c = duplicate_object(vm, n, Some(tree))?;
            map.insert(n, c);
            node_copies.push(c);
        }
        let mut morph_copies = Vec::with_capacity(tp.gathered.morphs.len());
        for &m in &tp.gathered.morphs {
            let c = duplicate_object(vm, m, Some(tree))?;
            map.insert(m, c);
            morph_copies.push(c);
        }
        let mut control_copies = Vec::with_capacity(tp.gathered.controls.len());
        for &sc in &tp.gathered.controls {
            let c = duplicate_object(vm, sc, Some(tree))?;
            map.insert(sc, c);
            control_copies.push(c);
        }
        let copies = GatheredTree {
            nodes: node_copies,
            morphs: morph_copies,
            controls: control_copies,
        };
        remap_tree_links(vm, tree, &copies, &map)?;
        if read(vm, tree, "AnimTreeTemplate")?.is_some() {
            write(vm, tree, "AnimTreeTemplate", Value::Object(Some(template_ref)), WHAT)?;
        }
        (tree, copies)
    };

    // Store tree in component.Animations and set AnimTreeTemplate = NewTemplate.
    write(vm, component, "Animations", Value::Object(Some(tree)), WHAT)?;
    write(vm, component, "AnimTreeTemplate", Value::Object(Some(tp.template)), WHAT)?;

    // InitAnimTree(bForceReinit = true) (section 6.4):
    // 1. Early return if ParentAnimComponent != None.
    if let Some(v) = read(vm, component, "ParentAnimComponent")?
        && object_of(&v, WHAT)?.is_some()
    {
        return Ok(());
    }

    // 2. If bRebuildAnimTickArray is true: clear Children[1..] on every AnimNodeSlot and clear the flag.
    let rebuilding = match read(vm, tree, "bRebuildAnimTickArray")? {
        Some(Value::Bool(true)) => {
            for &n in &copies.nodes {
                if is_a_path(&vm.space, n, ANIM_NODE_SLOT_CLASS)?
                    && let Some(ch_v) = read(vm, n, "Children")?
                {
                    let mut ch = ow_attr::eval::elements("Children", &ch_v)?.to_vec();
                    if ch.len() > 1 {
                        ch.truncate(1);
                        write(vm, n, "Children", Value::array(ch), WHAT)?;
                    }
                }
            }
            write(vm, tree, "bRebuildAnimTickArray", Value::Bool(false), WHAT)?;
            true
        }
        _ => false,
    };

    // Re-gather reachable nodes if Step 2 truncated AnimNodeSlot.Children[1..] so detached nodes are excluded from
    // ParentNodes, AnimTickArray, and per-node InitAnim (section 6.4).
    let active = if rebuilding {
        gather_tree(vm, tree)?
    } else {
        copies
    };

    // 3. Rebuild ParentNodes unless bParentNodeArrayBuilt is already true and not rebuilding.
    let parents_built = matches!(read(vm, tree, "bParentNodeArrayBuilt")?, Some(Value::Bool(true)));
    if rebuilding || !parents_built {
        let mut parent_map: DetMap<ObjRef, Vec<Value>> = DetMap::new();
        for &n in &active.nodes {
            parent_map.insert(n, Vec::new());
        }
        for &n in &active.nodes {
            for ch in child_anims(vm, n)? {
                parent_map.entry(ch).or_default().push(Value::Object(Some(n)));
            }
        }
        for (&n, plist) in &parent_map {
            if read(vm, n, "ParentNodes")?.is_some() {
                write(vm, n, "ParentNodes", Value::array(plist.clone()), WHAT)?;
            }
        }
        if read(vm, tree, "bParentNodeArrayBuilt")?.is_some() {
            write(vm, tree, "bParentNodeArrayBuilt", Value::Bool(true), WHAT)?;
        }
    }

    // 4. Plan full InitAnimTree (spec sections 6.4 and 6.6) before mutating TickTag, running per-node InitAnim,
    //    dispatching PostInitAnimTree, or marking bAnimTreeInitialised = true.
    //    Refuse morph-node initialization (RootMorphNodes) with NotPorted unless Off fallback is enabled.
    let fallback = fallback_enabled(vm);
    if !active.morphs.is_empty() {
        if fallback {
            // UNVERIFIED Off-mode First-Hour fallback: treat RootMorphNodes init as no-op.
            vm.log.push("SetAnimTreeTemplate fallback: skipping unported RootMorphNodes init (UNVERIFIED)".to_string());
        } else {
            return Err(NotYet::not_ported(MORPH_NODE_INIT, RECORD_GAPS).into());
        }
    }
    let tick_tag = match required(vm, component, "TickTag", WHAT)? {
        Value::Int(t) => t,
        other => return Err(bad(WHAT, format!("TickTag holds {}, not an int", other.kind_name()))),
    };
    let tag = tick_tag.wrapping_add(1);
    for &n in &active.nodes {
        if let Some(Value::Int(nt)) = read(vm, n, "NodeTickTag")?
            && nt == tag
        {
            return Err(NotYet::not_read(
                ow_world::world::anim_tree_copy::TAG_COLLISION,
                ow_world::world::anim_tree_copy::RECORD,
            )
            .into());
        }
    }
    let tree_set: DetSet<ObjRef> = active.nodes.iter().copied().collect();
    let order = ow_world::world::anim_tree_copy::tick_order(vm, tree, &tree_set, tag)?;
    let owner = object_of(&required(vm, component, "Owner", WHAT)?, WHAT)?;
    // Plan per-node InitAnim via ow-world; unsupported node subclass overrides refuse with spec section 6.6's narrow
    // NotPorted before bAnimTreeInitialised is marked true (unless Off fallback is enabled).
    let (steps, builds) = match ow_world::world::anim_node_init::plan(vm, component, &order, owner) {
        Ok(planned) => planned,
        Err(VmError::NotYet(n)) if n.what.starts_with("the per-node initialisation of ") => {
            if fallback {
                // UNVERIFIED Off-mode First-Hour fallback: skip unported per-node subclass InitAnim.
                vm.log.push(format!("SetAnimTreeTemplate fallback: skipping {} (UNVERIFIED)", n.what));
                (Vec::new(), Vec::new())
            } else {
                return Err(NotYet::not_ported(n.what, RECORD_GAPS).into());
            }
        }
        Err(e) => return Err(e),
    };
    // Plan InitTag, AnimTickRelevancyArray, AnimTickWeightsArray, MorphSets (refuses non-empty with NotPorted unless
    // Off fallback is enabled), and per-bone control arrays.
    let arrays = match ow_world::world::control_arrays::plan(vm, component, tree, tick_tag, order.len()) {
        Ok(a) => Some(a),
        Err(VmError::NotYet(n)) if fallback && n.missing == ow_core::Missing::NotPorted => {
            // UNVERIFIED Off-mode First-Hour fallback: skip unported control/morph-set array planning.
            vm.log.push(format!("SetAnimTreeTemplate fallback: skipping {} (UNVERIFIED)", n.what));
            None
        }
        Err(e) => return Err(e),
    };

    // 5. Rebuild component.AnimTickArray and tree.AnimTickArray in tick order, initialize relevancy/weight arrays,
    //    replay per-node InitAnim steps, rebuild per-bone control arrays, and record copy membership for lookups.
    write(vm, component, "TickTag", Value::Int(tag), WHAT)?;
    write(vm, component, "AnimTickArray", Value::array(Vec::new()), WHAT)?;
    let list = ow_world::world::anim_tree_copy::build_tick_list(vm, component, tree, tag)?;
    let tick_vals: Vec<Value> = list.iter().map(|&n| Value::Object(Some(n))).collect();
    write(vm, tree, "AnimTickArray", Value::array(tick_vals.clone()), WHAT)?;
    write(vm, component, "AnimTickArray", Value::array(tick_vals), WHAT)?;
    if list != order {
        return Err(bad(WHAT, "the built tick list differs from the planned one"));
    }
    if let Some(ref arrays) = arrays {
        ow_world::world::control_arrays::write_init(vm, component, arrays)?;
    }
    use ow_world::world::anim_node_init::{Step, write_head, write_tail};
    for step in &steps {
        match *step {
            Step::Tick(n) => {
                write(vm, n, "SkelComponent", Value::Object(Some(component)), WHAT)?;
                write(vm, n, "NodeTickTag", Value::Int(tag), WHAT)?;
            }
            Step::Child(n) => write(vm, n, "SkelComponent", Value::Object(Some(component)), WHAT)?,
            Step::Head(n, b) => write_head(vm, component, n, b.map(|i| &builds[i]))?,
            Step::Tail(n) => write_tail(vm, component, n)?,
        }
    }
    if let Some(ref arrays) = arrays {
        ow_world::world::control_arrays::write_arrays(vm, component, arrays, |c| c)?;
    }
    ow_world::world::tree_lookup::record_copy(vm, tree, active.nodes.iter().chain(&active.controls).copied())?;

    // 6. Dispatch Owner.PostInitAnimTree(component) when Owner != None (section 6.4 step 6).
    if let Some(owner) = owner {
        let (class, state) = {
            let x = vm.space.heap.get(owner)?;
            (x.class, x.state)
        };
        let found = match vm.find_loaded_method(class, POST_INIT_EVENT, state) {
            Some(f) => f,
            None => vm.find_method(class, POST_INIT_EVENT, state)?,
        };
        let Some(f) = found else {
            return Err(bad(WHAT, NO_POST_INIT_EVENT));
        };
        vm.call(f, Some(owner), vec![Value::Object(Some(component))])?;
    }

    // 7. Mark component initialized.
    write(vm, component, "bAnimTreeInitialised", Value::Bool(true), WHAT)
}

/// The owner's `AnimTreeUpdated(component)` event (section 6.4 step 4), after teardown/install.
fn notify_owner(vm: &mut Vm, component: ObjRef) -> Result<(), VmError> {
    let Some(owner) = object_of(&required(vm, component, "Owner", WHAT)?, WHAT)? else {
        return Ok(());
    };
    let (class, state) = {
        let x = vm.space.heap.get(owner)?;
        (x.class, x.state)
    };
    let found = match vm.find_loaded_method(class, EVENT, state) {
        Some(f) => f,
        None => vm.find_method(class, EVENT, state)?,
    };
    let Some(f) = found else {
        return Err(bad(WHAT, NO_EVENT));
    };
    vm.call(f, Some(owner), vec![Value::Object(Some(component))])?;
    Ok(())
}

fn anim_marks(vm: &Vm) -> (u64, u64, u64, u64) {
    (
        vm.space.heap.committed_writes(),
        vm.rng.draws(),
        vm.defs.load_transitions(),
        vm.class_code_loads(),
    )
}

/// `e` after the first write or class-code load: a `NotYet` marked once, its kind and record kept; any other error
/// unchanged.
fn after_writes(e: VmError) -> VmError {
    match e {
        VmError::NotYet(n) => n.after_partial_writes().into(),
        other => other,
    }
}

/// `SetAnimTreeTemplate(NewTemplate)` on `component` in Off (module documentation).
pub fn set_anim_tree_template(vm: &mut Vm, component: ObjRef, template: Option<ObjRef>) -> Result<(), VmError> {
    let plan = preflight(vm, component, template)?;
    let before = anim_marks(vm);
    let run = |vm: &mut Vm| -> Result<(), VmError> {
        preflight_owner_events(vm, component, plan.template.is_some())?;
        clear_anim_tree(vm, component, &plan)?;
        // Section 6.4 step 1: unconditionally clear bForceNonThreadedSkelUpdate right after ClearAnimTree.
        write(vm, component, "bForceNonThreadedSkelUpdate", Value::Bool(false), WHAT)?;
        match plan.template {
            Some(tp) => install_template(vm, component, tp)?,
            None => write(vm, component, "AnimTreeTemplate", Value::Object(None), WHAT)?,
        }
        notify_owner(vm, component)
    };
    run(vm).map_err(|e| if anim_marks(vm) != before { after_writes(e) } else { e })
}

fn native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let component = c.this.ok_or_else(|| bad(WHAT, "called without a component"))?;
    let template = object_of(c.arg(0)?, WHAT)?;
    set_anim_tree_template(c.vm, component, template)?;
    Ok(Value::None)
}

/// Binds the native in `ParityMode::Off`; Reference binds nothing. The registry layer is the world set-up's to add
/// ([`add_empty_registry`]).
pub fn register(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    vm.register_native(SET_ANIM_TREE_TEMPLATE, Rc::new(native))
}

#[cfg(test)]
#[path = "anim_tree_tests.rs"]
mod tests;
