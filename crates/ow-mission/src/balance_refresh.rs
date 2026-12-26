//! Owner: lane IMPL-REFRESH-BALANCE-DATA (decision 2026-11-19-179), extended by lane IMPL-MISSION-AND-EQUIP-GAPS
//! (decision 2026-12-05-108). `WillowPlayerController.RefreshBalanceDataFromMissionCompletion(Mission)` in
//! `ParityMode::Off`. AI-assisted (Claude Code, Antigravity).
//!
//! **Clean room.** Implemented from `docs/verification/NATIVE_REFRESH_BALANCE_DATA_FROM_MISSION_COMPLETION.md` and
//! `docs/verification/NATIVE_MISSION_AND_EQUIP_GAPS.md` (section 2) alone; this lane did not read the executable.
//! **Every rule is UNVERIFIED in the running game.** Off only; Reference keeps the C++ stub.
//!
//! **The rule** ([`plan`], section 5 + `NATIVE_MISSION_AND_EQUIP_GAPS.md` section 2), reading only and loading nothing;
//! the caller writes the plan:
//! 1. **The receiver:** a `WillowPlayerController` (including subclasses — `WillowPendingLevelPlayerController` is the
//!    only cooked subclass, pure UnrealScript with no native override of the playthrough getter), else `VmError::Script`.
//!    The playthrough index is the bridge's current playthrough (the caller passes it). A negative index is
//!    `VmError::Script` ([`NEGATIVE`]; native uses a signed `<` check and trips a fatal dynamic-array bounds check).
//! 2. **The mission:** an object reference to a `MissionDefinition`; None or another class is `VmError::Script`; an
//!    unloaded handle is `NotYet { LayerAbsent }` (the store's load).
//! 3. **The globals definition** (the caller passes the bridge's answer to `GetGlobalsDefinition`): None answers false
//!    and writes nothing; an unloaded handle is `NotYet { LayerAbsent }`.
//! 4. **The table:** the mission's `DlcExpansion.RegionBalanceData` when `DlcExpansion` is set (an unloaded handle is
//!    `NotYet { LayerAbsent }`), else the globals definition's. The playthrough index picks an entry **by position**
//!    (`PlayThroughNumber` is not compared); an index past the table answers false, with no clamp.
//! 5. **The search**, in array order: every `BalanceDefinitions` entry (None is `VmError::Script`; an unloaded handle is
//!    [`unloaded_balance`], `NotYet { LayerAbsent }`, the hub's ruling: the harness preloads them), every
//!    `BalanceByRegion` record, every `MissionOverrides` record. An override whose `Mission` is the completed mission
//!    (object identity, the handle never resolved) sets the answer to true and adds one reset of the record's `Region`.
//!    Every matching override adds one, duplicates included; the search does not stop at a match.
//! 6. **The plan:** each reset, in order, removes the first `RegionGameStages` record whose `RegionDef` is that region
//!    and whose `PlaythroughIdx` is the current playthrough, against the array as the earlier removals leave it. No
//!    such record: nothing. A record that is not the `RegionGameStageData` shape is `VmError::Script`.
//!
//! **The write** (the caller's, [`crate::bridge`]): `RegionGameStages` once, only when a record was removed. Nothing
//! refuses after it. The refusals all come before it, so they are unmarked here; the turn-in's caller
//! (`UpdateMissionStatus`, which wrote first) marks them.

use ow_core::NotYet;
use ow_object::ids::{ClassId, ObjRef, PropAddr};
use ow_object::value::Value;
use ow_vm::api::Vm;
use ow_vm::error::VmError;

