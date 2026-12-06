//! Four Off resource-pool rules from NATIVE_RESOURCE_POOL_IDLE.md, implemented from its own-words note only.
//! AI-assisted (Codex/GPT-6.1 Sol). All native/gameplay behavior remains UNVERIFIED in the running game.
//! Reference retains its existing bindings and stubs. No regeneration is implemented here.

use ow_core::{NotYet, ParityMode};
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ClassId, ObjRef, PropAddr, PropId, StructId};
use ow_object::layout::PropKind;
use ow_object::value::{StructValue, Value};
use ow_vm::api::Vm;
use ow_vm::error::VmError;
use ow_world::actors::{Actors, SpawnRequest};
use ow_world::pools::{Counters, POOL_SLOTS, after_counted_writes};

use super::access::{get, object, object_of, required, set_required};
use super::{bind_fn, this};

pub const RECORD: &str = "NATIVE_RESOURCE_POOL_IDLE.md";
/// The record of the class starting values (lane FIX-MIND-ADOPT, decision 2026-11-19-26).
pub const RECORD_STARTING: &str = "NATIVE_COMBAT_GROUNDWORK.md sections 1.10 and 1.11";
/// The player controller's native override of the starting values (decision 2026-11-19-46; its rule, decision
/// 2026-11-19-57).
pub const PLAYER_STARTING_VALUES: &str = "WillowGame.WillowPlayerController.ApplyCharacterClassStartingValues";
/// The note both natives are implemented from (lane FIX-CLASS-STARTING-VALUES, decision 2026-11-19-57; the analyst was
/// lane ANALYST-CLASS-STARTING-VALUES, decision 2026-11-19-50).
pub const RECORD_CLASS_STARTING: &str = "docs/verification/NATIVE_CLASS_STARTING_VALUES.md";
/// The note closing duplicate-resource / non-authority `ApplyCharacterClassStartingValues`, `IsStaggered` S2, and
/// `DropCombatPerch` D2/D3 (PR #857, decision 2026-12-04-35, hub rulings R1 and R2).
pub const RECORD_POOL_PERCH_CLOSURES: &str = "docs/verification/NATIVE_AI_HOLDS_AND_SCRIPTED_MOVEMENT.md";
/// The record of the closed `NotRead` gaps across `ow-combat/src/hit/pools.rs` and `ow-world/src/pools.rs`.
pub const GAPS_RECORD: &str = "docs/verification/NATIVE_RESOURCE_POOL_GAPS.md";
/// Active `DropCombatPerch` projectile-initialisation layer (`GAPS_RECORD` section 4.3).
pub const PERCH_INIT_LAYER: &str = "projectile initialization";

/// Explicit Off-only VM service enabling hub ruling R2's headless no-op stand-in for `ResourcePoolManager.CreatePool`'s
/// 5-second on-screen 16-slot overflow debug warning (extending `2026-12-04-05`).
#[derive(Debug, Clone, Copy, Default)]
pub struct HeadlessPoolOverflowWarning;

/// Setup log line when [`enable_headless_pool_overflow_warning`] turns on R2 in `ParityMode::Off`.
pub const POOL_OVERFLOW_INPUT: &str = "harness input: the world turns on the headless no-op stand-in for \
     ResourcePoolManager.CreatePool 16-slot overflow debug warnings (hub ruling 2026-12-04 R2; UNVERIFIED)";

/// Per-call harness input log line when a 16-slot overflow skips its on-screen debug warning under R2.
pub const POOL_OVERFLOW_HEADLESS_LINE: &str = "harness input: ResourcePoolManager.CreatePool skipped the 5-second \
     on-screen 16-slot overflow debug warning and returned an invalid ResourcePoolReference (headless stand-in, \
     hub ruling 2026-12-04 R2; UNVERIFIED)";

/// Typed `NotPorted` refusal when a 16-slot overflow is reached in `Off` without [`HeadlessPoolOverflowWarning`].
pub const POOL_OVERFLOW_REFUSAL: &str = "ResourcePoolManager.CreatePool: 16-slot overflow 5-second on-screen debug \
     warning (enable HeadlessPoolOverflowWarning for R2 headless stand-in)";

/// Enables [`HeadlessPoolOverflowWarning`] in `ParityMode::Off`, logging [`POOL_OVERFLOW_INPUT`].
/// Refuses in `Reference` or if already enabled.
pub fn enable_headless_pool_overflow_warning(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: "HeadlessPoolOverflowWarning".to_string(),
            reason: "headless pool overflow stand-in is an Off harness setting; Reference binds nothing",
        });
    }
    vm.add_service(HeadlessPoolOverflowWarning)?;
    vm.log.push(POOL_OVERFLOW_INPUT.to_string());
    Ok(())
}

/// Explicit Off-only VM service enabling hub ruling R1's headless presentation stand-ins for
/// `WillowAIPawn.DropCombatPerch` D3 (`UpdatePerchState(false)` `"CombatPerch"` mesh-attachment detach,
/// `MatchCombatPerch` snap, and `WillowProjectile.InitializeProjectile` visual/FX hooks; extending `2026-12-04-05`).
#[derive(Debug, Clone, Copy, Default)]
pub struct HeadlessPerchDropVisuals;

/// Setup log line when [`enable_headless_perch_drop_visuals`] turns on R1 in `ParityMode::Off`.
pub const PERCH_DROP_VISUALS_INPUT: &str = "harness input: the world turns on headless presentation stand-ins for \
     WillowAIPawn.DropCombatPerch D3 (CombatPerch mesh-attachment detach, MatchCombatPerch snap, and \
     InitializeProjectile visual/FX hooks; hub ruling 2026-12-04 R1; UNVERIFIED)";

/// Per-call harness input log line when D3 executes under R1.
pub const PERCH_DROP_VISUALS_HEADLESS_LINE: &str = "harness input: WillowAIPawn.DropCombatPerch skipped CombatPerch \
     IInstanceData detach/snap and InitializeProjectile visual/FX hooks (headless presentation stand-in, \
     hub ruling 2026-12-04 R1; UNVERIFIED)";

/// Typed `NotPorted` refusal when D3 is reached in `Off` without [`HeadlessPerchDropVisuals`].
pub const PERCH_DROP_VISUALS_REFUSAL: &str = "WillowAIPawn.DropCombatPerch: D3 CombatPerch mesh-attachment detach, \
     MatchCombatPerch, and InitializeProjectile visual/FX hooks (enable HeadlessPerchDropVisuals for R1 headless stand-in)";

/// Enables [`HeadlessPerchDropVisuals`] in `ParityMode::Off`, logging [`PERCH_DROP_VISUALS_INPUT`].
/// Refuses in `Reference` or if already enabled.
pub fn enable_headless_perch_drop_visuals(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: "HeadlessPerchDropVisuals".to_string(),
            reason: "headless perch-drop visuals stand-in is an Off harness setting; Reference binds nothing",
        });
    }
    vm.add_service(HeadlessPerchDropVisuals)?;
    vm.log.push(PERCH_DROP_VISUALS_INPUT.to_string());
    Ok(())
}

fn float(vm: &mut Vm, pool: ObjRef, name: &str) -> Result<f32, VmError> {
    match required(vm, pool, name, "resource pool")? {
        Value::Float(value) => Ok(value),
        _ => Err(NotYet::not_ported(format!("resource pool float {name}"), RECORD).into()),
    }
}

/// Stamp first, then the class's native hook. The note records four empty hook implementations and leaves the
/// shield implementation unread. It gives no rule for an additional subclass's native override: refuse after
/// the stamp, even if that subclass inherits ResourcePool's script functions. Script method inheritance cannot
/// prove native virtual-hook inheritance. Exact qualified identities prevent an unrelated same-named class
/// from being treated as one of the implementations the note read.
///
/// The identities are the installed packages' (lane LINK-1-NEXT-STOP, decision 2026-11-19-98): `ResourcePool` and
/// `HealthResourcePool` are declared in `Engine`; `AmmoResourcePool`, `ExperienceResourcePool` and `ShieldResourcePool`
/// in `WillowGame`. The note names the classes without their package. Before this, all five were matched under
/// `Engine`, so the installed `WillowGame.AmmoResourcePool` met the unrecorded-override refusal.
/// Read-only preflight for `ShieldResourcePool`'s post-stamp hook, registered into `ow-world` alongside
/// `ResetIdleTimerOff` so `SetCurrentValue` and combat stages refuse unloaded/malformed shield data before writing.
/// Evaluates `primed(...)` against `prospective_current` (`Some(v)` for `SetCurrentValue`, `None` for stored value).
pub(crate) fn shield_hook_preflight(vm: &Vm, pool: ObjRef, prospective_current: Option<f32>) -> Result<(), VmError> {
    if !shield_is_a(vm, pool, "WillowGame.ShieldResourcePool")? {
        return Ok(());
    }
    shield_plan(vm, pool, prospective_current).map(|_| ())
}

/// Applies a planned shield-primed state transition (`bPrimed` write + `ShieldPrimedStateChanged` dispatch).
pub(crate) fn apply_shield_plan(vm: &mut Vm, plan: Option<(ObjRef, bool)>) -> Result<(), VmError> {
    match plan {
        Some((shield, primed)) => {
            let p = vm.space.prop(vm.space.heap.get(shield)?.class, "bPrimed").ok_or_else(|| shield_bad("no bPrimed"))?;
            let d = vm.space.classes.decl(p).ok_or_else(|| shield_bad("bPrimed undeclared"))?;
            if d.array_dim != 1 || !matches!(d.kind, PropKind::Bool) {
                return Err(shield_bad("bPrimed is not declared as a scalar bool"));
            }
            vm.space.write(shield, ow_object::ids::PropAddr::scalar(p), Value::Bool(primed))?;
            super::call_method(vm, shield, SHIELD_EVENT, Vec::new())
                .map(|_| ())
                .map_err(|e| match e {
                    VmError::NotYet(n) => VmError::NotYet(n.after_partial_writes()),
                    other => other,
                })
        }
        None => Ok(()),
    }
}

/// Post-stamp shield-primed hook invoked by `ResourcePool.SetCurrentValue` in Off mode after `CurrentValue` and
/// `PoolIdleDelayStartTime` have been written (does not re-query `WorldTimeQuery` or re-stamp).
pub(crate) fn shield_post_stamp_hook(vm: &mut Vm, pool: ObjRef) -> Result<(), VmError> {
    if !shield_is_a(vm, pool, "WillowGame.ShieldResourcePool")? {
        return Ok(());
    }
    let shield = shield_plan(vm, pool, None)?;
    apply_shield_plan(vm, shield)
}

/// Complete 5-class `ResourcePool` post-stamp hook (`NATIVE_RESOURCE_POOL_GAPS.md` section 1.1, UNVERIFIED in game):
/// stamps `PoolIdleDelayStartTime`, then runs the shield-primed hook on `WillowGame.ShieldResourcePool` (and script
/// descendants); `ResourcePool`, `HealthResourcePool`, `AmmoResourcePool`, and `ExperienceResourcePool` (and their
/// script descendants) share an empty no-op hook.
pub fn reset_idle_timer(vm: &mut Vm, pool: ObjRef) -> Result<(), VmError> {
    let is_shield = shield_is_a(vm, pool, "WillowGame.ShieldResourcePool")?;
    let shield = if is_shield { shield_plan(vm, pool, None)? } else { None };
    let time = vm.world_time_seconds()?;
    set_required(
        vm,
        pool,
        "PoolIdleDelayStartTime",
        Value::Float(time),
        "resource pool",
    )?;
    if !is_shield {
        return Ok(());
    }
    apply_shield_plan(vm, shield)
}

/// The record of the shield hook (lane IMPL-MAYA9-NATIVES).
pub const RECORD_SHIELD: &str = "docs/verification/NATIVE_MAYA9_AND_AFTER.md (section 3.2)";
/// The shield's script event (by fit: the routine finds it by a name kept at run time, not read).
pub const SHIELD_EVENT: &str = "ShieldPrimedStateChanged";
pub const SHIELD_NOT_LOADED: &str = "ShieldResourcePool idle-reset hook: an object the store has not loaded (a load is a write)";
pub const SHIELD_NO_DEFINITION: &str =
    "ShieldResourcePool idle-reset hook: a shield without a definition (the game reads it unchecked)";

