//! Owner: lane IMPL-LINKS-3-4-TAIL (decision 2026-11-26-NNN). The natives links 3 and 4 meet past their spawns, in
//! `ParityMode::Off`. AI-assisted (Claude Code).
//!
//! **Clean room.** Implemented from `docs/verification/NATIVE_LINKS_3_4_TAIL.md` (#812),
//! `docs/verification/NATIVE_SET_DEFAULT_PHYSICS_AND_SPAWN_BALANCE.md` section 4.2, and
//! `docs/verification/NATIVE_COMBAT_MUSIC_KILL_BOOKKEEPING_AND_OPINION.md` section 3 (decision `2026-12-05-04`, with
//! Approved Hub Ruling R2 extending `2026-12-04-05`); this lane did not read the executable. **Every rule is
//! UNVERIFIED in the running game.** Reference binds nothing. Each field is read with its declared kind and
//! `array_dim == 1`, else `VmError::Script`; each object read must be resident, else `NotRead`.
//!
//! - **The plain reads** (section 4.2, the note's rows 1 and 2): `DamagePipeline.GetBarrelSourceTime` and
//!   `GetPlantSourceTime` (the pipeline's floats), `GetCanInflictFriendlyFire` (its `bCanHitFriendly`),
//!   `Pawn.IsUsingWalkingPhysics` (`Physics` is `PHYS_Walking` or `PHYS_NavMeshWalking`, by the enum's names) and
//!   `SpecialMoveComponent.IsPlayingAny` (its `CurrentSMData.SMD` set).
//! - **`BaseBalanceDefinition.GetDisplayNameAtGrade(GradeIndex)`** (section 5; extended by sections 3.1-3.2):
//!   - `Engine.BaseBalanceDefinition` and the 5 inventory/weapon/item/class-mod balance subclasses: pure-virtual log +
//!     `""`;
//!   - `WillowGame.InteractiveObjectBalanceDefinition`: `Grades[GradeIndex].GradeModifiers.DisplayName` when in range
//!     and non-empty, else `DefaultDisplayName`;
//!   - `WillowGame.VehicleBalanceDefinition`: `Grades[GradeIndex].GradeModifiers.DisplayName` when in range, else `""`;
//!   - `WillowGame.AIPawnBalanceDefinition`: ignores `GradeIndex`; at playthrough `>= 2` queries playthrough-2 balance
//!     modifier `NewAIPawnNamesForThisPlayThrough`, caches case-insensitive `PathName()` match in
//!     `FixupAIPawnNameIndex` / `HasLookedUpFixupIndex`, returns matched non-empty `DisplayName`, else falls through to
//!     `PlayThroughs[min(playthrough, len - 1)].DisplayName`;
//!   - any unknown subclass outside the 8: [`OTHER_BALANCE`] (`NotRead`).
//! - **`WillowPlayerController.NotifyKilledEnemy(EnemyName)`** (section 6; extended by section 3.3 and Approved Hub
//!   Ruling R2): validates declarations first; returns early when `PlayerStats == None`, `WorldInfo == None`, or no
//!   globals object; refuses [`DEFINITION_COLD`] when `TheGlobalsDefinition` is absent/unloaded; refuses
//!   [`PLAYER_STATS_STORAGE`] (`NotPorted`) when `PlayerStats` does not model `StatProperties`; otherwise executes
//!   Stage 1 (action-skill kill stat `STAT_PLAYER_KILLS_ACTION_SKILL` + `AUT_ActionSkillKill` achievements), Stage 2
//!   (`RecentKillHistory` prepend & 25-cap + `CurrKillingSpree` + `STAT_PLAYER_KILLS_HIGHEST_SPREE` high-water mark),
//!   and Stage 3 (`AUT_SpeedyKills` `Count-EnemyName` timed multi-kill scan), routing `ClientUnlockAchievement` through
//!   [`crate::bleed_natives::HeadlessPresentation`] (Approved Hub Ruling R2).
//! - **`WillowPawn.IsActionSkillRunning()`** (section 7): `MyActionSkill` is not None.
//! - **`WillowDialogGlobalsDefinition.Get()`** (section 8): the world's globals object, its `TheGlobalsDefinition`, that
//!   definition's `Dialog`, as a `WillowDialogGlobalsDefinition`; any link None, or another class, None. Each object
//!   resident, else `NotRead`. One owner binds the native (review r1 of #822, item 8): [`register`] binds it where no
//!   other owner bound it first, and the mission bridge routes its own body through [`route_dialog_globals`] in
//!   either order. The mission body, when routed, answers; else the combat world's rule (Off only).

