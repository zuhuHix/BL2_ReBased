//! Owner: lane IMPL-INIT-ATTRIBUTE-SLOTS (decision 2026-11-19-82), closed by lane IMPL-INVENTORY-EQUIP-AND-ANIM-TREE
//! from `NATIVE_INVENTORY_EQUIP_AND_ANIM_TREE.md` section 3 (clean room; Hub rulings R1 and R2 applied).
//! `WillowInventory.InitializeAttributeSlots(bool bIncludeNameParts)` and `InitializeAttributeSlotsForNameParts()`.
//! Every rule is **UNVERIFIED in the running game.**
//!
//! **Class coverage (section 3.1):** all 15 cooked `WillowInventory` classes are handled:
//! - Base (`Engine.WillowInventory`, `Engine.Weapon`): `GetInventoryDefinition()` returns `None` -> `VmError::Script`
//!   before any write (Hub ruling R1).
//! - Weapons (4: `WillowWeapon`, `WillowBuzzaxeWeapon`, `WillowTurretWeapon`, `WillowVehicleWeapon`):
//!   `DefinitionData.WeaponTypeDefinition`, 9 weapon parts + 2 weapon name parts, base runtime skill (`BaseRange =
//!   1e9`, `ATTRSLOTEFFECTMODE_Default` keeps `SkillDefinition` class defaults).
//! - Non-usable items (6: `WillowItem`, `WillowEquipAbleItem`, `WillowShield`, `WillowClassMod`, `WillowGrenadeMod`,
//!   `WillowArtifact`): `DefinitionData.ItemDefinition`, 9 item parts + 2 item name parts, `WillowItem` runtime skill
//!   override (`ATTRSLOTEFFECTMODE_Default` sets `DurationType = DURATION_Infinite (0)`).
//! - Usable items (3: `WillowUsableItem`, `WillowMissionItem`, `WillowUsableCustomizationItem`):
//!   `DefinitionData.ItemDefinition`, 9 item parts + 2 item name parts, `WillowUsableItem` runtime skill override
//!   (`ATTRSLOTEFFECTMODE_Default` sets `DurationType = DURATION_Timed (1)`, `InitialDuration = 0.0`).
//!
//! **Exact rules in `ParityMode::Off`:**
//! - **Null definition (Hub ruling R1):** `GetInventoryDefinition() == None` returns `VmError::Script` before any
//!   write (retiring `IAS-NO-DEFINITION` `NotRead`).
//! - **Evaluation contexts (section 3.3):** `AttributeSlotBaseGrade`, `BaseModifierValue`, `PerGradeUpgrade`, and
//!   `AttributeSlotEffectSkillDuration` all evaluate with `(context = item, second_context = None)` under
//!   `ow_attr::eval::load_free`. During the value pass, `TempStatModifier` is updated (stack emptied, value and base
//!   set to `float(EffectGrade)`, zero attribute-change notifications) strictly before `BaseModifierValue` and
//!   `PerGradeUpgrade` evaluate.
//! - **Unpacked or duplicate slots (section 3.4):** write destination `dest` starts at `K`, the count of **distinct**
//!   activated `SlotName`s in `AttributeSlots[0..limit]`, overwriting `AttributeSlots[dest]` up to `limit` in
//!   first-found order with `MaximumGrade` then `MinimumGrade` clamping. Name-part seeding overwrites duplicate keys
//!   in ascending index order so the **highest-index** activated slot is upgraded in place without re-clamping.
//! - **Rounding and integer wrap (Hub ruling R2, section 3.5):** [`round_base_grade`] computes `2.0 * x + 0.5` in
//!   double precision rounded to `f32`, converts via x86 round-ties-to-even (`-2147483648` for NaN/Inf/out-of-range),
//!   and shifts right by 1 (`-1073741824` for integer-indefinite). Grade additions and `EffectGrade - 1` wrap in
//!   signed 32-bit two's-complement arithmetic.
//! - **Runtime `SkillDefinition` factory (section 3.6):** on `ROLE_Authority` with `AttributeSlotEffectMode != 2`,
//!   activated slots with `bExternalSlot && bRunEffectsAsSkill` construct a fresh transient (`Origin::Runtime`)
//!   `WillowGame.SkillDefinition` outered to `item` with `NameId::NONE`, `BaseRange = 1_000_000_000.0`, the tier's
//!   `DurationType`/`InitialDuration`, and populated `SkillEffectDefinitions`, written to
//!   `item.RuntimeAttributeSlotSkill` at commit time (each value pass constructs a fresh skill).
//!
//! **Only in `ParityMode::Off`.** `ParityMode::Reference` binds nothing (unchanged).

use std::rc::Rc;

use ow_attr::api::{EvalCx, InitData};
use ow_core::ParityMode;
use ow_core::notyet::NotYet;
use ow_object::heap::Origin;
use ow_object::ids::{ClassId, NameId, ObjRef, PropAddr, PropId, StructId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, NativeFn, Vm};
use ow_vm::error::VmError;

use super::natives::{ITEM_ALL_PARTS, WEAPON_ALL_PARTS, clamped_slot_max};
use super::{bad, field, object_of, read, required};

/// The original slots record.
pub const RECORD: &str = "NATIVE_INIT_ATTRIBUTE_SLOTS.md";
/// The updated clean-room record closing all remaining slot gaps.
pub const RECORD_GAPS: &str = "docs/verification/NATIVE_INVENTORY_EQUIP_AND_ANIM_TREE.md";

/// The native keys [`register`] binds in Off.
pub const INIT_SLOTS: &str = "WillowInventory.InitializeAttributeSlots(bool)";
pub const INIT_NAME_PART_SLOTS: &str = "WillowInventory.InitializeAttributeSlotsForNameParts()";

const SKILL_CLASS: &str = "WillowGame.SkillDefinition";
const SKILL_BASE_RANGE: f32 = 1_000_000_000.0;
const ATTRSLOTEFFECTMODE_DEFAULT: u8 = 0;
const ATTRSLOTEFFECTMODE_TIMED: u8 = 1;
const ATTRSLOTEFFECTMODE_CUSTOM: u8 = 2;
const DURATION_INFINITE: u8 = 0;
const DURATION_TIMED: u8 = 1;
const TARGET_NONE: u8 = 0;
const TARGET_ALLIES: u8 = 2;

/// The fields a new record copies from its `AttributeSlotEffectData` entry as they are (section 3 step 3).
const COPIED: [&str; 14] = [
    "SlotName",
    "bExternalSlot",
    "bRunEffectsAsSkill",
    "bIncludeAlliesAsTarget",
    "bEnforceMinimumGrade",
    "bEnforceMaximumGrade",
    "MinimumGrade",
    "MaximumGrade",
    "TargetInstanceDataName",
    "AttributeToModify",
    "ConstraintAttribute",
    "ModifierType",
    "BaseModifierValue",
    "PerGradeUpgrade",
];

/// Which of the three cooked runtime-skill factory tiers applies (`NATIVE_INVENTORY_EQUIP_AND_ANIM_TREE.md` s3.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SkillKind {
    Base,
    Item,
    UsableItem,
}

/// One class group's lists and runtime-skill tier.
struct Lists {
    definition: &'static str,
    slots: &'static [&'static str; 11],
    skill: SkillKind,
}

