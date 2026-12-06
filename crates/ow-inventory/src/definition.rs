//! Owner: lane FIX-POOL-SPAWN-B (decision 2026-11-19-29), completed in lane IMPL-INVENTORY-DEFINITION-GAPS
//! (decision 2026-12-05-55). The `Engine.WillowInventory` and `Engine.WillowInventoryDefinition` natives on Maya's
//! weapon, item, drop, and pickup path, in `ParityMode::Off` only. AI-assisted (Antigravity).
//!
//! **Evidence.** Clean-room implementation from `docs/verification/NATIVE_INVENTORY_DEFINITION_GAPS.md` (alongside
//! `NATIVE_LOOT_SPAWN.md`, `NATIVE_INVENTORY_VALUE.md`, `NATIVE_INVENTORY_DEFINITION.md`, and
//! `NATIVE_INVENTORY_EQUIP.md`). **Every rule is UNVERIFIED in the running game.**
//!
//! - `Engine.WillowInventory.GenerateUniqueID()`: two C-runtime `rand()` draws from [`CrtStream::LootPool`],
//!   `first | (second << 16)`, with `0` becoming `1`.
//! - `Engine.WillowInventory.GetInventoryDefinition()` and `Engine.WillowInventory.GetManufacturer()`: pure read-only
//!   class-hierarchy dispatch across `Engine.WillowInventory` (no writes, no hydration, no RNG draws, no diagnostics):
//!   - `WillowGame.WillowWeapon` or any descendant -> `DefinitionData.WeaponTypeDefinition` /
//!     `DefinitionData.ManufacturerDefinition`, as stored (including `None`);
//!   - `WillowGame.WillowItem` or any descendant -> `DefinitionData.ItemDefinition` /
//!     `DefinitionData.ManufacturerDefinition`, as stored (including `None`);
//!   - any other `Engine.WillowInventory` (including `Engine.WillowInventory`, `Engine.Weapon`, and non-weapon/non-item
//!     descendants) -> `None`.
//! - `Engine.WillowInventory.ComputeMonetaryValue()`: resolves the definition via `GetInventoryDefinition()` (`None` ->
//!   `0` with zero hydration/writes/draws); validates `Engine.WillowInventoryDefinition` ancestry and `MonetaryValue` /
//!   `FormOfCurrency` schema before any hydration or evaluation; hydrates an unloaded definition if needed; evaluates
//!   `MonetaryValue` with the inventory (`this`) as context; truncates under the x86-32 SSE2 rule (`[-2^31, 2^31)` ->
//!   toward zero, NaN / infinities / out-of-range -> `-2,147,483,648`); then caps using the raw `FormOfCurrency` byte
//!   (`0` -> `99,999,999`, `1` -> `500`, `2..=12` -> `999`, `13..=255` -> `0` unconditionally; negative amounts stay
//!   unchanged for `0..=12`).
//! - `Engine.WillowInventory.GetCappedCurrencyAmount(FormOfCurrency, Amount)`: companion static native sharing the
//!   exact 13-entry raw-byte currency cap table.
//! - `Engine.WillowInventory.GetInventorySpaceRequirement()` and
//!   `Engine.WillowInventoryDefinition.GetInventorySpaceRequirement()`: null definition -> `1` (zero hydration/writes);
//!   `WillowGame.MissionItemDefinition` (or descendant) -> `0` (zero hydration/writes);
//!   `WillowGame.UsableItemDefinition` (or non-`MissionItemDefinition` descendant, including
//!   `WillowGame.UsableCustomizationItemDefinition`) -> preflights scalar bool `bPlayerUseItemOnPickup` and
//!   `bAIUseItemOnPickup` before hydrating if unloaded, returns `0` iff either is true else `1` (`bUseCoopRange` is not
//!   checked); any other `Engine.WillowInventoryDefinition` -> `1` (zero hydration/writes).
//!
//! All ten behavioral `NotRead` stops in this module are closed; direct or inherited skipped decode properties
//! (`DefStore::is_skipped_or_inherited`) and undefined receiver/definition class stubs refuse write-free with
//! `NotYet { NotRead }` (and attribute-evaluator `NotYet`s from `ow-attr` while evaluating `MonetaryValue` propagate
//! with `after_partial_writes` when state mutated).
//!
//! **Reference: unbound.** `src/` has no stand-in for any of these natives, so `ParityMode::Reference` binds nothing.

use std::rc::Rc;

use ow_attr::api::EvalCx;
use ow_core::{NotYet, ParityMode};
use ow_core::rand::{CrtStream, Rand15};
use ow_object::ids::{ObjRef, PropAddr, PropId, StructId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, NativeFn, Vm};
use ow_vm::error::VmError;

