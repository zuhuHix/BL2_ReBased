//! Owner: lane IMPL-ENCROACHMENT-GAPS (building on IMPL-ENCROACHMENT-CHECK).
//! The spawn's post-spawn encroachment check in `ParityMode::Off`, implemented from
//! `docs/verification/NATIVE_ENCROACHMENT_CHECK.md` and
//! `docs/verification/NATIVE_PLACEMENT_AND_ENCROACHMENT_GAPS.md` sections 5–8 (PR `#946`, decision
//! `2026-12-05-73`) alone. **Every rule here is UNVERIFIED in the running game.** AI-assisted (Antigravity).
//!
//! Zero `NotRead` stops remain in this module (`ParityMode::Reference` unchanged):
//! 1. **No collision service:** `NotYet { LayerAbsent }` (`ENCROACHMENT` / `LAYER`, unchanged).
//! 2. **Per-component `ConditionalBeginPlay` (§5):** walks `actor`'s components (`CollisionComponent` + `Components`),
//!    reclassifying unloaded/failed/short components to `NotPorted`. Detached components (`!bAttached`) and all
//!    non-overriding component classes (143/155 native component classes, including `PrimitiveComponent`,
//!    `CylinderComponent`, `StaticMeshComponent`, `BrushComponent`, `TerrainComponent`, `ParticleSystemComponent`)
//!    are an exact no-op; attached components in the 4 override families (`SkeletalMeshComponent` subtree,
//!    `DynamicLightEnvironmentComponent` / `ParticleLightEnvironmentComponent`, `AudioComponent`, `DecalComponent`)
//!    refuse with `NotPorted` (`ATTACH_STEP`).
//! 3. **Encroacher `MOVE_STEP` gate (§6):** evaluates `Actor.IsEncroacher()` (`bCollideActors` and
//!    `Physics` in `{PHYS_Interpolating (7), PHYS_RigidBody (10)}` or `bCollideAsEncroacher`). Non-encroachers skip
//!    the move block unconditionally even if `PreBeginPlay` changed `Location` or `Rotation`; encroachers with
//!    changed `Location` or `Rotation` refuse with `NotPorted` (`MOVE_STEP`).
//! 4. **Shape (`extent_live`):** computes the live actor's bounding cylinder via [`super::extent_live`] and builds the overlap
//!    region around `location`. **Level BSP is never tested here (§7; `LEVEL_PART` removed).**
//! 5. **Actor overlap walk (§8):** if `actor` has no attached colliding query primitive (`CollisionComponent` or
//!    `AlwaysCheckCollision`, `bAttached`, `CollideActors`), the overlap set is empty (`Ok(())`).
//!    Otherwise walks live actors applying the read-only pre-filters (`other == actor`, destroyed/`bPendingDelete`,
//!    `WorldInfo`, `!other.bCollideActors`, `other.bWorldGeometry`, resident `Base` chain with unloaded link ->
//!    `NotPorted` and cyclic chain -> `VmError::Script`, two-encroacher / two-static-brush exclusions on default
//!    `IsOverlapping`, and candidate primitive `CollideActors` / `!BulletListener` / `BlockZeroExtent` vs
//!    `BlockNonZeroExtent`). Missing or unsound service bounds -> `NotPorted` (`OVERLAP_QUERY`); non-overlapping
//!    bounds -> skipped; surviving candidate needing primitive `IsOverlapping` geometry, script dispatch
//!    (`EncroachingOn`/`RanInto`/`EncroachedBy`/`BeginTouch`), encroacher push, or a specialized override ->
//!    `NotPorted` (`PER_CLASS_TEST`).

use ow_core::{DetSet, NotYet, ParityMode};
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ClassId, ObjRef, PropAddr, PropId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::Vm;
use ow_vm::error::VmError;

use super::{
    Bounds, ENCROACHMENT, INVALID_BOUNDS, LAYER, RECORD, SpawnCollision, collision_model, extent_live, name, vector,
};
use crate::actors::{actors_of, field, is_destroyed, object, objects};

/// The original encroachment check record.
pub const RECORD_ENCROACHMENT: &str = "NATIVE_ENCROACHMENT_CHECK.md";
/// The follow-up gaps record closing all 6 `NotRead` stops (decision `2026-12-05-73`).
pub const RECORD_GAPS: &str = "docs/verification/NATIVE_PLACEMENT_AND_ENCROACHMENT_GAPS.md";