/// Native x86 `cvtss2si` (round-ties-to-even) producing `-2147483648` (`i32::MIN`) for NaN, infinities, or values
/// whose rounded result lies outside `[-2^31, 2^31 - 1]` (`NATIVE_INVENTORY_EQUIP_AND_ANIM_TREE.md` s3.5 & s5.5, Hub
/// ruling R2; UNVERIFIED in game).
pub(crate) fn x86_cvtss2si(y: f32) -> i32 {
    let r = f64::from(y).round_ties_even();
    if !r.is_finite() || r < f64::from(i32::MIN) || r > f64::from(i32::MAX) {
        i32::MIN
    } else {
        r as i32
    }
}

/// The base grade's rounding (`NATIVE_INVENTORY_EQUIP_AND_ANIM_TREE.md` section 3.5, Hub ruling R2; UNVERIFIED in
/// game): `2.0 * x + 0.5` in double precision rounded to single precision, converted via [`x86_cvtss2si`], then
/// arithmetically shifted right by 1 (`-1073741824` for integer-indefinite).
pub fn round_base_grade(x: f32, _what: &str) -> Result<i32, VmError> {
    let y = (2.0_f64 * f64::from(x) + 0.5_f64) as f32;
    Ok(x86_cvtss2si(y) >> 1)
}

/// The class rule for `item` across all 15 cooked `WillowInventory` classes (`NATIVE_INVENTORY_EQUIP_AND_ANIM_TREE.md`
/// section 3.1). Base `Engine.WillowInventory` and `Engine.Weapon` return `None` from `GetInventoryDefinition()` and
/// therefore hit Hub ruling R1 (`VmError::Script`).
fn lists_of(vm: &Vm, item: ObjRef, what: &str) -> Result<Lists, VmError> {
    let class = vm.space.heap.get(item)?.class;
    // Check most-specific subclasses first (WillowUsableItem descends from WillowItem).
    for (path, definition, slots, skill) in [
        ("WillowGame.WillowWeapon", "WeaponTypeDefinition", &WEAPON_ALL_PARTS, SkillKind::Base),
        ("WillowGame.WillowUsableItem", "ItemDefinition", &ITEM_ALL_PARTS, SkillKind::UsableItem),
        ("WillowGame.WillowItem", "ItemDefinition", &ITEM_ALL_PARTS, SkillKind::Item),
    ] {
        if let Some(c) = vm.space.classes.by_path(path)
            && vm.space.classes.is_child_of(class, c)
        {
            return Ok(Lists { definition, slots, skill });
        }
    }
    for base_path in ["Engine.WillowInventory", "WillowGame.WillowInventory"] {
        if let Some(inv) = vm.space.classes.by_path(base_path)
            && vm.space.classes.is_child_of(class, inv)
        {
            return Err(bad(
                what,
                format!(
                    "IAS-NO-DEFINITION: {} inherits base GetInventoryDefinition returning None",
                    ow_attr::eval::class_path(&vm.space, item)
                ),
            ));
        }
    }
    Err(bad(
        what,
        format!("{} is not a WillowInventory", ow_attr::eval::class_path(&vm.space, item)),
    ))
}

/// A struct value's field `name` set to `v` (declared, else a data error).
fn set_field(vm: &Vm, s: &mut Value, name: &str, v: Value, what: &str) -> Result<(), VmError> {
    let ty = s
        .as_struct()
        .ok_or_else(|| bad(what, format!("expected a struct for field {name}, found {}", s.kind_name())))?
        .ty;
    let (at, decl) = vm
        .space
        .names
        .find(name)
        .and_then(|id| vm.space.classes.struct_layout(ty)?.field(id))
        .ok_or_else(|| bad(what, format!("the struct declares no {name}")))?;
    if decl.array_dim != 1 {
        return Err(bad(what, format!("struct field {name} is not scalar (array_dim {})", decl.array_dim)));
    }
    let fields = &mut s.struct_mut().ok_or_else(|| bad(what, "not a struct"))?.fields;
    let slot = fields
        .get_mut(usize::try_from(at).map_err(|_| bad(what, "a field index past the platform's range"))?)
        .ok_or_else(|| bad(what, format!("field {name} is past the struct's value")))?;
    *slot = v;
    Ok(())
}

fn flag(vm: &Vm, s: &Value, name: &str, what: &str) -> Result<bool, VmError> {
    match field(vm, s, name)? {
        Value::Bool(b) => Ok(b),
        other => Err(bad(what, format!("{name} holds {}, not a bool", other.kind_name()))),
    }
}

fn int_field(vm: &Vm, s: &Value, name: &str, what: &str) -> Result<i32, VmError> {
    match field(vm, s, name)? {
        Value::Int(i) => Ok(i),
        other => Err(bad(what, format!("{name} holds {}, not an int", other.kind_name()))),
    }
}

fn byte_field(vm: &Vm, s: &Value, name: &str, what: &str) -> Result<u8, VmError> {
    match field(vm, s, name)? {
        Value::Byte(b) => Ok(b),
        other => Err(bad(what, format!("{name} holds {}, not a byte", other.kind_name()))),
    }
}

fn name_field(vm: &Vm, s: &Value, what: &str) -> Result<Value, VmError> {
    match field(vm, s, "SlotName")? {
        n @ Value::Name(_) => Ok(n),
        other => Err(bad(what, format!("SlotName holds {}, not a name", other.kind_name()))),
    }
}

/// The elements of an array property `name` of `holder`; none when the class declares no such property.
fn list(vm: &Vm, holder: ObjRef, name: &str) -> Result<Vec<Value>, VmError> {
    match read(vm, holder, name)? {
        Some(v) => Ok(ow_attr::eval::elements(name, &v)?.to_vec()),
        None => Ok(Vec::new()),
    }
}

/// Whether init data reads nothing but its constants.
fn context_free(data: &InitData) -> bool {
    data.base_value_attribute.is_none() && data.initialization_definition.is_none()
}

/// Evaluates `AttributeInitializationData` `v` with `(context = Some(item), override_source = None)` under
/// `ow_attr::eval::load_free` so planning never triggers a lazy definition load (`NATIVE_INVENTORY_EQUIP_AND_ANIM_TREE.md`
/// section 3.3).
fn evaluate(vm: &mut Vm, v: &Value, item: ObjRef, what: &'static str) -> Result<f32, VmError> {
    let data = ow_attr::eval::init_data(&vm.space, v)?;
    if context_free(&data) {
        return Ok(data.base_value_constant * data.base_value_scale_constant);
    }
    let attrs = vm.attrs.clone();
    ow_attr::eval::load_free(what, || {
        attrs
            .evaluate_init(&data, Some(item), None, &mut EvalCx::new(vm))
            .map_err(VmError::from)
    })
}