fn shield_bad(message: impl Into<String>) -> VmError {
    VmError::Script { function: "ShieldResourcePool idle-reset hook".to_string(), message: message.into() }
}

/// In `ParityMode::Off`, refuses write-free with typed `NotYet::NotRead` when property `p` on `o` (or inherited from
/// its CDO/archetype chain) was skipped during decode.
fn check_not_skipped(
    vm: &Vm,
    o: ObjRef,
    p: PropId,
    field: &str,
    what: &str,
    record: &'static str,
) -> Result<(), VmError> {
    if vm.parity == ParityMode::Off && vm.defs.is_skipped_or_inherited(&vm.space, o, p) {
        return Err(NotYet::not_read(
            format!("{what}: {}.{field} was skipped when decoded", super::access::class_name(vm, o)),
            record,
        )
        .into());
    }
    Ok(())
}

/// `o`'s `name` with its declared kind, read without a load, else a script error naming it.
fn shield_read(vm: &Vm, o: ObjRef, name: &str) -> Result<(Value, PropKind), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| shield_bad(format!("declares no {name}")))?;
    if vm.defs.is_skipped_or_inherited(&vm.space, o, p) {
        return Err(NotYet::not_read(
            format!("ShieldResourcePool idle-reset hook: {name} was skipped on decode (tainted default)"),
            RECORD_SHIELD,
        )
        .into());
    }
    let decl = vm.space.classes.decl(p).ok_or_else(|| shield_bad(format!("{name} undeclared")))?;
    if decl.array_dim != 1 {
        return Err(shield_bad(format!("{name} has array_dim {}, expected scalar (1)", decl.array_dim)));
    }
    let kind = decl.kind.clone();
    Ok((vm.space.read(o, ow_object::ids::PropAddr::scalar(p))?.clone(), kind))
}

/// Slot 0 of an object-array property (`WillowPawn.EquippedItems`: declared as a fixed array of objects in cooked
/// `WillowGame.upk`, or a 1-slot dynamic array of objects in synthetic fixtures). Validates both declaration and slot-0
/// element type, returning `VmError::Script` on any mismatch, and refuses skipped-on-decode tags with `NotRead`.
fn shield_object_slot0(vm: &Vm, o: ObjRef, name: &str) -> Result<Option<ObjRef>, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| shield_bad(format!("declares no {name}")))?;
    if vm.defs.is_skipped_or_inherited(&vm.space, o, p) {
        return Err(NotYet::not_read(
            format!("ShieldResourcePool idle-reset hook: {name} was skipped on decode (tainted default)"),
            RECORD_SHIELD,
        )
        .into());
    }
    let decl = vm.space.classes.decl(p).ok_or_else(|| shield_bad(format!("{name} undeclared")))?;
    if decl.array_dim > 1 && matches!(decl.kind, PropKind::Object { .. }) {
        return match vm.space.read(o, ow_object::ids::PropAddr::element(p, 0))? {
            Value::Object(r) => Ok(*r),
            other => Err(shield_bad(format!("{name}[0] holds {}, not an object", other.kind_name()))),
        };
    }
    if decl.array_dim == 1 && matches!(&decl.kind, PropKind::Array(inner) if matches!(**inner, PropKind::Object { .. })) {
        return match vm.space.read(o, ow_object::ids::PropAddr::scalar(p))? {
            Value::Array(items) => match items.first() {
                None => Ok(None),
                Some(Value::Object(r)) => Ok(*r),
                Some(other) => Err(shield_bad(format!("{name}[0] holds {}, not an object", other.kind_name()))),
            },
            other => Err(shield_bad(format!("{name} holds {}, not an array", other.kind_name()))),
        };
    }
    Err(shield_bad(format!("{name} is declared as {:?}[{}], not an object array", decl.kind, decl.array_dim)))
}

fn shield_object(vm: &Vm, o: ObjRef, name: &str) -> Result<Option<ObjRef>, VmError> {
    match shield_read(vm, o, name)? {
        (Value::Object(x), PropKind::Object { .. }) => Ok(x),
        _ => Err(shield_bad(format!("{name} is not declared as an object"))),
    }
}

fn shield_float(vm: &Vm, o: ObjRef, name: &str) -> Result<f32, VmError> {
    match shield_read(vm, o, name)? {
        (Value::Float(f), PropKind::Float | PropKind::FloatAttribute) => Ok(f),
        _ => Err(shield_bad(format!("{name} is not declared as a float"))),
    }
}

fn shield_bool(vm: &Vm, o: ObjRef, name: &str) -> Result<bool, VmError> {
    match shield_read(vm, o, name)? {
        (Value::Bool(b), PropKind::Bool) => Ok(b),
        _ => Err(shield_bad(format!("{name} is not declared as a bool"))),
    }
}

fn shield_resident(vm: &Vm, o: ObjRef) -> Result<(), VmError> {
    let x = vm.space.heap.get(o)?;
    let short = vm
        .space
        .classes
        .get_layout(x.class)
        .is_none_or(|l| !l.is_defined() || x.slots.len() < l.slot_count() as usize);
    if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || short {
        return Err(NotYet::not_read(SHIELD_NOT_LOADED, RECORD_SHIELD).into());
    }
    Ok(())
}

fn shield_is_a(vm: &Vm, o: ObjRef, path: &str) -> Result<bool, VmError> {
    let mut cursor = Some(vm.space.heap.get(o)?.class);
    let mut steps = 0;
    while let Some(c) = cursor.filter(|_| steps < 256) {
        steps += 1;
        let Some(l) = vm.space.classes.get_layout(c) else {
            return Err(NotYet::not_read(SHIELD_NOT_LOADED, RECORD_SHIELD).into());
        };
        if l.path().as_str().eq_ignore_ascii_case(path) {
            return Ok(true);
        }
        if !l.is_defined() {
            return Err(NotYet::not_read(SHIELD_NOT_LOADED, RECORD_SHIELD).into());
        }
        cursor = l.super_class();
    }
    Ok(false)
}

/// Whether a shield is primed by mechanism `mechanism` (NATIVE_MAYA9_AND_AFTER.md section 3.2's table): C the pool's
/// `CurrentValue`, Min its `MinValue`, Max its `MaxValue`, F its `bHasPoolBeenFullSinceLastBeingDepleted`. Ordered
/// float compares, so a NaN fails each.
pub fn primed(mechanism: u8, c: f32, min: f32, max: f32, full: bool) -> bool {
    match mechanism {
        1 => c == max,
        2 => c <= min || !full,
        3 => c <= min,
        4 => true,
        5 => c > min,
        6 => c > min && full,
        _ => false,
    }
}

/// The shield hook's plan (`NATIVE_RESOURCE_POOL_GAPS.md` section 1.1, read only): `Some((shield, primed))` when
/// `bPrimed` changes. Evaluates `primed(...)` against `prospective_current` (`Some(v)` for `SetCurrentValue`) or the
/// stored `CurrentValue` (`None` for `ResetIdleTimer`), preserves clean no-op early exits when `Definition` or the
/// provider/pawn/shield chain is absent or wrong-class without requiring further residency, and preflights `bPrimed`
/// writeability plus read-only `ShieldPrimedStateChanged` method lookup when `bPrimed` will change.
pub(crate) fn shield_plan(vm: &Vm, pool: ObjRef, prospective_current: Option<f32>) -> Result<Option<(ObjRef, bool)>, VmError> {
    if let Some(v) = prospective_current
        && !v.is_finite()
    {
        return Err(shield_bad(format!("prospective CurrentValue ({v}) is not finite")));
    }
    let stored_c = shield_float(vm, pool, "CurrentValue")?;
    let c = prospective_current.unwrap_or(stored_c);
    let (min, max) = (
        shield_float(vm, pool, "MinValue")?,
        shield_float(vm, pool, "MaxValue")?,
    );
    let full = shield_bool(vm, pool, "bHasPoolBeenFullSinceLastBeingDepleted")?;
    if shield_object(vm, pool, "Definition")?.is_none() {
        return Ok(None);
    }
    let Some(provider) = shield_object(vm, pool, "AssociatedProvider")? else { return Ok(None) };
    if !shield_is_a(vm, provider, "Engine.Controller")? {
        return Ok(None);
    }
    shield_resident(vm, provider)?;
    let Some(pawn) = shield_object(vm, provider, "Pawn")? else { return Ok(None) };
    if !shield_is_a(vm, pawn, "WillowGame.WillowPawn")? {
        return Ok(None);
    }
    shield_resident(vm, pawn)?;
    let Some(shield) = shield_object_slot0(vm, pawn, "EquippedItems")? else { return Ok(None) };
    if !shield_is_a(vm, shield, "WillowGame.WillowShield")? {
        return Ok(None);
    }
    shield_resident(vm, shield)?;
    let Some(def) = shield_object(vm, shield, "ShieldDef")? else {
        // NATIVE_RESOURCE_POOL_GAPS.md section 1.2: native dereferences ShieldDef unchecked -> VmError::Script.
        return Err(shield_bad(SHIELD_NO_DEFINITION));
    };
    shield_resident(vm, def)?;
    let mechanism = match shield_read(vm, def, "ShieldPrimeMechanism")? {
        (Value::Byte(b), PropKind::Byte { .. }) => b,
        _ => return Err(shield_bad("ShieldPrimeMechanism is not declared as a byte")),
    };
    let now = primed(mechanism, c, min, max, full);
    let was = shield_bool(vm, shield, "bPrimed")?;
    if now != was {
        let shield_entry = vm.space.heap.get(shield)?;
        let p_primed = vm
            .space
            .prop(shield_entry.class, "bPrimed")
            .ok_or_else(|| shield_bad("no bPrimed"))?;
        let d_primed = vm
            .space
            .classes
            .decl(p_primed)
            .ok_or_else(|| shield_bad("bPrimed undeclared"))?;
        if d_primed.array_dim != 1 || !matches!(d_primed.kind, PropKind::Bool) {
            return Err(shield_bad("bPrimed is not declared as a scalar bool"));
        }
        vm.space
            .heap
            .check_write_in(
                &vm.space.classes,
                shield,
                ow_object::ids::PropAddr::scalar(p_primed),
                &[],
                &Value::Bool(now),
            )
            .map_err(|e| shield_bad(format!("bPrimed write preflight failed: {e}")))?;
        let method = vm
            .find_loaded_method(shield_entry.class, SHIELD_EVENT, shield_entry.state)
            .ok_or_else(|| {
                NotYet::not_read(
                    format!(
                        "ShieldResourcePool idle-reset hook: class code for {SHIELD_EVENT} is unloaded (a load is a write)"
                    ),
                    RECORD_SHIELD,
                )
            })?;
        if let Some(f) = method {
            if let Some(d) = vm.function(f)
                && let Some(key) = &d.native_key
                && !vm.is_bound_unaudited(f)
            {
                return Err(NotYet::not_ported(
                    format!("ShieldResourcePool idle-reset hook: unbound native {SHIELD_EVENT} ({key})"),
                    RECORD_SHIELD,
                )
                .into());
            }
            vm.check_call(f, Vec::new())?;
        }
    }
    Ok((now != was).then_some((shield, now)))
}

/// Strict stored-float delay comparison; only a passed delay clears the stamp. No world read or regeneration.
pub fn has_idle_delay_passed(vm: &mut Vm, pool: ObjRef, current: f32) -> Result<bool, VmError> {
    let start = float(vm, pool, "PoolIdleDelayStartTime")?;
    let delay = float(vm, pool, "OnIdleRegenerationDelay")?;
    if start > 0.0 && current < start + delay {
        return Ok(false);
    }
    set_required(
        vm,
        pool,
        "PoolIdleDelayStartTime",
        Value::Float(0.0),
        "resource pool",
    )?;
    Ok(true)
}