/// Attached component in one of the 4 `BeginPlay` override families (`NotPorted`, §5).
pub const ATTACH_STEP: &str = "the encroachment check: attached component BeginPlay (override family not ported)";
/// Encroacher move + `ForceUpdateComponents` when `Location`/`Rotation` changed (`NotPorted`, §6).
pub const MOVE_STEP: &str = "the encroachment check's encroacher move to the spawn location";
/// Candidate primitive whose bounds the collision service does not hold (`NotPorted`, §8).
pub const OVERLAP_QUERY: &str = "the encroachment check's overlap query";
/// Surviving candidate needing primitive `IsOverlapping`, blocking/touch dispatch, or push (`NotPorted`, §8).
pub const PER_CLASS_TEST: &str = "the encroachment check's overlap / blocking / touch step";

/// The 4 component families with non-empty `ActorComponent.BeginPlay()` overrides (§5, UNVERIFIED).
const BEGIN_PLAY_OVERRIDE_FAMILIES: [&str; 5] = [
    "Engine.SkeletalMeshComponent",
    "Engine.DynamicLightEnvironmentComponent",
    "Engine.ParticleLightEnvironmentComponent",
    "Engine.AudioComponent",
    "Engine.DecalComponent",
];

/// `Engine.Actor.EPhysics` raw enum values for encroacher physics modes (§6, UNVERIFIED).
const PHYS_INTERPOLATING: u8 = 7;
const PHYS_RIGID_BODY: u8 = 10;

fn not_ported(what: impl Into<String>) -> VmError {
    NotYet::not_ported(what.into(), RECORD_GAPS).into()
}

fn bad(what: &str, msg: impl Into<String>) -> VmError {
    VmError::Script { function: what.to_string(), message: msg.into() }
}

/// Checks that `o` is resident in the heap (not unloaded, not failed-load, not slotless/short; `NotPorted`).
fn resident(vm: &Vm, o: ObjRef, label: impl FnOnce() -> Result<String, VmError>) -> Result<(), VmError> {
    let space = &vm.space;
    let x = space.heap.get(o)?;
    let short = space.classes.get_layout(x.class).is_some_and(|l| x.slots.len() < l.slot_count() as usize);
    if vm.defs.is_unloaded(space, o) || vm.defs.is_failed(space, o) || short {
        return Err(not_ported(label()?));
    }
    Ok(())
}

/// Whether `class` or a loaded ancestor has `path` (case-insensitive). Loads nothing.
fn derives_from_path(space: &ObjectSpace, class: ClassId, path: &str) -> bool {
    let max_steps = space.classes.len();
    let mut cursor = Some(class);
    for _ in 0..max_steps {
        let Some(c) = cursor else { break };
        let Some(layout) = space.classes.get_layout(c) else {
            return false;
        };
        if layout.path().as_str().eq_ignore_ascii_case(path) {
            return true;
        }
        cursor = layout.super_class();
    }
    false
}

/// Refuses in `ParityMode::Off` when `o`'s slot `p` was skipped (directly, nested, or inherited) when decoded.
fn check_not_skipped(vm: &Vm, o: ObjRef, p: PropId, prop_name: &str) -> Result<(), VmError> {
    if vm.parity == ParityMode::Off && vm.defs.is_skipped_or_inherited(&vm.space, o, p) {
        return Err(NotYet::not_read(
            format!("CheckEncroachment: {}.{prop_name} was skipped when decoded", ow_attr::eval::class_path(&vm.space, o)),
            RECORD_GAPS,
        )
        .into());
    }
    Ok(())
}

/// Checks [`check_not_skipped`] by property name when declared on `o`'s class.
fn check_not_skipped_by_name(vm: &Vm, o: ObjRef, prop_name: &str) -> Result<(), VmError> {
    let class = vm.space.heap.get(o)?.class;
    if let Some(p) = vm.space.prop(class, prop_name) {
        check_not_skipped(vm, o, p, prop_name)?;
    }
    Ok(())
}

