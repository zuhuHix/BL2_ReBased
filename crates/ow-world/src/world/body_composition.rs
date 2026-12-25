//! Owner: lane IMPL-BODY-COMPOSITION (decision 2026-11-19-153, number pending). `InstanceDataHelper.InitializeBodyComposition`
//! in `ParityMode::Off`, for the pawn wrapper (`WillowPawn.InitializePawnMeshes`, crate::world::pawn_meshes).
//! AI-assisted (Claude Code).
//!
//! **Clean room.** Implemented from `docs/verification/NATIVE_INITIALIZE_BODY_COMPOSITION.md` alone (analyst lane
//! ANALYST-BODY-COMPOSITION, PR #529 at its revised head 87c8b9cd) and the hub's rulings; this lane did not read the
//! executable. **Every rule is UNVERIFIED in the running game.** Off only; Reference keeps the stub policy.
//!
//! **Scope** (the note's section 7): the pawn wrapper only, mode 0, the pawn's own `InstanceDataState` and
//! `ReplicatedInstanceDataState` as the destinations; the owner is a `WillowPawn`, so it has the replayer
//! (`PostInitBodyComposition`). The script native, for the other callers, is `NotYet { NotPorted }` ([`SCRIPT_CALL`]).
//!
//! **Hub rulings** (2026-11-19):
//! 1. a component made from a template counts as valid (the validity check is not modelled);
//! 2. a custom head or skin entry is appended and nothing is applied; the attachment counts as not made;
//! 3. the `Parent` link stayed `NotYet { NotRead }`. Lifted (lane IMPL-CUSTOMHEAD-PARENT-LINK): the link is answered
//!    from NATIVE_INITIALIZE_BODY_COMPOSITION.md section 8.1 ([`parent_link_plan`]);
//! 4. the render-side hooks of the pawn's `PostInitBodyComposition` (the gear-likeness step, the mode-0 owner-no-see
//!    setting, the light environment) follow NATIVE_BODYCOMP_RENDER_HOOKS.md section 4 (crate::world::render_hooks,
//!    lane IMPL-BODYCOMP-RENDER-HOOKS): each does nothing or refuses in the preflight, and none writes in Off
//!    (UNVERIFIED).
//!
//! **The preflight** ([`plan`]) reads and writes nothing, loads included: the call-wide checks (shapes, a rebuild, a
//! client-side apply, a mode other than 0), then the walk (the note's section 3: bases, switches, records), and for
//! each attachment the walk makes, in list order: object and template types, a hit region, both attach attempts, the
//! `Parent` link, and the pawn's `PostInitBodyComposition` in section 4.5's order (the release of an old `Mesh` or
//! `CylinderComponent` the pawn already holds, or one an earlier attachment assigned, is `NotRead`, [`releasing_old`];
//! then the new `Mesh`'s animation nodes, read from its template with nothing loaded
//! (crate::world::anim_node_lookup, NATIVE_ANIM_NODE_LOOKUP.md): `LayerAbsent` unless the template settles every field;
//! then the rest of the made-`Mesh` step ([`mesh_rest`], NATIVE_MESH_REST.md); then the rendering hooks,
//! `LayerAbsent`).
//!
//! **The rest of the made-`Mesh` step** (lane IMPL-MESH-REST, implemented from NATIVE_MESH_REST.md section 4 alone,
//! as accepted at 9ebde2bb; clean room: this lane did not analyse the executable; **UNVERIFIED**). The preflight
//! decides it, writing and loading nothing:
//! 1. the made component's class declares `bSkipAllUpdateWhenPhysicsAsleep` as a bool (the flag's name and its bit, a
//!    fit by declaration order, are UNVERIFIED);
//! 2. the pawn's class declares `Mesh` and `MeshBodyCompositionIndex` (and, for this port's writes, the five animation
//!    fields and `SlotNodes`); on authority (the plan's own authority, #529 section 7 step 3) `RepMeshScale` as a float
//!    (its name a fit, UNVERIFIED) and the component's class `Scale`; `CollisionComponent` when the body class's
//!    `bUseMeshForCollision` is set. Otherwise `VmError::Script`;
//!    Each field is checked against the write it takes (kind, and for an object the made component's class), so no
//!    write fails after the mesh is made;
//! 3. the `ReattachWeapons` event, in the note's order: first its resolution as Off event dispatch makes it (the
//!    active state, its parent states, then the class chain; `ow_vm::states::find_loaded_event`), with nothing loaded.
//!    Anything but `WillowPawn.ReattachWeapons`, a state function or no function at all included, is
//!    [`REATTACH_OVERRIDE`]; an answer that would need a load is this port's [`REATTACH_UNREAD`]. Then a held `Weapon`
//!    or `OffHandWeapon` is [`HELD_WEAPON`]. Each is `NotYet { NotRead }`. With both None the event writes nothing,
//!    and it is not called.
//!
//! The writes, after the attach (which instances the template's tree, crate::world::anim_tree_copy): `Pawn.Mesh`,
//! `MeshBodyCompositionIndex` (the attachment's index as a byte), the flag true, the five fields as #557 settled them,
//! `SlotNodes` empty, on authority `RepMeshScale` = the made component's `Scale`, and `CollisionComponent` = the mesh
//! when `bUseMeshForCollision`.
//!
//! **The socket attach to a skeletal parent** (lane IMPL-BODYCOMP-SOCKET-BONE-TABLES, coded from
//! NATIVE_BODYCOMP_SOCKET_BONE_TABLES.md section 4 alone at c376's head 05b96935; clean room: this lane did not
//! analyse the executable; **UNVERIFIED**). It replaces #529's refusal "the socket and bone tables of <mesh>" at the
//! same site. The preflight ([`socket_plan`]):
//! 1. the remap through the parent's `GestaltData.SocketMappings`, the first matching entry;
//! 2. a None name or a parent with no `SkeletalMesh` is false (the owner retry), with nothing of the mesh read;
//! 3. the sockets, in order, to the first match (`skeletal::find_socket`), by name id;
//! 4. on a miss, the bones (`skeletal::find_bone`); no bone is false;
//! 5. the gates, in order: the new component's `bAttached` (the detach, `NotRead`), the parent's
//!    `ParentAnimComponent` (`NotRead`), a component of exactly `Engine.DecalComponent` with the parent's
//!    `bAcceptsDynamicDecals` clear (`NotRead`), and the parent's `bAttached` (the placement, `LayerAbsent`,
//!    [`BONE_TRANSFORM_LAYER`]); the parent's unidentified state test is taken as passing;
//! 6. the destinations' shapes.
//!
//! On a true attach the build writes the parent's `Attachments` entry (overwrite or append; unit scale) and, for a
//! skeletal component, its `AttachedToSkelComponent`, in place of the owner retry ([`write_socket_attach`]). Every
//! refusal comes from the build-wide preflight, so a refused build writes nothing.
//!
//! **The writes** ([`build`]), in the note's order: per made attachment, in list order: a component is made from its
//! template, its entry appended, its collision set, attached (the parent's attach, else the owner retry), then the
//! pawn's `PostInitBodyComposition` writes; a switch's entry; a custom head or skin's entry. After the walk, on
//! authority, the switch packing (section 5), then `bNetDirty` and `bForceNetUpdate`.
//!
//! **The write tracker** (#518's counters, [`Counters`]; a lazy load is a write): a `NotYet` returned
//! after any counter moved is marked "stopped after partial writes", its kind and record kept; one returned before is
//! plain.

use std::rc::Rc;

use ow_core::NotYet;
use ow_object::heap::Origin;
use ow_object::ids::{ClassId, NameId, ObjRef, PropAddr, StructId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;


/// The analyst note.
pub const RECORD: &str = "docs/verification/NATIVE_INITIALIZE_BODY_COMPOSITION.md";
/// The analyst note closing the remaining `NotRead` gaps (decision 2026-12-05-31, UNVERIFIED in game).
pub const RECORD_GAPS: &str = "docs/verification/NATIVE_BODY_COMPOSITION_GAPS.md";
/// The script function, and the function named in `VmError::Script` errors.
pub const FUNCTION: &str = "Engine.InstanceDataHelper.InitializeBodyComposition";
pub const UNIT: &str = "InstanceDataHelper.InitializeBodyComposition";

/// The identifiers and names the note compares against (section 4).
pub const PARENT_ID: &str = "Parent";
pub const MESH_ID: &str = "Mesh";
pub const CYLINDER_ID: &str = "CylinderComponent";
pub const CUSTOM_HEAD_NAME: &str = "CustomHead";

/// The engine classes the rules test.
pub const SKELETAL: &str = "Engine.SkeletalMeshComponent";
pub const CYLINDER: &str = "Engine.CylinderComponent";
pub const PRIMITIVE: &str = "Engine.PrimitiveComponent";
pub const MESH_COMPONENT: &str = "Engine.MeshComponent";
pub const SOCKET_COMPONENT: &str = "Engine.SocketComponent";
pub const PARTICLE_SYSTEM: &str = "Engine.ParticleSystemComponent";
pub const SKEL_CONTROL_BASE: &str = "Engine.SkelControlBase";
pub const WILLOW_WEAPON: &str = "WillowGame.WillowWeapon";
pub const WILLOW_PLAYER_PAWN: &str = "WillowGame.WillowPlayerPawn";
pub const BODY_HIT_REGION: &str = "WillowGame.BodyHitRegionDefinition";

/// The note's refusal texts (section 7).
pub const REBUILD: &str =
    "InitializeBodyComposition: rebuilding an existing body composition (the old entries' teardown and replay)";
pub const CLIENT_APPLY: &str = "InitializeBodyComposition: the client-side apply of a replicated state";
pub const OBJECT_TEMPLATES: &str = "InitializeBodyComposition: object and template attachments";
pub const HIT_REGION: &str = "InitializeBodyComposition: registering a hit region";
pub const ACTOR_SOCKETS: &str = "InitializeBodyComposition: an actor's own named socket components";
pub const SCRIPT_CALL: &str = "InitializeBodyComposition called from script (its destinations)";
pub const ANIM_NODES: &str = "InitializeBodyComposition: the new Mesh's animation nodes (ArmBoneBlend, AimOffset, \
                              LeftHandGrip, the head look-at, WillowFootIK and the slot nodes)";
/// The layers.
pub const MESH_LAYER: &str = "a skeletal mesh data reader (sockets and the reference skeleton)";
pub const ANIM_LAYER: &str = "an animation-tree instance for the skeletal mesh";
pub const SCENE_LAYER: &str = "a scene layer (detaching an attached component)";

/// The note of the made `Mesh`'s last steps (lane IMPL-MESH-REST).
pub const RECORD_MESH_REST: &str = "docs/verification/NATIVE_MESH_REST.md";
/// The flag the hook sets on the made `Mesh` (a layout fit, UNVERIFIED; NATIVE_MESH_REST.md section 1).
pub const SKIP_FLAG: &str = "bSkipAllUpdateWhenPhysicsAsleep";
/// The one definition of the event in the packages.
pub const REATTACH_WEAPONS: &str = "WillowGame.WillowPawn.ReattachWeapons";
/// The pawn's five animation fields, in #543's order.
pub const ANIM_FIELDS: [&str; 5] = ["ArmBoneBlend", "AimOffset", "LeftHandIK", "HeadLookAt", "bUsingFootIK"];
/// The note's refusals (section 4, the event).
pub const HELD_WEAPON: &str = "InitializeBodyComposition: ReattachWeapons with a held weapon (AttachThirdPersonMeshToComponent)";
pub const REATTACH_OVERRIDE: &str = "InitializeBodyComposition: an override of ReattachWeapons";
/// This lane's addition: the pawn's class code is not loaded, so the event's resolution would need a load.
pub const REATTACH_UNREAD: &str =
    "InitializeBodyComposition: ReattachWeapons, whose dispatch needs class code or a state not read yet";

/// This lane's additions, for cases the note's scope does not reach.
pub const MENU_MODES: &str = "InitializeBodyComposition: the menu modes' visibility toggles";
pub const MESH_NOT_SKELETAL: &str =
    "InitializeBodyComposition: a Mesh attachment whose component is not a skeletal mesh component";

/// `"InitializeBodyComposition: releasing the old <field>"` (`Mesh` or `CylinderComponent`): the pawn hook detaches the
/// pawn's old component and removes it from a global list, a step the note does not give a port answer for (hub, 20:03Z).
pub fn releasing_old(field: &str) -> String {
    format!("InitializeBodyComposition: releasing the old {field}")
}

/// The socket attach's note (lane IMPL-BODYCOMP-SOCKET-BONE-TABLES).
pub const RECORD_SOCKETS: &str = "docs/verification/NATIVE_BODYCOMP_SOCKET_BONE_TABLES.md";
/// The socket attach's refusals (the note's section 4, rule 5).
pub const SOCKET_DETACH: &str = "InitializeBodyComposition: the detach before a socket attach";
pub const SOCKET_PARENT_ANIM: &str =
    "InitializeBodyComposition: a socket attach to a component with a parent animation component";
pub const SOCKET_DECAL: &str = "InitializeBodyComposition: a decal attached to a skeletal component";
pub const SOCKET_PLACEMENT: &str = "InitializeBodyComposition: the placement of a socket attach";
/// The layer the placement needs, as NATIVE_SET_SKELETAL_MESH.md names it.
pub const BONE_TRANSFORM_LAYER: &str = "a skeletal mesh component's bone transforms";
/// The decal class the note's decal case tests (exactly).
pub const DECAL: &str = "Engine.DecalComponent";

/// A parent component that is not a skeletal component (the note reads only the actor and skeletal targets).
pub fn other_target(class: &str) -> String {
    format!("InitializeBodyComposition: attaching to a {class}")
}

/// A skeletal parent whose template is not loaded: its mesh asset cannot be read without a load.
pub fn lazy_template(path: &str) -> String {
    format!("InitializeBodyComposition: the mesh of the unloaded component template {path}")
}

/// A component template whose load already failed (review r1 of #542): refused before any write.
pub fn failed_template(path: &str) -> String {
    format!("InitializeBodyComposition: the component template {path}, whose load failed")
}

/// An instance-data type outside the note's list.
pub fn unknown_type(n: u8) -> String {
    format!("InitializeBodyComposition: instance data type {n}")
}

/// The write tracker's three counters (#518's design; the same as #528's `crate::pools::Counters`, kept here because
/// this lane does not stack on #528).
/// Like `crate::pools::Counters`, it also holds the VM's code loads (lane COUNTERS-MISS-CLASS-CODE-LOADS) for equality
/// in tests; [`after_writes`] still reads only #518's three.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Counters {
    writes: u64,
    draws: u64,
    loads: u64,
    code_loads: u64,
}

