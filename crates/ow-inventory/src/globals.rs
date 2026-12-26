//! Owner: lane IMPL-WILLOW-GLOBALS (decision 2026-11-19-94), extended by lane IMPL-INVENTORY-GLOBALS-GAPS
//! (decision 2026-12-05-84). The globals natives on the pickup path (slice links 6 and 7, the `make` step), coded in
//! `ParityMode::Off` from `NATIVE_WILLOW_GLOBALS.md` (#469) and
//! `NATIVE_INVENTORY_GLOBALS_AND_MATERIAL_INSTANCES_GAPS.md` section 2 (PR #956, decision 2026-12-05-83) alone. This
//! lane did not read the executable, `local/analysis/`, Ghidra, or disassembly output. Every rule is **UNVERIFIED**
//! in the running game.
//!
//! - **`WillowGlobals.GetWillowGlobals()`, `GearboxGlobals.GetGearboxGlobals()`, and
//!   `GearboxEngineGlobals.GetGearboxEngineGlobals()`** (static): the world's one globals
//!   object (`WorldQuery::set_globals`), the same on every call. A world without one is the world's own
//!   `NotYet { LayerAbsent }`, never None (None would let `PostBeginPlay` skip `AddPickup` silently). They write
//!   nothing.
//! - **`WillowGlobals.AddPickup(Pickup)`:** appends the argument, None included, at the end of `PickupList`, with no
//!   duplicate check and no event. A `PickupList` the class does not declare as a dynamic array of object references is
//!   a data error, raised before the append.
//! - **`WillowGlobals.GetGlobalsDefinition()`:** returns `TheGlobalsDefinition` with zero writes when it already holds
//!   a resident `GlobalsDefinition` (or subclass); otherwise executes the first-load path (`DefaultGlobalsDefinitionName`
//!   load, storing `TheGlobalsDefinition`, and numbering `ChallengeList.PlayerChallenges` — `ECT_LevelObject` skipping
//!   index 20 and base-game `"Fyrestone_FindChest"`, halting past 127; `ECT_DesignerTriggered` numbering
//!   `LevelChallengeOneOffIdx` from 0). Unloaded host packages/objects refuse with `NotYet { NotPorted }`.
//! - **`GlobalsDefinition.GetDropLifeSpanType(RarityLevel)`:** the `DropLifeSpanType` of the first `RarityLevelColors`
//!   entry with `MinLevel <= RarityLevel <= MaxLevel`, both ends included; 3 when none holds it (an empty array
//!   included). A pure read. A `RarityLevelColors` not declared as a dynamic array of that struct is a data error.
//! - **`GearboxGlobals.GetPopulationMaster()`:** the globals' `ThePopulationMaster`, as it is (None included).
//! - **`PopulationMaster.RemoveSpawnedActor` and `WillowPopulationMaster.RemoveSpawnedActor`:** exact write-free no-op
//!   when `TheActor` is untracked; otherwise updates `VehicleSpawnStationSlots` / `GRI.PlayerSpawnedVehicles` (on
//!   `WillowPopulationMaster`), `ActiveActorCost`, `ActorsRemovedWhileUnloaded`, `bIsDead`, `bShouldRemove`, and
//!   outermost deferred compaction. Unported live-opportunity callbacks (`OnActorDeath`, `AllActorsRemoved`,
//!   `SequenceActionLink`, `ParentEncounter`, `CloneTimer`, Kismet events) refuse write-free with `NotYet { NotPorted }`.
//! - **The preflight's schemas** ([`globals_schemas`]): the declared reference types the note names, checked before any
//!   value is read, each mismatch a data error (`VmError::Script`).
//!
//! Each native is bound by its function path when the VM declares it, and skipped when its key is already bound (the
//! mission bridge binds the two getters in its own world). Reference binds nothing here (no C++ stand-in; R3).

use std::rc::Rc;

use ow_core::{NotYet, ObjectPath, ParityMode};
use ow_object::ids::{ClassId, NameId, ObjRef, PropAddr, PropId, StructId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, NativeFn, Vm};
use ow_vm::error::VmError;

use crate::equip::{bad, field, object_of, required};

/// `WillowPlayerController.UnlockAchievementIfConditionsMet`, which reads the globals definition (lane
/// IMPL-LINK12-UNLOCK-ACHIEVEMENT).
pub mod achievement;
pub mod class_achievement;

/// The original record these natives follow.
pub const RECORD: &str = "NATIVE_WILLOW_GLOBALS.md";
/// The follow-up gaps record closing all 7 `NotRead` stops in this module (decision 2026-12-05-84, UNVERIFIED).
pub const RECORD_GAPS: &str = "docs/verification/NATIVE_INVENTORY_GLOBALS_AND_MATERIAL_INSTANCES_GAPS.md";

pub const GET_WILLOW_GLOBALS: &str = "WillowGame.WillowGlobals.GetWillowGlobals";
pub const GET_GEARBOX_GLOBALS: &str = "GearboxFramework.GearboxGlobals.GetGearboxGlobals";
pub const GET_GEARBOX_ENGINE_GLOBALS: &str = "Engine.GearboxEngineGlobals.GetGearboxEngineGlobals";
pub const ADD_PICKUP: &str = "WillowGame.WillowGlobals.AddPickup";
pub const GET_GLOBALS_DEFINITION: &str = "WillowGame.WillowGlobals.GetGlobalsDefinition";
pub const GET_DROP_LIFE_SPAN_TYPE: &str = "WillowGame.GlobalsDefinition.GetDropLifeSpanType";
pub const GET_POPULATION_MASTER: &str = "GearboxFramework.GearboxGlobals.GetPopulationMaster";
/// The class `TheGlobalsDefinition` must hold for the getter to be a read.
pub const GLOBALS_DEFINITION_CLASS: &str = "WillowGame.GlobalsDefinition";
/// The answer when no band holds the level.
pub const NO_BAND: u8 = 3;

/// Opt-in `ParityMode::Off` policy enabling clean, deterministic First-Hour fallbacks for `GetGlobalsDefinition`
/// (unready globals/definition/challenge list or missing package) and `RemoveSpawnedActor` (unready
/// `PopulationMaster`/`WorldInfo`/`GRI`/`LoadedOpportunity`, unported `Aspect.OnActorDeath`, and loaded opportunity
/// removal hooks). Every fallback rule is **UNVERIFIED** in the running game. Default `Off` and `Reference` remain
/// strict.
#[derive(Debug, Clone, Copy, Default)]
pub struct GlobalsFallbackPolicy;

/// Installs [`GlobalsFallbackPolicy`] on `vm` (idempotent; strictly no-op outside `ParityMode::Off`).
pub fn enable_globals_fallback(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    if vm.service::<GlobalsFallbackPolicy>().is_none() {
        vm.add_service(GlobalsFallbackPolicy)?;
    }
    Ok(())
}

pub(crate) fn fallback_enabled(vm: &Vm) -> bool {
    vm.parity == ParityMode::Off && vm.service::<GlobalsFallbackPolicy>().is_some()
}

/// The population master's `RemoveSpawnedActor`, which `Destroyed` calls on a non-None master: not read (section 6.3,
/// step 6).
pub const REMOVE_SPAWNED_ACTOR: [&str; 2] =
    ["GearboxFramework.PopulationMaster.RemoveSpawnedActor", "WillowGame.WillowPopulationMaster.RemoveSpawnedActor"];

/// The natives [`register`] binds in Off, by path (and the two of [`REMOVE_SPAWNED_ACTOR`]).
pub const PATHS: [&str; 7] = [
    GET_WILLOW_GLOBALS,
    GET_GEARBOX_GLOBALS,
    GET_GEARBOX_ENGINE_GLOBALS,
    ADD_PICKUP,
    GET_GLOBALS_DEFINITION,
    GET_DROP_LIFE_SPAN_TYPE,
    GET_POPULATION_MASTER,
];

/// The world's globals object (the getters' answer). None recorded is the note's *layer absent*, "the world's globals
/// object" (section 6.3, step 1); any other error passes unchanged.
pub fn world_globals(vm: &mut Vm) -> Result<ObjRef, VmError> {
    let cx = ow_attr::api::EvalCx::new(vm);
    match cx.world.globals() {
        Ok(o) => Ok(o),
        Err(e) => match VmError::from(e) {
            VmError::NotYet(n) if matches!(n.missing, ow_core::Missing::LayerAbsent(_)) => Err(NotYet::layer_absent(
                "the world's globals object",
                "the world set-up that makes it (WorldQuery::set_globals)",
                RECORD,
            )
            .into()),
            other => Err(other),
        },
    }
}

/// The declared reference types the route needs (section 6.2, step 4, and the note's last round): the field `name` on
/// `o`'s class, found through the parent chain, declared as one object reference whose class is exactly `class` (or
/// any object reference when `class` is None). A mismatch is a data error (`VmError::Script`), raised before any
/// value is read.
///
/// The declaration is checked first, then the declared class is compared with `class` by its own path, so nothing is
/// looked up and nothing loads (lane FOLLOWUP-PICKUP-RB-VALIDATION: `Vm::find_class` can load, and a load is a write
/// in an Off preflight). A declared class with no layout is `NotYet { NotPorted }`.
pub fn declared_reference(vm: &Vm, o: ObjRef, name: &str, class: Option<&str>, what: &str) -> Result<(), VmError> {
    let declared = declared_reference_to(vm, o, name, None, class.unwrap_or("object"), what).and_then(|()| {
        let own = vm.space.heap.get(o)?.class;
        match vm.space.prop(own, name).and_then(|p| vm.space.classes.decl(p)).map(|d| &d.kind) {
            Some(PropKind::Object { class: c }) => Ok(*c),
            other => Err(bad(what, format!("{name} is declared as {other:?}, not one object reference"))),
        }
    })?;
    match class {
        None => Ok(()),
        Some(path) => class_named(vm, declared, path, name, what),
    }
}

