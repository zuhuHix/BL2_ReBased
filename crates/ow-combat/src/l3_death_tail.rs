//! Owner: lane IMPL-L3-DEATH-TAIL. L3/L5 death-chain tail natives in `ParityMode::Off` only, coded clean-room from
//! `docs/verification/NATIVE_L3_DEATH_TAIL.md` (PR #843), `docs/verification/NATIVE_STAGE15_ARM_AND_TECH_DEATH.md`
//! section 3 (PR #841), `docs/verification/NATIVE_AI_MELEE.md`, and `docs/verification/NATIVE_AI_AWARENESS.md`.
//! AI-assisted (Antigravity). **Every rule is UNVERIFIED in the running game.**
//!
//! `ParityMode::Reference` is unchanged (nothing bound).

use std::collections::BTreeSet;
use std::rc::Rc;

use ow_attr::api::AttrError;
use ow_attr::value_resolvers::targetable::is_champion_off;
use ow_core::{NotYet, ParityMode};
use ow_object::heap::{Origin, Step};
use ow_object::ids::{FuncId, ObjRef, PropAddr, PropId, StructId};
use ow_object::layout::PropKind;
use ow_object::value::{StructValue, Value};
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;
use ow_world::world::mapload::game_info::WriteMark;

use crate::hit::{bind_fn, this};

/// Record for the five L3 death-tail natives (`#843`).
pub const RECORD: &str = "NATIVE_L3_DEATH_TAIL.md";
/// Record for `GetTechDeathIndexForDamageType`'s swapped status-effect mapping (`#841` section 3).
pub const RECORD_TECH_DEATH: &str = "NATIVE_STAGE15_ARM_AND_TECH_DEATH.md (section 3)";
/// Record for `AIComponent.SetTarget`.
pub const RECORD_AI_MELEE: &str = "NATIVE_AI_MELEE.md";
/// Record for `WillowAIComponent.ClearState`.
pub const RECORD_AI_AWARENESS: &str = "NATIVE_AI_AWARENESS.md";
/// Record for `AIComponent.ClearState` and `WillowAIComponent.ClearState` (`#913` §1).
pub const RECORD_AI_CLEAR_STATE: &str = "docs/verification/NATIVE_AI_CLEAR_STATE.md";
/// Record for `WillowAIPawn.AddHitLocation` and `WillowAIPawn.PlayHardFlinch`.
pub const RECORD_ADD_HIT_LOC: &str = "docs/verification/NATIVE_ADD_HIT_LOCATION.md";
pub const PLAY_HARD_FLINCH_NOT_READ: &str =
    "WillowAIPawn.PlayHardFlinch: live hard-flinch animation selection and special move";
pub const CLEAR_STATE_ACTIVE_NOT_PORTED: &str =
    "AIComponent.ClearState: active CurrentState ActionSequence teardown requires the AI tree runtime layer";
pub const CLEAR_STATE_RESOURCE_NOT_PORTED: &str = "AIComponent.ClearState: active AIResource release";
pub const CLEAR_STATE_ACTION_NOT_PORTED: &str =
    "AIComponent.ClearState: non-null AITreeData.Action requires TheAIFactory action pool return";
pub const CLEAR_STATE_OWNERSHIP_NOT_PORTED: &str =
    "AIComponent.ClearState: resident shared or unverified-ownership AIDef has non-default NodeList fields";
pub const CLEAR_STATE_UNLOADED_AIDEF_CURRENT_STATE: &str =
    "AIComponent.ClearState: unloaded AIDef with non-null CurrentState";
pub const CLEAR_STATE_UNLOADED_AIDEF_RESOURCE_DATA: &str =
    "AIComponent.ClearState: unloaded AIDef with non-empty ResourceData";
pub const CLEAR_STATE_PARENT_NOT_READ: &str =
    "WillowAIComponent.ClearState: parent WillowAIComponent traversal is not yet wired";

/// Native paths bound by this module (Off only).
pub const IS_CHARMED: &str = "WillowGame.WillowPawn.IsCharmed";
pub const PAWN_IS_CHAMPION: &str = "Engine.Pawn.IsChampion";
pub const AI_PAWN_IS_CHAMPION: &str = "WillowGame.WillowAIPawn.IsChampion";
pub const VEHICLE_IS_CHAMPION: &str = "WillowGame.WillowVehicle.IsChampion";
pub const PLAY_TECH_DEATH: &str = "WillowGame.WillowPawn.PlayTechDeath";
pub const GET_TECH_DEATH_INDEX: &str = "WillowGame.WillowPawn.GetTechDeathIndexForDamageType";
pub const GEARBOX_ACTIVATE_EVENT_RULE: &str = "GearboxFramework.GearboxMind.ActivateEventRule";
pub const WILLOW_ACTIVATE_EVENT_RULE: &str = "WillowGame.WillowMind.ActivateEventRule";
pub const CHECK_INJURED: &str = "WillowGame.WillowAIPawn.CheckInjured";
pub const ADD_HIT_LOCATION: &str = "WillowGame.WillowAIPawn.AddHitLocation";
pub const PLAY_HARD_FLINCH: &str = "WillowGame.WillowAIPawn.PlayHardFlinch";
pub const AI_SET_TARGET: &str = "GearboxFramework.AIComponent.SetTarget";
pub const AI_CLEAR_STATE: &str = "GearboxFramework.AIComponent.ClearState";
pub const WILLOW_AI_CLEAR_STATE: &str = "WillowGame.WillowAIComponent.ClearState";

const BODY_CHAIN_LIMIT: usize = 64;

/// Registers the L3/L5 death-tail natives in `ParityMode::Off` only (`Reference` unchanged).
pub(crate) fn register(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    bind_fn(vm, IS_CHARMED, is_charmed)?;
    bind_fn(vm, PAWN_IS_CHAMPION, is_champion)?;
    bind_fn(vm, AI_PAWN_IS_CHAMPION, is_champion)?;
    bind_fn(vm, VEHICLE_IS_CHAMPION, is_champion)?;
    bind_fn(vm, PLAY_TECH_DEATH, play_tech_death)?;
    bind_fn(vm, GEARBOX_ACTIVATE_EVENT_RULE, activate_event_rule)?;
    bind_fn(vm, WILLOW_ACTIVATE_EVENT_RULE, activate_event_rule)?;
    bind_fn(vm, CHECK_INJURED, check_injured)?;
    bind_fn(vm, ADD_HIT_LOCATION, add_hit_location)?;
    bind_fn(vm, PLAY_HARD_FLINCH, play_hard_flinch)?;
    bind_fn(vm, AI_SET_TARGET, ai_set_target)?;
    bind_fn(vm, AI_CLEAR_STATE, ai_clear_state)?;
    bind_fn(vm, WILLOW_AI_CLEAR_STATE, ai_clear_state)
}

// ---------------------------------------------------------------------------------------------------------------
// Shared strict preflight helpers (write-free, load-free)
// ---------------------------------------------------------------------------------------------------------------

fn script_err(what: &str, message: impl Into<String>) -> VmError {
    VmError::Script {
        function: what.to_string(),
        message: format!("{what}: {}", message.into()),
    }
}

fn is_a_loaded(vm: &Vm, obj: ObjRef, class_path: &str) -> Result<bool, VmError> {
    let mut cursor = Some(vm.space.heap.get(obj)?.class);
    let mut steps = 0usize;
    while let Some(c) = cursor {
        if steps >= 256 {
            break;
        }
        steps += 1;
        let Some(layout) = vm.space.classes.get_layout(c) else {
            break;
        };
        if layout.path().as_str().eq_ignore_ascii_case(class_path) {
            return Ok(true);
        }
        cursor = layout.super_class();
    }
    Ok(false)
}

fn require_resident(vm: &Vm, obj: ObjRef, label: &str, what: &str, record: &'static str) -> Result<(), VmError> {
    let entry = vm.space.heap.get(obj)?;
    let short_slots = vm
        .space
        .classes
        .get_layout(entry.class)
        .is_some_and(|l| entry.slots.len() < l.slot_count() as usize);
    if short_slots || vm.defs.is_unloaded(&vm.space, obj) || vm.defs.is_failed(&vm.space, obj) {
        return Err(NotYet::not_read(format!("{what}: {label} is not resident (a load is a write)"), record).into());
    }
    Ok(())
}

fn scalar_prop(vm: &Vm, obj: ObjRef, name: &str, what: &str) -> Result<(PropId, PropKind), VmError> {
    let class = vm.space.heap.get(obj)?.class;
    let Some(prop) = vm.space.prop(class, name) else {
        return Err(script_err(what, format!("missing property {name}")));
    };
    let Some(decl) = vm.space.classes.decl(prop) else {
        return Err(script_err(what, format!("{name} has no declaration")));
    };
    if decl.array_dim != 1 {
        return Err(script_err(
            what,
            format!("{name}: expected scalar (array_dim == 1), found {}", decl.array_dim),
        ));
    }
    Ok((prop, decl.kind.clone()))
}