impl Counters {
    pub fn read(vm: &Vm) -> Self {
        Counters {
            writes: vm.space.heap.committed_writes(),
            draws: vm.rng.draws(),
            loads: vm.defs.load_transitions(),
            code_loads: vm.class_code_loads(),
        }
    }
}

/// A `NotYet` returned after any of #518's counters (writes, draws, loads, or class-code loads) moved since `before`
/// is marked "stopped after partial writes", its kind and record kept; any other error, and a `NotYet` with no write
/// since, is returned as it is.
pub fn after_writes(vm: &Vm, before: Counters, e: VmError) -> VmError {
    if Counters::read(vm) != before { crate::pools::after_partial_writes(e) } else { e }
}

fn script(message: String) -> VmError {
    VmError::Script { function: UNIT.to_string(), message }
}

fn not_read(what: impl Into<String>) -> VmError {
    NotYet::not_read(what.into(), RECORD).into()
}

/// What an attachment is, by its `Data.Type` enum name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Component,
    Switch,
    Custom,
    Plain,
    Object,
    ActorTemplate,
    PickupTemplate,
    Actor,
    Unknown(u8),
}

fn kind_of(vm: &Vm, type_enum: Option<ow_object::ids::EnumId>, n: u8) -> Kind {
    let name = type_enum
        .and_then(|e| vm.space.classes.enum_layout(e))
        .and_then(|l| l.values().get(usize::from(n)).copied())
        .map(|v| vm.space.names.text(v).to_string());
    match name.as_deref() {
        Some("IDT_ActorComponent") => Kind::Component,
        Some("IDT_Switch") => Kind::Switch,
        Some("IDT_CustomHead" | "IDT_CustomSkin") => Kind::Custom,
        Some("IDT_Bool" | "IDT_Int" | "IDT_Float" | "IDT_Vector" | "IDT_String") => Kind::Plain,
        Some("IDT_Object") => Kind::Object,
        Some("IDT_Actor") => Kind::Actor,
        Some("IDT_ActorTemplate") => Kind::ActorTemplate,
        Some("IDT_PickupTemplate") => Kind::PickupTemplate,
        _ => Kind::Unknown(n),
    }
}

/// Reads optional scalar struct field `name` of `v`.
/// Returns `Ok(None)` only when `v` is a valid struct with a known layout that does not declare `name`.
/// Malformed struct values, missing layouts, non-scalar `array_dim != 1`, and truncated field vectors return `Err`.
pub(crate) fn optional_field(vm: &Vm, v: &Value, name: &str, what: &str) -> Result<Option<Value>, VmError> {
    let s = v.as_struct().ok_or_else(|| script(format!("{what} is not a struct")))?;
    let layout = vm
        .space
        .classes
        .struct_layout(s.ty)
        .ok_or_else(|| script(format!("{what} has no struct layout")))?;
    let Some((index, decl)) = vm.space.names.find(name).and_then(|id| layout.field(id)) else {
        return Ok(None);
    };
    if decl.array_dim != 1 {
        return Err(script(format!("{what}.{name} has array_dim {}, expected scalar (1)", decl.array_dim)));
    }
    let val = usize::try_from(index)
        .ok()
        .and_then(|i| s.fields.get(i).cloned())
        .ok_or_else(|| script(format!("{what} has no {name}")))?;
    Ok(Some(val))
}

/// Reads required scalar struct field `name` of `v`.
pub(crate) fn field(vm: &Vm, v: &Value, name: &str, what: &str) -> Result<Value, VmError> {
    optional_field(vm, v, name, what)?.ok_or_else(|| script(format!("{what} has no {name}")))
}

/// Writes scalar struct field `name` of `v`.
pub(crate) fn set_field(vm: &Vm, v: &mut Value, name: &str, x: Value, what: &str) -> Result<(), VmError> {
    let ty = v.as_struct().ok_or_else(|| script(format!("{what} is not a struct")))?.ty;
    let id = vm.space.names.find(name).ok_or_else(|| script(format!("{what} has no {name}")))?;
    let (index, decl) = vm
        .space
        .classes
        .struct_layout(ty)
        .and_then(|l| l.field(id))
        .ok_or_else(|| script(format!("{what} has no {name}")))?;
    if decl.array_dim != 1 {
        return Err(script(format!("{what}.{name} has array_dim {}, expected scalar (1)", decl.array_dim)));
    }
    let s = v.struct_mut().ok_or_else(|| script(format!("{what} is not a struct")))?;
    let slot = usize::try_from(index).ok().and_then(|i| s.fields.get_mut(i)).ok_or_else(|| script(format!("{what} has no {name}")))?;
    *slot = x;
    Ok(())
}

fn optional_object(v: &Value, what: &str) -> Result<Option<ObjRef>, VmError> {
    match v {
        Value::Object(o) => Ok(*o),
        other => Err(script(format!("{what} is not an object ({other:?})"))),
    }
}

fn object_of(v: &Value) -> Option<ObjRef> {
    match v {
        Value::Object(o) => *o,
        _ => None,
    }
}

fn int(v: &Value) -> i64 {
    match v {
        Value::Int(i) => i64::from(*i),
        Value::Byte(b) => i64::from(*b),
        Value::Bool(b) => i64::from(*b),
        _ => 0,
    }
}

fn byte(v: &Value) -> u8 {
    u8::try_from(int(v)).unwrap_or(0)
}

fn float(v: &Value) -> f32 {
    match v {
        Value::Float(f) => *f,
        _ => 0.0,
    }
}

fn name_is(vm: &Vm, v: &Value, want: &str) -> bool {
    matches!(v, Value::Name(n) if vm.space.names.text(*n).eq_ignore_ascii_case(want))
}

fn is_none_name(vm: &Vm, v: &Value) -> bool {
    match v {
        Value::Name(n) => {
            let t = vm.space.names.text(*n);
            t.is_empty() || t.eq_ignore_ascii_case("None")
        }
        _ => true,
    }
}

fn class_path(vm: &Vm, class: ClassId) -> String {
    vm.space.classes.get_layout(class).map_or_else(|| format!("{class:?}"), |l| l.path().as_str().to_string())
}

fn is_a(vm: &Vm, class: ClassId, path: &str) -> bool {
    vm.space.classes.by_path(path).is_some_and(|p| vm.space.classes.is_child_of(class, p))
}

/// Refuses write-free with `NotRead` if `prop` was skipped during package decode on `o` (or inherited from a tainted
/// CDO/archetype without a clean whole-slot override).
fn check_not_skipped(vm: &Vm, o: ObjRef, prop: ow_object::ids::PropId, name: &str) -> Result<(), VmError> {
    if vm.defs.is_skipped_or_inherited(&vm.space, o, prop) {
        return Err(NotYet::not_read(format!("{UNIT}: {name} was skipped during decode"), RECORD_GAPS).into());
    }
    Ok(())
}

/// Property `name` of `o` as it stands, without loading anything.
fn read_prop(vm: &Vm, o: ObjRef, name: &str) -> Result<Option<Value>, VmError> {
    let class = vm.space.heap.get(o)?.class;
    match vm.space.prop(class, name) {
        Some(p) => {
            check_not_skipped(vm, o, p, name)?;
            Ok(Some(vm.space.read(o, PropAddr::scalar(p))?.clone()))
        }
        None => Ok(None),
    }
}

/// `o`'s class must declare `name`.
fn require_prop(vm: &Vm, class: ClassId, name: &str) -> Result<(), VmError> {
    vm.space.prop(class, name).map(|_| ()).ok_or_else(|| script(format!("{} has no {name}", class_path(vm, class))))
}

/// The collision table (the note's section 4.1, step 5) for `ComponentData.CollisionType`: the component flags set,
/// the component flags cleared, and the owner's flags set. The component flags are `PrimitiveComponent`'s, named by
/// bit position against the layout tool (open question 2): UNVERIFIED.
fn collision_flags(t: u8) -> (&'static [&'static str], &'static [&'static str], &'static [&'static str]) {
    const CA: &str = "CollideActors";
    const BA: &str = "BlockActors";
    const BRB: &str = "BlockRigidBody";
    const BNZE: &str = "BlockNonZeroExtent";
    const BZE: &str = "BlockZeroExtent";
    const OCA: &str = "bCollideActors";
    const OBA: &str = "bBlockActors";
    const OPE: &str = "bPushedByEncroachers";
    match t {
        0 => (&[], &[], &[]),
        1 => (&[], &[CA, BA, BRB], &[]),
        2 => (&[CA, BA, BNZE, BRB, BZE], &[], &[OCA, OBA, OPE]),
        3 => (&[CA, BA, BZE], &[BNZE, BRB], &[OCA, OBA]),
        4 => (&[CA, BNZE, BRB, BZE], &[BA], &[OCA, OPE]),
        5 => (&[CA, BZE], &[BA, BNZE, BRB], &[OCA]),
        6 => (&[CA, BA, BNZE, BRB], &[BZE], &[OCA, OBA, OPE]),
        7 => (&[CA, BNZE, BRB], &[BA, BZE], &[OCA, OPE]),
        9 => (&[CA, BA, BNZE, BZE], &[BRB], &[OCA, OBA]),
        _ => (&[], &[CA], &[]),
    }
}

/// One attachment, as the plan reads it.
#[derive(Debug, Clone)]
struct Attachment {
    data: Value,
    kind: Kind,
    base: Option<usize>,
    parent_id: Value,
    switch_id: i64,
}

/// A made attachment's parent: the owner, or attachment `i`'s new component.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Parent {
    Owner,
    Component(usize),
}

/// How `ReattachWeapons` executes after a made-`Mesh` step (`NATIVE_BODY_COMPOSITION_GAPS.md` §1, UNVERIFIED).
#[derive(Debug, Clone, Default)]
enum ReattachPlan {
    #[default]
    NoOp,
    /// Standard `WillowPawn.ReattachWeapons`: each held `WillowWeapon` with `ThirdPersonMesh == None` and
    /// `Instigator == None` receives `Instigator = owner`.
    SetInstigators(Vec<ObjRef>),
    /// Script override or cold class: dispatch `ReattachWeapons` through the VM in the write phase.
    CallEvent,
}

/// Non-skeletal `Mesh` attachment writes (`NATIVE_BODY_COMPOSITION_GAPS.md` §1, UNVERIFIED).
#[derive(Debug, Clone)]
struct NonSkeletalMesh {
    collision: bool,
    reattach: ReattachPlan,
}

/// Menu-mode visibility writes on a made `PrimitiveComponent` (`NATIVE_BODY_COMPOSITION_GAPS.md` §3.3, UNVERIFIED).
#[derive(Debug, Clone, Default)]
struct MenuWrites {
    depth_priority_group: Option<u8>,
    only_owner_see: Option<bool>,
    hidden_game: Option<bool>,
    translucency_sort_255: bool,
}

/// An old `Mesh` or `CylinderComponent` detached during `PostInitBodyComposition` (`NATIVE_BODY_COMPOSITION_GAPS.md`
/// §3.6, UNVERIFIED).
#[derive(Debug, Clone, Copy)]
enum ReleaseOld {
    /// Existing object on the owner before this build.
    Existing(ObjRef),
    /// Earlier attachment made in the same build.
    Earlier(usize),
}

/// The pawn's `PostInitBodyComposition` writes for one made component (section 4.5), decided in the preflight.
#[derive(Debug, Clone, Default)]
struct PostInit {
    /// Old `Mesh` component to release (unattached) before writing the new `Mesh`.
    release_mesh: Option<ReleaseOld>,
    /// Old `CylinderComponent` to release (unattached) before writing the new `CylinderComponent`.
    release_cylinder: Option<ReleaseOld>,
    /// Identifier `CylinderComponent`: `Pawn.CylinderComponent` = the component as a `CylinderComponent`, and
    /// `CollisionComponent` too when the body class's `bUseMeshForCollision` is clear.
    cylinder: Option<bool>,
    /// `Data.Name` `CustomHead`: `HeadMesh` = the component as a `SkeletalMeshComponent`.
    head: bool,
    /// Identifier `Mesh` with a skeletal component: the rest of the made-`Mesh` step ([`mesh_rest`]).
    mesh: Option<MeshRest>,
    /// Identifier `Mesh` with a non-skeletal component (`MESH_NOT_SKELETAL`).
    mesh_non_skeletal: Option<NonSkeletalMesh>,
    /// Menu visibility writes (`EBodyCompositionApplicationMode` 1, 2, 4, 5).
    menu: MenuWrites,
    /// Hook 2's plan (`render_hooks::owner_no_see`): `bOwnerNoSee` = true, then `bNeedsReattach` = true, on the made
    /// component, after the custom head (lane IMPL-DEFERRED-REATTACH-OWNER).
    owner_no_see: bool,
    /// Hook 3's plan (`render_hooks::light_environment`, section 7.1): `SetLightEnvironment`'s apply side on the made
    /// component, after hook 2's (lane IMPL-HOOK3-ARRAY-CHECK).
    light: Option<crate::world::component_setters::LightPlan>,
}

/// The `Parent` link's writes (NATIVE_INITIALIZE_BODY_COMPOSITION.md section 8.1, lane IMPL-CUSTOMHEAD-PARENT-LINK),
/// decided in the preflight.
#[derive(Debug, Clone)]
struct ParentLink {
    /// The parent attachment's index: its made component becomes `ParentAnimComponent`.
    parent: usize,
    /// `ParentBoneMap`: one slot per bone of the new component's mesh, or empty.
    map: Vec<i32>,
}

