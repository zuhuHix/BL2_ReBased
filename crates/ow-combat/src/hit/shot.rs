//! Owner: lane FIX-FIRE-TO-HIT. One shot of a held weapon, from its definition data to the hit chain's inputs.
//! AI-assisted (Claude Code). Decision 2026-11-19-06.
//!
//! **What it joins.** A weapon instance (W4-STATS' `ow_items::stats::instantiate_stats`, which sets the attribute
//! bases `InstantHitDamage`, `ProjectilesPerShot` and the rest from the weapon type) gets fire mode 0's damage source,
//! damage type and impact definition ([`initialize_fire_mode`]), and a shot ([`shot`]) reads them back with the
//! weapon's `InstantHitDamage` as [`crate::hit::hit_with`]'s inputs. Every rule is **UNVERIFIED** in the running game
//! unless a line says how it was seen there.
//!
//! **Where each rule comes from.**
//! - [`initialize_fire_mode`]: the installed script `WillowWeapon.ClientInitializeFromWeaponTypeDefinition` (read with
//!   `ow-package --disasm`, 2026-11-19), in its own words: element 0 of `InstantHitDamageTypes` takes the weapon type's
//!   `InstantHitDamageType`; element 0 of `InstantHitDamageTypeDefinitions` takes `StaticGetWeaponDamageType` of the
//!   definition data; element 0 of `InstantHitImpactDefinitions` takes the type's `WeaponImpact`, then the elemental
//!   part's `WeaponImpact` when there is an elemental part and its `WeaponImpact` is not None. The script does more
//!   (behavior providers, meshes, attribute slots); only these three are written here.
//! - [`weapon_damage_type`], the native `StaticGetWeaponDamageType`: the elemental part's `CustomDamageTypeDefinition`,
//!   else the type's `DefaultDamageTypeDefinition`; no other part is consulted (read from native code 2026-10-23,
//!   `tools/weapon_recipe.py` `native_damage_type`, NATIVE_WEAPON_RULES.md section 5; the name rule built on it was
//!   confirmed live once, a shock SMG's title).
//! - [`firing_mode`], the native `GetFiringModeDefinition`: the rule NATIVE_WEAPON_GET_FIRING_MODE.md section 2 settles
//!   (lane IMPL-GETFIRINGMODEDEFINITION), shared with the Off native (`ow_inventory::equip::firing_mode::rule`): the
//!   barrel part's `CustomFiringModeDefinition`, else the elemental part's, else the type's
//!   `DefaultFiringModeDefinition`. The executable has the elemental step, so NATIVE_WEAPON_TRIGGER_AMMO.md section 3
//!   was right; it was refused here before. The shot keeps its own loading around the rule: each object the rule
//!   reaches is loaded first (a shot is not load-free; the native is), and it takes the note's declaration check (a
//!   mode field not declared as an object is a data error). UNVERIFIED for the elemental step; the barrel and type
//!   steps were observed live (lane L7). **Off only** (review of #735): Reference keeps the earlier reading exactly,
//!   the barrel's mode, else the type's, an elemental part with its own mode and no barrel mode `NotYet { NotRead }`,
//!   each field read leniently (the C++, `weapon_gen.cpp`, takes the type default there).
//! - [`shot`]: NATIVE_WEAPON_TRIGGER_AMMO.md (`FiringModeDefinitionFire`, `ProcessInstantHitBullet`) and
//!   NATIVE_WEAPON_FIRING.md sections 1.1, 1.7 and 6. A Bullet or HitScan pellet's damage is the weapon's
//!   `InstantHitDamage`, the instigator the shooter's controller, the damage class `InstantHitDamageTypes[fire mode]`,
//!   the weapon the damage causer, and with a firing mode the impact definition `InstantHitImpactDefinitions[fire
//!   mode]` unless the mode sets `bSuppressImpactEffects`. **Seen live** (PROJECTILE_FIRING_PATTERNS_LIVE.md R6, 59
//!   `TakeDamage` rows on bullymongs): the damage equals the stored bullet damage, one `TakeDamage` per pellet, and the
//!   damage class is the weapon's source class (`WillowDmgSource_Pistol`, `_Shotgun`).
//!
//! **The damage type definition the pipeline carries** is read as `InstantHitDamageTypeDefinitions[fire mode]`: the
//! array the script fills for the shot, and what NATIVE_WEAPON_FIRING.md section 6 calls "the damage type" the damage
//! is applied with. That the native passes this element, and not another object, is not separated in the notes:
//! UNVERIFIED. It agrees with the one live shotgun row of COMBAT_HIT_CHAIN.md (L3 section A: `DmgType_Normal`), which
//! is the non-elemental type default.
//!
//! **What answers `NotYet`:**
//! - **`ParityMode::Reference`** (unchanged, rule R3): no firing mode (`NotRead`), `Beam`/`Rocket` (`NotPorted`),
//!   `ProjectilesPerShot != 1` (`NotRead`), fire mode != 0 (`NotRead`), `ImpactResponses` (`NotRead`), `OnAnyImpact`
//!   (`NotRead`), and firing mode with its own `DamageTypeDefinition` (`NotRead`).
//! - **`ParityMode::Off`** (`NATIVE_GUN_SHOTS_AND_DIALOG_GROUP.md` §§1-4, decision `2026-12-04-41`, **UNVERIFIED** in
//!   game): [`shot`] resolves `FiringModeDef.DamageTypeDefinition` as a pure override via
//!   [`damage_type_for_firing_mode`]; [`plan_shot`] / [`fire_shot_with_ammo`] handle multi-pellet `Bullet`/`HitScan`
//!   shots (`GetMultiProjectileDamage` for player multi-pellet `Bullet`, full `InstantHitDamage` for AI, single-pellet,
//!   and `HitScan`), once-per-shot ammo deduction (`ConsumeAmmo`), and no-firing-mode zero-pellet shots;
//!   [`process_instant_hit_bullet`] handles `WillowGame.IDamageSurface` surface lookup, `ImpactResponses`
//!   (`bDisableRegularBulletDamage`), and `RunBehaviorsForImpact` (`"ImpactData"` packing into
//!   `Engine.BehaviorBase.BehaviorParameters`, refusing write-free `NotRead` when non-None
//!   `ExplosionOverrideDefinition` targets `WillowGame.Behavior_Explode`).
//!   Fire modes != 0 (`NotRead`) and `Beam`/`Rocket` (`NotPorted`) remain `NotYet`.
//!
//! **Bad data:** every property a refusal reads is read as declared (`access::required`): a weapon or firing mode
//! whose class does not declare it is an error, not a pass (review r1 of #393).
//!
//! **Not modelled, said so:** a Bullet's flight (its damage lands after `distance / speed`, R6; a run's shot lands at
//! once), the momentum (the ray direction times `InstantHitMomentum`: a run has no aim, so the zero vector), the hit
//! location and the hit information (bone, physical material), spread and pattern (which decide whether the pellet
//! hits at all), ammunition. Actors that forward a hit to an owner are not separated: the enemy pawn takes the direct
//! path, as the live rows show for bullymongs.

use ow_core::{NotYet, ParityMode};
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ClassId, FuncId, ObjRef, PropAddr, PropId, StructId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::Vm;
use ow_vm::error::VmError;
use ow_world::pools::{Counters, after_counted_writes};

use super::ShotParts;
use super::access::{
    array, error, get, integer, loaded, number, object, object_of, path_of, required, set, truth,
};

/// The records behind the rules (module documentation).
pub const RECORD: &str = "NATIVE_WEAPON_TRIGGER_AMMO.md (FiringModeDefinitionFire, ProcessInstantHitBullet); \
     NATIVE_WEAPON_FIRING.md sections 1.1, 1.7 and 6; decision 2026-11-19-06";
/// The note closing multi-pellet shots, no-firing-mode return, firing-mode `DamageTypeDefinition` override, and
/// `ImpactResponses` / `RunBehaviorsForImpact` (PR #845, decision 2026-12-04-23). Every rule is UNVERIFIED in game.
pub const RECORD_GUN_SHOTS: &str = "docs/verification/NATIVE_GUN_SHOTS_AND_DIALOG_GROUP.md";
/// Surface interface queried by `WillowWeapon.GetDamageSurfaceTypeFromImpact` (cooked `WillowGame.upk`).
pub const DAMAGE_SURFACE_INTERFACE: &str = "WillowGame.IDamageSurface";
/// Named behavior variable key packed by `FiringModeDefinition.RunBehaviorsForImpact`.
pub const IMPACT_DATA_VAR_NAME: &str = "ImpactData";
/// `EDamageSurfaceType.SURFACE_Default` (returned when `HitActor` is None or does not implement `IDamageSurface`).
pub const SURFACE_DEFAULT: u8 = 0;
/// Host work-budget cap for `ProjectilesPerShot` in [`fire_instant_shot`] (prevents OOM or runaway trace loops on
/// malformed or modded huge pellet counts; Sol r3 finding 1).
pub const MAX_PELLETS_PER_SHOT: i32 = 256;

/// `FiringModeDefinition.EWillowWeaponFireType` (NATIVE_WEAPON_FIRING.md section 1.1, decoded from the package).
pub const FIRE_TYPES: [&str; 4] = ["Bullet", "Beam", "Rocket", "HitScan"];

/// The definition-data objects a shot's setup reads: the weapon type, the elemental part and the barrel part.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WeaponParts {
    pub weapon_type: ObjRef,
    pub elemental: Option<ObjRef>,
    pub barrel: Option<ObjRef>,
}

impl WeaponParts {
    pub fn new(weapon_type: ObjRef, elemental: Option<ObjRef>, barrel: Option<ObjRef>) -> WeaponParts {
        WeaponParts {
            weapon_type,
            elemental,
            barrel,
        }
    }
}

/// What one pellet of a shot hands the hit chain.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shot {
    /// The weapon's `InstantHitDamage`.
    pub damage: f64,
    /// `InstantHitDamageTypes[fire mode]`.
    pub source: ClassId,
    /// `InstantHitDamageTypeDefinitions[fire mode]` (None when the array has no such element).
    pub damage_type: Option<ObjRef>,
    /// The impact definition and the causer (the weapon).
    pub parts: ShotParts,
    /// The firing mode's `FireType`, an index into [`FIRE_TYPES`] (Bullet or HitScan: the others are refused).
    pub fire_type: usize,
}

/// `StaticGetWeaponDamageType` (module documentation).
pub fn weapon_damage_type(vm: &mut Vm, parts: &WeaponParts) -> Result<Option<ObjRef>, VmError> {
    if let Some(part) = parts.elemental {
        let part = loaded(vm, part)?;
        if let Some(custom) = object(vm, part, "CustomDamageTypeDefinition")? {
            return Ok(Some(custom));
        }
    }
    let weapon_type = loaded(vm, parts.weapon_type)?;
    object(vm, weapon_type, "DefaultDamageTypeDefinition")
}

/// `GetFiringModeDefinition` (module documentation): in Off the shared rule, each object loaded when the rule reaches
/// it; in Reference the earlier reading, unchanged (review of #735).
pub fn firing_mode(vm: &mut Vm, parts: &WeaponParts) -> Result<Option<ObjRef>, VmError> {
    if vm.parity == ow_core::ParityMode::Reference {
        return reference_firing_mode(vm, parts);
    }
    ow_inventory::equip::firing_mode::rule(
        vm,
        parts.barrel,
        parts.elemental,
        Some(parts.weapon_type),
        &mut |vm, _, o| loaded(vm, o),
    )
}

