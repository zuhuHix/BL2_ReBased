//! Owner: lane W6-COMBAT / IMPL-KILL-XP-AND-LEVEL-UP-OFF (decision 2026-12-04-30). The kill-experience glue and
//! clean-room Phase 4 Off kill XP & level-up natives. AI-assisted (Claude Code; Off extensions by Antigravity /
//! Gemini 4 Neon).
//!
//! **Clean room.** Off rules are implemented from `docs/verification/NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md` (reconciled
//! PR #848 @ `081f626`, sections 2, 5.1, and 7; hub ruling `2026-12-04-26`, extending `2026-12-04-05`), plus
//! `NATIVE_COMBAT_GROUNDWORK.md` sections 5.1 and 5.2 and `COMBAT_KILL_XP.md`. **Every Off rule is UNVERIFIED in the
//! running game.** `ParityMode::Reference` keeps the existing `ow-balance` path untouched.
//!
//! **Single owner in Off (review r1 of #852, MED-2):** When `ow_combat::hit::Pack` registers on an Off VM,
//! [`register`] binds all seven combat/progression natives (`CalculateExperiencePointsForKill`,
//! `AwardCombatExperienceToParty`, `ExpEarn`, `GetMaxExpLevel`, `GetExpPointsRequiredForLevel`, `GetExpPoints`,
//! `ApplyExpPointsToExpLevel`) and installs the [`OffXpProgression`] marker/observer service. If
//! `ow_mission::bridge::MissionScript` is constructed on the same Off VM afterward (e.g. `MissionBridge`), it detects
//! [`is_progression_registered`], skips rebinding the three `WillowPlayerController` progression natives (zero
//! duplicate keys and zero shadows), attaches an observer for `exp_earned` / `gains`, and shares the single
//! `ExperienceResourcePool` in `WPC.ExpPool`. Standalone `ow-mission` worlds without `hit::Pack` and all
//! `ParityMode::Reference` worlds remain unchanged.
//!
//! **Presentation stand-in (`2026-12-04-26`, Off only):** True native telemetry/LCD hooks
//! (`WillowLeviathanService.RecordPointsEarnedEventForPlayer`,
//! `WillowLeviathanService.RecordPlayerCharacterGainedLevelEventForPlayer`, `WillowPlayerController.UpdateLcdExp`) plus
//! the inline telemetry/HUD calls inside `AwardCombatExperienceToParty`, `ExpEarn`, and `ApplyExpPointsToExpLevel`
//! refuse with typed `NotRead` (writing nothing) unless the harness explicitly calls
//! [`enable_headless_xp_presentation_no_op`]; when enabled, each logs a labelled UNVERIFIED harness-input line.
//! `Engine.Actor.BroadcastLocalizedMessage`, `WillowPlayerController.ClientOnExpLevelChange`, and
//! `WillowPlayerController.SetNeedsUpdateOnlineGameSettings` are UnrealScript (not native) in `Engine.upk` /
//! `WillowGame.upk`, so the VM executes their script bodies rather than binding them as natives.

use std::rc::Rc;

use ow_attr::api::EvalCx;
use ow_balance::types::{BalanceError, ExpLevel, PlayerCount, Playthrough};
use ow_balance::xp::{KillCredit, KillEvent, kill_xp, kill_xp_award};
use ow_core::fmt::fmt_f;
use ow_core::{NotYet, ParityMode};
use ow_object::ids::{ClassId, FuncId, ObjRef, PropAddr};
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

/// Base maximum player experience level before DLC cap expansions (section 2.4 step 3; section 7 item 2; UNVERIFIED).
pub const BASE_MAX_EXP_LEVEL: i32 = 50;

/// Experience source enum value for combat kills (`EExperienceSource.EES_XPCombat`, section 2.3 step 3).
pub const EES_XP_COMBAT: u8 = 1;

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
pub const HEADLESS_LEVIATHAN_LEVEL_LINE: &str =
    "harness input: WillowLeviathanService.RecordPlayerCharacterGainedLevelEventForPlayer no-op (2026-12-04-26; UNVERIFIED)";
pub const HEADLESS_LCD_EXP_LINE: &str =
    "harness input: WillowPlayerController.UpdateLcdExp no-op (2026-12-04-26; UNVERIFIED)";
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
pub const RECORD_PLAYER_LEVEL_EVENT: &str =
    "WillowGame.WillowLeviathanService.RecordPlayerCharacterGainedLevelEventForPlayer";
pub const UPDATE_LCD_EXP: &str = "WillowGame.WillowPlayerController.UpdateLcdExp";

const WHAT_CALC: &str = "WillowExperiencePipeline.CalculateExperiencePointsForKill";
const WHAT_AWARD: &str = "WillowExperiencePipeline.AwardCombatExperienceToParty";
const WHAT_EARN: &str = "WillowPlayerController.ExpEarn";
const WHAT_REQ: &str = "WillowPlayerController.GetExpPointsRequiredForLevel";
const WHAT_MAX: &str = "WillowPlayerController.GetMaxExpLevel";
const WHAT_PTS: &str = "WillowPlayerController.GetExpPoints";
const WHAT_APPLY: &str = "ExperienceResourcePool.ApplyExpPointsToExpLevel";

/// Observer callback notified after a committed Off `ExpEarn` (`(controller, amount, source, exp_type_arg, gained,
/// pool_value)`). Installed by `ow_mission::bridge::MissionScript` when co-hosted on an Off VM so bridge reports and
/// gains read from the single `ExperienceResourcePool` without duplicating experience state.
pub type ExpEarnObserver = Rc<dyn Fn(ObjRef, i32, u8, Option<u8>, i32, f32)>;

/// Marker & observer service installed on an Off VM when [`register`] binds the five progression natives.
#[derive(Default)]
struct OffXpProgression {
    observer: Option<ExpEarnObserver>,
}