pub(super) fn register(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    vm.add_service(ow_world::pools::ResetIdleTimerOff(reset_idle_timer))?;
    vm.add_service(ow_world::pools::ShieldPostStampHookOff(shield_post_stamp_hook))?;
    vm.add_service(ow_world::pools::ShieldHookPreflightOff(shield_hook_preflight))?;
    bind_fn(vm, "Engine.ResourcePoolManager.ShutDown", |c| {
        let manager = this(c, "ResourcePoolManager.ShutDown")?;
        // The existing body preserves authority, slot order, script dispatch and partial effects on error.
        ow_world::pools::delete_all_pools(c.vm, Some(manager))?;
        Ok(Value::None)
    })?;
    bind_fn(vm, "Engine.Controller.ApplyCharacterClassStartingValues", |c| {
        let controller = this(c, "Controller.ApplyCharacterClassStartingValues")?;
        let class = class_argument(c.arg(0)?, "Controller.ApplyCharacterClassStartingValues")?;
        apply_class_starting_values(c.vm, controller, class)?;
        Ok(Value::None)
    })?;
    // The player controller's own override is native too (its declaration carries no script; lane FIX-PLAYER-CLASS-B,
    // decision 2026-11-19-46), NATIVE_CLASS_STARTING_VALUES.md section 2 (decision 2026-11-19-57).
    bind_fn(vm, PLAYER_STARTING_VALUES, |c| {
        let controller = this(c, "WillowPlayerController.ApplyCharacterClassStartingValues")?;
        let class = class_argument(c.arg(0)?, "WillowPlayerController.ApplyCharacterClassStartingValues")?;
        apply_class_starting_values(c.vm, controller, class)?;
        Ok(Value::None)
    })?;
    // Two natives of the AI mind's class route (NATIVE_MIND_ROUTE.md sections 1 and 2; decision 2026-11-19-32).
    bind_fn(vm, "WillowGame.WillowPawn.SetDefaultPhysics", |c| {
        let pawn = this(c, "WillowPawn.SetDefaultPhysics")?;
        set_default_physics(c.vm, pawn)?;
        Ok(Value::None)
    })?;
    for path in [
        "WillowGame.WillowPawn.GetExpLevel",
        "WillowGame.WillowPlayerPawn.GetExpLevel",
        "WillowGame.WillowAIPawn.GetExpLevel",
    ] {
        bind_fn(vm, path, |c| {
            let pawn = this(c, "WillowPawn.GetExpLevel")?;
            get_exp_level(c.vm, pawn)
        })?;
    }
    // IsStaggered on the two pawn classes that declare it (NATIVE_IS_STAGGERED.md; lane IMPL-IS-STAGGERED).
    for path in IS_STAGGERED {
        bind_fn(vm, path, |c| {
            let pawn = this(c, "WillowPawn.IsStaggered")?;
            Ok(Value::Bool(is_staggered(c.vm, pawn)?))
        })?;
    }
    // DropCombatPerch (NATIVE_DROP_COMBAT_PERCH.md; lane IMPL-DROPCOMBATPERCH).
    bind_fn(vm, DROP_COMBAT_PERCH, |c| {
        let pawn = this(c, "WillowAIPawn.DropCombatPerch")?;
        drop_combat_perch(c.vm, pawn)?;
        Ok(Value::None)
    })?;
    bind_fn(vm, "Engine.ResourcePool.GetTimeSeconds", |c| {
        this(c, "ResourcePool.GetTimeSeconds")?;
        Ok(Value::Float(c.vm.world_time_seconds()?))
    })?;
    bind_fn(vm, "Engine.ResourcePool.HasIdleDelayPassed", |c| {
        let pool = this(c, "ResourcePool.HasIdleDelayPassed")?;
        let Value::Float(current) = c.arg(0)? else {
            return Err(NotYet::not_ported("HasIdleDelayPassed float CurrentTime", RECORD).into());
        };
        let current = *current;
        Ok(Value::Bool(has_idle_delay_passed(c.vm, pool, current)?))
    })
}

/// The class argument of either native. One that is not an object reference is a script error, never "no class"
/// (which would delete every pool; review r1 of #412).
fn class_argument(v: &Value, unit: &str) -> Result<Option<ObjRef>, VmError> {
    match v {
        Value::Object(o) => Ok(*o),
        other => Err(super::access::error(format!(
            "{unit}: the class argument is not an object reference ({})",
            other.kind_name()
        ))),
    }
}

/// `ApplyCharacterClassStartingValues(inCharacterClass)` on any controller, Off, from NATIVE_CLASS_STARTING_VALUES.md
/// alone (clean room; decision 2026-11-19-57). A `WillowPlayerController` (or a subclass) gets the override of section
/// 2, every other controller (AI minds included) the `Controller` base of section 1. Both natives' bindings come here,
/// so a call through the base on a player controller runs the override, as a native virtual does.
///
/// **The base (section 1):** every pool of the controller's `ResourcePoolManager` is deleted, always. Then, with a
/// class, one pool per entry of its `ResourcePools` in array order, then `AccuracyPoolDefinition` into `AccuracyPool`
/// and `OffHandAccuracyPoolDefinition` into `OffHandAccuracyPool`, each only when set. The pools are made by
/// `CreatePool` with the controller as owner (the lowest free slot); a manager that call spawns is written back to
/// `ResourcePoolManager`. No role check, and nothing else changes.
///
/// **The override (section 2):** the base first, with the same class. Then, decided from the controller as it stands
/// after the base, only on the authority (`Role` is `ROLE_Authority`): with the controller's own `PlayerClass` (not the
/// argument), pools for its `ExperiencePoolDefinition`, `SkillCooldownPoolDefinition` and
/// `MeleeSkillCooldownPoolDefinition`, in that order and each only when set, stored as `ExpPool`, `SkillCooldownPool`
/// and `MeleeSkillCooldownPool`; then, with or without a `PlayerClass`, the controller's script event
/// `OnPlayerClassChange()`, run through the VM.
///
/// **References left as they were:** no stored pool reference is cleared. With no class, an unset definition, a
/// controller that is not the authority or no `PlayerClass`, the field keeps what it held. Its pool was deleted, so it
/// reads as not valid by the manager's GUID rule (open question 2 is not decided here).
///
/// **Refusals.** Every refusal that can be decided is decided before the first delete, on the controller as it is when
/// the call starts (`NATIVE_RESOURCE_POOL_GAPS.md` sections 2.3–2.4; `NATIVE_AI_HOLDS_AND_SCRIPTED_MOVEMENT.md` §3.1,
/// hub ruling R2):
/// - bad data (`VmError::Script`): a class whose `ResourcePools` is not an array of objects, or whose accuracy
///   definition fields are not objects (all three must be declared); a `Role` that is not a byte; a `PlayerClass` or a
///   player definition field that is not an object; a reference field that is not a pool reference struct (all four
///   fields, their kinds); a `ResourcePools` declared with another element kind (even when empty); a reference struct
///   whose `PoolManager` or `Data` cannot hold the manager or the pool class; a controller without
///   `OnPlayerClassChange`; or a planned pool class without `InitializeAuthoritative` when creation will run on an
///   authoritative manager;
/// - duplicate resources and non-authoritative managers: `CreatePool` runs with `bReinitializeExistingPool = false`, so
///   a duplicate resource returns `PoolRef::INVALID` without mutating the existing pool; a non-authoritative or
///   unspawned manager skips deletion and creation, stores `PoolRef::INVALID` into set named fields, and leaves the
///   manager untouched (an authoritative `WillowPlayerController` still runs `OnPlayerClassChange`); a 16-slot overflow
///   of a distinct non-duplicate pool refuses `NotYet { NotPorted }` unless [`HeadlessPoolOverflowWarning`] (hub ruling
///   R2) is enabled;
/// - `NotYet { NotPorted }`: when the event will run and resolves to the stock declaration, its final call's
///   `InitPlayerSkillTree` being a native nothing binds (NATIVE_SKILLS.md; an override is taken as it is); a planned
///   pool class's `InitializeAuthoritative` (when creation will run), or an existing pool's `ShutDown` (when deletion
///   will run), being a native nothing binds (a pool without `ShutDown` is skipped by the pool record's rule).
///
/// After the first delete, a refusal (a pool's `ShutDown` or `InitializeAuthoritative`, or the event's script) is
/// **terminal**: nothing is put back, its text starts "stopped after partial writes", and its kind is kept.
///
/// Open question 1 (whether the argument and `PlayerClass` can differ) does not change the rule: each step reads what
/// the note says it reads. UNVERIFIED in the running game.
pub fn apply_class_starting_values(vm: &mut Vm, controller: ObjRef, class: Option<ObjRef>) -> Result<(), VmError> {
    let player = match vm.find_class("WillowGame.WillowPlayerController") {
        Ok(player) => {
            let own = vm.space.heap.get(controller)?.class;
            vm.space.classes.is_child_of(own, player)
        }
        Err(_) => false,
    };
    let unit = if player {
        "WillowPlayerController.ApplyCharacterClassStartingValues"
    } else {
        "Controller.ApplyCharacterClassStartingValues"
    };
    // Validate controller's ResourcePoolManager scalar object declaration up front.
    let mgr_prop = scalar_prop(&vm.space, vm.space.heap.get(controller)?.class, "ResourcePoolManager", unit, "an object", |k| {
        matches!(k, PropKind::Object { .. })
    })?;
    check_not_skipped(vm, controller, mgr_prop, "ResourcePoolManager", unit, RECORD_POOL_PERCH_CLOSURES)?;
    let initial_manager = match vm.space.read(controller, PropAddr::scalar(mgr_prop))? {
        Value::Object(m) => *m,
        other => {
            return Err(super::access::error(format!(
                "{unit}: ResourcePoolManager holds {}, not an object",
                other.kind_name()
            )));
        }
    };
    let base = base_plan(vm, class, unit)?;
    let (authority, extra) = if player { override_plan(vm, controller, unit)? } else { (false, Vec::new()) };
    let all: Vec<Step> = base.iter().chain(&extra).copied().collect();
    let creates_before = manager_can_create(vm, controller, initial_manager)?;
    let types = check_plan(vm, controller, &all, unit, &[], creates_before)?;
    if player && authority {
        check_event(vm, controller, unit)?;
    }
    check_deletes(vm, controller)?;
    // The first delete: from here on a refusal is terminal.
    let before = Counters::read(vm);
    let committed = (|| -> Result<(), VmError> {
        let mut manager = initial_manager;
        ow_world::pools::delete_all_pools(vm, manager)?;
        for (&(def, field), ty) in base.iter().zip(&types) {
            create(vm, controller, &mut manager, def, field, *ty, unit)?;
        }
        if !player {
            return Ok(());
        }
        // The override is decided from the controller after the base (the note's order), checked against the live
        // manager state (existing pools and authority) before creating override pools.
        let (authority_now, extra_now) = override_plan(vm, controller, unit)?;
        let creates_now = manager_can_create(vm, controller, manager)?;
        let existing_now = if creates_now {
            live_pool_identities(vm, manager)?
        } else {
            Vec::new()
        };
        let extra_types = check_plan(vm, controller, &extra_now, unit, &existing_now, creates_now)?;
        if authority_now && !authority {
            check_event(vm, controller, unit)?;
        }
        for (&(def, field), ty) in extra_now.iter().zip(&extra_types) {
            create(vm, controller, &mut manager, def, field, *ty, unit)?;
        }
        if authority_now {
            super::call_method(vm, controller, "OnPlayerClassChange", vec![])?;
        }
        Ok(())
    })();
    committed.map_err(|e| after_counted_writes(vm, before, e))
}

/// One pool to make: its definition and the controller field that stores its reference (none for `ResourcePools`).
type Step = (ObjRef, Option<&'static str>);

/// Scalar property declaration check (`array_dim == 1`) with expected kind.
fn scalar_prop(
    space: &ObjectSpace,
    class: ClassId,
    name: &str,
    what: &str,
    want: &str,
    ok: fn(&PropKind) -> bool,
) -> Result<PropId, VmError> {
    let class_path_str = space.classes.get_layout(class).map(|l| l.path().to_string()).unwrap_or_default();
    let bad = |why: String| super::access::error(format!("{what}: {class_path_str}.{name} {why}"));
    let p = space.prop(class, name).ok_or_else(|| bad("is not declared".to_string()))?;
    match space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && ok(&d.kind) => Ok(p),
        Some(d) if d.array_dim != 1 => Err(bad(format!("is a static array of {} (expected scalar)", d.array_dim))),
        _ => Err(bad(format!("is not {want}"))),
    }
}

