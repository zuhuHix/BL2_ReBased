//! Owner: lane IMPL-INITIALIZE-BEHAVIOR-PROVIDERS, extended by lane IMPL-BEHAVIOR-PASS2-AND-PAWN-PROVIDERS
//! (decision `2026-12-05-01`). `WillowPawn.InitializeBehaviorProviders()`, `WillowAIPawn.InitializeBehaviorProviders()`,
//! and `BehaviorKernel.ProcessReplicatedBehaviorConsumerState()` in `ParityMode::Off`, bound by the kernel pack
//! ([`super::Pack`]). AI-assisted (Claude Code; Antigravity / Gemini 4 Neon).
//!
//! **Clean room.** Implemented from:
//! - `docs/verification/NATIVE_INITIALIZE_BEHAVIOR_PROVIDERS.md` section 2 (#740, decision `2026-11-25-75`), and
//! - `docs/verification/NATIVE_BEHAVIOR_KERNEL_PASS2_AND_INSTANCEDATA.md` section 4 (#870, decision `2026-12-04-48`)
//! alone; this lane did not read the executable, `local/analysis/`, Ghidra or REA output. **Every rule is UNVERIFIED
//! in the running game.** Reference binds nothing (the stub policy answers).
//!
//! **The preflight** reads only: no write, no store load, no class-code load, nothing interned. In order, the first
//! refusal met is the answer:
//! 1. if the receiver is `WillowGame.WillowAIPawn` or a subclass (by name, up the loaded class chain): check receiver
//!    residency ([`RECEIVER_NOT_LOADED`]), scalar `Role` (enum-resolved `ROLE_Authority`) and scalar `Controller`.
//!    When `Role == ROLE_Authority` and `Controller == None`, return immediately with zero writes (#870 §4.1);
//! 2. `ConsumerHandle` (scalar struct with scalar int `PID`) and receiver residency ([`RECEIVER_NOT_LOADED`]);
//! 3. when `ConsumerHandle.PID == -1` (the `WillowPawn` registration part):
//!    - declarations, else `VmError::Script` naming the field (every property scalar, `array_dim == 1`):
//!      `BodyClass` (object); `InstanceDataState` (struct with array `Data` of struct with struct `ComponentData` with
//!      object `HitRegionDefinition`); `ReplicatedBehaviorConsumerState` (struct with bool `bNeedToApplyThisState`,
//!      plus int `BehaviorSequenceEnabledFlags` and bool `bIsProcessSuspended` when `bNeedToApplyThisState` is set);
//!    - kernel service present (`NotYet { LayerAbsent }`, "the behavior kernel natives");
//!    - no existing kernel process holding the pawn (`RegisterBehaviorConsumer`'s own `NotRead`);
//!    - the `BodyClass` list (none without a `BodyClass`), in the note's order:
//!      - (a) `DefaultHitRegion`'s definition, when set, `HitRegionList` is non-empty and holds it (confirmed from
//!        native code in #870 §4.4; UNVERIFIED in the running game);
//!      - (b) each non-None `HitRegionList` entry's definition, then its `OverrideDeathDef`'s when set;
//!      - (c) each non-None `ScrapedStances` entry's `BehaviorProviderDefinition` field (confirmed from native code in
//!        #870 §4.4; UNVERIFIED in the running game);
//!      - (d) each `InstanceDataState.Data` entry whose `ComponentData.HitRegionDefinition` is set and is a
//!        `WillowGame.BodyHitRegionDefinition`: its definition;
//!      - (e) `DeathDef`'s definition; (f) `PlayerEventDef`'s definition;
//!    - every definition read must be resident ([`NOT_LOADED`]), a valid provider class, and non-empty
//!      `BehaviorSequences`; duplicates are idempotent (#870 §4.2, no `provider_twice` refusal), and each unique new
//!      definition runs pass 2's read-only plan (`pass2::plan`);
//!    - when `ReplicatedBehaviorConsumerState.bNeedToApplyThisState` is set, preflight any deterministic sequence's
//!      waypoint hook before writing (#870 §4.3);
//! 4. for a `WillowAIPawn` (unconditionally, even when `ConsumerHandle.PID != -1` before step 3; #870 §4.1):
//!    - kernel service present;
//!    - scalar object `AIClass`: if set, check resident ([`NOT_LOADED`]), collect `AIClass.BehaviorProviderDefinition`
//!      and, when `AIClass.AIDef` is set (resident-checked), `AIClass.AIDef.BehaviorProviderDefinition`;
//!    - gate and pass-2 plan each unique new AI definition.
//!
//! **The commit:**
//! 1. if `ConsumerHandle.PID == -1`: register the pawn (`Owner::Kernel`), write its `PID` into `ConsumerHandle`,
//!    register each `BodyClass` definition via `provider_into` (idempotent on repeats, #870 §4.2), and if
//!    `bNeedToApplyThisState` was set, apply `ReplicatedBehaviorConsumerState` (`apply_replicated_state`, #870 §4.3)
//!    and write its boolean return back to `bNeedToApplyThisState`;
//! 2. for a `WillowAIPawn`: register each `AIClass` / `AIClass.AIDef` definition via `provider_into` (idempotent on
//!    repeats, #870 §4.1–§4.2).
//!
//! A refusal after writes is marked "stopped after partial writes" by #518's counters, its kind and record kept.

