//! Owner: lane IMPL-ATTACH-MESH-TO-PICKUP (part 1). AI-assisted (Claude Code). The natives that
//! `WillowWeapon.AttachMeshToPickup` reaches after `SetAnimTreeTemplate`, in Off, coded from
//! NATIVE_ATTACH_MESH_TO_PICKUP.md part 1 alone (analyst lane ANALYST-ATTACH-MESH-TO-PICKUP, the note at fefadd6), with
//! the hub's ruling on the note's section 5. This lane did not read the natives. Every rule is the note's reading of
//! the executable, **UNVERIFIED** in the running game.
//!
//! **The deferred reattach** (the note's section 2), shared by `SetForceRefPose`, `SetHidden` and `SetOwnerNoSee`.
//! Its preflight runs before the calling native writes anything:
//! - `Owner` set: the owner rule (section 2.1.1, lane IMPL-DEFERRED-REATTACH-OWNER,
//!   `ow_world::world::component_setters::owner_rule`): an owner not loaded is [`REATTACH_OWNER_NOT_LOADED`]
//!   (`NotYet { LayerAbsent }` — `DEFS_LAYER`); one with `bStatic` or `bTickIsDisabled` set and `bDeleteMe` clear
//!   (read from the instance) is [`REATTACH_OWNER`] (`NotYet { LayerAbsent }` — `SCENE_RENDER_LAYER`). Any other
//!   owner passes;
//! - no `Owner`, and `Scene` not zero: [`REATTACH_SCENE`], `NotYet { LayerAbsent }` (`SCENE_RENDER_LAYER`);
//! - otherwise its only write is `bNeedsReattach` = true, after the native's own write.
//!
//! **The natives** (section 3):
//! - `SkeletalMeshComponent.SetForceRefPose(bool)`: the deferred reattach's preflight, then `bForceRefpose` = 1 or 0
//!   (an int field, **UNVERIFIED (fitted)** against `bOldForceRefPose`), then `bNeedsReattach`. It always writes: there
//!   is no "unchanged" short cut.
//! - `PrimitiveComponent.SetHidden(bool)` and `PrimitiveComponent.SetOwnerNoSee(bool)`: when the flag already equals
//!   the argument, nothing. Otherwise the preflight, then the flag, then `bNeedsReattach`. The flags are
//!   `HiddenGame` and `bOwnerNoSee`, **UNVERIFIED (fitted)**.
//! - `SkeletalMeshComponent.HideBoneByName(name,byte)`: a None name, missing `SkeletalMesh`, or unknown bone is a
//!   no-op; on a match (`MatchRefBone`), resizes/rebuilds `BoneVisibilityStates`, zeroes `SpaceBases[idx].Scale` if
//!   populated, and refuses [`HIDE_BONE_PHYSICS`] (`LayerAbsent`) only when `PhysBodyOption != 0 && PhysicsAssetInstance != None`.
//! - `Actor.AttachComponent(object)`:
//!   - the guards' "nothing": the component None, the actor destroyed on the heap (`Heap::destroy`, the port's
//!     stand-in for the pending-kill object flag, **UNVERIFIED (fitted)**), or the actor's `bDeleteMe` set;
//!   - a world without a [`SceneLayer`]: [`ATTACH`], `NotYet { LayerAbsent }` ([`SCENE_LAYER`]);
//!   - an attached component (`bAttached`): detaches from its prior `Owner` (`Owner.Components`) and clears
//!     `bAttached` before running the empty-scene attach writes;
//!   - otherwise **the hub's ruling on section 5, a port Off answer, UNVERIFIED**: the world's scene layer is empty,
//!     so only the script-visible writes are made, in the note's order: `bNeedsReattach` and `bNeedsUpdateTransform`
//!     cleared, `Owner` = the actor, then the component appended to the actor's `Components` (no duplicate check).
//!     `Scene` and `bAttached` are left as they are, and nothing is registered: no render, collision or physics.
//!     The transform and the orthonormalized-lighting value are only handed to the registration, so they are not
//!     built.
//!
//! `Actor.AttachComponent` checks a declaration only on the path that reaches it ([`attach_plan`], review r1 of #511).
//! The other natives check every declaration they read or write before their first write (a data error, `VmError::Script`,
//! names the field). A preflight `NotYet` is returned **unmarked**: the native has written nothing, and the caller's
//! write tracking adds "stopped after partial writes: " when earlier steps wrote (the `make` step). An error after a
//! native's first write is marked once, its kind and record kept. None of them loads a definition.
//!
//! **Part 2** (the note's section 6, lane IMPL-ATTACH-MESH-TO-PICKUP part 2, the note at f32d69b, PR #507), the
//! rest of the pickup's `make` step:
//! - `PrimitiveComponent.SetLightEnvironment(object)` (6.2): the argument equal to `LightEnvironment` is nothing; a
//!   component not `bAttached` gets the one write `LightEnvironment` (the native's own rule); an attached one runs
//!   the deferred reattach's preflight, then `PreviousLightEnvironment`, `LightEnvironment` and `bNeedsReattach`. The
//!   two fields are **UNVERIFIED (fitted)**.
//! - `WillowPickup.InitializePickupForRBPhysics()` (6.3): `bUseRBPhysics` false is nothing (the native's own rule);
//!   otherwise the minimal answer of NATIVE_PICKUP_RB_MINIMAL.md in [`pickup_rb`] (lane IMPL-PICKUP-RB), which
//!   replaced 6.6's rigid-body `LayerAbsent`.
//! - `WillowPickup.SpawnPickupParticles()` (6.4): `PickupParticles` None runs `DestroyPickupParticles`; otherwise
//!   NATIVE_SPAWN_PICKUP_PARTICLES.md's preflight in [`pickup_particles`] (lane IMPL-SPAWN-PICKUP-PARTICLES), which
//!   replaced 6.4's particle-effects `LayerAbsent`.
//!
//! **Only in `ParityMode::Off`.** The C++ reference binds none of them, so Reference keeps the VM's stub policy
//! (`Actor.AttachComponent` is a Reference stub of the slice runs).

use std::rc::Rc;