use crate::equip::{bad, field};

/// The record this module follows for `GenerateUniqueID` and `ComputeMonetaryValue` history.
pub const RECORD: &str =
    "docs/verification/NATIVE_LOOT_SPAWN.md (InitializeInventory, the natives inside it)";

/// The record closing all ten remaining `NotRead` gaps in this module.
pub const GAPS_RECORD: &str = "docs/verification/NATIVE_INVENTORY_DEFINITION_GAPS.md";

/// The function paths this module binds (Off only). `WillowInventory` and `WillowInventoryDefinition` are `Engine`
/// classes in the cooked packages (`Engine.upk`).
pub const GENERATE_UNIQUE_ID: &str = "Engine.WillowInventory.GenerateUniqueID";
pub const COMPUTE_MONETARY_VALUE: &str = "Engine.WillowInventory.ComputeMonetaryValue";
pub const GET_CAPPED_CURRENCY_AMOUNT: &str = "Engine.WillowInventory.GetCappedCurrencyAmount";
pub const GET_MANUFACTURER: &str = "Engine.WillowInventory.GetManufacturer";
pub const GET_INVENTORY_DEFINITION: &str = "Engine.WillowInventory.GetInventoryDefinition";
pub const GET_INVENTORY_SPACE_REQUIREMENT: &str =
    "Engine.WillowInventory.GetInventorySpaceRequirement";
pub const DEFINITION_GET_INVENTORY_SPACE_REQUIREMENT: &str =
    "Engine.WillowInventoryDefinition.GetInventorySpaceRequirement";

/// The record of `GetInventorySpaceRequirement`'s rule.
pub const SPACE_RECORD: &str = "docs/verification/NATIVE_INVENTORY_EQUIP.md (Inventory space)";
/// The record `GetInventoryDefinition` originally followed.
pub const DEFINITION_RECORD: &str =
    "docs/verification/NATIVE_INVENTORY_DEFINITION.md (GetInventoryDefinition, the Off answers)";

/// Cooked `Engine.upk` base class paths.
pub const INVENTORY_BASE: &str = "Engine.WillowInventory";
pub const WEAPON_BASE: &str = "Engine.Weapon";
pub const INVENTORY_DEFINITION_BASE: &str = "Engine.WillowInventoryDefinition";

/// Cooked `WillowGame.upk` native branch roots.
pub const WILLOW_WEAPON: &str = "WillowGame.WillowWeapon";
pub const WILLOW_ITEM: &str = "WillowGame.WillowItem";
pub const MISSION_ITEM_DEFINITION: &str = "WillowGame.MissionItemDefinition";
pub const USABLE_ITEM_DEFINITION: &str = "WillowGame.UsableItemDefinition";

/// The definition classes originally named as taking the default space requirement of 1.
pub const DEFAULT_SPACE_CLASSES: [&str; 2] = [
    "WillowGame.WeaponTypeDefinition",
    "WillowGame.EquipableItemDefinition",
];

/// The four native weapon classes under `WillowGame.WillowWeapon` (plus any script-only/DLC descendants).
pub const READ_WEAPON_CLASSES: [&str; 4] = [
    "WillowGame.WillowWeapon",
    "WillowGame.WillowBuzzaxeWeapon",
    "WillowGame.WillowTurretWeapon",
    "WillowGame.WillowVehicleWeapon",
];

/// The nine native item classes under `WillowGame.WillowItem` (plus any script-only/DLC descendants).
pub const READ_ITEM_CLASSES: [&str; 9] = [
    "WillowGame.WillowItem",
    "WillowGame.WillowEquipAbleItem",
    "WillowGame.WillowArtifact",
    "WillowGame.WillowClassMod",
    "WillowGame.WillowGrenadeMod",
    "WillowGame.WillowShield",
    "WillowGame.WillowUsableItem",
    "WillowGame.WillowMissionItem",
    "WillowGame.WillowUsableCustomizationItem",
];

/// The `FormOfCurrency` caps (raw byte 0 = credits, 1 = Eridium, 2..=12 = other, 13..=255 = 0).
pub const CREDITS_CAP: i32 = 99_999_999;
pub const ERIDIUM_CAP: i32 = 500;
pub const OTHER_CAP: i32 = 999;
/// Number of capped currency slots (`0..13`); bytes `13` (`CURRENCY_MAX`) and above yield `0`.
pub const CURRENCY_ENTRIES: usize = 13;

/// The stream the two `GenerateUniqueID` draws come from (module documentation).
pub const ID_STREAM: CrtStream = CrtStream::LootPool;

