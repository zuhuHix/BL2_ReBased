//! Owner: lane W6-COMBAT / IMPL-KILL-XP-AND-LEVEL-UP-OFF (decision 2026-12-04-NNN). The kill-experience glue and
//! clean-room Phase 4 Off kill XP & level-up natives. AI-assisted (Claude Code; Off extensions by Antigravity /
//! Gemini 4 Neon).
//!
//! **Clean room.** Off rules are implemented from `docs/verification/NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md` sections 2,
//! 5.1, and 7 (hub ruling `2026-12-04-26`, extending `2026-12-04-05`), plus `NATIVE_COMBAT_GROUNDWORK.md` sections 5.1
//! and 5.2 and `COMBAT_KILL_XP.md`. **Every Off rule is UNVERIFIED in the running game.** `ParityMode::Reference` keeps
//! the existing `ow-balance` path untouched.
//!
//! **Presentation stand-in (`2026-12-04-26`, Off only):** Leviathan XP/skill-point telemetry
//! (`RecordPointsEarnedEventForPlayer` and inline XP events), HUD/LCD XP updates (`UpdateLcdExp`,
//! `BroadcastLocalizedMessage`, `ClientOnExpLevelChange`, and post-level-up HUD notification), and
//! `SetNeedsUpdateOnlineGameSettings` refuse with typed `NotRead` (writing nothing) unless the harness explicitly calls
//! [`enable_headless_xp_presentation_no_op`]; when enabled, each logs a labelled UNVERIFIED harness-input line. All XP
//! arithmetic, truncation toward zero to `i32`, `ExpPool.CurrentValue`, `ExpLevel`, `ExpPointsNextLevelAt`,
//! `GeneralSkillPoints`, `SpecialistSkillPoints`, `SetSecondWindReason(2)`, `SetGameStage`, and
//! `OnLevelUp`/`OnLevelUpNaturally` behaviors stay strict.

use ow_attr::api::EvalCx;
use ow_balance::types::{BalanceError, ExpLevel, PlayerCount, Playthrough};
use ow_balance::xp::{KillCredit, KillEvent, kill_xp, kill_xp_award};
use ow_core::fmt::fmt_f;
use ow_core::{NotYet, ParityMode};
use ow_object::ids::{ClassId, ObjRef, PropAddr};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;

use crate::combat_music::{bad, is_a};
use crate::hit::access::{array, error, field, get, integer, object, object_of, set};
use crate::hit::{
    arg_number, arg_object, arg_truth, bind_fn, call_method, describe, globals, is_player_controller, level_of,
    not_implemented, note, with_state,
};
use crate::links34_tail::{finite, resident};

/// The legacy Reference records of the kill experience.
pub const RECORD: &str = "NATIVE_COMBAT_GROUNDWORK.md sections 5.1 and 5.2; COMBAT_KILL_XP.md";

/// The clean-room Off specification record.
pub const RECORD_OFF: &str = "docs/verification/NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md (sections 2, 5.1, 7; decision 2026-12-04-26)";

/// Base maximum player experience level before DLC cap expansions (section 2.4 step 3; section 7 item 2).
pub const BASE_MAX_EXP_LEVEL: i32 = 50;

/// Experience type enum values (`EExperienceType`, section 2.4 step 1).
pub const EXPERIENCE_GENERIC: u8 = 0;
pub const EXPERIENCE_COMBAT: u8 = 1;
pub const EXPERIENCE_MISSION: u8 = 2;

/// Typed `NotRead` reason when Off reaches an XP/level-up presentation or telemetry call without the explicit
/// headless stand-in enabled (`enable_headless_xp_presentation_no_op`).
pub const XP_PRESENTATION: &str =
    "XP/level-up presentation or Leviathan telemetry hook (enable headless presentation stand-in per 2026-12-04-26)";

/// Harness log lines emitted when [`enable_headless_xp_presentation_no_op`] is enabled in Off (UNVERIFIED).
pub const HEADLESS_ENABLE_LINE: &str =
    "harness input: headless XP/level-up presentation stand-in enabled (2026-12-04-26; UNVERIFIED)";
pub const HEADLESS_LEVIATHAN_XP_LINE: &str =
    "harness input: WillowLeviathanService XP telemetry no-op (2026-12-04-26; UNVERIFIED)";
pub const HEADLESS_LCD_EXP_LINE: &str =
    "harness input: WillowPlayerController.UpdateLcdExp no-op (2026-12-04-26; UNVERIFIED)";
pub const HEADLESS_BROADCAST_MSG_LINE: &str =
    "harness input: PlayerController.BroadcastLocalizedMessage no-op (2026-12-04-26; UNVERIFIED)";
pub const HEADLESS_CLIENT_LEVEL_LINE: &str =
    "harness input: WillowPlayerController.ClientOnExpLevelChange no-op (2026-12-04-26; UNVERIFIED)";
pub const HEADLESS_ONLINE_SETTINGS_LINE: &str =
    "harness input: WillowPlayerController.SetNeedsUpdateOnlineGameSettings no-op (2026-12-04-26; UNVERIFIED)";
pub const HEADLESS_LEVEL_REPLICATION_LINE: &str =
    "harness input: ExperienceResourcePool level-up HUD notification no-op (2026-12-04-26; UNVERIFIED)";

/// Native function paths.
pub const CALC_KILL_XP: &str = "WillowGame.WillowExperiencePipeline.CalculateExperiencePointsForKill";
pub const AWARD_PARTY_XP: &str = "WillowGame.WillowExperiencePipeline.AwardCombatExperienceToParty";
pub const EXP_EARN: &str = "WillowGame.WillowPlayerController.ExpEarn";
pub const GET_EXP_FOR_LEVEL: &str = "WillowGame.WillowPlayerController.GetExpPointsRequiredForLevel";
pub const GET_MAX_EXP_LEVEL: &str = "WillowGame.WillowPlayerController.GetMaxExpLevel";
pub const GET_EXP_POINTS: &str = "WillowGame.WillowPlayerController.GetExpPoints";
pub const APPLY_EXP_TO_LEVEL: &str = "WillowGame.ExperienceResourcePool.ApplyExpPointsToExpLevel";
pub const RECORD_POINTS_EARNED: &str = "WillowGame.WillowLeviathanService.RecordPointsEarnedEventForPlayer";
pub const UPDATE_LCD_EXP: &str = "WillowGame.WillowPlayerController.UpdateLcdExp";
pub const BROADCAST_LOCALIZED_ENGINE: &str = "Engine.PlayerController.BroadcastLocalizedMessage";
pub const BROADCAST_LOCALIZED_WILLOW: &str = "WillowGame.WillowPlayerController.BroadcastLocalizedMessage";
pub const CLIENT_ON_LEVEL_CHANGE: &str = "WillowGame.WillowPlayerController.ClientOnExpLevelChange";
pub const SET_NEEDS_UPDATE_SETTINGS: &str = "WillowGame.WillowPlayerController.SetNeedsUpdateOnlineGameSettings";

const WHAT_CALC: &str = "WillowExperiencePipeline.CalculateExperiencePointsForKill";
const WHAT_AWARD: &str = "WillowExperiencePipeline.AwardCombatExperienceToParty";
const WHAT_EARN: &str = "WillowPlayerController.ExpEarn";
const WHAT_REQ: &str = "WillowPlayerController.GetExpPointsRequiredForLevel";
const WHAT_MAX: &str = "WillowPlayerController.GetMaxExpLevel";
const WHAT_PTS: &str = "WillowPlayerController.GetExpPoints";
const WHAT_APPLY: &str = "ExperienceResourcePool.ApplyExpPointsToExpLevel";

/// Explicit Off-only opt-in service for headless XP/level-up presentation and telemetry no-ops (hub ruling
/// `2026-12-04-26`, extending `2026-12-04-05`). Never installed in `ParityMode::Reference`.
#[derive(Debug, Default)]
struct HeadlessXpPresentationNoOp;

/// Enables the logged headless XP/level-up presentation stand-in on `vm` (`ParityMode::Off` only; refused in
/// `ParityMode::Reference`). Idempotent when already enabled.
pub fn enable_headless_xp_presentation_no_op(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: "HeadlessXpPresentationNoOp".into(),
            reason: "headless XP presentation stand-in is Off-only",
        });
    }
    if vm.service::<HeadlessXpPresentationNoOp>().is_none() {
        vm.add_service(HeadlessXpPresentationNoOp)?;
        vm.log.push(HEADLESS_ENABLE_LINE.into());
    }
    Ok(())
}

fn headless_xp_presentation_enabled(vm: &Vm) -> bool {
    vm.parity == ParityMode::Off && vm.service::<HeadlessXpPresentationNoOp>().is_some()
}

