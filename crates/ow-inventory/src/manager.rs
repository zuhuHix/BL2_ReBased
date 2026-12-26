//! Owner: lane W5-EQUIP. The inventory manager natives, the inventory engine queries and this crate's native pack.
//! AI-assisted (Claude Code).
//!
//! Rules from NATIVE_INVENTORY_EQUIP.md (read from the executable by lane G12; field names checked against the
//! installed classes through the Rust reflection, 2026-11-16) and NATIVE_ATTRIBUTES.md section 5. None was checked in
//! the running game: **UNVERIFIED** throughout.
//!
//! **Natives of `WillowInventoryManager`** ([`register_natives`]):
//! - `CountUnreadiedInventory()` answers the stored `BackpackInventoryCount` (not the backpack's length), and
//!   `GetUnreadiedInventoryMaxSize()` the stored `InventorySlotMax_Misc`.
//! - `SetInventoryMaxSize(NewSize, optional bOverrideDefaultMin)` stores [`MIN_INVENTORY_SIZE`] (12) for a size below
//!   it unless `bOverrideDefaultMin`, else the size as given.
//! - `CountReadiedWeapons()` walks `InventoryChain` through each entry's `Inventory` and counts the `WillowWeapon`
//!   entries whose `bReadied` is set; a chain that comes back to an entry it already passed answers -1 (the record:
//!   "a chain that loops back to itself yields -1"; which revisit the native tests is not recorded, and any revisit is
//!   taken here).
//! - `GetWeaponReadyMax(optional bWantBaseValue)` answers the stored `WeaponReadyMax` value, the flag ignored.
//! - `ItemActors(BaseClass, out Inv, optional bOnlyReadied)`, an iterator, in `ParityMode::Off` only (started by lane
//!   IMPL-INVENTORY-CONTEXT, decision 2026-11-19-67; `BaseClass == None` closed by lane IMPL-INVENTORY-EQUIP-AND-ANIM-TREE
//!   from `NATIVE_INVENTORY_EQUIP_AND_ANIM_TREE.md` section 2): the manager's `ItemChain` from its head through each
//!   entry's `Inventory` link, in chain order. A None `BaseClass` resolves load-free to `Engine.Inventory` (if not laid
//!   out, [`ITEM_ACTORS_NO_FALLBACK`] `NotRead`). Neither `ItemActors` nor `InventoryActors` checks `bDeleteMe`. An
//!   entry is given when its class is `BaseClass` or below it and, with `bOnlyReadied` set, its `bReadied` is set. The
//!   walk counts skipped entries and stops after more than [`ITEM_ACTORS_SKIP_CAP`] (100) skips; revisit detection and
//!   [`MAX_CHAIN`] remain port safety bounds (native has no revisit check and would loop indefinitely on a matching
//!   cycle). Reference leaves it unbound (rule R3: the C++ has no reading).
//! - `Engine.InventoryManager.InventoryActors(BaseClass, out Inv, optional bOnlyReadied)`, an iterator over the
//!   weapon chain (`InventoryChain`), in `ParityMode::Off` only: [`inventory_actors`] (lane IMPL-INVENTORY-ACTORS,
//!   NATIVE_INVENTORY_ACTORS.md). A None `BaseClass` is `Engine.Inventory`, the walk examines at most 100 entries, and
//!   a looping chain is not refused.
//! - Not registered, so a gameplay run stops at them (`UnboundNative`): `FindLeastValuableWeapon` / `Item` (the
//!   per-class eligibility virtual is not read), the holster natives (presentation).
//!
//! **Engine queries** ([`register_queries`], the kinds W5-WORLD keys by [`QueryKind`]):
//! - `EquippedInventory { location }`: the source's pawn (a controller's `Pawn`, or the pawn itself) must hold a
//!   `WillowInventoryManager` in `InvManager` (`GetPawnInventoryManager`'s rule, NATIVE_CONTROLLER_HELPERS.md); the
//!   answer is the pawn's `EquippedItems[location]`, the slot `WillowPawn.EquipItem` fills (locations 0 to 3; 4 is
//!   "none" and answers None). The record says "the item the source's inventory manager holds at the location";
//!   that the manager's lookup lands on this array is this reading, UNVERIFIED. A source that is neither a controller
//!   nor a pawn is `NotYet { NotRead }`.
//! - `Inventory { definition, equipped_only }`: the record names "a lookup through the source's interface" (low
//!   confidence) and nothing more, so the handler is `NotYet { NotRead }`. (W3-ATTRCTX's resolver answers `NotYet`
//!   before it asks, for the same reason.)
//!
//! **The pack** ([`Pack`]) registers the natives, the queries (on a VM with W5-WORLD's query service), the two script
//! overrides of `crate::equip`, the Off attribute and slot natives of `crate::equip::natives`, and the spawn natives
//! of `crate::spawn`.

