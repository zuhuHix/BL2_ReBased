//! Owner: lane IMPL-BOUNDING-CYLINDER-AND-AFTER. The swing's tail past `GetBoundingCylinder` (links 3, 4, 13), in
//! `ParityMode::Off`. AI-assisted (Claude Code).
//!
//! **Clean room.** Implemented from docs/verification/NATIVE_BOUNDING_CYLINDER_AND_AFTER.md sections 3 to 7 (#799 at its
//! r1 fix fc8d2c42) alone; this lane did not read the executable. **Every rule is
//! UNVERIFIED in the running game.** Reference binds nothing. Each field is read with its declared kind, else
//! `VmError::Script`; each object read must be resident, else `NotRead`.
//!
//! - **`Actor.TraceComponent(...)`** (section 3): no component, or one whose `bAttached` is clear: false, nothing
//!   written. A component the attach record does not know, or one not attached to the receiver (recorded under
//!   another owner, or stale): the bounding cylinder's refusal L (the hub's ruling on review of #804). Attached: [`TRACE_LINE_CHECK`] (`LayerAbsent`); under the Off-only [`TraceComponentMiss`]
//!   harness setting (the hub's ruling on #799), a logged miss instead: false, no out written.
//! - **`WillowPawn.TryFullBodyGib(...)`** (section 4 and `NATIVE_TRY_FULL_BODY_GIB.md` §1 & §1.5): `bGibbed` set or no
//!   `MyDeathDef`: `bGibbed` (zero writes, checked before `bDidServerGibPawn` and the first four arguments). Unless
//!   `bDidServerGibPawn`, a live pawn (`Health > 0.0`) answers `false` (zero writes); a dead pawn computes
//!   `damage_ratio = MaxHealth <= 0.0 ? 1.0 : Damage / MaxHealth`, scans `MyDeathDef.GibTriggers`
//!   (`HealthPctDamageThreshold`, `DamageTypeTrigger`, `DamageSourceTrigger`), and checks
//!   `|WorldInfo.TimeSeconds - Pawn.DeathTime| < 0.0001`, answering `false` with zero writes if either gate fails.
//!   When triggered: `WillowPlayerPawn` never gibs (dispatches script `CheckGoToDyingState()` twice in sequence with
//!   state-aware resolution and returns `bGibbed`, `false`); non-player `WillowPawn`s (`WillowPawn`, `WillowAIPawn`,
//!   `WillowAICranePawn`, `DeployableTurretActor`) run §1.5 `FullBodyGib` execution (branch-scoped preflight, gore
//!   censorship gate, `bGibbed = true`, `OnDeathGib`, `SetHidden(true)`, `TheTargetableList` emptiness check,
//!   `DyingScream` empty no-op / active refusal under either `HeadlessPresentation` setting, off-client replication
//!   flags, `PlayerStats` gate, and trailing `CheckGoToDyingState()`), returning `bGibbed`.
//! - **`WillowPawn.GetParent()`**, **`WillowAIPawn.GetParent()`** (section 5): the AI pawn's `SpawnParent`; else its
//!   `Base` when its `BodyClass` has `bOnlyDisplayParentInfoWhileAttached` and the base is a `WillowPawn`; else the pawn
//!   rule: a set `DrivenVehicle` is [`PARENT_VEHICLE`]; an `Owner` that is a `WillowPawn`; else None. Reads only.
//! - **`WillowPawn.GetMaxShieldStrength()`**, **`GetShieldStrength()`** (section 6): through `ShieldArmor`'s valid pool,
//!   its `MaxValue` / `CurrentValue`; else `ShieldMaxVar` / `ShieldVar` as floats. Reads only.
//! - **`WillowPlayerController.ShakeView(Info)`** and the `GearboxPlayerController` key (section 7): on a
//!   `WillowPlayerController`, `CurrentViewShake` := Info, then `ShakeOffsetLength`, `ShakeRotLength` and
//!   `ShakeFOVLength` := Info's `OffsetTime`, `RotTime`, `FOVTime`. Another receiver: [`SHAKE_OTHER`].
//! - **`PlayerController.DoForceFeedbackWaveform(Waveform, Instigator, Scale)`** (section 7): nothing when `PlayerInput`
//!   is set and its `bUsingGamepad` clear, or when `ForceFeedbackManager` or `PlayerReplicationInfo` is None; else
//!   [`FEEDBACK_PLAY`], decided before the `Scale` write. Reads only.
//! - **`WillowGameInfo.GetCombatMusicManager()`** (section 7): `GlobalCombatMusicManager` when set; None is
//!   [`MUSIC_LAZY`]. Since lane IMPL-COMBAT-MUSIC-AND-AFTER the key is bound to `crate::combat_music`'s lazy creation
//!   (registered first); this read stays for callers that must not create.

use ow_core::{NotYet, ParityMode};
use ow_object::heap::Origin;
use ow_object::ids::{ClassId, FuncId, ObjRef, PropAddr, PropId};
use ow_object::layout::PropKind;
use ow_object::value::{StructValue, Value};
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;

use crate::hit::{bind_fn, with_state};

/// The record of the rules.
pub const RECORD: &str = "docs/verification/NATIVE_BOUNDING_CYLINDER_AND_AFTER.md";
/// The record for `WillowPawn.TryFullBodyGib`'s gib test and `WillowPlayerPawn` override.
pub const RECORD_TRY_GIB: &str = "docs/verification/NATIVE_TRY_FULL_BODY_GIB.md";
pub const TRACE_LINE_CHECK: &str = "Actor.TraceComponent: the component's line check";
pub const TRACE_LAYER: &str = "collision (a primitive component's own geometry)";
pub const GIB_TEST: &str = "TryFullBodyGib: the death definition's gib test";
pub const THE_GIB: &str = "TryFullBodyGib: the gib";
pub const GIB_TARGETABLE_LIST_NOT_READ: &str =
    "TryFullBodyGib: TargetableList.UnRegisterTargetable on non-empty FullTargetableList";
pub const GIB_TARGETABLE_MAP_NOT_READ: &str =
    "TryFullBodyGib: TargetableList.UnRegisterTargetable on non-empty or opaque TargetableAllegianceMap";
pub const GIB_PLAYER_STATS_NOT_READ: &str =
    "TryFullBodyGib: WillowPlayerStats.IncrementIntStat('STAT_PLAYER_NUM_GIB_KILLS', 1)";
pub const GIB_DYING_SCREAM_NOT_PORTED: &str = "TryFullBodyGib: GearboxPawn.DyingScream Wwise audio stop";
const NM_CLIENT: u8 = 3;
pub const PARENT_VEHICLE: &str = "GetParent: a driven vehicle's two queries";
pub const SHAKE_OTHER: &str = "ShakeView: the class's own implementation is not resolved";
pub const FEEDBACK_PLAY: &str = "DoForceFeedbackWaveform: the manager's play";
pub const MUSIC_LAZY: &str = "the combat music manager's lazy creation";
/// The harness line of the miss stand-in.
pub const TRACE_MISS_LINE: &str = "harness input: Actor.TraceComponent answered a miss on an attached component (the \
     port holds no per-component collision geometry; UNVERIFIED stand-in, the hub's ruling on #799)";

pub const TRACE_COMPONENT: &str = "Engine.Actor.TraceComponent";
pub const TRY_FULL_BODY_GIB: &str = "WillowGame.WillowPawn.TryFullBodyGib";
pub const GET_PARENT: [&str; 2] = ["WillowGame.WillowPawn.GetParent", "WillowGame.WillowAIPawn.GetParent"];
pub const SHIELD_MAX: &str = "WillowGame.WillowPawn.GetMaxShieldStrength";
pub const SHIELD: &str = "WillowGame.WillowPawn.GetShieldStrength";
pub const SHAKE_VIEW: [&str; 2] =
    ["WillowGame.WillowPlayerController.ShakeView", "GearboxFramework.GearboxPlayerController.ShakeView"];
pub const FORCE_FEEDBACK: &str = "Engine.PlayerController.DoForceFeedbackWaveform";
pub const COMBAT_MUSIC: &str = "WillowGame.WillowGameInfo.GetCombatMusicManager";

/// The hub's ruling on #799: `TraceComponent` on an attached component answers a logged miss (a VM service; its
/// presence turns it on). Off only; the slice's combat set-up turns it on.
#[derive(Debug, Clone, Copy, Default)]
pub struct TraceComponentMiss;

