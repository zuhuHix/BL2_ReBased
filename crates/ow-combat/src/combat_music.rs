//! Owner: lane IMPL-COMBAT-MUSIC-AND-AFTER (decision 2026-11-26-65). The spawn's balance tail and the combat music
//! manager on the swing's path (links 3, 4, 13 and 14), in `ParityMode::Off`. AI-assisted (Claude Code).
//!
//! **Clean room.** Implemented from `docs/verification/NATIVE_COMBAT_MUSIC_AND_AFTER.md` sections 3 to 6 (#801) and
//! `docs/verification/NATIVE_COMBAT_MUSIC_KILL_BOOKKEEPING_AND_OPINION.md` section 2 (decision `2026-12-05-04`, with
//! Approved Hub Ruling R1 extending `2026-12-04-05`); this lane did not read the executable. **Every rule is
//! UNVERIFIED in the running game.** Reference binds nothing. Each field is read with its declared kind and
//! `array_dim == 1`, else `VmError::Script`; each object read must be resident, else `NotRead`.
//!
//! - **`BaseBalanceDefinition.ApplyGradeCustomizations(Pawn, GradeIndex)`** (section 3; extended by section 2.1): on a
//!   balance that is not an `AIPawnBalanceDefinition`, a logged engine error and false. On one: `Actor.GetAPawn()`
//!   returns self for `Engine.Pawn` subclasses and `None` for non-`Pawn` actors (returning false with no log and no
//!   behaviours); then the balance's own playthrough index ([`playthrough_index`]; `GradeIndex` is not used), clamped
//!   to the last `PlayThroughs` entry; out of range false; otherwise that entry's `OnSpawnCustomizations` run on the
//!   pawn with its `Instigator` through the port's `BehaviorBase.RunBehaviors` (by fit), and true. Everything before
//!   the behaviours is write-free and load-free; a refusal after the first behaviour's write carries the partial-writes
//!   prefix. An empty list runs nothing.
//! - **`WillowAIPawn.UpdatePlayThroughMaterial()`** (section 4; extended by section 2.2 and Approved Hub Ruling R1):
//!   with a `Mesh`, an `AIPawnBalanceDefinition` in `BalanceDefinitionState.BalanceDefinition` and the index in range,
//!   that entry's `MeshMaterial`: None does nothing; set is a pure rendering mutation (`WillowEffectCoordinator` +
//!   `MeshComponent.SetMaterial`), so under [`crate::bleed_natives::HeadlessPresentation`] it emits
//!   [`UPDATE_MATERIAL_HEADLESS_LINE`] and returns `Ok(())`, and without it refuses with typed `LayerAbsent`. Any gate
//!   that fails does nothing.
//! - **`WillowGameInfo.GetCombatMusicManager()`** (section 5; extended by section 2.3): the field when set. When None:
//!   the preflight (the `WillowGame.CombatMusicManager` class in the class table, else [`MANAGER_CLASS`]; the world's
//!   globals, their globals definition and its `CombatMusicProperties` resident; the fields declared), then a manager
//!   from the class defaults with the game info as its outer, stored in `GlobalCombatMusicManager`, its
//!   `CombatMusicParams` := the definition's `CombatMusicProperties`. A refusal after the creation carries the
//!   partial-writes prefix. [`preload_manager_inputs`] preloads the manager/params classes and definition inputs.
//! - **`CombatMusicManager.PlayerDamagedByEnemy(Player, Enemy, Damage, DamageType)`** (section 6; extended by sections
//!   2.4-2.5): nothing without `CombatMusicParams` or without an `Enemy`, or when the damage type's class default has
//!   `bCausedByWorld` (materializing package CDOs lazily or walking superclasses for synthetic classes); past the gates
//!   runs [`calculate_threat`] and [`add_threat`] (updating `CurrentThreatValue`, `TimeOfNewCombatAction`, and
//!   `UpdateThreatDelta` with zero audio calls), or, when [`ThreatModelNoOp`] is explicitly installed, emits
//!   [`THREAT_LINE`] as a logged no-op.

use ow_core::{NotYet, ParityMode};
use ow_object::heap::Origin;
use ow_object::ids::{ClassId, ObjRef, PropAddr};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;

use crate::hit::bind_fn;

/// The record of the rules.
pub const RECORD: &str = "docs/verification/NATIVE_COMBAT_MUSIC_AND_AFTER.md";
/// The follow-up analyst record closing the combat-music gaps (decision `2026-12-05-04`).
pub const RECORD_GAPS: &str = "docs/verification/NATIVE_COMBAT_MUSIC_KILL_BOOKKEEPING_AND_OPINION.md";
pub const PAWN_QUERY: &str = "ApplyGradeCustomizations: the actor's pawn query";
pub const MATERIAL_SLOTS: &str = "UpdatePlayThroughMaterial: the material slots set";
pub const MANAGER_CLASS: &str = "GetCombatMusicManager: the manager class";
pub const THREAT_MODEL: &str = "CombatMusicManager.PlayerDamagedByEnemy: the threat model";
pub const DAMAGE_DEFAULT: &str = "PlayerDamagedByEnemy: the damage type's class default, not built (building it loads)";
/// The diagnostic line emitted by `WillowAIPawn.UpdatePlayThroughMaterial` under `HeadlessPresentation`
/// (Approved Hub Ruling R1, decision `2026-12-05-04`; UNVERIFIED).
pub const UPDATE_MATERIAL_HEADLESS_LINE: &str =
    "headless presentation: WillowAIPawn.UpdatePlayThroughMaterial: MeshMaterial override skipped \
     (Approved Hub Ruling R1, decision 2026-12-05-04; UNVERIFIED)";
/// The engine error line a base balance logs (section 3).
pub const BASE_ERROR_LINE: &str =
    "BaseBalanceDefinition.ApplyGradeCustomizations: called on a base balance definition (the engine's error; false)";
/// The harness line of the threat model's no-op stand-in, once per call past the gates.
pub const THREAT_LINE: &str = "harness input: CombatMusicManager.PlayerDamagedByEnemy: the threat model is not \
     modelled (no-op; the hub's ruling on review of #801; UNVERIFIED)";
/// The set-up line of [`enable_threat_model_no_op`].
pub const THREAT_INPUT: &str = "harness input: the world turns on the combat music threat model's no-op stand-in (the \
     hub's ruling on review of #801; UNVERIFIED)";

pub const APPLY_GRADE: [&str; 2] =
    ["Engine.BaseBalanceDefinition.ApplyGradeCustomizations", "WillowGame.AIPawnBalanceDefinition.ApplyGradeCustomizations"];
