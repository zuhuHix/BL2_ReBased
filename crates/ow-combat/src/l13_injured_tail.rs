//! Owner: lane IMPL-L13-INJURED-TAIL-NATIVES. Clean-room `ParityMode::Off` bindings for link 13 (`go_down`)
//! injured-state tail natives from `docs/verification/NATIVE_L13_INJURED_TAIL.md` (#879, decision `2026-12-05-06`,
//! approved Hub rulings R1, R2 [strict option], and R3) plus cross-crate wiring of already-documented natives
//! (`NATIVE_AI_MELEE.md`, `NATIVE_CONTROLLER_HELPERS.md`, `NATIVE_SKILLS.md`, `NATIVE_PARTICLE_ACTIVATION.md`,
//! `NATIVE_ATTACH_MESH_TO_PICKUP.md`). AI-assisted (Antigravity).
//!
//! **Every rule here is UNVERIFIED in the running game.** `ParityMode::Reference` binds nothing and stays unchanged.
//! Every native checks receiver and referenced-object residency without loading (`NotRead` when unloaded), checks
//! declared property and argument kinds (`VmError::Script` on mismatch), rejects non-finite floats (`VmError::Script`),
//! and dry-runs every heap write via `Heap::check_write_in` before committing any mutation. Multi-write commits mark
//! any unexpected error after the first write with `NotYet::after_partial_writes`.
//!
//! **Approved Hub Rulings (`2026-12-05-06`, extending `2026-12-04-05`, Off only):**
//! - **R1 (`WillowPlayerController.TickPostProcessChainModifiers`):** exact no-op when `WorldInfo == None` or
//!   `PostProcessChainRecords` is empty. When non-empty under [`HeadlessPresentation`], logs a harness input and
//!   returns `Ok(())`; when `HeadlessPresentation` is disabled, refuses write-free with typed `NotPorted`.
//! - **R2 (`WillowBaseStats.IncrementIntStat`, strict option):** always refuses write-free with typed `NotRead` on a
//!   non-None receiver (both `WillowPlayerStats` and base `WillowBaseStats`) regardless of `HeadlessPresentation`.
//!   When `PlayerStats == None`, UnrealScript `Accessed None` skips the call before the native runs.
//! - **R3 (headless screen-particle & owner-visibility setters under [`HeadlessPresentation`]):**
//!   1. `PrimitiveComponent.SetOnlyOwnerSee`, `SetIgnoreOwnerHidden`, `SetDepthPriorityGroup`, and
//!      `SetInWorldForeground`: validate args/declarations and dry-run writes; when `HeadlessPresentation` is enabled,
//!      log a harness input and write the reflected property skipping unresolved scene-proxy reattach; when disabled,
//!      refuse write-free with typed `NotPorted`.
//!   2. `PrimitiveComponent.SetAbsolute`: full native parity when `Owner == None && !bAttached`; when owned or
//!      attached, log and write the four reflected flags under `HeadlessPresentation`, or refuse write-free with typed
//!      `NotPorted` when disabled.
//!   3. `ParticleSystemComponent.SetFloatParameter`: full native parity for any template other than
//!      `Part_DownState_Screen`; on `Part_DownState_Screen` (classified load-free from the template object name), log
//!      and skip the emitter-distribution lifetime clamp while updating `InstanceParameters` under
//!      `HeadlessPresentation`, or refuse write-free with typed `NotPorted` when disabled.
//!   4. `PrimitiveComponent.SetOwnerNoSee` and `WillowPawn.SetInstanceDataOwnerVisibility`: preserve all existing
//!      `NATIVE_ATTACH_MESH_TO_PICKUP.md` equality, owner-residency (`NotRead`), and ownerless-scene (`NotRead`) rules;
//!      bypass ONLY the deferred-reattach owner refresh under `HeadlessPresentation` (logging a harness input and
//!      committing `bOwnerNoSee` + `bNeedsReattach = true`), or refuse write-free with typed `NotPorted` when disabled.

use std::rc::Rc;

use ow_behavior::kernel::natives::{Kernel, Owner, owner_of, with_provider};
use ow_behavior::kernel::PayloadElement;
use ow_behavior::provider::{BehaviorError, stock_path};
use ow_core::{DetSet, NotYet, ParityMode};
use ow_inventory::attach_mesh::particle_activation::{run_activate_system, run_set_template};
use ow_inventory::attach_mesh::{
    OwnerNoSeeHeadlessPolicy, apply_owner_no_see, bind_engine_owner_no_see, install_owner_no_see_headless_policy,
    plan_owner_no_see,
};
use ow_object::ids::{NameId, ObjRef, PropAddr, PropId, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::{StructValue, Value};
use ow_vm::api::{NativeCall, NativeFn, Vm};
use ow_vm::error::VmError;
use ow_world::query::WorldQuery;
use ow_world::world::anim_node_lookup::NO_TICK_LIST;
use ow_world::world::component_setters::after_writes;

use crate::bleed_natives::HeadlessPresentation;
use crate::hit::{bind_fn, this};
use crate::reset_ai::PopulationMaster;

/// Primary analyst note for the 13 newly read L13 tail natives.
pub const RECORD: &str = "docs/verification/NATIVE_L13_INJURED_TAIL.md";
/// Analyst note for `AIComponent.ForceRemoveTarget` (`NATIVE_AI_MELEE.md` + `NATIVE_ADD_HIT_LOCATION.md` §3.2).
pub const RECORD_AI_MELEE: &str = "docs/verification/NATIVE_AI_MELEE.md";
/// Reconciled `AIComponent.ForceRemoveTarget` Off contract (`NATIVE_ADD_HIT_LOCATION.md` §3.2, decision `2026-12-05-32`).
pub const RECORD_FORCE_REMOVE_TARGET: &str = "docs/verification/NATIVE_ADD_HIT_LOCATION.md";
/// Analyst note for `WillowPlayerController.GetHUDMovie` and `PlayUIAkEvent`.
pub const RECORD_CONTROLLER_HELPERS: &str = "docs/verification/NATIVE_CONTROLLER_HELPERS.md";
/// Analyst note for `PrimitiveComponent.SetOwnerNoSee` deferred reattach rules.
pub const RECORD_ATTACH: &str = "docs/verification/NATIVE_ATTACH_MESH_TO_PICKUP.md";

// Native paths bound in ParityMode::Off.
pub const SETUP_POST_PROCESS_OVERLAY: &str = "WillowGame.WillowPlayerController.SetupPostProcessOverlay";
pub const UPDATE_PLAYER_POST_PROCESS_OVERLAY: &str = "WillowGame.WillowPlayerController.UpdatePlayerPostProcessOverlay";
pub const TICK_POST_PROCESS_CHAIN_MODIFIERS: &str = "WillowGame.WillowPlayerController.TickPostProcessChainModifiers";
pub const WEAPON_B_ZOOMED: &str = "WillowGame.WillowWeapon.bZoomed";
pub const SET_INSTANCE_DATA_OWNER_VISIBILITY: &str = "WillowGame.WillowPawn.SetInstanceDataOwnerVisibility";
pub const UPDATE_INJURED_OVERRIDE_ANIM_NODE: &str = "WillowGame.WillowPlayerPawn.UpdateInjuredOverrideAnimNode";
pub const ON_PLAYER_EVENT: &str = "WillowGame.PlayerEventProviderDefinition.OnPlayerEvent";
pub const INCREMENT_INT_STAT: &str = "WillowGame.WillowBaseStats.IncrementIntStat";
pub const SET_TICK_GROUP: &str = "Engine.ActorComponent.SetTickGroup";
pub const SET_ABSOLUTE: &str = "Engine.PrimitiveComponent.SetAbsolute";
pub const SET_ONLY_OWNER_SEE: &str = "Engine.PrimitiveComponent.SetOnlyOwnerSee";
pub const SET_IGNORE_OWNER_HIDDEN: &str = "Engine.PrimitiveComponent.SetIgnoreOwnerHidden";
pub const SET_DEPTH_PRIORITY_GROUP: &str = "Engine.PrimitiveComponent.SetDepthPriorityGroup";
pub const SET_IN_WORLD_FOREGROUND: &str = "Engine.PrimitiveComponent.SetInWorldForeground";
pub const SET_MATERIAL_PARAMETER: &str = "Engine.ParticleSystemComponent.SetMaterialParameter";
pub const SET_FLOAT_PARAMETER: &str = "Engine.ParticleSystemComponent.SetFloatParameter";
pub const SET_OWNER_NO_SEE_PATH: &str = "Engine.PrimitiveComponent.SetOwnerNoSee";
pub const SET_TEMPLATE_PATH: &str = "Engine.ParticleSystemComponent.SetTemplate";
pub const ACTIVATE_SYSTEM_PATH: &str = "Engine.ParticleSystemComponent.ActivateSystem";
pub const FORCE_REMOVE_TARGET: &str = "GearboxFramework.AIComponent.ForceRemoveTarget";
pub const PLAY_UI_AK_EVENT: &str = "WillowGame.WillowPlayerController.PlayUIAkEvent";
pub const GET_HUD_MOVIE: &str = "WillowGame.WillowPlayerController.GetHUDMovie";

// Per-call harness input log lines under Approved Hub Rulings R1 & R3 (`2026-12-05-06`).
pub const TICK_PP_CHAIN_HEADLESS_LINE: &str = "harness input: WillowPlayerController.TickPostProcessChainModifiers \
     skipped DOF trace and material-effect shader updates on non-empty PostProcessChainRecords \
     (headless presentation stand-in, hub ruling R1 2026-12-05-06; UNVERIFIED)";
pub const SET_OWNER_NO_SEE_HEADLESS_LINE: &str = "harness input: PrimitiveComponent.SetOwnerNoSee committed \
     bOwnerNoSee/bNeedsReattach and skipped deferred-reattach owner refresh \
     (headless presentation stand-in, hub ruling R3 2026-12-05-06; UNVERIFIED)";
pub const SET_ABSOLUTE_HEADLESS_LINE: &str = "harness input: PrimitiveComponent.SetAbsolute committed \
     AbsoluteTranslation/AbsoluteRotation/AbsoluteScale/bNeedsUpdateTransform and skipped attached/owned transform \
     refresh (headless presentation stand-in, hub ruling R3 2026-12-05-06; UNVERIFIED)";
pub const SET_ONLY_OWNER_SEE_HEADLESS_LINE: &str = "harness input: PrimitiveComponent.SetOnlyOwnerSee committed \
     bOnlyOwnerSee and skipped unresolved scene-proxy reattach \
     (headless presentation stand-in, hub ruling R3 2026-12-05-06; UNVERIFIED)";
pub const SET_IGNORE_OWNER_HIDDEN_HEADLESS_LINE: &str = "harness input: PrimitiveComponent.SetIgnoreOwnerHidden \
     committed bIgnoreOwnerHidden and skipped unresolved scene-proxy reattach \
     (headless presentation stand-in, hub ruling R3 2026-12-05-06; UNVERIFIED)";
pub const SET_DEPTH_PRIORITY_GROUP_HEADLESS_LINE: &str = "harness input: PrimitiveComponent.SetDepthPriorityGroup \
     committed DepthPriorityGroup and skipped unresolved scene-proxy reattach \
     (headless presentation stand-in, hub ruling R3 2026-12-05-06; UNVERIFIED)";
pub const SET_IN_WORLD_FOREGROUND_HEADLESS_LINE: &str = "harness input: PrimitiveComponent.SetInWorldForeground \
     committed bInWorldForeground and skipped unresolved scene-proxy reattach \
     (headless presentation stand-in, hub ruling R3 2026-12-05-06; UNVERIFIED)";
pub const SET_FLOAT_DOWN_STATE_HEADLESS_LINE: &str = "harness input: ParticleSystemComponent.SetFloatParameter \
     skipped Part_DownState_Screen emitter-distribution lifetime clamp and updated InstanceParameters \
     (headless presentation stand-in, hub ruling R3 2026-12-05-06; UNVERIFIED)";
pub const SET_TEMPLATE_HEADLESS_LINE: &str = "harness input: ParticleSystemComponent.SetTemplate skipped \
     particle activation and render reattach (headless presentation stand-in, hub ruling L14-R4; UNVERIFIED)";
pub const ACTIVATE_SYSTEM_HEADLESS_LINE: &str = "harness input: ParticleSystemComponent.ActivateSystem committed \
     reflected activation flags and skipped emitter simulation, audio, and render reattach \
     (headless presentation stand-in, hub ruling L14-R4; UNVERIFIED)";

// Default enum byte values from cooked `WillowGame.upk` / `Engine.upk` (used when a synthetic fixture omits the enum).
const PP_NONE_DEFAULT: u8 = 0;
const PP_IN_DEFAULT: u8 = 1;
const PP_HOLD_DEFAULT: u8 = 2;
const PP_OUT_DEFAULT: u8 = 3;
const ZST_NOT_ZOOMED_DEFAULT: u8 = 0;
const IDT_ACTOR_COMPONENT_DEFAULT: u8 = 5;
const PSPT_SCALAR_DEFAULT: u8 = 1;
const PSPT_MATERIAL_DEFAULT: u8 = 7;

// ---------------------------------------------------------------------------------------------------------------
// Shared load-free, write-free validation helpers
// ---------------------------------------------------------------------------------------------------------------

fn script_err(what: &str, message: impl Into<String>) -> VmError {
    VmError::Script {
        function: what.to_string(),
        message: message.into(),
    }
}

fn has_headless_presentation(vm: &Vm) -> bool {
    vm.parity == ParityMode::Off && vm.service::<HeadlessPresentation>().is_some()
}

/// Requires `obj` to be resident in memory without loading from the store (`NotRead` if unloaded/failed/slotless).
fn require_resident(vm: &Vm, obj: ObjRef, role: &str, what: &str, record: &'static str) -> Result<(), VmError> {
    let x = vm.space.heap.get(obj)?;
    let short = vm
        .space
        .classes
        .get_layout(x.class)
        .is_some_and(|l| x.slots.len() < l.slot_count() as usize);
    if vm.defs.is_unloaded(&vm.space, obj) || vm.defs.is_failed(&vm.space, obj) || short {
        return Err(NotYet::not_read(
            format!("{what}: {role} is not loaded (a load is a write)"),
            record,
        )
        .into());
    }
    Ok(())
}

/// Load-free ancestry test using only already-loaded classes (`ClassTable::by_path` + `is_child_of`).
fn is_a_loaded(vm: &Vm, obj: ObjRef, class_path: &str) -> Result<bool, VmError> {
    let actual = vm.space.heap.get(obj)?.class;
    let Some(expected) = vm.space.classes.by_path(class_path) else {
        return Ok(false);
    };
    Ok(vm.space.classes.is_child_of(actual, expected))
}

fn require_is_a(vm: &Vm, obj: ObjRef, class_path: &str, what: &str) -> Result<(), VmError> {
    if !is_a_loaded(vm, obj, class_path)? {
        let actual = vm
            .space
            .heap
            .get(obj)
            .ok()
            .and_then(|o| vm.space.classes.get_layout(o.class))
            .map(|l| l.path().as_str())
            .unwrap_or("<unknown>");
        return Err(script_err(
            what,
            format!("expected receiver of class {class_path}, found {actual}"),
        ));
    }
    Ok(())
}

fn scalar_prop(vm: &Vm, obj: ObjRef, name: &str, what: &str) -> Result<(PropId, PropertyDecl), VmError> {
    let class = vm.space.heap.get(obj)?.class;
    let prop = vm
        .space
        .prop(class, name)
        .ok_or_else(|| script_err(what, format!("object declares no property {name}")))?;
    let decl = vm
        .space
        .classes
        .decl(prop)
        .ok_or_else(|| script_err(what, format!("property {name} has no declaration")))?
        .clone();
    if decl.array_dim != 1 {
        return Err(script_err(
            what,
            format!("{name}: expected scalar property (array_dim == 1), found {}", decl.array_dim),
        ));
    }
    Ok((prop, decl))
}

fn read_bool(vm: &Vm, obj: ObjRef, name: &str, what: &str) -> Result<(PropId, bool), VmError> {
    let (prop, decl) = scalar_prop(vm, obj, name, what)?;
    if !matches!(decl.kind, PropKind::Bool) {
        return Err(script_err(what, format!("{name}: expected bool property")));
    }
    match vm.space.read(obj, PropAddr::scalar(prop))? {
        Value::Bool(b) => Ok((prop, *b)),
        other => Err(script_err(
            what,
            format!("{name}: expected bool, found {}", other.kind_name()),
        )),
    }
}

fn read_int(vm: &Vm, obj: ObjRef, name: &str, what: &str) -> Result<(PropId, i32), VmError> {
    let (prop, decl) = scalar_prop(vm, obj, name, what)?;
    if !matches!(decl.kind, PropKind::Int) {
        return Err(script_err(what, format!("{name}: expected int property")));
    }
    match vm.space.read(obj, PropAddr::scalar(prop))? {
        Value::Int(i) => Ok((prop, *i)),
        other => Err(script_err(
            what,
            format!("{name}: expected int, found {}", other.kind_name()),
        )),
    }
}

fn read_byte(vm: &Vm, obj: ObjRef, name: &str, what: &str) -> Result<(PropId, PropertyDecl, u8), VmError> {
    let (prop, decl) = scalar_prop(vm, obj, name, what)?;
    if !matches!(decl.kind, PropKind::Byte { .. }) {
        return Err(script_err(what, format!("{name}: expected byte property")));
    }
    match vm.space.read(obj, PropAddr::scalar(prop))? {
        Value::Byte(b) => Ok((prop, decl, *b)),
        other => Err(script_err(
            what,
            format!("{name}: expected byte, found {}", other.kind_name()),
        )),
    }
}

fn read_finite_float(vm: &Vm, obj: ObjRef, name: &str, what: &str) -> Result<(PropId, f32), VmError> {
    let (prop, decl) = scalar_prop(vm, obj, name, what)?;
    if !matches!(decl.kind, PropKind::Float) {
        return Err(script_err(what, format!("{name}: expected float property")));
    }
    match vm.space.read(obj, PropAddr::scalar(prop))? {
        Value::Float(f) if f.is_finite() => Ok((prop, *f)),
        Value::Float(f) => Err(script_err(what, format!("{name}: non-finite float ({f})"))),
        other => Err(script_err(
            what,
            format!("{name}: expected float, found {}", other.kind_name()),
        )),
    }
}

fn read_name(vm: &Vm, obj: ObjRef, name: &str, what: &str) -> Result<(PropId, NameId), VmError> {
    let (prop, decl) = scalar_prop(vm, obj, name, what)?;
    if !matches!(decl.kind, PropKind::Name) {
        return Err(script_err(what, format!("{name}: expected name property")));
    }
    match vm.space.read(obj, PropAddr::scalar(prop))? {
        Value::Name(n) => Ok((prop, *n)),
        other => Err(script_err(
            what,
            format!("{name}: expected name, found {}", other.kind_name()),
        )),
    }
}

fn read_obj(vm: &Vm, obj: ObjRef, name: &str, what: &str) -> Result<(PropId, Option<ObjRef>), VmError> {
    let (prop, decl) = scalar_prop(vm, obj, name, what)?;
    if !matches!(decl.kind, PropKind::Object { .. }) {
        return Err(script_err(what, format!("{name}: expected object property")));
    }
    match vm.space.read(obj, PropAddr::scalar(prop))? {
        Value::Object(o) => Ok((prop, *o)),
        Value::None => Ok((prop, None)),
        other => Err(script_err(
            what,
            format!("{name}: expected object, found {}", other.kind_name()),
        )),
    }
}

fn read_obj_or_iface(vm: &Vm, obj: ObjRef, name: &str, what: &str) -> Result<(PropId, Option<ObjRef>), VmError> {
    let (prop, decl) = scalar_prop(vm, obj, name, what)?;
    if !matches!(decl.kind, PropKind::Object { .. } | PropKind::Interface { .. }) {
        return Err(script_err(what, format!("{name}: expected object or interface property")));
    }
    match vm.space.read(obj, PropAddr::scalar(prop))? {
        Value::Object(o) | Value::Interface(o) => Ok((prop, *o)),
        Value::None => Ok((prop, None)),
        other => Err(script_err(
            what,
            format!("{name}: expected object or interface, found {}", other.kind_name()),
        )),
    }
}

fn read_struct(vm: &Vm, obj: ObjRef, name: &str, what: &str) -> Result<(PropId, StructId, Value), VmError> {
    let (prop, decl) = scalar_prop(vm, obj, name, what)?;
    let PropKind::Struct(sid) = decl.kind else {
        return Err(script_err(what, format!("{name}: expected struct property")));
    };
    let val = vm.space.read(obj, PropAddr::scalar(prop))?.clone();
    if val.as_struct().is_none() {
        return Err(script_err(
            what,
            format!("{name}: expected struct value, found {}", val.kind_name()),
        ));
    }
    Ok((prop, sid, val))
}

fn read_array(vm: &Vm, obj: ObjRef, name: &str, what: &str) -> Result<(PropId, PropKind, Vec<Value>), VmError> {
    let (prop, decl) = scalar_prop(vm, obj, name, what)?;
    let PropKind::Array(inner) = decl.kind else {
        return Err(script_err(what, format!("{name}: expected dynamic array property")));
    };
    let val = vm.space.read(obj, PropAddr::scalar(prop))?;
    let elems = val
        .elements()
        .ok_or_else(|| script_err(what, format!("{name}: expected array, found {}", val.kind_name())))?
        .to_vec();
    Ok((prop, (*inner).clone(), elems))
}

fn dry_run_write(vm: &Vm, obj: ObjRef, prop: PropId, value: &Value, what: &str) -> Result<(), VmError> {
    vm.space
        .heap
        .check_write_in(&vm.space.classes, obj, PropAddr::scalar(prop), &[], value)
        .map_err(|e| script_err(what, format!("write preflight failed: {e}")))
}

/// Resolves an enum variant byte by name when an enum is attached to `kind`, else returns `fallback`.
fn resolve_enum_byte(vm: &Vm, kind: &PropKind, variant: &str, fallback: u8, what: &str) -> Result<u8, VmError> {
    let PropKind::Byte { enum_: Some(eid) } = kind else {
        return Ok(fallback);
    };
    let layout = vm
        .space
        .classes
        .enum_layout(*eid)
        .ok_or_else(|| script_err(what, format!("enum layout missing for {variant}")))?;
    layout
        .values()
        .iter()
        .position(|v| vm.space.names.text(*v).eq_ignore_ascii_case(variant))
        .and_then(|i| u8::try_from(i).ok())
        .ok_or_else(|| script_err(what, format!("enum does not declare {variant}")))
}

fn struct_field_info<'a>(
    vm: &'a Vm,
    sid: StructId,
    field_name: &str,
    what: &str,
) -> Result<(usize, &'a PropertyDecl), VmError> {
    let layout = vm
        .space
        .classes
        .struct_layout(sid)
        .ok_or_else(|| script_err(what, format!("struct layout missing for field {field_name}")))?;
    let name_id = vm
        .space
        .names
        .find(field_name)
        .ok_or_else(|| script_err(what, format!("struct declares no field {field_name}")))?;
    let (idx, decl) = layout
        .field(name_id)
        .ok_or_else(|| script_err(what, format!("struct declares no field {field_name}")))?;
    if decl.array_dim != 1 {
        return Err(script_err(
            what,
            format!("{field_name}: expected scalar struct field (array_dim == 1), found {}", decl.array_dim),
        ));
    }
    let i = usize::try_from(idx).map_err(|_| script_err(what, format!("bad field index for {field_name}")))?;
    Ok((i, decl))
}

