//! Owner: lane W6-COMBAT. The damage pipeline natives: `WillowDamagePipeline.AdjustDamage` and the damage type
//! definition's two modifier natives. Port of the `AdjustDamage` half of `src/combat_hit.cpp`. AI-assisted (Claude
//! Code).
//!
//! **AdjustDamage** follows NATIVE_COMBAT_GROUNDWORK.md section 3.2's stage order; every stage is **UNVERIFIED**
//! unless a live row confirms it. Written here, as in the C++: the stages a player hit on an AI pawn can reach (level
//! difference, damage source, instigator damage type, hit region and crit, intrinsic armor, damage surface x element)
//! and, for an AI instigator's blow on the player (plan step S-e), the AI damage scale of stage 1. Left out and said
//! so in the events: the AI weapon scales, backstab, first/last shot, reflection, the shield stage, the hit-region
//! cap, averted death and the protection timer. The result goes into the summary's `FinalDamage` and the summary is
//! returned; the out arguments are not written (the live call showed them unset). In `ParityMode::Off` each stage left out is `NotYet` where it would
//! apply (the AI weapon scales, a globals definition without `GlobalAIDamageScale`, the shield stage, the impact
//! definition's per-material modifier, a damage surface no region names, the hit-region cap, averted death, the
//! protection timer); `ParityMode::Reference` says it in the events as the C++ does and goes on.
//!
//! **The 6.1 row "a property reading 0 with base 0 is the identity 1"** (architecture section 6.1, owner W6-COMBAT).
//! `GetPawnDamageTypeModifier` reads the pawn's attribute that the damage type names. The VM does not run the stock
//! spawn that initialises the pawn's attributes (`PopulationFactoryBalancedAIPawn.ApplyAttributeStartingValues`, not
//! read), so the C++ reads a value of 0 with a base value of 0 as uninitialised, i.e. 1. That reading is
//! `ParityMode::Reference` only ([`resistance`]); in `ParityMode::Off` such a value is `NotYet { NotRead }` naming the
//! start-up values, and any other value is the pawn's as read. The same holds for the critical-hit bonus of stage 7:
//! Off reads the instigator's value, and a value of 0 with base 0 is `NotYet { NeedsRealGame(8) }` (architecture
//! question 8: Maya's crit multiplier source; her stored base is 0); Reference reads it as the C++ does (the value,
//! 1 when the class does not declare it).

use ow_core::{NotYet, ParityMode};
use ow_object::ids::{ClassId, ObjRef};
use ow_object::value::Value;
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;

use crate::hit::access::{
    error, field, g5, get, integer, number, object, path_of, set_field, to_f32, truth,
};
use crate::hit::{
    SOURCE_CLASSES, arg_object, attribute, bind_fn, call_method, evaluate_for, globals, hit_region,
    is_player_controller, level_of, note, note_once, this,
};

/// The record of the stages.
pub const RECORD: &str =
    "NATIVE_COMBAT_GROUNDWORK.md section 3.2; NATIVE_DAMAGE_DEATH.md sections 1 and 6";
/// The record of the 6.1 row.
pub const RECORD_START_UP: &str = "PopulationFactoryBalancedAIPawn.ApplyAttributeStartingValues (not read; architecture section 6.1)";

/// A victim below this share of its maximum is "injured" for the summary and the melee stage.
pub const INJURED_SHARE: f32 = 0.3;
/// The victim's amplify modifier applies above this value.
pub const AMPLIFY_THRESHOLD: f32 = 1.0001;
/// The `EDamageType` names of the instigator element modifiers (`Instigated<Name>DamageModifier`), by enum value.
pub const ELEMENT_MODIFIERS: [Option<&str>; 8] = [
    None,
    Some("Incindiary"),
    Some("Shock"),
    Some("Explosive"),
    Some("Corrosive"),
    Some("Impact"),
    None,
    Some("Amp"),
];

pub(crate) fn register(vm: &mut Vm) -> Result<(), VmError> {
    // GetSurfaceDamageTypeModifier(surface, instigator) and GetPawnDamageTypeModifier(pawn) (DD section 6).
    bind_fn(
        vm,
        "Engine.DamageTypeDefinition.GetSurfaceDamageTypeModifier",
        |c| {
            let me = this(c, "GetSurfaceDamageTypeModifier")?;
            let surface = integer(c.arg(0)?);
            let instigator = arg_object(c, 1)?;
            Ok(Value::Float(surface_modifier(
                c.vm, me, surface, instigator,
            )?))
        },
    )?;
    bind_fn(
        vm,
        "Engine.DamageTypeDefinition.GetPawnDamageTypeModifier",
        |c| {
            let me = this(c, "GetPawnDamageTypeModifier")?;
            Ok(Value::Float(match arg_object(c, 0)? {
                Some(pawn) => resistance(c.vm, pawn, me)?,
                None => 1.0,
            }))
        },
    )
}

/// The damage type's modifier of surface `surface` (1 flesh, 2 armor, 3 shield) evaluated with `instigator` as the
/// context source; 1 for another surface or a definition without that field.
pub fn surface_modifier(
    vm: &mut Vm,
    damage_type: ObjRef,
    surface: i64,
    instigator: Option<ObjRef>,
) -> Result<f32, VmError> {
    let field_name = match surface {
        1 => "FleshDamageModifier",
        2 => "ArmorDamageModifier",
        3 => "ShieldDamageModifier",
        _ => return Ok(1.0),
    };
    match get(vm, damage_type, field_name)? {
        Some(data) => evaluate_for(vm, &data, instigator),
        None => Ok(1.0),
    }
}