use std::rc::Rc;

use ow_attr::api::{AttrError, EngineQuery, WorldParts};
use ow_core::{DetSet, NotYet, ParityMode};
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::value::Value;
use ow_vm::api::{IteratorFn, IteratorResult, NativeCall, NativeFn, NativePack, Vm};
use ow_vm::error::VmError;
use ow_world::query::{QueryFn, QueryKind, WorldQuery};

use crate::equip::{bad, object_of};

/// The records this module reads.
pub const RECORD: &str = "NATIVE_INVENTORY_EQUIP.md (inventory manager natives); NATIVE_ATTRIBUTES.md section 5";

/// The smallest backpack `SetInventoryMaxSize` stores unless told otherwise.
pub const MIN_INVENTORY_SIZE: i32 = 12;
/// The gear slots of `WillowPawn.EquippedItems` (shield 0, grenade mod 1, class mod 2, relic 3).
pub const EQUIPMENT_SLOTS: u8 = 4;
/// A chain walk refuses past this many entries (a Rust-only bound; a readied set holds at most four weapons and the
/// chain holds what the pawn carries).
pub const MAX_CHAIN: usize = 1 << 16;

const MANAGER: &str = "WillowGame.WillowInventoryManager";

/// `vm`'s object `this` must be a `WillowInventoryManager`.
fn manager_of(vm: &mut Vm, this: Option<ObjRef>, what: &str) -> Result<ObjRef, VmError> {
    let m = this.ok_or_else(|| bad(what, "called without an inventory manager"))?;
    let class = vm.space.heap.get(m)?.class;
    let willow = vm.find_class(MANAGER)?;
    if !vm.space.classes.is_child_of(class, willow) {
        return Err(bad(what, format!("{} is not a {MANAGER}", ow_attr::eval::class_path(&vm.space, m))));
    }
    Ok(m)
}

fn int_prop(space: &ObjectSpace, o: ObjRef, name: &str, what: &str) -> Result<i32, VmError> {
    let class = space.heap.get(o)?.class;
    let p = space
        .prop(class, name)
        .ok_or_else(|| bad(what, format!("{} declares no {name}", ow_attr::eval::class_path(space, o))))?;
    match space.read(o, PropAddr::scalar(p))? {
        Value::Int(i) => Ok(*i),
        other => Err(bad(what, format!("{name} holds {}, not an int", other.kind_name()))),
    }
}

/// `CountUnreadiedInventory`: the stored `BackpackInventoryCount`.
pub fn count_unreadied_inventory(space: &ObjectSpace, manager: ObjRef) -> Result<i32, VmError> {
    int_prop(space, manager, "BackpackInventoryCount", "CountUnreadiedInventory")
}

/// `GetUnreadiedInventoryMaxSize`: the stored `InventorySlotMax_Misc`.
pub fn unreadied_inventory_max_size(space: &ObjectSpace, manager: ObjRef) -> Result<i32, VmError> {
    int_prop(space, manager, "InventorySlotMax_Misc", "GetUnreadiedInventoryMaxSize")
}

/// The size `SetInventoryMaxSize` stores for `new_size`.
pub fn stored_inventory_size(new_size: i32, override_default_min: bool) -> i32 {
    if !override_default_min && new_size < MIN_INVENTORY_SIZE {
        MIN_INVENTORY_SIZE
    } else {
        new_size
    }
}

/// `SetInventoryMaxSize`: writes [`stored_inventory_size`] into `InventorySlotMax_Misc`.
pub fn set_inventory_max_size(
    space: &mut ObjectSpace,
    manager: ObjRef,
    new_size: i32,
    override_default_min: bool,
) -> Result<(), VmError> {
    const WHAT: &str = "SetInventoryMaxSize";
    int_prop(space, manager, "InventorySlotMax_Misc", WHAT)?;
    let class = space.heap.get(manager)?.class;
    let p = space
        .prop(class, "InventorySlotMax_Misc")
        .ok_or_else(|| bad(WHAT, "no InventorySlotMax_Misc"))?;
    space.write(
        manager,
        PropAddr::scalar(p),
        Value::Int(stored_inventory_size(new_size, override_default_min)),
    )?;
    Ok(())
}

