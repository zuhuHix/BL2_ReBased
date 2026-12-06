//! Owner: lane IMPL-SPAWN-COMPONENT-ATTACH (decision 2026-11-19-221); gap closure by lane IMPL-COMPONENT-ATTACH-GAPS
//! (decision 2026-12-05-87). The spawn's component update in Off: each of a new actor's `Components` is attached to the
//! world's scene and gets the actor as its `Owner`. AI-assisted (Claude Code, Antigravity).
//!
//! Coded from `docs/verification/NATIVE_SPAWN_COMPONENT_ATTACH.md` (PR #605) and
//! `docs/verification/NATIVE_COMPONENT_ATTACH_AND_HIT_REGION_CAP_GAPS.md` section 2 (decision 2026-12-05-86; clean
//! room: this lane did not read the native) plus the hub's final rules on #605 r1. **Every rule is UNVERIFIED in the
//! running game.** Off only: Reference keeps the spawn as it was (R3).
//!
//! **The scene layer** ([`SceneLayer`]) moved here from `ow_inventory::attach_mesh`, which re-exports it: it is the
//! world's scene that components attach to, an explicit, empty VM service, shared by `Actor.AttachComponent` and the
//! spawn's step. The standard Off world set-up (`crate::world::World::new`, which the map load, the slice, the combat
//! run and link 9's world all build on) installs it, logged as an UNVERIFIED harness input ([`HARNESS_LINE`]). A bare
//! VM without it refuses the step with `NotYet { LayerAbsent }` ([`SCENE_LAYER`]), and only when the step has a
//! component to attach.
//!
//! **Two halves.**
//! - **The plan** ([`plan`]) is the preflight. The spawn runs it before the actor is made (after the instancing plan
//!   and the actor's own definition loads, before `vm.instantiate`), on the spawn's source, the class default or the
//!   archetype. Its `AllComponents` and `Components` are mapped through the instancing plan, so a refusal leaves no
//!   actor. It writes, loads and draws nothing, and reads with `vm.space.prop` and `vm.space.read` only. In order:
//!   1. the source's class declares `Components` and `AllComponents` as scalar dynamic arrays: else a `VmError::Script`;
//!   2. the `AllComponents` pre-pass (`ForceUpdateComponents(false, false)` -> `MarkComponentsAsDirty(false)`):
//!      - when `AllComponents` has non-null entries and `source.bStatic` or `source.bTickIsDisabled` is true:
//!        `NotYet { NotPorted }` ([`PRE_PASS`]);
//!      - otherwise every non-null entry must be one of this spawn's copies (else `NotPorted`), resident (not unloaded,
//!        failed or short-slot; else `NotPorted`), declare `bNeedsReattach`, `bAttached`, and `Owner`, and be either
//!        an unattached `AIComponent` copy with `Owner == None` or a copy with `Owner == source` (refusing external
//!        owners, ownerless attached or non-`AIComponent` entries, and attached non-`AIComponent` entries with
//!        `NotPorted`). Each supported copy is planned for `Owner` remap (when `Owner == source`) and
//!        `bNeedsReattach = true` before the `Components` loop;
//!   3. for each non-null entry of `Components`, in order:
//!      - it is one of this spawn's component copies: a template component of the instancing plan, or an inherited
//!        reference the plan stands the template's own sub-object for. Else `NotYet { NotPorted }` ([`NOT_A_COPY`]);
//!      - a duplicate reference to a template component already processed earlier in `Components` refuses with
//!        `NotYet { NotPorted }` ([`DUPLICATE`]) for non-`AIComponent` classes, and for `AIComponent` subclasses plans
//!        an `AlreadyAttachedNoOp` visit writing only `bSkipChildComponentUpdate = false` (zero duplicate `Owner`,
//!        `bAttached`, `AllComponents` append, or `publish_attach`);
//!      - that template component is resident: an unloaded or failed definition handle, or a stand-in with no slots, is
//!        `NotYet { NotPorted }` naming it;
//!      - its class declares `Owner`, `Scene`, `bAttached`, `bNeedsReattach`, `bNeedsUpdateTransform` and
//!        `bSkipChildComponentUpdate` as scalar properties with the right kinds: else a `VmError::Script`;
//!      - `ConditionalAttach` dispatch using `bAttached`, effective `bNeedsReattach` (source value OR dirtied by step 2)
//!        and `bNeedsUpdateTransform`:
//!        - `bAttached == false`: full attach (generic writes on every class; `bAttached = true` and `AllComponents`
//!          append on every subclass of `GearboxFramework.AIComponent`);
//!        - `bAttached == true && effective bNeedsReattach == true`: for `GearboxFramework.AIComponent` subclasses with
//!          null or self (`source`) `Owner`, detach then full attach (external `Owner` is `NotPorted`); for
//!          non-`AIComponent` scene classes, `NotYet { NotPorted }` ([`ATTACHED`]);
//!        - `bAttached == true && !effective bNeedsReattach && bNeedsUpdateTransform`: transform refresh
//!          (`bNeedsUpdateTransform = false`, `bSkipChildComponentUpdate = false`; `Owner`, `bAttached` and
//!          `AllComponents` unchanged);
//!        - `bAttached == true && !effective bNeedsReattach && !bNeedsUpdateTransform`: no-op except clearing
//!          `bSkipChildComponentUpdate = false`;
//!   4. when at least one `Components` entry is planned, the scene layer is present and unborrowed: else
//!      `NotYet { LayerAbsent }` or `VmError::ServiceBorrowed`.
//! - **The writes** ([`apply`]) run in `crate::actors::after_insertion`, between `Rotation` and the owner
//!   (`GainedChild`), before `Instigator` and any script event, before and after play began. They go to this spawn's
//!   copies: first the `AllComponents` pre-pass (`bNeedsReattach = true`), then the planned `Components` actions in
//!   array order, then `publish_attach` for copies whose `Attach` ran.
//!
//!   Nothing is loaded or drawn. The actor is in the level list by then, so a failure there is marked "stopped after
//!   partial writes" by the spawn's post-insertion boundary.