/// Evaluates an `AttributeInitializationData` value with `(item, None)` against the planned `TempStatModifier` state
/// (`value = base = grade`, empty stack, zero notifications), restoring `TempStatModifier` immediately afterwards so
/// planning leaves the heap unmodified on any error.
fn evaluate_at_grade(
    vm: &mut Vm,
    item: ObjRef,
    grade: f32,
    v: &Value,
    what: &'static str,
) -> Result<f32, VmError> {
    let data = ow_attr::eval::init_data(&vm.space, v)?;
    if context_free(&data) {
        return Ok(data.base_value_constant * data.base_value_scale_constant);
    }
    let c = stat_companions(vm, item, what)?;
    let orig_val = vm.space.read(item, PropAddr::scalar(c.value))?.clone();
    let orig_base = vm.space.read(item, PropAddr::scalar(c.base))?.clone();
    let orig_stack = vm.space.read(item, PropAddr::scalar(c.stack))?.clone();
    *vm.space.slot_mut(item, PropAddr::scalar(c.value))? = Value::Float(grade);
    *vm.space.slot_mut(item, PropAddr::scalar(c.base))? = Value::Float(grade);
    *vm.space.slot_mut(item, PropAddr::scalar(c.stack))? = Value::array(Vec::new());
    let attrs = vm.attrs.clone();
    let res = ow_attr::eval::load_free(what, || {
        attrs
            .evaluate_init(&data, Some(item), None, &mut EvalCx::new(vm))
            .map_err(VmError::from)
    });
    // Always restore original TempStatModifier slots (slot_mut does not move committed_writes).
    *vm.space.slot_mut(item, PropAddr::scalar(c.value))? = orig_val;
    *vm.space.slot_mut(item, PropAddr::scalar(c.base))? = orig_base;
    *vm.space.slot_mut(item, PropAddr::scalar(c.stack))? = orig_stack;
    res
}

/// Evaluates slot `BaseModifierValue` and `PerGradeUpgrade` with `(item, None)` against the planned `TempStatModifier`
/// state (`value = base = grade as f32`, empty stack, zero notifications), restoring `TempStatModifier` immediately
/// afterwards so planning leaves the heap unmodified on any error.
fn evaluate_slot_pair(
    vm: &mut Vm,
    item: ObjRef,
    grade: f32,
    base_v: &Value,
    per_v: &Value,
    what: &'static str,
) -> Result<(f32, f32), VmError> {
    let base_data = ow_attr::eval::init_data(&vm.space, base_v)?;
    let per_data = ow_attr::eval::init_data(&vm.space, per_v)?;
    if context_free(&base_data) && context_free(&per_data) {
        return Ok((
            base_data.base_value_constant * base_data.base_value_scale_constant,
            per_data.base_value_constant * per_data.base_value_scale_constant,
        ));
    }
    let c = stat_companions(vm, item, what)?;
    let orig_val = vm.space.read(item, PropAddr::scalar(c.value))?.clone();
    let orig_base = vm.space.read(item, PropAddr::scalar(c.base))?.clone();
    let orig_stack = vm.space.read(item, PropAddr::scalar(c.stack))?.clone();
    *vm.space.slot_mut(item, PropAddr::scalar(c.value))? = Value::Float(grade);
    *vm.space.slot_mut(item, PropAddr::scalar(c.base))? = Value::Float(grade);
    *vm.space.slot_mut(item, PropAddr::scalar(c.stack))? = Value::array(Vec::new());
    let attrs = vm.attrs.clone();
    let res = ow_attr::eval::load_free(what, || -> Result<(f32, f32), VmError> {
        let b = if context_free(&base_data) {
            base_data.base_value_constant * base_data.base_value_scale_constant
        } else {
            attrs.evaluate_init(&base_data, Some(item), None, &mut EvalCx::new(vm))?
        };
        let p = if context_free(&per_data) {
            per_data.base_value_constant * per_data.base_value_scale_constant
        } else {
            attrs.evaluate_init(&per_data, Some(item), None, &mut EvalCx::new(vm))?
        };
        Ok((b, p))
    });
    // Always restore original TempStatModifier slots (slot_mut does not move committed_writes).
    *vm.space.slot_mut(item, PropAddr::scalar(c.value))? = orig_val;
    *vm.space.slot_mut(item, PropAddr::scalar(c.base))? = orig_base;
    *vm.space.slot_mut(item, PropAddr::scalar(c.stack))? = orig_stack;
    res
}

/// The plan's definitions must already be loaded (hub ruling, review r3 of #468: a lazy definition load is a write, so
/// a plan may only read definitions that are loaded). An unloaded store handle is a named `NotYet`, decided before any
/// write, and the store is left as it was.
fn require_loaded(vm: &Vm, o: ObjRef, what: &str) -> Result<(), VmError> {
    let entry = vm.space.heap.get(o)?;
    let slotless = vm
        .space
        .classes
        .get_layout(entry.class)
        .is_none_or(|l| !l.is_defined() || (l.slot_count() > 0 && entry.slots.is_empty()));
    if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || slotless {
        return Err(NotYet::not_ported(
            format!(
                "{what}: the definition {o:?} of class {} is not loaded; loading it in the plan would be a write before the plan's refusals (hub ruling: a lazy definition load is a write)",
                ow_attr::eval::class_path(&vm.space, o)
            ),
            RECORD,
        )
        .into());
    }
    Ok(())
}

/// One record of the working set: its value and, in the name-part pass, the item slot it stands for.
struct Rec {
    value: Value,
    in_place: Option<usize>,
}

/// Planned `RF_Transient` runtime `SkillDefinition` constructed during commit (`NATIVE_INVENTORY_EQUIP_AND_ANIM_TREE.md`
/// section 3.6).
struct PlannedSkill {
    skill_class: ClassId,
    base_range_prop: PropId,
    duration_type_prop: PropId,
    initial_duration_prop: PropId,
    effects_prop: PropId,
    runtime_skill_prop: PropId,
    /// `Some((duration_type, optional_initial_duration))` when this tier/mode overrides class defaults.
    duration: Option<(u8, Option<f32>)>,
    effects: Vec<Value>,
}

/// One raw slot effect queued during `value_pass` before building the `SkillEffectData` structs.
struct QueuedSkillEffect {
    attribute_to_modify: Option<ObjRef>,
    include_allies: bool,
    target_instance_data_name: Value,
    modifier_type: u8,
    constraint_attribute: Option<ObjRef>,
    computed: f32,
}

/// What one call reads, and the copies it changes in memory.
struct State {
    item: ObjRef,
    what: &'static str,
    definition: ObjRef,
    data: Value,
    lists: Lists,
    parts: Option<Vec<ObjRef>>,
    names: Option<Vec<ObjRef>>,
    slots: Vec<Value>,
    slot_ty: StructId,
    slots_prop: PropId,
    limit: usize,
    value_inputs: Option<ValueInputs>,
    ops: Vec<Op>,
    base_grade: Option<i32>,
}

/// The declared static array `name` of `item`: its property, element kind and every element.
fn static_array(vm: &Vm, item: ObjRef, name: &str, what: &str) -> Result<(PropId, PropKind, Vec<Value>), VmError> {
    let class = vm.space.heap.get(item)?.class;
    let declared = |m: &str| bad(what, format!("{} {m}", ow_attr::eval::class_path(&vm.space, item)));
    let p = vm.space.prop(class, name).ok_or_else(|| declared(&format!("declares no {name}")))?;
    let decl = vm.space.classes.decl(p).ok_or_else(|| declared(&format!("has no declaration for {name}")))?;
    let dim = u32::try_from(decl.array_dim).map_err(|_| declared(&format!("declares {name} with a negative dimension")))?;
    if vm.parity == ParityMode::Off && vm.defs.is_skipped_or_inherited(&vm.space, item, p) {
        return Err(NotYet::not_read(
            format!("{what}: {}.{name} was skipped when decoded", ow_attr::eval::class_path(&vm.space, item)),
            RECORD_GAPS,
        )
        .into());
    }
    let kind = decl.kind.clone();
    let values = (0..dim)
        .map(|i| Ok(vm.space.read(item, PropAddr::element(p, i))?.clone()))
        .collect::<Result<Vec<_>, VmError>>()?;
    Ok((p, kind, values))
}