/// Whether `ow_combat::xp` owns the five Off progression natives (`ExpEarn`, `GetMaxExpLevel`,
/// `GetExpPointsRequiredForLevel`, `GetExpPoints`, `ApplyExpPointsToExpLevel`) on `vm`. Always `false` in
/// `ParityMode::Reference`.
pub fn is_progression_registered(vm: &Vm) -> bool {
    vm.parity == ParityMode::Off && vm.service::<OffXpProgression>().is_some()
}

/// Attaches an `ExpEarn` observer to an Off VM where [`is_progression_registered`] is true.
pub fn set_exp_earn_observer(vm: &Vm, observer: ExpEarnObserver) -> Result<(), VmError> {
    let Some(svc) = vm.service::<OffXpProgression>() else {
        return Err(VmError::Registration {
            key: "OffXpProgression".into(),
            reason: "Off XP progression is not registered on this VM",
        });
    };
    svc.try_borrow_mut()
        .map_err(|_| VmError::ServiceBorrowed("OffXpProgression"))?
        .observer = Some(observer);
    Ok(())
}

fn notify_exp_earn_observer(
    vm: &Vm,
    wpc: ObjRef,
    amount: i32,
    source: u8,
    exp_type: Option<u8>,
    gained: i32,
    pool_value: f32,
) -> Result<(), VmError> {
    let cb = match vm.service::<OffXpProgression>() {
        Some(svc) => svc
            .try_borrow()
            .map_err(|_| VmError::ServiceBorrowed("OffXpProgression"))?
            .observer
            .clone(),
        None => None,
    };
    if let Some(cb) = cb {
        cb(wpc, amount, source, exp_type, gained, pool_value);
    }
    Ok(())
}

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

fn scalar_bool(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<bool, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| bad(what, format!("declares no {name}")))?;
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
    if d.array_dim != 1
        || !matches!(
            d.kind,
            PropKind::Int | PropKind::IntAttribute | PropKind::Byte { .. } | PropKind::ByteAttribute { .. }
        )
    {
        return Err(bad(what, format!("{name} is declared as {:?}[{}], not a scalar int/byte", d.kind, d.array_dim)));
    }
    match s.fields.get(idx as usize) {
        Some(Value::Int(i)) => Ok(*i),
        Some(Value::Byte(b)) => Ok(i32::from(*b)),
        other => Err(bad(what, format!("{name} holds {other:?}, not an int/byte"))),
    }
}