fn struct_get<'v>(vm: &Vm, v: &'v Value, field_name: &str, what: &str) -> Result<(&'v Value, PropertyDecl), VmError> {
    let s = v
        .as_struct()
        .ok_or_else(|| script_err(what, format!("expected struct for {field_name}, found {}", v.kind_name())))?;
    let (i, decl) = struct_field_info(vm, s.ty, field_name, what)?;
    let decl = decl.clone();
    let val = s
        .fields
        .get(i)
        .ok_or_else(|| script_err(what, format!("struct missing slot for {field_name}")))?;
    Ok((val, decl))
}

fn struct_set_fields(vm: &Vm, v: &Value, updates: &[(&str, Value)], what: &str) -> Result<Value, VmError> {
    let s = v
        .as_struct()
        .ok_or_else(|| script_err(what, format!("expected struct, found {}", v.kind_name())))?;
    let mut fields = s.fields.clone();
    for (name, val) in updates {
        let (i, _) = struct_field_info(vm, s.ty, name, what)?;
        if i >= fields.len() {
            return Err(script_err(what, format!("struct missing slot for {name}")));
        }
        fields[i] = val.clone();
    }
    Ok(Value::Struct(Rc::new(StructValue { ty: s.ty, fields })))
}

fn req_arg_bool(c: &NativeCall<'_>, i: usize, label: &str, what: &str) -> Result<bool, VmError> {
    if !c.has(i) {
        return Err(script_err(what, format!("missing {label} argument")));
    }
    match c.arg(i)? {
        Value::Bool(b) => Ok(*b),
        other => Err(script_err(
            what,
            format!("{label}: expected bool, found {}", other.kind_name()),
        )),
    }
}

fn req_arg_int(c: &NativeCall<'_>, i: usize, label: &str, what: &str) -> Result<i32, VmError> {
    if !c.has(i) {
        return Err(script_err(what, format!("missing {label} argument")));
    }
    match c.arg(i)? {
        Value::Int(n) => Ok(*n),
        other => Err(script_err(
            what,
            format!("{label}: expected int, found {}", other.kind_name()),
        )),
    }
}

fn req_arg_byte(c: &NativeCall<'_>, i: usize, label: &str, what: &str) -> Result<u8, VmError> {
    if !c.has(i) {
        return Err(script_err(what, format!("missing {label} argument")));
    }
    match c.arg(i)? {
        Value::Byte(b) => Ok(*b),
        other => Err(script_err(
            what,
            format!("{label}: expected byte, found {}", other.kind_name()),
        )),
    }
}

fn req_arg_finite_float(c: &NativeCall<'_>, i: usize, label: &str, what: &str) -> Result<f32, VmError> {
    if !c.has(i) {
        return Err(script_err(what, format!("missing {label} argument")));
    }
    match c.arg(i)? {
        Value::Float(f) if f.is_finite() => Ok(*f),
        Value::Float(f) => Err(script_err(what, format!("{label}: non-finite float ({f})"))),
        other => Err(script_err(
            what,
            format!("{label}: expected float, found {}", other.kind_name()),
        )),
    }
}

fn req_arg_name(c: &NativeCall<'_>, i: usize, label: &str, what: &str) -> Result<NameId, VmError> {
    if !c.has(i) {
        return Err(script_err(what, format!("missing {label} argument")));
    }
    match c.arg(i)? {
        Value::Name(n) => Ok(*n),
        other => Err(script_err(
            what,
            format!("{label}: expected name, found {}", other.kind_name()),
        )),
    }
}

fn opt_arg_obj(c: &NativeCall<'_>, i: usize, label: &str, what: &str) -> Result<Option<ObjRef>, VmError> {
    if !c.has(i) {
        return Ok(None);
    }
    match c.arg(i)? {
        Value::Object(o) | Value::Interface(o) => Ok(*o),
        Value::None => Ok(None),
        other => Err(script_err(
            what,
            format!("{label}: expected object, found {}", other.kind_name()),
        )),
    }
}

fn is_none_name(vm: &Vm, id: NameId) -> bool {
    id == NameId::NONE || vm.space.names.text(id).eq_ignore_ascii_case("None")
}

// ---------------------------------------------------------------------------------------------------------------
// §2.1 & §2.2 WillowPlayerController.SetupPostProcessOverlay & UpdatePlayerPostProcessOverlay
// ---------------------------------------------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct OverlayPhases {
    none: u8,
    trans_in: u8,
    trans_hold: u8,
    trans_out: u8,
}

fn validate_overlay_schema(vm: &Vm, inner: &PropKind, what: &str) -> Result<OverlayPhases, VmError> {
    let PropKind::Struct(info_sid) = inner else {
        return Err(script_err(what, "PostProcessOverlayList: expected array of structs"));
    };
    let (_, d_overlay) = struct_field_info(vm, *info_sid, "PostProcessOverlay", what)?;
    let PropKind::Struct(ov_sid) = d_overlay.kind else {
        return Err(script_err(what, "PostProcessOverlayInfo.PostProcessOverlay: expected struct"));
    };
    let (_, d_time) = struct_field_info(vm, *info_sid, "SceneInterpolationPhaseTime", what)?;
    if !matches!(d_time.kind, PropKind::Float) {
        return Err(script_err(what, "PostProcessOverlayInfo.SceneInterpolationPhaseTime: expected float"));
    }
    let (_, d_dur) = struct_field_info(vm, *info_sid, "SceneInterpolationDuration", what)?;
    if !matches!(d_dur.kind, PropKind::Float) {
        return Err(script_err(what, "PostProcessOverlayInfo.SceneInterpolationDuration: expected float"));
    }
    let (_, d_phase) = struct_field_info(vm, *info_sid, "PostProcessOverlayPhase", what)?;
    if !matches!(d_phase.kind, PropKind::Byte { .. }) {
        return Err(script_err(what, "PostProcessOverlayInfo.PostProcessOverlayPhase: expected byte"));
    }
    let phases = OverlayPhases {
        none: resolve_enum_byte(vm, &d_phase.kind, "PPUPDATEPHASE_None", PP_NONE_DEFAULT, what)?,
        trans_in: resolve_enum_byte(vm, &d_phase.kind, "PPUPDATEPHASE_TransitionIn", PP_IN_DEFAULT, what)?,
        trans_hold: resolve_enum_byte(vm, &d_phase.kind, "PPUPDATEPHASE_TransitionHold", PP_HOLD_DEFAULT, what)?,
        trans_out: resolve_enum_byte(vm, &d_phase.kind, "PPUPDATEPHASE_TransitionOut", PP_OUT_DEFAULT, what)?,
    };
    for fname in [
        "MinTransitionInDuration",
        "MaxTransitionInDuration",
        "MinTransitionHoldDuration",
        "MaxTransitionHoldDuration",
        "MinTransitionOutDuration",
        "MaxTransitionOutDuration",
    ] {
        let (_, d) = struct_field_info(vm, ov_sid, fname, what)?;
        if !matches!(d.kind, PropKind::Float) {
            return Err(script_err(what, format!("PostProcessOverlay.{fname}: expected float")));
        }
    }
    let (_, d_clear) = struct_field_info(vm, ov_sid, "ClearOverlayQueueAfterTransition", what)?;
    if !matches!(d_clear.kind, PropKind::Bool) {
        return Err(script_err(what, "PostProcessOverlay.ClearOverlayQueueAfterTransition: expected bool"));
    }
    Ok(phases)
}

