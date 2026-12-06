//! Owner: lane IMPL-ALL-NAVIGATION-POINTS (decision 2026-11-19-125), completed by lane IMPL-NAV-POINTS-GAPS
//! (decision 2026-12-05-71). AI-assisted (Claude Code, Antigravity). The engine iterator
//! `WorldInfo.AllNavigationPoints(BaseClass, out N)`, link 1's stop in `GameInfo.FindPlayerStart` (a `Teleporter` walk)
//! and `GameInfo.ChoosePlayerStart` (a `PlayerStart` walk).
//!
//! **Clean room.** Implemented strictly from `docs/verification/NATIVE_NAV_POINTS_AND_WEAPON_MATERIAL_GAPS.md`
//! (decision `2026-12-05-70`) and `docs/verification/NATIVE_MAP_LOAD.md` section 5; this lane did not read the
//! executable. **Every behavioral rule is UNVERIFIED in the running game.** Off only: `World::new` binds it outside
//! `ParityMode::Reference`, and `ParityMode::Reference` remains unbound.
//!
//! **Behavior and boundaries (`ParityMode::Off`):**
//! - Start at `WorldInfo.NavigationPointList` and follow `NavigationPoint.nextNavigationPoint` in list order, without
//!   consulting `Level.Actors` or actor deletion flags (`bDeleteMe`, `bPendingDelete`, or the heap destroyed bit):
//!   placed points outside `NavigationPointList` are ignored, unplaced points linked in the list are visited, and
//!   deleted/pending-delete entries still linked in the list are visited.
//! - `BaseClass == None` (or `Engine.NavigationPoint`) takes the unfiltered path yielding every entry in list order;
//!   otherwise yields entries satisfying `is_child_of(class, BaseClass)` in list order.
//! - Corrupt list invariants (cycles, dangling references, non-`NavigationPoint` entries, missing or non-scalar/wrong-
//!   kind `NavigationPointList`/`nextNavigationPoint` declarations) return `VmError::Script` before yielding anything.
//! - Unloaded, failed, or short/slotless stand-in `WorldInfo` or list nodes (or undefined class stubs) return
//!   `NotYet { NotPorted }` (write-free and load-free residency boundary) before yielding anything; skipped-on-decode
//!   `NavigationPointList` / `nextNavigationPoint` tags (`DefStore::is_skipped_or_inherited`) refuse write-free with
//!   `NotYet { NotRead }`.

use std::rc::Rc;

use ow_core::{DetSet, NotYet};
use ow_defs::DefStore;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, ObjRef, PropAddr};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{IteratorResult, NativeCall, Vm};
use ow_vm::error::VmError;

/// The native key, as the installed declaration carries it.
pub const KEY: &str = "WorldInfo.AllNavigationPoints(class,object)";
/// The original decision record.
pub const RECORD: &str = "docs/decisions/2026-11/2026-11-19-125-all-navigation-points-in-off.md";
/// The analyst record closing all 7 remaining `NotRead` stops (decision `2026-12-05-70`).
pub const GAPS_RECORD: &str = "docs/verification/NATIVE_NAV_POINTS_AND_WEAPON_MATERIAL_GAPS.md";
/// The navigation point base class.
pub const NAVIGATION_POINT: &str = "Engine.NavigationPoint";

const UNIT: &str = "WorldInfo.AllNavigationPoints";

fn bad(message: String) -> VmError {
    VmError::Script { function: UNIT.to_string(), message }
}

fn not_ported(what: String) -> VmError {
    NotYet::not_ported(what, GAPS_RECORD).into()
}

/// Binds the iterator by key (Off only; the caller checks the mode).
pub(crate) fn register(vm: &mut Vm) -> Result<(), VmError> {
    vm.register_iterator(KEY, Rc::new(all_navigation_points))
}

fn all_navigation_points(c: &mut NativeCall<'_>) -> Result<IteratorResult, VmError> {
    let me = c.this.ok_or_else(|| bad("called with no WorldInfo".to_string()))?;
    let base = match c.arg(0)? {
        Value::Class(k) => *k,
        Value::Object(None) | Value::None => None,
        other => return Err(bad(format!("BaseClass holds {}, not a class", other.kind_name()))),
    };
    let points = navigation_points_in(&c.vm.space, Some(&c.vm.defs), me)?;
    let items = points
        .into_iter()
        .filter(|&(_, class)| match base {
            None => true,
            Some(base_class) => c.vm.space.classes.is_child_of(class, base_class),
        })
        .map(|(o, _)| Value::Object(Some(o)))
        .collect();
    Ok(IteratorResult::new(1, items))
}

/// The receiver's navigation list in order, each point with its class (`NATIVE_NAV_POINTS_AND_WEAPON_MATERIAL_GAPS.md`
/// section 1.2). Reads only; does not consult `Actors` (`_placed` is ignored and kept only for signature stability).
pub fn navigation_points(
    space: &ObjectSpace,
    world_info: ObjRef,
    _placed: &[ObjRef],
) -> Result<Vec<(ObjRef, ClassId)>, VmError> {
    navigation_points_in(space, None, world_info)
}