use ow_core::{NotYet, ParityMode};
use ow_object::ids::{ClassId, ObjRef, PropAddr, PropId, StructId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;

use super::{
    INVALID_PID, Owner, Process, allocate_kernel_pid, borrow, claim_in, handle_pid, kernel,
    provider_into, registered_twice, set_sequence_enabled_checked, to_vm, with_pid,
};
use crate::provider::{self, PROVIDER_CLASSES, class_path_of, stock_path};

/// `WillowPawn.InitializeBehaviorProviders` path.
pub const INITIALIZE_BEHAVIOR_PROVIDERS: &str = "WillowGame.WillowPawn.InitializeBehaviorProviders";
/// `WillowAIPawn.InitializeBehaviorProviders` path (shares the same native exec thunk, #870 §4.1).
pub const AI_INITIALIZE_BEHAVIOR_PROVIDERS: &str = "WillowGame.WillowAIPawn.InitializeBehaviorProviders";
/// `BehaviorKernel.ProcessReplicatedBehaviorConsumerState` path (#870 §4.3).
pub const PROCESS_REPLICATED_STATE: &str = "GearboxFramework.BehaviorKernel.ProcessReplicatedBehaviorConsumerState";
/// The record of the base rule.
pub const RECORD_PAWN_PROVIDERS: &str = "docs/verification/NATIVE_INITIALIZE_BEHAVIOR_PROVIDERS.md (section 2)";
/// The record of the #870 extensions (`WillowAIPawn`, repeat registration, `ReplicatedBehaviorConsumerState`).
pub const RECORD_PAWN_PROVIDERS_870: &str =
    "docs/verification/NATIVE_BEHAVIOR_KERNEL_PASS2_AND_INSTANCEDATA.md (section 4)";
/// An object of the list the store has not loaded.
pub const NOT_LOADED: &str = "InitializeBehaviorProviders: a definition the store has not loaded (a load is a write)";
/// A receiver the store has not loaded.
pub const RECEIVER_NOT_LOADED: &str =
    "InitializeBehaviorProviders: a receiver the store has not loaded (a load is a write)";

const AI_PAWN_CLASS: &str = "WillowGame.WillowAIPawn";
const BODY_HIT_REGION: &str = "WillowGame.BodyHitRegionDefinition";
const WHAT: &str = "WillowPawn.InitializeBehaviorProviders";
const WHAT_REPLICATED: &str = "BehaviorKernel.ProcessReplicatedBehaviorConsumerState";

fn bad(message: String) -> VmError {
    VmError::Script { function: WHAT.to_string(), message }
}

fn bad_replicated(message: String) -> VmError {
    VmError::Script { function: WHAT_REPLICATED.to_string(), message }
}

fn class_path(vm: &Vm, c: ClassId) -> String {
    vm.space.classes.get_layout(c).map_or_else(|| format!("{c:?}"), |l| l.path().as_str().to_string())
}

/// Whether `class` or one of its loaded super classes has the path `path` (case-insensitive). Loads nothing; refuses
/// undefined class stubs instead of silently returning `false`.
fn is_named(vm: &Vm, class: ClassId, path: &str, refusal: &'static str) -> Result<bool, VmError> {
    let mut cursor = Some(class);
    let mut steps = 0;
    while let Some(c) = cursor.filter(|_| steps < 256) {
        steps += 1;
        let Some(layout) = vm.space.classes.get_layout(c) else {
            return Err(NotYet::not_read(refusal, RECORD_PAWN_PROVIDERS).into());
        };
        if layout.path().as_str().eq_ignore_ascii_case(path) {
            return Ok(true);
        }
        if !layout.is_defined() {
            return Err(NotYet::not_read(refusal, RECORD_PAWN_PROVIDERS).into());
        }
        cursor = layout.super_class();
    }
    Ok(false)
}

/// `o` resident: not a store handle still unloaded or failed, and its class defined with slots built.
fn resident(vm: &Vm, o: ObjRef, refusal: &'static str) -> Result<(), VmError> {
    let x = vm.space.heap.get(o)?;
    let bad_layout = match vm.space.classes.get_layout(x.class) {
        Some(l) => !l.is_defined() || x.slots.len() < l.slot_count() as usize,
        None => true,
    };
    if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || bad_layout {
        return Err(NotYet::not_read(refusal, RECORD_PAWN_PROVIDERS).into());
    }
    Ok(())
}

/// Refuses reading a property that the loader skipped on `o` or any archetype in its chain (`ParityMode::Off` only).
fn require_not_skipped(vm: &Vm, o: ObjRef, p: PropId, name: &str) -> Result<(), VmError> {
    if vm.parity == ParityMode::Off && vm.defs.is_skipped_or_inherited(&vm.space, o, p) {
        let class = vm.space.heap.get(o).map(|x| class_path(vm, x.class)).unwrap_or_default();
        return Err(NotYet::not_read(
            format!(
                "InitializeBehaviorProviders: {class}.{name} was skipped when loading this object or its archetype"
            ),
            RECORD_PAWN_PROVIDERS_870,
        )
        .into());
    }
    Ok(())
}

/// Scalar (`array_dim == 1`) property `name` of `class` with its declared kind, else a data error naming it.
fn declared(vm: &Vm, class: ClassId, name: &str) -> Result<(PropId, PropKind), VmError> {
    let p = vm.space.prop(class, name).ok_or_else(|| bad(format!("{} declares no {name}", class_path(vm, class))))?;
    let decl = vm.space.classes.decl(p).ok_or_else(|| bad(format!("{name} has no declaration")))?;
    if decl.array_dim != 1 {
        return Err(bad(format!("{name} is declared as a fixed array (dim {}), not a scalar", decl.array_dim)));
    }
    Ok((p, decl.kind.clone()))
}

/// The declared kind of scalar (`array_dim == 1`) field `name` of struct `ty`.
fn field_decl(vm: &Vm, ty: StructId, name: &str) -> Option<(u32, PropKind, i32)> {
    let id = vm.space.names.find(name)?;
    vm.space
        .classes
        .struct_layout(ty)?
        .field(id)
        .map(|(slot, d)| (slot, d.kind.clone(), d.array_dim))
}

/// `kind` as a struct whose scalar (`array_dim == 1`) field `field` has a kind `fits` accepts; else a data error.
fn struct_with(
    vm: &Vm,
    kind: &PropKind,
    owner: &str,
    field: &str,
    fits: impl Fn(&PropKind) -> bool,
) -> Result<PropKind, VmError> {
    let PropKind::Struct(ty) = kind else {
        return Err(bad(format!("{owner} is declared as {}, not a struct", kind.kind_name())));
    };
    match field_decl(vm, *ty, field) {
        Some((_, k, 1)) if fits(&k) => Ok(k),
        Some((_, _, dim)) if dim != 1 => {
            Err(bad(format!("{owner}.{field} is declared as a fixed array (dim {dim}), not a scalar")))
        }
        Some((_, k, _)) => Err(bad(format!("{owner}.{field} is declared as {}", k.kind_name()))),
        None => Err(bad(format!("{owner} declares no {field}"))),
    }
}

/// The resident `o`'s scalar object field `name` (declared as an object, else a data error).
fn object_field(vm: &Vm, o: ObjRef, name: &str) -> Result<Option<ObjRef>, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let (p, kind) = declared(vm, class, name)?;
    if !matches!(kind, PropKind::Object { .. }) {
        return Err(bad(format!("{name} is declared as {}, not an object", kind.kind_name())));
    }
    require_not_skipped(vm, o, p, name)?;
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Object(x) => Ok(*x),
        other => Err(bad(format!("{name} holds {}, not an object", other.kind_name()))),
    }
}