fn object_field(space: &ObjectSpace, o: ObjRef, name: &str, what: &str) -> Result<Option<ObjRef>, VmError> {
    let class = space.heap.get(o)?.class;
    match space.prop(class, name) {
        Some(p) => object_of(space.read(o, PropAddr::scalar(p))?, what),
        None => Ok(None),
    }
}

/// `CountReadiedWeapons` (module documentation); `weapon` is the `WillowWeapon` class.
pub fn count_readied_weapons(
    space: &ObjectSpace,
    manager: ObjRef,
    weapon: ow_object::ids::ClassId,
) -> Result<i32, VmError> {
    const WHAT: &str = "CountReadiedWeapons";
    let mut seen: DetSet<ObjRef> = DetSet::new();
    let mut cursor = object_field(space, manager, "InventoryChain", WHAT)?;
    let mut count: i32 = 0;
    while let Some(inv) = cursor {
        if !seen.insert(inv) {
            return Ok(-1);
        }
        if seen.len() > MAX_CHAIN {
            return Err(bad(WHAT, format!("an inventory chain longer than {MAX_CHAIN} entries")));
        }
        let class = space.heap.get(inv)?.class;
        if space.classes.is_child_of(class, weapon) {
            let readied = match space.prop(class, "bReadied") {
                Some(p) => matches!(space.read(inv, PropAddr::scalar(p))?, Value::Bool(true)),
                None => false,
            };
            if readied {
                count = count
                    .checked_add(1)
                    .ok_or_else(|| bad(WHAT, "a readied count past i32"))?;
            }
        }
        cursor = object_field(space, inv, "Inventory", WHAT)?;
    }
    Ok(count)
}

/// `GetWeaponReadyMax`: the stored value of the `WeaponReadyMax` attribute (an int attribute's value property).
pub fn weapon_ready_max(space: &ObjectSpace, manager: ObjRef) -> Result<i32, VmError> {
    int_prop(space, manager, "WeaponReadyMax", "GetWeaponReadyMax")
}

// ---- Pure First-Hour backpack capacity, equip/swap & ammo helpers (ParityMode::Off, UNVERIFIED in game) ----

/// Outcome of equipping or swapping an item into a weapon or gear slot (`UNVERIFIED` in game).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SwapOutcome<T> {
    /// The incoming item was placed in the slot, returning any previously equipped item.
    Equipped { replaced: Option<T> },
    /// The slot index is outside the array bounds or disabled by `max_ready`.
    RejectedSlot,
    /// Moving the displaced item into the backpack would exceed capacity.
    RejectedFull,
}

/// Number of free unreadied backpack slots, saturating at `0` for full or negative sizes (`UNVERIFIED` in game).
pub fn free_backpack_slots(count: i32, max_size: i32) -> i32 {
    max_size.max(0).saturating_sub(count.max(0)).max(0)
}

/// Whether another unreadied item fits in the backpack (`UNVERIFIED` in game).
pub fn can_add_unreadied(count: i32, max_size: i32) -> bool {
    free_backpack_slots(count, max_size) > 0
}

/// Plans how many items from `count_to_add` fit in the backpack, returning `(accepted, rejected)` with saturating
/// arithmetic (`UNVERIFIED` in game).
pub fn plan_backpack_pickup(backpack_count: i32, backpack_max: i32, count_to_add: i32) -> (i32, i32) {
    if count_to_add <= 0 {
        return (0, 0);
    }
    let free = free_backpack_slots(backpack_count, backpack_max);
    let accepted = count_to_add.min(free);
    let rejected = count_to_add.saturating_sub(accepted);
    (accepted, rejected)
}

/// Consumes `requested` rounds from `current` ammo, returning `(new_current, consumed)` with saturating arithmetic
/// (`UNVERIFIED` in game). When `allow_partial` is `false`, an insufficient reserve consumes nothing.
pub fn consume_ammo(current: i32, requested: i32, allow_partial: bool) -> (i32, i32) {
    let have = current.max(0);
    if requested <= 0 {
        return (have, 0);
    }
    if have >= requested {
        (have.saturating_sub(requested), requested)
    } else if allow_partial {
        (0, have)
    } else {
        (have, 0)
    }
}

