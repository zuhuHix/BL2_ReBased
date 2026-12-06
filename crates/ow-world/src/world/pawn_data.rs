//! Owner: lane FIX-PAWN-DATA-B / IMPL-PLAYER-PAWN-TAIL-AND-PAWN-DATA-GAPS. AI-assisted (Claude Code; updated by
//! Antigravity / Gemini 4 Neon). The player pawn data manager: `WillowGlobals.GetPlayerPawnDataManager` and
//! `WillowPlayerPawnDataManager.FindAlreadyLoadedObject`, implemented from `docs/verification/NATIVE_PAWN_DATA.md`
//! (decision 2026-11-19-24) and `docs/verification/NATIVE_PLAYER_PAWN_TAIL_AND_PAWN_DATA_GAPS.md` sections 2-3 (#919,
//! decision 2026-12-05-46) alone. Every rule is the records' reading of the executable, **UNVERIFIED** in the running
//! game.
//!
//! **GetPlayerPawnDataManager** (section 2.1). A plain read of the globals' `ThePlayerPawnDataManager`: it creates
//! nothing and returns `None` when unset. During world initialization, the game creates the world's `WillowGlobals`
//! and runs its globals setup hook before any actor or controller script runs; the host/harness calls [`set_up`] at
//! the same point.
//!
//! **The set-up step** ([`set_up`], section 2.2). When `ThePlayerPawnDataManager` is `None`:
//! 1. picks the first live, non-pending-kill `WillowPlayerPawnDataManager` (`vm.space.live(class)` already skips CDOs
//!    and destroyed/pending-kill objects) and stores it in `ThePlayerPawnDataManager`;
//! 2. otherwise instantiates a new one from its class defaults, with no name, and stores it. The game places it in the
//!    `Transient` package and adds it to the root set; the port has no `Transient` package, so it has no outer, and
//!    nothing frees run-time objects here.
//!
//! **FindAlreadyLoadedObject(Path)** (section 3). Performs an in-memory object lookup by path without loading
//! anything:
//! - normalizes optional `Class'InnerPath'` single quotes (stripping outside the first and last `'`) and replaces `:`
//!   separators with `.`;
//! - an empty normalized path returns `None` (no `NotRead`);
//! - a single-segment normalized path (no `.`, section 3.2) matches **only** a live top-level object with
//!   `Outer == None` whose own `Name` equals the path case-insensitively (never a sub-object nested inside a package),
//!   else returns `None`;
//! - a dotted normalized path matches a live object whose full `path_name` equals the normalized path
//!   case-insensitively. Outerless runtime objects (whose full path the port cannot name) are skipped when the path's
//!   first segment is not `Transient` (case-insensitive; section 3.4); only a `Transient.*` query with an outerless
//!   name match refuses with `LayerAbsent` ([`TRANSIENT_NAMING_LAYER`]);
//! - no live match, and an installed package holds the dotted path (export-table query, loading nothing): refuses with
//!   `LayerAbsent` ([`ON_DEMAND_LOADING_LAYER`], section 3.3) so a missing harness preload does not silently drive
//!   `BodySelectClass(None)`;
//! - otherwise returns `None`.
//!
//! **Only in `ParityMode::Off`.** The C++ reference has no stand-in for either native, so under Reference both stay
//! unbound and the stub policy answers them (architecture R3).

use std::rc::Rc;

use ow_core::{NotYet, ParityMode};
use ow_object::ids::{ObjRef, PropAddr, PropId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, NativePack, Vm};
use ow_vm::error::VmError;
use ow_vm::interp::instantiate_from_defaults;
use ow_vm::path_name::path_name;

use super::component_setters::after_writes;
use crate::actors::{object, set_field};

/// The original record these natives follow.
pub const RECORD: &str = "docs/verification/NATIVE_PAWN_DATA.md";
/// The follow-up record closing open questions 1-3 and the `LoadPlayerPawnData` / `Transient` boundaries.
pub const RECORD_GAPS: &str = "docs/verification/NATIVE_PLAYER_PAWN_TAIL_AND_PAWN_DATA_GAPS.md";
/// Layer named when an installed package holds a dotted path that nothing has loaded yet (section 3.3).
pub const ON_DEMAND_LOADING_LAYER: &str = "on-demand package loading";
/// Layer named when a `Transient.*` query meets an outerless runtime object whose `Transient` outer is unmodelled (section 3.4).
pub const TRANSIENT_NAMING_LAYER: &str = "transient package naming";
/// The natives this pack binds, by registry key.
pub const GET_MANAGER: &str = "WillowGlobals.GetPlayerPawnDataManager()";
pub const FIND_LOADED: &str = "WillowPlayerPawnDataManager.FindAlreadyLoadedObject(string)";
/// The globals' field (declared `WillowPlayerPawnDataManager` in the installed package; the manager's class is read
/// from that declaration).
const FIELD: &str = "ThePlayerPawnDataManager";

/// Binds the two natives, outside Reference only (module documentation).
#[derive(Debug, Clone, Copy, Default)]
pub struct Pack;