use ow_core::{DetMap, NotYet};
use ow_object::ids::{ObjRef, PropAddr, PropId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::Vm;
use ow_vm::error::VmError;

/// The original record for the spawn's component update.
pub const RECORD: &str = "docs/verification/NATIVE_SPAWN_COMPONENT_ATTACH.md";
/// The gap-closure record covering `AllComponents` pre-pass, duplicate `Components`, `ConditionalAttach` already-attached
/// branches, all 5 `AIComponent` subclasses, and `NotPorted` reclassifications.
pub const GAPS_RECORD: &str = "docs/verification/NATIVE_COMPONENT_ATTACH_AND_HIT_REGION_CAP_GAPS.md";

/// The absent layer, for a world without a [`SceneLayer`] (the text `Actor.AttachComponent` names too).
pub const SCENE_LAYER: &str = "a scene that components attach to: render, collision and physics registration (the port has none)";
/// `Actor.AttachComponent`'s refusal when the layer is absent; the spawn's step refuses with the same text (the note).
pub const ATTACH: &str = "Actor.AttachComponent: the component's attach to the world's scene";
/// The step's refusal when the layer is absent: [`ATTACH`].
pub const NO_LAYER: &str = ATTACH;
/// The refusal for an unported `AllComponents` pre-pass path (static actor, unowned entry, or recursive owner update).
pub const PRE_PASS: &str = "the spawn's component update: the pre-pass over AllComponents";
/// The refusal for an unported already-attached reattach path (non-`AIComponent` scene detach or external owner).
pub const ATTACHED: &str =
    "the spawn's component update on an attached component: the reattach and transform refresh";
/// The refusal for a duplicate non-`AIComponent` entry in `Components` (spec §2.4).
pub const DUPLICATE: &str = "the spawn's component update: a non-AIComponent listed twice in Components";
/// The start of the refusal for an entry that is not this spawn's own copy (the note's text, with the path).
pub const NOT_A_COPY: &str = "the spawn's component update: the component";
/// The end of that refusal.
pub const NOT_A_COPY_WHY: &str = "is not this spawn's own copy (writing Owner onto it would write a shared object)";

/// The base class whose entire hierarchy (all 5 cooked classes and any script subclass) shares the identical native
/// `Attach`/`Detach`/`UpdateTransform` entries (`bAttached` and `AllComponents`).
pub const AI_COMPONENT_BASE: &str = "GearboxFramework.AIComponent";
/// The 5 cooked `AIComponent` classes in the game's script packages (`NATIVE_COMPONENT_ATTACH_AND_HIT_REGION_CAP_GAPS.md`
/// section 2.6, UNVERIFIED in the running game).
pub const AI_COMPONENT_CLASSES: [&str; 5] = [
    "GearboxFramework.AIComponent",
    "WillowGame.WillowAIComponent",
    "WillowGame.WillowAIBlackboardComponent",
    "WillowGame.WillowAIDenComponent",
    "WillowGame.WillowAIEncounterComponent",
];

/// The harness line [`crate::world::World::new`] logs when it installs the empty layer in Off.
pub const HARNESS_LINE: &str = "harness input: an empty scene layer (the port has no scene: components attach with \
                                their script-visible writes only; UNVERIFIED stand-in for the game's scene)";

/// The world's scene that components attach to, as an explicit layer on the world (a VM service). The hub's ruling
/// (NATIVE_ATTACH_MESH_TO_PICKUP.md section 3.4): a world that holds it, empty, gets the attach's script-visible writes
/// and no registration (a port Off answer, UNVERIFIED in game). A world without it is `NotYet { LayerAbsent }`.
///
/// **A lane that adds a real scene feeds this layer**; the attach then registers there. It holds no scene today.
///
/// **The attach record** (lane IMPL-COMPONENT-BOUNDS, NATIVE_COMPONENT_BOUNDS.md section 7 A, UNVERIFIED): which
/// component the port's own attach paths attached, and to which owner. The spawn's component update ([`apply`]) and
/// `Actor.AttachComponent` (`ow_inventory::attach_mesh`) publish an entry only after their writes all succeeded. It
/// stands in for the game's attached state without writing `bAttached` (the #605 ruling keeps that field as it was).
/// It is read through [`attached_to`] only, which checks the entry against the current owner and the heap.
#[derive(Debug, Default)]
pub struct SceneLayer {
    /// Each component's owner, and its `Owner` write count when the entry was published (review r1 of #643).
    attached: DetMap<ObjRef, (ObjRef, u64)>,
}

impl SceneLayer {
    /// Publishes `component` as attached to `owner`, with `owner_writes` the component's `Owner` write count at
    /// publication ([`publish_attach`] is the attach paths' entry), replacing an older entry.
    pub fn record_attach(&mut self, component: ObjRef, owner: ObjRef, owner_writes: u64) {
        self.attached.insert(component, (owner, owner_writes));
    }

    /// The entry of `component`: its owner and its `Owner` write count at publication.
    pub fn entry(&self, component: ObjRef) -> Option<(ObjRef, u64)> {
        self.attached.get(&component).copied()
    }

    /// The number of entries (a snapshot for the tests).
    pub fn len(&self) -> usize {
        self.attached.len()
    }

    /// Whether the record is empty.
    pub fn is_empty(&self) -> bool {
        self.attached.is_empty()
    }

    /// Drops every entry naming `o`, as the component or as the owner (`crate::actors::destroy`).
    pub fn forget(&mut self, o: ObjRef) {
        self.attached.retain(|&c, &mut (owner, _)| c != o && owner != o);
    }

    /// The owner `component` was last recorded attached to, if any (not checked: [`attached_to`] checks it).
    pub fn recorded_owner(&self, component: ObjRef) -> Option<ObjRef> {
        self.attached.get(&component).map(|&(owner, _)| owner)
    }
}

/// The preflight half of a record change (review r1 of #643, item 3): when the world has a scene layer, it must not be
/// borrowed, so the publication or removal after the writes cannot fail on the borrow. Reads only.
pub fn record_ready(vm: &Vm) -> Result<(), VmError> {
    match vm.service::<SceneLayer>() {
        Some(layer) if layer.try_borrow_mut().is_err() => Err(VmError::ServiceBorrowed("SceneLayer")),
        _ => Ok(()),
    }
}

/// Publishes `component` as attached to `owner` in the attach record, after an attach path's writes all succeeded.
/// It starts watching the component's `Owner` property on the heap and keeps its write count, so a later change of
/// owner (even back to `owner`) makes the entry stale. Not a heap write. A world with no scene layer publishes nothing.
pub fn publish_attach(vm: &mut Vm, component: ObjRef, owner: ObjRef) -> Result<(), VmError> {
    let Some(layer) = vm.service::<SceneLayer>() else {
        return Ok(());
    };
    let class = vm.space.heap.get(component)?.class;
    let owner_prop = vm.space.prop(class, "Owner").ok_or_else(|| script(format!("{} declares no Owner", class_path(vm, component))))?;
    vm.space.heap.watch(owner_prop);
    let count = vm.space.heap.watched_writes(component, owner_prop);
    layer.try_borrow_mut().map_err(|_| VmError::ServiceBorrowed("SceneLayer"))?.record_attach(component, owner, count);
    Ok(())
}

/// Whether `component` is attached to `owner` by the attach record, in this VM's world (its scene layer), by reads
/// only. An entry counts only while it is current:
/// - it was recorded with `owner` (another owner's entry does not count);
/// - the component's `Owner` still names `owner` (an ownership change since makes it stale);
/// - neither the component nor the owner is destroyed on the heap (destruction makes it stale).
///
/// The port's lifecycle paths: it has no detach path; `crate::actors::destroy` drops the destroyed actor's entries
/// ([`SceneLayer::forget`]); any write to the component's `Owner` after publication, even one that restores the same
/// owner, makes the entry stale (its `Owner` write count moved, review r1 of #643). The world is this VM's (one scene
/// layer per world). No scene layer means no record: `false`. A component whose class does not declare `Owner` as an object is a `VmError::Script`.
pub fn attached_to(vm: &Vm, component: ObjRef, owner: ObjRef) -> Result<bool, VmError> {
    let Some(layer) = vm.service::<SceneLayer>() else {
        return Ok(false);
    };
    let entry = layer.try_borrow().map_err(|_| VmError::ServiceBorrowed("SceneLayer"))?.entry(component);
    let Some((recorded, count)) = entry else {
        return Ok(false);
    };
    if recorded != owner || vm.space.heap.get(component)?.destroyed || vm.space.heap.get(owner)?.destroyed {
        return Ok(false);
    }
    if crate::actors::object(&vm.space, component, "Owner")? != Some(owner) {
        return Ok(false);
    }
    let class = vm.space.heap.get(component)?.class;
    let Some(p) = vm.space.prop(class, "Owner") else {
        return Ok(false);
    };
    Ok(vm.space.heap.watched_writes(component, p) == count)
}

/// Adds an empty [`SceneLayer`] to `vm`'s world unless one is there (world set-up). Answers whether it added one.
pub fn add_empty_scene(vm: &mut Vm) -> Result<bool, VmError> {
    if vm.service::<SceneLayer>().is_some() {
        return Ok(false);
    }
    vm.add_service(SceneLayer::default())?;
    Ok(true)
}

/// One `AllComponents` pre-pass write (`MarkComponentsAsDirty(false)` -> `BeginDeferredReattach`), setting
/// `bNeedsReattach = true` on this spawn's copy before the `Components` attach loop runs.
#[derive(Debug, Clone, PartialEq)]
pub struct PrePassWrite {
    /// The template component of the instancing plan whose copy gets `bNeedsReattach = true`.
    pub original: ObjRef,
    reattach: PropId,
    /// When the template's `Owner` pointed to `source`, remap `copy.Owner` to `actor` before marking dirty (spec §2.2).
    remap_owner: Option<PropId>,
}

/// Which `ActorComponent.ConditionalAttach` branch applies to a component copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AttachAction {
    /// `bAttached == false`: full attach; `attached` is `Some(bAttached)` for every `GearboxFramework.AIComponent`
    /// subclass.
    Attach { attached: Option<PropId> },
    /// `bAttached == true && bNeedsReattach == true` on an `AIComponent` subclass: `Detach(true)` then full attach.
    Reattach { detach_from_actor: bool, attached: PropId },
    /// `bAttached == true && !bNeedsReattach && bNeedsUpdateTransform`: clear `bNeedsUpdateTransform` and
    /// `bSkipChildComponentUpdate` only.
    UpdateTransform,
    /// `bAttached == true && !bNeedsReattach && !bNeedsUpdateTransform`: clear `bSkipChildComponentUpdate` only.
    AlreadyAttachedNoOp,
}