/// The analyst note.
pub const RECORD: &str = "docs/verification/NATIVE_REFRESH_BALANCE_DATA_FROM_MISSION_COMPLETION.md";
/// The follow-up analyst record closing all `NotRead` stops in this module (UNVERIFIED in the running game).
pub const RECORD_GAPS: &str = "docs/verification/NATIVE_MISSION_AND_EQUIP_GAPS.md";
/// The function named in `VmError::Script` errors.
pub const UNIT: &str = "WillowPlayerController.RefreshBalanceDataFromMissionCompletion";
pub const CONTROLLER_CLASS: &str = "WillowGame.WillowPlayerController";
pub const MISSION_CLASS: &str = "WillowGame.MissionDefinition";
/// Negative playthrough index error text (now `VmError::Script`: trips fatal dynamic-array bounds check in native).
pub const NEGATIVE: &str = "RefreshBalanceDataFromMissionCompletion: a negative playthrough index";
/// The layer of every unloaded-handle refusal: the native loads nothing.
pub const BALANCE_LAYER: &str = "the definition store's load of a region balance definition (the native loads nothing)";
pub const LOAD_LAYER: &str = "the definition store's load (the native loads nothing)";

/// Step 5's `LayerAbsent` text for an unloaded balance definition.
pub fn unloaded_balance(path: &str) -> String {
    format!("RefreshBalanceDataFromMissionCompletion: the region balance definition {path}")
}

fn script(message: String) -> VmError {
    VmError::Script { function: UNIT.to_string(), message: format!("{UNIT}: {message}") }
}

fn class_path(vm: &Vm, class: ClassId) -> String {
    vm.space.classes.get_layout(class).map_or_else(|| format!("{class:?}"), |l| l.path().as_str().to_string())
}

fn is_a(vm: &Vm, class: ClassId, path: &str) -> bool {
    vm.space.classes.by_path(path).is_some_and(|p| vm.space.classes.is_child_of(class, p))
}

fn object_of(v: &Value, what: &str) -> Result<Option<ObjRef>, VmError> {
    match v {
        Value::Object(o) => Ok(*o),
        Value::None => Ok(None),
        other => Err(script(format!("{what} holds {}, not an object", other.kind_name()))),
    }
}

fn check_not_skipped(vm: &Vm, o: ObjRef, prop: ow_object::ids::PropId, name: &str) -> Result<(), VmError> {
    if vm.defs.is_skipped_or_inherited(&vm.space, o, prop) {
        return Err(NotYet::not_read(format!("{UNIT}: {name} was skipped during decode"), RECORD_GAPS).into());
    }
    Ok(())
}

fn prop(vm: &Vm, o: ObjRef, name: &str) -> Result<Value, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| script(format!("{} has no {name}", class_path(vm, class))))?;
    let decl = vm.space.classes.decl(p).ok_or_else(|| script(format!("{name} has no declaration")))?;
    if decl.array_dim != 1 {
        return Err(script(format!("{name} has array_dim {}, expected scalar (1)", decl.array_dim)));
    }
    check_not_skipped(vm, o, p, name)?;
    Ok(vm.space.read(o, PropAddr::scalar(p))?.clone())
}

fn field(vm: &Vm, v: &Value, name: &str) -> Result<Value, VmError> {
    let missing = || script(format!("a record without the field {name}"));
    let s = v.as_struct().ok_or_else(missing)?;
    let id = vm.space.names.find(name).ok_or_else(missing)?;
    let (index, decl) = vm.space.classes.struct_layout(s.ty).and_then(|l| l.field(id)).ok_or_else(missing)?;
    if decl.array_dim != 1 {
        return Err(script(format!("record field {name} has array_dim {}, expected scalar (1)", decl.array_dim)));
    }
    s.fields.get(usize::try_from(index).map_err(|_| missing())?).cloned().ok_or_else(missing)
}

fn array(v: Value, what: &str) -> Result<Vec<Value>, VmError> {
    v.elements().map(<[Value]>::to_vec).ok_or_else(|| script(format!("{what} is not an array")))
}

/// The store's object path of an unloaded handle (its export table entry; nothing is loaded).
fn handle_path(vm: &Vm, o: ObjRef) -> String {
    if let Ok(x) = vm.space.heap.get(o)
        && let ow_object::heap::Origin::Export { package, index } | ow_object::heap::Origin::Resource { package, index } = x.origin
        && let Ok(path) = ow_defs::identity::full_path(vm.defs.packages().get(package), index)
    {
        return path;
    }
    format!("{o:?}")
}