/// Resolves `path` without masking real package load/corruption errors (`ow-combat/src/dialog_templates.rs` pattern):
/// skips confirmed `PackageNotFound` while still binding manually declared in-memory functions and propagating real
/// package corruption errors.
fn find_optional_function_if_any(vm: &mut Vm, path: &str) -> Result<Option<ow_object::ids::FuncId>, VmError> {
    if vm.defs.packages().root().as_os_str().is_empty() {
        return vm.find_function_if_any(path);
    }
    let pkg_name = path.split('.').next().unwrap_or("");
    let pkg = ow_core::PackageName::parse(pkg_name).map_err(|e| VmError::Script {
        function: path.to_string(),
        message: format!("invalid package name: {e}"),
    })?;
    let pkg_present = {
        let (_, store) = vm.defs.code_mut();
        match store.load(&pkg) {
            Ok(_) => true,
            Err(ow_package::store::StoreError::PackageNotFound(_)) => false,
            Err(e) => {
                return Err(VmError::Script {
                    function: path.to_string(),
                    message: format!("{e}"),
                });
            }
        }
    };
    if pkg_present {
        vm.find_function_if_any(path)
    } else {
        match vm.find_function_if_any(path) {
            Ok(found) => Ok(found),
            Err(_) => Ok(None),
        }
    }
}