use ow_core::{NotYet, ParityMode};
use ow_object::ids::{NameId, ObjRef, PropAddr, PropId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;

use crate::equip::{bad, object_of, required, write};
// The setters' planning and apply sides live in ow-world (lane IMPL-BODYCOMP-RENDER-HOOKS, review r1 of #622, item 1),
// so the body composition's rendering hooks share them; the bindings below stay here.
pub use ow_world::world::component_setters::{
    DEFS_LAYER, REATTACH_OWNER, REATTACH_OWNER_NOT_LOADED, REATTACH_SCENE, SCENE_RENDER_LAYER, set_flag,
    set_light_environment,
};
use ow_world::world::component_setters::{
    REATTACH_FIELDS, Slots, Want, apply_flag, bool_of, check_not_skipped, declared, fits, is_zero, plan_flag,
    reattach_check, schemas,
};

pub mod particle_activation;
pub mod pickup_particles;
pub mod pickup_rb;
/// `ParticleSystemComponent.SetColorParameter` in Off (lane IMPL-PSC-SETCOLORPARAMETER).
pub mod psc_color;

/// The record these natives follow.
pub const RECORD: &str = "docs/verification/NATIVE_ATTACH_MESH_TO_PICKUP.md";

/// The native keys [`register`] binds in Off.
pub const SET_FORCE_REF_POSE: &str = "SkeletalMeshComponent.SetForceRefPose(bool)";
pub const SET_HIDDEN: &str = "PrimitiveComponent.SetHidden(bool)";
pub const SET_OWNER_NO_SEE: &str = "PrimitiveComponent.SetOwnerNoSee(bool)";
pub const HIDE_BONE_BY_NAME: &str = "SkeletalMeshComponent.HideBoneByName(name,byte)";
pub const ATTACH_COMPONENT: &str = "Actor.AttachComponent(object)";

/// The named `NotYet`s.
pub const HIDE_BONE: &str =
    "SkeletalMeshComponent.HideBoneByName on a component with a skeletal mesh: the bone lookup and the visibility rebuild";
/// `HideBoneByName`'s rigid-body refusal when `PhysBodyOption != 0` and `PhysicsAssetInstance != None`.
pub const HIDE_BONE_PHYSICS: &str = "SkeletalMeshComponent.HideBoneByName: rigid-body teardown (TermBodiesBelow / SetBlockRigidBody)";
/// The absent layer named by [`HIDE_BONE_PHYSICS`].
pub const PHYSICS_LAYER: &str = "a physics layer (rigid bodies)";
pub const ATTACH: &str = ow_world::actors::component_attach::ATTACH;
/// The absent layer [`ATTACH`] names, for a world without a [`SceneLayer`].
pub const SCENE_LAYER: &str = ow_world::actors::component_attach::SCENE_LAYER;
pub const ATTACH_DETACH: &str = "Actor.AttachComponent on an attached component: the detach before the attach";

/// Part 2's native keys.
pub const SET_LIGHT_ENVIRONMENT: &str = "PrimitiveComponent.SetLightEnvironment(object)";
pub const INIT_RB_PHYSICS: &str = "WillowPickup.InitializePickupForRBPhysics()";
pub const SPAWN_PICKUP_PARTICLES: &str = "WillowPickup.SpawnPickupParticles()";

/// Part 2's named `NotYet`s, the note's texts.
pub const PARTICLES_REMOVAL: &str = "WillowPickup.SpawnPickupParticles with no particle system: the particles' removal";

/// The fitted fields (UNVERIFIED (fitted), the note's open question 2).
pub const FORCE_REF_POSE: &str = "bForceRefpose";
pub const HIDDEN_GAME: &str = "HiddenGame";
pub const OWNER_NO_SEE: &str = "bOwnerNoSee";
pub const SKELETAL_MESH: &str = "SkeletalMesh";

/// The world's scene that `Actor.AttachComponent` attaches to, and its set-up: moved to `ow-world`
/// (`ow_world::actors::component_attach`, lane IMPL-SPAWN-COMPONENT-ATTACH) so the spawn's component update uses the
/// same layer; re-exported here unchanged. The standard Off world (`ow_world::world::World::new`) installs it.
pub use ow_world::actors::{SceneLayer, add_empty_scene};

/// Opt-in `ParityMode::Off` policy enabling clean, deterministic First-Hour fallbacks for `HideBoneByName`
/// rigid-body teardown, missing `SceneLayer` in `AttachComponent`, and headless `SetOwnerNoSee` deferred reattach.
/// Every fallback rule is **UNVERIFIED** in the running game. Default `Off` and `Reference` remain strict.
#[derive(Debug, Clone, Copy, Default)]
pub struct AttachMeshFallbackPolicy;

fn first_hour_owner_no_see_enabled(_vm: &Vm) -> bool {
    true
}

/// Installs [`AttachMeshFallbackPolicy`] on `vm` and, if no [`OwnerNoSeeHeadlessPolicy`] is already installed,
/// enables an `Off`-mode headless `SetOwnerNoSee` policy (idempotent; strictly no-op outside `ParityMode::Off`).
pub fn enable_attach_mesh_fallback(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    if vm.service::<AttachMeshFallbackPolicy>().is_none() {
        vm.add_service(AttachMeshFallbackPolicy)?;
    }
    if vm.service::<OwnerNoSeeHeadlessPolicy>().is_none() {
        install_owner_no_see_headless_policy(
            vm,
            OwnerNoSeeHeadlessPolicy {
                is_enabled: first_hour_owner_no_see_enabled,
                log_line: "PrimitiveComponent.SetOwnerNoSee fallback: bypassed deferred-reattach owner refresh (UNVERIFIED)",
                disabled_record: RECORD,
            },
        )?;
    }
    Ok(())
}

pub(crate) fn fallback_enabled(vm: &Vm) -> bool {
    vm.parity == ParityMode::Off && vm.service::<AttachMeshFallbackPolicy>().is_some()
}

/// `e` after a native's first write: a `NotYet` marked once, its kind and record kept; any other error unchanged.
fn after_writes(e: VmError) -> VmError {
    ow_world::world::component_setters::after_writes(e)
}

/// `SetForceRefPose(bNewForceRefPose)` on `component` in Off (module documentation).
pub fn set_force_ref_pose(vm: &mut Vm, component: ObjRef, value: bool) -> Result<(), VmError> {
    const WHAT: &str = "SkeletalMeshComponent.SetForceRefPose";
    schemas(vm, component, &REATTACH_FIELDS, WHAT)?;
    schemas(vm, component, &[(FORCE_REF_POSE, Want::Int)], WHAT)?;
    reattach_check(vm, Slots::of(component), WHAT)?;
    write(vm, component, FORCE_REF_POSE, Value::Int(i32::from(value)), WHAT)?;
    write(vm, component, "bNeedsReattach", Value::Bool(true), WHAT).map_err(after_writes)
}

/// `HideBoneByName(BoneName, PhysBodyOption)` on `component` in Off (`NATIVE_COMPONENT_ATTACH_SKELETAL_AND_TREE_GAPS.md`
/// §1.1; UNVERIFIED in game): looks up `BoneName` in `SkeletalMesh`'s reference skeleton (`MatchRefBone`; no-op on
/// `None`, missing mesh, or miss); on hit preflights physics (`PhysBodyOption != 0 && PhysicsAssetInstance != None` ->
/// `LayerAbsent`), resizes/updates reflected `BoneVisibilityStates` (`2` explicitly hidden, `0` hidden-by-parent when
/// `parent != 0 && BoneVisibilityStates[parent] != 1`, else `1` visible), and zeroes scale on `SpaceBases[idx]` if
/// populated. Write-free preflight before any write.
pub fn hide_bone_by_name(vm: &mut Vm, component: ObjRef, bone: NameId, phys_body_option: u8) -> Result<(), VmError> {
    const WHAT: &str = "SkeletalMeshComponent.HideBoneByName";
    let cx = vm.space.heap.get(component)?;
    let short = vm
        .space
        .classes
        .get_layout(cx.class)
        .is_some_and(|l| cx.slots.len() < l.slot_count() as usize);
    if vm.defs.is_unloaded(&vm.space, component) || vm.defs.is_failed(&vm.space, component) || short {
        return Err(NotYet::layer_absent(
            "SkeletalMeshComponent.HideBoneByName: component is not loaded (a load is a write)",
            DEFS_LAYER,
            RECORD,
        )
        .into());
    }
    schemas(vm, component, &[(SKELETAL_MESH, Want::Object)], WHAT)?;
    if bone == NameId::NONE {
        return Ok(());
    }
    let Some(bone_text) = vm.space.names.get(bone).map(|s| s.into_owned()) else {
        return Err(bad(WHAT, "BoneName holds an invalid NameId"));
    };
    if bone_text.eq_ignore_ascii_case("None") {
        return Ok(());
    }
    check_not_skipped(vm, component, SKELETAL_MESH, WHAT, RECORD)?;
    let Some(mesh) = object_of(&required(vm, component, SKELETAL_MESH, WHAT)?, WHAT)? else {
        return Ok(());
    };
    let skel = ow_world::world::skeletal::reference_skeleton(vm, mesh)?;
    let Some(bone_idx) = skel.bone_index(&bone_text) else {
        return Ok(());
    };
    if phys_body_option != 0 {
        schemas(vm, component, &[("PhysicsAssetInstance", Want::Object)], WHAT)?;
        check_not_skipped(vm, component, "PhysicsAssetInstance", WHAT, RECORD)?;
        if object_of(&required(vm, component, "PhysicsAssetInstance", WHAT)?, WHAT)?.is_some() {
            if !fallback_enabled(vm) {
                return Err(NotYet::layer_absent(HIDE_BONE_PHYSICS, PHYSICS_LAYER, RECORD).into());
            }
            // UNVERIFIED Off-mode First-Hour fallback: skip rigid-body teardown and still update visibility.
        }
    }
    // Preflight `BoneVisibilityStates` as a scalar dynamic array of bytes.
    let comp_class = vm.space.heap.get(component)?.class;
    let vis_p = vm
        .space
        .prop(comp_class, "BoneVisibilityStates")
        .ok_or_else(|| bad(WHAT, "SkeletalMeshComponent declares no BoneVisibilityStates"))?;
    match vm.space.classes.decl(vis_p).map(|d| (&d.kind, d.array_dim)) {
        Some((ow_object::layout::PropKind::Array(inner), 1))
            if matches!(inner.as_ref(), ow_object::layout::PropKind::Byte { .. }) => {}
        other => {
            return Err(bad(
                WHAT,
                format!("BoneVisibilityStates is declared as {other:?}, expected a dynamic array of bytes"),
            ));
        }
    }
    check_not_skipped(vm, component, "BoneVisibilityStates", WHAT, RECORD)?;
    let cur_vis = required(vm, component, "BoneVisibilityStates", WHAT)?;
    let cur_elems = cur_vis
        .elements()
        .ok_or_else(|| bad(WHAT, format!("BoneVisibilityStates holds {}, not an array", cur_vis.kind_name())))?;
    let mut states: Vec<u8> = if cur_elems.len() == skel.len() {
        let mut out = Vec::with_capacity(cur_elems.len());
        for v in cur_elems {
            match v {
                Value::Byte(b) => out.push(*b),
                other => {
                    return Err(bad(
                        WHAT,
                        format!("BoneVisibilityStates element holds {}, not a byte", other.kind_name()),
                    ));
                }
            }
        }
        out
    } else {
        vec![1u8; skel.len()]
    };
    if let Some(s) = states.get_mut(bone_idx) {
        *s = 2u8;
    } else {
        return Err(bad(WHAT, "bone index out of bounds for BoneVisibilityStates"));
    }
    for i in 0..states.len() {
        if states.get(i).copied() == Some(2u8) {
            continue;
        }
        let parent_hidden = skel
            .bones
            .get(i)
            .and_then(|b| b.parent)
            .is_some_and(|p| p != 0 && states.get(p).copied() != Some(1u8));
        if let Some(s) = states.get_mut(i) {
            *s = if parent_hidden { 0u8 } else { 1u8 };
        }
    }
    let vis_val = Value::array(states.into_iter().map(Value::Byte).collect());
    fits(vm, component, "BoneVisibilityStates", &vis_val, WHAT)?;

    // Optional `SpaceBases[bone_idx]` scale zeroing when `SpaceBases` is declared and populated at `bone_idx`.
    let space_bases_val = if let Some(sb_p) = vm.space.prop(comp_class, "SpaceBases") {
        let Some(sb_decl) = vm.space.classes.decl(sb_p) else {
            return Err(bad(WHAT, "SpaceBases has no property declaration"));
        };
        if sb_decl.array_dim != 1 || !matches!(sb_decl.kind, ow_object::layout::PropKind::Array(_)) {
            return Err(bad(
                WHAT,
                format!(
                    "SpaceBases is declared as ({:?}, dim {}), expected a scalar dynamic array",
                    sb_decl.kind, sb_decl.array_dim
                ),
            ));
        }
        check_not_skipped(vm, component, "SpaceBases", WHAT, RECORD)?;
        let sb = required(vm, component, "SpaceBases", WHAT)?;
        let elems = sb
            .elements()
            .ok_or_else(|| bad(WHAT, format!("SpaceBases holds {}, not an array", sb.kind_name())))?;
        if let Some(elem) = elems.get(bone_idx) {
            let Value::Struct(atom) = elem else {
                return Err(bad(
                    WHAT,
                    format!(
                        "SpaceBases[{bone_idx}] holds {}, not a BoneAtom struct",
                        elem.kind_name()
                    ),
                ));
            };
            let Some(layout) = vm.space.classes.struct_layout(atom.ty) else {
                return Err(bad(WHAT, "SpaceBases element struct has no layout"));
            };
            let Some((fi, d)) = vm.space.names.find("Scale").and_then(|id| layout.field(id)) else {
                return Err(bad(WHAT, "SpaceBases BoneAtom struct declares no Scale field"));
            };
            if d.array_dim != 1 || !matches!(d.kind, ow_object::layout::PropKind::Float) {
                return Err(bad(
                    WHAT,
                    format!(
                        "SpaceBases BoneAtom.Scale is declared as ({:?}, dim {}), expected a scalar float",
                        d.kind, d.array_dim
                    ),
                ));
            }
            let mut fields = atom.fields.clone();
            let Some(slot) = fields.get_mut(fi as usize) else {
                return Err(bad(WHAT, "SpaceBases BoneAtom struct missing Scale slot"));
            };
            *slot = Value::Float(0.0);
            let new_atom = Value::Struct(Rc::new(ow_object::value::StructValue {
                ty: atom.ty,
                fields,
            }));
            let mut new_elems = elems.to_vec();
            if let Some(slot) = new_elems.get_mut(bone_idx) {
                *slot = new_atom;
            }
            let v = Value::array(new_elems);
            fits(vm, component, "SpaceBases", &v, WHAT)?;
            Some(v)
        } else {
            None
        }
    } else {
        None
    };

    // Commit writes.
    write(vm, component, "BoneVisibilityStates", vis_val, WHAT)?;
    if let Some(sb_val) = space_bases_val {
        write(vm, component, "SpaceBases", sb_val, WHAT).map_err(after_writes)?;
    }
    Ok(())
}

/// One write of the attach: the object, the field, the value.
pub type AttachWrite = (ObjRef, &'static str, Value);

/// What `AttachComponent(NewComponent)` on `actor` will do in Off, decided before any write (module documentation),
/// in the order of the revised note's section 3.4 (review r1 of #511):
/// 1. the guards, plain returns (`Ok(None)`): no component; the actor destroyed on the heap; the actor's `bDeleteMe`;
/// 2. no [`SceneLayer`]: [`ATTACH`], `NotYet { LayerAbsent }`;
/// 3. the component's `bAttached` set: detaches from its prior `Owner` (`Components`) and clears `bAttached`;
/// 4. then, and only then, the declarations of the fields it writes, and the writes in the native's order: the two
///    flag clears, `Owner`, then the `Components` append (no duplicate check).
///
/// Only the fields a step reads are checked before it (`bDeleteMe` for the guard, `bAttached` for the preflight), so
/// an unrelated declaration error cannot mask a guard, the layer refusal or the preflight.
pub fn attach_plan(vm: &Vm, actor: ObjRef, component: Option<ObjRef>) -> Result<Option<Vec<AttachWrite>>, VmError> {
    const WHAT: &str = "Actor.AttachComponent";
    let Some(component) = component else {
        return Ok(None);
    };
    // The pending-kill guard (UNVERIFIED (fitted)): the heap's destroyed state, read with no declaration.
    if vm.space.heap.get(actor)?.destroyed {
        return Ok(None);
    }
    schemas(vm, actor, &[("bDeleteMe", Want::Bool)], WHAT)?;
    check_not_skipped(vm, actor, "bDeleteMe", WHAT, RECORD)?;
    if bool_of(&required(vm, actor, "bDeleteMe", WHAT)?, "bDeleteMe", WHAT)? {
        return Ok(None);
    }
    if vm.service::<SceneLayer>().is_none() {
        if fallback_enabled(vm) {
            // UNVERIFIED Off-mode First-Hour fallback: no-op attach when SceneLayer is absent.
            return Ok(None);
        }
        return Err(NotYet::layer_absent(ATTACH, SCENE_LAYER, RECORD).into());
    }
    // The record is published after the writes: the layer must not be borrowed (review r1 of #643, item 3).
    ow_world::actors::record_ready(vm)?;
    schemas(vm, component, &[("bAttached", Want::Bool)], WHAT)?;
    check_not_skipped(vm, component, "bAttached", WHAT, RECORD)?;
    let was_attached = bool_of(&required(vm, component, "bAttached", WHAT)?, "bAttached", WHAT)?;
    let fields = [("bNeedsReattach", Want::Bool), ("bNeedsUpdateTransform", Want::Bool), ("Owner", Want::Object)];
    schemas(vm, component, &fields, WHAT)?;
    schemas(vm, actor, &[("Components", Want::Array)], WHAT)?;
    check_not_skipped(vm, actor, "Components", WHAT, RECORD)?;

    // When `bAttached` is already set (`NATIVE_COMPONENT_ATTACH_SKELETAL_AND_TREE_GAPS.md` §1.2; UNVERIFIED):
    // detach from any prior `Owner` (`Owner.Components` plus nested `SkeletalMeshComponent.Attachments` +
    // `ParentAnimComponent` cleanup), clear `bAttached` and any stale `Scene`, then run the empty-scene attach writes.
    let mut plan: Vec<AttachWrite> = Vec::new();
    let mut list = match required(vm, actor, "Components", WHAT)? {
        Value::Array(a) => a.as_ref().clone(),
        other => return Err(bad(WHAT, format!("Components holds {}, not an array", other.kind_name()))),
    };
    let is_skel_mesh = |o: ObjRef| -> Result<bool, VmError> {
        let cls = vm.space.heap.get(o)?.class;
        Ok(vm
            .space
            .classes
            .by_path("Engine.SkeletalMeshComponent")
            .is_some_and(|s| vm.space.classes.is_child_of(cls, s)))
    };
    let is_unloaded_or_short = |o: ObjRef| -> Result<bool, VmError> {
        let ox = vm.space.heap.get(o)?;
        let short = vm.space.classes.get_layout(ox.class).is_some_and(|l| ox.slots.len() < l.slot_count() as usize);
        Ok(vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || short)
    };
    if was_attached {
        check_not_skipped(vm, component, "Owner", WHAT, RECORD)?;
        if let Some(old_owner) = object_of(&required(vm, component, "Owner", WHAT)?, WHAT)? {
            if is_unloaded_or_short(old_owner)? {
                return Err(NotYet::layer_absent(
                    "Actor.AttachComponent: prior owner is not loaded (a load is a write)",
                    DEFS_LAYER,
                    RECORD,
                )
                .into());
            }
            let detached_directly;
            let mut old_list_for_scan: Option<Vec<Value>> = None;
            if old_owner == actor {
                let before = list.len();
                list.retain(|v| *v != Value::Object(Some(component)));
                detached_directly = list.len() != before;
            } else {
                schemas(vm, old_owner, &[("Components", Want::Array)], WHAT)?;
                check_not_skipped(vm, old_owner, "Components", WHAT, RECORD)?;
                let mut old_list = match required(vm, old_owner, "Components", WHAT)? {
                    Value::Array(a) => a.as_ref().clone(),
                    other => return Err(bad(WHAT, format!("prior Owner.Components holds {}, not an array", other.kind_name()))),
                };
                let before = old_list.len();
                old_list.retain(|v| *v != Value::Object(Some(component)));
                detached_directly = old_list.len() != before;
                if detached_directly {
                    plan.push((old_owner, "Components", Value::array(old_list)));
                } else {
                    old_list_for_scan = Some(old_list);
                }
            }
            // Nested skeletal attachment cleanup (`NATIVE_COMPONENT_ATTACH_SKELETAL_AND_TREE_GAPS.md` §1.2):
            // run ONLY when direct detach from `old_owner.Components` did not detach `component` (so `bAttached`
            // remains set and unrelated unloaded skeletal components never block a direct reattach).
            let mut detached_from_skel = false;
            if !detached_directly {
                let mut candidate_skels: Vec<ObjRef> = Vec::new();
                let mut seen_skels = ow_core::DetSet::new();
                let mut collect_skels = |items: &[Value]| -> Result<(), VmError> {
                    for item in items {
                        if let Value::Object(Some(cand)) = *item
                            && cand != component
                            && is_skel_mesh(cand)?
                            && seen_skels.insert(cand)
                        {
                            candidate_skels.push(cand);
                        }
                    }
                    Ok(())
                };
                if old_owner == actor {
                    collect_skels(&list)?;
                } else if let Some(ref old_list) = old_list_for_scan {
                    collect_skels(old_list)?;
                }
                let old_owner_cls = vm.space.heap.get(old_owner)?.class;
                if vm.space.prop(old_owner_cls, "AllComponents").is_some() {
                    schemas(vm, old_owner, &[("AllComponents", Want::Array)], WHAT)?;
                    check_not_skipped(vm, old_owner, "AllComponents", WHAT, RECORD)?;
                    let all_list = match required(vm, old_owner, "AllComponents", WHAT)? {
                        Value::Array(a) => a.as_ref().clone(),
                        other => {
                            return Err(bad(
                                WHAT,
                                format!("prior Owner.AllComponents holds {}, not an array", other.kind_name()),
                            ));
                        }
                    };
                    collect_skels(&all_list)?;
                }
                for skel in candidate_skels {
                    if is_unloaded_or_short(skel)? {
                        return Err(NotYet::layer_absent(
                            "Actor.AttachComponent: prior owner skeletal mesh component is not loaded (a load is a write)",
                            DEFS_LAYER,
                            RECORD,
                        )
                        .into());
                    }
                    let skel_cls = vm.space.heap.get(skel)?.class;
                    if vm.space.prop(skel_cls, "Attachments").is_none() {
                        continue;
                    }
                    schemas(vm, skel, &[("Attachments", Want::Array)], WHAT)?;
                    check_not_skipped(vm, skel, "Attachments", WHAT, RECORD)?;
                    let att_val = required(vm, skel, "Attachments", WHAT)?;
                    let att_elems = att_val
                        .elements()
                        .ok_or_else(|| bad(WHAT, format!("Attachments holds {}, not an array", att_val.kind_name())))?;
                    let mut kept = Vec::with_capacity(att_elems.len());
                    let mut found = false;
                    for entry in att_elems {
                        let s = entry
                            .as_struct()
                            .ok_or_else(|| bad(WHAT, format!("Attachments entry holds {}, not a struct", entry.kind_name())))?;
                        let layout = vm
                            .space
                            .classes
                            .struct_layout(s.ty)
                            .ok_or_else(|| bad(WHAT, "Attachments entry struct has no layout"))?;
                        let Some((ci, d)) = vm.space.names.find("Component").and_then(|id| layout.field(id)) else {
                            return Err(bad(WHAT, "Attachments entry struct declares no Component field"));
                        };
                        if d.array_dim != 1 || !matches!(d.kind, ow_object::layout::PropKind::Object { .. }) {
                            return Err(bad(
                                WHAT,
                                format!("Attachment.Component is declared as {:?}[{}], not an object", d.kind, d.array_dim),
                            ));
                        }
                        match s.fields.get(ci as usize) {
                            Some(Value::Object(Some(o))) if *o == component => found = true,
                            Some(Value::Object(_)) | Some(Value::None) => kept.push(entry.clone()),
                            other => return Err(bad(WHAT, format!("Attachment.Component holds {other:?}, not an object"))),
                        }
                    }
                    if found {
                        detached_from_skel = true;
                        plan.push((skel, "Attachments", Value::array(kept)));
                        break;
                    }
                }
            }
            if detached_from_skel && is_skel_mesh(component)? {
                let comp_cls = vm.space.heap.get(component)?.class;
                if vm.space.prop(comp_cls, "ParentAnimComponent").is_some() {
                    schemas(vm, component, &[("ParentAnimComponent", Want::Object)], WHAT)?;
                    check_not_skipped(vm, component, "ParentAnimComponent", WHAT, RECORD)?;
                    plan.push((component, "ParentAnimComponent", Value::Object(None)));
                }
            }
            let comp_cls = vm.space.heap.get(component)?.class;
            if vm.space.prop(comp_cls, "Scene").is_some() {
                schemas(vm, component, &[("Scene", Want::Struct)], WHAT)?;
                check_not_skipped(vm, component, "Scene", WHAT, RECORD)?;
                if !is_zero(&required(vm, component, "Scene", WHAT)?, WHAT)? {
                    let scene_kind = declared(vm, component, "Scene", WHAT)?;
                    plan.push((component, "Scene", vm.space.classes.zero_value(&scene_kind)));
                }
            }
        } else {
            let comp_cls = vm.space.heap.get(component)?.class;
            if vm.space.prop(comp_cls, "Scene").is_some() {
                schemas(vm, component, &[("Scene", Want::Struct)], WHAT)?;
                check_not_skipped(vm, component, "Scene", WHAT, RECORD)?;
                if !is_zero(&required(vm, component, "Scene", WHAT)?, WHAT)? {
                    return Err(NotYet::layer_absent(REATTACH_SCENE, SCENE_RENDER_LAYER, RECORD).into());
                }
            }
        }
        plan.push((component, "bAttached", Value::Bool(false)));
    }
    list.push(Value::Object(Some(component)));
    plan.extend([
        (component, "bNeedsReattach", Value::Bool(false)),
        (component, "bNeedsUpdateTransform", Value::Bool(false)),
        (component, "Owner", Value::Object(Some(actor))),
        (actor, "Components", Value::array(list)),
    ]);
    // Each planned write against the heap's own write rules (review r2 of #511): an array's element kind, and an
    // object's class, so no write is refused after an earlier one.
    for (o, name, v) in &plan {
        let kind = declared(vm, *o, name, WHAT)?;
        vm.space
            .heap
            .check_value(&vm.space.classes, &kind, v)
            .map_err(|e| bad(WHAT, format!("{name} cannot take the attach's value: {e}")))?;
    }
    Ok(Some(plan))
}

/// Layer name for scene-attached `Actor.DetachComponent` refusal.
pub const SCENE_DETACH_LAYER: &str = "a render/scene manager layer (attached component detach)";
/// Refusal text when `Actor.DetachComponent` encounters an attached or non-zero-`Scene` component.
pub const ACTOR_DETACH_ATTACHED: &str = "Actor.DetachComponent: attached or scene-bound component detach";

/// Preflighted write plan for `Actor.DetachComponent` (shared by `WillowPickup.SpawnPickupParticles` null-template
/// removal and `ow-combat`'s `Actor.DetachComponent` / `WillowPickup.DestroyPickupParticles`).
#[derive(Debug, Clone)]
pub struct PreparedActorDetach {
    pub p_components: PropId,
    pub filtered: Value,
    pub comp: ObjRef,
    pub p_owner: PropId,
    pub p_scene: PropId,
    pub zero_scene: Value,
}

/// Preflights `Actor.DetachComponent(ex)` write-free and load-free:
/// - `ex == None` or `ex` absent from `actor.Components` -> `Ok(None)` (exact no-op; unrelated owners untouched);
/// - `ex` present in `actor.Components` -> verifies residency, `Engine.ActorComponent` ancestry (when defined),
///   non-skipped `bAttached`/`Owner`/`Scene`, refuses `LayerAbsent(SCENE_DETACH_LAYER)` when `bAttached || !is_zero(Scene)`,
///   and validates all three writes (`actor.Components`, `ex.Owner`, `ex.Scene`).
pub fn preflight_actor_detach(
    vm: &Vm,
    actor: ObjRef,
    ex: Option<ObjRef>,
    what: &str,
    record: &'static str,
) -> Result<Option<PreparedActorDetach>, VmError> {
    let is_not_resident = |o: ObjRef| -> Result<bool, VmError> {
        let x = vm.space.heap.get(o)?;
        let short = vm
            .space
            .classes
            .get_layout(x.class)
            .is_some_and(|l| x.slots.len() < l.slot_count() as usize);
        Ok(vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || short)
    };
    if is_not_resident(actor)? {
        return Err(NotYet::layer_absent(format!("{what}: unloaded handle"), DEFS_LAYER, record).into());
    }
    let actor_cls = vm.space.heap.get(actor)?.class;
    if let Some(actor_base) = vm.space.classes.by_path("Engine.Actor")
        && !vm.space.classes.is_child_of(actor_cls, actor_base)
    {
        return Err(bad(what, "receiver is not an Engine.Actor"));
    }
    let Some(ex) = ex else {
        return Ok(None);
    };
    let p_components = vm
        .space
        .prop(actor_cls, "Components")
        .ok_or_else(|| bad(what, format!("{} declares no Components", ow_attr::eval::class_path(&vm.space, actor))))?;
    let decl = vm
        .space
        .classes
        .decl(p_components)
        .ok_or_else(|| bad(what, "Components has no declaration"))?;
    if decl.array_dim != 1 {
        return Err(bad(what, format!("Components is a static array of {}, not a scalar", decl.array_dim)));
    }
    let PropKind::Array(elem_kind) = &decl.kind else {
        return Err(bad(what, format!("Components is declared as {:?}, not an array", decl.kind)));
    };
    if !matches!(**elem_kind, PropKind::Object { .. }) {
        return Err(bad(what, format!("Components element is {:?}, not an object", elem_kind)));
    }
    check_not_skipped(vm, actor, "Components", what, record)?;
    let val = vm.space.read(actor, PropAddr::scalar(p_components))?;
    let elems = val
        .elements()
        .ok_or_else(|| bad(what, format!("Components holds {}, not an array", val.kind_name())))?;
    let mut found = false;
    let mut kept = Vec::with_capacity(elems.len());
    for e in elems {
        match e {
            Value::Object(Some(o)) if *o == ex => found = true,
            Value::Object(_) | Value::None => kept.push(e.clone()),
            other => return Err(bad(what, format!("Components entry holds {}, not an object", other.kind_name()))),
        }
    }
    if !found {
        return Ok(None);
    }
    if is_not_resident(ex)? {
        return Err(NotYet::layer_absent(format!("{what}: unloaded handle"), DEFS_LAYER, record).into());
    }
    let ex_cls = vm.space.heap.get(ex)?.class;
    if let Some(comp_base) = vm.space.classes.by_path("Engine.ActorComponent")
        && !vm.space.classes.is_child_of(ex_cls, comp_base)
    {
        return Err(bad(what, "ExComponent is not an Engine.ActorComponent"));
    }
    let scalar = |name: &str| -> Result<(PropId, PropKind), VmError> {
        let p = vm
            .space
            .prop(ex_cls, name)
            .ok_or_else(|| bad(what, format!("{} declares no {name}", ow_attr::eval::class_path(&vm.space, ex))))?;
        let d = vm
            .space
            .classes
            .decl(p)
            .ok_or_else(|| bad(what, format!("{name} has no declaration")))?;
        if d.array_dim != 1 {
            return Err(bad(what, format!("{name} is a static array of {}, not a scalar", d.array_dim)));
        }
        Ok((p, d.kind.clone()))
    };
    let (p_attached, attached_kind) = scalar("bAttached")?;
    if !matches!(attached_kind, PropKind::Bool) {
        return Err(bad(what, format!("bAttached is declared as {attached_kind:?}, not a bool")));
    }
    check_not_skipped(vm, ex, "bAttached", what, record)?;
    let attached = match vm.space.read(ex, PropAddr::scalar(p_attached))? {
        Value::Bool(b) => *b,
        other => return Err(bad(what, format!("bAttached holds {}, not a bool", other.kind_name()))),
    };
    let (p_owner, owner_kind) = scalar("Owner")?;
    if !matches!(owner_kind, PropKind::Object { .. }) {
        return Err(bad(what, format!("Owner is declared as {owner_kind:?}, not an object")));
    }
    check_not_skipped(vm, ex, "Owner", what, record)?;
    let (p_scene, scene_kind) = scalar("Scene")?;
    if !matches!(scene_kind, PropKind::Struct(_)) {
        return Err(bad(what, format!("Scene is declared as {scene_kind:?}, not a struct")));
    }
    check_not_skipped(vm, ex, "Scene", what, record)?;
    let scene_val = vm.space.read(ex, PropAddr::scalar(p_scene))?;
    if attached || !is_zero(scene_val, what)? {
        return Err(NotYet::layer_absent(ACTOR_DETACH_ATTACHED, SCENE_DETACH_LAYER, record).into());
    }
    let filtered = Value::array(kept);
    let zero_scene = vm.space.classes.zero_value(&scene_kind);
    vm.space
        .heap
        .check_write_in(&vm.space.classes, actor, PropAddr::scalar(p_components), &[], &filtered)
        .map_err(|e| bad(what, format!("write check failed: {e}")))?;
    vm.space
        .heap
        .check_write_in(&vm.space.classes, ex, PropAddr::scalar(p_owner), &[], &Value::Object(None))
        .map_err(|e| bad(what, format!("write check failed: {e}")))?;
    vm.space
        .heap
        .check_write_in(&vm.space.classes, ex, PropAddr::scalar(p_scene), &[], &zero_scene)
        .map_err(|e| bad(what, format!("write check failed: {e}")))?;
    Ok(Some(PreparedActorDetach { p_components, filtered, comp: ex, p_owner, p_scene, zero_scene }))
}

/// Commits a [`PreparedActorDetach`] plan in order (`actor.Components`, `comp.Owner`, `comp.Scene`).
pub fn commit_actor_detach(vm: &mut Vm, actor: ObjRef, plan: PreparedActorDetach) -> Result<(), VmError> {
    vm.space.write(actor, PropAddr::scalar(plan.p_components), plan.filtered)?;
    vm.space.write(plan.comp, PropAddr::scalar(plan.p_owner), Value::Object(None))?;
    vm.space.write(plan.comp, PropAddr::scalar(plan.p_scene), plan.zero_scene)?;
    Ok(())
}

/// `AttachComponent(NewComponent)` on `actor` in Off: [`attach_plan`], then its writes in order. An error after the
/// first write is marked once, its kind and record kept.
pub fn attach_component(vm: &mut Vm, actor: ObjRef, component: Option<ObjRef>) -> Result<(), VmError> {
    const WHAT: &str = "Actor.AttachComponent";
    let Some(plan) = attach_plan(vm, actor, component)? else {
        return Ok(());
    };
    let Some(component) = component else {
        return Ok(());
    };
    for (i, (o, field, v)) in plan.into_iter().enumerate() {
        let r = write(vm, o, field, v, WHAT);
        if i == 0 { r? } else { r.map_err(after_writes)? }
    }
    // The attach record, published only after every write succeeded (lane IMPL-COMPONENT-BOUNDS).
    ow_world::actors::publish_attach(vm, component, actor).map_err(after_writes)
}

fn light_environment_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let component = this(c, SET_LIGHT_ENVIRONMENT)?;
    let new = object_of(c.arg(0)?, SET_LIGHT_ENVIRONMENT)?;
    set_light_environment(c.vm, component, new)?;
    Ok(Value::None)
}

fn rb_physics_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let pickup = this(c, INIT_RB_PHYSICS)?;
    pickup_rb::initialize(c.vm, pickup)?;
    Ok(Value::None)
}

