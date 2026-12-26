//! Owner: lane IMPL-LINK1-TAIL-SETTERS. The collision setters of `SetupSkeletalMeshPhysics` in `ParityMode::Off`:
//! `PrimitiveComponent.SetRBChannel`, `SetBlockRigidBody`, `SetActorCollision`, `SetTraceBlocking` and
//! `SetNotifyRigidBodyCollision`. AI-assisted (Claude Code).
//!
//! **Clean room.** Implemented from docs/verification/NATIVE_LINK1_TAIL_SETTERS.md sections 2.D to 2.H alone (lane
//! ANALYST-LINK1-TAIL, #734 with its review r1, on main); this lane did not read the executable. **Every rule is
//! UNVERIFIED in the running game.** Reference keeps what it has (the stub policy, and `ow-combat` `death.rs`'s
//! `SetRBChannel` no-op, which Off skips).
//!
//! **Physics bodies** (2.D, 2.E, 2.H): on a `SkeletalMeshComponent` its `PhysicsAssetInstance` set; on any other
//! component its `BodyInstance` set. The field is checked by its declaration (an object reference, else
//! `VmError::Script`) and read as a handle, never followed. With bodies, the physics part is [`RB_FILTER`]
//! (`LayerAbsent`, [`RB_LAYER`]) before any write; with none, the game's own gate makes it nothing.
//! - `SetRBChannel(Channel)`: `RBChannel` (a byte) := the channel;
//! - `SetBlockRigidBody(b)`: `BlockRigidBody` := b;
//! - `SetNotifyRigidBodyCollision(b)`: `bNotifyRigidBodyCollision` := b.
//!
//! **`SetTraceBlocking(z, nz)`** (2.G): `BlockZeroExtent` := z, `BlockNonZeroExtent` := nz; nothing else.
//!
//! **`SetActorCollision(collide, block, optional always)`** (2.F), all or nothing by a preflight:
//! `AlwaysCheckCollision` := `always` (false when omitted); when `CollideActors` differs from `collide`,
//! `CollideActors` := it and the deferred reattach (`bNeedsReattach` := true; the owner rule's `REATTACH_OWNER`, or with
//! no owner `REATTACH_SCENE` for a non-zero `Scene`, refused first); a change with `collide` and `always` set and an
//! `Owner` also reaches the spatial-collision owner step ([`OWNER_STEP`], `LayerAbsent(SPATIAL_LAYER)`); then `BlockActors` := `block`.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use ow_core::{NotYet, ParityMode};
use ow_object::ids::ObjRef;
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;

/// Hard upper bound on retained records in [`CollisionFilterUpdateQueue`].
pub const HARD_MAX_COLLISION_RECORDS: usize = 4_096;
const COLLISION_FILTER_QUEUE_KEY: &str = "CollisionFilterUpdateQueue";

/// Which collision-filter update was queued in [`CollisionFilterUpdateQueue`] (`ParityMode::Off` only; **UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CollisionFilterUpdateKind {
    RbChannel(u8),
    BlockRigidBody(bool),
    NotifyRigidBodyCollision(bool),
    ActorCollisionOwnerStep { collide: bool, block: bool, always: bool },
}

/// One bounded commit-time record in [`CollisionFilterUpdateQueue`] (`ParityMode::Off` only; **UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CollisionFilterUpdateRecord {
    pub seq: u64,
    pub component: ObjRef,
    pub owner: Option<ObjRef>,
    pub kind: CollisionFilterUpdateKind,
}

/// Opt-in, bounded `ParityMode::Off` queue accepting rigid-body filter updates and `SetActorCollision` owner steps
/// instead of refusing with [`RB_FILTER`] or [`OWNER_STEP`] (**UNVERIFIED** in the running game).
///
/// Never installed automatically: `ParityMode::Reference` refuses registration, and unconfigured `ParityMode::Off`
/// keeps every refusal unchanged. Preflight checks borrow readiness without writing; records append only at commit.
#[derive(Debug)]
pub struct CollisionFilterUpdateQueue {
    max_records: usize,
    next_seq: u64,
    dropped_records: u64,
    records: VecDeque<CollisionFilterUpdateRecord>,
}