/// The resident `o`'s scalar array field `name`, its elements (declared as an array, else a data error).
fn array_field(vm: &Vm, o: ObjRef, name: &str) -> Result<Vec<Value>, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let (p, kind) = declared(vm, class, name)?;
    if !matches!(kind, PropKind::Array(_)) {
        return Err(bad(format!("{name} is declared as {}, not an array", kind.kind_name())));
    }
    require_not_skipped(vm, o, p, name)?;
    let v = vm.space.read(o, PropAddr::scalar(p))?;
    v.elements().map(<[Value]>::to_vec).ok_or_else(|| bad(format!("{name} holds {}, not an array", v.kind_name())))
}

/// The resident `o`'s array field `name` as objects (an element that is no object is a data error).
fn objects_field(vm: &Vm, o: ObjRef, name: &str) -> Result<Vec<Option<ObjRef>>, VmError> {
    array_field(vm, o, name)?
        .into_iter()
        .map(|v| match v {
            Value::Object(x) => Ok(x),
            other => Err(bad(format!("a {name} entry holds {}, not an object", other.kind_name()))),
        })
        .collect()
}

/// Field `name` of the struct value `v`, else a data error naming `owner.name`.
fn struct_value<'v>(vm: &Vm, v: &'v Value, owner: &str, name: &str) -> Result<&'v Value, VmError> {
    provider::field(&vm.space, v, name).ok_or_else(|| bad(format!("{owner} holds no {name}")))
}

/// Sets scalar field `name` on struct value `v` to `new_val`.
fn set_struct_field(vm: &Vm, mut v: Value, owner: &str, name: &str, new_val: Value) -> Result<Value, VmError> {
    let ty = v.as_struct().ok_or_else(|| bad(format!("{owner} is not a struct")))?.ty;
    let (slot, _, dim) = field_decl(vm, ty, name).ok_or_else(|| bad(format!("{owner} declares no {name}")))?;
    if dim != 1 {
        return Err(bad(format!("{owner}.{name} is a fixed array, not a scalar")));
    }
    let idx = usize::try_from(slot).map_err(|_| bad(format!("{owner}.{name} has invalid slot index")))?;
    let fields = &mut v.struct_mut().ok_or_else(|| bad(format!("{owner} is not a struct")))?.fields;
    let target = fields.get_mut(idx).ok_or_else(|| bad(format!("{owner} missing {name} slot")))?;
    *target = new_val;
    Ok(v)
}

/// The resident `o`'s `BehaviorProviderDefinition`.
fn definition_of(vm: &Vm, o: ObjRef) -> Result<Option<ObjRef>, VmError> {
    resident(vm, o, NOT_LOADED)?;
    object_field(vm, o, "BehaviorProviderDefinition")
}

/// Replicated state to apply at step 3 of `WillowPawn.InitializeBehaviorProviders`.
struct ReplicatedPlan {
    prop: PropId,
    flags: i32,
    want_suspended: bool,
}

/// Registration plan when `ConsumerHandle.PID == -1` (the `WillowPawn` part).
struct PawnPlan {
    handle: Value,
    handle_prop: PropId,
    body_definitions: Vec<ObjRef>,
    replicated: Option<ReplicatedPlan>,
}