pub const UPDATE_MATERIAL: &str = "WillowGame.WillowAIPawn.UpdatePlayThroughMaterial";
pub const COMBAT_MUSIC: &str = crate::bcyl_tail::COMBAT_MUSIC;
pub const PLAYER_DAMAGED: &str = "WillowGame.CombatMusicManager.PlayerDamagedByEnemy";
const MANAGER: &str = "WillowGame.CombatMusicManager";
const PARAMS_CLASS: &str = "WillowGame.CombatMusicParameters";
const AI_BALANCE: &str = "WillowGame.AIPawnBalanceDefinition";

/// The hub's ruling on review of #801: the threat model past the gates is a logged no-op (a VM service; its presence
/// turns it on). Off only; the slice's combat set-up turns it on.
#[derive(Debug, Clone, Copy, Default)]
pub struct ThreatModelNoOp;

/// Turns [`ThreatModelNoOp`] on, logging [`THREAT_INPUT`] (Off only, else a registration refusal; twice is a
/// registration refusal too).
pub fn enable_threat_model_no_op(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: "ThreatModelNoOp".to_string(),
            reason: "the threat model's no-op is an Off harness setting; Reference binds nothing",
        });
    }
    vm.add_service(ThreatModelNoOp)?;
    vm.log.push(THREAT_INPUT.to_string());
    Ok(())
}

pub(crate) fn bad(what: &str, message: impl Into<String>) -> VmError {
    VmError::Script { function: what.to_string(), message: message.into() }
}

pub(crate) fn path(vm: &Vm, o: ObjRef) -> String {
    vm.space.heap.get(o).ok().and_then(|x| vm.space.classes.get_layout(x.class)).map_or_else(String::new, |l| l.path().to_string())
}

/// In `ParityMode::Off`, refuses write-free with typed `NotYet::NotRead` when property `p` on `o` (or inherited from
/// its CDO/archetype chain) was skipped during decode.
pub(crate) fn check_not_skipped(
    vm: &Vm,
    o: ObjRef,
    p: ow_object::ids::PropId,
    field: &str,
    what: &str,
) -> Result<(), VmError> {
    if vm.parity == ParityMode::Off && vm.defs.is_skipped_or_inherited(&vm.space, o, p) {
        return Err(NotYet::not_read(
            format!("{what}: {}.{field} was skipped when decoded", path(vm, o)),
            RECORD_GAPS,
        )
        .into());
    }
    Ok(())
}

pub(crate) fn read(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(Value, PropKind), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| bad(what, format!("{} declares no {name}", path(vm, o))))?;
    let decl = vm.space.classes.decl(p).ok_or_else(|| bad(what, format!("{name} undeclared")))?;
    if decl.array_dim != 1 {
        return Err(bad(what, format!("{name} has array_dim {}, expected scalar (1)", decl.array_dim)));
    }
    check_not_skipped(vm, o, p, name, what)?;
    Ok((vm.space.read(o, PropAddr::scalar(p))?.clone(), decl.kind.clone()))
}