/// Whether `c`, the class a declaration names, is the class at `path`: the class table's read-only `by_path` (which
/// parses the path, so its separator equivalence holds, and neither loads nor interns) compared by id (#625 r1, item
/// 3). A different class, or a path the table does not hold, is a data error naming `name`; a declared class with no
/// layout is `NotYet { NotPorted }` (host class-load / stand-in boundary).
pub fn class_named(vm: &Vm, c: ClassId, path: &str, name: &str, what: &str) -> Result<(), VmError> {
    match vm.space.classes.get_layout(c) {
        Some(_) if vm.space.classes.by_path(path) == Some(c) => Ok(()),
        Some(l) => Err(bad(what, format!("{name} is declared as a reference to {}, not one {path}", l.path().as_str()))),
        None => Err(NotYet::not_ported(
            format!("the class {name} is declared with, not loaded (a class load is a write)"),
            RECORD_GAPS,
        )
        .into()),
    }
}

/// The class at `path` when it is ready with no load: a defined layout and loaded function and state code (lane
/// IMPL-PICKUP-RB, review r1 of #587; the test of #579's `class_ready`). `Vm::find_class` can register code even
/// when the layout is there, so a write-free preflight uses this instead. A class that is not ready is a named
/// `NotYet { NotPorted }`: host read-only class-load boundary.
pub fn ready_class(vm: &Vm, path: &str) -> Result<ClassId, VmError> {
    match vm.space.classes.by_path(path) {
        Some(c) if vm.space.classes.get_layout(c).is_some_and(|l| l.is_defined()) && vm.class_code_loaded(c) => Ok(c),
        _ => Err(NotYet::not_ported(format!("the class {path}, not loaded (a class load is a write)"), RECORD_GAPS).into()),
    }
}

/// [`declared_reference`] with no load: the wanted class through [`ready_class`] (review r1 of #587).
pub fn declared_reference_loaded(vm: &Vm, o: ObjRef, name: &str, class: Option<&str>, what: &str) -> Result<(), VmError> {
    let want = match class {
        Some(path) => Some(ready_class(vm, path)?),
        None => None,
    };
    declared_reference_to(vm, o, name, want, class.unwrap_or("object"), what)
}

/// [`declared_reference`] with the class already found (`label` names it in the error): it loads nothing.
pub fn declared_reference_to(
    vm: &Vm,
    o: ObjRef,
    name: &str,
    want: Option<ClassId>,
    label: &str,
    what: &str,
) -> Result<(), VmError> {
    let own = vm.space.heap.get(o)?.class;
    let p = vm
        .space
        .prop(own, name)
        .ok_or_else(|| bad(what, format!("{} declares no {name}", ow_attr::eval::class_path(&vm.space, o))))?;
    let declared = vm.space.classes.decl(p).map(|d| (d.kind.clone(), d.array_dim));
    match declared {
        Some((PropKind::Object { class: c }, 1)) if want.is_none_or(|w| w == c) => Ok(()),
        other => Err(bad(what, format!("{name} is declared as {other:?}, not one {label}"))),
    }
}

/// The declared struct of `RarityLevelColors`' entries.
pub const RARITY_LEVEL_COLOR: &str = "WillowGame.GlobalsDefinition.RarityLevelColor";

/// The declared type of `TheGlobalsDefinition` (on `GearboxGlobals`) and of `PickupList`'s elements.
pub const GEARBOX_GLOBALS_DEFINITION: &str = "GearboxFramework.GearboxGlobalsDefinition";
pub const PICKUP_CLASS: &str = "WillowGame.WillowPickup";

/// The schemas of section 6.2 step 4 on the globals object, checked before any value is read: `TheGlobalsDefinition`
/// (through the parent chain, declared as a `GearboxGlobalsDefinition`), `ThePopulationMaster` (an object reference)
/// and `PickupList` (a dynamic array of `WillowPickup` references).
pub fn globals_schemas(vm: &Vm, globals: ObjRef, what: &str) -> Result<(), VmError> {
    declared_reference(vm, globals, "TheGlobalsDefinition", Some(GEARBOX_GLOBALS_DEFINITION), what)?;
    declared_reference(vm, globals, "ThePopulationMaster", None, what)?;
    pickup_list_declared(vm, globals, what)
}

/// `PickupList`'s declaration on the globals' class: a dynamic array whose elements are `WillowPickup` references.
/// The declaration is checked first, then its element class by its own path ([`class_named`]; nothing loads).
pub fn pickup_list_declared(vm: &Vm, globals: ObjRef, what: &str) -> Result<(), VmError> {
    let class = vm.space.heap.get(globals)?.class;
    let p = vm.space.prop(class, "PickupList").ok_or_else(|| bad(what, "the globals declare no PickupList"))?;
    let declared = vm.space.classes.decl(p).map(|d| (d.kind.clone(), d.array_dim));
    let element = match &declared {
        Some((PropKind::Array(inner), 1)) => match inner.as_ref() {
            PropKind::Object { class } => Some(*class),
            _ => None,
        },
        _ => None,
    };
    let Some(element) = element else {
        return Err(bad(what, format!("PickupList is declared as {declared:?}, not a dynamic array of WillowPickup")));
    };
    class_named(vm, element, PICKUP_CLASS, "PickupList's elements", what)
        .map_err(|e| match e {
            VmError::Script { function, message } => VmError::Script {
                function,
                message: format!("{message} (PickupList must be a dynamic array of WillowPickup)"),
            },
            other => other,
        })
}

fn this(c: &NativeCall<'_>, what: &str) -> Result<ObjRef, VmError> {
    c.this.ok_or_else(|| bad(what, "called without an object"))
}

/// `PickupList` of `globals` as declared: a dynamic array of object references, else a data error. (The preflight
/// also checks the element class, [`globals_schemas`].)
pub fn pickup_list(vm: &Vm, globals: ObjRef, what: &str) -> Result<Vec<Value>, VmError> {
    let class = vm.space.heap.get(globals)?.class;
    let p = vm.space.prop(class, "PickupList").ok_or_else(|| bad(what, "the globals declare no PickupList"))?;
    match vm.space.classes.decl(p).map(|d| (&d.kind, d.array_dim)) {
        Some((PropKind::Array(inner), 1)) if matches!(**inner, PropKind::Object { .. }) => {}
        other => return Err(bad(what, format!("PickupList is declared as {other:?}, not a dynamic array of objects"))),
    }
    check_not_skipped(vm, globals, p, "PickupList", what)?;
    match vm.space.read(globals, PropAddr::scalar(p))? {
        Value::Array(a) => Ok(a.as_ref().clone()),
        other => Err(bad(what, format!("PickupList holds {}, not an array", other.kind_name()))),
    }
}

/// `RarityLevelColors` of `definition` as declared: a dynamic array of structs with `MinLevel`, `MaxLevel` (ints) and
/// `DropLifeSpanType` (a byte), else a data error.
pub fn rarity_bands(vm: &Vm, definition: ObjRef, what: &str) -> Result<Vec<(i32, i32, u8)>, VmError> {
    if is_unready(vm, definition) {
        return Err(lazy_definition());
    }
    let class = vm.space.heap.get(definition)?.class;
    let p = rarity_schema(vm, class, what)?;
    check_not_skipped(vm, definition, p, "RarityLevelColors", what)?;
    let entries = match vm.space.read(definition, PropAddr::scalar(p))? {
        Value::Array(a) => a.as_ref().clone(),
        other => return Err(bad(what, format!("RarityLevelColors holds {}, not an array", other.kind_name()))),
    };
    entries
        .iter()
        .map(|e| {
            let int = |name: &str| match field(vm, e, name)? {
                Value::Int(i) => Ok(i),
                other => Err(bad(what, format!("RarityLevelColor.{name} holds {}", other.kind_name()))),
            };
            let kind = match field(vm, e, "DropLifeSpanType")? {
                Value::Byte(b) => b,
                other => return Err(bad(what, format!("DropLifeSpanType holds {}", other.kind_name()))),
            };
            Ok((int("MinLevel")?, int("MaxLevel")?, kind))
        })
        .collect()
}

/// `RarityLevelColors`' declaration on `class`, checked without reading any value (the preflight runs it on the
/// declared `GlobalsDefinition` class before `TheGlobalsDefinition` is read; #469 r2, section 6.2 step 4): a dynamic
/// array of `RarityLevelColor`, whose `MinLevel` and `MaxLevel` are ints and `DropLifeSpanType` a byte.
pub fn rarity_schema(vm: &Vm, class: ClassId, what: &str) -> Result<ow_object::ids::PropId, VmError> {
    let p = vm
        .space
        .prop(class, "RarityLevelColors")
        .ok_or_else(|| bad(what, "the globals definition declares no RarityLevelColors"))?;
    let ty = match vm.space.classes.decl(p).map(|d| (&d.kind, d.array_dim)) {
        Some((PropKind::Array(inner), 1)) => match **inner {
            PropKind::Struct(ty) => ty,
            ref k => return Err(bad(what, format!("RarityLevelColors holds {k:?}, not a struct"))),
        },
        other => return Err(bad(what, format!("RarityLevelColors is declared as {other:?}, not a dynamic array"))),
    };
    // The declared struct itself, not any struct with the same field names (review r1 of #476).
    if vm.space.classes.struct_by_path(RARITY_LEVEL_COLOR) != Some(ty) {
        return Err(bad(what, format!("RarityLevelColors holds a struct that is not {RARITY_LEVEL_COLOR}")));
    }
    let layout = vm.space.classes.struct_layout(ty).ok_or_else(|| bad(what, "RarityLevelColor has no layout"))?;
    for (name, want) in [("MinLevel", "one int"), ("MaxLevel", "one int"), ("DropLifeSpanType", "one byte")] {
        let id = vm.space.names.find(name);
        let decl = id.and_then(|id| layout.field(id)).map(|(_, d)| (d.kind.clone(), d.array_dim));
        let fits = match (name, &decl) {
            ("DropLifeSpanType", Some((PropKind::Byte { .. }, 1))) => true,
            ("MinLevel" | "MaxLevel", Some((PropKind::Int, 1))) => true,
            _ => false,
        };
        if !fits {
            return Err(bad(what, format!("RarityLevelColor.{name} is declared as {decl:?}, not {want}")));
        }
    }
    Ok(p)
}

