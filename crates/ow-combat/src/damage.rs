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
/// Stage 14 averted-death fatal-hit threshold (`health - damage <= 0.0001`; NATIVE_DAMAGE_DEATH.md §1 stage 14, UNVERIFIED).
pub const AVERT_DEATH_HEALTH_EPSILON: f32 = 0.0001;
/// Skill-event tag appended to `DamageTakenSkillEventsTriggered` when stage 14 averted death triggers (UNVERIFIED).
pub const AVERT_DEATH_SKILL_EVENT_TAG: u8 = 22;
/// Host safety cap on `TakingRadiusDamageOnHitRegions` entries per `AdjustDamage` call (prevents runaway loops).
pub const MAX_RADIUS_HIT_REGIONS: usize = 64;
/// Native keys bound in `ParityMode::Off` for `CalcRadiusDamageScale`.
pub const CALC_RADIUS_DAMAGE_SCALE_KEYS: [&str; 2] = [
    "WillowGame.WillowDamageTypeDefinition.CalcRadiusDamageScale",
    "Engine.DamageTypeDefinition.CalcRadiusDamageScale",
];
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

/// Result of [`resolve_splash_damage`]: distance-attenuated splash damage and status-effect falloff scale.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SplashFalloff {
    /// Distance-attenuated damage scale in `[0.0, 1.0]` (`CalcRadiusDamageScale`).
    pub damage_scale: f32,
    /// `base_damage * damage_scale`, finite and non-negative.
    pub scaled_damage: f32,
    /// Distance-attenuated status-effect chance scale in `[0.0, 1.0]` (`radius_status_scale`, or `1.0` when
    /// `no_status_falloff` is true inside the blast radius).
    pub status_chance_scale: f32,
}

fn finite_damage(what: &str, label: &str, value: f32) -> Result<f32, VmError> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(VmError::Script {
            function: what.to_string(),
            message: format!("{label} is not finite ({value})"),
        })
    }
}

fn finite_non_negative(what: &str, label: &str, value: f32) -> Result<f32, VmError> {
    let v = finite_damage(what, label, value)?;
    if v < 0.0 {
        return Err(VmError::Script {
            function: what.to_string(),
            message: format!("{label} must be non-negative ({v})"),
        });
    }
    Ok(v)
}

/// Load-free read of an optional scalar float property on a resident object (`None` if undeclared).
fn optional_resident_float(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<f32>, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let Some(prop) = vm.space.prop(class, name) else {
        return Ok(None);
    };
    match vm.space.read(o, ow_object::ids::PropAddr::scalar(prop))? {
        Value::Float(f) => Ok(Some(finite_damage(what, name, *f)?)),
        Value::Int(i) => Ok(Some(*i as f32)),
        other => Err(VmError::Script {
            function: what.to_string(),
            message: format!("{name} holds {}, not a float", other.kind_name()),
        }),
    }
}

/// `WillowDamageTypeDefinition.CalcRadiusDamageScale(Dist, DamageRadius)` in `ParityMode::Off`
/// (NATIVE_WEAPON_FIRING.md §3.1; confirmed live for full-damage & band formula, stock linear fallback UNVERIFIED).
///
/// Strictly read-only and load-free: validates residency of `damage_type`, guards `NaN`/`±Inf`, non-positive radius
/// (returns `0.0`, zero division), and negative distance (clamped to `0.0`). Undeclared falloff fields fall back to
/// the BL2 class defaults (`0.2 / 0.8 / 0.2`).
pub fn calc_radius_damage_scale(
    vm: &Vm,
    damage_type: ObjRef,
    distance: f32,
    radius: f32,
    full_damage: bool,
) -> Result<f32, VmError> {
    const WHAT: &str = "WillowDamageTypeDefinition.CalcRadiusDamageScale";
    crate::links5_13_14::check_resident(vm, damage_type)?;
    let dist = finite_damage(WHAT, "Dist", distance)?;
    let rad = finite_damage(WHAT, "DamageRadius", radius)?;
    if rad <= 0.0 {
        return Ok(0.0);
    }
    let clamped_dist = dist.max(0.0);
    if clamped_dist > rad {
        return Ok(0.0);
    }
    let mut falloff = crate::firing::Falloff::default();
    if let Some(v) = optional_resident_float(vm, damage_type, "MaxDamageRadius", WHAT)? {
        falloff.max_damage_radius = f64::from(finite_non_negative(WHAT, "MaxDamageRadius", v)?);
    }
    if let Some(v) = optional_resident_float(vm, damage_type, "MinDamageRadius", WHAT)? {
        falloff.min_damage_radius = f64::from(finite_non_negative(WHAT, "MinDamageRadius", v)?);
    }
    if let Some(v) = optional_resident_float(vm, damage_type, "MinDamagePercent", WHAT)? {
        falloff.min_damage_percent = f64::from(finite_non_negative(WHAT, "MinDamagePercent", v)?.min(1.0));
    }
    let scale_f64 = crate::firing::radius_damage_scale(
        f64::from(clamped_dist),
        f64::from(rad),
        &falloff,
        full_damage,
    );
    let scale = finite_damage(WHAT, "radius damage scale", scale_f64 as f32)?;
    Ok(scale.clamp(0.0, 1.0))
}

