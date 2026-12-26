//! Owner: lane IMPL-PAWN-INTERACTION-PROXY (decision 2026-11-26-62; updated by IMPL-ATTR-BALANCED-AND-WORLD-MISC-GAPS,
//! decision 2026-12-05-110). `Actor.SetCollisionSize(Radius, Height)` and `Actor.SetHardAttach(optional bNewHardAttach)`
//! in `ParityMode::Off`. AI-assisted (Claude Code / Antigravity).
//!
//! **Clean room.** Implemented from docs/verification/NATIVE_PAWN_INTERACTION_PROXY.md sections 3 and 4 (#802 as
//! landed, r1) and docs/verification/NATIVE_ATTR_BALANCED_AND_WORLD_MISC_GAPS.md section 4 alone; this lane did not
//! read the executable. **Every rule is UNVERIFIED in the running game.** Reference binds nothing. Section 5 (`SetBase`
//! on the proxy) is in [`super::set_base`].
//!
//! **`SetCollisionSize`** (one body for every class). The preflight, write-free and load-free: `CollisionComponent`
//! declared as a scalar (`array_dim == 1`) object; on a `CylinderComponent` its `CollisionHeight` and `CollisionRadius`
//! (floats) and the deferred reattach's declarations and refusals (`component_setters`); `bNetDirty` a scalar bool;
//! the `CollisionChanged` event resolved in loaded code only (code not loaded is [`EVENT_NOT_LOADED`],
//! `LayerAbsent("ow-vm")`, host script-code loading boundary; when found, entry-checked via `Vm::check_call`); then
//! **the touch update** (`Actor.FindTouchingActors`): a world with no collision service is [`TOUCH_UPDATE`]
//! (`LayerAbsent`), unless the Off-only harness setting [`NothingTouched`] is on (the hub's ruling on review of #802:
//! no touch begins or ends, one harness-input line, [`NOTHING_TOUCHED_LINE`]); under the same setting a service with no
//! level geometry ([`crate::placement::NoLevel`], which the combat world installs since #807) takes the stand-in too,
//! with its own line [`NOTHING_TOUCHED_NO_LEVEL_LINE`] (lane IMPL-PLAYER-PAWN-FLAG, UNVERIFIED); any other collision
//! service is [`TOUCH_RULE`] (`NotPorted`: actor-overlap collision hash not ported). The commit, in order:
//! `CollisionHeight` := Height, `CollisionRadius` := Radius, the deferred reattach (`bNeedsReattach`), the stand-in log,
//! the event, then `bNetDirty` := true. A refusal after the first write is prefixed.
//!
//! **`SetHardAttach`** (NATIVE_ATTR_BALANCED_AND_WORLD_MISC_GAPS.md section 4.3, UNVERIFIED in game): complete
//! 322-actor vtable audit found only 2 implementations — `Actor.SetHardAttach` (all non-`Pawn` actors) and
//! `Pawn.SetHardAttach` (all `Pawn` subclasses, also preserving `Floor` across the re-base). `bHardAttach` declared as
//! a scalar bool; an omitted argument is the current value. The same value: nothing. A change with no `Base`: the flag.
//! A change with a `Base`: saves `OldBase`, `OldSkel`, `OldBone` (and `Floor` on `Pawn` when declared); runs the first
//! `SetBase(None)`'s preflight (no prefix); then calls `SetBase(None, bNotifyActor = false)`, writes `bHardAttach`, and
//! unconditionally calls `SetBase(OldBase, bNotifyActor = false, OldSkel, OldBone)` (neither `SetHardAttach` nor
//! `SetBase` checks `this.bDeleteMe`, and `bNotifyActor = false` suppresses `BaseChange` on both internal `SetBase`
//! calls while `Detach`/`Attach` still fire). A refusal after the first write is prefixed.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use ow_core::{NotYet, ParityMode};
use ow_object::heap::Origin;
use ow_object::ids::ObjRef;
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;

use super::component_setters::{self as setters, Slots, Want};