/// `GetDropLifeSpanType`'s rule (module documentation).
pub fn drop_life_span_type(bands: &[(i32, i32, u8)], level: i32) -> u8 {
    bands.iter().find(|(min, max, _)| *min <= level && level <= *max).map_or(NO_BAND, |b| b.2)
}

/// `TheGlobalsDefinition` of `globals` when it holds a `GlobalsDefinition`, else the named `NotYet` (module
/// documentation).
pub fn globals_definition(vm: &mut Vm, globals: ObjRef, what: &str) -> Result<ObjRef, VmError> {
    let gearbox = vm.find_class(GEARBOX_GLOBALS_DEFINITION)?;
    let class = vm.find_class(GLOBALS_DEFINITION_CLASS)?;
    globals_definition_of(vm, globals, gearbox, class, what)
}

/// [`globals_definition`] with its two classes already found (the declared `GearboxGlobalsDefinition` and the
/// `GlobalsDefinition` it must hold): it loads nothing and writes nothing, so a preflight may call it (review r2 of
/// #521, item 2).
pub fn globals_definition_of(
    vm: &Vm,
    globals: ObjRef,
    gearbox: ClassId,
    class: ClassId,
    what: &str,
) -> Result<ObjRef, VmError> {
    declared_reference_to(vm, globals, "TheGlobalsDefinition", Some(gearbox), GEARBOX_GLOBALS_DEFINITION, what)?;
    let d = held_definition(vm, globals, what)?;
    definition_of_class(vm, d, class)
}

/// [`globals_definition`] with no load and no code registration (review r1 of #587): both classes through
/// [`ready_class`], the same refusals otherwise, in the same order.
pub fn globals_definition_loaded(vm: &Vm, globals: ObjRef, what: &str) -> Result<ObjRef, VmError> {
    declared_reference_loaded(vm, globals, "TheGlobalsDefinition", Some(GEARBOX_GLOBALS_DEFINITION), what)?;
    let d = held_definition(vm, globals, what)?;
    let class = ready_class(vm, GLOBALS_DEFINITION_CLASS)?;
    definition_of_class(vm, d, class)
}

/// [`globals_definition`] with no class lookup that loads (lane COLD-LOAD-FIXES), for a read-only path. Both classes
/// are settled first, as `globals_definition`'s `find_class` calls are (review r1 of #708), through
/// [`resident_or_absent`]: the class table by path, because only their identity and the class chain are used (a
/// declared type and `is_child_of`, layout questions), not their code. A path no package holds is `find_class`'s own
/// error, as before. Then:
/// - `GearboxGlobalsDefinition` in the package set but not in the table: no existing declaration can name it, so the
///   declaration data error;
/// - `GlobalsDefinition` in the package set but not in the table (cold): `NotYet { NotPorted }`, "the class <path>, not
///   loaded (a class load is a write)".
pub fn globals_definition_resident(vm: &mut Vm, globals: ObjRef, what: &str) -> Result<ObjRef, VmError> {
    let gearbox = resident_or_absent(vm, GEARBOX_GLOBALS_DEFINITION)?;
    let class = resident_or_absent(vm, GLOBALS_DEFINITION_CLASS)?;
    declared_reference_to(vm, globals, "TheGlobalsDefinition", gearbox, GEARBOX_GLOBALS_DEFINITION, what)?;
    if gearbox.is_none() {
        return Err(bad(
            what,
            format!("TheGlobalsDefinition is declared as a reference to a class other than {GEARBOX_GLOBALS_DEFINITION}"),
        ));
    }
    let Some(class) = class else {
        return Err(NotYet::not_ported(
            format!("the class {GLOBALS_DEFINITION_CLASS}, not loaded (a class load is a write)"),
            RECORD_GAPS,
        )
        .into());
    };
    let d = held_definition(vm, globals, what)?;
    definition_of_class(vm, d, class)
}

/// The class at `path` in the class table (`Some`), or `None` when the table does not hold it but a package may (a
/// cold class), read-only: no package is opened and no reflection index is built (review r2 of #810, item 2). A path
/// no package can hold is the hard "class not found" (lane COLD-LOAD-FIXES, review r1 of #708): no package file of
/// that name, or the package already open and its export table without the class. A package file that is not open is
/// `None` (opening it to look is a write).
fn resident_or_absent(vm: &mut Vm, path: &str) -> Result<Option<ClassId>, VmError> {
    if let Some(c) = vm.space.classes.by_path(path) {
        return Ok(Some(c));
    }
    let not_found = || bad("the class table", format!("class not found: {path}"));
    let Some((package, rest)) = path.split_once('.') else { return Err(not_found()) };
    let store = vm.defs.packages();
    if store.paths_named(package).is_empty() {
        return Err(not_found());
    }
    let open = (0..store.loaded_count()).map(|i| store.get(i as ow_package::package::PackageId)).find(|p| {
        p.source.file_stem().is_some_and(|s| s.to_string_lossy().eq_ignore_ascii_case(package))
    });
    match open.map(|p| p.find_export(rest)) {
        Some(Ok(None) | Ok(Some(0))) => Err(not_found()),
        _ => Ok(None),
    }
}

/// Whether `o` is not loaded, failed to load, has an undefined class stub, or is short of its declared class slots.
fn is_unready(vm: &Vm, o: ObjRef) -> bool {
    let short = vm.space.heap.get(o).is_ok_and(|x| {
        vm.space
            .classes
            .get_layout(x.class)
            .is_none_or(|l| !l.is_defined() || x.slots.len() < l.slot_count() as usize)
    });
    vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || short
}

/// In `ParityMode::Off`, refuses with typed `NotYet { NotRead }` when `p` on `o` (or inherited from its
/// archetype/CDO chain) was skipped during decode.
fn check_not_skipped(vm: &Vm, o: ObjRef, p: PropId, field: &str, what: &str) -> Result<(), VmError> {
    if vm.parity == ParityMode::Off && vm.defs.is_skipped_or_inherited(&vm.space, o, p) {
        return Err(NotYet::not_read(
            format!("{what}: {}.{field} was skipped when decoded", ow_attr::eval::class_path(&vm.space, o)),
            RECORD_GAPS,
        )
        .into());
    }
    Ok(())
}

fn definition_of_class(vm: &Vm, d: ObjRef, class: ClassId) -> Result<ObjRef, VmError> {
    if vm.space.classes.is_child_of(vm.space.heap.get(d)?.class, class) { Ok(d) } else { Err(first_load()) }
}

fn first_load() -> VmError {
    NotYet::not_ported("the globals definition's first load, which numbers the challenge list", RECORD_GAPS).into()
}

/// The validated holder's definition: None is the first load, a handle not loaded yet the lazy load (review r1 of
/// #476).
fn held_definition(vm: &Vm, globals: ObjRef, what: &str) -> Result<ObjRef, VmError> {
    let class = vm.space.heap.get(globals)?.class;
    if let Some(p) = vm.space.prop(class, "TheGlobalsDefinition") {
        check_not_skipped(vm, globals, p, "TheGlobalsDefinition", what)?;
    }
    // The validated holder first (review r1 of #476): None is the first load.
    let Some(d) = object_of(&required(vm, globals, "TheGlobalsDefinition", what)?, what)? else {
        return Err(first_load());
    };
    // A definition handle not loaded yet is not loaded here: a lazy load is a write.
    if is_unready(vm, d) {
        return Err(lazy_definition());
    }
    Ok(d)
}

/// The globals definition held as a handle the definition store has not loaded: a named `NotYet { NotPorted }`, raised
/// without loading it (host lazy-load / residency boundary).
fn lazy_definition() -> VmError {
    NotYet::not_ported(
        "the globals definition's lazy load (the handle is not loaded, and a load is a write)",
        RECORD_GAPS,
    )
    .into()
}

// --- Scalar / struct property helpers for GetGlobalsDefinition & RemoveSpawnedActor ---------------------------------

fn scalar_prop(vm: &Vm, o: ObjRef, name: &str, want: &str, fits: fn(&PropKind) -> bool, what: &str) -> Result<PropId, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm
        .space
        .prop(class, name)
        .ok_or_else(|| bad(what, format!("{} declares no {name}", ow_attr::eval::class_path(&vm.space, o))))?;
    match vm.space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && fits(&d.kind) => Ok(p),
        other => Err(bad(what, format!("{name} is declared as {other:?}, not a scalar {want}"))),
    }
}

fn scalar_str(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<String, VmError> {
    let p = scalar_prop(vm, o, name, "string", |k| matches!(k, PropKind::Str), what)?;
    check_not_skipped(vm, o, p, name, what)?;
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Str(s) => Ok(s.to_string()),
        other => Err(bad(what, format!("{name} holds {}, not a string", other.kind_name()))),
    }
}

fn scalar_object_prop(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, Option<ObjRef>), VmError> {
    let p = scalar_prop(vm, o, name, "object", |k| matches!(k, PropKind::Object { .. }), what)?;
    check_not_skipped(vm, o, p, name, what)?;
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Object(r) => Ok((p, *r)),
        other => Err(bad(what, format!("{name} holds {}, not an object", other.kind_name()))),
    }
}