/// First-hour splash/radius damage and status-effect falloff resolver in `ParityMode::Off`
/// (NATIVE_WEAPON_FIRING.md §§3.1, 4.2; status falloff UNVERIFIED).
///
/// Guards `NaN`/`±Inf`, negative base damage (clamped to `0.0`), negative distance (clamped to `0.0`), negative target
/// cylinder radius (rejected), and zero/negative blast radius (returns all zeros with zero division).
#[allow(clippy::too_many_arguments)]
pub fn resolve_splash_damage(
    vm: &Vm,
    damage_type: Option<ObjRef>,
    base_damage: f32,
    distance: f32,
    radius: f32,
    target_cylinder_radius: f32,
    full_damage: bool,
    no_status_falloff: bool,
) -> Result<SplashFalloff, VmError> {
    const WHAT: &str = "resolve_splash_damage";
    let base = finite_damage(WHAT, "base_damage", base_damage)?.max(0.0);
    let dist = finite_damage(WHAT, "distance", distance)?;
    let rad = finite_damage(WHAT, "radius", radius)?;
    let cyl = finite_non_negative(WHAT, "target_cylinder_radius", target_cylinder_radius)?;
    if rad <= 0.0 || dist > rad {
        return Ok(SplashFalloff {
            damage_scale: 0.0,
            scaled_damage: 0.0,
            status_chance_scale: 0.0,
        });
    }
    let clamped_dist = dist.max(0.0);
    let damage_scale = match damage_type {
        Some(dt) => calc_radius_damage_scale(vm, dt, clamped_dist, rad, full_damage)?,
        None => {
            let s = crate::firing::radius_damage_scale(
                f64::from(clamped_dist),
                f64::from(rad),
                &crate::firing::Falloff::default(),
                full_damage,
            );
            finite_damage(WHAT, "radius damage scale", s as f32)?.clamp(0.0, 1.0)
        }
    };
    let scaled_damage = finite_damage(WHAT, "scaled_damage", base * damage_scale)?.max(0.0);
    let status_chance_scale = if no_status_falloff {
        1.0
    } else {
        let s = crate::firing::radius_status_scale(
            f64::from(clamped_dist),
            f64::from(cyl),
            f64::from(rad),
        );
        finite_damage(WHAT, "status_chance_scale", s as f32)?.clamp(0.0, 1.0)
    };
    Ok(SplashFalloff {
        damage_scale,
        scaled_damage,
        status_chance_scale,
    })
}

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
    )?;
    // Off only: CalcRadiusDamageScale(Dist, DamageRadius, optional bFullDamage) (Reference stays untouched).
    if vm.parity == ParityMode::Off {
        for key in CALC_RADIUS_DAMAGE_SCALE_KEYS {
            bind_fn(vm, key, |c| {
                const WHAT: &str = "WillowDamageTypeDefinition.CalcRadiusDamageScale";
                let me = this(c, WHAT)?;
                let dist = match c.arg(0)? {
                    Value::Float(f) => *f,
                    Value::Int(i) => *i as f32,
                    other => {
                        return Err(VmError::Script {
                            function: WHAT.to_string(),
                            message: format!("Dist holds {}, not a float", other.kind_name()),
                        });
                    }
                };
                let radius = match c.arg(1)? {
                    Value::Float(f) => *f,
                    Value::Int(i) => *i as f32,
                    other => {
                        return Err(VmError::Script {
                            function: WHAT.to_string(),
                            message: format!("DamageRadius holds {}, not a float", other.kind_name()),
                        });
                    }
                };
                let full_damage = if c.arg_count() > 2 && c.has(2) {
                    truth(c.vm, c.arg(2)?)
                } else {
                    false
                };
                Ok(Value::Float(calc_radius_damage_scale(
                    c.vm,
                    me,
                    dist,
                    radius,
                    full_damage,
                )?))
            })?;
        }
    }
    Ok(())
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
    let path = if vm.parity == ParityMode::Off {
        crate::hit::access::label_of(vm, Some(named))
    } else {
        path_of(vm, Some(named))
    };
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