/// The original record of the rules.
pub const RECORD: &str = "docs/verification/NATIVE_PAWN_INTERACTION_PROXY.md";
/// The follow-up analysis record closing the `NotRead`s and `bNotifyActor = false` correction (decision 2026-12-05-110).
pub const RECORD_GAPS: &str = "docs/verification/NATIVE_ATTR_BALANCED_AND_WORLD_MISC_GAPS.md";
pub const RESIDENCY_LAYER: &str = "ow-defs";
pub const CODE_LAYER: &str = "ow-vm";
pub const SET_COLLISION_SIZE: &str = "Actor.SetCollisionSize(float,float)";
pub const SET_HARD_ATTACH: &str = "Actor.SetHardAttach(bool)";
const PACKAGE: &str = "Engine";
pub const TOUCH_UPDATE: &str = "Actor.SetCollisionSize: the touch update";
pub const TOUCH_LAYER: &str = "collision (the world has no collision service)";
pub const TOUCH_RULE: &str = "Actor.SetCollisionSize: the touch update (actor-overlap collision hash not ported)";
pub const EVENT_NOT_LOADED: &str = "Actor.SetCollisionSize: the code of CollisionChanged is not loaded";
/// The harness line of the touch update's stand-in, once per call.
pub const NOTHING_TOUCHED_LINE: &str = "harness input: Actor.SetCollisionSize's touch update found nothing (a world \
     with no collision service; UNVERIFIED stand-in, the hub's ruling on review of #802)";
/// The harness line of the same stand-in in a world whose collision service holds no geometry (lane
/// IMPL-PLAYER-PAWN-FLAG), once per call.
pub const NOTHING_TOUCHED_NO_LEVEL_LINE: &str = "harness input: Actor.SetCollisionSize's touch update found nothing (a \
     collision service with no level geometry; UNVERIFIED stand-in, the hub's ruling on review of #802, extended for \
     lane IMPL-PLAYER-PAWN-FLAG)";
/// The set-up line of [`enable_nothing_touched`].
pub const NOTHING_TOUCHED_INPUT: &str = "harness input: the world turns on SetCollisionSize's nothing-touched stand-in \
     (the hub's ruling on review of #802; UNVERIFIED)";
const SIZE: &str = "Actor.SetCollisionSize";
const HARD: &str = "Actor.SetHardAttach";

/// Hard upper bound on retained records in [`CollisionSizeTouchStub`].
pub const HARD_MAX_TOUCH_STUB_RECORDS: usize = 4_096;
const TOUCH_STUB_KEY: &str = "CollisionSizeTouchStub";

/// One bounded commit-time record emitted by [`CollisionSizeTouchStub`] (`ParityMode::Off` only; **UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CollisionSizeTouchRecord {
    pub seq: u64,
    pub actor: ObjRef,
    pub radius: f32,
    pub height: f32,
}

/// Opt-in, bounded `ParityMode::Off` touch-update stub for `Actor.SetCollisionSize` when a geometry-bearing
/// collision model is installed (**UNVERIFIED** in the running game).
///
/// Never installed automatically: `ParityMode::Reference` refuses registration, and both unconfigured `ParityMode::Off`
/// and [`NothingTouched`] keep their exact prior behavior. Preflight checks borrow readiness without writing or
/// logging; records append only at commit time.
#[derive(Debug)]
pub struct CollisionSizeTouchStub {
    max_records: usize,
    next_seq: u64,
    dropped_records: u64,
    records: VecDeque<CollisionSizeTouchRecord>,
}

impl CollisionSizeTouchStub {
    /// Creates an empty stub with capacity clamped to `0..=HARD_MAX_TOUCH_STUB_RECORDS`.
    pub fn new(max_records: usize) -> Self {
        Self {
            max_records: max_records.min(HARD_MAX_TOUCH_STUB_RECORDS),
            next_seq: 0,
            dropped_records: 0,
            records: VecDeque::new(),
        }
    }

    pub fn max_records(&self) -> usize {
        self.max_records
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    pub fn dropped_records(&self) -> u64 {
        self.dropped_records
    }

    pub fn snapshot(&self) -> Vec<CollisionSizeTouchRecord> {
        self.records.iter().copied().collect()
    }

    pub fn drain(&mut self) -> Vec<CollisionSizeTouchRecord> {
        self.records.drain(..).collect()
    }

    pub fn clear(&mut self) {
        self.records.clear();
    }

    pub fn record(&mut self, actor: ObjRef, radius: f32, height: f32) -> bool {
        if self.records.len() >= self.max_records {
            self.dropped_records = self.dropped_records.saturating_add(1);
            return false;
        }
        let seq = self.next_seq;
        self.next_seq = self.next_seq.saturating_add(1);
        self.records.push_back(CollisionSizeTouchRecord {
            seq,
            actor,
            radius,
            height,
        });
        true
    }
}

/// Enables [`CollisionSizeTouchStub`] on `vm` (`ParityMode::Off` only; **UNVERIFIED** in game).
/// Refuses `ParityMode::Reference` and duplicate registration with [`VmError::Registration`].
pub fn enable_collision_size_touch_stub(
    vm: &mut Vm,
    max_records: usize,
) -> Result<Rc<RefCell<CollisionSizeTouchStub>>, VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: TOUCH_STUB_KEY.to_string(),
            reason: "CollisionSizeTouchStub is an Off-only opt-in; Reference binds nothing",
        });
    }
    vm.add_service(CollisionSizeTouchStub::new(max_records))
}