fn scalar_byte_prop(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, u8), VmError> {
    let p = scalar_prop(vm, o, name, "byte", |k| matches!(k, PropKind::Byte { .. }), what)?;
    check_not_skipped(vm, o, p, name, what)?;
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Byte(b) => Ok((p, *b)),
        other => Err(bad(what, format!("{name} holds {}, not a byte", other.kind_name()))),
    }
}

fn scalar_int_prop(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, i32), VmError> {
    let p = scalar_prop(vm, o, name, "int", |k| matches!(k, PropKind::Int), what)?;
    check_not_skipped(vm, o, p, name, what)?;
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Int(i) => Ok((p, *i)),
        other => Err(bad(what, format!("{name} holds {}, not an int", other.kind_name()))),
    }
}

fn scalar_object_array(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Vec<Option<ObjRef>>, VmError> {
    let p = scalar_prop(
        vm,
        o,
        name,
        "object array",
        |k| matches!(k, PropKind::Array(inner) if matches!(inner.as_ref(), PropKind::Object { .. })),
        what,
    )?;
    check_not_skipped(vm, o, p, name, what)?;
    let Value::Array(items) = vm.space.read(o, PropAddr::scalar(p))? else {
        return Err(bad(what, format!("{name} does not hold an array")));
    };
    items
        .iter()
        .map(|v| match v {
            Value::Object(r) => Ok(*r),
            other => Err(bad(what, format!("{name} element holds {}, not an object", other.kind_name()))),
        })
        .collect()
}

fn struct_scalar_field(vm: &Vm, ty: StructId, name: &str, want: &str, fits: fn(&PropKind) -> bool, what: &str) -> Result<(usize, PropKind), VmError> {
    let layout = vm
        .space
        .classes
        .struct_layout(ty)
        .ok_or_else(|| bad(what, format!("struct for {name} has no layout")))?;
    let id = vm.space.names.find(name).ok_or_else(|| bad(what, format!("struct declares no {name}")))?;
    let (idx, decl) = layout.field(id).ok_or_else(|| bad(what, format!("struct declares no {name}")))?;
    if decl.array_dim != 1 || !fits(&decl.kind) {
        return Err(bad(what, format!("{name} is declared as {:?}[{}], not a scalar {want}", decl.kind, decl.array_dim)));
    }
    Ok((idx as usize, decl.kind.clone()))
}

fn write_marks(vm: &Vm) -> (u64, u64, u64, u64) {
    (
        vm.space.heap.committed_writes(),
        vm.rng.draws(),
        vm.defs.load_transitions(),
        vm.class_code_loads(),
    )
}

fn after_writes_if(wrote: bool, e: VmError) -> VmError {
    if !wrote {
        return e;
    }
    match e {
        VmError::NotYet(n) => VmError::NotYet(n.after_partial_writes()),
        other => other,
    }
}

/// `WillowGlobals.GetGlobalsDefinition()` (`NATIVE_INVENTORY_GLOBALS_AND_MATERIAL_INSTANCES_GAPS.md` §2.2,
/// **UNVERIFIED**): returns `TheGlobalsDefinition` immediately with zero writes when it already holds a resident
/// `GlobalsDefinition`; otherwise runs the first-load branch (`DefaultGlobalsDefinitionName` load + `ChallengeList`
/// numbering: `ECT_LevelObject` skips 20 and base-game `"Fyrestone_FindChest"`, halts when incremented > 127;
/// `ECT_DesignerTriggered` numbers `LevelChallengeOneOffIdx` from 0).
fn get_globals_definition(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowGlobals.GetGlobalsDefinition";
    const ECT_LEVEL_OBJECT: u8 = 1;
    const ECT_DESIGNER_TRIGGERED: u8 = 2;

    let fallback = fallback_enabled(c.vm);
    let globals = this(c, WHAT)?;
    if is_unready(c.vm, globals) {
        if fallback {
            // UNVERIFIED Off-mode First-Hour fallback: unready globals -> None.
            return Ok(Value::Object(None));
        }
        return Err(NotYet::not_ported(format!("{WHAT}: globals object is not loaded"), RECORD_GAPS).into());
    }
    let before = write_marks(c.vm);
    let result = (|| -> Result<Value, VmError> {
        let gearbox = c.vm.find_class(GEARBOX_GLOBALS_DEFINITION)?;
        let gd_class = c.vm.find_class(GLOBALS_DEFINITION_CLASS)?;
        declared_reference_to(c.vm, globals, "TheGlobalsDefinition", Some(gearbox), GEARBOX_GLOBALS_DEFINITION, WHAT)?;
        let (holder_prop, current) = scalar_object_prop(c.vm, globals, "TheGlobalsDefinition", WHAT)?;
        if let Some(d) = current {
            let d_class = c.vm.space.heap.get(d)?.class;
            if !c.vm.space.classes.get_layout(d_class).is_some_and(|l| l.is_defined()) {
                if fallback {
                    return Ok(Value::Object(None));
                }
                return Err(lazy_definition());
            }
            if c.vm.space.classes.is_child_of(d_class, gd_class) {
                if is_unready(c.vm, d) {
                    if fallback {
                        return Ok(Value::Object(None));
                    }
                    return Err(lazy_definition());
                }
                return Ok(Value::Object(Some(d)));
            }
        }

        // First-load branch (TheGlobalsDefinition is None or not a GlobalsDefinition).
        let def_name = scalar_str(c.vm, globals, "DefaultGlobalsDefinitionName", WHAT)?;
        let loaded: Option<ObjRef> = if def_name.is_empty() {
            None
        } else if let Ok(path) = ObjectPath::parse(&def_name) {
            match c.vm.defs.find(&mut c.vm.space, &path) {
                Ok(Some(obj)) => {
                    c.vm.log.extend(c.vm.defs.take_log());
                    if c.vm.defs.is_unloaded(&c.vm.space, obj) {
                        let res = c.vm.defs.ensure_loaded(&mut c.vm.space, obj);
                        c.vm.log.extend(c.vm.defs.take_log());
                        if let Err(e) = res {
                            if matches!(
                                &e,
                                ow_defs::store::DefError::Store(ow_package::store::StoreError::PackageNotFound { .. })
                            ) {
                                if fallback {
                                    return Ok(Value::Object(None));
                                }
                                return Err(NotYet::not_ported(
                                    format!("{WHAT}: package for DefaultGlobalsDefinitionName '{def_name}' is not loaded"),
                                    RECORD_GAPS,
                                )
                                .into());
                            }
                            return Err(VmError::from(e));
                        }
                    }
                    if is_unready(c.vm, obj) {
                        if fallback {
                            return Ok(Value::Object(None));
                        }
                        return Err(lazy_definition());
                    }
                    if c.vm.space.classes.is_child_of(c.vm.space.heap.get(obj)?.class, gd_class) {
                        Some(obj)
                    } else {
                        None
                    }
                }
                Ok(None) => {
                    c.vm.log.extend(c.vm.defs.take_log());
                    if c.vm.defs.packages().paths_named(path.package()).is_empty() {
                        if fallback {
                            return Ok(Value::Object(None));
                        }
                        return Err(NotYet::not_ported(
                            format!("{WHAT}: package for DefaultGlobalsDefinitionName '{def_name}' is not loaded"),
                            RECORD_GAPS,
                        )
                        .into());
                    }
                    None
                }
                Err(e) => {
                    c.vm.log.extend(c.vm.defs.take_log());
                    if matches!(
                        &e,
                        ow_defs::store::DefError::Store(ow_package::store::StoreError::PackageNotFound { .. })
                    ) {
                        if fallback {
                            return Ok(Value::Object(None));
                        }
                        return Err(NotYet::not_ported(
                            format!("{WHAT}: package for DefaultGlobalsDefinitionName '{def_name}' is not loaded"),
                            RECORD_GAPS,
                        )
                        .into());
                    }
                    return Err(VmError::from(e));
                }
            }
        } else {
            None
        };

        // Plan ChallengeList numbering write-free before mutating TheGlobalsDefinition or any challenge.
        let mut planned_writes: Vec<(ObjRef, PropId, Value)> = Vec::new();
        if let Some(def) = loaded {
            let def_class = c.vm.space.heap.get(def)?.class;
            if c.vm.space.prop(def_class, "ChallengeList").is_some()
                && let (_, Some(challenge_list)) = scalar_object_prop(c.vm, def, "ChallengeList", WHAT)?
            {
                if is_unready(c.vm, challenge_list) {
                    if !fallback {
                        return Err(
                            NotYet::not_ported(format!("{WHAT}: ChallengeList is not loaded"), RECORD_GAPS).into(),
                        );
                    }
                } else {
                    let challenges = scalar_object_array(c.vm, challenge_list, "PlayerChallenges", WHAT)?;
                    let mut group_idx: u16 = 0;
                    let mut one_off_idx: i32 = 0;
                    for entry in challenges.into_iter().flatten() {
                        if is_unready(c.vm, entry) {
                            if fallback {
                                continue;
                            }
                            return Err(NotYet::not_ported(
                                format!("{WHAT}: ChallengeDefinition entry is not loaded"),
                                RECORD_GAPS,
                            )
                            .into());
                        }
                        let (_, ctype) = scalar_byte_prop(c.vm, entry, "ChallengeType", WHAT)?;
                        if ctype == ECT_LEVEL_OBJECT {
                            if group_idx == 20 {
                                group_idx = 21;
                            }
                            let (_, dlc) = scalar_object_prop(c.vm, entry, "DlcExpansion", WHAT)?;
                            let short_name = c.vm.space.names.text(c.vm.space.heap.get(entry)?.name);
                            if dlc.is_none() && short_name.eq_ignore_ascii_case("Fyrestone_FindChest") {
                                continue;
                            }
                            let p_grp = scalar_prop(
                                c.vm,
                                entry,
                                "LevelChallengeObjectGroupIdx",
                                "byte",
                                |k| matches!(k, PropKind::Byte { .. }),
                                WHAT,
                            )?;
                            let Ok(group_byte) = u8::try_from(group_idx) else {
                                break;
                            };
                            let val = Value::Byte(group_byte);
                            c.vm.space
                                .heap
                                .check_write_in(&c.vm.space.classes, entry, PropAddr::scalar(p_grp), &[], &val)
                                .map_err(|e| bad(WHAT, e.to_string()))?;
                            planned_writes.push((entry, p_grp, val));
                            group_idx += 1;
                            if group_idx > 127 {
                                break;
                            }
                        } else if ctype == ECT_DESIGNER_TRIGGERED {
                            let p_one = scalar_prop(
                                c.vm,
                                entry,
                                "LevelChallengeOneOffIdx",
                                "int",
                                |k| matches!(k, PropKind::Int),
                                WHAT,
                            )?;
                            let val = Value::Int(one_off_idx);
                            c.vm.space
                                .heap
                                .check_write_in(&c.vm.space.classes, entry, PropAddr::scalar(p_one), &[], &val)
                                .map_err(|e| bad(WHAT, e.to_string()))?;
                            planned_writes.push((entry, p_one, val));
                            one_off_idx = one_off_idx.wrapping_add(1);
                        }
                    }
                }
            }
        }

        // Dry-run TheGlobalsDefinition write before committing anything.
        let holder_val = Value::Object(loaded);
        c.vm.space
            .heap
            .check_write_in(&c.vm.space.classes, globals, PropAddr::scalar(holder_prop), &[], &holder_val)
            .map_err(|e| bad(WHAT, e.to_string()))?;
        c.vm.space.write(globals, PropAddr::scalar(holder_prop), holder_val.clone())?;
        for (obj, prop, val) in planned_writes {
            c.vm.space.write(obj, PropAddr::scalar(prop), val)?;
        }
        Ok(holder_val)
    })();
    result.map_err(|e| after_writes_if(write_marks(c.vm) != before, e))
}

// --- PopulationMaster / WillowPopulationMaster.RemoveSpawnedActor (§2.3) --------------------------------------------

#[derive(Default)]
struct PopulationRemoveState {
    depth: u32,
    needs_compaction: bool,
}

/// Decrements [`PopulationRemoveState::depth`] on every exit path, including panic unwind.
struct PopulationRemoveDepthGuard(Rc<std::cell::RefCell<PopulationRemoveState>>);

impl Drop for PopulationRemoveDepthGuard {
    fn drop(&mut self) {
        if let Ok(mut st) = self.0.try_borrow_mut() {
            st.depth = st.depth.saturating_sub(1);
        }
    }
}

fn build_name_based_object_path(vm: &Vm, ty: StructId, obj: Option<ObjRef>, what: &str) -> Result<Value, VmError> {
    let layout = vm
        .space
        .classes
        .struct_layout(ty)
        .ok_or_else(|| bad(what, "NameBasedObjectPath has no layout"))?;
    let mut val = vm.space.classes.zero_value(&PropKind::Struct(ty));
    let Some(st) = val.struct_mut() else {
        return Err(bad(what, "NameBasedObjectPath zero_value is not a struct"));
    };
    if let Some(target) = obj {
        if let Some(id) = vm.space.names.find("PathComponentNames")
            && let Some((base, decl)) = layout.field(id)
            && matches!(decl.kind, PropKind::Name)
        {
            let mut chain: Vec<NameId> = Vec::new();
            let mut cur = Some(target);
            for _ in 0..64 {
                let Some(o) = cur else { break };
                let x = vm.space.heap.get(o)?;
                chain.push(x.name);
                cur = x.outer;
            }
            chain.reverse();
            let cap = decl.array_dim.max(1) as usize;
            for (i, name_id) in chain.into_iter().take(cap).enumerate() {
                if let Some(slot) = st.fields.get_mut(base as usize + i) {
                    *slot = Value::Name(name_id);
                }
            }
        }
    }
    Ok(val)
}

fn struct_ref_checked<'a>(
    val: &'a Value,
    expected_ty: StructId,
    label: &str,
    what: &str,
) -> Result<&'a ow_object::value::StructValue, VmError> {
    let st = val.as_struct().ok_or_else(|| bad(what, format!("{label} is not a struct")))?;
    if st.ty != expected_ty {
        return Err(bad(what, format!("{label} has unexpected struct type")));
    }
    Ok(st)
}