/// Section 8.1 step 1, from `class` alone (`pt`, the parent's template, stands in for the made parent): the new class
/// declares `ParentAnimComponent` taking the parent, `ParentBoneMap` an array of ints, and `bIsGestaltAccessoryMesh` a
/// bool, else `VmError::Script` naming it.
fn parent_link_declarations(vm: &Vm, pt: ObjRef, class: ClassId) -> Result<(), VmError> {
    let path = class_path(vm, class);
    let decl = |name: &str| -> Result<PropKind, VmError> {
        let p = vm.space.prop(class, name).ok_or_else(|| script(format!("{path} has no {name} (the Parent link)")))?;
        vm.space.classes.decl(p).map(|d| d.kind.clone()).ok_or_else(|| script(format!("{path}.{name} has no declaration")))
    };
    let link_kind = decl("ParentAnimComponent")?;
    // The parent's template stands in for the made parent, which has its class.
    vm.space
        .heap
        .check_value(&vm.space.classes, &link_kind, &Value::Object(Some(pt)))
        .map_err(|e| script(format!("{path}.ParentAnimComponent cannot take the parent: {e}")))?;
    if !matches!(decl("ParentBoneMap")?, PropKind::Array(inner) if matches!(*inner, PropKind::Int)) {
        return Err(script(format!("{path}.ParentBoneMap is not an array of ints")));
    }
    if !matches!(decl("bIsGestaltAccessoryMesh")?, PropKind::Bool) {
        return Err(script(format!("{path}.bIsGestaltAccessoryMesh is not a bool")));
    }
    Ok(())
}

/// The `Parent` link's preflight (section 8.1, lane IMPL-CUSTOMHEAD-PARENT-LINK; **UNVERIFIED**): reads only, loads
/// nothing. `parent` is the parent attachment's index and `pt` its template; `template` and `class` are the new
/// component's. In order:
/// 1. the declarations: the walk checks them first ([`parent_link_declarations`]), before its unloaded-template guard;
/// 2. the meshes as made: the new component's `SkeletalMesh` from its template, the parent's from `pt`. Either None:
///    the map is empty, and nothing more is read;
/// 3. the same mesh, or `bIsGestaltAccessoryMesh` set: the identity over the new mesh's reference skeleton;
/// 4. otherwise slot `k` is the parent mesh's bone with bone `k`'s name (`skeletal::find_bone`, which takes the first
///    of two equal names, an UNVERIFIED choice), or -1. A name the name table does not hold is no match; nothing is
///    interned.
///
/// A skeleton that cannot be read refuses with its reader's own `NotYet`, before any write.
fn parent_link_plan(vm: &Vm, parent: usize, pt: ObjRef, template: ObjRef, class: ClassId) -> Result<ParentLink, VmError> {
    let path = class_path(vm, class);
    let mesh_of = |o: ObjRef| -> Result<Option<ObjRef>, VmError> {
        match read_prop(vm, o, "SkeletalMesh")? {
            Some(Value::Object(m)) => Ok(m),
            None => Ok(None),
            Some(other) => Err(script(format!("{}.SkeletalMesh is not an object: {other:?}", class_path(vm, vm.space.heap.get(o)?.class)))),
        }
    };
    let (Some(mesh), Some(parent_mesh)) = (mesh_of(template)?, mesh_of(pt)?) else {
        return Ok(ParentLink { parent, map: Vec::new() });
    };
    let flag = match read_prop(vm, template, "bIsGestaltAccessoryMesh")? {
        Some(Value::Bool(b)) => b,
        other => return Err(script(format!("{path}.bIsGestaltAccessoryMesh is not a bool on the template: {other:?}"))),
    };
    let index = |k: usize| i32::try_from(k).map_err(|_| script(format!("{path}: a bone index past the int range")));
    let skeleton = crate::world::skeletal::reference_skeleton(vm, mesh)?;
    if mesh == parent_mesh || flag {
        return Ok(ParentLink { parent, map: (0..skeleton.len()).map(index).collect::<Result<_, _>>()? });
    }
    crate::world::skeletal::reference_skeleton(vm, parent_mesh)?;
    let mut map = Vec::with_capacity(skeleton.len());
    for bone in &skeleton.bones {
        let found = match vm.space.names.find(&bone.name) {
            Some(name) => crate::world::skeletal::find_bone(vm, parent_mesh, name)?,
            None => None,
        };
        map.push(match found {
            Some(k) => index(k)?,
            None => -1,
        });
    }
    Ok(ParentLink { parent, map })
}

/// The made `Mesh`'s writes, decided in the preflight (NATIVE_MESH_REST.md section 4;
/// NATIVE_BODY_COMPOSITION_GAPS.md section 1).
#[derive(Debug, Clone)]
struct MeshRest {
    /// The attachment's index, kept as a byte (its low 8 bits).
    index: u8,
    /// The lookups' answers over the planned copy (lane FIX-BODY-COMPOSITION-LOOKUP-STALE, review r2 of #618): the four
    /// animation fields, `bUsingFootIK` and `SlotNodes`, on template objects, written through the copy's map.
    lookups: crate::world::anim_node_lookup::Settled,
    /// `CollisionComponent` = the mesh (`bUseMeshForCollision`).
    collision: bool,
    /// The template's tree, which the attach instances first (crate::world::anim_tree_copy).
    tree: Option<ObjRef>,
    /// `ReattachWeapons` plan after the skeletal writes.
    reattach: ReattachPlan,
}

/// Which skeletal component receives a socket attach.
#[derive(Debug, Clone, Copy)]
enum SocketTarget {
    /// An attachment created earlier in the same build.
    Made(usize),
    /// An existing skeletal component on the owner (e.g. `Pawn.Mesh` via `ACTOR_SOCKETS` miss).
    Existing(ObjRef),
}

/// A socket attach to a skeletal parent that answered true (NATIVE_BODYCOMP_SOCKET_BONE_TABLES.md section 4;
/// NATIVE_BODY_COMPOSITION_GAPS.md sections 2.1-2.4): the parent's `Attachments` entry, decal reattach, and back link.
#[derive(Debug, Clone)]
struct SocketAttach {
    /// The skeletal parent component receiving the attachment.
    target: SocketTarget,
    bone: NameId,
    location: [f32; 3],
    /// Pitch, yaw, roll.
    rotation: [i32; 3],
    /// The parent's `Attachments` entry struct (None when `skip_attach_writes` is true).
    entry: Option<StructId>,
    /// `AttachedToSkelComponent` = the parent (the new component is a `SkeletalMeshComponent`).
    back_link: bool,
    /// Exact `Engine.DecalComponent` on a parent with `bAcceptsDynamicDecals == false`: set flag + `bNeedsReattach`.
    decal_reattach: bool,
    /// `ParentAnimComponent != None`: skip `Attachments`/`AttachedToSkelComponent` writes while still returning `true`
    /// (so owner retry does NOT run).
    skip_attach_writes: bool,
}

/// How a made component is attached (`NATIVE_BODY_COMPOSITION_GAPS.md` §2.4-2.5).
#[derive(Debug, Clone)]
enum AttachPlan {
    /// Actor attach to `owner`, optionally adding `(translation, rotation)` delta onto a `PrimitiveComponent`.
    Actor { delta: Option<([f32; 3], [i32; 3])> },
    /// Skeletal socket attach.
    Socket(SocketAttach),
}

/// What the walk makes for one attachment (its record).
#[derive(Debug, Clone)]
enum Made {
    No,
    Component {
        template: ObjRef,
        class: ClassId,
        collision: u8,
        post: PostInit,
        attach: AttachPlan,
        link: Option<ParentLink>,
    },
    /// A switch's record holds its own parent and effective value (`Int`, after any client-apply unpack).
    Switch { parent: Parent, value: i64 },
    /// A custom head or skin: an entry, but not made.
    Custom,
}

/// One teardown action for an old `InstanceDataState.Data` entry during `REBUILD` (§3.1, reverse order).
#[derive(Debug, Clone)]
enum Teardown {
    /// Unattached component to remove from `Owner.Components` / skeletal `Attachments`, clearing `Owner`.
    Component(ObjRef),
}

/// The preflight's result.
#[derive(Debug)]
pub struct Plan {
    /// Whether `InstanceDataState.Data` was non-empty and must be torn down & emptied first (`REBUILD`).
    rebuild: bool,
    /// Reverse-order teardown steps for `REBUILD`.
    teardown: Vec<Teardown>,
    attachments: Vec<Attachment>,
    made: Vec<Made>,
    authority: bool,
    /// Client-side apply update to `ReplicatedInstanceDataState.bNeedToApplyThisState` (`CLIENT_APPLY`).
    client_need_apply: Option<bool>,
    entry_struct: StructId,
}

/// The call's inputs.
pub struct Inputs {
    pub owner: Option<ObjRef>,
    pub composition: Value,
    pub set: Value,
    pub replicated: Value,
    pub mode: u8,
}

/// The two destinations (the pawn's own properties).
pub const SET: &str = "InstanceDataState";
pub const REPLICATED: &str = "ReplicatedInstanceDataState";

/// What [`mesh_rest`] reads.
struct Rest {
    owner: ObjRef,
    owner_class: ClassId,
    /// The made component's class (the template's).
    class: ClassId,
    authority: bool,
    mesh_for_collision: bool,
}

/// What one of the made-`Mesh` step's writes needs of its destination (review r1 of #570, item 3).
#[derive(Debug, Clone, Copy)]
enum Want {
    Bool,
    Float,
    Byte,
    /// An object property that takes an object of this class (or a subclass).
    Takes(ClassId),
    /// An object property (only None is written).
    AnyObject,
    Array,
}

/// `name` is declared on `class` as a property `want` can be written to, else `VmError::Script` naming both.
fn require_kind(vm: &Vm, class: ClassId, name: &str, want: Want) -> Result<(), VmError> {
    let p = vm.space.prop(class, name).ok_or_else(|| script(format!("{} has no {name}", class_path(vm, class))))?;
    let ok = match (vm.space.classes.decl(p).map(|d| &d.kind), want) {
        (Some(PropKind::Bool), Want::Bool)
        | (Some(PropKind::Float), Want::Float)
        | (Some(PropKind::Byte { .. }), Want::Byte)
        | (Some(PropKind::Object { .. }), Want::AnyObject)
        | (Some(PropKind::Array(_)), Want::Array) => true,
        (Some(PropKind::Object { class: base }), Want::Takes(c)) => vm.space.classes.is_child_of(c, *base),
        _ => false,
    };
    if ok {
        Ok(())
    } else {
        Err(script(format!("{}.{name} cannot take the made-Mesh step's write ({want:?})", class_path(vm, class))))
    }
}

/// Returns `NotRead` when `o` is unloaded, failed to load, or lacks its class's slot buffer (a load is a write).
fn require_resident(vm: &Vm, o: ObjRef) -> Result<(), VmError> {
    if vm.defs.is_failed(&vm.space, o) {
        return Err(not_read(failed_template(&crate::world::pawn_meshes::handle_path(vm, o))));
    }
    let entry = vm.space.heap.get(o)?;
    let slotless = vm.space.classes.get_layout(entry.class).is_some_and(|l| l.slot_count() > 0 && entry.slots.is_empty());
    if vm.defs.is_unloaded(&vm.space, o) || slotless {
        return Err(not_read(lazy_template(&crate::world::pawn_meshes::handle_path(vm, o))));
    }
    Ok(())
}

/// Preflights `WillowPawn.ReattachWeapons` (`NATIVE_BODY_COMPOSITION_GAPS.md` §1, UNVERIFIED):
/// - no definition (`Some(None)`): exact no-op;
/// - `WillowGame.WillowPawn.ReattachWeapons`: checks `Weapon` and `OffHandWeapon`; non-`WillowWeapon` is a no-op;
///   `WillowWeapon` with `ThirdPersonMesh == None` plans `Instigator = owner` (if `Instigator == None`);
///   `ThirdPersonMesh != None` refuses with `NotYet::not_ported` (third-person visual presentation);
/// - script override or cold class (`None`): plans normal VM event dispatch in the write phase.
fn plan_reattach(vm: &Vm, owner: ObjRef, owner_class: ClassId) -> Result<ReattachPlan, VmError> {
    match ow_vm::states::find_loaded_event(vm, owner, "ReattachWeapons")? {
        Some(None) => Ok(ReattachPlan::NoOp),
        Some(Some(f))
            if !vm.is_bound_unaudited(f)
                && vm.function(f).is_some_and(|d| d.path.as_str().eq_ignore_ascii_case(REATTACH_WEAPONS)) =>
        {
            let mut instigators = Vec::new();
            for hand in ["Weapon", "OffHandWeapon"] {
                let Some(val) = read_prop(vm, owner, hand)? else {
                    return Err(script(format!("{} has no {hand}", class_path(vm, owner_class))));
                };
                let Some(w) = object_of(&val) else {
                    continue;
                };
                let w_class = vm.space.heap.get(w)?.class;
                if !is_a(vm, w_class, WILLOW_WEAPON) {
                    continue;
                }
                require_resident(vm, w)?;
                if object_prop(vm, w, "ThirdPersonMesh")?.is_some() {
                    return Err(NotYet::not_ported(HELD_WEAPON, RECORD_GAPS).into());
                }
                if object_prop(vm, w, "Instigator")?.is_none() {
                    require_kind(vm, w_class, "Instigator", Want::Takes(owner_class))?;
                    instigators.push(w);
                }
            }
            if instigators.is_empty() {
                Ok(ReattachPlan::NoOp)
            } else {
                Ok(ReattachPlan::SetInstigators(instigators))
            }
        }
        Some(Some(_)) | None => Ok(ReattachPlan::CallEvent),
    }
}

/// Applies a planned `ReattachWeapons` step in the write phase.
fn apply_reattach(vm: &mut Vm, owner: ObjRef, plan: &ReattachPlan) -> Result<(), VmError> {
    match plan {
        ReattachPlan::NoOp => Ok(()),
        ReattachPlan::SetInstigators(weapons) => {
            for &w in weapons {
                write_prop(vm, w, "Instigator", Value::Object(Some(owner)))?;
            }
            Ok(())
        }
        ReattachPlan::CallEvent => {
            if let Some(f) = ow_vm::states::find_event(vm, owner, "ReattachWeapons")? {
                crate::actors::call_with_zeros(vm, f, Some(owner), vec![])?;
            }
            Ok(())
        }
    }
}