fn s_float(vm: &Vm, v: &Value, field: &str, what: &str) -> Result<f32, VmError> {
    let (val, _) = struct_get(vm, v, field, what)?;
    match val {
        Value::Float(f) if f.is_finite() => Ok(*f),
        Value::Float(f) => Err(script_err(what, format!("{field}: non-finite float ({f})"))),
        other => Err(script_err(
            what,
            format!("{field}: expected float, found {}", other.kind_name()),
        )),
    }
}

/// Reads a struct float field for `SetupPostProcessOverlay`, returning typed `NotRead` on NaN/infinite values per
/// `NATIVE_L13_INJURED_TAIL.md` §2.1 (PR #881 r1 finding 7).
fn s_overlay_float(vm: &Vm, v: &Value, field: &str, what: &str) -> Result<f32, VmError> {
    let (val, _) = struct_get(vm, v, field, what)?;
    match val {
        Value::Float(f) if f.is_finite() => Ok(*f),
        Value::Float(f) => Err(NotYet::not_read(
            format!("{what}: non-finite {field} ({f})"),
            RECORD,
        )
        .into()),
        other => Err(script_err(
            what,
            format!("{field}: expected float, found {}", other.kind_name()),
        )),
    }
}

fn s_byte(vm: &Vm, v: &Value, field: &str, what: &str) -> Result<u8, VmError> {
    let (val, _) = struct_get(vm, v, field, what)?;
    match val {
        Value::Byte(b) => Ok(*b),
        other => Err(script_err(
            what,
            format!("{field}: expected byte, found {}", other.kind_name()),
        )),
    }
}

fn s_bool(vm: &Vm, v: &Value, field: &str, what: &str) -> Result<bool, VmError> {
    let (val, _) = struct_get(vm, v, field, what)?;
    match val {
        Value::Bool(b) => Ok(*b),
        other => Err(script_err(
            what,
            format!("{field}: expected bool, found {}", other.kind_name()),
        )),
    }
}

/// Explicit opt-in `ParityMode::Off` service enabling a deterministic midpoint duration fallback when
/// `SetupPostProcessOverlay` encounters `MinTransition*Duration != MaxTransition*Duration` (instead of refusing
/// the C runtime `rand()` draw with `NotPorted`). Default Off and `ParityMode::Reference` are unchanged.
/// **UNVERIFIED** in the running game.
pub struct HeadlessOverlayDurationFallback;

/// Log line emitted when [`enable_headless_overlay_duration_fallback`] is enabled in `ParityMode::Off`.
pub const OVERLAY_DURATION_FALLBACK_SETUP_LINE: &str = "harness input: SetupPostProcessOverlay turns on \
     deterministic midpoint fallback when Min != Max (Off only; UNVERIFIED)";

/// Enables [`HeadlessOverlayDurationFallback`] on `vm` (`ParityMode::Off` only; `ParityMode::Reference` refuses).
pub fn enable_headless_overlay_duration_fallback(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: "HeadlessOverlayDurationFallback".to_string(),
            reason: "overlay midpoint duration fallback is Off-only; Reference binds nothing",
        });
    }
    vm.add_service(HeadlessOverlayDurationFallback)?;
    vm.log.push(OVERLAY_DURATION_FALLBACK_SETUP_LINE.to_string());
    Ok(())
}

/// Samples a transition duration from `[min_dur, max_dur]`:
/// - Non-finite bounds -> `VmError::Script`.
/// - `min_dur == max_dur` -> deterministic `min_dur` (skipping a C runtime `rand()` draw is UNVERIFIED).
/// - `min_dur != max_dur` with [`HeadlessOverlayDurationFallback`] in `ParityMode::Off` -> deterministic `f64`-computed
///   midpoint clamped to `[min, max]` (**UNVERIFIED** in the running game).
/// - Otherwise -> `NotPorted` (matching `NATIVE_PARTICLE_ACTIVATION.md:210` `DELAY_RANGE` policy).
fn sample_overlay_duration(vm: &Vm, min_dur: f32, max_dur: f32, what: &str) -> Result<f32, VmError> {
    if !min_dur.is_finite() || !max_dur.is_finite() {
        return Err(script_err(
            what,
            format!("non-finite overlay transition bounds ({min_dur}, {max_dur})"),
        ));
    }
    if min_dur != max_dur {
        if vm.parity == ParityMode::Off && vm.service::<HeadlessOverlayDurationFallback>().is_some() {
            let lo = f64::from(min_dur.min(max_dur));
            let hi = f64::from(min_dur.max(max_dur));
            let mid = ((lo + hi) * 0.5).clamp(lo, hi) as f32;
            if !mid.is_finite() {
                return Err(script_err(what, format!("non-finite midpoint for ({min_dur}, {max_dur})")));
            }
            return Ok(mid);
        }
        return Err(NotYet::not_ported(
            "WillowPlayerController.SetupPostProcessOverlay: C runtime rand() draw when Min != Max",
            RECORD,
        )
        .into());
    }
    Ok(min_dur)
}

/// Pure in-memory simulation of `SetupPostProcessOverlay(index, b_reset)` on `entries`.
/// Returns `true` if `entries` was modified.
fn setup_overlay_in_place(
    vm: &Vm,
    entries: &mut Vec<Value>,
    index: i32,
    b_reset: bool,
    phases: OverlayPhases,
    what: &str,
) -> Result<bool, VmError> {
    let Ok(idx) = usize::try_from(index) else {
        return Ok(false);
    };
    if idx >= entries.len() {
        return Ok(false);
    }

    let mut phase = s_byte(vm, &entries[idx], "PostProcessOverlayPhase", what)?;
    let duration = if b_reset {
        // Step 2: bReset resets phase to None and duration to 0.0 before step 3.
        phase = phases.none;
        0.0
    } else {
        s_overlay_float(vm, &entries[idx], "SceneInterpolationDuration", what)?
    };
    let mut changed = b_reset;

    // Step 3: hold-forever guard (`0.0 <= SceneInterpolationDuration`).
    if duration < 0.0 {
        return Ok(changed);
    }

    let (overlay_val, _) = struct_get(vm, &entries[idx], "PostProcessOverlay", what)?;
    let overlay = overlay_val.clone();

    // Step 4: phase transition — read each phase's bounds lazily so NaN in an unused bound never blocks a valid
    // transition or removal, and non-finite selected bounds return typed `NotRead` (PR #881 r1 finding 7).
    let mut transitioned = false;
    if phase == phases.none {
        let max_in = s_overlay_float(vm, &overlay, "MaxTransitionInDuration", what)?;
        if max_in != 0.0 {
            let min_in = s_overlay_float(vm, &overlay, "MinTransitionInDuration", what)?;
            let sampled = sample_overlay_duration(vm, min_in, max_in, what)?;
            entries[idx] = struct_set_fields(
                vm,
                &entries[idx],
                &[
                    ("PostProcessOverlayPhase", Value::Byte(phases.trans_in)),
                    ("SceneInterpolationDuration", Value::Float(sampled)),
                    ("SceneInterpolationPhaseTime", Value::Float(0.0)),
                ],
                what,
            )?;
            changed = true;
            transitioned = true;
        }
    }
    if !transitioned && phase <= phases.trans_in {
        let max_hold = s_overlay_float(vm, &overlay, "MaxTransitionHoldDuration", what)?;
        if max_hold != 0.0 {
            let min_hold = s_overlay_float(vm, &overlay, "MinTransitionHoldDuration", what)?;
            let sampled = sample_overlay_duration(vm, min_hold, max_hold, what)?;
            entries[idx] = struct_set_fields(
                vm,
                &entries[idx],
                &[
                    ("PostProcessOverlayPhase", Value::Byte(phases.trans_hold)),
                    ("SceneInterpolationDuration", Value::Float(sampled)),
                    ("SceneInterpolationPhaseTime", Value::Float(0.0)),
                ],
                what,
            )?;
            changed = true;
            transitioned = true;
        }
    }
    if !transitioned && phase < phases.trans_out {
        let max_out = s_overlay_float(vm, &overlay, "MaxTransitionOutDuration", what)?;
        if max_out != 0.0 {
            let min_out = s_overlay_float(vm, &overlay, "MinTransitionOutDuration", what)?;
            let clear_after = s_bool(vm, &overlay, "ClearOverlayQueueAfterTransition", what)?;
            let sampled = sample_overlay_duration(vm, min_out, max_out, what)?;
            entries[idx] = struct_set_fields(
                vm,
                &entries[idx],
                &[
                    ("PostProcessOverlayPhase", Value::Byte(phases.trans_out)),
                    ("SceneInterpolationDuration", Value::Float(sampled)),
                    ("SceneInterpolationPhaseTime", Value::Float(0.0)),
                ],
                what,
            )?;
            // Queue pruning matching ClearPostProcessOverlayQueue(Index):
            // if 0 < idx < len remove 0..idx; then if len > 1 remove 1..len, leaving target at slot 0.
            if clear_after {
                if idx > 0 && idx < entries.len() {
                    entries.drain(0..idx);
                }
                if entries.len() > 1 {
                    entries.truncate(1);
                }
            }
            changed = true;
            transitioned = true;
        }
    }
    if !transitioned {
        // All remaining phases have Max == 0.0 or phase >= TransitionOut -> remove element `idx`.
        entries.remove(idx);
        changed = true;
    }

    Ok(changed)
}

fn setup_post_process_overlay(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPlayerController.SetupPostProcessOverlay";
    let me = this(c, WHAT)?;
    require_resident(c.vm, me, "receiver", WHAT, RECORD)?;
    require_is_a(c.vm, me, "WillowGame.WillowPlayerController", WHAT)?;
    let index = req_arg_int(c, 0, "Index", WHAT)?;
    let b_reset = req_arg_bool(c, 1, "bReset", WHAT)?;

    let (p_list, inner, mut entries) = read_array(c.vm, me, "PostProcessOverlayList", WHAT)?;
    let phases = validate_overlay_schema(c.vm, &inner, WHAT)?;

    if !setup_overlay_in_place(c.vm, &mut entries, index, b_reset, phases, WHAT)? {
        return Ok(Value::None);
    }

    let next_val = Value::array(entries);
    dry_run_write(c.vm, me, p_list, &next_val, WHAT)?;
    c.vm.space.write(me, PropAddr::scalar(p_list), next_val)?;
    Ok(Value::None)
}

fn update_player_post_process_overlay(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPlayerController.UpdatePlayerPostProcessOverlay";
    let me = this(c, WHAT)?;
    require_resident(c.vm, me, "receiver", WHAT, RECORD)?;
    require_is_a(c.vm, me, "WillowGame.WillowPlayerController", WHAT)?;
    let delta_time = req_arg_finite_float(c, 0, "DeltaTime", WHAT)?;

    let (_, mult) = read_finite_float(c.vm, me, "PostProcessDurationMultiplier", WHAT)?;
    let (p_list, inner, mut entries) = read_array(c.vm, me, "PostProcessOverlayList", WHAT)?;
    let phases = validate_overlay_schema(c.vm, &inner, WHAT)?;

    let mut mutated = false;
    let mut i = 0usize;
    while i < entries.len() {
        let phase = s_byte(c.vm, &entries[i], "PostProcessOverlayPhase", WHAT)?;
        if phase != phases.none {
            let cur_time = s_float(c.vm, &entries[i], "SceneInterpolationPhaseTime", WHAT)?;
            let dur = s_float(c.vm, &entries[i], "SceneInterpolationDuration", WHAT)?;
            let next_time = mult * delta_time + cur_time;
            if !next_time.is_finite() {
                return Err(script_err(
                    WHAT,
                    format!("computed SceneInterpolationPhaseTime is non-finite ({next_time})"),
                ));
            }
            entries[i] = struct_set_fields(
                c.vm,
                &entries[i],
                &[("SceneInterpolationPhaseTime", Value::Float(next_time))],
                WHAT,
            )?;
            mutated = true;
            if next_time > dur {
                let idx = i32::try_from(i).map_err(|_| script_err(WHAT, "overlay index overflow"))?;
                setup_overlay_in_place(c.vm, &mut entries, idx, false, phases, WHAT)?;
            }
        }
        i += 1;
    }

    if !mutated {
        return Ok(Value::None);
    }

    let next_val = Value::array(entries);
    dry_run_write(c.vm, me, p_list, &next_val, WHAT)?;
    c.vm.space.write(me, PropAddr::scalar(p_list), next_val)?;
    Ok(Value::None)
}

// ---------------------------------------------------------------------------------------------------------------
// §2.3 WillowPlayerController.TickPostProcessChainModifiers (Approved Hub Ruling R1)
// ---------------------------------------------------------------------------------------------------------------

fn tick_post_process_chain_modifiers(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPlayerController.TickPostProcessChainModifiers";
    let me = this(c, WHAT)?;
    require_resident(c.vm, me, "receiver", WHAT, RECORD)?;
    require_is_a(c.vm, me, "WillowGame.WillowPlayerController", WHAT)?;
    let _delta_time = req_arg_finite_float(c, 0, "DeltaTime", WHAT)?;

    let (_, world_info) = read_obj(c.vm, me, "WorldInfo", WHAT)?;
    let (_, _, records) = read_array(c.vm, me, "PostProcessChainRecords", WHAT)?;

    // Exact guard precedence (§2.3 step 1, then empty-array guard):
    // WorldInfo == None OR PostProcessChainRecords empty -> exact no-op regardless of HeadlessPresentation.
    if world_info.is_none() || records.is_empty() {
        return Ok(Value::None);
    }

    if has_headless_presentation(c.vm) {
        c.vm.log.push(TICK_PP_CHAIN_HEADLESS_LINE.to_string());
        return Ok(Value::None);
    }

    Err(NotYet::not_ported(
        "WillowPlayerController.TickPostProcessChainModifiers: non-empty PostProcessChainRecords",
        RECORD,
    )
    .into())
}