/// Scalar struct field check (`array_dim == 1`) returning field index.
fn struct_scalar_field(
    space: &ObjectSpace,
    ty: StructId,
    name: &str,
    what: &str,
    want: &str,
    ok: fn(&PropKind) -> bool,
) -> Result<usize, VmError> {
    let layout = space.classes.struct_layout(ty).ok_or_else(|| super::access::error(format!("{what}: struct has no layout")))?;
    let id = space.names.find(name).ok_or_else(|| super::access::error(format!("{what}: struct has no {name}")))?;
    let (index, decl) = layout.field(id).ok_or_else(|| super::access::error(format!("{what}: struct declares no {name}")))?;
    if decl.array_dim != 1 {
        return Err(super::access::error(format!(
            "{what}: struct.{name} is a static array of {} (expected scalar)",
            decl.array_dim
        )));
    }
    if !ok(&decl.kind) {
        return Err(super::access::error(format!("{what}: struct.{name} is not {want}")));
    }
    usize::try_from(index).map_err(|_| super::access::error(format!("{what}: struct.{name} index out of range")))
}

/// The base's pools from the class argument: its `ResourcePools` in order (None entries skipped: `CreatePool` makes
/// nothing for one), then the two accuracy definitions when set. The three fields must be declared with their kinds.
fn base_plan(vm: &mut Vm, class: Option<ObjRef>, unit: &str) -> Result<Vec<Step>, VmError> {
    let Some(class) = class else { return Ok(Vec::new()) };
    let class = super::access::loaded(vm, class)?;
    let mut plan = Vec::new();
    // The declared element kind, checked even for an empty array (review r2 of #444, item 5), with scalar array_dim == 1.
    let own = vm.space.heap.get(class)?.class;
    let decl = vm.space.prop(own, "ResourcePools").and_then(|p| vm.space.classes.decl(p));
    if !matches!(decl, Some(d) if d.array_dim == 1 && matches!(&d.kind, PropKind::Array(inner) if matches!(**inner, PropKind::Object { .. }))) {
        return Err(super::access::error(format!(
            "{unit}: {} does not declare ResourcePools as an array of objects",
            super::access::class_name(vm, class)
        )));
    }
    match required(vm, class, "ResourcePools", unit)? {
        Value::Array(list) => {
            for v in list.iter() {
                match v {
                    Value::Object(Some(d)) => plan.push((*d, None)),
                    Value::Object(None) => {}
                    other => {
                        return Err(super::access::error(format!(
                            "{unit}: an entry of the class's ResourcePools holds {}, not an object",
                            other.kind_name()
                        )));
                    }
                }
            }
        }
        other => {
            return Err(super::access::error(format!(
                "{unit}: the class's ResourcePools holds {}, not an array",
                other.kind_name()
            )));
        }
    }
    for (def, field) in [("AccuracyPoolDefinition", "AccuracyPool"), ("OffHandAccuracyPoolDefinition", "OffHandAccuracyPool")] {
        if let Some(d) = object_field(vm, class, def, unit)? {
            plan.push((d, Some(field)));
        }
    }
    Ok(plan)
}

/// The override's part, from the controller as it is now: whether it is the authority, and the `PlayerClass` pools
/// it will make (none off the authority or without a `PlayerClass`).
fn override_plan(vm: &mut Vm, controller: ObjRef, unit: &str) -> Result<(bool, Vec<Step>), VmError> {
    let authority = super::with_state(vm, |s| s.authority)?;
    let own = vm.space.heap.get(controller)?.class;
    let role_p = scalar_prop(&vm.space, own, "Role", unit, "a byte", |k| matches!(k, PropKind::Byte { .. }))?;
    check_not_skipped(vm, controller, role_p, "Role", unit, RECORD_POOL_PERCH_CLOSURES)?;
    let authority = match vm.space.read(controller, PropAddr::scalar(role_p))? {
        Value::Byte(r) => i64::from(*r) == i64::from(authority),
        other => return Err(super::access::error(format!("{unit}: Role holds {}, not a byte", other.kind_name()))),
    };
    if !authority {
        return Ok((false, Vec::new()));
    }
    let mut plan = Vec::new();
    if let Some(pc) = object_field(vm, controller, "PlayerClass", unit)? {
        let pc = super::access::loaded(vm, pc)?;
        for (def, field) in [
            ("ExperiencePoolDefinition", "ExpPool"),
            ("SkillCooldownPoolDefinition", "SkillCooldownPool"),
            ("MeleeSkillCooldownPoolDefinition", "MeleeSkillCooldownPool"),
        ] {
            if let Some(d) = object_field(vm, pc, def, unit)? {
                plan.push((d, Some(field)));
            }
        }
    }
    Ok((true, plan))
}

/// A declared scalar object field of `o` (`array_dim == 1`): its object, or None when unset; undeclared or of another
/// kind is bad data.
fn object_field(vm: &mut Vm, o: ObjRef, name: &str, unit: &str) -> Result<Option<ObjRef>, VmError> {
    let o = super::access::loaded(vm, o)?;
    let own = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(own, name).ok_or_else(|| {
        super::access::error(format!("{unit}: {} has no property {name}", super::access::class_name(vm, o)))
    })?;
    match vm.space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && matches!(d.kind, PropKind::Object { .. }) => {}
        Some(d) if d.array_dim != 1 => {
            return Err(super::access::error(format!(
                "{unit}: {} {name} is a static array of {} (expected scalar object)",
                super::access::class_name(vm, o),
                d.array_dim
            )));
        }
        _ => {
            return Err(super::access::error(format!(
                "{unit}: {} {name} is not an object",
                super::access::class_name(vm, o)
            )));
        }
    }
    check_not_skipped(vm, o, p, name, unit, RECORD_POOL_PERCH_CLOSURES)?;
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Object(v) => Ok(*v),
        other => Err(super::access::error(format!(
            "{unit}: {} {name} holds {}, not an object",
            super::access::class_name(vm, o),
            other.kind_name()
        ))),
    }
}

/// Whether `CreatePool` will create pools on `manager` (authoritative) or spawn an authoritative manager for
/// `controller`.
fn manager_can_create(vm: &Vm, controller: ObjRef, manager: Option<ObjRef>) -> Result<bool, VmError> {
    match manager {
        Some(m) => ow_world::pools::is_authoritative(&vm.space, m),
        None => ow_world::pools::can_spawn_manager(vm, controller),
    }
}

/// Live `(definition, resource)` pairs currently occupying slots in `manager` (for override preflight after base).
fn live_pool_identities(vm: &mut Vm, manager: Option<ObjRef>) -> Result<Vec<(ObjRef, Option<ObjRef>)>, VmError> {
    let Some(m) = manager else { return Ok(Vec::new()) };
    let mut out = Vec::new();
    for (_, pool) in ow_world::pools::pools_of(&vm.space, m)? {
        if let Some(def) = object(vm, pool, "Definition")? {
            let def = super::access::loaded(vm, def)?;
            let resource = object(vm, def, "Resource")?;
            out.push((def, resource));
        }
    }
    Ok(out)
}

/// Checks a plan before writing (`NATIVE_RESOURCE_POOL_GAPS.md` sections 2.3–2.5;
/// `NATIVE_AI_HOLDS_AND_SCRIPTED_MOVEMENT.md` §3.1, hub ruling R2, UNVERIFIED in game):
/// - duplicate resources (`bReinitializeExistingPool = false`): leaves existing pools untouched and returns the
///   invalid `ResourcePoolReference` (written to stored reference fields; skipped for `ResourcePools[i]`);
/// - non-authoritative or unspawned manager (`creates_in_manager == false`): creates nothing, returns invalid
///   `ResourcePoolReference` (written to stored reference fields);
/// - 16-slot overflow on a distinct non-duplicate pool: requires [`HeadlessPoolOverflowWarning`] (R2), else
///   `NotYet { NotPorted }` before any write;
/// - every pool that will actually be created: checks `InitializeAuthoritative` (`VmError::Script` if missing,
///   `NotYet { NotPorted }` if unbound native) and reference struct compatibility.
fn check_plan(
    vm: &mut Vm,
    controller: ObjRef,
    plan: &[Step],
    unit: &str,
    existing: &[(ObjRef, Option<ObjRef>)],
    creates_in_manager: bool,
) -> Result<Vec<Option<StructId>>, VmError> {
    let mut seen_defs: Vec<ObjRef> = existing.iter().map(|(d, _)| *d).collect();
    let mut seen_resources: Vec<ObjRef> = existing.iter().filter_map(|(_, r)| *r).collect();
    let mut occupied = existing.len();
    let mut types = Vec::with_capacity(plan.len());
    for &(def, field) in plan {
        let def = super::access::loaded(vm, def)?;
        if !creates_in_manager {
            // Non-authoritative / unspawned manager: CreatePool creates nothing and returns PoolRef::INVALID.
            let ty = match field {
                Some(field) => Some(reference_type(vm, controller, field, unit)?),
                None => None,
            };
            types.push(ty);
            continue;
        }
        let resource = object(vm, def, "Resource")?;
        let is_dup = seen_defs.contains(&def) || resource.is_some_and(|r| seen_resources.contains(&r));
        if is_dup {
            // bReinitializeExistingPool = false: existing pool untouched, returns PoolRef::INVALID.
            let ty = match field {
                Some(field) => Some(reference_type(vm, controller, field, unit)?),
                None => None,
            };
            types.push(ty);
            continue;
        }
        if occupied >= usize::from(POOL_SLOTS) {
            // 16-slot overflow (no matching slot, no empty slot): R2 explicit opt-in headless stand-in.
            if vm.service::<HeadlessPoolOverflowWarning>().is_none() {
                return Err(NotYet::not_ported(POOL_OVERFLOW_REFUSAL, RECORD_POOL_PERCH_CLOSURES).into());
            }
            let ty = match field {
                Some(field) => Some(reference_type(vm, controller, field, unit)?),
                None => None,
            };
            types.push(ty);
            continue;
        }
        let pool_class = ow_world::pools::pool_class_of(vm, def)?;
        if let Some(class) = pool_class {
            let Some(f) = vm.find_method(class, "InitializeAuthoritative", None)? else {
                return Err(super::access::error(format!(
                    "{unit}: the pool class {} has no InitializeAuthoritative",
                    class_path(vm, class)
                )));
            };
            unbound_native(vm, f, "a pool's InitializeAuthoritative")?;
            occupied += 1;
            seen_defs.push(def);
            if let Some(r) = resource {
                seen_resources.push(r);
            }
        }
        types.push(match field {
            Some(field) => {
                let ty = reference_type(vm, controller, field, unit)?;
                check_reference_holds(vm, controller, ty, pool_class, field, unit)?;
                Some(ty)
            }
            None => None,
        });
    }
    Ok(types)
}
/// The existing pools' `ShutDown`, which the delete runs (review r2 of #444, item 1): a class without one is skipped
/// by the pool record's rule; one that is a native nothing binds is `NotYet { NotPorted }`. Only an authoritative
/// manager's pools are deleted.
fn check_deletes(vm: &mut Vm, controller: ObjRef) -> Result<(), VmError> {
    let Some(m) = object(vm, controller, "ResourcePoolManager")? else { return Ok(()) };
    if !ow_world::pools::is_authoritative(&vm.space, m)? {
        return Ok(());
    }
    for (_, pool) in ow_world::pools::pools_of(&vm.space, m)? {
        let (class, state) = {
            let x = vm.space.heap.get(pool)?;
            (x.class, x.state)
        };
        if let Some(f) = vm.find_method(class, "ShutDown", state)? {
            unbound_native(vm, f, "an existing pool's ShutDown")?;
        }
    }
    Ok(())
}

/// `NotYet { NotPorted }` when `f` is a native nothing binds.
fn unbound_native(vm: &Vm, f: ow_object::ids::FuncId, what: &str) -> Result<(), VmError> {
    if let Some(key) = vm.function(f).and_then(|d| d.native_key.clone())
        && !vm.is_bound_unaudited(f)
    {
        return Err(NotYet::not_ported(
            format!("ApplyCharacterClassStartingValues: {what} is the native {key}, which nothing binds"),
            RECORD_CLASS_STARTING,
        )
        .into());
    }
    Ok(())
}

fn class_path(vm: &Vm, class: ow_object::ids::ClassId) -> String {
    vm.space.classes.get_layout(class).map(|l| l.path().to_string()).unwrap_or_default()
}