/// Equips or swaps `item` into weapon slot `slot` when `slot < slots.len()` and `(slot as i32) < max_ready`
/// (`UNVERIFIED` in game). Swapping in place succeeds even when the backpack is full because the net unreadied count
/// does not increase.
pub fn equip_or_swap_weapon_slot<T, const N: usize>(
    slots: &mut [Option<T>; N],
    slot: usize,
    max_ready: i32,
    item: T,
) -> SwapOutcome<T> {
    if max_ready <= 0 || slot >= N || (slot as i32) >= max_ready {
        return SwapOutcome::RejectedSlot;
    }
    let replaced = slots[slot].replace(item);
    SwapOutcome::Equipped { replaced }
}

/// Unequips the weapon at `slot` into the backpack if capacity permits (`UNVERIFIED` in game).
/// Returns `SwapOutcome::Equipped { replaced: Some(item) }` and increments `backpack_count` (saturating) on success,
/// `SwapOutcome::Equipped { replaced: None }` when the slot was already empty, `SwapOutcome::RejectedSlot` for an
/// out-of-range slot, or `SwapOutcome::RejectedFull` when the backpack has no free slot.
pub fn unequip_weapon_slot<T, const N: usize>(
    slots: &mut [Option<T>; N],
    slot: usize,
    backpack_count: &mut i32,
    backpack_max: i32,
) -> SwapOutcome<T> {
    if slot >= N {
        return SwapOutcome::RejectedSlot;
    }
    if slots[slot].is_none() {
        return SwapOutcome::Equipped { replaced: None };
    }
    if !can_add_unreadied(*backpack_count, backpack_max) {
        return SwapOutcome::RejectedFull;
    }
    let removed = slots[slot].take();
    *backpack_count = (*backpack_count).max(0).saturating_add(1);
    SwapOutcome::Equipped { replaced: removed }
}

/// Equips or swaps `item` into a gear slot (`0` shield, `1` grenade mod, `2` class mod, `3` relic; `UNVERIFIED` in
/// game). Any `location >= EQUIPMENT_SLOTS` returns `SwapOutcome::RejectedSlot`.
pub fn equip_or_swap_gear_slot<T>(
    slots: &mut [Option<T>; EQUIPMENT_SLOTS as usize],
    location: u8,
    item: T,
) -> SwapOutcome<T> {
    let idx = usize::from(location);
    if idx >= slots.len() {
        return SwapOutcome::RejectedSlot;
    }
    let replaced = slots[idx].replace(item);
    SwapOutcome::Equipped { replaced }
}