/// Appends `tag` to one of the two 8-byte skill-event tag lists (`list_idx`: `0` = taken, `1` = dealt) on `summary`,
/// deduplicated and capped at `TAG_LIST_LEN`, keeping `TAG_END` (`255`) as terminator.
fn push_skill_event_tag(vm: &Vm, summary: &mut Value, list_idx: usize, tag: u8) {
    if tag == TAG_END {
        return;
    }
    let Some(list_name) = TAG_LISTS.get(list_idx) else {
        return;
    };
    let Some(s) = summary.struct_mut() else {
        return;
    };
    let Some(name_id) = vm.space.names.find(list_name) else {
        return;
    };
    let Some((first_idx, decl)) = vm
        .space
        .classes
        .struct_layout(s.ty)
        .and_then(|l| l.field(name_id))
    else {
        return;
    };
    let len = usize::try_from(decl.array_dim).unwrap_or(0).min(TAG_LIST_LEN as usize);
    let start = first_idx as usize;
    if start + len > s.fields.len() {
        return;
    }
    for slot in &mut s.fields[start..start + len] {
        match *slot {
            Value::Byte(b) if b == tag => return,
            Value::Byte(b) if b == TAG_END => {
                *slot = Value::Byte(tag);
                return;
            }
            _ => {}
        }
    }
}

/// Reads optional `TakingRadiusDamageOnHitRegions` array from `pipeline` in `ParityMode::Off`
/// (NATIVE_DAMAGE_DEATH.md §1 step 2, UNVERIFIED). Returns `Ok(None)` when undeclared or empty; otherwise validates
/// length cap (`MAX_RADIUS_HIT_REGIONS`) and residency of every region object.
fn radius_hit_regions_off(vm: &Vm, pipeline: ObjRef) -> Result<Option<Vec<ObjRef>>, VmError> {
    const WHAT: &str = "WillowDamagePipeline.AdjustDamage";
    let class = vm.space.heap.get(pipeline)?.class;
    let Some(prop) = vm.space.prop(class, "TakingRadiusDamageOnHitRegions") else {
        return Ok(None);
    };
    let Value::Array(items) = vm.space.read(pipeline, ow_object::ids::PropAddr::scalar(prop))? else {
        return Err(VmError::Script {
            function: WHAT.to_string(),
            message: "TakingRadiusDamageOnHitRegions holds a non-array value".to_string(),
        });
    };
    if items.is_empty() {
        return Ok(None);
    }
    if items.len() > MAX_RADIUS_HIT_REGIONS {
        return Err(VmError::Script {
            function: WHAT.to_string(),
            message: format!(
                "TakingRadiusDamageOnHitRegions length {} exceeds host budget ({MAX_RADIUS_HIT_REGIONS})",
                items.len()
            ),
        });
    }
    let mut regions = Vec::with_capacity(items.len());
    for entry in items.iter() {
        match entry {
            Value::Object(Some(r)) => {
                crate::links5_13_14::check_resident(vm, *r)?;
                regions.push(*r);
            }
            other => {
                return Err(VmError::Script {
                    function: WHAT.to_string(),
                    message: format!(
                        "TakingRadiusDamageOnHitRegions entry holds {}, not a non-None hit region object",
                        other.kind_name()
                    ),
                });
            }
        }
    }
    Ok(Some(regions))
}

/// Float summary fields accumulated across multi-region radius damage passes (`TakingRadiusDamageOnHitRegions`,
/// NATIVE_DAMAGE_DEATH.md §1 step 2, UNVERIFIED).
const RADIUS_SUM_FIELDS: [&str; 15] = [
    "InitialDamage",
    "AIDamageScaleReduction",
    "ExpLevelDifferenceReduction",
    "DamageSourceReduction",
    "InstigatorDamageTypeReduction",
    "HitRegionReduction",
    "ShieldReduction",
    "DamageDealtToShields",
    "IntrinsicArmorReduction",
    "DamageSurfaceReduction",
    "HitRegionCapReduction",
    "ProtectionTimerReduction",
    "ExtraDamageDealtDueToAmplify",
    "FinalDamage",
    "DamageSeverityPercent",
];