/// One component's writes, decided by [`plan`] on the source's entry and applied to this spawn's copy of it.
#[derive(Debug, Clone, PartialEq)]
pub struct ComponentWrites {
    /// The template component of the instancing plan whose copy is written.
    pub original: ObjRef,
    /// `bNeedsReattach`, `bNeedsUpdateTransform`, `Owner`, `bSkipChildComponentUpdate`.
    props: [PropId; 4],
    action: AttachAction,
    is_ai: bool,
}

/// The step's writes, decided before the actor is made.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub pre_pass: Vec<PrePassWrite>,
    pub components: Vec<ComponentWrites>,
    all_components: PropId,
}

fn script(message: String) -> VmError {
    VmError::Script { function: "the spawn's component update".to_string(), message }
}

fn class_path(vm: &Vm, o: ObjRef) -> String {
    ow_attr::eval::class_path(&vm.space, o)
}

/// Scalar property `name` of `o`'s class (`array_dim == 1`), declared with a kind `ok` accepts: else a
/// `VmError::Script` naming it.
fn declared(vm: &Vm, o: ObjRef, name: &str, want: &str, ok: impl Fn(&PropKind) -> bool) -> Result<PropId, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm
        .space
        .prop(class, name)
        .ok_or_else(|| script(format!("{} declares no {name}", class_path(vm, o))))?;
    match vm.space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && ok(&d.kind) => Ok(p),
        _ => Err(script(format!("{}.{name} is not {want}", class_path(vm, o)))),
    }
}