/// The rest of the made-`Mesh` step's preflight (module documentation; NATIVE_MESH_REST.md section 4;
/// NATIVE_BODY_COMPOSITION_GAPS.md section 1). Reads only.
fn mesh_rest(
    vm: &Vm,
    r: &Rest,
    index: usize,
    lookups: crate::world::anim_node_lookup::Settled,
    template: ObjRef,
) -> Result<MeshRest, VmError> {
    // 1. The flag.
    require_kind(vm, r.class, SKIP_FLAG, Want::Bool)?;
    // 2. The pawn's fields, each checked against the write it takes (review r1 of #570, item 3), so no write fails
    // after the mesh is made.
    let owner_fields = [
        ("Mesh", Want::Takes(r.class)),
        ("MeshBodyCompositionIndex", Want::Byte),
        (ANIM_FIELDS[0], Want::AnyObject),
        (ANIM_FIELDS[1], Want::AnyObject),
        (ANIM_FIELDS[2], Want::AnyObject),
        (ANIM_FIELDS[3], Want::AnyObject),
        (ANIM_FIELDS[4], Want::Bool),
        ("SlotNodes", Want::Array),
    ];
    for (name, want) in owner_fields {
        require_kind(vm, r.owner_class, name, want)?;
    }
    if r.authority {
        require_kind(vm, r.owner_class, "RepMeshScale", Want::Float)?;
        require_kind(vm, r.class, "Scale", Want::Float)?;
    }
    if r.mesh_for_collision {
        require_kind(vm, r.owner_class, "CollisionComponent", Want::Takes(r.class))?;
    }
    // 3. `ReattachWeapons` (NATIVE_BODY_COMPOSITION_GAPS.md §1).
    let reattach = plan_reattach(vm, r.owner, r.owner_class)?;
    let tree = read_prop(vm, template, "AnimTreeTemplate")?.and_then(|v| object_of(&v));
    Ok(MeshRest { index: index as u8, lookups, collision: r.mesh_for_collision, tree, reattach })
}

/// The made `Mesh`'s writes (module documentation), after the attach: the tree instance, then section 3's order.
fn write_mesh_rest(vm: &mut Vm, owner: ObjRef, made: ObjRef, m: &MeshRest, authority: bool) -> Result<(), VmError> {
    // The copy's map from each template object to its copy (review r2 of #618): the lookups' answers are template
    // objects. With no tree the answers are all None and empty, and the map is empty.
    let map = match m.tree {
        Some(tree) => crate::world::anim_tree_copy::instance_with_map(vm, made, tree)?.1,
        None => ow_core::DetMap::new(),
    };
    write_prop(vm, owner, "Mesh", Value::Object(Some(made)))?;
    write_prop(vm, owner, "MeshBodyCompositionIndex", Value::Byte(m.index))?;
    write_prop(vm, made, SKIP_FLAG, Value::Bool(true))?;
    // The four animation fields, `bUsingFootIK` and `SlotNodes` (NATIVE_ANIM_NODE_LOOKUP.md sections 1 and 2): the
    // copies of the planned answers.
    crate::world::anim_node_lookup::apply(vm, owner, &m.lookups, &map)?;
    if authority {
        let scale = read_prop(vm, made, "Scale")?.unwrap_or(Value::Float(0.0));
        write_prop(vm, owner, "RepMeshScale", scale)?;
    }
    if m.collision {
        write_prop(vm, owner, "CollisionComponent", Value::Object(Some(made)))?;
    }
    apply_reattach(vm, owner, &m.reattach)?;
    Ok(())
}

/// One socket attach's inputs: the parent target, its template/object and class, and the new component's.
struct Socket {
    target: SocketTarget,
    pt: ObjRef,
    pc: ClassId,
    template: ObjRef,
    class: ClassId,
    owner: ObjRef,
}

/// A bool property of `o` as it stands; a missing or non-bool one is `VmError::Script`.
fn bool_prop(vm: &Vm, o: ObjRef, name: &str) -> Result<bool, VmError> {
    let class = vm.space.heap.get(o)?.class;
    match read_prop(vm, o, name)? {
        Some(Value::Bool(b)) => Ok(b),
        Some(other) => Err(script(format!("{}.{name} holds {}, not a bool", class_path(vm, class), other.kind_name()))),
        None => Err(script(format!("{} has no {name}", class_path(vm, class)))),
    }
}

/// An object property of `o` as it stands; a missing or non-object one is `VmError::Script`.
fn object_prop(vm: &Vm, o: ObjRef, name: &str) -> Result<Option<ObjRef>, VmError> {
    let class = vm.space.heap.get(o)?.class;
    match read_prop(vm, o, name)? {
        Some(Value::Object(x)) => Ok(x),
        Some(other) => Err(script(format!("{}.{name} holds {}, not an object", class_path(vm, class), other.kind_name()))),
        None => Err(script(format!("{} has no {name}", class_path(vm, class)))),
    }
}

/// Rule 1, the remap: the first `GestaltData.SocketMappings` entry whose `OriginalSocketName` is `name` gives its
/// `MangledSocketName`; with no match the name stays.
fn remap(vm: &Vm, pt: ObjRef, name: NameId) -> Result<NameId, VmError> {
    let Some(data) = read_prop(vm, pt, "GestaltData")? else {
        return Err(script(format!("{} has no GestaltData", class_path(vm, vm.space.heap.get(pt)?.class))));
    };
    let list = field(vm, &data, "SocketMappings", "GestaltDataContainer")?;
    let entries = list.elements().ok_or_else(|| script("GestaltDataContainer.SocketMappings is not an array".into()))?;
    for e in entries {
        let from = field(vm, e, "OriginalSocketName", "SocketRemapEntry")?;
        let to = field(vm, e, "MangledSocketName", "SocketRemapEntry")?;
        match (from, to) {
            (Value::Name(f), Value::Name(t)) if f == name => return Ok(t),
            (Value::Name(_), Value::Name(_)) => {}
            _ => return Err(script("a SocketRemapEntry holds a non-name".into())),
        }
    }
    Ok(name)
}

/// The skeletal component's socket attach, planned (NATIVE_BODYCOMP_SOCKET_BONE_TABLES.md section 4, rules 1 to 6):
/// `Ok(None)` is its false (the owner retry). Reads only: nothing is written, loaded, drawn or interned.
fn socket_plan(vm: &Vm, x: &Socket, socket: &Value) -> Result<Option<SocketAttach>, VmError> {
    let Value::Name(asked) = socket else {
        return Ok(None);
    };
    // 1. The remap. 2. The early exits: a None name, or no mesh.
    let name = remap(vm, x.pt, *asked)?;
    if is_none_name(vm, &Value::Name(name)) {
        return Ok(None);
    }
    let Some(mesh) = object_prop(vm, x.pt, "SkeletalMesh")? else {
        return Ok(None);
    };
    // 3. The sockets, in order, to the first match. 4. The bones, on a miss.
    let (bone, location, rotation) = match crate::world::skeletal::find_socket(vm, mesh, name)? {
        Some(found) => {
            let l = found.socket.location;
            let r = found.socket.rotation;
            // Added to the zero offsets the body composition passes; the socket's scale is not used.
            (found.bone, [0.0 + l[0], 0.0 + l[1], 0.0 + l[2]], [r[0].wrapping_add(0), r[1].wrapping_add(0), r[2].wrapping_add(0)])
        }
        None => match crate::world::skeletal::find_bone(vm, mesh, name)? {
            Some(_) => (name, [0.0; 3], [0; 3]),
            None => return Ok(None),
        },
    };
    // 5. The attach's gates (`NATIVE_BODY_COMPOSITION_GAPS.md` §2.1-2.3, UNVERIFIED).
    require_resident(vm, x.template)?;
    // §2.3: exact `Engine.DecalComponent` with parent `bAcceptsDynamicDecals == false` sets the flag and calls
    // `BeginDeferredReattach` (checked before `AttachComponent`).
    let mut decal_reattach = false;
    if class_path(vm, x.class).eq_ignore_ascii_case(DECAL) && !bool_prop(vm, x.pt, "bAcceptsDynamicDecals")? {
        let overrides = [("Owner", Value::Object(Some(x.owner))), ("bNeedsReattach", Value::Bool(false))];
        let slots = match x.target {
            SocketTarget::Existing(_) => crate::world::component_setters::Slots::of(x.pt),
            SocketTarget::Made(_) => crate::world::component_setters::Slots { object: x.pt, overrides: &overrides },
        };
        if crate::world::component_setters::plan_flag(vm, slots, "bAcceptsDynamicDecals", true, UNIT)? {
            crate::world::component_setters::reattach_check(vm, slots, UNIT)?;
            decal_reattach = true;
        }
    }
    // §2.1: `DetachFromAny` when `bAttached == true` requires the scene layer's `Detach(false)` (`LayerAbsent`).
    if bool_prop(vm, x.template, "bAttached")? {
        return Err(NotYet::layer_absent(SOCKET_DETACH, SCENE_LAYER, RECORD_GAPS).into());
    }
    // §2.2: `ParentAnimComponent != None` skips `Attachments`/`AttachedToSkelComponent` writes while returning `true`.
    if object_prop(vm, x.pt, "ParentAnimComponent")?.is_some() {
        return Ok(Some(SocketAttach {
            target: x.target,
            bone,
            location,
            rotation,
            entry: None,
            back_link: false,
            decal_reattach,
            skip_attach_writes: true,
        }));
    }
    if bool_prop(vm, x.pt, "bAttached")? {
        return Err(NotYet::layer_absent(SOCKET_PLACEMENT, BONE_TRANSFORM_LAYER, RECORD_SOCKETS).into());
    }
    // 6. The writes' destinations, checked so no write fails: the parent's `Attachments` and its entry's five fields,
    // and the new component's `AttachedToSkelComponent`.
    let p = vm.space.prop(x.pc, "Attachments").ok_or_else(|| script(format!("{} has no Attachments", class_path(vm, x.pc))))?;
    let entry = match vm.space.classes.decl(p).map(|d| &d.kind) {
        Some(PropKind::Array(inner)) => match inner.as_ref() {
            PropKind::Struct(id) => *id,
            _ => return Err(script(format!("{}.Attachments is not an array of structs", class_path(vm, x.pc)))),
        },
        _ => return Err(script(format!("{}.Attachments is not an array", class_path(vm, x.pc)))),
    };
    let back_link = is_a(vm, x.class, SKELETAL);
    if back_link {
        require_kind(vm, x.class, "AttachedToSkelComponent", Want::Takes(x.pc))?;
        // The made child takes its template's slots, so the back link's slot must be there to write (review r2 of
        // #641): read it from the template, read-only, so a template without it refuses before the build writes.
        let class = class_path(vm, x.class);
        let p = vm.space.prop(x.class, "AttachedToSkelComponent").ok_or_else(|| script(format!("{class} has no AttachedToSkelComponent")))?;
        vm.space
            .read(x.template, PropAddr::scalar(p))
            .map_err(|e| script(format!("{class}.AttachedToSkelComponent cannot be read on the new component's template: {e}")))?;
    }
    let sa = SocketAttach {
        target: x.target,
        bone,
        location,
        rotation,
        entry: Some(entry),
        back_link,
        decal_reattach,
        skip_attach_writes: false,
    };
    // The write's values against the heap's write rules (review r1 of #641, item 2), so no write fails after the build
    // has written: the parent's list as the made copy starts it (its template's), and the planned entry, its
    // `Component` the new component's template (the made copy's class). Each field's declared kind is checked, the
    // offsets' too, and the entry's `Component` against the class it takes.
    let kind = vm.space.classes.decl(p).map(|d| d.kind.clone()).ok_or_else(|| script("Attachments has no declaration".into()))?;
    let PropKind::Array(inner) = &kind else {
        return Err(script("Attachments is not declared as an array".into()));
    };
    let check = |what: &str, k: &PropKind, v: &Value| -> Result<(), VmError> {
        vm.space
            .heap
            .check_value(&vm.space.classes, k, v)
            .map_err(|e| script(format!("{}.Attachments cannot take the socket attach's {what}: {e}", class_path(vm, x.pc))))
    };
    let current = read_prop(vm, x.pt, "Attachments")?.unwrap_or(Value::None);
    check("list", &kind, &current)?;
    check("entry", inner, &socket_entry(vm, &sa, x.template)?)?;
    Ok(Some(sa))
}

fn check_struct_defined_rec(vm: &Vm, sid: StructId, seen: &mut Vec<StructId>) -> Result<(), VmError> {
    if seen.contains(&sid) {
        return Err(script(format!("cyclic struct layout {sid:?}")));
    }
    let layout = vm
        .space
        .classes
        .struct_layout(sid)
        .ok_or_else(|| script(format!("struct {sid:?} has no layout")))?;
    seen.push(sid);
    let nested: Vec<StructId> = layout
        .fields()
        .filter_map(|(_, d)| match d.kind {
            PropKind::Struct(inner) => Some(inner),
            _ => None,
        })
        .collect();
    for inner in nested {
        check_struct_defined_rec(vm, inner, seen)?;
    }
    seen.pop();
    Ok(())
}

fn safe_struct_zero(vm: &Vm, sid: StructId) -> Result<Value, VmError> {
    check_struct_defined_rec(vm, sid, &mut Vec::new())?;
    Ok(vm.space.classes.zero_value(&PropKind::Struct(sid)))
}

/// The `Attachments` entry for `component`: `Component`, `BoneName`, the offsets and a unit scale. The preflight builds
/// it with the new component's template standing in for the component (the made copy has the template's class) and
/// checks it against the heap's write rules (review r1 of #641, item 2); the write builds it again with the made one.
fn socket_entry(vm: &Vm, sa: &SocketAttach, component: ObjRef) -> Result<Value, VmError> {
    let entry = sa.entry.ok_or_else(|| script("socket entry struct missing".into()))?;
    let mut e = safe_struct_zero(vm, entry)?;
    set_field(vm, &mut e, "Component", Value::Object(Some(component)), "Attachment")?;
    set_field(vm, &mut e, "BoneName", Value::Name(sa.bone), "Attachment")?;
    let put = |vm: &Vm, e: &mut Value, f: &str, parts: [&str; 3], values: [Value; 3]| -> Result<(), VmError> {
        let mut v = field(vm, e, f, "Attachment")?;
        for (part, x) in parts.into_iter().zip(values) {
            set_field(vm, &mut v, part, x, f)?;
        }
        set_field(vm, e, f, v, "Attachment")
    };
    put(vm, &mut e, "RelativeLocation", ["X", "Y", "Z"], sa.location.map(Value::Float))?;
    put(vm, &mut e, "RelativeRotation", ["Pitch", "Yaw", "Roll"], sa.rotation.map(Value::Int))?;
    put(vm, &mut e, "RelativeScale", ["X", "Y", "Z"], [1.0f32; 3].map(Value::Float))?;
    Ok(e)
}