/// Merges per-region `DamageEventSummary` structs produced by `TakingRadiusDamageOnHitRegions` into one summary.
fn merge_radius_summaries(
    vm: &Vm,
    pipeline: ObjRef,
    pre_health: (f32, f32),
    passes: &[Value],
) -> Result<Value, VmError> {
    const WHAT: &str = "WillowDamagePipeline.AdjustDamage";
    let mut merged = fresh_summary(vm, pipeline)?;
    let (health, max_health) = pre_health;
    set_field(vm, &mut merged, "PreviousHealth", Value::Float(health));
    set_field(
        vm,
        &mut merged,
        "bWasMaxHealth",
        Value::Bool(max_health > 0.0 && health >= max_health),
    );
    set_field(
        vm,
        &mut merged,
        "bWasInjured",
        Value::Bool(max_health > 0.0 && health < INJURED_SHARE * max_health),
    );
    let mut any_crit = false;
    let mut last_region: Option<ObjRef> = None;
    for pass in passes {
        for field_name in RADIUS_SUM_FIELDS {
            if let Some(v) = field(vm, pass, field_name) {
                let prev = field(vm, &merged, field_name).map_or(0.0, |x| to_f32(number(&x)));
                let add = to_f32(number(&v));
                let sum = finite_damage(WHAT, field_name, prev + add)?;
                set_field(vm, &mut merged, field_name, Value::Float(sum));
            }
        }
        if field(vm, pass, "bWasCrit").is_some_and(|v| truth(vm, &v)) {
            any_crit = true;
        }
        if let Some(Value::Object(Some(r))) = field(vm, pass, "HitRegion") {
            last_region = Some(r);
        }
        if let Some(s) = pass.as_struct() {
            for (list_idx, list_name) in TAG_LISTS.iter().enumerate() {
                if let Some(name_id) = vm.space.names.find(list_name)
                    && let Some((first_idx, decl)) = vm
                        .space
                        .classes
                        .struct_layout(s.ty)
                        .and_then(|l| l.field(name_id))
                {
                    let len = usize::try_from(decl.array_dim).unwrap_or(0).min(TAG_LIST_LEN as usize);
                    let start = first_idx as usize;
                    if start + len <= s.fields.len() {
                        for slot in &s.fields[start..start + len] {
                            if let Value::Byte(b) = *slot {
                                if b == TAG_END {
                                    break;
                                }
                                push_skill_event_tag(vm, &mut merged, list_idx, b);
                            }
                        }
                    }
                }
            }
        }
    }
    if any_crit {
        set_field(vm, &mut merged, "bWasCrit", Value::Bool(true));
    }
    if last_region.is_some() {
        set_field(vm, &mut merged, "HitRegion", Value::Object(last_region));
    }
    Ok(merged)
}

/// Resolves stage 7's per-impact-definition response multiplier in `ParityMode::Off`
/// (NATIVE_DAMAGE_DEATH.md §1 stage 7, UNVERIFIED): checks `region.ImpactResponses` for an entry matching
/// `impact_def`, falling back to `region.DefaultImpactResponse.DamageModifierPercent` (or `1.0` if undeclared).
fn impact_response_multiplier_off(
    vm: &mut Vm,
    region: ObjRef,
    impact_def: Option<ObjRef>,
) -> Result<f32, VmError> {
    const WHAT: &str = "WillowDamagePipeline.AdjustDamage";
    if let Some(imp) = impact_def {
        crate::links5_13_14::check_resident(vm, imp)?;
        if let Some(Value::Array(entries)) = get(vm, region, "ImpactResponses")? {
            for entry in entries.iter() {
                let matches_imp = matches!(
                    field(vm, entry, "ImpactDefinition"),
                    Some(Value::Object(Some(entry_imp))) if entry_imp == imp
                );
                if matches_imp
                    && let Some(percent) = field(vm, entry, "DamageModifierPercent")
                {
                    return finite_non_negative(
                        WHAT,
                        "ImpactResponses.DamageModifierPercent",
                        to_f32(number(&percent)),
                    );
                }
            }
        }
    }
    if let Some(response) = get(vm, region, "DefaultImpactResponse")?
        && let Some(percent) = field(vm, &response, "DamageModifierPercent")
    {
        return finite_non_negative(
            WHAT,
            "DefaultImpactResponse.DamageModifierPercent",
            to_f32(number(&percent)),
        );
    }
    Ok(1.0)
}

/// Reads `PhysicalMaterial.PhysicalMaterialProperty.DamageSurfaceType` on a resident `PhysicalMaterial` object
/// (`0` if absent or not a `WillowPhysicalMaterialProperty`). Load-free and write-free.
fn phys_material_surface_off(vm: &Vm, material: ObjRef) -> Result<i64, VmError> {
    crate::links5_13_14::check_resident(vm, material)?;
    let mat_class = vm.space.heap.get(material)?.class;
    let Some(p_prop) = vm.space.prop(mat_class, "PhysicalMaterialProperty") else {
        return Ok(0);
    };
    let Value::Object(Some(prop_obj)) =
        vm.space.read(material, ow_object::ids::PropAddr::scalar(p_prop))?
    else {
        return Ok(0);
    };
    let prop_obj = *prop_obj;
    crate::links5_13_14::check_resident(vm, prop_obj)?;
    if !crate::combat_music::is_a(vm, prop_obj, "WillowGame.WillowPhysicalMaterialProperty")? {
        return Ok(0);
    }
    let prop_class = vm.space.heap.get(prop_obj)?.class;
    let Some(s_prop) = vm.space.prop(prop_class, "DamageSurfaceType") else {
        return Ok(0);
    };
    Ok(integer(vm.space.read(prop_obj, ow_object::ids::PropAddr::scalar(s_prop))?))
}