impl CollisionFilterUpdateQueue {
    /// Creates an empty queue with capacity clamped to `0..=HARD_MAX_COLLISION_RECORDS`.
    pub fn new(max_records: usize) -> Self {
        Self {
            max_records: max_records.min(HARD_MAX_COLLISION_RECORDS),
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

    pub fn snapshot(&self) -> Vec<CollisionFilterUpdateRecord> {
        self.records.iter().copied().collect()
    }

    pub fn drain(&mut self) -> Vec<CollisionFilterUpdateRecord> {
        self.records.drain(..).collect()
    }

    pub fn clear(&mut self) {
        self.records.clear();
    }

    pub fn record(
        &mut self,
        component: ObjRef,
        owner: Option<ObjRef>,
        kind: CollisionFilterUpdateKind,
    ) -> bool {
        if self.records.len() >= self.max_records {
            self.dropped_records = self.dropped_records.saturating_add(1);
            return false;
        }
        let seq = self.next_seq;
        self.next_seq = self.next_seq.saturating_add(1);
        self.records.push_back(CollisionFilterUpdateRecord {
            seq,
            component,
            owner,
            kind,
        });
        true
    }
}

/// Enables [`CollisionFilterUpdateQueue`] on `vm` (`ParityMode::Off` only; **UNVERIFIED** in game).
/// Refuses `ParityMode::Reference` and duplicate registration with [`VmError::Registration`].
pub fn enable_collision_filter_update_queue(
    vm: &mut Vm,
    max_records: usize,
) -> Result<Rc<RefCell<CollisionFilterUpdateQueue>>, VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: COLLISION_FILTER_QUEUE_KEY.to_string(),
            reason: "CollisionFilterUpdateQueue is an Off-only opt-in; Reference keeps filter refusals unchanged",
        });
    }
    vm.add_service(CollisionFilterUpdateQueue::new(max_records))
}

fn collision_filter_queue_opt_in(vm: &Vm) -> Result<Option<Rc<RefCell<CollisionFilterUpdateQueue>>>, VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(None);
    }
    match vm.service::<CollisionFilterUpdateQueue>() {
        Some(q) => {
            let _ = q
                .try_borrow_mut()
                .map_err(|_| VmError::ServiceBorrowed(COLLISION_FILTER_QUEUE_KEY))?;
            Ok(Some(q))
        }
        None => Ok(None),
    }
}

use super::component_setters::{REATTACH_FIELDS, Slots, Want, bad, bool_of, declared, object_of, reattach_check, schemas, write};

/// The record of the rules.
pub const RECORD: &str = "docs/verification/NATIVE_LINK1_TAIL_SETTERS.md";
/// The native keys.
pub const SET_RB_CHANNEL: &str = "PrimitiveComponent.SetRBChannel(byte)";
pub const SET_BLOCK_RIGID_BODY: &str = "PrimitiveComponent.SetBlockRigidBody(bool)";
pub const SET_ACTOR_COLLISION: &str = "PrimitiveComponent.SetActorCollision(bool,bool,bool)";
pub const SET_TRACE_BLOCKING: &str = "PrimitiveComponent.SetTraceBlocking(bool,bool)";
pub const SET_NOTIFY_RIGID_BODY_COLLISION: &str = "PrimitiveComponent.SetNotifyRigidBodyCollision(bool)";
/// The physics bodies' part of 2.D, 2.E and 2.H.
pub const RB_FILTER: &str = "the rigid-body collision filter update";
/// The layer [`RB_FILTER`] names.
pub const RB_LAYER: &str = "a physics layer (rigid bodies)";
/// The layer [`OWNER_STEP`] names (`Owner.FindTouchingActors`, NATIVE_COMPONENT_ATTACH_SKELETAL_AND_TREE_GAPS.md §5.2).
pub const SPATIAL_LAYER: &str = "spatial collision";
/// 2.F's owner step (`Owner.FindTouchingActors`).
pub const OWNER_STEP: &str =
    "PrimitiveComponent.SetActorCollision: the owner step when CollideActors and AlwaysCheckCollision are set";
const SKELETAL: &str = "Engine.SkeletalMeshComponent";

fn read(vm: &Vm, o: ObjRef, name: &str) -> Result<Value, VmError> {
    Slots::of(o).required(vm, name, "PrimitiveComponent")
}

fn component(c: &NativeCall<'_>, what: &str) -> Result<ObjRef, VmError> {
    c.this.ok_or_else(|| bad(what, "called without a component"))
}