/// What the commit does, every check passed.
struct Plan {
    existing_pid: i32,
    pawn_part: Option<PawnPlan>,
    ai_definitions: Vec<ObjRef>,
}

/// Validates `BodyClass`, `InstanceDataState`, and `ReplicatedBehaviorConsumerState` declarations for the
/// `WillowPawn` registration part.
fn pawn_declarations(vm: &Vm, class: ClassId) -> Result<[PropId; 3], VmError> {
    let (body, kind) = declared(vm, class, "BodyClass")?;
    if !matches!(kind, PropKind::Object { .. }) {
        return Err(bad(format!("BodyClass is declared as {}, not an object", kind.kind_name())));
    }
    let (instance, kind) = declared(vm, class, "InstanceDataState")?;
    let data = struct_with(vm, &kind, "InstanceDataState", "Data", |k| matches!(k, PropKind::Array(_)))?;
    let PropKind::Array(entry) = data else {
        return Err(bad("InstanceDataState.Data is not an array".to_string()));
    };
    let component = struct_with(vm, &entry, "InstanceDataState.Data", "ComponentData", |k| {
        matches!(k, PropKind::Struct(_))
    })?;
    struct_with(vm, &component, "InstanceDataState.Data.ComponentData", "HitRegionDefinition", |k| {
        matches!(k, PropKind::Object { .. })
    })?;
    let (replicated, kind) = declared(vm, class, "ReplicatedBehaviorConsumerState")?;
    struct_with(vm, &kind, "ReplicatedBehaviorConsumerState", "bNeedToApplyThisState", |k| {
        matches!(k, PropKind::Bool)
    })?;
    Ok([body, instance, replicated])
}

/// The provider definitions of `WillowPawn`'s `BodyClass` / `InstanceDataState` sources (a)–(f), before the gate.
fn listed_body(vm: &Vm, body: ObjRef, instance: &Value) -> Result<Vec<Option<ObjRef>>, VmError> {
    resident(vm, body, NOT_LOADED)?;
    let mut list = Vec::new();
    let default = object_field(vm, body, "DefaultHitRegion")?;
    let regions = objects_field(vm, body, "HitRegionList")?;
    // (a) DefaultHitRegion linear membership in HitRegionList (confirmed from native code, #870 §4.4; UNVERIFIED).
    if let Some(d) = default
        && !regions.is_empty()
        && regions.contains(&Some(d))
    {
        list.push(definition_of(vm, d)?);
    }
    // (b) HitRegionList entries and OverrideDeathDef.
    for region in regions.iter().flatten() {
        list.push(definition_of(vm, *region)?);
        if let Some(death) = object_field(vm, *region, "OverrideDeathDef")? {
            list.push(definition_of(vm, death)?);
        }
    }
    // (c) ScrapedStances (StanceTypeDefinition.GetBehaviorProviderDefinition reads BehaviorProviderDefinition, #870 §4.4).
    for stance in objects_field(vm, body, "ScrapedStances")?.into_iter().flatten() {
        list.push(definition_of(vm, stance)?);
    }
    // (d) InstanceDataState.Data entries whose ComponentData.HitRegionDefinition is a BodyHitRegionDefinition.
    let data = struct_value(vm, instance, "InstanceDataState", "Data")?;
    let entries = data.elements().ok_or_else(|| bad(format!("InstanceDataState.Data holds {}", data.kind_name())))?;
    for entry in entries {
        let component = struct_value(vm, entry, "InstanceDataState.Data", "ComponentData")?;
        let region = match struct_value(vm, component, "InstanceDataState.Data.ComponentData", "HitRegionDefinition")? {
            Value::Object(o) => *o,
            other => return Err(bad(format!("HitRegionDefinition holds {}, not an object", other.kind_name()))),
        };
        let Some(region) = region else { continue };
        if is_named(vm, vm.space.heap.get(region)?.class, BODY_HIT_REGION, NOT_LOADED)? {
            list.push(definition_of(vm, region)?);
        }
    }
    // (e), (f) DeathDef, PlayerEventDef.
    for name in ["DeathDef", "PlayerEventDef"] {
        if let Some(o) = object_field(vm, body, name)? {
            list.push(definition_of(vm, o)?);
        }
    }
    Ok(list)
}

/// The provider definitions of `WillowAIPawn`'s step 3 (`AIClass.BehaviorProviderDefinition`, then
/// `AIClass.AIDef.BehaviorProviderDefinition`; #870 §4.1).
fn listed_ai(vm: &Vm, pawn: ObjRef) -> Result<Vec<Option<ObjRef>>, VmError> {
    let mut list = Vec::new();
    let Some(ai_class) = object_field(vm, pawn, "AIClass")? else {
        return Ok(list);
    };
    resident(vm, ai_class, NOT_LOADED)?;
    list.push(object_field(vm, ai_class, "BehaviorProviderDefinition")?);
    if let Some(ai_def) = object_field(vm, ai_class, "AIDef")? {
        resident(vm, ai_def, NOT_LOADED)?;
        list.push(object_field(vm, ai_def, "BehaviorProviderDefinition")?);
    }
    Ok(list)
}

/// The sequences of the resident definition `d` (the kernel's gate reads their count).
fn sequences(vm: &Vm, d: ObjRef) -> Result<Vec<Value>, VmError> {
    let class = class_path_of(vm, d).map_err(to_vm)?;
    if !PROVIDER_CLASSES.contains(&class.as_str()) {
        let path = stock_path(vm, d).map_err(to_vm)?;
        // The decoder's own refusal (`provider::decode`), raised here before any write.
        return Err(bad(format!("not a behavior provider: {path} ({class})")));
    }
    array_field(vm, d, "BehaviorSequences")
}