fn require_headless_presentation(vm: &Vm) -> Result<(), VmError> {
    if headless_xp_presentation_enabled(vm) {
        Ok(())
    } else {
        Err(NotYet::not_read(XP_PRESENTATION, RECORD_OFF).into())
    }
}

/// One player's credit of a kill: the controller, its level at that moment, and the integer its `ExpEarn` got.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Credit {
    pub controller: ObjRef,
    pub player_level: i32,
    pub amount: i32,
}

/// What the two natives did for one kill: the award for the party (before the split), the victim's level, and the
/// credits.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct Kill {
    pub killed: Option<ObjRef>,
    pub killed_level: i32,
    pub award: f32,
    pub credits: Vec<Credit>,
}

/// A balance-rule error as a VM error (its `NotYet` stays one).
pub fn balance_error(e: BalanceError) -> VmError {
    match e {
        BalanceError::NotYet(n) => VmError::NotYet(n),
        BalanceError::Attr(a) => VmError::Attr(a),
        other => error(format!("combat xp: {other}")),
    }
}

/// The pawn's `ExperiencePointMultiplier`, the attribute the base kill experience scales (NATIVE_COMBAT_GROUNDWORK.md
/// section 5.1; C++ `applyExperienceMultiplier`): the stock spawn writes the AI class's starting values into the
/// pawn's attributes (`PopulationFactoryBalancedAIPawn.ApplyAttributeStartingValues`, unread), and the class lists
/// `Attribute_ExperienceMultiplier` with an `XPMultiplier_*` definition. That entry is evaluated with the pawn as the
/// context source and written to the pawn's property and its base value. UNVERIFIED reading of the native; the live
/// pawns read 0.5, 0.75, 1.25, ... (COMBAT_GOLDEN_TRACE.md, "Open-rule checks"). A pawn or class without these fields
/// is left as it is.
pub fn apply_experience_multiplier(vm: &mut Vm, pawn: ObjRef, mind: ObjRef) -> Result<(), VmError> {
    let _ = mind; // the C++ context names the mind too; the resolvers reach it from the pawn
    if get(vm, pawn, "ExperiencePointMultiplier")?.is_none() {
        return Ok(());
    }
    let Some(class) = object(vm, pawn, "AIClass")? else {
        return Ok(());
    };
    let Some(starting) = get(vm, class, "AttributeStartingValues")? else {
        return Ok(());
    };
    for entry in starting.elements().unwrap_or(&[]) {
        let attribute = field(vm, entry, "Attribute").as_ref().and_then(object_of);
        if !crate::hit::access::path_of(vm, attribute).ends_with("Attribute_ExperienceMultiplier") {
            continue;
        }
        let Some(base) = field(vm, entry, "BaseValue") else {
            return Err(error(
                "combat xp: an AttributeStartingValues entry has no BaseValue",
            ));
        };
        let value = crate::hit::evaluate_for(vm, &base, Some(pawn))?;
        set(vm, pawn, "ExperiencePointMultiplier", Value::Float(value))?;
        set(
            vm,
            pawn,
            "ExperiencePointMultiplierBaseValue",
            Value::Float(value),
        )?;
        return Ok(());
    }
    Ok(())
}

/// The world's playthrough (its balance state; the first without one).
fn playthrough(vm: &Vm) -> Result<Playthrough, VmError> {
    match vm.service::<ow_world::world::BalanceState>() {
        Some(b) => Ok(b
            .try_borrow()
            .map_err(|_| VmError::ServiceBorrowed("BalanceState"))?
            .snapshot
            .playthrough),
        None => Ok(Playthrough::NORMAL),
    }
}

/// The `PlayerCount` that makes `kill_xp` read the weight row the game's count `n` selects (Reference path).
fn player_count(vm: &mut Vm, g: ObjRef, n: i64) -> Result<PlayerCount, VmError> {
    let rows = array(vm, g, "ExpAwardWeights")?.len();
    let inside = n >= 1 && usize::try_from(n).is_ok_and(|n| n <= rows);
    if inside && let Ok(c) = PlayerCount::new(i32::try_from(n).unwrap_or(0)) {
        return Ok(c);
    }
    // Outside the table: a count past the table's rows reads the same (bonus 0, weight 1).
    let past = usize::from(PlayerCount::MAX);
    if rows < past {
        return PlayerCount::new(i32::from(PlayerCount::MAX)).map_err(balance_error);
    }
    Err(NotYet::not_ported(
        format!("the kill credit for EffectiveNumPlayers {n} with a weight table of {rows} rows (PlayerCount holds 1 to 4)"),
        RECORD,
    )
    .into())
}

// ---------------------------------------------------------------------------------------------------------------
// Off strict read-only / load-free scalar & struct helpers
// ---------------------------------------------------------------------------------------------------------------

fn trunc_to_i32(what: &str, label: &str, value: f32) -> Result<i32, VmError> {
    let v = finite(what, label, value)?;
    let t = v.trunc();
    if t < (i32::MIN as f32) || t >= 2_147_483_648.0f32 {
        return Err(bad(what, format!("{label} ({v}) overflows 32-bit signed int")));
    }
    Ok(t as i32)
}

fn scalar_float(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<f32, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| bad(what, format!("declares no {name}")))?;
    match vm.space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && matches!(d.kind, PropKind::Float | PropKind::FloatAttribute) => {}
        other => return Err(bad(what, format!("{name} is declared as {other:?}, not a scalar float"))),
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Float(f) => finite(what, name, *f),
        other => Err(bad(what, format!("{name} holds {}, not a float", other.kind_name()))),
    }
}

fn scalar_float_opt(vm: &Vm, o: ObjRef, name: &str, default: f32, what: &str) -> Result<f32, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let Some(p) = vm.space.prop(class, name) else {
        return Ok(default);
    };
    match vm.space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && matches!(d.kind, PropKind::Float | PropKind::FloatAttribute) => {}
        other => return Err(bad(what, format!("{name} is declared as {other:?}, not a scalar float"))),
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Float(f) => finite(what, name, *f),
        other => Err(bad(what, format!("{name} holds {}, not a float", other.kind_name()))),
    }
}

fn scalar_int(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<i32, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| bad(what, format!("declares no {name}")))?;
    match vm.space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && matches!(d.kind, PropKind::Int | PropKind::IntAttribute) => {}
        other => return Err(bad(what, format!("{name} is declared as {other:?}, not a scalar int"))),
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Int(i) => Ok(*i),
        other => Err(bad(what, format!("{name} holds {}, not an int", other.kind_name()))),
    }
}

fn scalar_int_opt(vm: &Vm, o: ObjRef, name: &str, default: i32, what: &str) -> Result<i32, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let Some(p) = vm.space.prop(class, name) else {
        return Ok(default);
    };
    match vm.space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && matches!(d.kind, PropKind::Int | PropKind::IntAttribute) => {}
        other => return Err(bad(what, format!("{name} is declared as {other:?}, not a scalar int"))),
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Int(i) => Ok(*i),
        other => Err(bad(what, format!("{name} holds {}, not an int", other.kind_name()))),
    }
}

fn scalar_bool_opt(vm: &Vm, o: ObjRef, name: &str, default: bool, what: &str) -> Result<bool, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let Some(p) = vm.space.prop(class, name) else {
        return Ok(default);
    };
    match vm.space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && matches!(d.kind, PropKind::Bool) => {}
        other => return Err(bad(what, format!("{name} is declared as {other:?}, not a scalar bool"))),
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Bool(b) => Ok(*b),
        other => Err(bad(what, format!("{name} holds {}, not a bool", other.kind_name()))),
    }
}

fn scalar_object_opt(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<ObjRef>, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let Some(p) = vm.space.prop(class, name) else {
        return Ok(None);
    };
    match vm.space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && matches!(d.kind, PropKind::Object { .. }) => {}
        other => return Err(bad(what, format!("{name} is declared as {other:?}, not a scalar object"))),
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Object(r) => Ok(*r),
        other => Err(bad(what, format!("{name} holds {}, not an object", other.kind_name()))),
    }
}

fn scalar_struct(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Value, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| bad(what, format!("declares no {name}")))?;
    match vm.space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && matches!(d.kind, PropKind::Struct(_)) => {}
        other => return Err(bad(what, format!("{name} is declared as {other:?}, not a scalar struct"))),
    }
    Ok(vm.space.read(o, PropAddr::scalar(p))?.clone())
}

fn struct_array_opt(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<Vec<Value>>, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let Some(p) = vm.space.prop(class, name) else {
        return Ok(None);
    };
    match vm.space.classes.decl(p) {
        Some(d)
            if d.array_dim == 1
                && matches!(&d.kind, PropKind::Array(inner) if matches!(**inner, PropKind::Struct(_))) => {}
        other => return Err(bad(what, format!("{name} is declared as {other:?}, not an array of structs"))),
    }
    let v = vm.space.read(o, PropAddr::scalar(p))?;
    Ok(Some(v.elements().unwrap_or(&[]).to_vec()))
}