fn bool_arg(c: &NativeCall<'_>, i: usize, what: &str) -> Result<bool, VmError> {
    if !c.has(i) {
        return Ok(false);
    }
    bool_of(c.arg(i)?, &format!("argument {i}"), what)
}

/// Whether `o` has physics bodies (module documentation), read as a handle.
fn bodies_present(vm: &Vm, o: ObjRef, what: &str) -> Result<bool, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let skeletal = vm.space.classes.by_path(SKELETAL).is_some_and(|s| vm.space.classes.is_child_of(class, s));
    let field = if skeletal { "PhysicsAssetInstance" } else { "BodyInstance" };
    schemas(vm, o, &[(field, Want::Object)], what)?;
    Ok(object_of(&read(vm, o, field)?, what)?.is_some())
}

/// 2.D, 2.E and 2.H: `field` := `v` (declared as `kind`), refused first when the component has physics bodies
/// unless opt-in [`CollisionFilterUpdateQueue`] is enabled under `ParityMode::Off`.
fn body_setter(
    vm: &mut Vm,
    o: ObjRef,
    field: &str,
    kind: Want,
    v: Value,
    update_kind: CollisionFilterUpdateKind,
    what: &str,
) -> Result<(), VmError> {
    schemas(vm, o, &[(field, kind)], what)?;
    let queue = if bodies_present(vm, o, what)? {
        match collision_filter_queue_opt_in(vm)? {
            Some(q) => Some(q),
            None => return Err(NotYet::layer_absent(RB_FILTER, RB_LAYER, RECORD).into()),
        }
    } else {
        None
    };
    write(vm, o, field, v, what)?;
    if let Some(q) = queue {
        q.try_borrow_mut()
            .map_err(|_| VmError::ServiceBorrowed(COLLISION_FILTER_QUEUE_KEY))?
            .record(o, None, update_kind);
    }
    Ok(())
}

/// `PrimitiveComponent.SetRBChannel(byte Channel)` (2.D).
pub fn set_rb_channel(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "PrimitiveComponent.SetRBChannel";
    let o = component(c, WHAT)?;
    let channel = match c.arg(0)? {
        Value::Byte(b) => *b,
        other => return Err(bad(WHAT, format!("Channel holds {}, not a byte", other.kind_name()))),
    };
    if !matches!(declared(c.vm, o, "RBChannel", WHAT)?, PropKind::Byte { .. }) {
        return Err(bad(WHAT, "RBChannel is not declared as a byte"));
    }
    let queue = if bodies_present(c.vm, o, WHAT)? {
        match collision_filter_queue_opt_in(c.vm)? {
            Some(q) => Some(q),
            None => return Err(NotYet::layer_absent(RB_FILTER, RB_LAYER, RECORD).into()),
        }
    } else {
        None
    };
    write(c.vm, o, "RBChannel", Value::Byte(channel), WHAT)?;
    if let Some(q) = queue {
        q.try_borrow_mut()
            .map_err(|_| VmError::ServiceBorrowed(COLLISION_FILTER_QUEUE_KEY))?
            .record(o, None, CollisionFilterUpdateKind::RbChannel(channel));
    }
    Ok(Value::None)
}

/// `PrimitiveComponent.SetBlockRigidBody(bool)` (2.E).
pub fn set_block_rigid_body(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "PrimitiveComponent.SetBlockRigidBody";
    let o = component(c, WHAT)?;
    let b = bool_arg(c, 0, WHAT)?;
    body_setter(
        c.vm,
        o,
        "BlockRigidBody",
        Want::Bool,
        Value::Bool(b),
        CollisionFilterUpdateKind::BlockRigidBody(b),
        WHAT,
    )?;
    Ok(Value::None)
}

/// `PrimitiveComponent.SetNotifyRigidBodyCollision(bool)` (2.H).
pub fn set_notify_rigid_body_collision(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "PrimitiveComponent.SetNotifyRigidBodyCollision";
    let o = component(c, WHAT)?;
    let b = bool_arg(c, 0, WHAT)?;
    body_setter(
        c.vm,
        o,
        "bNotifyRigidBodyCollision",
        Want::Bool,
        Value::Bool(b),
        CollisionFilterUpdateKind::NotifyRigidBodyCollision(b),
        WHAT,
    )?;
    Ok(Value::None)
}