/// The reference struct `ty` of `field` must be able to hold what the call writes (review r2 of #444, item 5): its
/// `PoolManager` the manager the pool goes into (the controller's, or the class a spawn makes), its `Data` the pool
/// class `pool_class` (when the definition makes one).
fn check_reference_holds(
    vm: &mut Vm,
    controller: ObjRef,
    ty: StructId,
    pool_class: Option<ow_object::ids::ClassId>,
    field: &str,
    unit: &str,
) -> Result<(), VmError> {
    let manager_class = match object(vm, controller, "ResourcePoolManager")? {
        Some(m) => vm.space.heap.get(m)?.class,
        None => vm.find_class(ow_world::pools::MANAGER_CLASS)?,
    };
    for (name, held) in [("PoolManager", Some(manager_class)), ("Data", pool_class)] {
        let Some(held) = held else { continue };
        let target = vm
            .space
            .names
            .find(name)
            .and_then(|n| vm.space.classes.struct_layout(ty)?.field(n).map(|(_, d)| d.kind.clone()));
        let fits = match target {
            Some(PropKind::Object { class }) => vm.space.classes.is_child_of(held, class),
            _ => false,
        };
        if !fits {
            return Err(super::access::error(format!(
                "{unit}: {field}.{name} cannot hold a {}",
                class_path(vm, held)
            )));
        }
    }
    Ok(())
}

/// The event, checked before it runs (review r2 of #444, item 3). `OnPlayerClassChange` is resolved virtually on the
/// controller's own class; none is bad data. When it resolves to the stock declaration on `WillowPlayerController`
/// (the event the note describes), its final call to `WillowPlayerController.InitPlayerSkillTree` is known: a native
/// nothing binds there is `NotYet { NotPorted }` (NATIVE_SKILLS.md). An override is taken as it is: no assumption is
/// made about what it calls, and a refusal inside it is terminal.
fn check_event(vm: &mut Vm, controller: ObjRef, unit: &str) -> Result<(), VmError> {
    let own = vm.space.heap.get(controller)?.class;
    let state = vm.space.heap.get(controller)?.state;
    let Some(event) = vm.find_method(own, "OnPlayerClassChange", state)? else {
        return Err(super::access::error(format!("{unit}: the controller has no OnPlayerClassChange")));
    };
    let stock = vm.find_function("WillowGame.WillowPlayerController.OnPlayerClassChange").ok();
    if stock == Some(event)
        && let Ok(tree) = vm.find_function("WillowGame.WillowPlayerController.InitPlayerSkillTree")
        && let Some(key) = vm.function(tree).and_then(|d| d.native_key.clone())
        && !vm.is_bound_unaudited(tree)
    {
        return Err(NotYet::not_ported(
            format!(
                "ApplyCharacterClassStartingValues: the stock OnPlayerClassChange calls {key}, which nothing binds \
                 (NATIVE_SKILLS.md)"
            ),
            RECORD_CLASS_STARTING,
        )
        .into());
    }
    Ok(())
}

/// Makes one pool through `CreatePool` (`bReinitializeExistingPool = false`), writes the manager back if changed,
/// and stores the reference in `field` when there is one. On 16-slot overflow of a non-duplicate resource, logs
/// [`POOL_OVERFLOW_HEADLESS_LINE`] under [`HeadlessPoolOverflowWarning`] (R2) or refuses with `NotPorted`.
fn create(
    vm: &mut Vm,
    controller: ObjRef,
    manager: &mut Option<ObjRef>,
    def: ObjRef,
    field: Option<&'static str>,
    ty: Option<StructId>,
    unit: &str,
) -> Result<(), VmError> {
    let before_manager = *manager;
    if let Some(m) = before_manager
        && ow_world::pools::is_authoritative(&vm.space, m)?
    {
        let existing = live_pool_identities(vm, Some(m))?;
        let def_loaded = super::access::loaded(vm, def)?;
        let resource = object(vm, def_loaded, "Resource")?;
        let is_dup = existing.iter().any(|(d, r)| *d == def_loaded || (resource.is_some() && *r == resource));
        if !is_dup && existing.len() >= usize::from(POOL_SLOTS) {
            if vm.service::<HeadlessPoolOverflowWarning>().is_none() {
                return Err(NotYet::not_ported(POOL_OVERFLOW_REFUSAL, RECORD_POOL_PERCH_CLOSURES).into());
            }
            vm.log.push(POOL_OVERFLOW_HEADLESS_LINE.to_string());
        }
    }
    let made = ow_world::pools::create_pool(vm, *manager, Some(controller), Some(def), false)?;
    *manager = made.manager;
    if *manager != before_manager {
        set_required(vm, controller, "ResourcePoolManager", Value::Object(*manager), unit)?;
    }
    if let (Some(field), Some(ty)) = (field, ty) {
        let v = ow_world::pools::ref_value(&vm.space, ty, made.reference)?;
        set_required(vm, controller, field, v, unit)?;
    }
    Ok(())
}

/// The struct type of the controller's scalar pool reference field `field`, checked to be a pool reference struct.
fn reference_type(vm: &Vm, controller: ObjRef, field: &str, unit: &str) -> Result<StructId, VmError> {
    let class_id = vm.space.heap.get(controller)?.class;
    let ty = vm
        .space
        .prop(class_id, field)
        .and_then(|p| vm.space.classes.decl(p))
        .and_then(|d| match d.kind {
            PropKind::Struct(t) if d.array_dim == 1 => Some(t),
            _ => None,
        })
        .ok_or_else(|| super::access::error(format!("{unit}: the controller has no struct property {field}")))?;
    ow_world::pools::check_reference_type(&vm.space, ty)?;
    Ok(ty)
}

/// The record of the route natives (decision 2026-11-19-32).
pub const RECORD_ROUTE: &str = "NATIVE_MIND_ROUTE.md";

/// `WillowPawn.SetDefaultPhysics()` (NATIVE_MIND_ROUTE.md section 1), Off. The gates first. Nothing changes when:
/// - the pawn is gone (`bDeleteMe` or `bIsDead`);
/// - it has no `SMComponent`;
/// - that component's `CurrentSMData.SMD` is a `WillowGame.SpecialMove_Spawned` (a pawn in its spawn move keeps its
///   physics); with a special move set, a world whose classes lack `SpecialMove_Spawned` is an error.
///
/// The gate on the pawn's `ObjectArchetype` being a `Pawn` always passes for a pawn here: its archetype is its template
/// or its class default object, both pawns (UNVERIFIED; the port does not model `ObjectArchetype`).
///
/// Past the gates the native sets the default physics, copies `bCollideWorld` and, unless two pawn queries both answer
/// true, the collision flags from the archetype: [`crate::default_physics::past_the_gates`] (the queries named by
/// NATIVE_SET_DEFAULT_PHYSICS_AND_SPAWN_BALANCE.md section 2). UNVERIFIED in the running game.
pub fn set_default_physics(vm: &mut Vm, pawn: ObjRef) -> Result<(), VmError> {
    let flag = |vm: &mut Vm, name: &str| -> Result<bool, VmError> {
        Ok(matches!(get(vm, pawn, name)?, Some(Value::Bool(true))))
    };
    if flag(vm, "bDeleteMe")? || flag(vm, "bIsDead")? {
        return Ok(());
    }
    let Some(component) = object(vm, pawn, "SMComponent")? else {
        return Ok(());
    };
    let current = get(vm, component, "CurrentSMData")?;
    let smd = current
        .as_ref()
        .and_then(|v| ow_combat_field(vm, v, "SMD"))
        .and_then(|v| object_of(&v));
    if let Some(smd) = smd {
        // `SpecialMove_Spawned` is a `WillowGame` class (research/native_by_class.json). A failed lookup is an error,
        // never a gate that silently passes (review r1 of #418).
        let spawned = vm.find_class("WillowGame.SpecialMove_Spawned")?;
        let own = vm.space.heap.get(smd)?.class;
        if vm.space.classes.is_child_of(own, spawned) {
            return Ok(());
        }
    }
    // Past the gates: the three queries, named by NATIVE_SET_DEFAULT_PHYSICS_AND_SPAWN_BALANCE.md section 2
    // (`crate::default_physics`, lane IMPL-SETDEFAULTPHYSICS-AND-MIND-RECALC).
    crate::default_physics::past_the_gates(vm, pawn)
}

/// A field of a struct value by name.
fn ow_combat_field(vm: &Vm, v: &Value, name: &str) -> Option<Value> {
    let s = v.as_struct()?;
    let id = vm.space.names.find(name)?;
    let (index, _) = vm.space.classes.struct_layout(s.ty)?.field(id)?;
    s.fields.get(usize::try_from(index).ok()?).cloned()
}

/// `GetExpLevel()` on a pawn (`NATIVE_RESOURCE_POOL_GAPS.md` section 4.1, complete 5-class `WillowPawn` census,
/// UNVERIFIED in game):
/// - `WillowGame.WillowPlayerPawn` (and script subclasses): reads `PlayerReplicationInfo` cast to
///   `WillowGame.WillowPlayerReplicationInfo`, falling back to `DrivenVehicle.PlayerReplicationInfo`, returning its
///   `ExpLevel` int or `0` if neither is a `WillowPlayerReplicationInfo`.
/// - `WillowGame.WillowAIPawn`, `WillowGame.WillowAICranePawn`, `WillowGame.DeployableTurretActor`: returns `ExpLevel`.
/// - Bare abstract `WillowGame.WillowPawn`: `VmError::Script`.
pub fn get_exp_level(vm: &mut Vm, pawn: ObjRef) -> Result<Value, VmError> {
    shield_resident(vm, pawn)?;
    if shield_is_a(vm, pawn, "WillowGame.WillowPlayerPawn")? {
        let mut pri = match object(vm, pawn, "PlayerReplicationInfo")? {
            Some(o) if shield_is_a(vm, o, "WillowGame.WillowPlayerReplicationInfo")? => Some(o),
            _ => None,
        };
        if pri.is_none()
            && let Some(veh) = object(vm, pawn, "DrivenVehicle")?
        {
            shield_resident(vm, veh)?;
            pri = match object(vm, veh, "PlayerReplicationInfo")? {
                Some(o) if shield_is_a(vm, o, "WillowGame.WillowPlayerReplicationInfo")? => Some(o),
                _ => None,
            };
        }
        return match pri {
            Some(pri) => {
                shield_resident(vm, pri)?;
                match get(vm, pri, "ExpLevel")? {
                    Some(v @ Value::Int(_)) => Ok(v),
                    _ => Err(super::access::error(
                        "WillowPlayerPawn.GetExpLevel: WillowPlayerReplicationInfo has no int ExpLevel",
                    )),
                }
            }
            None => Ok(Value::Int(0)),
        };
    }
    if shield_is_a(vm, pawn, "WillowGame.WillowAIPawn")? {
        return match get(vm, pawn, "ExpLevel")? {
            Some(v @ Value::Int(_)) => Ok(v),
            _ => Err(super::access::error("WillowAIPawn.GetExpLevel: the pawn has no int ExpLevel")),
        };
    }
    Err(super::access::error(
        "WillowPawn.GetExpLevel: abstract WillowPawn has no GetExpLevel implementation",
    ))
}

/// The record of [`is_staggered`].
pub const RECORD_STAGGER: &str = "docs/verification/NATIVE_IS_STAGGERED.md";
/// The two declarations bound to [`is_staggered`].
pub const IS_STAGGERED: [&str; 2] = ["WillowGame.WillowPawn.IsStaggered", "WillowGame.WillowAIPawn.IsStaggered"];

/// The native (C++) descendants of `WillowAIPawn`, carried with the binding so the class check stays load-free: the
/// two children of `WillowAIPawn` in `WillowGame`'s export super chain (NATIVE_IS_STAGGERED.md section 3, step 4;
/// NATIVE_DROP_COMBAT_PERCH.md, D2). `research/native_by_class.json` holds function counts only, so it cannot decide
/// which class is native; the list is recorded instead.
pub const NATIVE_AI_PAWN_DESCENDANTS: [&str; 2] = ["WillowGame.WillowAICranePawn", "WillowGame.DeployableTurretActor"];
/// The struct type the AI rule reads.
pub const STAGGER_STATE_DATA: &str = "WillowGame.WillowAIPawn.StaggerStateData";