fn object_array_opt(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<Vec<Option<ObjRef>>>, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let Some(p) = vm.space.prop(class, name) else {
        return Ok(None);
    };
    match vm.space.classes.decl(p) {
        Some(d)
            if d.array_dim == 1
                && matches!(&d.kind, PropKind::Array(inner) if matches!(**inner, PropKind::Object { .. })) => {}
        other => return Err(bad(what, format!("{name} is declared as {other:?}, not an array of objects"))),
    }
    let v = vm.space.read(o, PropAddr::scalar(p))?;
    let mut out = Vec::new();
    for item in v.elements().unwrap_or(&[]) {
        match item {
            Value::Object(r) => out.push(*r),
            other => return Err(bad(what, format!("{name} element holds {}, not an object", other.kind_name()))),
        }
    }
    Ok(Some(out))
}

fn struct_scalar_float(vm: &Vm, v: &Value, name: &str, what: &str) -> Result<f32, VmError> {
    let s = v.as_struct().ok_or_else(|| bad(what, format!("expected struct for {name}")))?;
    let layout = vm.space.classes.struct_layout(s.ty).ok_or_else(|| bad(what, "struct has no layout"))?;
    let id = vm.space.names.find(name).ok_or_else(|| bad(what, format!("struct declares no {name}")))?;
    let (idx, d) = layout.field(id).ok_or_else(|| bad(what, format!("struct declares no {name}")))?;
    if d.array_dim != 1 || !matches!(d.kind, PropKind::Float | PropKind::FloatAttribute) {
        return Err(bad(what, format!("{name} is declared as {:?}[{}], not a scalar float", d.kind, d.array_dim)));
    }
    match s.fields.get(idx as usize) {
        Some(Value::Float(f)) => finite(what, name, *f),
        other => Err(bad(what, format!("{name} holds {other:?}, not a float"))),
    }
}

fn struct_scalar_int(vm: &Vm, v: &Value, name: &str, what: &str) -> Result<i32, VmError> {
    let s = v.as_struct().ok_or_else(|| bad(what, format!("expected struct for {name}")))?;
    let layout = vm.space.classes.struct_layout(s.ty).ok_or_else(|| bad(what, "struct has no layout"))?;
    let id = vm.space.names.find(name).ok_or_else(|| bad(what, format!("struct declares no {name}")))?;
    let (idx, d) = layout.field(id).ok_or_else(|| bad(what, format!("struct declares no {name}")))?;
    if d.array_dim != 1 || !matches!(d.kind, PropKind::Int | PropKind::IntAttribute) {
        return Err(bad(what, format!("{name} is declared as {:?}[{}], not a scalar int", d.kind, d.array_dim)));
    }
    match s.fields.get(idx as usize) {
        Some(Value::Int(i)) => Ok(*i),
        other => Err(bad(what, format!("{name} holds {other:?}, not an int"))),
    }
}

fn struct_scalar_object_opt(vm: &Vm, v: &Value, name: &str, what: &str) -> Result<Option<ObjRef>, VmError> {
    let s = v.as_struct().ok_or_else(|| bad(what, format!("expected struct for {name}")))?;
    let layout = vm.space.classes.struct_layout(s.ty).ok_or_else(|| bad(what, "struct has no layout"))?;
    let Some(id) = vm.space.names.find(name) else {
        return Ok(None);
    };
    let Some((idx, d)) = layout.field(id) else {
        return Ok(None);
    };
    if d.array_dim != 1 || !matches!(d.kind, PropKind::Object { .. }) {
        return Err(bad(what, format!("{name} is declared as {:?}[{}], not a scalar object", d.kind, d.array_dim)));
    }
    match s.fields.get(idx as usize) {
        Some(Value::Object(r)) => Ok(*r),
        other => Err(bad(what, format!("{name} holds {other:?}, not an object"))),
    }
}

fn struct_scalar_class_opt(vm: &Vm, v: &Value, name: &str, what: &str) -> Result<Option<ClassId>, VmError> {
    let s = v.as_struct().ok_or_else(|| bad(what, format!("expected struct for {name}")))?;
    let layout = vm.space.classes.struct_layout(s.ty).ok_or_else(|| bad(what, "struct has no layout"))?;
    let Some(id) = vm.space.names.find(name) else {
        return Ok(None);
    };
    let Some((idx, d)) = layout.field(id) else {
        return Ok(None);
    };
    if d.array_dim != 1 || !matches!(d.kind, PropKind::Class { .. }) {
        return Err(bad(what, format!("{name} is declared as {:?}[{}], not a scalar class", d.kind, d.array_dim)));
    }
    match s.fields.get(idx as usize) {
        Some(Value::Class(c)) => Ok(*c),
        Some(Value::Object(None)) | Some(Value::None) => Ok(None),
        other => Err(bad(what, format!("{name} holds {other:?}, not a class"))),
    }
}

/// Fetches `(willow_globals, globals_definition)` without loading anything (refuses cold objects as `NotRead`).
fn resident_globals_off(vm: &Vm, what: &str) -> Result<(Option<ObjRef>, Option<ObjRef>), VmError> {
    let wg = match vm.service::<ow_world::query::WorldQuery>() {
        Some(q) => q.try_borrow().map_err(|_| VmError::ServiceBorrowed("WorldQuery"))?.globals(),
        None => None,
    };
    let g_from_wg = if let Some(wg) = wg {
        resident(vm, wg)?;
        scalar_object_opt(vm, wg, "TheGlobalsDefinition", what)?
    } else {
        None
    };
    let g = match g_from_wg {
        Some(g) => Some(g),
        None => match vm.service::<crate::hit::CombatState>() {
            Some(s) => s.try_borrow().map_err(|_| VmError::ServiceBorrowed("CombatState"))?.globals,
            None => None,
        },
    };
    if let Some(g) = g {
        resident(vm, g)?;
    }
    Ok((wg, g))
}

fn world_info_off(vm: &Vm) -> Result<Option<ObjRef>, VmError> {
    if let Some(a) = vm.service::<ow_world::actors::Actors>()
        && let Some(info) = a.try_borrow().map_err(|_| VmError::ServiceBorrowed("Actors"))?.world_info()
    {
        return Ok(Some(info));
    }
    if let Some(s) = vm.service::<crate::hit::CombatState>() {
        return Ok(s.try_borrow().map_err(|_| VmError::ServiceBorrowed("CombatState"))?.world);
    }
    Ok(None)
}

/// Evaluates an `AttributeInitializationData` struct value against `source` (override `None`), validating finiteness.
fn eval_init_struct_off(vm: &mut Vm, init_val: &Value, source: Option<ObjRef>, what: &str) -> Result<f32, VmError> {
    let data = ow_attr::eval::init_data(&vm.space, init_val)?;
    if let Some(a) = data.base_value_attribute {
        resident(vm, a)?;
    }
    if let Some(d) = data.initialization_definition {
        resident(vm, d)?;
    }
    let sys = vm.attrs.clone();
    let v = sys.evaluate_init(&data, source, None, &mut EvalCx::new(vm))?;
    finite(what, "AttributeInitializationData result", v)
}

/// Whether `pawn` is a vehicle or is driving one (`Pawn.GetVehicle() != None`).
fn pawn_vehicle_off(vm: &Vm, pawn: ObjRef, what: &str) -> Result<Option<ObjRef>, VmError> {
    resident(vm, pawn)?;
    if is_a(vm, pawn, "Engine.Vehicle")? {
        return Ok(Some(pawn));
    }
    if let Some(v) = scalar_object_opt(vm, pawn, "DrivenVehicle", what)? {
        resident(vm, v)?;
        return Ok(Some(v));
    }
    Ok(None)
}