impl NativePack for Pack {
    fn register(&self, vm: &mut Vm) -> Result<(), VmError> {
        if vm.parity != ParityMode::Reference {
            vm.register_native(GET_MANAGER, Rc::new(get_manager))?;
            vm.register_native(FIND_LOADED, Rc::new(find_loaded))?;
            // The class route's two natives (NATIVE_PLAYER_CLASS.md; lane FIX-PLAYER-CLASS).
            super::class_route::register(vm)?;
        }
        Ok(())
    }
}

fn require_resident(vm: &Vm, o: ObjRef, what: &str) -> Result<(), VmError> {
    let entry = vm.space.heap.get(o)?;
    let slotless = vm.space.classes.get_layout(entry.class).is_some_and(|l| entry.slots.len() < l.slot_count() as usize);
    if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || slotless {
        return Err(NotYet::not_read(format!("{what}: receiver is not loaded (a load is a write)"), RECORD_GAPS).into());
    }
    Ok(())
}

fn check_not_skipped(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let Some(prop) = vm.space.prop(class, name) else {
        return Ok(());
    };
    let mut cur = Some(o);
    for _ in 0..64 {
        let Some(h) = cur else {
            break;
        };
        if vm.defs.is_skipped_or_inherited(&vm.space, h, prop) {
            return Err(NotYet::not_read(format!("{what}: {name} was skipped during decode"), RECORD_GAPS).into());
        }
        cur = vm.space.heap.get(h).ok().and_then(|obj| obj.archetype);
    }
    Ok(())
}

/// The globals set-up step for `ThePlayerPawnDataManager` on `globals` (section 2.2; UNVERIFIED in game). A field
/// already set is kept; otherwise reuses the first live non-pending-kill `WillowPlayerPawnDataManager`, or creates one
/// from class defaults (preflighting the field write before creation and marking post-creation write failures
/// `after_partial_writes`). Returns the manager the field holds afterwards.
pub fn set_up(vm: &mut Vm, globals: ObjRef) -> Result<ObjRef, VmError> {
    require_resident(vm, globals, GET_MANAGER)?;
    check_not_skipped(vm, globals, FIELD, GET_MANAGER)?;
    if let Some(m) = object(&vm.space, globals, FIELD)? {
        return Ok(m);
    }
    let (prop, class) = manager_field(vm, globals)?;
    // Preflight slot writability before allocating a new manager (section 2.2).
    vm.space.heap.check_write_in(&vm.space.classes, globals, PropAddr::scalar(prop), &[], &Value::Object(None))?;
    let existing = vm
        .space
        .live(class)
        .find(|&o| !vm.defs.is_unloaded(&vm.space, o) && !vm.defs.is_failed(&vm.space, o));
    let (manager, created) = match existing {
        Some(existing) => (existing, false),
        None => (instantiate_from_defaults(vm, class)?, true),
    };
    let wrote = set_field(&mut vm.space, globals, FIELD, Value::Object(Some(manager)));
    if created {
        wrote.map_err(after_writes)?;
    } else {
        wrote?;
    }
    Ok(manager)
}

// WillowGlobals.GetPlayerPawnDataManager(): plain read of `ThePlayerPawnDataManager`, returning `None` when unset
// (section 2.1; UNVERIFIED in game).
fn get_manager(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let Some(globals) = c.this else {
        return Ok(Value::Object(None));
    };
    require_resident(c.vm, globals, GET_MANAGER)?;
    check_not_skipped(c.vm, globals, FIELD, GET_MANAGER)?;
    Ok(Value::Object(object(&c.vm.space, globals, FIELD)?))
}

/// Normalizes an object-lookup path (section 3.1): strips optional `Class'InnerPath'` quotes (only when the
/// string ends with `'`) and replaces `:` separators with `.`.
fn normalize_find_path(raw: &str) -> String {
    let inner = match (raw.find('\''), raw.rfind('\'')) {
        (Some(first), Some(last)) if first < last && last + 1 == raw.len() => &raw[first + 1..last],
        _ => raw,
    };
    inner.replace(':', ".")
}

// WillowPlayerPawnDataManager.FindAlreadyLoadedObject(Path) (section 3; UNVERIFIED in game).
fn find_loaded(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let path = match c.arg(0)? {
        Value::Str(s) => s.to_string(),
        other => {
            return Err(VmError::Script {
                function: FIND_LOADED.to_string(),
                message: format!("expected a string path, got {}", other.kind_name()),
            });
        }
    };
    let Some(me) = c.this else {
        return Ok(Value::Object(None));
    };
    Ok(Value::Object(lookup(c.vm, me, &path)?))
}

/// [`lookup`] for a caller outside the native (lane IMPL-MAYA-PAWN-FROM-ARCHETYPE, the mission bridge's player pawn,
/// NATIVE_MAYA_PAWN_SPAWN_SOURCE.md section 6 B): `any` is any object whose class chain ends at the searched root
/// (`Core.Object`); the manager itself is not needed, as the lookup reads only that root. Loads nothing.
pub fn find_already_loaded(vm: &mut Vm, any: ObjRef, path: &str) -> Result<Option<ObjRef>, VmError> {
    lookup(vm, any, path)
}

