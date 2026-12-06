//! Owner: lane IMPL-STAGE15-AND-DIALOG-TEMPLATES (decision 2026-12-04-15; UVHM Overpower check and residency
//! classification completed by lane IMPL-LOOT-MAYA9-EQUIP-LOCALIZE-AND-BMU-GAPS, decision 2026-12-05-117).
//! `WillowPawn`, `WillowPlayerPawn`, and `WillowAIPawn` `GetGameStageForSpawnedInventory` and
//! `SetGameStageForSpawnedInventory` in `ParityMode::Off`. AI-assisted (Antigravity).
//!
//! **Clean room.** Implemented from `docs/verification/NATIVE_DIALOG_TEMPLATE_AND_LOOT_GAMESTAGE.md` (#833, section 2)
//! and `docs/verification/NATIVE_LOOT_MAYA9_EQUIP_LOCALIZE_AND_BMU_GAPS.md` (section 2) alone; this lane did not read
//! the executable, `local/analysis/`, Ghidra or REA output. **Every rule is UNVERIFIED in the running game.**
//! Reference is unchanged (`death.rs` keeps its Reference binding).
//!
//! - Receiver must be resident (`LayerAbsent("ow-defs")`) and a `WillowPawn` (`VmError::Script`).
//! - **`GetGameStageForSpawnedInventory()`** (strictly read-only, load-free, dispatch-free):
//!   - `WillowAIPawn`: returns scalar `IntProperty` `GameStageForSpawnedInventory`;
//!   - `WillowPlayerPawn`: checks `Actors::world_info()` -> `GRI` (`WillowGameReplicationInfo`) -> `CurrentPlaythrough`;
//!     if `CurrentPlaythrough.wrapping_add(1) > 2` and `Controller` is a resident `WillowPlayerController`, evaluates
//!     `WillowPlayerPawn.GetExpLevel()` (`PlayerReplicationInfo` or `DrivenVehicle.PlayerReplicationInfo` as
//!     `WillowPlayerReplicationInfo.ExpLevel`, else `0`); if `== 80` (`GetMaximumPossiblePlayerLevelCap`), reads scalar
//!     `IntProperty` `OverpowerLevelModifier` on `GRI` and returns `exp_level.wrapping_add(overpower_modifier)`
//!     (unclamped, no DLC check); otherwise returns scalar `IntProperty` `GameStage`;
//!   - other `WillowPawn`: returns scalar `IntProperty` `GameStage`.
//! - **`SetGameStageForSpawnedInventory(int NewGameStage)`**:
//!   - `WillowAIPawn`: preflights scalar `IntProperty` `GameStageForSpawnedInventory`, clamps `< 2` to `1`, dry-runs
//!     `Heap::check_write_in`, and commits `Value::Int(clamped)`;
//!   - `WillowPawn`, `WillowPlayerPawn`, or other non-AI `WillowPawn`: exact no-op (writes nothing).