/// Scalar property lookup enforcing `array_dim == 1` and `DefStore::is_skipped_or_inherited` in Off.
fn scalar_prop(vm: &Vm, o: ObjRef, prop_name: &str) -> Result<Option<(PropId, PropKind)>, VmError> {
    let space = &vm.space;
    let class = space.heap.get(o)?.class;
    let Some(p) = space.prop(class, prop_name) else {
        return Ok(None);
    };
    let decl = space
        .classes
        .decl(p)
        .ok_or_else(|| bad("CheckEncroachment", format!("{prop_name} has no declaration")))?;
    if decl.array_dim != 1 {
        return Err(bad(
            "CheckEncroachment",
            format!("{prop_name} has array_dim {}, expected scalar (1)", decl.array_dim),
        ));
    }
    check_not_skipped(vm, o, p, prop_name)?;
    Ok(Some((p, decl.kind.clone())))
}

/// Required scalar bool property (enforcing `PropKind::Bool` and `array_dim == 1`).
fn scalar_bool(vm: &Vm, o: ObjRef, prop_name: &str) -> Result<bool, VmError> {
    let space = &vm.space;
    let Some((p, kind)) = scalar_prop(vm, o, prop_name)? else {
        return Err(bad(
            "CheckEncroachment",
            format!("{} declares no {prop_name}", ow_attr::eval::class_path(space, o)),
        ));
    };
    if !matches!(kind, PropKind::Bool) {
        return Err(bad(
            "CheckEncroachment",
            format!("{}.{prop_name} is declared as {}, expected bool", ow_attr::eval::class_path(space, o), kind.kind_name()),
        ));
    }
    match space.read(o, PropAddr::scalar(p))? {
        Value::Bool(b) => Ok(*b),
        other => Err(bad(
            "CheckEncroachment",
            format!("{}.{prop_name} holds {}, expected bool", ow_attr::eval::class_path(space, o), other.kind_name()),
        )),
    }
}

/// Optional scalar bool property: returns `false` when undeclared on a minimal synthetic class,
/// and enforces `PropKind::Bool` + `array_dim == 1` whenever declared.
fn optional_scalar_bool(vm: &Vm, o: ObjRef, prop_name: &str) -> Result<bool, VmError> {
    let space = &vm.space;
    let Some((p, kind)) = scalar_prop(vm, o, prop_name)? else {
        return Ok(false);
    };
    if !matches!(kind, PropKind::Bool) {
        return Err(bad(
            "CheckEncroachment",
            format!("{}.{prop_name} is declared as {}, expected bool", ow_attr::eval::class_path(space, o), kind.kind_name()),
        ));
    }
    match space.read(o, PropAddr::scalar(p))? {
        Value::Bool(b) => Ok(*b),
        other => Err(bad(
            "CheckEncroachment",
            format!("{}.{prop_name} holds {}, expected bool", ow_attr::eval::class_path(space, o), other.kind_name()),
        )),
    }
}

/// `Actor.IsEncroacher()` (`NATIVE_PLACEMENT_AND_ENCROACHMENT_GAPS.md` §6, UNVERIFIED):
/// true iff `bCollideActors` is true AND (`Physics` is `PHYS_Interpolating` (7) or `PHYS_RigidBody` (10), or
/// `bCollideAsEncroacher` is true).
pub(crate) fn is_encroacher(vm: &Vm, actor: ObjRef) -> Result<bool, VmError> {
    let space = &vm.space;
    if !optional_scalar_bool(vm, actor, "bCollideActors")? {
        return Ok(false);
    }
    if optional_scalar_bool(vm, actor, "bCollideAsEncroacher")? {
        return Ok(true);
    }
    let Some((p, kind)) = scalar_prop(vm, actor, "Physics")? else {
        return Ok(false);
    };
    let PropKind::Byte { enum_ } = kind else {
        return Err(bad(
            "CheckEncroachment",
            format!("{}.Physics is declared as {}, expected byte", ow_attr::eval::class_path(space, actor), kind.kind_name()),
        ));
    };
    let b = match *space.read(actor, PropAddr::scalar(p))? {
        Value::Byte(b) => b,
        ref other => {
            return Err(bad(
                "CheckEncroachment",
                format!("{}.Physics holds {}, expected byte", ow_attr::eval::class_path(space, actor), other.kind_name()),
            ));
        }
    };
    if let Some(e) = enum_
        && let Some(values) = space.classes.enum_layout(e).map(|l| l.values())
        && let Some(&name_id) = values.get(usize::from(b))
    {
        let text = space.names.text(name_id);
        return Ok(text.eq_ignore_ascii_case("PHYS_Interpolating") || text.eq_ignore_ascii_case("PHYS_RigidBody"));
    }
    Ok(matches!(b, PHYS_INTERPOLATING | PHYS_RIGID_BODY))
}