/// Preflights a raw definition list: resident check, provider class & non-empty sequence gate, idempotent duplicate
/// handling (#870 §4.2 — repeats skip redundant pass-2 planning because `provider_into` takes the idempotent branch),
/// and pass-2 read-only planning for each newly seen definition.
fn preflight_definitions(
    vm: &Vm,
    pawn: ObjRef,
    raw: Vec<Option<ObjRef>>,
    seen_paths: &mut Vec<String>,
) -> Result<Vec<(ObjRef, Vec<Value>)>, VmError> {
    let mut kept = Vec::new();
    for d in raw.into_iter().flatten() {
        resident(vm, d, NOT_LOADED)?;
        let seqs = sequences(vm, d)?;
        if seqs.is_empty() {
            continue;
        }
        let path = stock_path(vm, d).map_err(to_vm)?;
        if !seen_paths.contains(&path) {
            super::pass2::plan(vm, pawn, d)?;
            seen_paths.push(path);
        }
        kept.push((d, seqs));
    }
    Ok(kept)
}

/// Preflights waypoint hooks for deterministic sequences whose replicated bit could trigger a transition during
/// `apply_replicated_state` on newly registered `body_kept` definitions.
fn preflight_replicated_waypoints_for_new(
    vm: &Vm,
    pawn: ObjRef,
    body_kept: &[(ObjRef, Vec<Value>)],
) -> Result<(), VmError> {
    // Client worlds never fire waypoint hooks (#870 §2.5).
    if super::pass2::world_is_client(vm, pawn, WHAT)? {
        return Ok(());
    }
    let mut seen: Vec<String> = Vec::new();
    let mut bit: u32 = 0;
    for (d, seqs) in body_kept {
        let path = stock_path(vm, *d).map_err(to_vm)?;
        if seen.contains(&path) {
            continue;
        }
        seen.push(path);
        for item in seqs {
            if bit >= 32 {
                break;
            }
            bit += 1;
            if let Some(Value::Object(Some(cond))) = provider::field(&vm.space, item, "CustomEnableCondition") {
                super::pass2::check_waypoint_tree(vm, *cond, true, 0)?;
            }
        }
    }
    Ok(())
}

/// Extracts `(BehaviorSequenceEnabledFlags, bIsProcessSuspended)` from a `ReplicatedBehaviorConsumerState` struct value,
/// validating scalar (`array_dim == 1`) `Int` and `Bool` field declarations.
fn read_replicated_fields(
    vm: &Vm,
    state: &Value,
    err: impl Fn(String) -> VmError,
) -> Result<(i32, bool), VmError> {
    let ty = state
        .as_struct()
        .ok_or_else(|| err(format!("ReplicatedBehaviorConsumerState holds {}, not a struct", state.kind_name())))?
        .ty;
    let check_field = |name: &str, want: &str, fits: fn(&PropKind) -> bool| -> Result<usize, VmError> {
        match field_decl(vm, ty, name) {
            Some((slot, k, 1)) if fits(&k) => {
                usize::try_from(slot).map_err(|_| err(format!("{name} has invalid slot index")))
            }
            Some((_, _, dim)) if dim != 1 => {
                Err(err(format!("ReplicatedBehaviorConsumerState.{name} is a fixed array (dim {dim}), not a scalar")))
            }
            Some((_, k, _)) => Err(err(format!(
                "ReplicatedBehaviorConsumerState.{name} is declared as {}, expected {want}",
                k.kind_name()
            ))),
            None => Err(err(format!("ReplicatedBehaviorConsumerState declares no {name}"))),
        }
    };
    let flags_idx = check_field("BehaviorSequenceEnabledFlags", "an int", |k| matches!(k, PropKind::Int))?;
    let susp_idx = check_field("bIsProcessSuspended", "a bool", |k| matches!(k, PropKind::Bool))?;
    let fields = &state.as_struct().ok_or_else(|| err("not a struct".to_string()))?.fields;
    let flags = match fields.get(flags_idx) {
        Some(Value::Int(i)) => *i,
        Some(other) => return Err(err(format!("BehaviorSequenceEnabledFlags holds {}, not an int", other.kind_name()))),
        None => return Err(err("ReplicatedBehaviorConsumerState missing BehaviorSequenceEnabledFlags slot".to_string())),
    };
    let want_suspended = match fields.get(susp_idx) {
        Some(Value::Bool(b)) => *b,
        Some(other) => return Err(err(format!("bIsProcessSuspended holds {}, not a bool", other.kind_name()))),
        None => return Err(err("ReplicatedBehaviorConsumerState missing bIsProcessSuspended slot".to_string())),
    };
    Ok((flags, want_suspended))
}