/// What the value pass reads: the replicated values, the authority, and the destinations of its writes.
struct ValueInputs {
    replicated: Vec<f32>,
    replicated_prop: PropId,
    authority: bool,
}

/// Whether `item`'s `Role` is the `ROLE_Authority` entry of the enum its declaration names.
pub(crate) fn is_authority(vm: &Vm, item: ObjRef, what: &str) -> Result<bool, VmError> {
    let class = vm.space.heap.get(item)?.class;
    let p = vm
        .space
        .prop(class, "Role")
        .ok_or_else(|| bad(what, format!("{} declares no Role", ow_attr::eval::class_path(&vm.space, item))))?;
    let decl = vm.space.classes.decl(p).ok_or_else(|| bad(what, "Role has no declaration"))?;
    if decl.array_dim != 1 {
        return Err(bad(what, format!("Role is not scalar (array_dim {})", decl.array_dim)));
    }
    let authority = match &decl.kind {
        PropKind::Byte { enum_: Some(e) } => vm
            .space
            .classes
            .enum_layout(*e)
            .and_then(|l| vm.space.names.find("ROLE_Authority").and_then(|n| l.index_of(n))),
        _ => return Err(bad(what, "Role is not declared as an enum byte")),
    }
    .ok_or_else(|| bad(what, "Role's enum has no ROLE_Authority"))?;
    if vm.parity == ParityMode::Off && vm.defs.is_skipped_or_inherited(&vm.space, item, p) {
        return Err(NotYet::not_read(
            format!("{what}: {}.Role was skipped when decoded", ow_attr::eval::class_path(&vm.space, item)),
            RECORD_GAPS,
        )
        .into());
    }
    match vm.space.read(item, PropAddr::scalar(p))? {
        Value::Byte(b) => Ok(usize::from(*b) == authority),
        other => Err(bad(what, format!("Role holds {}, not a byte", other.kind_name()))),
    }
}

fn scalar_prop_of(
    vm: &Vm,
    class: ClassId,
    name: &str,
    ok: impl FnOnce(&PropKind) -> bool,
    want: &str,
    what: &str,
) -> Result<PropId, VmError> {
    let cname = vm
        .space
        .classes
        .get_layout(class)
        .map(|l| l.path().as_str().to_string())
        .unwrap_or_default();
    let p = vm
        .space
        .prop(class, name)
        .ok_or_else(|| bad(what, format!("{cname} declares no {name}")))?;
    let decl = vm
        .space
        .classes
        .decl(p)
        .ok_or_else(|| bad(what, format!("{cname}.{name} has no declaration")))?;
    if decl.array_dim != 1 || !ok(&decl.kind) {
        return Err(bad(
            what,
            format!("{cname}.{name} is {:?} (array_dim {}), not {want}", decl.kind, decl.array_dim),
        ));
    }
    Ok(p)
}

impl State {
    fn read(vm: &Vm, item: ObjRef, what: &'static str) -> Result<State, VmError> {
        let lists = lists_of(vm, item, what)?;
        let data = required(vm, item, "DefinitionData", what)?;
        let Some(definition) = object_of(&field(vm, &data, lists.definition)?, what)? else {
            // Hub ruling R1 (NATIVE_INVENTORY_EQUIP_AND_ANIM_TREE.md section 3.2): unguarded null dereference in
            // native -> VmError::Script before any write.
            return Err(bad(
                what,
                format!("IAS-NO-DEFINITION: item has no {}", lists.definition),
            ));
        };
        require_loaded(vm, definition, what)?;
        let stored = match required(vm, definition, "AttributeSlotMaxActivated", what)? {
            Value::Int(i) => i,
            other => return Err(bad(what, format!("AttributeSlotMaxActivated holds {}, not an int", other.kind_name()))),
        };
        let (slots_prop, kind, slots) = static_array(vm, item, "AttributeSlots", what)?;
        let PropKind::Struct(slot_ty) = kind else {
            return Err(bad(what, "AttributeSlots is not declared as slot structs"));
        };
        let limit = usize::try_from(clamped_slot_max(stored)).unwrap_or(0).min(slots.len());
        Ok(State {
            item,
            what,
            definition,
            data,
            lists,
            parts: None,
            names: None,
            slots,
            slot_ty,
            slots_prop,
            limit,
            value_inputs: None,
            ops: Vec::new(),
            base_grade: None,
        })
    }

    fn holders(&self, vm: &Vm, range: std::ops::Range<usize>) -> Result<Vec<ObjRef>, VmError> {
        let mut out = Vec::new();
        for slot in &self.lists.slots[range] {
            if let Some(p) = object_of(&field(vm, &self.data, slot)?, self.what)? {
                out.push(p);
            }
        }
        Ok(out)
    }

    fn parts(&mut self, vm: &Vm) -> Result<Vec<ObjRef>, VmError> {
        if self.parts.is_none() {
            self.parts = Some(self.holders(vm, 0..9)?);
        }
        Ok(self.parts.clone().unwrap_or_default())
    }

    fn names(&mut self, vm: &Vm) -> Result<Vec<ObjRef>, VmError> {
        if self.names.is_none() {
            self.names = Some(self.holders(vm, 9..11)?);
        }
        Ok(self.names.clone().unwrap_or_default())
    }

    fn value_inputs(&mut self, vm: &Vm) -> Result<&ValueInputs, VmError> {
        if self.value_inputs.is_none() {
            let what = self.what;
            let (replicated_prop, kind, values) = static_array(vm, self.item, "ReplicatedAttributeSlotModifierValues", what)?;
            if !matches!(kind, PropKind::Float) || values.len() < self.limit {
                return Err(bad(what, "ReplicatedAttributeSlotModifierValues is not a float array of at least the slot limit"));
            }
            let replicated = values
                .iter()
                .map(|v| match v {
                    Value::Float(f) => Ok(*f),
                    other => Err(bad(what, format!("a replicated value holds {}", other.kind_name()))),
                })
                .collect::<Result<Vec<_>, _>>()?;
            let authority = is_authority(vm, self.item, what)?;
            if authority {
                stat_companions(vm, self.item, what)?;
                if read(vm, self.item, "bNetDirty")?.is_none() {
                    return Err(bad(what, "the item declares no bNetDirty"));
                }
            }
            self.value_inputs = Some(ValueInputs { replicated, replicated_prop, authority });
        }
        self.value_inputs.as_ref().ok_or_else(|| bad(self.what, "the value pass's inputs are missing"))
    }