fn touch_stub_enabled(vm: &Vm) -> Result<bool, VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(false);
    }
    match vm.service::<CollisionSizeTouchStub>() {
        Some(svc) => {
            let _ = svc
                .try_borrow()
                .map_err(|_| VmError::ServiceBorrowed(TOUCH_STUB_KEY))?;
            Ok(true)
        }
        None => Ok(false),
    }
}

/// The Off-only harness setting of the touch update's stand-in (a VM service; its presence turns it on).
#[derive(Debug, Clone, Copy, Default)]
pub struct NothingTouched;

/// Turns [`NothingTouched`] on, logging [`NOTHING_TOUCHED_INPUT`] (Off only, else a registration refusal; twice is a
/// registration refusal too).
pub fn enable_nothing_touched(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: "NothingTouched".to_string(),
            reason: "the touch update's stand-in is an Off harness setting; Reference binds nothing",
        });
    }
    vm.add_service(NothingTouched)?;
    vm.log.push(NOTHING_TOUCHED_INPUT.to_string());
    Ok(())
}

fn bad(what: &str, message: impl Into<String>) -> VmError {
    VmError::Script { function: what.to_string(), message: message.into() }
}

fn read_schema(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(ow_object::ids::PropId, PropKind), VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| bad(what, format!("{} declares no {name}", ow_attr::eval::class_path(&vm.space, o))))?;
    let decl = vm.space.classes.decl(p).ok_or_else(|| bad(what, format!("{name} undeclared")))?;
    if decl.array_dim != 1 {
        return Err(bad(what, format!("{name} is declared as a static array (array_dim != 1)")));
    }
    Ok((p, decl.kind.clone()))
}