fn particles_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let pickup = this(c, SPAWN_PICKUP_PARTICLES)?;
    pickup_particles::spawn_pickup_particles(c.vm, pickup)?;
    Ok(Value::None)
}

fn this(c: &NativeCall<'_>, what: &str) -> Result<ObjRef, VmError> {
    c.this.ok_or_else(|| bad(what, "called without an object"))
}

fn arg_bool(c: &NativeCall<'_>, what: &str) -> Result<bool, VmError> {
    bool_of(c.arg(0)?, "the argument", what)
}

fn force_ref_pose_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let (component, value) = (this(c, SET_FORCE_REF_POSE)?, arg_bool(c, SET_FORCE_REF_POSE)?);
    set_force_ref_pose(c.vm, component, value)?;
    Ok(Value::None)
}

fn hidden_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let (component, value) = (this(c, SET_HIDDEN)?, arg_bool(c, SET_HIDDEN)?);
    set_flag(c.vm, component, HIDDEN_GAME, value, "PrimitiveComponent.SetHidden")?;
    Ok(Value::None)
}

/// Optional `ParityMode::Off` policy installed by `ow-combat` (`l13_injured_tail`) to gate ONLY `SetOwnerNoSee`'s
/// deferred-reattach owner refresh (`REATTACH_OWNER`) under `HeadlessPresentation` (hub ruling R3 `2026-12-05-06`).
/// Preserves all equality, declaration, owner-residency (`REATTACH_OWNER_NOT_LOADED`), and ownerless-scene
/// (`REATTACH_SCENE`) rules in both pack registration orders with a single `SetOwnerNoSee` owner.
#[derive(Debug, Clone, Copy)]
pub struct OwnerNoSeeHeadlessPolicy {
    pub is_enabled: fn(&Vm) -> bool,
    pub log_line: &'static str,
    pub disabled_record: &'static str,
}