/// Resolves stage 11's damage surface in `ParityMode::Off` (NATIVE_DAMAGE_DEATH.md §1 stage 12, UNVERIFIED):
/// 1. Hit region's `PhysicalMaterial` (`WillowPhysicalMaterialProperty.DamageSurfaceType`) if nonzero;
/// 2. Hit region's `DefaultDamageSurfaceType` if nonzero;
/// 3. `HitInfo.PhysMaterial` (`WillowPhysicalMaterialProperty.DamageSurfaceType`) if nonzero;
/// 4. Victim's `DefaultDamageSurfaceType` if declared and nonzero;
/// otherwise `0` (caller preserves the `NotRead` refusal when a damage type is present).
fn resolve_damage_surface_off(
    vm: &mut Vm,
    region: Option<ObjRef>,
    victim: Option<ObjRef>,
    hit_info: &Value,
) -> Result<i64, VmError> {
    if let Some(r) = region {
        if let Some(mat) = object(vm, r, "PhysicalMaterial")? {
            let s = phys_material_surface_off(vm, mat)?;
            if s != 0 {
                return Ok(s);
            }
        }
        if let Some(t) = get(vm, r, "DefaultDamageSurfaceType")? {
            let s = integer(&t);
            if s != 0 {
                return Ok(s);
            }
        }
    }
    if let Some(Value::Object(Some(mat))) = field(vm, hit_info, "PhysMaterial") {
        let s = phys_material_surface_off(vm, mat)?;
        if s != 0 {
            return Ok(s);
        }
    }
    if let Some(v) = victim
        && let Some(t) = get(vm, v, "DefaultDamageSurfaceType")?
    {
        let s = integer(&t);
        if s != 0 {
            return Ok(s);
        }
    }
    Ok(0)
}

/// `WillowDamagePipeline.AdjustDamage(out IncomingDamage, out DamageSeverityPercent, DamagedActor, DamageInstigator,
/// HitLocation, DamageSource, out HitMomentum, out HitInfo)` returning the summary (module documentation). In Off the
/// summary's declarations are checked ([`check_stage_fields`]) and the freshly reset summary is built in memory
/// ([`fresh_summary`]) so stage preflights (including stage 10 `SHIELD_ABSORBED_AMMO`, penetration, and depletion, plus
/// stage 15) run before `pipeline.DamageSummary` is mutated; any refusal after an actual write/load/draw carries the
/// partial-writes prefix via `after_counted_writes`.
pub fn adjust_damage(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    if c.vm.parity != ParityMode::Off {
        return adjust_damage_stages(c, None, None, None, None);
    }
    const WHAT: &str = "WillowDamagePipeline.AdjustDamage";
    let pipeline = this(c, "AdjustDamage")?;
    // Review of #824 (Sol, r1 + r2) and #840 (Sol, r2 + r3): enforce Off residency (including `pipeline.DamageTypeDef`
    // before stage 4 can trigger a lazy load), read Off victim health, and build the reset `DamageSummary` in memory
    // BEFORE stages run so preflight refusals (including stage 10 `SHIELD_ABSORBED_AMMO`) leave
    // `pipeline.DamageSummary` untouched and unmarked.
    crate::links5_13_14::check_resident(c.vm, pipeline)?;
    let incoming_raw = to_f32(number(c.arg(0)?));
    let mut incoming = finite_damage(WHAT, "IncomingDamage", incoming_raw)?;
    let mut is_healing = false;
    if let Some(p) = c.vm.space.prop(c.vm.space.heap.get(pipeline)?.class, "DamageTypeDef")
        && let Value::Object(Some(dt)) = c.vm.space.read(pipeline, ow_object::ids::PropAddr::scalar(p))?
    {
        let dt = *dt;
        crate::links5_13_14::check_resident(c.vm, dt)?;
        if incoming < 0.0 {
            let dt_class = c.vm.space.heap.get(dt)?.class;
            if c.vm.space.prop(dt_class, "DamageType").is_some()
                && crate::combat_music::is_a(c.vm, dt, "WillowGame.WillowDamageTypeDefinition")?
            {
                is_healing = crate::link34::is_healing(c.vm, dt)?;
            }
        }
    }
    if !is_healing && incoming < 0.0 {
        incoming = 0.0;
    }
    if let Some(v) = arg_object(c, 2)? {
        crate::links5_13_14::check_resident(c.vm, v)?;
    }
    if let Some(inst) = arg_object(c, 3)? {
        crate::links5_13_14::check_resident(c.vm, inst)?;
    }
    let (ty, _) = summary_schema(c.vm, pipeline, WHAT)?;
    check_stage_fields(c.vm, ty, WHAT)?;
    let pre_health_pair = match arg_object(c, 2)? {
        Some(v) => crate::links5_13_14::victim_health_off(c.vm, v)?,
        None => (0.0, 0.0),
    };
    let radius_regions = radius_hit_regions_off(c.vm, pipeline)?;
    let before = ow_world::pools::Counters::read(c.vm);
    if let Some(regions) = radius_regions {
        let count = regions.len() as f32;
        let per_region = finite_damage(WHAT, "TakingRadiusDamageOnHitRegions per-pass damage", incoming / count)?;
        let mut pass_summaries = Vec::with_capacity(regions.len());
        let mut remaining_health = pre_health_pair.0;
        let max_health = pre_health_pair.1;
        for preset in regions {
            let pass_init = fresh_summary(c.vm, pipeline)?;
            let s = adjust_damage_stages(
                c,
                Some((remaining_health, max_health)),
                Some(pass_init),
                Some(preset),
                Some(per_region),
            )
            .map_err(|e| ow_world::pools::after_counted_writes(c.vm, before, e))?;
            let pass_final = field(c.vm, &s, "FinalDamage").map_or(0.0, |v| to_f32(number(&v)));
            remaining_health = (remaining_health - pass_final.max(0.0)).max(0.0);
            pass_summaries.push(s);
        }
        let merged = merge_radius_summaries(c.vm, pipeline, pre_health_pair, &pass_summaries)
            .map_err(|e| ow_world::pools::after_counted_writes(c.vm, before, e))?;
        crate::hit::access::set(c.vm, pipeline, "DamageSummary", merged.clone())
            .map_err(|e| ow_world::pools::after_counted_writes(c.vm, before, e))?;
        return Ok(merged);
    }
    let initial_summary = fresh_summary(c.vm, pipeline)?;
    adjust_damage_stages(c, Some(pre_health_pair), Some(initial_summary), None, Some(incoming))
        .map_err(|e| ow_world::pools::after_counted_writes(c.vm, before, e))
}