fn read(vm: &Vm, o: ObjRef, p: PropId) -> Result<&Value, VmError> {
    if vm.defs.is_skipped_or_inherited(&vm.space, o, p) {
        let prop_name = vm
            .space
            .classes
            .decl(p)
            .map(|d| vm.space.names.text(d.name).into_owned())
            .unwrap_or_else(|| format!("{p:?}"));
        return Err(NotYet::not_read(
            format!(
                "the spawn's component update: {}.{prop_name} was skipped during decode",
                class_path(vm, o)
            ),
            GAPS_RECORD,
        )
        .into());
    }
    Ok(vm.space.read(o, PropAddr::scalar(p))?)
}

fn is_ai_component_checked(vm: &Vm, class: ow_object::ids::ClassId, ai_base: Option<ow_object::ids::ClassId>) -> Result<bool, VmError> {
    if ai_base.is_some_and(|b| vm.space.classes.is_child_of(class, b)) {
        return Ok(true);
    }
    let mut cursor = Some(class);
    let mut steps = 0usize;
    while let Some(c) = cursor.filter(|_| steps < 256) {
        steps += 1;
        let Some(layout) = vm.space.classes.get_layout(c) else {
            return Err(NotYet::not_read(
                format!("the spawn's component update: class {c:?} has no layout"),
                GAPS_RECORD,
            )
            .into());
        };
        if !layout.is_defined() {
            return Err(NotYet::not_read(
                format!(
                    "the spawn's component update: class {} layout is not defined",
                    layout.path().as_str()
                ),
                GAPS_RECORD,
            )
            .into());
        }
        cursor = layout.super_class();
    }
    Ok(false)
}