/// The socket attach's writes (the note's section 4, "The writes"; `NATIVE_BODY_COMPOSITION_GAPS.md` §2.2-2.3):
/// optional decal reattach (`bAcceptsDynamicDecals` + `bNeedsReattach`), then `parent`'s `Attachments` entry and back
/// link (skipped when `sa.skip_attach_writes` is true for `ParentAnimComponent != None`).
fn write_socket_attach(vm: &mut Vm, parent: ObjRef, child: ObjRef, sa: &SocketAttach) -> Result<(), VmError> {
    if sa.decal_reattach {
        crate::world::component_setters::apply_flag(vm, parent, "bAcceptsDynamicDecals", true, UNIT)?;
    }
    if sa.skip_attach_writes {
        return Ok(());
    }
    let e = socket_entry(vm, sa, child)?;
    let class = vm.space.heap.get(parent)?.class;
    let p = vm.space.prop(class, "Attachments").ok_or_else(|| script(format!("{} has no Attachments", class_path(vm, class))))?;
    let mut list = vm.space.read(parent, PropAddr::scalar(p))?.clone();
    let at = if let Some(items) = list.elements() {
        let mut found = None;
        for (idx, v) in items.iter().enumerate() {
            let c = field(vm, v, "Component", "Attachment")?;
            if optional_object(&c, "Attachment.Component")? == Some(child) {
                found = Some(idx);
                break;
            }
        }
        found
    } else {
        None
    };
    let items = list.array_mut().ok_or_else(|| script(format!("{}.Attachments is not an array", class_path(vm, class))))?;
    match at {
        Some(i) => items[i] = e,
        None => items.push(e),
    }
    vm.space.write(parent, PropAddr::scalar(p), list)?;
    if sa.back_link {
        write_prop(vm, child, "AttachedToSkelComponent", Value::Object(Some(parent)))?;
    }
    Ok(())
}

/// Reads local `(Translation, Rotation)` from a `PrimitiveComponent` (or zero if not a primitive / undeclared).
fn local_offset_of(vm: &Vm, o: ObjRef) -> Result<([f32; 3], [i32; 3]), VmError> {
    let mut loc = [0.0f32; 3];
    let mut rot = [0i32; 3];
    if let Some(v) = read_prop(vm, o, "Translation")? {
        for (slot, axis) in loc.iter_mut().zip(["X", "Y", "Z"]) {
            match field(vm, &v, axis, "Translation")? {
                Value::Float(f) => *slot = f,
                other => return Err(script(format!("Translation.{axis} is not a float ({other:?})"))),
            }
        }
    }
    if let Some(v) = read_prop(vm, o, "Rotation")? {
        for (slot, axis) in rot.iter_mut().zip(["Pitch", "Yaw", "Roll"]) {
            match field(vm, &v, axis, "Rotation")? {
                Value::Int(i) => *slot = i,
                other => return Err(script(format!("Rotation.{axis} is not an int ({other:?})"))),
            }
        }
    }
    Ok((loc, rot))
}

fn add_offset(a: ([f32; 3], [i32; 3]), b: ([f32; 3], [i32; 3])) -> ([f32; 3], [i32; 3]) {
    (
        [a.0[0] + b.0[0], a.0[1] + b.0[1], a.0[2] + b.0[2]],
        [a.1[0].wrapping_add(b.1[0]), a.1[1].wrapping_add(b.1[1]), a.1[2].wrapping_add(b.1[2])],
    )
}

/// Preflights `REBUILD` teardown of non-empty `InstanceDataState.Data` in reverse order (`NATIVE_BODY_COMPOSITION_GAPS.md` §3.1).
fn plan_rebuild(
    vm: &Vm,
    old_entries: &[Value],
    type_enum: Option<ow_object::ids::EnumId>,
) -> Result<(Vec<Teardown>, Vec<ObjRef>), VmError> {
    let mut teardown = Vec::new();
    let mut removed_comps = Vec::new();
    for entry in old_entries.iter().rev() {
        let kind = kind_of(vm, type_enum, byte(&field(vm, entry, "Type", "InstanceDataUnion")?));
        match kind {
            Kind::Component => {
                let cd = field(vm, entry, "ComponentData", "InstanceDataUnion")?;
                let Some(comp) = object_of(&field(vm, &cd, "Component", "ComponentData")?) else {
                    continue;
                };
                require_resident(vm, comp)?;
                let c_class = vm.space.heap.get(comp)?.class;
                let delete_by_owner = int(&field(vm, entry, "DeleteByOwner", "InstanceDataUnion")?) != 0;
                if is_a(vm, c_class, PARTICLE_SYSTEM) && !delete_by_owner {
                    return Err(NotYet::not_ported(REBUILD, RECORD_GAPS).into());
                }
                if read_prop(vm, comp, "bAttached")?.is_some_and(|v| matches!(v, Value::Bool(true))) {
                    return Err(NotYet::layer_absent(REBUILD, SCENE_LAYER, RECORD_GAPS).into());
                }
                require_prop(vm, c_class, "Owner")?;
                removed_comps.push(comp);
                teardown.push(Teardown::Component(comp));
            }
            Kind::Object => {
                if let Some(v) = optional_field(vm, entry, "Object", "InstanceDataUnion")?
                    && let Some(obj) = optional_object(&v, "InstanceDataUnion.Object")?
                {
                    let o_class = vm.space.heap.get(obj)?.class;
                    if is_a(vm, o_class, SKEL_CONTROL_BASE) {
                        return Err(NotYet::layer_absent(REBUILD, ANIM_LAYER, RECORD_GAPS).into());
                    }
                }
            }
            Kind::Actor => {
                if let Some(v) = optional_field(vm, entry, "Object", "InstanceDataUnion")?
                    && optional_object(&v, "InstanceDataUnion.Object")?.is_some()
                {
                    return Err(NotYet::not_ported(REBUILD, RECORD_GAPS).into());
                }
            }
            Kind::Switch | Kind::Custom | Kind::Plain | Kind::ActorTemplate | Kind::PickupTemplate | Kind::Unknown(_) => {}
        }
    }
    Ok((teardown, removed_comps))
}

/// Preflights `HIT_REGION` registration (`NATIVE_BODY_COMPOSITION_GAPS.md` §3.5, UNVERIFIED):
/// exact no-op when not `WillowGame.BodyHitRegionDefinition`, `BehaviorProviderDefinition == None`, or
/// `BehaviorSequences` is empty; `NotPorted` when active provider registration is required.
fn plan_hit_region(vm: &Vm, hr: ObjRef) -> Result<(), VmError> {
    let hr_class = vm.space.heap.get(hr)?.class;
    if !is_a(vm, hr_class, BODY_HIT_REGION) {
        return Ok(());
    }
    require_resident(vm, hr)?;
    let Some(bpd) = read_prop(vm, hr, "BehaviorProviderDefinition")?.and_then(|v| object_of(&v)) else {
        return Ok(());
    };
    require_resident(vm, bpd)?;
    let seqs = read_prop(vm, bpd, "BehaviorSequences")?;
    if seqs.as_ref().and_then(|v| v.elements()).is_none_or(|e| e.is_empty()) {
        return Ok(());
    }
    Err(NotYet::not_ported(HIT_REGION, RECORD_GAPS).into())
}

/// Preflights menu visibility writes for `mode` (`NATIVE_BODY_COMPOSITION_GAPS.md` §3.3, UNVERIFIED).
fn plan_menu_writes(vm: &Vm, owner: ObjRef, template: ObjRef, class: ClassId, mode: u8) -> Result<MenuWrites, VmError> {
    if !is_a(vm, class, PRIMITIVE) || !matches!(mode, 1 | 2 | 4 | 5) {
        return Ok(MenuWrites::default());
    }
    require_resident(vm, template)?;
    let (want_dpg, want_only_owner, want_hidden, want_sort) = match mode {
        1 => (Some(2u8), true, false, true),  // EBCAM_BackMenu
        2 => (Some(1u8), true, false, true),  // EBCAM_BackMenuInspection
        4 => (None, false, false, false),     // EBCAM_Frontend
        5 => (Some(2u8), false, false, false), // EBCAM_Foreground
        _ => return Ok(MenuWrites::default()),
    };
    let overrides = [("Owner", Value::Object(Some(owner))), ("bNeedsReattach", Value::Bool(false))];
    let slots = crate::world::component_setters::Slots { object: template, overrides: &overrides };
    let mut mw = MenuWrites::default();
    let mut needs_reattach = false;
    if let Some(dpg) = want_dpg {
        crate::world::component_setters::schemas(vm, template, &crate::world::component_setters::REATTACH_FIELDS, UNIT)?;
        let p = vm
            .space
            .prop(class, "DepthPriorityGroup")
            .ok_or_else(|| script(format!("{} has no DepthPriorityGroup", class_path(vm, class))))?;
        let decl = vm
            .space
            .classes
            .decl(p)
            .ok_or_else(|| script(format!("{}.DepthPriorityGroup has no declaration", class_path(vm, class))))?;
        if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Byte { .. }) {
            return Err(script(format!(
                "{}.DepthPriorityGroup is declared as {:?} (array_dim {}), not a scalar byte",
                class_path(vm, class),
                decl.kind,
                decl.array_dim
            )));
        }
        let cur = read_prop(vm, template, "DepthPriorityGroup")?
            .ok_or_else(|| script(format!("{} has no DepthPriorityGroup", class_path(vm, class))))?;
        if byte(&cur) != dpg {
            mw.depth_priority_group = Some(dpg);
            needs_reattach = true;
        }
    }
    if crate::world::component_setters::plan_flag(vm, slots, "bOnlyOwnerSee", want_only_owner, UNIT)? {
        mw.only_owner_see = Some(want_only_owner);
        needs_reattach = true;
    }
    if crate::world::component_setters::plan_flag(vm, slots, "HiddenGame", want_hidden, UNIT)? {
        mw.hidden_game = Some(want_hidden);
        needs_reattach = true;
    }
    if needs_reattach {
        crate::world::component_setters::reattach_check(vm, slots, UNIT)?;
    }
    if want_sort {
        let p = vm
            .space
            .prop(class, "TranslucencySortPriority")
            .ok_or_else(|| script(format!("{} has no TranslucencySortPriority", class_path(vm, class))))?;
        let decl = vm
            .space
            .classes
            .decl(p)
            .ok_or_else(|| script(format!("{}.TranslucencySortPriority has no declaration", class_path(vm, class))))?;
        if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Byte { .. } | PropKind::Int) {
            return Err(script(format!(
                "{}.TranslucencySortPriority is declared as {:?} (array_dim {}), not a scalar byte or int",
                class_path(vm, class),
                decl.kind,
                decl.array_dim
            )));
        }
        mw.translucency_sort_255 = true;
    }
    Ok(mw)
}

/// Applies menu visibility writes on `made` in the write phase.
fn apply_menu_writes(vm: &mut Vm, made: ObjRef, mw: &MenuWrites) -> Result<(), VmError> {
    if let Some(dpg) = mw.depth_priority_group {
        crate::world::component_setters::write(vm, made, "DepthPriorityGroup", Value::Byte(dpg), UNIT)?;
        crate::world::component_setters::write(vm, made, "bNeedsReattach", Value::Bool(true), UNIT)?;
    }
    if let Some(v) = mw.only_owner_see {
        crate::world::component_setters::apply_flag(vm, made, "bOnlyOwnerSee", v, UNIT)?;
    }
    if let Some(v) = mw.hidden_game {
        crate::world::component_setters::apply_flag(vm, made, "HiddenGame", v, UNIT)?;
    }
    if mw.translucency_sort_255 {
        let kind = crate::world::component_setters::declared(vm, made, "TranslucencySortPriority", UNIT)?;
        let val = match kind {
            PropKind::Byte { .. } => Value::Byte(255),
            PropKind::Int => Value::Int(255),
            other => return Err(script(format!("TranslucencySortPriority is {other:?}"))),
        };
        crate::world::component_setters::write(vm, made, "TranslucencySortPriority", val, UNIT)?;
    }
    Ok(())
}

/// Detaches an unattached component from `owner.Components` (and any skeletal `Attachments`), clearing `Owner`.
fn detach_unattached_component(vm: &mut Vm, owner: ObjRef, comp: ObjRef) -> Result<(), VmError> {
    let o_class = vm.space.heap.get(owner)?.class;
    if let Some(p) = vm.space.prop(o_class, "Components") {
        let decl = vm.space.classes.decl(p).ok_or_else(|| script("Components has no declaration".into()))?;
        if decl.array_dim != 1 {
            return Err(script(format!("Components has array_dim {}, expected scalar (1)", decl.array_dim)));
        }
        let list = vm.space.read(owner, PropAddr::scalar(p))?.clone();
        if let Some(items) = list.elements() {
            // Validate scalar `Attachments` declarations across sibling skeletal components BEFORE mutating `Components`.
            let owners_comps: Vec<ObjRef> = items.iter().filter_map(object_of).collect();
            for &other in &owners_comps {
                if other == comp {
                    continue;
                }
                let oc = vm.space.heap.get(other)?.class;
                if is_a(vm, oc, SKELETAL)
                    && let Some(ap) = vm.space.prop(oc, "Attachments")
                {
                    let adecl = vm.space.classes.decl(ap).ok_or_else(|| script("Attachments has no declaration".into()))?;
                    if adecl.array_dim != 1 {
                        return Err(script(format!("Attachments has array_dim {}, expected scalar (1)", adecl.array_dim)));
                    }
                }
            }
            let kept: Vec<Value> = items.iter().filter(|v| object_of(v) != Some(comp)).cloned().collect();
            if kept.len() != items.len() {
                vm.space.write(owner, PropAddr::scalar(p), Value::array(kept))?;
            }
            // Also unlink from any skeletal component's `Attachments` in `Owner.Components`.
            for other in owners_comps {
                if other == comp {
                    continue;
                }
                let oc = vm.space.heap.get(other)?.class;
                if is_a(vm, oc, SKELETAL)
                    && let Some(ap) = vm.space.prop(oc, "Attachments")
                {
                    let alist = vm.space.read(other, PropAddr::scalar(ap))?.clone();
                    if let Some(entries) = alist.elements() {
                        let mut kept_a = Vec::with_capacity(entries.len());
                        for e in entries {
                            let c = field(vm, e, "Component", "Attachment")?;
                            if optional_object(&c, "Attachment.Component")? != Some(comp) {
                                kept_a.push(e.clone());
                            }
                        }
                        if kept_a.len() != entries.len() {
                            vm.space.write(other, PropAddr::scalar(ap), Value::array(kept_a))?;
                        }
                    }
                }
            }
        }
    }
    let c_class = vm.space.heap.get(comp)?.class;
    if vm.space.prop(c_class, "Owner").is_some() {
        write_prop(vm, comp, "Owner", Value::Object(None))?;
    }
    if is_a(vm, c_class, SKELETAL) && vm.space.prop(c_class, "AttachedToSkelComponent").is_some() {
        write_prop(vm, comp, "AttachedToSkelComponent", Value::Object(None))?;
    }
    Ok(())
}