/// `GetPawnDamageTypeModifier` (DD section 6): the value of the pawn's attribute that the damage type names
/// (`CharacterDamageTypeModifierAttribute`), the pawn's property of the attribute's own name. A damage type naming
/// none is 1; a pawn whose class does not declare it is [`attribute`]'s rule; 0 with a base of 0 is the 6.1 row
/// (module documentation).
pub fn resistance(vm: &mut Vm, pawn: ObjRef, damage_type: ObjRef) -> Result<f32, VmError> {
    let Some(named) = object(vm, damage_type, "CharacterDamageTypeModifierAttribute")? else {
        return Ok(1.0);
    };
    let path = path_of(vm, Some(named));
    let leaf = path
        .rsplit_once('.')
        .map_or(path.as_str(), |(_, l)| l)
        .to_string();
    let Some(value) = get(vm, pawn, &leaf)? else {
        return attribute(vm, pawn, &leaf, 1.0);
    };
    let base = get(vm, pawn, &format!("{leaf}BaseValue"))?;
    if number(&value) == 0.0 && base.as_ref().is_none_or(|b| number(b) == 0.0) {
        return match vm.parity {
            ParityMode::Reference => Ok(1.0),
            ParityMode::Off => Err(NotYet::not_read(
                format!("the pawn's {leaf}: 0 with a base of 0, i.e. not initialised by the start-up values"),
                RECORD_START_UP,
            )
            .into()),
        };
    }
    Ok(to_f32(number(&value)))
}

/// How a stage `AdjustDamage` leaves out is missing in `ParityMode::Off`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Gap {
    /// The stage's rule is read but not written here.
    NotPorted,
    /// The data or rule the stage needs is not read.
    NotRead,
}

/// A stage `AdjustDamage` leaves out (module documentation): `ParityMode::Reference` says it as the C++ does
/// (`note: <text>`, once under `once` when the C++ says it once) and goes on; `ParityMode::Off` is `NotYet`.
fn left_out(vm: &mut Vm, once: Option<&str>, text: &str, gap: Gap) -> Result<(), VmError> {
    match (vm.parity, gap) {
        (ParityMode::Reference, _) => match once {
            Some(key) => note_once(vm, key, text),
            None => note(vm, format!("note: {text}")),
        },
        (ParityMode::Off, Gap::NotPorted) => {
            Err(NotYet::not_ported(text.to_string(), RECORD).into())
        }
        (ParityMode::Off, Gap::NotRead) => Err(NotYet::not_read(text.to_string(), RECORD).into()),
    }
}

/// The critical-hit bonus of the instigator (stage 7, module documentation).
fn crit_bonus(vm: &mut Vm, instigator: ObjRef, melee: bool) -> Result<f32, VmError> {
    let name = if melee {
        "CurrentMeleeCriticalHitBonus"
    } else {
        "CurrentInstantHitCriticalHitBonus"
    };
    if vm.parity == ParityMode::Off
        && let Some(v) = get(vm, instigator, name)?
    {
        let base = get(vm, instigator, &format!("{name}BaseValue"))?;
        if number(&v) == 0.0 && base.as_ref().is_none_or(|b| number(b) == 0.0) {
            return Err(NotYet::needs_real_game(
                format!("the critical-hit bonus {name}: 0 with a base of 0 (its source is unread)"),
                8,
                RECORD,
            )
            .into());
        }
    }
    attribute(vm, instigator, name, 1.0)
}

/// The damage source kind (an index into [`SOURCE_CLASSES`], `None` for any other class): the last class of the
/// table the source derives from, as the C++ loop leaves it.
fn source_kind(vm: &mut Vm, source: Option<ClassId>) -> Option<usize> {
    let source = source?;
    let mut kind = None;
    for (i, (path, _)) in SOURCE_CLASSES.iter().enumerate() {
        if let Ok(base) = vm.find_class(path)
            && vm.space.classes.is_child_of(source, base)
        {
            kind = Some(i);
        }
    }
    kind
}

/// The two skill-event tag lists of the summary (NATIVE_LINKS_13_14.md section 5).
pub const TAG_LISTS: [&str; 2] = ["DamageTakenSkillEventsTriggered", "DamageDealtSkillEventsTriggered"];
/// The end-of-list tag.
pub const TAG_END: u8 = 255;
/// The lists' length.
pub const TAG_LIST_LEN: i32 = 8;
/// The record of the reset.
pub const RECORD_RESET: &str = "NATIVE_LINKS_13_14.md section 5";

/// The declared summary struct of `pipeline` and its two lists' first field indices (NATIVE_LINKS_13_14.md section 5,
/// review r1 of #796): `DamageSummary` a `DamageEventSummary` struct, each list a static array of eight bytes, else
/// `VmError::Script`. Reads only.
pub fn summary_schema(vm: &Vm, pipeline: ObjRef, what: &str) -> Result<(ow_object::ids::StructId, [usize; 2]), VmError> {
    let bad = |m: String| VmError::Script { function: what.to_string(), message: m };
    let class = vm.space.heap.get(pipeline)?.class;
    let p = vm.space.prop(class, "DamageSummary").ok_or_else(|| bad("the pipeline declares no DamageSummary".into()))?;
    let decl = vm.space.classes.decl(p).ok_or_else(|| bad("DamageSummary is undeclared".into()))?;
    let ow_object::layout::PropKind::Struct(ty) = decl.kind else {
        return Err(bad("DamageSummary is not declared as a struct".into()));
    };
    let layout = vm.space.classes.struct_layout(ty).ok_or_else(|| bad("DamageSummary's struct has no layout".into()))?;
    if !layout.path().as_str().ends_with(".DamageEventSummary") && layout.path().as_str() != "DamageEventSummary" {
        return Err(bad(format!("DamageSummary is a {}, not a DamageEventSummary", layout.path().as_str())));
    }
    let mut first = [0usize; 2];
    for (slot, list) in first.iter_mut().zip(TAG_LISTS) {
        let n = vm.space.names.find(list).ok_or_else(|| bad(format!("DamageEventSummary declares no {list}")))?;
        let (i, d) = layout.field(n).ok_or_else(|| bad(format!("DamageEventSummary declares no {list}")))?;
        if !matches!(d.kind, ow_object::layout::PropKind::Byte { .. }) || d.array_dim != TAG_LIST_LEN {
            return Err(bad(format!("{list} is not declared as a static array of eight bytes")));
        }
        *slot = i as usize;
    }
    Ok((ty, first))
}