fn read_bool(vm: &Vm, o: ObjRef, p: PropId, name: &str) -> Result<bool, VmError> {
    match read(vm, o, p)? {
        Value::Bool(b) => Ok(*b),
        other => Err(script(format!("{}.{name} holds {}", class_path(vm, o), other.kind_name()))),
    }
}

fn read_object(vm: &Vm, o: ObjRef, p: PropId, name: &str) -> Result<Option<ObjRef>, VmError> {
    match read(vm, o, p)? {
        Value::Object(r) => Ok(*r),
        other => Err(script(format!("{}.{name} holds {}", class_path(vm, o), other.kind_name()))),
    }
}

/// Optional scalar bool property on `o`: returns `false` if `o`'s class does not declare `name` (synthetic minimal
/// `Actor` fixtures), or `VmError::Script` if declared with a non-bool/array type or non-bool slot value.
fn optional_bool(vm: &Vm, o: ObjRef, name: &str) -> Result<bool, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let Some(p) = vm.space.prop(class, name) else {
        return Ok(false);
    };
    match vm.space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && is_bool(&d.kind) => {}
        _ => return Err(script(format!("{}.{name} is not a bool", class_path(vm, o)))),
    }
    read_bool(vm, o, p, name)
}

fn is_array(k: &PropKind) -> bool {
    matches!(k, PropKind::Array(_))
}

fn is_bool(k: &PropKind) -> bool {
    matches!(k, PropKind::Bool)
}

fn is_object(k: &PropKind) -> bool {
    matches!(k, PropKind::Object { .. })
}

/// Checks that `o` is resident (neither unloaded, failed-to-load, nor a short-slot stand-in).
fn check_resident(vm: &Vm, o: ObjRef) -> Result<(), VmError> {
    let obj = vm.space.heap.get(o)?;
    let full = u32::try_from(obj.slots.len()).ok() == vm.space.classes.get_layout(obj.class).map(|l| l.slot_count());
    if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || !full {
        return Err(NotYet::not_ported(
            format!(
                "the spawn's component update: the component {} ({}) is not loaded (a load is a write)",
                vm.space.names.text(obj.name),
                class_path(vm, o)
            ),
            GAPS_RECORD,
        )
        .into());
    }
    Ok(())
}