use ow_core::{NotYet, ParityMode};
use ow_object::ids::{ObjRef, PropAddr, PropId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;
use ow_world::actors::Actors;

use crate::combat_music::bad;
use crate::hit::bind_fn;

/// The record of the rules.
pub const RECORD: &str = "docs/verification/NATIVE_DIALOG_TEMPLATE_AND_LOOT_GAMESTAGE.md (section 2)";
/// The follow-up gaps record closing UVHM Overpower check and residency classification.
pub const GAPS_RECORD: &str = "docs/verification/NATIVE_LOOT_MAYA9_EQUIP_LOCALIZE_AND_BMU_GAPS.md (section 2)";

pub const GET_KEYS: [&str; 3] = [
    "WillowGame.WillowPawn.GetGameStageForSpawnedInventory",
    "WillowGame.WillowPlayerPawn.GetGameStageForSpawnedInventory",
    "WillowGame.WillowAIPawn.GetGameStageForSpawnedInventory",
];
pub const SET_KEYS: [&str; 3] = [
    "WillowGame.WillowPawn.SetGameStageForSpawnedInventory",
    "WillowGame.WillowPlayerPawn.SetGameStageForSpawnedInventory",
    "WillowGame.WillowAIPawn.SetGameStageForSpawnedInventory",
];

/// Static sum `50 + 11 + 11 + 8` returned by `WillowPlayerController.GetMaximumPossiblePlayerLevelCap()`
/// (`NATIVE_LOOT_MAYA9_EQUIP_LOCALIZE_AND_BMU_GAPS.md` section 2.1, UNVERIFIED in game).
const MAX_POSSIBLE_PLAYER_LEVEL_CAP: i32 = 80;

const WHAT_GET: &str = "WillowPawn.GetGameStageForSpawnedInventory";
const WHAT_SET: &str = "WillowPawn.SetGameStageForSpawnedInventory";
const WILLOW_PAWN: &str = "WillowGame.WillowPawn";
const WILLOW_PLAYER_PAWN: &str = "WillowGame.WillowPlayerPawn";
const WILLOW_AI_PAWN: &str = "WillowGame.WillowAIPawn";
const WILLOW_GRI: &str = "WillowGame.WillowGameReplicationInfo";
const WILLOW_PRI: &str = "WillowGame.WillowPlayerReplicationInfo";
const WILLOW_PLAYER_CONTROLLER: &str = "WillowGame.WillowPlayerController";

fn resident(vm: &Vm, o: ObjRef) -> Result<(), VmError> {
    let x = vm.space.heap.get(o)?;
    let short = vm.space.classes.get_layout(x.class).is_some_and(|l| x.slots.len() < l.slot_count() as usize);
    if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || short {
        let name = vm.defs.handle_path(o).unwrap_or_else(|| crate::combat_music::path(vm, o));
        return Err(NotYet::layer_absent(
            format!("{name}: an object the store has not loaded (a load is a write)"),
            "ow-defs",
            GAPS_RECORD,
        )
        .into());
    }
    Ok(())
}

fn is_a(vm: &Vm, o: ObjRef, wanted: &str, what: &str) -> Result<bool, VmError> {
    let mut cursor = Some(vm.space.heap.get(o)?.class);
    let mut steps = 0usize;
    while let Some(c) = cursor.filter(|_| steps < 256) {
        steps += 1;
        let Some(l) = vm.space.classes.get_layout(c) else {
            return Ok(false);
        };
        if l.path().as_str().eq_ignore_ascii_case(wanted) {
            return Ok(true);
        }
        if !l.is_defined() {
            return Err(NotYet::layer_absent(
                format!("{what}: class {} is not defined (ancestry cannot be resolved)", l.path().as_str()),
                "ow-defs",
                GAPS_RECORD,
            )
            .into());
        }
        cursor = l.super_class();
    }
    Ok(false)
}

fn check_not_skipped(vm: &Vm, o: ObjRef, prop: PropId, name: &str, what: &str) -> Result<(), VmError> {
    let mut cur = Some(o);
    let mut hops = 0usize;
    while let Some(at) = cur {
        if vm.defs.is_skipped_or_inherited(&vm.space, at, prop) {
            return Err(NotYet::not_read(
                format!("{what}: {name} on {} was skipped when decoded", crate::combat_music::path(vm, o)),
                GAPS_RECORD,
            )
            .into());
        }
        hops += 1;
        if hops >= 64 {
            break;
        }
        cur = vm.space.heap.get(at).ok().and_then(|x| x.archetype);
    }
    Ok(())
}

fn scalar_prop(vm: &Vm, o: ObjRef, name: &str, want: &str, fits: fn(&PropKind) -> bool, what: &str) -> Result<PropId, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| bad(what, format!("declares no {name}")))?;
    match vm.space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && fits(&d.kind) => Ok(p),
        other => Err(bad(what, format!("{name} is declared as {other:?}, not a scalar {want}"))),
    }
}

fn scalar_int(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<i32, VmError> {
    let p = scalar_prop(vm, o, name, "int", |k| matches!(k, PropKind::Int), what)?;
    check_not_skipped(vm, o, p, name, what)?;
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Int(i) => Ok(*i),
        other => Err(bad(what, format!("{name} holds {}, not an int", other.kind_name()))),
    }
}

fn scalar_object(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<ObjRef>, VmError> {
    let p = scalar_prop(vm, o, name, "object", |k| matches!(k, PropKind::Object { .. }), what)?;
    check_not_skipped(vm, o, p, name, what)?;
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Object(r) => Ok(*r),
        other => Err(bad(what, format!("{name} holds {}, not an object", other.kind_name()))),
    }
}

fn optional_scalar_object(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<ObjRef>, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let Some(p) = vm.space.prop(class, name) else {
        return Ok(None);
    };
    match vm.space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && matches!(d.kind, PropKind::Object { .. }) => {}
        other => return Err(bad(what, format!("{name} is declared as {other:?}, not a scalar object"))),
    }
    check_not_skipped(vm, o, p, name, what)?;
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Object(r) => Ok(*r),
        other => Err(bad(what, format!("{name} holds {}, not an object", other.kind_name()))),
    }
}

/// Evaluates `WillowPlayerPawn.GetExpLevel()` (`NATIVE_LOOT_MAYA9_EQUIP_LOCALIZE_AND_BMU_GAPS.md` section 2.2 step 4;
/// UNVERIFIED in game): reads `PlayerReplicationInfo`, falling back to `DrivenVehicle.PlayerReplicationInfo`, and
/// returns `WillowPlayerReplicationInfo.ExpLevel` (or `0` when absent or not a `WillowPlayerReplicationInfo`).
fn player_pawn_exp_level(vm: &Vm, pawn: ObjRef) -> Result<i32, VmError> {
    let pri = match optional_scalar_object(vm, pawn, "PlayerReplicationInfo", WHAT_GET)? {
        Some(p) => Some(p),
        None => match optional_scalar_object(vm, pawn, "DrivenVehicle", WHAT_GET)? {
            Some(veh) => {
                resident(vm, veh)?;
                optional_scalar_object(vm, veh, "PlayerReplicationInfo", WHAT_GET)?
            }
            None => None,
        },
    };
    let Some(pri) = pri else {
        return Ok(0);
    };
    if !is_a(vm, pri, WILLOW_PRI, WHAT_GET)? {
        return Ok(0);
    }
    resident(vm, pri)?;
    scalar_int(vm, pri, "ExpLevel", WHAT_GET)
}