/// The preflight (module documentation): `Ok(None)` for nothing to do. Reads only.
fn preflight(vm: &Vm, pawn: ObjRef) -> Result<Option<Plan>, VmError> {
    let class = vm.space.heap.get(pawn)?.class;
    let is_ai = is_named(vm, class, AI_PAWN_CLASS, RECEIVER_NOT_LOADED)?;
    // 1. WillowAIPawn authority-without-controller gate (#870 §4.1).
    if is_ai {
        resident(vm, pawn, RECEIVER_NOT_LOADED)?;
        let authority = super::pass2::is_authority(vm, pawn)?;
        let controller = object_field(vm, pawn, "Controller")?;
        if authority && controller.is_none() {
            return Ok(None);
        }
    }
    // 2. ConsumerHandle + receiver residency.
    let (handle_prop, handle_kind) = declared(vm, class, "ConsumerHandle")?;
    struct_with(vm, &handle_kind, "ConsumerHandle", "PID", |k| matches!(k, PropKind::Int))?;
    // For non-AI pawns, keep preflight order matching existing tests (validate all four declarations before residency).
    let pawn_props = if !is_ai { Some(pawn_declarations(vm, class)?) } else { None };
    resident(vm, pawn, RECEIVER_NOT_LOADED)?;
    require_not_skipped(vm, pawn, handle_prop, "ConsumerHandle")?;
    let handle = vm.space.read(pawn, PropAddr::scalar(handle_prop))?.clone();
    let existing_pid = handle_pid(vm, &handle).ok_or_else(|| bad("ConsumerHandle has no Int PID".to_string()))?;

    // Fast path: non-AI pawn with existing PID != -1 does nothing.
    if existing_pid != INVALID_PID && !is_ai {
        return Ok(None);
    }

    let k = kernel(vm)?;
    let mut seen_paths: Vec<String> = Vec::new();
    let pawn_part = if existing_pid == INVALID_PID {
        let [body_prop, instance_prop, replicated_prop] = match pawn_props {
            Some(props) => props,
            None => pawn_declarations(vm, class)?,
        };
        if borrow(&k)?.processes.values().any(|p| p.consumer == pawn) {
            return Err(registered_twice());
        }
        require_not_skipped(vm, pawn, body_prop, "BodyClass")?;
        let body = match vm.space.read(pawn, PropAddr::scalar(body_prop))? {
            Value::Object(o) => *o,
            other => return Err(bad(format!("BodyClass holds {}, not an object", other.kind_name()))),
        };
        let raw_body = match body {
            Some(body) => {
                require_not_skipped(vm, pawn, instance_prop, "InstanceDataState")?;
                let instance = vm.space.read(pawn, PropAddr::scalar(instance_prop))?.clone();
                listed_body(vm, body, &instance)?
            }
            None => Vec::new(),
        };
        let body_kept = preflight_definitions(vm, pawn, raw_body, &mut seen_paths)?;
        require_not_skipped(vm, pawn, replicated_prop, "ReplicatedBehaviorConsumerState")?;
        let replicated_val = vm.space.read(pawn, PropAddr::scalar(replicated_prop))?;
        let replicated = match struct_value(vm, replicated_val, "ReplicatedBehaviorConsumerState", "bNeedToApplyThisState")? {
            Value::Bool(false) => None,
            Value::Bool(true) => {
                let (flags, want_suspended) = read_replicated_fields(vm, replicated_val, bad)?;
                preflight_replicated_waypoints_for_new(vm, pawn, &body_kept)?;
                Some(ReplicatedPlan { prop: replicated_prop, flags, want_suspended })
            }
            other => return Err(bad(format!("bNeedToApplyThisState holds {}, not a bool", other.kind_name()))),
        };
        Some(PawnPlan {
            handle,
            handle_prop,
            body_definitions: body_kept.into_iter().map(|(d, _)| d).collect(),
            replicated,
        })
    } else {
        // AI pawn with existing PID != -1: seed seen_paths from the live process so repeats skip redundant pass-2 planning.
        if let Some(proc) = borrow(&k)?.processes.get(&existing_pid) {
            seen_paths.extend(proc.providers.iter().map(|b| b.path.clone()));
        }
        None
    };

    // 4. WillowAIPawn step 3: AIClass + AIClass.AIDef providers (unconditional, #870 §4.1).
    let ai_definitions = if is_ai {
        let raw_ai = listed_ai(vm, pawn)?;
        preflight_definitions(vm, pawn, raw_ai, &mut seen_paths)?
            .into_iter()
            .map(|(d, _)| d)
            .collect()
    } else {
        Vec::new()
    };

    if pawn_part.is_none() && ai_definitions.is_empty() {
        return Ok(None);
    }

    Ok(Some(Plan { existing_pid, pawn_part, ai_definitions }))
}

/// #518's three counters plus lazy class-code loads.
fn marks(vm: &Vm) -> (u64, u64, u64, u64) {
    (vm.space.heap.committed_writes(), vm.rng.draws(), vm.defs.load_transitions(), vm.class_code_loads())
}

/// `WillowPawn.InitializeBehaviorProviders()` / `WillowAIPawn.InitializeBehaviorProviders()` in Off.
pub(super) fn native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let pawn = c.this.ok_or_else(|| bad("called without a pawn".to_string()))?;
    let Some(plan) = preflight(c.vm, pawn)? else {
        return Ok(Value::None);
    };
    let before = marks(c.vm);
    match commit(c.vm, pawn, plan) {
        Err(VmError::NotYet(n)) if marks(c.vm) != before => Err(n.after_partial_writes().into()),
        other => other,
    }
}