/// Reference's reading, as it was before lane IMPL-GETFIRINGMODEDEFINITION: the barrel's mode, else (both records
/// agree only when the elemental part has none) the type's.
fn reference_firing_mode(vm: &mut Vm, parts: &WeaponParts) -> Result<Option<ObjRef>, VmError> {
    if let Some(barrel) = parts.barrel {
        let barrel = loaded(vm, barrel)?;
        if let Some(custom) = object(vm, barrel, "CustomFiringModeDefinition")? {
            return Ok(Some(custom));
        }
    }
    if let Some(part) = parts.elemental {
        let part = loaded(vm, part)?;
        if object(vm, part, "CustomFiringModeDefinition")?.is_some() {
            return Err(not_read(
                "the firing mode of a weapon whose elemental part has its own and whose barrel has none \
                 (NATIVE_WEAPON_TRIGGER_AMMO.md section 3 takes the elemental part's, NATIVE_WEAPON_FIRING.md \
                 section 1.1 the type's)",
            ));
        }
    }
    let weapon_type = loaded(vm, parts.weapon_type)?;
    object(vm, weapon_type, "DefaultFiringModeDefinition")
}

/// Writes element 0 of the weapon's array `name`: the element replaced, or the array grown to one element when it
/// is empty (UnrealScript's assignment to an element past the end grows the array).
fn set_first(vm: &mut Vm, weapon: ObjRef, name: &str, v: Value) -> Result<(), VmError> {
    let mut items = array(vm, weapon, name)?;
    match items.first_mut() {
        Some(first) => *first = v,
        None => items.push(v),
    }
    if !set(vm, weapon, name, Value::array(items))? {
        return Err(error(format!("combat shot: the weapon has no array {name}")));
    }
    Ok(())
}

/// The script's fire mode 0 setup on `weapon` (module documentation).
pub fn initialize_fire_mode(vm: &mut Vm, weapon: ObjRef, parts: &WeaponParts) -> Result<(), VmError> {
    let weapon_type = loaded(vm, parts.weapon_type)?;
    let source = match get(vm, weapon_type, "InstantHitDamageType")? {
        Some(Value::Class(c)) => Value::Class(c),
        Some(Value::None) | None => Value::Class(None),
        Some(other) => {
            return Err(error(format!(
                "combat shot: the weapon type's InstantHitDamageType holds {}, not a class",
                other.kind_name()
            )));
        }
    };
    set_first(vm, weapon, "InstantHitDamageTypes", source)?;
    let damage_type = weapon_damage_type(vm, parts)?;
    set_first(
        vm,
        weapon,
        "InstantHitDamageTypeDefinitions",
        Value::Object(damage_type),
    )?;
    let mut impact = object(vm, weapon_type, "WeaponImpact")?;
    if let Some(part) = parts.elemental {
        let part = loaded(vm, part)?;
        if let Some(own) = object(vm, part, "WeaponImpact")? {
            impact = Some(own);
        }
    }
    set_first(vm, weapon, "InstantHitImpactDefinitions", Value::Object(impact))
}

/// The unit a missing property's error names.
const UNIT: &str = "combat shot";

/// Array property `name` of `o`, which the class must declare as an array (bad data otherwise).
fn required_array(vm: &mut Vm, o: ObjRef, name: &str) -> Result<Vec<Value>, VmError> {
    match required(vm, o, name, UNIT)? {
        Value::Array(items) => Ok((*items).clone()),
        other => Err(error(format!("{UNIT}: {name} holds {}, not an array", other.kind_name()))),
    }
}

fn not_read(what: impl Into<String>) -> VmError {
    NotYet::not_read(what.into(), RECORD).into()
}

/// One pellet of `weapon`'s shot with the firing mode `mode` (module documentation): the checks, then the values.
///
/// In `ParityMode::Reference`, every earlier `NotRead` refusal is preserved unchanged. In `ParityMode::Off`,
/// `FiringModeDef.DamageTypeDefinition` is resolved as a pure override via [`damage_type_for_firing_mode`]
/// (NATIVE_GUN_SHOTS_AND_DIALOG_GROUP.md §3.3, UNVERIFIED); callers needing multi-pellet shots, no-firing-mode zero-hit
/// handling, ammo consumption, or `ImpactResponses` / `RunBehaviorsForImpact` use [`plan_shot`],
/// [`fire_shot_with_ammo`], and [`process_instant_hit_bullet`].
pub fn shot(vm: &mut Vm, weapon: ObjRef, mode: Option<ObjRef>) -> Result<Shot, VmError> {
    if vm.parity == ParityMode::Reference {
        return reference_shot(vm, weapon, mode);
    }
    let fire_mode = integer(&required(vm, weapon, "CurrentFireMode", UNIT)?);
    if fire_mode != 0 {
        return Err(not_read(format!(
            "a shot in fire mode {fire_mode} (the weapon's setup script fills fire mode 0 only)"
        )));
    }
    let projectiles = integer(&required(vm, weapon, "ProjectilesPerShot", UNIT)?);
    if projectiles != 1 {
        return Err(not_read(format!(
            "the damage each of {projectiles} projectiles carries (use plan_shot for multi-pellet Off shots)"
        )));
    }
    let Some(mode) = mode else {
        return Err(not_read(
            "a shot from a weapon with no firing mode (use plan_shot / fire_shot_with_ammo for Off zero-pellet shots)",
        ));
    };
    let mode = loaded(vm, mode)?;
    let fire_type = read_fire_type(vm, mode)?;
    if !required_array(vm, mode, "ImpactResponses")?.is_empty() {
        return Err(not_read(
            "a firing mode's ImpactResponses (use process_instant_hit_bullet with an ImpactRecord in Off)",
        ));
    }
    if !required_array(vm, mode, "OnAnyImpact")?.is_empty() {
        return Err(not_read(
            "a firing mode's OnAnyImpact behaviors (use process_instant_hit_bullet with an ImpactRecord in Off)",
        ));
    }
    let suppress = required(vm, mode, "bSuppressImpactEffects", UNIT)?;
    let impact = if truth(vm, &suppress) {
        None
    } else {
        array(vm, weapon, "InstantHitImpactDefinitions")?
            .first()
            .and_then(super::access::object_of)
    };
    let source = match array(vm, weapon, "InstantHitDamageTypes")?.first() {
        Some(Value::Class(Some(c))) => *c,
        _ => {
            return Err(error(
                "combat shot: the weapon's InstantHitDamageTypes has no damage class for fire mode 0",
            ));
        }
    };
    // Off (§3.3): pure override — FiringModeDef.DamageTypeDefinition if non-None, else InstantHitDamageTypeDefinitions[0].
    let damage_type = damage_type_for_firing_mode(vm, weapon, Some(mode))?;
    let damage = get(vm, weapon, "InstantHitDamage")?
        .map(|v| number(&v))
        .ok_or_else(|| error("combat shot: the weapon has no InstantHitDamage"))?;
    if !damage.is_finite() {
        return Err(error("combat shot: the weapon's InstantHitDamage is not finite"));
    }
    Ok(Shot {
        damage,
        source,
        damage_type,
        parts: ShotParts::new(impact, Some(weapon)),
        fire_type,
    })
}

/// `ParityMode::Reference` shot path, unchanged from before PR #845 closures.
fn reference_shot(vm: &mut Vm, weapon: ObjRef, mode: Option<ObjRef>) -> Result<Shot, VmError> {
    let fire_mode = integer(&required(vm, weapon, "CurrentFireMode", UNIT)?);
    if fire_mode != 0 {
        return Err(not_read(format!(
            "a shot in fire mode {fire_mode} (the weapon's setup script fills fire mode 0 only)"
        )));
    }
    let projectiles = integer(&required(vm, weapon, "ProjectilesPerShot", UNIT)?);
    if projectiles != 1 {
        return Err(not_read(format!(
            "the damage each of {projectiles} projectiles carries (InstantHitDamage or GetMultiProjectileDamage's \
             share, behind a shooter check the notes did not identify)"
        )));
    }
    let Some(mode) = mode else {
        return Err(not_read(
            "a shot from a weapon with no firing mode (NATIVE_WEAPON_TRIGGER_AMMO.md section 3: InstantFire does \
             nothing, the ammunition is still spent; NATIVE_WEAPON_FIRING.md section 1.2 step 4: the HitScan path)",
        ));
    };
    let fire_type;
    let mut impact = None;
    {
        let mode = loaded(vm, mode)?;
        fire_type = read_fire_type(vm, mode)?;
        if object_of(&required(vm, mode, "DamageTypeDefinition", UNIT)?).is_some() {
            return Err(not_read(
                "a firing mode with its own DamageTypeDefinition (how it combines with the weapon's is not read)",
            ));
        }
        if !required_array(vm, mode, "ImpactResponses")?.is_empty() {
            return Err(not_read(
                "a firing mode's ImpactResponses (the response is picked by the impact's surface type, \
                 GetDamageSurfaceTypeFromImpact, which is not read)",
            ));
        }
        if !required_array(vm, mode, "OnAnyImpact")?.is_empty() {
            return Err(not_read(
                "a firing mode's OnAnyImpact behaviors (RunBehaviorsForImpact was not worked through)",
            ));
        }
        let suppress = required(vm, mode, "bSuppressImpactEffects", UNIT)?;
        let suppress = truth(vm, &suppress);
        if !suppress {
            impact = array(vm, weapon, "InstantHitImpactDefinitions")?
                .first()
                .and_then(super::access::object_of);
        }
    }
    let source = match array(vm, weapon, "InstantHitDamageTypes")?.first() {
        Some(Value::Class(Some(c))) => *c,
        _ => {
            return Err(error(
                "combat shot: the weapon's InstantHitDamageTypes has no damage class for fire mode 0",
            ));
        }
    };
    let damage_type = array(vm, weapon, "InstantHitDamageTypeDefinitions")?
        .first()
        .and_then(super::access::object_of);
    let damage = get(vm, weapon, "InstantHitDamage")?
        .map(|v| number(&v))
        .ok_or_else(|| error("combat shot: the weapon has no InstantHitDamage"))?;
    Ok(Shot {
        damage,
        source,
        damage_type,
        parts: ShotParts::new(impact, Some(weapon)),
        fire_type,
    })
}

fn read_fire_type(vm: &mut Vm, mode: ObjRef) -> Result<usize, VmError> {
    let kind = integer(&required(vm, mode, "FireType", UNIT)?);
    let index = usize::try_from(kind)
        .ok()
        .filter(|i| *i < FIRE_TYPES.len())
        .ok_or_else(|| error(format!("combat shot: the firing mode's FireType {kind} is not one of the four")))?;
    if matches!(index, 1 | 2) {
        return Err(NotYet::not_ported(
            format!(
                "a {} shot (its own path, not a bullet's impact: {})",
                FIRE_TYPES[index],
                path_of(vm, Some(mode))
            ),
            RECORD,
        )
        .into());
    }
    Ok(index)
}

// ---------------------------------------------------------------------------------------------------------------
// Off multi-pellet, firing-mode DamageTypeDefinition, ammo, and ImpactResponses / RunBehaviorsForImpact
// (NATIVE_GUN_SHOTS_AND_DIALOG_GROUP.md §§1-4, UNVERIFIED in game; Reference unchanged)
// ---------------------------------------------------------------------------------------------------------------