fn native(vm: &mut Vm, key: &str, f: impl Fn(&mut NativeCall<'_>) -> Result<Value, VmError> + 'static) -> Result<(), VmError> {
    let f: NativeFn = Rc::new(f);
    vm.register_native(key, f)
}

fn bool_arg(call: &NativeCall<'_>, i: usize) -> Result<bool, VmError> {
    if !call.has(i) {
        return Ok(false);
    }
    match call.arg(i)? {
        Value::Bool(b) => Ok(*b),
        other => Err(bad("WillowInventoryManager", format!("expected a bool, found {}", other.kind_name()))),
    }
}

/// Registers the five manager natives (keys as the loader derives them from the installed `WillowGame.upk`).
pub fn register_natives(vm: &mut Vm) -> Result<(), VmError> {
    native(vm, "WillowInventoryManager.CountUnreadiedInventory()", |c| {
        let m = manager_of(c.vm, c.this, "CountUnreadiedInventory")?;
        Ok(Value::Int(count_unreadied_inventory(&c.vm.space, m)?))
    })?;
    native(vm, "WillowInventoryManager.GetUnreadiedInventoryMaxSize()", |c| {
        let m = manager_of(c.vm, c.this, "GetUnreadiedInventoryMaxSize")?;
        Ok(Value::Int(unreadied_inventory_max_size(&c.vm.space, m)?))
    })?;
    native(vm, "WillowInventoryManager.SetInventoryMaxSize(int,bool)", |c| {
        let m = manager_of(c.vm, c.this, "SetInventoryMaxSize")?;
        let size = match c.arg(0)? {
            Value::Int(i) => *i,
            other => return Err(bad("SetInventoryMaxSize", format!("NewSize holds {}", other.kind_name()))),
        };
        let keep = bool_arg(c, 1)?;
        set_inventory_max_size(&mut c.vm.space, m, size, keep)?;
        Ok(Value::None)
    })?;
    native(vm, "WillowInventoryManager.CountReadiedWeapons()", |c| {
        let m = manager_of(c.vm, c.this, "CountReadiedWeapons")?;
        let weapon = c.vm.find_class("WillowGame.WillowWeapon")?;
        Ok(Value::Int(count_readied_weapons(&c.vm.space, m, weapon)?))
    })?;
    native(vm, "WillowInventoryManager.GetWeaponReadyMax(bool)", |c| {
        let m = manager_of(c.vm, c.this, "GetWeaponReadyMax")?;
        Ok(Value::Int(weapon_ready_max(&c.vm.space, m)?))
    })
}

/// Whether `o`'s class is the class at `path` or below it; a class the space has not laid out is not (the query
/// handlers see only the space).
fn is_a(space: &ObjectSpace, o: ObjRef, path: &str) -> Result<bool, AttrError> {
    let class = space.heap.get(o)?.class;
    Ok(match space.classes.by_path(path) {
        Some(base) => space.classes.is_child_of(class, base),
        None => false,
    })
}

fn attr_object(space: &ObjectSpace, o: ObjRef, name: &str) -> Result<Option<ObjRef>, AttrError> {
    let class = space.heap.get(o)?.class;
    match space.prop(class, name) {
        Some(p) => {
            if !space.classes.decl(p).is_some_and(|d| d.array_dim == 1) {
                return Err(AttrError::BadData {
                    reason: format!("{name} is not a scalar property (array_dim != 1)").into(),
                });
            }
            match space.read(o, PropAddr::scalar(p))? {
                Value::Object(x) => Ok(*x),
                other => Err(AttrError::BadData {
                    reason: format!("{name} holds {}, not an object", other.kind_name()).into(),
                }),
            }
        }
        None => Ok(None),
    }
}

/// The script function of the item iterator (`NATIVE_INVENTORY_CONTEXT.md` section 3;
/// `NATIVE_INVENTORY_EQUIP_AND_ANIM_TREE.md` section 2).
pub const ITEM_ACTORS: &str = "WillowGame.WillowInventoryManager.ItemActors";
/// The walk ends after more than this many skipped entries, counted over the whole iteration (section 3).
pub const ITEM_ACTORS_SKIP_CAP: usize = 100;
/// A None `BaseClass` while `Engine.Inventory` is not laid out at set-up.
pub const ITEM_ACTORS_NO_FALLBACK: &str =
    "ItemActors with a None BaseClass: Engine.Inventory is not laid out at set-up (a class load is a write)";
/// A chain entry the store has not loaded yet.
pub const ITEM_ACTORS_NOT_LOADED: &str =
    "ItemActors over an item entry not loaded at set-up (a load is a write)";
const ITEM_ACTORS_RECORD: &str = "docs/verification/NATIVE_INVENTORY_EQUIP_AND_ANIM_TREE.md";

fn scalar_object_link(
    space: &ObjectSpace,
    defs: Option<&ow_defs::DefStore>,
    off: bool,
    o: ObjRef,
    name: &str,
    what: &str,
) -> Result<Option<ObjRef>, VmError> {
    let class = space.heap.get(o)?.class;
    let Some(p) = space.prop(class, name) else {
        return Ok(None);
    };
    let decl = space
        .classes
        .decl(p)
        .ok_or_else(|| bad(what, format!("{name} has no declaration")))?;
    if !matches!(decl.kind, ow_object::layout::PropKind::Object { .. }) || decl.array_dim != 1 {
        return Err(bad(
            what,
            format!(
                "{} declares {name} as something other than a scalar object reference (array_dim {})",
                ow_attr::eval::class_path(space, o),
                decl.array_dim
            ),
        ));
    }
    if off && defs.is_some_and(|d| d.is_skipped_or_inherited(space, o, p)) {
        return Err(NotYet::not_read(
            format!("{what}: {}.{name} was skipped when decoded", ow_attr::eval::class_path(space, o)),
            ITEM_ACTORS_RECORD,
        )
        .into());
    }
    object_of(space.read(o, PropAddr::scalar(p))?, what)
}

/// Incremental state for `WillowInventoryManager.ItemActors` (`NATIVE_INVENTORY_EQUIP_AND_ANIM_TREE.md` section 2.3):
/// dereferences one entry per step, advancing `cursor` to `entry.Inventory` before yielding `entry` so a body that
/// breaks early never dereferences later unloaded entries, while a body that continues hits `after_partial_writes` on
/// any later refusal.
struct ItemActorsStepper {
    cursor: Option<ObjRef>,
    base: ow_object::ids::ClassId,
    only_readied: bool,
    seen: DetSet<ObjRef>,
    skipped: usize,
}

impl ItemActorsStepper {
    fn new(
        space: &ObjectSpace,
        defs: Option<&ow_defs::DefStore>,
        off: bool,
        manager: ObjRef,
        base: Option<ow_object::ids::ClassId>,
        only_readied: bool,
    ) -> Result<Self, VmError> {
        const WHAT: &str = "ItemActors";
        let base = match base {
            Some(b) => b,
            None => space
                .classes
                .by_path("Engine.Inventory")
                .filter(|&c| space.classes.get_layout(c).is_some_and(|l| l.is_defined()))
                .ok_or_else(|| VmError::from(NotYet::not_read(ITEM_ACTORS_NO_FALLBACK, ITEM_ACTORS_RECORD)))?,
        };
        let cursor = scalar_object_link(space, defs, off, manager, "ItemChain", WHAT)?;
        Ok(Self { cursor, base, only_readied, seen: DetSet::new(), skipped: 0 })
    }

    fn step(
        &mut self,
        space: &ObjectSpace,
        defs: Option<&ow_defs::DefStore>,
        off: bool,
    ) -> Result<Option<ObjRef>, VmError> {
        const WHAT: &str = "ItemActors";
        while let Some(entry) = self.cursor {
            if !self.seen.insert(entry) {
                return Err(bad(WHAT, "the item chain comes back to an entry it already passed"));
            }
            if self.seen.len() > MAX_CHAIN {
                return Err(bad(WHAT, format!("an item chain longer than {MAX_CHAIN} entries")));
            }
            let o = space.heap.get(entry)?;
            let slotless = space
                .classes
                .get_layout(o.class)
                .is_none_or(|l| !l.is_defined() || (l.slot_count() > 0 && o.slots.is_empty()));
            if defs.is_some_and(|d| d.is_unloaded(space, entry) || d.is_failed(space, entry)) || slotless {
                return Err(NotYet::not_read(ITEM_ACTORS_NOT_LOADED, ITEM_ACTORS_RECORD).into());
            }
            let class = o.class;
            let mut given = space.classes.is_child_of(class, self.base);
            if given && self.only_readied {
                let p = space.prop(class, "bReadied").ok_or_else(|| {
                    bad(WHAT, format!("{} declares no bReadied", ow_attr::eval::class_path(space, entry)))
                })?;
                let decl = space
                    .classes
                    .decl(p)
                    .ok_or_else(|| bad(WHAT, "bReadied has no declaration"))?;
                if !matches!(decl.kind, ow_object::layout::PropKind::Bool) || decl.array_dim != 1 {
                    return Err(bad(
                        WHAT,
                        format!(
                            "{} declares bReadied as something other than a scalar bool (array_dim {})",
                            ow_attr::eval::class_path(space, entry),
                            decl.array_dim
                        ),
                    ));
                }
                if off && defs.is_some_and(|d| d.is_skipped_or_inherited(space, entry, p)) {
                    return Err(NotYet::not_read(
                        format!("{WHAT}: {}.bReadied was skipped when decoded", ow_attr::eval::class_path(space, entry)),
                        ITEM_ACTORS_RECORD,
                    )
                    .into());
                }
                given = match space.read(entry, PropAddr::scalar(p))? {
                    Value::Bool(b) => *b,
                    other => return Err(bad(WHAT, format!("bReadied holds {}, not a bool", other.kind_name()))),
                };
            }
            if given {
                self.cursor = scalar_object_link(space, defs, off, entry, "Inventory", WHAT)?;
                return Ok(Some(entry));
            }
            self.skipped += 1;
            if self.skipped > ITEM_ACTORS_SKIP_CAP {
                self.cursor = None;
                return Ok(None);
            }
            self.cursor = scalar_object_link(space, defs, off, entry, "Inventory", WHAT)?;
        }
        Ok(None)
    }
}

fn item_actors_in(
    space: &ObjectSpace,
    defs: Option<&ow_defs::DefStore>,
    off: bool,
    manager: ObjRef,
    base: Option<ow_object::ids::ClassId>,
    only_readied: bool,
) -> Result<Vec<ObjRef>, VmError> {
    let mut stepper = ItemActorsStepper::new(space, defs, off, manager, base, only_readied)?;
    let mut out = Vec::new();
    while let Some(entry) = stepper.step(space, defs, off)? {
        out.push(entry);
    }
    Ok(out)
}

/// The entries `ItemActors` gives for `manager`, `base` (None resolves load-free to `Engine.Inventory`) and
/// `only_readied` (module documentation).
pub fn item_actors(
    space: &ObjectSpace,
    manager: ObjRef,
    base: Option<ow_object::ids::ClassId>,
    only_readied: bool,
) -> Result<Vec<ObjRef>, VmError> {
    item_actors_in(space, None, false, manager, base, only_readied)
}

/// The `ItemActors` iterator body (the out argument is parameter 1), stepped lazily one entry at a time.
fn item_actors_iterator() -> IteratorFn {
    Rc::new(|call: &mut NativeCall<'_>| {
        let m = manager_of(call.vm, call.this, "ItemActors")?;
        // The VM's null forms are all a None class (review r1 of #455): a literal None reaches a class parameter as
        // a None object reference, and an omitted value as a bare None.
        let base = match call.arg(0)? {
            Value::Class(c) => *c,
            Value::Object(None) | Value::Interface(None) | Value::None => None,
            other => return Err(bad("ItemActors", format!("BaseClass holds {}, not a class", other.kind_name()))),
        };
        let only_readied = bool_arg(call, 2)?;
        let off = call.vm.parity == ParityMode::Off;
        let stepper = std::cell::RefCell::new(ItemActorsStepper::new(
            &call.vm.space,
            Some(&call.vm.defs),
            off,
            m,
            base,
            only_readied,
        )?);
        let step: ow_vm::api::IteratorStep = Rc::new(move |vm: &Vm| {
            let mut s = stepper.try_borrow_mut().map_err(|_| VmError::ServiceBorrowed("ItemActors"))?;
            Ok(s.step(&vm.space, Some(&vm.defs), vm.parity == ParityMode::Off)?.map(|o| Value::Object(Some(o))))
        });
        Ok(IteratorResult::lazy_including_pending_kill(1, step))
    })
}