/// `IsStaggered()` on a pawn in Off (NATIVE_IS_STAGGERED.md section 3 + NATIVE_AI_HOLDS_AND_SCRIPTED_MOVEMENT.md
/// section 3.2 S2 closure). **UNVERIFIED in the running game.** It writes, loads and draws nothing. Both
/// `WillowAICranePawn` and `DeployableTurretActor` inherit `WillowAIPawn.IsStaggered`, and `WillowPlayerPawn` inherits
/// `WillowPawn.IsStaggered` (returns false).
pub fn is_staggered(vm: &Vm, pawn: ObjRef) -> Result<bool, VmError> {
    is_staggered_with(vm, pawn, &[])
}

/// [`is_staggered`] (`NATIVE_RESOURCE_POOL_GAPS.md` section 4.2, complete 5-class `WillowPawn` census, UNVERIFIED in
/// game). Keeps S1 loader/residency guards; any `WillowAIPawn` subclass (`WillowAIPawn`, `WillowAICranePawn`,
/// `DeployableTurretActor`, and script subclasses) reads `StaggerState.bIsStaggered`; any other `WillowPawn`
/// (`WillowPawn`, `WillowPlayerPawn`, and script subclasses) returns `false`.
pub fn is_staggered_with(vm: &Vm, pawn: ObjRef, _native: &[&str]) -> Result<bool, VmError> {
    let space = &vm.space;
    let path = ow_attr::eval::class_path(space, pawn);
    let obj = space.heap.get(pawn)?;
    let class = obj.class;
    let willow_pawn = space.classes.by_path("WillowGame.WillowPawn");
    if !willow_pawn.is_some_and(|p| space.classes.is_child_of(class, p)) {
        return Err(super::access::error(format!("WillowPawn.IsStaggered: {path} is not a WillowPawn")));
    }
    // S1 names the object, as ow-attr's eval.rs stand-in text does: its class path and its own name (review r1 of #619).
    let object = format!("{path} {}", space.names.text(obj.name));
    if vm.defs.is_unloaded(space, pawn) {
        return Err(NotYet::not_read(
            format!("WillowPawn.IsStaggered: the pawn {object} is an unloaded handle (a load is a write)"),
            RECORD_STAGGER,
        )
        .into());
    }
    if vm.defs.is_failed(space, pawn) {
        return Err(NotYet::not_read(
            format!("WillowPawn.IsStaggered: the pawn {object} failed to load"),
            RECORD_STAGGER,
        )
        .into());
    }
    let ai = space.classes.by_path("WillowGame.WillowAIPawn");
    if ai.is_some_and(|a| space.classes.is_child_of(class, a)) {
        // A stand-in with no properties: only the AI branch reads `StaggerState.bIsStaggered`, so the slotless guard
        // applies strictly here (`NATIVE_RESOURCE_POOL_GAPS.md` section 4.2); `WillowPawn`/`WillowPlayerPawn` read zero
        // fields and return `false` cleanly even on a slotless stand-in.
        let short = space
            .classes
            .get_layout(class)
            .is_none_or(|l| !l.is_defined() || (obj.slots.is_empty() && l.slot_count() > 0));
        if short {
            return Err(NotYet::not_read(
                format!(
                    "WillowPawn.IsStaggered: the pawn {object} is a stand-in with no properties (an object the store \
                     cannot load)"
                ),
                RECORD_STAGGER,
            )
            .into());
        }
        let bad = |why: &str| super::access::error(format!("WillowAIPawn.IsStaggered: {path}.StaggerState {why}"));
        let p = space.prop(class, "StaggerState").ok_or_else(|| bad("is not declared"))?;
        let Some(decl) = space.classes.decl(p) else {
            return Err(bad("is not a struct"));
        };
        if decl.array_dim != 1 {
            return Err(bad("is not a scalar struct"));
        }
        let PropKind::Struct(sid) = decl.kind else {
            return Err(bad("is not a struct"));
        };
        let typed = space.classes.struct_layout(sid).is_some_and(|l| l.path().as_str().eq_ignore_ascii_case(STAGGER_STATE_DATA));
        if !typed {
            return Err(bad(&format!("is not a {STAGGER_STATE_DATA}")));
        }
        let layout = space.classes.struct_layout(sid).ok_or_else(|| bad("has no layout"))?;
        let flag_id = space.names.find("bIsStaggered").ok_or_else(|| bad("has no bIsStaggered"))?;
        let (idx, flag_decl) = layout.field(flag_id).ok_or_else(|| bad("has no bIsStaggered"))?;
        if flag_decl.array_dim != 1 {
            return Err(bad("has a non-scalar bIsStaggered"));
        }
        if !matches!(flag_decl.kind, PropKind::Bool) {
            return Err(bad(&format!("has a bIsStaggered of kind {}, not a bool", flag_decl.kind.kind_name())));
        }
        check_not_skipped(vm, pawn, p, "StaggerState", "WillowAIPawn.IsStaggered", RECORD_STAGGER)?;
        let state = space.read(pawn, PropAddr::scalar(p))?;
        let Some(s) = state.as_struct() else {
            return Err(bad("is not a struct"));
        };
        return match s.fields.get(usize::try_from(idx).unwrap_or(usize::MAX)) {
            Some(Value::Bool(b)) => Ok(*b),
            Some(other) => Err(bad(&format!("has a bIsStaggered of kind {}, not a bool", other.kind_name()))),
            None => Err(bad("has no bIsStaggered")),
        };
    }
    Ok(false)
}

/// The record of [`drop_combat_perch`].
pub const RECORD_PERCH: &str = "docs/verification/NATIVE_DROP_COMBAT_PERCH.md";
/// The declaration bound to [`drop_combat_perch`].
pub const DROP_COMBAT_PERCH: &str = "WillowGame.WillowAIPawn.DropCombatPerch";
/// D3's earlier text (retained as a constant; D3 is implemented under R1 and refuses with
/// [`PERCH_DROP_VISUALS_REFUSAL`] when [`HeadlessPerchDropVisuals`] is disabled).
pub const PERCH_DROP: &str = "WillowAIPawn.DropCombatPerch: perch projectile spawn and launch";
/// `ROLE_Authority` as the raw byte the guard compares (the stock enum, UNVERIFIED).
pub const ROLE_AUTHORITY: u8 = 3;
/// `EPhysics.PHYS_RigidBody` raw byte value (UE3 stock enum, UNVERIFIED).
const PHYS_RIGID_BODY: u8 = 10;
/// `DropCombatPerch` launch speed along pawn facing in Unreal units per second (§3.3 step 5, UNVERIFIED).
pub const PERCH_LAUNCH_SPEED: f64 = 100.0;

/// `WillowAIPawn.DropCombatPerch()` in Off (NATIVE_DROP_COMBAT_PERCH.md section 3 +
/// NATIVE_AI_HOLDS_AND_SCRIPTED_MOVEMENT.md sections 3.2-3.3 and hub ruling R1). **UNVERIFIED in the running game.**
/// Both `WillowAICranePawn` and `DeployableTurretActor` inherit `WillowAIPawn.DropCombatPerch` unchanged (D2 closed).
pub fn drop_combat_perch(vm: &mut Vm, pawn: ObjRef) -> Result<(), VmError> {
    drop_combat_perch_with(vm, pawn, &[])
}

/// [`drop_combat_perch`] (`NATIVE_RESOURCE_POOL_GAPS.md` section 4.3 complete 3-class `WillowAIPawn` census +
/// `NATIVE_AI_HOLDS_AND_SCRIPTED_MOVEMENT.md` §3.3, hub ruling R1, UNVERIFIED in game).
/// Preflight is strictly write-free, load-free and RNG-free; the first failure is the answer:
/// 1. the receiver's class is `WillowAIPawn` or a child (`by_path` and `is_child_of` only): otherwise `VmError::Script`;
/// 2. **D1**, `NotYet { NotRead }`: an unloaded handle, failed handle, or slotless stand-in;
/// 3. all `WillowAIPawn` descendants (`WillowAIPawn`, `WillowAICranePawn`, `DeployableTurretActor`, and children) share
///    the single `WillowAIPawn` body (D2 settled);
/// 4. guard declarations, by name (`array_dim == 1`): `Role` byte, `PerchProjectile` object, `bPerchAttached` bool;
/// 5. the guard, in order: `Role != 3`, or `PerchProjectile == None`, or `bPerchAttached == false` -> returns `Ok(())`
///    with nothing written, loaded, or drawn;
/// 6. **D3** (guard holds): requires opt-in [`HeadlessPerchDropVisuals`] (hub ruling R1, else `NotYet { NotPorted }`
///    before any write); spawns `PerchProjectile.ProjectileClass` at pawn's `Location`/`Rotation`, clears
///    `PerchState.AttachmentName`, runs `UpdatePerchState(false)` (clearing `bPerchAttached` only when `Mesh != None`),
///    runs `InitializeProjectile(PerchProjectile, ExpLevel)` gameplay state (`Definition`, `ExpLevel = max(ExpLevel, 1)`),
///    launches at 100 uu/s along pawn facing (`Velocity`, facing `Rotation`, `Acceleration`), skips `MatchCombatPerch`
///    and visual/FX hooks under R1, and clears `PerchProjectile = None`.
pub fn drop_combat_perch_with(vm: &mut Vm, pawn: ObjRef, _native: &[&str]) -> Result<(), VmError> {
    const WHAT: &str = "WillowAIPawn.DropCombatPerch";
    let (class, proj_def, role_p, proj_p, attached_p) = {
        let space = &vm.space;
        // A receiver the heap does not hold (a freed handle) is an invalid receiver: a script error, as the note says
        // for one outside `WillowAIPawn` (review r1 of #626).
        let obj = space
            .heap
            .get(pawn)
            .map_err(|e| super::access::error(format!("{WHAT}: the receiver is not a live object ({e})")))?;
        let path = ow_attr::eval::class_path(space, pawn);
        let class = obj.class;
        if !space.classes.by_path("WillowGame.WillowAIPawn").is_some_and(|a| space.classes.is_child_of(class, a)) {
            return Err(super::access::error(format!("{WHAT}: {path} is not a WillowAIPawn")));
        }
        // D1 names the object (class path and name) and uses ow-attr's stand-in condition, as IsStaggered's S1 does.
        let object = format!("{path} {}", space.names.text(obj.name));
        if vm.defs.is_unloaded(space, pawn) {
            return Err(NotYet::not_read(format!("{WHAT}: the pawn {object} is an unloaded handle (a load is a write)"), RECORD_PERCH).into());
        }
        if vm.defs.is_failed(space, pawn) {
            return Err(NotYet::not_read(format!("{WHAT}: the pawn {object} failed to load"), RECORD_PERCH).into());
        }
        let short = space
            .classes
            .get_layout(class)
            .is_none_or(|l| !l.is_defined() || (obj.slots.is_empty() && l.slot_count() > 0));
        if short {
            return Err(NotYet::not_read(
                format!("{WHAT}: the pawn {object} is a stand-in with no properties (an object the store cannot load)"),
                RECORD_PERCH,
            )
            .into());
        }
        // Every guard declaration is checked before any slot is read; then the slots are read and tested in the guard's
        // order, and the first failing guard answers, so a later slot is never read (review r1 of #626).
        let role_p = scalar_prop(space, class, "Role", WHAT, "a byte", |k| matches!(k, PropKind::Byte { .. }))?;
        let proj_p = scalar_prop(space, class, "PerchProjectile", WHAT, "an object", |k| matches!(k, PropKind::Object { .. }))?;
        let attached_p = scalar_prop(space, class, "bPerchAttached", WHAT, "a bool", |k| matches!(k, PropKind::Bool))?;
        let read = |p, field: &str| -> Result<&Value, VmError> {
            check_not_skipped(vm, pawn, p, field, WHAT, RECORD_PERCH)?;
            Ok(space.read(pawn, PropAddr::scalar(p))?)
        };
        if !matches!(read(role_p, "Role")?, Value::Byte(ROLE_AUTHORITY)) {
            return Ok(());
        }
        let proj_def = match read(proj_p, "PerchProjectile")? {
            Value::Object(Some(def)) => *def,
            _ => return Ok(()),
        };
        if !matches!(read(attached_p, "bPerchAttached")?, Value::Bool(true)) {
            return Ok(());
        }
        (class, proj_def, role_p, proj_p, attached_p)
    };
    let _ = role_p;
    // D3 (guard holds): opt-in Off headless stand-in under hub ruling R1.
    if vm.service::<HeadlessPerchDropVisuals>().is_none() {
        return Err(NotYet::not_ported(PERCH_DROP_VISUALS_REFUSAL, RECORD_POOL_PERCH_CLOSURES).into());
    }
    // Strict write-free, load-free, RNG-free D3 preflight before any spawn or write.
    let plan = plan_perch_drop(vm, pawn, class, proj_def, proj_p, attached_p)?;
    let Some(plan) = plan else {
        // ProjectileClass is None: spawn fails immediately without modifying PerchState, bPerchAttached, or PerchProjectile.
        return Ok(());
    };
    let before = Counters::read(vm);
    let outcome = execute_perch_drop(vm, pawn, proj_def, &plan);
    outcome.map_err(|e| after_counted_writes(vm, before, e))
}