/// Reads the owning provider/controller of an `Engine.ResourcePool` (`AssociatedProvider` in cooked `Engine.upk`,
/// falling back to `Owner` only when `AssociatedProvider` is undeclared on synthetic test pools).
fn pool_owner_off(vm: &Vm, pool: ObjRef, what: &str) -> Result<Option<ObjRef>, VmError> {
    let class = vm.space.heap.get(pool)?.class;
    if vm.space.prop(class, "AssociatedProvider").is_some() {
        scalar_object_opt(vm, pool, "AssociatedProvider", what)
    } else {
        scalar_object_opt(vm, pool, "Owner", what)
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

/// Resolves `wpc.ExpPool` to a resident `WillowGame.ExperienceResourcePool`, or `Ok(None)` if unresolved or not an
/// `ExperienceResourcePool` (load-free; refuses cold objects as `NotRead`).
pub fn resolve_exp_pool_off(vm: &Vm, wpc: ObjRef) -> Result<Option<ObjRef>, VmError> {
    resident(vm, wpc)?;
    let class = vm.space.heap.get(wpc)?.class;
    if vm.space.prop(class, "ExpPool").is_none() {
        return Ok(None);
    }
    let pool_ref_val = scalar_struct(vm, wpc, "ExpPool", WHAT_EARN)?;
    let pool_ref = ow_world::pools::read_ref(&vm.space, &pool_ref_val)?;
    let Some(pool) = crate::shield_stage::resolve_resident(vm, pool_ref)? else {
        return Ok(None);
    };
    if !is_a(vm, pool, "WillowGame.ExperienceResourcePool")? {
        return Ok(None);
    }
    Ok(Some(pool))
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

/// Load-free, write-free preflight of `IBalancedActor.GetExpLevel()` on `actor` (reconciled #848 @ `081f626` §2.3,
/// review r1 of #852 MED-3):
/// - Refuses `NotRead` if `Engine.IBalancedActor` is absent or its interface table on `actor`'s class is unresolved.
/// - Returns `Ok(None)` when `actor` does not implement `Engine.IBalancedActor`.
/// - Returns `Ok(Some(f))` when `actor` implements `Engine.IBalancedActor` and `GetExpLevel` is loaded and callable;
///   refuses `NotRead` if class code is unloaded or `GetExpLevel` is absent (no synthetic property fallbacks).
fn preflight_balanced_exp_level_off(vm: &Vm, actor: ObjRef, what: &str) -> Result<Option<FuncId>, VmError> {
    resident(vm, actor)?;
    let iface = vm.space.classes.by_path("Engine.IBalancedActor").ok_or_else(|| {
        VmError::from(NotYet::not_read(
            format!("{what}: Engine.IBalancedActor is not loaded"),
            RECORD_OFF,
        ))
    })?;
    let obj = vm.space.heap.get(actor)?;
    let (class, state) = (obj.class, obj.state);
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
    let f = match vm.find_loaded_method(class, "GetExpLevel", state) {
        Some(Some(f)) => f,
        Some(None) => {
            return Err(NotYet::not_read(
                format!("{what}: IBalancedActor implementer has no GetExpLevel method"),
                RECORD_OFF,
            )
            .into());
        }
        None => {
            return Err(NotYet::not_read(
                format!("{what}: class code for IBalancedActor.GetExpLevel is not loaded (resolving it is a load)"),
                RECORD_OFF,
            )
            .into());
        }
    };
    vm.check_call(f, Vec::new())?;
    Ok(Some(f))
}

fn call_balanced_exp_level_off(vm: &mut Vm, actor: ObjRef, f: FuncId, what: &str) -> Result<i32, VmError> {
    let out = vm.call(f, Some(actor), Vec::new())?;
    match out.ret {
        Value::Int(i) => Ok(i),
        other => Err(bad(what, format!("IBalancedActor.GetExpLevel returned {}, not an int", other.kind_name()))),
    }
}

/// Reads the current 0-based playthrough index from `WillowGameReplicationInfo.CurrentPlaythrough` (defaulting to
/// `BalanceState` or `0`), refusing negative playthrough values.
fn current_playthrough_off(vm: &Vm, gri: ObjRef, what: &str) -> Result<i32, VmError> {
    let pt = if is_a(vm, gri, "WillowGame.WillowGameReplicationInfo")? {
        let class = vm.space.heap.get(gri)?.class;
        if let Some(p) = vm.space.prop(class, "CurrentPlaythrough") {
            match vm.space.classes.decl(p) {
                Some(d) if d.array_dim == 1 && matches!(d.kind, PropKind::Int | PropKind::Byte { .. }) => {}
                other => return Err(bad(what, format!("CurrentPlaythrough is declared as {other:?}, not a scalar int/byte"))),
            }
            match vm.space.read(gri, PropAddr::scalar(p))? {
                Value::Int(i) => *i,
                Value::Byte(b) => i32::from(*b),
                other => return Err(bad(what, format!("CurrentPlaythrough holds {}, not an int/byte", other.kind_name()))),
            }
        } else {
            i32::from(playthrough(vm)?.index())
        }
    } else {
        i32::from(playthrough(vm)?.index())
    };
    if pt < 0 {
        return Err(bad(what, format!("CurrentPlaythrough ({pt}) is negative")));
    }
    Ok(pt)
}

/// Reads the `BalanceModifierDefinition` combat XP multiplier (reconciled #848 @ `081f626` §2.3 step 3; review r1 of
/// #852 HIGH-1):
/// - `pt < 0`: refused (`VmError::Script`).
/// - `pt == 0 || pt == 1` with `player_level < 50`: `1.0`.
/// - `pt >= 2` (UVHM+): looks up `PlayThroughBasedBalanceModifiers[pt]` (populated at `PlaythroughToBalance - 1`) and
///   scans `BalanceModifiers` backward from last to 0 for first `MinEffectiveLevel <= player_level`, returning plain
///   `FloatProperty` `XPGainedFromCombatMultiplier` (or `1.0` if no entry matches). Refuses typed `NotRead` if
///   `WillowGlobals`, `PlayThroughBasedBalanceModifiers`, slot `pt`, or `BalanceModifiers` is missing/unpopulated.
/// - `pt == 0 || pt == 1` with `player_level >= 50`: looks up `PlayThroughBasedBalanceModifiers[2]` and returns plain
///   `FloatProperty` `ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs[pt]`. Refuses typed `NotRead` if
///   `WillowGlobals`, `PlayThroughBasedBalanceModifiers`, slot `2`, or the field/index is missing/unpopulated.
fn combat_playthrough_multiplier_off(
    vm: &Vm,
    willow_globals: Option<ObjRef>,
    pt: i32,
    player_level: i32,
    what: &str,
) -> Result<f32, VmError> {
    if pt < 0 {
        return Err(bad(what, format!("CurrentPlaythrough ({pt}) is negative")));
    }
    if pt <= 1 && player_level < BASE_MAX_EXP_LEVEL {
        return Ok(1.0);
    }
    let Some(wg) = willow_globals else {
        return Err(NotYet::not_read(
            format!("{what}: WillowGlobals is absent for playthrough {pt} / level {player_level} combat XP modifier"),
            RECORD_OFF,
        )
        .into());
    };
    let Some(mods) = object_array_opt(vm, wg, "PlayThroughBasedBalanceModifiers", what)? else {
        return Err(NotYet::not_read(
            format!("{what}: WillowGlobals declares no PlayThroughBasedBalanceModifiers"),
            RECORD_OFF,
        )
        .into());
    };
    if pt >= 2 {
        let slot = pt as usize;
        let Some(bm) = mods.get(slot).copied().flatten() else {
            return Err(NotYet::not_read(
                format!("{what}: PlayThroughBasedBalanceModifiers[{slot}] is absent or None (unpopulated)"),
                RECORD_OFF,
            )
            .into());
        };
        resident(vm, bm)?;
        let Some(entries) = struct_array_opt(vm, bm, "BalanceModifiers", what)? else {
            return Err(NotYet::not_read(
                format!("{what}: BalanceModifierDefinition declares no BalanceModifiers"),
                RECORD_OFF,
            )
            .into());
        };
        for entry in entries.iter().rev() {
            let min_level = struct_scalar_int(vm, entry, "MinEffectiveLevel", what)?;
            if min_level <= player_level {
                return struct_scalar_float(vm, entry, "XPGainedFromCombatMultiplier", what);
            }
        }
        Ok(1.0)
    } else {
        // pt == 0 || pt == 1 with player_level >= 50: over-50 attenuation from PlayThroughBasedBalanceModifiers[2].
        let Some(bm) = mods.get(2).copied().flatten() else {
            return Err(NotYet::not_read(
                format!("{what}: PlayThroughBasedBalanceModifiers[2] is absent or None for over-50 attenuation"),
                RECORD_OFF,
            )
            .into());
        };
        resident(vm, bm)?;
        let class = vm.space.heap.get(bm)?.class;
        let Some(p) = vm.space.prop(class, "ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs") else {
            return Err(NotYet::not_read(
                format!(
                    "{what}: BalanceModifierDefinition declares no ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs"
                ),
                RECORD_OFF,
            )
            .into());
        };
        let decl = vm.space.classes.decl(p);
        let idx = pt as usize;
        match decl {
            Some(d) if d.array_dim > 1 && matches!(d.kind, PropKind::Float) => {
                if idx >= usize::try_from(d.array_dim).unwrap_or(0) {
                    return Err(NotYet::not_read(
                        format!(
                            "{what}: ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs[{idx}] is out of bounds"
                        ),
                        RECORD_OFF,
                    )
                    .into());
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
                    None => Err(NotYet::not_read(
                        format!(
                            "{what}: ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs[{idx}] is missing"
                        ),
                        RECORD_OFF,
                    )
                    .into()),
                }
            }
            other => Err(bad(
                what,
                format!("ModifierToXPGainedTowardsNewLevelsInEarlierPlaythroughs has invalid layout {other:?}"),
            )),
        }
    }
}

/// Preflights a party player's `ExpEarn` target and `ExpPool` residency before any party member receives XP (LOW-8).
fn preflight_player_exp_earn_off(vm: &Vm, wpc: ObjRef, what: &str) -> Result<FuncId, VmError> {
    let obj = vm.space.heap.get(wpc)?;
    let (class, state) = (obj.class, obj.state);
    let f = match vm.find_loaded_method(class, "ExpEarn", state) {
        Some(Some(f)) => f,
        Some(None) => return Err(bad(what, "the player controller has no ExpEarn")),
        None => {
            return Err(NotYet::not_read(
                format!("{what}: class code for WillowPlayerController.ExpEarn is not loaded (resolving it is a load)"),
                RECORD_OFF,
            )
            .into());
        }
    };
    vm.check_call(f, vec![Value::Int(0), Value::Byte(EES_XP_COMBAT), Value::Byte(EXPERIENCE_COMBAT)])?;
    if let Some(pool) = resolve_exp_pool_off(vm, wpc)? {
        let _ = scalar_float(vm, pool, "CurrentValue", what)?;
        let _ = scalar_float_opt(vm, pool, "ExpAllPointsScale", 1.0, what)?;
        let _ = scalar_float_opt(vm, pool, "ExpCombatPointsScale", 1.0, what)?;
        if let Some(owner) = pool_owner_off(vm, pool, what)? {
            resident(vm, owner)?;
        }
    }
    Ok(f)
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

    // Preflight PRIArray, level-diff table, playthrough index, IBalancedActor.GetExpLevel, and every party player's
    // ExpEarn / ExpPool BEFORE executing any GetExpLevel call or crediting any player (LOW-8).
    let Some(pri_array) = object_array_opt(vm, gri, "PRIArray", WHAT_AWARD)? else {
        return Ok(());
    };
    let level_diff_rows = match globals_def {
        Some(g) => struct_array_opt(vm, g, "ExpScaleByLevelDifference", WHAT_AWARD)?,
        None => None,
    };
    let pt = current_playthrough_off(vm, gri, WHAT_AWARD)?;
    let enemy_level_fn = match killed_actor {
        Some(k) => preflight_balanced_exp_level_off(vm, k, WHAT_AWARD)?,
        None => None,
    };

    struct PartyTarget {
        wpc: ObjRef,
        base_share: f32,
        player_level: i32,
        pt_mult: f32,
        balanced_fn: Option<FuncId>,
        earn_fn: FuncId,
    }
    let mut targets: Vec<PartyTarget> = Vec::new();
    for pri in pri_array.into_iter().flatten() {
        resident(vm, pri)?;
        let Some(owner) = scalar_object_opt(vm, pri, "Owner", WHAT_AWARD)? else {
            continue;
        };
        if !is_a(vm, owner, "WillowGame.WillowPlayerController")? {
            continue;
        }
        resident(vm, owner)?;
        let balanced_fn = if enemy_level_fn.is_some()
            && level_diff_rows.as_ref().is_some_and(|rows| !rows.is_empty())
        {
            preflight_balanced_exp_level_off(vm, owner, WHAT_AWARD)?
        } else {
            None
        };
        let player_level = match scalar_object_opt(vm, owner, "PlayerReplicationInfo", WHAT_AWARD)? {
            Some(wpri) if is_a(vm, wpri, "WillowGame.WillowPlayerReplicationInfo")? => {
                resident(vm, wpri)?;
                scalar_int(vm, wpri, "ExpLevel", WHAT_AWARD)?
            }
            _ => 0,
        };
        let pt_mult = combat_playthrough_multiplier_off(vm, willow_globals, pt, player_level, WHAT_AWARD)?;
        let earn_fn = preflight_player_exp_earn_off(vm, owner, WHAT_AWARD)?;
        let base_share = if Some(owner) == killer_wpc { killer_share } else { party_share };
        targets.push(PartyTarget { wpc: owner, base_share, player_level, pt_mult, balanced_fn, earn_fn });
    }

    // Preflight headless presentation opt-in and every target's ExpPool before crediting any player.
    if !targets.is_empty() && enemy_level_fn.is_some() {
        require_headless_presentation(vm)?;
    }
    let mut any_exp_pool = false;
    for t in &targets {
        if resolve_exp_pool_off(vm, t.wpc)?.is_some() {
            any_exp_pool = true;
        }
    }
    if any_exp_pool {
        require_headless_presentation(vm)?;
    }

    // Resolve balanced enemy/player levels via IBalancedActor.GetExpLevel() and compute every player's final integer
    // award before committing any ExpEarn (LOW-8). Wrap post-preflight calls and party commits with
    // `after_counted_writes` so any `NotYet` after a heap write/draw/load carries `"stopped after partial writes: "`.
    let before = ow_world::pools::Counters::read(vm);
    let committed: Result<(), VmError> = (|| {
        let enemy_level = match (killed_actor, enemy_level_fn) {
            (Some(k), Some(f)) => Some(call_balanced_exp_level_off(vm, k, f, WHAT_AWARD)?),
            _ => None,
        };
        let mut planned: Vec<(ObjRef, i32, i32, FuncId)> = Vec::with_capacity(targets.len());
        for target in targets {
            let mut share = target.base_share;
            if let (Some(e_lvl), Some(rows), Some(p_fn)) = (enemy_level, level_diff_rows.as_ref(), target.balanced_fn) {
                let p_lvl = call_balanced_exp_level_off(vm, target.wpc, p_fn, WHAT_AWARD)?;
                let diff = (i64::from(p_lvl) - i64::from(e_lvl)).unsigned_abs();
                if diff > 0 && !rows.is_empty() {
                    let idx = usize::try_from(diff).unwrap_or(usize::MAX).min(rows.len()) - 1;
                    let scale = if p_lvl < e_lvl {
                        struct_scalar_float(vm, &rows[idx], "HigherLevelEnemyExpScale", WHAT_AWARD)?
                    } else {
                        struct_scalar_float(vm, &rows[idx], "LowerLevelEnemyExpScale", WHAT_AWARD)?
                    };
                    share = finite(WHAT_AWARD, "level-scaled share", scale * share)?;
                }
            }
            let awarded = trunc_to_i32(
                WHAT_AWARD,
                "awarded combat XP",
                finite(WHAT_AWARD, "pt_mult * share", target.pt_mult * share)?,
            )?;
            planned.push((target.wpc, target.player_level, awarded, target.earn_fn));
        }

        for (controller, player_level, amount, earn_fn) in planned {
            with_state(vm, |s| {
                if let Some(last) = s.kills.last_mut()
                    && last.killed == killed_actor
                {
                    if let Some(e_lvl) = enemy_level {
                        last.killed_level = e_lvl;
                    }
                    last.credits.push(Credit { controller, player_level, amount });
                }
            })?;
            note(
                vm,
                format!(
                    "AwardCombatExperienceToParty player_level={player_level} victim_level={} ExpEarn({amount}, 1, 1)",
                    enemy_level.unwrap_or(0)
                ),
            )?;
            // Reconciled #848 §2.3: WPC.ExpEarn(awarded, EES_XPCombat (1), EXPERIENCE_Combat (1)).
            let args = vec![Value::Int(amount), Value::Byte(EES_XP_COMBAT), Value::Byte(EXPERIENCE_COMBAT)];
            vm.call(earn_fn, Some(controller), args)?;
            if enemy_level.is_some() {
                vm.log.push(HEADLESS_LEVIATHAN_XP_LINE.into());
            }
        }
        Ok(())
    })();
    committed.map_err(|e| ow_world::pools::after_counted_writes(vm, before, e))
}

// ---------------------------------------------------------------------------------------------------------------
// Section 2.4: GetMaxExpLevel, GetExpPointsRequiredForLevel, GetExpPoints, ExpEarn, ApplyExpPointsToExpLevel (Off)
// ---------------------------------------------------------------------------------------------------------------

/// `WillowPlayerController.GetMaxExpLevel()` in `ParityMode::Off` (`NATIVE_KILL_XP_AND_MAYA_RESOLVERS.md` section 2.4
/// step 3 & section 7 item 2): returns the base cap `50`. Owned DLC level-cap pack increments (and clamping against
/// `MaximumPossiblePlayerLevelCap`) are omitted in the base-game Off slice (**UNVERIFIED**).
pub fn get_max_exp_level_off(vm: &Vm, wpc: ObjRef) -> Result<i32, VmError> {
    resident(vm, wpc)?;
    Ok(BASE_MAX_EXP_LEVEL)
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
    let Some(pool) = resolve_exp_pool_off(vm, wpc)? else {
        return Ok(0);
    };
    let cur = scalar_float(vm, pool, "CurrentValue", WHAT_PTS)?;
    let cur_i32 = trunc_to_i32(WHAT_PTS, "ExpPool.CurrentValue", cur)?;
    Ok(cur_i32.min(cap))
}

/// `WillowPlayerController.ExpEarn(int Exp, EExperienceSource Source, optional EExperienceType ExpType)` in
/// `ParityMode::Off` (reconciled #848 @ `081f626` §2.4 step 1, UNVERIFIED in game). Returns the integer XP gained
/// (`0` if `ExpPool` is missing or the pool was not raised).
pub fn exp_earn_off(
    vm: &mut Vm,
    wpc: ObjRef,
    exp: i32,
    source: u8,
    exp_type_arg: Option<u8>,
) -> Result<i32, VmError> {
    resident(vm, wpc)?;
    let Some(pool) = resolve_exp_pool_off(vm, wpc)? else {
        return Ok(0);
    };

    // LOW-7: Headless presentation check BEFORE computing cap (which writes global slot 0), ensuring true zero writes
    // on refusal (hub ruling 2026-12-04-26).
    require_headless_presentation(vm)?;

    // Read-only preflight before computing cap or mutating the pool.
    let exp_type = exp_type_arg.unwrap_or(EXPERIENCE_GENERIC);
    let current = scalar_float(vm, pool, "CurrentValue", WHAT_EARN)?;
    let all_scale = scalar_float_opt(vm, pool, "ExpAllPointsScale", 1.0, WHAT_EARN)?;
    let type_scale = match exp_type {
        EXPERIENCE_COMBAT => scalar_float_opt(vm, pool, "ExpCombatPointsScale", 1.0, WHAT_EARN)?,
        EXPERIENCE_MISSION => scalar_float_opt(vm, pool, "ExpMissionPointsScale", 1.0, WHAT_EARN)?,
        _ => 1.0,
    };
    let pool_owner = pool_owner_off(vm, pool, WHAT_EARN)?;
    let pool_class = vm.space.heap.get(pool)?.class;
    let cur_prop = vm.space.prop(pool_class, "CurrentValue").ok_or_else(|| bad(WHAT_EARN, "pool declares no CurrentValue"))?;
    let (last_mod_name, last_mod) = if let Some(p) = vm.space.prop(pool_class, "PoolIdleDelayStartTime") {
        ("PoolIdleDelayStartTime", Some(p))
    } else {
        ("LastModifiedTime", vm.space.prop(pool_class, "LastModifiedTime"))
    };
    let world_time = if let Some(info) = world_info_off(vm)? {
        resident(vm, info)?;
        Some(scalar_float_opt(vm, info, "TimeSeconds", 0.0, WHAT_EARN)?)
    } else {
        None
    };

    let cap: f32 = if let Some(owner) = pool_owner
        && is_a(vm, owner, "WillowGame.WillowPlayerController")?
    {
        resident(vm, owner)?;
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

    let mut gained = 0i32;
    let before = ow_world::pools::Counters::read(vm);
    if will_update {
        gained = trunc_to_i32(WHAT_EARN, "gained experience", finite(WHAT_EARN, "new_val - current", new_val - current)?)?;
        vm.space
            .heap
            .check_write_in(&vm.space.classes, pool, PropAddr::scalar(cur_prop), &[], &Value::Float(new_val))
            .map_err(|e| bad(WHAT_EARN, e.to_string()))?;
        if let (Some(lm), Some(t)) = (last_mod, world_time) {
            match vm.space.classes.decl(lm) {
                Some(d) if d.array_dim == 1 && matches!(d.kind, PropKind::Float) => {}
                other => return Err(bad(WHAT_EARN, format!("{last_mod_name} is declared as {other:?}, not a scalar float"))),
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
    notify_exp_earn_observer(vm, wpc, exp, source, exp_type_arg, gained, new_val)
        .map_err(|e| ow_world::pools::after_counted_writes(vm, before, e))?;
    Ok(gained)
}

/// Validates and runs the reconciled `ApplyExpPointsToExpLevel` pool snapshot tail (reconciled #848 @ `081f626` §2.4
/// step 5; review r1 of #852 MED-4 & LOW-6):
/// - Never writes `MaxValue`.
/// - If `ResourcePool.bCreatedAndNotModified` is true and `abs(CurrentValue - LastCurrentValue) > 0.0001` (double
///   precision), clears `bCreatedAndNotModified = false`.
/// - Unconditionally snapshots `LastCurrentValue = CurrentValue`, `LastMinValue = MinValue`, `LastMaxValue = MaxValue`.
fn snapshot_exp_pool_off(vm: &mut Vm, pool: ObjRef) -> Result<(), VmError> {
    let pool_class = vm.space.heap.get(pool)?.class;
    let cur = scalar_float(vm, pool, "CurrentValue", WHAT_APPLY)?;
    let min_v = scalar_float(vm, pool, "MinValue", WHAT_APPLY)?;
    let max_v = scalar_float(vm, pool, "MaxValue", WHAT_APPLY)?;
    let last_cur = scalar_float(vm, pool, "LastCurrentValue", WHAT_APPLY)?;
    let created_unmodified = scalar_bool(vm, pool, "bCreatedAndNotModified", WHAT_APPLY)?;

    let p_created = vm.space.prop(pool_class, "bCreatedAndNotModified").ok_or_else(|| bad(WHAT_APPLY, "pool declares no bCreatedAndNotModified"))?;
    let p_last_cur = vm.space.prop(pool_class, "LastCurrentValue").ok_or_else(|| bad(WHAT_APPLY, "pool declares no LastCurrentValue"))?;
    let p_last_min = vm.space.prop(pool_class, "LastMinValue").ok_or_else(|| bad(WHAT_APPLY, "pool declares no LastMinValue"))?;
    let p_last_max = vm.space.prop(pool_class, "LastMaxValue").ok_or_else(|| bad(WHAT_APPLY, "pool declares no LastMaxValue"))?;
    for (name, p) in [("LastMinValue", p_last_min), ("LastMaxValue", p_last_max)] {
        match vm.space.classes.decl(p) {
            Some(d) if d.array_dim == 1 && matches!(d.kind, PropKind::Float) => {}
            other => return Err(bad(WHAT_APPLY, format!("{name} is declared as {other:?}, not a scalar float"))),
        }
    }

    let clear_created = created_unmodified && (f64::from(cur) - f64::from(last_cur)).abs() > 0.0001;
    if clear_created {
        vm.space
            .heap
            .check_write_in(&vm.space.classes, pool, PropAddr::scalar(p_created), &[], &Value::Bool(false))
            .map_err(|e| bad(WHAT_APPLY, e.to_string()))?;
    }
    for (p, v) in [
        (p_last_cur, Value::Float(cur)),
        (p_last_min, Value::Float(min_v)),
        (p_last_max, Value::Float(max_v)),
    ] {
        vm.space
            .heap
            .check_write_in(&vm.space.classes, pool, PropAddr::scalar(p), &[], &v)
            .map_err(|e| bad(WHAT_APPLY, e.to_string()))?;
    }

    if clear_created {
        vm.space.write(pool, PropAddr::scalar(p_created), Value::Bool(false))?;
    }
    vm.space.write(pool, PropAddr::scalar(p_last_cur), Value::Float(cur))?;
    vm.space.write(pool, PropAddr::scalar(p_last_min), Value::Float(min_v))?;
    vm.space.write(pool, PropAddr::scalar(p_last_max), Value::Float(max_v))?;
    Ok(())
}

/// Preflights the pool snapshot fields on `pool` without writing anything.
fn preflight_snapshot_exp_pool_off(vm: &Vm, pool: ObjRef) -> Result<(), VmError> {
    let pool_class = vm.space.heap.get(pool)?.class;
    let _ = scalar_float(vm, pool, "CurrentValue", WHAT_APPLY)?;
    let _ = scalar_float(vm, pool, "MinValue", WHAT_APPLY)?;
    let _ = scalar_float(vm, pool, "MaxValue", WHAT_APPLY)?;
    let _ = scalar_float(vm, pool, "LastCurrentValue", WHAT_APPLY)?;
    let _ = scalar_bool(vm, pool, "bCreatedAndNotModified", WHAT_APPLY)?;
    for name in ["LastMinValue", "LastMaxValue"] {
        let p = vm.space.prop(pool_class, name).ok_or_else(|| bad(WHAT_APPLY, format!("pool declares no {name}")))?;
        match vm.space.classes.decl(p) {
            Some(d) if d.array_dim == 1 && matches!(d.kind, PropKind::Float) => {}
            other => return Err(bad(WHAT_APPLY, format!("{name} is declared as {other:?}, not a scalar float"))),
        }
    }
    Ok(())
}

/// `ExperienceResourcePool.ApplyExpPointsToExpLevel(bool bCheated)` in `ParityMode::Off`
/// (reconciled #848 @ `081f626` §2.4 step 5; review r1 of #852 MED-4 & LOW-6, UNVERIFIED in game).
pub fn apply_exp_points_to_exp_level_off(vm: &mut Vm, pool: ObjRef, cheated: bool) -> Result<(), VmError> {
    if !is_a(vm, pool, "WillowGame.ExperienceResourcePool")? {
        return Err(bad(WHAT_APPLY, "receiver is not an ExperienceResourcePool"));
    }
    resident(vm, pool)?;
    let Some(def) = scalar_object_opt(vm, pool, "Definition", WHAT_APPLY)? else {
        return Ok(());
    };
    resident(vm, def)?;
    let Some(wpc) = pool_owner_off(vm, pool, WHAT_APPLY)? else {
        return Ok(());
    };
    if !is_a(vm, wpc, "WillowGame.WillowPlayerController")? {
        return Ok(());
    }
    resident(vm, wpc)?;
    let Some(pri) = scalar_object_opt(vm, wpc, "PlayerReplicationInfo", WHAT_APPLY)? else {
        return Ok(());
    };
    if !is_a(vm, pri, "WillowGame.WillowPlayerReplicationInfo")? {
        return Ok(());
    }
    resident(vm, pri)?;
    // Fitted guard (reconciled #848 §2.4 step 5, UNVERIFIED (fitted)): requires WPC.PlayerClass != None.
    let Some(pclass) = scalar_object_opt(vm, wpc, "PlayerClass", WHAT_APPLY)? else {
        return Ok(());
    };
    resident(vm, pclass)?;

    // Write-free preflight of all required pool, controller, and PRI fields before any mutation.
    preflight_snapshot_exp_pool_off(vm, pool)?;
    // Fitted guard flag (reconciled #848 §2.4 step 5, UNVERIFIED (fitted)): WillowPlayerController.bSuppressCoopLevelUpDing.
    let suppress_before = scalar_bool(vm, wpc, "bSuppressCoopLevelUpDing", WHAT_APPLY)?;
    let wpc_class_pre = vm.space.heap.get(wpc)?.class;
    let p_suppress = vm
        .space
        .prop(wpc_class_pre, "bSuppressCoopLevelUpDing")
        .ok_or_else(|| bad(WHAT_APPLY, "WPC declares no bSuppressCoopLevelUpDing"))?;
    vm.space
        .heap
        .check_write_in(&vm.space.classes, wpc, PropAddr::scalar(p_suppress), &[], &Value::Bool(false))
        .map_err(|e| bad(WHAT_APPLY, e.to_string()))?;
    let _ = scalar_int(vm, pri, "LevelUpCount", WHAT_APPLY)?;

    let current = scalar_float(vm, pool, "CurrentValue", WHAT_APPLY)?;
    let next_at = scalar_int(vm, pri, "ExpPointsNextLevelAt", WHAT_APPLY)?;
    let exp_level = scalar_int(vm, pri, "ExpLevel", WHAT_APPLY)?;
    let max_level = get_max_exp_level_off(vm, wpc)?;

    if (next_at as f32) <= current {
        if next_at >= 1 && exp_level < max_level {
            require_headless_presentation(vm)?;
            let wpc_obj = vm.space.heap.get(wpc)?;
            let (wpc_class, wpc_state) = (wpc_obj.class, wpc_obj.state);
            match vm.find_loaded_method(wpc_class, "ExpLevelUp", wpc_state) {
                Some(Some(f)) => vm.check_call(f, vec![Value::Bool(cheated)])?,
                Some(None) => return Err(bad(WHAT_APPLY, "WillowPlayerController has no ExpLevelUp method")),
                None => {
                    return Err(NotYet::not_read(
                        format!("{WHAT_APPLY}: class code for WillowPlayerController.ExpLevelUp is not loaded"),
                        RECORD_OFF,
                    )
                    .into());
                }
            }
            let pri_class = vm.space.heap.get(pri)?.class;
            let p_lvl_cnt = vm
                .space
                .prop(pri_class, "LevelUpCount")
                .ok_or_else(|| bad(WHAT_APPLY, "PRI declares no LevelUpCount"))?;
            let count = scalar_int(vm, pri, "LevelUpCount", WHAT_APPLY)?;
            if !suppress_before {
                let next_count = count
                    .checked_add(1)
                    .ok_or_else(|| bad(WHAT_APPLY, "PRI.LevelUpCount overflow"))?;
                vm.space
                    .heap
                    .check_write_in(&vm.space.classes, pri, PropAddr::scalar(p_lvl_cnt), &[], &Value::Int(next_count))
                    .map_err(|e| bad(WHAT_APPLY, e.to_string()))?;
            }
        }
        let before = ow_world::pools::Counters::read(vm);
        let committed: Result<(), VmError> = (|| {
            let mut did_level_up = false;
            let bound = usize::try_from(max_level.max(0)).unwrap_or(0).saturating_add(1);
            for _ in 0..bound {
                let cur_next = scalar_int(vm, pri, "ExpPointsNextLevelAt", WHAT_APPLY)?;
                let cur_level = scalar_int(vm, pri, "ExpLevel", WHAT_APPLY)?;
                let cur_val = scalar_float(vm, pool, "CurrentValue", WHAT_APPLY)?;
                if (cur_next as f32) > cur_val || cur_next < 1 || cur_level >= max_level {
                    break;
                }
                let wpc_obj = vm.space.heap.get(wpc)?;
                let (wpc_class, wpc_state) = (wpc_obj.class, wpc_obj.state);
                let f = match vm.find_loaded_method(wpc_class, "ExpLevelUp", wpc_state) {
                    Some(Some(f)) => f,
                    Some(None) => return Err(bad(WHAT_APPLY, "WillowPlayerController has no ExpLevelUp method")),
                    None => {
                        return Err(NotYet::not_read(
                            format!("{WHAT_APPLY}: class code for WillowPlayerController.ExpLevelUp is not loaded"),
                            RECORD_OFF,
                        )
                        .into());
                    }
                };
                vm.call(f, Some(wpc), vec![Value::Bool(cheated)])?;
                // UNVERIFIED (fitted): WillowPlayerController.bSuppressCoopLevelUpDing suppresses LevelUpCount / ding.
                let suppress = scalar_bool(vm, wpc, "bSuppressCoopLevelUpDing", WHAT_APPLY)?;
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
                let p = vm
                    .space
                    .prop(pri_class, "LevelUpCount")
                    .ok_or_else(|| bad(WHAT_APPLY, "PRI declares no LevelUpCount"))?;
                let count = scalar_int(vm, pri, "LevelUpCount", WHAT_APPLY)?;
                let next_count = count
                    .checked_add(1)
                    .ok_or_else(|| bad(WHAT_APPLY, "PRI.LevelUpCount overflow"))?;
                vm.space.write(pri, PropAddr::scalar(p), Value::Int(next_count))?;
                vm.log.push(HEADLESS_LEVEL_REPLICATION_LINE.into());
            } else {
                // Reconciled #848 §2.4 step 5: cap/non-positive stop on entry or all-suppressed loop clears
                // WPC.bSuppressCoopLevelUpDing = false before running the pool snapshot tail.
                vm.space.write(wpc, PropAddr::scalar(p_suppress), Value::Bool(false))?;
            }
            // LOW-6 & MED-4: Pool snapshot tail runs unconditionally (even when did_level_up == false), never writing MaxValue.
            snapshot_exp_pool_off(vm, pool)?;
            Ok(())
        })();
        committed.map_err(|e| ow_world::pools::after_counted_writes(vm, before, e))?;
    } else {
        // Clear fitted suppress flag (UNVERIFIED (fitted)), then run the pool snapshot tail.
        let before = ow_world::pools::Counters::read(vm);
        vm.space.write(wpc, PropAddr::scalar(p_suppress), Value::Bool(false))?;
        snapshot_exp_pool_off(vm, pool).map_err(|e| ow_world::pools::after_counted_writes(vm, before, e))?;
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
        other => Err(bad(what, format!("Exp holds {}, not an int", other.kind_name()))),
    }
}

fn parse_u8_req(c: &NativeCall<'_>, i: usize, what: &str, name: &str) -> Result<u8, VmError> {
    if !c.has(i) {
        return Err(bad(what, format!("missing argument {i} ({name})")));
    }
    match c.arg(i)? {
        Value::Byte(b) => Ok(*b),
        Value::Int(v) => u8::try_from(*v).map_err(|_| bad(what, format!("{name} ({v}) out of byte range"))),
        other => Err(bad(what, format!("{name} holds {}, not a byte", other.kind_name()))),
    }
}

fn parse_u8_opt_arg(c: &NativeCall<'_>, i: usize, what: &str, name: &str) -> Result<Option<u8>, VmError> {
    if !c.has(i) {
        return Ok(None);
    }
    match c.arg(i)? {
        Value::None => Ok(None),
        Value::Byte(b) => Ok(Some(*b)),
        Value::Int(v) => u8::try_from(*v)
            .map(Some)
            .map_err(|_| bad(what, format!("{name} ({v}) out of byte range"))),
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
            // MED-3: Do NOT invoke IBalancedActor.GetExpLevel() here just for logging; AwardCombatExperienceToParty
            // populates killed_level when it evaluates IBalancedActor.GetExpLevel().
            with_state(vm, |s| {
                s.kills.push(Kill { killed, killed_level: 0, award, credits: Vec::new() });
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

    // Off-only single owner for all five progression natives + true native presentation stand-ins (review r1 of #852,
    // MED-2 & LOW-9). `ParityMode::Reference` binds none of these.
    if vm.parity == ParityMode::Off {
        if vm.service::<OffXpProgression>().is_none() {
            vm.add_service(OffXpProgression::default())?;
        }
        bind_fn(vm, EXP_EARN, |c| {
            let wpc = c.this.ok_or_else(|| bad(WHAT_EARN, "called without a WillowPlayerController"))?;
            let exp = parse_exp_arg(c, 0, WHAT_EARN)?;
            let source = parse_u8_req(c, 1, WHAT_EARN, "Source")?;
            let exp_type = parse_u8_opt_arg(c, 2, WHAT_EARN, "ExpType")?;
            exp_earn_off(c.vm, wpc, exp, source, exp_type)?;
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
        bind_fn(vm, GET_EXP_POINTS, |c| {
            let wpc = c.this.ok_or_else(|| bad(WHAT_PTS, "called without a WillowPlayerController"))?;
            Ok(Value::Int(get_exp_points_off(c.vm, wpc)?))
        })?;
        bind_fn(vm, APPLY_EXP_TO_LEVEL, |c| {
            let pool = c.this.ok_or_else(|| bad(WHAT_APPLY, "called without an ExperienceResourcePool"))?;
            let cheated = parse_bool_opt(c, 0, false, WHAT_APPLY, "bCheated")?;
            apply_exp_points_to_exp_level_off(c.vm, pool, cheated)?;
            Ok(Value::None)
        })?;
        // True native presentation/telemetry hooks only (LOW-9: BroadcastLocalizedMessage, ClientOnExpLevelChange, and
        // SetNeedsUpdateOnlineGameSettings are UnrealScript in Engine.upk / WillowGame.upk).
        bind_headless_presentation_noop(vm, RECORD_POINTS_EARNED, HEADLESS_LEVIATHAN_XP_LINE)?;
        bind_headless_presentation_noop(vm, RECORD_PLAYER_LEVEL_EVENT, HEADLESS_LEVIATHAN_LEVEL_LINE)?;
        bind_headless_presentation_noop(vm, UPDATE_LCD_EXP, HEADLESS_LCD_EXP_LINE)?;
    }

    Ok(())
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "xp_tests.rs"]
mod off_tests;