/// Whether a `WillowGame.WillowVehicle` has any seat whose `SeatPawn` is non-None with a non-None `Controller`
/// (`NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md` section 2.2 step 3).
fn willow_vehicle_is_occupied_off(vm: &Vm, vehicle: ObjRef, what: &str) -> Result<bool, VmError> {
    resident(vm, vehicle)?;
    let Some(seats) = struct_array_opt(vm, vehicle, "Seats", what)? else {
        return Err(bad(what, "WillowVehicle declares no Seats array"));
    };
    for seat in &seats {
        let Some(seat_pawn) = struct_scalar_object_opt(vm, seat, "SeatPawn", what)? else {
            continue;
        };
        resident(vm, seat_pawn)?;
        if scalar_object_opt(vm, seat_pawn, "Controller", what)?.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

// ---------------------------------------------------------------------------------------------------------------
// Section 2.2: WillowExperiencePipeline.CalculateExperiencePointsForKill (Off)
// ---------------------------------------------------------------------------------------------------------------

/// `WillowExperiencePipeline.CalculateExperiencePointsForKill` in `ParityMode::Off`
/// (`NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md` section 2.2, UNVERIFIED in game).
pub fn calculate_experience_points_for_kill_off(
    vm: &mut Vm,
    killer_wpc: Option<ObjRef>,
    killed_pawn: Option<ObjRef>,
    critical_hit: bool,
    damage_source: Option<ClassId>,
    damage_type_def: Option<ObjRef>,
) -> Result<f32, VmError> {
    if let Some(k) = killer_wpc {
        resident(vm, k)?;
    }
    if let Some(v) = killed_pawn {
        resident(vm, v)?;
    }
    if let Some(dt) = damage_type_def {
        resident(vm, dt)?;
    }
    let (_, globals_def) = resident_globals_off(vm, WHAT_CALC)?;

    // Step 2: base_xp from GlobalsDefinition.BaseEnemyExperienceFormula against KilledPawn.
    let base_xp = if let Some(g) = globals_def {
        let formula = scalar_struct(vm, g, "BaseEnemyExperienceFormula", WHAT_CALC)?;
        eval_init_struct_off(vm, &formula, killed_pawn, WHAT_CALC)?
    } else {
        0.0
    };

    // Step 3: vehicle adjustment.
    let mut step_b_xp = base_xp;
    if let (Some(killer), Some(killed), Some(g)) = (killer_wpc, killed_pawn, globals_def) {
        let killer_in_vehicle = match scalar_object_opt(vm, killer, "Pawn", WHAT_CALC)? {
            Some(kp) => pawn_vehicle_off(vm, kp, WHAT_CALC)?.is_some(),
            None => false,
        };
        let killed_is_vehicle = pawn_vehicle_off(vm, killed, WHAT_CALC)?.is_some();
        if killed_is_vehicle {
            if is_a(vm, killed, "WillowGame.WillowVehicle")?
                && !willow_vehicle_is_occupied_off(vm, killed, WHAT_CALC)?
            {
                // Unoccupied WillowVehicle: return 0.0 immediately, skipping step 4.
                return Ok(0.0);
            }
        } else if killer_in_vehicle {
            let mod_init = scalar_struct(vm, g, "VehicleVSCharacterExpModifier", WHAT_CALC)?;
            let mult = eval_init_struct_off(vm, &mod_init, Some(killed), WHAT_CALC)?;
            step_b_xp = finite(WHAT_CALC, "VehicleVSCharacterExpModifier * base_xp", mult * base_xp)?;
        }
    }

    // Step 4: critical-hit and independent DamageTypeExpModifiers scans.
    let crit_mult = if critical_hit && let Some(killer) = killer_wpc {
        scalar_float(vm, killer, "ExpScaleForCriticalHitKills", WHAT_CALC)?
    } else {
        1.0
    };
    let mut source_mult = 1.0f32;
    let mut type_mult = 1.0f32;
    if let Some(g) = globals_def
        && (damage_source.is_some() || damage_type_def.is_some())
        && let Some(rows) = struct_array_opt(vm, g, "DamageTypeExpModifiers", WHAT_CALC)?
    {
        if let Some(src_cls) = damage_source {
            for row in &rows {
                if let Some(entry_cls) = struct_scalar_class_opt(vm, row, "DamageSource", WHAT_CALC)?
                    && vm.space.classes.is_child_of(src_cls, entry_cls)
                {
                    source_mult = struct_scalar_float(vm, row, "Multiplier", WHAT_CALC)?;
                    break;
                }
            }
        }
        if let Some(dt_obj) = damage_type_def {
            for row in &rows {
                if struct_scalar_object_opt(vm, row, "TypeDefinition", WHAT_CALC)? == Some(dt_obj) {
                    type_mult = struct_scalar_float(vm, row, "Multiplier", WHAT_CALC)?;
                    break;
                }
            }
        }
    }

    // Step 5: wide-precision product narrowed to f32.
    let result = (f64::from(crit_mult) * f64::from(step_b_xp) * f64::from(source_mult) * f64::from(type_mult)) as f32;
    finite(WHAT_CALC, "CalculateExperiencePointsForKill result", result)
}

// ---------------------------------------------------------------------------------------------------------------
// Section 2.3: WillowExperiencePipeline.AwardCombatExperienceToParty (Off)
// ---------------------------------------------------------------------------------------------------------------

/// Reads `IBalancedActor.GetGameStage()` on `actor` if it implements `IBalancedActor` (or exposes `GetGameStage` /
/// `GameStage` on a synthetic class with no package interface table). Returns `Ok(None)` when `actor` does not
/// implement `IBalancedActor`.
fn balanced_game_stage_off(vm: &mut Vm, actor: ObjRef, what: &str) -> Result<Option<i32>, VmError> {
    resident(vm, actor)?;
    let class = vm.space.heap.get(actor)?.class;
    let state = vm.space.heap.get(actor)?.state;
    if let Some(iface) = vm.space.classes.by_path("Engine.IBalancedActor") {
        match vm.implements_read_only(class, iface)? {
            Some(true) => {}
            Some(false) => return Ok(None),
            None => {
                return Err(NotYet::not_read(
                    format!("{what}: Engine.IBalancedActor interface table is not resolved (resolving it is a load)"),
                    RECORD_OFF,
                )
                .into());
            }
        }
    }
    if let Some(f) = vm.find_method(class, "GetGameStage", state)? {
        let out = vm.call(f, Some(actor), Vec::new())?;
        return match out.ret {
            Value::Int(i) => Ok(Some(i)),
            Value::Byte(b) => Ok(Some(i32::from(b))),
            other => Err(bad(what, format!("GetGameStage returned {}, not an int", other.kind_name()))),
        };
    }
    if vm.space.prop(class, "GameStage").is_some() {
        return Ok(Some(scalar_int(vm, actor, "GameStage", what)?));
    }
    if is_a(vm, actor, "WillowGame.WillowPlayerController")?
        && let Some(pri) = scalar_object_opt(vm, actor, "PlayerReplicationInfo", what)?
    {
        resident(vm, pri)?;
        if is_a(vm, pri, "WillowGame.WillowPlayerReplicationInfo")? {
            return Ok(Some(scalar_int(vm, pri, "ExpLevel", what)?));
        }
    }
    if is_a(vm, actor, "WillowGame.WillowAIPawn")? && vm.space.prop(class, "ExpLevel").is_some() {
        return Ok(Some(scalar_int(vm, actor, "ExpLevel", what)?));
    }
    Ok(None)
}

/// Reads the current playthrough index from `WillowGameReplicationInfo.CurrentPlaythrough` (defaulting to `BalanceState`
/// or `0`).
fn current_playthrough_off(vm: &Vm, gri: ObjRef, what: &str) -> Result<i32, VmError> {
    if is_a(vm, gri, "WillowGame.WillowGameReplicationInfo")? {
        let class = vm.space.heap.get(gri)?.class;
        if let Some(p) = vm.space.prop(class, "CurrentPlaythrough") {
            match vm.space.classes.decl(p) {
                Some(d) if d.array_dim == 1 && matches!(d.kind, PropKind::Int | PropKind::Byte { .. }) => {}
                other => return Err(bad(what, format!("CurrentPlaythrough is declared as {other:?}, not a scalar int/byte"))),
            }
            return match vm.space.read(gri, PropAddr::scalar(p))? {
                Value::Int(i) => Ok(*i),
                Value::Byte(b) => Ok(i32::from(*b)),
                other => Err(bad(what, format!("CurrentPlaythrough holds {}, not an int/byte", other.kind_name()))),
            };
        }
    }
    Ok(i32::from(playthrough(vm)?.index()))
}

/// Reads the `BalanceModifierDefinition` combat XP multiplier (`NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md` section 2.3 step 3):
/// - `pt > 1` (UVHM): scans `BalanceModifiers` backward from last to 0 for first `MinEffectiveLevel <= player_level`,
///   returning `XPGainedFromCombatMultiplier` (or `1.0`).
/// - `pt == 0 || pt == 1`: if `player_level >= 50`, reads `PlayThroughBasedBalanceModifiers[2]`'s
///   `ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs[pt]` (or `1.0`); else `1.0`.
fn combat_playthrough_multiplier_off(
    vm: &Vm,
    willow_globals: Option<ObjRef>,
    pt: i32,
    player_level: i32,
    what: &str,
) -> Result<f32, VmError> {
    if pt <= 1 && player_level < BASE_MAX_EXP_LEVEL {
        return Ok(1.0);
    }
    let Some(wg) = willow_globals else {
        return Ok(1.0);
    };
    let Some(mods) = object_array_opt(vm, wg, "PlayThroughBasedBalanceModifiers", what)? else {
        return Ok(1.0);
    };
    if pt > 1 {
        let Some(bm) = usize::try_from(pt).ok().and_then(|i| mods.get(i).copied().flatten()) else {
            return Ok(1.0);
        };
        resident(vm, bm)?;
        let Some(entries) = struct_array_opt(vm, bm, "BalanceModifiers", what)? else {
            return Ok(1.0);
        };
        for entry in entries.iter().rev() {
            let min_level = struct_scalar_int(vm, entry, "MinEffectiveLevel", what)?;
            if min_level <= player_level {
                return struct_scalar_float(vm, entry, "XPGainedFromCombatMultiplier", what);
            }
        }
        Ok(1.0)
    } else if pt >= 0 {
        let Some(bm) = mods.get(2).copied().flatten() else {
            return Ok(1.0);
        };
        resident(vm, bm)?;
        let class = vm.space.heap.get(bm)?.class;
        let Some(p) = vm.space.prop(class, "ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs") else {
            return Ok(1.0);
        };
        let decl = vm.space.classes.decl(p);
        let idx = pt as usize;
        match decl {
            Some(d) if d.array_dim > 1 && matches!(d.kind, PropKind::Float) => {
                if idx >= usize::try_from(d.array_dim).unwrap_or(0) {
                    return Ok(1.0);
                }
                match vm.space.read(bm, PropAddr::element(p, pt as u32))? {
                    Value::Float(f) => finite(what, "ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs", *f),
                    other => Err(bad(
                        what,
                        format!("ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs[{idx}] holds {}", other.kind_name()),
                    )),
                }
            }
            Some(d) if d.array_dim == 1 && matches!(&d.kind, PropKind::Array(inner) if matches!(**inner, PropKind::Float)) => {
                let v = vm.space.read(bm, PropAddr::scalar(p))?;
                match v.elements().unwrap_or(&[]).get(idx) {
                    Some(Value::Float(f)) => finite(what, "ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs", *f),
                    Some(other) => Err(bad(
                        what,
                        format!("ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs[{idx}] holds {}", other.kind_name()),
                    )),
                    None => Ok(1.0),
                }
            }
            other => Err(bad(
                what,
                format!("ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs has invalid layout {other:?}"),
            )),
        }
    } else {
        Ok(1.0)
    }
}

/// `WillowExperiencePipeline.AwardCombatExperienceToParty` in `ParityMode::Off`
/// (`NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md` section 2.3, UNVERIFIED in game).
pub fn award_combat_experience_to_party_off(
    vm: &mut Vm,
    total_exp_points: f32,
    killer_wpc: Option<ObjRef>,
    killed_actor: Option<ObjRef>,
) -> Result<(), VmError> {
    let total_exp_points = finite(WHAT_AWARD, "TotalExpPoints", total_exp_points)?;
    if let Some(k) = killer_wpc {
        resident(vm, k)?;
    }
    if let Some(v) = killed_actor {
        resident(vm, v)?;
    }
    let world = world_info_off(vm)?;
    let Some(world) = world else {
        note(vm, "AwardCombatExperienceToParty: the world has no WorldInfo (nothing awarded)")?;
        return Ok(());
    };
    resident(vm, world)?;
    let Some(gri) = scalar_object_opt(vm, world, "GRI", WHAT_AWARD)? else {
        note(vm, "AwardCombatExperienceToParty: the world has no replication info (nothing awarded)")?;
        return Ok(());
    };
    resident(vm, gri)?;
    let (willow_globals, globals_def) = resident_globals_off(vm, WHAT_AWARD)?;

    // Step 2: party split weights.
    let num_players = match scalar_object_opt(vm, world, "Game", WHAT_AWARD)? {
        Some(game) => {
            resident(vm, game)?;
            scalar_int_opt(vm, game, "EffectiveNumPlayers", 1, WHAT_AWARD)?
        }
        None => 1,
    };
    let (mut weight, mut killer_bonus) = (1.0f32, 0.0f32);
    if let Some(g) = globals_def
        && let Some(rows) = struct_array_opt(vm, g, "ExpAwardWeights", WHAT_AWARD)?
        && num_players >= 1
        && let Some(row) = rows.get((num_players - 1) as usize)
    {
        weight = struct_scalar_float(vm, row, "ExpWeight", WHAT_AWARD)?;
        killer_bonus = struct_scalar_float(vm, row, "KillerExpBonus", WHAT_AWARD)?;
    }
    let killer_share = finite(WHAT_AWARD, "killer_share", (killer_bonus + weight) * total_exp_points)?;
    let party_share = finite(WHAT_AWARD, "party_share", weight * total_exp_points)?;

    // Preflight PRIArray, level-diff table, playthrough index, and balanced enemy stage before awarding any player.
    let Some(pri_array) = object_array_opt(vm, gri, "PRIArray", WHAT_AWARD)? else {
        return Ok(());
    };
    let level_diff_rows = match globals_def {
        Some(g) => struct_array_opt(vm, g, "ExpScaleByLevelDifference", WHAT_AWARD)?,
        None => None,
    };
    let pt = current_playthrough_off(vm, gri, WHAT_AWARD)?;
    let enemy_stage = match killed_actor {
        Some(k) => balanced_game_stage_off(vm, k, WHAT_AWARD)?,
        None => None,
    };

    // Plan every player's award before committing any ExpEarn / telemetry (write-free preflight).
    let mut planned: Vec<(ObjRef, i32, i32)> = Vec::new();
    for pri in pri_array.into_iter().flatten() {
        resident(vm, pri)?;
        let Some(owner) = scalar_object_opt(vm, pri, "Owner", WHAT_AWARD)? else {
            continue;
        };
        resident(vm, owner)?;
        if !is_a(vm, owner, "WillowGame.WillowPlayerController")? {
            continue;
        }
        let mut share = if Some(owner) == killer_wpc { killer_share } else { party_share };
        if let (Some(e_stage), Some(rows)) = (enemy_stage, level_diff_rows.as_ref())
            && !rows.is_empty()
            && let Some(p_stage) = balanced_game_stage_off(vm, owner, WHAT_AWARD)?
        {
            let diff = (i64::from(p_stage) - i64::from(e_stage)).unsigned_abs();
            if diff > 0 {
                let idx = usize::try_from(diff).unwrap_or(usize::MAX).min(rows.len()) - 1;
                let scale = if p_stage < e_stage {
                    struct_scalar_float(vm, &rows[idx], "HigherLevelEnemyExpScale", WHAT_AWARD)?
                } else {
                    struct_scalar_float(vm, &rows[idx], "LowerLevelEnemyExpScale", WHAT_AWARD)?
                };
                share = finite(WHAT_AWARD, "level-scaled share", scale * share)?;
            }
        }
        let player_level = match scalar_object_opt(vm, owner, "PlayerReplicationInfo", WHAT_AWARD)? {
            Some(wpri) => {
                resident(vm, wpri)?;
                if is_a(vm, wpri, "WillowGame.WillowPlayerReplicationInfo")? {
                    scalar_int(vm, wpri, "ExpLevel", WHAT_AWARD)?
                } else {
                    0
                }
            }
            None => 0,
        };
        let pt_mult = combat_playthrough_multiplier_off(vm, willow_globals, pt, player_level, WHAT_AWARD)?;
        let awarded = trunc_to_i32(WHAT_AWARD, "awarded combat XP", finite(WHAT_AWARD, "pt_mult * share", pt_mult * share)?)?;
        planned.push((owner, player_level, awarded));
    }

    // If telemetry will fire for any player (KilledActor implements IBalancedActor), require explicit headless opt-in
    // before mutating state.
    if !planned.is_empty() && enemy_stage.is_some() {
        require_headless_presentation(vm)?;
    }

    for (controller, player_level, amount) in planned {
        with_state(vm, |s| {
            if let Some(last) = s.kills.last_mut()
                && last.killed == killed_actor
            {
                last.credits.push(Credit { controller, player_level, amount });
            }
        })?;
        note(
            vm,
            format!(
                "AwardCombatExperienceToParty player_level={player_level} victim_level={} ExpEarn({amount}, 1, 1)",
                enemy_stage.unwrap_or(0)
            ),
        )?;
        let args = vec![Value::Int(amount), Value::Byte(EXPERIENCE_COMBAT), Value::Bool(true)];
        if call_method(vm, controller, "ExpEarn", args)?.is_none() {
            return Err(bad(WHAT_AWARD, "the player controller has no ExpEarn"));
        }
        if enemy_stage.is_some() {
            vm.log.push(HEADLESS_LEVIATHAN_XP_LINE.into());
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------
// Section 2.4: GetMaxExpLevel, GetExpPointsRequiredForLevel, GetExpPoints, ExpEarn, ApplyExpPointsToExpLevel (Off)
// ---------------------------------------------------------------------------------------------------------------

/// `WillowPlayerController.GetMaxExpLevel()` in `ParityMode::Off` (`NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md` section 2.4
/// step 3 & section 7 item 2: base cap 50, clamped to `[50, MaximumPossiblePlayerLevelCap]` when declared).
pub fn get_max_exp_level_off(vm: &Vm, wpc: ObjRef) -> Result<i32, VmError> {
    resident(vm, wpc)?;
    let (_, globals_def) = resident_globals_off(vm, WHAT_MAX)?;
    let max_possible = match globals_def {
        Some(g) => scalar_int_opt(vm, g, "MaximumPossiblePlayerLevelCap", BASE_MAX_EXP_LEVEL, WHAT_MAX)?,
        None => BASE_MAX_EXP_LEVEL,
    };
    let upper = max_possible.max(BASE_MAX_EXP_LEVEL);
    Ok(BASE_MAX_EXP_LEVEL.clamp(BASE_MAX_EXP_LEVEL, upper))
}

/// `WillowPlayerController.GetExpPointsRequiredForLevel(int Level)` in `ParityMode::Off`
/// (`NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md` section 2.4 step 2, UNVERIFIED in game).
pub fn get_exp_points_required_for_level_off(vm: &mut Vm, wpc: ObjRef, level: i32) -> Result<i32, VmError> {
    resident(vm, wpc)?;
    let (_, globals_def) = resident_globals_off(vm, WHAT_REQ)?;
    let Some(g) = globals_def else {
        return Ok(0);
    };
    let init_val = scalar_struct(vm, g, "ExpPointsRequiredForLevel", WHAT_REQ)?;
    let data = ow_attr::eval::init_data(&vm.space, &init_val)?;
    if let Some(a) = data.base_value_attribute {
        resident(vm, a)?;
    }
    if let Some(d) = data.initialization_definition {
        resident(vm, d)?;
    }
    let world_info = world_info_off(vm)?;
    if let Some(wi) = world_info {
        resident(vm, wi)?;
    }
    let sys = vm.attrs.clone();
    // Evaluate level-1 baseline first, then target level (leaving global slot 0 at `level as f32`).
    let base_raw = {
        let mut cx = EvalCx::new(vm);
        cx.world.global_slots().set(0, 1.0f32)?;
        sys.evaluate_init(&data, world_info, None, &mut cx)?
    };
    let base_level1 = trunc_to_i32(WHAT_REQ, "ExpPointsRequiredForLevel(1)", base_raw)?;
    let level_raw = {
        let mut cx = EvalCx::new(vm);
        cx.world.global_slots().set(0, level as f32)?;
        sys.evaluate_init(&data, world_info, None, &mut cx)?
    };
    let raw = trunc_to_i32(WHAT_REQ, "ExpPointsRequiredForLevel(Level)", level_raw)?;
    if base_level1 > 0 {
        let diff = raw.checked_sub(base_level1).ok_or_else(|| {
            bad(WHAT_REQ, format!("ExpPointsRequiredForLevel({level}) subtraction overflow ({raw} - {base_level1})"))
        })?;
        Ok(diff.max(0))
    } else {
        Ok(raw)
    }
}

/// `WillowPlayerController.GetExpPoints()` in `ParityMode::Off` (`NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md` section 2.4 step 4).
pub fn get_exp_points_off(vm: &mut Vm, wpc: ObjRef) -> Result<i32, VmError> {
    resident(vm, wpc)?;
    let max_level = get_max_exp_level_off(vm, wpc)?;
    let cap = get_exp_points_required_for_level_off(vm, wpc, max_level)?;
    let loaded_from_save = scalar_int_opt(vm, wpc, "ExpPointsLoadedFromSavedGame", 0, WHAT_PTS)?;
    if loaded_from_save > cap {
        return Ok(loaded_from_save);
    }
    let pool_ref_val = scalar_struct(vm, wpc, "ExpPool", WHAT_PTS)?;
    let pool_ref = ow_world::pools::read_ref(&vm.space, &pool_ref_val)?;
    let Some(pool) = crate::shield_stage::resolve_resident(vm, pool_ref)? else {
        return Ok(0);
    };
    let cur = scalar_float(vm, pool, "CurrentValue", WHAT_PTS)?;
    let cur_i32 = trunc_to_i32(WHAT_PTS, "ExpPool.CurrentValue", cur)?;
    Ok(cur_i32.min(cap))
}

/// `WillowPlayerController.ExpEarn(int Exp, EExperienceType ExpType, bool bShowFeedback)` in `ParityMode::Off`
/// (`NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md` section 2.4 step 1, UNVERIFIED in game).
pub fn exp_earn_off(vm: &mut Vm, wpc: ObjRef, exp: i32, exp_type: u8, _show_feedback: bool) -> Result<(), VmError> {
    resident(vm, wpc)?;
    let pool_ref_val = scalar_struct(vm, wpc, "ExpPool", WHAT_EARN)?;
    let pool_ref = ow_world::pools::read_ref(&vm.space, &pool_ref_val)?;
    let Some(pool) = crate::shield_stage::resolve_resident(vm, pool_ref)? else {
        return Ok(());
    };
    if !is_a(vm, pool, "WillowGame.ExperienceResourcePool")? {
        return Ok(());
    }

    // Read-only preflight.
    let current = scalar_float(vm, pool, "CurrentValue", WHAT_EARN)?;
    let all_scale = scalar_float_opt(vm, pool, "ExpAllPointsScale", 1.0, WHAT_EARN)?;
    let type_scale = match exp_type {
        EXPERIENCE_COMBAT => scalar_float_opt(vm, pool, "ExpCombatPointsScale", 1.0, WHAT_EARN)?,
        EXPERIENCE_MISSION => scalar_float_opt(vm, pool, "ExpMissionPointsScale", 1.0, WHAT_EARN)?,
        _ => 1.0,
    };
    let pool_owner = scalar_object_opt(vm, pool, "Owner", WHAT_EARN)?;
    let cap: f32 = if let Some(owner) = pool_owner
        && {
            resident(vm, owner)?;
            is_a(vm, owner, "WillowGame.WillowPlayerController")?
        }
    {
        let max_level = get_max_exp_level_off(vm, owner)?;
        get_exp_points_required_for_level_off(vm, owner, max_level)? as f32
    } else {
        i32::MAX as f32
    };
    let cap = finite(WHAT_EARN, "experience cap", cap)?;
    let mut new_val = current;
    let mut will_update = false;
    if current < cap {
        let delta = finite(WHAT_EARN, "scaled XP delta", (exp as f32) * type_scale * all_scale)?;
        let raw_next = finite(WHAT_EARN, "new experience total", delta + current)?;
        new_val = raw_next.clamp(0.0, cap);
        will_update = new_val > current;
    }

    // Headless presentation check BEFORE any heap write (hub ruling 2026-12-04-26).
    require_headless_presentation(vm)?;

    let pool_class = vm.space.heap.get(pool)?.class;
    let cur_prop = vm.space.prop(pool_class, "CurrentValue").ok_or_else(|| bad(WHAT_EARN, "pool declares no CurrentValue"))?;
    let last_mod = vm.space.prop(pool_class, "LastModifiedTime");
    let world_time = if let Some(info) = world_info_off(vm)? {
        resident(vm, info)?;
        Some(scalar_float_opt(vm, info, "TimeSeconds", 0.0, WHAT_EARN)?)
    } else {
        None
    };

    if will_update {
        vm.space
            .heap
            .check_write_in(&vm.space.classes, pool, PropAddr::scalar(cur_prop), &[], &Value::Float(new_val))
            .map_err(|e| bad(WHAT_EARN, e.to_string()))?;
        if let (Some(lm), Some(t)) = (last_mod, world_time) {
            match vm.space.classes.decl(lm) {
                Some(d) if d.array_dim == 1 && matches!(d.kind, PropKind::Float) => {}
                other => return Err(bad(WHAT_EARN, format!("LastModifiedTime is declared as {other:?}, not a scalar float"))),
            }
            vm.space
                .heap
                .check_write_in(&vm.space.classes, pool, PropAddr::scalar(lm), &[], &Value::Float(t))
                .map_err(|e| bad(WHAT_EARN, e.to_string()))?;
        }
        vm.space.write(pool, PropAddr::scalar(cur_prop), Value::Float(new_val))?;
        if let (Some(lm), Some(t)) = (last_mod, world_time) {
            vm.space.write(pool, PropAddr::scalar(lm), Value::Float(t))?;
        }
        vm.log.push(HEADLESS_LEVIATHAN_XP_LINE.into());
    }
    // Local player controller HUD/LCD XP bar update.
    vm.log.push(HEADLESS_LCD_EXP_LINE.into());
    Ok(())
}

/// Refreshes `ExperienceResourcePool.MaxValue` if declared as a scalar float (`ExpPointsNextLevelAt` when `>= 1`,
/// else the max-level cap).
fn refresh_exp_pool_max_off(vm: &mut Vm, pool: ObjRef, wpc: ObjRef, pri: ObjRef) -> Result<(), VmError> {
    let pool_class = vm.space.heap.get(pool)?.class;
    let Some(max_prop) = vm.space.prop(pool_class, "MaxValue") else {
        return Ok(());
    };
    match vm.space.classes.decl(max_prop) {
        Some(d) if d.array_dim == 1 && matches!(d.kind, PropKind::Float | PropKind::FloatAttribute) => {}
        other => return Err(bad(WHAT_APPLY, format!("MaxValue is declared as {other:?}, not a scalar float"))),
    }
    let next_at = scalar_int(vm, pri, "ExpPointsNextLevelAt", WHAT_APPLY)?;
    let max_val = if next_at >= 1 {
        next_at as f32
    } else {
        let max_level = get_max_exp_level_off(vm, wpc)?;
        get_exp_points_required_for_level_off(vm, wpc, max_level)? as f32
    };
    vm.space.write(pool, PropAddr::scalar(max_prop), Value::Float(max_val))?;
    Ok(())
}

/// `ExperienceResourcePool.ApplyExpPointsToExpLevel(bool bCheated)` in `ParityMode::Off`
/// (`NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md` section 2.4 step 5, UNVERIFIED in game).
pub fn apply_exp_points_to_exp_level_off(vm: &mut Vm, pool: ObjRef, cheated: bool) -> Result<(), VmError> {
    resident(vm, pool)?;
    if !is_a(vm, pool, "WillowGame.ExperienceResourcePool")? {
        return Err(bad(WHAT_APPLY, "receiver is not an ExperienceResourcePool"));
    }
    let Some(def) = scalar_object_opt(vm, pool, "Definition", WHAT_APPLY)? else {
        return Ok(());
    };
    resident(vm, def)?;
    let Some(wpc) = scalar_object_opt(vm, pool, "Owner", WHAT_APPLY)? else {
        return Ok(());
    };
    resident(vm, wpc)?;
    if !is_a(vm, wpc, "WillowGame.WillowPlayerController")? {
        return Ok(());
    }
    let Some(pri) = scalar_object_opt(vm, wpc, "PlayerReplicationInfo", WHAT_APPLY)? else {
        return Ok(());
    };
    resident(vm, pri)?;
    if !is_a(vm, pri, "WillowGame.WillowPlayerReplicationInfo")? {
        return Ok(());
    }
    // Fitted guard (section 2.4 step 5, UNVERIFIED): requires PlayerClass != None.
    let Some(pclass) = scalar_object_opt(vm, wpc, "PlayerClass", WHAT_APPLY)? else {
        return Ok(());
    };
    resident(vm, pclass)?;

    let current = scalar_float(vm, pool, "CurrentValue", WHAT_APPLY)?;
    let next_at = scalar_int(vm, pri, "ExpPointsNextLevelAt", WHAT_APPLY)?;
    let exp_level = scalar_int(vm, pri, "ExpLevel", WHAT_APPLY)?;
    let max_level = get_max_exp_level_off(vm, wpc)?;

    if (next_at as f32) <= current {
        // Preflight headless presentation opt-in before running any level-up mutations.
        if next_at >= 1 && exp_level < max_level {
            require_headless_presentation(vm)?;
        }
        let mut did_level_up = false;
        let bound = usize::try_from(max_level.max(0)).unwrap_or(0).saturating_add(1);
        for _ in 0..bound {
            let cur_next = scalar_int(vm, pri, "ExpPointsNextLevelAt", WHAT_APPLY)?;
            let cur_level = scalar_int(vm, pri, "ExpLevel", WHAT_APPLY)?;
            let cur_val = scalar_float(vm, pool, "CurrentValue", WHAT_APPLY)?;
            if (cur_next as f32) > cur_val || cur_next < 1 || cur_level >= max_level {
                break;
            }
            if call_method(vm, wpc, "ExpLevelUp", vec![Value::Bool(cheated)])?.is_none() {
                return Err(bad(WHAT_APPLY, "WillowPlayerController has no ExpLevelUp method"));
            }
            let suppress = scalar_bool_opt(vm, wpc, "bSuppressLevelUpCount", false, WHAT_APPLY)?;
            if !suppress {
                did_level_up = true;
            }
            let after_level = scalar_int(vm, pri, "ExpLevel", WHAT_APPLY)?;
            let after_next = scalar_int(vm, pri, "ExpPointsNextLevelAt", WHAT_APPLY)?;
            if after_level <= cur_level && after_next == cur_next {
                return Err(bad(WHAT_APPLY, "ExpLevelUp did not advance ExpLevel or ExpPointsNextLevelAt"));
            }
        }
        if did_level_up {
            let pri_class = vm.space.heap.get(pri)?.class;
            if let Some(p) = vm.space.prop(pri_class, "LevelUpCount") {
                let count = scalar_int(vm, pri, "LevelUpCount", WHAT_APPLY)?;
                let next_count = count
                    .checked_add(1)
                    .ok_or_else(|| bad(WHAT_APPLY, "PRI.LevelUpCount overflow"))?;
                vm.space.write(pri, PropAddr::scalar(p), Value::Int(next_count))?;
            }
            vm.log.push(HEADLESS_LEVEL_REPLICATION_LINE.into());
            refresh_exp_pool_max_off(vm, pool, wpc, pri)?;
        }
    } else {
        // Clear fitted suppress flag if declared, then refresh MaxValue.
        let wpc_class = vm.space.heap.get(wpc)?.class;
        if let Some(p) = vm.space.prop(wpc_class, "bSuppressLevelUpCount")
            && matches!(vm.space.classes.decl(p), Some(d) if d.array_dim == 1 && matches!(d.kind, PropKind::Bool))
        {
            vm.space.write(wpc, PropAddr::scalar(p), Value::Bool(false))?;
        }
        refresh_exp_pool_max_off(vm, pool, wpc, pri)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------
// Presentation stand-in native helper (hub ruling 2026-12-04-26, Off only)
// ---------------------------------------------------------------------------------------------------------------

fn bind_headless_presentation_noop(vm: &mut Vm, path: &str, line: &'static str) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    bind_fn(vm, path, move |c: &mut NativeCall<'_>| {
        require_headless_presentation(c.vm)?;
        c.vm.log.push(line.into());
        Ok(Value::None)
    })
}

fn parse_exp_arg(c: &NativeCall<'_>, i: usize, what: &str) -> Result<i32, VmError> {
    if !c.has(i) {
        return Err(bad(what, format!("missing argument {i}")));
    }
    match c.arg(i)? {
        Value::Int(v) => Ok(*v),
        Value::Float(f) => trunc_to_i32(what, "Exp", *f),
        other => Err(bad(what, format!("Exp holds {}, not an int", other.kind_name()))),
    }
}

fn parse_u8_opt(c: &NativeCall<'_>, i: usize, default: u8, what: &str, name: &str) -> Result<u8, VmError> {
    if !c.has(i) {
        return Ok(default);
    }
    match c.arg(i)? {
        Value::Byte(b) => Ok(*b),
        Value::Int(v) => u8::try_from(*v).map_err(|_| bad(what, format!("{name} ({v}) out of byte range"))),
        other => Err(bad(what, format!("{name} holds {}, not a byte", other.kind_name()))),
    }
}

fn parse_bool_opt(c: &NativeCall<'_>, i: usize, default: bool, what: &str, name: &str) -> Result<bool, VmError> {
    if !c.has(i) {
        return Ok(default);
    }
    match c.arg(i)? {
        Value::Bool(b) => Ok(*b),
        Value::Byte(b) => Ok(*b != 0),
        other => Err(bad(what, format!("{name} holds {}, not a bool", other.kind_name()))),
    }
}

/// Binds the standalone Off XP/progression natives (`ExpEarn`, `GetExpPointsRequiredForLevel`, `GetMaxExpLevel`,
/// `GetExpPoints`, `ApplyExpPointsToExpLevel`, plus `CalculateExperiencePointsForKill`, `AwardCombatExperienceToParty`,
/// and the `2026-12-04-26` presentation stand-ins). Keep-existing; `ParityMode::Reference` binds nothing.
pub fn register_xp_progression_off(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    register(vm)?;
    bind_fn(vm, EXP_EARN, |c| {
        let wpc = c.this.ok_or_else(|| bad(WHAT_EARN, "called without a WillowPlayerController"))?;
        let exp = parse_exp_arg(c, 0, WHAT_EARN)?;
        let exp_type = parse_u8_opt(c, 1, EXPERIENCE_GENERIC, WHAT_EARN, "ExpType")?;
        let show = parse_bool_opt(c, 2, true, WHAT_EARN, "bShowFeedback")?;
        exp_earn_off(c.vm, wpc, exp, exp_type, show)?;
        Ok(Value::None)
    })?;
    bind_fn(vm, GET_EXP_FOR_LEVEL, |c| {
        let wpc = c.this.ok_or_else(|| bad(WHAT_REQ, "called without a WillowPlayerController"))?;
        let level = match c.arg(0)? {
            Value::Int(i) => *i,
            other => return Err(bad(WHAT_REQ, format!("Level holds {}, not an int", other.kind_name()))),
        };
        Ok(Value::Int(get_exp_points_required_for_level_off(c.vm, wpc, level)?))
    })?;
    bind_fn(vm, GET_MAX_EXP_LEVEL, |c| {
        let wpc = c.this.ok_or_else(|| bad(WHAT_MAX, "called without a WillowPlayerController"))?;
        Ok(Value::Int(get_max_exp_level_off(c.vm, wpc)?))
    })?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------
// Pack registration (ow_combat::hit::Pack)
// ---------------------------------------------------------------------------------------------------------------

pub(crate) fn register(vm: &mut Vm) -> Result<(), VmError> {
    // WillowExperiencePipeline.CalculateExperiencePointsForKill(Killer, KilledPawn, bKilledByCritical,
    // DamageSourceClass, DamageTypeDef) -> float, static.
    // Off: NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md section 2.2; Reference: unchanged `ow_balance::xp::kill_xp_award`.
    bind_fn(vm, CALC_KILL_XP, |c| {
        if c.vm.parity == ParityMode::Off {
            let killer = arg_object(c, 0)?;
            let killed = arg_object(c, 1)?;
            let critical = arg_truth(c, 2)?;
            let source = match c.arg(3)? {
                Value::Class(k) => *k,
                Value::Object(None) | Value::None => None,
                other => return Err(bad(WHAT_CALC, format!("DamageSource holds {}, not a class", other.kind_name()))),
            };
            let damage_type = arg_object(c, 4)?;
            let vm = &mut *c.vm;
            let award = calculate_experience_points_for_kill_off(vm, killer, killed, critical, source, damage_type)?;
            let killed_level = match killed {
                Some(k) => balanced_game_stage_off(vm, k, WHAT_CALC)?.unwrap_or(0),
                None => 0,
            };
            with_state(vm, |s| {
                s.kills.push(Kill { killed, killed_level, award, credits: Vec::new() });
            })?;
            note(vm, format!("CalculateExperiencePointsForKill award={}", fmt_f(f64::from(award), 6)))?;
            return Ok(Value::Float(award));
        }

        // Reference path: unchanged.
        let killer = arg_object(c, 0)?;
        let killed = arg_object(c, 1)?;
        let critical = arg_truth(c, 2)?;
        let source = match c.arg(3)? {
            Value::Class(k) => *k,
            _ => None,
        };
        let damage_type = arg_object(c, 4)?;
        let vm = &mut *c.vm;
        let mut record = Kill { killed, killed_level: 0, award: 0.0, credits: Vec::new() };
        if let Some(killed) = killed {
            if describe(vm, Some(killed))?.is_none() {
                not_implemented(vm, "CalculateExperiencePointsForKill: a killed actor that is not an AI pawn", RECORD)?;
            }
            let g = globals(vm)?;
            let attrs = vm.attrs.clone();
            let kill = KillEvent::new(killed, killer, critical).with_damage(source, damage_type);
            record.award = kill_xp_award(&attrs, &mut EvalCx::new(vm), g, &kill).map_err(balance_error)?;
            record.killed_level = level_of(vm, Some(killed))?;
        }
        let award = record.award;
        with_state(vm, |s| s.kills.push(record))?;
        note(vm, format!("CalculateExperiencePointsForKill award={}", fmt_f(f64::from(award), 6)))?;
        Ok(Value::Float(award))
    })?;

    // WillowExperiencePipeline.AwardCombatExperienceToParty(ExperiencePoints, Killer, KilledActor), static.
    // Off: NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md section 2.3; Reference: unchanged `ow_balance::xp::kill_xp`.
    bind_fn(vm, AWARD_PARTY_XP, |c| {
        if c.vm.parity == ParityMode::Off {
            let points = match c.arg(0)? {
                Value::Float(f) => *f,
                Value::Int(i) => *i as f32,
                other => return Err(bad(WHAT_AWARD, format!("TotalExpPoints holds {}, not a number", other.kind_name()))),
            };
            let killer = arg_object(c, 1)?;
            let killed = arg_object(c, 2)?;
            award_combat_experience_to_party_off(c.vm, points, killer, killed)?;
            return Ok(Value::None);
        }

        // Reference path: unchanged.
        let points = crate::hit::access::to_f32(arg_number(c, 0)?);
        let killer = arg_object(c, 1)?;
        let killed = arg_object(c, 2)?;
        let vm = &mut *c.vm;
        let world = with_state(vm, |s| s.world)?;
        let players = match world {
            Some(w) => match object(vm, w, "GRI")? {
                Some(gri) => get(vm, gri, "PRIArray")?,
                None => None,
            },
            None => None,
        };
        let Some(players) = players else {
            note(vm, "AwardCombatExperienceToParty: the world has no replication info (nothing awarded)")?;
            return Ok(Value::None);
        };
        let mut count = 1;
        if let Some(w) = world
            && let Some(game) = object(vm, w, "Game")?
            && let Some(effective) = get(vm, game, "EffectiveNumPlayers")?
        {
            count = integer(&effective);
        }
        let g = globals(vm)?;
        let victim_level = match killed {
            Some(k) => Some(level_of(vm, Some(k))?),
            None => None,
        };
        let through = playthrough(vm)?;
        for info in players.elements().unwrap_or(&[]).to_vec() {
            let Some(info) = object_of(&info) else {
                continue;
            };
            let owner = object(vm, info, "Owner")?;
            if !is_player_controller(vm, owner)? {
                continue;
            }
            let Some(controller) = owner else { continue };
            let player_level = level_of(vm, Some(controller))?;
            let credit = KillCredit::new(
                points,
                player_count(vm, g, count)?,
                Some(controller) == killer,
                Some(ExpLevel::new(player_level)),
                victim_level.map(ExpLevel::new),
                through,
            );
            let attrs = vm.attrs.clone();
            let amount = kill_xp(&attrs, &mut EvalCx::new(vm), g, &credit).map_err(balance_error)?;
            with_state(vm, |s| {
                if let Some(last) = s.kills.last_mut()
                    && last.killed == killed
                {
                    last.credits.push(Credit { controller, player_level, amount });
                }
            })?;
            note(
                vm,
                format!(
                    "AwardCombatExperienceToParty player_level={player_level} victim_level={} ExpEarn({amount}, 1, 1)",
                    victim_level.unwrap_or(0)
                ),
            )?;
            let args = vec![Value::Int(amount), Value::Byte(1), Value::Byte(1)];
            if call_method(vm, controller, "ExpEarn", args)?.is_none() {
                return Err(error("combat xp: the player controller has no ExpEarn"));
            }
        }
        Ok(Value::None)
    })?;

    // Off-only bindings that do not overlap with ow-mission::MissionScript's bridge bindings (`ExpEarn`,
    // `GetMaxExpLevel`, `GetExpPointsRequiredForLevel` are bound separately via `register_xp_progression_off`).
    if vm.parity == ParityMode::Off {
        bind_fn(vm, APPLY_EXP_TO_LEVEL, |c| {
            let pool = c.this.ok_or_else(|| bad(WHAT_APPLY, "called without an ExperienceResourcePool"))?;
            let cheated = parse_bool_opt(c, 0, false, WHAT_APPLY, "bCheated")?;
            apply_exp_points_to_exp_level_off(c.vm, pool, cheated)?;
            Ok(Value::None)
        })?;
        bind_fn(vm, GET_EXP_POINTS, |c| {
            let wpc = c.this.ok_or_else(|| bad(WHAT_PTS, "called without a WillowPlayerController"))?;
            Ok(Value::Int(get_exp_points_off(c.vm, wpc)?))
        })?;
        bind_headless_presentation_noop(vm, RECORD_POINTS_EARNED, HEADLESS_LEVIATHAN_XP_LINE)?;
        bind_headless_presentation_noop(vm, UPDATE_LCD_EXP, HEADLESS_LCD_EXP_LINE)?;
        bind_headless_presentation_noop(vm, BROADCAST_LOCALIZED_ENGINE, HEADLESS_BROADCAST_MSG_LINE)?;
        bind_headless_presentation_noop(vm, BROADCAST_LOCALIZED_WILLOW, HEADLESS_BROADCAST_MSG_LINE)?;
        bind_headless_presentation_noop(vm, CLIENT_ON_LEVEL_CHANGE, HEADLESS_CLIENT_LEVEL_LINE)?;
        bind_headless_presentation_noop(vm, SET_NEEDS_UPDATE_SETTINGS, HEADLESS_ONLINE_SETTINGS_LINE)?;
    }

    Ok(())
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "xp_tests.rs"]
mod off_tests;