/// Marker service: [`register_iterators`] already bound `ItemActors` on this VM, so a second call (e.g.
/// `ow_inventory::manager::Pack` registered after the combat world's set-up) reuses it without a duplicate-iterator
/// error. Any external binding of the key still hits `Vm::register_iterator`'s duplicate error.
struct ItemActorsBound;

/// Binds `ItemActors` and [`inventory_actors`]'s `InventoryActors` in `ParityMode::Off`, each under its declaration's
/// own native key (a VM without the declaration binds nothing); Reference binds nothing (module documentation).
/// Idempotent across repeat calls on the same VM (`ItemActorsBound` / `InventoryActorsBound` markers).
pub fn register_iterators(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    if vm.service::<ItemActorsBound>().is_none()
        && let Ok(id) = vm.find_function(ITEM_ACTORS)
        && let Some(key) = vm.function(id).and_then(|d| d.native_key.clone())
    {
        vm.register_iterator(&key, item_actors_iterator())?;
        vm.add_service(ItemActorsBound)?;
    }
    inventory_actors::register(vm)
}

/// The `EquippedInventory` query (module documentation).
pub fn equipped_inventory(space: &ObjectSpace, source: ObjRef, location: u8) -> Result<Option<ObjRef>, AttrError> {
    let pawn = if is_a(space, source, "Engine.Controller")? {
        attr_object(space, source, "Pawn")?
    } else if is_a(space, source, "Engine.Pawn")? {
        Some(source)
    } else {
        return Err(NotYet::not_read(
            format!(
                "EquippedInventoryAttributeContextResolver from a {} source (only a controller or pawn is read)",
                ow_attr::eval::class_path(space, source)
            ),
            RECORD,
        )
        .into());
    };
    let Some(pawn) = pawn else {
        return Ok(None);
    };
    let manager = attr_object(space, pawn, "InvManager")?;
    match manager {
        Some(m) if is_a(space, m, MANAGER)? => {}
        _ => return Ok(None),
    }
    if location >= EQUIPMENT_SLOTS {
        return Ok(None);
    }
    let class = space.heap.get(pawn)?.class;
    let Some(p) = space.prop(class, "EquippedItems") else {
        return Ok(None);
    };
    match space.read(pawn, PropAddr::element(p, u32::from(location)))? {
        Value::Object(o) => Ok(*o),
        other => Err(AttrError::BadData {
            reason: format!("EquippedItems holds {}, not an object", other.kind_name()).into(),
        }),
    }
}