fn read(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(Value, PropKind), VmError> {
    let (p, kind) = read_schema(vm, o, name, what)?;
    if vm.parity == ParityMode::Off && vm.defs.is_skipped_or_inherited(&vm.space, o, p) {
        return Err(NotYet::not_read(
            format!("{what}: {}.{name} was skipped when decoded", ow_attr::eval::class_path(&vm.space, o)),
            RECORD_GAPS,
        )
        .into());
    }
    Ok((vm.space.read(o, ow_object::ids::PropAddr::scalar(p))?.clone(), kind))
}

fn object(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<ObjRef>, VmError> {
    match read(vm, o, name, what)? {
        (Value::Object(x), PropKind::Object { .. }) => Ok(x),
        _ => Err(bad(what, format!("{name} is not declared as an object"))),
    }
}

fn boolean(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<bool, VmError> {
    match read(vm, o, name, what)? {
        (Value::Bool(b), PropKind::Bool) => Ok(b),
        _ => Err(bad(what, format!("{name} is not declared as a bool"))),
    }
}

fn resident(vm: &Vm, o: ObjRef) -> Result<(), VmError> {
    let x = vm.space.heap.get(o)?;
    let short = !matches!(x.origin, Origin::Runtime)
        && vm.space.classes.get_layout(x.class).is_some_and(|l| x.slots.len() < l.slot_count() as usize);
    if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || short {
        return Err(NotYet::layer_absent(
            format!("{}: an object the store has not loaded (a load is a write)", ow_attr::eval::class_path(&vm.space, o)),
            RESIDENCY_LAYER,
            RECORD_GAPS,
        )
        .into());
    }
    Ok(())
}

fn is_a(vm: &Vm, o: ObjRef, wanted: &str) -> Result<bool, VmError> {
    let mut cursor = Some(vm.space.heap.get(o)?.class);
    let mut steps = 0;
    while let Some(c) = cursor.filter(|_| steps < 256) {
        steps += 1;
        let Some(l) = vm.space.classes.get_layout(c) else { return Ok(false) };
        if l.path().as_str().eq_ignore_ascii_case(wanted) {
            return Ok(true);
        }
        cursor = l.super_class();
    }
    Ok(false)
}

fn marks(vm: &Vm) -> (u64, u64, u64, u64) {
    (
        vm.space.heap.committed_writes(),
        vm.rng.draws(),
        vm.defs.load_transitions(),
        vm.class_code_loads(),
    )
}

fn float_arg(c: &NativeCall<'_>, i: usize, what: &str) -> Result<f32, VmError> {
    match c.arg(i)? {
        Value::Float(f) => Ok(*f),
        other => Err(bad(what, format!("argument {i} holds {}, not a float", other.kind_name()))),
    }
}

// --- SetCollisionSize -----------------------------------------------------------------------------------------------

/// What `SetCollisionSize` will do, decided write-free and load-free (module documentation).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SizePlan {
    /// The cylinder to size, when `CollisionComponent` is one.
    pub cylinder: Option<ObjRef>,
    /// Whether `CollisionChanged` resolves to a function (else no event).
    pub event: bool,
    /// The touch update's stand-in line to log, when the stand-in applies.
    pub stand_in: Option<&'static str>,
}

/// [`SizePlan`] for `actor` (module documentation). Reads only.
pub fn plan_collision_size(vm: &Vm, actor: ObjRef) -> Result<SizePlan, VmError> {
    resident(vm, actor)?;
    let component = object(vm, actor, "CollisionComponent", SIZE)?;
    if !matches!(read_schema(vm, actor, "bNetDirty", SIZE)?.1, PropKind::Bool) {
        return Err(bad(SIZE, "bNetDirty is not declared as a bool"));
    }
    let mut cylinder = None;
    if let Some(c) = component {
        resident(vm, c)?;
        if is_a(vm, c, "Engine.CylinderComponent")? {
            setters::schemas(vm, c, &[("CollisionHeight", Want::Float), ("CollisionRadius", Want::Float)], SIZE)?;
            setters::schemas(vm, c, &setters::REATTACH_FIELDS, SIZE)?;
            setters::reattach_check(vm, Slots::of(c), SIZE)?;
            cylinder = Some(c);
        }
    }
    let event = match ow_vm::states::find_loaded_event(vm, actor, "CollisionChanged")? {
        Some(Some(f)) => {
            vm.check_call(f, Vec::new())?;
            true
        }
        Some(None) => false,
        None => return Err(NotYet::layer_absent(EVENT_NOT_LOADED, CODE_LAYER, RECORD_GAPS).into()),
    };
    // The stand-in is Off only also here, so a `NothingTouched` marker added directly cannot apply it in Reference
    // through the public helper (review of #813, LOW 4).
    let setting = vm.parity == ParityMode::Off && vm.service::<NothingTouched>().is_some();
    let stand_in = match crate::placement::collision_model(vm)? {
        // A service with no geometry (link 9's NoLevel, which the combat world installs since #807) under the setting:
        // the same stand-in (lane IMPL-PLAYER-PAWN-FLAG; UNVERIFIED, NATIVE_SPAWN_SETBASEVALUE.md open question 4).
        Some(m) if m.holds_no_geometry() && setting => Some(NOTHING_TOUCHED_NO_LEVEL_LINE),
        Some(_) if touch_stub_enabled(vm)? => None,
        Some(_) => return Err(NotYet::not_ported(TOUCH_RULE, RECORD_GAPS).into()),
        None if setting => Some(NOTHING_TOUCHED_LINE),
        None => return Err(NotYet::layer_absent(TOUCH_UPDATE, TOUCH_LAYER, RECORD).into()),
    };
    Ok(SizePlan { cylinder, event, stand_in })
}

/// `SetCollisionSize(radius, height)` on `actor` (module documentation).
pub fn set_collision_size(vm: &mut Vm, actor: ObjRef, radius: f32, height: f32) -> Result<(), VmError> {
    let plan = plan_collision_size(vm, actor)?;
    let record_touch_stub = plan.stand_in.is_none()
        && vm.parity == ParityMode::Off
        && vm.service::<CollisionSizeTouchStub>().is_some()
        && crate::placement::collision_model(vm)?.is_some();
    let entry = marks(vm);
    let run = (|| -> Result<(), VmError> {
        if let Some(c) = plan.cylinder {
            setters::write(vm, c, "CollisionHeight", Value::Float(height), SIZE)?;
            setters::write(vm, c, "CollisionRadius", Value::Float(radius), SIZE)?;
            setters::write(vm, c, "bNeedsReattach", Value::Bool(true), SIZE)?;
            setters::maybe_record_reattach(vm, c, SIZE)?;
        }
        if let Some(line) = plan.stand_in {
            vm.log.push(line.to_string());
        } else if record_touch_stub
            && let Some(svc) = vm.service::<CollisionSizeTouchStub>()
        {
            svc.try_borrow_mut()
                .map_err(|_| VmError::ServiceBorrowed(TOUCH_STUB_KEY))?
                .record(actor, radius, height);
        }
        if plan.event {
            crate::actors::send_event(vm, actor, "CollisionChanged", vec![])?;
        }
        setters::write(vm, actor, "bNetDirty", Value::Bool(true), SIZE)
    })();
    match run {
        Err(e) if marks(vm) != entry => Err(crate::pools::after_partial_writes(e)),
        other => other,
    }
}

fn collision_size_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let actor = c.this.ok_or_else(|| bad(SIZE, "called without an actor"))?;
    let (radius, height) = (float_arg(c, 0, SIZE)?, float_arg(c, 1, SIZE)?);
    set_collision_size(c.vm, actor, radius, height)?;
    Ok(Value::None)
}

// --- SetHardAttach --------------------------------------------------------------------------------------------------

/// `SetHardAttach(value)` on `actor` (module documentation); `None` is an omitted argument.
pub fn set_hard_attach(vm: &mut Vm, actor: ObjRef, value: Option<bool>) -> Result<(), VmError> {
    if !is_a(vm, actor, "Engine.Actor")? {
        return Err(bad(HARD, format!("{} is not an Engine.Actor", ow_attr::eval::class_path(&vm.space, actor))));
    }
    resident(vm, actor)?;
    let current = boolean(vm, actor, "bHardAttach", HARD)?;
    let new = value.unwrap_or(current);
    if new == current {
        return Ok(());
    }
    let Some(base) = object(vm, actor, "Base", HARD)? else {
        return setters::write(vm, actor, "bHardAttach", Value::Bool(new), HARD);
    };
    // The kept attachment, Pawn.Floor (if Pawn), the first SetBase(None)'s preflight and the flag's declaration
    // decide the refusals up front.
    let skel = object(vm, actor, "BaseSkelComponent", HARD)?;
    let bone = match read(vm, actor, "BaseBoneName", HARD)? {
        (v @ Value::Name(_), PropKind::Name) => v,
        _ => return Err(bad(HARD, "BaseBoneName is not declared as a name")),
    };
    // Pawn.SetHardAttach saves Floor before SetBase(None) and passes it to the second SetBase (NATIVE_ATTR_BALANCED_AND_WORLD_MISC_GAPS.md §4.3).
    let saved_floor = if is_a(vm, actor, "Engine.Pawn")? {
        let class = vm.space.heap.get(actor)?.class;
        if vm.space.prop(class, "Floor").is_some() {
            match read(vm, actor, "Floor", HARD)? {
                (v @ Value::Struct(_), PropKind::Struct(_)) => Some(v),
                _ => return Err(bad(HARD, "Floor is not declared as a struct")),
            }
        } else {
            None
        }
    } else {
        None
    };
    let none = Value::Name(ow_object::ids::NameId::NONE);
    super::set_base::preflight(vm, actor, None, None, &none)?;
    let entry = marks(vm);
    let run = (|| -> Result<(), VmError> {
        // Both internal SetBase calls pass bNotifyActor = false, so BaseChange never fires during SetHardAttach
        // (and neither SetHardAttach nor SetBase checks this.bDeleteMe).
        super::set_base::run_with_notify(vm, actor, None, None, &none, false)?;
        setters::write(vm, actor, "bHardAttach", Value::Bool(new), HARD)?;
        super::set_base::run_with_notify(vm, actor, Some(base), skel, &bone, false)?;
        if let Some(floor) = saved_floor {
            setters::write(vm, actor, "Floor", floor, HARD)?;
        }
        Ok(())
    })();
    match run {
        Err(e) if marks(vm) != entry => Err(crate::pools::after_partial_writes(e)),
        other => other,
    }
}

fn hard_attach_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let actor = c.this.ok_or_else(|| bad(HARD, "called without an actor"))?;
    let value = if c.arg_count() > 0 && c.has(0) {
        match c.arg(0)? {
            Value::Bool(b) => Some(*b),
            other => return Err(bad(HARD, format!("bNewHardAttach holds {}, not a bool", other.kind_name()))),
        }
    } else {
        None
    };
    set_hard_attach(c.vm, actor, value)?;
    Ok(Value::None)
}

/// Binds the two keys in Off (the caller binds in Off only; keep-existing).
pub(crate) fn register(vm: &mut Vm) -> Result<(), VmError> {
    if !vm.is_bound_in(PACKAGE, SET_COLLISION_SIZE) {
        vm.register_native_in(PACKAGE, SET_COLLISION_SIZE, std::rc::Rc::new(collision_size_native))?;
    }
    if !vm.is_bound_in(PACKAGE, SET_HARD_ATTACH) {
        vm.register_native_in(PACKAGE, SET_HARD_ATTACH, std::rc::Rc::new(hard_attach_native))?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "proxy_natives_tests.rs"]
mod tests;