/// Maximum number of unloaded or decode-skipped balance paths recorded by [`plan_bounded_off`].
pub const MAX_BOUNDED_ISSUES: usize = 64;

/// Deterministic prefix for `ParityMode::Off` balance-refresh fallback telemetry lines (UNVERIFIED in game).
pub const FALLBACK_TELEMETRY_PREFIX: &str =
    "harness input: RefreshBalanceDataFromMissionCompletion (Off fallback; UNVERIFIED):";

/// Summary returned by [`plan_bounded_off`] (UNVERIFIED in game; `ParityMode::Off` only).
#[derive(Debug, Clone, PartialEq)]
pub struct BoundedOutcome {
    pub outcome: Outcome,
    pub unloaded_balances: Vec<String>,
    pub skipped_balances: Vec<String>,
    pub issues_truncated: bool,
}

impl BoundedOutcome {
    /// True when any unresident handle or decode-skipped property was bypassed during bounded Off evaluation.
    pub fn has_issues(&self) -> bool {
        !self.unloaded_balances.is_empty() || !self.skipped_balances.is_empty() || self.issues_truncated
    }

    /// Formats a single deterministic fallback telemetry line when issues were recorded (UNVERIFIED in game).
    pub fn summary_line(&self, mission_label: &str) -> Option<String> {
        if !self.has_issues() {
            return None;
        }
        Some(format!(
            "{FALLBACK_TELEMETRY_PREFIX} mission={mission_label} matched={} unloaded={} skipped={} truncated={}",
            self.outcome.matched,
            self.unloaded_balances.len(),
            self.skipped_balances.len(),
            self.issues_truncated
        ))
    }
}

fn push_bounded(list: &mut Vec<String>, truncated: &mut bool, path: String) {
    if list.len() < MAX_BOUNDED_ISSUES {
        list.push(path);
    } else {
        *truncated = true;
    }
}

fn check_off(vm: &Vm) -> Result<(), VmError> {
    if vm.parity != ow_core::ParityMode::Off {
        return Err(NotYet::not_ported(
            format!("{UNIT} is Off-only (ParityMode::{:?} keeps the C++ stub)", vm.parity),
            RECORD,
        )
        .into());
    }
    Ok(())
}

fn is_unresident(vm: &Vm, o: ObjRef) -> Result<bool, VmError> {
    let obj = vm.space.heap.get(o)?;
    let slotless_handle = matches!(
        obj.origin,
        ow_object::heap::Origin::Resource { .. } | ow_object::heap::Origin::Export { .. }
    ) && obj.slots.is_empty()
        && vm.space.classes.get_layout(obj.class).is_some_and(|l| l.slot_count() > 0);
    Ok(vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || slotless_handle)
}

fn prop_bounded(
    vm: &Vm,
    o: ObjRef,
    name: &str,
    bounded: &mut Option<BoundedIssues<'_>>,
) -> Result<Option<Value>, VmError> {
    match prop(vm, o, name) {
        Ok(v) => Ok(Some(v)),
        Err(VmError::NotYet(ny)) if matches!(ny.missing, ow_core::Missing::NotRead) => {
            if let Some((_, skipped, truncated)) = bounded.as_mut() {
                push_bounded(skipped, truncated, format!("{}.{name}", handle_path(vm, o)));
                Ok(None)
            } else {
                Err(VmError::NotYet(ny))
            }
        }
        Err(e) => Err(e),
    }
}

fn loaded_bounded(
    vm: &Vm,
    o: ObjRef,
    what: &str,
    bounded: &mut Option<BoundedIssues<'_>>,
) -> Result<bool, VmError> {
    if is_unresident(vm, o)? {
        if let Some((unloaded, _, truncated)) = bounded.as_mut() {
            push_bounded(unloaded, truncated, handle_path(vm, o));
            return Ok(false);
        }
        let text = format!("RefreshBalanceDataFromMissionCompletion: the unloaded {what} {}", handle_path(vm, o));
        return Err(NotYet::layer_absent(text, LOAD_LAYER, RECORD).into());
    }
    Ok(true)
}