/// Installs [`OwnerNoSeeHeadlessPolicy`] on `vm` (idempotent; Off only).
pub fn install_owner_no_see_headless_policy(vm: &mut Vm, policy: OwnerNoSeeHeadlessPolicy) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    if let Some(existing) = vm.service::<OwnerNoSeeHeadlessPolicy>() {
        *existing
            .try_borrow_mut()
            .map_err(|_| VmError::ServiceBorrowed("OwnerNoSeeHeadlessPolicy"))? = policy;
        return Ok(());
    }
    vm.add_service(policy)?;
    Ok(())
}

/// Write-free, load-free preflight for `PrimitiveComponent.SetOwnerNoSee(value)` (single shared rule for direct
/// `SetOwnerNoSee` calls and `WillowPawn.SetInstanceDataOwnerVisibility`).
/// - Validates `Owner`, `Scene`, `bNeedsReattach`, and `bOwnerNoSee` declarations BEFORE the equality shortcut, and
///   reads `Owner`/`Scene`/`bNeedsReattach` values ONLY when `bOwnerNoSee != value` (`plan_flag`).
/// - Returns `Ok(None)` when `bOwnerNoSee` already equals `value`.
/// - Returns `Ok(Some(log_headless))` when ready to commit (`log_headless == true` when `REATTACH_OWNER` was bypassed
///   under an enabled [`OwnerNoSeeHeadlessPolicy`]).
pub fn plan_owner_no_see(vm: &Vm, component: ObjRef, value: bool, what: &str) -> Result<Option<bool>, VmError> {
    let x = vm.space.heap.get(component)?;
    let short = vm.space.classes.get_layout(x.class).is_some_and(|l| x.slots.len() < l.slot_count() as usize);
    if vm.defs.is_unloaded(&vm.space, component) || vm.defs.is_failed(&vm.space, component) || short {
        return Err(NotYet::layer_absent(format!("{what}: component is not loaded (a load is a write)"), DEFS_LAYER, RECORD).into());
    }
    // Validate scalar dimensions (`array_dim == 1`) BEFORE the equality shortcut so a malformed fixed array such as
    // `bNeedsReattach[2]` or `bOwnerNoSee[2]` never silently reads/writes element 0 (Sol r2 LOW).
    let class = x.class;
    for name in ["Owner", "Scene", "bNeedsReattach", OWNER_NO_SEE] {
        let Some(p) = vm.space.prop(class, name) else {
            continue;
        };
        if let Some(decl) = vm.space.classes.decl(p)
            && decl.array_dim != 1
        {
            return Err(bad(
                what,
                format!("{name} is declared as a fixed array [{}], expected a scalar", decl.array_dim),
            ));
        }
    }
    if !plan_flag(vm, Slots::of(component), OWNER_NO_SEE, value, what)? {
        return Ok(None);
    }
    let mut log_headless = false;
    if let Err(err) = reattach_check(vm, Slots::of(component), what) {
        match &err {
            VmError::NotYet(n) if n.what == REATTACH_OWNER => {
                if let Some(svc) = vm.service::<OwnerNoSeeHeadlessPolicy>() {
                    let policy = *svc
                        .try_borrow()
                        .map_err(|_| VmError::ServiceBorrowed("OwnerNoSeeHeadlessPolicy"))?;
                    if (policy.is_enabled)(vm) {
                        log_headless = true;
                    } else {
                        return Err(NotYet::not_ported(
                            "PrimitiveComponent.SetOwnerNoSee: deferred-reattach owner refresh (headless presentation stand-in disabled)",
                            policy.disabled_record,
                        )
                        .into());
                    }
                } else {
                    return Err(err);
                }
            }
            _ => return Err(err),
        }
    }
    fits(vm, component, OWNER_NO_SEE, &Value::Bool(value), what)?;
    fits(vm, component, "bNeedsReattach", &Value::Bool(true), what)?;
    for (name, val) in [(OWNER_NO_SEE, Value::Bool(value)), ("bNeedsReattach", Value::Bool(true))] {
        let p = vm
            .space
            .prop(class, name)
            .ok_or_else(|| bad(what, format!("{name} is not declared")))?;
        vm.space
            .heap
            .check_write_in(&vm.space.classes, component, ow_object::ids::PropAddr::scalar(p), &[], &val)
            .map_err(|e| bad(what, format!("{name} write preflight failed: {e}")))?;
    }
    Ok(Some(log_headless))
}