/// `PrimitiveComponent.SetTraceBlocking(bool, bool)` (2.G).
pub fn set_trace_blocking(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "PrimitiveComponent.SetTraceBlocking";
    let o = component(c, WHAT)?;
    let (z, nz) = (bool_arg(c, 0, WHAT)?, bool_arg(c, 1, WHAT)?);
    schemas(c.vm, o, &[("BlockZeroExtent", Want::Bool), ("BlockNonZeroExtent", Want::Bool)], WHAT)?;
    write(c.vm, o, "BlockZeroExtent", Value::Bool(z), WHAT)?;
    write(c.vm, o, "BlockNonZeroExtent", Value::Bool(nz), WHAT).map_err(super::component_setters::after_writes)?;
    Ok(Value::None)
}

/// `PrimitiveComponent.SetActorCollision(bool, bool, optional bool)` (2.F).
pub fn set_actor_collision(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "PrimitiveComponent.SetActorCollision";
    let o = component(c, WHAT)?;
    let (collide, block, always) = (bool_arg(c, 0, WHAT)?, bool_arg(c, 1, WHAT)?, bool_arg(c, 2, WHAT)?);
    // Preflight (all or nothing).
    schemas(
        c.vm,
        o,
        &[("CollideActors", Want::Bool), ("BlockActors", Want::Bool), ("AlwaysCheckCollision", Want::Bool)],
        WHAT,
    )?;
    super::component_setters::check_not_skipped(c.vm, o, "CollideActors", WHAT, RECORD)?;
    let change = bool_of(&read(c.vm, o, "CollideActors")?, "CollideActors", WHAT)? != collide;
    let mut owner_step: Option<(Rc<RefCell<CollisionFilterUpdateQueue>>, ObjRef)> = None;
    if change {
        schemas(c.vm, o, &REATTACH_FIELDS, WHAT)?;
        reattach_check(c.vm, Slots::of(o), WHAT)?;
        super::component_setters::check_not_skipped(c.vm, o, "Owner", WHAT, RECORD)?;
        let owner = object_of(&read(c.vm, o, "Owner")?, WHAT)?;
        if collide && always && let Some(owner_obj) = owner {
            match collision_filter_queue_opt_in(c.vm)? {
                Some(q) => owner_step = Some((q, owner_obj)),
                None => return Err(NotYet::layer_absent(OWNER_STEP, SPATIAL_LAYER, RECORD).into()),
            }
        }
    }
    // Writes.
    write(c.vm, o, "AlwaysCheckCollision", Value::Bool(always), WHAT)?;
    let rest = (|| {
        if change {
            write(c.vm, o, "CollideActors", Value::Bool(collide), WHAT)?;
            write(c.vm, o, "bNeedsReattach", Value::Bool(true), WHAT)?;
            super::component_setters::maybe_record_reattach(c.vm, o, WHAT)?;
        }
        write(c.vm, o, "BlockActors", Value::Bool(block), WHAT)?;
        if let Some((q, owner_obj)) = owner_step {
            q.try_borrow_mut()
                .map_err(|_| VmError::ServiceBorrowed(COLLISION_FILTER_QUEUE_KEY))?
                .record(
                    o,
                    Some(owner_obj),
                    CollisionFilterUpdateKind::ActorCollisionOwnerStep { collide, block, always },
                );
        }
        Ok(())
    })();
    rest.map_err(super::component_setters::after_writes)?;
    Ok(Value::None)
}

/// Binds the five keys (Off only; the caller checks the mode). A key bound first keeps its binding; `death.rs` skips
/// its `SetRBChannel` no-op in Off.
pub(crate) fn register(vm: &mut Vm) -> Result<(), VmError> {
    for (key, f) in [
        (SET_RB_CHANNEL, set_rb_channel as fn(&mut NativeCall<'_>) -> Result<Value, VmError>),
        (SET_BLOCK_RIGID_BODY, set_block_rigid_body),
        (SET_ACTOR_COLLISION, set_actor_collision),
        (SET_TRACE_BLOCKING, set_trace_blocking),
        (SET_NOTIFY_RIGID_BODY_COLLISION, set_notify_rigid_body_collision),
    ] {
        if !vm.has_native(key) {
            vm.register_native(key, Rc::new(f))?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "collision_setters_tests.rs"]
mod tests;