/// `FindAlreadyLoadedObject`'s in-memory path lookup (section 3; UNVERIFIED in game),
/// for the manager `me`: the object in memory, or None, or `LayerAbsent` where the port lacks on-demand package
/// loading or `Transient` package naming. `LoadPlayerPawnDataAsync` asks the same routine (NATIVE_PLAYER_CLASS.md
/// section 3 step 2).
pub(crate) fn lookup(vm: &mut Vm, me: ObjRef, raw_path: &str) -> Result<Option<ObjRef>, VmError> {
    let path = normalize_find_path(raw_path);
    if path.is_empty() {
        return Ok(None);
    }
    // Every class: the root of the manager's own class chain (`Core.Object` in the installed packages).
    let mut base = vm.space.heap.get(me)?.class;
    for _ in 0..256 {
        let Some(up) = vm.space.classes.get_layout(base).and_then(|l| l.super_class()) else {
            break;
        };
        base = up;
    }
    // Single-segment path (no `.`, section 3.2): with no outer constraint and exact-outer matching, only a live
    // top-level object whose full UE3 path has no outer (such as a top-level `Core.Package`) matches — never a loaded
    // package export (`Origin::Export`, whose outer lives in its package table) and never an outerless runtime object
    // (whose UE3 outer is `Transient`).
    if !path.contains('.') {
        let candidates: Vec<ObjRef> = vm
            .space
            .live(base)
            .filter(|o| {
                vm.space.heap.get(*o).is_ok_and(|x| vm.space.names.text(x.name).eq_ignore_ascii_case(&path))
            })
            .collect();
        for o in candidates {
            match path_name(vm, o) {
                Ok(full) if full.eq_ignore_ascii_case(&path) => return Ok(Some(o)),
                Ok(_) | Err(VmError::NotYet(_)) => continue,
                Err(e) => return Err(e),
            }
        }
        return Ok(None);
    }
    // Dotted path: only live instances (run-time objects and loaded definitions) whose own name equals the leaf can
    // match, and their full path is built only then. Outerless runtime objects live in `Transient` in UE3, so they
    // can never match a dotted path whose first segment is not `Transient` (section 3.4).
    let leaf = path.rsplit('.').next().unwrap_or_default();
    if leaf.is_empty() {
        return Ok(None);
    }
    let is_transient = path.split('.').next().is_some_and(|first| first.eq_ignore_ascii_case("Transient"));
    let candidates: Vec<ObjRef> = vm
        .space
        .live(base)
        .filter(|o| {
            vm.space.heap.get(*o).is_ok_and(|x| vm.space.names.text(x.name).eq_ignore_ascii_case(leaf))
        })
        .collect();
    let mut unnamed_transient = false;
    for o in candidates {
        match path_name(vm, o) {
            Ok(full) if full.replace(':', ".").eq_ignore_ascii_case(&path) => return Ok(Some(o)),
            Ok(_) => continue,
            Err(VmError::NotYet(_)) => {
                if is_transient {
                    unnamed_transient = true;
                }
                continue;
            }
            Err(e) => return Err(e),
        }
    }
    // Nothing in memory at that path. Whether an installed package holds it is asked of the store's export tables,
    // loading nothing: a holder (unloaded handle or unreferenced export) or unreadable candidate file is a
    // `LayerAbsent` on-demand package loading boundary (section 3.3), never `NotRead`.
    let holders = match ow_core::ObjectPath::parse(&path) {
        Ok(parsed) => Some(vm.defs.owners(&parsed)?),
        // A string that is no object path names nothing any package holds.
        Err(_) => None,
    };
    if let Some(h) = holders
        && (!h.holders.is_empty() || !h.failures.is_empty())
    {
        return Err(NotYet::layer_absent(
            format!(
                "FindAlreadyLoadedObject of {path}, which an installed package holds but nothing has loaded (the \
                 LoadPlayerPawnData family / on-demand package loading)"
            ),
            ON_DEMAND_LOADING_LAYER,
            RECORD_GAPS,
        )
        .into());
    }
    if unnamed_transient {
        return Err(NotYet::layer_absent(
            format!(
                "FindAlreadyLoadedObject of {path}: a run-time object named {leaf} has no Transient outer the port \
                 can name"
            ),
            TRANSIENT_NAMING_LAYER,
            RECORD_GAPS,
        )
        .into());
    }
    Ok(None)
}

/// The property and declared class of `globals`' scalar `ThePlayerPawnDataManager` field.
fn manager_field(vm: &Vm, globals: ObjRef) -> Result<(PropId, ow_object::ids::ClassId), VmError> {
    let class = vm.space.heap.get(globals)?.class;
    let prop = vm.space.prop(class, FIELD);
    let kind = prop
        .and_then(|p| vm.space.classes.decl(p))
        .filter(|d| d.array_dim == 1)
        .map(|d| d.kind.clone());
    match (prop, kind) {
        (Some(p), Some(PropKind::Object { class })) => Ok((p, class)),
        _ => Err(VmError::Script {
            function: GET_MANAGER.to_string(),
            message: format!("the globals object has no object property {FIELD}"),
        }),
    }
}