use ow_core::{NotYet, ParityMode};
use ow_object::ids::{ObjRef, PropAddr, PropId, StructId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::Vm;
use ow_vm::error::VmError;

use crate::combat_music::{bad, check_not_skipped, is_a, member, object, path, read, this};
use crate::hit::bind_fn;

/// The record of the rules.
pub const RECORD: &str = "docs/verification/NATIVE_LINKS_3_4_TAIL.md";
/// The follow-up analyst record closing the balance-name and kill-bookkeeping gaps (decision `2026-12-05-04`).
pub const RECORD_GAPS: &str = "docs/verification/NATIVE_COMBAT_MUSIC_KILL_BOOKKEEPING_AND_OPINION.md";
/// The record of the plain reads.
pub const RECORD_READS: &str = "docs/verification/NATIVE_SET_DEFAULT_PHYSICS_AND_SPAWN_BALANCE.md (section 4.2)";
pub const NAME_FIXUP: &str = "GetDisplayNameAtGrade: the playthrough name fixup";
pub const OTHER_BALANCE: &str = "GetDisplayNameAtGrade: the virtual of a balance class other than AIPawnBalanceDefinition";
pub const KILL_BOOKKEEPING: &str = "NotifyKilledEnemy: the player stats' kill bookkeeping";
pub const PLAYER_STATS_STORAGE: &str =
    "NotifyKilledEnemy: PlayerStats does not declare StatProperties (native stat storage not modelled)";
pub const ACHIEVEMENT_UNLOCK_NOT_PORTED: &str =
    "WillowPlayerController.ClientUnlockAchievement: online achievement subsystem";
pub const DEFINITION_COLD: &str =
    "the globals definition: not loaded (None is its first load, a handle its lazy load; a load is a write)";

/// Diagnostic line emitted for `ClientUnlockAchievement` under `HeadlessPresentation` (Approved Hub Ruling R2).
pub fn achievement_headless_line(achievement_id: u8) -> String {
    format!(
        "headless presentation: WillowPlayerController.ClientUnlockAchievement({achievement_id}) skipped \
         (Approved Hub Ruling R2, decision 2026-12-05-04; UNVERIFIED)"
    )
}

/// Stat names updated by `WillowPlayerController.NotifyKilledEnemy` (section 3.3; UNVERIFIED).
pub const STAT_ACTION_SKILL_KILLS: &str = "STAT_PLAYER_KILLS_ACTION_SKILL";
pub const STAT_HIGHEST_SPREE: &str = "STAT_PLAYER_KILLS_HIGHEST_SPREE";
/// `WillowGame.AchievementUtility.EAchievementUnlockType` values (section 3.3; cooked package enum).
pub const AUT_ACTION_SKILL_KILL: u8 = 7;
pub const AUT_SPEEDY_KILLS: u8 = 10;
/// `RecentKillHistory` ring cap in `WillowPlayerController.NotifyKilledEnemy` (section 3.3; UNVERIFIED).
pub const RECENT_KILL_HISTORY_CAP: usize = 25;

pub const BARREL_SOURCE_TIME: [&str; 2] =
    ["Engine.DamagePipeline.GetBarrelSourceTime", "WillowGame.WillowDamagePipeline.GetBarrelSourceTime"];
pub const PLANT_SOURCE_TIME: [&str; 2] =
    ["Engine.DamagePipeline.GetPlantSourceTime", "WillowGame.WillowDamagePipeline.GetPlantSourceTime"];
pub const CAN_INFLICT_FRIENDLY_FIRE: [&str; 2] =
    ["Engine.DamagePipeline.GetCanInflictFriendlyFire", "WillowGame.WillowDamagePipeline.GetCanInflictFriendlyFire"];
pub const IS_USING_WALKING_PHYSICS: &str = "Engine.Pawn.IsUsingWalkingPhysics";
pub const IS_PLAYING_ANY: [&str; 2] =
    ["GearboxFramework.SpecialMoveComponent.IsPlayingAny", "WillowGame.SpecialMoveComponent.IsPlayingAny"];
pub const GET_DISPLAY_NAME: [&str; 2] = [
    "Engine.BaseBalanceDefinition.GetDisplayNameAtGrade",
    "WillowGame.AIPawnBalanceDefinition.GetDisplayNameAtGrade",
];
pub const EXTRA_DISPLAY_NAME_PATHS: [&str; 2] = [
    "WillowGame.InteractiveObjectBalanceDefinition.GetDisplayNameAtGrade",
    "WillowGame.VehicleBalanceDefinition.GetDisplayNameAtGrade",
];
pub const NOTIFY_KILLED_ENEMY: &str = "WillowGame.WillowPlayerController.NotifyKilledEnemy";
pub const IS_ACTION_SKILL_RUNNING: &str = "WillowGame.WillowPawn.IsActionSkillRunning";
pub const DIALOG_GLOBALS_GET: &str = "WillowGame.WillowDialogGlobalsDefinition.Get";

/// `o` usable without a load: an unloaded or failed handle, or an object short of its slots, is `NotRead` naming it.
pub(crate) fn resident(vm: &Vm, o: ObjRef) -> Result<(), VmError> {
    let x = vm.space.heap.get(o)?;
    let short = vm
        .space
        .classes
        .get_layout(x.class)
        .is_none_or(|l| !l.is_defined() || x.slots.len() < l.slot_count() as usize);
    if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || short {
        let name = vm.defs.handle_path(o).unwrap_or_else(|| path(vm, o));
        return Err(NotYet::not_read(format!("{name}: an object the store has not loaded (a load is a write)"), RECORD).into());
    }
    Ok(())
}

pub(crate) fn float(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<f32, VmError> {
    match read(vm, o, name, what)? {
        (Value::Float(f), PropKind::Float) => Ok(f),
        (_, kind) => Err(bad(what, format!("{name} is declared as {kind:?}, not a float"))),
    }
}

pub(crate) fn boolean(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<bool, VmError> {
    match read(vm, o, name, what)? {
        (Value::Bool(b), PropKind::Bool) => Ok(b),
        (_, kind) => Err(bad(what, format!("{name} is declared as {kind:?}, not a bool"))),
    }
}

/// `x` when it is finite, else `VmError::Script` naming it (review r1 of #822, item 5): a NaN or an infinity read or
/// computed is a data error, so it never reaches a comparison or a write.
pub(crate) fn finite(what: &str, name: &str, x: f32) -> Result<f32, VmError> {
    if x.is_finite() {
        Ok(x)
    } else {
        Err(bad(what, format!("{name} is not finite ({x})")))
    }
}

// --- The plain reads ------------------------------------------------------------------------------------------------

fn walking(vm: &Vm, pawn: ObjRef) -> Result<bool, VmError> {
    const WHAT: &str = "Pawn.IsUsingWalkingPhysics";
    let (value, _) = read(vm, pawn, "Physics", WHAT)?;
    let Value::Byte(now) = value else { return Err(bad(WHAT, "Physics does not hold a byte")) };
    let walk = crate::default_physics::physics_mode(vm, pawn, "PHYS_Walking")?;
    let nav = crate::default_physics::physics_mode(vm, pawn, "PHYS_NavMeshWalking")?;
    Ok(now == walk || now == nav)
}

fn playing_any(vm: &Vm, component: ObjRef) -> Result<bool, VmError> {
    const WHAT: &str = "SpecialMoveComponent.IsPlayingAny";
    let (data, kind) = read(vm, component, "CurrentSMData", WHAT)?;
    if !matches!(kind, PropKind::Struct(_)) {
        return Err(bad(WHAT, "CurrentSMData is not declared as a struct"));
    }
    match member(vm, &data, "SMD", WHAT)? {
        (Value::Object(o), PropKind::Object { .. }) => Ok(o.is_some()),
        _ => Err(bad(WHAT, "CurrentSMData.SMD is not declared as an object")),
    }
}

// --- GetDisplayNameAtGrade ------------------------------------------------------------------------------------------

/// The getter's own playthrough source (section 5, step 2): no globals object -1; else the world info's `GRI` as a
/// `WillowGameReplicationInfo`: absent (or no world info) 0, else its `CurrentPlaythrough`, a negative value -1. Not
/// yet capped. Reads only.
pub fn display_playthrough(vm: &Vm) -> Result<i32, VmError> {
    const WHAT: &str = "AIPawnBalanceDefinition.GetDisplayNameAtGrade";
    let globals = match vm.service::<ow_world::query::WorldQuery>() {
        Some(q) => q.try_borrow().map_err(|_| VmError::ServiceBorrowed("WorldQuery"))?.globals(),
        None => None,
    };
    if globals.is_none() {
        return Ok(-1);
    }
    let info = match vm.service::<ow_world::actors::Actors>() {
        Some(a) => a.try_borrow().map_err(|_| VmError::ServiceBorrowed("Actors"))?.world_info(),
        None => None,
    };
    let Some(info) = info else { return Ok(0) };
    resident(vm, info)?;
    let Some(gri) = object(vm, info, "GRI", WHAT)? else { return Ok(0) };
    if !is_a(vm, gri, "WillowGame.WillowGameReplicationInfo")? {
        return Ok(0);
    }
    resident(vm, gri)?;
    let playthrough = match read(vm, gri, "CurrentPlaythrough", WHAT)? {
        (Value::Int(i), PropKind::Int) => i,
        _ => return Err(bad(WHAT, "CurrentPlaythrough is not declared as an int")),
    };
    Ok(playthrough.max(-1))
}

fn marks(vm: &Vm) -> (u64, u64, u64, u64) {
    (
        vm.space.heap.committed_writes(),
        vm.rng.draws(),
        vm.defs.load_transitions(),
        vm.class_code_loads(),
    )
}

/// Validates a scalar property declaration (`array_dim == 1`) and returns `(PropId, Value, PropKind)`.
fn scalar_read(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, Value, PropKind), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| bad(what, format!("{} declares no {name}", path(vm, o))))?;
    let decl = vm.space.classes.decl(p).ok_or_else(|| bad(what, format!("{name} undeclared")))?;
    if decl.array_dim != 1 {
        return Err(bad(what, format!("{name} has array_dim {}, expected 1", decl.array_dim)));
    }
    check_not_skipped(vm, o, p, name, what)?;
    Ok((p, vm.space.read(o, PropAddr::scalar(p))?.clone(), decl.kind.clone()))
}

fn scalar_object(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<ObjRef>, VmError> {
    match scalar_read(vm, o, name, what)? {
        (_, Value::Object(x), PropKind::Object { .. }) => Ok(x),
        _ => Err(bad(what, format!("{name} is not declared as a scalar object"))),
    }
}

fn scalar_int(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, i32), VmError> {
    match scalar_read(vm, o, name, what)? {
        (p, Value::Int(i), PropKind::Int) => Ok((p, i)),
        _ => Err(bad(what, format!("{name} is not declared as a scalar int"))),
    }
}

fn scalar_byte(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, u8), VmError> {
    match scalar_read(vm, o, name, what)? {
        (p, Value::Byte(b), PropKind::Byte { .. }) => Ok((p, b)),
        _ => Err(bad(what, format!("{name} is not declared as a scalar byte"))),
    }
}

fn scalar_str(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<String, VmError> {
    match scalar_read(vm, o, name, what)? {
        (_, Value::Str(s), PropKind::Str) => Ok(s.to_string()),
        _ => Err(bad(what, format!("{name} is not declared as a scalar string"))),
    }
}

fn scalar_float(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<f32, VmError> {
    match scalar_read(vm, o, name, what)? {
        (_, Value::Float(f), PropKind::Float) => finite(what, name, f),
        _ => Err(bad(what, format!("{name} is not declared as a scalar float"))),
    }
}

/// Validates a struct field with `array_dim == 1` and returns `(field_index, Value, PropKind)`.
fn struct_member(vm: &Vm, v: &Value, name: &str, what: &str) -> Result<(usize, Value, PropKind), VmError> {
    let s = v.as_struct().ok_or_else(|| bad(what, format!("a {name} holder is not a struct")))?;
    let id = vm.space.names.find(name).ok_or_else(|| bad(what, format!("the struct declares no {name}")))?;
    let (i, d) = vm
        .space
        .classes
        .struct_layout(s.ty)
        .and_then(|l| l.field(id).map(|(i, d)| (i, d.clone())))
        .ok_or_else(|| bad(what, format!("the struct declares no {name}")))?;
    if d.array_dim != 1 {
        return Err(bad(what, format!("struct field {name} has array_dim {}, expected 1", d.array_dim)));
    }
    let val = s.fields.get(i as usize).cloned().ok_or_else(|| bad(what, format!("no {name} slot")))?;
    Ok((i as usize, val, d.kind))
}

fn struct_field_decl(vm: &Vm, ty: StructId, name: &str, what: &str) -> Result<(usize, PropKind), VmError> {
    let id = vm.space.names.find(name).ok_or_else(|| bad(what, format!("struct declares no {name}")))?;
    let (i, d) = vm
        .space
        .classes
        .struct_layout(ty)
        .and_then(|l| l.field(id).map(|(i, d)| (i, d.clone())))
        .ok_or_else(|| bad(what, format!("struct declares no {name}")))?;
    if d.array_dim != 1 {
        return Err(bad(what, format!("struct field {name} has array_dim {}, expected 1", d.array_dim)));
    }
    Ok((i as usize, d.kind))
}

/// The five inventory/weapon/item/class-mod balance subclasses that inherit `BaseBalanceDefinition`'s pure-virtual log
/// and empty-string return (section 3.1; UNVERIFIED).
const PURE_VIRTUAL_BALANCE_CLASSES: [&str; 5] = [
    "WillowGame.InventoryBalanceDefinition",
    "WillowGame.WeaponBalanceDefinition",
    "WillowGame.MissionWeaponBalanceDefinition",
    "WillowGame.ItemBalanceDefinition",
    "WillowGame.ClassModBalanceDefinition",
];

/// Reads `Grades[grade_index].GradeModifiers.DisplayName` on a `Grades`-bearing balance definition.
fn grade_modifiers_display_name(vm: &Vm, balance: ObjRef, grade_index: i32, what: &str) -> Result<Option<String>, VmError> {
    let (list, grade_ty) = match scalar_read(vm, balance, "Grades", what)? {
        (_, Value::Array(items), PropKind::Array(inner)) => match *inner {
            PropKind::Struct(ty) => (items, ty),
            other => return Err(bad(what, format!("Grades holds {other:?}, not a struct"))),
        },
        (_, _, kind) => return Err(bad(what, format!("Grades is declared as {kind:?}, not an array of structs"))),
    };
    let (_, mod_kind) = struct_field_decl(vm, grade_ty, "GradeModifiers", what)?;
    let mod_ty = match mod_kind {
        PropKind::Struct(ty) => ty,
        _ => return Err(bad(what, "GradeModifiers is not declared as a struct")),
    };
    let (_, disp_kind) = struct_field_decl(vm, mod_ty, "DisplayName", what)?;
    if !matches!(disp_kind, PropKind::Str) {
        return Err(bad(what, "GradeModifiers.DisplayName is not declared as a scalar string"));
    }
    let Some(entry) = usize::try_from(grade_index).ok().and_then(|i| list.get(i)) else {
        return Ok(None);
    };
    let (_, modifiers, _) = struct_member(vm, entry, "GradeModifiers", what)?;
    match struct_member(vm, &modifiers, "DisplayName", what)? {
        (_, Value::Str(s), PropKind::Str) => Ok(Some(s.to_string())),
        _ => Err(bad(what, "GradeModifiers.DisplayName is not declared as a scalar string")),
    }
}

/// Resolves `BalanceModifierDefinition.GetNewAIPawnNamesForThisPlayThrough()` for playthrough `>= 2` (section 3.2):
/// returns playthrough-2 modifier's `NewAIPawnNamesForThisPlayThrough` when present, else `None`. Reads only.
fn playthrough_three_fixup_def(vm: &Vm, what: &str) -> Result<Option<ObjRef>, VmError> {
    let Some(globals) = world_globals(vm)? else { return Ok(None) };
    resident(vm, globals)?;
    let g_class = vm.space.heap.get(globals)?.class;
    if vm.space.prop(g_class, "PlayThroughBasedBalanceModifiers").is_none() {
        return Ok(None);
    }
    let mods = match scalar_read(vm, globals, "PlayThroughBasedBalanceModifiers", what)? {
        (_, Value::Array(items), PropKind::Array(inner)) if matches!(*inner, PropKind::Object { .. }) => items,
        (_, _, kind) => {
            return Err(bad(what, format!("PlayThroughBasedBalanceModifiers is declared as {kind:?}, not an array of objects")));
        }
    };
    let Some(Value::Object(Some(modifier))) = mods.get(2) else {
        return Ok(None);
    };
    resident(vm, *modifier)?;
    let Some(fixup) = scalar_object(vm, *modifier, "NewAIPawnNamesForThisPlayThrough", what)? else {
        return Ok(None);
    };
    resident(vm, fixup)?;
    Ok(Some(fixup))
}

/// `GetDisplayNameAtGrade(GradeIndex)` on `balance` (sections 3.1-3.2; UNVERIFIED).
pub fn display_name_at_grade(vm: &mut Vm, balance: ObjRef, grade_index: i32) -> Result<String, VmError> {
    const WHAT: &str = "BaseBalanceDefinition.GetDisplayNameAtGrade";
    resident(vm, balance)?;
    if is_a(vm, balance, "WillowGame.InteractiveObjectBalanceDefinition")? {
        let default_name = scalar_str(vm, balance, "DefaultDisplayName", WHAT)?;
        return match grade_modifiers_display_name(vm, balance, grade_index, WHAT)? {
            Some(name) if !name.is_empty() => Ok(name),
            _ => Ok(default_name),
        };
    }
    if is_a(vm, balance, "WillowGame.VehicleBalanceDefinition")? {
        return Ok(grade_modifiers_display_name(vm, balance, grade_index, WHAT)?.unwrap_or_default());
    }
    if !is_a(vm, balance, "WillowGame.AIPawnBalanceDefinition")? {
        let class = vm.space.heap.get(balance)?.class;
        let is_base = vm.space.classes.by_path("Engine.BaseBalanceDefinition") == Some(class);
        let mut is_pure_virtual = is_base;
        if !is_pure_virtual {
            for cls in PURE_VIRTUAL_BALANCE_CLASSES {
                if is_a(vm, balance, cls)? {
                    is_pure_virtual = true;
                    break;
                }
            }
        }
        if is_pure_virtual {
            vm.log.push(format!("{WHAT}: pure virtual not implemented (an empty string)"));
            return Ok(String::new());
        }
        return Err(NotYet::not_read(format!("{OTHER_BALANCE} ({})", path(vm, balance)), RECORD).into());
    }
    // The list first, declared, so a mistyped one is a data error whatever the playthrough.
    let list = match scalar_read(vm, balance, "PlayThroughs", WHAT)? {
        (_, Value::Array(items), PropKind::Array(inner)) if matches!(*inner, PropKind::Struct(_)) => items,
        (_, _, kind) => return Err(bad(WHAT, format!("PlayThroughs is declared as {kind:?}, not an array of structs"))),
    };
    let playthrough = display_playthrough(vm)?;
    // Preflight the fallback PlayThroughs entry BEFORE any cache write so a malformed fallback never fails post-write.
    let index = playthrough.min(i32::try_from(list.len()).unwrap_or(i32::MAX) - 1);
    let fallback_name = match usize::try_from(index).ok().and_then(|i| list.get(i)) {
        Some(entry) => match struct_member(vm, entry, "DisplayName", WHAT)? {
            (_, Value::Str(s), PropKind::Str) => s.to_string(),
            _ => return Err(bad(WHAT, "DisplayName is not declared as a scalar string")),
        },
        None => String::new(),
    };
    if playthrough >= 2
        && let Some(fixup) = playthrough_three_fixup_def(vm, WHAT)?
    {
        // Preflight all fixup declarations BEFORE any write to balance.
        let (p_looked_up, looked_up) = scalar_byte(vm, balance, "HasLookedUpFixupIndex", WHAT)?;
        let (p_fixup_idx, cached_idx) = scalar_int(vm, balance, "FixupAIPawnNameIndex", WHAT)?;
        let entries = match scalar_read(vm, fixup, "PlayThroughThree", WHAT)? {
            (_, Value::Array(items), PropKind::Array(inner)) if matches!(*inner, PropKind::Struct(_)) => items,
            (_, _, kind) => {
                return Err(bad(WHAT, format!("PlayThroughThree is declared as {kind:?}, not an array of structs")));
            }
        };
        let mut parsed: Vec<(String, String)> = Vec::with_capacity(entries.len());
        for e in entries.iter() {
            let full_name = match struct_member(vm, e, "AIPawnBalanceDefinitionFullObjectName", WHAT)? {
                (_, Value::Str(s), PropKind::Str) => s.to_string(),
                _ => return Err(bad(WHAT, "AIPawnBalanceDefinitionFullObjectName is not declared as a scalar string")),
            };
            let disp = match struct_member(vm, e, "DisplayName", WHAT)? {
                (_, Value::Str(s), PropKind::Str) => s.to_string(),
                _ => return Err(bad(WHAT, "PlayThroughThree.DisplayName is not declared as a scalar string")),
            };
            parsed.push((full_name, disp));
        }
        let idx = if looked_up == 0 {
            let my_path = ow_vm::path_name::path_name(vm, balance)?;
            let matched = parsed
                .iter()
                .position(|(full, _)| full.eq_ignore_ascii_case(&my_path))
                .and_then(|i| i32::try_from(i).ok())
                .unwrap_or(-1);
            let entry = marks(vm);
            let commit = (|| -> Result<(), VmError> {
                vm.space.write(balance, PropAddr::scalar(p_fixup_idx), Value::Int(matched))?;
                vm.space.write(balance, PropAddr::scalar(p_looked_up), Value::Byte(1))?;
                Ok(())
            })();
            match commit {
                Ok(()) => matched,
                Err(e) if marks(vm) != entry => return Err(ow_world::pools::after_partial_writes(e)),
                Err(e) => return Err(e),
            }
        } else {
            cached_idx
        };
        if let Some((_, disp)) = usize::try_from(idx).ok().and_then(|i| parsed.get(i))
            && !disp.is_empty()
        {
            return Ok(disp.clone());
        }
    }
    Ok(fallback_name)
}

/// `GetDisplayNameAtGrade(0)` on `balance` (compatibility wrapper over [`display_name_at_grade`]).
pub fn display_name(vm: &mut Vm, balance: ObjRef) -> Result<String, VmError> {
    display_name_at_grade(vm, balance, 0)
}

// --- NotifyKilledEnemy ----------------------------------------------------------------------------------------------

/// The world's globals object (the world query's), None when it has none. Reads only.
fn world_globals(vm: &Vm) -> Result<Option<ObjRef>, VmError> {
    match vm.service::<ow_world::query::WorldQuery>() {
        Some(q) => Ok(q.try_borrow().map_err(|_| VmError::ServiceBorrowed("WorldQuery"))?.globals()),
        None => Ok(None),
    }
}

/// Validated `WillowBaseStats.StatProperties` layout on `PlayerStats`.
struct StatStorageSchema {
    prop: PropId,
    entry_ty: StructId,
    id_idx: usize,
    data_idx: usize,
    data_ty: StructId,
    value1_idx: usize,
    type_idx: Option<usize>,
    entries: Vec<Value>,
}

fn read_stat_storage_schema(vm: &Vm, stats: ObjRef, what: &str) -> Result<StatStorageSchema, VmError> {
    let class = vm.space.heap.get(stats)?.class;
    let Some(prop) = vm.space.prop(class, "StatProperties") else {
        return Err(NotYet::not_ported(PLAYER_STATS_STORAGE, RECORD_GAPS).into());
    };
    let decl = vm.space.classes.decl(prop).ok_or_else(|| bad(what, "StatProperties undeclared"))?;
    if decl.array_dim != 1 {
        return Err(bad(what, format!("StatProperties has array_dim {}, expected 1", decl.array_dim)));
    }
    let entry_ty = match &decl.kind {
        PropKind::Array(inner) => match **inner {
            PropKind::Struct(ty) => ty,
            ref k => return Err(bad(what, format!("StatProperties holds {k:?}, not a struct"))),
        },
        k => return Err(bad(what, format!("StatProperties is declared as {k:?}, not a dynamic array"))),
    };
    let (id_idx, id_kind) = struct_field_decl(vm, entry_ty, "Id", what)?;
    if !matches!(id_kind, PropKind::Name) {
        return Err(bad(what, "WillowStatProperty.Id is not declared as a scalar name"));
    }
    let (data_idx, data_kind) = struct_field_decl(vm, entry_ty, "Data", what)?;
    let data_ty = match data_kind {
        PropKind::Struct(ty) => ty,
        k => return Err(bad(what, format!("WillowStatProperty.Data is declared as {k:?}, not a struct"))),
    };
    let (value1_idx, v1_kind) = struct_field_decl(vm, data_ty, "Value1", what)?;
    if !matches!(v1_kind, PropKind::Int) {
        return Err(bad(what, "SettingsData.Value1 is not declared as a scalar int"));
    }
    let type_idx = match struct_field_decl(vm, data_ty, "Type", what) {
        Ok((i, PropKind::Byte { .. })) => Some(i),
        Ok((_, k)) => return Err(bad(what, format!("SettingsData.Type is declared as {k:?}, not a scalar byte"))),
        Err(_) => None,
    };
    check_not_skipped(vm, stats, prop, "StatProperties", what)?;
    let entries = match vm.space.read(stats, PropAddr::scalar(prop))? {
        Value::Array(items) => (**items).clone(),
        other => return Err(bad(what, format!("StatProperties holds {}, not an array", other.kind_name()))),
    };
    Ok(StatStorageSchema { prop, entry_ty, id_idx, data_idx, data_ty, value1_idx, type_idx, entries })
}

impl StatStorageSchema {
    fn get_int(&self, vm: &Vm, stat_name: &str, what: &str) -> Result<i32, VmError> {
        for entry in &self.entries {
            let s = entry.as_struct().ok_or_else(|| bad(what, "StatProperties element is not a struct"))?;
            let id = match s.fields.get(self.id_idx) {
                Some(Value::Name(n)) => *n,
                other => return Err(bad(what, format!("StatProperties.Id holds {other:?}, not a name"))),
            };
            if vm.space.names.text(id).eq_ignore_ascii_case(stat_name) {
                let data = s
                    .fields
                    .get(self.data_idx)
                    .and_then(Value::as_struct)
                    .ok_or_else(|| bad(what, "StatProperties.Data is not a struct"))?;
                return match data.fields.get(self.value1_idx) {
                    Some(Value::Int(v)) => Ok(*v),
                    other => Err(bad(what, format!("SettingsData.Value1 holds {other:?}, not an int"))),
                };
            }
        }
        Ok(0)
    }

    fn set_int(&mut self, vm: &mut Vm, stat_name: &str, value: i32, what: &str) -> Result<(), VmError> {
        for entry in &mut self.entries {
            let matches_name = {
                let s = entry.as_struct().ok_or_else(|| bad(what, "StatProperties element is not a struct"))?;
                let id = match s.fields.get(self.id_idx) {
                    Some(Value::Name(n)) => *n,
                    other => return Err(bad(what, format!("StatProperties.Id holds {other:?}, not a name"))),
                };
                vm.space.names.text(id).eq_ignore_ascii_case(stat_name)
            };
            if matches_name {
                let s = entry.struct_mut().ok_or_else(|| bad(what, "StatProperties element is not a struct"))?;
                let data = s
                    .fields
                    .get_mut(self.data_idx)
                    .and_then(Value::struct_mut)
                    .ok_or_else(|| bad(what, "StatProperties.Data is not a struct"))?;
                if let Some(slot) = data.fields.get_mut(self.value1_idx) {
                    *slot = Value::Int(value);
                }
                if let Some(ti) = self.type_idx
                    && let Some(slot) = data.fields.get_mut(ti)
                {
                    *slot = Value::Byte(1);
                }
                return Ok(());
            }
        }
        let mut entry = vm.space.classes.struct_defaults(self.entry_ty).map_err(|e| bad(what, format!("struct defaults: {e}")))?;
        let mut data = vm.space.classes.struct_defaults(self.data_ty).map_err(|e| bad(what, format!("struct defaults: {e}")))?;
        if let Some(ds) = data.struct_mut() {
            if let Some(slot) = ds.fields.get_mut(self.value1_idx) {
                *slot = Value::Int(value);
            }
            if let Some(ti) = self.type_idx
                && let Some(slot) = ds.fields.get_mut(ti)
            {
                *slot = Value::Byte(1);
            }
        }
        let name_id = vm.space.names.intern(stat_name);
        if let Some(es) = entry.struct_mut() {
            if let Some(slot) = es.fields.get_mut(self.id_idx) {
                *slot = Value::Name(name_id);
            }
            if let Some(slot) = es.fields.get_mut(self.data_idx) {
                *slot = data;
            }
        }
        self.entries.push(entry);
        Ok(())
    }
}

/// C `atoi` semantics on a prefix string (leading ASCII whitespace, optional sign, base-10 digits, else 0).
fn parse_c_atoi(prefix: &str) -> i32 {
    let s = prefix.trim_start_matches(|c: char| c.is_ascii_whitespace());
    let (neg, rest) = if let Some(r) = s.strip_prefix('-') {
        (true, r)
    } else if let Some(r) = s.strip_prefix('+') {
        (false, r)
    } else {
        (false, s)
    };
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        return 0;
    }
    match digits.parse::<i64>() {
        Ok(n) => {
            let signed = if neg { -n } else { n };
            signed.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
        }
        Err(_) => {
            if neg {
                i32::MIN
            } else {
                i32::MAX
            }
        }
    }
}

struct AchievementRow {
    unlock_type: u8,
    achievement: u8,
    string_data: String,
    int_data: i32,
}

/// Resolves `PlayerSkillTree.GetActionSkill()` (via `find_loaded_method` fast path before `find_method`, `check_call`,
/// and VM dispatch when declared, else direct `ActionSkill` field on synthetic fixtures without the method).
fn resolve_action_skill(vm: &mut Vm, tree: ObjRef, what: &str) -> Result<Option<ObjRef>, VmError> {
    let (class, state) = {
        let h = vm.space.heap.get(tree)?;
        (h.class, h.state)
    };
    let found = match vm.find_loaded_method(class, "GetActionSkill", state) {
        Some(f) => f,
        None => vm.find_method(class, "GetActionSkill", state)?,
    };
    if let Some(f) = found {
        if let Err(e) = vm.check_call(f, Vec::new()) {
            return Err(NotYet::not_ported(
                format!("{what}: PlayerSkillTree.GetActionSkill cannot run here ({e})"),
                RECORD_GAPS,
            )
            .into());
        }
        return match vm.call(f, Some(tree), Vec::new())?.ret {
            Value::Object(o) => Ok(o),
            Value::None => Ok(None),
            other => Err(bad(what, format!("GetActionSkill returned {}, not an object", other.kind_name()))),
        };
    }
    if vm.space.prop(class, "ActionSkill").is_some() {
        return scalar_object(vm, tree, "ActionSkill", what);
    }
    Ok(None)
}

/// Checks `SkillManager.IsSkillActive(controller, action_skill)` on `SkillManager.ActiveSkills` (section 3.3).
fn skill_manager_is_active(
    vm: &Vm,
    skill_manager: ObjRef,
    controller: ObjRef,
    action_skill: ObjRef,
    what: &str,
) -> Result<bool, VmError> {
    let active_skills = match scalar_read(vm, skill_manager, "ActiveSkills", what)? {
        (_, Value::Array(items), PropKind::Array(inner)) if matches!(*inner, PropKind::Object { .. }) => items,
        (_, _, kind) => return Err(bad(what, format!("ActiveSkills is declared as {kind:?}, not an array of objects"))),
    };
    for entry in active_skills.iter() {
        let skill = match entry {
            Value::Object(Some(s)) => *s,
            Value::Object(None) | Value::None => continue,
            other => return Err(bad(what, format!("ActiveSkills entry holds {}, not an object", other.kind_name()))),
        };
        resident(vm, skill)?;
        let def = scalar_object(vm, skill, "Definition", what)?;
        let inst = scalar_object(vm, skill, "SkillInstigator", what)?;
        let (_, state) = scalar_byte(vm, skill, "SkillState", what)?;
        if def == Some(action_skill) && inst == Some(controller) && state != 0 {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `WillowPlayerController.NotifyKilledEnemy(EnemyName)` (section 3.3 and Approved Hub Ruling R2; UNVERIFIED).
pub fn notify_killed_enemy_named(vm: &mut Vm, controller: ObjRef, enemy_name: &str) -> Result<(), VmError> {
    const WHAT: &str = "WillowPlayerController.NotifyKilledEnemy";
    resident(vm, controller)?;
    // Controller declarations first (section 6's Off answer), requiring scalar array_dim == 1.
    let class = vm.space.heap.get(controller)?.class;
    for (name, want) in [
        ("PlayerStats", "an object"),
        ("PlayerClass", "an object"),
        ("PlayerSkillTree", "an object"),
        ("RecentKillHistory", "an array"),
        ("CurrKillingSpree", "an int"),
    ] {
        let decl = vm.space.prop(class, name).and_then(|p| vm.space.classes.decl(p));
        let kind = decl.map(|d| d.kind.clone());
        let fits = decl.is_some_and(|d| d.array_dim == 1)
            && matches!(
                (want, &kind),
                ("an object", Some(PropKind::Object { .. })) | ("an array", Some(PropKind::Array(_))) | ("an int", Some(PropKind::Int))
            );
        if !fits {
            return Err(bad(WHAT, format!("{name} is declared as {kind:?}, not {want}")));
        }
    }
    // `PlayerStats` None: nothing, whatever the globals (both of the body's gates need it; review r1 of #822, item 7).
    let Some(player_stats) = scalar_object(vm, controller, "PlayerStats", WHAT)? else {
        return Ok(());
    };
    let Some(world_info) = scalar_object(vm, controller, "WorldInfo", WHAT)? else { return Ok(()) };
    let Some(globals) = world_globals(vm)? else { return Ok(()) };
    resident(vm, globals)?;
    let globals_def = match scalar_object(vm, globals, "TheGlobalsDefinition", WHAT)? {
        None => return Err(NotYet::not_read(DEFINITION_COLD, RECORD).into()),
        Some(d) if vm.defs.is_unloaded(&vm.space, d) || vm.defs.is_failed(&vm.space, d) => {
            return Err(NotYet::not_read(DEFINITION_COLD, RECORD).into());
        }
        Some(d) => {
            resident(vm, d)?;
            d
        }
    };

    // Preflight all Stage 1-3 schemas, values, and residency BEFORE any heap write.
    resident(vm, player_stats)?;
    resident(vm, world_info)?;
    let mut stat_storage = read_stat_storage_schema(vm, player_stats, WHAT)?;
    let now = scalar_float(vm, world_info, "TimeSeconds", WHAT)?;
    let max_spree_gap = scalar_float(vm, globals_def, "MaxTimeBetweenSpreeKills", WHAT)?;

    // Validate RecentKillHistory array<SpeedKillData> schema and existing entries.
    let (p_history, history_val, history_kind) = scalar_read(vm, controller, "RecentKillHistory", WHAT)?;
    let history_ty = match &history_kind {
        PropKind::Array(inner) => match **inner {
            PropKind::Struct(ty) => ty,
            ref k => return Err(bad(WHAT, format!("RecentKillHistory holds {k:?}, not a struct"))),
        },
        k => return Err(bad(WHAT, format!("RecentKillHistory is declared as {k:?}, not an array"))),
    };
    let (victim_name_idx, vn_kind) = struct_field_decl(vm, history_ty, "VictimName", WHAT)?;
    if !matches!(vn_kind, PropKind::Str) {
        return Err(bad(WHAT, "SpeedKillData.VictimName is not declared as a scalar string"));
    }
    let (victim_time_idx, vt_kind) = struct_field_decl(vm, history_ty, "VictimKillTime", WHAT)?;
    if !matches!(vt_kind, PropKind::Float) {
        return Err(bad(WHAT, "SpeedKillData.VictimKillTime is not declared as a scalar float"));
    }
    let old_history = match history_val {
        Value::Array(items) => (*items).clone(),
        other => return Err(bad(WHAT, format!("RecentKillHistory holds {}, not an array", other.kind_name()))),
    };
    for e in &old_history {
        let s = e.as_struct().ok_or_else(|| bad(WHAT, "RecentKillHistory entry is not a struct"))?;
        match s.fields.get(victim_name_idx) {
            Some(Value::Str(_)) => {}
            other => return Err(bad(WHAT, format!("SpeedKillData.VictimName holds {other:?}, not a string"))),
        }
        match s.fields.get(victim_time_idx) {
            Some(Value::Float(t)) => {
                finite(WHAT, "VictimKillTime", *t)?;
            }
            other => return Err(bad(WHAT, format!("SpeedKillData.VictimKillTime holds {other:?}, not a float"))),
        }
    }
    let (p_spree, curr_spree) = scalar_int(vm, controller, "CurrKillingSpree", WHAT)?;

    // Parse Globals.AchievementData rows.
    let ach_rows = {
        let items = match scalar_read(vm, globals_def, "AchievementData", WHAT)? {
            (_, Value::Array(items), PropKind::Array(inner)) if matches!(*inner, PropKind::Struct(_)) => items,
            (_, _, kind) => return Err(bad(WHAT, format!("AchievementData is declared as {kind:?}, not an array of structs"))),
        };
        let mut rows = Vec::with_capacity(items.len());
        for item in items.iter() {
            let unlock_type = match struct_member(vm, item, "UnlockType", WHAT)? {
                (_, Value::Byte(b), PropKind::Byte { .. }) => b,
                _ => return Err(bad(WHAT, "AchievementUnlockData.UnlockType is not declared as a scalar byte")),
            };
            let achievement = match struct_member(vm, item, "Achievement", WHAT)? {
                (_, Value::Byte(b), PropKind::Byte { .. }) => b,
                _ => return Err(bad(WHAT, "AchievementUnlockData.Achievement is not declared as a scalar byte")),
            };
            let string_data = match struct_member(vm, item, "StringData", WHAT)? {
                (_, Value::Str(s), PropKind::Str) => s.to_string(),
                _ => return Err(bad(WHAT, "AchievementUnlockData.StringData is not declared as a scalar string")),
            };
            let int_data = match struct_member(vm, item, "IntData", WHAT)? {
                (_, Value::Int(i), PropKind::Int) => i,
                _ => return Err(bad(WHAT, "AchievementUnlockData.IntData is not declared as a scalar int")),
            };
            rows.push(AchievementRow { unlock_type, achievement, string_data, int_data });
        }
        rows
    };

    // Stage 1 preflight: read controller's PlayerClass / PlayerSkillTree first, and resolve
    // WorldInfo.Game.GlobalSkillManager only when Stage 1 can run (residency checked only on dereference).
    let player_class = scalar_object(vm, controller, "PlayerClass", WHAT)?;
    let player_skill_tree = scalar_object(vm, controller, "PlayerSkillTree", WHAT)?;
    let skill_manager = if player_class.is_some() && player_skill_tree.is_some() {
        let wi_class = vm.space.heap.get(world_info)?.class;
        if vm.space.prop(wi_class, "Game").is_some()
            && let Some(game) = scalar_object(vm, world_info, "Game", WHAT)?
            && is_a(vm, game, "WillowGame.WillowGameInfo")?
            && vm.space.prop(vm.space.heap.get(game)?.class, "GlobalSkillManager").is_some()
        {
            resident(vm, game)?;
            scalar_object(vm, game, "GlobalSkillManager", WHAT)?
        } else {
            None
        }
    } else {
        None
    };

    // Snapshot counters BEFORE resolve_action_skill (which may load class code or call script) and all heap commits so
    // any NotYet returned after a write/load carries "stopped after partial writes: " once.
    let outer_entry = marks(vm);
    let body = (|| -> Result<(), VmError> {
        let mut stage1_new_total: Option<i32> = None;
        let mut achievements_to_unlock: Vec<u8> = Vec::new();
        if let (Some(mgr), Some(p_cls), Some(p_tree)) = (skill_manager, player_class, player_skill_tree) {
            resident(vm, p_tree)?;
            if let Some(action_skill) = resolve_action_skill(vm, p_tree, WHAT)? {
                resident(vm, mgr)?;
                if skill_manager_is_active(vm, mgr, controller, action_skill, WHAT)? {
                    let prev_total = stat_storage.get_int(vm, STAT_ACTION_SKILL_KILLS, WHAT)?;
                    let new_total = prev_total.wrapping_add(1);
                    stage1_new_total = Some(new_total);
                    resident(vm, p_cls)?;
                    let char_name = match scalar_object(vm, p_cls, "CharacterNameId", WHAT)? {
                        Some(cid) => {
                            resident(vm, cid)?;
                            scalar_str(vm, cid, "CharacterName", WHAT)?
                        }
                        None => String::new(),
                    };
                    for row in &ach_rows {
                        if row.achievement != 0
                            && row.unlock_type == AUT_ACTION_SKILL_KILL
                            && !row.string_data.is_empty()
                            && row.string_data.eq_ignore_ascii_case(&char_name)
                            && row.int_data >= 1
                            && new_total >= row.int_data
                        {
                            achievements_to_unlock.push(row.achievement);
                        }
                    }
                }
            }
        }

        // Stage 2 computation: prepend SpeedKillData, cap at 25, update CurrKillingSpree and high-water stat.
        let best_spree = stat_storage.get_int(vm, STAT_HIGHEST_SPREE, WHAT)?;
        let mut new_entry = vm.space.classes.struct_defaults(history_ty).map_err(|e| bad(WHAT, format!("struct defaults: {e}")))?;
        if let Some(es) = new_entry.struct_mut() {
            if let Some(slot) = es.fields.get_mut(victim_name_idx) {
                *slot = Value::Str(enemy_name.into());
            }
            if let Some(slot) = es.fields.get_mut(victim_time_idx) {
                *slot = Value::Float(now);
            }
        }
        let mut new_history = Vec::with_capacity((old_history.len() + 1).min(RECENT_KILL_HISTORY_CAP));
        new_history.push(new_entry);
        let post_insert_len = old_history.len() + 1;
        let prev_kill_time = old_history
            .first()
            .and_then(Value::as_struct)
            .and_then(|s| s.fields.get(victim_time_idx))
            .and_then(|v| match v {
                Value::Float(t) => Some(*t),
                _ => None,
            });
        for e in old_history.into_iter().take(RECENT_KILL_HISTORY_CAP - 1) {
            new_history.push(e);
        }
        let within_spree = match prev_kill_time {
            _ if post_insert_len == 1 => true,
            Some(prev_t) => finite(WHAT, "spree elapsed", now - prev_t)? < max_spree_gap,
            None => false,
        };
        let (new_spree, stage2_new_best) = if within_spree {
            let next = curr_spree.wrapping_add(1);
            let new_best = (next > best_spree).then_some(next);
            (next, new_best)
        } else {
            (1, None)
        };

        // Stage 3 computation: AUT_SpeedyKills scan against updated RecentKillHistory.
        for row in &ach_rows {
            if row.unlock_type != AUT_SPEEDY_KILLS {
                continue;
            }
            let cutoff = finite(WHAT, "speedy kill cutoff", now - (row.int_data as f32))?;
            let Some(dash) = row.string_data.find('-') else { continue };
            if dash == 0 {
                continue;
            }
            let required_count = parse_c_atoi(&row.string_data[..dash]);
            let target_name = &row.string_data[dash + 1..];
            if !target_name.eq_ignore_ascii_case(enemy_name) {
                continue;
            }
            let mut count: i32 = 0;
            for entry in &new_history {
                let Some(s) = entry.as_struct() else { continue };
                let name_match = matches!(s.fields.get(victim_name_idx), Some(Value::Str(n)) if n.eq_ignore_ascii_case(enemy_name));
                let time_match = matches!(s.fields.get(victim_time_idx), Some(Value::Float(t)) if *t >= cutoff);
                if name_match && time_match {
                    count = count.saturating_add(1);
                }
            }
            if count >= required_count {
                achievements_to_unlock.push(row.achievement);
            }
        }

        // Filter achievements by ClientUnlockAchievement's own 1..100 guard and check R2 sink BEFORE any heap writes.
        let valid_unlocks: Vec<u8> = achievements_to_unlock.into_iter().filter(|&id| id > 0 && id < 100).collect();
        let headless_ok = vm.parity == ParityMode::Off && vm.service::<crate::bleed_natives::HeadlessPresentation>().is_some();
        if !valid_unlocks.is_empty() && !headless_ok {
            return Err(NotYet::layer_absent(ACHIEVEMENT_UNLOCK_NOT_PORTED, "online achievement subsystem", RECORD_GAPS).into());
        }

        // Apply stat mutations into stat_storage before commit.
        let mut stats_dirty = false;
        if let Some(total) = stage1_new_total {
            stat_storage.set_int(vm, STAT_ACTION_SKILL_KILLS, total, WHAT)?;
            stats_dirty = true;
        }
        if let Some(best) = stage2_new_best {
            stat_storage.set_int(vm, STAT_HIGHEST_SPREE, best, WHAT)?;
            stats_dirty = true;
        }

        // Commit all heap writes.
        if stats_dirty {
            vm.space.write(player_stats, PropAddr::scalar(stat_storage.prop), Value::array(stat_storage.entries))?;
        }
        vm.space.write(controller, PropAddr::scalar(p_history), Value::array(new_history))?;
        vm.space.write(controller, PropAddr::scalar(p_spree), Value::Int(new_spree))?;
        for ach_id in valid_unlocks {
            vm.log.push(achievement_headless_line(ach_id));
        }
        Ok(())
    })();
    match body {
        Ok(()) => Ok(()),
        Err(e) if marks(vm) != outer_entry => Err(ow_world::pools::after_partial_writes(e)),
        Err(e) => Err(e),
    }
}

/// `NotifyKilledEnemy("")` compatibility wrapper over [`notify_killed_enemy_named`].
pub fn notify_killed_enemy(vm: &mut Vm, controller: ObjRef) -> Result<(), VmError> {
    notify_killed_enemy_named(vm, controller, "")
}

// --- The dialog globals ---------------------------------------------------------------------------------------------

/// `WillowDialogGlobalsDefinition.Get()` (module documentation). Reads only.
pub fn dialog_globals(vm: &Vm) -> Result<Option<ObjRef>, VmError> {
    const WHAT: &str = "WillowDialogGlobalsDefinition.Get";
    let Some(globals) = world_globals(vm)? else { return Ok(None) };
    resident(vm, globals)?;
    let Some(definition) = object(vm, globals, "TheGlobalsDefinition", WHAT)? else { return Ok(None) };
    resident(vm, definition)?;
    let Some(dialog) = object(vm, definition, "Dialog", WHAT)? else { return Ok(None) };
    if !is_a(vm, dialog, "WillowGame.WillowDialogGlobalsDefinition")? {
        return Ok(None);
    }
    resident(vm, dialog)?;
    Ok(Some(dialog))
}

/// The harness line of [`preload_dialog_globals`].
pub fn dialog_input_line(path: &str) -> String {
    format!("harness input: preload {path} (the globals definition's Dialog, which the game keeps resident; UNVERIFIED)")
}

/// The combat world's set-up for [`dialog_globals`] (Off only): the globals definition's `Dialog` loaded when it is a
/// handle the store has not loaded, logged ([`dialog_input_line`]); a failed load logged and left, so `Get`'s own
/// refusal shows it. The number loaded. The same shape as the combat music manager's inputs (#808).
pub fn preload_dialog_globals(vm: &mut Vm) -> Result<usize, VmError> {
    const WHAT: &str = "the dialog globals' set-up";
    if vm.parity != ParityMode::Off {
        return Ok(0);
    }
    let Some(globals) = world_globals(vm)? else { return Ok(0) };
    let Some(definition) = object(vm, globals, "TheGlobalsDefinition", WHAT)? else { return Ok(0) };
    if vm.defs.is_unloaded(&vm.space, definition) || vm.defs.is_failed(&vm.space, definition) {
        return Ok(0);
    }
    let Some(dialog) = object(vm, definition, "Dialog", WHAT)? else { return Ok(0) };
    if !vm.defs.is_unloaded(&vm.space, dialog) {
        return Ok(0);
    }
    let name = vm.defs.handle_path(dialog).unwrap_or_else(|| path(vm, dialog));
    vm.log.push(dialog_input_line(&name));
    let r = vm.defs.ensure_loaded(&mut vm.space, dialog);
    vm.log.extend(vm.defs.take_log());
    match r {
        Ok(()) => Ok(1),
        Err(e) => {
            vm.log.push(format!("harness input: preload {name}: failed ({e})"));
            Ok(0)
        }
    }
}

/// The one owner of `WillowDialogGlobalsDefinition.Get` (review r1 of #822, item 8): present exactly when
/// [`dialog_get_native`] is the native's binding; `mission` is the mission bridge's body once it routed it.
#[derive(Default)]
struct DialogGet {
    mission: Option<ow_vm::api::NativeFn>,
}

/// The binding of `WillowDialogGlobalsDefinition.Get` (review r2 of #822, item 1): in `Off`, whenever `WorldQuery` is
/// present, prefer the resident load-free world lookup ([`dialog_globals`]) so a combined Off world never falls into
/// the mission bridge's lazy-loading callback or returns a different object from the world's `Dialog` field. Keep the
/// routed mission callback for `Reference` and standalone mission worlds without `WorldQuery`.
fn dialog_get_native(c: &mut ow_vm::api::NativeCall<'_>) -> Result<Value, VmError> {
    if c.vm.parity == ParityMode::Off && c.vm.service::<ow_world::query::WorldQuery>().is_some() {
        return Ok(Value::Object(dialog_globals(c.vm)?));
    }
    let mission = match c.vm.service::<DialogGet>() {
        Some(s) => s.try_borrow().map_err(|_| VmError::ServiceBorrowed("DialogGet"))?.mission.clone(),
        None => None,
    };
    if let Some(f) = mission {
        return f(c);
    }
    if c.vm.parity != ParityMode::Off {
        return Err(NotYet::layer_absent(
            "WillowDialogGlobalsDefinition.Get in Reference without the mission bridge's body",
            "ow-mission bridge (route_dialog_globals)",
            RECORD,
        )
        .into());
    }
    Ok(Value::Object(dialog_globals(c.vm)?))
}

/// Makes [`dialog_get_native`] the binding of `WillowDialogGlobalsDefinition.Get` when nothing else is: true when it
/// is (now or already), false when the native is not declared or another owner bound it first.
fn own_dialog_get(vm: &mut Vm) -> Result<bool, VmError> {
    if vm.service::<DialogGet>().is_some() {
        return Ok(true);
    }
    let Ok(id) = vm.find_function(DIALOG_GLOBALS_GET) else { return Ok(false) };
    if !vm.function(id).is_some_and(|d| d.is_native()) || vm.is_bound(id) {
        return Ok(false);
    }
    vm.register_native_for(id, std::rc::Rc::new(dialog_get_native))?;
    vm.add_service(DialogGet::default())?;
    Ok(true)
}

/// The mission bridge's route for `WillowDialogGlobalsDefinition.Get` (review r1 of #822, item 8): `body` answers the
/// native from now on, whether [`register`] ran before or after. A native another owner bound, or one not declared, is
/// the registration error the bridge's own binding gave before.
pub fn route_dialog_globals(vm: &mut Vm, body: ow_vm::api::NativeFn) -> Result<(), VmError> {
    if !own_dialog_get(vm)? {
        return Err(VmError::Registration {
            key: DIALOG_GLOBALS_GET.to_string(),
            reason: "not declared, or bound by another owner",
        });
    }
    let service = vm.service::<DialogGet>().ok_or_else(|| bad("route_dialog_globals", "no DialogGet service"))?;
    let mut slot = service.try_borrow_mut().map_err(|_| VmError::ServiceBorrowed("DialogGet"))?;
    if slot.mission.is_some() {
        return Err(VmError::Registration {
            key: DIALOG_GLOBALS_GET.to_string(),
            reason: "duplicate mission dialog globals route",
        });
    }
    slot.mission = Some(body);
    Ok(())
}

/// Binds the natives in Off (keep-existing).
pub fn register(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    for key in BARREL_SOURCE_TIME {
        bind_fn(vm, key, |c| Ok(Value::Float(float(c.vm, this(c, "GetBarrelSourceTime")?, "BarrelSourceTime", "DamagePipeline.GetBarrelSourceTime")?)))?;
    }
    for key in PLANT_SOURCE_TIME {
        bind_fn(vm, key, |c| Ok(Value::Float(float(c.vm, this(c, "GetPlantSourceTime")?, "PlantSourceTime", "DamagePipeline.GetPlantSourceTime")?)))?;
    }
    for key in CAN_INFLICT_FRIENDLY_FIRE {
        bind_fn(vm, key, |c| {
            Ok(Value::Bool(boolean(c.vm, this(c, "GetCanInflictFriendlyFire")?, "bCanHitFriendly", "DamagePipeline.GetCanInflictFriendlyFire")?))
        })?;
    }
    bind_fn(vm, IS_USING_WALKING_PHYSICS, |c| Ok(Value::Bool(walking(c.vm, this(c, "IsUsingWalkingPhysics")?)?)))?;
    for key in IS_PLAYING_ANY {
        bind_fn(vm, key, |c| Ok(Value::Bool(playing_any(c.vm, this(c, "IsPlayingAny")?)?)))?;
    }
    for key in GET_DISPLAY_NAME.iter().chain(EXTRA_DISPLAY_NAME_PATHS.iter()) {
        bind_fn(vm, key, |c| {
            const WHAT: &str = "BaseBalanceDefinition.GetDisplayNameAtGrade";
            let me = this(c, WHAT)?;
            let grade = if c.arg_count() > 0 {
                match c.arg(0)? {
                    Value::Int(i) => *i,
                    other => return Err(bad(WHAT, format!("GradeIndex is {}, not an int", other.kind_name()))),
                }
            } else {
                0
            };
            Ok(Value::Str(display_name_at_grade(c.vm, me, grade)?.into()))
        })?;
    }
    bind_fn(vm, NOTIFY_KILLED_ENEMY, |c| {
        const WHAT: &str = "WillowPlayerController.NotifyKilledEnemy";
        let me = this(c, WHAT)?;
        let enemy_name = if c.arg_count() > 0 {
            match c.arg(0)? {
                Value::Str(s) => s.to_string(),
                Value::None => String::new(),
                other => return Err(bad(WHAT, format!("EnemyName is {}, not a string", other.kind_name()))),
            }
        } else {
            String::new()
        };
        notify_killed_enemy_named(c.vm, me, &enemy_name)?;
        Ok(Value::None)
    })?;
    bind_fn(vm, IS_ACTION_SKILL_RUNNING, |c| {
        const WHAT: &str = "WillowPawn.IsActionSkillRunning";
        let me = this(c, WHAT)?;
        resident(c.vm, me)?;
        Ok(Value::Bool(object(c.vm, me, "MyActionSkill", WHAT)?.is_some()))
    })?;
    // The one owner's binding (keep-existing: another owner's binding stays).
    own_dialog_get(vm)?;
    Ok(())
}

#[cfg(test)]
#[path = "links34_tail_tests.rs"]
mod tests;