/// [`adjust_damage`]'s stages.
fn adjust_damage_stages(
    c: &mut NativeCall<'_>,
    pre_health: Option<(f32, f32)>,
    initial_summary: Option<Value>,
    preset_region: Option<ObjRef>,
    override_damage: Option<f32>,
) -> Result<Value, VmError> {
    const WHAT: &str = "WillowDamagePipeline.AdjustDamage";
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
    let mut damage = match override_damage {
        Some(d) => d,
        None => to_f32(number(c.arg(0)?)),
    };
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
    // the instigator as the source, multiplies the damage. In Off, AI bullet/rocket hits also apply
    // GlobalAIWeaponDamageScale when declared on GlobalsDefinition (UNVERIFIED; per-weapon-type global scales default
    // to 1.0); Reference keeps the C++ note unchanged.
    {
        let before = damage;
        if let Some(inst) = instigator
            && !player_instigator
        {
            let g = globals(vm)?;
            match get(vm, g, "GlobalAIDamageScale")? {
                Some(scale) => {
                    let s = evaluate_for(vm, &scale, Some(inst))?;
                    if vm.parity == ParityMode::Off {
                        let s = finite_non_negative(WHAT, "GlobalAIDamageScale", s)?;
                        damage = finite_damage(WHAT, "stage 1 AI damage scale", damage * s)?;
                    } else {
                        damage *= s;
                    }
                }
                None => left_out(
                    vm,
                    None,
                    "the globals definition has no GlobalAIDamageScale (stage 1 read as 1)",
                    Gap::NotRead,
                )?,
            }
            if matches!(kind, Some(0) | Some(3)) {
                if vm.parity == ParityMode::Off {
                    if let Some(ws) = get(vm, g, "GlobalAIWeaponDamageScale")? {
                        let raw_scale = match &ws {
                            Value::Float(f) => *f,
                            _ => evaluate_for(vm, &ws, Some(inst))?,
                        };
                        let s = finite_non_negative(WHAT, "GlobalAIWeaponDamageScale", raw_scale)?;
                        damage = finite_damage(WHAT, "stage 1 AI weapon scale", damage * s)?;
                    }
                } else {
                    left_out(
                        vm,
                        Some("ai weapon scale"),
                        "AdjustDamage stage 1: the AI weapon scales of bullet and rocket damage are not implemented",
                        Gap::NotPorted,
                    )?;
                }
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
        if vm.parity == ParityMode::Off {
            let scale = finite_non_negative(WHAT, "level difference scale", scale)?;
            damage = finite_damage(WHAT, "stage 2 level difference", damage * scale)?;
        } else {
            damage *= scale;
        }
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
                let m = attribute(vm, inst, &format!("Instigated{name}DamageModifier"), 1.0)?;
                if vm.parity == ParityMode::Off {
                    let m = finite_non_negative(WHAT, "Instigated source damage modifier", m)?;
                    damage = finite_damage(WHAT, "stage 3 instigated source", damage * m)?;
                } else {
                    damage *= m;
                }
            }
            if let Some(mind) = victim_mind {
                let m = attribute(vm, mind, &format!("Received{name}DamageModifier"), 1.0)?;
                if vm.parity == ParityMode::Off {
                    let m = finite_non_negative(WHAT, "Received source damage modifier", m)?;
                    damage = finite_damage(WHAT, "stage 3 received source", damage * m)?;
                } else {
                    damage *= m;
                }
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
            if vm.parity == ParityMode::Off {
                let amplify = finite_non_negative(WHAT, "ReceivedAmplifyDamageModifier", amplify)?;
                if amplify > AMPLIFY_THRESHOLD {
                    let amp_before = damage;
                    damage = finite_damage(WHAT, "stage 3 amplify", damage * amplify)?;
                    let extra = finite_damage(WHAT, "ExtraDamageDealtDueToAmplify", (damage - amp_before).max(0.0))?;
                    store(vm, &mut summary, "ExtraDamageDealtDueToAmplify", Value::Float(extra));
                }
            } else if amplify > AMPLIFY_THRESHOLD {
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
            let elem_mod = attribute(vm, inst, &format!("Instigated{element}DamageModifier"), 1.0)?;
            if vm.parity == ParityMode::Off {
                let elem_mod = finite_non_negative(WHAT, "Instigated element modifier", elem_mod)?;
                damage = finite_damage(WHAT, "stage 4 element damage", damage * elem_mod)?;
            } else {
                damage *= elem_mod;
            }
        }
        store(
            vm,
            &mut summary,
            "InstigatorDamageTypeReduction",
            Value::Float(before - damage),
        );
    }

    // 6 and 7. Hit region lookup (or preset region for radius split), then the critical hit and the region's own
    // impact response modifier. In Off, `ImpactDefinition` consults `region.ImpactResponses` before falling back to
    // `DefaultImpactResponse` (NATIVE_DAMAGE_DEATH.md §1 stage 7, UNVERIFIED); Reference keeps the C++ path unchanged.
    let region = match preset_region {
        Some(r) => Some(r),
        None => match victim {
            Some(v) => hit_region(vm, v, &hit_info)?,
            None => None,
        },
    };
    {
        let before = damage;
        if let (Some(inst), Some(r)) = (instigator, region)
            && get(vm, r, "bCriticalHit")?.is_some_and(|v| truth(vm, &v))
            && kind != Some(4)
        {
            let cb = crit_bonus(vm, inst, kind == Some(1))?;
            if vm.parity == ParityMode::Off {
                let cb = finite_non_negative(WHAT, "critical hit bonus", cb)?;
                damage = finite_damage(WHAT, "stage 7 critical hit", damage * cb)?;
            } else {
                damage *= cb;
            }
            store(vm, &mut summary, "bWasCrit", Value::Bool(true));
        }
        if let Some(r) = region {
            if vm.parity == ParityMode::Off {
                let impact_def = object(vm, pipeline, "ImpactDefinition")?;
                let resp_mult = impact_response_multiplier_off(vm, r, impact_def)?;
                damage = finite_damage(WHAT, "stage 7 impact response", damage * resp_mult)?;
            } else if let Some(response) = get(vm, r, "DefaultImpactResponse")?
                && let Some(percent) = field(vm, &response, "DamageModifierPercent")
            {
                damage *= to_f32(number(&percent));
            }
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

    // 9, Off: first/last shot in clip bonus (NATIVE_DAMAGE_DEATH.md §1 stage 9, UNVERIFIED; Reference untouched).
    if vm.parity == ParityMode::Off
        && let Some(wpc) = instigator_wpc
        && let Some(clip_val) = get(vm, pipeline, "BulletFromClipType")?
    {
        let clip_type = integer(&clip_val);
        let clip_attr = match clip_type {
            1 => Some("FirstShotInClipBonusModifier"),
            2 => Some("LastShotInClipBonusModifier"),
            _ => None,
        };
        if let Some(attr_name) = clip_attr
            && let Some(v) = get(vm, wpc, attr_name)?
        {
            let bonus = finite_non_negative(WHAT, attr_name, to_f32(number(&v)))?;
            damage = finite_damage(WHAT, "stage 9 clip bonus", damage * bonus)?;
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
        if vm.parity == ParityMode::Off {
            let armor = finite_damage(WHAT, "IntrinsicArmor", armor)?;
            let denom = finite_damage(WHAT, "IntrinsicArmor denominator", 1.0 + 0.01 * armor)?;
            if denom <= 0.0 {
                return Err(VmError::Script {
                    function: WHAT.to_string(),
                    message: format!("IntrinsicArmor denominator must be positive (armor={armor}, denom={denom})"),
                });
            }
            damage = finite_damage(WHAT, "stage 10.5 intrinsic armor", damage / denom)?;
        } else {
            damage /= 1.0 + 0.01 * armor;
        }
        store(
            vm,
            &mut summary,
            "IntrinsicArmorReduction",
            Value::Float(before - damage),
        );
    }

    // 11. Damage surface: the region's physical material / DefaultDamageSurfaceType (1 flesh, 2 armor, 3 shield;
    // in Off also checks HitInfo.PhysMaterial and victim.DefaultDamageSurfaceType before refusing an unresolved
    // surface; Reference keeps the C++ flesh default) selects the damage type's modifier, evaluated for the
    // instigator; with a region the victim's resistance of the damage type multiplies too.
    {
        let before = damage;
        let mut surface = if vm.parity == ParityMode::Off {
            resolve_damage_surface_off(vm, region, victim, &hit_info)?
        } else {
            let mut s = 0;
            if let Some(r) = region
                && let Some(t) = get(vm, r, "DefaultDamageSurfaceType")?
            {
                s = integer(&t);
            }
            s
        };
        if surface == 0 {
            // The C++ reads flesh; in Off, if none of region, physical material or pawn named a surface and a damage
            // type is present, refuse as NotRead.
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
            if vm.parity == ParityMode::Off {
                modifier = finite_non_negative(WHAT, "surface modifier", modifier)?;
            }
            if let (Some(_), Some(v)) = (region, victim) {
                let res = resistance(vm, v, t)?;
                if vm.parity == ParityMode::Off {
                    let res = finite_non_negative(WHAT, "pawn damage-type resistance", res)?;
                    modifier = finite_damage(WHAT, "combined surface and resistance modifier", modifier * res)?;
                } else {
                    modifier *= res;
                }
            }
        }
        if vm.parity == ParityMode::Off {
            damage = finite_damage(WHAT, "stage 11 surface damage", damage * modifier)?;
        } else {
            damage *= modifier;
        }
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
    // Stage 14 (Averted death, NATIVE_DAMAGE_DEATH.md §1 stage 14, UNVERIFIED):
    // In Off, read `PlayerAvertDeathChance` (preserving NotRead when undeclared on toy pawns); if > 0.0, defer the
    // fatal-hit check and CRT RNG draw into the commit phase so a later preflight refusal never draws RNG.
    // Reference keeps its `left_out` note unchanged.
    let mut avert_death_chance = 0.0f32;
    if let Some(v) = victim {
        let chance = attribute(vm, v, "PlayerAvertDeathChance", 0.0)?;
        if vm.parity == ParityMode::Off {
            let chance = finite_damage(WHAT, "PlayerAvertDeathChance", chance)?;
            if chance > 0.0 {
                avert_death_chance = chance;
            }
        } else if chance > 0.0 {
            left_out(
                vm,
                Some("averted"),
                "AdjustDamage averted death is not implemented (the victim's PlayerAvertDeathChance is above 0)",
                Gap::NotPorted,
            )?;
        }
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
            && crate::hit_region_cap::kismet_hit_region_hook_off(vm)?.is_none()
        {
            return Err(NotYet::not_ported(
                crate::hit_region_cap::KISMET,
                crate::hit_region_cap::GAPS_RECORD,
            )
            .into());
        }
        // If stage 14 will deterministically avert a fatal hit (`chance >= 1.0`), stage 15 sees 0 damage.
        let guaranteed_avert =
            avert_death_chance >= 1.0 && (health - damage) <= AVERT_DEATH_HEALTH_EPSILON;
        let preflight_prot_before = if guaranteed_avert { 0.0 } else { damage };
        let prot_plan = if !guaranteed_avert
            && let Some(v) = victim
            && protection_applies(vm, v, instigator)?
        {
            let plan = crate::shield_stage::plan_protection(vm, v, preflight_prot_before, health, max_health)?;
            let preview_damage = if plan.start.is_none() { plan.damage } else { preflight_prot_before };
            store(
                vm,
                &mut summary,
                "ProtectionTimerReduction",
                Value::Float(if plan.start.is_none() { preflight_prot_before - preview_damage } else { 0.0 }),
            );
            store(vm, &mut summary, "FinalDamage", Value::Float(preview_damage));
            Some(plan)
        } else {
            store(vm, &mut summary, "FinalDamage", Value::Float(preflight_prot_before));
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
        // Commit in native stage order: 10 (shield) -> 13 (hit-region cap) -> 14 (averted death) -> 15 (protection timer).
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
        // Stage 14 (Averted death): evaluate fatal check and roll after shield/cap settle, before stage 15.
        let mut death_averted = false;
        if avert_death_chance > 0.0 {
            let current_health = if shield_runs_hook {
                match victim {
                    Some(v) => crate::links5_13_14::victim_health_off(vm, v)?.0,
                    None => health,
                }
            } else {
                health
            };
            if (current_health - damage) <= AVERT_DEATH_HEALTH_EPSILON {
                let triggered = if avert_death_chance >= 1.0 {
                    true
                } else {
                    let roll = ow_core::rand::frand_f32(vm.rng.crt(ow_core::rand::CrtStream::StatusEffect));
                    roll <= avert_death_chance
                };
                if triggered {
                    damage = 0.0;
                    death_averted = true;
                    push_skill_event_tag(vm, &mut summary, 0, AVERT_DEATH_SKILL_EVENT_TAG);
                }
            }
        }
        // Stage 15 commits AFTER stage 13 & 14 settle final damage; when death was averted, damage is 0 so protection
        // does not fire. When a shield callback ran, replan protection against post-cap damage and post-callback health.
        let prot_before = damage;
        let prot_plan = if death_averted {
            None
        } else if shield_runs_hook {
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
        } else if shield_runs_hook || death_averted {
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