// ---------------------------------------------------------------------------------------------------------------
// §3.1 WillowWeapon.bZoomed() -> bool
// ---------------------------------------------------------------------------------------------------------------

fn weapon_b_zoomed(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowWeapon.bZoomed";
    let me = this(c, WHAT)?;
    require_resident(c.vm, me, "receiver", WHAT, RECORD)?;
    require_is_a(c.vm, me, "WillowGame.WillowWeapon", WHAT)?;
    let (_, decl, raw) = read_byte(c.vm, me, "ZoomState", WHAT)?;
    let not_zoomed = resolve_enum_byte(c.vm, &decl.kind, "ZST_NotZoomed", ZST_NOT_ZOOMED_DEFAULT, WHAT)?;
    Ok(Value::Bool(raw != not_zoomed))
}

// ---------------------------------------------------------------------------------------------------------------
// §3.2 WillowPawn.SetInstanceDataOwnerVisibility (shares single SetOwnerNoSee owner in `ow_inventory::attach_mesh`)
// ---------------------------------------------------------------------------------------------------------------

fn set_instance_data_owner_visibility(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPawn.SetInstanceDataOwnerVisibility";
    let me = this(c, WHAT)?;
    require_resident(c.vm, me, "receiver", WHAT, RECORD)?;
    require_is_a(c.vm, me, "WillowGame.WillowPawn", WHAT)?;
    let b_visible = req_arg_bool(c, 0, "bVisible", WHAT)?;
    let target_owner_no_see = !b_visible;

    let (_, _, state_val) = read_struct(c.vm, me, "InstanceDataState", WHAT)?;
    let (data_val, data_decl) = struct_get(c.vm, &state_val, "Data", WHAT)?;
    let PropKind::Array(union_kind) = &data_decl.kind else {
        return Err(script_err(WHAT, "InstanceDataState.Data: expected dynamic array"));
    };
    let PropKind::Struct(union_sid) = union_kind.as_ref() else {
        return Err(script_err(WHAT, "InstanceDataState.Data: expected array of structs"));
    };
    let (_, type_decl) = struct_field_info(c.vm, *union_sid, "Type", WHAT)?;
    if !matches!(type_decl.kind, PropKind::Byte { .. }) {
        return Err(script_err(WHAT, "InstanceDataUnion.Type: expected byte"));
    }
    let idt_actor_component = resolve_enum_byte(
        c.vm,
        &type_decl.kind,
        "IDT_ActorComponent",
        IDT_ACTOR_COMPONENT_DEFAULT,
        WHAT,
    )?;
    let (_, comp_data_decl) = struct_field_info(c.vm, *union_sid, "ComponentData", WHAT)?;
    let PropKind::Struct(comp_data_sid) = comp_data_decl.kind else {
        return Err(script_err(WHAT, "InstanceDataUnion.ComponentData: expected struct"));
    };
    let (_, comp_field_decl) = struct_field_info(c.vm, comp_data_sid, "Component", WHAT)?;
    if !matches!(comp_field_decl.kind, PropKind::Object { .. }) {
        return Err(script_err(WHAT, "ComponentData.Component: expected object"));
    }

    let entries = data_val
        .elements()
        .ok_or_else(|| script_err(WHAT, "InstanceDataState.Data: expected array value"))?;

    // Atomic preflight across ALL matching entries before writing ANY component (reuses `attach_mesh::plan_owner_no_see`
    // which validates declarations before equality and reads reattach values only on the non-equal branch).
    let mut seen: DetSet<ObjRef> = DetSet::new();
    let mut plans: Vec<(ObjRef, bool)> = Vec::new();
    for entry in entries {
        let ty = s_byte(c.vm, entry, "Type", WHAT)?;
        if ty != idt_actor_component {
            continue;
        }
        let (comp_data, _) = struct_get(c.vm, entry, "ComponentData", WHAT)?;
        let (comp_val, _) = struct_get(c.vm, comp_data, "Component", WHAT)?;
        let comp = match comp_val {
            Value::Object(o) | Value::Interface(o) => *o,
            Value::None => None,
            other => {
                return Err(script_err(
                    WHAT,
                    format!("ComponentData.Component: expected object, found {}", other.kind_name()),
                ));
            }
        };
        let Some(comp_ref) = comp else {
            continue;
        };
        require_resident(c.vm, comp_ref, "InstanceData Component", WHAT, RECORD)?;
        if !is_a_loaded(c.vm, comp_ref, "Engine.PrimitiveComponent")? {
            continue;
        }
        let (_, ignore_hidden) = read_bool(c.vm, comp_ref, "bIgnoreOwnerHidden", WHAT)?;
        if ignore_hidden || !seen.insert(comp_ref) {
            continue;
        }
        if let Some(log_headless) = plan_owner_no_see(c.vm, comp_ref, target_owner_no_see, WHAT)? {
            plans.push((comp_ref, log_headless));
        }
    }

    // Commit phase: every entry passed preflight.
    let mut wrote = false;
    for (comp_ref, log_headless) in plans {
        let res = apply_owner_no_see(c.vm, comp_ref, target_owner_no_see, log_headless, WHAT);
        if let Err(e) = res {
            return Err(if wrote { after_writes(e) } else { e });
        }
        wrote = true;
    }

    Ok(Value::None)
}

// ---------------------------------------------------------------------------------------------------------------
// §3.3 WillowPlayerPawn.UpdateInjuredOverrideAnimNode()
// ---------------------------------------------------------------------------------------------------------------

fn update_injured_override_anim_node(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPlayerPawn.UpdateInjuredOverrideAnimNode";
    let me = this(c, WHAT)?;
    require_resident(c.vm, me, "receiver", WHAT, RECORD)?;
    require_is_a(c.vm, me, "WillowGame.WillowPlayerPawn", WHAT)?;

    let (_, mesh) = read_obj(c.vm, me, "Mesh", WHAT)?;
    let Some(mesh_ref) = mesh else {
        return Ok(Value::None);
    };
    require_resident(c.vm, mesh_ref, "Mesh", WHAT, RECORD)?;

    let (_, animations) = read_obj(c.vm, mesh_ref, "Animations", WHAT)?;
    let Some(anim_ref) = animations else {
        return Ok(Value::None);
    };
    require_resident(c.vm, anim_ref, "Mesh.Animations", WHAT, RECORD)?;

    // Match `AnimNode.FindAllAnimNodes` (`ow-world/src/world/blend_setters.rs`, PR #881 r1 finding 8): the live tree
    // root's `SkelComponent` must point back to this mesh, and its `AnimTickArray` must be populated.
    let (_, skel_comp) = read_obj(c.vm, anim_ref, "SkelComponent", WHAT)?;
    if skel_comp != Some(mesh_ref) {
        return Err(NotYet::not_read(NO_TICK_LIST, RECORD).into());
    }

    let (_, tick_inner, tick_items) = read_array(c.vm, mesh_ref, "AnimTickArray", WHAT)?;
    if !matches!(tick_inner, PropKind::Object { .. }) {
        return Err(script_err(WHAT, "Mesh.AnimTickArray: expected array of objects"));
    }
    if tick_items.is_empty() {
        return Err(NotYet::not_read(NO_TICK_LIST, RECORD).into());
    }

    let mut matched: Vec<ObjRef> = Vec::new();
    for item in &tick_items {
        let node = match item {
            Value::Object(o) | Value::Interface(o) => *o,
            Value::None => None,
            other => {
                return Err(script_err(
                    WHAT,
                    format!("AnimTickArray entry: expected object, found {}", other.kind_name()),
                ));
            }
        };
        let Some(node_ref) = node else {
            continue;
        };
        require_resident(c.vm, node_ref, "AnimTickArray node", WHAT, RECORD)?;
        let (_, node_name) = read_name(c.vm, node_ref, "NodeName", WHAT)?;
        if c.vm.space.names.text(node_name).eq_ignore_ascii_case("InjuredOverride")
            && is_a_loaded(c.vm, node_ref, "WillowGame.WillowAnimNodeBlendSwitch")?
        {
            matched.push(node_ref);
        }
    }

    if matched.is_empty() {
        return Ok(Value::None);
    }

    let (_, use_override) = read_int(c.vm, me, "UseInjuredDefinitionOverride", WHAT)?;
    let switch_idx = if use_override >= 1 { 0usize } else { 1usize };

    // Preflight every matching switch node before writing any.
    let mut writes: Vec<(ObjRef, PropId, Value)> = Vec::with_capacity(matched.len());
    for node_ref in matched {
        let (_, sw_inner, switches) = read_array(c.vm, node_ref, "ChildSwitches", WHAT)?;
        if !matches!(sw_inner, PropKind::Name) {
            return Err(script_err(WHAT, "ChildSwitches: expected array of names"));
        }
        let chosen = switches.get(switch_idx).ok_or_else(|| {
            script_err(
                WHAT,
                format!("ChildSwitches length {} out of bounds for index {switch_idx}", switches.len()),
            )
        })?;
        let Value::Name(desired) = *chosen else {
            return Err(script_err(
                WHAT,
                format!("ChildSwitches[{switch_idx}]: expected name, found {}", chosen.kind_name()),
            ));
        };
        let (p_desired, _) = read_name(c.vm, node_ref, "DesiredSwitch", WHAT)?;
        let next_val = Value::Name(desired);
        dry_run_write(c.vm, node_ref, p_desired, &next_val, WHAT)?;
        writes.push((node_ref, p_desired, next_val));
    }

    for (idx, (node_ref, prop, val)) in writes.into_iter().enumerate() {
        let res = c.vm.space.write(node_ref, PropAddr::scalar(prop), val);
        if let Err(e) = res {
            return Err(if idx > 0 { after_writes(e.into()) } else { e.into() });
        }
    }
    Ok(Value::None)
}

// `WillowPlayerController.NotifyInstinctSkillAction` is owned by `crate::second_wind` (full `ISA_KilledEnemy` rule).
// ---------------------------------------------------------------------------------------------------------------
// §4.2 PlayerEventProviderDefinition.OnPlayerEvent(out Handle, byte EventOutput, opt Object, opt Object)
// ---------------------------------------------------------------------------------------------------------------

/// Validates argument 0 (`TheConsumerHandle`) against the function's declared `BehaviorConsumerHandle` struct type
/// and reads its scalar `Int` `PID` field (PR #881 r1 finding 2).
fn validate_consumer_handle_pid(c: &NativeCall<'_>, what: &str) -> Result<i32, VmError> {
    if !c.has(0) {
        return Err(script_err(what, "missing TheConsumerHandle argument"));
    }
    let expected_sid = match c.vm.function(c.function).and_then(|f| f.params.first()) {
        Some(param) => match param.kind {
            PropKind::Struct(sid) => Some(sid),
            _ => {
                return Err(script_err(
                    what,
                    "TheConsumerHandle parameter is not declared as a struct",
                ));
            }
        },
        None => None,
    };
    let handle_val = c.arg(0)?;
    let Some(st) = handle_val.as_struct() else {
        return Err(script_err(
            what,
            format!("TheConsumerHandle holds {}, not a BehaviorConsumerHandle struct", handle_val.kind_name()),
        ));
    };
    if let Some(want_sid) = expected_sid
        && st.ty != want_sid
    {
        return Err(script_err(
            what,
            "TheConsumerHandle struct type does not match declared BehaviorConsumerHandle",
        ));
    }
    let (pid_val, pid_decl) = struct_get(c.vm, handle_val, "PID", what)?;
    if !matches!(pid_decl.kind, PropKind::Int) {
        return Err(script_err(what, "BehaviorConsumerHandle.PID: expected scalar int property"));
    }
    match pid_val {
        Value::Int(pid) => Ok(*pid),
        other => Err(script_err(
            what,
            format!("BehaviorConsumerHandle.PID holds {}, not an int", other.kind_name()),
        )),
    }
}

fn on_player_event(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "PlayerEventProviderDefinition.OnPlayerEvent";
    let me = this(c, WHAT)?;
    require_resident(c.vm, me, "receiver", WHAT, RECORD)?;
    require_is_a(c.vm, me, "WillowGame.PlayerEventProviderDefinition", WHAT)?;

    // Validate all arguments (including declared BehaviorConsumerHandle struct type and scalar Int PID).
    let pid = validate_consumer_handle_pid(c, WHAT)?;
    let event_output = req_arg_byte(c, 1, "EventOutput", WHAT)?;
    let instigator = opt_arg_obj(c, 2, "Instigator", WHAT)?;
    let other = opt_arg_obj(c, 3, "Other", WHAT)?;

    // Guard 1: BehaviorProviderDefinition == None -> exact no-op.
    let (_, provider_def) = read_obj(c.vm, me, "BehaviorProviderDefinition", WHAT)?;
    let Some(provider_ref) = provider_def else {
        return Ok(Value::None);
    };

    // Guard 2: Provider definition must be resident BEFORE kernel/PID checks (PR #881 r1 finding 2).
    require_resident(c.vm, provider_ref, "BehaviorProviderDefinition", WHAT, RECORD)?;

    // Guard 3: Missing BehaviorKernel service -> exact no-op (no kernel installed).
    if c.vm.service::<Kernel>().is_none() {
        return Ok(Value::None);
    }

    // Guard 4: Only an active kernel-owned consumer dispatches; absent, released, or crate-owned PIDs without an
    // active kernel consumer are inactive no-ops (PR #881 r1 finding 2).
    if owner_of(c.vm, pid)? != Some(Owner::Kernel) {
        return Ok(Value::None);
    }

    let path = stock_path(c.vm, provider_ref).map_err(behavior_to_vm)?;
    let elements = [PayloadElement::object(instigator), PayloadElement::object(other)];
    let marks = |vm: &Vm| (vm.space.heap.committed_writes(), vm.rng.draws(), vm.defs.load_transitions());
    let link_id = i32::from(event_output);

    // Look up registered provider on `pid`; unregistered provider is an exact no-op.
    let outcome = with_provider(c.vm, pid, &path, |vm, provider| {
        // Filter matching event entries (name + EventOutput link_id) BEFORE preflight and mutation, and pre-resolve
        // payload object paths before touching trigger counts or bindings (PR #881 r1 finding 1).
        provider
            .check_payload_for_link("OnPlayerEvent", link_id, &elements)
            .map_err(behavior_to_vm)?;
        let before_vm = marks(vm);
        let before_provider = provider.state_snapshot();
        match provider.fire_event_for_link(vm, "OnPlayerEvent", link_id, &elements) {
            Ok(()) => Ok(()),
            Err(BehaviorError::Vm(VmError::NotYet(n)))
                if marks(vm) != before_vm || provider.state_snapshot() != before_provider =>
            {
                Err(n.after_partial_writes().into())
            }
            Err(e) => Err(behavior_to_vm(e)),
        }
    })?;

    if let Some(res) = outcome {
        res?;
    }
    Ok(Value::None)
}

