//! Owner: lane FIX-ATTR-CONTEXTS (decision 2026-11-16-49; updated by IMPL-ATTR-BALANCED-AND-WORLD-MISC-GAPS, decision
//! 2026-12-05-110). `Engine.BalancedActorAttributeContextResolver`: dispatches virtual
//! `Object.QueryInterface(Engine.IBalancedActor)` on the source (returning the resolved implementing object, which may
//! be a delegated target such as a `Controller`'s `Pawn` or an `ActorComponent`'s `Owner`) with zero package loads
//! (NATIVE_ATTR_BALANCED_AND_WORLD_MISC_GAPS.md section 2; NATIVE_ATTRIBUTES.md section 5). AI-assisted (Claude Code /
//! Antigravity). **UNVERIFIED** in the running game.

use ow_core::{NotYet, PackageName};
use ow_defs::store::{DefError, DefStore};
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::layout::PropKind;
use ow_object::reflect::ReflectError;
use ow_object::value::Value;

use super::{RECORD, native_stand_in};
use crate::api::{AttrError, ContextResolver, EvalCx, ReadOnlyAttrWorld, WorldParts};
use crate::registry::AttributeSystem;

/// The balanced-actor interface. NATIVE_CONTROLLER_HELPERS.md and NATIVE_INVENTORY_SORT.md name it `IBalancedActor`;
/// its package, `Engine`, was read from the installed code packages' export tables (a top-level class export of
/// `Engine.upk` whose super class is `Core.Interface`; decision 2026-11-16-49).
pub const BALANCED_ACTOR_INTERFACE: &str = "Engine.IBalancedActor";

/// The follow-up analysis record closing the interface/stand-in `NotRead`s and `QueryInterface` delegation
/// (decision 2026-12-05-110, UNVERIFIED in game).
pub const RECORD_GAPS: &str = "NATIVE_ATTR_BALANCED_AND_WORLD_MISC_GAPS.md";

const WHO: &str = "BalancedActorAttributeContextResolver";

/// `BalancedActorAttributeContextResolver` (native; NATIVE_ATTR_BALANCED_AND_WORLD_MISC_GAPS.md section 2, UNVERIFIED):
/// calls virtual `Object.QueryInterface(Engine.IBalancedActor)` on `source` and returns the resolved implementing
/// object (`None` for a `None` source or when no implementer is found).
///
/// The interface test uses the class index (`CodeIndex::implements`) with zero package loads:
/// - A world without a definition store is `NotYet { LayerAbsent("ow-defs") }`.
/// - A populated store missing the package that holds the queried interface or a native stand-in class is
///   `NotYet { LayerAbsent("ow-defs") }`.
/// - A genuine native-only stand-in class (not exported by its indexed code package) implements no UnrealScript
///   interface (9-package census of all 3,339 classes: zero native-only stand-ins implement `Engine.IBalancedActor`,
///   `WillowGame.IPlayerBehavior`, or `WillowGame.IPlayerMaster`) and answers `false`.
/// - For non-implementer `ActorComponent` (`Owner`), `Controller` (`MyWillowPawn` on `WillowMind` /
///   `WillowPlayerController`, else `Pawn`; if set and that pawn declines, then `PlayerReplicationInfo`), and `Pawn`
///   (`Controller` or `DrivenVehicle.Controller`, then `Mesh`) sources, delegates under a cycle guard.
///
/// The C++ evaluator refuses the class ("unsupported attribute context resolver", `src/progression.cpp`), so there is
/// no Reference reading: both parity modes run this rule.
#[derive(Debug, Clone, Copy, Default)]
pub struct BalancedActor;

impl ContextResolver for BalancedActor {
    fn resolve(
        &self,
        _sys: &AttributeSystem,
        _resolver: ObjRef,
        _attr: ObjRef,
        source: Option<ObjRef>,
        cx: &mut EvalCx<'_>,
    ) -> Result<Option<ObjRef>, AttrError> {
        let Some(s) = source else { return Ok(None) };
        let mut visited = Vec::new();
        query_balanced_actor(cx.world.parts(), s, &mut visited)
    }

    fn resolve_read_only(
        &self,
        _sys: &AttributeSystem,
        _resolver: ObjRef,
        _attr: ObjRef,
        source: Option<ObjRef>,
        world: &dyn ReadOnlyAttrWorld,
    ) -> Result<Option<ObjRef>, AttrError> {
        let Some(s) = source else { return Ok(None) };
        let mut visited = Vec::new();
        query_balanced_actor_read_only(world.space(), world.defs(), s, &mut visited)
    }
}