/// Maps a component reference through `instancing` to the template component being copied, or `None` if not a copy.
fn resolve_copy(entry: ObjRef, instancing: &super::instancing::Plan) -> Option<ObjRef> {
    if instancing.originals.contains(&entry) {
        Some(entry)
    } else {
        instancing.inherited.iter().find(|(r, _)| *r == entry).map(|&(_, own)| own)
    }
}

/// The objects of an array value (None entries kept), or a `VmError::Script` naming `name`.
fn objects_of(vm: &Vm, o: ObjRef, name: &str, v: &Value) -> Result<Vec<Option<ObjRef>>, VmError> {
    let items = v
        .elements()
        .ok_or_else(|| script(format!("{}.{name} holds {}, not an array", class_path(vm, o), v.kind_name())))?;
    items
        .iter()
        .map(|x| match x {
            Value::Object(r) => Ok(*r),
            other => Err(script(format!("{}.{name} holds {}, not an object", class_path(vm, o), other.kind_name()))),
        })
        .collect()
}

/// The preflight (module documentation, steps 1 to 4) on the spawn's `source`, over its `AllComponents` pre-pass and
/// `Components` mapped through the instancing plan `instancing`. Writes, loads and draws nothing.
pub fn plan(vm: &Vm, source: ObjRef, instancing: &super::instancing::Plan) -> Result<Plan, VmError> {
    let components_prop = declared(vm, source, "Components", "an array", is_array)?;
    let all_components = declared(vm, source, "AllComponents", "an array", is_array)?;
    let components = objects_of(vm, source, "Components", read(vm, source, components_prop)?)?;
    let all_entries = objects_of(vm, source, "AllComponents", read(vm, source, all_components)?)?;

    let ai_base = vm.space.classes.by_path(AI_COMPONENT_BASE);

    // Step 2: `ForceUpdateComponents(false, false)` -> `MarkComponentsAsDirty(false)` over non-null `AllComponents`.
    let mut pre_pass: Vec<PrePassWrite> = Vec::new();
    let non_null_all: Vec<ObjRef> = all_entries.into_iter().flatten().collect();
    if !non_null_all.is_empty() {
        if optional_bool(vm, source, "bStatic")? || optional_bool(vm, source, "bTickIsDisabled")? {
            return Err(NotYet::not_ported(
                format!("{PRE_PASS}: static or tick-disabled actor in MarkComponentsAsDirty is not ported"),
                GAPS_RECORD,
            )
            .into());
        }
        for entry in non_null_all {
            let Some(original) = resolve_copy(entry, instancing) else {
                let name = vm.space.heap.get(entry).map(|o| vm.space.names.text(o.name).to_string()).unwrap_or_default();
                return Err(NotYet::not_ported(
                    format!("{PRE_PASS}: {name} ({}) {NOT_A_COPY_WHY}", class_path(vm, entry)),
                    GAPS_RECORD,
                )
                .into());
            };
            check_resident(vm, original)?;
            let class = vm.space.heap.get(original)?.class;
            let is_ai = is_ai_component_checked(vm, class, ai_base)?;
            let reattach = declared(vm, original, "bNeedsReattach", "a bool", is_bool)?;
            let attached = declared(vm, original, "bAttached", "a bool", is_bool)?;
            let owner_prop = declared(vm, original, "Owner", "an object", is_object)?;
            let is_attached = read_bool(vm, original, attached, "bAttached")?;
            let cur_owner = read_object(vm, original, owner_prop, "Owner")?;
            let remap_owner = match cur_owner {
                None => {
                    // Spec §2.2: ownerless entries in AllComponents trigger deferred scene reattach whenever attached
                    // or non-AIComponent; only unattached AIComponent copies are supported.
                    if is_attached || !is_ai {
                        return Err(NotYet::not_ported(
                            format!("{PRE_PASS}: ownerless deferred scene reattach on {}", class_path(vm, original)),
                            GAPS_RECORD,
                        )
                        .into());
                    }
                    None
                }
                Some(owner_obj) if owner_obj == source => {
                    // Spec §2.2: attached non-AIComponent requires unmodeled scene detach/reattach; self-owned copies
                    // explicitly remap copy.Owner from `source` to `actor` before marking dirty.
                    if !is_ai && is_attached {
                        return Err(NotYet::not_ported(
                            format!("{PRE_PASS}: attached non-AIComponent reattach on {}", class_path(vm, original)),
                            GAPS_RECORD,
                        )
                        .into());
                    }
                    Some(owner_prop)
                }
                Some(other_owner) => {
                    // Spec §2.2: any external owner (not `source`) is unsupported in pre-pass before actor creation.
                    return Err(NotYet::not_ported(
                        format!(
                            "{PRE_PASS}: external owner {} on {}",
                            class_path(vm, other_owner),
                            class_path(vm, original)
                        ),
                        GAPS_RECORD,
                    )
                    .into());
                }
            };
            if !pre_pass.iter().any(|p| p.original == original) {
                pre_pass.push(PrePassWrite { original, reattach, remap_owner });
            }
        }
    }

    // Step 3: `UpdateComponentsInternal(false)` -> `ConditionalAttach` over non-null `Components` in array order.
    let mut planned: Vec<ComponentWrites> = Vec::new();
    for entry in components.into_iter().flatten() {
        let Some(original) = resolve_copy(entry, instancing) else {
            let name = vm.space.heap.get(entry).map(|o| vm.space.names.text(o.name).to_string()).unwrap_or_default();
            return Err(NotYet::not_ported(
                format!("{NOT_A_COPY} {name} ({}) {NOT_A_COPY_WHY}", class_path(vm, entry)),
                GAPS_RECORD,
            )
            .into());
        };
        // Spec §2.4 (CA3): duplicate non-AIComponent entries refuse NotPorted before actor creation; duplicate
        // AIComponent entries observe bAttached == true with clean dirty bits and write only
        // bSkipChildComponentUpdate = false (zero duplicate Owner/bAttached/AllComponents/publish_attach).
        if let Some(prev) = planned.iter().find(|w| w.original == original) {
            if !prev.is_ai {
                return Err(NotYet::not_ported(DUPLICATE, GAPS_RECORD).into());
            }
            let props = prev.props;
            planned.push(ComponentWrites {
                original,
                props,
                action: AttachAction::AlreadyAttachedNoOp,
                is_ai: true,
            });
            continue;
        }
        check_resident(vm, original)?;
        let class = vm.space.heap.get(original)?.class;
        let owner = declared(vm, original, "Owner", "an object", is_object)?;
        declared(vm, original, "Scene", "declared", |_| true)?;
        let attached = declared(vm, original, "bAttached", "a bool", is_bool)?;
        let reattach = declared(vm, original, "bNeedsReattach", "a bool", is_bool)?;
        let transform = declared(vm, original, "bNeedsUpdateTransform", "a bool", is_bool)?;
        let skip = declared(vm, original, "bSkipChildComponentUpdate", "a bool", is_bool)?;
        let is_attached = read_bool(vm, original, attached, "bAttached")?;
        let needs_reattach = read_bool(vm, original, reattach, "bNeedsReattach")?;
        let needs_transform = read_bool(vm, original, transform, "bNeedsUpdateTransform")?;
        let cur_owner = read_object(vm, original, owner, "Owner")?;
        let effective_needs_reattach = needs_reattach || pre_pass.iter().any(|p| p.original == original);
        let is_ai = is_ai_component_checked(vm, class, ai_base)?;

        let action = if !is_attached {
            AttachAction::Attach { attached: is_ai.then_some(attached) }
        } else if effective_needs_reattach {
            if !is_ai {
                return Err(NotYet::not_ported(ATTACHED, GAPS_RECORD).into());
            }
            let detach_from_actor = match cur_owner {
                None => false,
                Some(o) if o == source => true,
                Some(other) => {
                    return Err(NotYet::not_ported(
                        format!("{ATTACHED}: detaching from external owner {}", class_path(vm, other)),
                        GAPS_RECORD,
                    )
                    .into());
                }
            };
            AttachAction::Reattach { detach_from_actor, attached }
        } else if needs_transform {
            AttachAction::UpdateTransform
        } else {
            AttachAction::AlreadyAttachedNoOp
        };

        planned.push(ComponentWrites {
            original,
            props: [reattach, transform, owner, skip],
            action,
            is_ai,
        });
    }
    // The layer is asked for only when a component is to be attached; then it must not be borrowed, so publishing
    // the record after the writes cannot fail (review r1 of #643, item 3).
    if !planned.is_empty() {
        if vm.service::<SceneLayer>().is_none() {
            return Err(NotYet::layer_absent(NO_LAYER, SCENE_LAYER, RECORD).into());
        }
        record_ready(vm)?;
    }
    Ok(Plan { pre_pass, components: planned, all_components })
}