/// What the native does: its answer, and the new `RegionGameStages` when a record is removed.
#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub matched: bool,
    pub stages: Option<Value>,
}

impl Outcome {
    fn nothing() -> Self {
        Outcome { matched: false, stages: None }
    }
}

/// Steps 1 to 6 (module documentation). Reads only. `definition` is the bridge's globals definition, `playthrough`
/// its current playthrough index. Strictly `ParityMode::Off` only (`ParityMode::Reference` refuses `NotPorted`).
pub fn plan(vm: &Vm, controller: ObjRef, mission: &Value, definition: Option<ObjRef>, playthrough: i32) -> Result<Outcome, VmError> {
    check_off(vm)?;
    plan_inner(vm, controller, mission, definition, playthrough, None).map(|b| b.outcome)
}

/// Bounded `ParityMode::Off` variant of [`plan`] (UNVERIFIED in game; `ParityMode::Reference` refuses `NotPorted`).
/// Keeps every strict preflight check (controller class, negative playthrough index, mission `None`/class check,
/// `None` balance entries, and `RegionGameStageData` shape when a reset fires), while skipping unresident handles
/// (mission, globals definition, `DlcExpansion`, or `BalanceDefinitions` entries) and decode-skipped properties
/// (`DlcExpansion`, `RegionBalanceData`, `BalanceByRegion`, `RegionGameStages`) and recording their paths up to
/// [`MAX_BOUNDED_ISSUES`] instead of halting mission handoffs. Reads only; loads nothing.
pub fn plan_bounded_off(
    vm: &Vm,
    controller: ObjRef,
    mission: &Value,
    definition: Option<ObjRef>,
    playthrough: i32,
) -> Result<BoundedOutcome, VmError> {
    check_off(vm)?;
    let mut skipped_balances = Vec::new();
    let mut unloaded_balances = Vec::new();
    let mut issues_truncated = false;
    let outcome = plan_inner(
        vm,
        controller,
        mission,
        definition,
        playthrough,
        Some((&mut unloaded_balances, &mut skipped_balances, &mut issues_truncated)),
    )?;
    Ok(BoundedOutcome { outcome: outcome.outcome, unloaded_balances, skipped_balances, issues_truncated })
}

type BoundedIssues<'a> = (&'a mut Vec<String>, &'a mut Vec<String>, &'a mut bool);