/// Maximum delegation hops for `QueryInterface(IBalancedActor)`.
const MAX_DELEGATION_HOPS: usize = 256;

/// Reads an optional scalar object/interface property `name` on `o` without loading. Returns `Ok(None)` if the class
/// does not declare `name`, or an error if `o` is stale/unloaded/slotless or `name` is declared with `array_dim != 1`
/// or a non-object kind.
fn scalar_object_prop(
    space: &ObjectSpace,
    defs: Option<&DefStore>,
    o: ObjRef,
    name: &str,
) -> Result<Option<ObjRef>, AttrError> {
    let entry = space.heap.get(o)?;
    let class = entry.class;
    let slotless = !matches!(entry.origin, Origin::Runtime)
        && space
            .classes
            .get_layout(class)
            .is_some_and(|l| entry.slots.len() < l.slot_count() as usize);
    if slotless || defs.is_some_and(|d| d.is_unloaded(space, o) || d.is_failed(space, o)) {
        return Err(NotYet::layer_absent(
            format!("{WHO}: delegated target {} is an unloaded handle (a load is a write)", crate::eval::object_path(space, o)),
            "ow-defs",
            RECORD_GAPS,
        )
        .into());
    }
    let Some(prop) = space.prop(class, name) else {
        return Ok(None);
    };
    let Some(decl) = space.classes.decl(prop) else {
        return Ok(None);
    };
    if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Object { .. } | PropKind::Interface { .. }) {
        return Err(AttrError::BadData {
            reason: format!("{WHO}: {name} is not declared as a scalar object reference").into(),
        });
    }
    if defs.is_some_and(|d| d.is_skipped_or_inherited(space, o, prop)) {
        return Err(NotYet::not_read(
            format!("{WHO}: {name} on {} was skipped when decoded", crate::eval::object_path(space, o)),
            RECORD_GAPS,
        )
        .into());
    }
    match space.read(o, PropAddr::scalar(prop))? {
        Value::Object(r) | Value::Interface(r) => Ok(*r),
        other => Err(AttrError::BadData {
            reason: format!("{WHO}: {name} holds {}, not an object reference", other.kind_name()).into(),
        }),
    }
}

fn is_class_or_subclass(space: &ObjectSpace, o: ObjRef, base_path: &str) -> Result<bool, AttrError> {
    let class = space.heap.get(o)?.class;
    Ok(space.classes.by_path(base_path).is_some_and(|base| space.classes.is_child_of(class, base)))
}

/// Pawn accessor property for `Controller.QueryInterface` (`NATIVE_GEARBOXMIND_QUERYINTERFACE.md` section 3,
/// `NATIVE_PAWN_INTERFACE_GAPS.md` section 3.1, UNVERIFIED in game): `WillowMind` and `WillowPlayerController` (and
/// their subclasses) read `MyWillowPawn`; other `Controller` subclasses read `Pawn`.
fn controller_pawn_prop(space: &ObjectSpace, o: ObjRef) -> Result<&'static str, AttrError> {
    if is_class_or_subclass(space, o, "WillowGame.WillowMind")?
        || is_class_or_subclass(space, o, "WillowGame.WillowPlayerController")?
    {
        Ok("MyWillowPawn")
    } else {
        Ok("Pawn")
    }
}