/// Builds `AdjustDamage`'s freshly reset `DamageEventSummary` in memory (NATIVE_LINKS_13_14.md section 5; Off only,
/// UNVERIFIED): zeroed, then all eight bytes of both tag lists set to 255. Reads only.
fn fresh_summary(vm: &Vm, pipeline: ObjRef) -> Result<Value, VmError> {
    let (ty, first) = summary_schema(vm, pipeline, "WillowDamagePipeline.AdjustDamage")?;
    let mut v = vm.space.classes.zero_value(&ow_object::layout::PropKind::Struct(ty));
    let s = v.struct_mut().ok_or_else(|| error("combat hit: the summary's zero value is not a struct"))?;
    for i in first {
        for k in 0..TAG_LIST_LEN as usize {
            s.fields[i + k] = Value::Byte(TAG_END);
        }
    }
    Ok(v)
}

/// `AdjustDamage`'s reset at entry (NATIVE_LINKS_13_14.md section 5; Off only, UNVERIFIED): the whole summary zeroed,
/// then all eight bytes of both tag lists set to 255. One write; checked first.
#[cfg(test)]
pub(crate) fn reset_summary(vm: &mut Vm, pipeline: ObjRef) -> Result<(), VmError> {
    let v = fresh_summary(vm, pipeline)?;
    crate::hit::access::set(vm, pipeline, "DamageSummary", v)?;
    Ok(())
}

/// The summary fields stages 10, 13 and 15 write in Off (review r1 of #822, item 3; review r1 of #837, item 2:
/// `FinalDamage` validated as a scalar float up front so stage 15 never arms or draws RNG before a missing or
/// fixed-array `FinalDamage`).
pub const STAGE_FIELDS: [&str; 5] = [
    "ShieldReduction",
    "DamageDealtToShields",
    "HitRegionCapReduction",
    "ProtectionTimerReduction",
    "FinalDamage",
];

/// Each of [`STAGE_FIELDS`] declared as a scalar float (`array_dim == 1`) on the summary struct `ty`, else
/// `VmError::Script` (review r1 of #822, item 3; review r2, item 4: checked before the pass writes anything, so no
/// stage's value is dropped silently). Reads only.
pub fn check_stage_fields(vm: &Vm, ty: ow_object::ids::StructId, what: &str) -> Result<(), VmError> {
    let bad = |m: String| VmError::Script { function: what.to_string(), message: m };
    let layout = vm.space.classes.struct_layout(ty).ok_or_else(|| bad("DamageSummary's struct has no layout".into()))?;
    for name in STAGE_FIELDS {
        let d = vm
            .space
            .names
            .find(name)
            .and_then(|n| layout.field(n))
            .map(|(_, d)| d)
            .ok_or_else(|| bad(format!("DamageEventSummary declares no {name}")))?;
        if !matches!(d.kind, ow_object::layout::PropKind::Float) || d.array_dim != 1 {
            return Err(bad(format!("{name} is declared as {:?}[{}], not a scalar float", d.kind, d.array_dim)));
        }
    }
    if let Some((_, d)) = vm.space.names.find("DamageSeverityPercent").and_then(|n| layout.field(n))
        && (!matches!(d.kind, ow_object::layout::PropKind::Float) || d.array_dim != 1)
    {
        return Err(bad(format!("DamageSeverityPercent is declared as {:?}[{}], not a scalar float", d.kind, d.array_dim)));
    }
    Ok(())
}

/// Requires `DamageSeverityPercent` to be declared as a scalar float (`array_dim == 1`) on `DamageEventSummary`
/// (review r1 of #834, finding 5: checked before committing a positive shield hit so severity is never silently
/// dropped). Reads only.
pub fn check_severity_field(vm: &Vm, ty: ow_object::ids::StructId, what: &str) -> Result<(), VmError> {
    let bad = |m: String| VmError::Script { function: what.to_string(), message: m };
    let layout = vm.space.classes.struct_layout(ty).ok_or_else(|| bad("DamageSummary's struct has no layout".into()))?;
    let d = vm
        .space
        .names
        .find("DamageSeverityPercent")
        .and_then(|n| layout.field(n))
        .map(|(_, d)| d)
        .ok_or_else(|| bad("DamageEventSummary declares no DamageSeverityPercent".into()))?;
    if !matches!(d.kind, ow_object::layout::PropKind::Float) || d.array_dim != 1 {
        return Err(bad(format!("DamageSeverityPercent is declared as {:?}[{}], not a scalar float", d.kind, d.array_dim)));
    }
    Ok(())
}