/// Turns [`TraceComponentMiss`] on (Off only, else a registration refusal; twice is a registration refusal too).
pub fn enable_trace_component_miss(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: "TraceComponentMiss".to_string(),
            reason: "the TraceComponent miss is an Off harness setting",
        });
    }
    vm.add_service(TraceComponentMiss).map(|_| ())
}

fn bad(what: &str, message: impl Into<String>) -> VmError {
    VmError::Script { function: what.to_string(), message: message.into() }
}

fn read(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(Value, PropKind), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| bad(what, format!("{} declares no {name}", path(vm, o))))?;
    let kind = vm.space.classes.decl(p).map(|d| d.kind.clone()).ok_or_else(|| bad(what, format!("{name} undeclared")))?;
    Ok((vm.space.read(o, ow_object::ids::PropAddr::scalar(p))?.clone(), kind))
}

fn path(vm: &Vm, o: ObjRef) -> String {
    vm.space.heap.get(o).ok().and_then(|x| vm.space.classes.get_layout(x.class)).map_or_else(String::new, |l| l.path().to_string())
}

fn object(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<ObjRef>, VmError> {
    match read(vm, o, name, what)? {
        (Value::Object(x), PropKind::Object { .. }) => Ok(x),
        _ => Err(bad(what, format!("{name} is not declared as an object"))),
    }
}

fn boolean(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<bool, VmError> {
    match read(vm, o, name, what)? {
        (Value::Bool(b), PropKind::Bool) => Ok(b),
        _ => Err(bad(what, format!("{name} is not declared as a bool"))),
    }
}

/// A float or int field as a float (the shield's plain fields), else a data error.
fn number(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<f32, VmError> {
    match read(vm, o, name, what)? {
        (Value::Float(f), PropKind::Float | PropKind::FloatAttribute) => Ok(f),
        (Value::Int(i), PropKind::Int | PropKind::IntAttribute) => Ok(i as f32),
        _ => Err(bad(what, format!("{name} is not declared as a float or an int"))),
    }
}

fn resident(vm: &Vm, o: ObjRef) -> Result<(), VmError> {
    let x = vm.space.heap.get(o)?;
    let short = vm.space.classes.get_layout(x.class).is_some_and(|l| x.slots.len() < l.slot_count() as usize);
    if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || short {
        return Err(NotYet::not_read(format!("{}: an object the store has not loaded (a load is a write)", path(vm, o)), RECORD)
            .into());
    }
    Ok(())
}

fn is_a(vm: &Vm, o: ObjRef, wanted: &str) -> Result<bool, VmError> {
    let mut cursor = Some(vm.space.heap.get(o)?.class);
    let mut steps = 0;
    while let Some(c) = cursor.filter(|_| steps < 256) {
        steps += 1;
        let Some(l) = vm.space.classes.get_layout(c) else { return Ok(false) };
        if l.path().as_str().eq_ignore_ascii_case(wanted) {
            return Ok(true);
        }
        cursor = l.super_class();
    }
    Ok(false)
}

fn this(c: &NativeCall<'_>, what: &str) -> Result<ObjRef, VmError> {
    c.this.ok_or_else(|| bad(what, "called without a receiver"))
}

fn arg_object(c: &NativeCall<'_>, i: usize, what: &str) -> Result<Option<ObjRef>, VmError> {
    if i >= c.arg_count() {
        return Ok(None);
    }
    match c.arg(i)? {
        Value::Object(o) | Value::Interface(o) => Ok(*o),
        Value::None => Ok(None),
        other => Err(bad(what, format!("argument {i} is {}, not an object", other.kind_name()))),
    }
}

// --- TraceComponent -------------------------------------------------------------------------------------------------

/// What `TraceComponent` answers before any line check (module documentation): `Some(false)` for a miss with nothing
/// written, `None` when the component is attached (the line check). Reads only.
pub fn trace_component_gate(vm: &Vm, actor: ObjRef, component: Option<ObjRef>) -> Result<Option<bool>, VmError> {
    const WHAT: &str = "Actor.TraceComponent";
    let Some(component) = component else { return Ok(Some(false)) };
    resident(vm, component)?;
    if !boolean(vm, component, "bAttached", WHAT)? {
        return Ok(Some(false));
    }
    let known = match vm.service::<ow_world::actors::SceneLayer>() {
        Some(layer) => layer.try_borrow().map_err(|_| VmError::ServiceBorrowed("SceneLayer"))?.entry(component).is_some(),
        None => false,
    };
    // A component the record does not know, or one it records under another owner or that is stale, is refusal L,
    // as `GetBoundingCylinder` answers it (the hub's ruling on review of #804, item 1).
    if !known || !ow_world::actors::attached_to(vm, component, actor)? {
        return Err(NotYet::layer_absent(
            ow_world::world::bounding_cylinder::REFUSAL_L,
            ow_world::world::bounding_cylinder::BOUNDS_LAYER,
            ow_world::world::bounding_cylinder::RECORD,
        )
        .into());
    }
    Ok(None)
}

/// `TraceComponent`'s answer (module documentation): the gate, then the miss stand-in or the line check's
/// `LayerAbsent`. No out is written.
pub fn trace_answer(vm: &mut Vm, actor: ObjRef, component: Option<ObjRef>) -> Result<bool, VmError> {
    match trace_component_gate(vm, actor, component)? {
        Some(answer) => Ok(answer),
        None if vm.service::<TraceComponentMiss>().is_some() => {
            vm.log.push(TRACE_MISS_LINE.to_string());
            Ok(false)
        }
        None => Err(NotYet::layer_absent(TRACE_LINE_CHECK, TRACE_LAYER, RECORD).into()),
    }
}

fn trace_component(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "Actor.TraceComponent";
    let actor = this(c, WHAT)?;
    let component = arg_object(c, 2, WHAT)?;
    Ok(Value::Bool(trace_answer(c.vm, actor, component)?))
}

// --- TryFullBodyGib -------------------------------------------------------------------------------------------------

/// Strictly scalar property lookup (`array_dim == 1`), write-free and load-free.
fn scalar_prop(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, PropKind), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| bad(what, format!("{} declares no {name}", path(vm, o))))?;
    let decl = vm.space.classes.decl(p).ok_or_else(|| bad(what, format!("{name} undeclared")))?;
    if decl.array_dim != 1 {
        return Err(bad(what, format!("{name} has array_dim {}, expected 1", decl.array_dim)));
    }
    Ok((p, decl.kind.clone()))
}

fn scalar_bool(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<bool, VmError> {
    let (p, kind) = scalar_prop(vm, o, name, what)?;
    if !matches!(kind, PropKind::Bool) {
        return Err(bad(what, format!("{name} is not declared as a bool")));
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Bool(b) => Ok(*b),
        other => Err(bad(what, format!("{name} holds {}, not a bool", other.kind_name()))),
    }
}

fn scalar_bool_prop(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, bool), VmError> {
    let (p, kind) = scalar_prop(vm, o, name, what)?;
    if !matches!(kind, PropKind::Bool) {
        return Err(bad(what, format!("{name} is not declared as a bool")));
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Bool(b) => Ok((p, *b)),
        other => Err(bad(what, format!("{name} holds {}, not a bool", other.kind_name()))),
    }
}

fn scalar_int(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<i32, VmError> {
    let (p, kind) = scalar_prop(vm, o, name, what)?;
    if !matches!(kind, PropKind::Int) {
        return Err(bad(what, format!("{name} is not declared as an int")));
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Int(n) => Ok(*n),
        other => Err(bad(what, format!("{name} holds {}, not an int", other.kind_name()))),
    }
}

fn scalar_byte(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<u8, VmError> {
    let (p, kind) = scalar_prop(vm, o, name, what)?;
    if !matches!(kind, PropKind::Byte { .. }) {
        return Err(bad(what, format!("{name} is not declared as a byte")));
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Byte(b) => Ok(*b),
        other => Err(bad(what, format!("{name} holds {}, not a byte", other.kind_name()))),
    }
}

fn read_obj_array(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Vec<Option<ObjRef>>, VmError> {
    let (p, kind) = scalar_prop(vm, o, name, what)?;
    let PropKind::Array(inner) = kind else {
        return Err(bad(what, format!("{name} is not declared as an array")));
    };
    if !matches!(inner.as_ref(), PropKind::Object { .. }) {
        return Err(bad(what, format!("{name} is not declared as an array of objects")));
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for (i, item) in items.iter().enumerate() {
                match item {
                    Value::Object(x) => out.push(*x),
                    Value::None => out.push(None),
                    other => return Err(bad(what, format!("{name}[{i}] holds {}, not an object", other.kind_name()))),
                }
            }
            Ok(out)
        }
        other => Err(bad(what, format!("{name} holds {}, not an array", other.kind_name()))),
    }
}

fn check_write(vm: &Vm, o: ObjRef, prop: PropId, value: &Value) -> Result<(), VmError> {
    vm.space
        .heap
        .check_write_in(&vm.space.classes, o, PropAddr::scalar(prop), &[], value)
        .map_err(VmError::from)
}

fn headless_presentation(vm: &Vm) -> bool {
    vm.service::<crate::bleed_natives::HeadlessPresentation>().is_some()
}

fn gib_world_info_opt(vm: &Vm, pawn: ObjRef, what: &str) -> Result<Option<ObjRef>, VmError> {
    let class = vm.space.heap.get(pawn)?.class;
    if vm.space.prop(class, "WorldInfo").is_some() {
        return scalar_object(vm, pawn, "WorldInfo", what);
    }
    if vm.service::<crate::hit::CombatState>().is_some() {
        return with_state(vm, |s| s.world);
    }
    Ok(None)
}

fn gib_world_globals(vm: &Vm) -> Result<Option<ObjRef>, VmError> {
    match vm.service::<ow_world::query::WorldQuery>() {
        Some(q) => Ok(q.try_borrow().map_err(|_| VmError::ServiceBorrowed("WorldQuery"))?.globals()),
        None => Ok(None),
    }
}

/// Checks `Default__GameInfo.GoreLevel > 0` strictly load-free (if `Engine.GameInfo`'s CDO is already resident in the
/// heap, reads `GoreLevel`; otherwise `false`; `NATIVE_TRY_FULL_BODY_GIB.md` §1.5 step 3).
fn should_censor_gore(vm: &Vm, what: &str) -> Result<bool, VmError> {
    let Some(gi_class) = vm.space.classes.by_path("Engine.GameInfo") else {
        return Ok(false);
    };
    let cdo = vm.space.heap.handles().into_iter().find(|&h| {
        vm.space
            .heap
            .get(h)
            .is_ok_and(|obj| matches!(obj.origin, Origin::Default { class } if class == gi_class))
    });
    let Some(cdo) = cdo else {
        return Ok(false);
    };
    if resident(vm, cdo).is_err() {
        return Ok(false);
    }
    Ok(scalar_int(vm, cdo, "GoreLevel", what)? > 0)
}

enum StructFieldLookup<'a> {
    Missing,
    Scalar(&'a ow_object::layout::PropertyDecl, &'a Value),
}

fn struct_scalar_field<'a>(
    vm: &'a Vm,
    sv: &'a StructValue,
    name: &str,
    what: &str,
) -> Result<StructFieldLookup<'a>, VmError> {
    let layout = vm
        .space
        .classes
        .struct_layout(sv.ty)
        .ok_or_else(|| bad(what, "TargetableAllegianceMap struct has no layout"))?;
    let Some(nid) = vm.space.names.find(name) else {
        return Ok(StructFieldLookup::Missing);
    };
    let Some((idx, decl)) = layout.field(nid) else {
        return Ok(StructFieldLookup::Missing);
    };
    if decl.array_dim != 1 {
        return Err(bad(
            what,
            format!("TargetableAllegianceMap.{name} has array_dim {}, expected 1", decl.array_dim),
        ));
    }
    let val = sv
        .fields
        .get(idx as usize)
        .ok_or_else(|| bad(what, format!("TargetableAllegianceMap.{name} field slot {idx} out of bounds")))?;
    Ok(StructFieldLookup::Scalar(decl, val))
}

fn sparse_elements_empty(vm: &Vm, sv: &StructValue, what: &str) -> Result<Option<bool>, VmError> {
    let StructFieldLookup::Scalar(elems_decl, elems_val) = struct_scalar_field(vm, sv, "Elements", what)? else {
        return Ok(None);
    };
    let total: usize = match &elems_decl.kind {
        PropKind::Array(_) => match elems_val {
            Value::Array(items) => items.len(),
            other => {
                return Err(bad(
                    what,
                    format!("TargetableAllegianceMap.Elements holds {}, not an array", other.kind_name()),
                ));
            }
        },
        PropKind::Struct(arr_sid) => {
            let Value::Struct(arr_sv) = elems_val else {
                return Err(bad(
                    what,
                    format!("TargetableAllegianceMap.Elements holds {}, not an Array_Mirror struct", elems_val.kind_name()),
                ));
            };
            if arr_sv.ty != *arr_sid {
                return Err(bad(what, "TargetableAllegianceMap.Elements has wrong struct type"));
            }
            match struct_scalar_field(vm, arr_sv, "ArrayNum", what)? {
                StructFieldLookup::Scalar(num_decl, num_val) => {
                    if !matches!(num_decl.kind, PropKind::Int) {
                        return Err(bad(
                            what,
                            format!("TargetableAllegianceMap.ArrayNum is declared as {:?}, expected an int", num_decl.kind),
                        ));
                    }
                    match num_val {
                        Value::Int(n) if *n >= 0 => *n as usize,
                        Value::Int(n) => {
                            return Err(bad(what, format!("TargetableAllegianceMap ArrayNum is negative ({n})")));
                        }
                        other => {
                            return Err(bad(
                                what,
                                format!("TargetableAllegianceMap.ArrayNum holds {}, not an int", other.kind_name()),
                            ));
                        }
                    }
                }
                StructFieldLookup::Missing => return Ok(None),
            }
        }
        other => {
            return Err(bad(
                what,
                format!("TargetableAllegianceMap.Elements is declared as {other:?}, expected an array or Array_Mirror struct"),
            ));
        }
    };
    let free: usize = match struct_scalar_field(vm, sv, "NumFreeIndices", what)? {
        StructFieldLookup::Scalar(free_decl, free_val) => {
            if !matches!(free_decl.kind, PropKind::Int) {
                return Err(bad(
                    what,
                    format!("TargetableAllegianceMap.NumFreeIndices is declared as {:?}, expected an int", free_decl.kind),
                ));
            }
            match free_val {
                Value::Int(n) if *n >= 0 && (*n as usize) <= total => *n as usize,
                Value::Int(n) => {
                    return Err(bad(what, format!("TargetableAllegianceMap NumFreeIndices ({n}) out of range 0..={total}")));
                }
                other => {
                    return Err(bad(
                        what,
                        format!("TargetableAllegianceMap.NumFreeIndices holds {}, not an int", other.kind_name()),
                    ));
                }
            }
        }
        StructFieldLookup::Missing => 0,
    };
    Ok(Some(total <= free))
}

fn targetable_allegiance_map_empty(vm: &Vm, tl: ObjRef, what: &str) -> Result<bool, VmError> {
    let (p, kind) = scalar_prop(vm, tl, "TargetableAllegianceMap", what)?;
    let val = vm.space.read(tl, PropAddr::scalar(p))?;
    match kind {
        PropKind::Struct(sid) => {
            let Value::Struct(sv) = val else {
                return Err(bad(what, format!("TargetableAllegianceMap holds {}, not a struct", val.kind_name())));
            };
            if sv.ty != sid {
                return Err(bad(what, "TargetableAllegianceMap has wrong struct type"));
            }
            if let StructFieldLookup::Scalar(pairs_decl, pairs_val) = struct_scalar_field(vm, sv, "Pairs", what)? {
                let PropKind::Struct(pairs_sid) = &pairs_decl.kind else {
                    return Err(bad(
                        what,
                        format!("TargetableAllegianceMap.Pairs is declared as {:?}, expected a Set_Mirror struct", pairs_decl.kind),
                    ));
                };
                let Value::Struct(pairs_sv) = pairs_val else {
                    return Err(bad(
                        what,
                        format!("TargetableAllegianceMap.Pairs holds {}, not a Set_Mirror struct", pairs_val.kind_name()),
                    ));
                };
                if pairs_sv.ty != *pairs_sid {
                    return Err(bad(what, "TargetableAllegianceMap.Pairs has wrong struct type"));
                }
                if let StructFieldLookup::Scalar(sparse_decl, sparse_val) =
                    struct_scalar_field(vm, pairs_sv, "Elements", what)?
                {
                    let PropKind::Struct(sparse_sid) = &sparse_decl.kind else {
                        return Err(bad(
                            what,
                            format!(
                                "TargetableAllegianceMap.Pairs.Elements is declared as {:?}, expected a SparseArray_Mirror struct",
                                sparse_decl.kind
                            ),
                        ));
                    };
                    let Value::Struct(sparse_sv) = sparse_val else {
                        return Err(bad(
                            what,
                            format!(
                                "TargetableAllegianceMap.Pairs.Elements holds {}, not a SparseArray_Mirror struct",
                                sparse_val.kind_name()
                            ),
                        ));
                    };
                    if sparse_sv.ty != *sparse_sid {
                        return Err(bad(what, "TargetableAllegianceMap.Pairs.Elements has wrong struct type"));
                    }
                    if let Some(empty) = sparse_elements_empty(vm, sparse_sv, what)? {
                        return Ok(empty);
                    }
                }
            }
            if let Some(empty) = sparse_elements_empty(vm, sv, what)? {
                return Ok(empty);
            }
            let zero = vm
                .space
                .classes
                .struct_layout(sid)
                .ok_or_else(|| bad(what, "TargetableAllegianceMap struct has no layout"))?
                .zero();
            Ok(ow_object::value::same_value(val, zero))
        }
        PropKind::Array(_) => match val {
            Value::Array(items) => Ok(items.is_empty()),
            other => Err(bad(what, format!("TargetableAllegianceMap holds {}, not an array", other.kind_name()))),
        },
        other => Err(bad(what, format!("TargetableAllegianceMap is declared as {other:?}, expected a struct or array"))),
    }
}

/// Checks `GearboxEngineGlobals.TheTargetableList` (`2026-12-05-07` & `NATIVE_TRY_FULL_BODY_GIB.md` §1.5 step 7):
/// exact no-op when globals absent, `TheTargetableList == None`, or both `FullTargetableList` and
/// `TargetableAllegianceMap` are empty; strict typed `NotRead` unconditionally when populated.
fn check_targetable_list_empty(vm: &Vm, what: &str) -> Result<(), VmError> {
    let Some(globals) = gib_world_globals(vm)? else {
        return Ok(());
    };
    resident(vm, globals)?;
    let g_class = vm.space.heap.get(globals)?.class;
    if vm.space.prop(g_class, "TheTargetableList").is_none() {
        return Ok(());
    }
    let Some(tl) = scalar_object(vm, globals, "TheTargetableList", what)? else {
        return Ok(());
    };
    resident(vm, tl)?;
    let (p_list, kind) = scalar_prop(vm, tl, "FullTargetableList", what)?;
    if !matches!(kind, PropKind::Array(_)) {
        return Err(bad(what, "FullTargetableList is not declared as an array"));
    }
    let list_empty = match vm.space.read(tl, PropAddr::scalar(p_list))? {
        Value::Array(items) => items.is_empty(),
        other => return Err(bad(what, format!("FullTargetableList holds {}, not an array", other.kind_name()))),
    };
    let map_empty = targetable_allegiance_map_empty(vm, tl, what)?;
    if !list_empty {
        return Err(NotYet::not_read(GIB_TARGETABLE_LIST_NOT_READ, RECORD_TRY_GIB).into());
    }
    if !map_empty {
        return Err(NotYet::not_read(GIB_TARGETABLE_MAP_NOT_READ, RECORD_TRY_GIB).into());
    }
    Ok(())
}

/// Validated `GearboxPawn.DyingScream` (`Engine.AkEvent.AkPlayingInfo`) snapshot for preflight & `Off`-mode clearing.
struct DyingScreamInfo {
    prop: PropId,
    cleared: Value,
    active: bool,
    source_component: Option<ObjRef>,
    ak_playing_id: i32,
}

/// Validates `GearboxPawn.DyingScream` (`Engine.AkEvent.AkPlayingInfo`) and captures both whether an active sound
/// record is present (`SourceComponent != None && AkPlayingId != 0`) and its cleared struct value.
fn dying_scream_info(vm: &Vm, pawn: ObjRef, what: &str) -> Result<DyingScreamInfo, VmError> {
    let (prop, kind) = scalar_prop(vm, pawn, "DyingScream", what)?;
    let PropKind::Struct(sid) = kind else {
        return Err(bad(what, "DyingScream is not declared as an AkPlayingInfo struct"));
    };
    let layout = vm
        .space
        .classes
        .struct_layout(sid)
        .ok_or_else(|| bad(what, "DyingScream struct has no layout"))?;
    let field_idx = |name: &str| -> Result<(usize, &PropKind), VmError> {
        let nid = vm
            .space
            .names
            .find(name)
            .ok_or_else(|| bad(what, format!("AkPlayingInfo declares no {name}")))?;
        let (idx, decl) = layout
            .field(nid)
            .ok_or_else(|| bad(what, format!("AkPlayingInfo declares no {name}")))?;
        if decl.array_dim != 1 {
            return Err(bad(what, format!("AkPlayingInfo.{name} has array_dim {}, expected 1", decl.array_dim)));
        }
        Ok((idx as usize, &decl.kind))
    };
    let (f_src, k_src) = field_idx("SourceComponent")?;
    if !matches!(k_src, PropKind::Object { .. }) {
        return Err(bad(what, "AkPlayingInfo.SourceComponent is not declared as an object/component"));
    }
    let (f_id, k_id) = field_idx("AkPlayingId")?;
    if !matches!(k_id, PropKind::Int) {
        return Err(bad(what, "AkPlayingInfo.AkPlayingId is not declared as an int"));
    }
    let Value::Struct(sv) = vm.space.read(pawn, PropAddr::scalar(prop))? else {
        return Err(bad(what, "DyingScream does not hold a struct"));
    };
    if sv.ty != sid {
        return Err(bad(what, "DyingScream has wrong struct type"));
    }
    let src = match sv.fields.get(f_src) {
        Some(Value::Object(o)) => *o,
        Some(Value::None) => None,
        Some(other) => {
            return Err(bad(what, format!("DyingScream.SourceComponent holds {}, not an object", other.kind_name())));
        }
        None => return Err(bad(what, "DyingScream missing SourceComponent")),
    };
    let id = match sv.fields.get(f_id) {
        Some(Value::Int(n)) => *n,
        Some(other) => return Err(bad(what, format!("DyingScream.AkPlayingId holds {}, not an int", other.kind_name()))),
        None => return Err(bad(what, "DyingScream missing AkPlayingId")),
    };
    let mut cleared_fields = sv.fields.clone();
    if let Some(slot) = cleared_fields.get_mut(f_src) {
        *slot = Value::Object(None);
    }
    if let Some(slot) = cleared_fields.get_mut(f_id) {
        *slot = Value::Int(0);
    }
    let cleared = Value::Struct(std::rc::Rc::new(StructValue { ty: sid, fields: cleared_fields }));
    Ok(DyingScreamInfo {
        prop,
        cleared,
        active: src.is_some() && id != 0,
        source_component: src,
        ak_playing_id: id,
    })
}

/// Checks `InstigatedBy` (`WillowPlayerController.PlayerStats`; Approved Hub Ruling R2 in `2026-12-05-06` &
/// `NATIVE_TRY_FULL_BODY_GIB.md` §1.5 step 9): exact no-op when `None`, non-player controller, or `PlayerStats == None`;
/// strict typed `NotRead` unconditionally when `PlayerStats != None`.
fn check_instigator_stats(vm: &Vm, instigated_by: Option<ObjRef>, what: &str) -> Result<(), VmError> {
    let Some(inst) = instigated_by else {
        return Ok(());
    };
    if !is_a(vm, inst, "WillowGame.WillowPlayerController")? {
        return Ok(());
    }
    resident(vm, inst)?;
    if scalar_object(vm, inst, "PlayerStats", what)?.is_some() {
        return Err(NotYet::not_read(GIB_PLAYER_STATS_NOT_READ, RECORD_TRY_GIB).into());
    }
    Ok(())
}

fn resolve_check_go_to_dying_state(vm: &Vm, pawn: ObjRef, what: &str) -> Result<FuncId, VmError> {
    match ow_vm::states::find_loaded_event(vm, pawn, "CheckGoToDyingState")? {
        Some(Some(f)) => Ok(f),
        Some(None) => Err(bad(what, format!("{} declares no CheckGoToDyingState", path(vm, pawn)))),
        None => Err(NotYet::not_read(
            "TryFullBodyGib: CheckGoToDyingState class or state code is not loaded (a load is a write)",
            RECORD_TRY_GIB,
        )
        .into()),
    }
}

fn scalar_float(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<f32, VmError> {
    let (p, kind) = scalar_prop(vm, o, name, what)?;
    if !matches!(kind, PropKind::Float) {
        return Err(bad(what, format!("{name} is not declared as a float")));
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Float(f) if f.is_finite() => Ok(*f),
        Value::Float(f) => Err(bad(what, format!("{name} is non-finite ({f})"))),
        other => Err(bad(what, format!("{name} holds {}, not a float", other.kind_name()))),
    }
}

fn scalar_object(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<ObjRef>, VmError> {
    let (p, kind) = scalar_prop(vm, o, name, what)?;
    if !matches!(kind, PropKind::Object { .. }) {
        return Err(bad(what, format!("{name} is not declared as an object")));
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Object(x) => Ok(*x),
        Value::None => Ok(None),
        other => Err(bad(what, format!("{name} holds {}, not an object", other.kind_name()))),
    }
}

fn gib_world_info(vm: &Vm, pawn: ObjRef, what: &str) -> Result<ObjRef, VmError> {
    gib_world_info_opt(vm, pawn, what)?
        .ok_or_else(|| NotYet::layer_absent("the world's WorldInfo", "ow-world (World::new)", RECORD_TRY_GIB).into())
}

fn check_health_pool_residency(vm: &Vm, pawn: ObjRef, what: &str) -> Result<(), VmError> {
    let class = vm.space.heap.get(pawn)?.class;
    if vm.space.prop(class, "HealthPool").is_none() {
        return Ok(());
    }
    let (p, kind) = scalar_prop(vm, pawn, "HealthPool", what)?;
    if !matches!(kind, PropKind::Struct(_)) {
        return Err(bad(what, "HealthPool is not declared as a ResourcePoolReference struct"));
    }
    let val = vm.space.read(pawn, PropAddr::scalar(p))?;
    let r = ow_world::pools::read_ref(&vm.space, val)?;
    if let Some(m) = r.manager {
        resident(vm, m)?;
    }
    if let (_, Some(pool)) = ow_world::pools::resolve(&vm.space, r)? {
        resident(vm, pool)?;
    }
    Ok(())
}

/// Scans `death_def.GibTriggers` (`Array<BodyHitRegionDefinition.GoreTriggerData>`) read-only by object/class
/// identity (`NATIVE_TRY_FULL_BODY_GIB.md` §1.2 step 3; UNVERIFIED in game).
fn matches_gib_triggers(
    vm: &Vm,
    death_def: ObjRef,
    damage_ratio: f32,
    damage_type: Option<ClassId>,
    damage_type_def: Option<ObjRef>,
    what: &str,
) -> Result<bool, VmError> {
    let (p_triggers, kind) = scalar_prop(vm, death_def, "GibTriggers", what)?;
    let PropKind::Array(elem_kind) = kind else {
        return Err(bad(what, "MyDeathDef.GibTriggers is not declared as an array"));
    };
    let PropKind::Struct(trig_sid) = *elem_kind else {
        return Err(bad(what, "MyDeathDef.GibTriggers is not declared as an array of structs"));
    };
    let layout = vm
        .space
        .classes
        .struct_layout(trig_sid)
        .ok_or_else(|| bad(what, "GoreTriggerData struct has no layout"))?;
    let field_idx = |name: &str| -> Result<(usize, &PropKind), VmError> {
        let nid = vm
            .space
            .names
            .find(name)
            .ok_or_else(|| bad(what, format!("GoreTriggerData declares no {name}")))?;
        let (idx, decl) = layout
            .field(nid)
            .ok_or_else(|| bad(what, format!("GoreTriggerData declares no {name}")))?;
        if decl.array_dim != 1 {
            return Err(bad(what, format!("GoreTriggerData.{name} has array_dim {}, expected 1", decl.array_dim)));
        }
        Ok((idx as usize, &decl.kind))
    };
    let (f_thresh, k_thresh) = field_idx("HealthPctDamageThreshold")?;
    if !matches!(k_thresh, PropKind::Float) {
        return Err(bad(what, "GoreTriggerData.HealthPctDamageThreshold is not declared as a float"));
    }
    let (f_type, k_type) = field_idx("DamageTypeTrigger")?;
    if !matches!(k_type, PropKind::Object { .. }) {
        return Err(bad(what, "GoreTriggerData.DamageTypeTrigger is not declared as an object"));
    }
    let (f_src, k_src) = field_idx("DamageSourceTrigger")?;
    if !matches!(k_src, PropKind::Class { .. }) {
        return Err(bad(what, "GoreTriggerData.DamageSourceTrigger is not declared as a class"));
    }

    let Value::Array(items) = vm.space.read(death_def, PropAddr::scalar(p_triggers))? else {
        return Err(bad(what, "GibTriggers does not hold an array"));
    };
    for (i, item) in items.iter().enumerate() {
        let Value::Struct(sv) = item else {
            return Err(bad(what, format!("GibTriggers[{i}] is not a struct")));
        };
        if sv.ty != trig_sid {
            return Err(bad(what, format!("GibTriggers[{i}] has wrong struct type")));
        }
        let threshold = match sv.fields.get(f_thresh) {
            Some(Value::Float(f)) if f.is_finite() => *f,
            Some(Value::Float(f)) => return Err(bad(what, format!("GibTriggers[{i}].HealthPctDamageThreshold is non-finite ({f})"))),
            Some(other) => return Err(bad(what, format!("GibTriggers[{i}].HealthPctDamageThreshold holds {}, not a float", other.kind_name()))),
            None => return Err(bad(what, format!("GibTriggers[{i}] missing HealthPctDamageThreshold"))),
        };
        let type_trigger = match sv.fields.get(f_type) {
            Some(Value::Object(o)) => *o,
            Some(Value::None) => None,
            Some(other) => return Err(bad(what, format!("GibTriggers[{i}].DamageTypeTrigger holds {}, not an object", other.kind_name()))),
            None => return Err(bad(what, format!("GibTriggers[{i}] missing DamageTypeTrigger"))),
        };
        let src_trigger = match sv.fields.get(f_src) {
            Some(Value::Class(c)) => *c,
            Some(Value::None) => None,
            Some(other) => return Err(bad(what, format!("GibTriggers[{i}].DamageSourceTrigger holds {}, not a class", other.kind_name()))),
            None => return Err(bad(what, format!("GibTriggers[{i}] missing DamageSourceTrigger"))),
        };
        let threshold_ok = threshold <= damage_ratio;
        let type_ok = type_trigger.is_none() || type_trigger == damage_type_def;
        let src_ok = match src_trigger {
            None => true,
            Some(src) => damage_type.is_some_and(|dt| vm.space.classes.is_child_of(dt, src)),
        };
        if threshold_ok && type_ok && src_ok {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `WillowPawn.TryFullBodyGib(Damage, InstigatedBy, DamageType, DamageTypeDefinition, HitLocation, Momentum)` in
/// `ParityMode::Off` (`NATIVE_TRY_FULL_BODY_GIB.md` §1 & §1.5; UNVERIFIED in the running game). Write-free and
/// load-free whenever the gib does not trigger or preflight refuses; on `WillowPlayerPawn`, never gibs and dispatches
/// script `CheckGoToDyingState()`; on non-player `WillowPawn`s (`WillowPawn`, `WillowAIPawn`, `WillowAICranePawn`,
/// `DeployableTurretActor`), runs §1.5 `FullBodyGib` execution and trailing `CheckGoToDyingState()`.
pub(crate) fn try_full_body_gib(
    vm: &mut Vm,
    pawn: ObjRef,
    damage: f32,
    instigated_by: Option<ObjRef>,
    damage_type: Option<ClassId>,
    damage_type_def: Option<ObjRef>,
) -> Result<bool, VmError> {
    const WHAT: &str = "WillowPawn.TryFullBodyGib";
    if vm.parity != ParityMode::Off {
        return Err(NotYet::not_ported(
            "WillowPawn.TryFullBodyGib: Off-only native (Reference leaves unbound)",
            RECORD_TRY_GIB,
        )
        .into());
    }
    resident(vm, pawn)?;
    let (p_gibbed, gibbed) = scalar_bool_prop(vm, pawn, "bGibbed", WHAT)?;
    let death = scalar_object(vm, pawn, "MyDeathDef", WHAT)?;
    if gibbed || death.is_none() {
        return Ok(gibbed);
    }
    let death_def = death.expect("checked Some above");
    let (p_server_gibbed, server_gibbed) = scalar_bool_prop(vm, pawn, "bDidServerGibPawn", WHAT)?;
    if !damage.is_finite() {
        return Err(bad(WHAT, format!("Damage is non-finite ({damage})")));
    }

    if !server_gibbed {
        check_health_pool_residency(vm, pawn, WHAT)?;
        let health = ow_world::pools::get_health(&vm.space, pawn)?;
        if !health.is_finite() {
            return Err(bad(WHAT, format!("GetHealth() is non-finite ({health})")));
        }
        if health > 0.0 {
            return Ok(false);
        }
        let max_health = ow_world::pools::get_max_health(&vm.space, pawn)?;
        if !max_health.is_finite() {
            return Err(bad(WHAT, format!("GetMaxHealth() is non-finite ({max_health})")));
        }
        let damage_ratio = if max_health <= 0.0 { 1.0 } else { damage / max_health };
        if !damage_ratio.is_finite() {
            return Err(bad(WHAT, format!("damage_ratio is non-finite ({damage_ratio})")));
        }
        resident(vm, death_def)?;
        if !matches_gib_triggers(vm, death_def, damage_ratio, damage_type, damage_type_def, WHAT)? {
            return Ok(false);
        }
        let world = gib_world_info(vm, pawn, WHAT)?;
        resident(vm, world)?;
        let time_seconds = scalar_float(vm, world, "TimeSeconds", WHAT)?;
        let death_time = scalar_float(vm, pawn, "DeathTime", WHAT)?;
        if (time_seconds - death_time).abs() >= 0.0001 {
            return Ok(false);
        }
    }

    let marks = |vm: &Vm| {
        (
            vm.space.heap.committed_writes(),
            vm.rng.draws(),
            vm.defs.load_transitions(),
            vm.class_code_loads(),
        )
    };
    let wrap = |vm: &mut Vm, before: (u64, u64, u64, u64), err: VmError| -> VmError {
        let committed = marks(vm) != before;
        let out = match err {
            VmError::NotYet(n) if committed => n.after_partial_writes().into(),
            other => other,
        };
        if committed && vm.service::<crate::hit::CombatState>().is_some() {
            let _ = with_state(vm, |s| {
                if s.partial_commit_stop.is_none() {
                    s.partial_commit_stop = Some(out.clone());
                }
            });
        }
        out
    };

    // Gib execution reached: WillowPlayerPawn's FullBodyGib override never gibs and dispatches CheckGoToDyingState()
    // once, followed immediately by TryFullBodyGib's trailing CheckGoToDyingState() dispatch (two sequential
    // state-aware dispatches; NATIVE_TRY_FULL_BODY_GIB.md §§1.2, 1.4).
    if is_a(vm, pawn, "WillowGame.WillowPlayerPawn")? {
        let first = resolve_check_go_to_dying_state(vm, pawn, WHAT)?;
        vm.check_call(first, Vec::new())?;
        let before = marks(vm);
        vm.call(first, Some(pawn), Vec::new()).map_err(|e| wrap(vm, before, e))?;
        let second = resolve_check_go_to_dying_state(vm, pawn, WHAT).map_err(|e| wrap(vm, before, e))?;
        vm.check_call(second, Vec::new()).map_err(|e| wrap(vm, before, e))?;
        vm.call(second, Some(pawn), Vec::new()).map_err(|e| wrap(vm, before, e))?;
        return scalar_bool(vm, pawn, "bGibbed", WHAT).map_err(|e| wrap(vm, before, e));
    }

    if !is_a(vm, pawn, "WillowGame.WillowPawn")? {
        return Err(NotYet::not_read(THE_GIB, RECORD_TRY_GIB).into());
    }

    // ---- §1.5 FullBodyGib preflight (branch-scoped, strictly load-free and write-free before any write) ----------
    resident(vm, death_def)?;
    let censor_gibs = scalar_bool(vm, death_def, "bCensorGibs", WHAT)?;
    let censored = censor_gibs && should_censor_gore(vm, WHAT)?;

    let (p_net_dirty, _) = scalar_bool_prop(vm, pawn, "bNetDirty", WHAT)?;
    let (p_skip_hidden_rep, _) = scalar_bool_prop(vm, pawn, "bSkipHiddenReplication", WHAT)?;
    let world_opt = gib_world_info_opt(vm, pawn, WHAT)?;
    let do_server_flags = match world_opt {
        Some(w) => {
            resident(vm, w)?;
            scalar_byte(vm, w, "NetMode", WHAT)? != NM_CLIENT
        }
        None => false,
    };
    check_instigator_stats(vm, instigated_by, WHAT)?;
    let check_dying_fn = resolve_check_go_to_dying_state(vm, pawn, WHAT)?;
    vm.check_call(check_dying_fn, Vec::new())?;

    let bpd = if !censored {
        let bpd = scalar_object(vm, death_def, "BehaviorProviderDefinition", WHAT)?;
        if bpd.is_some() {
            let has_hook = vm.service::<crate::hit::CombatState>().is_some()
                && with_state(vm, |s| s.on_behavior_event.is_some())?;
            if !has_hook {
                return Err(NotYet::layer_absent(
                    "BodyClassDeathDefinition.OnDeathGib behavior provider dispatch",
                    "ow-combat (CombatState.on_behavior_event / Run)",
                    RECORD_TRY_GIB,
                )
                .into());
            }
        }
        let (p_hidden, cur_hidden) = scalar_bool_prop(vm, pawn, "bHidden", WHAT)?;
        let comps = read_obj_array(vm, pawn, "Components", WHAT)?;
        if !cur_hidden && !comps.is_empty() && !headless_presentation(vm) {
            return Err(NotYet::not_ported("Actor.SetHidden: ForceUpdateComponents", crate::bleed_natives::RECORD).into());
        }
        check_targetable_list_empty(vm, WHAT)?;
        // NATIVE_TRY_FULL_BODY_GIB.md §1.5: empty DyingScream is a native no-op; active DyingScream refuses under
        // either HeadlessPresentation setting (do not extend 2026-12-04-05 to clear an active record). An explicit
        // Off-only `HeadlessDyingScream` opt-in clears SourceComponent/AkPlayingId after write preflight (UNVERIFIED).
        let scream = dying_scream_info(vm, pawn, WHAT)?;
        if scream.active {
            if !crate::bleed_natives::headless_dying_scream(vm) {
                return Err(NotYet::not_ported(GIB_DYING_SCREAM_NOT_PORTED, RECORD_TRY_GIB).into());
            }
            check_write(vm, pawn, scream.prop, &scream.cleared)?;
        }
        check_write(vm, pawn, p_gibbed, &Value::Bool(true))?;
        if !cur_hidden {
            check_write(vm, pawn, p_hidden, &Value::Bool(true))?;
            check_write(vm, pawn, p_net_dirty, &Value::Bool(true))?;
        }
        bpd
    } else {
        None
    };

    if do_server_flags {
        check_write(vm, pawn, p_server_gibbed, &Value::Bool(true))?;
        check_write(vm, pawn, p_net_dirty, &Value::Bool(true))?;
        check_write(vm, pawn, p_skip_hidden_rep, &Value::Bool(true))?;
    }

    // ---- §1.5 FullBodyGib commit (every post-mutation error carries after_partial_writes) ------------------------
    let before = marks(vm);
    if !censored {
        vm.space.write(pawn, PropAddr::scalar(p_gibbed), Value::Bool(true))?;

        if bpd.is_some() {
            let hook = if vm.service::<crate::hit::CombatState>().is_some() {
                with_state(vm, |s| s.on_behavior_event.clone()).map_err(|e| wrap(vm, before, e))?
            } else {
                None
            };
            let Some(hook) = hook else {
                return Err(wrap(
                    vm,
                    before,
                    NotYet::layer_absent(
                        "BodyClassDeathDefinition.OnDeathGib behavior provider dispatch",
                        "ow-combat (CombatState.on_behavior_event / Run)",
                        RECORD_TRY_GIB,
                    )
                    .into(),
                ));
            };
            let shown = crate::hit::access::name_of(vm, pawn);
            crate::hit::note(vm, format!("OnDeathGib pawn={shown}")).map_err(|e| wrap(vm, before, e))?;
            hook(
                vm,
                &crate::death::BehaviorEvent {
                    pawn,
                    definition: Some(death_def),
                    killer: instigated_by,
                    name: "OnDeathGib".to_string(),
                    broadcast: false,
                    target: crate::death::BehaviorTarget::Death,
                    payload: None,
                },
            )
            .map_err(|e| wrap(vm, before, e))?;
        }

        // Actor.SetHidden(true) — live re-check after OnDeathGib.
        let (p_hidden, cur_hidden) = scalar_bool_prop(vm, pawn, "bHidden", WHAT).map_err(|e| wrap(vm, before, e))?;
        let comps = read_obj_array(vm, pawn, "Components", WHAT).map_err(|e| wrap(vm, before, e))?;
        if !cur_hidden {
            if !comps.is_empty() {
                if !headless_presentation(vm) {
                    return Err(wrap(
                        vm,
                        before,
                        NotYet::not_ported("Actor.SetHidden: ForceUpdateComponents", crate::bleed_natives::RECORD).into(),
                    ));
                }
                vm.log.push(crate::bleed_natives::SET_HIDDEN_HEADLESS_LINE.to_string());
                crate::bleed_natives::record_presentation_event(
                    vm,
                    crate::bleed_natives::OffPresentationEvent::SetHidden {
                        actor: pawn,
                        hidden: true,
                    },
                );
            }
            vm.space
                .write(pawn, PropAddr::scalar(p_hidden), Value::Bool(true))
                .map_err(|e| wrap(vm, before, e.into()))?;
            vm.space
                .write(pawn, PropAddr::scalar(p_net_dirty), Value::Bool(true))
                .map_err(|e| wrap(vm, before, e.into()))?;
        }

        // GearboxEngineGlobals.TheTargetableList — live re-check after OnDeathGib.
        check_targetable_list_empty(vm, WHAT).map_err(|e| wrap(vm, before, e))?;

        // GearboxPawn.DyingScream — live re-check after OnDeathGib (active record refuses under HeadlessPresentation
        // alone; cleared when explicit Off-only HeadlessDyingScream is enabled, UNVERIFIED in game).
        let scream = dying_scream_info(vm, pawn, WHAT).map_err(|e| wrap(vm, before, e))?;
        if scream.active {
            if !crate::bleed_natives::headless_dying_scream(vm) {
                return Err(wrap(
                    vm,
                    before,
                    NotYet::not_ported(GIB_DYING_SCREAM_NOT_PORTED, RECORD_TRY_GIB).into(),
                ));
            }
            vm.space
                .write(pawn, PropAddr::scalar(scream.prop), scream.cleared)
                .map_err(|e| wrap(vm, before, e.into()))?;
            vm.log.push(crate::bleed_natives::GIB_DYING_SCREAM_HEADLESS_LINE.to_string());
            crate::bleed_natives::record_presentation_event(
                vm,
                crate::bleed_natives::OffPresentationEvent::DyingScreamStopped {
                    pawn,
                    source_component: scream.source_component,
                    ak_playing_id: scream.ak_playing_id,
                },
            );
        }
    }

    // Off-client server replication flags (run even when censored; live re-check after OnDeathGib).
    let do_server_now = match gib_world_info_opt(vm, pawn, WHAT).map_err(|e| wrap(vm, before, e))? {
        Some(w) => {
            resident(vm, w).map_err(|e| wrap(vm, before, e))?;
            scalar_byte(vm, w, "NetMode", WHAT).map_err(|e| wrap(vm, before, e))? != NM_CLIENT
        }
        None => false,
    };
    if do_server_now {
        vm.space
            .write(pawn, PropAddr::scalar(p_server_gibbed), Value::Bool(true))
            .map_err(|e| wrap(vm, before, e.into()))?;
        vm.space
            .write(pawn, PropAddr::scalar(p_net_dirty), Value::Bool(true))
            .map_err(|e| wrap(vm, before, e.into()))?;
        vm.space
            .write(pawn, PropAddr::scalar(p_skip_hidden_rep), Value::Bool(true))
            .map_err(|e| wrap(vm, before, e.into()))?;
    }

    // Instigator stat increment (runs even when censored; live re-check after OnDeathGib).
    check_instigator_stats(vm, instigated_by, WHAT).map_err(|e| wrap(vm, before, e))?;

    // Trailing WillowPawn.CheckGoToDyingState() script call.
    let func = resolve_check_go_to_dying_state(vm, pawn, WHAT).map_err(|e| wrap(vm, before, e))?;
    vm.check_call(func, Vec::new()).map_err(|e| wrap(vm, before, e))?;
    vm.call(func, Some(pawn), Vec::new()).map_err(|e| wrap(vm, before, e))?;

    scalar_bool(vm, pawn, "bGibbed", WHAT).map_err(|e| wrap(vm, before, e))
}

fn try_full_body_gib_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPawn.TryFullBodyGib";
    let me = this(c, WHAT)?;
    // NATIVE_TRY_FULL_BODY_GIB.md §1.4: early exits for bGibbed and absent MyDeathDef run BEFORE validating
    // bDidServerGibPawn or the first four arguments.
    resident(c.vm, me)?;
    let (_, gibbed) = scalar_bool_prop(c.vm, me, "bGibbed", WHAT)?;
    let death = scalar_object(c.vm, me, "MyDeathDef", WHAT)?;
    if gibbed || death.is_none() {
        return Ok(Value::Bool(gibbed));
    }
    let damage = match c.arg(0)? {
        Value::Float(f) if f.is_finite() => *f,
        Value::Float(f) => return Err(bad(WHAT, format!("Damage is non-finite ({f})"))),
        other => return Err(bad(WHAT, format!("Damage is {}, not a float", other.kind_name()))),
    };
    let instigated_by = arg_object(c, 1, WHAT)?;
    let damage_type = match c.arg(2)? {
        Value::Class(cls) => *cls,
        Value::None => None,
        other => return Err(bad(WHAT, format!("DamageType is {}, not a class", other.kind_name()))),
    };
    let damage_type_def = arg_object(c, 3, WHAT)?;
    Ok(Value::Bool(try_full_body_gib(
        c.vm,
        me,
        damage,
        instigated_by,
        damage_type,
        damage_type_def,
    )?))
}

// --- GetParent ------------------------------------------------------------------------------------------------------

/// `GetParent()` (module documentation). Reads only.
pub fn get_parent(vm: &Vm, pawn: ObjRef) -> Result<Option<ObjRef>, VmError> {
    const WHAT: &str = "WillowPawn.GetParent";
    resident(vm, pawn)?;
    // Every field the rule reads, declared first (review r1 of #799).
    let ai = is_a(vm, pawn, "WillowGame.WillowAIPawn")?;
    object(vm, pawn, "DrivenVehicle", WHAT)?;
    object(vm, pawn, "Owner", WHAT)?;
    if ai {
        object(vm, pawn, "SpawnParent", WHAT)?;
        object(vm, pawn, "Base", WHAT)?;
        object(vm, pawn, "BodyClass", WHAT)?;
    }
    if ai {
        if let Some(parent) = object(vm, pawn, "SpawnParent", WHAT)? {
            return Ok(Some(parent));
        }
        let base = object(vm, pawn, "Base", WHAT)?;
        if let Some(body) = object(vm, pawn, "BodyClass", WHAT)? {
            resident(vm, body)?;
            if boolean(vm, body, "bOnlyDisplayParentInfoWhileAttached", WHAT)?
                && let Some(base) = base
            {
                resident(vm, base)?;
                if is_a(vm, base, "WillowGame.WillowPawn")? {
                    return Ok(Some(base));
                }
            }
        }
    }
    if object(vm, pawn, "DrivenVehicle", WHAT)?.is_some() {
        return Err(NotYet::not_read(PARENT_VEHICLE, RECORD).into());
    }
    match object(vm, pawn, "Owner", WHAT)? {
        Some(owner) => {
            resident(vm, owner)?;
            Ok(is_a(vm, owner, "WillowGame.WillowPawn")?.then_some(owner))
        }
        None => Ok(None),
    }
}

// --- The shield getters ---------------------------------------------------------------------------------------------

/// The shield's (current, maximum) (module documentation). Reads only.
pub fn shield(vm: &Vm, pawn: ObjRef) -> Result<(f32, f32), VmError> {
    const WHAT: &str = "WillowPawn.GetShieldStrength";
    resident(vm, pawn)?;
    let (reference, kind) = read(vm, pawn, "ShieldArmor", WHAT)?;
    let reference_struct = match kind {
        PropKind::Struct(t) => vm.space.classes.struct_layout(t).map(|l| l.path().as_str().to_string()),
        _ => None,
    };
    if !reference_struct.is_some_and(|p| p.ends_with("ResourcePoolReference")) {
        return Err(bad(WHAT, "ShieldArmor is not declared as a ResourcePoolReference"));
    }
    // The two plain fields declared as ints, checked whatever the reference (review r1 of #799).
    let plain = |name: &str| -> Result<f32, VmError> {
        match read(vm, pawn, name, WHAT)? {
            (Value::Int(i), PropKind::Int) => Ok(i as f32),
            _ => Err(bad(WHAT, format!("{name} is not declared as an int"))),
        }
    };
    let (current, max) = (plain("ShieldVar")?, plain("ShieldMaxVar")?);
    let r = ow_world::pools::read_ref(&vm.space, &reference)?;
    // The manager is read by the resolve, so it must be resident first (review of #804, item 2).
    if let Some(m) = r.manager {
        resident(vm, m)?;
    }
    if let (_, Some(pool)) = ow_world::pools::resolve(&vm.space, r)? {
        resident(vm, pool)?;
        return Ok((number(vm, pool, "CurrentValue", WHAT)?, number(vm, pool, "MaxValue", WHAT)?));
    }
    Ok((current, max))
}

// --- ShakeView ------------------------------------------------------------------------------------------------------

/// The fields `ShakeView` copies: (the controller field, the struct member).
pub const SHAKE_LENGTHS: [(&str, &str); 3] =
    [("ShakeOffsetLength", "OffsetTime"), ("ShakeRotLength", "RotTime"), ("ShakeFOVLength", "FOVTime")];

/// `ShakeView(Info)` on `controller` (module documentation): the four writes, planned first.
pub fn shake_view(vm: &mut Vm, controller: ObjRef, info: &Value) -> Result<(), VmError> {
    const WHAT: &str = "WillowPlayerController.ShakeView";
    if !is_a(vm, controller, "WillowGame.WillowPlayerController")? {
        return Err(NotYet::not_read(SHAKE_OTHER, RECORD).into());
    }
    let s = info.as_struct().ok_or_else(|| bad(WHAT, "Info is not a struct"))?;
    let layout = vm.space.classes.struct_layout(s.ty).ok_or_else(|| bad(WHAT, "Info's struct has no layout"))?;
    if !layout.path().as_str().ends_with("GearboxViewShakeInfo") {
        return Err(bad(WHAT, format!("Info is a {}, not a GearboxViewShakeInfo", layout.path().as_str())));
    }
    let class = vm.space.heap.get(controller)?.class;
    let current = vm.space.prop(class, "CurrentViewShake").ok_or_else(|| bad(WHAT, "no CurrentViewShake"))?;
    if !matches!(vm.space.classes.decl(current).map(|d| &d.kind), Some(PropKind::Struct(t)) if *t == s.ty) {
        return Err(bad(WHAT, "CurrentViewShake is not declared as a GearboxViewShakeInfo"));
    }
    let mut plan = Vec::new();
    for (field, member) in SHAKE_LENGTHS {
        let p = vm.space.prop(class, field).ok_or_else(|| bad(WHAT, format!("no {field}")))?;
        if !matches!(vm.space.classes.decl(p).map(|d| &d.kind), Some(PropKind::Float)) {
            return Err(bad(WHAT, format!("{field} is not declared as a float")));
        }
        let n = vm.space.names.find(member).ok_or_else(|| bad(WHAT, format!("Info declares no {member}")))?;
        let (i, d) = layout.field(n).ok_or_else(|| bad(WHAT, format!("Info declares no {member}")))?;
        if !matches!(d.kind, PropKind::Float) {
            return Err(bad(WHAT, format!("Info's {member} is not declared as a float")));
        }
        plan.push((p, s.fields[i as usize].clone()));
    }
    vm.space.write(controller, ow_object::ids::PropAddr::scalar(current), info.clone())?;
    for (p, v) in plan {
        vm.space.write(controller, ow_object::ids::PropAddr::scalar(p), v).map_err(|e| ow_world::pools::after_partial_writes(e.into()))?;
    }
    Ok(())
}

// --- DoForceFeedbackWaveform ----------------------------------------------------------------------------------------

/// `DoForceFeedbackWaveform`'s gates (module documentation): `Ok` for nothing, else [`FEEDBACK_PLAY`]. Reads only.
pub fn force_feedback(vm: &Vm, controller: ObjRef, waveform: Option<ObjRef>) -> Result<(), VmError> {
    const WHAT: &str = "PlayerController.DoForceFeedbackWaveform";
    resident(vm, controller)?;
    // The declarations first (review r1 of #799): the controller's three fields and the waveform's `Scale`.
    let input = object(vm, controller, "PlayerInput", WHAT)?;
    let manager = object(vm, controller, "ForceFeedbackManager", WHAT)?;
    let info = object(vm, controller, "PlayerReplicationInfo", WHAT)?;
    // The waveform's `Scale` checked on its class, loading nothing; the waveform itself must be resident only past the
    // gates, where `Scale` is written (NATIVE_LINKS_3_4_TAIL.md section 9, row 6; lane IMPL-LINKS-3-4-TAIL).
    if let Some(w) = waveform {
        let class = vm.space.heap.get(w)?.class;
        let kind = vm.space.prop(class, "Scale").and_then(|p| vm.space.classes.decl(p)).map(|d| d.kind.clone());
        if !matches!(kind, Some(PropKind::Float)) {
            return Err(bad(WHAT, "the waveform's Scale is not declared as a float"));
        }
    }
    if let Some(input) = input {
        resident(vm, input)?;
        if !boolean(vm, input, "bUsingGamepad", WHAT)? {
            return Ok(());
        }
    }
    if manager.is_none() || info.is_none() {
        return Ok(());
    }
    if let Some(w) = waveform {
        resident(vm, w)?;
    }
    // Decided before the waveform's `Scale` write, so nothing is written.
    Err(NotYet::not_read(FEEDBACK_PLAY, RECORD).into())
}

// --- GetCombatMusicManager ------------------------------------------------------------------------------------------

/// `GetCombatMusicManager()` (module documentation). Reads only.
pub fn combat_music_manager(vm: &Vm, game: ObjRef) -> Result<ObjRef, VmError> {
    const WHAT: &str = "WillowGameInfo.GetCombatMusicManager";
    resident(vm, game)?;
    object(vm, game, "GlobalCombatMusicManager", WHAT)?.ok_or_else(|| NotYet::not_read(MUSIC_LAZY, RECORD).into())
}

/// Binds the keys in Off (Reference binds nothing); `GetParent`'s two keys leave `go_down`'s unresolved list.
pub fn register(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    bind_fn(vm, TRACE_COMPONENT, trace_component)?;
    bind_fn(vm, TRY_FULL_BODY_GIB, try_full_body_gib_native)?;
    for key in GET_PARENT {
        bind_fn(vm, key, |c| {
            let me = this(c, "WillowPawn.GetParent")?;
            Ok(Value::Object(get_parent(c.vm, me)?))
        })?;
    }
    bind_fn(vm, SHIELD_MAX, |c| {
        let me = this(c, "WillowPawn.GetMaxShieldStrength")?;
        Ok(Value::Float(shield(c.vm, me)?.1))
    })?;
    bind_fn(vm, SHIELD, |c| {
        let me = this(c, "WillowPawn.GetShieldStrength")?;
        Ok(Value::Float(shield(c.vm, me)?.0))
    })?;
    for key in SHAKE_VIEW {
        bind_fn(vm, key, |c| {
            let me = this(c, "ShakeView")?;
            let info = c.arg(0)?.clone();
            shake_view(c.vm, me, &info)?;
            Ok(Value::None)
        })?;
    }
    bind_fn(vm, FORCE_FEEDBACK, |c| {
        let me = this(c, "PlayerController.DoForceFeedbackWaveform")?;
        let waveform = arg_object(c, 0, "PlayerController.DoForceFeedbackWaveform")?;
        force_feedback(c.vm, me, waveform)?;
        Ok(Value::None)
    })?;
    bind_fn(vm, COMBAT_MUSIC, |c| {
        let me = this(c, "WillowGameInfo.GetCombatMusicManager")?;
        Ok(Value::Object(Some(combat_music_manager(c.vm, me)?)))
    })?;
    Ok(())
}

#[cfg(test)]
#[path = "bcyl_tail_tests.rs"]
mod tests;