/// Virtual `Object.QueryInterface(Engine.IBalancedActor)` dispatch (NATIVE_ATTR_BALANCED_AND_WORLD_MISC_GAPS.md
/// section 2.1, UNVERIFIED in game), guarded against reference cycles and excessive depth.
fn query_balanced_actor(
    mut parts: WorldParts<'_>,
    o: ObjRef,
    visited: &mut Vec<ObjRef>,
) -> Result<Option<ObjRef>, AttrError> {
    if visited.len() >= MAX_DELEGATION_HOPS || visited.contains(&o) {
        return Ok(None);
    }
    visited.push(o);
    let direct = implements_interface(
        WorldParts::new(&mut *parts.space, parts.defs.as_deref_mut()),
        o,
        BALANCED_ACTOR_INTERFACE,
        WHO,
    )?;
    if direct {
        return Ok(Some(o));
    }
    // Delegating QueryInterface overrides (ActorComponent, Controller, Pawn).
    if is_class_or_subclass(&parts.space, o, "Engine.ActorComponent")? {
        if let Some(owner) = scalar_object_prop(&parts.space, parts.defs.as_deref(), o, "Owner")? {
            return query_balanced_actor(parts, owner, visited);
        }
        return Ok(None);
    }
    if is_class_or_subclass(&parts.space, o, "Engine.Controller")? {
        let pawn_prop = controller_pawn_prop(&parts.space, o)?;
        let Some(pawn) = scalar_object_prop(&parts.space, parts.defs.as_deref(), o, pawn_prop)? else {
            return Ok(None);
        };
        if let Some(hit) = query_balanced_actor(
            WorldParts::new(&mut *parts.space, parts.defs.as_deref_mut()),
            pawn,
            visited,
        )? {
            return Ok(Some(hit));
        }
        if let Some(pri) = scalar_object_prop(&parts.space, parts.defs.as_deref(), o, "PlayerReplicationInfo")? {
            return query_balanced_actor(parts, pri, visited);
        }
        return Ok(None);
    }
    if is_class_or_subclass(&parts.space, o, "Engine.Pawn")? {
        let controller = match scalar_object_prop(&parts.space, parts.defs.as_deref(), o, "Controller")? {
            Some(c) => Some(c),
            None => match scalar_object_prop(&parts.space, parts.defs.as_deref(), o, "DrivenVehicle")? {
                Some(v) => scalar_object_prop(&parts.space, parts.defs.as_deref(), v, "Controller")?,
                None => None,
            },
        };
        if let Some(ctrl) = controller
            && let Some(hit) = query_balanced_actor(
                WorldParts::new(&mut *parts.space, parts.defs.as_deref_mut()),
                ctrl,
                visited,
            )?
        {
            return Ok(Some(hit));
        }
        if let Some(mesh) = scalar_object_prop(&parts.space, parts.defs.as_deref(), o, "Mesh")? {
            return query_balanced_actor(parts, mesh, visited);
        }
    }
    Ok(None)
}

/// Strictly read-only, load-free counterpart to [`query_balanced_actor`].
fn query_balanced_actor_read_only(
    space: &ObjectSpace,
    defs: Option<&DefStore>,
    o: ObjRef,
    visited: &mut Vec<ObjRef>,
) -> Result<Option<ObjRef>, AttrError> {
    if visited.len() >= MAX_DELEGATION_HOPS || visited.contains(&o) {
        return Ok(None);
    }
    visited.push(o);
    if implements_interface_read_only(space, defs, o, BALANCED_ACTOR_INTERFACE, WHO)? {
        return Ok(Some(o));
    }
    if is_class_or_subclass(space, o, "Engine.ActorComponent")? {
        if let Some(owner) = scalar_object_prop(space, defs, o, "Owner")? {
            return query_balanced_actor_read_only(space, defs, owner, visited);
        }
        return Ok(None);
    }
    if is_class_or_subclass(space, o, "Engine.Controller")? {
        let pawn_prop = controller_pawn_prop(space, o)?;
        let Some(pawn) = scalar_object_prop(space, defs, o, pawn_prop)? else {
            return Ok(None);
        };
        if let Some(hit) = query_balanced_actor_read_only(space, defs, pawn, visited)? {
            return Ok(Some(hit));
        }
        if let Some(pri) = scalar_object_prop(space, defs, o, "PlayerReplicationInfo")? {
            return query_balanced_actor_read_only(space, defs, pri, visited);
        }
        return Ok(None);
    }
    if is_class_or_subclass(space, o, "Engine.Pawn")? {
        let controller = match scalar_object_prop(space, defs, o, "Controller")? {
            Some(c) => Some(c),
            None => match scalar_object_prop(space, defs, o, "DrivenVehicle")? {
                Some(v) => scalar_object_prop(space, defs, v, "Controller")?,
                None => None,
            },
        };
        if let Some(ctrl) = controller
            && let Some(hit) = query_balanced_actor_read_only(space, defs, ctrl, visited)?
        {
            return Ok(Some(hit));
        }
        if let Some(mesh) = scalar_object_prop(space, defs, o, "Mesh")? {
            return query_balanced_actor_read_only(space, defs, mesh, visited);
        }
    }
    Ok(None)
}