/// Stage 15's entry guards in Off (`NATIVE_STAGE15_ARM_AND_TECH_DEATH.md` section 2.1, reviews r1 and r2 of #837):
/// non-None resident `Engine.Controller` instigator with scalar `bIsPlayer == false`, NOT an instigator whose scalar
/// `Pawn` is an `Engine.Vehicle` (`IsA(Engine.Vehicle)`), AND a resident `WillowGame.WillowPawn` victim whose class
/// resolves `WillowGame.IProtectionTimer` (`Vm::implements_read_only`). Load-free and write-free.
fn protection_applies(vm: &Vm, victim: ObjRef, instigator: Option<ObjRef>) -> Result<bool, VmError> {
    use crate::links34_tail::resident;
    const WHAT: &str = "WillowDamagePipeline.AdjustDamage";
    let Some(instigator) = instigator else { return Ok(false) };
    resident(vm, instigator)?;
    if !crate::combat_music::is_a(vm, instigator, "Engine.Controller")? {
        return Ok(false);
    }
    let class = vm.space.heap.get(instigator)?.class;
    let is_player_prop = vm
        .space
        .prop(class, "bIsPlayer")
        .ok_or_else(|| crate::combat_music::bad(WHAT, "DamageInstigator declares no bIsPlayer"))?;
    match vm.space.classes.decl(is_player_prop) {
        Some(d) if d.array_dim == 1 && matches!(d.kind, ow_object::layout::PropKind::Bool) => {}
        other => {
            return Err(crate::combat_music::bad(
                WHAT,
                format!("DamageInstigator.bIsPlayer is declared as {other:?}, not a scalar bool"),
            ));
        }
    }
    let is_player = match vm.space.read(instigator, ow_object::ids::PropAddr::scalar(is_player_prop))? {
        Value::Bool(b) => *b,
        other => {
            return Err(crate::combat_music::bad(
                WHAT,
                format!("DamageInstigator.bIsPlayer holds {}, not a bool", other.kind_name()),
            ));
        }
    };
    if is_player {
        return Ok(false);
    }
    let pawn_prop = vm
        .space
        .prop(class, "Pawn")
        .ok_or_else(|| crate::combat_music::bad(WHAT, "DamageInstigator declares no Pawn"))?;
    match vm.space.classes.decl(pawn_prop) {
        Some(d) if d.array_dim == 1 && matches!(d.kind, ow_object::layout::PropKind::Object { .. }) => {}
        other => {
            return Err(crate::combat_music::bad(
                WHAT,
                format!("DamageInstigator.Pawn is declared as {other:?}, not a scalar object"),
            ));
        }
    }
    let inst_pawn = match vm.space.read(instigator, ow_object::ids::PropAddr::scalar(pawn_prop))? {
        Value::Object(o) => *o,
        other => {
            return Err(crate::combat_music::bad(
                WHAT,
                format!("DamageInstigator.Pawn holds {}, not an object", other.kind_name()),
            ));
        }
    };
    if let Some(p) = inst_pawn {
        resident(vm, p)?;
        if crate::combat_music::is_a(vm, p, "Engine.Vehicle")? {
            return Ok(false);
        }
    }
    crate::shield_stage::has_protection_timer_victim(vm, victim)
}

/// `WillowDamagePipeline.AdjustDamage(out IncomingDamage, out DamageSeverityPercent, DamagedActor, DamageInstigator,
/// HitLocation, DamageSource, out HitMomentum, out HitInfo)` returning the summary (module documentation). In Off the
/// summary's declarations are checked ([`check_stage_fields`]) and the freshly reset summary is built in memory
/// ([`fresh_summary`]) so stage preflights (including stage 10 `SHIELD_ABSORBED_AMMO`, penetration, and depletion, plus
/// stage 15) run before `pipeline.DamageSummary` is mutated; any refusal after an actual write/load/draw carries the
/// partial-writes prefix via `after_counted_writes`.
pub fn adjust_damage(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    if c.vm.parity != ParityMode::Off {
        return adjust_damage_stages(c, None, None);
    }
    let pipeline = this(c, "AdjustDamage")?;
    // Review of #824 (Sol, r1 + r2) and #840 (Sol, r2 + r3): enforce Off residency (including `pipeline.DamageTypeDef`
    // before stage 4 can trigger a lazy load), read Off victim health, and build the reset `DamageSummary` in memory
    // BEFORE stages run so preflight refusals (including stage 10 `SHIELD_ABSORBED_AMMO`) leave
    // `pipeline.DamageSummary` untouched and unmarked.
    crate::links5_13_14::check_resident(c.vm, pipeline)?;
    if let Some(p) = c.vm.space.prop(c.vm.space.heap.get(pipeline)?.class, "DamageTypeDef")
        && let Value::Object(Some(dt)) = c.vm.space.read(pipeline, ow_object::ids::PropAddr::scalar(p))?
    {
        crate::links5_13_14::check_resident(c.vm, *dt)?;
    }
    if let Some(v) = arg_object(c, 2)? {
        crate::links5_13_14::check_resident(c.vm, v)?;
    }
    if let Some(inst) = arg_object(c, 3)? {
        crate::links5_13_14::check_resident(c.vm, inst)?;
    }
    let (ty, _) = summary_schema(c.vm, pipeline, "WillowDamagePipeline.AdjustDamage")?;
    check_stage_fields(c.vm, ty, "WillowDamagePipeline.AdjustDamage")?;
    let pre_health = match arg_object(c, 2)? {
        Some(v) => Some(crate::links5_13_14::victim_health_off(c.vm, v)?),
        None => Some((0.0, 0.0)),
    };
    let initial_summary = fresh_summary(c.vm, pipeline)?;
    let before = ow_world::pools::Counters::read(c.vm);
    adjust_damage_stages(c, pre_health, Some(initial_summary))
        .map_err(|e| ow_world::pools::after_counted_writes(c.vm, before, e))
}