/// Result of [`plan_shot`]: the pellet count and per-pellet [`Shot`] parameters.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShotBatch {
    /// Number of pellets (`ProjectilesPerShot`, clamped to `>= 0`).
    pub pellets: i32,
    /// Per-pellet damage and hit-chain parameters.
    pub shot: Shot,
}

/// Result of [`fire_shot_with_ammo`]: ammo deducted once per trigger pull plus the planned pellet batch (if any).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FiredShot {
    /// Amount of ammo spent once per trigger pull (`0` when `InvManager.bInfiniteAmmo` is true).
    pub ammo_spent: i32,
    /// `None` when `GetFiringModeDefinition()` is `None` (no pellets fired, ammo still spent).
    pub batch: Option<ShotBatch>,
}

/// Impact record supplied to [`damage_surface_type_from_impact`], [`run_behaviors_for_impact`], and
/// [`process_instant_hit_bullet`].
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ImpactRecord {
    /// `Impact.HitActor`.
    pub hit_actor: Option<ObjRef>,
    /// `Impact.HitInfo` (passed to `IDamageSurface.GetDamageSurfaceTypeFromHit`).
    pub hit_info: Option<Value>,
    /// Full `Impact` struct value packed into named variable `"ImpactData"` for `RunBehaviorsForImpact`.
    pub impact_value: Option<Value>,
}

impl ImpactRecord {
    pub fn new(hit_actor: Option<ObjRef>, hit_info: Option<Value>, impact_value: Option<Value>) -> Self {
        Self { hit_actor, hit_info, impact_value }
    }
}

/// Result of [`process_instant_hit_bullet`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BulletImpactOutcome {
    /// Resolved `EDamageSurfaceType` (`0` = `SURFACE_Default`).
    pub surface: u8,
    /// First matching index in `FiringModeDef.ImpactResponses`, if any.
    pub response_index: Option<usize>,
    /// Whether `TakeDamage` ran (`false` when `mode == None` or `bDisableRegularBulletDamage` is true).
    pub regular_damage_applied: bool,
    /// Number of non-empty behavior lists dispatched (`OnAnyImpact` and/or `ImpactResponses[idx].Behaviors`).
    pub behavior_batches_run: usize,
}

/// Result of [`fire_instant_shot`]: pellets fired, spread RNG draws taken, and per-pellet impact outcomes.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FiredInstantShot {
    pub pellets_fired: i32,
    pub spread_draws: usize,
    pub outcomes: Vec<BulletImpactOutcome>,
}

/// Safe diagnostic name lookup: never panics on a foreign or out-of-range `NameId` (Sol r1 finding 7).
fn safe_name(space: &ObjectSpace, id: ow_object::ids::NameId) -> String {
    space
        .names
        .get(id)
        .map(|s| s.into_owned())
        .unwrap_or_else(|| format!("<unknown:{id:?}>"))
}

fn check_resident(vm: &Vm, o: ObjRef, what: &str) -> Result<(), VmError> {
    let space = &vm.space;
    let obj = space
        .heap
        .get(o)
        .map_err(|e| error(format!("{what}: object is not live ({e})")))?;
    let path = ow_attr::eval::class_path(space, o);
    let label = format!("{path} {}", safe_name(space, obj.name));
    if vm.defs.is_unloaded(space, o) {
        return Err(NotYet::not_read(
            format!("{what}: {label} is an unloaded handle (a load is a write)"),
            RECORD_GUN_SHOTS,
        )
        .into());
    }
    if vm.defs.is_failed(space, o) {
        return Err(NotYet::not_read(format!("{what}: {label} failed to load"), RECORD_GUN_SHOTS).into());
    }
    let short = space
        .classes
        .get_layout(obj.class)
        .is_none_or(|l| !l.is_defined() || obj.slots.len() < l.slot_count() as usize);
    if short {
        return Err(NotYet::not_read(
            format!("{what}: {label} is a stand-in with no properties"),
            RECORD_GUN_SHOTS,
        )
        .into());
    }
    Ok(())
}

/// In `ParityMode::Off`, refuses write-free with typed `NotYet::NotRead` when property `p` on `o` (or inherited from
/// its CDO/archetype chain) was skipped during decode.
fn check_not_skipped(vm: &Vm, o: ObjRef, p: PropId, field: &str, what: &str) -> Result<(), VmError> {
    if vm.parity == ParityMode::Off && vm.defs.is_skipped_or_inherited(&vm.space, o, p) {
        return Err(NotYet::not_read(
            format!("{what}: {}.{field} was skipped when decoded", ow_attr::eval::class_path(&vm.space, o)),
            RECORD_GUN_SHOTS,
        )
        .into());
    }
    Ok(())
}

fn scalar_prop(
    space: &ObjectSpace,
    class: ClassId,
    name: &str,
    what: &str,
    want: &str,
    ok: fn(&PropKind) -> bool,
) -> Result<PropId, VmError> {
    let cls_path = space.classes.get_layout(class).map(|l| l.path().to_string()).unwrap_or_default();
    let p = space
        .prop(class, name)
        .ok_or_else(|| error(format!("{what}: {cls_path} has no property {name}")))?;
    match space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && ok(&d.kind) => Ok(p),
        Some(d) if d.array_dim != 1 => Err(error(format!(
            "{what}: {cls_path}.{name} is a static array of {} (expected scalar)",
            d.array_dim
        ))),
        _ => Err(error(format!("{what}: {cls_path}.{name} is not {want}"))),
    }
}

fn struct_scalar_field(
    space: &ObjectSpace,
    ty: StructId,
    name: &str,
    what: &str,
    want: &str,
    ok: fn(&PropKind) -> bool,
) -> Result<usize, VmError> {
    let layout = space
        .classes
        .struct_layout(ty)
        .ok_or_else(|| error(format!("{what}: struct has no layout")))?;
    let id = space
        .names
        .find(name)
        .ok_or_else(|| error(format!("{what}: struct declares no {name}")))?;
    let (index, decl) = layout
        .field(id)
        .ok_or_else(|| error(format!("{what}: struct declares no {name}")))?;
    if decl.array_dim != 1 {
        return Err(error(format!(
            "{what}: struct.{name} is a static array of {} (expected scalar)",
            decl.array_dim
        )));
    }
    if !ok(&decl.kind) {
        return Err(error(format!("{what}: struct.{name} is not {want}")));
    }
    usize::try_from(index).map_err(|_| error(format!("{what}: struct.{name} index out of range")))
}