/// Whether `actor` is a static brush (`Brush` subclass with `bStatic`).
fn is_static_brush(vm: &Vm, actor: ObjRef) -> Result<bool, VmError> {
    let class = vm.space.heap.get(actor)?.class;
    Ok(derives_from_path(&vm.space, class, "Engine.Brush") && optional_scalar_bool(vm, actor, "bStatic")?)
}

/// Whether `actor` uses the `TravelStation` `IsOverlapping` override (§8.1, UNVERIFIED).
fn is_travel_station(space: &ObjectSpace, actor: ObjRef) -> Result<bool, VmError> {
    let class = space.heap.get(actor)?.class;
    Ok(derives_from_path(space, class, "WillowGame.TravelStation")
        || derives_from_path(space, class, "WillowGame.FastTravelStation")
        || derives_from_path(space, class, "WillowGame.LevelTravelStation")
        || derives_from_path(space, class, "WillowGame.ResurrectTravelStation"))
}

/// Default `Actor.IsBlockedBy(Other, HitComp)` across 315 of 322 actor class tables
/// (`NATIVE_PLACEMENT_AND_ENCROACHMENT_GAPS.md` §8.2, UNVERIFIED).
#[allow(dead_code)]
pub(crate) fn default_is_blocked_by(
    vm: &Vm,
    actor: ObjRef,
    other: Option<ObjRef>,
    hit_comp: Option<ObjRef>,
) -> Result<bool, VmError> {
    if let Some(comp) = hit_comp
        && !optional_scalar_bool(vm, comp, "BlockActors")?
    {
        return Ok(false);
    }
    let Some(other) = other else {
        return Ok(false);
    };
    if optional_scalar_bool(vm, other, "bIsBlockingMesh")? {
        return Ok(false);
    }
    let actor_enc = is_encroacher(vm, actor)?;
    let other_enc = is_encroacher(vm, other)?;
    let other_world_geom = optional_scalar_bool(vm, other, "bWorldGeometry")?;
    if !other_world_geom {
        let other_ignores = optional_scalar_bool(vm, other, "bIgnoreEncroachers")? && actor_enc;
        let actor_ignores = optional_scalar_bool(vm, actor, "bIgnoreEncroachers")? && other_enc;
        if other_ignores || actor_ignores {
            return Ok(false);
        }
        let other_brush = is_static_brush(vm, other)?;
        if !other_brush && !other_enc {
            let actor_brush = is_static_brush(vm, actor)?;
            return if !actor_brush && !actor_enc {
                Ok(optional_scalar_bool(vm, other, "bBlockActors")?
                    && optional_scalar_bool(vm, actor, "bBlockActors")?)
            } else {
                Ok(optional_scalar_bool(vm, other, "bCollideWorld")?
                    && optional_scalar_bool(vm, actor, "bBlockActors")?)
            };
        }
    }
    Ok(optional_scalar_bool(vm, actor, "bCollideWorld")? && optional_scalar_bool(vm, other, "bBlockActors")?)
}

/// All non-null components referenced by `actor`: `CollisionComponent` (if declared) followed by each unique
/// non-null entry of `Components` (if declared).
fn all_components(vm: &Vm, actor: ObjRef, tolerant: bool) -> Result<Vec<ObjRef>, VmError> {
    let space = &vm.space;
    let class = space.heap.get(actor)?.class;
    let mut parts: Vec<ObjRef> = Vec::new();
    if !tolerant || space.prop(class, "CollisionComponent").is_some() {
        check_not_skipped_by_name(vm, actor, "CollisionComponent")?;
        parts.extend(object(space, actor, "CollisionComponent")?);
    }
    if !tolerant || space.prop(class, "Components").is_some() {
        check_not_skipped_by_name(vm, actor, "Components")?;
        for c in objects(space, actor, "Components")?.into_iter().flatten() {
            if !parts.contains(&c) {
                parts.push(c);
            }
        }
    }
    Ok(parts)
}

/// `actor`'s primitive components: its `CollisionComponent`, then each unique non-null entry of `Components`,
/// filtered to `Engine.PrimitiveComponent` subclasses.
fn primitives(vm: &Vm, actor: ObjRef, tolerant: bool) -> Result<Vec<ObjRef>, VmError> {
    let space = &vm.space;
    let Some(primitive) = space.classes.by_path("Engine.PrimitiveComponent") else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for p in all_components(vm, actor, tolerant)? {
        if space.classes.is_child_of(space.heap.get(p)?.class, primitive) {
            out.push(p);
        }
    }
    Ok(out)
}