fn commit(vm: &mut Vm, pawn: ObjRef, plan: Plan) -> Result<Value, VmError> {
    let pid = if let Some(pawn_part) = plan.pawn_part {
        let k = kernel(vm)?;
        let pid = {
            let mut k = borrow(&k)?;
            let pid = allocate_kernel_pid(&mut k)?;
            claim_in(&mut k, pid, Owner::Kernel)?;
            k.processes.insert(
                pid,
                Process {
                    consumer: pawn,
                    providers: Vec::new(),
                    object_var_slots: Vec::new(),
                    dynamic_behaviors: Vec::new(),
                    nondeterministic: false,
                    next_rep_bit: 0,
                    suspended: false,
                    deferred_registrations: Vec::new(),
                },
            );
            pid
        };
        let handle = with_pid(vm, pawn_part.handle, pid)?;
        vm.space.write(pawn, PropAddr::scalar(pawn_part.handle_prop), handle)?;
        for d in pawn_part.body_definitions {
            provider_into(vm, pid, d)?;
        }
        if let Some(rep) = pawn_part.replicated {
            let keep_flag = apply_replicated_state(vm, pid, rep.flags, rep.want_suspended)?;
            // Re-read after apply_replicated_state so any mirrored snapshot fields are preserved.
            let current = vm.space.read(pawn, PropAddr::scalar(rep.prop))?.clone();
            let updated = set_struct_field(
                vm,
                current,
                "ReplicatedBehaviorConsumerState",
                "bNeedToApplyThisState",
                Value::Bool(keep_flag),
            )?;
            vm.space.write(pawn, PropAddr::scalar(rep.prop), updated)?;
        }
        pid
    } else {
        plan.existing_pid
    };
    for d in plan.ai_definitions {
        provider_into(vm, pid, d)?;
    }
    Ok(Value::None)
}

/// Applies `ReplicatedBehaviorConsumerState` (`flags`, `want_suspended`) to kernel process `pid` (#870 §4.3):
/// returns `Ok(true)` (keep `bNeedToApplyThisState` set) if the kernel is absent or `pid` is not a live `Owner::Kernel`
/// process; otherwise toggles every deterministic sequence (`rep_bit < 32`) whose bit differs from its current enabled
/// state through [`set_sequence_enabled_checked`], updates `process.suspended` (mirroring the snapshot on change), and
/// returns `Ok(false)` (clear `bNeedToApplyThisState`).
pub(super) fn apply_replicated_state(
    vm: &mut Vm,
    pid: i32,
    flags: i32,
    want_suspended: bool,
) -> Result<bool, VmError> {
    let Some(k) = vm.service::<super::Kernel>() else {
        return Ok(true);
    };
    let work: Vec<(u64, usize, u8)> = {
        let guard = borrow(&k)?;
        if pid == INVALID_PID || guard.owners.get(&pid) != Some(&Owner::Kernel) {
            return Ok(true);
        }
        let Some(proc) = guard.processes.get(&pid) else {
            return Ok(true);
        };
        let mut items = Vec::new();
        for b in &proc.providers {
            for (seq, &bit) in b.seq_rep_bits.iter().enumerate() {
                if bit < 32 {
                    items.push((b.binding_id, seq, bit));
                }
            }
        }
        items
    };

    let mut mutated = false;
    for (binding_id, seq, bit) in work {
        let desired = ((flags as u32) >> u32::from(bit)) & 1 != 0;
        let state = {
            let guard = borrow(&k)?;
            guard.processes.get(&pid).and_then(|proc| {
                proc.providers
                    .iter()
                    .enumerate()
                    .find(|(_, b)| b.binding_id == binding_id)
                    .and_then(|(slot, b)| b.seq_enabled.get(seq).copied().map(|cur| (slot, cur)))
            })
        };
        let Some((slot, cur)) = state else {
            continue;
        };
        if desired != cur {
            let res = set_sequence_enabled_checked(vm, pid, slot, seq, desired);
            if let Err(e) = res {
                return Err(match e {
                    VmError::NotYet(n) if mutated => n.after_partial_writes().into(),
                    other => other,
                });
            }
            mutated = true;
        }
    }

    let suspension_changed = {
        let mut guard = borrow(&k)?;
        match guard.processes.get_mut(&pid) {
            Some(proc) if proc.suspended != want_suspended => {
                proc.suspended = want_suspended;
                true
            }
            _ => false,
        }
    };
    if suspension_changed {
        if let Err(e) = update_replicated_snapshot(vm, pid) {
            return Err(match e {
                VmError::NotYet(n) => n.after_partial_writes().into(),
                other => other,
            });
        }
    }

    Ok(false)
}

