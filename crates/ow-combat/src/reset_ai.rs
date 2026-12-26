//! Owner: lane IMPL-RESET-AI-AND-CLEAR-DEN-STATS. Clean-room `ParityMode::Off` bindings for sections 2 and 4 of
//! `docs/verification/NATIVE_RESET_AI_AND_SHIELD_DEPLETED.md` (#829, decision 2026-12-04-07). AI-assisted
//! (Antigravity / Gemini 4 Neon).
//!
//! **Every rule here is UNVERIFIED in the running game.** `ParityMode::Reference` binds nothing and stays unchanged.
//! Section 3 (`WillowPawn.OnShieldDepleted` and stage 10 shield depletion) is intentionally out of scope here.
//!
//! - **§2 (`WillowGameInfo.ResetAI` and `IHealable` resets):** walks `TargetableList.FullTargetableList` directly
//!   (never scanning `Actors::list()`), gates on `WillowGame.IHealable` via load-free `Vm::implements_read_only`,
//!   applies the boss gate (`bBossesRegenHealthOnReset` / `WillowMind.AIClass.bBoss`, by fit) and `AIDef.bHealOnReset`
//!   gate, and preflights every health/shield pool refill, `HitRegionDamageList` clear, AI `bInjured := 0`,
//!   `DrivenVehicle` refusal, `ShieldResourcePool` primed-state check, `StatusEffectComp.ClearAllStatusEffects(false)`
//!   and `AIDef.OnReset` check across all entries before the first committed write.
//! - **Spawn harness registration (hub ruling `2026-12-04-07`):** [`harness_register_targetable`] registers spawned
//!   pawns into [`TargetableList`] in `ParityMode::Off` only, logging a harness input line (UNVERIFIED). Reference is
//!   untouched.
//! - **§4 (`StatusEffectsComponent.ClearDenStats`, `RemoveDenStat`, `WillowAIPawn.RemoveDenStat` and
//!   `WillowAIPawn.TranslateToDenStat`):** deduplicates `ActiveStatusEffects` types `1..=6`, translates to `EDenStat`
//!   `2..=7` (`0` skipped), resolves `WillowMind.GetDen()` via [`PopulationMaster`] / `PopulationOpportunityIndex`
//!   (by fit), applies strictly one-hop `SharedThreatDens` propagation and `StatValue` decrements, and dispatches
//!   `PopulationAspect.DenStatRemoved(Pawn)` on `Aspect` and `Aspects` after a full write-free, load-free,
//!   dispatch-free preflight.

use std::cell::RefCell;
use std::rc::Rc;

use ow_core::{DetMap, NotYet, ParityMode};
use ow_object::ids::{ClassId, FuncId, ObjRef, PropAddr, PropId, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;
use ow_world::pools::{KNOWN_HOOK_CLASSES, POOL_SLOTS, PoolRef};

use crate::bleed_natives::{
    ClearAllStatusEffectsPlan, commit_clear_all_status_effects, preflight_clear_all_status_effects,
};
use crate::hit::{bind_fn, this, with_state};

/// Where these rules are recorded.
pub const RECORD: &str = "docs/verification/NATIVE_RESET_AI_AND_SHIELD_DEPLETED.md";

/// Native paths bound by this module in `ParityMode::Off` (keep-existing).
pub const RESET_AI: &str = "WillowGame.WillowGameInfo.ResetAI";
pub const WILLOW_PAWN_FULLY_REPLENISH_LIFE: &str = "WillowGame.WillowPawn.FullyReplenishLife";
pub const WILLOW_AI_PAWN_FULLY_REPLENISH_LIFE: &str = "WillowGame.WillowAIPawn.FullyReplenishLife";
pub const WILLOW_PAWN_FULLY_REPLENISH_SHIELDS: &str = "WillowGame.WillowPawn.FullyReplenishShields";
pub const WILLOW_PAWN_REMOVE_ALL_STATUS_EFFECTS: &str = "WillowGame.WillowPawn.RemoveAllStatusEffects";
pub const WILLOW_AI_PAWN_REMOVE_ALL_STATUS_EFFECTS: &str = "WillowGame.WillowAIPawn.RemoveAllStatusEffects";
pub const CLEAR_DEN_STATS: &str = "WillowGame.StatusEffectsComponent.ClearDenStats";
pub const STATUS_COMP_REMOVE_DEN_STAT: &str = "WillowGame.StatusEffectsComponent.RemoveDenStat";
pub const AI_PAWN_REMOVE_DEN_STAT: &str = "WillowGame.WillowAIPawn.RemoveDenStat";
pub const TRANSLATE_TO_DEN_STAT: &str = "WillowGame.WillowAIPawn.TranslateToDenStat";

/// The `IHealable` interface class path checked by `WillowGameInfo.ResetAI`.
pub const IHEALABLE_CLASS: &str = "WillowGame.IHealable";

// ---------------------------------------------------------------------------------------------------------------
// Services: TargetableList & PopulationMaster
// ---------------------------------------------------------------------------------------------------------------

/// The world's `Engine.TargetableList` consulted directly by `WillowGameInfo.ResetAI` (§2; never a live-actor scan).
///
/// Holds either a live `Engine.TargetableList` VM object (whose `FullTargetableList` array is read directly) or a
/// harness-registered list of targetable actor entries (populated in `ParityMode::Off` by [`harness_register_targetable`]
/// per hub ruling `2026-12-04-07`).
#[derive(Debug, Default)]
pub struct TargetableList {
    list_object: Option<ObjRef>,
    entries: Vec<Option<ObjRef>>,
}

impl TargetableList {
    /// Attaches or clears a live `Engine.TargetableList` object whose `FullTargetableList` array `ResetAI` reads.
    pub fn set_object(&mut self, list: Option<ObjRef>) {
        self.list_object = list;
    }

    /// Returns the attached `Engine.TargetableList` object, if any.
    pub fn object(&self) -> Option<ObjRef> {
        self.list_object
    }

    /// Registers `actor` in the harness entry list if not already present. Returns `true` if newly added.
    pub fn register(&mut self, actor: ObjRef) -> bool {
        if self.entries.contains(&Some(actor)) {
            return false;
        }
        self.entries.push(Some(actor));
        true
    }

    /// Appends a raw entry (including `None` slots) to the direct entry list.
    pub fn push_entry(&mut self, entry: Option<ObjRef>) {
        self.entries.push(entry);
    }

    /// Clears all direct entries (does not detach `list_object`).
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Direct entries registered without an `Engine.TargetableList` object.
    pub fn entries(&self) -> &[Option<ObjRef>] {
        &self.entries
    }

    /// Whether no object is attached and no direct entries are registered.
    pub fn is_empty(&self) -> bool {
        self.list_object.is_none() && self.entries.is_empty()
    }
}

/// Gets or installs the VM's [`TargetableList`] service.
pub fn targetable_list(vm: &mut Vm) -> Result<Rc<RefCell<TargetableList>>, VmError> {
    match vm.service::<TargetableList>() {
        Some(t) => Ok(t),
        None => vm.add_service(TargetableList::default()),
    }
}

/// The harness log line recorded when `ow-combat`'s spawn harness registers a pawn in `TargetableList` in `Off`
/// (hub ruling `2026-12-04-07`; UNVERIFIED).
pub fn targetable_register_line(vm: &Vm, actor: ObjRef) -> String {
    let class = path_of(vm, actor);
    format!(
        "harness input: spawn harness registered {class} in Engine.TargetableList for WillowGameInfo.ResetAI \
         (hub ruling 2026-12-04-07; UNVERIFIED)"
    )
}

/// Registers a spawned pawn into [`TargetableList`] in `ParityMode::Off` only, logging [`targetable_register_line`].
/// Idempotent per pawn; `ParityMode::Reference` is a no-op (no service installed, nothing logged).
pub fn harness_register_targetable(vm: &mut Vm, actor: ObjRef) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    let service = targetable_list(vm)?;
    let added = service
        .try_borrow_mut()
        .map_err(|_| VmError::ServiceBorrowed("TargetableList"))?
        .register(actor);
    if !added {
        return Ok(());
    }
    vm.log.push(targetable_register_line(vm, actor));
    // In cooked-package worlds, resolve `WillowGame.IHealable` and the spawned actor's interface table at set-up
    // time so `ResetAI`'s strictly load-free preflight can read them without loading.
    if vm.defs.code().classes().next().is_some() {
        let _ = vm.find_class_if_present(IHEALABLE_CLASS)?;
        let class = vm.space.heap.get(actor)?.class;
        let _ = vm.resolve_interface_tables(class);
    }
    Ok(())
}