/// Registers the two inventory query handlers on `vm`'s world query service (W5-WORLD); a VM without one is
/// `NotYet { LayerAbsent }`.
pub fn register_queries(vm: &mut Vm) -> Result<(), VmError> {
    let service = vm.service::<WorldQuery>().ok_or_else(|| {
        VmError::from(NotYet::layer_absent(
            "the world query service the inventory query handlers register on",
            "ow-world (World::new installs it)",
            RECORD,
        ))
    })?;
    let mut q = service
        .try_borrow_mut()
        .map_err(|_| VmError::ServiceBorrowed("WorldQuery"))?;
    let equipped: QueryFn = Rc::new(|query, source, w: WorldParts<'_>| match query {
        EngineQuery::EquippedInventory { location } => equipped_inventory(w.space, source, location),
        other => Err(AttrError::World(format!("the equipped-inventory handler was given {other:?}"))),
    });
    q.register(QueryKind::EquippedInventory, equipped)?;
    let inventory: QueryFn = Rc::new(|_query, _source, _w| {
        Err(NotYet::not_read(
            "InventoryAttributeContextResolver's lookup through the source's interface",
            RECORD,
        )
        .into())
    });
    q.register(QueryKind::Inventory, inventory)
}

/// This crate's native pack (module documentation). Register it after W5-WORLD's `world::Pack` (`World::new` takes
/// the packs in order); the query handlers need the world's query service.
#[derive(Debug, Clone, Copy, Default)]
pub struct Pack;