fn behavior_to_vm(e: BehaviorError) -> VmError {
    match e {
        BehaviorError::Vm(v) => v,
        other => VmError::Script {
            function: "PlayerEventProviderDefinition.OnPlayerEvent".to_string(),
            message: other.to_string(),
        },
    }
}

// ---------------------------------------------------------------------------------------------------------------
// §4.3 WillowBaseStats.IncrementIntStat(name StatId, optional int IncAmount) (Approved Hub Ruling R2 — strict)
// ---------------------------------------------------------------------------------------------------------------

fn increment_int_stat(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowBaseStats.IncrementIntStat";
    let me = this(c, WHAT)?;
    require_resident(c.vm, me, "receiver", WHAT, RECORD)?;
    require_is_a(c.vm, me, "WillowGame.WillowBaseStats", WHAT)?;
    let _stat_id = req_arg_name(c, 0, "StatId", WHAT)?;
    if c.has(1) {
        let _inc = req_arg_int(c, 1, "IncAmount", WHAT)?;
    }

    // Strict R2: always typed NotRead on a non-None stats receiver regardless of HeadlessPresentation.
    if is_a_loaded(c.vm, me, "WillowGame.WillowPlayerStats")? {
        return Err(NotYet::not_read(
            "WillowPlayerStats.IncrementIntStat: StatIDToStatArrayMapping and challenge/stats notifications",
            RECORD,
        )
        .into());
    }
    Err(NotYet::not_read(
        "WillowBaseStats.IncrementIntStat: base WillowBaseStats implementation not resolved",
        RECORD,
    )
    .into())
}

// ---------------------------------------------------------------------------------------------------------------
// §5.1 ActorComponent.SetTickGroup(ETickingGroup NewTickGroup)
// ---------------------------------------------------------------------------------------------------------------

fn set_tick_group(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "ActorComponent.SetTickGroup";
    let me = this(c, WHAT)?;
    require_resident(c.vm, me, "receiver", WHAT, RECORD)?;
    require_is_a(c.vm, me, "Engine.ActorComponent", WHAT)?;
    let new_group = req_arg_byte(c, 0, "NewTickGroup", WHAT)?;
    let (p_group, _, _) = read_byte(c.vm, me, "TickGroup", WHAT)?;
    let next_val = Value::Byte(new_group);
    dry_run_write(c.vm, me, p_group, &next_val, WHAT)?;
    c.vm.space.write(me, PropAddr::scalar(p_group), next_val)?;
    Ok(Value::None)
}

// ---------------------------------------------------------------------------------------------------------------
// §5.2 PrimitiveComponent.SetAbsolute(opt bool, opt bool, opt bool) (Approved Hub Ruling R3)
// ---------------------------------------------------------------------------------------------------------------

fn opt_arg_bool_or(c: &NativeCall<'_>, i: usize, label: &str, default: bool, what: &str) -> Result<bool, VmError> {
    if !c.has(i) {
        return Ok(default);
    }
    match c.arg(i)? {
        Value::Bool(b) => Ok(*b),
        other => Err(script_err(
            what,
            format!("{label}: expected bool, found {}", other.kind_name()),
        )),
    }
}

fn set_absolute(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "PrimitiveComponent.SetAbsolute";
    let me = this(c, WHAT)?;
    require_resident(c.vm, me, "receiver", WHAT, RECORD)?;
    require_is_a(c.vm, me, "Engine.PrimitiveComponent", WHAT)?;

    let (p_trans, cur_trans) = read_bool(c.vm, me, "AbsoluteTranslation", WHAT)?;
    let (p_rot, cur_rot) = read_bool(c.vm, me, "AbsoluteRotation", WHAT)?;
    let (p_scale, cur_scale) = read_bool(c.vm, me, "AbsoluteScale", WHAT)?;
    let (p_needs_xform, _) = read_bool(c.vm, me, "bNeedsUpdateTransform", WHAT)?;
    let (_, owner) = read_obj(c.vm, me, "Owner", WHAT)?;
    let (_, attached) = read_bool(c.vm, me, "bAttached", WHAT)?;

    let new_trans = opt_arg_bool_or(c, 0, "NewAbsoluteTranslation", cur_trans, WHAT)?;
    let new_rot = opt_arg_bool_or(c, 1, "NewAbsoluteRotation", cur_rot, WHAT)?;
    let new_scale = opt_arg_bool_or(c, 2, "NewAbsoluteScale", cur_scale, WHAT)?;

    let triggers_refresh = if let Some(owner_ref) = owner {
        // Owner residency check (NEVER bypassed by HeadlessPresentation).
        require_resident(c.vm, owner_ref, "Owner", WHAT, RECORD)?;
        // Deferred-transform owner gate (NATIVE_ATTACH_MESH_TO_PICKUP.md §2.1, NATIVE_L13_INJURED_TAIL.md §5.2,
        // decision `2026-12-05-06` / PR #879 r2 refinement, and decision `2026-12-05-08`): ordinary live owners
        // (!bStatic && !bTickIsDisabled) and deleting owners (bDeleteMe) do not trigger the unread owner component
        // refresh and succeed without R3; only refresh-triggering branches are gated by R3.
        let (_, b_static) = read_bool(c.vm, owner_ref, "bStatic", WHAT)?;
        let (_, b_tick_disabled) = read_bool(c.vm, owner_ref, "bTickIsDisabled", WHAT)?;
        let (_, b_delete_me) = read_bool(c.vm, owner_ref, "bDeleteMe", WHAT)?;
        (b_static || b_tick_disabled) && !b_delete_me
    } else {
        attached
    };

    dry_run_write(c.vm, me, p_trans, &Value::Bool(new_trans), WHAT)?;
    dry_run_write(c.vm, me, p_rot, &Value::Bool(new_rot), WHAT)?;
    dry_run_write(c.vm, me, p_scale, &Value::Bool(new_scale), WHAT)?;
    dry_run_write(c.vm, me, p_needs_xform, &Value::Bool(true), WHAT)?;

    if triggers_refresh {
        if has_headless_presentation(c.vm) {
            c.vm.log.push(SET_ABSOLUTE_HEADLESS_LINE.to_string());
        } else {
            return Err(NotYet::not_ported(
                "PrimitiveComponent.SetAbsolute: attached/owned transform update",
                RECORD,
            )
            .into());
        }
    }

    c.vm.space.write(me, PropAddr::scalar(p_trans), Value::Bool(new_trans))?;
    c.vm.space
        .write(me, PropAddr::scalar(p_rot), Value::Bool(new_rot))
        .map_err(|e| after_writes(e.into()))?;
    c.vm.space
        .write(me, PropAddr::scalar(p_scale), Value::Bool(new_scale))
        .map_err(|e| after_writes(e.into()))?;
    c.vm.space
        .write(me, PropAddr::scalar(p_needs_xform), Value::Bool(true))
        .map_err(|e| after_writes(e.into()))?;
    Ok(Value::None)
}

// ---------------------------------------------------------------------------------------------------------------
// §5.3 PrimitiveComponent R3 reflected property setters (Approved Hub Ruling R3)
// ---------------------------------------------------------------------------------------------------------------

fn set_primitive_bool_r3(
    c: &mut NativeCall<'_>,
    what: &'static str,
    arg_label: &'static str,
    prop_name: &'static str,
    headless_line: &'static str,
) -> Result<Value, VmError> {
    let me = this(c, what)?;
    require_resident(c.vm, me, "receiver", what, RECORD)?;
    require_is_a(c.vm, me, "Engine.PrimitiveComponent", what)?;
    let val = req_arg_bool(c, 0, arg_label, what)?;
    let (prop, _) = read_bool(c.vm, me, prop_name, what)?;
    let next_val = Value::Bool(val);
    dry_run_write(c.vm, me, prop, &next_val, what)?;

    if !has_headless_presentation(c.vm) {
        return Err(NotYet::not_ported(
            format!("{what}: overridable setter scene-proxy reattach (headless presentation stand-in disabled)"),
            RECORD,
        )
        .into());
    }

    c.vm.log.push(headless_line.to_string());
    c.vm.space.write(me, PropAddr::scalar(prop), next_val)?;
    Ok(Value::None)
}

fn set_only_owner_see(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    set_primitive_bool_r3(
        c,
        "PrimitiveComponent.SetOnlyOwnerSee",
        "bNewOnlyOwnerSee",
        "bOnlyOwnerSee",
        SET_ONLY_OWNER_SEE_HEADLESS_LINE,
    )
}

fn set_ignore_owner_hidden(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    set_primitive_bool_r3(
        c,
        "PrimitiveComponent.SetIgnoreOwnerHidden",
        "bNewIgnoreOwnerHidden",
        "bIgnoreOwnerHidden",
        SET_IGNORE_OWNER_HIDDEN_HEADLESS_LINE,
    )
}

fn set_in_world_foreground(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    set_primitive_bool_r3(
        c,
        "PrimitiveComponent.SetInWorldForeground",
        "NewInWorldForegroundState",
        "bInWorldForeground",
        SET_IN_WORLD_FOREGROUND_HEADLESS_LINE,
    )
}

fn set_depth_priority_group(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "PrimitiveComponent.SetDepthPriorityGroup";
    let me = this(c, WHAT)?;
    require_resident(c.vm, me, "receiver", WHAT, RECORD)?;
    require_is_a(c.vm, me, "Engine.PrimitiveComponent", WHAT)?;
    let dpg = req_arg_byte(c, 0, "NewDepthPriorityGroup", WHAT)?;
    let (prop, _, _) = read_byte(c.vm, me, "DepthPriorityGroup", WHAT)?;
    let next_val = Value::Byte(dpg);
    dry_run_write(c.vm, me, prop, &next_val, WHAT)?;

    if !has_headless_presentation(c.vm) {
        return Err(NotYet::not_ported(
            "PrimitiveComponent.SetDepthPriorityGroup: overridable setter scene-proxy reattach (headless presentation stand-in disabled)",
            RECORD,
        )
        .into());
    }

    c.vm.log.push(SET_DEPTH_PRIORITY_GROUP_HEADLESS_LINE.to_string());
    c.vm.space.write(me, PropAddr::scalar(prop), next_val)?;
    Ok(Value::None)
}

// ---------------------------------------------------------------------------------------------------------------
// §5.4 & §5.5 ParticleSystemComponent.SetMaterialParameter & SetFloatParameter
// ---------------------------------------------------------------------------------------------------------------

fn validate_psc_param_struct(
    vm: &Vm,
    inner: &PropKind,
    value_field: &str,
    want_material: bool,
    enum_variant: &str,
    enum_default: u8,
    what: &str,
) -> Result<u8, VmError> {
    let PropKind::Struct(sid) = inner else {
        return Err(script_err(what, "InstanceParameters: expected array of structs"));
    };
    let (_, d_name) = struct_field_info(vm, *sid, "Name", what)?;
    if !matches!(d_name.kind, PropKind::Name) {
        return Err(script_err(what, "ParticleSysParam.Name: expected name"));
    }
    let (_, d_type) = struct_field_info(vm, *sid, "ParamType", what)?;
    if !matches!(d_type.kind, PropKind::Byte { .. }) {
        return Err(script_err(what, "ParticleSysParam.ParamType: expected byte"));
    }
    let (_, d_val) = struct_field_info(vm, *sid, value_field, what)?;
    let kind_ok = if want_material {
        matches!(d_val.kind, PropKind::Object { .. })
    } else {
        matches!(d_val.kind, PropKind::Float)
    };
    if !kind_ok {
        return Err(script_err(
            what,
            format!("ParticleSysParam.{value_field}: unexpected property kind"),
        ));
    }
    resolve_enum_byte(vm, &d_type.kind, enum_variant, enum_default, what)
}

fn set_material_parameter(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "ParticleSystemComponent.SetMaterialParameter";
    let me = this(c, WHAT)?;
    require_resident(c.vm, me, "receiver", WHAT, RECORD)?;
    require_is_a(c.vm, me, "Engine.ParticleSystemComponent", WHAT)?;
    let param_name = req_arg_name(c, 0, "ParameterName", WHAT)?;
    if !c.has(1) {
        return Err(script_err(WHAT, "missing Param argument"));
    }
    let mat = opt_arg_obj(c, 1, "Param", WHAT)?;
    if let Some(m) = mat
        && c.vm.space.classes.by_path("Engine.MaterialInterface").is_some()
        && !is_a_loaded(c.vm, m, "Engine.MaterialInterface")?
    {
        return Err(script_err(WHAT, "Param is not an Engine.MaterialInterface"));
    }

    if is_none_name(c.vm, param_name) {
        return Ok(Value::None);
    }

    let (p_params, inner, mut params) = read_array(c.vm, me, "InstanceParameters", WHAT)?;
    let pspt_material = validate_psc_param_struct(
        c.vm,
        &inner,
        "Material",
        true,
        "PSPT_Material",
        PSPT_MATERIAL_DEFAULT,
        WHAT,
    )?;
    let (p_dirty, _) = read_bool(c.vm, me, "bIsViewRelevanceDirty", WHAT)?;

    let mut matched_idx = None;
    for (i, entry) in params.iter().enumerate() {
        let (n_val, _) = struct_get(c.vm, entry, "Name", WHAT)?;
        let Value::Name(n) = *n_val else {
            return Err(script_err(WHAT, "ParticleSysParam.Name: expected name value"));
        };
        let ty = s_byte(c.vm, entry, "ParamType", WHAT)?;
        let (m_val, _) = struct_get(c.vm, entry, "Material", WHAT)?;
        if !matches!(m_val, Value::Object(_) | Value::Interface(_) | Value::None) {
            return Err(script_err(WHAT, "ParticleSysParam.Material: expected object value"));
        }
        if matched_idx.is_none() && n == param_name && ty == pspt_material {
            matched_idx = Some(i);
        }
    }

    let dirty = match matched_idx {
        Some(i) => {
            let (old_val, _) = struct_get(c.vm, &params[i], "Material", WHAT)?;
            let old_mat = match old_val {
                Value::Object(o) | Value::Interface(o) => *o,
                Value::None => None,
                _ => None,
            };
            params[i] = struct_set_fields(c.vm, &params[i], &[("Material", Value::Object(mat))], WHAT)?;
            old_mat != mat
        }
        None => {
            let zero = c.vm.space.classes.zero_value(&inner);
            let entry = struct_set_fields(
                c.vm,
                &zero,
                &[
                    ("Name", Value::Name(param_name)),
                    ("ParamType", Value::Byte(pspt_material)),
                    ("Material", Value::Object(mat)),
                ],
                WHAT,
            )?;
            params.push(entry);
            mat.is_some()
        }
    };

    let next_params = Value::array(params);
    dry_run_write(c.vm, me, p_params, &next_params, WHAT)?;
    dry_run_write(c.vm, me, p_dirty, &Value::Bool(dirty), WHAT)?;

    c.vm.space.write(me, PropAddr::scalar(p_params), next_params)?;
    c.vm.space
        .write(me, PropAddr::scalar(p_dirty), Value::Bool(dirty))
        .map_err(|e| after_writes(e.into()))?;
    Ok(Value::None)
}