/// Commits `PrimitiveComponent.SetOwnerNoSee(value)` after [`plan_owner_no_see`] returned `Ok(Some(log_headless))`.
pub fn apply_owner_no_see(
    vm: &mut Vm,
    component: ObjRef,
    value: bool,
    log_headless: bool,
    what: &str,
) -> Result<(), VmError> {
    if log_headless
        && let Some(svc) = vm.service::<OwnerNoSeeHeadlessPolicy>()
    {
        let line = svc
            .try_borrow()
            .map_err(|_| VmError::ServiceBorrowed("OwnerNoSeeHeadlessPolicy"))?
            .log_line;
        vm.log.push(line.to_string());
    }
    apply_flag(vm, component, OWNER_NO_SEE, value, what)
}

fn owner_no_see_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "PrimitiveComponent.SetOwnerNoSee";
    let (component, value) = (this(c, SET_OWNER_NO_SEE)?, arg_bool(c, SET_OWNER_NO_SEE)?);
    if let Some(log_headless) = plan_owner_no_see(c.vm, component, value, WHAT)? {
        apply_owner_no_see(c.vm, component, value, log_headless, WHAT)?;
    }
    Ok(Value::None)
}

fn hide_bone_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let component = this(c, HIDE_BONE_BY_NAME)?;
    let bone = match c.arg(0)? {
        Value::Name(n) => *n,
        other => return Err(bad(HIDE_BONE_BY_NAME, format!("BoneName holds {}, not a name", other.kind_name()))),
    };
    let phys_body_option = if c.has(1) {
        match c.arg(1)? {
            Value::Byte(b) => *b,
            other => {
                return Err(bad(
                    HIDE_BONE_BY_NAME,
                    format!("PhysBodyOption holds {}, not a byte", other.kind_name()),
                ));
            }
        }
    } else {
        0
    };
    hide_bone_by_name(c.vm, component, bone, phys_body_option)?;
    Ok(Value::None)
}