fn read_bool(vm: &Vm, obj: ObjRef, name: &str, what: &str) -> Result<(PropId, bool), VmError> {
    let (prop, kind) = scalar_prop(vm, obj, name, what)?;
    if !matches!(kind, PropKind::Bool) {
        return Err(script_err(what, format!("{name}: expected bool property")));
    }
    match vm.space.read(obj, PropAddr::scalar(prop))? {
        Value::Bool(b) => Ok((prop, *b)),
        other => Err(script_err(
            what,
            format!("{name}: expected bool, found {}", other.kind_name()),
        )),
    }
}

fn read_byte(vm: &Vm, obj: ObjRef, name: &str, what: &str) -> Result<(PropId, u8), VmError> {
    let (prop, kind) = scalar_prop(vm, obj, name, what)?;
    if !matches!(kind, PropKind::Byte { .. }) {
        return Err(script_err(what, format!("{name}: expected byte property")));
    }
    match vm.space.read(obj, PropAddr::scalar(prop))? {
        Value::Byte(b) => Ok((prop, *b)),
        other => Err(script_err(
            what,
            format!("{name}: expected byte, found {}", other.kind_name()),
        )),
    }
}

fn read_finite_float(vm: &Vm, obj: ObjRef, name: &str, what: &str) -> Result<(PropId, f32), VmError> {
    let (prop, kind) = scalar_prop(vm, obj, name, what)?;
    if !matches!(kind, PropKind::Float) {
        return Err(script_err(what, format!("{name}: expected float property")));
    }
    match vm.space.read(obj, PropAddr::scalar(prop))? {
        Value::Float(f) if f.is_finite() => Ok((prop, *f)),
        Value::Float(f) => Err(script_err(what, format!("{name}: non-finite float ({f})"))),
        other => Err(script_err(
            what,
            format!("{name}: expected float, found {}", other.kind_name()),
        )),
    }
}

fn read_obj(vm: &Vm, obj: ObjRef, name: &str, what: &str) -> Result<(PropId, Option<ObjRef>), VmError> {
    let (prop, kind) = scalar_prop(vm, obj, name, what)?;
    if !matches!(kind, PropKind::Object { .. }) {
        return Err(script_err(what, format!("{name}: expected object property")));
    }
    match vm.space.read(obj, PropAddr::scalar(prop))? {
        Value::Object(o) => Ok((prop, *o)),
        Value::None => Ok((prop, None)),
        other => Err(script_err(
            what,
            format!("{name}: expected object, found {}", other.kind_name()),
        )),
    }
}

fn read_obj_or_iface(vm: &Vm, obj: ObjRef, name: &str, what: &str) -> Result<(PropId, Option<ObjRef>), VmError> {
    let (prop, kind) = scalar_prop(vm, obj, name, what)?;
    if !matches!(kind, PropKind::Object { .. } | PropKind::Interface { .. }) {
        return Err(script_err(what, format!("{name}: expected object or interface property")));
    }
    match vm.space.read(obj, PropAddr::scalar(prop))? {
        Value::Object(o) | Value::Interface(o) => Ok((prop, *o)),
        Value::None => Ok((prop, None)),
        other => Err(script_err(
            what,
            format!("{name}: expected object or interface, found {}", other.kind_name()),
        )),
    }
}

fn read_array<'a>(vm: &'a Vm, obj: ObjRef, name: &str, what: &str) -> Result<&'a [Value], VmError> {
    let (prop, kind) = scalar_prop(vm, obj, name, what)?;
    if !matches!(kind, PropKind::Array(_)) {
        return Err(script_err(what, format!("{name}: expected dynamic array property")));
    }
    let val = vm.space.read(obj, PropAddr::scalar(prop))?;
    val.elements()
        .ok_or_else(|| script_err(what, format!("{name}: expected array, found {}", val.kind_name())))
}

fn struct_field<'v>(vm: &Vm, v: &'v Value, name: &str, what: &str) -> Result<&'v Value, VmError> {
    let s = v
        .as_struct()
        .ok_or_else(|| script_err(what, format!("expected struct for field {name}, found {}", v.kind_name())))?;
    let id = vm
        .space
        .names
        .find(name)
        .ok_or_else(|| script_err(what, format!("struct declares no field {name}")))?;
    let layout = vm
        .space
        .classes
        .struct_layout(s.ty)
        .ok_or_else(|| script_err(what, format!("struct layout missing for {name}")))?;
    let (idx, decl) = layout
        .field(id)
        .ok_or_else(|| script_err(what, format!("struct declares no field {name}")))?;
    if decl.array_dim != 1 {
        return Err(script_err(
            what,
            format!("{name}: expected scalar struct field (array_dim == 1), found {}", decl.array_dim),
        ));
    }
    let i = usize::try_from(idx).map_err(|_| script_err(what, format!("bad field index for {name}")))?;
    s.fields
        .get(i)
        .ok_or_else(|| script_err(what, format!("struct missing slot for {name}")))
}

fn opt_arg_obj(c: &NativeCall<'_>, i: usize, what: &str) -> Result<Option<ObjRef>, VmError> {
    if !c.has(i) {
        return Ok(None);
    }
    match c.arg(i)? {
        Value::Object(o) | Value::Interface(o) => Ok(*o),
        Value::None => Ok(None),
        other => Err(script_err(
            what,
            format!("argument {i}: expected object, found {}", other.kind_name()),
        )),
    }
}

fn check_write(vm: &Vm, obj: ObjRef, prop: PropId, value: &Value, what: &str) -> Result<(), VmError> {
    check_write_in(vm, obj, prop, &[], value, what)
}

fn check_write_in(vm: &Vm, obj: ObjRef, prop: PropId, path: &[Step], value: &Value, what: &str) -> Result<(), VmError> {
    vm.space
        .heap
        .check_write_in(&vm.space.classes, obj, PropAddr::scalar(prop), path, value)
        .map_err(|e| script_err(what, format!("write check failed: {e}")))
}

// ---------------------------------------------------------------------------------------------------------------
// 1. WillowPawn.IsCharmed() (NATIVE_L3_DEATH_TAIL.md section 2)
// ---------------------------------------------------------------------------------------------------------------

fn is_charmed(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPawn.IsCharmed";
    let me = this(c, WHAT)?;
    require_resident(c.vm, me, "receiver", WHAT, RECORD)?;
    let (_, charmed_parent) = read_obj(c.vm, me, "CharmedParent", WHAT)?;
    Ok(Value::Bool(charmed_parent.is_some()))
}

// ---------------------------------------------------------------------------------------------------------------
// 2. Pawn.IsChampion() (NATIVE_L3_DEATH_TAIL.md section 3)
// ---------------------------------------------------------------------------------------------------------------