/// Mirrors the current 32-bit deterministic enabled-sequence mask and `bIsProcessSuspended` onto `pid`'s consumer's
/// `ReplicatedBehaviorConsumerState` on non-client net modes (#870 §4.3). Clean no-op on `NM_Client`, when no
/// `WorldInfo` exists, or when the consumer does not declare those fields.
pub(super) fn update_replicated_snapshot(vm: &mut Vm, pid: i32) -> Result<(), VmError> {
    let Some(k) = vm.service::<super::Kernel>() else {
        return Ok(());
    };
    let (consumer, mask, suspended) = {
        let guard = borrow(&k)?;
        let Some(proc) = guard.processes.get(&pid) else {
            return Ok(());
        };
        let mut mask: u32 = 0;
        for b in &proc.providers {
            for (seq, &bit) in b.seq_rep_bits.iter().enumerate() {
                if bit < 32 && b.seq_enabled.get(seq).copied().unwrap_or(false) {
                    mask |= 1u32 << u32::from(bit);
                }
            }
        }
        (proc.consumer, mask as i32, proc.suspended)
    };
    if super::pass2::resolve_world_info(vm, consumer)?.is_none() {
        return Ok(());
    }
    if super::pass2::world_is_client(vm, consumer, WHAT_REPLICATED)? {
        return Ok(());
    }
    let class = vm.space.heap.get(consumer)?.class;
    if !vm.space.classes.get_layout(class).is_some_and(|l| l.is_defined()) {
        return Err(NotYet::not_read(RECEIVER_NOT_LOADED, RECORD_PAWN_PROVIDERS).into());
    }
    let Some(rep_prop) = vm.space.prop(class, "ReplicatedBehaviorConsumerState") else {
        return Ok(());
    };
    let Some(decl) = vm.space.classes.decl(rep_prop) else {
        return Ok(());
    };
    if decl.array_dim != 1 {
        return Ok(());
    }
    let PropKind::Struct(ty) = decl.kind else {
        return Ok(());
    };
    let has_flags = matches!(field_decl(vm, ty, "BehaviorSequenceEnabledFlags"), Some((_, PropKind::Int, 1)));
    let has_susp = matches!(field_decl(vm, ty, "bIsProcessSuspended"), Some((_, PropKind::Bool, 1)));
    if !has_flags || !has_susp {
        return Ok(());
    }
    resident(vm, consumer, RECEIVER_NOT_LOADED)?;
    require_not_skipped(vm, consumer, rep_prop, "ReplicatedBehaviorConsumerState")?;
    let current = vm.space.read(consumer, PropAddr::scalar(rep_prop))?.clone();
    let updated = set_struct_field(
        vm,
        current,
        "ReplicatedBehaviorConsumerState",
        "BehaviorSequenceEnabledFlags",
        Value::Int(mask),
    )?;
    let updated = set_struct_field(
        vm,
        updated,
        "ReplicatedBehaviorConsumerState",
        "bIsProcessSuspended",
        Value::Bool(suspended),
    )?;
    vm.space.write(consumer, PropAddr::scalar(rep_prop), updated)?;
    Ok(())
}

/// `GearboxFramework.BehaviorKernel.ProcessReplicatedBehaviorConsumerState(ConsumerHandle, ReplicatedConsumerState) -> bool`
/// in `ParityMode::Off` (#870 §4.3).
pub(super) fn process_replicated_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    if !c.has(0) || !c.has(1) {
        return Err(bad_replicated("missing ConsumerHandle or ReplicatedConsumerState argument".to_string()));
    }
    let handle = c.arg(0)?.clone();
    let state = c.arg(1)?.clone();
    // Validate arg 0: scalar struct with scalar Int PID.
    let pid = {
        let ty = handle
            .as_struct()
            .ok_or_else(|| bad_replicated(format!("ConsumerHandle holds {}, not a struct", handle.kind_name())))?
            .ty;
        match field_decl(c.vm, ty, "PID") {
            Some((slot, PropKind::Int, 1)) => {
                let idx = usize::try_from(slot).map_err(|_| bad_replicated("PID has invalid slot index".to_string()))?;
                match handle.as_struct().and_then(|s| s.fields.get(idx)) {
                    Some(Value::Int(i)) => *i,
                    other => {
                        return Err(bad_replicated(format!(
                            "ConsumerHandle.PID holds {:?}, expected int",
                            other.map(Value::kind_name)
                        )));
                    }
                }
            }
            _ => return Err(bad_replicated("ConsumerHandle declares no scalar int PID".to_string())),
        }
    };
    let (flags, want_suspended) = read_replicated_fields(c.vm, &state, bad_replicated)?;
    // Absent kernel, invalid PID, or non-live process -> return true (keep bNeedToApplyThisState set; #870 §4.3).
    let Some(k) = c.vm.service::<super::Kernel>() else {
        return Ok(Value::Bool(true));
    };
    let preflight_checks: Option<(ObjRef, Vec<ObjRef>)> = {
        let guard = borrow(&k)?;
        if pid == INVALID_PID || guard.owners.get(&pid) != Some(&Owner::Kernel) {
            None
        } else if let Some(proc) = guard.processes.get(&pid) {
            let mut conds = Vec::new();
            for b in &proc.providers {
                for (seq, &bit) in b.seq_rep_bits.iter().enumerate() {
                    if bit >= 32 {
                        continue;
                    }
                    let desired = ((flags as u32) >> u32::from(bit)) & 1 != 0;
                    let cur = b.seq_enabled.get(seq).copied().unwrap_or(false);
                    if desired != cur
                        && let Some(Some(cond)) = b.seq_conditions.get(seq)
                    {
                        conds.push(*cond);
                    }
                }
            }
            Some((proc.consumer, conds))
        } else {
            None
        }
    };
    let Some((consumer, conds)) = preflight_checks else {
        return Ok(Value::Bool(true));
    };
    // Preflight waypoint hooks before any write (client worlds never fire waypoint hooks).
    if !super::pass2::world_is_client(c.vm, consumer, WHAT_REPLICATED)? {
        for cond in conds {
            super::pass2::check_waypoint_tree(c.vm, cond, true, 0)?;
        }
    }
    let before = marks(c.vm);
    match apply_replicated_state(c.vm, pid, flags, want_suspended) {
        Ok(keep) => Ok(Value::Bool(keep)),
        Err(VmError::NotYet(n)) if marks(c.vm) != before => Err(n.after_partial_writes().into()),
        Err(e) => Err(e),
    }
}