fn set_float_parameter(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "ParticleSystemComponent.SetFloatParameter";
    let me = this(c, WHAT)?;
    require_resident(c.vm, me, "receiver", WHAT, RECORD)?;
    require_is_a(c.vm, me, "Engine.ParticleSystemComponent", WHAT)?;
    let param_name = req_arg_name(c, 0, "ParameterName", WHAT)?;
    let param_val = req_arg_finite_float(c, 1, "Param", WHAT)?;

    // Classify Template name load-free from the heap object's own FName (never triggers a store load!).
    let (_, template) = read_obj(c.vm, me, "Template", WHAT)?;
    let is_down_state_screen = match template {
        Some(t) => {
            let name_id = c.vm.space.heap.get(t)?.name;
            c.vm.space.names.text(name_id).eq_ignore_ascii_case("Part_DownState_Screen")
        }
        None => false,
    };

    // Validate InstanceParameters schema and plan the update BEFORE checking R3 so schema errors are never masked.
    let (p_params, inner, mut params) = read_array(c.vm, me, "InstanceParameters", WHAT)?;
    let pspt_scalar = validate_psc_param_struct(
        c.vm,
        &inner,
        "Scalar",
        false,
        "PSPT_Scalar",
        PSPT_SCALAR_DEFAULT,
        WHAT,
    )?;

    let planned_params = if is_none_name(c.vm, param_name) {
        None
    } else {
        let mut matched_idx = None;
        for (i, entry) in params.iter().enumerate() {
            let (n_val, _) = struct_get(c.vm, entry, "Name", WHAT)?;
            let Value::Name(n) = *n_val else {
                return Err(script_err(WHAT, "ParticleSysParam.Name: expected name value"));
            };
            let ty = s_byte(c.vm, entry, "ParamType", WHAT)?;
            let (s_val, _) = struct_get(c.vm, entry, "Scalar", WHAT)?;
            if !matches!(s_val, Value::Float(_)) {
                return Err(script_err(WHAT, "ParticleSysParam.Scalar: expected float value"));
            }
            if matched_idx.is_none() && n == param_name && ty == pspt_scalar {
                matched_idx = Some(i);
            }
        }
        match matched_idx {
            Some(i) => {
                params[i] = struct_set_fields(c.vm, &params[i], &[("Scalar", Value::Float(param_val))], WHAT)?;
            }
            None => {
                let zero = c.vm.space.classes.zero_value(&inner);
                let entry = struct_set_fields(
                    c.vm,
                    &zero,
                    &[
                        ("Name", Value::Name(param_name)),
                        ("ParamType", Value::Byte(pspt_scalar)),
                        ("Scalar", Value::Float(param_val)),
                    ],
                    WHAT,
                )?;
                params.push(entry);
            }
        }
        let next = Value::array(params);
        dry_run_write(c.vm, me, p_params, &next, WHAT)?;
        Some(next)
    };

    if is_down_state_screen {
        if !has_headless_presentation(c.vm) {
            return Err(NotYet::not_ported(
                "ParticleSystemComponent.SetFloatParameter: Part_DownState_Screen emitter-distribution lifetime clamp",
                RECORD,
            )
            .into());
        }
        c.vm.log.push(SET_FLOAT_DOWN_STATE_HEADLESS_LINE.to_string());
    }

    if let Some(next) = planned_params {
        c.vm.space.write(me, PropAddr::scalar(p_params), next)?;
    }
    Ok(Value::None)
}

// ---------------------------------------------------------------------------------------------------------------
// Cross-crate wired natives (already documented in NATIVE_*.md)
// ---------------------------------------------------------------------------------------------------------------

/// Whether `obj` is resident in memory (not unloaded, not failed, and slots match its layout).
fn is_resident(vm: &Vm, obj: ObjRef) -> Result<bool, VmError> {
    let x = vm.space.heap.get(obj)?;
    let short = vm
        .space
        .classes
        .get_layout(x.class)
        .is_some_and(|l| x.slots.len() < l.slot_count() as usize);
    Ok(!(vm.defs.is_unloaded(&vm.space, obj) || vm.defs.is_failed(&vm.space, obj) || short))
}

/// Validates an optional scalar bool property on `obj` when declared (write-free dry-run with `next_val`).
/// Returns `Ok(None)` if the property is not declared on `obj`'s class, `Ok(Some(prop_id))` when declared as a
/// scalar `BoolProperty` passing `dry_run_write`, or `Err(VmError::Script)` if declared with the wrong type/dim.
fn optional_bool_prop_write_plan(
    vm: &Vm,
    obj: ObjRef,
    name: &str,
    next_val: bool,
    what: &str,
) -> Result<Option<PropId>, VmError> {
    let class = vm.space.heap.get(obj)?.class;
    let Some(prop) = vm.space.prop(class, name) else {
        return Ok(None);
    };
    let decl = vm
        .space
        .classes
        .decl(prop)
        .ok_or_else(|| script_err(what, format!("property {name} has no declaration")))?;
    if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Bool) {
        return Err(script_err(
            what,
            format!("{name}: expected scalar bool property (array_dim == 1)"),
        ));
    }
    dry_run_write(vm, obj, prop, &Value::Bool(next_val), what)?;
    Ok(Some(prop))
}

/// `Engine.ParticleSystemComponent.SetTemplate(ParticleSystem NewTemplate)` (`NATIVE_PARTICLE_ACTIVATION.md` §2;
/// Approved Hub Ruling L14-R4 under `HeadlessPresentation` in `ParityMode::Off`, independent of
/// `ParticleEngineFlags`, UNVERIFIED).
fn psc_set_template_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "ParticleSystemComponent.SetTemplate";
    let me = this(c, WHAT)?;
    require_is_a(c.vm, me, "Engine.ParticleSystemComponent", WHAT)?;
    if !c.has(0) {
        return Err(script_err(WHAT, "missing NewTemplate argument"));
    }
    let new_template = opt_arg_obj(c, 0, "NewTemplate", WHAT)?;
    if c.vm.parity == ParityMode::Off && has_headless_presentation(c.vm) {
        require_resident(c.vm, me, "receiver", WHAT, RECORD)?;
        if let Some(tpl) = new_template
            && is_resident(c.vm, tpl)?
            && !is_a_loaded(c.vm, tpl, "Engine.ParticleSystem")?
        {
            return Err(script_err(WHAT, "NewTemplate: expected Engine.ParticleSystem"));
        }
        let (p_template, decl_template) = scalar_prop(c.vm, me, "Template", WHAT)?;
        match decl_template.kind {
            PropKind::Object { class: expected_cls } => {
                if let Some(psys_cls) = c.vm.space.classes.by_path("Engine.ParticleSystem")
                    && !c.vm.space.classes.is_child_of(psys_cls, expected_cls)
                {
                    return Err(script_err(
                        WHAT,
                        "Template: declared object class is incompatible with Engine.ParticleSystem",
                    ));
                }
            }
            _ => {
                return Err(script_err(WHAT, "Template: expected object property"));
            }
        }
        let next_tpl = Value::Object(new_template);
        dry_run_write(c.vm, me, p_template, &next_tpl, WHAT)?;
        let opt_dirty = optional_bool_prop_write_plan(c.vm, me, "bIsViewRelevanceDirty", true, WHAT)?;
        c.vm.space.write(me, PropAddr::scalar(p_template), next_tpl)?;
        if let Some(p_dirty) = opt_dirty {
            c.vm.space
                .write(me, PropAddr::scalar(p_dirty), Value::Bool(true))
                .map_err(|e| after_writes(e.into()))?;
        }
        c.vm.log.push(SET_TEMPLATE_HEADLESS_LINE.to_string());
        return Ok(Value::None);
    }
    run_set_template(c.vm, me, new_template)?;
    Ok(Value::None)
}

/// `Engine.ParticleSystemComponent.ActivateSystem(optional bool bFlagAsJustAttached)` (`NATIVE_PARTICLE_ACTIVATION.md`
/// §3; Approved Hub Ruling L14-R4 under `HeadlessPresentation` in `ParityMode::Off`, independent of
/// `ParticleEngineFlags`, UNVERIFIED).
fn psc_activate_system_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "ParticleSystemComponent.ActivateSystem";
    let me = this(c, WHAT)?;
    require_is_a(c.vm, me, "Engine.ParticleSystemComponent", WHAT)?;
    let flag_just_attached = opt_arg_bool_or(c, 0, "bFlagAsJustAttached", false, WHAT)?;
    if c.vm.parity == ParityMode::Off && has_headless_presentation(c.vm) {
        require_resident(c.vm, me, "receiver", WHAT, RECORD)?;
        let mut planned: Vec<(PropId, bool)> = Vec::with_capacity(5);
        for (name, val) in [
            ("bIsActive", true),
            ("bSuppressSpawning", false),
            ("bWasDeactivated", false),
            ("bWasCompleted", false),
        ] {
            if let Some(prop) = optional_bool_prop_write_plan(c.vm, me, name, val, WHAT)? {
                planned.push((prop, val));
            }
        }
        if flag_just_attached
            && let Some(prop) = optional_bool_prop_write_plan(c.vm, me, "bJustAttached", true, WHAT)?
        {
            planned.push((prop, true));
        }
        for (idx, (prop, val)) in planned.into_iter().enumerate() {
            let res = c.vm.space.write(me, PropAddr::scalar(prop), Value::Bool(val));
            if let Err(e) = res {
                return Err(if idx > 0 { after_writes(e.into()) } else { e.into() });
            }
        }
        c.vm.log.push(ACTIVATE_SYSTEM_HEADLESS_LINE.to_string());
        return Ok(Value::None);
    }
    run_activate_system(c.vm, me, flag_just_attached)?;
    Ok(Value::None)
}

/// Refuses write-free with `NotRead` whenever a declared property on `obj` (including cooked archetype/CDO skips,
/// skipped nested struct fields inside `obj`'s property, or effective per-slot taints inherited through runtime
/// copies/templates, unless subsequently cleared by a whole-property write) was skipped during decode so a skipped tag
/// can never silently fall back to its default `None`/`0` and authorize a local removal.
fn ensure_not_skipped(vm: &Vm, obj: ObjRef, name: &str, what: &str) -> Result<(), VmError> {
    let cls = vm.space.heap.get(obj)?.class;
    let Some(prop) = vm.space.prop(cls, name) else {
        return Ok(());
    };
    if vm.defs.is_skipped_or_inherited(&vm.space, obj, prop) {
        return Err(NotYet::not_read(
            format!("{what}: {name} was skipped when decoded"),
            RECORD_FORCE_REMOVE_TARGET,
        )
        .into());
    }
    Ok(())
}

/// Reads an optional object/interface property if declared on `obj`, checking residency and skipped-tag status
/// load-free before trusting a default `None`.
fn read_opt_obj_checked(
    vm: &Vm,
    obj: ObjRef,
    name: &str,
    label: &str,
    what: &str,
) -> Result<Option<ObjRef>, VmError> {
    let cls = vm.space.heap.get(obj)?.class;
    if vm.space.prop(cls, name).is_none() {
        return Ok(None);
    }
    require_resident(vm, obj, label, what, RECORD_FORCE_REMOVE_TARGET)?;
    ensure_not_skipped(vm, obj, name, what)?;
    Ok(read_obj_or_iface(vm, obj, name, what)?.1)
}

/// Resolves `opp_index` through the world's reflected `GearboxGlobals.ThePopulationMaster.OpportunityList` table
/// strictly load-free (matching `ow-world`'s `WorldQuery::globals()` lookup and checking residency/skipped tags).
fn world_population_opportunity(vm: &Vm, opp_index: i32, what: &str) -> Result<Option<ObjRef>, VmError> {
    if opp_index < 0 {
        return Ok(None);
    }
    let Some(q) = vm.service::<WorldQuery>() else {
        return Ok(None);
    };
    let Some(globals) = q.try_borrow().map_err(|_| VmError::ServiceBorrowed("WorldQuery"))?.globals() else {
        return Ok(None);
    };
    let Some(pm) = read_opt_obj_checked(vm, globals, "ThePopulationMaster", "GearboxGlobals", what)? else {
        return Ok(None);
    };
    let pm_cls = vm.space.heap.get(pm)?.class;
    if vm.space.prop(pm_cls, "OpportunityList").is_none() {
        return Ok(None);
    }
    require_resident(vm, pm, "ThePopulationMaster", what, RECORD_FORCE_REMOVE_TARGET)?;
    ensure_not_skipped(vm, pm, "OpportunityList", what)?;
    let (_, _, entries) = read_array(vm, pm, "OpportunityList", what)?;
    let Some(entry) = entries.get(opp_index as usize) else {
        return Ok(None);
    };
    match entry {
        Value::Struct(sv) => {
            let Some(layout) = vm.space.classes.struct_layout(sv.ty) else {
                return Err(NotYet::not_read(
                    format!("{what}: PopulationMaster.OpportunityList element struct has no layout"),
                    RECORD_FORCE_REMOVE_TARGET,
                )
                .into());
            };
            let Some((slot_idx, decl)) = vm
                .space
                .names
                .find("LoadedOpportunity")
                .and_then(|n| layout.field(n))
            else {
                return Err(NotYet::not_read(
                    format!("{what}: PopulationMaster.OpportunityList element struct lacks LoadedOpportunity"),
                    RECORD_FORCE_REMOVE_TARGET,
                )
                .into());
            };
            if decl.array_dim != 1 {
                return Err(script_err(
                    what,
                    "OpportunityList.LoadedOpportunity: expected scalar property",
                ));
            }
            match sv.fields.get(slot_idx as usize) {
                Some(Value::Object(o) | Value::Interface(o)) => Ok(*o),
                Some(Value::None) => Ok(None),
                Some(other) => Err(script_err(
                    what,
                    format!(
                        "OpportunityList.LoadedOpportunity: expected object, found {}",
                        other.kind_name()
                    ),
                )),
                None => Err(NotYet::not_read(
                    format!("{what}: PopulationMaster.OpportunityList element missing LoadedOpportunity slot"),
                    RECORD_FORCE_REMOVE_TARGET,
                )
                .into()),
            }
        }
        Value::Object(Some(o)) | Value::Interface(Some(o)) => {
            let o_cls = vm.space.heap.get(*o)?.class;
            if vm.space.prop(o_cls, "LoadedOpportunity").is_some() {
                read_opt_obj_checked(vm, *o, "LoadedOpportunity", "PopulationOpportunityTracker", what)
            } else {
                Ok(Some(*o))
            }
        }
        Value::Object(None) | Value::Interface(None) | Value::None => Ok(None),
        other => Err(NotYet::not_read(
            format!(
                "{what}: unsupported PopulationMaster.OpportunityList element ({})",
                other.kind_name()
            ),
            RECORD_FORCE_REMOVE_TARGET,
        )
        .into()),
    }
}