struct PerchDropPlan {
    proj_class: ClassId,
    pawn_loc: Value,
    pawn_rot: Value,
    perch_state_p: PropId,
    cleared_perch_state: Value,
    attached_p: PropId,
    proj_p: PropId,
    has_mesh: bool,
    exp_level: i32,
    launch_vel: [f64; 3],
    launch_rot: [i32; 3],
    proj_vel_p: PropId,
    proj_vel_ty: StructId,
    proj_rot_p: PropId,
    proj_rot_ty: StructId,
    proj_accel_p: PropId,
    proj_accel_ty: StructId,
    proj_def_p: PropId,
    proj_exp_level_p: PropId,
    proj_physics_p: PropId,
    proj_accel_rate_p: Option<PropId>,
    proj_collision_p: Option<PropId>,
    proj_instigator_p: Option<PropId>,
}

/// Strictly read-only, load-free preflight for D3. Returns `Ok(None)` if `PerchProjectile.ProjectileClass` is `None`.
fn plan_perch_drop(
    vm: &Vm,
    pawn: ObjRef,
    pawn_class: ClassId,
    proj_def: ObjRef,
    proj_p: PropId,
    attached_p: PropId,
) -> Result<Option<PerchDropPlan>, VmError> {
    const WHAT: &str = "WillowAIPawn.DropCombatPerch";
    let space = &vm.space;
    // 1. Verify PerchProjectile definition residency (no load).
    let def_obj = space
        .heap
        .get(proj_def)
        .map_err(|e| super::access::error(format!("{WHAT}: PerchProjectile is not a live object ({e})")))?;
    let def_path = ow_attr::eval::class_path(space, proj_def);
    let def_label = format!("{def_path} {}", space.names.text(def_obj.name));
    if vm.defs.is_unloaded(space, proj_def) {
        return Err(NotYet::not_read(
            format!("{WHAT}: PerchProjectile {def_label} is an unloaded handle (a load is a write)"),
            RECORD_POOL_PERCH_CLOSURES,
        )
        .into());
    }
    if vm.defs.is_failed(space, proj_def) {
        return Err(NotYet::not_read(
            format!("{WHAT}: PerchProjectile {def_label} failed to load"),
            RECORD_POOL_PERCH_CLOSURES,
        )
        .into());
    }
    let def_short = space
        .classes
        .get_layout(def_obj.class)
        .is_none_or(|l| !l.is_defined() || def_obj.slots.len() < l.slot_count() as usize);
    if def_short {
        return Err(NotYet::not_read(
            format!("{WHAT}: PerchProjectile {def_label} is a stand-in with no properties"),
            RECORD_POOL_PERCH_CLOSURES,
        )
        .into());
    }
    // 2. Read PerchProjectile.ProjectileClass (scalar class property).
    let pc_p = scalar_prop(space, def_obj.class, "ProjectileClass", WHAT, "a class", |k| matches!(k, PropKind::Class { .. }))?;
    check_not_skipped(vm, proj_def, pc_p, "ProjectileClass", WHAT, RECORD_POOL_PERCH_CLOSURES)?;
    let proj_class = match space.read(proj_def, PropAddr::scalar(pc_p))? {
        Value::Class(Some(c)) => *c,
        Value::Class(None) | Value::None => return Ok(None),
        other => {
            return Err(super::access::error(format!(
                "{WHAT}: ProjectileClass holds {}, not a class",
                other.kind_name()
            )));
        }
    };
    if space.classes.get_layout(proj_class).is_none_or(|l| !l.is_defined()) {
        return Err(NotYet::not_read(
            format!("{WHAT}: ProjectileClass layout is not loaded (a load is a write)"),
            RECORD_POOL_PERCH_CLOSURES,
        )
        .into());
    }
    // 3. Check world / Actors layer presence before any write.
    let actors = vm.service::<Actors>().ok_or_else(|| {
        NotYet::layer_absent("WillowAIPawn.DropCombatPerch spawn requires Actors service", "ow-world", RECORD_POOL_PERCH_CLOSURES)
    })?;
    let world_info = actors
        .try_borrow()
        .map_err(|_| VmError::ServiceBorrowed("Actors"))?
        .world_info()
        .ok_or_else(|| {
            NotYet::layer_absent(
                "WillowAIPawn.DropCombatPerch spawn in a level without WorldInfo",
                "the map load (Actors::place_world_info)",
                RECORD_POOL_PERCH_CLOSURES,
            )
        })?;
    let wi = space.heap.get(world_info)?;
    let wi_slotless = space
        .classes
        .get_layout(wi.class)
        .is_none_or(|l| !l.is_defined() || wi.slots.len() < l.slot_count() as usize);
    if vm.defs.is_unloaded(space, world_info) || vm.defs.is_failed(space, world_info) || wi_slotless {
        return Err(NotYet::not_read(
            format!("{WHAT}: WorldInfo is not resident (a load is a write)"),
            RECORD_POOL_PERCH_CLOSURES,
        )
        .into());
    }
    // 4. Validate pawn fields: Location, Rotation, PerchState.AttachmentName, Mesh, ExpLevel.
    let loc_p = scalar_prop(space, pawn_class, "Location", WHAT, "a struct", |k| matches!(k, PropKind::Struct(_)))?;
    check_not_skipped(vm, pawn, loc_p, "Location", WHAT, RECORD_POOL_PERCH_CLOSURES)?;
    let pawn_loc = space.read(pawn, PropAddr::scalar(loc_p))?.clone();
    let _ = read_vector_finite(space, &pawn_loc, WHAT, "Location")?;

    let rot_p = scalar_prop(space, pawn_class, "Rotation", WHAT, "a struct", |k| matches!(k, PropKind::Struct(_)))?;
    check_not_skipped(vm, pawn, rot_p, "Rotation", WHAT, RECORD_POOL_PERCH_CLOSURES)?;
    let pawn_rot = space.read(pawn, PropAddr::scalar(rot_p))?.clone();
    let [pitch, yaw, _roll] = read_rotator(space, &pawn_rot, WHAT, "Rotation")?;

    let perch_state_p = scalar_prop(space, pawn_class, "PerchState", WHAT, "a struct", |k| matches!(k, PropKind::Struct(_)))?;
    check_not_skipped(vm, pawn, perch_state_p, "PerchState", WHAT, RECORD_POOL_PERCH_CLOSURES)?;
    let perch_state_val = space.read(pawn, PropAddr::scalar(perch_state_p))?.clone();
    let Some(ps_struct) = perch_state_val.as_struct() else {
        return Err(super::access::error(format!("{WHAT}: PerchState holds {}, not a struct", perch_state_val.kind_name())));
    };
    let attach_idx = struct_scalar_field(space, ps_struct.ty, "AttachmentName", WHAT, "a name", |k| matches!(k, PropKind::Name))?;
    let none_name = space
        .names
        .find("None")
        .ok_or_else(|| super::access::error(format!("{WHAT}: name table lacks None")))?;
    let mut cleared = StructValue::clone(ps_struct);
    if attach_idx >= cleared.fields.len() {
        return Err(super::access::error(format!("{WHAT}: PerchState lacks AttachmentName slot")));
    }
    cleared.fields[attach_idx] = Value::Name(none_name);
    let cleared_perch_state = Value::Struct(std::rc::Rc::new(cleared));

    let mesh_p = scalar_prop(space, pawn_class, "Mesh", WHAT, "an object", |k| matches!(k, PropKind::Object { .. }))?;
    check_not_skipped(vm, pawn, mesh_p, "Mesh", WHAT, RECORD_POOL_PERCH_CLOSURES)?;
    let has_mesh = match space.read(pawn, PropAddr::scalar(mesh_p))? {
        Value::Object(m) => m.is_some(),
        other => return Err(super::access::error(format!("{WHAT}: Mesh holds {}, not an object", other.kind_name()))),
    };

    let exp_p = scalar_prop(space, pawn_class, "ExpLevel", WHAT, "an int", |k| matches!(k, PropKind::Int))?;
    check_not_skipped(vm, pawn, exp_p, "ExpLevel", WHAT, RECORD_POOL_PERCH_CLOSURES)?;
    let exp_level = match space.read(pawn, PropAddr::scalar(exp_p))? {
        Value::Int(n) => *n,
        other => return Err(super::access::error(format!("{WHAT}: ExpLevel holds {}, not an int", other.kind_name()))),
    };

    // Dry-run pawn heap writes before any mutation.
    space.heap.check_write_in(&space.classes, pawn, PropAddr::scalar(perch_state_p), &[], &cleared_perch_state)?;
    if has_mesh {
        space.heap.check_write_in(&space.classes, pawn, PropAddr::scalar(attached_p), &[], &Value::Bool(false))?;
    }
    space.heap.check_write_in(&space.classes, pawn, PropAddr::scalar(proj_p), &[], &Value::Object(None))?;

    // 5. Compute launch velocity (100 uu/s along pawn facing) and facing rotation (finite checked).
    let (launch_vel, launch_rot) = compute_perch_launch(pitch, yaw, WHAT)?;

    // 6. Validate projectile class fields (all scalar array_dim == 1).
    let proj_struct_prop = |name: &str| -> Result<(PropId, StructId), VmError> {
        let p = scalar_prop(space, proj_class, name, WHAT, "a struct", |k| matches!(k, PropKind::Struct(_)))?;
        let Some(PropKind::Struct(ty)) = space.classes.decl(p).map(|d| d.kind.clone()) else {
            unreachable!();
        };
        Ok((p, ty))
    };
    let (_proj_loc_p, proj_loc_ty) = proj_struct_prop("Location")?;
    validate_vector_layout(space, proj_loc_ty, WHAT, "Projectile.Location")?;
    let (proj_rot_p, proj_rot_ty) = proj_struct_prop("Rotation")?;
    validate_rotator_layout(space, proj_rot_ty, WHAT, "Projectile.Rotation")?;
    let (proj_vel_p, proj_vel_ty) = proj_struct_prop("Velocity")?;
    validate_vector_layout(space, proj_vel_ty, WHAT, "Projectile.Velocity")?;
    let (proj_accel_p, proj_accel_ty) = proj_struct_prop("Acceleration")?;
    validate_vector_layout(space, proj_accel_ty, WHAT, "Projectile.Acceleration")?;

    let proj_def_p = scalar_prop(space, proj_class, "Definition", WHAT, "an object", |k| matches!(k, PropKind::Object { .. }))?;
    if let Some(PropKind::Object { class: target_cls }) = space.classes.decl(proj_def_p).map(|d| &d.kind)
        && !space.classes.is_child_of(def_obj.class, *target_cls)
    {
        return Err(super::access::error(format!(
            "{WHAT}: Projectile.Definition cannot hold {def_path}"
        )));
    }
    let proj_exp_level_p = scalar_prop(space, proj_class, "ExpLevel", WHAT, "an int", |k| matches!(k, PropKind::Int))?;
    let proj_physics_p = scalar_prop(space, proj_class, "Physics", WHAT, "a byte", |k| matches!(k, PropKind::Byte { .. }))?;

    let opt_scalar = |name: &str, want: &str, ok: fn(&PropKind) -> bool| -> Result<Option<PropId>, VmError> {
        if space.prop(proj_class, name).is_none() {
            return Ok(None);
        }
        Ok(Some(scalar_prop(space, proj_class, name, WHAT, want, ok)?))
    };
    let proj_accel_rate_p = opt_scalar("AccelRate", "a float", |k| matches!(k, PropKind::Float | PropKind::FloatAttribute))?;
    let proj_collision_p = opt_scalar("CollisionComponent", "an object", |k| matches!(k, PropKind::Object { .. }))?;
    let proj_instigator_p = opt_scalar("Instigator", "an object", |k| matches!(k, PropKind::Object { .. }))?;

    Ok(Some(PerchDropPlan {
        proj_class,
        pawn_loc,
        pawn_rot,
        perch_state_p,
        cleared_perch_state,
        attached_p,
        proj_p,
        has_mesh,
        exp_level,
        launch_vel,
        launch_rot,
        proj_vel_p,
        proj_vel_ty,
        proj_rot_p,
        proj_rot_ty,
        proj_accel_p,
        proj_accel_ty,
        proj_def_p,
        proj_exp_level_p,
        proj_physics_p,
        proj_accel_rate_p,
        proj_collision_p,
        proj_instigator_p,
    }))
}

