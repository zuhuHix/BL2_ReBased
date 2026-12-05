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
use ow_object::ids::{FuncId, ObjRef, PropAddr, PropId};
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
/// Record for `WillowAIPawn.AddHitLocation` and `WillowAIPawn.PlayHardFlinch`.
pub const RECORD_ADD_HIT_LOC: &str = "docs/verification/NATIVE_ADD_HIT_LOCATION.md";
pub const PLAY_HARD_FLINCH_NOT_READ: &str =
    "WillowAIPawn.PlayHardFlinch: live hard-flinch animation selection and special move";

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
    vm.space
        .heap
        .check_write_in(&vm.space.classes, obj, PropAddr::scalar(prop), &[], value)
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

fn ai_clear_state(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowAIComponent.ClearState";
    let me = this(c, WHAT)?;
    require_resident(c.vm, me, "receiver", WHAT, RECORD_AI_AWARENESS)?;
    let (_, ai_def) = read_obj(c.vm, me, "AIDef", WHAT)?;
    let (_, current_target) = read_obj(c.vm, me, "CurrentTarget", WHAT)?;
    let class = c.vm.space.heap.get(me)?.class;

    let has_active_state = if let Some(prop) = c.vm.space.prop(class, "CurrentState") {
        let decl = c
            .vm
            .space
            .classes
            .decl(prop)
            .ok_or_else(|| script_err(WHAT, "CurrentState has no declaration"))?;
        if decl.array_dim != 1 {
            return Err(script_err(WHAT, "CurrentState: expected scalar"));
        }
        match c.vm.space.read(me, PropAddr::scalar(prop))? {
            Value::Object(o) => o.is_some(),
            Value::None => false,
            Value::Struct(s) => s
                .fields
                .iter()
                .any(|f| matches!(f, Value::Object(Some(_)) | Value::Interface(Some(_)))),
            other => {
                return Err(script_err(
                    WHAT,
                    format!("CurrentState: unexpected kind {}", other.kind_name()),
                ));
            }
        }
    } else {
        false
    };
    let has_targets = if c.vm.space.prop(class, "Targets").is_some() {
        !read_array(c.vm, me, "Targets", WHAT)?.is_empty()
    } else {
        false
    };

    if ai_def.is_some() || current_target.is_some() || has_active_state || has_targets {
        return Err(NotYet::not_read(
            "AIComponent.ClearState: active AI state/target/tree teardown",
            RECORD_AI_AWARENESS,
        )
        .into());
    }

    // WillowAIComponent tail (NATIVE_AI_AWARENESS.md "Leaders, forced target, formations"): clearing self-pointing
    // TargetLeader / FormationLeader links is gated on the component's shutdown state ("unless the object is flagged
    // in a shutdown style way"). That shutdown flag is not decoded/modelled yet, so if either link points at `me`,
    // refuse with NotRead before either write; when neither points at `me`, no write occurs in either state.
    if is_a_loaded(c.vm, me, "WillowGame.WillowAIComponent")? {
        let mut needs_self_clear = false;
        for field_name in ["TargetLeader", "FormationLeader"] {
            if c.vm.space.prop(class, field_name).is_some() {
                let (_, cur) = read_obj_or_iface(c.vm, me, field_name, WHAT)?;
                if cur == Some(me) {
                    needs_self_clear = true;
                }
            }
        }
        if needs_self_clear {
            return Err(NotYet::not_read(
                "WillowAIComponent.ClearState: shutdown-state gate for clearing self-pointing TargetLeader/FormationLeader",
                RECORD_AI_AWARENESS,
            )
            .into());
        }
    }
    Ok(Value::None)
}

// ---------------------------------------------------------------------------------------------------------------
// 8. WillowAIPawn.AddHitLocation(vector) & PlayHardFlinch(...) (NATIVE_ADD_HIT_LOCATION.md; UNVERIFIED)
// ---------------------------------------------------------------------------------------------------------------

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

fn read_vector_xyz(vm: &Vm, v: &Value, label: &str, what: &str) -> Result<(f32, f32, f32), VmError> {
    let s = v
        .as_struct()
        .ok_or_else(|| script_err(what, format!("{label}: expected vector struct, found {}", v.kind_name())))?;
    let axis = |name: &str| -> Result<f32, VmError> {
        let (idx, kind) = struct_field_index(vm, v, name, what)?;
        if !matches!(kind, PropKind::Float) {
            return Err(script_err(what, format!("{label}.{name}: expected float field")));
        }
        match s.fields[idx] {
            Value::Float(f) if f.is_finite() => Ok(f),
            Value::Float(f) => Err(script_err(what, format!("{label}.{name}: non-finite float ({f})"))),
            ref other => Err(script_err(
                what,
                format!("{label}.{name}: expected float, found {}", other.kind_name()),
            )),
        }
    };
    Ok((axis("X")?, axis("Y")?, axis("Z")?))
}