/// Preflights `detach_unattached_component` on `owner` and its surviving `Components` list (write-free).
fn preflight_detach_context(vm: &Vm, owner: ObjRef, existing_owner_comps: &[ObjRef]) -> Result<(), VmError> {
    let o_class = vm.space.heap.get(owner)?.class;
    if let Some(p) = vm.space.prop(o_class, "Components") {
        let decl = vm.space.classes.decl(p).ok_or_else(|| script("Components has no declaration".into()))?;
        if decl.array_dim != 1 {
            return Err(script(format!("Components has array_dim {}, expected scalar (1)", decl.array_dim)));
        }
    }
    for &other in existing_owner_comps {
        let oc = vm.space.heap.get(other)?.class;
        if is_a(vm, oc, SKELETAL) {
            require_resident(vm, other)?;
            if let Some(ap) = vm.space.prop(oc, "Attachments") {
                let adecl = vm.space.classes.decl(ap).ok_or_else(|| script("Attachments has no declaration".into()))?;
                if adecl.array_dim != 1 {
                    return Err(script(format!("Attachments has array_dim {}, expected scalar (1)", adecl.array_dim)));
                }
                let alist = vm.space.read(other, PropAddr::scalar(ap))?;
                if let Some(entries) = alist.elements() {
                    for e in entries {
                        let c = field(vm, e, "Component", "Attachment")?;
                        optional_object(&c, "Attachment.Component")?;
                    }
                }
            }
        }
    }
    Ok(())
}

/// Whether `owner`'s `WorldInfo.NetMode == NM_Client (3)`.
fn is_net_client(vm: &Vm, owner: ObjRef) -> Result<bool, VmError> {
    let Some(wi) = read_prop(vm, owner, "WorldInfo")?.and_then(|v| object_of(&v)) else {
        return Ok(false);
    };
    require_resident(vm, wi)?;
    Ok(read_prop(vm, wi, "NetMode")?.is_some_and(|v| byte(&v) == 3))
}

/// The preflight (module documentation): reads only, writes and loads nothing.
pub fn plan(vm: &Vm, i: &Inputs) -> Result<Option<Plan>, VmError> {
    let Some(owner) = i.owner else {
        return Ok(None);
    };
    require_resident(vm, owner)?;
    // 1. Shapes.
    let list = field(vm, &i.composition, "Attachments", "BodyComposition")?;
    let items = list.elements().ok_or_else(|| script("BodyComposition.Attachments is not an array".into()))?.to_vec();
    let old_data = field(vm, &i.set, "Data", "InstanceDataSet")?;
    let old_entries = old_data.elements().ok_or_else(|| script("InstanceDataSet.Data is not an array".into()))?.to_vec();
    let Some(entry_struct) = vm.space.classes.struct_by_path("Engine.IInstanceData.InstanceDataUnion") else {
        return Err(script("no Engine.IInstanceData.InstanceDataUnion struct".into()));
    };
    let removed_bits = int(&field(vm, &i.replicated, "RemovedBodyCompositionPartsBitField", "ReplicatedInstanceDataState")?);
    // Every field the writes use, probed before any write (review r1 of #542, item 5).
    let switch_bits = int(&field(vm, &i.replicated, "SwitchStateBitField", "ReplicatedInstanceDataState")?) as u32;
    let active_switch_values = int(&field(vm, &i.replicated, "ActiveSwitchValues", "ReplicatedInstanceDataState")?) as u32;
    let zero = safe_struct_zero(vm, entry_struct)?;
    for name in ["Name", "Type", "DeleteByOwner", "ComponentData", "Float", "Int", "BitsRequiredForMaxSwitchValue", "BodyCompositionIndex"] {
        field(vm, &zero, name, "InstanceDataUnion")?;
    }
    let need_apply = int(&field(vm, &i.replicated, "bNeedToApplyThisState", "ReplicatedInstanceDataState")?) != 0;
    let type_enum = vm
        .space
        .classes
        .struct_layout(entry_struct)
        .and_then(|l| vm.space.names.find("Type").and_then(|n| l.field(n)))
        .and_then(|(_, d)| match &d.kind {
            PropKind::Byte { enum_ } => *enum_,
            _ => None,
        });
    // 2. Rebuild teardown (`NATIVE_BODY_COMPOSITION_GAPS.md` §3.1).
    let rebuild = !old_entries.is_empty();
    let (teardown, torn_down_comps) = if rebuild {
        plan_rebuild(vm, &old_entries, type_enum)?
    } else {
        (Vec::new(), Vec::new())
    };
    if items.is_empty() && !rebuild {
        return Ok(None);
    }
    // 3. Authority & mode gating (§3.2-3.3).
    let authority = crate::actors::byte(&vm.space, owner, "Role")? == 3;
    let owner_class = vm.space.heap.get(owner)?.class;
    // Modes 1 and 2 on a `WillowPlayerPawn` add the unported menu foot-IK step (§3.3).
    if matches!(i.mode, 1 | 2) && is_a(vm, owner_class, WILLOW_PLAYER_PAWN) {
        return Err(NotYet::not_ported(MENU_MODES, RECORD_GAPS).into());
    }
    for name in [SET, REPLICATED, "Components"] {
        require_prop(vm, owner_class, name)?;
    }
    if authority {
        require_prop(vm, owner_class, "bNetDirty")?;
        require_prop(vm, owner_class, "bForceNetUpdate")?;
    }
    let body_class = read_prop(vm, owner, "BodyClass")?.and_then(|v| object_of(&v));
    let mesh_for_collision = || -> Result<bool, VmError> {
        let Some(b) = body_class else {
            return Ok(false);
        };
        require_resident(vm, b)?;
        Ok(read_prop(vm, b, "bUseMeshForCollision")?.is_some_and(|v| int(&v) != 0))
    };
    // The pawn fields an earlier attachment's PostInitBodyComposition assigned in this walk (review r1 of #542, item 4).
    let mut assigned_cylinder: Option<usize> = None;
    let mut assigned_mesh: Option<usize> = None;
    let n = items.len();
    let mut attachments = Vec::with_capacity(n);
    for item in &items {
        let data = field(vm, item, "Data", "BodyInstanceDataUnion")?;
        let kind = kind_of(vm, type_enum, byte(&field(vm, &data, "Type", "InstanceDataUnion")?));
        let base = int(&field(vm, item, "AttachmentBaseInstanceDataIndex", "BodyInstanceDataUnion")?);
        attachments.push(Attachment {
            data,
            kind,
            base: usize::try_from(base).ok().filter(|&b| b < n),
            parent_id: field(vm, item, "ParentAttachmentIdentifier", "BodyInstanceDataUnion")?,
            switch_id: int(&field(vm, item, "SwitchIdentifier", "BodyInstanceDataUnion")?),
        });
    }
    // Client-side apply of replicated switches (`NATIVE_BODY_COMPOSITION_GAPS.md` §3.2): unpack `SwitchStateBitField`
    // and `ActiveSwitchValues` into effective switch values before the walk.
    let mut switch_overrides: ow_core::DetMap<usize, i64> = ow_core::DetMap::new();
    let client_need_apply = if !authority && need_apply {
        let mut bit_off: u32 = 0;
        let mut k: u32 = 0;
        for (idx, a) in attachments.iter().enumerate() {
            if a.kind != Kind::Switch {
                continue;
            }
            if k >= 32 {
                break;
            }
            let pos = k;
            k += 1;
            if (switch_bits >> pos) & 1 == 0 {
                continue;
            }
            let declared = u32::from(byte(&field(vm, &a.data, "BitsRequiredForMaxSwitchValue", "InstanceDataUnion")?));
            let template_float = float(&field(vm, &a.data, "Float", "InstanceDataUnion")?);
            if !template_float.is_finite() {
                return Err(script(format!("InstanceDataUnion.Float is not finite ({template_float})")));
            }
            let width = if declared != 0 {
                declared
            } else {
                (template_float as i64).clamp(0, i64::from(u32::MAX)) as u32
            };
            let mask = if width >= 32 { u32::MAX } else { (1u32 << width).saturating_sub(1) };
            let mut val = if bit_off >= 32 { 0 } else { (active_switch_values >> bit_off) & mask };
            bit_off = bit_off.saturating_add(width);
            let max_sw = optional_field(vm, &a.data, "MaxSwitchValue", "InstanceDataUnion")?
                .map(|v| u32::from(byte(&v)))
                .unwrap_or(0);
            if max_sw != 0 && val > max_sw {
                val = 0;
            }
            let default_int = int(&field(vm, &a.data, "Int", "InstanceDataUnion")?);
            if i64::from(val) != default_int {
                if template_float >= 1e-8 && declared != 0 {
                    return Err(NotYet::not_ported(CLIENT_APPLY, RECORD_GAPS).into());
                }
                switch_overrides.insert(idx, i64::from(val));
            }
        }
        Some(!(switch_bits != 0 && !attachments.is_empty()))
    } else {
        None
    };

    // Existing owner components (excluding those torn down by `REBUILD`) for `ACTOR_SOCKETS` lookup.
    let existing_owner_comps: Vec<ObjRef> = read_prop(vm, owner, "Components")?
        .and_then(|v| v.elements().map(|e| e.iter().filter_map(object_of).collect::<Vec<_>>()))
        .unwrap_or_default()
        .into_iter()
        .filter(|c| !torn_down_comps.contains(c))
        .collect();
    if !teardown.is_empty() {
        preflight_detach_context(vm, owner, &existing_owner_comps)?;
    }
    // Tracks earlier made components in this build that are actor-attached (so `ACTOR_SOCKETS` sees them in order).
    let mut actor_attached_made: Vec<(usize, ObjRef, ClassId, ([f32; 3], [i32; 3]))> = Vec::new();

    // 4. The walk (section 3), each attachment once, in list order; a base's record is read as it stands.
    let mut made: Vec<Made> = Vec::with_capacity(n);
    for (idx, a) in attachments.iter().enumerate() {
        if idx < 32 && (removed_bits >> idx) & 1 == 1 {
            made.push(Made::No);
            continue;
        }
        let parent = match a.base {
            None => Parent::Owner,
            Some(b) => match made.get(b) {
                None | Some(Made::No | Made::Custom) => {
                    made.push(Made::No);
                    continue;
                }
                Some(Made::Switch { parent, value }) => {
                    if *value != a.switch_id {
                        made.push(Made::No);
                        continue;
                    }
                    *parent
                }
                Some(Made::Component { .. }) => Parent::Component(b),
            },
        };
        match a.kind {
            Kind::Plain | Kind::Actor | Kind::Unknown(_) => made.push(Made::No),
            Kind::Object => {
                let obj = optional_field(vm, &a.data, "Object", "InstanceDataUnion")?
                    .map(|v| optional_object(&v, "InstanceDataUnion.Object"))
                    .transpose()?
                    .flatten();
                let Some(obj) = obj else {
                    made.push(Made::No);
                    continue;
                };
                let skeletal_parent = match parent {
                    Parent::Component(b) => matches!(&made[b], Made::Component { class: pc, .. } if is_a(vm, *pc, SKELETAL)),
                    Parent::Owner => false,
                };
                let o_class = vm.space.heap.get(obj)?.class;
                if !skeletal_parent || !is_a(vm, o_class, SKEL_CONTROL_BASE) {
                    made.push(Made::No);
                    continue;
                }
                return Err(NotYet::layer_absent(OBJECT_TEMPLATES, ANIM_LAYER, RECORD_GAPS).into());
            }
            Kind::ActorTemplate | Kind::PickupTemplate => {
                let obj = optional_field(vm, &a.data, "Object", "InstanceDataUnion")?
                    .map(|v| optional_object(&v, "InstanceDataUnion.Object"))
                    .transpose()?
                    .flatten();
                let Some(obj) = obj else {
                    made.push(Made::No);
                    continue;
                };
                let rep = optional_field(vm, &a.data, "Replication", "InstanceDataUnion")?
                    .map(|v| byte(&v))
                    .unwrap_or(0);
                if rep == 0 && is_net_client(vm, owner)? {
                    made.push(Made::No);
                    continue;
                }
                if a.kind == Kind::ActorTemplate && !is_a(vm, vm.space.heap.get(obj)?.class, "Engine.Actor") {
                    made.push(Made::No);
                    continue;
                }
                return Err(NotYet::not_ported(OBJECT_TEMPLATES, RECORD_GAPS).into());
            }
            Kind::Switch => {
                let val = match switch_overrides.get(&idx) {
                    Some(&v) => v,
                    None => int(&field(vm, &a.data, "Int", "InstanceDataUnion")?),
                };
                made.push(Made::Switch { parent, value: val });
            }
            Kind::Custom => made.push(Made::Custom),
            Kind::Component => {
                let cd = field(vm, &a.data, "ComponentData", "InstanceDataUnion")?;
                let Some(template) = object_of(&field(vm, &cd, "Component", "ComponentData")?) else {
                    made.push(Made::No);
                    continue;
                };
                if vm.defs.is_failed(&vm.space, template) {
                    return Err(not_read(failed_template(&crate::world::pawn_meshes::handle_path(vm, template))));
                }
                let class = vm.space.heap.get(template)?.class;
                let collision = byte(&field(vm, &cd, "CollisionType", "ComponentData")?);
                if is_a(vm, class, PRIMITIVE) {
                    let (set, clear, owner_set) = collision_flags(collision);
                    for f in set.iter().chain(clear) {
                        require_prop(vm, class, f)?;
                    }
                    for f in owner_set {
                        require_prop(vm, owner_class, f)?;
                    }
                }
                if let Some(hr) = object_of(&field(vm, &cd, "HitRegionDefinition", "ComponentData")?) {
                    plan_hit_region(vm, hr)?;
                }
                require_prop(vm, class, "Owner")?;
                let socket = field(vm, &cd, "MeshSocketName", "ComponentData")?;
                let has_socket = !is_none_name(vm, &socket);
                let mut skeletal_parent = false;
                let attach = match parent {
                    Parent::Owner => {
                        if !has_socket {
                            AttachPlan::Actor { delta: None }
                        } else {
                            // §2.4 `ACTOR_SOCKETS`: search existing + earlier actor-attached `Engine.SocketComponent`s.
                            let Value::Name(want_sock) = socket else {
                                return Err(script("MeshSocketName is not a name".into()));
                            };
                            let mut found_socket: Option<([f32; 3], [i32; 3])> = None;
                            for &ec in &existing_owner_comps {
                                let ec_class = vm.space.heap.get(ec)?.class;
                                if is_a(vm, ec_class, SOCKET_COMPONENT) {
                                    require_resident(vm, ec)?;
                                    if read_prop(vm, ec, "SocketName")?.is_some_and(|v| matches!(v, Value::Name(n) if n == want_sock)) {
                                        found_socket = Some(local_offset_of(vm, ec)?);
                                        break;
                                    }
                                }
                            }
                            if found_socket.is_none() {
                                for &(_, mt, mc, mdelta) in &actor_attached_made {
                                    if is_a(vm, mc, SOCKET_COMPONENT) {
                                        require_resident(vm, mt)?;
                                        if read_prop(vm, mt, "SocketName")?.is_some_and(|v| matches!(v, Value::Name(n) if n == want_sock)) {
                                            found_socket = Some(add_offset(local_offset_of(vm, mt)?, mdelta));
                                            break;
                                        }
                                    }
                                }
                            }
                            if let Some(delta) = found_socket {
                                let delta = if is_a(vm, class, PRIMITIVE) { Some(delta) } else { None };
                                AttachPlan::Actor { delta }
                            } else if is_a(vm, owner_class, "Engine.Pawn")
                                || is_a(vm, owner_class, crate::world::pawn_meshes::WILLOW_PAWN)
                            {
                                // Miss: delegate to `GetWorldBodyAttachmentBase()` (`Pawn.Mesh`).
                                if let Some(m_idx) = assigned_mesh {
                                    let Some(Made::Component { template: pt, class: pc, .. }) = made.get(m_idx) else {
                                        return Err(script("assigned mesh index is not a built component".into()));
                                    };
                                    if is_a(vm, *pc, SKELETAL) {
                                        require_resident(vm, *pt)?;
                                        match socket_plan(
                                            vm,
                                            &Socket { target: SocketTarget::Made(m_idx), pt: *pt, pc: *pc, template, class, owner },
                                            &socket,
                                        )? {
                                            Some(sa) => AttachPlan::Socket(sa),
                                            None => AttachPlan::Actor { delta: None },
                                        }
                                    } else {
                                        AttachPlan::Actor { delta: None }
                                    }
                                } else if let Some(existing_mesh) =
                                    read_prop(vm, owner, "Mesh")?.and_then(|v| object_of(&v)).filter(|m| !torn_down_comps.contains(m))
                                {
                                    require_resident(vm, existing_mesh)?;
                                    let mc = vm.space.heap.get(existing_mesh)?.class;
                                    if is_a(vm, mc, SKELETAL) {
                                        match socket_plan(
                                            vm,
                                            &Socket { target: SocketTarget::Existing(existing_mesh), pt: existing_mesh, pc: mc, template, class, owner },
                                            &socket,
                                        )? {
                                            Some(sa) => AttachPlan::Socket(sa),
                                            None => AttachPlan::Actor { delta: None },
                                        }
                                    } else {
                                        AttachPlan::Actor { delta: None }
                                    }
                                } else {
                                    AttachPlan::Actor { delta: None }
                                }
                            } else {
                                AttachPlan::Actor { delta: None }
                            }
                        }
                    }
                    Parent::Component(b) => {
                        let Some(Made::Component { template: pt, class: pc, attach: parent_attach, .. }) =
                            made.get(b)
                        else {
                            return Err(script("component parent index is not a built component".into()));
                        };
                        if is_a(vm, *pc, SKELETAL) {
                            require_resident(vm, *pt)?;
                            skeletal_parent = true;
                            match socket_plan(
                                vm,
                                &Socket { target: SocketTarget::Made(b), pt: *pt, pc: *pc, template, class, owner },
                                &socket,
                            )? {
                                Some(sa) => AttachPlan::Socket(sa),
                                None => AttachPlan::Actor { delta: None },
                            }
                        } else {
                            // §2.5 `other_target`: non-skeletal parent delegates to `Owner(..., None)` with relative delta.
                            match parent_attach {
                                AttachPlan::Socket(sa) if !sa.skip_attach_writes => {
                                    return Err(NotYet::layer_absent(
                                        other_target(&class_path(vm, *pc)),
                                        BONE_TRANSFORM_LAYER,
                                        RECORD_GAPS,
                                    )
                                    .into());
                                }
                                AttachPlan::Actor { delta: pdelta } => {
                                    let base_off = if is_a(vm, *pc, PRIMITIVE) {
                                        require_resident(vm, *pt)?;
                                        local_offset_of(vm, *pt)?
                                    } else {
                                        ([0.0; 3], [0; 3])
                                    };
                                    let total = match pdelta {
                                        Some(d) => add_offset(base_off, *d),
                                        None => base_off,
                                    };
                                    let delta = if is_a(vm, class, PRIMITIVE) { Some(total) } else { None };
                                    AttachPlan::Actor { delta }
                                }
                                AttachPlan::Socket(_) => AttachPlan::Actor { delta: None },
                            }
                        }
                    }
                };
                if let AttachPlan::Actor { delta } = &attach {
                    if let Some((dloc, drot)) = delta {
                        require_resident(vm, template)?;
                        let cur = local_offset_of(vm, template)?;
                        let total = add_offset(cur, (*dloc, *drot));
                        if !dloc.iter().all(|f| f.is_finite())
                            || !cur.0.iter().all(|f| f.is_finite())
                            || !total.0.iter().all(|f| f.is_finite())
                        {
                            return Err(script("actor attach offset Translation is not finite".into()));
                        }
                    }
                    actor_attached_made.push((idx, template, class, delta.unwrap_or(([0.0; 3], [0; 3]))));
                }
                let skeletal = is_a(vm, class, SKELETAL);
                // The `Parent` link (section 8.1; hub ruling 3 lifted, lane IMPL-CUSTOMHEAD-PARENT-LINK).
                let link = match parent {
                    Parent::Component(b) if skeletal_parent && skeletal && name_is(vm, &a.parent_id, PARENT_ID) => {
                        let Some(Made::Component { template: pt, .. }) = made.get(b) else {
                            return Err(script("component parent index is not a built component".into()));
                        };
                        parent_link_declarations(vm, *pt, class)?;
                        require_resident(vm, template)?;
                        Some(parent_link_plan(vm, b, *pt, template, class)?)
                    }
                    _ => None,
                };
                // Menu visibility writes (§3.3) and mode-gated `PostInitBodyComposition`.
                let mut post = PostInit {
                    menu: plan_menu_writes(vm, owner, template, class, i.mode)?,
                    ..PostInit::default()
                };
                let check_old_release = |name: &str, earlier: Option<usize>| -> Result<Option<ReleaseOld>, VmError> {
                    if let Some(prev_idx) = earlier {
                        preflight_detach_context(vm, owner, &existing_owner_comps)?;
                        return Ok(Some(ReleaseOld::Earlier(prev_idx)));
                    }
                    let Some(old) = read_prop(vm, owner, name)?.and_then(|v| object_of(&v)) else {
                        return Ok(None);
                    };
                    if torn_down_comps.contains(&old) {
                        return Ok(None);
                    }
                    require_resident(vm, old)?;
                    if read_prop(vm, old, "bAttached")?.is_some_and(|v| matches!(v, Value::Bool(true))) {
                        return Err(NotYet::layer_absent(releasing_old(name), SCENE_LAYER, RECORD_GAPS).into());
                    }
                    preflight_detach_context(vm, owner, &existing_owner_comps)?;
                    Ok(Some(ReleaseOld::Existing(old)))
                };
                let game_or_preview = matches!(i.mode, 0 | 3);
                // Section 4.5.1: `Mesh` runs only in modes 0 and 3 (§3.3).
                if game_or_preview && name_is(vm, &a.parent_id, MESH_ID) {
                    post.release_mesh = check_old_release("Mesh", assigned_mesh)?;
                    let mfc = mesh_for_collision()?;
                    if skeletal {
                        let tree_owner = if matches!(attach, AttachPlan::Socket(_)) {
                            read_prop(vm, template, "Owner")?.and_then(|v| object_of(&v))
                        } else {
                            Some(owner)
                        };
                        let copy = crate::world::anim_tree_copy::attach_plan(vm, template, tree_owner)?;
                        // NATIVE_ANIM_NODE_LOOKUP.md sections 1 and 2 + NATIVE_WORLD_LEVEL_CONTROL_AND_SPAWN_GAPS.md
                        // section 4, over the planned copy (with CurrentStance.AimOffsetName fallback), loading nothing.
                        let settled = crate::world::anim_node_lookup::check_for_pawn(
                            vm,
                            Some(owner),
                            template,
                            body_class,
                            copy.as_ref(),
                        )?;
                        let rest = Rest { owner, owner_class, class, authority, mesh_for_collision: mfc };
                        post.mesh = Some(mesh_rest(vm, &rest, idx, settled, template)?);
                    } else {
                        // `MESH_NOT_SKELETAL` (§1): `Pawn.Mesh = None`, optional `CollisionComponent = None`,
                        // skip skeletal writes, still run `ReattachWeapons`.
                        require_kind(vm, owner_class, "Mesh", Want::AnyObject)?;
                        if mfc {
                            require_kind(vm, owner_class, "CollisionComponent", Want::AnyObject)?;
                        }
                        let reattach = plan_reattach(vm, owner, owner_class)?;
                        post.mesh_non_skeletal = Some(NonSkeletalMesh { collision: mfc, reattach });
                    }
                    assigned_mesh = Some(idx);
                }
                if game_or_preview && name_is(vm, &a.parent_id, CYLINDER_ID) {
                    require_prop(vm, owner_class, "CylinderComponent")?;
                    post.release_cylinder = check_old_release("CylinderComponent", assigned_cylinder)?;
                    assigned_cylinder = Some(idx);
                    let mfc = mesh_for_collision()?;
                    if !mfc {
                        require_prop(vm, owner_class, "CollisionComponent")?;
                    }
                    post.cylinder = Some(!mfc);
                }
                // Gear-likeness runs only in modes 0 and 3; `CustomHead` and `LightEnvironment` run in all modes;
                // `owner_no_see` runs only in mode 0 (§3.3).
                if game_or_preview {
                    crate::world::render_hooks::gear_likeness(vm, class)?;
                }
                if name_is(vm, &field(vm, &a.data, "Name", "InstanceDataUnion")?, CUSTOM_HEAD_NAME) {
                    require_prop(vm, owner_class, "HeadMesh")?;
                    post.head = true;
                }
                if i.mode == 0 {
                    post.owner_no_see = crate::world::render_hooks::owner_no_see(vm, owner, template, class)?;
                }
                post.light = crate::world::render_hooks::light_environment(vm, owner, template, class)?;
                made.push(Made::Component { template, class, collision, post, attach, link });
            }
        }
    }
    if made.iter().any(|m| matches!(m, Made::Component { .. })) {
        crate::actors::record_ready(vm)?;
    }
    Ok(Some(Plan { rebuild, teardown, attachments, made, authority, client_need_apply, entry_struct }))
}