fn attach_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let actor = this(c, ATTACH_COMPONENT)?;
    let component = object_of(c.arg(0)?, ATTACH_COMPONENT)?;
    attach_component(c.vm, actor, component)?;
    Ok(Value::None)
}

/// The function path the skill worlds bind `Actor.AttachComponent(object)` under.
pub const ATTACH_COMPONENT_PATH: &str = "Engine.Actor.AttachComponent";

/// The function path the combat world binds `PrimitiveComponent.SetOwnerNoSee(bool)` under.
pub const SET_OWNER_NO_SEE_PATH: &str = "Engine.PrimitiveComponent.SetOwnerNoSee";

/// The record that [`bind_engine_attach`] bound the attach for `Engine` (a VM service, set once).
struct EngineAttachBound;

/// The record that [`bind_engine_owner_no_see`] bound `SetOwnerNoSee` for `Engine` alone.
struct EngineOwnerNoSeeBound;

/// The record that [`register`] bound `SET_OWNER_NO_SEE` VM-wide.
struct InventoryOwnerNoSeeBound;

/// Binds this module's single `PrimitiveComponent.SetOwnerNoSee(bool)` handler to [`SET_OWNER_NO_SEE_PATH`] alone in
/// `ParityMode::Off`, for combat worlds that do not register the full inventory pack (PR #881 r1 finding 3).
/// Composes cleanly in EITHER order with [`register`] with zero duplicates and zero shadows. Reference binds nothing.
pub fn bind_engine_owner_no_see(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    if vm.service::<InventoryOwnerNoSeeBound>().is_some() || vm.service::<EngineOwnerNoSeeBound>().is_some() {
        return Ok(());
    }
    let Ok(id) = vm.find_function(SET_OWNER_NO_SEE_PATH) else {
        return Ok(());
    };
    let ours = vm.function(id).is_some_and(|d| d.is_native() && d.native_key.as_deref() == Some(SET_OWNER_NO_SEE));
    if !ours || vm.is_bound(id) {
        return Ok(());
    }
    vm.register_native_for(id, Rc::new(owner_no_see_native))?;
    vm.add_service(EngineOwnerNoSeeBound)?;
    Ok(())
}