fn is_champion(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "Pawn.IsChampion";
    let me = this(c, WHAT)?;
    match is_champion_off(&c.vm.space, Some(&c.vm.defs), me) {
        Ok(b) => Ok(Value::Bool(b)),
        Err(AttrError::NotYet(n)) => Err(VmError::NotYet(n)),
        Err(AttrError::Heap(h)) => Err(VmError::Heap(h)),
        Err(AttrError::BadData { reason }) => Err(script_err(WHAT, reason.to_string())),
        Err(other) => Err(script_err(WHAT, other.to_string())),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// 3. WillowPawn.GetTechDeathIndexForDamageType(DamageType) (NATIVE_STAGE15_ARM_AND_TECH_DEATH.md section 3)
// ---------------------------------------------------------------------------------------------------------------

/// Exact `WillowDamageTypeDefinition.DamageType` -> `EStatusEffectType` mapping (`#841` section 3).
/// Note the swap: `2` (Shock) -> `3` (`STATUS_EFFECT_Shock`), `4` (Corrosive) -> `2` (`STATUS_EFFECT_Corrosive`).
pub const fn status_effect_type_for_damage_type(damage_type_byte: u8) -> Option<u8> {
    match damage_type_byte {
        1 => Some(1), // Incendiary -> STATUS_EFFECT_Ignite
        2 => Some(3), // Shock -> STATUS_EFFECT_Shock
        4 => Some(2), // Corrosive -> STATUS_EFFECT_Corrosive
        7 => Some(4), // Amp / Slag -> STATUS_EFFECT_Amp
        _ => None,
    }
}

/// Shared pure-read implementation of `WillowPawn.GetTechDeathIndexForDamageType(DamageType)`.
pub(crate) fn compute_tech_death_index(
    vm: &Vm,
    me: ObjRef,
    damage_type: Option<ObjRef>,
    what: &str,
) -> Result<i32, VmError> {
    require_resident(vm, me, "receiver", what, RECORD_TECH_DEATH)?;
    let (_, gibbed) = read_bool(vm, me, "bGibbed", what)?;
    let (_, death_def) = read_obj(vm, me, "MyDeathDef", what)?;
    let (_, status_comp) = read_obj(vm, me, "StatusEffectComp", what)?;
    if gibbed {
        return Ok(-1);
    }
    let (Some(death_def), Some(status_comp), Some(dt)) = (death_def, status_comp, damage_type) else {
        return Ok(-1);
    };
    require_resident(vm, dt, "DamageType", what, RECORD_TECH_DEATH)?;
    if !is_a_loaded(vm, dt, "WillowGame.WillowDamageTypeDefinition")? {
        return Ok(-1);
    }
    let (_, dt_byte) = read_byte(vm, dt, "DamageType", what)?;
    let Some(wanted_status) = status_effect_type_for_damage_type(dt_byte) else {
        return Ok(-1);
    };

    // Step 3: scan `StatusEffectComp.ActiveStatusEffects` for any entry matching `wanted_status`.
    require_resident(vm, status_comp, "StatusEffectComp", what, RECORD_TECH_DEATH)?;
    let active_effects = read_array(vm, status_comp, "ActiveStatusEffects", what)?;
    let mut matched_status = false;
    for entry in active_effects {
        let def_val = struct_field(vm, entry, "StatusEffectDefinition", what)?;
        let def_obj = match def_val {
            Value::Object(o) => *o,
            Value::None => None,
            other => {
                return Err(script_err(
                    what,
                    format!("StatusEffectDefinition: expected object, found {}", other.kind_name()),
                ));
            }
        };
        let Some(def_obj) = def_obj else {
            continue;
        };
        require_resident(vm, def_obj, "StatusEffectDefinition", what, RECORD_TECH_DEATH)?;
        let (_, eff_type) = read_byte(vm, def_obj, "StatusEffectType", what)?;
        if eff_type == wanted_status {
            matched_status = true;
            break;
        }
    }
    if !matched_status {
        return Ok(-1);
    }

    // Step 4: scan `MyDeathDef.TechDeaths` in order and return the first entry whose `DamageTypeTriggers` contains `dt`.
    require_resident(vm, death_def, "MyDeathDef", what, RECORD_TECH_DEATH)?;
    let tech_deaths = read_array(vm, death_def, "TechDeaths", what)?;
    for (idx, entry) in tech_deaths.iter().enumerate() {
        let triggers_val = struct_field(vm, entry, "DamageTypeTriggers", what)?;
        let triggers = triggers_val.elements().ok_or_else(|| {
            script_err(
                what,
                format!(
                    "DamageTypeTriggers: expected array, found {}",
                    triggers_val.kind_name()
                ),
            )
        })?;
        for trig in triggers {
            match trig {
                Value::Object(Some(o)) if *o == dt => {
                    return i32::try_from(idx).map_err(|_| script_err(what, "TechDeaths index overflow"));
                }
                Value::Object(_) | Value::None => {}
                other => {
                    return Err(script_err(
                        what,
                        format!("DamageTypeTriggers element: expected object, found {}", other.kind_name()),
                    ));
                }
            }
        }
    }
    Ok(-1)
}

/// `WillowPawn.GetTechDeathIndexForDamageType(DamageType)` (`#841` section 3).
pub(crate) fn tech_death_index(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPawn.GetTechDeathIndexForDamageType";
    let me = this(c, WHAT)?;
    let dt = opt_arg_obj(c, 0, WHAT)?;
    let idx = compute_tech_death_index(c.vm, me, dt, WHAT)?;
    Ok(Value::Int(idx))
}

// ---------------------------------------------------------------------------------------------------------------
// 4. WillowPawn.PlayTechDeath(DamageType, HitInfo) (NATIVE_L3_DEATH_TAIL.md section 4)
// ---------------------------------------------------------------------------------------------------------------

fn play_tech_death(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowPawn.PlayTechDeath";
    let me = this(c, WHAT)?;
    require_resident(c.vm, me, "receiver", WHAT, RECORD)?;
    let (_, death_def) = read_obj(c.vm, me, "MyDeathDef", WHAT)?;
    let (_, gibbed) = read_bool(c.vm, me, "bGibbed", WHAT)?;
    let (force_prop, mut force_idx) = read_byte(c.vm, me, "ForceTechDeathIndex", WHAT)?;

    // Step 1: early gates (zero writes).
    let Some(death_def) = death_def else {
        return Ok(Value::Bool(false));
    };
    if gibbed {
        return Ok(Value::Bool(false));
    }

    require_resident(c.vm, death_def, "MyDeathDef", WHAT, RECORD)?;
    // Validate optional `bCensorGibs` scalar bool if declared (headless censorship flag is false).
    let def_class = c.vm.space.heap.get(death_def)?.class;
    if c.vm.space.prop(def_class, "bCensorGibs").is_some() {
        let _ = read_bool(c.vm, death_def, "bCensorGibs", WHAT)?;
    }
    let tech_len = read_array(c.vm, death_def, "TechDeaths", WHAT)?.len();

    let mark = WriteMark::now(c.vm);
    let outcome = (|| -> Result<Value, VmError> {
        // Step 2: if ForceTechDeathIndex >= TechDeaths.Length, compute via GetTechDeathIndexForDamageType and store.
        if usize::from(force_idx) >= tech_len {
            let dt = opt_arg_obj(c, 0, WHAT)?;
            let computed = compute_tech_death_index(c.vm, me, dt, WHAT)?;
            let wrapped = computed as u8;
            check_write(c.vm, me, force_prop, &Value::Byte(wrapped), WHAT)?;
            c.vm.space.write(me, PropAddr::scalar(force_prop), Value::Byte(wrapped))?;
            force_idx = wrapped;
        }
        // Step 3 (censorship = false in headless Off) & Step 4: bounds check.
        if usize::from(force_idx) >= tech_len {
            return Ok(Value::Bool(false));
        }
        // Step 5: active tech-death helper (provider event + unread ProcessEvent).
        Err(NotYet::not_read(
            "WillowPawn.PlayTechDeath: active tech-death behavior and ProcessEvent",
            RECORD,
        )
        .into())
    })();
    match outcome {
        Err(VmError::NotYet(n)) if mark.moved(c.vm) => Err(n.after_partial_writes().into()),
        other => other,
    }
}

// ---------------------------------------------------------------------------------------------------------------
// 5. GearboxMind / WillowMind.ActivateEventRule(EventName) (NATIVE_L3_DEATH_TAIL.md section 5)
// ---------------------------------------------------------------------------------------------------------------

fn activate_event_rule(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowMind.ActivateEventRule";
    let me = this(c, WHAT)?;
    require_resident(c.vm, me, "receiver", WHAT, RECORD)?;
    if c.has(0) {
        match c.arg(0)? {
            Value::Name(_) | Value::None => {}
            other => {
                return Err(script_err(
                    WHAT,
                    format!("EventName: expected name, found {}", other.kind_name()),
                ));
            }
        }
    }
    let (_, rule_engine) = read_obj(c.vm, me, "MyRuleEngine", WHAT)?;
    if rule_engine.is_some() {
        return Err(NotYet::not_read(
            "GearboxMind.ActivateEventRule: MyRuleEngine.ActivateEventRule",
            RECORD,
        )
        .into());
    }
    if is_a_loaded(c.vm, me, "WillowGame.WillowMind")? {
        let (_, ai_comp) = read_obj(c.vm, me, "AIComponent", WHAT)?;
        if let Some(ai_comp) = ai_comp {
            require_resident(c.vm, ai_comp, "AIComponent", WHAT, RECORD)?;
            let (_, ai_iface) = read_obj_or_iface(c.vm, ai_comp, "AI", WHAT)?;
            let (_, ai_def) = read_obj(c.vm, ai_comp, "AIDef", WHAT)?;
            if let (Some(ai_obj), Some(_)) = (ai_iface, ai_def) {
                require_resident(c.vm, ai_obj, "AIComponent.AI", WHAT, RECORD)?;
                let Some(iface_class) = c
                    .vm
                    .space
                    .classes
                    .by_path(crate::pawn_interface::AI_INTERFACE)
                    .filter(|&id| c.vm.space.classes.get_layout(id).is_some_and(|l| l.is_defined()))
                else {
                    return Err(NotYet::not_read(
                        "WillowMind.ActivateEventRule: GearboxFramework.IAIInterface class not loaded",
                        RECORD,
                    )
                    .into());
                };
                if c.vm.plain_interface_read_only(ai_obj, iface_class)?.is_none() {
                    return Ok(Value::Bool(false));
                }
                return Err(NotYet::not_read(
                    "WillowMind.ActivateEventRule: AIComponent state-list event dispatch",
                    RECORD,
                )
                .into());
            }
        }
    }
    Ok(Value::Bool(false))
}

// ---------------------------------------------------------------------------------------------------------------
// 6. WillowAIPawn.CheckInjured(...) (NATIVE_L3_DEATH_TAIL.md section 6)
// ---------------------------------------------------------------------------------------------------------------

fn find_loaded_pawn_method(vm: &Vm, o: ObjRef, name: &str) -> Result<FuncId, VmError> {
    let entry = vm.space.heap.get(o)?;
    match vm.find_loaded_method(entry.class, name, entry.state) {
        Some(Some(f)) => Ok(f),
        Some(None) => Err(NotYet::not_read(
            format!("WillowAIPawn.CheckInjured: {name} not declared"),
            RECORD,
        )
        .into()),
        None => Err(NotYet::not_read(
            format!("WillowAIPawn.CheckInjured: {name} code is not loaded (a load is a write)"),
            RECORD,
        )
        .into()),
    }
}

fn check_injured(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowAIPawn.CheckInjured";
    let me = this(c, WHAT)?;
    require_resident(c.vm, me, "receiver", WHAT, RECORD)?;

    // Section 6.1: first statement checks `IsDead()` (`bDeleteMe || bIsDead`); dead pawns return immediately with
    // zero writes, zero loads, and zero side effects (L3/L5 post-death path).
    let (_, delete_me) = read_bool(c.vm, me, "bDeleteMe", WHAT)?;
    let (_, is_dead) = read_bool(c.vm, me, "bIsDead", WHAT)?;
    if delete_me || is_dead {
        return Ok(Value::None);
    }

    // Section 6.2: live-pawn path.
    let (_, body_class) = read_obj(c.vm, me, "BodyClass", WHAT)?;
    let (_, mind) = read_obj(c.vm, me, "MyWillowMind", WHAT)?;
    let (Some(mut body), Some(_)) = (body_class, mind) else {
        return Ok(Value::None);
    };

    // Parent-chain walk via `bInjuredUseParent` -> `AnimationParentBody` (with cycle guard).
    let mut visited = BTreeSet::new();
    loop {
        if !visited.insert(body) || visited.len() > BODY_CHAIN_LIMIT {
            return Err(script_err(WHAT, "BodyClass AnimationParentBody cycle or depth exceeded"));
        }
        require_resident(c.vm, body, "BodyClass", WHAT, RECORD)?;
        let (_, use_parent) = read_bool(c.vm, body, "bInjuredUseParent", WHAT)?;
        if !use_parent {
            break;
        }
        let (_, parent) = read_obj(c.vm, body, "AnimationParentBody", WHAT)?;
        match parent {
            Some(p) => body = p,
            None => break,
        }
    }

    let (_, can_be_injured) = read_bool(c.vm, body, "bCanBeInjured", WHAT)?;
    if !can_be_injured {
        return Ok(Value::None);
    }
    let (_, injured_pct) = read_finite_float(c.vm, body, "InjuredHealthPct", WHAT)?;
    let (_, injured_byte) = read_byte(c.vm, me, "bInjured", WHAT)?;
    let was_injured = injured_byte != 0;

    // Resolve both health getters through load-free lookup BEFORE invoking either (zero loads on no-op or refusal).
    let f_get_health = find_loaded_pawn_method(c.vm, me, "GetHealth")?;
    let f_get_max_health = find_loaded_pawn_method(c.vm, me, "GetMaxHealth")?;

    let health = match c.vm.call(f_get_health, Some(me), Vec::new())?.ret {
        Value::Float(f) if f.is_finite() => f,
        other => {
            return Err(script_err(
                WHAT,
                format!("GetHealth returned {}, expected finite float", other.kind_name()),
            ));
        }
    };
    let max_health = match c.vm.call(f_get_max_health, Some(me), Vec::new())?.ret {
        Value::Float(f) if f.is_finite() => f,
        other => {
            return Err(script_err(
                WHAT,
                format!("GetMaxHealth returned {}, expected finite float", other.kind_name()),
            ));
        }
    };
    let now_below = (health / max_health) < injured_pct;
    if was_injured == now_below {
        return Ok(Value::None);
    }

    Err(NotYet::not_read(
        "WillowAIPawn.CheckInjured: live injured state transition, helpers, and injured special move",
        RECORD,
    )
    .into())
}

// ---------------------------------------------------------------------------------------------------------------
// 7. AIComponent.SetTarget(Actor) & WillowAIComponent.ClearState() (NATIVE_AI_MELEE.md & NATIVE_AI_AWARENESS.md)
// ---------------------------------------------------------------------------------------------------------------

fn ai_set_target(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "AIComponent.SetTarget";
    let me = this(c, WHAT)?;
    require_resident(c.vm, me, "receiver", WHAT, RECORD_AI_MELEE)?;
    let (_, current_target) = read_obj(c.vm, me, "CurrentTarget", WHAT)?;
    let new_target = opt_arg_obj(c, 0, WHAT)?;
    if new_target == current_target {
        return Ok(Value::None);
    }
    Err(NotYet::not_read(
        "AIComponent.SetTarget: Target_Lost / Target_Acquired action-tree events and TargetChanged",
        RECORD_AI_MELEE,
    )
    .into())
}

fn is_resident(vm: &Vm, obj: ObjRef) -> Result<bool, VmError> {
    let entry = vm.space.heap.get(obj)?;
    let short_slots = vm
        .space
        .classes
        .get_layout(entry.class)
        .is_some_and(|l| entry.slots.len() < l.slot_count() as usize);
    Ok(!(short_slots || vm.defs.is_unloaded(&vm.space, obj) || vm.defs.is_failed(&vm.space, obj)))
}

fn null_for_ref_kind(kind: &PropKind) -> Value {
    match kind {
        PropKind::Interface { .. } => Value::Interface(None),
        _ => Value::Object(None),
    }
}

fn current_state_is_set(v: &Value) -> bool {
    match v {
        Value::None | Value::Object(None) | Value::Interface(None) => false,
        Value::Object(Some(_)) | Value::Interface(Some(_)) => true,
        Value::Struct(s) => s.fields.iter().any(|f| {
            !matches!(
                f,
                Value::None
                    | Value::Bool(false)
                    | Value::Byte(0)
                    | Value::Int(0)
                    | Value::Float(0.0)
                    | Value::Object(None)
                    | Value::Interface(None)
            )
        }),
        _ => true,
    }
}

fn read_opt_bool_if_declared(vm: &Vm, obj: ObjRef, name: &str, what: &str) -> Result<bool, VmError> {
    let class = vm.space.heap.get(obj)?.class;
    let Some(prop) = vm.space.prop(class, name) else {
        return Ok(false);
    };
    if vm.defs.is_skipped_or_inherited(&vm.space, obj, prop) {
        return Err(NotYet::not_read(
            format!("{what}: {name} was skipped when decoded"),
            RECORD_AI_CLEAR_STATE,
        )
        .into());
    }
    Ok(read_bool(vm, obj, name, what)?.1)
}

fn read_opt_obj_if_declared(vm: &Vm, obj: ObjRef, name: &str, what: &str) -> Result<Option<ObjRef>, VmError> {
    let class = vm.space.heap.get(obj)?.class;
    let Some(prop) = vm.space.prop(class, name) else {
        return Ok(None);
    };
    if vm.defs.is_skipped_or_inherited(&vm.space, obj, prop) {
        return Err(NotYet::not_read(
            format!("{what}: {name} was skipped when decoded"),
            RECORD_AI_CLEAR_STATE,
        )
        .into());
    }
    Ok(read_obj_or_iface(vm, obj, name, what)?.1)
}

const OWNER_CHAIN_LIMIT: usize = 64;

fn is_den_class(vm: &Vm, obj: ObjRef) -> Result<bool, VmError> {
    let mut cursor = Some(vm.space.heap.get(obj)?.class);
    let mut steps = 0usize;
    while let Some(c) = cursor {
        if steps >= 128 {
            break;
        }
        steps += 1;
        let Some(layout) = vm.space.classes.get_layout(c) else {
            break;
        };
        if layout.path().name().to_ascii_lowercase().ends_with("den") {
            return Ok(true);
        }
        cursor = layout.super_class();
    }
    Ok(false)
}

/// Walks an `Owner` chain starting from `start` (cycle-guarded and bounded), checking residency load-free and
/// returning `Ok(true)` if any ancestor is a parent `AIComponent`, owns a distinct `AIComponent`, is a Den actor whose
/// component link does not point to `me` itself (so a den's own root component is allowed unless the den has a parent
/// above it), or holds `MyDen` / `SpawnParent` / `ParentComponent` / `MyBlackboard` / `ParentDenAI`.
fn walk_owner_chain_for_parent(
    vm: &Vm,
    start: ObjRef,
    me: ObjRef,
    start_is_bound_ai: bool,
    what: &str,
) -> Result<bool, VmError> {
    let mut visited = BTreeSet::new();
    visited.insert(me);
    let mut cursor = Some(start);
    let mut hops = 0usize;
    while let Some(cur) = cursor {
        if !visited.insert(cur) {
            break;
        }
        hops += 1;
        if hops > OWNER_CHAIN_LIMIT {
            return Err(NotYet::not_read(
                format!("{what}: Owner chain depth exceeded while checking parent AI component"),
                RECORD_AI_CLEAR_STATE,
            )
            .into());
        }
        if is_a_loaded(vm, cur, "GearboxFramework.AIComponent")? {
            return Ok(true);
        }
        let is_den = is_den_class(vm, cur)?;
        let check_distinct_comp = is_den || !(start_is_bound_ai && hops == 1);
        let cur_class = vm.space.heap.get(cur)?.class;
        let has_parent_or_owner = is_den
            || ["MyDen", "SpawnParent", "ParentComponent", "MyBlackboard", "ParentDenAI", "Owner"]
                .iter()
                .any(|name| vm.space.prop(cur_class, name).is_some())
            || (check_distinct_comp
                && ["AIComponent", "MyAIComponent", "DenAIComponent"]
                    .iter()
                    .any(|name| vm.space.prop(cur_class, name).is_some()));
        if !has_parent_or_owner {
            break;
        }
        require_resident(vm, cur, "Owner chain ancestor", what, RECORD_AI_CLEAR_STATE)?;
        if check_distinct_comp {
            let mut den_owns_me = false;
            for comp_prop in ["AIComponent", "MyAIComponent", "DenAIComponent"] {
                if let Some(comp) = read_opt_obj_if_declared(vm, cur, comp_prop, what)? {
                    if comp != me {
                        return Ok(true);
                    }
                    den_owns_me = true;
                }
            }
            if is_den && !den_owns_me {
                return Ok(true);
            }
        }
        for parent_prop in ["MyDen", "SpawnParent", "ParentComponent", "MyBlackboard", "ParentDenAI"] {
            if let Some(parent) = read_opt_obj_if_declared(vm, cur, parent_prop, what)?
                && parent != cur
                && parent != me
            {
                return Ok(true);
            }
        }
        cursor = read_opt_obj_if_declared(vm, cur, "Owner", what)?;
    }
    Ok(false)
}

/// Load-free, read-only detection of whether an `AIComponent` / `WillowAIComponent` has a parent AI component
/// (den parent, blackboard parent, parent den AI, owning `AIComponent`, or any ancestor along `me.Owner` /
/// `AIComponent.AI.Owner` leading to a den or parent component).
fn detect_parent_ai_component(
    vm: &Vm,
    me: ObjRef,
    this_ai: Option<ObjRef>,
    what: &str,
) -> Result<bool, VmError> {
    if let Some(my_den) = read_opt_obj_if_declared(vm, me, "MyDen", what)?
        && (!is_den_class(vm, my_den)? || walk_owner_chain_for_parent(vm, my_den, me, false, what)?)
    {
        return Ok(true);
    }
    for prop_name in ["MyBlackboard", "ParentDenAI", "ParentComponent", "SpawnParent"] {
        if read_opt_obj_if_declared(vm, me, prop_name, what)?.is_some() {
            return Ok(true);
        }
    }
    if let Some(outer) = vm.space.heap.get(me)?.outer
        && outer != me
    {
        if is_a_loaded(vm, outer, "GearboxFramework.AIComponent")? {
            return Ok(true);
        }
        if is_den_class(vm, outer)? && walk_owner_chain_for_parent(vm, outer, me, false, what)? {
            return Ok(true);
        }
    }
    if let Some(owner) = read_opt_obj_if_declared(vm, me, "Owner", what)?
        && walk_owner_chain_for_parent(vm, owner, me, false, what)?
    {
        return Ok(true);
    }
    if let Some(ai_obj) = this_ai
        && walk_owner_chain_for_parent(vm, ai_obj, me, true, what)?
    {
        return Ok(true);
    }
    Ok(false)
}

/// Required load-free root leader field read on `WillowAIComponent`; refuses with typed `NotRead` if missing or
/// unreadable (`NATIVE_AI_CLEAR_STATE.md` §1.5 Step 3).
fn read_required_leader(
    vm: &Vm,
    root: ObjRef,
    name: &str,
    what: &str,
) -> Result<(PropId, PropKind, Option<ObjRef>), VmError> {
    if vm.defs.is_unloaded(&vm.space, root) || vm.defs.is_failed(&vm.space, root) {
        return Err(NotYet::not_read(
            format!("{what}: root is not resident (a load is a write)"),
            RECORD_AI_CLEAR_STATE,
        )
        .into());
    }
    let class = vm.space.heap.get(root)?.class;
    let Some(prop) = vm.space.prop(class, name) else {
        return Err(NotYet::not_read(format!("{what}: root {name} property cannot be read"), RECORD_AI_CLEAR_STATE).into());
    };
    if vm.defs.is_skipped_or_inherited(&vm.space, root, prop) {
        return Err(NotYet::not_read(
            format!("{what}: root {name} was skipped when decoded"),
            RECORD_AI_CLEAR_STATE,
        )
        .into());
    }
    let Some(decl) = vm.space.classes.decl(prop) else {
        return Err(NotYet::not_read(format!("{what}: root {name} declaration missing"), RECORD_AI_CLEAR_STATE).into());
    };
    if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Object { .. } | PropKind::Interface { .. }) {
        return Err(NotYet::not_read(format!("{what}: root {name} has unreadable leader kind"), RECORD_AI_CLEAR_STATE).into());
    }
    let val = vm.space.read(root, PropAddr::scalar(prop))?;
    let cur = match val {
        Value::Object(o) | Value::Interface(o) => *o,
        Value::None => None,
        _ => {
            return Err(NotYet::not_read(
                format!("{what}: root {name} has unexpected value kind"),
                RECORD_AI_CLEAR_STATE,
            )
            .into());
        }
    };
    Ok((prop, decl.kind.clone(), cur))
}

fn ai_clear_state(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "AIComponent.ClearState";
    let me = this(c, WHAT)?;
    require_resident(c.vm, me, "receiver", WHAT, RECORD_AI_CLEAR_STATE)?;

    let class = c.vm.space.heap.get(me)?.class;
    let this_ai = read_opt_obj_if_declared(c.vm, me, "AI", WHAT)?;
    let (p_aidef, aidef_opt) = read_obj(c.vm, me, "AIDef", WHAT)?;
    if c.vm.defs.is_skipped_or_inherited(&c.vm.space, me, p_aidef) {
        return Err(NotYet::not_read(
            format!("{WHAT}: AIDef was skipped when decoded"),
            RECORD_AI_CLEAR_STATE,
        )
        .into());
    }
    let initialized = read_opt_bool_if_declared(c.vm, me, "bInitialized", WHAT)?;
    let has_current_state = if c.vm.space.prop(class, "CurrentState").is_some() {
        let (prop, _) = scalar_prop(c.vm, me, "CurrentState", WHAT)?;
        if c.vm.defs.is_skipped_or_inherited(&c.vm.space, me, prop) {
            return Err(NotYet::not_read(
                format!("{WHAT}: CurrentState was skipped when decoded"),
                RECORD_AI_CLEAR_STATE,
            )
            .into());
        }
        current_state_is_set(c.vm.space.read(me, PropAddr::scalar(prop))?)
    } else {
        false
    };
    let resource_data_empty = if let Some(prop) = c.vm.space.prop(class, "ResourceData") {
        if c.vm.defs.is_skipped_or_inherited(&c.vm.space, me, prop) {
            return Err(NotYet::not_read(
                format!("{WHAT}: ResourceData was skipped when decoded"),
                RECORD_AI_CLEAR_STATE,
            )
            .into());
        }
        read_array(c.vm, me, "ResourceData", WHAT)?.is_empty()
    } else {
        true
    };
    let is_willow_ai = is_a_loaded(c.vm, me, "WillowGame.WillowAIComponent")?;

    // Step 1 preflight (`NATIVE_AI_CLEAR_STATE.md` §1.2 & §1.5): active CurrentState with bound AI and non-null AIDef.
    if has_current_state && this_ai.is_some() && aidef_opt.is_some() {
        return Err(NotYet::not_ported(CLEAR_STATE_ACTIVE_NOT_PORTED, RECORD_AI_CLEAR_STATE).into());
    }

    // Load-free parent AI component detection (needed for Step 2 resource/unloaded guards and Step 3 root traversal).
    let has_parent = if aidef_opt.is_some() || is_willow_ai {
        detect_parent_ai_component(c.vm, me, this_ai, WHAT)?
    } else {
        false
    };

    // Step 2 preflight (`AIDef` resource release, `Action` pool return, `AIDef.Reset()` ownership, and `AIDef = None`).
    let mut node_list_write: Option<(ObjRef, PropId, Value)> = None;
    let mut clear_aidef = false;
    if let Some(aidef) = aidef_opt {
        if !is_resident(c.vm, aidef)? {
            // Unloaded `AIDef` handle — total load-free guard over `CurrentState`, `ResourceData`, `bInitialized`,
            // and parent AI (`NATIVE_AI_CLEAR_STATE.md` §1.5).
            if has_current_state {
                return Err(NotYet::not_read(CLEAR_STATE_UNLOADED_AIDEF_CURRENT_STATE, RECORD_AI_CLEAR_STATE).into());
            }
            if !resource_data_empty {
                return Err(NotYet::not_read(CLEAR_STATE_UNLOADED_AIDEF_RESOURCE_DATA, RECORD_AI_CLEAR_STATE).into());
            }
            if initialized || has_parent {
                return Err(NotYet::not_read(
                    format!("{WHAT}: AIDef is not resident (a load is a write)"),
                    RECORD_AI_CLEAR_STATE,
                )
                .into());
            }
            clear_aidef = true;
        } else {
            let aidef_entry = c.vm.space.heap.get(aidef)?;
            let aidef_class = aidef_entry.class;
            // Positive evidence of private per-component ownership: runtime-allocated AND outer-owned by `me`.
            let is_proven_private = matches!(aidef_entry.origin, Origin::Runtime) && aidef_entry.outer == Some(me);
            let Some(p_nodes) = c.vm.space.prop(aidef_class, "NodeList") else {
                return Err(NotYet::not_read(
                    format!("{WHAT}: resident AIDef.NodeList cannot be read"),
                    RECORD_AI_CLEAR_STATE,
                )
                .into());
            };
            if c.vm.defs.is_skipped_or_inherited(&c.vm.space, aidef, p_nodes) {
                return Err(NotYet::not_read(
                    format!("{WHAT}: AIDef.NodeList was skipped when decoded"),
                    RECORD_AI_CLEAR_STATE,
                )
                .into());
            }
            let (_, nodes_kind) = scalar_prop(c.vm, aidef, "NodeList", WHAT)?;
            let PropKind::Array(node_elem_kind) = nodes_kind else {
                return Err(script_err(WHAT, "AIDef.NodeList: expected dynamic array property"));
            };
            let PropKind::Struct(node_ty) = *node_elem_kind else {
                return Err(script_err(WHAT, "AIDef.NodeList: expected array of AITreeData structs"));
            };
            let nodes = c
                .vm
                .space
                .read(aidef, PropAddr::scalar(p_nodes))?
                .elements()
                .ok_or_else(|| script_err(WHAT, "AIDef.NodeList: expected array"))?
                .to_vec();

            let mut any_resource = false;
            let mut any_action = false;
            let mut any_resettable_state = false;
            let mut reset_nodes = Vec::with_capacity(nodes.len());

            for node in &nodes {
                let s = node
                    .as_struct()
                    .ok_or_else(|| script_err(WHAT, "AIDef.NodeList entry: expected AITreeData struct"))?;
                if s.ty != node_ty {
                    return Err(script_err(WHAT, "AIDef.NodeList entry: unexpected struct type"));
                }
                let mut fields = s.fields.clone();

                // Check `Resource` (if declared on AITreeData; never swallow truncated/malformed fields).
                if let Some((f_res, k_res)) = opt_struct_field_index(c.vm, s, node_ty, "Resource", WHAT)? {
                    if !matches!(k_res, PropKind::Object { .. }) {
                        return Err(script_err(WHAT, "AITreeData.Resource: expected object field"));
                    }
                    match s.fields.get(f_res) {
                        Some(Value::Object(Some(_))) => any_resource = true,
                        Some(Value::Object(None) | Value::None) => {}
                        Some(other) => {
                            return Err(script_err(
                                WHAT,
                                format!("AITreeData.Resource: expected object, found {}", other.kind_name()),
                            ));
                        }
                        None => return Err(script_err(WHAT, "AITreeData: missing slot for Resource")),
                    }
                }

                // Check `Action` (`TheAIFactory` action pool return is not ported in Off).
                if let Some((f_act, k_act)) = opt_struct_field_index(c.vm, s, node_ty, "Action", WHAT)? {
                    if !matches!(k_act, PropKind::Object { .. } | PropKind::Interface { .. }) {
                        return Err(script_err(WHAT, "AITreeData.Action: expected object or interface field"));
                    }
                    match s.fields.get(f_act) {
                        Some(Value::Object(Some(_)) | Value::Interface(Some(_))) => any_action = true,
                        Some(Value::Object(None) | Value::Interface(None) | Value::None) => {}
                        Some(other) => {
                            return Err(script_err(
                                WHAT,
                                format!("AITreeData.Action: expected object or interface, found {}", other.kind_name()),
                            ));
                        }
                        None => return Err(script_err(WHAT, "AITreeData: missing slot for Action")),
                    }
                }

                // Check and build reset for `AI`, `NextTimedRun`, `NextTimedFail`.
                if let Some((f_ai, k_ai)) = opt_struct_field_index(c.vm, s, node_ty, "AI", WHAT)? {
                    if !matches!(k_ai, PropKind::Object { .. } | PropKind::Interface { .. }) {
                        return Err(script_err(WHAT, "AITreeData.AI: expected object or interface field"));
                    }
                    match s.fields.get(f_ai) {
                        Some(Value::Interface(Some(_)) | Value::Object(Some(_))) => {
                            any_resettable_state = true;
                            let slot = fields
                                .get_mut(f_ai)
                                .ok_or_else(|| script_err(WHAT, "AITreeData: missing slot for AI"))?;
                            *slot = null_for_ref_kind(&k_ai);
                        }
                        Some(Value::Interface(None) | Value::Object(None) | Value::None) => {}
                        Some(other) => {
                            return Err(script_err(
                                WHAT,
                                format!("AITreeData.AI: expected object or interface, found {}", other.kind_name()),
                            ));
                        }
                        None => return Err(script_err(WHAT, "AITreeData: missing slot for AI")),
                    }
                }
                for timer_name in ["NextTimedRun", "NextTimedFail"] {
                    if let Some((f_t, k_t)) = opt_struct_field_index(c.vm, s, node_ty, timer_name, WHAT)? {
                        if !matches!(k_t, PropKind::Float) {
                            return Err(script_err(WHAT, format!("AITreeData.{timer_name}: expected float field")));
                        }
                        match s.fields.get(f_t) {
                            Some(Value::Float(f)) if *f != 0.0 => {
                                any_resettable_state = true;
                                let slot = fields
                                    .get_mut(f_t)
                                    .ok_or_else(|| script_err(WHAT, format!("AITreeData: missing slot for {timer_name}")))?;
                                *slot = Value::Float(0.0);
                            }
                            Some(Value::Float(_)) => {}
                            Some(other) => {
                                return Err(script_err(
                                    WHAT,
                                    format!("AITreeData.{timer_name}: expected float, found {}", other.kind_name()),
                                ));
                            }
                            None => return Err(script_err(WHAT, format!("AITreeData: missing slot for {timer_name}"))),
                        }
                    }
                }
                reset_nodes.push(Value::Struct(Rc::new(StructValue { ty: s.ty, fields })));
            }

            // Step 2a: non-null Resource with bound AI and (non-empty ResourceData or parent AI) -> NotPorted.
            if this_ai.is_some() && any_resource && (!resource_data_empty || has_parent) {
                return Err(NotYet::not_ported(CLEAR_STATE_RESOURCE_NOT_PORTED, RECORD_AI_CLEAR_STATE).into());
            }

            // Step 2b: non-null Action on any node -> NotPorted (TheAIFactory action pool return).
            if any_action {
                return Err(NotYet::not_ported(CLEAR_STATE_ACTION_NOT_PORTED, RECORD_AI_CLEAR_STATE).into());
            }

            // Step 2c: non-default AI/timers require positive evidence of private per-component ownership.
            if any_resettable_state {
                if !is_proven_private {
                    return Err(NotYet::not_ported(CLEAR_STATE_OWNERSHIP_NOT_PORTED, RECORD_AI_CLEAR_STATE).into());
                }
                node_list_write = Some((aidef, p_nodes, Value::Array(Rc::new(reset_nodes))));
            }
            clear_aidef = true;
        }
    }

    // Step 3 preflight (`WillowAIComponent.ClearState`, §1.3 & §1.5): all parent/leader/liveness checks complete
    // before ANY write so every refusal leaves zero writes across Steps 1–3.
    let mut step3_clear_target_first: Option<(ObjRef, PropId, Value)> = None;
    let mut step3_prune_formation: Option<(ObjRef, PropId, Value)> = None;
    let mut step3_clear_target_second: Option<(ObjRef, PropId, Value)> = None;
    if is_willow_ai {
        if has_parent {
            return Err(NotYet::not_read(CLEAR_STATE_PARENT_NOT_READ, RECORD_AI_CLEAR_STATE).into());
        }
        let root = me;
        let (p_tgt, k_tgt, cur_target) = read_required_leader(c.vm, root, "TargetLeader", WHAT)?;
        let (p_form, k_form, cur_formation) = read_required_leader(c.vm, root, "FormationLeader", WHAT)?;

        let clear_target_on_target_match = this_ai.is_some() && cur_target == this_ai;
        let prune_formation_leader = if let Some(fl) = cur_formation {
            require_resident(c.vm, fl, "FormationLeader", WHAT, RECORD_AI_CLEAR_STATE)?;
            c.vm.space.heap.get(fl)?.destroyed
                || read_opt_bool_if_declared(c.vm, fl, "bDeleteMe", WHAT)?
                || read_opt_bool_if_declared(c.vm, fl, "bPendingDelete", WHAT)?
        } else {
            false
        };
        let effective_formation_leader = if prune_formation_leader { None } else { cur_formation };
        let clear_target_on_formation_match = this_ai.is_some() && effective_formation_leader == this_ai;

        if clear_target_on_target_match {
            step3_clear_target_first = Some((root, p_tgt, null_for_ref_kind(&k_tgt)));
        }
        if prune_formation_leader {
            step3_prune_formation = Some((root, p_form, null_for_ref_kind(&k_form)));
        }
        if clear_target_on_formation_match {
            // Native quirk (§1.3, UNVERIFIED in game): FormationLeader == this.AI clears TargetLeader a second time.
            step3_clear_target_second = Some((root, p_tgt, null_for_ref_kind(&k_tgt)));
        }
    }

    // Write-free preflight dry-run of every planned write before committing anything.
    if let Some((aidef, p_nodes, ref val)) = node_list_write {
        check_write(c.vm, aidef, p_nodes, val, WHAT)?;
    }
    if clear_aidef {
        check_write(c.vm, me, p_aidef, &Value::Object(None), WHAT)?;
    }
    if let Some((root, p_tgt, ref val)) = step3_clear_target_first {
        check_write(c.vm, root, p_tgt, val, WHAT)?;
    }
    if let Some((root, p_form, ref val)) = step3_prune_formation {
        check_write(c.vm, root, p_form, val, WHAT)?;
    }
    if let Some((root, p_tgt, ref val)) = step3_clear_target_second {
        check_write(c.vm, root, p_tgt, val, WHAT)?;
    }

    // Commit in exact §1.5 item 5 order: Step 2 (`NodeList` reset, `AIDef = None`) then Step 3
    // (`TargetLeader` match, `FormationLeader` dead prune, `FormationLeader` match -> `TargetLeader = None`).
    if let Some((aidef, p_nodes, val)) = node_list_write {
        c.vm.space.write(aidef, PropAddr::scalar(p_nodes), val)?;
    }
    if clear_aidef {
        c.vm.space.write(me, PropAddr::scalar(p_aidef), Value::Object(None))?;
    }
    if let Some((root, p_tgt, val)) = step3_clear_target_first {
        c.vm.space.write(root, PropAddr::scalar(p_tgt), val)?;
    }
    if let Some((root, p_form, val)) = step3_prune_formation {
        c.vm.space.write(root, PropAddr::scalar(p_form), val)?;
    }
    if let Some((root, p_tgt, val)) = step3_clear_target_second {
        c.vm.space.write(root, PropAddr::scalar(p_tgt), val)?;
    }
    Ok(Value::None)
}

// ---------------------------------------------------------------------------------------------------------------
// 8. WillowAIPawn.AddHitLocation(vector) & PlayHardFlinch(...) (NATIVE_ADD_HIT_LOCATION.md; UNVERIFIED)
// ---------------------------------------------------------------------------------------------------------------

/// Looks up an optional field on a verified struct value: returns `Ok(None)` only if the field is not declared on
/// `expected_ty`'s layout; refuses with `VmError::Script` if declared as non-scalar (`array_dim != 1`) or if the
/// runtime `StructValue` is truncated.
fn opt_struct_field_index(
    vm: &Vm,
    s: &StructValue,
    expected_ty: StructId,
    name: &str,
    what: &str,
) -> Result<Option<(usize, PropKind)>, VmError> {
    if s.ty != expected_ty {
        return Err(script_err(what, format!("unexpected struct type for field {name}")));
    }
    let layout = vm
        .space
        .classes
        .struct_layout(expected_ty)
        .ok_or_else(|| script_err(what, format!("struct layout missing for {name}")))?;
    let Some(id) = vm.space.names.find(name) else {
        return Ok(None);
    };
    let Some((idx, decl)) = layout.field(id) else {
        return Ok(None);
    };
    if decl.array_dim != 1 {
        return Err(script_err(
            what,
            format!("{name}: expected scalar struct field (array_dim == 1), found {}", decl.array_dim),
        ));
    }
    let i = usize::try_from(idx).map_err(|_| script_err(what, format!("bad field index for {name}")))?;
    if i >= s.fields.len() {
        return Err(script_err(what, format!("struct missing slot for {name}")));
    }
    Ok(Some((i, decl.kind.clone())))
}

fn struct_field_index(vm: &Vm, v: &Value, name: &str, what: &str) -> Result<(usize, PropKind), VmError> {
    let s = v
        .as_struct()
        .ok_or_else(|| script_err(what, format!("expected struct for field {name}, found {}", v.kind_name())))?;
    let id = vm
        .space
        .names
        .find(name)
        .ok_or_else(|| script_err(what, format!("struct declares no field {name}")))?;
    let layout = vm
        .space
        .classes
        .struct_layout(s.ty)
        .ok_or_else(|| script_err(what, format!("struct layout missing for {name}")))?;
    let (idx, decl) = layout
        .field(id)
        .ok_or_else(|| script_err(what, format!("struct declares no field {name}")))?;
    if decl.array_dim != 1 {
        return Err(script_err(
            what,
            format!("{name}: expected scalar struct field (array_dim == 1), found {}", decl.array_dim),
        ));
    }
    let i = usize::try_from(idx).map_err(|_| script_err(what, format!("bad field index for {name}")))?;
    if i >= s.fields.len() {
        return Err(script_err(what, format!("struct missing slot for {name}")));
    }
    Ok((i, decl.kind.clone()))
}

fn read_vector_xyz_typed(
    vm: &Vm,
    v: &Value,
    expected_ty: Option<StructId>,
    label: &str,
    what: &str,
) -> Result<(f32, f32, f32), VmError> {
    let s = v
        .as_struct()
        .ok_or_else(|| script_err(what, format!("{label}: expected vector struct, found {}", v.kind_name())))?;
    if let Some(ty) = expected_ty
        && s.ty != ty
    {
        return Err(script_err(what, format!("{label}: unexpected struct type")));
    }
    let axis = |name: &str| -> Result<f32, VmError> {
        let (idx, kind) = struct_field_index(vm, v, name, what)?;
        if !matches!(kind, PropKind::Float) {
            return Err(script_err(what, format!("{label}.{name}: expected float field")));
        }
        match s.fields.get(idx) {
            Some(Value::Float(f)) if f.is_finite() => Ok(*f),
            Some(Value::Float(f)) => Err(script_err(what, format!("{label}.{name}: non-finite float ({f})"))),
            Some(other) => Err(script_err(
                what,
                format!("{label}.{name}: expected float, found {}", other.kind_name()),
            )),
            None => Err(script_err(what, format!("{label}: missing slot for {name}"))),
        }
    };
    Ok((axis("X")?, axis("Y")?, axis("Z")?))
}

fn build_vector_value(
    vm: &Vm,
    template: &Value,
    expected_ty: StructId,
    xyz: (f32, f32, f32),
    what: &str,
) -> Result<Value, VmError> {
    let s = template
        .as_struct()
        .ok_or_else(|| script_err(what, format!("DamageLocationInfo.Location: expected vector struct, found {}", template.kind_name())))?;
    if s.ty != expected_ty {
        return Err(script_err(what, "DamageLocationInfo.Location: unexpected struct type"));
    }
    let mut fields = s.fields.clone();
    for (name, val) in [("X", xyz.0), ("Y", xyz.1), ("Z", xyz.2)] {
        let (idx, kind) = struct_field_index(vm, template, name, what)?;
        if !matches!(kind, PropKind::Float) {
            return Err(script_err(what, format!("DamageLocationInfo.Location.{name}: expected float field")));
        }
        let slot = fields
            .get_mut(idx)
            .ok_or_else(|| script_err(what, format!("DamageLocationInfo.Location: missing slot for {name}")))?;
        *slot = Value::Float(val);
    }
    Ok(Value::Struct(Rc::new(StructValue { ty: s.ty, fields })))
}

fn add_hit_location(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowAIPawn.AddHitLocation";
    let me = this(c, WHAT)?;
    require_resident(c.vm, me, "receiver", WHAT, RECORD_ADD_HIT_LOC)?;
    if !c.has(0) {
        return Err(script_err(WHAT, "missing HitLocation argument"));
    }
    let expected_hit_ty = match c.vm.function(c.function).and_then(|d| d.params.first()) {
        Some(p) if p.array_dim == 1 => match p.kind {
            PropKind::Struct(ty) => ty,
            _ => return Err(script_err(WHAT, "HitLocation parameter is not declared as a struct")),
        },
        _ => return Err(script_err(WHAT, "HitLocation parameter declaration missing or non-scalar")),
    };
    let (hit_x, hit_y, hit_z) = read_vector_xyz_typed(c.vm, c.arg(0)?, Some(expected_hit_ty), "HitLocation", WHAT)?;

    let (_, body_opt) = read_obj(c.vm, me, "BodyClass", WHAT)?;
    let Some(mut root_body) = body_opt else {
        return Ok(Value::None);
    };

    // Unconditional walk through `AnimationParentBody` to the root ancestor (NATIVE_ADD_HIT_LOCATION.md §1.1).
    let mut visited = BTreeSet::new();
    loop {
        if !visited.insert(root_body) || visited.len() > BODY_CHAIN_LIMIT {
            return Err(script_err(WHAT, "BodyClass AnimationParentBody cycle or depth exceeded"));
        }
        let label = if visited.len() == 1 {
            "BodyClass"
        } else {
            "BodyClass.AnimationParentBody"
        };
        require_resident(c.vm, root_body, label, WHAT, RECORD_ADD_HIT_LOC)?;
        let (_, parent) = read_obj(c.vm, root_body, "AnimationParentBody", WHAT)?;
        match parent {
            Some(p) => root_body = p,
            None => break,
        }
    }

    let (_, show_damage) = read_bool(c.vm, root_body, "bShowDamageLocations", WHAT)?;
    if !show_damage {
        return Ok(Value::None);
    }

    let (_, world_opt) = read_obj(c.vm, me, "WorldInfo", WHAT)?;
    let Some(world) = world_opt else {
        return Ok(Value::None);
    };
    require_resident(c.vm, world, "WorldInfo", WHAT, RECORD_ADD_HIT_LOC)?;
    let (_, now) = read_finite_float(c.vm, world, "TimeSeconds", WHAT)?;
    let (_, damage_location_time) = read_finite_float(c.vm, root_body, "DamageLocationTime", WHAT)?;

    let (p_info, info_kind) = scalar_prop(c.vm, me, "DamageLocationInfo", WHAT)?;
    let PropKind::Struct(expected_info_ty) = info_kind else {
        return Err(script_err(WHAT, "DamageLocationInfo: expected DamageLocationData struct property"));
    };
    let info_val = c.vm.space.read(me, PropAddr::scalar(p_info))?.clone();
    let info_sv = info_val
        .as_struct()
        .ok_or_else(|| script_err(WHAT, format!("DamageLocationInfo: expected struct, found {}", info_val.kind_name())))?;
    if info_sv.ty != expected_info_ty {
        return Err(script_err(WHAT, "DamageLocationInfo: unexpected struct type"));
    }
    let (f_time, k_time) = struct_field_index(c.vm, &info_val, "Time", WHAT)?;
    if !matches!(k_time, PropKind::Float) {
        return Err(script_err(WHAT, "DamageLocationInfo.Time: expected float field"));
    }
    let (f_loc, k_loc) = struct_field_index(c.vm, &info_val, "Location", WHAT)?;
    let PropKind::Struct(expected_info_loc_ty) = k_loc else {
        return Err(script_err(WHAT, "DamageLocationInfo.Location: expected vector struct field"));
    };
    let prev_time = match info_sv.fields.get(f_time) {
        Some(Value::Float(f)) if f.is_finite() => *f,
        Some(Value::Float(f)) => return Err(script_err(WHAT, format!("DamageLocationInfo.Time: non-finite float ({f})"))),
        Some(other) => {
            return Err(script_err(
                WHAT,
                format!("DamageLocationInfo.Time: expected float, found {}", other.kind_name()),
            ));
        }
        None => return Err(script_err(WHAT, "DamageLocationInfo: missing slot for Time")),
    };

    let (p_loc, loc_kind) = scalar_prop(c.vm, me, "Location", WHAT)?;
    let PropKind::Struct(expected_loc_ty) = loc_kind else {
        return Err(script_err(WHAT, "Location: expected vector struct property"));
    };
    let (loc_x, loc_y, loc_z) = read_vector_xyz_typed(
        c.vm,
        c.vm.space.read(me, PropAddr::scalar(p_loc))?,
        Some(expected_loc_ty),
        "Location",
        WHAT,
    )?;
    let (p_dirty, _) = read_bool(c.vm, me, "bNetDirty", WHAT)?;

    let elapsed = now - prev_time;
    if !elapsed.is_finite() {
        return Err(script_err(WHAT, format!("TimeSeconds - DamageLocationInfo.Time is non-finite ({elapsed})")));
    }
    if elapsed < damage_location_time {
        return Ok(Value::None);
    }

    let rel = (hit_x - loc_x, hit_y - loc_y, hit_z - loc_z);
    if !rel.0.is_finite() || !rel.1.is_finite() || !rel.2.is_finite() {
        return Err(script_err(WHAT, "HitLocation - Location is non-finite"));
    }
    let loc_template = info_sv
        .fields
        .get(f_loc)
        .ok_or_else(|| script_err(WHAT, "DamageLocationInfo: missing slot for Location"))?;
    let new_loc = build_vector_value(c.vm, loc_template, expected_info_loc_ty, rel, WHAT)?;
    let f_loc_u32 = u32::try_from(f_loc).map_err(|_| script_err(WHAT, "bad DamageLocationInfo.Location index"))?;
    let f_time_u32 = u32::try_from(f_time).map_err(|_| script_err(WHAT, "bad DamageLocationInfo.Time index"))?;
    let loc_path = [Step::Field(f_loc_u32)];
    let time_path = [Step::Field(f_time_u32)];
    let new_time = Value::Float(now);

    // Write-free preflight dry-run of all three writes before mutating any state (`#905` @ `f62e48bba` §1.2).
    check_write_in(c.vm, me, p_info, &loc_path, &new_loc, WHAT)?;
    check_write(c.vm, me, p_dirty, &Value::Bool(true), WHAT)?;
    check_write_in(c.vm, me, p_info, &time_path, &new_time, WHAT)?;

    // Commit atomically in exact native order (`#905` @ `f62e48bba` §1.1 & §1.2):
    // 1. DamageLocationInfo.Location = HitLocation - Actor.Location
    // 2. Actor.bNetDirty = true
    // 3. DamageLocationInfo.Time = WorldInfo.TimeSeconds
    c.vm.space.write_in(me, PropAddr::scalar(p_info), &loc_path, new_loc)?;
    c.vm.space.write(me, PropAddr::scalar(p_dirty), Value::Bool(true))?;
    c.vm.space.write_in(me, PropAddr::scalar(p_info), &time_path, new_time)?;
    Ok(Value::None)
}

fn play_hard_flinch(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowAIPawn.PlayHardFlinch";
    let me = this(c, WHAT)?;
    require_resident(c.vm, me, "receiver", WHAT, RECORD_ADD_HIT_LOC)?;

    // Early-exit gates in exact `#905` (`f62e48bba`) §2.1 order:
    // 1. BodyClass == None
    // 2. SMComponent == None (`GearboxPawn.SMComponent` on receiver)
    // 3. MyWillowMind == None
    // 4. MyWillowMind.AIComponent == None (`GearboxMind.AIComponent`)
    // 5. IsDead() (`bDeleteMe || bIsDead`)
    let (_, body_class) = read_obj(c.vm, me, "BodyClass", WHAT)?;
    if body_class.is_none() {
        return Ok(Value::None);
    }
    let (_, sm_comp) = read_obj(c.vm, me, "SMComponent", WHAT)?;
    if sm_comp.is_none() {
        return Ok(Value::None);
    }
    let (_, mind_opt) = read_obj(c.vm, me, "MyWillowMind", WHAT)?;
    let Some(mind) = mind_opt else {
        return Ok(Value::None);
    };
    require_resident(c.vm, mind, "MyWillowMind", WHAT, RECORD_ADD_HIT_LOC)?;
    let (_, ai_comp) = read_obj(c.vm, mind, "AIComponent", WHAT)?;
    if ai_comp.is_none() {
        return Ok(Value::None);
    }
    let (_, delete_me) = read_bool(c.vm, me, "bDeleteMe", WHAT)?;
    let (_, is_dead) = read_bool(c.vm, me, "bIsDead", WHAT)?;
    if delete_me || is_dead {
        return Ok(Value::None);
    }
    Err(NotYet::not_read(PLAY_HARD_FLINCH_NOT_READ, RECORD_ADD_HIT_LOC).into())
}

#[cfg(test)]
#[path = "l3_death_tail_tests.rs"]
mod tests;