/// Binds the seven `WillowInventory` / `WillowInventoryDefinition` natives in `ParityMode::Off` only (`Reference`
/// binds nothing): a function confirmed absent (no declaration, no code layer, missing package file, or no export
/// there) is skipped, every other lookup failure is returned unchanged (review r2 of #462), and a key some other pack
/// bound first is left alone.
pub fn register(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    let natives: [(&str, NativeFn); 7] = [
        (
            GENERATE_UNIQUE_ID,
            Rc::new(|c: &mut NativeCall<'_>| Ok(Value::Int(unique_id(c.vm.rng.crt(ID_STREAM))))),
        ),
        (COMPUTE_MONETARY_VALUE, Rc::new(compute_monetary_value)),
        (GET_CAPPED_CURRENCY_AMOUNT, Rc::new(get_capped_currency_amount)),
        (GET_MANUFACTURER, Rc::new(get_manufacturer)),
        (GET_INVENTORY_DEFINITION, Rc::new(get_inventory_definition)),
        (GET_INVENTORY_SPACE_REQUIREMENT, Rc::new(get_inventory_space_requirement)),
        (
            DEFINITION_GET_INVENTORY_SPACE_REQUIREMENT,
            Rc::new(definition_get_inventory_space_requirement),
        ),
    ];
    for (path, f) in natives {
        let Some(id) = find_optional_function_if_any(vm, path)? else {
            continue;
        };
        if !vm.function(id).is_some_and(|d| d.is_native()) {
            continue;
        }
        if !vm.is_bound(id) {
            vm.register_native_for(id, f)?;
        }
    }
    Ok(())
}

/// `GenerateUniqueID`'s rule on `r`: the first draw is the low half, the second the high half; `0` becomes `1`.
pub fn unique_id(r: &mut dyn Rand15) -> i32 {
    let first = i32::from(r.rand15());
    let second = i32::from(r.rand15());
    match first | (second << 16) {
        0 => 1,
        id => id,
    }
}

/// Fixed 13-entry currency cap lookup by raw unsigned byte (`NATIVE_INVENTORY_DEFINITION_GAPS.md` section 3,
/// UNVERIFIED): `0` -> `Some(99_999_999)`, `1` -> `Some(500)`, `2..=12` -> `Some(999)`, `13..=255` -> `None` (which
/// caps unconditionally to `0`). Independent of enum entry names or length.
pub fn currency_cap(currency: u8) -> Option<i32> {
    match currency {
        0 => Some(CREDITS_CAP),
        1 => Some(ERIDIUM_CAP),
        2..=12 => Some(OTHER_CAP),
        _ => None,
    }
}

/// `Engine.WillowInventory.GetCappedCurrencyAmount(FormOfCurrency, Amount)` (`NATIVE_INVENTORY_DEFINITION_GAPS.md`
/// section 3, UNVERIFIED): returns `0` for byte `13` (`CURRENCY_MAX`) and above, otherwise `amount.min(cap)` (leaving
/// negative amounts unchanged).
pub fn capped_currency_amount(currency: u8, amount: i32) -> i32 {
    currency_cap(currency).map_or(0, |cap| amount.min(cap))
}

/// x86-32 PC SSE2 float-to-signed-i32 truncation toward zero (`NATIVE_INVENTORY_DEFINITION_GAPS.md` section 3,
/// UNVERIFIED): finite values in `[-2_147_483_648.0, 2_147_483_648.0)` truncate toward zero; NaN, infinities, and
/// out-of-range finite floats yield the signed 32-bit integer indefinite sentinel `i32::MIN` (`-2,147,483,648`).
pub fn truncate_monetary_float(value: f32) -> i32 {
    if (-2_147_483_648.0..2_147_483_648.0).contains(&value) {
        value as i32
    } else {
        i32::MIN
    }
}

/// `ComputeMonetaryValue`'s last two steps: SSE2 float-to-i32 truncation toward zero, then capped by raw
/// `FormOfCurrency` byte (`13..=255` -> `0` unconditionally, even for `i32::MIN` or negative values).
pub fn monetary_value(value: f32, currency: u8) -> i32 {
    capped_currency_amount(currency, truncate_monetary_float(value))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InventoryBranch {
    Weapon,
    Item,
    Base,
}

fn checked_skip(vm: &Vm, o: ObjRef, prop: PropId, name: &str, native: &str) -> Result<(), VmError> {
    if vm.defs.is_skipped_or_inherited(&vm.space, o, prop) {
        let class = vm
            .space
            .heap
            .get(o)
            .ok()
            .and_then(|x| vm.space.classes.get_layout(x.class))
            .map(|l| l.path().as_str().to_string())
            .unwrap_or_default();
        return Err(
            NotYet::not_read(format!("{native}: {class}.{name} was skipped during decode"), GAPS_RECORD).into(),
        );
    }
    Ok(())
}

/// Validates that `me` is a live `Engine.WillowInventory` (or subclass) and classifies it by most-specific native
/// ancestor (`WillowGame.WillowWeapon`, `WillowGame.WillowItem`, or base `Engine.WillowInventory`). Read-only and
/// load-free.
fn inventory_branch(vm: &Vm, me: ObjRef, native: &str) -> Result<InventoryBranch, VmError> {
    let class = vm.space.heap.get(me)?.class;
    let classes = &vm.space.classes;
    if !classes.get_layout(class).is_some_and(|l| l.is_defined()) {
        let path = classes
            .get_layout(class)
            .map_or_else(|| format!("{class:?}"), |l| l.path().as_str().to_string());
        return Err(NotYet::not_read(format!("{native}: {path} has an undefined class layout"), GAPS_RECORD).into());
    }
    let inv_base = classes
        .by_path(INVENTORY_BASE)
        .ok_or_else(|| bad(native, format!("{INVENTORY_BASE} is not in the class table")))?;
    if !classes.is_child_of(class, inv_base) {
        let path = classes
            .get_layout(class)
            .map_or_else(|| format!("{class:?}"), |l| l.path().as_str().to_string());
        return Err(bad(native, format!("{path} is not a {INVENTORY_BASE}")));
    }
    if classes
        .by_path(WILLOW_WEAPON)
        .is_some_and(|w| classes.is_child_of(class, w))
    {
        Ok(InventoryBranch::Weapon)
    } else if classes
        .by_path(WILLOW_ITEM)
        .is_some_and(|i| classes.is_child_of(class, i))
    {
        Ok(InventoryBranch::Item)
    } else {
        Ok(InventoryBranch::Base)
    }
}

/// Reads scalar object-reference field `field_name` from `me`'s scalar struct property `DefinitionData` (data error on
/// any missing or malformed schema; never writes or hydrates).
fn read_definition_data_object(
    vm: &Vm,
    me: ObjRef,
    field_name: &str,
    native: &str,
) -> Result<Option<ObjRef>, VmError> {
    let class = vm.space.heap.get(me)?.class;
    let classes = &vm.space.classes;
    let prop = vm
        .space
        .prop(class, "DefinitionData")
        .ok_or_else(|| bad(native, "inventory class declares no DefinitionData"))?;
    let decl = classes
        .decl(prop)
        .ok_or_else(|| bad(native, "DefinitionData has no declaration"))?;
    let ty = match (&decl.kind, decl.array_dim) {
        (PropKind::Struct(ty), 1) => *ty,
        (kind, dim) => {
            return Err(bad(
                native,
                format!("DefinitionData is declared as {kind:?} x {dim}, not one struct"),
            ));
        }
    };
    let field_decl = vm.space.names.find(field_name).and_then(|id| {
        classes
            .struct_layout(ty)
            .and_then(|l| l.field(id).map(|(_, d)| (d.kind.clone(), d.array_dim)))
    });
    match field_decl {
        None => {
            return Err(bad(
                native,
                format!("DefinitionData declares no {field_name}"),
            ));
        }
        Some((PropKind::Object { .. }, 1)) => {}
        Some((kind, dim)) => {
            return Err(bad(
                native,
                format!(
                    "DefinitionData.{field_name} is declared as {kind:?} x {dim}, not one object reference"
                ),
            ));
        }
    }
    checked_skip(vm, me, prop, "DefinitionData", native)?;
    let data = vm.space.read(me, PropAddr::scalar(prop))?.clone();
    match data.as_struct() {
        Some(s) if s.ty == ty => {}
        Some(s) => {
            return Err(bad(
                native,
                format!("DefinitionData holds struct {:?}, expected {ty:?}", s.ty),
            ));
        }
        None => {
            return Err(bad(
                native,
                format!("DefinitionData holds {}, expected a struct", data.kind_name()),
            ));
        }
    }
    match field(vm, &data, field_name)? {
        Value::Object(o) => Ok(o),
        other => Err(bad(
            native,
            format!(
                "DefinitionData.{field_name} holds {}, not an object reference",
                other.kind_name()
            ),
        )),
    }
}

/// Validates that `definition` inherits from `Engine.WillowInventoryDefinition` (data error if the base class is
/// absent from the class table or `definition` does not inherit from it). Read-only and load-free.
fn require_inventory_definition_class(
    vm: &Vm,
    definition: ObjRef,
    native: &str,
) -> Result<(), VmError> {
    let class = vm.space.heap.get(definition)?.class;
    let classes = &vm.space.classes;
    if !classes.get_layout(class).is_some_and(|l| l.is_defined()) {
        let path = classes
            .get_layout(class)
            .map_or_else(|| format!("{class:?}"), |l| l.path().as_str().to_string());
        return Err(NotYet::not_read(format!("{native}: {path} has an undefined class layout"), GAPS_RECORD).into());
    }
    let def_base = classes.by_path(INVENTORY_DEFINITION_BASE).ok_or_else(|| {
        bad(
            native,
            format!("{INVENTORY_DEFINITION_BASE} is not in the class table"),
        )
    })?;
    if !classes.is_child_of(class, def_base) {
        let path = classes
            .get_layout(class)
            .map_or_else(|| format!("{class:?}"), |l| l.path().as_str().to_string());
        return Err(bad(
            native,
            format!("{path} is not a {INVENTORY_DEFINITION_BASE}"),
        ));
    }
    Ok(())
}

/// Hydrates `obj` from `vm.defs` if unloaded, or re-surfaces its cached load error if previously failed; returns
/// `true` if a load ran.
fn hydrate_if_unloaded(vm: &mut Vm, obj: ObjRef) -> Result<bool, VmError> {
    let failed = vm.defs.is_failed(&vm.space, obj);
    if !failed && !vm.defs.is_unloaded(&vm.space, obj) {
        return Ok(false);
    }
    let r = vm.defs.ensure_loaded(&mut vm.space, obj);
    let log = vm.defs.take_log();
    vm.log.extend(log);
    r?;
    Ok(!failed)
}

fn require_scalar_bool_prop(vm: &Vm, obj: ObjRef, name: &str, native: &str) -> Result<PropId, VmError> {
    let class = vm.space.heap.get(obj)?.class;
    let prop = vm
        .space
        .prop(class, name)
        .ok_or_else(|| bad(native, format!("definition class declares no {name}")))?;
    let decl = vm
        .space
        .classes
        .decl(prop)
        .ok_or_else(|| bad(native, format!("{name} has no declaration")))?;
    match (&decl.kind, decl.array_dim) {
        (PropKind::Bool, 1) => Ok(prop),
        (kind, dim) => Err(bad(
            native,
            format!("{name} is declared as {kind:?} x {dim}, not one bool"),
        )),
    }
}

fn require_form_of_currency_prop(vm: &Vm, definition: ObjRef, native: &str) -> Result<PropId, VmError> {
    let class = vm.space.heap.get(definition)?.class;
    let prop = vm
        .space
        .prop(class, "FormOfCurrency")
        .ok_or_else(|| bad(native, "the inventory definition declares no FormOfCurrency"))?;
    let decl = vm
        .space
        .classes
        .decl(prop)
        .ok_or_else(|| bad(native, "FormOfCurrency has no declaration"))?;
    match (&decl.kind, decl.array_dim) {
        (PropKind::Byte { .. } | PropKind::ByteAttribute { .. }, 1) => Ok(prop),
        (kind, dim) => Err(bad(
            native,
            format!("FormOfCurrency is declared as {kind:?} x {dim}, not one byte"),
        )),
    }
}

fn require_monetary_value_prop(
    vm: &Vm,
    definition: ObjRef,
    native: &str,
) -> Result<(PropId, StructId), VmError> {
    let class = vm.space.heap.get(definition)?.class;
    let prop = vm
        .space
        .prop(class, "MonetaryValue")
        .ok_or_else(|| bad(native, "the inventory definition declares no MonetaryValue"))?;
    let decl = vm
        .space
        .classes
        .decl(prop)
        .ok_or_else(|| bad(native, "MonetaryValue has no declaration"))?;
    let ty = match (&decl.kind, decl.array_dim) {
        (PropKind::Struct(ty), 1) => *ty,
        (kind, dim) => {
            return Err(bad(
                native,
                format!("MonetaryValue is declared as {kind:?} x {dim}, not one struct"),
            ));
        }
    };
    let layout = vm
        .space
        .classes
        .struct_layout(ty)
        .ok_or_else(|| bad(native, "MonetaryValue struct is not laid out"))?;
    for (fname, expect_obj) in [
        ("BaseValueConstant", false),
        ("BaseValueAttribute", true),
        ("InitializationDefinition", true),
        ("BaseValueScaleConstant", false),
    ] {
        let field_decl = vm
            .space
            .names
            .find(fname)
            .and_then(|id| layout.field(id).map(|(_, d)| (&d.kind, d.array_dim)));
        match field_decl {
            Some((PropKind::Object { .. }, 1)) if expect_obj => {}
            Some((PropKind::Float | PropKind::Int, 1)) if !expect_obj => {}
            other => {
                return Err(bad(
                    native,
                    format!("MonetaryValue.{fname} has invalid declaration {other:?}"),
                ));
            }
        }
    }
    Ok((prop, ty))
}

fn this(c: &NativeCall<'_>, native: &str) -> Result<ObjRef, VmError> {
    c.this
        .ok_or_else(|| bad(native, "called without an inventory"))
}

fn inventory_definition_of_for(vm: &Vm, me: ObjRef, native: &str) -> Result<Option<ObjRef>, VmError> {
    let field_name = match inventory_branch(vm, me, native)? {
        InventoryBranch::Weapon => "WeaponTypeDefinition",
        InventoryBranch::Item => "ItemDefinition",
        InventoryBranch::Base => return Ok(None),
    };
    read_definition_data_object(vm, me, field_name, native)
}

/// `GetInventoryDefinition()`'s answer for the inventory `me` (`NATIVE_INVENTORY_DEFINITION_GAPS.md` section 2,
/// UNVERIFIED): dispatched by most-specific native ancestor (`WillowWeapon` -> `WeaponTypeDefinition`, `WillowItem` ->
/// `ItemDefinition`, any other `Engine.WillowInventory` -> `None`), returned verbatim with no writes or hydration.
pub fn inventory_definition_of(vm: &Vm, me: ObjRef) -> Result<Option<ObjRef>, VmError> {
    inventory_definition_of_for(vm, me, "GetInventoryDefinition")
}

fn get_inventory_definition(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let me = this(c, "GetInventoryDefinition")?;
    inventory_definition_of(c.vm, me).map(Value::Object)
}

/// `GetManufacturer()`'s answer for the inventory `me` (`NATIVE_INVENTORY_DEFINITION_GAPS.md` section 2, UNVERIFIED):
/// `WillowWeapon` / `WillowItem` descendants return `DefinitionData.ManufacturerDefinition` verbatim; other
/// `Engine.WillowInventory` receivers (including `Engine.WillowInventory` and `Engine.Weapon`) return `None`.
pub fn manufacturer_of(vm: &Vm, me: ObjRef) -> Result<Option<ObjRef>, VmError> {
    const NATIVE: &str = "GetManufacturer";
    match inventory_branch(vm, me, NATIVE)? {
        InventoryBranch::Weapon | InventoryBranch::Item => {
            read_definition_data_object(vm, me, "ManufacturerDefinition", NATIVE)
        }
        InventoryBranch::Base => Ok(None),
    }
}

fn get_manufacturer(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let me = this(c, "GetManufacturer")?;
    manufacturer_of(c.vm, me).map(Value::Object)
}

fn get_capped_currency_amount(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const NATIVE: &str = "GetCappedCurrencyAmount";
    let currency = match c.arg(0)? {
        Value::Byte(b) => *b,
        other => {
            return Err(bad(
                NATIVE,
                format!("FormOfCurrency holds {}, expected Byte", other.kind_name()),
            ));
        }
    };
    let amount = match c.arg(1)? {
        Value::Int(i) => *i,
        other => {
            return Err(bad(
                NATIVE,
                format!("Amount holds {}, expected Int", other.kind_name()),
            ));
        }
    };
    Ok(Value::Int(capped_currency_amount(currency, amount)))
}

fn compute_monetary_value(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let me = this(c, "ComputeMonetaryValue")?;
    monetary_value_of(c.vm, me)
}

fn write_marks(vm: &Vm) -> (u64, u64, u64, u64) {
    (
        vm.space.heap.committed_writes(),
        vm.rng.draws(),
        vm.defs.load_transitions(),
        vm.class_code_loads(),
    )
}

fn mark_partial_not_yet(vm: &Vm, before: (u64, u64, u64, u64), err: VmError) -> VmError {
    match err {
        VmError::NotYet(n) if write_marks(vm) != before => n.after_partial_writes().into(),
        other => other,
    }
}

/// `ComputeMonetaryValue()`'s body on the inventory `me` (`NATIVE_INVENTORY_DEFINITION_GAPS.md` section 3,
/// UNVERIFIED). `ComputeValueOfParts` ends with this same body (`crate::equip::value`).
pub fn monetary_value_of(vm: &mut Vm, me: ObjRef) -> Result<Value, VmError> {
    const NATIVE: &str = "ComputeMonetaryValue";
    let Some(definition) = inventory_definition_of_for(vm, me, NATIVE)? else {
        return Ok(Value::Int(0));
    };
    // Write-free, load-free schema preflight before any hydration or evaluation.
    require_inventory_definition_class(vm, definition, NATIVE)?;
    let (monetary_prop, monetary_ty) = require_monetary_value_prop(vm, definition, NATIVE)?;
    let currency_prop = require_form_of_currency_prop(vm, definition, NATIVE)?;

    let before = write_marks(vm);
    let hydrated = hydrate_if_unloaded(vm, definition).map_err(|e| mark_partial_not_yet(vm, before, e))?;
    checked_skip(vm, definition, monetary_prop, "MonetaryValue", NATIVE)
        .map_err(|e| mark_partial_not_yet(vm, before, e))?;
    let raw = vm
        .space
        .read(definition, PropAddr::scalar(monetary_prop))?
        .clone();
    match raw.as_struct() {
        Some(s) if s.ty == monetary_ty => {}
        Some(s) => {
            return Err(bad(
                NATIVE,
                format!("MonetaryValue holds struct {:?}, expected {monetary_ty:?}", s.ty),
            ));
        }
        None => {
            return Err(bad(
                NATIVE,
                format!("MonetaryValue holds {}, expected a struct", raw.kind_name()),
            ));
        }
    }
    let init = ow_attr::eval::init_data(&vm.space, &raw)?;
    // Evaluate MonetaryValue before checking FormOfCurrency so any attribute-evaluator NotYet surfaces even when
    // FormOfCurrency >= 13. Context is the inventory itself (NATIVE_INVENTORY_VALUE.md section 3).
    // Note: `evaluate_init` does not wrap itself in `ow_attr::eval::tracked`, so a `NotYet` raised before `fold`
    // (for example an unregistered context resolver or slotless initialization definition) after `definition` was
    // hydrated or an earlier operand mutated state is marked with `after_partial_writes` here.
    let sys = vm.attrs.clone();
    let eval_res = {
        let mut cx = EvalCx::new(&mut *vm);
        if hydrated {
            cx.note_writes();
        }
        sys.evaluate_init(&init, Some(me), None, &mut cx)
    };
    let value = eval_res.map_err(|e| mark_partial_not_yet(vm, before, e.into()))?;
    let truncated = truncate_monetary_float(value);

    // Re-read current inventory definition after evaluation (defaulting to byte 0 if it became None).
    let currency = match inventory_definition_of_for(vm, me, NATIVE).map_err(|e| mark_partial_not_yet(vm, before, e))? {
        None => 0u8,
        Some(cur_def) => {
            let prop = if cur_def == definition {
                currency_prop
            } else {
                require_inventory_definition_class(vm, cur_def, NATIVE)
                    .map_err(|e| mark_partial_not_yet(vm, before, e))?;
                let p = require_form_of_currency_prop(vm, cur_def, NATIVE)?;
                let _ = hydrate_if_unloaded(vm, cur_def).map_err(|e| mark_partial_not_yet(vm, before, e))?;
                p
            };
            checked_skip(vm, cur_def, prop, "FormOfCurrency", NATIVE)
                .map_err(|e| mark_partial_not_yet(vm, before, e))?;
            match vm.space.read(cur_def, PropAddr::scalar(prop))? {
                Value::Byte(b) => *b,
                other => {
                    return Err(bad(
                        NATIVE,
                        format!("FormOfCurrency holds {}", other.kind_name()),
                    ));
                }
            }
        }
    };
    Ok(Value::Int(capped_currency_amount(currency, truncated)))
}

/// Definition-side `GetInventorySpaceRequirement()` rule (`NATIVE_INVENTORY_DEFINITION_GAPS.md` section 4,
/// UNVERIFIED):
/// - `WillowGame.MissionItemDefinition` (or descendant) -> `0` (zero hydration/writes);
/// - `WillowGame.UsableItemDefinition` (or non-`MissionItemDefinition` descendant, including
///   `WillowGame.UsableCustomizationItemDefinition`) -> preflight scalar bool `bPlayerUseItemOnPickup` and
///   `bAIUseItemOnPickup` before hydrating if unloaded, returning `0` iff either is true else `1`;
/// - any other `Engine.WillowInventoryDefinition` -> `1` (zero hydration/writes).
pub fn definition_space_requirement_of(
    vm: &mut Vm,
    definition: ObjRef,
) -> Result<i32, VmError> {
    definition_space_requirement_of_for(vm, definition, "GetInventorySpaceRequirement")
}

fn definition_space_requirement_of_for(
    vm: &mut Vm,
    definition: ObjRef,
    native: &str,
) -> Result<i32, VmError> {
    require_inventory_definition_class(vm, definition, native)?;
    let class = vm.space.heap.get(definition)?.class;
    let classes = &vm.space.classes;
    // MissionItemDefinition extends UsableItemDefinition in WillowGame.upk, so check MissionItemDefinition first.
    if classes
        .by_path(MISSION_ITEM_DEFINITION)
        .is_some_and(|m| classes.is_child_of(class, m))
    {
        return Ok(0);
    }
    if classes
        .by_path(USABLE_ITEM_DEFINITION)
        .is_some_and(|u| classes.is_child_of(class, u))
    {
        // Schema preflight before any hydration.
        let p_player = require_scalar_bool_prop(vm, definition, "bPlayerUseItemOnPickup", native)?;
        let p_ai = require_scalar_bool_prop(vm, definition, "bAIUseItemOnPickup", native)?;
        let before = write_marks(vm);
        let _ = hydrate_if_unloaded(vm, definition).map_err(|e| mark_partial_not_yet(vm, before, e))?;
        checked_skip(vm, definition, p_player, "bPlayerUseItemOnPickup", native)
            .map_err(|e| mark_partial_not_yet(vm, before, e))?;
        let player_use = match vm.space.read(definition, PropAddr::scalar(p_player))? {
            Value::Bool(b) => *b,
            other => {
                return Err(bad(
                    native,
                    format!("bPlayerUseItemOnPickup holds {}", other.kind_name()),
                ));
            }
        };
        checked_skip(vm, definition, p_ai, "bAIUseItemOnPickup", native)
            .map_err(|e| mark_partial_not_yet(vm, before, e))?;
        let ai_use = match vm.space.read(definition, PropAddr::scalar(p_ai))? {
            Value::Bool(b) => *b,
            other => {
                return Err(bad(
                    native,
                    format!("bAIUseItemOnPickup holds {}", other.kind_name()),
                ));
            }
        };
        return Ok(if player_use || ai_use { 0 } else { 1 });
    }
    Ok(1)
}

/// Inventory-side `GetInventorySpaceRequirement()` (`NATIVE_INVENTORY_DEFINITION_GAPS.md` section 4, UNVERIFIED):
/// null definition yields `1` with zero hydration/writes; otherwise delegates to [`definition_space_requirement_of`].
pub fn space_requirement_of(vm: &mut Vm, me: ObjRef) -> Result<i32, VmError> {
    const NATIVE: &str = "GetInventorySpaceRequirement";
    let Some(definition) = inventory_definition_of_for(vm, me, NATIVE)? else {
        return Ok(1);
    };
    definition_space_requirement_of_for(vm, definition, NATIVE)
}

fn get_inventory_space_requirement(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let me = this(c, "GetInventorySpaceRequirement")?;
    space_requirement_of(c.vm, me).map(Value::Int)
}

fn definition_get_inventory_space_requirement(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const NATIVE: &str = "GetInventorySpaceRequirement";
    let def = c
        .this
        .ok_or_else(|| bad(NATIVE, "called without an inventory definition"))?;
    definition_space_requirement_of_for(c.vm, def, NATIVE).map(Value::Int)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod get_definition_tests;

#[cfg(test)]
mod space_requirement_tests;