/// Whether the class of `o` implements the interface class at `interface` (the class index's
/// `CodeIndex::implements`, the test `Vm::implements` and the VM's `InterfaceCast` use): the interface table of the
/// class or of a super class names the interface or a class derived from it.
///
/// - A world without a definition store is `NotYet { LayerAbsent("ow-defs") }`.
/// - A store whose code packages hold no such interface (or, for an empty store, no package that could) has no
///   implementer (`false`).
/// - A populated store missing the package holding `interface` (or missing the package of a native stand-in ancestor)
///   is `NotYet { LayerAbsent("ow-defs") }`.
/// - A genuine native-only stand-in class (not exported by its indexed code package) implements no UnrealScript
///   interface (NATIVE_ATTR_BALANCED_AND_WORLD_MISC_GAPS.md section 2.2, UNVERIFIED in game) and answers `false`.
///
/// `who` names the caller in those texts. Shared by [`BalancedActor`] and `ow-world`'s player-controller query
/// (lane FIX-PHASELOCK-CHAIN, decision 2026-11-16-69).
pub fn implements_interface(
    parts: WorldParts<'_>,
    o: ObjRef,
    interface: &str,
    who: &str,
) -> Result<bool, AttrError> {
    let space = &*parts.space;
    let class = space.heap.get(o)?.class;
    let Some(defs) = parts.defs else {
        return Err(NotYet::layer_absent(
            format!("{who}: the interface table of the source's class (this world has no definition store)"),
            "ow-defs",
            RECORD,
        )
        .into());
    };
    if let Some(unit) = crate::eval::load_free_unit() {
        let code = defs.code();
        let Some(iface_k) = space.classes.by_path(interface).and_then(|c| code.key_of(c)) else {
            return Err(NotYet::not_read(
                format!("{unit}: interface class {interface} is not loaded (a load is a write)"),
                RECORD,
            )
            .into());
        };
        let implements = match code.key_of(class) {
            Some(class_k) => match code.implements_resolved_chain(class_k, iface_k) {
                Ok(true) => true,
                Ok(false) => {
                    if let Some(at) = code.interface_target_missing(class_k) {
                        return Err(NotYet::not_read(
                            format!(
                                "{unit}: the interface table of {} has a missing target entry (cannot settle {interface} load-free)",
                                code.class(at).path
                            ),
                            RECORD,
                        )
                        .into());
                    }
                    false
                }
                Err(at) => {
                    return Err(NotYet::not_read(
                        format!(
                            "{unit}: the interface table of {} has an unresolved entry (resolving it is a load), asked for {interface}",
                            code.class(at).path
                        ),
                        RECORD,
                    )
                    .into());
                }
            },
            None => false,
        };
        if implements {
            return Ok(true);
        }
        if let Some(path) = native_stand_in(space, class)
            && defs.packages().indexed_package_count() > 0
        {
            let pkg = path.split('.').next().unwrap_or("");
            if defs.packages().paths_named(pkg).is_empty() {
                return Err(NotYet::layer_absent(
                    format!("{who}: the package {pkg} for native stand-in class {path} is not in the store"),
                    "ow-defs",
                    RECORD_GAPS,
                )
                .into());
            }
            let loaded = PackageName::parse(pkg).is_ok_and(|n| defs.packages().is_loaded(&n));
            if !loaded {
                return Err(NotYet::not_read(
                    format!(
                        "{unit}: the package {pkg} for native stand-in class {path} is not loaded (a load is a write)"
                    ),
                    RECORD_GAPS,
                )
                .into());
            }
            return Ok(false);
        }
        return Ok(false);
    }

    let (code, store) = defs.code_mut();
    let key = match code.find_class(store, interface) {
        Ok(key) => Some(key),
        // No such interface class: nothing implements it. A missing package is that only in a store that holds no
        // package at all; with packages indexed, the interface's package is missing from the store (LayerAbsent).
        Err(ReflectError::ClassNotFound(_)) => None,
        Err(ReflectError::Store(ow_package::store::StoreError::PackageNotFound(_)))
            if store.indexed_package_count() == 0 =>
        {
            None
        }
        Err(ReflectError::Store(ow_package::store::StoreError::PackageNotFound(name))) => {
            return Err(NotYet::layer_absent(
                format!("{who}: the package {name} that holds {interface} is not in the store"),
                "ow-defs",
                RECORD_GAPS,
            )
            .into());
        }
        Err(e) => return Err(DefError::from(e).into()),
    };
    let implements = match (key, code.key_of(class)) {
        (Some(key), Some(class)) => code.implements(store, class, key),
        _ => false,
    };
    if implements {
        return Ok(true);
    }
    if let Some(path) = native_stand_in(space, class)
        && store.indexed_package_count() > 0
    {
        match code.find_class(store, &path) {
            Err(ReflectError::Store(ow_package::store::StoreError::PackageNotFound(name))) => {
                return Err(NotYet::layer_absent(
                    format!("{who}: the package {name} for native stand-in class {path} is not in the store"),
                    "ow-defs",
                    RECORD_GAPS,
                )
                .into());
            }
            Err(ReflectError::ClassNotFound(_)) | Ok(_) => {
                // Genuine native-only stand-in (not exported by its indexed code package) implements no UnrealScript
                // interface (9-package census, NATIVE_ATTR_BALANCED_AND_WORLD_MISC_GAPS.md §2.2, UNVERIFIED in game).
                return Ok(false);
            }
            Err(e) => return Err(DefError::from(e).into()),
        }
    }
    Ok(false)
}