fn plan_inner(
    vm: &Vm,
    controller: ObjRef,
    mission: &Value,
    definition: Option<ObjRef>,
    playthrough: i32,
    mut bounded: Option<BoundedIssues<'_>>,
) -> Result<BoundedOutcome, VmError> {
    let empty_outcome = || BoundedOutcome {
        outcome: Outcome::nothing(),
        unloaded_balances: Vec::new(),
        skipped_balances: Vec::new(),
        issues_truncated: false,
    };
    // 1. The receiver and the index.
    let class = vm.space.heap.get(controller)?.class;
    if !vm.space.classes.by_path(CONTROLLER_CLASS).is_some_and(|b| vm.space.classes.is_child_of(class, b)) {
        return Err(script(format!("{} is not a WillowPlayerController", class_path(vm, class))));
    }
    if playthrough < 0 {
        return Err(script(format!("{NEGATIVE} ({playthrough})")));
    }
    // 2. The mission.
    let Some(mission) = object_of(mission, "the mission")? else {
        return Err(script("called with a None mission".to_string()));
    };
    let mission_class = vm.space.heap.get(mission)?.class;
    if !is_a(vm, mission_class, MISSION_CLASS) {
        return Err(script(format!("{} is not a MissionDefinition", class_path(vm, mission_class))));
    }
    if !loaded_bounded(vm, mission, "mission", &mut bounded)? {
        return Ok(empty_outcome());
    }
    // 3. The globals definition.
    let Some(definition) = definition else {
        return Ok(empty_outcome());
    };
    if !loaded_bounded(vm, definition, "globals definition", &mut bounded)? {
        return Ok(empty_outcome());
    }
    // 4. The table and the entry, by position.
    let Some(dlc_val) = prop_bounded(vm, mission, "DlcExpansion", &mut bounded)? else {
        return Ok(empty_outcome());
    };
    let table_owner = match object_of(&dlc_val, "DlcExpansion")? {
        Some(x) => {
            if !loaded_bounded(vm, x, "expansion", &mut bounded)? {
                return Ok(empty_outcome());
            }
            x
        }
        None => definition,
    };
    let Some(table_val) = prop_bounded(vm, table_owner, "RegionBalanceData", &mut bounded)? else {
        return Ok(empty_outcome());
    };
    let table = array(table_val, "RegionBalanceData")?;
    let Some(entry) = usize::try_from(playthrough).ok().and_then(|i| table.get(i)) else {
        return Ok(empty_outcome());
    };
    // 5. The search: one reset per matching override, duplicates included.
    let mut resets: Vec<Option<ObjRef>> = Vec::new();
    for b in array(field(vm, entry, "BalanceDefinitions")?, "BalanceDefinitions")? {
        let Some(balance) = object_of(&b, "a BalanceDefinitions entry")? else {
            return Err(script("a None BalanceDefinitions entry".to_string()));
        };
        if is_unresident(vm, balance)? {
            if let Some((unloaded, _, truncated)) = bounded.as_mut() {
                push_bounded(unloaded, truncated, handle_path(vm, balance));
                continue;
            }
            return Err(NotYet::layer_absent(unloaded_balance(&handle_path(vm, balance)), BALANCE_LAYER, RECORD).into());
        }
        let regions = match prop(vm, balance, "BalanceByRegion") {
            Ok(v) => array(v, "BalanceByRegion")?,
            Err(VmError::NotYet(ny)) if matches!(ny.missing, ow_core::Missing::NotRead) => {
                if let Some((_, skipped, truncated)) = bounded.as_mut() {
                    push_bounded(skipped, truncated, handle_path(vm, balance));
                    continue;
                }
                return Err(VmError::NotYet(ny));
            }
            Err(e) => return Err(e),
        };
        for region in regions {
            let region_def = object_of(&field(vm, &region, "Region")?, "Region")?;
            for o in array(field(vm, &region, "MissionOverrides")?, "MissionOverrides")? {
                if object_of(&field(vm, &o, "Mission")?, "an override's Mission")? == Some(mission) {
                    resets.push(region_def);
                }
            }
        }
    }
    if resets.is_empty() {
        return Ok(empty_outcome());
    }
    // 6. The plan, one removal per reset against the array as the earlier removals leave it.
    let Some(stages_val) = prop_bounded(vm, controller, "RegionGameStages", &mut bounded)? else {
        return Ok(BoundedOutcome {
            outcome: Outcome { matched: true, stages: None },
            unloaded_balances: Vec::new(),
            skipped_balances: Vec::new(),
            issues_truncated: false,
        });
    };
    let mut stages = array(stages_val, "RegionGameStages")?;
    let mut removed = false;
    for region in resets {
        let mut hit = None;
        for (i, record) in stages.iter().enumerate() {
            let def = object_of(&field(vm, record, "RegionDef")?, "RegionDef")?;
            let idx = match field(vm, record, "PlaythroughIdx")? {
                Value::Int(n) => n,
                other => return Err(script(format!("PlaythroughIdx holds {}, not an int", other.kind_name()))),
            };
            if def == region && idx == playthrough {
                hit = Some(i);
                break;
            }
        }
        if let Some(i) = hit {
            stages.remove(i);
            removed = true;
        }
    }
    Ok(BoundedOutcome {
        outcome: Outcome { matched: true, stages: removed.then(|| Value::array(stages)) },
        unloaded_balances: Vec::new(),
        skipped_balances: Vec::new(),
        issues_truncated: false,
    })
}

#[cfg(test)]
#[path = "balance_refresh_tests.rs"]
mod tests;