/// Core Off rule for `GetGameStageForSpawnedInventory()` (module documentation). Strictly read-only and load-free.
pub fn get_game_stage_for_spawned_inventory(vm: &Vm, pawn: ObjRef) -> Result<i32, VmError> {
    if !is_a(vm, pawn, WILLOW_PAWN, WHAT_GET)? {
        return Err(bad(WHAT_GET, "receiver is not a WillowPawn"));
    }
    resident(vm, pawn)?;
    if is_a(vm, pawn, WILLOW_AI_PAWN, WHAT_GET)? {
        return scalar_int(vm, pawn, "GameStageForSpawnedInventory", WHAT_GET);
    }
    if is_a(vm, pawn, WILLOW_PLAYER_PAWN, WHAT_GET)? {
        let info = match vm.service::<Actors>() {
            Some(a) => a.try_borrow().map_err(|_| VmError::ServiceBorrowed("Actors"))?.world_info(),
            None => None,
        };
        if let Some(info) = info {
            resident(vm, info)?;
            if let Some(gri) = scalar_object(vm, info, "GRI", WHAT_GET)? {
                if is_a(vm, gri, WILLOW_GRI, WHAT_GET)? {
                    resident(vm, gri)?;
                    let playthrough = scalar_int(vm, gri, "CurrentPlaythrough", WHAT_GET)?;
                    // 32-bit signed wrap-around arithmetic (`CurrentPlaythrough + 1 > 2`, excluding i32::MAX overflow).
                    if playthrough.wrapping_add(1) > 2
                        && let Some(ctrl) = scalar_object(vm, pawn, "Controller", WHAT_GET)?
                    {
                        if is_a(vm, ctrl, WILLOW_PLAYER_CONTROLLER, WHAT_GET)? {
                            resident(vm, ctrl)?;
                            let exp_level = player_pawn_exp_level(vm, pawn)?;
                            if exp_level == MAX_POSSIBLE_PLAYER_LEVEL_CAP {
                                let op_mod = scalar_int(vm, gri, "OverpowerLevelModifier", WHAT_GET)?;
                                return Ok(exp_level.wrapping_add(op_mod));
                            }
                        }
                    }
                }
            }
        }
    }
    scalar_int(vm, pawn, "GameStage", WHAT_GET)
}

/// Core Off rule for `SetGameStageForSpawnedInventory(NewGameStage)` (module documentation). Write-free preflight.
pub fn set_game_stage_for_spawned_inventory(vm: &mut Vm, pawn: ObjRef, new_stage: i32) -> Result<(), VmError> {
    if !is_a(vm, pawn, WILLOW_PAWN, WHAT_SET)? {
        return Err(bad(WHAT_SET, "receiver is not a WillowPawn"));
    }
    if !is_a(vm, pawn, WILLOW_AI_PAWN, WHAT_SET)? {
        return Ok(());
    }
    resident(vm, pawn)?;
    let prop = scalar_prop(vm, pawn, "GameStageForSpawnedInventory", "int", |k| matches!(k, PropKind::Int), WHAT_SET)?;
    let clamped = if new_stage < 2 { 1 } else { new_stage };
    let val = Value::Int(clamped);
    vm.space
        .heap
        .check_write_in(&vm.space.classes, pawn, PropAddr::scalar(prop), &[], &val)
        .map_err(|e| bad(WHAT_SET, e.to_string()))?;
    vm.space.write(pawn, PropAddr::scalar(prop), val)?;
    Ok(())
}

fn get_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let pawn = c.this.ok_or_else(|| bad(WHAT_GET, "called without a receiver"))?;
    Ok(Value::Int(get_game_stage_for_spawned_inventory(c.vm, pawn)?))
}

fn set_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let pawn = c.this.ok_or_else(|| bad(WHAT_SET, "called without a receiver"))?;
    if c.arg_count() < 1 {
        return Err(bad(WHAT_SET, "expected NewGameStage argument"));
    }
    let new_stage = match c.arg(0)? {
        Value::Int(i) => *i,
        other => return Err(bad(WHAT_SET, format!("NewGameStage holds {}, not an int", other.kind_name()))),
    };
    set_game_stage_for_spawned_inventory(c.vm, pawn, new_stage)?;
    Ok(Value::None)
}

/// Binds the six `GetGameStageForSpawnedInventory` / `SetGameStageForSpawnedInventory` keys in Off (keep-existing).
/// Reference binds nothing here (`death.rs` keeps its Reference binding).
pub fn register(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    for key in GET_KEYS {
        bind_fn(vm, key, get_native)?;
    }
    for key in SET_KEYS {
        bind_fn(vm, key, set_native)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "loot_gamestage_tests.rs"]
mod tests;