fn read_scalar_float_finite(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<f64, VmError> {
    let space = &vm.space;
    let class = space.heap.get(o)?.class;
    let p = scalar_prop(space, class, name, what, "a float", |k| {
        matches!(k, PropKind::Float | PropKind::FloatAttribute)
    })?;
    check_not_skipped(vm, o, p, name, what)?;
    match space.read(o, PropAddr::scalar(p))? {
        Value::Float(f) if f.is_finite() => Ok(f64::from(*f)),
        Value::Float(_) => Err(error(format!("{what}: {name} is not finite"))),
        other => Err(error(format!("{what}: {name} holds {}, not a float", other.kind_name()))),
    }
}

fn read_scalar_int(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<i32, VmError> {
    let space = &vm.space;
    let class = space.heap.get(o)?.class;
    let p = scalar_prop(space, class, name, what, "an int", |k| {
        matches!(k, PropKind::Int | PropKind::IntAttribute)
    })?;
    check_not_skipped(vm, o, p, name, what)?;
    match space.read(o, PropAddr::scalar(p))? {
        Value::Int(i) => Ok(*i),
        other => Err(error(format!("{what}: {name} holds {}, not an int", other.kind_name()))),
    }
}

fn read_scalar_byte(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<u8, VmError> {
    let space = &vm.space;
    let class = space.heap.get(o)?.class;
    let p = scalar_prop(space, class, name, what, "a byte", |k| matches!(k, PropKind::Byte { .. }))?;
    check_not_skipped(vm, o, p, name, what)?;
    match space.read(o, PropAddr::scalar(p))? {
        Value::Byte(b) => Ok(*b),
        other => Err(error(format!("{what}: {name} holds {}, not a byte", other.kind_name()))),
    }
}

fn read_scalar_bool(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<bool, VmError> {
    let space = &vm.space;
    let class = space.heap.get(o)?.class;
    let p = scalar_prop(space, class, name, what, "a bool", |k| matches!(k, PropKind::Bool))?;
    check_not_skipped(vm, o, p, name, what)?;
    match space.read(o, PropAddr::scalar(p))? {
        Value::Bool(b) => Ok(*b),
        other => Err(error(format!("{what}: {name} holds {}, not a bool", other.kind_name()))),
    }
}

fn read_scalar_object(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<ObjRef>, VmError> {
    let space = &vm.space;
    let class = space.heap.get(o)?.class;
    let p = scalar_prop(space, class, name, what, "an object", |k| matches!(k, PropKind::Object { .. }))?;
    check_not_skipped(vm, o, p, name, what)?;
    match space.read(o, PropAddr::scalar(p))? {
        Value::Object(v) => Ok(*v),
        other => Err(error(format!("{what}: {name} holds {}, not an object", other.kind_name()))),
    }
}

fn read_object_array(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Vec<Value>, VmError> {
    let space = &vm.space;
    let class = space.heap.get(o)?.class;
    let p = scalar_prop(space, class, name, what, "an array of objects", |k| {
        matches!(k, PropKind::Array(inner) if matches!(**inner, PropKind::Object { .. }))
    })?;
    check_not_skipped(vm, o, p, name, what)?;
    match space.read(o, PropAddr::scalar(p))? {
        Value::Array(items) => Ok((**items).clone()),
        other => Err(error(format!("{what}: {name} holds {}, not an array", other.kind_name()))),
    }
}

/// `Pawn.IsPlayerPawn()` for `WillowLightProjectileManager.AddProj` (NATIVE_GUN_SHOTS_AND_DIALOG_GROUP.md §2.2,
/// UNVERIFIED). Strictly read-only and load-free:
/// - `None` -> `false`;
/// - `WillowGame.WillowPlayerPawn` (or subclass) -> unconditionally `true`;
/// - `Engine.Pawn` (or subclass, covering `Pawn`, `GearboxPawn`, `WillowPawn`, `WillowAIPawn`) -> `true` iff
///   `Controller != None` and `Controller.bIsPlayer == true`;
/// - non-`Pawn` -> `VmError::Script`.
pub fn is_player_pawn(vm: &Vm, shooter: Option<ObjRef>) -> Result<bool, VmError> {
    const WHAT: &str = "Pawn.IsPlayerPawn";
    let Some(shooter) = shooter else { return Ok(false) };
    let space = &vm.space;
    let class = space.heap.get(shooter)?.class;
    if space
        .classes
        .by_path("WillowGame.WillowPlayerPawn")
        .is_some_and(|p| space.classes.is_child_of(class, p))
    {
        return Ok(true);
    }
    let is_pawn = space
        .classes
        .by_path("Engine.Pawn")
        .is_some_and(|p| space.classes.is_child_of(class, p))
        || space
            .classes
            .by_path("WillowGame.WillowPawn")
            .is_some_and(|p| space.classes.is_child_of(class, p));
    if !is_pawn {
        return Err(error(format!(
            "{WHAT}: {} is not a Pawn",
            ow_attr::eval::class_path(space, shooter)
        )));
    }
    check_resident(vm, shooter, WHAT)?;
    let Some(ctrl) = read_scalar_object(vm, shooter, "Controller", WHAT)? else {
        return Ok(false);
    };
    check_resident(vm, ctrl, WHAT)?;
    read_scalar_bool(vm, ctrl, "bIsPlayer", WHAT)
}

/// `WillowWeapon.GetMultiProjectileDamage()` (NATIVE_GUN_SHOTS_AND_DIALOG_GROUP.md §2.2, UNVERIFIED).
/// Strictly read-only and load-free. Walks `InstantHitDamageModifierStack`:
/// - `MT_Scale` (`0`): `val > 0.0` summed into `scale_pos`, `val <= 0.0` summed into `scale_neg`,
///   `scale_factor = (1.0 + scale_pos) / (1.0 - scale_neg)`;
/// - `MT_PreAdd` (`1`): summed into `pre_add`;
/// - `MT_PostAdd` (`2`): summed into `post_add`;
/// - returns `(pre_add * scale_factor + post_add) / ProjectilesPerShot + InstantHitDamageBaseValue * scale_factor`.
pub fn get_multi_projectile_damage(vm: &Vm, weapon: ObjRef) -> Result<f64, VmError> {
    const WHAT: &str = "WillowWeapon.GetMultiProjectileDamage";
    check_resident(vm, weapon, WHAT)?;
    let projectiles = read_scalar_int(vm, weapon, "ProjectilesPerShot", WHAT)?;
    if projectiles <= 0 {
        return Err(error(format!("{WHAT}: ProjectilesPerShot must be > 0, got {projectiles}")));
    }
    let base = read_scalar_float_finite(vm, weapon, "InstantHitDamageBaseValue", WHAT)?;
    let stack = read_object_array(vm, weapon, "InstantHitDamageModifierStack", WHAT)?;
    let (mut scale_pos, mut scale_neg, mut pre_add, mut post_add) = (0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64);
    for entry in &stack {
        let m = match entry {
            Value::Object(Some(m)) => *m,
            Value::Object(None) => continue,
            other => {
                return Err(error(format!(
                    "{WHAT}: InstantHitDamageModifierStack entry holds {}, not an object",
                    other.kind_name()
                )));
            }
        };
        check_resident(vm, m, WHAT)?;
        let kind = read_scalar_byte(vm, m, "Type", WHAT)?;
        let val = read_scalar_float_finite(vm, m, "Value", WHAT)?;
        match kind {
            0 => {
                if val > 0.0 {
                    scale_pos += val;
                } else {
                    scale_neg += val;
                }
            }
            1 => pre_add += val,
            2 => post_add += val,
            other => return Err(error(format!("{WHAT}: unknown AttributeModifier.Type {other}"))),
        }
    }
    let denom = 1.0 - scale_neg;
    if !denom.is_finite() || denom == 0.0 {
        return Err(error(format!("{WHAT}: non-finite or zero scale denominator")));
    }
    let scale_factor = (1.0 + scale_pos) / denom;
    let per_pellet = (pre_add * scale_factor + post_add) / f64::from(projectiles) + base * scale_factor;
    if !(scale_factor.is_finite() && per_pellet.is_finite()) {
        return Err(error(format!("{WHAT}: computed per-pellet damage is not finite")));
    }
    Ok(per_pellet)
}

/// Per-pellet damage in Off (NATIVE_GUN_SHOTS_AND_DIALOG_GROUP.md §2.2, UNVERIFIED):
/// - `HitScan` (`fire_type == 3`): always full `InstantHitDamage`;
/// - `Bullet` (`fire_type == 0`): full `InstantHitDamage` when `projectiles <= 1`, `shooter == None`, or
///   `!is_player_pawn(shooter)`; [`get_multi_projectile_damage`] when `projectiles > 1` and `is_player_pawn(shooter)`.
pub fn pellet_damage(
    vm: &Vm,
    weapon: ObjRef,
    fire_type: usize,
    projectiles: i32,
    shooter: Option<ObjRef>,
) -> Result<f64, VmError> {
    const WHAT: &str = "combat shot";
    check_resident(vm, weapon, WHAT)?;
    let full = read_scalar_float_finite(vm, weapon, "InstantHitDamage", WHAT)?;
    if fire_type == 3 || projectiles <= 1 || shooter.is_none() {
        return Ok(full);
    }
    if is_player_pawn(vm, shooter)? {
        get_multi_projectile_damage(vm, weapon)
    } else {
        Ok(full)
    }
}

/// `WillowWeapon.GetDamageTypeDefinitionForFiringMode(FiringModeDef)` (NATIVE_GUN_SHOTS_AND_DIALOG_GROUP.md §3.3,
/// UNVERIFIED). Strictly read-only and load-free. Pure override:
/// 1. `FiringModeDef.DamageTypeDefinition` when `mode` is `Some` and its field is non-None (does NOT touch weapon
///    fallback `InstantHitDamageTypeDefinitions` on the taken override branch; Sol r1 finding 6);
/// 2. else `weapon.InstantHitDamageTypeDefinitions[0]` when non-empty (always index `0`, not `CurrentFireMode`);
/// 3. else `None`.
pub fn damage_type_for_firing_mode(vm: &Vm, weapon: ObjRef, mode: Option<ObjRef>) -> Result<Option<ObjRef>, VmError> {
    const WHAT: &str = "WillowWeapon.GetDamageTypeDefinitionForFiringMode";
    check_resident(vm, weapon, WHAT)?;
    if let Some(mode) = mode {
        check_resident(vm, mode, WHAT)?;
        if let Some(dt) = read_scalar_object(vm, mode, "DamageTypeDefinition", WHAT)? {
            return Ok(Some(dt));
        }
    }
    let defs = read_object_array(vm, weapon, "InstantHitDamageTypeDefinitions", WHAT)?;
    match defs.first() {
        Some(Value::Object(o)) => Ok(*o),
        Some(other) => Err(error(format!(
            "{WHAT}: InstantHitDamageTypeDefinitions[0] holds {}, not an object",
            other.kind_name()
        ))),
        None => Ok(None),
    }
}

/// Preflight for [`consume_shot_ammo`]: returns `Ok(None)` if infinite ammo (`bInfiniteAmmo == true`, without
/// reading untaken `ShotCost` or `AddAmmo`; Sol r1 finding 6), or `Ok(Some((add_ammo_fn, shot_cost)))` after
/// validating residency, scalar declarations, and VM call entry (`check_call`) with zero writes/loads.
fn preflight_consume_ammo(vm: &Vm, weapon: ObjRef) -> Result<Option<(FuncId, i32)>, VmError> {
    const WHAT: &str = "WillowWeapon.ConsumeAmmo";
    check_resident(vm, weapon, WHAT)?;
    if let Some(mgr) = read_scalar_object(vm, weapon, "InvManager", WHAT)? {
        check_resident(vm, mgr, WHAT)?;
        if read_scalar_bool(vm, mgr, "bInfiniteAmmo", WHAT)? {
            return Ok(None);
        }
    }
    let space = &vm.space;
    let class = space.heap.get(weapon)?.class;
    let cost_p = scalar_prop(space, class, "ShotCost", WHAT, "an int", |k| {
        matches!(k, PropKind::Int | PropKind::IntAttribute)
    })?;
    check_not_skipped(vm, weapon, cost_p, "ShotCost", WHAT)?;
    let shot_cost = match space.read(weapon, PropAddr::scalar(cost_p))? {
        Value::Int(i) => *i,
        other => return Err(error(format!("{WHAT}: ShotCost holds {}, not an int", other.kind_name()))),
    };
    let state = space.heap.get(weapon)?.state;
    let f = match vm.find_loaded_method(class, "AddAmmo", state) {
        None => {
            return Err(NotYet::not_read(
                format!("{WHAT}: code of AddAmmo on {} is not loaded (a load is a write)", ow_attr::eval::class_path(space, weapon)),
                RECORD_GUN_SHOTS,
            )
            .into());
        }
        Some(None) => return Err(error(format!("{WHAT}: {} has no AddAmmo", ow_attr::eval::class_path(space, weapon)))),
        Some(Some(f)) => f,
    };
    let delta = shot_cost.checked_neg().ok_or_else(|| error(format!("{WHAT}: ShotCost overflow")))?;
    vm.check_call(f, vec![Value::Int(delta)])?;
    Ok(Some((f, shot_cost)))
}

/// `WillowWeapon.ConsumeAmmo(CurrentFireMode)` (NATIVE_GUN_SHOTS_AND_DIALOG_GROUP.md §2.1 step 1, Off only, UNVERIFIED):
/// deducts `ShotCost` ONCE per trigger pull via `AddAmmo(-ShotCost)` unless `InvManager.bInfiniteAmmo` is true.
pub fn consume_shot_ammo(vm: &mut Vm, weapon: ObjRef) -> Result<i32, VmError> {
    if vm.parity != ParityMode::Off {
        return Err(NotYet::not_read("WillowWeapon.ConsumeAmmo is Off-only (Reference unchanged)", RECORD_GUN_SHOTS).into());
    }
    let Some((f, shot_cost)) = preflight_consume_ammo(vm, weapon)? else {
        return Ok(0);
    };
    let before = Counters::read(vm);
    let delta = -shot_cost;
    vm.call(f, Some(weapon), vec![Value::Int(delta)])
        .map_err(|e| after_counted_writes(vm, before, e))?;
    Ok(shot_cost)
}

/// Plans a full trigger pull's pellets in `ParityMode::Off` (NATIVE_GUN_SHOTS_AND_DIALOG_GROUP.md §§2-3, UNVERIFIED).
/// Strictly read-only and load-free in Off; in `ParityMode::Reference` delegates to [`reference_shot`] unchanged.
///
/// - When `mode == None` in Off: returns `Ok(None)` (`InstantFire` returns immediately without firing any pellets).
/// - When `mode == Some(m)` in Off: resolves `FireType` (`Bullet` 0 or `HitScan` 3; `Beam`/`Rocket` -> `NotPorted`),
///   `ProjectilesPerShot` (0..N), per-pellet damage (`GetMultiProjectileDamage` for player multi-pellet `Bullet`, full
///   `InstantHitDamage` for AI, single-pellet, or `HitScan`), and pure-override `DamageTypeDefinition`.
/// Optional scalar `Spread` float/float-attribute on `weapon` (`0.0` when undeclared). Checks decode-skip taint and
/// finiteness when declared.
fn read_optional_spread(vm: &Vm, weapon: ObjRef, what: &str) -> Result<f64, VmError> {
    let class = vm.space.heap.get(weapon)?.class;
    if vm.space.prop(class, "Spread").is_none() {
        return Ok(0.0);
    }
    read_scalar_float_finite(vm, weapon, "Spread", what)
}

/// Per-pellet spread perturbation draws when `Spread > 0.0` (2 uniform draws: azimuth + radial scale; 0 draws when
/// `spread <= 0.0`).
fn draw_pellet_spread(vm: &mut Vm, spread: f64) -> usize {
    if spread > 0.0 {
        let rng = vm.rng.crt(ow_core::rand::CrtStream::FiringSpread);
        let _ = ow_core::rand::frand_f32(rng);
        let _ = ow_core::rand::frand_f32(rng);
        2
    } else {
        0
    }
}

/// Validates and reads firing-mode & weapon fields needed for an Off instant shot WITHOUT evaluating damage yet (so
/// `HitScan` can trace before reading `InstantHitDamage`; Sol r1 finding 1).
struct ShotTemplate {
    pellets: i32,
    fire_type: usize,
    source: ClassId,
    damage_type: Option<ObjRef>,
    parts: ShotParts,
    spread: f64,
}

fn plan_shot_template(
    vm: &Vm,
    weapon: ObjRef,
    mode: Option<ObjRef>,
) -> Result<Option<ShotTemplate>, VmError> {
    const WHAT: &str = "combat shot";
    check_resident(vm, weapon, WHAT)?;
    let fire_mode = read_scalar_byte(vm, weapon, "CurrentFireMode", WHAT)?;
    if fire_mode != 0 {
        return Err(not_read(format!(
            "a shot in fire mode {fire_mode} (the weapon's setup script fills fire mode 0 only)"
        )));
    }
    let Some(mode) = mode else {
        // §3.1: InstantFire returns immediately when GetFiringModeDefinition() is None (zero pellets, zero hits).
        return Ok(None);
    };
    check_resident(vm, mode, WHAT)?;
    let fire_type_byte = read_scalar_byte(vm, mode, "FireType", WHAT)?;
    let fire_type = usize::from(fire_type_byte);
    if fire_type >= FIRE_TYPES.len() {
        return Err(error(format!(
            "{WHAT}: the firing mode's FireType {fire_type_byte} is not one of the four"
        )));
    }
    if matches!(fire_type, 1 | 2) {
        return Err(NotYet::not_ported(
            format!("a {} shot (its own path, not a bullet's impact: {})", FIRE_TYPES[fire_type], path_of(vm, Some(mode))),
            RECORD,
        )
        .into());
    }
    let projectiles = read_scalar_int(vm, weapon, "ProjectilesPerShot", WHAT)?;
    let suppress = read_scalar_bool(vm, mode, "bSuppressImpactEffects", WHAT)?;
    let damage_type = damage_type_for_firing_mode(vm, weapon, Some(mode))?;
    // Validate ImpactResponses and OnAnyImpact schemas (non-empty arrays are handled by process_instant_hit_bullet).
    let _ = read_impact_responses(vm, mode, WHAT)?;
    let _ = read_object_array(vm, mode, "OnAnyImpact", WHAT)?;
    let impact = if suppress {
        None
    } else {
        read_object_array(vm, weapon, "InstantHitImpactDefinitions", WHAT)?
            .first()
            .and_then(object_of)
    };
    let source = {
        let class = vm.space.heap.get(weapon)?.class;
        let p = scalar_prop(&vm.space, class, "InstantHitDamageTypes", WHAT, "an array of classes", |k| {
            matches!(k, PropKind::Array(inner) if matches!(**inner, PropKind::Class { .. }))
        })?;
        check_not_skipped(vm, weapon, p, "InstantHitDamageTypes", WHAT)?;
        match vm.space.read(weapon, PropAddr::scalar(p))? {
            Value::Array(items) => match items.first() {
                Some(Value::Class(Some(c))) => *c,
                _ => {
                    return Err(error(
                        "combat shot: the weapon's InstantHitDamageTypes has no damage class for fire mode 0",
                    ));
                }
            },
            other => return Err(error(format!("{WHAT}: InstantHitDamageTypes holds {}, not an array", other.kind_name()))),
        }
    };
    let spread = read_optional_spread(vm, weapon, WHAT)?;
    Ok(Some(ShotTemplate {
        pellets: projectiles.max(0),
        fire_type,
        source,
        damage_type,
        parts: ShotParts::new(impact, Some(weapon)),
        spread,
    }))
}

pub fn plan_shot(
    vm: &mut Vm,
    weapon: ObjRef,
    mode: Option<ObjRef>,
    shooter: Option<ObjRef>,
) -> Result<Option<ShotBatch>, VmError> {
    if vm.parity == ParityMode::Reference {
        let s = reference_shot(vm, weapon, mode)?;
        return Ok(Some(ShotBatch { pellets: 1, shot: s }));
    }
    let Some(tpl) = plan_shot_template(vm, weapon, mode)? else {
        return Ok(None);
    };
    let damage = pellet_damage(vm, weapon, tpl.fire_type, tpl.pellets, shooter)?;
    Ok(Some(ShotBatch {
        pellets: tpl.pellets,
        shot: Shot {
            damage,
            source: tpl.source,
            damage_type: tpl.damage_type,
            parts: tpl.parts,
            fire_type: tpl.fire_type,
        },
    }))
}

/// Executes the Off `InstantFire` pellet loop for `weapon` and `mode` (Sol r1 finding 1; UNVERIFIED):
/// - `mode == None` or `ProjectilesPerShot <= 0`: returns 0 pellets with 0 writes/hits.
/// - `Bullet` (`fire_type == 0`): computes and stores fire-time per-pellet `Shot` ONCE before the loop (so mid-flight
///   amp/weapon edits never alter already-fired pellets; Sol r1 finding 2), draws spread per pellet when `Spread > 0`,
///   traces, and runs [`process_instant_hit_bullet`] with the stored fire-time `Shot`.
/// - `HitScan` (`fire_type == 3`): per pellet, draws spread when `Spread > 0`, runs `trace_pellet` FIRST (skipping
///   damage on a miss `Ok(None)`), and on a hit evaluates full `InstantHitDamage` and runs
///   [`process_instant_hit_bullet`] (trace-before-damage ordering).
#[allow(clippy::too_many_arguments)]
pub fn fire_instant_shot(
    vm: &mut Vm,
    weapon: ObjRef,
    mode: Option<ObjRef>,
    shooter: Option<ObjRef>,
    self_object: Option<ObjRef>,
    instigator: Option<ObjRef>,
    event_data: Option<Value>,
    trace_pellet: impl FnMut(&mut Vm, i32) -> Result<Option<ImpactRecord>, VmError>,
    take_damage: impl FnMut(&mut Vm, i32, &Shot) -> Result<(), VmError>,
) -> Result<FiredInstantShot, VmError> {
    fire_instant_shot_with_after(
        vm,
        weapon,
        mode,
        shooter,
        self_object,
        instigator,
        event_data,
        trace_pellet,
        take_damage,
        |_vm, _pellet_idx, _outcome| Ok(()),
    )
}

/// [`fire_instant_shot`] with an `after_pellet` hook invoked right after each pellet's full impact dispatch
/// (regular `TakeDamage` + `OnAnyImpact` + `ImpactResponses[idx].Behaviors`, including pellets whose impact response
/// set `bDisableRegularBulletDamage = true`; Sol r3 finding 3).
#[allow(clippy::too_many_arguments)]
pub fn fire_instant_shot_with_after(
    vm: &mut Vm,
    weapon: ObjRef,
    mode: Option<ObjRef>,
    shooter: Option<ObjRef>,
    self_object: Option<ObjRef>,
    instigator: Option<ObjRef>,
    event_data: Option<Value>,
    mut trace_pellet: impl FnMut(&mut Vm, i32) -> Result<Option<ImpactRecord>, VmError>,
    mut take_damage: impl FnMut(&mut Vm, i32, &Shot) -> Result<(), VmError>,
    mut after_pellet: impl FnMut(&mut Vm, i32, &BulletImpactOutcome) -> Result<(), VmError>,
) -> Result<FiredInstantShot, VmError> {
    if vm.parity != ParityMode::Off {
        return Err(NotYet::not_read(
            "fire_instant_shot is Off-only (Reference unchanged)",
            RECORD_GUN_SHOTS,
        )
        .into());
    }
    let Some(tpl) = plan_shot_template(vm, weapon, mode)? else {
        return Ok(FiredInstantShot {
            pellets_fired: 0,
            spread_draws: 0,
            outcomes: Vec::new(),
        });
    };
    if tpl.pellets <= 0 {
        return Ok(FiredInstantShot {
            pellets_fired: 0,
            spread_draws: 0,
            outcomes: Vec::new(),
        });
    }
    // Sol r3 finding 1: enforce host work/allocation budget before sizing trace vectors or running the pellet loop.
    if tpl.pellets > MAX_PELLETS_PER_SHOT {
        return Err(VmError::Script {
            function: "WillowWeapon.InstantFire".to_string(),
            message: format!(
                "ProjectilesPerShot {} exceeds host pellet budget ({MAX_PELLETS_PER_SHOT})",
                tpl.pellets
            ),
        });
    }
    // For Bullet shots, freeze fire-time per-pellet damage BEFORE the pellet loop so mid-flight changes never alter it.
    let bullet_shot = if tpl.fire_type == 0 {
        let damage = pellet_damage(vm, weapon, tpl.fire_type, tpl.pellets, shooter)?;
        Some(Shot {
            damage,
            source: tpl.source,
            damage_type: tpl.damage_type,
            parts: tpl.parts,
            fire_type: tpl.fire_type,
        })
    } else {
        None
    };

    let before = Counters::read(vm);
    let mut spread_draws = 0usize;
    // Phase 1 (Sol r2 finding 1): trace ALL pellets BEFORE applying any damage or impact behaviors, so damage/impact
    // side effects from earlier pellets cannot alter what later pellet traces observe.
    let mut traced: Vec<(i32, ImpactRecord)> = Vec::with_capacity(tpl.pellets as usize);
    for pellet_idx in 0..tpl.pellets {
        spread_draws += draw_pellet_spread(vm, tpl.spread);
        if let Some(impact) = trace_pellet(vm, pellet_idx)
            .map_err(|e| after_counted_writes(vm, before, e))?
        {
            traced.push((pellet_idx, impact));
        }
    }
    // Phase 2: process traced impacts/damage in pellet order.
    let mut outcomes = Vec::with_capacity(traced.len());
    for (pellet_idx, impact) in traced {
        if let Some(stop) = super::partial_commit_stop(vm) {
            return Err(stop);
        }
        let pellet_shot = match &bullet_shot {
            Some(s) => s.clone(),
            None => {
                // HitScan (fire_type == 3): all traces ran FIRST; now read full InstantHitDamage for each hit.
                let damage = pellet_damage(vm, weapon, tpl.fire_type, tpl.pellets, shooter)
                    .map_err(|e| after_counted_writes(vm, before, e))?;
                Shot {
                    damage,
                    source: tpl.source,
                    damage_type: tpl.damage_type,
                    parts: tpl.parts,
                    fire_type: tpl.fire_type,
                }
            }
        };
        let other = impact.hit_actor;
        let out = process_instant_hit_bullet(
            vm,
            weapon,
            mode,
            Some(&pellet_shot),
            &impact,
            self_object,
            instigator,
            other,
            event_data.clone(),
            |vm, s| take_damage(vm, pellet_idx, s),
        )
        .map_err(|e| after_counted_writes(vm, before, e))?;
        after_pellet(vm, pellet_idx, &out).map_err(|e| after_counted_writes(vm, before, e))?;
        outcomes.push(out);
        if let Some(stop) = super::partial_commit_stop(vm) {
            return Err(stop);
        }
    }
    Ok(FiredInstantShot {
        pellets_fired: tpl.pellets,
        spread_draws,
        outcomes,
    })
}

/// `WillowWeapon.SharedFireAmmunition` -> `ConsumeAmmo` + `InstantFire` in `ParityMode::Off`
/// (NATIVE_GUN_SHOTS_AND_DIALOG_GROUP.md §§2.1, 3.1, UNVERIFIED): preflights both ammo consumption and shot planning
/// before any write, consumes `ShotCost` ONCE per trigger pull (even when `ProjectilesPerShot > 1` or `mode == None`),
/// and returns `batch: None` when `mode == None`.
pub fn fire_shot_with_ammo(
    vm: &mut Vm,
    weapon: ObjRef,
    mode: Option<ObjRef>,
    shooter: Option<ObjRef>,
) -> Result<FiredShot, VmError> {
    if vm.parity != ParityMode::Off {
        return Err(NotYet::not_read(
            "fire_shot_with_ammo is Off-only (Reference unchanged)",
            RECORD_GUN_SHOTS,
        )
        .into());
    }
    // Preflight both ammo consumption and shot planning before mutating anything.
    let ammo_plan = preflight_consume_ammo(vm, weapon)?;
    let batch = plan_shot(vm, weapon, mode, shooter)?;
    let before = Counters::read(vm);
    let ammo_spent = match ammo_plan {
        Some((f, shot_cost)) => {
            vm.call(f, Some(weapon), vec![Value::Int(-shot_cost)])
                .map_err(|e| after_counted_writes(vm, before, e))?;
            shot_cost
        }
        None => 0,
    };
    Ok(FiredShot { ammo_spent, batch })
}

// ---------------------------------------------------------------------------------------------------------------
// ImpactResponses & RunBehaviorsForImpact (NATIVE_GUN_SHOTS_AND_DIALOG_GROUP.md §4, UNVERIFIED)
// ---------------------------------------------------------------------------------------------------------------

/// Parsed `FiringModeDefinition.BulletImpactEventData` entry.
struct ParsedImpactResponse {
    damage_surface_type: u8,
    disable_regular_bullet_damage: bool,
    behaviors: Vec<Value>,
}

fn read_impact_responses(vm: &Vm, mode: ObjRef, what: &str) -> Result<Vec<ParsedImpactResponse>, VmError> {
    let space = &vm.space;
    let class = space.heap.get(mode)?.class;
    let p = scalar_prop(space, class, "ImpactResponses", what, "an array of structs", |k| {
        matches!(k, PropKind::Array(inner) if matches!(**inner, PropKind::Struct(_)))
    })?;
    check_not_skipped(vm, mode, p, "ImpactResponses", what)?;
    let items = match space.read(mode, PropAddr::scalar(p))? {
        Value::Array(items) => items.clone(),
        other => return Err(error(format!("{what}: ImpactResponses holds {}, not an array", other.kind_name()))),
    };
    let mut out = Vec::with_capacity(items.len());
    for entry in items.iter() {
        let Some(s) = entry.as_struct() else {
            return Err(error(format!("{what}: ImpactResponses entry holds {}, not a struct", entry.kind_name())));
        };
        let surf_i = struct_scalar_field(space, s.ty, "DamageSurfaceType", what, "a byte", |k| {
            matches!(k, PropKind::Byte { .. })
        })?;
        let dis_i = struct_scalar_field(space, s.ty, "bDisableRegularBulletDamage", what, "a bool", |k| {
            matches!(k, PropKind::Bool)
        })?;
        let beh_i = struct_scalar_field(space, s.ty, "Behaviors", what, "an array of objects", |k| {
            matches!(k, PropKind::Array(inner) if matches!(**inner, PropKind::Object { .. }))
        })?;
        let damage_surface_type = match s.fields.get(surf_i) {
            Some(Value::Byte(b)) => *b,
            _ => return Err(error(format!("{what}: BulletImpactEventData.DamageSurfaceType is not a byte"))),
        };
        let disable_regular_bullet_damage = match s.fields.get(dis_i) {
            Some(Value::Bool(b)) => *b,
            _ => return Err(error(format!("{what}: BulletImpactEventData.bDisableRegularBulletDamage is not a bool"))),
        };
        let behaviors = match s.fields.get(beh_i) {
            Some(Value::Array(list)) => (**list).clone(),
            _ => return Err(error(format!("{what}: BulletImpactEventData.Behaviors is not an array"))),
        };
        out.push(ParsedImpactResponse {
            damage_surface_type,
            disable_regular_bullet_damage,
            behaviors,
        });
    }
    Ok(out)
}

/// `WillowWeapon.GetDamageSurfaceTypeFromImpact(Impact)` (NATIVE_GUN_SHOTS_AND_DIALOG_GROUP.md §4.1, UNVERIFIED):
/// returns `SURFACE_Default` (`0`) when `hit_actor` is `None` or proven not to implement `WillowGame.IDamageSurface`;
/// otherwise calls `GetDamageSurfaceTypeFromHit(HitInfo)` on `hit_actor` after load-free preflight.
pub fn damage_surface_type_from_impact(
    vm: &mut Vm,
    hit_actor: Option<ObjRef>,
    hit_info: Option<&Value>,
) -> Result<u8, VmError> {
    const WHAT: &str = "WillowWeapon.GetDamageSurfaceTypeFromImpact";
    let Some(actor) = hit_actor else { return Ok(SURFACE_DEFAULT) };
    let class = vm
        .space
        .heap
        .get(actor)
        .map_err(|e| error(format!("{WHAT}: object is not live ({e})")))?
        .class;
    let Some(iface) = vm.space.classes.by_path(DAMAGE_SURFACE_INTERFACE) else {
        return Ok(SURFACE_DEFAULT);
    };
    let implements = match vm.implements_read_only(class, iface)? {
        Some(yes) => yes,
        None => {
            return Err(NotYet::not_read(
                format!("{WHAT}: IDamageSurface interface table is not resolved (a load is a write)"),
                RECORD_GUN_SHOTS,
            )
            .into());
        }
    };
    if !implements {
        return Ok(SURFACE_DEFAULT);
    }
    // Only check actor residency when it actually implements IDamageSurface and will be dereferenced.
    check_resident(vm, actor, WHAT)?;
    let state = vm.space.heap.get(actor)?.state;
    let f = match vm.find_loaded_method(class, "GetDamageSurfaceTypeFromHit", state) {
        None => {
            return Err(NotYet::not_read(
                format!(
                    "{WHAT}: code of GetDamageSurfaceTypeFromHit on {} is not loaded (a load is a write)",
                    ow_attr::eval::class_path(&vm.space, actor)
                ),
                RECORD_GUN_SHOTS,
            )
            .into());
        }
        Some(None) => {
            return Err(NotYet::not_read(
                format!(
                    "{WHAT}: {} implements IDamageSurface but has no GetDamageSurfaceTypeFromHit",
                    ow_attr::eval::class_path(&vm.space, actor)
                ),
                RECORD_GUN_SHOTS,
            )
            .into());
        }
        Some(Some(f)) => f,
    };
    let params_len = vm.function(f).map(|d| d.params.len()).unwrap_or(0);
    let args = if params_len == 0 {
        Vec::new()
    } else {
        let Some(info) = hit_info else {
            return Err(NotYet::not_read(
                format!("{WHAT}: Impact.HitInfo is absent for IDamageSurface.GetDamageSurfaceTypeFromHit"),
                RECORD_GUN_SHOTS,
            )
            .into());
        };
        vec![info.clone()]
    };
    vm.check_call(f, args.clone())?;
    let before = Counters::read(vm);
    let ret = vm
        .call(f, Some(actor), args)
        .map_err(|e| after_counted_writes(vm, before, e))?
        .ret;
    match ret {
        Value::Byte(b) => Ok(b),
        other => Err(error(format!(
            "{WHAT}: GetDamageSurfaceTypeFromHit returned {}, expected a byte",
            other.kind_name()
        ))),
    }
}

/// `FiringModeDefinition.GetImpactResponseIndex(SurfaceType)` (NATIVE_GUN_SHOTS_AND_DIALOG_GROUP.md §4.1, UNVERIFIED).
/// Strictly read-only and load-free: linearly scans `ImpactResponses` from index `0`, returning the first matching
/// index or `None` (`-1`).
pub fn impact_response_index(vm: &Vm, mode: ObjRef, surface_type: u8) -> Result<Option<usize>, VmError> {
    const WHAT: &str = "FiringModeDefinition.GetImpactResponseIndex";
    check_resident(vm, mode, WHAT)?;
    let responses = read_impact_responses(vm, mode, WHAT)?;
    Ok(responses.iter().position(|r| r.damage_surface_type == surface_type))
}

fn is_behavior_explode(space: &ObjectSpace, o: ObjRef) -> Result<bool, VmError> {
    let class = space.heap.get(o)?.class;
    if space
        .classes
        .by_path("WillowGame.Behavior_Explode")
        .is_some_and(|b| space.classes.is_child_of(class, b))
    {
        return Ok(true);
    }
    let mut cursor = Some(class);
    let mut steps = 0;
    while let Some(c) = cursor.filter(|_| steps < 256) {
        steps += 1;
        let Some(layout) = space.classes.get_layout(c) else { break };
        if layout.path().name().eq_ignore_ascii_case("Behavior_Explode") {
            return Ok(true);
        }
        cursor = layout.super_class();
    }
    Ok(false)
}

/// Validated cooked `Engine.BehaviorBase.BehaviorParameters` layout (`Parameters` array of `BehaviorParameterUnion`
/// holding `ParameterName: Name` and `ImpactInfoData: Struct`).
struct BehaviorParamsLayout {
    params_idx: usize,
    union_ty: StructId,
    name_idx: usize,
    impact_idx: usize,
}

fn validate_behavior_params_layout(
    space: &ObjectSpace,
    event_ty: StructId,
    impact_value: Option<&Value>,
    what: &str,
) -> Result<Option<BehaviorParamsLayout>, VmError> {
    let layout = space
        .classes
        .struct_layout(event_ty)
        .ok_or_else(|| error(format!("{what}: EventData struct has no layout")))?;
    let Some(params_id) = space.names.find("Parameters").and_then(|id| layout.field(id)) else {
        if impact_value.is_some() {
            return Err(error(format!("{what}: EventData struct declares no Parameters for ImpactData")));
        }
        return Ok(None);
    };
    let (raw_idx, decl) = params_id;
    if decl.array_dim != 1 {
        return Err(error(format!(
            "{what}: BehaviorParameters.Parameters is a static array of {} (expected scalar array)",
            decl.array_dim
        )));
    }
    let PropKind::Array(inner) = &decl.kind else {
        return Err(error(format!("{what}: BehaviorParameters.Parameters is not an array")));
    };
    let PropKind::Struct(union_ty) = **inner else {
        return Err(error(format!("{what}: BehaviorParameters.Parameters element is not a struct")));
    };
    let params_idx = usize::try_from(raw_idx)
        .map_err(|_| error(format!("{what}: BehaviorParameters.Parameters index out of range")))?;
    let name_idx = struct_scalar_field(space, union_ty, "ParameterName", what, "a name", |k| {
        matches!(k, PropKind::Name)
    })?;
    let impact_idx = struct_scalar_field(space, union_ty, "ImpactInfoData", what, "a struct", |k| {
        matches!(k, PropKind::Struct(_))
    })?;
    if let Some(iv) = impact_value {
        let Some(iv_struct) = iv.as_struct() else {
            return Err(error(format!(
                "{what}: ImpactData value holds {}, expected a struct",
                iv.kind_name()
            )));
        };
        let ulayout = space
            .classes
            .struct_layout(union_ty)
            .ok_or_else(|| error(format!("{what}: BehaviorParameterUnion struct has no layout")))?;
        let impact_id = space
            .names
            .find("ImpactInfoData")
            .ok_or_else(|| error(format!("{what}: BehaviorParameterUnion has no ImpactInfoData")))?;
        let (_, idecl) = ulayout
            .field(impact_id)
            .ok_or_else(|| error(format!("{what}: BehaviorParameterUnion has no ImpactInfoData")))?;
        if !matches!(idecl.kind, PropKind::Struct(expected) if expected == iv_struct.ty) {
            return Err(error(format!(
                "{what}: ImpactData struct type does not match BehaviorParameterUnion.ImpactInfoData"
            )));
        }
    }
    Ok(Some(BehaviorParamsLayout {
        params_idx,
        union_ty,
        name_idx,
        impact_idx,
    }))
}

/// Packs `impact_value` into named behavior parameter `"ImpactData"` inside `Engine.BehaviorBase.BehaviorParameters`
/// (`Parameters` array of `BehaviorParameterUnion { ParameterName, ImpactInfoData }`, cooked `Engine.upk`;
/// NATIVE_GUN_SHOTS_AND_DIALOG_GROUP.md §4.2).
fn pack_impact_event_data(
    vm: &mut Vm,
    event_ty: StructId,
    params_layout: Option<&BehaviorParamsLayout>,
    base: Option<Value>,
    impact_value: Option<&Value>,
    what: &str,
) -> Result<Value, VmError> {
    let mut event_val = match base {
        Some(v) => {
            if v.as_struct().is_none_or(|s| s.ty != event_ty) {
                return Err(error(format!("{what}: supplied EventData struct type does not match RunBehaviors parameter")));
            }
            v
        }
        None => vm
            .space
            .classes
            .struct_defaults(event_ty)
            .map_err(|e| VmError::from(ow_object::heap::HeapError::Layout(e)))?,
    };
    if let Some(pl) = params_layout {
        let impact_var_name = vm.space.names.intern(IMPACT_DATA_VAR_NAME);
        let mut entry = vm
            .space
            .classes
            .struct_defaults(pl.union_ty)
            .map_err(|e| VmError::from(ow_object::heap::HeapError::Layout(e)))?;
        if let Some(s) = entry.struct_mut() {
            if pl.name_idx < s.fields.len() {
                s.fields[pl.name_idx] = Value::Name(impact_var_name);
            }
            if let Some(iv) = impact_value
                && pl.impact_idx < s.fields.len()
            {
                s.fields[pl.impact_idx] = iv.clone();
            }
        }
        if let Some(ev_s) = event_val.struct_mut()
            && let Some(Value::Array(existing)) = ev_s.fields.get(pl.params_idx)
        {
            let mut list = (**existing).clone();
            list.push(entry);
            ev_s.fields[pl.params_idx] = Value::array(list);
        }
    }
    Ok(event_val)
}

struct PreparedImpactBehaviors {
    run_behaviors_fn: FuncId,
    event_ty: StructId,
    params_layout: Option<BehaviorParamsLayout>,
    batches: Vec<Vec<Value>>,
}

/// Read-only, load-free check of whether `hit_actor` implements `WillowGame.IDamageSurface`.
fn actor_implements_damage_surface(vm: &Vm, hit_actor: Option<ObjRef>, what: &str) -> Result<bool, VmError> {
    let Some(actor) = hit_actor else {
        return Ok(false);
    };
    let class = vm.space.heap.get(actor)?.class;
    let Some(iface) = vm.space.classes.by_path("WillowGame.IDamageSurface") else {
        return Ok(false);
    };
    match vm.implements_read_only(class, iface)? {
        Some(b) => Ok(b),
        None => Err(NotYet::not_read(
            format!(
                "{what}: interface table of {} for IDamageSurface is not loaded (a load is a write)",
                ow_attr::eval::class_path(&vm.space, actor)
            ),
            RECORD_GUN_SHOTS,
        )
        .into()),
    }
}

/// Strictly read-only, load-free preflight of explicit candidate behavior batches (`raw_batches`), checking
/// `Engine.BehaviorBase.RunBehaviors`, `BehaviorKernel` presence (`preflight_run_behaviors_counted`),
/// `EventData` / `ImpactData` layout, `ExplosionOverrideDefinition` on `Behavior_Explode`, and every behavior's
/// `ApplyBehavior` signature (Sol r1 finding 3).
#[allow(clippy::too_many_arguments)]
fn preflight_behavior_batches(
    vm: &Vm,
    mode: ObjRef,
    raw_batches: Vec<Vec<Value>>,
    impact_value: Option<&Value>,
    self_object: Option<ObjRef>,
    instigator: Option<ObjRef>,
    other: Option<ObjRef>,
    event_data: Option<&Value>,
    what: &str,
) -> Result<Option<PreparedImpactBehaviors>, VmError> {
    if raw_batches.is_empty() {
        return Ok(None);
    }
    let space = &vm.space;
    // Locate BehaviorBase.RunBehaviors load-free.
    let Some(base_cls) = space.classes.by_path("Engine.BehaviorBase") else {
        return Err(NotYet::not_read(
            format!("{what}: Engine.BehaviorBase is not loaded (a load is a write)"),
            RECORD_GUN_SHOTS,
        )
        .into());
    };
    let run_behaviors_fn = match vm.find_loaded_method(base_cls, "RunBehaviors", None) {
        None => {
            return Err(NotYet::not_read(
                format!("{what}: code of Engine.BehaviorBase.RunBehaviors is not loaded (a load is a write)"),
                RECORD_GUN_SHOTS,
            )
            .into());
        }
        Some(None) => return Err(error(format!("{what}: Engine.BehaviorBase has no RunBehaviors"))),
        Some(Some(f)) => f,
    };
    if vm.function(run_behaviors_fn).and_then(|d| d.native_key.as_ref()).is_some() && !vm.is_bound_unaudited(run_behaviors_fn) {
        return Err(NotYet::not_ported(
            format!("{what}: Engine.BehaviorBase.RunBehaviors is unbound"),
            RECORD_GUN_SHOTS,
        )
        .into());
    }
    let rb_params = vm
        .function(run_behaviors_fn)
        .map(|d| d.params.clone())
        .ok_or_else(|| error(format!("{what}: RunBehaviors not in VM")))?;
    if rb_params.len() < 5 {
        return Err(error(format!("{what}: RunBehaviors has {} parameters, expected 5", rb_params.len())));
    }
    let PropKind::Struct(event_ty) = rb_params[4].kind else {
        return Err(error(format!("{what}: RunBehaviors EventData parameter is not a struct")));
    };
    if let Some(ev) = event_data
        && ev.as_struct().is_none_or(|s| s.ty != event_ty)
    {
        return Err(error(format!("{what}: EventData struct type does not match RunBehaviors parameter")));
    }
    let params_layout = validate_behavior_params_layout(space, event_ty, impact_value, what)?;
    let rb_event_zero = checked_zero_value(&space.classes, &PropKind::Struct(event_ty), "RunBehaviors param 4", what)?;
    for batch in &raw_batches {
        vm.check_call(
            run_behaviors_fn,
            vec![
                Value::array(batch.clone()),
                Value::Object(self_object),
                Value::Object(instigator),
                Value::Object(other),
                rb_event_zero.clone(),
            ],
        )?;
    }
    // Read mode.ExplosionOverrideDefinition if declared (cooked WillowGame.FiringModeDefinition.ExplosionOverrideDefinition).
    let mode_cls = space.heap.get(mode)?.class;
    let override_def = if space.prop(mode_cls, "ExplosionOverrideDefinition").is_some() {
        read_scalar_object(vm, mode, "ExplosionOverrideDefinition", what)?
    } else {
        None
    };

    let mut batches = Vec::with_capacity(raw_batches.len());
    for batch in raw_batches {
        for entry in &batch {
            let b = match entry {
                Value::Object(Some(b)) => *b,
                Value::Object(None) => continue,
                other => {
                    return Err(error(format!("{what}: behavior entry holds {}, not an object", other.kind_name())));
                }
            };
            check_resident(vm, b, what)?;
            if is_behavior_explode(space, b)? && override_def.is_some() {
                // Cooked WillowGame.Behavior_Explode declares no ExplosionOverrideDefinition property (only
                // Definition / OverrideActor / OverrideName / OverrideContext); do not invent a field or clobber
                // Behavior_Explode.Definition when an override is present.
                return Err(NotYet::not_read(
                    format!(
                        "{what}: Behavior_Explode explosion override target field is not a cooked property in WillowGame.upk"
                    ),
                    RECORD_GUN_SHOTS,
                )
                .into());
            }
            // Preflight ApplyBehavior load-free before dispatching.
            let b_obj = space.heap.get(b)?;
            let apply_fn = match vm.find_loaded_method(b_obj.class, "ApplyBehavior", b_obj.state) {
                None => {
                    return Err(NotYet::not_read(
                        format!(
                            "{what}: code of ApplyBehavior on {} is not loaded (a load is a write)",
                            ow_attr::eval::class_path(space, b)
                        ),
                        RECORD_GUN_SHOTS,
                    )
                    .into());
                }
                Some(None) => {
                    return Err(error(format!(
                        "{what}: {} has no ApplyBehavior",
                        ow_attr::eval::class_path(space, b)
                    )));
                }
                Some(Some(f)) => f,
            };
            let apply_params = vm
                .function(apply_fn)
                .map(|d| d.params.clone())
                .ok_or_else(|| error(format!("{what}: ApplyBehavior not in VM")))?;
            if apply_params.len() < 5 {
                return Err(error(format!("{what}: ApplyBehavior has {} parameters, expected 5", apply_params.len())));
            }
            let record_zero = checked_zero_value(&space.classes, &apply_params[1].kind, "ApplyBehavior param 1", what)?;
            let event_zero = checked_zero_value(&space.classes, &apply_params[4].kind, "ApplyBehavior param 4", what)?;
            vm.check_call(
                apply_fn,
                vec![
                    Value::Object(self_object),
                    record_zero,
                    Value::Object(instigator),
                    Value::Object(other),
                    event_zero,
                ],
            )?;
        }
        // Check BehaviorKernel availability and kernel-info record requirements write-free BEFORE any callback or
        // TakeDamage runs (Sol r1 finding 3).
        ow_behavior::kernel::run::preflight_run_behaviors_counted(
            vm,
            &Value::array(batch.clone()),
            self_object,
            instigator,
        )?;
        batches.push(batch);
    }
    Ok(Some(PreparedImpactBehaviors {
        run_behaviors_fn,
        event_ty,
        params_layout,
        batches,
    }))
}

/// Strictly read-only, load-free preflight for [`run_behaviors_for_impact`].
#[allow(clippy::too_many_arguments)]
fn preflight_impact_behaviors(
    vm: &Vm,
    mode: ObjRef,
    response_index: Option<usize>,
    impact_value: Option<&Value>,
    self_object: Option<ObjRef>,
    instigator: Option<ObjRef>,
    other: Option<ObjRef>,
    event_data: Option<&Value>,
) -> Result<Option<PreparedImpactBehaviors>, VmError> {
    const WHAT: &str = "FiringModeDefinition.RunBehaviorsForImpact";
    check_resident(vm, mode, WHAT)?;
    let on_any = read_object_array(vm, mode, "OnAnyImpact", WHAT)?;
    let responses = read_impact_responses(vm, mode, WHAT)?;
    let resp_behaviors = match response_index {
        Some(idx) => {
            let entry = responses
                .get(idx)
                .ok_or_else(|| error(format!("{WHAT}: ImpactResponses index {idx} out of range ({})", responses.len())))?;
            Some(entry.behaviors.clone())
        }
        None => None,
    };
    let mut raw_batches: Vec<Vec<Value>> = Vec::new();
    if on_any.iter().any(|v| object_of(v).is_some()) {
        raw_batches.push(on_any);
    }
    if let Some(rb) = resp_behaviors
        && rb.iter().any(|v| object_of(v).is_some())
    {
        raw_batches.push(rb);
    }
    preflight_behavior_batches(
        vm,
        mode,
        raw_batches,
        impact_value,
        self_object,
        instigator,
        other,
        event_data,
        WHAT,
    )
}

/// Dispatches already-prepared impact behavior batches directly without re-reading `ImpactResponses` with a stale
/// index (Sol r1 finding 3).
#[allow(clippy::too_many_arguments)]
fn dispatch_prepared_impact_behaviors(
    vm: &mut Vm,
    prepared: PreparedImpactBehaviors,
    impact: &ImpactRecord,
    self_object: Option<ObjRef>,
    instigator: Option<ObjRef>,
    other: Option<ObjRef>,
    event_data: Option<Value>,
) -> Result<usize, VmError> {
    let packed_event = pack_impact_event_data(
        vm,
        prepared.event_ty,
        prepared.params_layout.as_ref(),
        event_data,
        impact.impact_value.as_ref(),
        "FiringModeDefinition.RunBehaviorsForImpact",
    )?;
    let before = Counters::read(vm);
    let mut ran = 0usize;
    for batch in prepared.batches {
        vm.call(
            prepared.run_behaviors_fn,
            None,
            vec![
                Value::array(batch),
                Value::Object(self_object),
                Value::Object(instigator),
                Value::Object(other),
                packed_event.clone(),
            ],
        )
        .map_err(|e| after_counted_writes(vm, before, e))?;
        ran += 1;
    }
    Ok(ran)
}

fn check_struct_defined(
    classes: &ow_object::layout::ClassTable,
    sid: ow_object::ids::StructId,
    seen: &mut Vec<ow_object::ids::StructId>,
) -> Result<(), String> {
    if seen.contains(&sid) {
        return Err("cyclic struct layout".to_string());
    }
    let Some(layout) = classes.struct_layout(sid) else {
        return Err("struct layout is not defined".to_string());
    };
    seen.push(sid);
    for (_, decl) in layout.fields() {
        if let PropKind::Struct(nested) = decl.kind {
            let res = check_struct_defined(classes, nested, seen);
            if res.is_err() {
                seen.pop();
                return res;
            }
        }
    }
    seen.pop();
    Ok(())
}

fn checked_zero_value(
    classes: &ow_object::layout::ClassTable,
    kind: &PropKind,
    label: &str,
    what: &str,
) -> Result<Value, VmError> {
    if let PropKind::Struct(sid) = kind {
        check_struct_defined(classes, *sid, &mut Vec::new())
            .map_err(|e| error(format!("{what}: {label}: {e}")))?;
    }
    Ok(classes.zero_value(kind))
}

/// `FiringModeDefinition.RunBehaviorsForImpact(idx, Impact, ...)` (NATIVE_GUN_SHOTS_AND_DIALOG_GROUP.md §4.2, Off only,
/// UNVERIFIED): packs `"ImpactData"` into `Engine.BehaviorBase.BehaviorParameters` (`Parameters` ->
/// `BehaviorParameterUnion { ParameterName, ImpactInfoData }`) and runs `OnAnyImpact` then
/// `ImpactResponses[idx].Behaviors` via `Engine.BehaviorBase.RunBehaviors`. Refuses write-free with `NotRead` when
/// `mode.ExplosionOverrideDefinition` is non-None on a batch containing `WillowGame.Behavior_Explode` (whose cooked
/// UProperties do not include an override slot). Empty lists are exact no-ops.
#[allow(clippy::too_many_arguments)]
pub fn run_behaviors_for_impact(
    vm: &mut Vm,
    mode: ObjRef,
    response_index: Option<usize>,
    impact: &ImpactRecord,
    self_object: Option<ObjRef>,
    instigator: Option<ObjRef>,
    other: Option<ObjRef>,
    event_data: Option<Value>,
) -> Result<usize, VmError> {
    if vm.parity != ParityMode::Off {
        return Err(NotYet::not_read(
            "FiringModeDefinition.RunBehaviorsForImpact is Off-only (Reference unchanged)",
            RECORD_GUN_SHOTS,
        )
        .into());
    }
    let Some(prepared) = preflight_impact_behaviors(
        vm,
        mode,
        response_index,
        impact.impact_value.as_ref(),
        self_object,
        instigator,
        other,
        event_data.as_ref(),
    )?
    else {
        return Ok(0);
    };
    dispatch_prepared_impact_behaviors(vm, prepared, impact, self_object, instigator, other, event_data)
}

/// `WillowWeapon.ProcessInstantHitBullet` impact-response & behavior orchestration in `ParityMode::Off`
/// (NATIVE_GUN_SHOTS_AND_DIALOG_GROUP.md §§3.3, 4.2, UNVERIFIED):
/// 1. Early return when `mode == None` (no `TakeDamage`, no behaviors);
/// 2. When `impact.hit_actor` implements `WillowGame.IDamageSurface`, preflights all candidate behavior batches
///    (`OnAnyImpact` + `ImpactResponses`, including `ExplosionOverrideDefinition` and `BehaviorKernel`) BEFORE
///    invoking `GetDamageSurfaceTypeFromHit`, then re-reads live `ImpactResponses` after the surface callback
///    (Sol r1 finding 3);
/// 3. Uses the stored fire-time `fired_shot` without re-reading live weapon/amp state (Sol r1 finding 2);
/// 4. Skips `TakeDamage` when `ImpactResponses[idx].bDisableRegularBulletDamage` is true; otherwise invokes
///    `take_damage(vm, stored_shot)`;
/// 5. Dispatches the already-prepared behavior batches directly (no stale `response_index` re-read after `TakeDamage`;
///    Sol r1 finding 3).
///
/// In `ParityMode::Reference`, delegates to [`reference_shot`] (keeping all existing `NotRead` refusals unchanged).
#[allow(clippy::too_many_arguments)]
pub fn process_instant_hit_bullet(
    vm: &mut Vm,
    weapon: ObjRef,
    mode: Option<ObjRef>,
    fired_shot: Option<&Shot>,
    impact: &ImpactRecord,
    self_object: Option<ObjRef>,
    instigator: Option<ObjRef>,
    other: Option<ObjRef>,
    event_data: Option<Value>,
    take_damage: impl FnOnce(&mut Vm, &Shot) -> Result<(), VmError>,
) -> Result<BulletImpactOutcome, VmError> {
    if vm.parity == ParityMode::Reference {
        let s = reference_shot(vm, weapon, mode)?;
        take_damage(vm, &s)?;
        return Ok(BulletImpactOutcome {
            surface: SURFACE_DEFAULT,
            response_index: None,
            regular_damage_applied: true,
            behavior_batches_run: 0,
        });
    }
    let Some(mode) = mode else {
        return Ok(BulletImpactOutcome {
            surface: SURFACE_DEFAULT,
            response_index: None,
            regular_damage_applied: false,
            behavior_batches_run: 0,
        });
    };
    const WHAT: &str = "ProcessInstantHitBullet";
    check_resident(vm, mode, WHAT)?;
    if let Some(s) = fired_shot
        && !s.damage.is_finite()
    {
        return Err(error(format!("{WHAT}: stored pellet damage is not finite")));
    }
    let on_any_initial = read_object_array(vm, mode, "OnAnyImpact", WHAT)?;
    let responses_initial = read_impact_responses(vm, mode, WHAT)?;
    let has_surface_cb = actor_implements_damage_surface(vm, impact.hit_actor, WHAT)?;

    // When a surface callback will run, preflight ALL candidate behavior batches (OnAnyImpact + every ImpactResponses
    // entry, including ExplosionOverrideDefinition and BehaviorKernel) BEFORE calling GetDamageSurfaceTypeFromHit
    // so predictable refusals happen strictly write-free (Sol r1 finding 3).
    if has_surface_cb {
        let mut all_candidates = Vec::new();
        if on_any_initial.iter().any(|v| object_of(v).is_some()) {
            all_candidates.push(on_any_initial);
        }
        for r in &responses_initial {
            if r.behaviors.iter().any(|v| object_of(v).is_some()) {
                all_candidates.push(r.behaviors.clone());
            }
        }
        let _ = preflight_behavior_batches(
            vm,
            mode,
            all_candidates,
            impact.impact_value.as_ref(),
            self_object,
            instigator,
            other,
            event_data.as_ref(),
            WHAT,
        )?;
    }

    let before = Counters::read(vm);
    let surface = if has_surface_cb {
        damage_surface_type_from_impact(vm, impact.hit_actor, impact.hit_info.as_ref())
            .map_err(|e| after_counted_writes(vm, before, e))?
    } else {
        SURFACE_DEFAULT
    };

    // Re-read live ImpactResponses when a surface callback ran (it may have mutated mode.ImpactResponses).
    let live_responses = if has_surface_cb {
        read_impact_responses(vm, mode, WHAT).map_err(|e| after_counted_writes(vm, before, e))?
    } else {
        responses_initial
    };
    let response_index = live_responses.iter().position(|r| r.damage_surface_type == surface);
    let disable_regular = response_index.is_some_and(|i| live_responses[i].disable_regular_bullet_damage);

    // Keep the stored fire-time Shot (never recompute from live weapon/amp state; Sol r1 finding 2).
    let shot_to_apply = if disable_regular {
        None
    } else {
        let Some(s) = fired_shot else {
            return Err(after_counted_writes(
                vm,
                before,
                error(format!("{WHAT}: missing fire-time stored Shot for regular bullet damage")),
            ));
        };
        Some(s)
    };

    // Keep prepared behavior batches (never discard and re-index mode.ImpactResponses after TakeDamage; Sol r1 #3).
    let prepared = preflight_impact_behaviors(
        vm,
        mode,
        response_index,
        impact.impact_value.as_ref(),
        self_object,
        instigator,
        other,
        event_data.as_ref(),
    )
    .map_err(|e| after_counted_writes(vm, before, e))?;

    let regular_damage_applied = if let Some(s) = shot_to_apply {
        take_damage(vm, s).map_err(|e| after_counted_writes(vm, before, e))?;
        if let Some(stop) = super::partial_commit_stop(vm) {
            return Err(stop);
        }
        true
    } else {
        false
    };
    let behavior_batches_run = if let Some(prepared) = prepared {
        dispatch_prepared_impact_behaviors(vm, prepared, impact, self_object, instigator, other, event_data)
            .map_err(|e| after_counted_writes(vm, before, e))?
    } else {
        0
    };
    Ok(BulletImpactOutcome {
        surface,
        response_index,
        regular_damage_applied,
        behavior_batches_run,
    })
}

#[cfg(test)]
#[path = "shot_tests.rs"]
mod shot_tests;