/// Inspects a den (`MyDen`, `PopulationOpportunityDen`, or `PopulationMaster` opportunity) for a parent AI component
/// distinct from `me`: either the den's own `AIComponent` / `MyAIComponent` / `DenAIComponent` or its
/// `ParentEncounter`'s component. Load-free and write-free; checks residency and skipped tags on declared fields.
fn den_parent_ai(vm: &Vm, den: ObjRef, me: ObjRef, what: &str) -> Result<Option<ObjRef>, VmError> {
    for comp_prop in ["AIComponent", "MyAIComponent", "DenAIComponent"] {
        if let Some(den_ai) = read_opt_obj_checked(vm, den, comp_prop, "PopulationOpportunityDen", what)?
            && den_ai != me
        {
            return Ok(Some(den_ai));
        }
    }
    if let Some(enc) = read_opt_obj_checked(vm, den, "ParentEncounter", "PopulationOpportunityDen", what)? {
        for comp_prop in ["AIComponent", "MyAIComponent", "DenAIComponent"] {
            if let Some(enc_ai) = read_opt_obj_checked(vm, enc, comp_prop, "ParentEncounter", what)?
                && enc_ai != me
            {
                return Ok(Some(enc_ai));
            }
        }
    }
    Ok(None)
}

/// Load-free, write-free check for whether `me` (`AIComponent` / `WillowAIComponent` / `WillowAIDenComponent`) has a
/// parent AI component (`GetParentComponent()`, `NATIVE_ADD_HIT_LOCATION.md` §3.2; UNVERIFIED).
///
/// Inspects declared cooked linkage fields (`ParentDenAI`, `ParentComponent`, `MyBlackboard`, `SpawnParent`, `MyDen`,
/// `Outer`, and bounded cycle-refusing `AI` / `MyWillowMind` / `Owner` chains including `PopulationOpportunityIndex` ->
/// reflected `GearboxGlobals.ThePopulationMaster.OpportunityList` and `PopulationMaster` service ->
/// `PopulationOpportunityDen`, non-den ancestor `AIComponent`s distinct from `me`, and `ParentEncounter` ->
/// `AIComponent`), checking residency and skipped tags whenever a declared field is read.
fn ai_parent_component(vm: &Vm, me: ObjRef, what: &str) -> Result<Option<ObjRef>, VmError> {
    const MAX_OWNER_HOPS: usize = 16;

    // 1. Direct parent component fields (`WillowAIDenComponent.ParentDenAI`, `ParentComponent`, `SpawnParent`).
    //    `MyBlackboard` is intentionally NOT treated as a parent-delegation trigger (it is bound on standalone
    //    initialized Willow AI components too; NATIVE_AI_AWARENESS.md:223).
    for field_name in ["ParentDenAI", "ParentComponent"] {
        if let Some(parent_ai) = read_opt_obj_checked(vm, me, field_name, "receiver", what)? {
            if parent_ai == me {
                return Err(script_err(what, format!("{field_name} self-cycle")));
            }
            return Ok(Some(parent_ai));
        }
    }
    if let Some(parent_ref) = read_opt_obj_checked(vm, me, "SpawnParent", "receiver", what)?
        && parent_ref != me
    {
        return Ok(Some(parent_ref));
    }

    // 2. WillowAIComponent.MyDen -> Den.AIComponent or Den.ParentEncounter.AIComponent (when distinct from `me`).
    if let Some(den) = read_opt_obj_checked(vm, me, "MyDen", "receiver", what)?
        && let Some(parent_ai) = den_parent_ai(vm, den, me, what)?
    {
        return Ok(Some(parent_ai));
    }

    // 3. Direct Outer pointing to a parent AIComponent or PopulationOpportunityDen.
    if let Some(outer) = vm.space.heap.get(me)?.outer
        && outer != me
    {
        if is_a_loaded(vm, outer, "GearboxFramework.AIComponent")? {
            return Ok(Some(outer));
        }
        if is_a_loaded(vm, outer, "WillowGame.PopulationOpportunityDen")?
            && let Some(parent_ai) = den_parent_ai(vm, outer, me, what)?
        {
            return Ok(Some(parent_ai));
        }
    }

    // 4. Owning AI / Mind / Den via AIComponent.AI, WillowAIComponent.MyWillowMind, or ActorComponent.Owner,
    //    walking bounded `Owner` chains (refusing cycles), non-den ancestor `AIComponent`s, and `PopulationMaster`
    //    opportunity links (reflected `GearboxGlobals.ThePopulationMaster.OpportunityList` plus Rust service).
    let mut owners: Vec<ObjRef> = Vec::new();
    for field_name in ["AI", "MyWillowMind", "Owner"] {
        if let Some(owner) = read_opt_obj_checked(vm, me, field_name, "receiver", what)?
            && !owners.contains(&owner)
        {
            owners.push(owner);
        }
    }

    let master = vm.service::<PopulationMaster>();
    for owner in owners {
        let mut visited: DetSet<ObjRef> = DetSet::new();
        visited.insert(me);
        let mut cursor = Some(owner);
        let mut hops = 0usize;
        while let Some(cur) = cursor {
            if !visited.insert(cur) {
                return Err(NotYet::not_read(
                    "AIComponent.ForceRemoveTarget: cyclic Owner chain while checking parent AI component",
                    RECORD_FORCE_REMOVE_TARGET,
                )
                .into());
            }
            hops += 1;
            if hops > MAX_OWNER_HOPS {
                return Err(NotYet::not_read(
                    "AIComponent.ForceRemoveTarget: Owner chain depth exceeded while checking parent AI component",
                    RECORD_FORCE_REMOVE_TARGET,
                )
                .into());
            }

            if is_a_loaded(vm, cur, "GearboxFramework.AIComponent")? {
                return Ok(Some(cur));
            }
            if is_a_loaded(vm, cur, "WillowGame.PopulationOpportunityDen")?
                && let Some(parent_ai) = den_parent_ai(vm, cur, me, what)?
            {
                return Ok(Some(parent_ai));
            }

            // Distinct AIComponent held by any non-den ancestor (e.g., child mind -> Owner -> parent GearboxMind).
            for comp_prop in ["AIComponent", "MyAIComponent", "DenAIComponent"] {
                if let Some(comp) = read_opt_obj_checked(vm, cur, comp_prop, "AI owner", what)?
                    && comp != me
                {
                    return Ok(Some(comp));
                }
            }
            for parent_prop in ["ParentDenAI", "ParentComponent", "SpawnParent"] {
                if let Some(parent) = read_opt_obj_checked(vm, cur, parent_prop, "AI owner", what)?
                    && parent != cur
                    && parent != me
                {
                    return Ok(Some(parent));
                }
            }

            let cur_cls = vm.space.heap.get(cur)?.class;

            // 4a. Direct owning GearboxMind / WillowMind -> PopulationOpportunityIndex -> reflected
            //     `GearboxGlobals.ThePopulationMaster.OpportunityList` (and Rust `PopulationMaster` service) -> Den.
            if hops == 1 && vm.space.prop(cur_cls, "PopulationOpportunityIndex").is_some() {
                require_resident(vm, cur, "AI owner", what, RECORD_FORCE_REMOVE_TARGET)?;
                ensure_not_skipped(vm, cur, "PopulationOpportunityIndex", what)?;
                let (_, opp_index) = read_int(vm, cur, "PopulationOpportunityIndex", what)?;
                let mut candidates: Vec<ObjRef> = Vec::new();
                if let Some(opp_ref) = world_population_opportunity(vm, opp_index, what)? {
                    candidates.push(opp_ref);
                }
                if let Some(ref master_svc) = master
                    && let Some(opp_ref) = master_svc
                        .try_borrow()
                        .map_err(|_| VmError::ServiceBorrowed("PopulationMaster"))?
                        .get_opportunity(opp_index)
                    && !candidates.contains(&opp_ref)
                {
                    candidates.push(opp_ref);
                }
                for opp_ref in candidates {
                    if is_a_loaded(vm, opp_ref, "GearboxFramework.AIComponent")? && opp_ref != me {
                        return Ok(Some(opp_ref));
                    }
                    if is_a_loaded(vm, opp_ref, "WillowGame.PopulationOpportunityDen")?
                        && let Some(parent_ai) = den_parent_ai(vm, opp_ref, me, what)?
                    {
                        return Ok(Some(parent_ai));
                    }
                }
            }

            // 4b. Ancestor declaring MyDen (e.g., Mind -> Den).
            if let Some(den) = read_opt_obj_checked(vm, cur, "MyDen", "AI owner", what)?
                && let Some(parent_ai) = den_parent_ai(vm, den, me, what)?
            {
                return Ok(Some(parent_ai));
            }

            // 4c. Advance along declared Owner chain (e.g., WillowMind.Owner -> parent Mind or Den).
            if vm.space.prop(cur_cls, "Owner").is_some() {
                cursor = read_opt_obj_checked(vm, cur, "Owner", "AI owner", what)?;
            } else {
                break;
            }
        }
    }

    Ok(None)
}

/// Checks load-free whether `GearboxGlobals.TheAIFactory` is present (`Some`) in the world
/// (`NATIVE_ADD_HIT_LOCATION.md` §3.2; UNVERIFIED). Refuses write-free if `TheAIFactory` was skipped on decode.
fn has_ai_factory(vm: &Vm, what: &str) -> Result<bool, VmError> {
    let Some(q) = vm.service::<WorldQuery>() else {
        return Ok(false);
    };
    let Some(globals) = q.try_borrow().map_err(|_| VmError::ServiceBorrowed("WorldQuery"))?.globals() else {
        return Ok(false);
    };
    Ok(read_opt_obj_checked(vm, globals, "TheAIFactory", "GearboxGlobals", what)?.is_some())
}

/// `GearboxFramework.AIComponent.ForceRemoveTarget(Actor Target)` (`NATIVE_ADD_HIT_LOCATION.md` §3.2 &
/// `NATIVE_AI_MELEE.md`; **UNVERIFIED** in game).
///
/// Reconciled `ParityMode::Off` contract:
/// 1. Parent delegation (`GetParentComponent()`) takes precedence over local no-match: when a parent AI component is
///    present, refuse write-free with typed `NotRead` even if `Target` is `None` or has no local match.
/// 2. On a standalone AI component (no parent):
///    - `Target == None` -> exact write-free no-op;
///    - `CurrentTarget == Some(Target)` -> refuse write-free with typed `NotRead` (active-target teardown, including
///      when `Targets` has no matching entry);
///    - scan `Targets` in order for the first non-`None` `MindTargetInfo` whose `Target` matches; if none matches ->
///      exact write-free no-op;
///    - when a matching `MindTargetInfo` exists (with `CurrentTarget != Some(Target)`):
///      - require `Target` to be a resident, unmounted `WillowGame.WillowPlayerPawn` with no vehicle/occupant transfer
///        and no non-`None` `Targetable` replacement interface (else refuse write-free with typed `NotRead`);
///      - require `GearboxGlobals.TheAIFactory` to be absent and not skipped (else refuse write-free with typed `NotRead`);
///      - dry-run and remove that matching entry from `Targets`.
fn ai_force_remove_target(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "AIComponent.ForceRemoveTarget";
    let me = this(c, WHAT)?;
    require_resident(c.vm, me, "receiver", WHAT, RECORD_FORCE_REMOVE_TARGET)?;
    require_is_a(c.vm, me, "GearboxFramework.AIComponent", WHAT)?;
    if !c.has(0) {
        return Err(script_err(WHAT, "missing Target argument"));
    }
    let target = opt_arg_obj(c, 0, "Target", WHAT)?;
    if let Some(t) = target
        && c.vm.space.classes.by_path("Engine.Actor").is_some()
        && !is_a_loaded(c.vm, t, "Engine.Actor")?
    {
        return Err(script_err(WHAT, "Target: expected an Engine.Actor"));
    }

    // Step 1: Parent delegation takes precedence over local no-match (NATIVE_ADD_HIT_LOCATION.md §3.2).
    if ai_parent_component(c.vm, me, WHAT)?.is_some() {
        return Err(NotYet::not_read(
            "AIComponent.ForceRemoveTarget: parent AI component delegation (GetParentComponent)",
            RECORD_FORCE_REMOVE_TARGET,
        )
        .into());
    }

    // Step 2: Standalone component local schema validation (`CurrentTarget`, `Targets`).
    // Keep declaration checks up front, and return early on `Target == None` BEFORE checking whether stored
    // `CurrentTarget` or `Targets` tags were skipped during decode (stored values are unused on a null target).
    let me_cls = c.vm.space.heap.get(me)?.class;
    let p_current = c
        .vm
        .space
        .prop(me_cls, "CurrentTarget")
        .ok_or_else(|| script_err(WHAT, "missing CurrentTarget property"))?;
    let Some(d_current) = c.vm.space.classes.decl(p_current) else {
        return Err(script_err(WHAT, "missing CurrentTarget declaration"));
    };
    if d_current.array_dim != 1 || !matches!(d_current.kind, PropKind::Object { .. }) {
        return Err(script_err(WHAT, "CurrentTarget: expected scalar object property"));
    }
    let p_targets = c
        .vm
        .space
        .prop(me_cls, "Targets")
        .ok_or_else(|| script_err(WHAT, "missing Targets property"))?;
    let Some(d_targets) = c.vm.space.classes.decl(p_targets) else {
        return Err(script_err(WHAT, "missing Targets declaration"));
    };
    if d_targets.array_dim != 1
        || !matches!(&d_targets.kind, PropKind::Array(inner) if matches!(**inner, PropKind::Object { .. }))
    {
        return Err(script_err(WHAT, "Targets: expected array of MindTargetInfo objects"));
    }
    let Some(wanted) = target else {
        return Ok(Value::None);
    };

    ensure_not_skipped(c.vm, me, "CurrentTarget", WHAT)?;
    ensure_not_skipped(c.vm, me, "Targets", WHAT)?;
    let (_, current_target) = read_obj(c.vm, me, "CurrentTarget", WHAT)?;
    let (p_targets, _, mut targets) = read_array(c.vm, me, "Targets", WHAT)?;

    // Step 3: Active `CurrentTarget` teardown remains unread (even when `Targets` has no matching entry).
    if current_target == Some(wanted) {
        return Err(NotYet::not_read(
            "AIComponent.ForceRemoveTarget: active CurrentTarget teardown (TargetRemoved and Target_Lost)",
            RECORD_FORCE_REMOVE_TARGET,
        )
        .into());
    }

    // Step 4: Scan `Targets` in order (`FindTargetInfo` without parent recursion) for the first matching entry.
    let mut first_match: Option<(usize, ObjRef)> = None;
    for (idx, entry) in targets.iter().enumerate() {
        let rec = match entry {
            Value::Object(o) | Value::Interface(o) => *o,
            Value::None => None,
            other => {
                return Err(script_err(
                    WHAT,
                    format!("Targets entry: expected object, found {}", other.kind_name()),
                ));
            }
        };
        let Some(rec_ref) = rec else {
            continue;
        };
        require_resident(c.vm, rec_ref, "MindTargetInfo", WHAT, RECORD_FORCE_REMOVE_TARGET)?;
        ensure_not_skipped(c.vm, rec_ref, "Target", WHAT)?;
        let (_, rec_target) = read_obj(c.vm, rec_ref, "Target", WHAT)?;
        if rec_target == Some(wanted) {
            first_match = Some((idx, rec_ref));
            break;
        }
    }

    let Some((match_idx, match_rec)) = first_match else {
        return Ok(Value::None);
    };

    // Step 5: OnTargetRemoved(Info) transfer gate — only an unmounted WillowPlayerPawn with no vehicle/occupant
    // transfer and no non-`None` `Targetable` replacement interface is a no-op here; all other cases retain typed
    // NotRead with zero writes (NATIVE_AI_AWARENESS.md:134, 365).
    if !is_a_loaded(c.vm, wanted, "WillowGame.WillowPlayerPawn")? {
        return Err(NotYet::not_read(
            "AIComponent.ForceRemoveTarget: OnTargetRemoved threat transfer for non-WillowPlayerPawn target",
            RECORD_FORCE_REMOVE_TARGET,
        )
        .into());
    }
    require_resident(c.vm, wanted, "Target", WHAT, RECORD_FORCE_REMOVE_TARGET)?;
    if read_opt_obj_checked(c.vm, wanted, "DrivenVehicle", "Target", WHAT)?.is_some() {
        return Err(NotYet::not_read(
            "AIComponent.ForceRemoveTarget: WillowAIComponent.OnTargetRemoved vehicle threat transfer",
            RECORD_FORCE_REMOVE_TARGET,
        )
        .into());
    }
    if let Some(base_actor) = read_opt_obj_checked(c.vm, wanted, "Base", "Target", WHAT)?
        && (is_a_loaded(c.vm, base_actor, "Engine.Vehicle")?
            || is_a_loaded(c.vm, base_actor, "WillowGame.WillowVehicleBase")?)
    {
        return Err(NotYet::not_read(
            "AIComponent.ForceRemoveTarget: WillowAIComponent.OnTargetRemoved mounted vehicle threat transfer",
            RECORD_FORCE_REMOVE_TARGET,
        )
        .into());
    }
    if read_opt_obj_checked(c.vm, match_rec, "Targetable", "MindTargetInfo", WHAT)?.is_some() {
        return Err(NotYet::not_read(
            "AIComponent.ForceRemoveTarget: WillowAIComponent.OnTargetRemoved unresolved Targetable replacement actor",
            RECORD_FORCE_REMOVE_TARGET,
        )
        .into());
    }

    // Step 6: GearboxGlobals.TheAIFactory pooling gate — retain NotRead when TheAIFactory is present or skipped.
    if has_ai_factory(c.vm, WHAT)? {
        return Err(NotYet::not_read(
            "AIComponent.ForceRemoveTarget: GearboxGlobals.TheAIFactory MindTargetInfo pool return",
            RECORD_FORCE_REMOVE_TARGET,
        )
        .into());
    }

    // Step 7: Preflight and commit removal of the first matching MindTargetInfo entry from `Targets`.
    targets.remove(match_idx);
    let next_targets = Value::array(targets);
    dry_run_write(c.vm, me, p_targets, &next_targets, WHAT)?;
    c.vm.space.write(me, PropAddr::scalar(p_targets), next_targets)?;
    Ok(Value::None)
}