/// Strictly read-only, load-free counterpart to [`implements_interface`]: inspects only resident classes and resolved
/// interface-table entries in `DefStore::code()` without loading packages or mutating `DefStore`. Refuses
/// `LayerAbsent("ow-defs")` when `interface` or a stand-in's package is not resident in a non-empty store, or when the
/// source's class chain has an unresolved or missing interface-table entry.
pub fn implements_interface_read_only(
    space: &ObjectSpace,
    defs: Option<&DefStore>,
    o: ObjRef,
    interface: &str,
    who: &str,
) -> Result<bool, AttrError> {
    let class = space.heap.get(o)?.class;
    let Some(defs) = defs else {
        return Err(NotYet::layer_absent(
            format!("{who}: the interface table of the source's class (this world has no definition store)"),
            "ow-defs",
            RECORD,
        )
        .into());
    };
    let code = defs.code();
    let iface_key = code
        .classes()
        .find(|(_, info)| info.path.eq_ignore_ascii_case(interface))
        .map(|(k, _)| k);
    let key = match iface_key {
        Some(k) => Some(k),
        None if defs.packages().indexed_package_count() == 0 => None,
        None => {
            return Err(NotYet::layer_absent(
                format!(
                    "{who}: interface {interface} is not resident in the code index (read-only query cannot load it)"
                ),
                "ow-defs",
                RECORD_GAPS,
            )
            .into());
        }
    };
    let implements = match (key, code.key_of(class)) {
        (Some(iface_k), Some(class_k)) => match code.implements_resolved_chain(class_k, iface_k) {
            Ok(true) => true,
            Ok(false) => {
                if let Some(at) = code.interface_target_missing(class_k) {
                    return Err(NotYet::layer_absent(
                        format!(
                            "{who}: the interface table of {} has a missing target entry (cannot settle {interface} read-only)",
                            code.class(at).path
                        ),
                        "ow-defs",
                        RECORD_GAPS,
                    )
                    .into());
                }
                false
            }
            Err(at) => {
                return Err(NotYet::layer_absent(
                    format!(
                        "{who}: the interface table of {} has an unresolved entry (read-only query cannot resolve {interface})",
                        code.class(at).path
                    ),
                    "ow-defs",
                    RECORD_GAPS,
                )
                .into());
            }
        },
        _ => false,
    };
    if implements {
        return Ok(true);
    }
    if let Some(path) = native_stand_in(space, class)
        && defs.packages().indexed_package_count() > 0
    {
        let pkg = path.split('.').next().unwrap_or("");
        if defs.packages().paths_named(pkg).is_empty() {
            return Err(NotYet::layer_absent(
                format!("{who}: the package {pkg} for native stand-in class {path} is not in the store"),
                "ow-defs",
                RECORD_GAPS,
            )
            .into());
        }
        let loaded = PackageName::parse(pkg).is_ok_and(|n| defs.packages().is_loaded(&n));
        if !loaded {
            return Err(NotYet::layer_absent(
                format!(
                    "{who}: the package {pkg} for native stand-in class {path} is not loaded in the code index (read-only query cannot load it)"
                ),
                "ow-defs",
                RECORD_GAPS,
            )
            .into());
        }
        // Genuine native-only stand-in (not exported by its already-loaded code package) implements no UnrealScript
        // interface (9-package census, NATIVE_ATTR_BALANCED_AND_WORLD_MISC_GAPS.md §2.2, UNVERIFIED in game).
        return Ok(false);
    }
    Ok(false)
}