pub(crate) fn object(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<ObjRef>, VmError> {
    match read(vm, o, name, what)? {
        (Value::Object(x), PropKind::Object { .. }) => Ok(x),
        _ => Err(bad(what, format!("{name} is not declared as an object"))),
    }
}

pub(crate) fn array(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Vec<Value>, VmError> {
    match read(vm, o, name, what)? {
        (Value::Array(items), PropKind::Array(_)) => Ok((*items).clone()),
        _ => Err(bad(what, format!("{name} is not declared as an array"))),
    }
}

pub(crate) fn resident(vm: &Vm, o: ObjRef) -> Result<(), VmError> {
    let x = vm.space.heap.get(o)?;
    let short = vm
        .space
        .classes
        .get_layout(x.class)
        .is_none_or(|l| !l.is_defined() || x.slots.len() < l.slot_count() as usize);
    if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || short {
        return Err(NotYet::not_read(format!("{}: an object the store has not loaded (a load is a write)", path(vm, o)), RECORD)
            .into());
    }
    Ok(())
}

pub(crate) fn is_a(vm: &Vm, o: ObjRef, wanted: &str) -> Result<bool, VmError> {
    let mut cursor = Some(vm.space.heap.get(o)?.class);
    let mut steps = 0;
    while let Some(c) = cursor.filter(|_| steps < 256) {
        steps += 1;
        let Some(l) = vm.space.classes.get_layout(c) else {
            return Err(NotYet::not_read(
                format!("class hierarchy of {} contains an unloaded class stub", path(vm, o)),
                RECORD_GAPS,
            )
            .into());
        };
        if l.path().as_str().eq_ignore_ascii_case(wanted) {
            return Ok(true);
        }
        if !l.is_defined() {
            return Err(NotYet::not_read(
                format!("class {} is an undefined stub (cannot prove ancestry)", l.path().as_str()),
                RECORD_GAPS,
            )
            .into());
        }
        cursor = l.super_class();
    }
    Ok(false)
}

/// Field `name` of the struct value `v`, with its declared kind.
pub(crate) fn member(vm: &Vm, v: &Value, name: &str, what: &str) -> Result<(Value, PropKind), VmError> {
    let s = v.as_struct().ok_or_else(|| bad(what, format!("a {name} holder is not a struct")))?;
    let id = vm.space.names.find(name).ok_or_else(|| bad(what, format!("the struct declares no {name}")))?;
    let (i, d) = vm
        .space
        .classes
        .struct_layout(s.ty)
        .and_then(|l| l.field(id).map(|(i, d)| (i, d.kind.clone())))
        .ok_or_else(|| bad(what, format!("the struct declares no {name}")))?;
    let v = s.fields.get(i as usize).cloned().ok_or_else(|| bad(what, format!("no {name} slot")))?;
    Ok((v, d))
}

pub(crate) fn member_object(vm: &Vm, v: &Value, name: &str, what: &str) -> Result<Option<ObjRef>, VmError> {
    match member(vm, v, name, what)? {
        (Value::Object(x), PropKind::Object { .. }) => Ok(x),
        _ => Err(bad(what, format!("{name} is not declared as an object"))),
    }
}

pub(crate) fn this(c: &NativeCall<'_>, what: &str) -> Result<ObjRef, VmError> {
    c.this.ok_or_else(|| bad(what, "called without a receiver"))
}

pub(crate) fn arg_object(c: &NativeCall<'_>, i: usize, what: &str) -> Result<Option<ObjRef>, VmError> {
    if i >= c.arg_count() {
        return Ok(None);
    }
    match c.arg(i)? {
        Value::Object(o) | Value::Interface(o) => Ok(*o),
        Value::None => Ok(None),
        other => Err(bad(what, format!("argument {i} is {}, not an object", other.kind_name()))),
    }
}

fn marks(vm: &Vm) -> (u64, u64, u64, u64) {
    (
        vm.space.heap.committed_writes(),
        vm.rng.draws(),
        vm.defs.load_transitions(),
        vm.class_code_loads(),
    )
}

// --- The playthrough index ------------------------------------------------------------------------------------------

/// The balance's own playthrough index (section 3, step 2): the world info's `GRI` as a `WillowGameReplicationInfo`,
/// its `CurrentPlaythrough` (the port's `GetCurrPlaythrough` rule); a replication info that is not a Willow one (None
/// included, by fit: the cast fails) 0; no world info -1; a negative playthrough -1. Not yet clamped. Reads only.
pub fn playthrough_index(vm: &Vm) -> Result<i32, VmError> {
    const WHAT: &str = "AIPawnBalanceDefinition.ApplyGradeCustomizations";
    // No world (no actor list, or no world info): -1.
    let Some(actors) = vm.service::<ow_world::actors::Actors>() else { return Ok(-1) };
    let Some(info) = actors.try_borrow().map_err(|_| VmError::ServiceBorrowed("Actors"))?.world_info() else {
        return Ok(-1);
    };
    resident(vm, info)?;
    let Some(gri) = object(vm, info, "GRI", WHAT)? else { return Ok(0) };
    if !is_a(vm, gri, "WillowGame.WillowGameReplicationInfo")? {
        return Ok(0);
    }
    resident(vm, gri)?;
    let playthrough = match read(vm, gri, "CurrentPlaythrough", WHAT)? {
        (Value::Int(i), PropKind::Int) => i,
        (Value::Byte(b), PropKind::Byte { .. }) => i32::from(b),
        _ => return Err(bad(WHAT, "CurrentPlaythrough is not declared as an int or a byte")),
    };
    Ok(if playthrough < 0 { -1 } else { playthrough })
}

/// `balance`'s `PlayThroughs` entry for [`playthrough_index`], clamped to the last entry; `None` out of range.
fn playthrough_entry(vm: &Vm, balance: ObjRef, what: &str) -> Result<Option<Value>, VmError> {
    let entries = array(vm, balance, "PlayThroughs", what)?;
    let index = playthrough_index(vm)?.min(entries.len() as i32 - 1);
    if index < 0 {
        return Ok(None);
    }
    Ok(entries.get(index as usize).cloned())
}

// --- ApplyGradeCustomizations ---------------------------------------------------------------------------------------

/// What `ApplyGradeCustomizations` will do, decided write-free and load-free (section 3).
pub enum GradePlan {
    /// The answer, with nothing to run (`base_error`: the base balance's log line is due).
    Answer { answer: bool, base_error: bool },
    /// Run `behaviors` on `pawn` with `instigator`, then answer true.
    Run { pawn: ObjRef, instigator: Option<ObjRef>, behaviors: Value },
}

/// [`GradePlan`] for `balance` and the `Pawn` argument (module documentation). Reads only.
pub fn grade_plan(vm: &Vm, balance: ObjRef, pawn: Option<ObjRef>) -> Result<GradePlan, VmError> {
    const WHAT: &str = "AIPawnBalanceDefinition.ApplyGradeCustomizations";
    if !is_a(vm, balance, AI_BALANCE)? {
        return Ok(GradePlan::Answer { answer: false, base_error: true });
    }
    let Some(actor) = pawn else { return Ok(GradePlan::Answer { answer: false, base_error: false }) };
    if !is_a(vm, actor, "Engine.Pawn")? {
        return Ok(GradePlan::Answer { answer: false, base_error: false });
    }
    resident(vm, balance)?;
    resident(vm, actor)?;
    let Some(entry) = playthrough_entry(vm, balance, WHAT)? else {
        return Ok(GradePlan::Answer { answer: false, base_error: false });
    };
    let (behaviors, kind) = member(vm, &entry, "OnSpawnCustomizations", WHAT)?;
    // An array of behaviour references (review r2 of #808, item 5): any other element kind is a data error.
    if !matches!(&kind, PropKind::Array(inner) if matches!(**inner, PropKind::Object { .. })) {
        return Err(bad(WHAT, format!("OnSpawnCustomizations is declared as {kind:?}, not an array of objects")));
    }
    let instigator = object(vm, actor, "Instigator", WHAT)?;
    if behaviors.elements().is_none_or(|e| e.is_empty()) {
        return Ok(GradePlan::Answer { answer: true, base_error: false });
    }
    Ok(GradePlan::Run { pawn: actor, instigator, behaviors })
}

fn apply_grade(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "BaseBalanceDefinition.ApplyGradeCustomizations";
    let balance = this(c, WHAT)?;
    let pawn = arg_object(c, 0, WHAT)?;
    match grade_plan(c.vm, balance, pawn)? {
        GradePlan::Answer { answer, base_error } => {
            if base_error {
                c.vm.log.push(BASE_ERROR_LINE.to_string());
            }
            Ok(Value::Bool(answer))
        }
        GradePlan::Run { pawn, instigator, behaviors } => {
            // The shared runner with its write-aware policy: a refusal is prefixed only after a counted write
            // (review of #808, item 1).
            ow_behavior::kernel::run::run_behaviors_counted(c.vm, &behaviors, Some(pawn), instigator)?;
            Ok(Value::Bool(true))
        }
    }
}

// --- UpdatePlayThroughMaterial --------------------------------------------------------------------------------------

/// `UpdatePlayThroughMaterial()` (module documentation, Approved Hub Ruling R1): silent `Ok(())` when any gate fails
/// or `MeshMaterial == None`; when `MeshMaterial != None`, emits [`UPDATE_MATERIAL_HEADLESS_LINE`] under
/// [`crate::bleed_natives::HeadlessPresentation`], else refuses with typed `LayerAbsent`.
pub fn update_material(vm: &mut Vm, pawn: ObjRef) -> Result<(), VmError> {
    const WHAT: &str = "WillowAIPawn.UpdatePlayThroughMaterial";
    resident(vm, pawn)?;
    // Every field the gates read, declared first (scalar array_dim == 1).
    let mesh = scalar_object(vm, pawn, "Mesh", WHAT)?;
    let (_, state, kind) = scalar_read(vm, pawn, "BalanceDefinitionState", WHAT)?;
    if !matches!(kind, PropKind::Struct(_)) {
        return Err(bad(WHAT, "BalanceDefinitionState is not declared as a struct"));
    }
    let balance = member_object(vm, &state, "BalanceDefinition", WHAT)?;
    let (Some(_), Some(balance)) = (mesh, balance) else { return Ok(()) };
    if !is_a(vm, balance, AI_BALANCE)? {
        return Ok(());
    }
    resident(vm, balance)?;
    let Some(entry) = playthrough_entry(vm, balance, WHAT)? else { return Ok(()) };
    match member_object(vm, &entry, "MeshMaterial", WHAT)? {
        None => Ok(()),
        Some(_) => {
            if vm.parity == ParityMode::Off && vm.service::<crate::bleed_natives::HeadlessPresentation>().is_some() {
                vm.log.push(UPDATE_MATERIAL_HEADLESS_LINE.to_string());
                Ok(())
            } else {
                Err(NotYet::layer_absent(MATERIAL_SLOTS, "rendering (skeletal mesh material slots)", RECORD_GAPS).into())
            }
        }
    }
}

// --- GetCombatMusicManager ------------------------------------------------------------------------------------------

/// What the lazy creation needs, settled write-free and load-free (section 5): the manager class and the params.
fn manager_plan(vm: &mut Vm, game: ObjRef) -> Result<(ClassId, Option<ObjRef>), VmError> {
    const WHAT: &str = "WillowGameInfo.GetCombatMusicManager";
    // A class id the table holds only as a reserved reference (its layout not loaded) is the same NotRead (review r2
    // of #808, item 4).
    let Some(class) =
        vm.space.classes.by_path(MANAGER).filter(|&c| vm.space.classes.get_layout(c).is_some_and(|l| l.is_defined()))
    else {
        return Err(NotYet::not_read(MANAGER_CLASS, RECORD).into());
    };
    object(vm, game, "GlobalCombatMusicManager", WHAT)?;
    // Both destinations' declared reference types accept what is written into them, checked before anything is made
    // (review of #808, item 2): the game info's field takes the manager, the manager's field the params.
    accepts(vm, vm.space.heap.get(game)?.class, "GlobalCombatMusicManager", class, WHAT)?;
    let globals = ow_inventory::globals::world_globals(vm)?;
    resident(vm, globals)?;
    // The two definition classes from the resident class table only (review of #808, item 4): a class the table does
    // not hold is a typed NotRead, so no class is loaded into the reflection cache.
    let table = |path: &str| -> Result<ClassId, VmError> {
        vm.space.classes.by_path(path).filter(|&c| vm.space.classes.get_layout(c).is_some_and(|l| l.is_defined())).ok_or_else(|| {
            NotYet::not_read(format!("{GLOBALS_CLASS_COLD}: {path}"), RECORD).into()
        })
    };
    let gearbox = table(ow_inventory::globals::GEARBOX_GLOBALS_DEFINITION)?;
    let globals_class = table(ow_inventory::globals::GLOBALS_DEFINITION_CLASS)?;
    let definition = ow_inventory::globals::globals_definition_of(vm, globals, gearbox, globals_class, WHAT)?;
    resident(vm, definition)?;
    let params = object(vm, definition, "CombatMusicProperties", WHAT)?;
    match params {
        Some(params) => {
            resident(vm, params)?;
            accepts(vm, class, "CombatMusicParams", vm.space.heap.get(params)?.class, WHAT)?;
        }
        None => {
            declared_object(vm, class, "CombatMusicParams", WHAT)?;
        }
    }
    Ok((class, params))
}

/// The harness line of [`preload_manager_inputs`]' loads.
pub fn manager_input_line(path: &str) -> String {
    format!("harness input: preload {path} (the combat music manager's input, which the game keeps resident; UNVERIFIED)")
}

/// The combat world's set-up for the manager's lazy creation (review r2 of #808, item 1; section 2.3): ensures
/// `WillowGame.CombatMusicManager` and `WillowGame.CombatMusicParameters` are in the resident class table when present
/// in packages, and loads `TheGlobalsDefinition` and its `CombatMusicProperties` when they are unloaded handles,
/// logging each ([`manager_input_line`]); a failed load is logged and left, so the creation's own refusal shows it.
/// Off only; the number loaded.
pub fn preload_manager_inputs(vm: &mut Vm) -> Result<usize, VmError> {
    const WHAT: &str = "the combat music manager's set-up";
    if vm.parity != ParityMode::Off {
        return Ok(0);
    }
    let mut loaded = 0;
    for cls in [MANAGER, PARAMS_CLASS] {
        let defined = vm.space.classes.by_path(cls).is_some_and(|c| vm.space.classes.get_layout(c).is_some_and(|l| l.is_defined()));
        if !defined && let Ok(Some(_)) = vm.find_class_if_present(cls) {
            vm.log.push(manager_input_line(cls));
            vm.log.extend(vm.defs.take_log());
            loaded += 1;
        }
    }
    let globals = ow_inventory::globals::world_globals(vm)?;
    let Some(definition) = object(vm, globals, "TheGlobalsDefinition", WHAT)? else { return Ok(loaded) };
    let mut load = |vm: &mut Vm, o: ObjRef| -> bool {
        if !vm.defs.is_unloaded(&vm.space, o) {
            return !vm.defs.is_failed(&vm.space, o);
        }
        let path = vm.defs.handle_path(o).unwrap_or_else(|| path(vm, o));
        vm.log.push(manager_input_line(&path));
        let r = vm.defs.ensure_loaded(&mut vm.space, o);
        vm.log.extend(vm.defs.take_log());
        match r {
            Ok(()) => {
                loaded += 1;
                true
            }
            Err(e) => {
                vm.log.push(format!("harness input: preload {path}: failed ({e})"));
                false
            }
        }
    };
    if !load(vm, definition) {
        return Ok(loaded);
    }
    if let Some(params) = object(vm, definition, "CombatMusicProperties", WHAT)? {
        load(vm, params);
    }
    Ok(loaded)
}

/// The refusal for a definition class the resident class table does not hold.
pub const GLOBALS_CLASS_COLD: &str = "GetCombatMusicManager: a globals definition class not in the class table (a class \
     load is a write)";

/// `class`'s `name` declared as one object reference, else a data error.
fn declared_object(vm: &Vm, class: ClassId, name: &str, what: &str) -> Result<ClassId, VmError> {
    let path = vm.space.classes.get_layout(class).map_or_else(String::new, |l| l.path().to_string());
    let p = vm.space.prop(class, name).ok_or_else(|| bad(what, format!("{path} declares no {name}")))?;
    match vm.space.classes.decl(p).map(|d| (d.kind.clone(), d.array_dim)) {
        Some((PropKind::Object { class: c }, 1)) => Ok(c),
        other => Err(bad(what, format!("{name} is declared as {other:?}, not one object reference"))),
    }
}

/// `class`'s `name` declared as an object reference that accepts a `value_class` object, else a data error.
fn accepts(vm: &Vm, class: ClassId, name: &str, value_class: ClassId, what: &str) -> Result<(), VmError> {
    let declared = declared_object(vm, class, name, what)?;
    if !vm.space.classes.is_child_of(value_class, declared) {
        return Err(bad(what, format!("{name} is declared as a reference that does not accept the value written into it")));
    }
    Ok(())
}

/// `GetCombatMusicManager()` (module documentation).
pub fn combat_music_manager(vm: &mut Vm, game: ObjRef) -> Result<ObjRef, VmError> {
    const WHAT: &str = "WillowGameInfo.GetCombatMusicManager";
    resident(vm, game)?;
    if let Some(manager) = object(vm, game, "GlobalCombatMusicManager", WHAT)? {
        return Ok(manager);
    }
    let (class, params) = manager_plan(vm, game)?;
    let entry = marks(vm);
    let made = (|| -> Result<ObjRef, VmError> {
        // From the class defaults: the resident class default object's values when it is built, else the store
        // builds it (a load, in the commit).
        let manager = match built_default(vm, class) {
            Some(default) => {
                let slots = vm.space.heap.get(default)?.slots.clone();
                let m = vm.space.alloc(class, "CombatMusicManager", Some(game), Origin::Runtime)?;
                vm.space.heap.get_mut(m)?.slots = slots;
                vm.defs.inherit_skipped_taints(&vm.space, m, default);
                m
            }
            None => ow_vm::interp::instantiate_from_defaults(vm, class)?,
        };
        vm.space.heap.get_mut(manager)?.outer = Some(game);
        let class_of_game = vm.space.heap.get(game)?.class;
        let field = vm.space.prop(class_of_game, "GlobalCombatMusicManager").ok_or_else(|| bad(WHAT, "no GlobalCombatMusicManager"))?;
        if !vm.space.classes.decl(field).is_some_and(|d| d.array_dim == 1) {
            return Err(bad(WHAT, "GlobalCombatMusicManager is not a scalar property (array_dim != 1)"));
        }
        vm.space.write(game, PropAddr::scalar(field), Value::Object(Some(manager)))?;
        let p = vm.space.prop(class, "CombatMusicParams").ok_or_else(|| bad(WHAT, "no CombatMusicParams"))?;
        if !vm.space.classes.decl(p).is_some_and(|d| d.array_dim == 1) {
            return Err(bad(WHAT, "CombatMusicParams is not a scalar property (array_dim != 1)"));
        }
        vm.space.write(manager, PropAddr::scalar(p), Value::Object(params))?;
        Ok(manager)
    })();
    match made {
        Ok(m) => Ok(m),
        Err(e) if marks(vm) != entry => Err(ow_world::pools::after_partial_writes(e)),
        Err(e) => Err(e),
    }
}

// --- PlayerDamagedByEnemy, CalculateThreat & AddThreat --------------------------------------------------------------

/// The class default object of `class` when it is resident with all its slots (a heap read; nothing is built).
fn built_default(vm: &Vm, class: ClassId) -> Option<ObjRef> {
    let slot_count = vm.space.classes.get_layout(class).map_or(0, |l| l.slot_count() as usize);
    vm.space.heap.handles().into_iter().find(|&o| {
        vm.space.heap.get(o).is_ok_and(|x| x.class == class && matches!(x.origin, Origin::Default { .. }) && x.slots.len() >= slot_count)
    })
}

/// Validates a scalar property declaration (`array_dim == 1`) and returns its `PropId` and value.
fn scalar_read(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(ow_object::ids::PropId, Value, PropKind), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| bad(what, format!("{} declares no {name}", path(vm, o))))?;
    let decl = vm.space.classes.decl(p).ok_or_else(|| bad(what, format!("{name} undeclared")))?;
    if decl.array_dim != 1 {
        return Err(bad(what, format!("{name} has array_dim {}, expected 1", decl.array_dim)));
    }
    check_not_skipped(vm, o, p, name, what)?;
    Ok((p, vm.space.read(o, PropAddr::scalar(p))?.clone(), decl.kind.clone()))
}

fn scalar_float(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(ow_object::ids::PropId, f32), VmError> {
    match scalar_read(vm, o, name, what)? {
        (p, Value::Float(f), PropKind::Float) if f.is_finite() => Ok((p, f)),
        (_, Value::Float(f), PropKind::Float) => Err(bad(what, format!("{name} is not finite ({f})"))),
        _ => Err(bad(what, format!("{name} is not declared as a scalar float"))),
    }
}

fn scalar_bool(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(ow_object::ids::PropId, bool), VmError> {
    match scalar_read(vm, o, name, what)? {
        (p, Value::Bool(b), PropKind::Bool) => Ok((p, b)),
        _ => Err(bad(what, format!("{name} is not declared as a scalar bool"))),
    }
}

fn scalar_int(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(ow_object::ids::PropId, i32), VmError> {
    match scalar_read(vm, o, name, what)? {
        (p, Value::Int(i), PropKind::Int) => Ok((p, i)),
        _ => Err(bad(what, format!("{name} is not declared as a scalar int"))),
    }
}

fn scalar_object(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<ObjRef>, VmError> {
    match scalar_read(vm, o, name, what)? {
        (_, Value::Object(x), PropKind::Object { .. }) => Ok(x),
        _ => Err(bad(what, format!("{name} is not declared as a scalar object"))),
    }
}

fn scalar_array_len(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<usize, VmError> {
    match scalar_read(vm, o, name, what)? {
        (_, Value::Array(items), PropKind::Array(_)) => Ok(items.len()),
        _ => Err(bad(what, format!("{name} is not declared as a dynamic array"))),
    }
}

/// Checks that `class` declares `bCausedByWorld` as a scalar `Bool` (`array_dim == 1`) and returns its `PropId`.
fn damage_caused_by_world_prop(vm: &Vm, class: ClassId, what: &str) -> Result<ow_object::ids::PropId, VmError> {
    let p = vm.space.prop(class, "bCausedByWorld").ok_or_else(|| bad(what, "the damage type declares no bCausedByWorld"))?;
    match vm.space.classes.decl(p).map(|d| (&d.kind, d.array_dim)) {
        Some((PropKind::Bool, 1)) => Ok(p),
        _ => Err(bad(what, "bCausedByWorld is not declared as a scalar bool")),
    }
}

/// Reads `bCausedByWorld` from the resident CDO chain (read-only): exact class first; for purely synthetic classes not
/// in any package, walks superclasses to the nearest built CDO (defaulting to `false` if none exists). A package class
/// whose CDO is not built yet returns `NotRead` (`DAMAGE_DEFAULT`) on the read-only path.
fn caused_by_world_read_only(vm: &Vm, class: ClassId, what: &str) -> Result<bool, VmError> {
    if !vm.space.classes.get_layout(class).is_some_and(|l| l.is_defined()) {
        return Err(NotYet::not_read(DAMAGE_DEFAULT, RECORD).into());
    }
    let p = damage_caused_by_world_prop(vm, class, what)?;
    if let Some(default) = built_default(vm, class) {
        check_not_skipped(vm, default, p, "bCausedByWorld", what)?;
        return Ok(matches!(vm.space.read(default, PropAddr::scalar(p))?, Value::Bool(true)));
    }
    if vm.defs.code().key_of(class).is_some() {
        return Err(NotYet::not_read(DAMAGE_DEFAULT, RECORD).into());
    }
    let mut cursor = vm.space.classes.get_layout(class).and_then(|l| l.super_class());
    let mut steps = 0;
    while let Some(c) = cursor.filter(|_| steps < 256) {
        steps += 1;
        if vm.space.prop(c, "bCausedByWorld").is_none() {
            break;
        }
        if let Some(default) = built_default(vm, c) {
            let sup_p = damage_caused_by_world_prop(vm, c, what)?;
            check_not_skipped(vm, default, sup_p, "bCausedByWorld", what)?;
            return Ok(matches!(vm.space.read(default, PropAddr::scalar(sup_p))?, Value::Bool(true)));
        }
        if vm.defs.code().key_of(c).is_some() {
            return Err(NotYet::not_read(DAMAGE_DEFAULT, RECORD).into());
        }
        cursor = vm.space.classes.get_layout(c).and_then(|l| l.super_class());
    }
    Ok(false)
}

/// Reads `bCausedByWorld` for `PlayerDamagedByEnemy` (`&mut Vm`): checks the resident CDO first, lazily materializes a
/// package class's CDO via `DefStore::class_default` (matching native `Class.GetDefaultObject(false)`), or walks
/// superclasses for purely synthetic classes not backed by a package.
fn caused_by_world_materialize(vm: &mut Vm, class: ClassId, what: &str) -> Result<bool, VmError> {
    if !vm.space.classes.get_layout(class).is_some_and(|l| l.is_defined()) {
        return Err(NotYet::not_read(DAMAGE_DEFAULT, RECORD).into());
    }
    let p = damage_caused_by_world_prop(vm, class, what)?;
    if let Some(default) = built_default(vm, class) {
        check_not_skipped(vm, default, p, "bCausedByWorld", what)?;
        return Ok(matches!(vm.space.read(default, PropAddr::scalar(p))?, Value::Bool(true)));
    }
    if vm.defs.code().key_of(class).is_some() {
        let cls_path = vm
            .space
            .classes
            .get_layout(class)
            .map(|l| l.path().to_string())
            .ok_or_else(|| bad(what, "damage type class has no layout"))?;
        let r = vm.defs.class_default(&mut vm.space, &cls_path);
        vm.log.extend(vm.defs.take_log());
        let default = r?;
        check_not_skipped(vm, default, p, "bCausedByWorld", what)?;
        return Ok(matches!(vm.space.read(default, PropAddr::scalar(p))?, Value::Bool(true)));
    }
    let mut cursor = vm.space.classes.get_layout(class).and_then(|l| l.super_class());
    let mut steps = 0;
    while let Some(c) = cursor.filter(|_| steps < 256) {
        steps += 1;
        if vm.space.prop(c, "bCausedByWorld").is_none() {
            break;
        }
        if let Some(default) = built_default(vm, c) {
            let sup_p = damage_caused_by_world_prop(vm, c, what)?;
            check_not_skipped(vm, default, sup_p, "bCausedByWorld", what)?;
            return Ok(matches!(vm.space.read(default, PropAddr::scalar(sup_p))?, Value::Bool(true)));
        }
        if vm.defs.code().key_of(c).is_some() {
            let sup_p = damage_caused_by_world_prop(vm, c, what)?;
            let cls_path = vm
                .space
                .classes
                .get_layout(c)
                .map(|l| l.path().to_string())
                .ok_or_else(|| bad(what, "damage type superclass has no layout"))?;
            let r = vm.defs.class_default(&mut vm.space, &cls_path);
            vm.log.extend(vm.defs.take_log());
            let default = r?;
            check_not_skipped(vm, default, sup_p, "bCausedByWorld", what)?;
            return Ok(matches!(vm.space.read(default, PropAddr::scalar(sup_p))?, Value::Bool(true)));
        }
        cursor = vm.space.classes.get_layout(c).and_then(|l| l.super_class());
    }
    Ok(false)
}

/// Whether `PlayerDamagedByEnemy` reaches the threat model (`true`), or a gate stops it (`false`). Reads only.
pub fn damage_gates(vm: &Vm, manager: ObjRef, enemy: Option<ObjRef>, damage_type: Option<ClassId>) -> Result<bool, VmError> {
    const WHAT: &str = "CombatMusicManager.PlayerDamagedByEnemy";
    resident(vm, manager)?;
    // The two no-op gates first (review of #808, item 3): no params or no enemy answers before the damage default.
    let Some(params) = scalar_object(vm, manager, "CombatMusicParams", WHAT)? else { return Ok(false) };
    if enemy.is_none() {
        return Ok(false);
    }
    let caused_by_world = match damage_type {
        None => false,
        Some(class) => caused_by_world_read_only(vm, class, WHAT)?,
    };
    if caused_by_world {
        return Ok(false);
    }
    // The threat call's weight, only past the world-damage gate.
    resident(vm, params)?;
    scalar_float(vm, params, "EnemyDamagesPlayerWeight", WHAT)?;
    Ok(true)
}

/// World `TimeSeconds` from `Actors::world_info()`, checked resident and finite.
fn world_time(vm: &Vm, what: &str) -> Result<f32, VmError> {
    let Some(actors) = vm.service::<ow_world::actors::Actors>() else {
        return Err(NotYet::layer_absent("the world's WorldInfo", "ow-world (World::new)", RECORD_GAPS).into());
    };
    let Some(info) = actors.try_borrow().map_err(|_| VmError::ServiceBorrowed("Actors"))?.world_info() else {
        return Err(NotYet::layer_absent("the world's WorldInfo", "ow-world (World::new)", RECORD_GAPS).into());
    };
    resident(vm, info)?;
    Ok(scalar_float(vm, info, "TimeSeconds", what)?.1)
}

/// Reads an actor's `IBalancedActor.GetExpLevel()` value: direct scalar `ExpLevel` (`Int` or `IntAttribute`) when
/// declared, otherwise `PlayerReplicationInfo.ExpLevel` when set, otherwise `None` (absent `IBalancedActor`).
fn balanced_exp_level(vm: &Vm, actor: ObjRef, what: &str) -> Result<Option<i32>, VmError> {
    resident(vm, actor)?;
    let class = vm.space.heap.get(actor)?.class;
    if let Some(p) = vm.space.prop(class, "ExpLevel") {
        let decl = vm.space.classes.decl(p).ok_or_else(|| bad(what, "ExpLevel undeclared"))?;
        if decl.array_dim != 1 {
            return Err(bad(what, format!("ExpLevel has array_dim {}, expected 1", decl.array_dim)));
        }
        check_not_skipped(vm, actor, p, "ExpLevel", what)?;
        return match (vm.space.read(actor, PropAddr::scalar(p))?, &decl.kind) {
            (Value::Int(i), PropKind::Int) => Ok(Some(*i)),
            (Value::Int(i), PropKind::IntAttribute) => Ok(Some(*i)),
            (v, PropKind::IntAttribute) => {
                if let Some(base) = crate::hit::access::field(vm, v, "BaseValueConstant")
                    && let Value::Int(i) = base
                {
                    Ok(Some(i))
                } else {
                    Err(bad(what, format!("ExpLevel holds {}, not an int", v.kind_name())))
                }
            }
            (other, _) => Err(bad(what, format!("ExpLevel holds {}, not an int", other.kind_name()))),
        };
    }
    if vm.space.prop(class, "PlayerReplicationInfo").is_some()
        && let Some(pri) = scalar_object(vm, actor, "PlayerReplicationInfo", what)?
    {
        resident(vm, pri)?;
        let pri_class = vm.space.heap.get(pri)?.class;
        if vm.space.prop(pri_class, "ExpLevel").is_some() {
            return Ok(Some(scalar_int(vm, pri, "ExpLevel", what)?.1));
        }
    }
    Ok(None)
}

/// Multiplier field on `CombatMusicParameters` for `diff = enemy_level - player_level` (section 2.5.2; UNVERIFIED).
fn level_diff_multiplier(vm: &Vm, params: ObjRef, diff: i32, what: &str) -> Result<f32, VmError> {
    let field = match diff {
        d if d >= 5 => "EnemyThreatMultiplierWhenLevelIsPlus5",
        4 => "EnemyThreatMultiplierWhenLevelIsPlus4",
        3 => "EnemyThreatMultiplierWhenLevelIsPlus3",
        2 => "EnemyThreatMultiplierWhenLevelIsPlus2",
        1 => "EnemyThreatMultiplierWhenLevelIsPlus1",
        0 => return Ok(1.0),
        -1 => "EnemyThreatMultiplierWhenLevelIsMinus1",
        -2 => "EnemyThreatMultiplierWhenLevelIsMinus2",
        -3 => "EnemyThreatMultiplierWhenLevelIsMinus3",
        -4 => "EnemyThreatMultiplierWhenLevelIsMinus4",
        _ => "EnemyThreatMultiplierWhenLevelIsMinus5",
    };
    Ok(scalar_float(vm, params, field, what)?.1)
}

/// `CombatMusicManager.CalculateThreat(Player, Enemy, BaseWeight)` (section 2.5.2; UNVERIFIED):
/// population-cost scaling (`clamp(MaxActorCost * 0.01, 0.75, 1.0)`), then `IBalancedActor` level-difference
/// multiplier when both `Player` and `Enemy` resolve to balanced actors. Reads only.
pub fn calculate_threat(
    vm: &Vm,
    params: ObjRef,
    player: Option<ObjRef>,
    enemy: Option<ObjRef>,
    base_weight: f32,
    what: &str,
) -> Result<f32, VmError> {
    if !base_weight.is_finite() {
        return Err(bad(what, format!("BaseWeight is not finite ({base_weight})")));
    }
    resident(vm, params)?;
    // 1. Population-cost scaling via GearboxEngineGlobals.ThePopulationMaster.MaxActorCost.
    let mut weight = base_weight;
    if let Some(q) = vm.service::<ow_world::query::WorldQuery>()
        && let Some(globals) = q.try_borrow().map_err(|_| VmError::ServiceBorrowed("WorldQuery"))?.globals()
    {
        resident(vm, globals)?;
        let g_class = vm.space.heap.get(globals)?.class;
        if vm.space.prop(g_class, "ThePopulationMaster").is_some()
            && let Some(pop_master) = scalar_object(vm, globals, "ThePopulationMaster", what)?
        {
            resident(vm, pop_master)?;
            let max_cost = scalar_int(vm, pop_master, "MaxActorCost", what)?.1;
            let raw_scale = (max_cost as f32) * 0.01_f32;
            let scale = raw_scale.clamp(0.75_f32, 1.0_f32);
            weight = base_weight / scale;
            if !weight.is_finite() {
                return Err(bad(what, format!("scaled threat weight is not finite ({weight})")));
            }
        }
    }
    // 2. Player IBalancedActor candidate: WillowPlayerPawn, else Engine.Vehicle (GetAVehicle).
    let player_level = match player {
        Some(p) if is_a(vm, p, "WillowGame.WillowPlayerPawn")? || is_a(vm, p, "Engine.Vehicle")? => {
            balanced_exp_level(vm, p, what)?
        }
        _ => None,
    };
    // 3. Enemy IBalancedActor candidate: Controller.Pawn as WillowPawn, else Vehicle.Driver as WillowPawn.
    let enemy_level = match enemy {
        Some(e) if is_a(vm, e, "Engine.Controller")? => {
            resident(vm, e)?;
            if let Some(pawn) = scalar_object(vm, e, "Pawn", what)? {
                if is_a(vm, pawn, "WillowGame.WillowPawn")? {
                    balanced_exp_level(vm, pawn, what)?
                } else if is_a(vm, pawn, "Engine.Vehicle")? {
                    resident(vm, pawn)?;
                    if let Some(driver) = scalar_object(vm, pawn, "Driver", what)?
                        && is_a(vm, driver, "WillowGame.WillowPawn")?
                    {
                        balanced_exp_level(vm, driver, what)?
                    } else {
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            }
        }
        _ => None,
    };
    // 4-5. Level-difference multiplier when both balanced actors resolve.
    if let (Some(p_lvl), Some(e_lvl)) = (player_level, enemy_level) {
        let diff = e_lvl.saturating_sub(p_lvl);
        weight *= level_diff_multiplier(vm, params, diff, what)?;
    }
    if !weight.is_finite() {
        return Err(bad(what, format!("computed threat weight is not finite ({weight})")));
    }
    Ok(weight)
}

/// `CombatMusicManager.AddThreat(Delta)` (section 2.5.3; UNVERIFIED): preflights all declarations, residency, and
/// finite floats before writing `CurrentThreatValue`, `TimeOfNewCombatAction`, and `UpdateThreatDelta`.
pub fn add_threat(vm: &mut Vm, manager: ObjRef, params: ObjRef, delta: f32, what: &str) -> Result<(), VmError> {
    if !delta.is_finite() {
        return Err(bad(what, format!("AddThreat delta is not finite ({delta})")));
    }
    resident(vm, manager)?;
    resident(vm, params)?;
    let now = world_time(vm, what)?;

    let (p_current, prev) = scalar_float(vm, manager, "CurrentThreatValue", what)?;
    let (p_action_time, time_of_action) = scalar_float(vm, manager, "TimeOfNewCombatAction", what)?;
    let (_, enabled) = scalar_bool(vm, manager, "bCombatMusicManagerEnabled", what)?;
    let (_, last_timeout) = scalar_float(vm, manager, "LastTimeMusicTimedOut", what)?;
    let (_, max_moratorium) = scalar_float(vm, manager, "MaxDurationOfThisMoratorium", what)?;
    let targeted_len = scalar_array_len(vm, manager, "TargetedPlayerStates", what)?;
    let (p_update_delta, update_delta) = scalar_float(vm, manager, "UpdateThreatDelta", what)?;

    let (_, highest_allowed) = scalar_float(vm, params, "HighestThreatAllowed", what)?;
    let (_, required_if_targeted) = scalar_float(vm, params, "RequiredThreatValueIfTargeted", what)?;

    let mut new_time_of_action = time_of_action;
    let mut new_threat = prev;
    let mut new_update_delta = update_delta;

    // 1. First positive threat from zero sets TimeOfNewCombatAction = now.
    if prev == 0.0 && delta > 0.0 {
        new_time_of_action = now;
    }
    // 2. Enabled (for positive deltas) and strict moratorium check.
    let elapsed_since_timeout = now - last_timeout;
    if !elapsed_since_timeout.is_finite() {
        return Err(bad(what, format!("moratorium elapsed is not finite ({elapsed_since_timeout})")));
    }
    if (delta < 0.0 || enabled) && (elapsed_since_timeout > max_moratorium) {
        let sum = prev + delta;
        if !sum.is_finite() {
            return Err(bad(what, format!("threat sum is not finite ({sum})")));
        }
        let mut next = sum.min(highest_allowed);
        if targeted_len > 0 {
            next = next.max(required_if_targeted);
        }
        new_threat = next;
    }
    // 3. Zero floor also clears TimeOfNewCombatAction.
    if new_threat <= 0.0 {
        new_threat = 0.0;
        new_time_of_action = 0.0;
    }
    // 4. Surge accumulator tracks net positive threat increases.
    if new_threat > prev {
        new_update_delta += new_threat - prev;
        if !new_update_delta.is_finite() {
            return Err(bad(what, format!("UpdateThreatDelta is not finite ({new_update_delta})")));
        }
    }

    let entry = marks(vm);
    let commit = (|| -> Result<(), VmError> {
        vm.space.write(manager, PropAddr::scalar(p_current), Value::Float(new_threat))?;
        vm.space.write(manager, PropAddr::scalar(p_action_time), Value::Float(new_time_of_action))?;
        vm.space.write(manager, PropAddr::scalar(p_update_delta), Value::Float(new_update_delta))?;
        Ok(())
    })();
    match commit {
        Ok(()) => Ok(()),
        Err(e) if marks(vm) != entry => Err(ow_world::pools::after_partial_writes(e)),
        Err(e) => Err(e),
    }
}

fn player_damaged(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "CombatMusicManager.PlayerDamagedByEnemy";
    let manager = this(c, WHAT)?;
    let player = arg_object(c, 0, WHAT)?;
    let enemy = arg_object(c, 1, WHAT)?;
    let damage_type = if c.arg_count() > 3 {
        match c.arg(3)? {
            Value::Class(k) => *k,
            Value::Object(None) | Value::None => None,
            other => return Err(bad(WHAT, format!("DamageType holds {}, not a class", other.kind_name()))),
        }
    } else {
        None
    };
    player_damaged_with_player(c.vm, manager, player, enemy, damage_type)?;
    Ok(Value::None)
}

/// `PlayerDamagedByEnemy` with explicit `player` and `enemy` arguments (sections 2.4-2.5; UNVERIFIED): runs the gates
/// (materializing package `DamageType` CDOs lazily), then either the explicit [`ThreatModelNoOp`] stand-in (if
/// installed) or the real [`calculate_threat`] + [`add_threat`] state update.
pub fn player_damaged_with_player(
    vm: &mut Vm,
    manager: ObjRef,
    player: Option<ObjRef>,
    enemy: Option<ObjRef>,
    damage_type: Option<ClassId>,
) -> Result<(), VmError> {
    const WHAT: &str = "CombatMusicManager.PlayerDamagedByEnemy";
    let entry = marks(vm);
    let run = (|| -> Result<(), VmError> {
        resident(vm, manager)?;
        let Some(params) = scalar_object(vm, manager, "CombatMusicParams", WHAT)? else { return Ok(()) };
        if enemy.is_none() {
            return Ok(());
        }
        if let Some(class) = damage_type
            && caused_by_world_materialize(vm, class, WHAT)?
        {
            return Ok(());
        }
        resident(vm, params)?;
        let base_weight = scalar_float(vm, params, "EnemyDamagesPlayerWeight", WHAT)?.1;
        if vm.service::<ThreatModelNoOp>().is_some() {
            vm.log.push(THREAT_LINE.to_string());
            return Ok(());
        }
        let threat = calculate_threat(vm, params, player, enemy, base_weight, WHAT)?;
        add_threat(vm, manager, params, threat, WHAT)
    })();
    match run {
        Ok(()) => Ok(()),
        Err(e) if marks(vm) != entry => Err(ow_world::pools::after_partial_writes(e)),
        Err(e) => Err(e),
    }
}

/// `PlayerDamagedByEnemy` without a player argument (compatibility wrapper over [`player_damaged_with_player`]).
pub fn player_damaged_answer(vm: &mut Vm, manager: ObjRef, enemy: Option<ObjRef>, damage_type: Option<ClassId>) -> Result<(), VmError> {
    player_damaged_with_player(vm, manager, None, enemy, damage_type)
}

/// Binds the keys in Off (Reference binds nothing). Called before `bcyl_tail`'s, whose read-only
/// `GetCombatMusicManager` this lazy creation replaces.
pub fn register(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    for key in APPLY_GRADE {
        bind_fn(vm, key, apply_grade)?;
    }
    bind_fn(vm, UPDATE_MATERIAL, |c| {
        let me = this(c, "WillowAIPawn.UpdatePlayThroughMaterial")?;
        update_material(c.vm, me)?;
        Ok(Value::None)
    })?;
    bind_fn(vm, COMBAT_MUSIC, |c| {
        let me = this(c, "WillowGameInfo.GetCombatMusicManager")?;
        Ok(Value::Object(Some(combat_music_manager(c.vm, me)?)))
    })?;
    bind_fn(vm, PLAYER_DAMAGED, player_damaged)?;
    Ok(())
}

#[cfg(test)]
#[path = "combat_music_tests.rs"]
mod tests;