/// The world's `PopulationMaster` opportunity table consulted by `WillowMind.GetDen()` via
/// `GearboxMind.PopulationOpportunityIndex` (§4.1; UNVERIFIED).
#[derive(Debug, Default)]
pub struct PopulationMaster {
    opportunities: DetMap<i32, ObjRef>,
}

impl PopulationMaster {
    pub fn set_opportunity(&mut self, index: i32, opportunity: ObjRef) {
        self.opportunities.insert(index, opportunity);
    }

    pub fn remove_opportunity(&mut self, index: i32) {
        self.opportunities.remove(&index);
    }

    pub fn get_opportunity(&self, index: i32) -> Option<ObjRef> {
        self.opportunities.get(&index).copied()
    }

    pub fn clear(&mut self) {
        self.opportunities.clear();
    }
}

/// Gets or installs the VM's [`PopulationMaster`] service.
pub fn population_master(vm: &mut Vm) -> Result<Rc<RefCell<PopulationMaster>>, VmError> {
    match vm.service::<PopulationMaster>() {
        Some(m) => Ok(m),
        None => vm.add_service(PopulationMaster::default()),
    }
}

/// Binds sections 2 and 4 natives in `ParityMode::Off` only (keep-existing). `ParityMode::Reference` binds nothing.
pub fn register(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    bind_fn(vm, RESET_AI, reset_ai)?;
    bind_fn(vm, WILLOW_PAWN_FULLY_REPLENISH_LIFE, willow_pawn_fully_replenish_life)?;
    bind_fn(vm, WILLOW_AI_PAWN_FULLY_REPLENISH_LIFE, willow_ai_pawn_fully_replenish_life)?;
    bind_fn(vm, WILLOW_PAWN_FULLY_REPLENISH_SHIELDS, willow_pawn_fully_replenish_shields)?;
    bind_fn(vm, WILLOW_PAWN_REMOVE_ALL_STATUS_EFFECTS, willow_pawn_remove_all_status_effects)?;
    bind_fn(vm, WILLOW_AI_PAWN_REMOVE_ALL_STATUS_EFFECTS, willow_ai_pawn_remove_all_status_effects)?;
    bind_fn(vm, CLEAR_DEN_STATS, clear_den_stats)?;
    bind_fn(vm, STATUS_COMP_REMOVE_DEN_STAT, status_comp_remove_den_stat)?;
    bind_fn(vm, AI_PAWN_REMOVE_DEN_STAT, ai_pawn_remove_den_stat)?;
    bind_fn(vm, TRANSLATE_TO_DEN_STAT, translate_to_den_stat)?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------
// Pure value mappings (§3.1 & §4.1)
// ---------------------------------------------------------------------------------------------------------------

/// Computes `WillowShield.bPrimed` from `ShieldDef.ShieldPrimeMechanism` (`0..=6`) and the new pool state (§3.1;
/// UNVERIFIED in the running game).
pub fn compute_shield_primed(mechanism: u8, current: f32, min: f32, max: f32, been_full: bool) -> bool {
    match mechanism {
        0 => false,                        // SPM_NoPrime
        1 => current == max,               // SPM_PrimeOnFull
        2 => current <= min || !been_full, // SPM_PrimeOnEmptyAfterFullRecharge
        3 => current <= min,               // SPM_PrimeOnEmpty
        4 => true,                         // SPM_AlwaysPrimed
        5 => current > min,                // SPM_PrimedWhenNotEmpty
        6 => current > min && been_full,   // SPM_PrimedWhenNotEmptyAfterFullRecharge
        _ => false,
    }
}

/// Translates `StatusEffectDefinition.EStatusEffectType` (`1..=6`) to `WillowAIPawn.EDenStat` (`2..=7`); `0` and any
/// other byte map to `0` (`DenStat_None`) (§4.1; UNVERIFIED).
pub fn translate_status_to_den_stat(status_type: u8) -> u8 {
    match status_type {
        1 => 2, // STATUS_EFFECT_Ignite -> DenStat_OnFire
        2 => 3, // STATUS_EFFECT_Corrosive -> DenStat_Corrosive
        3 => 4, // STATUS_EFFECT_Shock -> DenStat_Shocked
        4 => 5, // STATUS_EFFECT_Amp -> DenStat_Slagged
        5 => 6, // STATUS_EFFECT_Slow -> DenStat_Slowed
        6 => 7, // STATUS_EFFECT_Healing -> DenStat_Healing
        _ => 0, // STATUS_EFFECT_Unknown or other -> DenStat_None
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Shared read-only preflight helpers (write-free, load-free, dispatch-free)
// ---------------------------------------------------------------------------------------------------------------

fn bad(what: &str, message: impl Into<String>) -> VmError {
    VmError::Script {
        function: what.to_string(),
        message: message.into(),
    }
}

fn path_of(vm: &Vm, o: ObjRef) -> String {
    vm.space
        .heap
        .get(o)
        .ok()
        .and_then(|x| vm.space.classes.get_layout(x.class))
        .map_or_else(String::new, |l| l.path().to_string())
}

fn resident(vm: &Vm, o: ObjRef) -> Result<(), VmError> {
    let x = vm.space.heap.get(o)?;
    let short = vm
        .space
        .classes
        .get_layout(x.class)
        .is_some_and(|l| x.slots.len() < l.slot_count() as usize);
    if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || short {
        let name = vm.defs.handle_path(o).unwrap_or_else(|| path_of(vm, o));
        return Err(NotYet::not_read(
            format!("{name}: an object the store has not loaded (a load is a write)"),
            RECORD,
        )
        .into());
    }
    Ok(())
}

fn is_a(vm: &Vm, o: ObjRef, wanted: &str) -> Result<bool, VmError> {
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
        cursor = l.super_class();
    }
    Ok(false)
}

fn class_leaf_name(vm: &Vm, o: ObjRef) -> Result<String, VmError> {
    let class = vm.space.heap.get(o)?.class;
    Ok(vm
        .space
        .classes
        .get_layout(class)
        .map(|l| l.path().name().to_string())
        .unwrap_or_default())
}

fn class_named_in_chain(vm: &Vm, o: ObjRef, leaf: &str) -> Result<bool, VmError> {
    let mut cursor = Some(vm.space.heap.get(o)?.class);
    let mut steps = 0usize;
    while let Some(c) = cursor.filter(|_| steps < 256) {
        steps += 1;
        let Some(l) = vm.space.classes.get_layout(c) else {
            return Ok(false);
        };
        if l.path().name().eq_ignore_ascii_case(leaf) {
            return Ok(true);
        }
        cursor = l.super_class();
    }
    Ok(false)
}

fn prop_decl(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, PropertyDecl), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm
        .space
        .prop(class, name)
        .ok_or_else(|| bad(what, format!("{} declares no {name}", path_of(vm, o))))?;
    let decl = vm
        .space
        .classes
        .decl(p)
        .cloned()
        .ok_or_else(|| bad(what, format!("{name} has no declaration")))?;
    Ok((p, decl))
}

fn has_prop(vm: &Vm, o: ObjRef, name: &str) -> Result<bool, VmError> {
    let class = vm.space.heap.get(o)?.class;
    Ok(vm.space.prop(class, name).is_some())
}

fn read_bool(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, bool), VmError> {
    let (p, d) = prop_decl(vm, o, name, what)?;
    if !matches!(d.kind, PropKind::Bool) || d.array_dim != 1 {
        return Err(bad(what, format!("{name} is not declared as a scalar bool")));
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Bool(b) => Ok((p, *b)),
        other => Err(bad(what, format!("{name} holds {}, not a bool", other.kind_name()))),
    }
}

fn read_byte(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, u8), VmError> {
    let (p, d) = prop_decl(vm, o, name, what)?;
    if !matches!(d.kind, PropKind::Byte { .. }) || d.array_dim != 1 {
        return Err(bad(what, format!("{name} is not declared as a scalar byte")));
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Byte(b) => Ok((p, *b)),
        other => Err(bad(what, format!("{name} holds {}, not a byte", other.kind_name()))),
    }
}

fn read_int(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, i32), VmError> {
    let (p, d) = prop_decl(vm, o, name, what)?;
    if !matches!(d.kind, PropKind::Int) || d.array_dim != 1 {
        return Err(bad(what, format!("{name} is not declared as a scalar int")));
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Int(n) => Ok((p, *n)),
        other => Err(bad(what, format!("{name} holds {}, not an int", other.kind_name()))),
    }
}

fn read_float_finite(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, f32), VmError> {
    let (p, d) = prop_decl(vm, o, name, what)?;
    if !matches!(d.kind, PropKind::Float | PropKind::FloatAttribute) || d.array_dim != 1 {
        return Err(bad(what, format!("{name} is not declared as a scalar float or float attribute")));
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Float(f) if f.is_finite() => Ok((p, *f)),
        Value::Float(_) => Err(bad(what, format!("{name} holds a non-finite float"))),
        other => Err(bad(what, format!("{name} holds {}, not a float", other.kind_name()))),
    }
}

fn read_float_prop(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<PropId, VmError> {
    let (p, d) = prop_decl(vm, o, name, what)?;
    if !matches!(d.kind, PropKind::Float | PropKind::FloatAttribute) || d.array_dim != 1 {
        return Err(bad(what, format!("{name} is not declared as a scalar float or float attribute")));
    }
    Ok(p)
}

fn read_obj(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, Option<ObjRef>), VmError> {
    let (p, d) = prop_decl(vm, o, name, what)?;
    if !matches!(d.kind, PropKind::Object { .. }) || d.array_dim != 1 {
        return Err(bad(what, format!("{name} is not declared as a scalar object")));
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Object(r) => Ok((p, *r)),
        other => Err(bad(what, format!("{name} holds {}, not an object", other.kind_name()))),
    }
}

fn read_opt_obj(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<ObjRef>, VmError> {
    if !has_prop(vm, o, name)? {
        return Ok(None);
    }
    Ok(read_obj(vm, o, name, what)?.1)
}

fn read_struct(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, StructId, Value), VmError> {
    let (p, d) = prop_decl(vm, o, name, what)?;
    let PropKind::Struct(sid) = d.kind else {
        return Err(bad(what, format!("{name} is not declared as a struct")));
    };
    if d.array_dim != 1 {
        return Err(bad(what, format!("{name} is not declared as a scalar struct")));
    }
    let v = vm.space.read(o, PropAddr::scalar(p))?.clone();
    if !matches!(v, Value::Struct(_)) {
        return Err(bad(what, format!("{name} holds {}, not a struct", v.kind_name())));
    }
    Ok((p, sid, v))
}

fn read_obj_array(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, Vec<Option<ObjRef>>), VmError> {
    let (p, d) = prop_decl(vm, o, name, what)?;
    match &d.kind {
        PropKind::Array(inner) if matches!(**inner, PropKind::Object { .. }) && d.array_dim == 1 => {}
        _ => return Err(bad(what, format!("{name} is not declared as an array of objects"))),
    }
    let Value::Array(items) = vm.space.read(o, PropAddr::scalar(p))? else {
        return Err(bad(what, format!("{name} does not hold an array")));
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items.iter() {
        match item {
            Value::Object(r) => out.push(*r),
            other => {
                return Err(bad(
                    what,
                    format!("{name} contains {}, not an object", other.kind_name()),
                ));
            }
        }
    }
    Ok((p, out))
}

fn read_targetable_array(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Vec<Option<ObjRef>>, VmError> {
    let (p, d) = prop_decl(vm, o, name, what)?;
    match &d.kind {
        PropKind::Array(inner)
            if matches!(**inner, PropKind::Interface { .. } | PropKind::Object { .. }) && d.array_dim == 1 => {}
        _ => {
            return Err(bad(
                what,
                format!("{name} is not declared as a dynamic array of interfaces or objects"),
            ));
        }
    }
    let Value::Array(items) = vm.space.read(o, PropAddr::scalar(p))? else {
        return Err(bad(what, format!("{name} does not hold an array")));
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items.iter() {
        match item {
            Value::Interface(r) | Value::Object(r) => out.push(*r),
            other => {
                return Err(bad(
                    what,
                    format!("{name} contains {}, not an interface or object", other.kind_name()),
                ));
            }
        }
    }
    Ok(out)
}

fn read_struct_array(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, StructId, Vec<Value>), VmError> {
    let (p, d) = prop_decl(vm, o, name, what)?;
    let PropKind::Array(inner) = &d.kind else {
        return Err(bad(what, format!("{name} is not declared as an array of structs")));
    };
    let PropKind::Struct(sid) = **inner else {
        return Err(bad(what, format!("{name} is not declared as an array of structs")));
    };
    if d.array_dim != 1 {
        return Err(bad(what, format!("{name} is not declared as a dynamic array of structs")));
    }
    let Value::Array(items) = vm.space.read(o, PropAddr::scalar(p))? else {
        return Err(bad(what, format!("{name} does not hold an array")));
    };
    for item in items.iter() {
        if !matches!(item, Value::Struct(_)) {
            return Err(bad(
                what,
                format!("{name} contains {}, not a struct", item.kind_name()),
            ));
        }
    }
    Ok((p, sid, items.as_ref().clone()))
}

fn read_equipped_shield_slot(vm: &Vm, pawn: ObjRef, what: &str) -> Result<Option<ObjRef>, VmError> {
    if !has_prop(vm, pawn, "EquippedItems")? {
        return Ok(None);
    }
    let (p, d) = prop_decl(vm, pawn, "EquippedItems", what)?;
    match &d.kind {
        PropKind::Object { .. } if d.array_dim >= 1 => {
            let addr = if d.array_dim > 1 {
                PropAddr::element(p, 0)
            } else {
                PropAddr::scalar(p)
            };
            match vm.space.read(pawn, addr)? {
                Value::Object(r) => Ok(*r),
                other => Err(bad(
                    what,
                    format!("EquippedItems[0] holds {}, not an object", other.kind_name()),
                )),
            }
        }
        PropKind::Array(inner) if matches!(**inner, PropKind::Object { .. }) && d.array_dim == 1 => {
            let Value::Array(items) = vm.space.read(pawn, PropAddr::scalar(p))? else {
                return Err(bad(what, "EquippedItems does not hold an array"));
            };
            let Some(first) = items.first() else {
                return Ok(None);
            };
            match first {
                Value::Object(r) => Ok(*r),
                other => Err(bad(
                    what,
                    format!("EquippedItems[0] holds {}, not an object", other.kind_name()),
                )),
            }
        }
        _ => Err(bad(
            what,
            "EquippedItems is not declared as an object array",
        )),
    }
}

fn check_write(vm: &Vm, o: ObjRef, p: PropId, v: &Value, what: &str) -> Result<(), VmError> {
    vm.space
        .heap
        .check_write_in(&vm.space.classes, o, PropAddr::scalar(p), &[], v)
        .map_err(|e| bad(what, format!("write preflight failed: {e}")))
}

fn marks(vm: &Vm) -> (u64, u64, u64) {
    (
        vm.space.heap.committed_writes(),
        vm.rng.draws(),
        vm.defs.load_transitions(),
    )
}

fn world_time_read_only(vm: &Vm, what: &str) -> Result<f32, VmError> {
    let mut wi = None;
    if let Some(actors) = vm.service::<ow_world::actors::Actors>() {
        wi = actors
            .try_borrow()
            .map_err(|_| VmError::ServiceBorrowed("Actors"))?
            .world_info();
    }
    if wi.is_none() && vm.service::<crate::hit::CombatState>().is_some() {
        wi = with_state(vm, |s| s.world)?;
    }
    let Some(wi) = wi else {
        return Ok(0.0);
    };
    resident(vm, wi)?;
    Ok(read_float_finite(vm, wi, "TimeSeconds", what)?.1)
}

fn req_byte_arg(c: &NativeCall<'_>, i: usize, what: &str) -> Result<u8, VmError> {
    if !c.has(i) {
        return Err(bad(what, format!("missing byte argument {i}")));
    }
    match c.arg(i)? {
        Value::Byte(b) => Ok(*b),
        other => Err(bad(what, format!("argument {i} holds {}, not a byte", other.kind_name()))),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// §2 WillowGameInfo.ResetAI & IHealable preflight/commit
// ---------------------------------------------------------------------------------------------------------------

struct PoolRefillPlan {
    pool: ObjRef,
    p_current: PropId,
    current: f32,
    remainder: Option<(PropId, f32)>,
    idle_time: Option<(PropId, f32)>,
    last_update_time: Option<(PropId, f32)>,
}

struct ReplenishLifePlan {
    health: Option<PoolRefillPlan>,
    hit_region: Option<(ObjRef, PropId)>,
    injured: Option<(ObjRef, PropId)>,
}

struct ResetEntryPlan {
    life: Option<ReplenishLifePlan>,
    shield: Option<PoolRefillPlan>,
    status: Option<ClearAllStatusEffectsPlan>,
}

/// Resolves a `ResourcePoolReference` strictly read-only, checking manager and pool residency BEFORE reading
/// `PoolGUID`.
fn resolve_pool_read_only(vm: &Vm, r: PoolRef, what: &str) -> Result<Option<ObjRef>, VmError> {
    let Some(manager) = r.manager else {
        return Ok(None);
    };
    if r.index >= POOL_SLOTS {
        return Ok(None);
    }
    resident(vm, manager)?;
    let Some(pool) = ow_world::pools::slot(&vm.space, manager, r.index)? else {
        return Ok(None);
    };
    resident(vm, pool)?;
    let (_, guid) = read_byte(vm, pool, "PoolGUID", what)?;
    if guid == r.guid {
        Ok(Some(pool))
    } else {
        Ok(None)
    }
}

fn integer_only_read_only(vm: &Vm, pool: ObjRef, what: &str) -> Result<bool, VmError> {
    let Some(def) = read_opt_obj(vm, pool, "Definition", what)? else {
        return Ok(false);
    };
    resident(vm, def)?;
    let Some(resource) = read_opt_obj(vm, def, "Resource", what)? else {
        return Ok(false);
    };
    resident(vm, resource)?;
    Ok(read_bool(vm, resource, "bIntegerOnlyUpdates", what)?.1)
}

/// Preflights `ResourcePool.SetCurrentValue(GetMaxValue(false))` strictly read-only.
fn preflight_pool_set_max(
    vm: &Vm,
    pool: ObjRef,
    check_shield_prime: bool,
    what: &str,
) -> Result<Option<PoolRefillPlan>, VmError> {
    let (_, authoritative) = read_bool(vm, pool, "bIsAuthoritative", what)?;
    if !authoritative {
        return Ok(None);
    }
    let leaf = class_leaf_name(vm, pool)?;
    if !KNOWN_HOOK_CLASSES.iter().any(|k| k.eq_ignore_ascii_case(&leaf)) {
        return Err(NotYet::not_read(
            format!("the \"current value changed\" hook of pool class {leaf} (not read)"),
            RECORD,
        )
        .into());
    }
    let (_, min) = read_float_finite(vm, pool, "MinValue", what)?;
    let (_, raw_max) = read_float_finite(vm, pool, "MaxValue", what)?;
    let p_current = read_float_prop(vm, pool, "CurrentValue", what)?;

    let int_only = integer_only_read_only(vm, pool, what)?;
    let mut max = raw_max;
    let mut val = raw_max;
    let mut rem_val = None;
    if int_only {
        max = max.trunc();
        let whole = val.trunc();
        rem_val = Some(val - whole);
        val = whole;
    }
    let low = if max < val { max } else { val };
    let current = if min < low { low } else { min };

    check_write(vm, pool, p_current, &Value::Float(current), what)?;

    let remainder = if let Some(r) = rem_val {
        let p_rem = read_float_prop(vm, pool, "RateRemainder", what)?;
        check_write(vm, pool, p_rem, &Value::Float(r), what)?;
        Some((p_rem, r))
    } else {
        None
    };

    let has_idle = has_prop(vm, pool, "PoolIdleDelayStartTime")?;
    let has_last = has_prop(vm, pool, "LastUpdateTime")?;
    let t = if has_idle || has_last {
        world_time_read_only(vm, what)?
    } else {
        0.0
    };

    let idle_time = if has_idle {
        let p_idle = read_float_prop(vm, pool, "PoolIdleDelayStartTime", what)?;
        check_write(vm, pool, p_idle, &Value::Float(t), what)?;
        Some((p_idle, t))
    } else {
        None
    };
    let last_update_time = if has_last {
        let p_last = read_float_prop(vm, pool, "LastUpdateTime", what)?;
        check_write(vm, pool, p_last, &Value::Float(t), what)?;
        Some((p_last, t))
    } else {
        None
    };

    if check_shield_prime && class_named_in_chain(vm, pool, "ShieldResourcePool")? {
        preflight_shield_primed_state(vm, pool, current, min, raw_max, what)?;
    }

    Ok(Some(PoolRefillPlan {
        pool,
        p_current,
        current,
        remainder,
        idle_time,
        last_update_time,
    }))
}

/// Checks `ShieldResourcePool.OnValueChanged`'s primed-state update (§2.2, §3.1) read-only: requires a non-`None`
/// `Definition` on the pool, compares against the pool's effective `MaxValue`, and if an equipped `WillowShield` at
/// `EquippedItems[0]` would toggle `bPrimed`, refuses in preflight with typed `NotPorted`.
fn preflight_shield_primed_state(
    vm: &Vm,
    pool: ObjRef,
    new_current: f32,
    min: f32,
    effective_max: f32,
    what: &str,
) -> Result<(), VmError> {
    let Some(def) = read_obj(vm, pool, "Definition", what)?.1 else {
        return Ok(());
    };
    resident(vm, def)?;
    let Some(prov) = read_opt_obj(vm, pool, "AssociatedProvider", what)? else {
        return Ok(());
    };
    resident(vm, prov)?;
    if !is_a(vm, prov, "Engine.Controller")? {
        return Ok(());
    }
    let Some(pawn) = read_obj(vm, prov, "Pawn", what)?.1 else {
        return Ok(());
    };
    resident(vm, pawn)?;
    if !is_a(vm, pawn, "WillowGame.WillowPawn")? {
        return Ok(());
    }
    let Some(item) = read_equipped_shield_slot(vm, pawn, what)? else {
        return Ok(());
    };
    resident(vm, item)?;
    if !is_a(vm, item, "WillowGame.WillowShield")? {
        return Ok(());
    }
    let (_, cur_primed) = read_bool(vm, item, "bPrimed", what)?;
    let Some(shield_def) = read_obj(vm, item, "ShieldDef", what)?.1 else {
        return Ok(());
    };
    resident(vm, shield_def)?;
    let (_, mechanism) = read_byte(vm, shield_def, "ShieldPrimeMechanism", what)?;
    let (_, been_full) = read_bool(vm, pool, "bHasPoolBeenFullSinceLastBeingDepleted", what)?;
    let new_primed = compute_shield_primed(mechanism, new_current, min, effective_max, been_full);
    if new_primed != cur_primed {
        return Err(NotYet::not_ported(
            "ShieldResourcePool.OnValueChanged: ShieldPrimedStateChanged",
            RECORD,
        )
        .into());
    }
    Ok(())
}

fn commit_pool_refill(vm: &mut Vm, plan: PoolRefillPlan) -> Result<(), VmError> {
    if let Some((p_rem, r)) = plan.remainder {
        vm.space.write(plan.pool, PropAddr::scalar(p_rem), Value::Float(r))?;
    }
    vm.space
        .write(plan.pool, PropAddr::scalar(plan.p_current), Value::Float(plan.current))?;
    if let Some((p_idle, t)) = plan.idle_time {
        vm.space.write(plan.pool, PropAddr::scalar(p_idle), Value::Float(t))?;
    }
    if let Some((p_last, t)) = plan.last_update_time {
        vm.space.write(plan.pool, PropAddr::scalar(p_last), Value::Float(t))?;
    }
    Ok(())
}

fn preflight_replenish_life(vm: &Vm, actor: ObjRef, is_ai: bool, what: &str) -> Result<ReplenishLifePlan, VmError> {
    let (_, _, hp_val) = read_struct(vm, actor, "HealthPool", what)?;
    let hp_ref = ow_world::pools::read_ref(&vm.space, &hp_val)?;
    let health = match resolve_pool_read_only(vm, hp_ref, what)? {
        Some(pool) => preflight_pool_set_max(vm, pool, false, what)?,
        None => None,
    };

    let hit_region = match read_obj(vm, actor, "MyHitRegionHelper", what)?.1 {
        Some(helper) => {
            resident(vm, helper)?;
            let (p_list, _, _) = read_struct_array(vm, helper, "HitRegionDamageList", what)?;
            check_write(vm, helper, p_list, &Value::array(Vec::new()), what)?;
            Some((helper, p_list))
        }
        None => None,
    };

    let injured = if is_ai {
        let (_, driven) = read_obj(vm, actor, "DrivenVehicle", what)?;
        if driven.is_some() {
            return Err(NotYet::not_read(
                "WillowAIPawn.FullyReplenishLife: DrivenVehicle recursion",
                RECORD,
            )
            .into());
        }
        let (p_injured, _) = read_byte(vm, actor, "bInjured", what)?;
        check_write(vm, actor, p_injured, &Value::Byte(0), what)?;
        Some((actor, p_injured))
    } else {
        None
    };

    Ok(ReplenishLifePlan {
        health,
        hit_region,
        injured,
    })
}

fn commit_replenish_life(vm: &mut Vm, plan: ReplenishLifePlan) -> Result<(), VmError> {
    if let Some(pool) = plan.health {
        commit_pool_refill(vm, pool)?;
    }
    if let Some((helper, p_list)) = plan.hit_region {
        vm.space
            .write(helper, PropAddr::scalar(p_list), Value::array(Vec::new()))?;
    }
    if let Some((actor, p_injured)) = plan.injured {
        vm.space.write(actor, PropAddr::scalar(p_injured), Value::Byte(0))?;
    }
    Ok(())
}

fn preflight_replenish_shields(
    vm: &Vm,
    actor: ObjRef,
    check_hide_bar: bool,
    is_ai: bool,
    what: &str,
) -> Result<Option<PoolRefillPlan>, VmError> {
    if check_hide_bar && is_ai {
        if let Some(body) = read_obj(vm, actor, "BodyClass", what)?.1 {
            resident(vm, body)?;
            if read_bool(vm, body, "bHideEmptyShieldBar", what)?.1 {
                return Ok(None);
            }
        }
    }
    let (_, _, sh_val) = read_struct(vm, actor, "ShieldArmor", what)?;
    let sh_ref = ow_world::pools::read_ref(&vm.space, &sh_val)?;
    match resolve_pool_read_only(vm, sh_ref, what)? {
        Some(pool) => preflight_pool_set_max(vm, pool, true, what),
        None => Ok(None),
    }
}

fn preflight_remove_all_status_effects(
    vm: &mut Vm,
    actor: ObjRef,
    check_driven_vehicle: bool,
    what: &str,
) -> Result<Option<ClearAllStatusEffectsPlan>, VmError> {
    let status = match read_obj(vm, actor, "StatusEffectComp", what)?.1 {
        Some(comp) => Some(preflight_clear_all_status_effects(vm, comp, what)?),
        None => None,
    };
    if check_driven_vehicle {
        let (_, driven) = read_obj(vm, actor, "DrivenVehicle", what)?;
        if driven.is_some() {
            return Err(NotYet::not_read(
                "WillowAIPawn.RemoveAllStatusEffects: DrivenVehicle recursion",
                RECORD,
            )
            .into());
        }
    }
    Ok(status)
}

/// Checks a resident `BehaviorProviderDefinition` / `AIBehaviorProviderDefinition` read-only for any `"OnReset"`
/// event in `BehaviorSequences`.
fn provider_has_on_reset(vm: &Vm, provider: ObjRef, what: &str) -> Result<bool, VmError> {
    if !has_prop(vm, provider, "BehaviorSequences")? {
        return Ok(false);
    }
    let (_, seq_sid, sequences) = read_struct_array(vm, provider, "BehaviorSequences", what)?;
    if sequences.is_empty() {
        return Ok(false);
    }
    let seq_layout = vm
        .space
        .classes
        .struct_layout(seq_sid)
        .ok_or_else(|| bad(what, "BehaviorSequences element struct has no layout"))?;
    let Some(ev_name) = vm.space.names.find("EventData2") else {
        return Ok(false);
    };
    let Some((ev_idx, ev_decl)) = seq_layout.field(ev_name) else {
        return Ok(false);
    };
    let ev_sid = match &ev_decl.kind {
        PropKind::Array(inner) if ev_decl.array_dim == 1 => match **inner {
            PropKind::Struct(sid) => sid,
            _ => return Err(bad(what, "EventData2 is not declared as an array of structs")),
        },
        _ => return Err(bad(what, "EventData2 is not declared as a dynamic array of structs")),
    };
    let ev_layout = vm
        .space
        .classes
        .struct_layout(ev_sid)
        .ok_or_else(|| bad(what, "EventData2 element struct has no layout"))?;

    for seq in &sequences {
        let Value::Struct(seq_s) = seq else {
            return Err(bad(what, "BehaviorSequences element is not a struct"));
        };
        let Some(Value::Array(events)) = seq_s.fields.get(ev_idx as usize) else {
            return Err(bad(what, "BehaviorSequences.EventData2 does not hold an array"));
        };
        for ev in events.iter() {
            let Value::Struct(ev_s) = ev else {
                return Err(bad(what, "EventData2 element is not a struct"));
            };
            if event_struct_is_on_reset(vm, ev_layout, &ev_s.fields, what)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn event_struct_is_on_reset(
    vm: &Vm,
    ev_layout: &ow_object::layout::StructLayout,
    fields: &[Value],
    what: &str,
) -> Result<bool, VmError> {
    // Real UE3 layout: EventData2[i].UserData.EventName; also checks EventName directly if UserData is absent.
    if let Some(ud_name) = vm.space.names.find("UserData")
        && let Some((ud_idx, ud_decl)) = ev_layout.field(ud_name)
    {
        let PropKind::Struct(ud_sid) = ud_decl.kind else {
            return Err(bad(what, "EventData2.UserData is not declared as a struct"));
        };
        if ud_decl.array_dim != 1 {
            return Err(bad(what, "EventData2.UserData is not declared as a scalar struct"));
        }
        let ud_layout = vm
            .space
            .classes
            .struct_layout(ud_sid)
            .ok_or_else(|| bad(what, "UserData struct has no layout"))?;
        let Some(Value::Struct(ud_s)) = fields.get(ud_idx as usize) else {
            return Err(bad(what, "EventData2.UserData does not hold a struct"));
        };
        return struct_event_name_is_on_reset(vm, ud_layout, &ud_s.fields, what);
    }
    struct_event_name_is_on_reset(vm, ev_layout, fields, what)
}

fn struct_event_name_is_on_reset(
    vm: &Vm,
    layout: &ow_object::layout::StructLayout,
    fields: &[Value],
    what: &str,
) -> Result<bool, VmError> {
    let Some(en_name) = vm.space.names.find("EventName") else {
        return Ok(false);
    };
    let Some((en_idx, en_decl)) = layout.field(en_name) else {
        return Ok(false);
    };
    if !matches!(en_decl.kind, PropKind::Name | PropKind::Str) || en_decl.array_dim != 1 {
        return Err(bad(what, "EventName is not declared as a scalar name or string"));
    }
    match fields.get(en_idx as usize) {
        Some(Value::Name(id)) => Ok(vm.space.names.text(*id).eq_ignore_ascii_case("OnReset")),
        Some(Value::Str(s)) => Ok(s.eq_ignore_ascii_case("OnReset")),
        Some(other) => Err(bad(
            what,
            format!("EventName holds {}, not a name or string", other.kind_name()),
        )),
        None => Err(bad(what, "EventName field missing from struct")),
    }
}

fn preflight_ai_def_on_reset(vm: &Vm, ai_def: ObjRef, what: &str) -> Result<(), VmError> {
    for field in ["BehaviorProviderDefinition", "AIBehaviorProviderDefinition"] {
        if let Some(prov) = read_opt_obj(vm, ai_def, field, what)? {
            resident(vm, prov)?;
            if provider_has_on_reset(vm, prov, what)? {
                return Err(NotYet::not_ported(
                    "AIDefinition.OnReset: behavior provider OnReset sequence dispatch",
                    RECORD,
                )
                .into());
            }
        }
    }
    Ok(())
}

/// Load-free check of whether `actor`'s class implements `ihealable`.
fn implements_healable_read_only(vm: &Vm, actor: ObjRef, ihealable: ClassId) -> Result<bool, VmError> {
    let class = vm.space.heap.get(actor)?.class;
    match vm.implements_read_only(class, ihealable)? {
        Some(yes) => Ok(yes),
        None => Err(NotYet::not_read(
            format!(
                "WillowGameInfo.ResetAI: {} interface table is not resolved (resolving it is a load)",
                path_of(vm, actor)
            ),
            RECORD,
        )
        .into()),
    }
}

/// Read-only list of non-`None` targetable actors currently in the VM's [`TargetableList`], in list order.
pub fn targetables(vm: &Vm) -> Result<Vec<ObjRef>, VmError> {
    let entries = read_targetable_entries(vm, "TargetableList.targetables")?;
    Ok(entries.into_iter().flatten().collect())
}

fn read_targetable_entries(vm: &Vm, what: &str) -> Result<Vec<Option<ObjRef>>, VmError> {
    let Some(service) = vm.service::<TargetableList>() else {
        return Ok(Vec::new());
    };
    let (list_obj, direct) = {
        let guard = service
            .try_borrow()
            .map_err(|_| VmError::ServiceBorrowed("TargetableList"))?;
        (guard.object(), guard.entries().to_vec())
    };
    if let Some(obj) = list_obj {
        resident(vm, obj)?;
        return read_targetable_array(vm, obj, "FullTargetableList", what);
    }
    Ok(direct)
}

fn reset_ai(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowGameInfo.ResetAI";
    let me = this(c, WHAT)?;
    resident(c.vm, me)?;
    let (_, bosses_regen) = read_bool(c.vm, me, "bBossesRegenHealthOnReset", WHAT)?;

    let entries = read_targetable_entries(c.vm, WHAT)?;
    if entries.is_empty() {
        return Ok(Value::None);
    }

    // Look up `WillowGame.IHealable` in the class table only if at least one non-None entry exists.
    let ihealable = if entries.iter().any(Option::is_some) {
        let Some(id) = c.vm.space.classes.by_path(IHEALABLE_CLASS) else {
            return Err(NotYet::not_read(
                "WillowGameInfo.ResetAI: WillowGame.IHealable is not loaded in the class table (a load is a write)",
                RECORD,
            )
            .into());
        };
        Some(id)
    } else {
        None
    };

    // Strictly write-free, load-free, dispatch-free preflight across ALL entries before any write commits.
    let mut plans: Vec<ResetEntryPlan> = Vec::new();
    let mut batch_den_values: DetMap<ObjRef, (PropId, i32)> = DetMap::new();
    for entry in entries {
        let Some(actor) = entry else {
            continue;
        };
        resident(c.vm, actor)?;
        let Some(ih) = ihealable else {
            return Err(NotYet::not_read(
                "WillowGameInfo.ResetAI: WillowGame.IHealable is not loaded in the class table (a load is a write)",
                RECORD,
            )
            .into());
        };
        if !implements_healable_read_only(c.vm, actor, ih)? {
            continue;
        }
        if !is_a(c.vm, actor, "WillowGame.WillowPawn")? {
            return Err(NotYet::not_read(
                "WillowGameInfo.ResetAI: non-WillowPawn IHealable entry",
                RECORD,
            )
            .into());
        }
        let is_ai = is_a(c.vm, actor, "WillowGame.WillowAIPawn")?;

        // Boss gate (when `bBossesRegenHealthOnReset` is false): skip boss AI completely (neither heal nor OnReset).
        if is_ai && !bosses_regen {
            if let Some(ctrl) = read_obj(c.vm, actor, "Controller", WHAT)?.1 {
                resident(c.vm, ctrl)?;
                if is_a(c.vm, ctrl, "WillowGame.WillowMind")?
                    && let Some(ai_class) = read_obj(c.vm, ctrl, "AIClass", WHAT)?.1
                {
                    resident(c.vm, ai_class)?;
                    if read_bool(c.vm, ai_class, "bBoss", WHAT)?.1 {
                        continue;
                    }
                }
            }
        }

        // AI definition chain: MyWillowMind -> AIComponent -> AIDef.
        let mut ai_def = None;
        if is_ai {
            if let Some(mind) = read_obj(c.vm, actor, "MyWillowMind", WHAT)?.1 {
                resident(c.vm, mind)?;
                if let Some(comp) = read_obj(c.vm, mind, "AIComponent", WHAT)?.1 {
                    resident(c.vm, comp)?;
                    if let Some(def) = read_obj(c.vm, comp, "AIDef", WHAT)?.1 {
                        resident(c.vm, def)?;
                        ai_def = Some(def);
                    }
                }
            }
        }

        let will_heal = match ai_def {
            None => true,
            Some(def) => {
                let (_, heal) = read_bool(c.vm, def, "bHealOnReset", WHAT)?;
                let _ = read_struct(c.vm, actor, "ConsumerHandle", WHAT)?;
                heal
            }
        };

        let (life, shield, status) = if will_heal {
            let life = preflight_replenish_life(c.vm, actor, is_ai, WHAT)?;
            let shield = preflight_replenish_shields(c.vm, actor, true, is_ai, WHAT)?;
            let status = preflight_remove_all_status_effects(c.vm, actor, false, WHAT)?;
            if let Some(den_plan) = status.as_ref().and_then(ClearAllStatusEffectsPlan::den_plan) {
                for &(den, p_val, init_val, count) in den_plan.planned_decrements() {
                    let acc = batch_den_values.entry(den).or_insert((p_val, init_val));
                    for _ in 0..count {
                        acc.1 = acc.1.checked_sub(1).ok_or_else(|| {
                            bad(
                                WHAT,
                                format!("PopulationOpportunityDen.StatValue underflow on {}", path_of(c.vm, den)),
                            )
                        })?;
                    }
                    check_write(c.vm, den, acc.0, &Value::Int(acc.1), WHAT)?;
                }
            }
            (Some(life), shield, status)
        } else {
            (None, None, None)
        };

        if let Some(def) = ai_def {
            preflight_ai_def_on_reset(c.vm, def, WHAT)?;
        }

        plans.push(ResetEntryPlan { life, shield, status });
    }

    // Commit in FullTargetableList order; any escaping NotYet after first write keeps partial-writes mark.
    let entry_marks = marks(c.vm);
    let outcome = (|| -> Result<(), VmError> {
        for plan in plans {
            if let Some(life) = plan.life {
                commit_replenish_life(c.vm, life)?;
            }
            if let Some(shield) = plan.shield {
                commit_pool_refill(c.vm, shield)?;
            }
            if let Some(status) = plan.status {
                commit_clear_all_status_effects(c.vm, status)?;
            }
        }
        Ok(())
    })();
    match outcome {
        Ok(()) => Ok(Value::None),
        Err(e) if marks(c.vm) != entry_marks => Err(ow_world::pools::after_partial_writes(e)),
        Err(e) => Err(e),
    }
}

fn willow_pawn_fully_replenish_life(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPawn.FullyReplenishLife";
    let me = this(c, WHAT)?;
    resident(c.vm, me)?;
    let is_ai = is_a(c.vm, me, "WillowGame.WillowAIPawn")?;
    let plan = preflight_replenish_life(c.vm, me, is_ai, WHAT)?;
    let entry_marks = marks(c.vm);
    match commit_replenish_life(c.vm, plan) {
        Ok(()) => Ok(Value::None),
        Err(e) if marks(c.vm) != entry_marks => Err(ow_world::pools::after_partial_writes(e)),
        Err(e) => Err(e),
    }
}

fn willow_ai_pawn_fully_replenish_life(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowAIPawn.FullyReplenishLife";
    let me = this(c, WHAT)?;
    resident(c.vm, me)?;
    let plan = preflight_replenish_life(c.vm, me, true, WHAT)?;
    let entry_marks = marks(c.vm);
    match commit_replenish_life(c.vm, plan) {
        Ok(()) => Ok(Value::None),
        Err(e) if marks(c.vm) != entry_marks => Err(ow_world::pools::after_partial_writes(e)),
        Err(e) => Err(e),
    }
}

fn willow_pawn_fully_replenish_shields(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPawn.FullyReplenishShields";
    let me = this(c, WHAT)?;
    resident(c.vm, me)?;
    let Some(plan) = preflight_replenish_shields(c.vm, me, false, false, WHAT)? else {
        return Ok(Value::None);
    };
    let entry_marks = marks(c.vm);
    match commit_pool_refill(c.vm, plan) {
        Ok(()) => Ok(Value::None),
        Err(e) if marks(c.vm) != entry_marks => Err(ow_world::pools::after_partial_writes(e)),
        Err(e) => Err(e),
    }
}

fn willow_pawn_remove_all_status_effects(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPawn.RemoveAllStatusEffects";
    let me = this(c, WHAT)?;
    resident(c.vm, me)?;
    let is_ai = is_a(c.vm, me, "WillowGame.WillowAIPawn")?;
    let Some(plan) = preflight_remove_all_status_effects(c.vm, me, is_ai, WHAT)? else {
        return Ok(Value::None);
    };
    let entry_marks = marks(c.vm);
    match commit_clear_all_status_effects(c.vm, plan) {
        Ok(()) => Ok(Value::None),
        Err(e) if marks(c.vm) != entry_marks => Err(ow_world::pools::after_partial_writes(e)),
        Err(e) => Err(e),
    }
}

fn willow_ai_pawn_remove_all_status_effects(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowAIPawn.RemoveAllStatusEffects";
    let me = this(c, WHAT)?;
    resident(c.vm, me)?;
    let Some(plan) = preflight_remove_all_status_effects(c.vm, me, true, WHAT)? else {
        return Ok(Value::None);
    };
    let entry_marks = marks(c.vm);
    match commit_clear_all_status_effects(c.vm, plan) {
        Ok(()) => Ok(Value::None),
        Err(e) if marks(c.vm) != entry_marks => Err(ow_world::pools::after_partial_writes(e)),
        Err(e) => Err(e),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// §4 StatusEffectsComponent.ClearDenStats / RemoveDenStat / WillowAIPawn.RemoveDenStat / TranslateToDenStat
// ---------------------------------------------------------------------------------------------------------------

struct DenFields {
    tracked_stat: u8,
    p_stat_value: PropId,
    stat_value: i32,
    aspects: Vec<ObjRef>,
}

/// Resolves, zero-pads, and `Vm::check_call`-validates `DenStatRemoved(pawn, ...)` on `aspect` (unaudited,
/// write-free, preserving `NotYet`, `StepLimit`, and `ServiceBorrowed`). Returns `Ok(None)` when `aspect` declares
/// no `DenStatRemoved` event, `Err(NotRead)` when class code is unloaded, `Err(NotPorted)` when the event cannot
/// run (e.g. unbound native or hand-declared script without bytecode), or `Err(Script)` when the declared signature
/// rejects `(pawn, ...)`.
fn prepare_den_stat_removed(
    vm: &Vm,
    aspect: ObjRef,
    pawn: ObjRef,
    what: &str,
) -> Result<Option<(FuncId, Vec<Value>)>, VmError> {
    resident(vm, aspect)?;
    match ow_vm::states::find_loaded_event(vm, aspect, "DenStatRemoved")? {
        Some(Some(func_id)) => {
            let kinds: Vec<PropKind> = vm
                .function(func_id)
                .map(|d| d.params.iter().map(|p| p.kind.clone()).collect())
                .unwrap_or_default();
            let mut args = Vec::with_capacity(kinds.len().max(1));
            args.push(Value::Object(Some(pawn)));
            for k in kinds.iter().skip(1) {
                args.push(crate::bleed_natives::safe_zero_value(vm, k, what)?);
            }
            vm.check_call(func_id, args.clone()).map_err(|e| match e {
                VmError::NotYet(_) | VmError::StepLimit | VmError::ServiceBorrowed(_) => e,
                other => bad(
                    what,
                    format!("PopulationAspect.DenStatRemoved call check failed: {other}"),
                ),
            })?;
            Ok(Some((func_id, args)))
        }
        Some(None) => Ok(None),
        None => Err(NotYet::not_read(
            "PopulationOpportunityDen.RemoveStat: the code of DenStatRemoved is not loaded",
            RECORD,
        )
        .into()),
    }
}

/// Validated, preflighted den-stat removal plan (shared with `crate::bleed_natives::clear_all_status_effects`).
pub(crate) struct DenRemovalPlan {
    pawn: ObjRef,
    stats: Vec<u8>,
    primary_den: ObjRef,
    shared_order: Vec<ObjRef>,
    /// Planned decrements per matching den `(den, StatValue PropId, initial StatValue, decrement count)`,
    /// used by `ResetAI` to catch cumulative underflow across multiple pawns sharing a den before any write.
    planned_decrements: Vec<(ObjRef, PropId, i32, u32)>,
}

impl DenRemovalPlan {
    pub(crate) fn planned_decrements(&self) -> &[(ObjRef, PropId, i32, u32)] {
        &self.planned_decrements
    }
}

fn read_den_fields(vm: &Vm, den: ObjRef, what: &str) -> Result<DenFields, VmError> {
    let (_, tracked_stat) = read_byte(vm, den, "TrackedStat", what)?;
    let (p_stat_value, stat_value) = read_int(vm, den, "StatValue", what)?;
    let (_, aspect_single) = read_obj(vm, den, "Aspect", what)?;
    let (_, aspect_list) = read_obj_array(vm, den, "Aspects", what)?;
    let mut aspects = Vec::with_capacity(usize::from(aspect_single.is_some()) + aspect_list.len());
    if let Some(a) = aspect_single {
        resident(vm, a)?;
        aspects.push(a);
    }
    for a in aspect_list.into_iter().flatten() {
        resident(vm, a)?;
        aspects.push(a);
    }
    Ok(DenFields {
        tracked_stat,
        p_stat_value,
        stat_value,
        aspects,
    })
}

/// Strictly write-free, load-free, dispatch-free preflight for removing one or more `EDenStat` values on a
/// resident `WillowAIPawn` (§4.1–§4.2).
pub(crate) fn preflight_remove_den_stats_for_ai_pawn(
    vm: &mut Vm,
    pawn: ObjRef,
    stats: &[u8],
    what: &str,
) -> Result<Option<DenRemovalPlan>, VmError> {
    if stats.is_empty() {
        return Ok(None);
    }
    let Some(mind) = read_obj(vm, pawn, "MyWillowMind", what)?.1 else {
        return Ok(None);
    };
    resident(vm, mind)?;
    let (_, opp_index) = read_int(vm, mind, "PopulationOpportunityIndex", what)?;

    let Some(master) = vm.service::<PopulationMaster>() else {
        return Ok(None);
    };
    let opportunity = master
        .try_borrow()
        .map_err(|_| VmError::ServiceBorrowed("PopulationMaster"))?
        .get_opportunity(opp_index);
    let Some(opp) = opportunity else {
        return Ok(None);
    };
    resident(vm, opp)?;
    if !is_a(vm, opp, "WillowGame.PopulationOpportunityDen")? {
        return Ok(None);
    }
    let primary_den = opp;

    // Validate primary den and every distinct one-hop shared den (never recursing past one hop).
    let (_, shared_raw) = read_obj_array(vm, primary_den, "SharedThreatDens", what)?;
    let primary_fields = read_den_fields(vm, primary_den, what)?;

    let mut shared_order: Vec<ObjRef> = Vec::new();
    let mut den_info: DetMap<ObjRef, DenFields> = DetMap::new();
    den_info.insert(primary_den, primary_fields);

    for candidate in shared_raw.into_iter().flatten() {
        if candidate == primary_den {
            continue;
        }
        resident(vm, candidate)?;
        if !is_a(vm, candidate, "WillowGame.PopulationOpportunityDen")? {
            return Err(bad(
                what,
                format!(
                    "SharedThreatDens entry {} is not a PopulationOpportunityDen",
                    path_of(vm, candidate)
                ),
            ));
        }
        if !den_info.contains_key(&candidate) {
            // §4.2: validate `SharedThreatDens` declaration on every distinct first-hop den without traversing
            // second-hop entries.
            let _ = read_obj_array(vm, candidate, "SharedThreatDens", what)?;
            let fields = read_den_fields(vm, candidate, what)?;
            den_info.insert(candidate, fields);
        }
        shared_order.push(candidate);
    }

    // Preflight all initially matching dens (underflow, StatValue writability, and full padded `Vm::check_call` on
    // every matching den's aspects) BEFORE any write.
    let mut running_values: DetMap<ObjRef, (PropId, i32, i32, u32)> = DetMap::new();
    for &stat in stats {
        if stat == 0 {
            continue;
        }
        for target_den in shared_order.iter().copied().chain(std::iter::once(primary_den)) {
            let fields = &den_info[&target_den];
            if fields.tracked_stat != stat {
                continue;
            }
            let entry = running_values
                .entry(target_den)
                .or_insert((fields.p_stat_value, fields.stat_value, fields.stat_value, 0));
            entry.2 = entry.2.checked_sub(1).ok_or_else(|| {
                bad(
                    what,
                    format!("PopulationOpportunityDen.StatValue underflow on {}", path_of(vm, target_den)),
                )
            })?;
            entry.3 = entry.3.saturating_add(1);
            let aspects = fields.aspects.clone();
            for aspect in aspects {
                let _ = prepare_den_stat_removed(vm, aspect, pawn, what)?;
            }
        }
    }

    let mut planned_decrements = Vec::with_capacity(running_values.len());
    for (&den, &(p_val, init_val, final_val, count)) in &running_values {
        check_write(vm, den, p_val, &Value::Int(final_val), what)?;
        planned_decrements.push((den, p_val, init_val, count));
    }

    Ok(Some(DenRemovalPlan {
        pawn,
        stats: stats.to_vec(),
        primary_den,
        shared_order,
        planned_decrements,
    }))
}

/// Commits a preflighted [`DenRemovalPlan`] in exact live engine order (one-hop shared dens in order, then primary
/// den): re-evaluates live `TrackedStat`, `StatValue`, `Aspect`/`Aspects`, and state-resolved `DenStatRemoved` on
/// each den so a shared-den callback mutating a later den's `TrackedStat` or aspects takes effect cleanly without
/// stale targets.
pub(crate) fn commit_remove_den_stats(vm: &mut Vm, plan: DenRemovalPlan, what: &str) -> Result<(), VmError> {
    for &stat in &plan.stats {
        if stat == 0 {
            continue;
        }
        for target_den in plan.shared_order.iter().copied().chain(std::iter::once(plan.primary_den)) {
            resident(vm, target_den)?;
            let live = read_den_fields(vm, target_den, what)?;
            if live.tracked_stat != stat {
                continue;
            }
            let next = live.stat_value.checked_sub(1).ok_or_else(|| {
                bad(
                    what,
                    format!("PopulationOpportunityDen.StatValue underflow on {}", path_of(vm, target_den)),
                )
            })?;
            let mut prepared_calls: Vec<(ObjRef, FuncId, Vec<Value>)> =
                Vec::with_capacity(live.aspects.len());
            for aspect in live.aspects {
                if let Some((func_id, args)) = prepare_den_stat_removed(vm, aspect, plan.pawn, what)? {
                    prepared_calls.push((aspect, func_id, args));
                }
            }
            vm.space
                .write(target_den, PropAddr::scalar(live.p_stat_value), Value::Int(next))?;
            for (aspect, func_id, args) in prepared_calls {
                vm.call(func_id, Some(aspect), args)?;
            }
        }
    }
    Ok(())
}

/// Shared write-free/load-free/dispatch-free preflight + commit for removing one or more `EDenStat` values on a
/// resident `WillowAIPawn` (§4.1–§4.2).
fn remove_den_stats_for_ai_pawn(vm: &mut Vm, pawn: ObjRef, stats: &[u8], what: &str) -> Result<(), VmError> {
    let Some(plan) = preflight_remove_den_stats_for_ai_pawn(vm, pawn, stats, what)? else {
        return Ok(());
    };
    let entry_marks = marks(vm);
    match commit_remove_den_stats(vm, plan, what) {
        Ok(()) => Ok(()),
        Err(e) if marks(vm) != entry_marks => Err(ow_world::pools::after_partial_writes(e)),
        Err(e) => Err(e),
    }
}

fn clear_den_stats(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "StatusEffectsComponent.ClearDenStats";
    let me = this(c, WHAT)?;
    resident(c.vm, me)?;

    let (_, elem_sid, active) = read_struct_array(c.vm, me, "ActiveStatusEffects", WHAT)?;
    let (_, owner_opt) = read_obj(c.vm, me, "Owner", WHAT)?;

    // Validate ActiveStatusEffects element struct declares scalar PropKind::Object StatusEffectDefinition.
    let elem_layout = c
        .vm
        .space
        .classes
        .struct_layout(elem_sid)
        .ok_or_else(|| bad(WHAT, "ActiveStatusEffects element struct has no layout"))?;
    let def_name = c
        .vm
        .space
        .names
        .find("StatusEffectDefinition")
        .ok_or_else(|| bad(WHAT, "ActiveStatusEffects element declares no StatusEffectDefinition"))?;
    let (def_idx, def_decl) = elem_layout
        .field(def_name)
        .ok_or_else(|| bad(WHAT, "ActiveStatusEffects element declares no StatusEffectDefinition"))?;
    if !matches!(def_decl.kind, PropKind::Object { .. }) || def_decl.array_dim != 1 {
        return Err(bad(
            WHAT,
            "ActiveStatusEffects.StatusEffectDefinition is not declared as a scalar object",
        ));
    }

    if active.is_empty() {
        return Ok(Value::None);
    }

    // Scan every element: verify StatusEffectDefinition residency and StatusEffectType declaration; record present types 1..=6.
    let mut present = [false; 7];
    for elem in &active {
        let Value::Struct(st) = elem else {
            return Err(bad(WHAT, "ActiveStatusEffects element is not a struct"));
        };
        let def_obj = match st.fields.get(def_idx as usize) {
            Some(Value::Object(o)) => *o,
            Some(other) => {
                return Err(bad(
                    WHAT,
                    format!("StatusEffectDefinition holds {}, not an object", other.kind_name()),
                ));
            }
            None => return Err(bad(WHAT, "StatusEffectDefinition missing from ActiveStatusEffects element")),
        };
        let Some(def) = def_obj else {
            continue;
        };
        resident(c.vm, def)?;
        let (_, eff_type) = read_byte(c.vm, def, "StatusEffectType", WHAT)?;
        if (1..=6).contains(&eff_type) {
            present[eff_type as usize] = true;
        }
    }

    // Unique translated EDenStat values ordered by EStatusEffectType 1..=6.
    let mut stats = Vec::new();
    for t in 1u8..=6u8 {
        if present[t as usize] {
            stats.push(translate_status_to_den_stat(t));
        }
    }
    if stats.is_empty() {
        return Ok(Value::None);
    }

    let Some(owner) = owner_opt else {
        return Ok(Value::None);
    };
    resident(c.vm, owner)?;
    if !is_a(c.vm, owner, "WillowGame.WillowAIPawn")? {
        return Ok(Value::None);
    }

    remove_den_stats_for_ai_pawn(c.vm, owner, &stats, WHAT)?;
    Ok(Value::None)
}

fn status_comp_remove_den_stat(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "StatusEffectsComponent.RemoveDenStat";
    let me = this(c, WHAT)?;
    resident(c.vm, me)?;
    let (_, owner_opt) = read_obj(c.vm, me, "Owner", WHAT)?;
    let eff_type = req_byte_arg(c, 0, WHAT)?;

    let stat = translate_status_to_den_stat(eff_type);
    if stat == 0 {
        return Ok(Value::None);
    }
    let Some(owner) = owner_opt else {
        return Ok(Value::None);
    };
    resident(c.vm, owner)?;
    if !is_a(c.vm, owner, "WillowGame.WillowAIPawn")? {
        return Ok(Value::None);
    }
    remove_den_stats_for_ai_pawn(c.vm, owner, &[stat], WHAT)?;
    Ok(Value::None)
}

fn ai_pawn_remove_den_stat(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowAIPawn.RemoveDenStat";
    let me = this(c, WHAT)?;
    resident(c.vm, me)?;
    let stat = req_byte_arg(c, 0, WHAT)?;
    if stat == 0 {
        return Ok(Value::None);
    }
    remove_den_stats_for_ai_pawn(c.vm, me, &[stat], WHAT)?;
    Ok(Value::None)
}

fn translate_to_den_stat(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowAIPawn.TranslateToDenStat";
    if let Some(me) = c.this {
        resident(c.vm, me)?;
    }
    let eff_type = req_byte_arg(c, 0, WHAT)?;
    Ok(Value::Byte(translate_status_to_den_stat(eff_type)))
}

#[cfg(test)]
#[path = "reset_ai_tests.rs"]
mod tests;