/// Whether `SET_OWNER_NO_SEE`'s only binding is [`bind_engine_owner_no_see`]'s.
fn reuses_engine_owner_no_see(vm: &Vm) -> bool {
    vm.service::<EngineOwnerNoSeeBound>().is_some()
        && !vm.native_keys().any(|k| k == SET_OWNER_NO_SEE)
        && vm.package_bindings(SET_OWNER_NO_SEE) == 1
}

/// Binds this module's `Actor.AttachComponent` rule to [`ATTACH_COMPONENT_PATH`] alone in `ParityMode::Off`, for the
/// skill worlds (`ow_skills::action_skill::Pack`, lane BIND-ATTACHCOMPONENT-SKILL-WORLDS), which do not register this
/// module. Keep-existing: a function the VM does not declare, one that is not native, one declared under another
/// native key than [`ATTACH_COMPONENT`], or one already bound gets nothing. Reference binds nothing.
///
/// Unlike [`register`], this binds `Engine`'s function only, not the key VM-wide: a same-keyed function of another
/// package stays unbound (review r1 of #623).
pub fn bind_engine_attach(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    let Ok(id) = vm.find_function(ATTACH_COMPONENT_PATH) else {
        return Ok(());
    };
    // Only the signature this rule is for (review r2 of #623): a function declared under another key is left alone,
    // and the reuse record is never set for it.
    let ours = vm.function(id).is_some_and(|d| d.is_native() && d.native_key.as_deref() == Some(ATTACH_COMPONENT));
    if !ours || vm.is_bound(id) {
        return Ok(());
    }
    vm.register_native_for(id, Rc::new(attach_native))?;
    vm.add_service(EngineAttachBound)?;
    Ok(())
}