    fn new_record(&mut self, vm: &Vm, name: &Value) -> Result<Option<Value>, VmError> {
        let what = self.what;
        let parts = self.parts(vm)?;
        for (k, holder) in std::iter::once(self.definition).chain(parts).enumerate() {
            if k > 0 {
                require_loaded(vm, holder, what)?;
            }
            for entry in list(vm, holder, "AttributeSlotEffects")? {
                if name_field(vm, &entry, what)? != *name {
                    continue;
                }
                let mut rec = vm.space.classes.struct_defaults(self.slot_ty).map_err(|e| bad(what, e.to_string()))?;
                for f in COPIED {
                    set_field(vm, &mut rec, f, field(vm, &entry, f)?, what)?;
                }
                set_field(vm, &mut rec, "bIncludeInModifierText", field(vm, &entry, "bIncludeInFunStats")?, what)?;
                set_field(vm, &mut rec, "bActivated", Value::Bool(false), what)?;
                set_field(vm, &mut rec, "EffectGrade", Value::Int(0), what)?;
                set_field(vm, &mut rec, "ComputedModifierValue", Value::Float(0.0), what)?;
                return Ok(Some(rec));
            }
        }
        Ok(None)
    }

    /// Applies `holders`' `AttributeSlotUpgrades` to `working`, in order (sections 3.3 and 3.5, Hub ruling R2:
    /// wrapping 32-bit signed integer arithmetic).
    fn upgrade(&mut self, vm: &mut Vm, holders: &[ObjRef], working: &mut Vec<Rec>) -> Result<(), VmError> {
        let what = self.what;
        for &holder in holders {
            require_loaded(vm, holder, what)?;
            for entry in list(vm, holder, "AttributeSlotUpgrades")? {
                let name = name_field(vm, &entry, what)?;
                let mut at = None;
                for (i, r) in working.iter().enumerate() {
                    if name_field(vm, &r.value, what)? == name {
                        at = Some(i);
                        break;
                    }
                }
                let i = match at {
                    Some(i) => i,
                    None => match self.new_record(vm, &name)? {
                        Some(value) => {
                            working.push(Rec { value, in_place: None });
                            working.len() - 1
                        }
                        None => continue,
                    },
                };
                let mut grade = int_field(vm, &working[i].value, "EffectGrade", what)?;
                if !flag(vm, &working[i].value, "bActivated", what)? && flag(vm, &entry, "bActivateSlot", what)? {
                    set_field(vm, &mut working[i].value, "bActivated", Value::Bool(true), what)?;
                    grade = grade.wrapping_add(self.base_grade(vm)?);
                }
                let increase = int_field(vm, &entry, "GradeIncrease", what)?;
                grade = grade.wrapping_add(increase);
                set_field(vm, &mut working[i].value, "EffectGrade", Value::Int(grade), what)?;
                if let Some(slot) = working[i].in_place {
                    self.ops.push(Op::Slot(slot, working[i].value.clone()));
                }
            }
        }
        Ok(())
    }

    fn base_grade(&mut self, vm: &mut Vm) -> Result<i32, VmError> {
        if let Some(g) = self.base_grade {
            return Ok(g);
        }
        let v = required(vm, self.definition, "AttributeSlotBaseGrade", self.what)?;
        let x = evaluate(vm, &v, self.item, self.what)?;
        let g = round_base_grade(x, self.what)?;
        self.base_grade = Some(g);
        Ok(g)
    }

    /// Writes `working` into the slot copies (`NATIVE_INVENTORY_EQUIP_AND_ANIM_TREE.md` section 3.4):
    /// 1. scan `AttributeSlots[0..limit]` for distinct activated `SlotName`s (count `K`);
    /// 2. set write cursor `dest = K`;
    /// 3. update in-place records (unclamped; ops already queued by `upgrade`);
    /// 4. copy each activated candidate whose `SlotName` is not already in the kept-names set to `AttributeSlots[dest]`
    ///    (overwriting whatever sits at `dest`), clamp `MaximumGrade` then `MinimumGrade`, and increment `dest` until
    ///    `dest >= limit`.
    fn write_records(&mut self, vm: &Vm, working: Vec<Rec>) -> Result<(), VmError> {
        let what = self.what;
        let mut kept_names: Vec<Value> = Vec::new();
        for s in &self.slots[..self.limit] {
            if flag(vm, s, "bActivated", what)? {
                let name = name_field(vm, s, what)?;
                if !kept_names.contains(&name) {
                    kept_names.push(name);
                }
            }
        }
        let mut dest = kept_names.len();
        let mut copies = Vec::new();
        for r in working {
            if let Some(i) = r.in_place {
                self.slots[i] = r.value;
                continue;
            }
            if !flag(vm, &r.value, "bActivated", what)? {
                continue;
            }
            let name = name_field(vm, &r.value, what)?;
            if kept_names.contains(&name) {
                continue;
            }
            kept_names.push(name);
            copies.push(r.value);
        }
        for mut rec in copies {
            if dest >= self.limit {
                break;
            }
            let mut grade = int_field(vm, &rec, "EffectGrade", what)?;
            if flag(vm, &rec, "bEnforceMaximumGrade", what)? {
                grade = grade.min(int_field(vm, &rec, "MaximumGrade", what)?);
            }
            if flag(vm, &rec, "bEnforceMinimumGrade", what)? {
                grade = grade.max(int_field(vm, &rec, "MinimumGrade", what)?);
            }
            set_field(vm, &mut rec, "EffectGrade", Value::Int(grade), what)?;
            self.ops.push(Op::Slot(dest, rec.clone()));
            self.slots[dest] = rec;
            dest += 1;
        }
        Ok(())
    }