impl NativePack for Pack {
    fn register(&self, vm: &mut Vm) -> Result<(), VmError> {
        register_natives(vm)?;
        register_iterators(vm)?;
        register_queries(vm)?;
        crate::equip::bind_overrides(vm)?;
        crate::equip::natives::register(vm)?;
        crate::equip::name_parts::register(vm)?;
        crate::equip::card::register(vm)?;
        crate::definition::register(vm)?;
        crate::equip::value::register(vm)?;
        crate::pickup::register(vm)?;
        crate::globals::register(vm)?;
        register_equip_keys(vm)?;
        crate::anim_tree::register(vm)?;
        crate::attach_mesh::register(vm)?;
        crate::equip::rebase::register(vm)?;
        crate::equip::particle_effect::register(vm)?;
        crate::gestalt::register(vm)?;
        crate::spawn::register(vm)
    }
}

/// The pack's equip natives bound by their keys alone (no package lookup), in the pack's order: the slots, the
/// internal slots, `StaticGetWeaponDamageType`, `BuildWeaponMaterial`, then `SetMaterial` and
/// `GetScalarParameterValue` (review r1 of #582, item 2: one step a test can run as the pack
/// does).
pub(crate) fn register_equip_keys(vm: &mut Vm) -> Result<(), VmError> {
    crate::equip::slots::register(vm)?;
    crate::equip::internal_slots::register(vm)?;
    crate::equip::damage_type::register(vm)?;
    crate::equip::weapon_material::register(vm)?;
    crate::equip::material_natives::register(vm)?;
    crate::equip::material_instances::register(vm)?;
    crate::equip::firing_mode::register(vm)
}

pub mod inventory_actors;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod script_tests;

#[cfg(test)]
mod array_dim_tests {
    use super::*;
    use ow_object::heap::Origin;
    use ow_object::layout::{PropKind, PropertyDecl};

    #[test]
    fn attr_object_rejects_static_array_property_write_free() {
        let mut space = ObjectSpace::new();
        let obj_cls = space.classes.define("Core.Object", None, vec![]).unwrap();
        let mut decl = PropertyDecl::new(
            space.names.intern("InventoryChain"),
            PropKind::Object { class: obj_cls },
        );
        decl.array_dim = 2;
        let bad_cls = space
            .classes
            .define("Test.StaticChain", Some(obj_cls), vec![decl])
            .unwrap();
        let obj = space.alloc(bad_cls, "BadMgr", None, Origin::Runtime).unwrap();
        let before = space.heap.committed_writes();
        match attr_object(&space, obj, "InventoryChain") {
            Err(AttrError::BadData { reason }) => assert!(reason.contains("array_dim"), "{reason}"),
            other => panic!("expected AttrError::BadData for static-array InventoryChain, got {other:?}"),
        }
        assert_eq!(space.heap.committed_writes(), before, "static-array refusal must be write-free");
    }
}