/// [`adjust_damage`]'s stages.
fn adjust_damage_stages(
    c: &mut NativeCall<'_>,
    pre_health: Option<(f32, f32)>,
    initial_summary: Option<Value>,
) -> Result<Value, VmError> {
    let pipeline = this(c, "AdjustDamage")?;
    let victim = arg_object(c, 2)?;
    let instigator = arg_object(c, 3)?;
    let hit_location_val = if c.arg_count() > 4 {
        Some(c.arg(4)?.clone())
    } else {
        None
    };
    let source = match c.arg(5)? {
        Value::Class(k) => *k,
        _ => None,
    };
    let hit_momentum_val = if c.arg_count() > 6 {
        Some(c.arg(6)?.clone())
    } else {
        None
    };
    let hit_info = if c.arg_count() > 7 {
        c.arg(7)?.clone()
    } else {
        Value::None
    };
    let mut damage = to_f32(number(c.arg(0)?));
    let vm = &mut *c.vm;
    let reset_summary_val = initial_summary.clone();
    let mut summary = match initial_summary {
        Some(s) => s,
        None => get(vm, pipeline, "DamageSummary")?.ok_or_else(|| {
            error(format!(
                "combat hit: {} has no property DamageSummary",
                crate::hit::access::class_name(vm, pipeline)
            ))
        })?,
    };
    // A summary field the struct does not declare is left out, as the C++ `store` leaves it.
    let store = |vm: &Vm, summary: &mut Value, name: &str, v: Value| {
        set_field(vm, summary, name, v);
    };

    // Setup: the victim's health before, the hit's source kind.
    let (health, max_health) = match pre_health {
        Some(pair) => pair,
        None => match victim {
            Some(v) => (
                call_method(vm, v, "GetHealth", Vec::new())?.map_or(0.0, |x| to_f32(number(&x))),
                call_method(vm, v, "GetMaxHealth", Vec::new())?.map_or(0.0, |x| to_f32(number(&x))),
            ),
            None => (0.0, 0.0),
        },
    };
    store(vm, &mut summary, "InitialDamage", Value::Float(damage));
    store(vm, &mut summary, "PreviousHealth", Value::Float(health));
    store(
        vm,
        &mut summary,
        "bWasMaxHealth",
        Value::Bool(max_health > 0.0 && health >= max_health),
    );
    store(
        vm,
        &mut summary,
        "bWasInjured",
        Value::Bool(max_health > 0.0 && health < INJURED_SHARE * max_health),
    );
    let kind = source_kind(vm, source);
    let type_definition = object(vm, pipeline, "DamageTypeDef")?;
    let instigator_wpc = if vm.parity == ParityMode::Off {
        crate::links5_13_14::damage_instigator_wpc(vm, instigator)?
    } else {
        None
    };
    let player_instigator = if vm.parity == ParityMode::Off {
        instigator_wpc.is_some()
    } else {
        is_player_controller(vm, instigator)?
    };
    let victim_mind = match victim {
        Some(v) => object(vm, v, "Controller")?,
        None => None,
    };

    // 1. AI damage scale (plan step S-e): only for an AI instigator. The globals' GlobalAIDamageScale, evaluated with
    // the instigator as the source, multiplies the damage; the AI weapon scales are not implemented and said so.
    {
        let before = damage;
        if let Some(inst) = instigator
            && !player_instigator
        {
            let g = globals(vm)?;
            match get(vm, g, "GlobalAIDamageScale")? {
                Some(scale) => damage *= evaluate_for(vm, &scale, Some(inst))?,
                None => left_out(
                    vm,
                    None,
                    "the globals definition has no GlobalAIDamageScale (stage 1 read as 1)",
                    Gap::NotRead,
                )?,
            }
            if matches!(kind, Some(0) | Some(3)) {
                left_out(
                    vm,
                    Some("ai weapon scale"),
                    "AdjustDamage stage 1: the AI weapon scales of bullet and rocket damage are not implemented",
                    Gap::NotPorted,
                )?;
            }
        }
        store(
            vm,
            &mut summary,
            "AIDamageScaleReduction",
            Value::Float(before - damage),
        );
        if instigator.is_some() && !player_instigator {
            let ratio = if before > 0.0 { damage / before } else { 0.0 };
            note(
                vm,
                format!("AdjustDamage AI damage scale={}", g5(f64::from(ratio))),
            )?;
        }
    }

    // 2. Level difference: with an instigating controller and a pawn victim. Equal levels 1; else |difference|
    // (clamped to the table length) selects the entry, the higher-level attacker takes HigherLevelAttackerDmgScale and
    // the lower-level one LowerLevelAttackerDmgScale; the player table for a player attacker, the AI table otherwise.
    if let (Some(inst), Some(v)) = (instigator, victim) {
        let (attacker, target) = if vm.parity == ParityMode::Off {
            (crate::links5_13_14::level_of_off(vm, Some(inst))?, crate::links5_13_14::level_of_off(vm, Some(v))?)
        } else {
            (level_of(vm, Some(inst))?, level_of(vm, Some(v))?)
        };
        let mut scale = 1.0f32;
        if attacker != target {
            let g = globals(vm)?;
            let table_name = if player_instigator {
                "PlayerDamageScaleByLevelDifference"
            } else {
                "AIDamageScaleByLevelDifference"
            };
            let rows = crate::hit::access::array(vm, g, table_name)?;
            if !rows.is_empty() {
                let difference = usize::try_from(attacker.abs_diff(target)).unwrap_or(usize::MAX);
                let index = difference.min(rows.len()) - 1;
                let entry_name = if attacker > target {
                    "HigherLevelAttackerDmgScale"
                } else {
                    "LowerLevelAttackerDmgScale"
                };
                if let Some(entry) = field(vm, &rows[index], entry_name) {
                    scale = to_f32(number(&entry));
                }
            }
        }
        let before = damage;
        damage *= scale;
        store(
            vm,
            &mut summary,
            "ExpLevelDifferenceReduction",
            Value::Float(before - damage),
        );
        note(
            vm,
            format!(
                "AdjustDamage level difference attacker={attacker} victim={target} scale={}",
                g5(f64::from(scale))
            ),
        )?;
    }

    // 3. Damage source: the instigator's Instigated<Source> and the victim controller's Received<Source> modifier, with
    // the factors the note folds into the stage (bullets over the minimum health fraction, melee on an injured victim,
    // the victim's amplify).
    {
        let before = damage;
        if let Some(k) = kind {
            let name = SOURCE_CLASSES[k].1;
            if let Some(inst) = instigator {
                damage *= attribute(vm, inst, &format!("Instigated{name}DamageModifier"), 1.0)?;
            }
            if let Some(mind) = victim_mind {
                damage *= attribute(vm, mind, &format!("Received{name}DamageModifier"), 1.0)?;
            }
        }
        if vm.parity == ParityMode::Off {
            // Off (lane IMPL-LINKS-5-13-14-TAIL, NATIVE_LINKS_5_13_14_TAIL.md section 6): the three instigator factors
            // only from the pipeline's DamageInstigatorWPC; an AI's hit reads neither. Each branch validates only its
            // own declarations and rejects non-finite inputs or products.
            if kind == Some(0) {
                let factor = crate::links5_13_14::gun_factor(vm, instigator_wpc, victim, health, max_health)?;
                damage = crate::links5_13_14::scale_damage(damage, factor)?;
            }
            if kind == Some(1) {
                let factor = crate::links5_13_14::melee_factor(vm, instigator_wpc, victim, health, max_health)?;
                damage = crate::links5_13_14::scale_damage(damage, factor)?;
            }
        }
        if vm.parity == ParityMode::Reference
            && let Some(inst) = instigator
            && kind == Some(0)
            && max_health > 0.0
            && health / max_health > attribute(vm, inst, "TargetMinHealthDamageBoostPercent", 2.0)?
        {
            damage *= attribute(vm, inst, "TargetOverMinHealthGunDamageMultiplier", 1.0)?;
        }
        if vm.parity == ParityMode::Reference
            && let Some(inst) = instigator
            && kind == Some(1)
            && max_health > 0.0
            && health < INJURED_SHARE * max_health
        {
            damage *= attribute(vm, inst, "AttackInjuredMeleeDamageModifier", 1.0)?;
        }
        if let Some(mind) = victim_mind {
            let amplify = attribute(vm, mind, "ReceivedAmplifyDamageModifier", 1.0)?;
            if amplify > AMPLIFY_THRESHOLD {
                damage *= amplify;
            }
        }
        store(
            vm,
            &mut summary,
            "DamageSourceReduction",
            Value::Float(before - damage),
        );
    }

    // 4. Instigator damage type: the per-element modifier of the damage type's EDamageType, when the definition asks
    // for the status-effect modifiers (or there is no definition).
    {
        let before = damage;
        let (which, uses) = match type_definition {
            Some(t) => (
                get(vm, t, "DamageType")?.map_or(0, |v| integer(&v)),
                get(vm, t, "bUseStatusEffectInstigatorModifiersForDamage")?
                    .is_some_and(|v| truth(vm, &v)),
            ),
            None => (0, true),
        };
        let element = usize::try_from(which)
            .ok()
            .and_then(|i| ELEMENT_MODIFIERS.get(i).copied().flatten());
        if let (Some(inst), Some(element), true) = (instigator, element, uses) {
            damage *= attribute(vm, inst, &format!("Instigated{element}DamageModifier"), 1.0)?;
        }
        store(
            vm,
            &mut summary,
            "InstigatorDamageTypeReduction",
            Value::Float(before - damage),
        );
    }

    // 6 and 7. Hit region lookup, then the critical hit and the region's own damage modifier: the region's
    // DefaultImpactResponse is read as its modifier when the pipeline carries no impact definition (the rule's else
    // branch); the per-material table is not read.
    let region = match victim {
        Some(v) => hit_region(vm, v, &hit_info)?,
        None => None,
    };
    {
        let before = damage;
        if let (Some(inst), Some(r)) = (instigator, region)
            && get(vm, r, "bCriticalHit")?.is_some_and(|v| truth(vm, &v))
            && kind != Some(4)
        {
            damage *= crit_bonus(vm, inst, kind == Some(1))?;
            store(vm, &mut summary, "bWasCrit", Value::Bool(true));
        }
        // The C++ reads DefaultImpactResponse whatever the pipeline carries; the rule reads the impact definition's
        // per-material table first, which is not written: Off refuses a region hit with an impact definition.
        if region.is_some()
            && vm.parity == ParityMode::Off
            && object(vm, pipeline, "ImpactDefinition")?.is_some()
        {
            left_out(
                vm,
                None,
                "AdjustDamage stage 7: the impact definition's per-material damage modifier (only the region's DefaultImpactResponse is read)",
                Gap::NotPorted,
            )?;
        }
        if let Some(r) = region
            && let Some(response) = get(vm, r, "DefaultImpactResponse")?
            && let Some(percent) = field(vm, &response, "DamageModifierPercent")
        {
            damage *= to_f32(number(&percent));
        }
        store(
            vm,
            &mut summary,
            "HitRegionReduction",
            Value::Float(before - damage),
        );
        if region.is_some() {
            store(vm, &mut summary, "HitRegion", Value::Object(region));
        }
    }

    // 10, Off: the shield stage's plan (lane IMPL-LINKS-3-4-TAIL, NATIVE_LINKS_3_4_TAIL.md section 9); its pool write
    // waits for stage 15's decision at the end of the pass, so a refusal of either writes nothing of both.
    let mut shield_plan = None;
    if vm.parity == ParityMode::Off
        && let Some(v) = victim
    {
        let before = damage;
        shield_plan =
            crate::shield_stage::plan_shield(vm, Some(pipeline), v, instigator, player_instigator, source, type_definition, damage)?;
        if let Some(p) = &shield_plan {
            damage = p.carry;
            store(vm, &mut summary, "ShieldReduction", Value::Float(before - damage));
            store(vm, &mut summary, "DamageDealtToShields", Value::Float(p.absorbed));
            if let Some(sev) = p.severity_percent {
                let (sum_ty, _) = summary_schema(vm, pipeline, "WillowDamagePipeline.AdjustDamage")?;
                check_severity_field(vm, sum_ty, "WillowDamagePipeline.AdjustDamage")?;
                store(vm, &mut summary, "DamageSeverityPercent", Value::Float(sev));
            }
        }
    }
    // 10 in Reference: a victim with a valid shield pool is not modelled (said when it would apply).
    if vm.parity == ParityMode::Reference
        && let Some(v) = victim
        && let Some(shield) = get(vm, v, "ShieldArmor")?
        && let Ok(r) = ow_world::pools::read_ref(&vm.space, &shield)
        && ow_world::pools::resolve(&vm.space, r)?.1.is_some()
    {
        left_out(
            vm,
            None,
            "AdjustDamage shield stage for a victim with a shield pool is not implemented",
            Gap::NotPorted,
        )?;
    }
    if shield_plan.is_none() {
        store(vm, &mut summary, "ShieldReduction", Value::Float(0.0));
        store(vm, &mut summary, "DamageDealtToShields", Value::Float(0.0));
    }

    // Intrinsic armor: damage / (1 + 0.01 x the victim's IntrinsicArmor attribute) (section 3.3).
    {
        let before = damage;
        let armor = match victim {
            Some(v) => attribute(vm, v, "IntrinsicArmor", 0.0)?,
            None => 0.0,
        };
        damage /= 1.0 + 0.01 * armor;
        store(
            vm,
            &mut summary,
            "IntrinsicArmorReduction",
            Value::Float(before - damage),
        );
    }

    // 11. Damage surface: the region's DefaultDamageSurfaceType (1 flesh, 2 armor, 3 shield; flesh when the region has
    // none) selects the damage type's modifier, evaluated for the instigator; with a region the victim's resistance of
    // the damage type multiplies too.
    {
        let before = damage;
        let mut surface = 0;
        if let Some(r) = region
            && let Some(t) = get(vm, r, "DefaultDamageSurfaceType")?
        {
            surface = integer(&t);
        }
        if surface == 0 {
            // The C++ reads flesh; the rule's physical-material and pawn defaults are not read. Without a damage type
            // the surface selects nothing, so Off refuses only a hit with one.
            if type_definition.is_some() && vm.parity == ParityMode::Off {
                left_out(
                    vm,
                    None,
                    "AdjustDamage stage 11: the damage surface of a hit whose region names none (the physical-material and pawn defaults)",
                    Gap::NotRead,
                )?;
            }
            surface = 1;
        }
        let mut modifier = 1.0f32;
        if let Some(t) = type_definition {
            modifier = surface_modifier(vm, t, surface, instigator)?;
            if let (Some(_), Some(v)) = (region, victim) {
                modifier *= resistance(vm, v, t)?;
            }
        }
        damage *= modifier;
        store(
            vm,
            &mut summary,
            "DamageSurfaceReduction",
            Value::Float(before - damage),
        );
        note(
            vm,
            format!(
                "AdjustDamage surface={surface} modifier={}",
                g5(f64::from(modifier))
            ),
        )?;
    }

    // 13, Off: the hit-region cap's plan (lane IMPL-LINKS-3-4-TAIL, NATIVE_LINKS_3_4_TAIL.md section 4). Its
    // `HitRegionDamageList` write waits until after stage 15 succeeds, so a stage-15 refusal leaves the tracker
    // unchanged too (review r1 of #822, items 2 and 9). Retain the stage-13 input so if `commit_shield` triggers a
    // synchronous `ShieldPrimedStateChanged` callback that lands a nested hit, stage 13 replans against post-callback
    // state before committing.
    let mut cap_plan = None;
    let mut cap_input = None;
    if vm.parity == ParityMode::Off
        && let (Some(r), Some(v)) = (region, victim)
    {
        let before = damage;
        let opt_vec3 = |val: &Option<Value>| {
            val.as_ref().and_then(|v| {
                let x = field(vm, v, "X").map(|f| to_f32(number(&f)))?;
                let y = field(vm, v, "Y").map(|f| to_f32(number(&f)))?;
                let z = field(vm, v, "Z").map(|f| to_f32(number(&f)))?;
                Some([x, y, z])
            })
        };
        let hit_location = opt_vec3(&hit_location_val);
        let hit_momentum = opt_vec3(&hit_momentum_val);
        cap_input = Some((v, r, hit_location, hit_momentum, before));
        cap_plan = crate::hit_region_cap::plan_cap_with(
            vm,
            v,
            r,
            instigator,
            type_definition,
            source,
            hit_location,
            hit_momentum,
            damage,
            health,
            max_health,
        )?;
        if let Some(p) = &cap_plan {
            damage = p.d;
        }
        store(vm, &mut summary, "HitRegionCapReduction", Value::Float(before - damage));
    }
    // 12 to 14 in Reference: the hit-region cap, averted death and the protection timer are not implemented; each is
    // said once.
    if vm.parity == ParityMode::Reference
        && let Some(r) = region
        && get(vm, r, "bTrackDamage")?.is_some_and(|v| truth(vm, &v))
    {
        let p = path_of(vm, Some(r));
        left_out(
            vm,
            Some(&format!("bTrackDamage {p}")),
            &format!("AdjustDamage hit-region cap (bTrackDamage) is not implemented for {p}"),
            Gap::NotPorted,
        )?;
    }
    if let Some(v) = victim
        && attribute(vm, v, "PlayerAvertDeathChance", 0.0)? > 0.0
    {
        left_out(
            vm,
            Some("averted"),
            "AdjustDamage averted death is not implemented (the victim's PlayerAvertDeathChance is above 0)",
            Gap::NotPorted,
        )?;
    }
    // 15, Off: plan the protection timer (lane IMPL-STAGE15-AND-DIALOG-TEMPLATES), dry-run every pending write
    // (shield pool, hit-region tracker, protection timer, and `pipeline.DamageSummary` with `FinalDamage` populated)
    // before committing any stage or drawing RNG (review r2 of #822, item 2).
    if vm.parity == ParityMode::Off {
        let shield_runs_hook = match &shield_plan {
            Some(p) => crate::shield_stage::will_dispatch_callback(vm, p)?,
            None => false,
        };
        // Spec §3.3 (HR2): when `commit_shield` will run a synchronous `ShieldPrimedStateChanged` (or custom)
        // callback while any enabled `SeqEvent_TakeHitRegionDamage` listener with a `WorldInfo` exists on `victim`
        // (independent of the outer hit's `MinDamageAmount`, damage type/definition, hit region, or `bPlayerOnly`
        // filters, and even when `cap_plan` is `None`), a nested hit during the callback can push `CurrentDamage`
        // across `DamageThreshold` (requiring unported `CheckActivate`). Refuse BEFORE `commit_shield` and BEFORE
        // `commit_protection` so no shield/summary/protection writes or RNG draws occur.
        if shield_runs_hook
            && let Some(v) = victim
            && crate::hit_region_cap::has_callback_reachable_kismet_with_world(vm, v)?
        {
            return Err(NotYet::not_ported(
                crate::hit_region_cap::KISMET,
                crate::hit_region_cap::GAPS_RECORD,
            )
            .into());
        }
        let preflight_prot_before = damage;
        let prot_plan = if let Some(v) = victim
            && protection_applies(vm, v, instigator)?
        {
            let plan = crate::shield_stage::plan_protection(vm, v, damage, health, max_health)?;
            let preview_damage = if plan.start.is_none() { plan.damage } else { damage };
            store(
                vm,
                &mut summary,
                "ProtectionTimerReduction",
                Value::Float(if plan.start.is_none() { preflight_prot_before - preview_damage } else { 0.0 }),
            );
            store(vm, &mut summary, "FinalDamage", Value::Float(preview_damage));
            Some(plan)
        } else {
            store(vm, &mut summary, "FinalDamage", Value::Float(damage));
            None
        };
        if let Some(p) = &shield_plan {
            crate::shield_stage::check_commit(vm, p)?;
        }
        if let Some(p) = &cap_plan {
            crate::hit_region_cap::check_commit(vm, p)?;
        }
        if let Some(p) = &prot_plan {
            crate::shield_stage::check_protection_commit(vm, p)?;
        }
        let pipe_class = vm.space.heap.get(pipeline)?.class;
        let sum_prop = vm
            .space
            .prop(pipe_class, "DamageSummary")
            .ok_or_else(|| error(format!("combat hit: {} has no property DamageSummary", crate::hit::access::class_name(vm, pipeline))))?;
        vm.space
            .heap
            .check_write_in(&vm.space.classes, pipeline, ow_object::ids::PropAddr::scalar(sum_prop), &[], &summary)?;
        // Review of #840 (Sol, r3): publish the freshly reset `DamageSummary` after all preflights pass and before
        // commit dispatches callbacks (e.g. `ShieldPrimedStateChanged`), while preflight refusals above leave
        // `pipeline.DamageSummary` untouched.
        if let Some(reset_val) = reset_summary_val {
            crate::hit::access::set(vm, pipeline, "DamageSummary", reset_val)?;
        }
        // Commit in native stage order: 10 (shield) -> 13 (hit-region cap) -> 15 (protection timer).
        if let Some(p) = &shield_plan {
            crate::shield_stage::commit_shield(vm, p)?;
        }
        if let Some((v, r, hit_location, hit_momentum, cap_in)) = cap_input {
            let cap_plan = if shield_runs_hook {
                // `commit_shield` synchronously dispatched `ShieldPrimedStateChanged`, which may have landed a nested
                // hit mutating `HitRegionDamageList`, Kismet `CurrentDamage`, `ReplicatedGoreEffect`, or health.
                // Revalidate and replan stage 13 against post-callback state before committing.
                let (post_health, post_max_health) = crate::links5_13_14::victim_health_off(vm, v)?;
                let fresh = crate::hit_region_cap::plan_cap_with(
                    vm,
                    v,
                    r,
                    instigator,
                    type_definition,
                    source,
                    hit_location,
                    hit_momentum,
                    cap_in,
                    post_health,
                    post_max_health,
                )?;
                if let Some(ref fp) = fresh {
                    crate::hit_region_cap::check_commit(vm, fp)?;
                }
                fresh
            } else {
                cap_plan
            };
            if let Some(p) = cap_plan {
                if shield_runs_hook {
                    damage = p.d;
                    store(vm, &mut summary, "HitRegionCapReduction", Value::Float(cap_in - damage));
                }
                crate::hit_region_cap::commit_cap(vm, p)?;
            } else if shield_runs_hook {
                damage = cap_in;
                store(vm, &mut summary, "HitRegionCapReduction", Value::Float(0.0));
            }
        }
        // Stage 15 commits AFTER stage 13 settles final post-cap damage; when a shield callback ran, replan
        // protection against the post-cap damage and post-callback health so `FinalDamage`, `HitRegionCapReduction`,
        // and `ProtectionTimerReduction` stay consistent even when both `shield_plan` and `prot_plan` are present.
        let prot_before = damage;
        let prot_plan = if shield_runs_hook {
            if let Some(v) = victim
                && protection_applies(vm, v, instigator)?
            {
                let (post_health, post_max_health) = crate::links5_13_14::victim_health_off(vm, v)?;
                let fresh = crate::shield_stage::plan_protection(vm, v, prot_before, post_health, post_max_health)?;
                crate::shield_stage::check_protection_commit(vm, &fresh)?;
                Some(fresh)
            } else {
                None
            }
        } else {
            prot_plan
        };
        if let Some(p) = &prot_plan {
            damage = crate::shield_stage::commit_protection(vm, p)?;
            store(vm, &mut summary, "ProtectionTimerReduction", Value::Float(prot_before - damage));
        } else if shield_runs_hook {
            store(vm, &mut summary, "ProtectionTimerReduction", Value::Float(0.0));
        }
        store(vm, &mut summary, "FinalDamage", Value::Float(damage));
    }
    if vm.parity == ParityMode::Reference && is_player_controller(vm, victim_mind)? && instigator.is_some() && !player_instigator {
        left_out(
            vm,
            Some("protection"),
            "AdjustDamage protection timer (stage 15: a player victim hit by an AI) is not implemented; it only acts on a hit that would take health below half of the maximum",
            Gap::NotPorted,
        )?;
    }

    // Tail: FinalDamage is what reaches health.
    store(vm, &mut summary, "FinalDamage", Value::Float(damage));
    crate::hit::access::set(vm, pipeline, "DamageSummary", summary.clone())?;
    let initial = field(vm, &summary, "InitialDamage").map_or(0.0, |v| number(&v));
    note(
        vm,
        format!(
            "AdjustDamage initial={} final={}",
            g5(initial),
            g5(f64::from(damage))
        ),
    )?;
    Ok(summary)
}

#[cfg(test)]
mod tests;