    /// Plans the runtime `SkillDefinition` for the queued external run-as-skill effects of one `value_pass`
    /// (`NATIVE_INVENTORY_EQUIP_AND_ANIM_TREE.md` section 3.6). All reads, evaluations, and schema checks finish here
    /// before any write.
    fn plan_runtime_skill(
        &self,
        vm: &mut Vm,
        mode: u8,
        timed_duration: Option<f32>,
        queued: Vec<QueuedSkillEffect>,
    ) -> Result<PlannedSkill, VmError> {
        let what = self.what;
        let Some(skill_class) = vm
            .space
            .classes
            .by_path(SKILL_CLASS)
            .filter(|&c| vm.space.classes.get_layout(c).is_some_and(|l| l.is_defined()))
        else {
            return Err(NotYet::not_ported(
                format!("{what}: {SKILL_CLASS} is not laid out at set-up (a class load is a write)"),
                RECORD_GAPS,
            )
            .into());
        };
        let item_class = vm.space.heap.get(self.item)?.class;
        let runtime_skill_prop = scalar_prop_of(
            vm,
            item_class,
            "RuntimeAttributeSlotSkill",
            |k| matches!(k, PropKind::Object { class } if vm.space.classes.is_child_of(skill_class, *class)),
            "a scalar SkillDefinition-compatible object reference",
            what,
        )?;
        let base_range_prop = scalar_prop_of(
            vm,
            skill_class,
            "BaseRange",
            |k| matches!(k, PropKind::Float | PropKind::FloatAttribute),
            "a scalar float",
            what,
        )?;
        let duration_type_prop = scalar_prop_of(
            vm,
            skill_class,
            "DurationType",
            |k| matches!(k, PropKind::Byte { .. }),
            "a scalar byte",
            what,
        )?;
        let initial_duration_prop = scalar_prop_of(
            vm,
            skill_class,
            "InitialDuration",
            |k| matches!(k, PropKind::Float | PropKind::FloatAttribute),
            "a scalar float",
            what,
        )?;
        let effects_prop = scalar_prop_of(
            vm,
            skill_class,
            "SkillEffectDefinitions",
            |k| matches!(k, PropKind::Array(inner) if matches!(inner.as_ref(), PropKind::Struct(_))),
            "an array of SkillEffectData",
            what,
        )?;
        let effects_decl = vm
            .space
            .classes
            .decl(effects_prop)
            .ok_or_else(|| bad(what, "SkillEffectDefinitions has no declaration"))?
            .kind
            .clone();
        let eff_ty = match &effects_decl {
            PropKind::Array(inner) => match inner.as_ref() {
                PropKind::Struct(s) => *s,
                _ => return Err(bad(what, "SkillEffectDefinitions is not an array of structs")),
            },
            _ => return Err(bad(what, "SkillEffectDefinitions is not an array of structs")),
        };
        let duration = if mode == ATTRSLOTEFFECTMODE_TIMED {
            let dur = timed_duration.ok_or_else(|| bad(what, "missing evaluated AttributeSlotEffectSkillDuration"))?;
            Some((DURATION_TIMED, Some(dur)))
        } else if mode == ATTRSLOTEFFECTMODE_DEFAULT {
            match self.lists.skill {
                SkillKind::Base => None,
                SkillKind::Item => Some((DURATION_INFINITE, None)),
                SkillKind::UsableItem => Some((DURATION_TIMED, Some(0.0))),
            }
        } else {
            None
        };
        let mut effects = Vec::with_capacity(queued.len());
        for q in queued {
            let mut eff = vm
                .space
                .classes
                .struct_defaults(eff_ty)
                .map_err(|e| bad(what, e.to_string()))?;
            set_field(vm, &mut eff, "AttributeToModify", Value::Object(q.attribute_to_modify), what)?;
            set_field(vm, &mut eff, "bIncludeSelfAsTarget", Value::Bool(true), what)?;
            let target = if q.include_allies { TARGET_ALLIES } else { TARGET_NONE };
            set_field(vm, &mut eff, "EffectTarget", Value::Byte(target), what)?;
            set_field(vm, &mut eff, "TargetInstanceDataName", q.target_instance_data_name, what)?;
            set_field(vm, &mut eff, "ModifierType", Value::Byte(q.modifier_type), what)?;
            let mut bmv = field(vm, &eff, "BaseModifierValue")?;
            set_field(vm, &mut bmv, "BaseValueConstant", Value::Float(1.0), what)?;
            set_field(vm, &mut bmv, "BaseValueAttribute", Value::Object(q.constraint_attribute), what)?;
            set_field(vm, &mut bmv, "BaseValueScaleConstant", Value::Float(q.computed), what)?;
            set_field(vm, &mut eff, "BaseModifierValue", bmv, what)?;
            set_field(vm, &mut eff, "GradeToStartApplyingEffect", Value::Int(1), what)?;
            set_field(vm, &mut eff, "PerGradeUpgradeInterval", Value::Int(1), what)?;
            effects.push(eff);
        }
        vm.space
            .heap
            .check_value(&vm.space.classes, &effects_decl, &Value::array(effects.clone()))?;
        Ok(PlannedSkill {
            skill_class,
            base_range_prop,
            duration_type_prop,
            initial_duration_prop,
            effects_prop,
            runtime_skill_prop,
            duration,
            effects,
        })
    }

    /// The value pass on the copies (`NATIVE_INVENTORY_EQUIP_AND_ANIM_TREE.md` sections 3.3, 3.5, 3.6).
    fn value_pass(&mut self, vm: &mut Vm) -> Result<(), VmError> {
        let what = self.what;
        let authority = self.value_inputs(vm)?.authority;
        let mut skill_mode: Option<u8> = None;
        let mut timed_duration: Option<f32> = None;
        let mut queued_effects: Vec<QueuedSkillEffect> = Vec::new();
        for i in 0..self.limit {
            if !authority {
                let r = self.value_inputs(vm)?.replicated[i];
                set_field(vm, &mut self.slots[i], "ComputedModifierValue", Value::Float(r), what)?;
                self.ops.push(Op::Slot(i, self.slots[i].clone()));
                continue;
            }
            let slot = self.slots[i].clone();
            if !flag(vm, &slot, "bActivated", what)? {
                continue;
            }
            let grade = int_field(vm, &slot, "EffectGrade", what)?;
            // Hub ruling R2: wrapping signed 32-bit subtraction.
            let steps = grade.wrapping_sub(1);
            self.ops.push(Op::Stat(grade as f32));
            let base_v = field(vm, &slot, "BaseModifierValue")?;
            let per_v = field(vm, &slot, "PerGradeUpgrade")?;
            let (base, per) = evaluate_slot_pair(vm, self.item, grade as f32, &base_v, &per_v, what)?;
            // One single-precision multiply and one add (no fused multiply-add).
            let computed = base + (steps as f32) * per;
            set_field(vm, &mut self.slots[i], "ComputedModifierValue", Value::Float(computed), what)?;
            self.ops.push(Op::Slot(i, self.slots[i].clone()));
            if let Some(v) = self.value_inputs.as_mut() {
                v.replicated[i] = computed;
            }
            self.ops.push(Op::Replicated(i, computed));
            self.ops.push(Op::NetDirty);
            if flag(vm, &slot, "bExternalSlot", what)? && flag(vm, &slot, "bRunEffectsAsSkill", what)? {
                let mode = match skill_mode {
                    Some(m) => m,
                    None => {
                        let m = match required(vm, self.definition, "AttributeSlotEffectMode", what)? {
                            Value::Byte(b) => b,
                            other => {
                                return Err(bad(
                                    what,
                                    format!("AttributeSlotEffectMode holds {}, not a byte", other.kind_name()),
                                ));
                            }
                        };
                        skill_mode = Some(m);
                        m
                    }
                };
                if mode != ATTRSLOTEFFECTMODE_CUSTOM {
                    // Section 3.6-3.7: the runtime skill is created on the first qualifying slot, while
                    // TempStatModifier still holds that slot's EffectGrade, so AttributeSlotEffectSkillDuration
                    // evaluates against that slot's grade rather than the pre-call or final TempStatModifier.
                    if queued_effects.is_empty() && mode == ATTRSLOTEFFECTMODE_TIMED {
                        let dur_v = required(vm, self.definition, "AttributeSlotEffectSkillDuration", what)?;
                        timed_duration = Some(evaluate_at_grade(vm, self.item, grade as f32, &dur_v, what)?);
                    }
                    let target_name = match field(vm, &slot, "TargetInstanceDataName")? {
                        n @ Value::Name(_) => n,
                        other => {
                            return Err(bad(
                                what,
                                format!("TargetInstanceDataName holds {}, not a name", other.kind_name()),
                            ));
                        }
                    };
                    queued_effects.push(QueuedSkillEffect {
                        attribute_to_modify: object_of(&field(vm, &slot, "AttributeToModify")?, what)?,
                        include_allies: flag(vm, &slot, "bIncludeAlliesAsTarget", what)?,
                        target_instance_data_name: target_name,
                        modifier_type: byte_field(vm, &slot, "ModifierType", what)?,
                        constraint_attribute: object_of(&field(vm, &slot, "ConstraintAttribute")?, what)?,
                        computed,
                    });
                }
            }
        }
        if !queued_effects.is_empty() {
            let mode = skill_mode.unwrap_or(ATTRSLOTEFFECTMODE_DEFAULT);
            let planned = self.plan_runtime_skill(vm, mode, timed_duration, queued_effects)?;
            self.ops.push(Op::RuntimeSkill(planned));
        }
        Ok(())
    }