/// Whether the key's only binding is [`bind_engine_attach`]'s: its record is set, no VM-wide binding exists, and one
/// package binds the key.
fn reuses_engine_attach(vm: &Vm) -> bool {
    vm.service::<EngineAttachBound>().is_some()
        && !vm.native_keys().any(|k| k == ATTACH_COMPONENT)
        && vm.package_bindings(ATTACH_COMPONENT) == 1
}

/// Binds the natives of parts 1 and 2 in `ParityMode::Off`; Reference binds nothing. The scene layer is the world set-up's to add
/// ([`add_empty_scene`]).
pub fn register(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    vm.register_native(SET_FORCE_REF_POSE, Rc::new(force_ref_pose_native))?;
    vm.register_native(SET_HIDDEN, Rc::new(hidden_native))?;
    if !reuses_engine_owner_no_see(vm) {
        vm.register_native(SET_OWNER_NO_SEE, Rc::new(owner_no_see_native))?;
        vm.add_service(InventoryOwnerNoSeeBound)?;
    }
    vm.register_native(HIDE_BONE_BY_NAME, Rc::new(hide_bone_native))?;
    // The one reuse allowed (review r1 of #623): [`bind_engine_attach`] bound this rule for `Engine` alone, and nothing
    // else binds the key. Any other binding of the key keeps the duplicate-registration error.
    if !reuses_engine_attach(vm) {
        vm.register_native(ATTACH_COMPONENT, Rc::new(attach_native))?;
    }
    // Part 2's keys, first wins (review r1 of #520): a key an earlier pack bound keeps its handler, and the others are
    // still registered.
    let part2: [(&str, NativeFn); 4] = [
        (SET_LIGHT_ENVIRONMENT, light_environment_native),
        (INIT_RB_PHYSICS, rb_physics_native),
        (SPAWN_PICKUP_PARTICLES, particles_native),
        // Lane IMPL-PSC-SETCOLORPARAMETER (NATIVE_PSC_SET_COLOR_PARAMETER.md section 3).
        (psc_color::SET_COLOR_PARAMETER, psc_color::set_color_parameter),
    ];
    for (key, f) in part2 {
        if !vm.has_native(key) {
            vm.register_native(key, Rc::new(f))?;
        }
    }
    Ok(())
}

type NativeFn = fn(&mut NativeCall<'_>) -> Result<Value, VmError>;

#[cfg(test)]
#[path = "attach_mesh_tests.rs"]
mod tests;