/// Whether `comp`'s class belongs to one of the 4 `ActorComponent.BeginPlay()` override families (§5).
fn has_begin_play_override(space: &ObjectSpace, comp: ObjRef) -> Result<bool, VmError> {
    let class = space.heap.get(comp)?.class;
    Ok(BEGIN_PLAY_OVERRIDE_FAMILIES.iter().any(|fam| derives_from_path(space, class, fam)))
}

/// The encroachment check on the live `actor` the spawn placed at `location` with `rotation` (module documentation).
/// `Ok(())` is no encroachment, with nothing written. Its refusals are unmarked: the spawn marks them.
pub fn check(vm: &Vm, actor: ObjRef, location: &Value, rotation: &Value) -> Result<(), VmError> {
    let space = &vm.space;
    // Step 1: no collision service -> LayerAbsent (unchanged).
    let Some(model) = collision_model(vm)? else {
        return Err(NotYet::layer_absent(ENCROACHMENT, LAYER, RECORD).into());
    };
    resident(vm, actor, || Ok(format!("{OVERLAP_QUERY}: actor {}, not loaded", name(space, actor)?)))?;
    // Step 2: per-component `ConditionalBeginPlay` (§5).
    // Detached components and all 143 non-overriding component classes are exact no-ops;
    // attached components in the 4 override families refuse with `NotPorted`.
    let components = all_components(vm, actor, false)?;
    for &c in &components {
        resident(vm, c, || Ok(format!("{ATTACH_STEP}: {}, which the store has not loaded", name(space, c)?)))?;
        if optional_scalar_bool(vm, c, "bAttached")? && has_begin_play_override(space, c)? {
            return Err(not_ported(format!("{ATTACH_STEP}: {}", name(space, c)?)));
        }
    }
    // Step 3: encroacher `MOVE_STEP` gate (§6).
    // Non-encroachers skip the temporary move + ForceUpdateComponents block unconditionally.
    if is_encroacher(vm, actor)? {
        check_not_skipped_by_name(vm, actor, "Location")?;
        check_not_skipped_by_name(vm, actor, "Rotation")?;
        if field(space, actor, "Location")? != *location || field(space, actor, "Rotation")? != *rotation {
            return Err(not_ported(MOVE_STEP));
        }
    }
    // Step 4: live actor shape (`extent_live`, not template `extent`). Level BSP is NEVER tested in CheckEncroachment (§7).
    let e = extent_live(vm, actor)?;
    let at = vector(space, location)?;
    let zero_extent = e[0] == 0.0 && e[1] == 0.0 && e[2] == 0.0;
    // Step 5: qualifying colliding primitives on `actor` (§8.1).
    check_not_skipped_by_name(vm, actor, "CollisionComponent")?;
    let collision_comp = object(space, actor, "CollisionComponent")?;
    let mut has_query_primitive = false;
    for p in primitives(vm, actor, false)? {
        if !optional_scalar_bool(vm, p, "bAttached")? {
            continue;
        }
        let is_primary = collision_comp == Some(p) || optional_scalar_bool(vm, p, "AlwaysCheckCollision")?;
        if !is_primary {
            continue;
        }
        if !scalar_bool(vm, p, "CollideActors")? {
            continue;
        }
        has_query_primitive = true;
        break;
    }
    if !has_query_primitive {
        return Ok(());
    }
    let region = Bounds {
        min: [at[0] - e[0], at[1] - e[1], at[2] - e[2]],
        max: [at[0] + e[0], at[1] + e[1], at[2] + e[2]],
    };
    walk_with_extent(vm, model.as_ref(), actor, region, zero_extent)
}

/// Whether `other` is based on `actor`, directly or through its resident `Base` chain (bounded at 256 links).
/// An unloaded/failed/short link or chain exceeding 256 links refuses with `NotPorted` (§8.3); a cycle is
/// `VmError::Script`.
fn based_on(vm: &Vm, other: ObjRef, actor: ObjRef) -> Result<bool, VmError> {
    let space = &vm.space;
    let mut cursor = other;
    let mut seen = DetSet::new();
    for _ in 0..256 {
        if !seen.insert(cursor) {
            return Err(bad("CheckEncroachment", "cyclic Base chain"));
        }
        resident(vm, cursor, || Ok(format!("{OVERLAP_QUERY}: Base link {}, not loaded", name(space, cursor)?)))?;
        if scalar_prop(vm, cursor, "Base")?.is_none() {
            return Ok(false);
        }
        match object(space, cursor, "Base")? {
            Some(b) if b == actor => return Ok(true),
            Some(b) => cursor = b,
            None => return Ok(false),
        }
    }
    Err(not_ported(format!("{OVERLAP_QUERY}: Base chain exceeds 256 links")))
}