/// `WillowGame.WillowPlayerController.PlayUIAkEvent(AkEvent Event)` (`NATIVE_SHIELD_PENETRATION_AND_SETLOCATION.md`
/// §5, hub ruling `2026-12-04-09`). Shares the exact same `HeadlessPresentation` rule (without loading `Event`) as
/// `WillowPlayerPawn.PlayUIAkEvent`.
fn play_ui_ak_event(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPlayerController.PlayUIAkEvent";
    let me = this(c, WHAT)?;
    require_resident(c.vm, me, "receiver", WHAT, RECORD_CONTROLLER_HELPERS)?;
    require_is_a(c.vm, me, "WillowGame.WillowPlayerController", WHAT)?;
    let event = crate::bleed_natives::req_opt_event_arg(c, WHAT)?;
    crate::bleed_natives::apply_play_ui_ak_event_presentation(c.vm, event)
}

/// `WillowGame.WillowPlayerController.GetHUDMovie() -> WillowHUDGFxMovie` (`NATIVE_CONTROLLER_HELPERS.md`).
fn get_hud_movie(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPlayerController.GetHUDMovie";
    let me = this(c, WHAT)?;
    require_resident(c.vm, me, "receiver", WHAT, RECORD_CONTROLLER_HELPERS)?;
    require_is_a(c.vm, me, "WillowGame.WillowPlayerController", WHAT)?;
    let (_, my_hud) = read_obj(c.vm, me, "myHUD", WHAT)?;
    let Some(hud_ref) = my_hud else {
        return Ok(Value::Object(None));
    };
    require_resident(c.vm, hud_ref, "myHUD", WHAT, RECORD_CONTROLLER_HELPERS)?;
    if !is_a_loaded(c.vm, hud_ref, "WillowGame.WillowHUD")? {
        return Ok(Value::Object(None));
    }
    let (_, movie) = read_obj(c.vm, hud_ref, "HUDMovie", WHAT)?;
    Ok(Value::Object(movie))
}

/// Shared routing service for `WillowPlayerController.GetHUDMovie` and `WillowPlayerController.PlayUIAkEvent` so
/// `ow-combat` and `ow-mission` share ONE binding owner regardless of registration order with zero shadows, while
/// keeping `ParityMode::Reference` and standalone `ow-mission` behavior unchanged (PR #881 r1 finding 3).
#[derive(Default)]
struct ControllerHelperRoutes {
    combat_active: bool,
    owned_hud: bool,
    owned_ak: bool,
    mission_hud: Option<NativeFn>,
    mission_ak: Option<NativeFn>,
}

impl std::fmt::Debug for ControllerHelperRoutes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ControllerHelperRoutes")
            .field("combat_active", &self.combat_active)
            .field("owned_hud", &self.owned_hud)
            .field("owned_ak", &self.owned_ak)
            .field("mission_hud", &self.mission_hud.is_some())
            .field("mission_ak", &self.mission_ak.is_some())
            .finish()
    }
}

fn ensure_controller_routes(vm: &mut Vm) -> Result<Rc<std::cell::RefCell<ControllerHelperRoutes>>, VmError> {
    match vm.service::<ControllerHelperRoutes>() {
        Some(svc) => Ok(svc),
        None => vm.add_service(ControllerHelperRoutes::default()),
    }
}

fn get_hud_movie_dispatch(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let (combat_active, mission_hud) = match c.vm.service::<ControllerHelperRoutes>() {
        Some(svc) => {
            let g = svc
                .try_borrow()
                .map_err(|_| VmError::ServiceBorrowed("ControllerHelperRoutes"))?;
            (g.combat_active, g.mission_hud.clone())
        }
        None => (false, None),
    };
    if c.vm.parity == ParityMode::Off && combat_active {
        return get_hud_movie(c);
    }
    match mission_hud {
        Some(body) => body(c),
        None => Err(NotYet::layer_absent(
            "WillowPlayerController.GetHUDMovie without combat or mission binding",
            "ow-mission bridge (route_controller_helpers)",
            RECORD_CONTROLLER_HELPERS,
        )
        .into()),
    }
}

fn play_ui_ak_event_dispatch(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let (combat_active, mission_ak) = match c.vm.service::<ControllerHelperRoutes>() {
        Some(svc) => {
            let g = svc
                .try_borrow()
                .map_err(|_| VmError::ServiceBorrowed("ControllerHelperRoutes"))?;
            (g.combat_active, g.mission_ak.clone())
        }
        None => (false, None),
    };
    if c.vm.parity == ParityMode::Off && combat_active {
        return play_ui_ak_event(c);
    }
    match mission_ak {
        Some(body) => body(c),
        None => Err(NotYet::layer_absent(
            "WillowPlayerController.PlayUIAkEvent without combat or mission binding",
            "ow-mission bridge (route_controller_helpers)",
            RECORD_CONTROLLER_HELPERS,
        )
        .into()),
    }
}

fn own_controller_helper(
    vm: &mut Vm,
    path: &'static str,
    dispatch: fn(&mut NativeCall<'_>) -> Result<Value, VmError>,
    required: bool,
) -> Result<bool, VmError> {
    let id = if required {
        vm.find_function(path)?
    } else {
        match vm.find_function(path) {
            Ok(id) => id,
            Err(_) => return Ok(false),
        }
    };
    let is_native = vm.function(id).is_some_and(|d| d.is_native());
    if !is_native {
        if required {
            return Err(script_err(path, format!("expected a native function: {path}")));
        }
        return Ok(false);
    }
    vm.register_native_for(id, Rc::new(dispatch))?;
    Ok(true)
}

/// Registers `ow-mission`'s `WillowPlayerController.GetHUDMovie` and `PlayUIAkEvent` bodies through this module's
/// single shared binding owner (PR #881 r1 finding 3). Both pack orders (`combat` first or `mission` first) compose
/// with zero duplicates and zero shadows; `ParityMode::Reference` and standalone `ow-mission` runs dispatch directly
/// to the mission bodies unchanged.
pub fn route_controller_helpers(vm: &mut Vm, mission_hud: NativeFn, mission_ak: NativeFn) -> Result<(), VmError> {
    let svc = ensure_controller_routes(vm)?;
    let (owned_hud, owned_ak) = {
        let mut g = svc
            .try_borrow_mut()
            .map_err(|_| VmError::ServiceBorrowed("ControllerHelperRoutes"))?;
        g.mission_hud = Some(mission_hud);
        g.mission_ak = Some(mission_ak);
        (g.owned_hud, g.owned_ak)
    };
    if !owned_hud && own_controller_helper(vm, GET_HUD_MOVIE, get_hud_movie_dispatch, true)? {
        svc.try_borrow_mut()
            .map_err(|_| VmError::ServiceBorrowed("ControllerHelperRoutes"))?
            .owned_hud = true;
    }
    if !owned_ak && own_controller_helper(vm, PLAY_UI_AK_EVENT, play_ui_ak_event_dispatch, true)? {
        svc.try_borrow_mut()
            .map_err(|_| VmError::ServiceBorrowed("ControllerHelperRoutes"))?
            .owned_ak = true;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------
// Registration (`ParityMode::Off` only; `ParityMode::Reference` binds nothing)
// ---------------------------------------------------------------------------------------------------------------

/// Registers all link 13 injured-state tail natives and cross-crate wiring in `ParityMode::Off` only.
/// `ParityMode::Reference` binds nothing and stays completely unchanged.
pub fn register(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    bind_fn(vm, SETUP_POST_PROCESS_OVERLAY, setup_post_process_overlay)?;
    bind_fn(vm, UPDATE_PLAYER_POST_PROCESS_OVERLAY, update_player_post_process_overlay)?;
    bind_fn(vm, TICK_POST_PROCESS_CHAIN_MODIFIERS, tick_post_process_chain_modifiers)?;
    bind_fn(vm, WEAPON_B_ZOOMED, weapon_b_zoomed)?;
    bind_fn(vm, SET_INSTANCE_DATA_OWNER_VISIBILITY, set_instance_data_owner_visibility)?;
    bind_fn(vm, UPDATE_INJURED_OVERRIDE_ANIM_NODE, update_injured_override_anim_node)?;
    bind_fn(vm, ON_PLAYER_EVENT, on_player_event)?;
    bind_fn(vm, INCREMENT_INT_STAT, increment_int_stat)?;
    bind_fn(vm, SET_TICK_GROUP, set_tick_group)?;
    bind_fn(vm, SET_ABSOLUTE, set_absolute)?;
    bind_fn(vm, SET_ONLY_OWNER_SEE, set_only_owner_see)?;
    bind_fn(vm, SET_IGNORE_OWNER_HIDDEN, set_ignore_owner_hidden)?;
    bind_fn(vm, SET_DEPTH_PRIORITY_GROUP, set_depth_priority_group)?;
    bind_fn(vm, SET_IN_WORLD_FOREGROUND, set_in_world_foreground)?;
    bind_fn(vm, SET_MATERIAL_PARAMETER, set_material_parameter)?;
    bind_fn(vm, SET_FLOAT_PARAMETER, set_float_parameter)?;

    // Single shared owner for `PrimitiveComponent.SetOwnerNoSee` (`ow_inventory::attach_mesh`), with R3
    // `HeadlessPresentation` policy attached dynamically so both pack orders work identically with zero shadows.
    install_owner_no_see_headless_policy(
        vm,
        OwnerNoSeeHeadlessPolicy {
            is_enabled: has_headless_presentation,
            log_line: SET_OWNER_NO_SEE_HEADLESS_LINE,
            disabled_record: RECORD,
        },
    )?;
    bind_engine_owner_no_see(vm)?;

    // Cross-crate wired natives (already read in NATIVE_*.md).
    bind_fn(vm, SET_TEMPLATE_PATH, psc_set_template_native)?;
    bind_fn(vm, ACTIVATE_SYSTEM_PATH, psc_activate_system_native)?;
    bind_fn(vm, FORCE_REMOVE_TARGET, ai_force_remove_target)?;

    // Single shared owner for `GetHUDMovie` and `PlayUIAkEvent` (composes cleanly with `ow-mission` in either order).
    let svc = ensure_controller_routes(vm)?;
    let (owned_hud, owned_ak) = {
        let mut g = svc
            .try_borrow_mut()
            .map_err(|_| VmError::ServiceBorrowed("ControllerHelperRoutes"))?;
        g.combat_active = true;
        (g.owned_hud, g.owned_ak)
    };
    if !owned_hud && own_controller_helper(vm, GET_HUD_MOVIE, get_hud_movie_dispatch, false)? {
        svc.try_borrow_mut()
            .map_err(|_| VmError::ServiceBorrowed("ControllerHelperRoutes"))?
            .owned_hud = true;
    }
    if !owned_ak && own_controller_helper(vm, PLAY_UI_AK_EVENT, play_ui_ak_event_dispatch, false)? {
        svc.try_borrow_mut()
            .map_err(|_| VmError::ServiceBorrowed("ControllerHelperRoutes"))?
            .owned_ak = true;
    }

    Ok(())
}

#[cfg(test)]
#[path = "l13_injured_tail_tests.rs"]
mod tests;