/// The build (module documentation): the preflight, then the writes in the note's order, under the write tracker.
pub fn build(vm: &mut Vm, i: Inputs) -> Result<(), VmError> {
    build_then(vm, i, |_| Ok(()))
}

/// [`build`], with the caller's own write-free check run after the preflight succeeds and before the first write
/// (the pawn wrapper's root-motion check, review r1 of #542, item 7).
pub fn build_then(vm: &mut Vm, i: Inputs, check: impl FnOnce(&Vm) -> Result<(), VmError>) -> Result<(), VmError> {
    build_with_mesh_check(vm, i, |vm, _| check(vm))
}

/// [`build_then`], also reporting the `ClassId` of any new `Pawn.Mesh` component that the plan will instantiate and
/// assign during `writes` (so `pawn_meshes` can preflight `RootMotionMode` / `RootMotionRotationMode` on the newly
/// built mesh class when `Pawn.Mesh` starts as `None`, or on the existing `Pawn.Mesh` otherwise).
pub(crate) fn build_with_mesh_check(
    vm: &mut Vm,
    i: Inputs,
    check: impl FnOnce(&Vm, Option<ClassId>) -> Result<(), VmError>,
) -> Result<(), VmError> {
    let before = Counters::read(vm);
    let Some(plan) = plan(vm, &i)? else {
        return Ok(());
    };
    let planned_mesh_class = plan.made.iter().rev().find_map(|m| match m {
        Made::Component { class, post, .. } if post.mesh.is_some() => Some(*class),
        _ => None,
    });
    check(vm, planned_mesh_class)?;
    let owner = i.owner.ok_or_else(|| script("build_with_mesh_check: plan has no owner".into()))?;
    writes(vm, owner, i.set, i.replicated, &plan).map_err(|e| after_writes(vm, before, e))
}

/// A zero entry with `copied` fields taken from `data` (the note's entry contract).
fn entry_from(vm: &Vm, plan: &Plan, data: &Value, copied: &[&str]) -> Result<Value, VmError> {
    let mut e = safe_struct_zero(vm, plan.entry_struct)?;
    for name in copied {
        let v = field(vm, data, name, "InstanceDataUnion")?;
        set_field(vm, &mut e, name, v, "InstanceDataUnion")?;
    }
    Ok(e)
}