/// The port's own overlap walk over the live actors for `actor`'s check over `region` (§8):
/// `Ok(())` when nothing overlaps or survives pre-filters.
#[cfg(test)]
pub(crate) fn walk(vm: &Vm, model: &dyn SpawnCollision, actor: ObjRef, region: Bounds) -> Result<(), VmError> {
    let zero_extent = region.min == region.max;
    walk_with_extent(vm, model, actor, region, zero_extent)
}

fn walk_with_extent(
    vm: &Vm,
    model: &dyn SpawnCollision,
    actor: ObjRef,
    region: Bounds,
    zero_extent: bool,
) -> Result<(), VmError> {
    if !region.is_sound() {
        return Err(not_ported(format!("{OVERLAP_QUERY}: {INVALID_BOUNDS} (the actor's overlap region)")));
    }
    let space = &vm.space;
    resident(vm, actor, || Ok(format!("{OVERLAP_QUERY}: actor {}, not loaded", name(space, actor)?)))?;
    let list = actors_of(vm)?
        .try_borrow()
        .map_err(|_| VmError::ServiceBorrowed("Actors"))?
        .list()
        .to_vec();
    let actor_enc = is_encroacher(vm, actor)?;
    let actor_brush = is_static_brush(vm, actor)?;
    let travel_station = is_travel_station(space, actor)?;
    let block_flag = if zero_extent { "BlockZeroExtent" } else { "BlockNonZeroExtent" };

    for other in list {
        if other == actor {
            continue;
        }
        resident(vm, other, || Ok(format!("{OVERLAP_QUERY}: live actor {}, not loaded", name(space, other)?)))?;
        check_not_skipped_by_name(vm, other, "bDeleteMe")?;
        if is_destroyed(space, other)? {
            continue;
        }
        if optional_scalar_bool(vm, other, "bPendingDelete")? {
            continue;
        }
        let other_class = space.heap.get(other)?.class;
        if derives_from_path(space, other_class, "Engine.WorldInfo") {
            continue;
        }
        if !optional_scalar_bool(vm, other, "bCollideActors")? {
            continue;
        }
        if optional_scalar_bool(vm, other, "bWorldGeometry")? {
            continue;
        }
        if based_on(vm, other, actor)? {
            continue;
        }
        if !travel_station {
            if based_on(vm, actor, other)? {
                continue;
            }
            if actor_enc && is_encroacher(vm, other)? {
                continue;
            }
            if actor_brush && is_static_brush(vm, other)? {
                continue;
            }
        }
        let who = name(space, other)?;
        for part in primitives(vm, other, true)? {
            resident(vm, part, || {
                Ok(format!("{OVERLAP_QUERY}: live actor primitive {who}'s {}, not loaded", name(space, part)?))
            })?;
            if !optional_scalar_bool(vm, part, "CollideActors")? {
                continue;
            }
            if optional_scalar_bool(vm, part, "BulletListener")? {
                continue;
            }
            if !optional_scalar_bool(vm, part, block_flag)? {
                continue;
            }
            match model.actor_bounds(space, part)? {
                Some(b) if !b.is_sound() => {
                    return Err(not_ported(format!(
                        "{OVERLAP_QUERY}: {INVALID_BOUNDS} (the live actor primitive {who}'s {})",
                        name(space, part)?
                    )));
                }
                Some(b) if !b.meets(&region) => continue,
                Some(_) => {
                    return Err(not_ported(format!(
                        "{PER_CLASS_TEST} (the live actor primitive {who}'s {})",
                        name(space, part)?
                    )));
                }
                None => {
                    return Err(not_ported(format!(
                        "{OVERLAP_QUERY} (the live actor primitive {who}'s {}, whose bounds the collision service does \
                         not hold)",
                        name(space, part)?
                    )));
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "placement_encroachment_tests.rs"]
mod tests;