fn struct_mut_checked<'a>(
    val: &'a mut Value,
    expected_ty: StructId,
    label: &str,
    what: &str,
) -> Result<&'a mut ow_object::value::StructValue, VmError> {
    let st = val.struct_mut().ok_or_else(|| bad(what, format!("{label} is not a struct")))?;
    if st.ty != expected_ty {
        return Err(bad(what, format!("{label} has unexpected struct type")));
    }
    Ok(st)
}

fn field_ref<'a>(
    st: &'a ow_object::value::StructValue,
    idx: usize,
    name: &str,
    what: &str,
) -> Result<&'a Value, VmError> {
    st.fields.get(idx).ok_or_else(|| bad(what, format!("{name} field missing")))
}

fn field_mut<'a>(
    st: &'a mut ow_object::value::StructValue,
    idx: usize,
    name: &str,
    what: &str,
) -> Result<&'a mut Value, VmError> {
    st.fields.get_mut(idx).ok_or_else(|| bad(what, format!("{name} field missing")))
}

/// `GearboxFramework.PopulationMaster.RemoveSpawnedActor` and `WillowGame.WillowPopulationMaster.RemoveSpawnedActor`
/// (`NATIVE_INVENTORY_GLOBALS_AND_MATERIAL_INSTANCES_GAPS.md` §2.3, **UNVERIFIED**).
fn remove_spawned_actor(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "PopulationMaster.RemoveSpawnedActor";
    const ROLE_AUTHORITY: u8 = 3;

    let fallback = fallback_enabled(c.vm);
    let master = this(c, WHAT)?;
    if is_unready(c.vm, master) {
        if fallback {
            // UNVERIFIED Off-mode First-Hour fallback: unready PopulationMaster -> no-op.
            return Ok(Value::None);
        }
        return Err(NotYet::not_ported(format!("{WHAT}: PopulationMaster is not loaded"), RECORD_GAPS).into());
    }
    let the_actor = match c.arg(0)? {
        Value::Object(o) | Value::Interface(o) => *o,
        Value::None => None,
        other => return Err(bad(WHAT, format!("TheActor holds {}, not an object", other.kind_name()))),
    };
    let keep_body = if c.arg_count() > 1 {
        match c.arg(1)? {
            Value::Bool(b) => *b,
            Value::None => false,
            other => return Err(bad(WHAT, format!("bKeepBody holds {}, not a bool", other.kind_name()))),
        }
    } else {
        false
    };
    let actor_died = if c.arg_count() > 2 {
        match c.arg(2)? {
            Value::Bool(b) => *b,
            Value::None => false,
            other => return Err(bad(WHAT, format!("bActorDied holds {}, not a bool", other.kind_name()))),
        }
    } else {
        false
    };

    if c.vm.service::<PopulationRemoveState>().is_none() {
        c.vm.add_service(PopulationRemoveState::default())?;
    }
    let state_svc = c
        .vm
        .service::<PopulationRemoveState>()
        .ok_or_else(|| bad(WHAT, "PopulationRemoveState missing after install"))?;
    let is_outermost = {
        let mut st = state_svc.try_borrow_mut().map_err(|_| VmError::ServiceBorrowed("PopulationRemoveState"))?;
        st.depth += 1;
        st.depth == 1
    };
    let _depth_guard = PopulationRemoveDepthGuard(state_svc);

    let result = (|| -> Result<Value, VmError> {
        let master_class = c.vm.space.heap.get(master)?.class;
        let is_willow = c
            .vm
            .space
            .classes
            .by_path("WillowGame.WillowPopulationMaster")
            .is_some_and(|w| c.vm.space.classes.is_child_of(master_class, w));

        // 1. Preflight WillowPopulationMaster.VehicleSpawnStationSlots[0..2] + GRI sync.
        struct PlannedVehicleSync {
            slots_prop: PropId,
            matched_slot: usize,
            updated_slot: Value,
            gri_sync: Option<(ObjRef, PropId, PropId, [Option<ObjRef>; 2], bool)>,
        }
        let mut planned_vehicle: Option<PlannedVehicleSync> = None;
        if is_willow {
            let slots_prop = c
                .vm
                .space
                .prop(master_class, "VehicleSpawnStationSlots")
                .ok_or_else(|| bad(WHAT, "WillowPopulationMaster declares no VehicleSpawnStationSlots"))?;
            let slot_ty = match c.vm.space.classes.decl(slots_prop) {
                Some(d) if d.array_dim == 2 => match d.kind {
                    PropKind::Struct(ty) => ty,
                    ref k => return Err(bad(WHAT, format!("VehicleSpawnStationSlots holds {k:?}, not a struct"))),
                },
                other => return Err(bad(WHAT, format!("VehicleSpawnStationSlots is declared as {other:?}, not struct[2]"))),
            };
            let (pv_arr_idx, pv_kind) = struct_scalar_field(
                c.vm,
                slot_ty,
                "PooledVehicles",
                "struct array",
                |k| matches!(k, PropKind::Array(inner) if matches!(inner.as_ref(), PropKind::Struct(_))),
                WHAT,
            )?;
            let PropKind::Array(pv_inner) = pv_kind else {
                return Err(bad(WHAT, "PooledVehicles is not an array"));
            };
            let PropKind::Struct(pv_ty) = *pv_inner else {
                return Err(bad(WHAT, "PooledVehicles element is not a struct"));
            };
            let (pv_idx_field, _) =
                struct_scalar_field(c.vm, slot_ty, "PooledVehicleIndex", "int", |k| matches!(k, PropKind::Int), WHAT)?;
            let (sv_field, _) = struct_scalar_field(
                c.vm,
                pv_ty,
                "SpawnedVehicle",
                "object",
                |k| matches!(k, PropKind::Object { .. }),
                WHAT,
            )?;

            check_not_skipped(c.vm, master, slots_prop, "VehicleSpawnStationSlots", WHAT)?;
            let mut slot_vals: [Value; 2] = [
                c.vm.space.read(master, PropAddr { prop: slots_prop, index: 0 })?.clone(),
                c.vm.space.read(master, PropAddr { prop: slots_prop, index: 1 })?.clone(),
            ];
            let mut found: Option<(usize, usize)> = None;
            'scan_slots: for (slot_i, sv) in slot_vals.iter().enumerate() {
                let st = struct_ref_checked(sv, slot_ty, "VehicleSpawnStationSlot", WHAT)?;
                let Value::Array(pvs) = field_ref(st, pv_arr_idx, "PooledVehicles", WHAT)? else {
                    return Err(bad(WHAT, "PooledVehicles is not an array"));
                };
                for (pv_i, entry) in pvs.iter().enumerate() {
                    let es = struct_ref_checked(entry, pv_ty, "PooledVehicles entry", WHAT)?;
                    let Value::Object(veh_ref) = field_ref(es, sv_field, "SpawnedVehicle", WHAT)? else {
                        return Err(bad(WHAT, "SpawnedVehicle is not an object"));
                    };
                    if *veh_ref == the_actor {
                        found = Some((slot_i, pv_i));
                        break 'scan_slots;
                    }
                }
            }

            if let Some((slot_i, matched_idx)) = found {
                // Mutate cloned slot_vals[slot_i] in memory first.
                {
                    let slot_val = slot_vals
                        .get_mut(slot_i)
                        .ok_or_else(|| bad(WHAT, "VehicleSpawnStationSlots match index out of bounds"))?;
                    let st = struct_mut_checked(slot_val, slot_ty, "VehicleSpawnStationSlot", WHAT)?;
                    let Value::Int(cur_idx) = *field_ref(st, pv_idx_field, "PooledVehicleIndex", WHAT)? else {
                        return Err(bad(WHAT, "PooledVehicleIndex is not an int"));
                    };
                    let pvs = field_mut(st, pv_arr_idx, "PooledVehicles", WHAT)?
                        .array_mut()
                        .ok_or_else(|| bad(WHAT, "PooledVehicles is not an array"))?;
                    if matched_idx >= pvs.len() {
                        return Err(bad(WHAT, "PooledVehicles match index out of bounds"));
                    }
                    pvs.remove(matched_idx);
                    let m = matched_idx as i32;
                    let new_idx = if cur_idx == m {
                        -1
                    } else if m < cur_idx {
                        cur_idx - 1
                    } else {
                        cur_idx
                    };
                    *field_mut(st, pv_idx_field, "PooledVehicleIndex", WHAT)? = Value::Int(new_idx);
                }
                let updated_slot = slot_vals
                    .get(slot_i)
                    .ok_or_else(|| bad(WHAT, "VehicleSpawnStationSlots match index out of bounds"))?
                    .clone();
                c.vm.space
                    .heap
                    .check_write_in(
                        &c.vm.space.classes,
                        master,
                        PropAddr { prop: slots_prop, index: slot_i as u32 },
                        &[],
                        &updated_slot,
                    )
                    .map_err(|e| bad(WHAT, e.to_string()))?;

                // Compute desired current vehicle per slot for GRI sync.
                let mut desired_vehicles: [Option<ObjRef>; 2] = [None, None];
                for (i, sv) in slot_vals.iter().enumerate() {
                    let st = struct_ref_checked(sv, slot_ty, "VehicleSpawnStationSlot", WHAT)?;
                    let Value::Int(idx) = *field_ref(st, pv_idx_field, "PooledVehicleIndex", WHAT)? else {
                        return Err(bad(WHAT, "PooledVehicleIndex is not an int"));
                    };
                    let Value::Array(pvs) = field_ref(st, pv_arr_idx, "PooledVehicles", WHAT)? else {
                        return Err(bad(WHAT, "PooledVehicles is not an array"));
                    };
                    if let Ok(u) = usize::try_from(idx)
                        && let Some(entry) = pvs.get(u)
                    {
                        let es = struct_ref_checked(entry, pv_ty, "PooledVehicles entry", WHAT)?;
                        if let Value::Object(v) = field_ref(es, sv_field, "SpawnedVehicle", WHAT)? {
                            desired_vehicles[i] = *v;
                        }
                    }
                }

                // Check WorldInfo.GRI (WillowGameReplicationInfo on ROLE_Authority).
                let mut gri_sync = None;
                let world_info = world_info_from_actors(c.vm)?;
                if let Some(wi) = world_info {
                    if is_unready(c.vm, wi) {
                        if !fallback {
                            return Err(NotYet::not_ported(format!("{WHAT}: WorldInfo is not loaded"), RECORD_GAPS).into());
                        }
                    } else {
                        let wi_class = c.vm.space.heap.get(wi)?.class;
                        if c.vm.space.prop(wi_class, "GRI").is_some()
                            && let (_, Some(gri)) = scalar_object_prop(c.vm, wi, "GRI", WHAT)?
                        {
                            let gri_class = c.vm.space.heap.get(gri)?.class;
                            if !c.vm.space.classes.get_layout(gri_class).is_some_and(|l| l.is_defined()) {
                                if !fallback {
                                    return Err(
                                        NotYet::not_ported(format!("{WHAT}: WorldInfo.GRI class is not loaded"), RECORD_GAPS)
                                            .into(),
                                    );
                                }
                            } else {
                                let is_wgri = c
                                    .vm
                                    .space
                                    .classes
                                    .by_path("WillowGame.WillowGameReplicationInfo")
                                    .is_some_and(|cls| c.vm.space.classes.is_child_of(gri_class, cls));
                                if is_wgri {
                                    if is_unready(c.vm, gri) {
                                        if !fallback {
                                            return Err(
                                                NotYet::not_ported(format!("{WHAT}: WorldInfo.GRI is not loaded"), RECORD_GAPS)
                                                    .into(),
                                            );
                                        }
                                    } else {
                                        let (_, role) = scalar_byte_prop(c.vm, gri, "Role", WHAT)?;
                                        if role == ROLE_AUTHORITY {
                                            let p_psv = c
                                                .vm
                                                .space
                                                .prop(gri_class, "PlayerSpawnedVehicles")
                                                .ok_or_else(|| bad(WHAT, "WillowGameReplicationInfo declares no PlayerSpawnedVehicles"))?;
                                            match c.vm.space.classes.decl(p_psv) {
                                                Some(d) if d.array_dim == 2 && matches!(d.kind, PropKind::Object { .. }) => {}
                                                other => {
                                                    return Err(bad(
                                                        WHAT,
                                                        format!("PlayerSpawnedVehicles is declared as {other:?}, not object[2]"),
                                                    ));
                                                }
                                            }
                                            let p_dirty = scalar_prop(
                                                c.vm,
                                                gri,
                                                "bNetDirty",
                                                "bool",
                                                |k| matches!(k, PropKind::Bool),
                                                WHAT,
                                            )?;
                                            check_not_skipped(c.vm, gri, p_psv, "PlayerSpawnedVehicles", WHAT)?;
                                            let mut changed = false;
                                            for (i, desired) in desired_vehicles.iter().enumerate() {
                                                let addr = PropAddr { prop: p_psv, index: i as u32 };
                                                let Value::Object(cur) = c.vm.space.read(gri, addr)? else {
                                                    return Err(bad(WHAT, "PlayerSpawnedVehicles slot is not an object"));
                                                };
                                                if *cur != *desired {
                                                    changed = true;
                                                    c.vm.space
                                                        .heap
                                                        .check_write_in(
                                                            &c.vm.space.classes,
                                                            gri,
                                                            addr,
                                                            &[],
                                                            &Value::Object(*desired),
                                                        )
                                                        .map_err(|e| bad(WHAT, e.to_string()))?;
                                                }
                                            }
                                            c.vm.space
                                                .heap
                                                .check_write_in(
                                                    &c.vm.space.classes,
                                                    gri,
                                                    PropAddr::scalar(p_dirty),
                                                    &[],
                                                    &Value::Bool(changed),
                                                )
                                                .map_err(|e| bad(WHAT, e.to_string()))?;
                                            gri_sync = Some((gri, p_psv, p_dirty, desired_vehicles, changed));
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                planned_vehicle = Some(PlannedVehicleSync {
                    slots_prop,
                    matched_slot: slot_i,
                    updated_slot,
                    gri_sync,
                });
            }
        }

        // 2. Preflight base PopulationMaster.OpportunityList scan (write-free).
        let (cost_prop, mut active_cost) = scalar_int_prop(c.vm, master, "ActiveActorCost", WHAT)?;
        let opp_prop = scalar_prop(
            c.vm,
            master,
            "OpportunityList",
            "struct array",
            |k| matches!(k, PropKind::Array(inner) if matches!(inner.as_ref(), PropKind::Struct(_))),
            WHAT,
        )?;
        let opp_decl = c
            .vm
            .space
            .classes
            .decl(opp_prop)
            .ok_or_else(|| bad(WHAT, "OpportunityList has no declaration"))?;
        let PropKind::Array(opp_inner) = &opp_decl.kind else {
            return Err(bad(WHAT, "OpportunityList is not an array"));
        };
        let PropKind::Struct(tracker_ty) = **opp_inner else {
            return Err(bad(WHAT, "OpportunityList element is not a struct"));
        };
        let (sa_arr_idx, sa_kind) = struct_scalar_field(
            c.vm,
            tracker_ty,
            "SpawnedActors",
            "struct array",
            |k| matches!(k, PropKind::Array(inner) if matches!(inner.as_ref(), PropKind::Struct(_))),
            WHAT,
        )?;
        let PropKind::Array(sa_inner) = sa_kind else {
            return Err(bad(WHAT, "SpawnedActors is not an array"));
        };
        let PropKind::Struct(sa_ty) = *sa_inner else {
            return Err(bad(WHAT, "SpawnedActors element is not a struct"));
        };
        let (sa_actor_idx, _) =
            struct_scalar_field(c.vm, sa_ty, "SpawnedActor", "object", |k| matches!(k, PropKind::Object { .. }), WHAT)?;

        check_not_skipped(c.vm, master, opp_prop, "OpportunityList", WHAT)?;
        let Value::Array(orig_opps) = c.vm.space.read(master, PropAddr::scalar(opp_prop))? else {
            return Err(bad(WHAT, "OpportunityList does not hold an array"));
        };
        let mut opps = (**orig_opps).clone();

        // First scan: find matches per tracker.
        let mut matches: Vec<(usize, usize)> = Vec::new();
        for (opp_i, tracker_val) in opps.iter().enumerate() {
            let ts = struct_ref_checked(tracker_val, tracker_ty, "OpportunityList entry", WHAT)?;
            let Value::Array(spawned) = field_ref(ts, sa_arr_idx, "SpawnedActors", WHAT)? else {
                return Err(bad(WHAT, "SpawnedActors is not an array"));
            };
            for (s_i, entry) in spawned.iter().enumerate() {
                let es = struct_ref_checked(entry, sa_ty, "SpawnedActors entry", WHAT)?;
                let Value::Object(a_ref) = field_ref(es, sa_actor_idx, "SpawnedActor", WHAT)? else {
                    return Err(bad(WHAT, "SpawnedActor is not an object"));
                };
                if *a_ref == the_actor {
                    matches.push((opp_i, s_i));
                    break;
                }
            }
        }

        let mut mark_compaction = false;
        if !matches.is_empty() {
            let (is_dead_idx, _) =
                struct_scalar_field(c.vm, sa_ty, "bIsDead", "bool", |k| matches!(k, PropKind::Bool), WHAT)?;
            let (should_rem_idx, _) =
                struct_scalar_field(c.vm, sa_ty, "bShouldRemove", "bool", |k| matches!(k, PropKind::Bool), WHAT)?;
            let (spawn_cost_idx, _) =
                struct_scalar_field(c.vm, sa_ty, "SpawnCost", "int", |k| matches!(k, PropKind::Int), WHAT)?;
            let (cflags_idx, _) =
                struct_scalar_field(c.vm, sa_ty, "CreationFlags", "int", |k| matches!(k, PropKind::Int), WHAT)?;
            let (reuse_idx, _) =
                struct_scalar_field(c.vm, sa_ty, "Reuse", "bool", |k| matches!(k, PropKind::Bool), WHAT)?;
            let (factory_idx, _) = struct_scalar_field(
                c.vm,
                sa_ty,
                "SpawnFactory",
                "object",
                |k| matches!(k, PropKind::Object { .. }),
                WHAT,
            )?;
            let (loaded_opp_idx, _) = struct_scalar_field(
                c.vm,
                tracker_ty,
                "LoadedOpportunity",
                "object",
                |k| matches!(k, PropKind::Object { .. }),
                WHAT,
            )?;
            let (outermost_name_idx, _) = struct_scalar_field(
                c.vm,
                tracker_ty,
                "OpportunityOutermostName",
                "name",
                |k| matches!(k, PropKind::Name),
                WHAT,
            )?;

            for &(opp_i, s_i) in &matches {
                let (was_dead, spawn_cost, cflags, reuse, spawn_factory, loaded_opp, outermost_name) = {
                    let opp_val = opps
                        .get(opp_i)
                        .ok_or_else(|| bad(WHAT, "OpportunityList match index out of bounds"))?;
                    let ts = struct_ref_checked(opp_val, tracker_ty, "OpportunityList entry", WHAT)?;
                    let Value::Object(loaded_opp) = *field_ref(ts, loaded_opp_idx, "LoadedOpportunity", WHAT)? else {
                        return Err(bad(WHAT, "LoadedOpportunity is not an object"));
                    };
                    let Value::Name(outermost_name) =
                        *field_ref(ts, outermost_name_idx, "OpportunityOutermostName", WHAT)?
                    else {
                        return Err(bad(WHAT, "OpportunityOutermostName is not a name"));
                    };
                    let Value::Array(spawned) = field_ref(ts, sa_arr_idx, "SpawnedActors", WHAT)? else {
                        return Err(bad(WHAT, "SpawnedActors is not an array"));
                    };
                    let entry_val = spawned
                        .get(s_i)
                        .ok_or_else(|| bad(WHAT, "SpawnedActors match index out of bounds"))?;
                    let es = struct_ref_checked(entry_val, sa_ty, "SpawnedActors entry", WHAT)?;
                    let Value::Bool(was_dead) = *field_ref(es, is_dead_idx, "bIsDead", WHAT)? else {
                        return Err(bad(WHAT, "bIsDead is not a bool"));
                    };
                    let Value::Int(spawn_cost) = *field_ref(es, spawn_cost_idx, "SpawnCost", WHAT)? else {
                        return Err(bad(WHAT, "SpawnCost is not an int"));
                    };
                    let Value::Int(cflags) = *field_ref(es, cflags_idx, "CreationFlags", WHAT)? else {
                        return Err(bad(WHAT, "CreationFlags is not an int"));
                    };
                    let Value::Bool(reuse) = *field_ref(es, reuse_idx, "Reuse", WHAT)? else {
                        return Err(bad(WHAT, "Reuse is not a bool"));
                    };
                    let Value::Object(spawn_factory) = *field_ref(es, factory_idx, "SpawnFactory", WHAT)? else {
                        return Err(bad(WHAT, "SpawnFactory is not an object"));
                    };
                    (was_dead, spawn_cost, cflags, reuse, spawn_factory, loaded_opp, outermost_name)
                };

                if !was_dead {
                    active_cost = active_cost.wrapping_sub(spawn_cost);
                    if actor_died && let Some(opp_obj) = loaded_opp {
                        if is_unready(c.vm, opp_obj) {
                            if !fallback {
                                return Err(NotYet::not_ported(
                                    format!("{WHAT}: LoadedOpportunity is not loaded"),
                                    RECORD_GAPS,
                                )
                                .into());
                            }
                        } else {
                            let opp_class = c.vm.space.heap.get(opp_obj)?.class;
                            let has_aspect = c.vm.space.prop(opp_class, "Aspect").is_some()
                                && scalar_object_prop(c.vm, opp_obj, "Aspect", WHAT)?.1.is_some();
                            let has_aspects = c.vm.space.prop(opp_class, "Aspects").is_some()
                                && scalar_object_array(c.vm, opp_obj, "Aspects", WHAT)?
                                    .into_iter()
                                    .any(|e| e.is_some());
                            if (has_aspect || has_aspects) && !fallback {
                                return Err(NotYet::not_ported(
                                    format!("{WHAT}: LoadedOpportunity Aspect.OnActorDeath script dispatch"),
                                    RECORD_GAPS,
                                )
                                .into());
                            }
                        }
                    }

                    let outermost_text = c.vm.space.names.text(outermost_name);
                    if outermost_name != NameId::NONE
                        && !outermost_text.is_empty()
                        && !outermost_text.eq_ignore_ascii_case("None")
                    {
                        if the_actor.is_some() && loaded_opp.is_some() {
                            if !fallback {
                                return Err(NotYet::not_ported(
                                    format!("{WHAT}: loaded PopulationOpportunity removal hook"),
                                    RECORD_GAPS,
                                )
                                .into());
                            }
                            // UNVERIFIED Off-mode First-Hour fallback: skip unported loaded opportunity removal hook.
                        } else {
                            // Unloaded opportunity (or null TheActor): append RemovedPopulationActor to ActorsRemovedWhileUnloaded.
                            let (rem_arr_idx, rem_kind) = struct_scalar_field(
                                c.vm,
                                tracker_ty,
                                "ActorsRemovedWhileUnloaded",
                                "struct array",
                                |k| matches!(k, PropKind::Array(inner) if matches!(inner.as_ref(), PropKind::Struct(_))),
                                WHAT,
                            )?;
                            let PropKind::Array(rem_inner) = rem_kind else {
                                return Err(bad(WHAT, "ActorsRemovedWhileUnloaded is not an array"));
                            };
                            let PropKind::Struct(rem_ty) = *rem_inner else {
                                return Err(bad(WHAT, "ActorsRemovedWhileUnloaded element is not a struct"));
                            };
                            let (r_reuse_idx, _) = struct_scalar_field(
                                c.vm,
                                rem_ty,
                                "bReuseActor",
                                "bool",
                                |k| matches!(k, PropKind::Bool),
                                WHAT,
                            )?;
                            let (r_cflags_idx, _) = struct_scalar_field(
                                c.vm,
                                rem_ty,
                                "CreationFlags",
                                "int",
                                |k| matches!(k, PropKind::Int),
                                WHAT,
                            )?;
                            let (r_fp_idx, r_fp_kind) = struct_scalar_field(
                                c.vm,
                                rem_ty,
                                "FactoryPath",
                                "struct",
                                |k| matches!(k, PropKind::Struct(_)),
                                WHAT,
                            )?;
                            let PropKind::Struct(fp_ty) = r_fp_kind else {
                                return Err(bad(WHAT, "FactoryPath is not a struct"));
                            };
                            let mut rem_val = c.vm.space.classes.zero_value(&PropKind::Struct(rem_ty));
                            let fp_val = build_name_based_object_path(c.vm, fp_ty, spawn_factory, WHAT)?;
                            {
                                let rem_st = struct_mut_checked(&mut rem_val, rem_ty, "RemovedPopulationActor", WHAT)?;
                                *field_mut(rem_st, r_reuse_idx, "bReuseActor", WHAT)? = Value::Bool(reuse);
                                *field_mut(rem_st, r_cflags_idx, "CreationFlags", WHAT)? = Value::Int(cflags);
                                *field_mut(rem_st, r_fp_idx, "FactoryPath", WHAT)? = fp_val;
                            }
                            let opp_val = opps
                                .get_mut(opp_i)
                                .ok_or_else(|| bad(WHAT, "OpportunityList match index out of bounds"))?;
                            let ts_mut = struct_mut_checked(opp_val, tracker_ty, "OpportunityList entry", WHAT)?;
                            let rem_arr = field_mut(ts_mut, rem_arr_idx, "ActorsRemovedWhileUnloaded", WHAT)?
                                .array_mut()
                                .ok_or_else(|| bad(WHAT, "ActorsRemovedWhileUnloaded is not an array"))?;
                            rem_arr.push(rem_val);
                        }
                    }
                }

                // Entry disposition (runs even if bIsDead was already true).
                let opp_val = opps
                    .get_mut(opp_i)
                    .ok_or_else(|| bad(WHAT, "OpportunityList match index out of bounds"))?;
                let ts_mut = struct_mut_checked(opp_val, tracker_ty, "OpportunityList entry", WHAT)?;
                let sa_arr = field_mut(ts_mut, sa_arr_idx, "SpawnedActors", WHAT)?
                    .array_mut()
                    .ok_or_else(|| bad(WHAT, "SpawnedActors is not an array"))?;
                let entry_val = sa_arr
                    .get_mut(s_i)
                    .ok_or_else(|| bad(WHAT, "SpawnedActors match index out of bounds"))?;
                let es_mut = struct_mut_checked(entry_val, sa_ty, "SpawnedActors entry", WHAT)?;
                if !keep_body {
                    *field_mut(es_mut, should_rem_idx, "bShouldRemove", WHAT)? = Value::Bool(true);
                    mark_compaction = true;
                } else {
                    *field_mut(es_mut, is_dead_idx, "bIsDead", WHAT)? = Value::Bool(true);
                }
            }
        }

        let do_compact = {
            let svc = c
                .vm
                .service::<PopulationRemoveState>()
                .ok_or_else(|| bad(WHAT, "PopulationRemoveState missing"))?;
            let st = svc.try_borrow().map_err(|_| VmError::ServiceBorrowed("PopulationRemoveState"))?;
            is_outermost && (mark_compaction || st.needs_compaction)
        };
        if do_compact {
            let (should_rem_idx, _) =
                struct_scalar_field(c.vm, sa_ty, "bShouldRemove", "bool", |k| matches!(k, PropKind::Bool), WHAT)?;
            for tracker_val in &mut opps {
                let ts_mut = struct_mut_checked(tracker_val, tracker_ty, "OpportunityList entry", WHAT)?;
                let sa_arr = field_mut(ts_mut, sa_arr_idx, "SpawnedActors", WHAT)?
                    .array_mut()
                    .ok_or_else(|| bad(WHAT, "SpawnedActors is not an array"))?;
                sa_arr.retain(|entry| {
                    !matches!(
                        entry.as_struct().and_then(|s| s.fields.get(should_rem_idx)),
                        Some(Value::Bool(true))
                    )
                });
            }
        }

        let need_opp_write = !matches.is_empty() || do_compact;
        if need_opp_write {
            c.vm.space
                .heap
                .check_write_in(&c.vm.space.classes, master, PropAddr::scalar(cost_prop), &[], &Value::Int(active_cost))
                .map_err(|e| bad(WHAT, e.to_string()))?;
            c.vm.space
                .heap
                .check_write_in(
                    &c.vm.space.classes,
                    master,
                    PropAddr::scalar(opp_prop),
                    &[],
                    &Value::array(opps.clone()),
                )
                .map_err(|e| bad(WHAT, e.to_string()))?;
        }

        // 3. Commit writes (preflight succeeded cleanly).
        if let Some(pv) = planned_vehicle {
            c.vm.space.write(
                master,
                PropAddr { prop: pv.slots_prop, index: pv.matched_slot as u32 },
                pv.updated_slot,
            )?;
            if let Some((gri, p_psv, p_dirty, desired, changed)) = pv.gri_sync {
                for (i, d) in desired.into_iter().enumerate() {
                    let addr = PropAddr { prop: p_psv, index: i as u32 };
                    if *c.vm.space.read(gri, addr)? != Value::Object(d) {
                        c.vm.space.write(gri, addr, Value::Object(d))?;
                    }
                }
                c.vm.space.write(gri, PropAddr::scalar(p_dirty), Value::Bool(changed))?;
            }
        }
        if need_opp_write {
            c.vm.space.write(master, PropAddr::scalar(cost_prop), Value::Int(active_cost))?;
            c.vm.space.write(master, PropAddr::scalar(opp_prop), Value::array(opps))?;
        }
        if do_compact || mark_compaction {
            let svc = c
                .vm
                .service::<PopulationRemoveState>()
                .ok_or_else(|| bad(WHAT, "PopulationRemoveState missing"))?;
            let mut st = svc.try_borrow_mut().map_err(|_| VmError::ServiceBorrowed("PopulationRemoveState"))?;
            st.needs_compaction = !do_compact;
        }
        Ok(Value::None)
    })();

    result
}

fn world_info_from_actors(vm: &Vm) -> Result<Option<ObjRef>, VmError> {
    match vm.service::<ow_world::actors::Actors>() {
        Some(actors) => Ok(actors
            .try_borrow()
            .map_err(|_| VmError::ServiceBorrowed("Actors"))?
            .world_info()),
        None => Ok(None),
    }
}

fn add_pickup(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowGlobals.AddPickup";
    let globals = this(c, WHAT)?;
    let pickup = c.arg(0)?.clone();
    // The declared element class, exactly WillowPickup, before the list is read (review r1 of #476).
    pickup_list_declared(c.vm, globals, WHAT)?;
    let mut list = pickup_list(c.vm, globals, WHAT)?;
    let class = c.vm.space.heap.get(globals)?.class;
    let p = c.vm.space.prop(class, "PickupList").ok_or_else(|| bad(WHAT, "the globals declare no PickupList"))?;
    let entry = match pickup {
        Value::Object(o) | Value::Interface(o) => Value::Object(o),
        other => return Err(bad(WHAT, format!("the pickup is {}, not an object", other.kind_name()))),
    };
    list.push(entry);
    c.vm.space.write(globals, PropAddr::scalar(p), Value::array(list))?;
    Ok(Value::None)
}

fn get_drop_life_span_type(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "GlobalsDefinition.GetDropLifeSpanType";
    let definition = this(c, WHAT)?;
    let level = match c.arg(0)? {
        Value::Int(i) => *i,
        other => return Err(bad(WHAT, format!("the rarity level is {}, not an int", other.kind_name()))),
    };
    let bands = rarity_bands(c.vm, definition, WHAT)?;
    Ok(Value::Byte(drop_life_span_type(&bands, level)))
}

/// Binds the module's natives in `ParityMode::Off` (module documentation).
pub fn register(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    let natives: [(&str, NativeFn); 7] = [
        (GET_WILLOW_GLOBALS, Rc::new(|c: &mut NativeCall<'_>| Ok(Value::Object(Some(world_globals(c.vm)?))))),
        (GET_GEARBOX_GLOBALS, Rc::new(|c: &mut NativeCall<'_>| Ok(Value::Object(Some(world_globals(c.vm)?))))),
        (GET_GEARBOX_ENGINE_GLOBALS, Rc::new(|c: &mut NativeCall<'_>| Ok(Value::Object(Some(world_globals(c.vm)?))))),
        (ADD_PICKUP, Rc::new(add_pickup)),
        (GET_GLOBALS_DEFINITION, Rc::new(get_globals_definition)),
        (GET_DROP_LIFE_SPAN_TYPE, Rc::new(get_drop_life_span_type)),
        (
            GET_POPULATION_MASTER,
            Rc::new(|c: &mut NativeCall<'_>| {
                const WHAT: &str = "GearboxGlobals.GetPopulationMaster";
                let globals = this(c, WHAT)?;
                let class = c.vm.space.heap.get(globals)?.class;
                if let Some(p) = c.vm.space.prop(class, "ThePopulationMaster") {
                    check_not_skipped(c.vm, globals, p, "ThePopulationMaster", WHAT)?;
                }
                required(c.vm, globals, "ThePopulationMaster", WHAT)
            }),
        ),
    ];
    let remove_fn: NativeFn = Rc::new(remove_spawned_actor);
    let natives = natives.into_iter().chain(REMOVE_SPAWNED_ACTOR.map(|p| (p, remove_fn.clone())));
    for (path, f) in natives {
        let Ok(id) = vm.find_function(path) else { continue };
        if !vm.function(id).is_some_and(|d| d.is_native()) {
            continue;
        }
        if !vm.is_bound(id) {
            vm.register_native_for(id, f)?;
        }
    }
    achievement::register(vm)?;
    class_achievement::register(vm)
}

#[cfg(test)]
#[path = "globals_tests.rs"]
mod tests;