fn writes(vm: &mut Vm, owner: ObjRef, set: Value, replicated: Value, plan: &Plan) -> Result<(), VmError> {
    let mut set = set;
    // `REBUILD` (§3.1): tear down old entries in reverse order and empty `InstanceDataState.Data` before building.
    if plan.rebuild {
        for td in &plan.teardown {
            match td {
                Teardown::Component(comp) => detach_unattached_component(vm, owner, *comp)?,
            }
        }
        set_field(vm, &mut set, "Data", Value::array(Vec::new()), "InstanceDataSet")?;
        write_prop(vm, owner, SET, set.clone())?;
    }
    let mut made_objects: Vec<Option<ObjRef>> = Vec::with_capacity(plan.made.len());
    // Each attached component, with the parent a socket attach used (its `Owner` is taken before the publish).
    let mut recorded: Vec<(ObjRef, Option<ObjRef>)> = Vec::new();
    for (a, m) in plan.attachments.iter().zip(&plan.made) {
        made_objects.push(None);
        match m {
            Made::No => {}
            Made::Switch { value, .. } => {
                let mut e = a.data.clone();
                set_field(vm, &mut e, "Float", Value::Float(0.0), "InstanceDataUnion")?;
                set_field(vm, &mut e, "Int", Value::Int(*value as i32), "InstanceDataUnion")?;
                append(vm, owner, &mut set, e)?;
            }
            Made::Custom => {
                let e = entry_from(vm, plan, &a.data, &["Name", "Type", "BodyCompositionIndex"])?;
                append(vm, owner, &mut set, e)?;
            }
            Made::Component { template, class, collision, post, attach, link } => {
                let made = make_component(vm, owner, *template)?;
                if let Some(last) = made_objects.last_mut() {
                    *last = Some(made);
                }
                let mut e = entry_from(vm, plan, &a.data, &["Name", "Type", "DeleteByOwner", "ComponentData", "BodyCompositionIndex"])?;
                let mut cd = field(vm, &e, "ComponentData", "InstanceDataUnion")?;
                set_field(vm, &mut cd, "Component", Value::Object(Some(made)), "ComponentData")?;
                set_field(vm, &mut e, "ComponentData", cd, "InstanceDataUnion")?;
                append(vm, owner, &mut set, e)?;
                if is_a(vm, *class, PRIMITIVE) {
                    let (on, off, owner_on) = collision_flags(*collision);
                    for f in on {
                        write_prop(vm, made, f, Value::Bool(true))?;
                    }
                    for f in off {
                        write_prop(vm, made, f, Value::Bool(false))?;
                    }
                    for f in owner_on {
                        write_prop(vm, owner, f, Value::Bool(true))?;
                    }
                }
                match attach {
                    AttachPlan::Socket(sa) => {
                        let parent = match sa.target {
                            SocketTarget::Made(idx) => made_objects
                                .get(idx)
                                .copied()
                                .flatten()
                                .ok_or_else(|| script("a socket attach's parent was not made".into()))?,
                            SocketTarget::Existing(p) => p,
                        };
                        write_socket_attach(vm, parent, made, sa)?;
                        if !sa.skip_attach_writes {
                            recorded.push((made, Some(parent)));
                        }
                    }
                    AttachPlan::Actor { delta } => {
                        if let Some((dloc, drot)) = delta {
                            let cur = local_offset_of(vm, made)?;
                            let total = add_offset(cur, (*dloc, *drot));
                            if let Some(mut v) = read_prop(vm, made, "Translation")? {
                                for (val, axis) in total.0.into_iter().zip(["X", "Y", "Z"]) {
                                    let _ = set_field(vm, &mut v, axis, Value::Float(val), "Translation");
                                }
                                write_prop(vm, made, "Translation", v)?;
                            }
                            if let Some(mut v) = read_prop(vm, made, "Rotation")? {
                                for (val, axis) in total.1.into_iter().zip(["Pitch", "Yaw", "Roll"]) {
                                    let _ = set_field(vm, &mut v, axis, Value::Int(val), "Rotation");
                                }
                                write_prop(vm, made, "Rotation", v)?;
                            }
                        }
                        attach_to_actor(vm, owner, made)?;
                        recorded.push((made, None));
                    }
                }
                // Menu visibility toggles (§3.3).
                apply_menu_writes(vm, made, &post.menu)?;
                // The `Parent` link (section 8.1): after the attach, before the pawn's PostInitBodyComposition writes.
                if let Some(link) = link {
                    let parent = made_objects
                        .get(link.parent)
                        .copied()
                        .flatten()
                        .ok_or_else(|| script("the Parent link's parent was not made".into()))?;
                    write_prop(vm, made, "ParentAnimComponent", Value::Object(Some(parent)))?;
                    write_prop(vm, made, "ParentBoneMap", Value::array(link.map.iter().map(|&k| Value::Int(k)).collect()))?;
                }
                if let Some(rel) = post.release_mesh {
                    let old_comp = match rel {
                        ReleaseOld::Existing(o) => Some(o),
                        ReleaseOld::Earlier(i) => made_objects.get(i).copied().flatten(),
                    };
                    if let Some(oc) = old_comp {
                        detach_unattached_component(vm, owner, oc)?;
                        recorded.retain(|(c, _)| *c != oc);
                    }
                }
                if let Some(m) = &post.mesh {
                    write_mesh_rest(vm, owner, made, m, plan.authority)?;
                }
                if let Some(nsm) = &post.mesh_non_skeletal {
                    write_prop(vm, owner, "Mesh", Value::Object(None))?;
                    if nsm.collision {
                        write_prop(vm, owner, "CollisionComponent", Value::Object(None))?;
                    }
                    apply_reattach(vm, owner, &nsm.reattach)?;
                }
                if let Some(rel) = post.release_cylinder {
                    let old_comp = match rel {
                        ReleaseOld::Existing(o) => Some(o),
                        ReleaseOld::Earlier(i) => made_objects.get(i).copied().flatten(),
                    };
                    if let Some(oc) = old_comp {
                        detach_unattached_component(vm, owner, oc)?;
                        recorded.retain(|(c, _)| *c != oc);
                    }
                }
                if let Some(collision_too) = post.cylinder {
                    let as_cylinder = is_a(vm, *class, CYLINDER).then_some(made);
                    write_prop(vm, owner, "CylinderComponent", Value::Object(as_cylinder))?;
                    if collision_too {
                        write_prop(vm, owner, "CollisionComponent", Value::Object(as_cylinder))?;
                    }
                }
                if post.head {
                    let as_skeletal = is_a(vm, *class, SKELETAL).then_some(made);
                    write_prop(vm, owner, "HeadMesh", Value::Object(as_skeletal))?;
                }
                if post.owner_no_see {
                    crate::world::component_setters::apply_flag(vm, made, "bOwnerNoSee", true, crate::world::render_hooks::OWNER_NO_SEE)?;
                }
                if let Some(light) = &post.light {
                    crate::world::component_setters::apply_light_environment(vm, made, light)?;
                }
            }
        }
    }
    if plan.authority {
        let (bits, values) = pack_switches(vm, plan, &set)?;
        let mut rep = replicated;
        set_field(vm, &mut rep, "SwitchStateBitField", Value::Int(bits as i32), "ReplicatedInstanceDataState")?;
        set_field(vm, &mut rep, "ActiveSwitchValues", Value::Int(values as i32), "ReplicatedInstanceDataState")?;
        write_prop(vm, owner, REPLICATED, rep)?;
        write_prop(vm, owner, "bNetDirty", Value::Bool(true))?;
        write_prop(vm, owner, "bForceNetUpdate", Value::Bool(true))?;
    } else if let Some(need_apply) = plan.client_need_apply {
        let mut rep = replicated;
        set_field(vm, &mut rep, "bNeedToApplyThisState", Value::Bool(need_apply), "ReplicatedInstanceDataState")?;
        write_prop(vm, owner, REPLICATED, rep)?;
    }
    // The attach record (the hub's rulings, lanes BODYCOMP-ATTACH-PUBLISHES and SOCKETS-PUBLISH-AND-PHYSX-LEVEL): each
    // attached component, an actor attach's or a socket attach's, is published under the owner (the pawn, the actor
    // that owns the composition) once every write succeeded, as the spawn's component update publishes its copies.
    // In the game these components are attached and belong to the pawn. A world with no scene layer publishes nothing.
    // UNVERIFIED.
    //
    // A socket-attached component first takes its parent's `Owner`: NATIVE_BODYCOMP_SOCKET_BONE_TABLES.md section
    // 2.1, step 6, attaches it "with the parent's Owner", which sets its `Owner` field. The rest of that step (the
    // bone-transform layer: the world placement and the scene) is not read and not done; this one field is the
    // port's stand-in, so the record's owner test can hold (lane SOCKETS-PUBLISH-AND-PHYSX-LEVEL). UNVERIFIED.
    for (component, socket_parent) in recorded {
        if let Some(parent) = socket_parent {
            let parent_owner = read_prop(vm, parent, "Owner")?.and_then(|v| object_of(&v));
            write_prop(vm, component, "Owner", Value::Object(parent_owner))?;
        }
        crate::actors::publish_attach(vm, component, owner)?;
    }
    Ok(())
}

/// The switch packing (section 5) over the entries built: `(SwitchStateBitField, ActiveSwitchValues)`.
fn pack_switches(vm: &Vm, plan: &Plan, set: &Value) -> Result<(u32, u32), VmError> {
    let data = field(vm, set, "Data", "InstanceDataSet")?;
    let entries = data.elements().ok_or_else(|| script("InstanceDataSet.Data is not an array".into()))?;
    let mut bits: u32 = 0;
    let mut values: u32 = 0;
    let mut offset: i64 = 0;
    let mut k: u32 = 0;
    for (idx, a) in plan.attachments.iter().enumerate() {
        if a.kind != Kind::Switch {
            continue;
        }
        if k >= 32 {
            break;
        }
        let position = k;
        k += 1;
        let mut entry = None;
        for e in entries {
            if plan.kind_of_entry(vm, e)? == Kind::Switch
                && int(&field(vm, e, "BodyCompositionIndex", "InstanceDataUnion")?) - 1 == idx as i64
            {
                entry = Some(e);
                break;
            }
        }
        let Some(e) = entry else {
            continue;
        };
        bits |= 1 << position;
        let declared = i64::from(byte(&field(vm, e, "BitsRequiredForMaxSwitchValue", "InstanceDataUnion")?));
        let width = if declared != 0 { declared } else { float(&field(vm, e, "Float", "InstanceDataUnion")?) as i64 };
        if offset + width <= 32 {
            let value = int(&field(vm, e, "Int", "InstanceDataUnion")?) as u32;
            values |= value.wrapping_shl(offset.rem_euclid(32) as u32);
            offset += width;
        }
    }
    Ok((bits, values))
}

impl Plan {
    fn kind_of_entry(&self, vm: &Vm, e: &Value) -> Result<Kind, VmError> {
        let type_enum = vm
            .space
            .classes
            .struct_layout(self.entry_struct)
            .and_then(|l| vm.space.names.find("Type").and_then(|n| l.field(n)))
            .and_then(|(_, d)| match &d.kind {
                PropKind::Byte { enum_ } => *enum_,
                _ => None,
            });
        Ok(kind_of(vm, type_enum, byte(&field(vm, e, "Type", "InstanceDataUnion")?)))
    }
}

fn write_prop(vm: &mut Vm, o: ObjRef, name: &str, v: Value) -> Result<(), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| script(format!("{} has no {name}", class_path(vm, class))))?;
    vm.space.write(o, PropAddr::scalar(p), v)?;
    Ok(())
}

fn append(vm: &mut Vm, owner: ObjRef, set: &mut Value, entry: Value) -> Result<(), VmError> {
    let mut data = field(vm, set, "Data", "InstanceDataSet")?;
    let items = data.array_mut().ok_or_else(|| script("InstanceDataSet.Data is not an array".into()))?;
    items.push(entry);
    set_field(vm, set, "Data", data, "InstanceDataSet")?;
    write_prop(vm, owner, SET, set.clone())
}

/// A new component from `template`, its outer the owner, its properties the template's (the template is loaded
/// first when it is a store handle not yet loaded: a write the tracker counts). Ruling 1: it is valid.
fn make_component(vm: &mut Vm, owner: ObjRef, template: ObjRef) -> Result<ObjRef, VmError> {
    if vm.defs.is_unloaded(&vm.space, template) {
        let r = vm.defs.ensure_loaded(&mut vm.space, template);
        vm.log.extend(vm.defs.take_log());
        r.map_err(VmError::from)?;
    }
    let (class, name, slots) = {
        let t = vm.space.heap.get(template)?;
        (t.class, t.name, t.slots.clone())
    };
    let name = vm.space.names.text(name).to_string();
    let made = vm.space.alloc(class, &name, Some(owner), Origin::Runtime)?;
    vm.space.heap.get_mut(made)?.slots = slots;
    vm.space.heap.note_write();
    vm.defs.inherit_skipped_taints(&vm.space, made, template);
    Ok(made)
}

/// The actor attach with no socket name (section 4.1, step 6): the offsets are zero, so `Translation` and `Rotation`
/// stay as they are; the component's `Owner` is the actor (by fit), and it joins the actor's `Components` unless it is
/// there already (by fit). The global "attaching later" state is never set in the port (section 7, item 5). The
/// attach record is published by [`writes`], after every write (lane BODYCOMP-ATTACH-PUBLISHES).
fn attach_to_actor(vm: &mut Vm, owner: ObjRef, component: ObjRef) -> Result<(), VmError> {
    write_prop(vm, component, "Owner", Value::Object(Some(owner)))?;
    let class = vm.space.heap.get(owner)?.class;
    let p = vm.space.prop(class, "Components").ok_or_else(|| script(format!("{} has no Components", class_path(vm, class))))?;
    let mut list = vm.space.read(owner, PropAddr::scalar(p))?.clone();
    let Some(items) = list.array_mut() else {
        return Err(script(format!("{}.Components is not an array", class_path(vm, class))));
    };
    if items.iter().any(|v| object_of(v) == Some(component)) {
        return Ok(());
    }
    items.push(Value::Object(Some(component)));
    vm.space.write(owner, PropAddr::scalar(p), list)?;
    Ok(())
}

/// The script native, for callers outside the pawn wrapper (nested or local destinations): outside the note's
/// contract, `NotYet { NotPorted }`.
fn native(_c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    Err(NotYet::not_ported(SCRIPT_CALL, RECORD).into())
}

/// Binds the script native (Off only; the caller checks the mode). A key bound first keeps its binding.
pub(crate) fn register(vm: &mut Vm) -> Result<(), VmError> {
    let Ok(id) = vm.find_function(FUNCTION) else {
        return Ok(());
    };
    let Some(key) = vm.function(id).and_then(|d| d.native_key.clone()) else {
        return Ok(());
    };
    if !vm.has_native(&key) {
        vm.register_native(&key, Rc::new(native))?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "body_composition_tests.rs"]
mod tests;