fn execute_perch_drop(vm: &mut Vm, pawn: ObjRef, proj_def: ObjRef, plan: &PerchDropPlan) -> Result<(), VmError> {
    const WHAT: &str = "WillowAIPawn.DropCombatPerch";
    // Step 1: Spawn actor of PerchProjectile.ProjectileClass at pawn's Location and Rotation (null owner/template).
    let req = SpawnRequest::new(Some(plan.proj_class))
        .with_location(plan.pawn_loc.clone())
        .with_rotation(plan.pawn_rot.clone());
    let Some(proj) = ow_world::actors::spawn(vm, pawn, &req)? else {
        // Spawn failed: return immediately without modifying PerchState, bPerchAttached, or PerchProjectile.
        return Ok(());
    };
    // Null instigator per §3.3 step 1.
    if let Some(inst_p) = plan.proj_instigator_p {
        vm.space.write(proj, PropAddr::scalar(inst_p), Value::Object(None))?;
    }
    // Step 2: Clear PerchState.AttachmentName = None.
    vm.space.write(pawn, PropAddr::scalar(plan.perch_state_p), plan.cleared_perch_state.clone())?;
    // Step 3: UpdatePerchState(false) — clears bPerchAttached only when Mesh != None (CombatPerch detach skipped under R1).
    if plan.has_mesh {
        vm.space.write(pawn, PropAddr::scalar(plan.attached_p), Value::Bool(false))?;
    }
    // Step 4: WillowProjectile.InitializeProjectile(PerchProjectile, ExpLevel) gameplay state (visual/FX skipped under R1).
    let clamped_level = plan.exp_level.max(1);
    vm.space.write(proj, PropAddr::scalar(plan.proj_def_p), Value::Object(Some(proj_def)))?;
    vm.space.write(proj, PropAddr::scalar(plan.proj_exp_level_p), Value::Int(clamped_level))?;
    // Step 5: WillowProjectile.Init(100 * forward(pawn.Rotation)).
    check_not_skipped(vm, proj, plan.proj_physics_p, "Physics", WHAT, RECORD_POOL_PERCH_CLOSURES)?;
    let physics = match vm.space.read(proj, PropAddr::scalar(plan.proj_physics_p))? {
        Value::Byte(b) => *b,
        other => {
            return Err(super::access::error(format!(
                "{WHAT}: Projectile.Physics holds {}, not a byte",
                other.kind_name()
            )));
        }
    };
    let has_collision = match plan.proj_collision_p {
        Some(col_p) => {
            check_not_skipped(vm, proj, col_p, "CollisionComponent", WHAT, RECORD_POOL_PERCH_CLOSURES)?;
            matches!(vm.space.read(proj, PropAddr::scalar(col_p))?, Value::Object(Some(_)))
        }
        None => false,
    };
    if physics == PHYS_RIGID_BODY && has_collision {
        return Err(NotYet::layer_absent(
            "WillowProjectile.Init rigid-body impulse (PHYS_RigidBody)",
            "physics",
            RECORD_POOL_PERCH_CLOSURES,
        )
        .into());
    }
    let accel_mag = match plan.proj_accel_rate_p {
        Some(acc_p) => {
            check_not_skipped(vm, proj, acc_p, "AccelRate", WHAT, RECORD_POOL_PERCH_CLOSURES)?;
            match vm.space.read(proj, PropAddr::scalar(acc_p))? {
                Value::Float(f) if f.is_finite() => f64::from(*f),
                Value::Float(_) => return Err(super::access::error(format!("{WHAT}: Projectile.AccelRate is not finite"))),
                other => {
                    return Err(super::access::error(format!(
                        "{WHAT}: Projectile.AccelRate holds {}, not a float",
                        other.kind_name()
                    )));
                }
            }
        }
        None => 0.0,
    };
    let [vx, vy, vz] = plan.launch_vel;
    let speed = ow_core::num::sqrt_f64(vx * vx + vy * vy + vz * vz);
    let (ax, ay, az) = if speed > 0.0 {
        (vx / speed * accel_mag, vy / speed * accel_mag, vz / speed * accel_mag)
    } else {
        (0.0, 0.0, 0.0)
    };
    if !(ax.is_finite() && ay.is_finite() && az.is_finite()) {
        return Err(super::access::error(format!("{WHAT}: computed Acceleration is not finite")));
    }
    let vel_val = make_vector(&vm.space, plan.proj_vel_ty, [vx as f32, vy as f32, vz as f32], WHAT)?;
    let rot_val = make_rotator(&vm.space, plan.proj_rot_ty, plan.launch_rot, WHAT)?;
    let accel_val = make_vector(&vm.space, plan.proj_accel_ty, [ax as f32, ay as f32, az as f32], WHAT)?;
    vm.space.write(proj, PropAddr::scalar(plan.proj_vel_p), vel_val)?;
    vm.space.write(proj, PropAddr::scalar(plan.proj_rot_p), rot_val)?;
    vm.space.write(proj, PropAddr::scalar(plan.proj_accel_p), accel_val)?;
    // Step 6: MatchCombatPerch(proj) — no-op under R1 when no visual CombatPerch attachment is resident.
    // Step 7: Clear PerchProjectile = None.
    vm.space.write(pawn, PropAddr::scalar(plan.proj_p), Value::Object(None))?;
    vm.log.push(PERCH_DROP_VISUALS_HEADLESS_LINE.to_string());
    Ok(())
}

/// Computes `(100.0 * forward(Pitch, Yaw), facing_rotator)` from UE3 rotator units (65536 per turn).
fn compute_perch_launch(pitch: i32, yaw: i32, what: &str) -> Result<([f64; 3], [i32; 3]), VmError> {
    let rad_per_unit = std::f64::consts::TAU / 65536.0;
    let units_per_rad = 65536.0 / std::f64::consts::TAU;
    let pr = f64::from(pitch) * rad_per_unit;
    let yr = f64::from(yaw) * rad_per_unit;
    let cos_p = ow_core::num::cos_f64(pr);
    let vx = PERCH_LAUNCH_SPEED * cos_p * ow_core::num::cos_f64(yr);
    let vy = PERCH_LAUNCH_SPEED * cos_p * ow_core::num::sin_f64(yr);
    let vz = PERCH_LAUNCH_SPEED * ow_core::num::sin_f64(pr);
    if !(vx.is_finite() && vy.is_finite() && vz.is_finite()) {
        return Err(super::access::error(format!("{what}: computed launch velocity is not finite")));
    }
    let yaw_out = (ow_core::num::atan2_f64(vy, vx) * units_per_rad).round();
    let horiz = ow_core::num::sqrt_f64(vx * vx + vy * vy);
    let pitch_out = (ow_core::num::atan2_f64(vz, horiz) * units_per_rad).round();
    if !(yaw_out.is_finite() && pitch_out.is_finite()) {
        return Err(super::access::error(format!("{what}: computed launch rotation is not finite")));
    }
    Ok((
        [vx, vy, vz],
        [ow_core::num::trunc_i32_f64(pitch_out), ow_core::num::trunc_i32_f64(yaw_out), 0],
    ))
}

fn validate_vector_layout(space: &ObjectSpace, ty: StructId, what: &str, label: &str) -> Result<[usize; 3], VmError> {
    let mut out = [0usize; 3];
    for (slot, axis) in out.iter_mut().zip(["X", "Y", "Z"]) {
        *slot = struct_scalar_field(space, ty, axis, &format!("{what} ({label})"), "a float", |k| matches!(k, PropKind::Float))?;
    }
    Ok(out)
}

fn read_vector_finite(space: &ObjectSpace, v: &Value, what: &str, label: &str) -> Result<[f32; 3], VmError> {
    let s = v
        .as_struct()
        .ok_or_else(|| super::access::error(format!("{what}: {label} holds {}, not a Vector struct", v.kind_name())))?;
    let idxs = validate_vector_layout(space, s.ty, what, label)?;
    let mut out = [0.0f32; 3];
    for ((slot, idx), axis) in out.iter_mut().zip(idxs).zip(["X", "Y", "Z"]) {
        match s.fields.get(idx) {
            Some(Value::Float(f)) if f.is_finite() => *slot = *f,
            Some(Value::Float(_)) => return Err(super::access::error(format!("{what}: {label}.{axis} is not finite"))),
            _ => return Err(super::access::error(format!("{what}: {label}.{axis} is not a float"))),
        }
    }
    Ok(out)
}

fn make_vector(space: &ObjectSpace, ty: StructId, vals: [f32; 3], what: &str) -> Result<Value, VmError> {
    let idxs = validate_vector_layout(space, ty, what, "Vector")?;
    let mut v = space
        .classes
        .struct_defaults(ty)
        .map_err(|e| VmError::from(ow_object::heap::HeapError::Layout(e)))?;
    let s = v.struct_mut().ok_or_else(|| super::access::error(format!("{what}: Vector default is not a struct")))?;
    for (idx, val) in idxs.into_iter().zip(vals) {
        if !val.is_finite() {
            return Err(super::access::error(format!("{what}: Vector component is not finite")));
        }
        s.fields[idx] = Value::Float(val);
    }
    Ok(v)
}

fn validate_rotator_layout(space: &ObjectSpace, ty: StructId, what: &str, label: &str) -> Result<[usize; 3], VmError> {
    let mut out = [0usize; 3];
    for (slot, axis) in out.iter_mut().zip(["Pitch", "Yaw", "Roll"]) {
        *slot = struct_scalar_field(space, ty, axis, &format!("{what} ({label})"), "an int", |k| matches!(k, PropKind::Int))?;
    }
    Ok(out)
}

fn read_rotator(space: &ObjectSpace, v: &Value, what: &str, label: &str) -> Result<[i32; 3], VmError> {
    let s = v
        .as_struct()
        .ok_or_else(|| super::access::error(format!("{what}: {label} holds {}, not a Rotator struct", v.kind_name())))?;
    let idxs = validate_rotator_layout(space, s.ty, what, label)?;
    let mut out = [0i32; 3];
    for ((slot, idx), axis) in out.iter_mut().zip(idxs).zip(["Pitch", "Yaw", "Roll"]) {
        match s.fields.get(idx) {
            Some(Value::Int(n)) => *slot = *n,
            _ => return Err(super::access::error(format!("{what}: {label}.{axis} is not an int"))),
        }
    }
    Ok(out)
}

fn make_rotator(space: &ObjectSpace, ty: StructId, vals: [i32; 3], what: &str) -> Result<Value, VmError> {
    let idxs = validate_rotator_layout(space, ty, what, "Rotator")?;
    let mut v = space
        .classes
        .struct_defaults(ty)
        .map_err(|e| VmError::from(ow_object::heap::HeapError::Layout(e)))?;
    let s = v.struct_mut().ok_or_else(|| super::access::error(format!("{what}: Rotator default is not a struct")))?;
    for (idx, val) in idxs.into_iter().zip(vals) {
        s.fields[idx] = Value::Int(val);
    }
    Ok(v)
}

#[cfg(test)]
mod tests;
#[cfg(test)]
#[path = "pools/stagger_tests.rs"]
mod stagger_tests;
#[cfg(test)]
#[path = "pools/perch_tests.rs"]
mod perch_tests;