/// The writes (module documentation), first the `AllComponents` pre-pass and then `Components` in order, on this
/// spawn's copies: `pairs` maps each template component to its copy (`apply_plan`'s answer). A planned component with
/// no copy is a `VmError::Script` (the plan and the copies disagree, a caller's bug). Nothing is loaded or drawn.
pub fn apply(vm: &mut Vm, actor: ObjRef, plan: &Plan, pairs: &[(ObjRef, ObjRef)]) -> Result<(), VmError> {
    let find_copy = |vm: &Vm, original: ObjRef| -> Result<ObjRef, VmError> {
        pairs
            .iter()
            .find(|(o, _)| *o == original)
            .map(|&(_, copy)| copy)
            .ok_or_else(|| script(format!("no copy of the component {} was made", class_path(vm, original))))
    };

    // Pre-pass: `MarkComponentsAsDirty(false)` -> `BeginDeferredReattach` remaps self-owner and sets
    // `bNeedsReattach = true`.
    for p in &plan.pre_pass {
        let copy = find_copy(vm, p.original)?;
        if let Some(owner_prop) = p.remap_owner {
            vm.space.write(copy, PropAddr::scalar(owner_prop), Value::Object(Some(actor)))?;
        }
        vm.space.write(copy, PropAddr::scalar(p.reattach), Value::Bool(true))?;
    }

    let mut all_list: Vec<Value> = read(vm, actor, plan.all_components)?
        .elements()
        .ok_or_else(|| script(format!("{}.AllComponents holds non-array", class_path(vm, actor))))?
        .to_vec();

    for w in &plan.components {
        let copy = find_copy(vm, w.original)?;
        let [reattach, transform, owner, skip] = w.props;
        match w.action {
            AttachAction::Attach { attached } => {
                vm.space.write(copy, PropAddr::scalar(reattach), Value::Bool(false))?;
                vm.space.write(copy, PropAddr::scalar(transform), Value::Bool(false))?;
                vm.space.write(copy, PropAddr::scalar(owner), Value::Object(Some(actor)))?;
                if let Some(attached) = attached {
                    vm.space.write(copy, PropAddr::scalar(attached), Value::Bool(true))?;
                    all_list.push(Value::Object(Some(copy)));
                    vm.space.write(actor, PropAddr::scalar(plan.all_components), Value::array(all_list.clone()))?;
                }
                vm.space.write(copy, PropAddr::scalar(skip), Value::Bool(false))?;
            }
            AttachAction::Reattach { detach_from_actor, attached } => {
                vm.space.write(copy, PropAddr::scalar(attached), Value::Bool(false))?;
                if detach_from_actor {
                    all_list.retain(|v| v != &Value::Object(Some(copy)));
                    vm.space.write(actor, PropAddr::scalar(plan.all_components), Value::array(all_list.clone()))?;
                }
                vm.space.write(copy, PropAddr::scalar(owner), Value::Object(None))?;
                vm.space.write(copy, PropAddr::scalar(reattach), Value::Bool(false))?;
                vm.space.write(copy, PropAddr::scalar(transform), Value::Bool(false))?;
                vm.space.write(copy, PropAddr::scalar(owner), Value::Object(Some(actor)))?;
                vm.space.write(copy, PropAddr::scalar(attached), Value::Bool(true))?;
                all_list.push(Value::Object(Some(copy)));
                vm.space.write(actor, PropAddr::scalar(plan.all_components), Value::array(all_list.clone()))?;
                vm.space.write(copy, PropAddr::scalar(skip), Value::Bool(false))?;
            }
            AttachAction::UpdateTransform => {
                vm.space.write(copy, PropAddr::scalar(transform), Value::Bool(false))?;
                vm.space.write(copy, PropAddr::scalar(skip), Value::Bool(false))?;
            }
            AttachAction::AlreadyAttachedNoOp => {
                vm.space.write(copy, PropAddr::scalar(skip), Value::Bool(false))?;
            }
        }
    }

    // The attach record, published only once every write succeeded (lane IMPL-COMPONENT-BOUNDS) and only for entries
    // whose `Attach` actually ran; nothing for an empty plan (review r1 of #643, item 3).
    for w in &plan.components {
        if matches!(w.action, AttachAction::Attach { .. } | AttachAction::Reattach { .. }) {
            let copy = find_copy(vm, w.original)?;
            publish_attach(vm, copy, actor)?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "component_attach_tests.rs"]
mod tests;