    /// The name-part pass (`NATIVE_INVENTORY_EQUIP_AND_ANIM_TREE.md` section 3.4): iterates `AttributeSlots[0..limit]`
    /// in ascending order; duplicate activated `SlotName`s overwrite in place so the highest-index activated slot is
    /// upgraded in place without re-clamping.
    fn name_part_pass(&mut self, vm: &mut Vm) -> Result<(), VmError> {
        let mut working: Vec<Rec> = Vec::new();
        for i in 0..self.limit {
            if !flag(vm, &self.slots[i], "bActivated", self.what)? {
                continue;
            }
            let name = name_field(vm, &self.slots[i], self.what)?;
            let rec = Rec { value: self.slots[i].clone(), in_place: Some(i) };
            let mut replaced = false;
            for existing in &mut working {
                if name_field(vm, &existing.value, self.what)? == name {
                    *existing = rec.clone_rec();
                    replaced = true;
                    break;
                }
            }
            if !replaced {
                working.push(rec);
            }
        }
        let names = self.names(vm)?;
        self.upgrade(vm, &names, &mut working)?;
        self.write_records(vm, working)?;
        self.value_pass(vm)
    }

    /// Checks every planned item write and skill-field write with the heap's own checks before the first write is made.
    fn check_ops(&self, vm: &Vm) -> Result<(), VmError> {
        let what = self.what;
        let check_item_write = |addr: PropAddr, v: &Value| -> Result<(), VmError> {
            let kind = &vm
                .space
                .classes
                .decl(addr.prop)
                .ok_or_else(|| bad(what, "a planned write to no declaration"))?
                .kind;
            vm.space.read(self.item, addr)?;
            vm.space.heap.check_value(&vm.space.classes, kind, v)?;
            Ok(())
        };
        for op in &self.ops {
            match op {
                Op::Slot(i, v) => check_item_write(PropAddr::element(self.slots_prop, index(*i)?), v)?,
                Op::Replicated(i, f) => {
                    let p = self
                        .value_inputs
                        .as_ref()
                        .ok_or_else(|| bad(what, "a replicated write without the value pass"))?
                        .replicated_prop;
                    check_item_write(PropAddr::element(p, index(*i)?), &Value::Float(*f))?;
                }
                Op::Stat(grade) => {
                    let c = stat_companions(vm, self.item, what)?;
                    check_item_write(PropAddr::scalar(c.value), &Value::Float(*grade))?;
                    check_item_write(PropAddr::scalar(c.base), &Value::Float(*grade))?;
                    check_item_write(PropAddr::scalar(c.stack), &Value::array(Vec::new()))?;
                }
                Op::NetDirty => {
                    let p = scalar_net_dirty_prop(vm, self.item, what)?;
                    check_item_write(PropAddr::scalar(p), &Value::Bool(true))?;
                }
                Op::RuntimeSkill(ps) => {
                    vm.space.read(self.item, PropAddr::scalar(ps.runtime_skill_prop))?;
                    let check_skill_kind = |prop: PropId, v: &Value| -> Result<(), VmError> {
                        let kind = &vm
                            .space
                            .classes
                            .decl(prop)
                            .ok_or_else(|| bad(what, "a planned skill write to no declaration"))?
                            .kind;
                        vm.space.heap.check_value(&vm.space.classes, kind, v)?;
                        Ok(())
                    };
                    check_skill_kind(ps.base_range_prop, &Value::Float(SKILL_BASE_RANGE))?;
                    if let Some((dur_type, init_dur)) = ps.duration {
                        check_skill_kind(ps.duration_type_prop, &Value::Byte(dur_type))?;
                        if let Some(d) = init_dur {
                            check_skill_kind(ps.initial_duration_prop, &Value::Float(d))?;
                        }
                    }
                    check_skill_kind(ps.effects_prop, &Value::array(ps.effects.clone()))?;
                }
            }
        }
        Ok(())
    }

    /// Commits every planned write and transient runtime `SkillDefinition` allocation in order.
    fn commit(self, vm: &mut Vm) -> Result<(), VmError> {
        // Validate everything first before mutating anything on vm.
        self.check_ops(vm)?;
        let item = self.item;
        let slots_prop = self.slots_prop;
        let replicated_prop = self.value_inputs.as_ref().map(|v| v.replicated_prop);
        let what = self.what;
        let mut wrote = false;
        for op in self.ops {
            match op {
                Op::Slot(i, v) => commit_write(vm, item, PropAddr::element(slots_prop, index(i)?), v, &mut wrote)?,
                Op::Replicated(i, f) => {
                    let p = replicated_prop.ok_or_else(|| bad(what, "a replicated write without the value pass"))?;
                    commit_write(vm, item, PropAddr::element(p, index(i)?), Value::Float(f), &mut wrote)?;
                }
                Op::Stat(grade) => {
                    let c = stat_companions(vm, item, what)?;
                    commit_write(vm, item, PropAddr::scalar(c.value), Value::Float(grade), &mut wrote)?;
                    commit_write(vm, item, PropAddr::scalar(c.base), Value::Float(grade), &mut wrote)?;
                    commit_write(vm, item, PropAddr::scalar(c.stack), Value::array(Vec::new()), &mut wrote)?;
                }
                Op::NetDirty => {
                    let p = scalar_net_dirty_prop(vm, item, what)?;
                    commit_write(vm, item, PropAddr::scalar(p), Value::Bool(true), &mut wrote)?;
                }
                Op::RuntimeSkill(ps) => {
                    let skill = vm.space.heap.alloc(
                        &vm.space.classes,
                        ps.skill_class,
                        NameId::NONE,
                        Some(item),
                        Origin::Runtime,
                    )?;
                    // Copy loaded CDO slots if a default object for SkillDefinition is already resident.
                    if let Some(cdo) = resident_cdo(&vm.space, ps.skill_class) {
                        let slots = vm.space.heap.get(cdo)?.slots.clone();
                        vm.space.heap.get_mut(skill)?.slots = slots;
                    }
                    wrote = true;
                    commit_write(
                        vm,
                        skill,
                        PropAddr::scalar(ps.base_range_prop),
                        Value::Float(SKILL_BASE_RANGE),
                        &mut wrote,
                    )?;
                    if let Some((dur_type, init_dur)) = ps.duration {
                        commit_write(
                            vm,
                            skill,
                            PropAddr::scalar(ps.duration_type_prop),
                            Value::Byte(dur_type),
                            &mut wrote,
                        )?;
                        if let Some(d) = init_dur {
                            commit_write(
                                vm,
                                skill,
                                PropAddr::scalar(ps.initial_duration_prop),
                                Value::Float(d),
                                &mut wrote,
                            )?;
                        }
                    }
                    commit_write(vm, skill, PropAddr::scalar(ps.effects_prop), Value::array(ps.effects), &mut wrote)?;
                    commit_write(
                        vm,
                        item,
                        PropAddr::scalar(ps.runtime_skill_prop),
                        Value::Object(Some(skill)),
                        &mut wrote,
                    )?;
                }
            }
        }
        Ok(())
    }
}