fn navigation_points_in(
    space: &ObjectSpace,
    defs: Option<&DefStore>,
    world_info: ObjRef,
) -> Result<Vec<(ObjRef, ClassId)>, VmError> {
    if !space.heap.contains(world_info) {
        return Err(bad(format!("dangling WorldInfo reference ({world_info:?})")));
    }
    require_resident(space, defs, world_info, "WorldInfo")?;
    let mut cur = object_field(space, defs, world_info, "NavigationPointList")?;
    let mut visited: DetSet<ObjRef> = DetSet::new();
    let mut out: Vec<(ObjRef, ClassId)> = Vec::new();
    while let Some(o) = cur {
        if !visited.insert(o) {
            return Err(bad(format!("corrupt cyclic NavigationPointList at {o:?}")));
        }
        if !space.heap.contains(o) {
            return Err(bad(format!("dangling reference in NavigationPointList ({o:?})")));
        }
        let class = space.heap.get(o)?.class;
        if !is_navigation_point_class(space, class)? {
            return Err(bad(format!(
                "corrupt non-NavigationPoint entry in NavigationPointList ({})",
                ow_attr::eval::class_path(space, o)
            )));
        }
        require_resident(space, defs, o, "a NavigationPointList entry")?;
        out.push((o, class));
        cur = object_field(space, defs, o, "nextNavigationPoint")?;
    }
    Ok(out)
}

/// Checks whether `class` derives from `Engine.NavigationPoint` without loading; refuses unloaded/undefined class
/// stubs (`!is_defined()`) with `NotYet { NotPorted }` so an unloaded subclass is never misclassified.
fn is_navigation_point_class(space: &ObjectSpace, class: ClassId) -> Result<bool, VmError> {
    let mut cur = Some(class);
    let mut steps = 0usize;
    while let Some(c) = cur {
        steps += 1;
        if steps > 256 {
            return Err(bad("cyclic class inheritance chain in NavigationPointList".to_string()));
        }
        let Some(layout) = space.classes.get_layout(c) else {
            return Err(not_ported(format!(
                "{UNIT}: a NavigationPointList entry's class ({c:?}) is not loaded (a load is a write)"
            )));
        };
        if !layout.is_defined() {
            return Err(not_ported(format!(
                "{UNIT}: a NavigationPointList entry's class ({}) is not loaded (a load is a write)",
                layout.path().as_str()
            )));
        }
        if layout.path().as_str().eq_ignore_ascii_case(NAVIGATION_POINT) {
            return Ok(true);
        }
        cur = layout.super_class();
    }
    Ok(false)
}

/// Write-free, load-free residency check: refuses unloaded/failed `DefStore` handles and short/slotless stand-ins
/// with `NotYet { NotPorted }`.
fn require_resident(
    space: &ObjectSpace,
    defs: Option<&DefStore>,
    o: ObjRef,
    role: &str,
) -> Result<(), VmError> {
    let obj = space.heap.get(o)?;
    let missing_or_short = space
        .classes
        .get_layout(obj.class)
        .map_or(true, |l| !l.is_defined() || obj.slots.len() < l.slot_count() as usize);
    let unloaded_or_failed = defs.is_some_and(|d| d.is_unloaded(space, o) || d.is_failed(space, o));
    let resource_stand_in =
        matches!(obj.origin, Origin::Resource { .. }) && !defs.is_some_and(|d| d.is_loaded(space, o));
    if unloaded_or_failed || missing_or_short || resource_stand_in {
        let path = ow_attr::eval::class_path(space, o);
        let name = space
            .names
            .get(obj.name)
            .map_or_else(|| format!("{:?}", obj.name), |s| s.into_owned());
        return Err(not_ported(format!(
            "{UNIT}: {role} ({path} {name}) is not resident (a load is a write)"
        )));
    }
    Ok(())
}

/// Scalar object field of `o`; missing, non-object, or fixed-array (`array_dim != 1`) declaration, or a non-object
/// slot value, is a script data error. Refuses skipped-on-decode tags (`DefStore::is_skipped_or_inherited`) with
/// `NotYet { NotRead }`.
fn object_field(
    space: &ObjectSpace,
    defs: Option<&DefStore>,
    o: ObjRef,
    name: &str,
) -> Result<Option<ObjRef>, VmError> {
    let class = space.heap.get(o)?.class;
    let p = space
        .prop(class, name)
        .ok_or_else(|| bad(format!("{} declares no {name}", ow_attr::eval::class_path(space, o))))?;
    let decl = space
        .classes
        .decl(p)
        .ok_or_else(|| bad(format!("{name} has no declaration")))?;
    if !matches!(decl.kind, PropKind::Object { .. }) || decl.array_dim != 1 {
        return Err(bad(format!(
            "{}.{name} must be a scalar object property (kind {:?}, array_dim {})",
            ow_attr::eval::class_path(space, o),
            decl.kind,
            decl.array_dim
        )));
    }
    if defs.is_some_and(|d| d.is_skipped_or_inherited(space, o, p)) {
        return Err(NotYet::not_read(
            format!("{UNIT}: {}.{name} was skipped on decode (tainted default)", ow_attr::eval::class_path(space, o)),
            GAPS_RECORD,
        )
        .into());
    }
    match space.read(o, PropAddr::scalar(p))? {
        Value::Object(v) => Ok(*v),
        other => Err(bad(format!("{name} holds {}, not an object", other.kind_name()))),
    }
}

#[cfg(test)]
#[path = "nav_points_tests.rs"]
mod tests;