fn build_vector_value(vm: &Vm, template: &Value, xyz: (f32, f32, f32), what: &str) -> Result<Value, VmError> {
    let s = template
        .as_struct()
        .ok_or_else(|| script_err(what, format!("DamageLocationInfo.Location: expected vector struct, found {}", template.kind_name())))?;
    let mut fields = s.fields.clone();
    for (name, val) in [("X", xyz.0), ("Y", xyz.1), ("Z", xyz.2)] {
        let (idx, kind) = struct_field_index(vm, template, name, what)?;
        if !matches!(kind, PropKind::Float) {
            return Err(script_err(what, format!("DamageLocationInfo.Location.{name}: expected float field")));
        }
        fields[idx] = Value::Float(val);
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
    let (hit_x, hit_y, hit_z) = read_vector_xyz(c.vm, c.arg(0)?, "HitLocation", WHAT)?;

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
    if !matches!(info_kind, PropKind::Struct(_)) {
        return Err(script_err(WHAT, "DamageLocationInfo: expected DamageLocationData struct property"));
    }
    let info_val = c.vm.space.read(me, PropAddr::scalar(p_info))?.clone();
    let (f_time, k_time) = struct_field_index(c.vm, &info_val, "Time", WHAT)?;
    if !matches!(k_time, PropKind::Float) {
        return Err(script_err(WHAT, "DamageLocationInfo.Time: expected float field"));
    }
    let (f_loc, k_loc) = struct_field_index(c.vm, &info_val, "Location", WHAT)?;
    if !matches!(k_loc, PropKind::Struct(_)) {
        return Err(script_err(WHAT, "DamageLocationInfo.Location: expected vector struct field"));
    }
    let info_sv = info_val.as_struct().expect("validated struct above");
    let prev_time = match info_sv.fields[f_time] {
        Value::Float(f) if f.is_finite() => f,
        Value::Float(f) => return Err(script_err(WHAT, format!("DamageLocationInfo.Time: non-finite float ({f})"))),
        ref other => {
            return Err(script_err(
                WHAT,
                format!("DamageLocationInfo.Time: expected float, found {}", other.kind_name()),
            ));
        }
    };

    let (p_loc, loc_kind) = scalar_prop(c.vm, me, "Location", WHAT)?;
    if !matches!(loc_kind, PropKind::Struct(_)) {
        return Err(script_err(WHAT, "Location: expected vector struct property"));
    }
    let (loc_x, loc_y, loc_z) = read_vector_xyz(c.vm, c.vm.space.read(me, PropAddr::scalar(p_loc))?, "Location", WHAT)?;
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
    let new_loc = build_vector_value(c.vm, &info_sv.fields[f_loc], rel, WHAT)?;
    let mut new_fields = info_sv.fields.clone();
    new_fields[f_loc] = new_loc;
    new_fields[f_time] = Value::Float(now);
    let new_info = Value::Struct(Rc::new(StructValue { ty: info_sv.ty, fields: new_fields }));

    // Write-free preflight dry-run of both writes before mutating any state.
    check_write(c.vm, me, p_info, &new_info, WHAT)?;
    check_write(c.vm, me, p_dirty, &Value::Bool(true), WHAT)?;

    c.vm.space.write(me, PropAddr::scalar(p_info), new_info)?;
    c.vm.space.write(me, PropAddr::scalar(p_dirty), Value::Bool(true))?;
    Ok(Value::None)
}

fn play_hard_flinch(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const WHAT: &str = "WillowAIPawn.PlayHardFlinch";
    let me = this(c, WHAT)?;
    require_resident(c.vm, me, "receiver", WHAT, RECORD_ADD_HIT_LOC)?;

    // Early-exit gates (`NATIVE_ADD_HIT_LOCATION.md` §2.1; cooked `GearboxPawn.SMComponent` verified in
    // `GearboxFramework.upk`, as `WillowMind` / `GearboxMind` declare no `SpecialMoveComponent` property).
    let (_, body_class) = read_obj(c.vm, me, "BodyClass", WHAT)?;
    if body_class.is_none() {
        return Ok(Value::None);
    }
    let (_, controller) = read_obj(c.vm, me, "Controller", WHAT)?;
    if controller.is_none() {
        return Ok(Value::None);
    }
    let (_, mind_opt) = read_obj(c.vm, me, "MyWillowMind", WHAT)?;
    let Some(mind) = mind_opt else {
        return Ok(Value::None);
    };
    let (_, sm_comp) = read_obj(c.vm, me, "SMComponent", WHAT)?;
    if sm_comp.is_none() {
        return Ok(Value::None);
    }
    let (_, delete_me) = read_bool(c.vm, me, "bDeleteMe", WHAT)?;
    let (_, is_dead) = read_bool(c.vm, me, "bIsDead", WHAT)?;
    if delete_me || is_dead {
        return Ok(Value::None);
    }
    require_resident(c.vm, mind, "MyWillowMind", WHAT, RECORD_ADD_HIT_LOC)?;
    Err(NotYet::not_read(PLAY_HARD_FLINCH_NOT_READ, RECORD_ADD_HIT_LOC).into())
}

#[cfg(test)]
#[path = "l3_death_tail_tests.rs"]
mod tests;