fn scalar_net_dirty_prop(vm: &Vm, item: ObjRef, what: &str) -> Result<PropId, VmError> {
    let class = vm.space.heap.get(item)?.class;
    let p = vm
        .space
        .prop(class, "bNetDirty")
        .ok_or_else(|| bad(what, "the item declares no bNetDirty"))?;
    match vm.space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && matches!(d.kind, PropKind::Bool) => Ok(p),
        _ => Err(bad(what, "bNetDirty is not declared as a scalar bool (array_dim != 1)")),
    }
}

fn commit_write(vm: &mut Vm, target: ObjRef, addr: PropAddr, v: Value, wrote: &mut bool) -> Result<(), VmError> {
    match vm.space.write(target, addr, v).map_err(VmError::from) {
        Ok(()) => {
            *wrote = true;
            Ok(())
        }
        Err(VmError::NotYet(n)) if *wrote && !n.what.contains(PARTIAL_WRITES) => {
            Err(NotYet::new(format!("{PARTIAL_WRITES}: {}", n.what), n.missing, n.record).into())
        }
        Err(e) => Err(e),
    }
}

impl Rec {
    fn clone_rec(&self) -> Self {
        Self {
            value: self.value.clone(),
            in_place: self.in_place,
        }
    }
}

fn resident_cdo(space: &ow_object::heap::ObjectSpace, class: ClassId) -> Option<ObjRef> {
    let want_slots = space.classes.get_layout(class)?.slot_count() as usize;
    space.heap.live(&space.classes, class).find(|&o| {
        space
            .heap
            .get(o)
            .is_ok_and(|x| x.origin == Origin::Default { class } && x.slots.len() == want_slots)
    })
}

/// One planned write.
enum Op {
    Slot(usize, Value),
    Replicated(usize, f32),
    Stat(f32),
    NetDirty,
    RuntimeSkill(PlannedSkill),
}

/// The mark of a failure after state was written.
pub const PARTIAL_WRITES: &str = "stopped after partial writes";

fn index(i: usize) -> Result<u32, VmError> {
    u32::try_from(i).map_err(|_| VmError::Script { function: RECORD.into(), message: "a slot index past u32".into() })
}

/// `TempStatModifier`'s companions: a float stack attribute (checked before any write).
fn stat_companions(vm: &Vm, item: ObjRef, what: &str) -> Result<ow_object::layout::AttrCompanions, VmError> {
    let class = vm.space.heap.get(item)?.class;
    let p = vm
        .space
        .prop(class, "TempStatModifier")
        .ok_or_else(|| bad(what, format!("{} declares no TempStatModifier", ow_attr::eval::class_path(&vm.space, item))))?;
    match vm.space.classes.decl(p) {
        Some(d) if matches!(d.kind, PropKind::FloatAttribute) && d.array_dim == 1 => {
            d.attr.ok_or_else(|| bad(what, "TempStatModifier is not a stack attribute"))
        }
        _ => Err(bad(what, "TempStatModifier is not a scalar float attribute")),
    }
}

/// One call (module documentation): `name_parts` is the bool of `InitializeAttributeSlots`; `only_name_parts` makes
/// it `InitializeAttributeSlotsForNameParts`.
pub fn initialize(vm: &mut Vm, item: ObjRef, name_parts: bool, only_name_parts: bool) -> Result<(), VmError> {
    let s = super::card::marked_after_loads(vm, |vm| plan(vm, item, name_parts, only_name_parts))?;
    s.commit(vm)
}

/// The write-free, load-free plan of one call (`NATIVE_INVENTORY_EQUIP_AND_ANIM_TREE.md` section 3.7).
fn plan(vm: &mut Vm, item: ObjRef, name_parts: bool, only_name_parts: bool) -> Result<State, VmError> {
    let what = if only_name_parts { INIT_NAME_PART_SLOTS } else { INIT_SLOTS };
    let mut s = State::read(vm, item, what)?;
    if only_name_parts {
        s.name_part_pass(vm)?;
    } else {
        let mut working = Vec::new();
        let parts = s.parts(vm)?;
        let holders: Vec<ObjRef> = std::iter::once(s.definition).chain(parts).collect();
        s.upgrade(vm, &holders, &mut working)?;
        s.write_records(vm, working)?;
        if name_parts {
            s.name_part_pass(vm)?;
        }
        s.value_pass(vm)?;
    }
    Ok(s)
}

fn this(c: &NativeCall<'_>, what: &str) -> Result<ObjRef, VmError> {
    c.this.ok_or_else(|| bad(what, "called without an inventory"))
}

/// Binds the module's natives in `ParityMode::Off`; Reference binds nothing (module documentation).
pub fn register(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    let natives: [(&str, NativeFn); 2] = [
        (
            INIT_SLOTS,
            Rc::new(|c: &mut NativeCall<'_>| {
                let item = this(c, INIT_SLOTS)?;
                let names = c.has(0) && c.arg(0)?.truth(&c.vm.space.names);
                initialize(c.vm, item, names, false)?;
                Ok(Value::None)
            }),
        ),
        (
            INIT_NAME_PART_SLOTS,
            Rc::new(|c: &mut NativeCall<'_>| {
                let item = this(c, INIT_NAME_PART_SLOTS)?;
                initialize(c.vm, item, false, true)?;
                Ok(Value::None)
            }),
        ),
    ];
    for (key, f) in natives {
        vm.register_native(key, f)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "slots_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "slots_store_tests.rs"]
mod store_tests;

#[cfg(test)]
mod net_dirty_array_dim_tests {
    use super::*;
    use ow_attr::AttributeSystem;
    use ow_defs::DefStore;
    use ow_object::heap::ObjectSpace;
    use ow_object::layout::PropertyDecl;

    #[test]
    fn net_dirty_rejects_static_array_declaration_write_free() {
        let mut space = ObjectSpace::new();
        let obj_cls = space.classes.define("Core.Object", None, vec![]).unwrap();
        let mut dirty_decl = PropertyDecl::new(space.names.intern("bNetDirty"), PropKind::Bool);
        dirty_decl.array_dim = 2;
        let bad_cls = space
            .classes
            .define("Test.StaticNetDirtyItem", Some(obj_cls), vec![dirty_decl])
            .unwrap();
        let item = space.alloc(bad_cls, "BadItem", None, Origin::Runtime).unwrap();
        let vm = Vm::new(
            space,
            DefStore::new_empty(),
            Rc::new(AttributeSystem::new_empty()),
            ParityMode::Off,
        );
        let before = vm.space.heap.committed_writes();
        match scalar_net_dirty_prop(&vm, item, INIT_SLOTS) {
            Err(VmError::Script { message, .. }) => assert!(message.contains("bNetDirty"), "{message}"),
            other => panic!("expected VmError::Script for static-array bNetDirty, got {other:?}"),
        }
        assert_eq!(vm.space.heap.committed_writes(), before, "static-array refusal must be write-free");
    }
}
